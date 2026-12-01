use super::Hooks;
use rustix::event::{PollFd, PollFlags, Timespec};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;

const MOST: u64 = 4 << 20;
const ABANDONED: Duration = Duration::from_secs(60 * 60);
const LOOK: Duration = Duration::from_millis(250);
/// How often a node looks for the one holding its socket to have gone.
const HELD: Duration = Duration::from_secs(1);
const NOW: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 0,
};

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

struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

// The hook half-closed its end when it sent the event, so a read only ever says EOF from here
// on; POLLHUP on the write side is what says the process holding the other end has gone. macOS
// raises it only for a poll that asks for writability (and reads the half-close itself as a
// hangup when asked for readability), and a live peer is always writable, so this samples.
async fn hung_up(stream: &UnixStream) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
