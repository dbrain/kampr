use crate::ctl::{MAX_REQUEST, send_fd, set_winsize};
use crate::dir::{
    CTL, EXIT, Exit, How, Image, KEEPER, KeeperInfo, Mode, SIZE, SPEC, SessionDir, Size, Spec, now_unix,
    write_json,
};
use crate::launch::READY_FD;
use crate::log::{Appender, DEFAULT_CAP};
use crate::notify::notify;
use crate::pipe::PipeLog;
use crate::procs;
use crate::sizes::write_size;
use crate::sys::{self, Usr1};
use anyhow::{Context, Result, anyhow, bail};
use kampr_proc::Table as _;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, FdFlags, fcntl_getfd, fcntl_setfd};
use rustix::process::{Pid, WaitOptions, getpid, getuid, waitpid};
use std::ffi::{CString, OsString};
use std::io::{self, BufRead, BufReader, Read as _, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const HANDOVER: &str = "KAMPR_KEEP_HANDOVER";
/// Debug builds only: the keeper behaves as if the kernel refused to watch its child.
pub const UNWATCHED: &str = "KAMPR_KEEP_TEST_UNWATCHED";
const LISTEN_FDS_START: RawFd = 3;
const CTL_TIMEOUT: Duration = Duration::from_millis(250);
const REAP_GRACE: Duration = Duration::from_secs(2);
const UNWATCHED_TICK: Duration = Duration::from_millis(100);
// A process left behind that ignores the hangup holds the slave open, and the session would
// outlive its program for as long as that process lives; a terminal closes when its program exits.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(3);

const NOT_FOR_THE_CHILD: &[&str] = &[
    HANDOVER,
    UNWATCHED,
    READY_FD,
    "NOTIFY_SOCKET",
    "LISTEN_PID",
    "LISTEN_FDS",
    "LISTEN_FDNAMES",
    "INVOCATION_ID",
    "JOURNAL_STREAM",
    "SYSTEMD_EXEC_PID",
    "MANAGERPID",
    "MEMORY_PRESSURE_WATCH",
    "MEMORY_PRESSURE_WRITE",
    "WATCHDOG_PID",
    "WATCHDOG_USEC",
];

#[derive(Debug)]
struct Unstarted;

impl std::fmt::Display for Unstarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the session's command did not start")
    }
}

struct Started {
    out: OwnedFd,
    child_in: Option<OwnedFd>,
    child: u32,
    how: How,
    mode: Mode,
}

enum Outcome {
    Running,
    Reaped { code: Option<i32>, signal: Option<i32> },
    Lost,
}

enum Log {
    Pty(Appender),
    Pipe(PipeLog),
}

