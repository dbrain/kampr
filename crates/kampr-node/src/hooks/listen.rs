use super::Hooks;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;

const MOST: u64 = 4 << 20;
const ABANDONED: Duration = Duration::from_secs(60 * 60);
/// How often a node looks for the one holding its socket to have gone.
const HELD: Duration = Duration::from_secs(1);

pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(
            ErrorKind::AddrInUse,
            "another node is answering on this socket",
        ));
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    if let Some(dir) = path.parent() {
        sweep(dir, ABANDONED);
    }
    Ok(listener)
}

// A node that is killed leaves its socket, and a test suite's nodes leave one each.
fn sweep(dir: &Path, idle: Duration) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let named = name
            .to_str()
            .is_some_and(|n| n.starts_with("hooks-") && n.ends_with(".sock"));
        // A socket between its bind and its listen refuses as a dead one does, so only an old one goes.
        let old = || {
            let made = entry.metadata().and_then(|m| m.modified()).ok();
            made.and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age >= idle)
        };
        let refused = || {
            std::os::unix::net::UnixStream::connect(entry.path())
                .is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused)
        };
        if named && old() && refused() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A machine's own node and the one run over ssh hand this socket to each other, and the one taking
/// over starts while the other still answers.
pub async fn serve_once_free(hooks: Weak<Hooks>, path: PathBuf) {
    while hooks.strong_count() > 0 {
        match bind(&path) {
            Ok(listener) => return serve(hooks, listener).await,
            Err(e) if e.kind() == ErrorKind::AddrInUse => tokio::time::sleep(HELD).await,
            Err(e) => return unserved(&path, &e),
        }
    }
}

pub fn unserved(path: &Path, e: &std::io::Error) {
    tracing::warn!(socket = %path.display(), error = %e, "Claude's hooks are not served");
}

pub async fn serve(hooks: Weak<Hooks>, listener: UnixListener) {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Some(hooks) = hooks.upgrade() else { return };
        tokio::spawn(connection(hooks, stream));
    }
}

async fn connection(hooks: Arc<Hooks>, mut stream: UnixStream) {
    let Ok(peer) = stream.peer_cred() else { return };
    if peer.uid() != rustix::process::getuid().as_raw() {
        return;
    }
    let mut event = Vec::new();
    if (&mut stream)
        .take(MOST + 1)
        .read_to_end(&mut event)
        .await
        .is_err()
        || event.len() as u64 > MOST
    {
        return;
    }
    let Ok(event) = serde_json::from_slice(&event) else {
        return;
    };
    let pid = peer.pid().and_then(|p| u32::try_from(p).ok());
    hooks.handle(pid, event, stream).await;
}

