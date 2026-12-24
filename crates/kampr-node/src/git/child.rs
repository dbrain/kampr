use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MOST: usize = 1024 * 1024;

pub(super) struct Ran {
    pub ok: bool,
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
    /// The hook that said no, where one did.
    pub hook: Option<String>,
}

impl Ran {
    fn never(why: String) -> Self {
        Self {
            ok: false,
            code: None,
            out: String::new(),
            err: why,
            hook: None,
        }
    }
}

/// Run to its end, or killed with everything it started once `limit` is up.
pub(super) fn run(mut command: Command, stdin: Option<&[u8]>, limit: Duration) -> Ran {
    let trace = std::env::temp_dir().join(format!("kampr-git-{}", ulid::Ulid::generate()));
    let name = command.get_program().to_string_lossy().into_owned();
    let spawned = command
        .env("GIT_TRACE2_EVENT", &trace)
        .stdin(match stdin {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => return Ran::never(format!("could not run {name}: {e}")),
    };
    if let (Some(mut to), Some(text)) = (child.stdin.take(), stdin.map(<[u8]>::to_vec)) {
        std::thread::spawn(move || to.write_all(&text));
    }
    let out = child.stdout.take().map(drained);
    let err = child.stderr.take().map(drained);
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                if let Some(group) = rustix::process::Pid::from_raw(child.id() as i32) {
                    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
                }
                let _ = child.wait();
                break None;
            }
        }
    };
    let out = out.map(heard).unwrap_or_default();
    let err = err.map(heard).unwrap_or_default();
    let hook = refused_by(&std::fs::read_to_string(&trace).unwrap_or_default());
    let _ = std::fs::remove_file(&trace);
    match status {
        Some(status) => Ran {
            ok: status.success(),
            code: status.code(),
            out,
            err,
            hook,
        },
        None => Ran::never(format!(
            "{name} had not finished after {} s and was stopped\n{err}",
            limit.as_secs()
        )),
    }
}

type Heard = mpsc::Receiver<Vec<u8>>;

fn drained(mut from: impl Read + Send + 'static) -> Heard {
    let (tell, heard) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = from.read(&mut buf) {
            if tell.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    heard
}

/// Until the pipe closes, but not for long: an ssh left behind to share a connection holds it open
/// after git has gone.
fn heard(from: Heard) -> String {
    let mut all = Vec::new();
    let until = Instant::now() + Duration::from_millis(500);
    while let Ok(more) = from.recv_timeout(until.saturating_duration_since(Instant::now())) {
        all.extend(more);
        if all.len() > 2 * MOST {
            all.drain(..all.len() - MOST);
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// Hooks whose failure stops what git was doing. The others only warn.
const STOPPING: [&str; 6] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "pre-merge-commit",
    "pre-push",
    "reference-transaction",
];

/// A hook may print anything, so git's own trace is what says one of them failed. A hook that runs
/// git writes to the same trace, under a session id nested in this one's.
fn refused_by(trace: &str) -> Option<String> {
    let mut hooks = std::collections::HashMap::new();
    let mut refused = None;
    for event in trace.lines() {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(event) else {
            continue;
        };
        if event["sid"].as_str().is_none_or(|sid| sid.contains('/')) {
            continue;
        }
        let id = event["child_id"].as_i64();
        match event["event"].as_str() {
            Some("child_start") if event["child_class"] == "hook" => {
                hooks.insert(id, event["hook_name"].as_str().unwrap_or_default().to_string());
            }
            Some("child_exit") if event["code"].as_i64() != Some(0) => {
                refused = hooks
                    .remove(&id)
                    .filter(|h| STOPPING.contains(&h.as_str()))
                    .or(refused);
            }
            _ => {}
        }
    }
    refused
}