pub fn serve(dir: &Path) -> Result<()> {
    let ready = ready_pipe();
    let dir = std::path::absolute(dir)?;
    let signals = Usr1::open()?;
    let exe = sys::own_exe()?;
    let session = SessionDir::at(&dir);
    let spec = session
        .spec()
        .or_else(|e| respecified(&session).unwrap_or(Err(e)))
        .context("reading spec.json")?;

    let started = match recover(&session, spec.mode).and_then(|found| match found {
        Some(started) => Ok(started),
        None => spawn_child(&spec).map_err(|e| e.context(Unstarted)),
    }) {
        Ok(started) => started,
        Err(e) => {
            write_json(
                &dir.join(EXIT),
                &Exit {
                    code: None,
                    signal: None,
                    status_lost: e.downcast_ref::<Unstarted>().is_none(),
                    at_unix: now_unix(),
                    error: Some(format!("{e:#}")),
                },
            )?;
            notify("READY=1", &[])?;
            notify("FDSTOREREMOVE=1\nFDNAME=pty", &[])?;
            return Ok(());
        }
    };
    let Started {
        out,
        child_in,
        child,
        how,
        mode,
    } = started;
    fcntl_setfd(&out, FdFlags::CLOEXEC)?;
    if let Some(in_) = &child_in {
        fcntl_setfd(in_, FdFlags::CLOEXEC)?;
    }

    write_json(
        &dir.join(KEEPER),
        &KeeperInfo {
            keeper: getpid().as_raw_nonzero().get() as u32,
            child,
            exe: exe.to_string_lossy().into_owned(),
            started_unix: now_unix(),
            how,
            image: std::fs::metadata(&exe).ok().map(|meta| Image::of(&meta)),
            keeper_start: crate::sys::started(getpid().as_raw_nonzero().get() as u32),
            child_start: crate::sys::started(child),
        },
    )?;
    if how == How::Spawn {
        // Read once, by the spawn just made: a restarted or upgraded keeper takes the child over
        // and never spawns again, so the environment has no reason to stay on disk.
        let mut written = spec.clone();
        written.env.clear();
        write_json(&dir.join(SPEC), &written)?;
        write_json(
            &dir.join(SIZE),
            &Size {
                cols: spec.cols,
                rows: spec.rows,
                holder: "spawn".into(),
            },
        )?;
        match mode {
            Mode::Pty => notify("FDSTORE=1\nFDNAME=pty", &[out.as_fd()])?,
            Mode::Pipe => notify(
                "FDSTORE=1\nFDNAME=out\nFDNAME=in",
                &[
                    out.as_fd(),
                    child_in
                        .as_ref()
                        .expect("a pipe keeper keeps its child's stdin")
                        .as_fd(),
                ],
            )?,
        }
    }

    let mut log = match mode {
        Mode::Pty => Log::Pty(Appender::open(&dir, spec.log_cap.unwrap_or(DEFAULT_CAP))?),
        Mode::Pipe => Log::Pipe(PipeLog::open(&dir, spec.log_cap.unwrap_or(DEFAULT_CAP))?),
    };
    let ctl_path = dir.join(CTL);
    let _ = std::fs::remove_file(&ctl_path);
    let listener = UnixListener::bind(&ctl_path)?;
    listener.set_nonblocking(true)?;
    let tty = (mode == Mode::Pty)
        .then(|| {
            rustix::pty::ptsname(&out, Vec::new())
                .ok()
                .and_then(|n| n.into_string().ok())
        })
        .flatten();
    let mut ended: Option<Instant> = None;
    let mut outcome = Outcome::Running;
    let mut watching = Watching::Ticked(Instant::now());
    look(child, &mut watching, &mut outcome, &mut ended);

    notify("READY=1", &[])?;
    drop(ready);

    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let left = ended.map(|at| DRAIN_AFTER_EXIT.saturating_sub(at.elapsed()));
        if left.is_some_and(|left| left.is_zero()) {
            break;
        }
        let tick = match watching {
            Watching::Ticked(due) => Some(due.saturating_duration_since(Instant::now())),
            _ => None,
        };
        let wake = match (left, tick) {
            (Some(left), Some(tick)) => Some(left.min(tick)),
            (left, tick) => left.or(tick),
        };
        let timeout = wake.and_then(|wake| Timespec::try_from(wake).ok());
        let (out_ready, ctl_ready, signal_ready, child_ready) = {
            let signal_fd = signals.fd();
            let mut fds = vec![
                PollFd::new(&out, PollFlags::IN),
                PollFd::new(&listener, PollFlags::IN),
                PollFd::new(&signal_fd, PollFlags::IN),
            ];
            if let Watching::Kernel(exit) = &watching {
                fds.push(PollFd::new(exit, PollFlags::IN));
            }
            match poll(&mut fds, timeout.as_ref()) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
            let ready = |i: usize| fds.get(i).is_some_and(|f| !f.revents().is_empty());
            (ready(0), ready(1), ready(2), ready(3))
        };

        if child_ready {
            outcome = reap(child, true);
            watching = Watching::Done;
            ended = Some(Instant::now());
        }
        look(child, &mut watching, &mut outcome, &mut ended);
        if signal_ready && signals.take() {
            let err = reexec(
                &exe,
                &dir,
                out.as_fd(),
                child_in.as_ref().map(|i| i.as_fd()),
                child,
                mode,
            );
            eprintln!("kampr keep: re-exec of {} failed: {err}", exe.display());
            fcntl_setfd(&out, FdFlags::CLOEXEC)?;
            if let Some(in_) = &child_in {
                fcntl_setfd(in_, FdFlags::CLOEXEC)?;
            }
        }
        // Before any request: a resize drains the master, and a read after it would block on
        // whatever readiness this wake reported having been drained.
        if out_ready {
            match rustix::io::read(&out, &mut buf) {
                Ok(0) | Err(Errno::IO) => break,
                Ok(n) => match &mut log {
                    Log::Pty(appender) => appender.write(&buf[..n])?,
                    Log::Pipe(pipe) => pipe.append_out(&buf[..n])?,
                },
                Err(Errno::INTR | Errno::AGAIN) => {}
                Err(e) => return Err(e.into()),
            }
        }
        if ctl_ready {
            let keeper = Keeper {
                dir: &dir,
                out: out.as_fd(),
                child_in: child_in.as_ref().map(|i| i.as_fd()),
                child,
                tty: tty.as_deref(),
                mode,
            };
            keeper.accept_all(&listener, &mut log, &mut buf);
        }
    }

    match std::mem::replace(&mut watching, Watching::Done) {
        Watching::Kernel(exit) => outcome = reap(child, exit.wait(Some(REAP_GRACE)).unwrap_or(false)),
        Watching::Ticked(_) => {
            let deadline = Instant::now() + REAP_GRACE;
            outcome = reap(child, false);
            while matches!(outcome, Outcome::Running) && Instant::now() < deadline {
                std::thread::sleep(UNWATCHED_TICK);
                outcome = reap(child, false);
            }
        }
        Watching::Done => {}
    }
    let (code, signal, status_lost) = match outcome {
        Outcome::Reaped { code, signal } => (code, signal, false),
        Outcome::Lost => (None, None, true),
        Outcome::Running => (None, None, false),
    };
    write_json(
        &dir.join(EXIT),
        &Exit {
            code,
            signal,
            status_lost,
            at_unix: now_unix(),
            error: None,
        },
    )?;
    match mode {
        Mode::Pty => notify("FDSTOREREMOVE=1\nFDNAME=pty", &[])?,
        Mode::Pipe => notify("FDSTOREREMOVE=1\nFDNAME=out\nFDNAME=in", &[])?,
    }
    let _ = std::fs::remove_file(&ctl_path);
    Ok(())
}