pub async fn hold(mut stream: UnixStream, answered: oneshot::Receiver<String>) {
    tokio::select! {
        reply = answered => {
            if let Ok(reply) = reply {
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        }
        _ = hung_up(&stream) => {}
    }
}

// The hook half-closed its end when it sent the event, so a read only ever says EOF from here
// on; a hangup on the write side is what says the process holding the other end has gone. epoll
// reports it as an edge, so Linux waits for it on a registration of its own: the stream's own
// readiness is left alone for the reply's write.
#[cfg(target_os = "linux")]
async fn hung_up(stream: &UnixStream) {
    use std::os::fd::AsFd;
    use tokio::io::Interest;
    let Some(watched) = stream
        .as_fd()
        .try_clone_to_owned()
        .ok()
        .and_then(|fd| UnixStream::from_std(fd.into()).ok())
    else {
        return std::future::pending().await;
    };
    loop {
        match watched.ready(Interest::WRITABLE).await {
            Ok(ready) if ready.is_write_closed() => return,
            Ok(_) => {
                let _ = watched.try_io(Interest::WRITABLE, || Err::<(), _>(ErrorKind::WouldBlock.into()));
            }
            Err(_) => return std::future::pending().await,
        }
    }
}

#[cfg(not(target_os = "linux"))]
use sampled::hung_up;

#[cfg(not(target_os = "linux"))]
mod sampled {
    use rustix::event::{PollFd, PollFlags, Timespec};
    use std::os::fd::AsFd;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use tokio::net::UnixStream;

    const LOOK: Duration = Duration::from_millis(250);
    const NOW: Timespec = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };

    struct Stop(Arc<AtomicBool>);

    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    // macOS raises POLLHUP only for a poll that asks for writability (and reads the half-close itself
    // as a hangup when asked for readability), and a live peer is always writable, so this samples.
    pub(super) async fn hung_up(stream: &UnixStream) {
        let Ok(fd) = stream.as_fd().try_clone_to_owned() else {
            return std::future::pending().await;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let _stop = Stop(stop.clone());
        let watched = tokio::task::spawn_blocking(move || {
            while !stop.load(Ordering::Relaxed) {
                let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
                if rustix::event::poll(&mut fds, Some(&NOW)).unwrap_or(0) > 0
                    && fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
                {
                    return true;
                }
                std::thread::sleep(LOOK);
            }
            false
        })
        .await;
        if !matches!(watched, Ok(true)) {
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hook as `kampr hook` leaves it: the event sent and its writing half shut.
    fn hook() -> (UnixStream, std::os::unix::net::UnixStream) {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        theirs.shutdown(std::net::Shutdown::Write).unwrap();
        ours.set_nonblocking(true).unwrap();
        (UnixStream::from_std(ours).unwrap(), theirs)
    }

    #[tokio::test]
    async fn a_reply_reaches_a_hook_whose_hangup_is_being_watched() {
        let (ours, mut theirs) = hook();
        let (answer, answered) = oneshot::channel();
        let held = tokio::spawn(hold(ours, answered));
        tokio::time::sleep(Duration::from_millis(50)).await;
        answer.send("{\"decision\":\"allow\"}".to_string()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), held)
            .await
            .expect("the reply was never written")
            .unwrap();
        let mut reply = String::new();
        std::io::Read::read_to_string(&mut theirs, &mut reply).unwrap();
        assert_eq!(reply, "{\"decision\":\"allow\"}");
    }

    #[cfg(target_os = "linux")]
    fn threads_and_wakes() -> (usize, u64) {
        let tasks: Vec<_> = std::fs::read_dir("/proc/self/task").unwrap().flatten().collect();
        let wakes = tasks
            .iter()
            .filter_map(|t| std::fs::read_to_string(t.path().join("status")).ok())
            .flat_map(|s| {
                s.lines()
                    .filter(|l| l.starts_with("voluntary_ctxt_switches"))
                    .filter_map(|l| l.split_whitespace().last()?.parse::<u64>().ok())
                    .collect::<Vec<_>>()
            })
            .sum();
        (tasks.len(), wakes)
    }

    // A hook is held for as long as its dialog stands, which can be an hour, and every pane with
    // a question up holds one. Reads this process's own threads, which is one test's alone under
    // nextest.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_held_hook_costs_no_thread_and_no_wakeups_and_its_hangup_is_heard_at_once() {
        let (ours, theirs) = hook();
        let (_answer, answered) = oneshot::channel();
        let (threads, _) = threads_and_wakes();
        let held = tokio::spawn(hold(ours, answered));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (_, before) = threads_and_wakes();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let (during, after) = threads_and_wakes();
        assert_eq!(during, threads, "holding a hook took a thread");
        assert!(
            after - before <= 3,
            "{} wakeups while a hook was held",
            after - before
        );

        drop(theirs);
        tokio::time::timeout(Duration::from_millis(500), held)
            .await
            .expect("the hook went away and nobody noticed")
            .unwrap();
    }

    #[tokio::test]
    async fn a_dead_nodes_socket_is_swept_and_a_live_ones_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let live = bind(&at("hooks-live.sock")).unwrap();
        for dead in ["hooks-dead.sock", "other.sock"] {
            drop(std::os::unix::net::UnixListener::bind(at(dead)).unwrap());
        }
        std::fs::write(at("hooks-file.sock"), "").unwrap();

        let _own = bind(&at("hooks.sock")).unwrap();
        assert!(at("hooks-dead.sock").exists(), "only just made");

        sweep(dir.path(), Duration::ZERO);
        assert!(!at("hooks-dead.sock").exists());
        for kept in ["hooks-live.sock", "hooks.sock", "other.sock"] {
            assert!(at(kept).exists(), "{kept}");
        }
        drop(live);
    }
}