enum Watching {
    Kernel(kampr_watch::Exit),
    /// The kernel would not watch it: XNU refuses `EVFILT_PROC` on a process that has begun
    /// exiting, and has been seen refusing a child that had not. Never blocks before READY.
    Ticked(Instant),
    Done,
}

/// While the child cannot be watched, each tick asks again for a watch and asks once whether it
/// has ended, so a quick command's status is kept and a long one costs a look per tick.
fn look(child: u32, watching: &mut Watching, outcome: &mut Outcome, ended: &mut Option<Instant>) {
    match watching {
        Watching::Ticked(due) if Instant::now() >= *due => *due = Instant::now() + UNWATCHED_TICK,
        _ => return,
    }
    if let Ok(Some(exit)) = watch(child) {
        *watching = Watching::Kernel(exit);
        return;
    }
    match reap(child, false) {
        Outcome::Running => {}
        Outcome::Lost => {
            *outcome = Outcome::Lost;
            *watching = Watching::Done;
        }
        reaped => {
            *outcome = reaped;
            *watching = Watching::Done;
            *ended = Some(Instant::now());
        }
    }
}

fn watch(child: u32) -> io::Result<Option<kampr_watch::Exit>> {
    #[cfg(debug_assertions)]
    if std::env::var_os(UNWATCHED).is_some() {
        return Ok(None);
    }
    kampr_watch::Exit::open(child)
}

fn ready_pipe() -> Option<OwnedFd> {
    let fd: RawFd = std::env::var(READY_FD).ok()?.parse().ok()?;
    fcntl_setfd(unsafe { BorrowedFd::borrow_raw(fd) }, FdFlags::CLOEXEC).ok()?;
    Some(unsafe { OwnedFd::from_raw_fd(fd) })
}

// The child is already running, so a spec.json that something swept away is no reason to end it: what
// a re-exec needs of the spec is in the handover, and the rest is read off the child.
fn respecified(session: &SessionDir) -> Option<io::Result<Spec>> {
    let handover = std::env::var_os(HANDOVER)?;
    let (_, _, child, mode) = parse_handover(&handover.to_string_lossy()).ok()?;
    let table = kampr_proc::here();
    let mut spec = Spec::new(table.argv(child).unwrap_or_default());
    spec.id = session.id().to_string();
    spec.env.clear();
    spec.cwd = table.cwd(child).map(|cwd| cwd.to_string_lossy().into_owned());
    spec.mode = mode;
    if let Some(size) = session.size() {
        (spec.cols, spec.rows) = (size.cols, size.rows);
    }
    Some(write_json(&session.path().join(SPEC), &spec).map(|()| spec))
}

fn recover(session: &SessionDir, mode: Mode) -> Result<Option<Started>> {
    if let Some(handover) = std::env::var_os(HANDOVER) {
        let (out, child_in, child, mode) = parse_handover(&handover.to_string_lossy())?;
        return Ok(Some(Started {
            out: unsafe { OwnedFd::from_raw_fd(out) },
            child_in: child_in.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) }),
            child,
            how: How::ReExec,
            mode,
        }));
    }
    let listening = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|p| p.parse::<u32>().ok())
        == Some(getpid().as_raw_nonzero().get() as u32)
        && std::env::var("LISTEN_FDS")
            .ok()
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|n| n >= 1);
    let previous = session.keeper();
    match (listening, previous) {
        (true, Some(previous)) => {
            let child_in =
                (mode == Mode::Pipe).then(|| unsafe { OwnedFd::from_raw_fd(LISTEN_FDS_START + 1) });
            Ok(Some(Started {
                out: unsafe { OwnedFd::from_raw_fd(LISTEN_FDS_START) },
                child_in,
                child: previous.child,
                how: How::FdStore,
                mode,
            }))
        }
        (true, None) => bail!("systemd handed over a master but keeper.json names no child"),
        (false, Some(_)) => {
            bail!("this session already had a keeper and nothing handed its master over")
        }
        (false, None) => Ok(None),
    }
}

fn parse_handover(value: &str) -> Result<(RawFd, Option<RawFd>, u32, Mode)> {
    let mut parts = value.split(':');
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (Some("v1"), Some(fd), Some(child), None, None) => Ok((fd.parse()?, None, child.parse()?, Mode::Pty)),
        (Some("v2"), Some(out), Some(child), Some(in_), None) => {
            Ok((out.parse()?, Some(in_.parse()?), child.parse()?, Mode::Pipe))
        }
        _ => Err(anyhow!("unrecognised {HANDOVER}={value}")),
    }
}

fn spawn_child(spec: &Spec) -> Result<Started> {
    let program = spec.argv.first().context("the session has no command")?;
    if spec.mode == Mode::Pipe {
        return spawn_pipe_child(spec, program);
    }
    spawn_pty_child(spec, program)
}

fn spawn_pipe_child(spec: &Spec, program: &str) -> Result<Started> {
    use std::os::fd::IntoRawFd;
    let (out_read, out_write) = std::io::pipe()?;
    let (in_read, in_write) = std::io::pipe()?;
    let mut command = Command::new(program);
    command
        .args(&spec.argv[1..])
        .env_clear()
        .envs(child_env(spec))
        .stdin(Stdio::from(unsafe {
            OwnedFd::from_raw_fd(in_read.into_raw_fd())
        }))
        .stdout(Stdio::from(unsafe {
            OwnedFd::from_raw_fd(out_write.try_clone()?.into_raw_fd())
        }))
        .stderr(Stdio::from(unsafe {
            OwnedFd::from_raw_fd(out_write.into_raw_fd())
        }));
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    unsafe {
        command.pre_exec(move || {
            sys::child_pre_exec();
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().with_context(|| format!("starting `{program}`"))?;
    let pid = child.id();
    drop(child);
    Ok(Started {
        out: unsafe { OwnedFd::from_raw_fd(out_read.into_raw_fd()) },
        child_in: Some(unsafe { OwnedFd::from_raw_fd(in_write.into_raw_fd()) }),
        child: pid,
        how: How::Spawn,
        mode: Mode::Pipe,
    })
}

fn spawn_pty_child(spec: &Spec, program: &str) -> Result<Started> {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    fcntl_setfd(&master, FdFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let slave: OwnedFd = rustix::fs::open(
        name.as_c_str(),
        rustix::fs::OFlags::RDWR | rustix::fs::OFlags::NOCTTY | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )?;
    crate::ctl::set_winsize(master.as_fd(), spec.cols, spec.rows)?;

    let mut command = Command::new(program);
    command
        .args(&spec.argv[1..])
        .env_clear()
        .envs(child_env(spec))
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave.try_clone()?));
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    let slave_raw = slave.as_raw_fd();
    unsafe {
        command.pre_exec(move || {
            sys::child_pre_exec();
            if libc::setsid() < 0 || libc::ioctl(slave_raw, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().with_context(|| format!("starting `{program}`"))?;
    drop(slave);
    let pid = child.id();
    drop(child);
    Ok(Started {
        out: master,
        child_in: None,
        child: pid,
        how: How::Spawn,
        mode: Mode::Pty,
    })
}

// A pipe child is a program that speaks lines, not a shell: its environment is the spec's alone.
// The keeper's own is systemd's user manager or the node's, and neither is the child's to read
// (a headless Claude paid for by a key the manager exported is what docs/21 guard 2 prevents).
fn child_env(spec: &Spec) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = match spec.mode {
        Mode::Pipe => Vec::new(),
        Mode::Pty => std::env::vars_os().collect(),
    };
    // Only the session's own token, from the spec: a keeper started from a terminal that has one
    // would otherwise hand it to every child that was given none.
    env.retain(|(have, _)| have != "OSC7577_TOKEN");
    for (k, v) in &spec.env {
        env.retain(|(have, _)| have != k.as_str());
        env.push((k.into(), v.into()));
    }
    env.retain(|(k, _)| {
        let k = k.to_string_lossy();
        !k.starts_with("HERDR_") && !NOT_FOR_THE_CHILD.contains(&k.as_ref())
    });
    for (k, v) in [
        ("KAMPR_SESSION_ID", spec.id.as_str()),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
    ] {
        env.retain(|(have, _)| have != k);
        env.push((k.into(), v.into()));
    }
    env
}

// `exited` is the kernel having said so, after which a blocking wait returns at once; on macOS the
// kqueue note can come a moment before the zombie is waitable, and a NOHANG there would miss it.
// Nothing else may block: a child the kernel has not said has ended may be running.
// waitpid rather than waitid: its status is the one std decodes on every platform.
fn reap(child: u32, exited: bool) -> Outcome {
    let Some(pid) = i32::try_from(child).ok().and_then(Pid::from_raw) else {
        return Outcome::Lost;
    };
    let options = match exited {
        true => WaitOptions::empty(),
        false => WaitOptions::NOHANG,
    };
    loop {
        return match waitpid(Some(pid), options) {
            Ok(Some((_, status))) => Outcome::Reaped {
                code: status.exit_status(),
                signal: status.terminating_signal(),
            },
            Ok(None) => Outcome::Running,
            Err(Errno::INTR) => continue,
            Err(_) => Outcome::Lost,
        };
    }
}

fn write_all(fd: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<()> {
    let mut offset = 0;
    while offset < bytes.len() {
        offset += rustix::io::write(fd, &bytes[offset..])?;
    }
    Ok(())
}

const DRAIN_MAX: usize = 1 << 20;

struct Keeper<'a> {
    dir: &'a Path,
    out: BorrowedFd<'a>,
    child_in: Option<BorrowedFd<'a>>,
    child: u32,
    tty: Option<&'a str>,
    mode: Mode,
}

impl Keeper<'_> {
    fn accept_all(&self, listener: &UnixListener, log: &mut Log, buf: &mut [u8]) {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Err(e) = self.answer(stream, log, buf) {
                        eprintln!("kampr keep: ctl request: {e}");
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    eprintln!("kampr keep: accept: {e}");
                    return;
                }
            }
        }
    }

    fn answer(&self, stream: UnixStream, log: &mut Log, buf: &mut [u8]) -> io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(CTL_TIMEOUT))?;
        stream.set_write_timeout(Some(CTL_TIMEOUT))?;
        if sys::peer_uid(&stream)? != getuid().as_raw() {
            return Ok(());
        }
        let mut line = String::new();
        BufReader::new((&stream).take(MAX_REQUEST as u64)).read_line(&mut line)?;
        if !line.ends_with('\n') {
            return (&stream).write_all(b"error request too long\n");
        }
        let line = line.trim_end();
        match line.split_once(' ').unwrap_or((line, "")) {
            ("fd", "") if self.mode == Mode::Pty => send_fd(&stream, self.out),
            ("fd", "") => Ok(()),
            ("state", "") => {
                let tty = self.tty.map(str::to_string);
                let mut reply =
                    serde_json::to_vec(&procs::read(self.child, tty)).map_err(io::Error::other)?;
                reply.push(b'\n');
                (&stream).write_all(&reply)
            }
            ("resize", args) => {
                let reply = match self.resize(args, log, buf) {
                    Ok(()) => "ok\n".to_string(),
                    Err(e) => format!("error {}\n", e.to_string().replace('\n', " ")),
                };
                (&stream).write_all(reply.as_bytes())
            }
            ("write", line) => {
                let reply = match self.write_line(line, log, buf) {
                    Ok(()) => "ok\n".to_string(),
                    Err(e) => format!("error {}\n", e.to_string().replace('\n', " ")),
                };
                (&stream).write_all(reply.as_bytes())
            }
            _ => Ok(()),
        }
    }

    fn write_line(&self, line: &str, log: &mut Log, buf: &mut [u8]) -> io::Result<()> {
        let mut bytes = line.as_bytes().to_vec();
        bytes.push(b'\n');
        if self.mode == Mode::Pty {
            write_all(self.out, &bytes)?;
            return Ok(());
        }
        let in_ = self
            .child_in
            .ok_or_else(|| io::Error::other("this session has no child stdin"))?;
        if let Log::Pipe(pipe) = log {
            self.write_listening(in_, &bytes, pipe, buf)?;
            pipe.append_in(line)?;
        }
        Ok(())
    }

    /// Reads what the program says for as long as it takes to be written to: one with more to say
    /// than a pipe holds reads nothing until it has said it.
    fn write_listening(
        &self,
        in_: BorrowedFd<'_>,
        mut bytes: &[u8],
        log: &mut PipeLog,
        buf: &mut [u8],
    ) -> io::Result<()> {
        let mut talking = true;
        while !bytes.is_empty() {
            let mut fds = [
                PollFd::new(&in_, PollFlags::OUT),
                PollFd::new(&self.out, PollFlags::IN),
            ];
            let watched = if talking { 2 } else { 1 };
            match poll(&mut fds[..watched], None) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
            if talking && !fds[1].revents().is_empty() {
                match rustix::io::read(self.out, &mut *buf) {
                    Ok(0) => talking = false,
                    Ok(n) => log.append_out(&buf[..n])?,
                    Err(Errno::INTR | Errno::AGAIN) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if !fds[0].revents().is_empty() {
                // No more than this is sure to fit without waiting.
                let next = &bytes[..bytes.len().min(libc::PIPE_BUF)];
                match rustix::io::write(in_, next) {
                    Ok(n) => bytes = &bytes[n..],
                    Err(Errno::INTR | Errno::AGAIN) => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(())
    }

    // Draining first puts every byte the program wrote before the resize ahead of its record;
    // nothing else reads the master, so nothing else can order the two.
    fn resize(&self, args: &str, log: &mut Log, buf: &mut [u8]) -> io::Result<()> {
        if self.mode == Mode::Pipe {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "resize is not available in pipe mode",
            ));
        }
        let mut parts = args.splitn(3, ' ');
        let parsed = (
            parts.next().and_then(|c| c.parse::<u16>().ok()),
            parts.next().and_then(|r| r.parse::<u16>().ok()),
            parts.next().filter(|h| !h.is_empty()),
        );
        let (Some(cols), Some(rows), Some(holder)) = parsed else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("`resize {args}` is not `resize <cols> <rows> <holder>`"),
            ));
        };
        if cols == 0 || rows == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{cols}x{rows} is not a size"),
            ));
        }
        let appender = match log {
            Log::Pty(appender) => appender,
            Log::Pipe(_) => unreachable!("resize is pty-mode only"),
        };
        self.drain(appender, buf)?;
        appender.resize(cols, rows, holder)?;
        set_winsize(self.out, cols, rows)?;
        write_size(self.dir, cols, rows, holder)
    }

    fn drain(&self, log: &mut Appender, buf: &mut [u8]) -> io::Result<()> {
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut drained = 0;
        while drained < DRAIN_MAX {
            let mut fds = [PollFd::new(&self.out, PollFlags::IN)];
            match poll(&mut fds, Some(&now)) {
                Ok(_) if !fds[0].revents().contains(PollFlags::IN) => return Ok(()),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
            match rustix::io::read(self.out, &mut *buf) {
                Ok(0) | Err(Errno::IO) => return Ok(()),
                Ok(n) => {
                    log.write(&buf[..n])?;
                    drained += n;
                }
                Err(Errno::INTR | Errno::AGAIN) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
}

fn reexec(
    exe: &Path,
    dir: &Path,
    out: BorrowedFd<'_>,
    child_in: Option<BorrowedFd<'_>>,
    child: u32,
    mode: Mode,
) -> io::Error {
    let flags = match fcntl_getfd(out) {
        Ok(flags) => flags,
        Err(e) => return e.into(),
    };
    if let Err(e) = fcntl_setfd(out, flags - FdFlags::CLOEXEC) {
        return e.into();
    }
    if let Some(in_) = child_in
        && let Err(e) = fcntl_setfd(in_, fcntl_getfd(in_).unwrap() - FdFlags::CLOEXEC)
    {
        return e.into();
    }
    let cstr = |b: &[u8]| CString::new(b).map_err(io::Error::other);
    let build = || -> io::Result<(CString, Vec<CString>, Vec<CString>)> {
        let path = cstr(exe.as_os_str().as_bytes())?;
        let argv = vec![path.clone(), cstr(b"keep")?, cstr(dir.as_os_str().as_bytes())?];
        let mut envp = Vec::new();
        for (k, v) in std::env::vars_os() {
            if [HANDOVER, READY_FD, "LISTEN_PID", "LISTEN_FDS", "LISTEN_FDNAMES"]
                .iter()
                .any(|drop| k == *drop)
            {
                continue;
            }
            let mut pair = k.as_bytes().to_vec();
            pair.push(b'=');
            pair.extend_from_slice(v.as_bytes());
            envp.push(cstr(&pair)?);
        }
        let handover = match (mode, child_in) {
            (Mode::Pty, None) => format!("{HANDOVER}=v1:{}:{child}", out.as_raw_fd()),
            (Mode::Pipe, Some(in_)) => {
                format!("{HANDOVER}=v2:{}:{child}:{}", out.as_raw_fd(), in_.as_raw_fd())
            }
            _ => return Err(io::Error::other("cannot re-exec this session")),
        };
        envp.push(cstr(handover.as_bytes())?);
        Ok((path, argv, envp))
    };
    let (path, argv, envp) = match build() {
        Ok(built) => built,
        Err(e) => return e,
    };
    let mut argv_ptrs: Vec<*const libc::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    argv_ptrs.push(std::ptr::null());
    let mut envp_ptrs: Vec<*const libc::c_char> = envp.iter().map(|e| e.as_ptr()).collect();
    envp_ptrs.push(std::ptr::null());
    // execve, not Command::exec: std resets the signal mask before exec, which would leave a
    // second SIGUSR1 able to kill the new image before it blocks the signal again.
    unsafe { libc::execve(path.as_ptr(), argv_ptrs.as_ptr(), envp_ptrs.as_ptr()) };
    io::Error::last_os_error()
}
