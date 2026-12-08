//! The waiting rung where the kernel does not say which call a process is parked in: macOS keeps
//! no wait message where user space can read it (#721), and `/usr/bin/sample`, run as the job's
//! own user, names the function each thread is blocked in (#722).
//!
//! `sample` names the function and not the descriptor, so a process counts only when its fd 0 is
//! the run's own pty — the same pipeline guard as Linux's rung, from libproc rather than `/proc`.

use crate::waiting::Waiting;
use kampr_keep::ProcState;

/// The read family as libSystem exports it; `fgets` and Python's `input()` end in
/// `__read_nocancel` (#722's fixtures).
const READS: &[&str] = &[
    "read",
    "read$NOCANCEL",
    "__read_nocancel",
    "readv",
    "readv$NOCANCEL",
    "__readv_nocancel",
    "pread",
    "pread$NOCANCEL",
    "__pread_nocancel",
];

/// Whether any thread in a `sample` report is parked in a read: the "Sort by top of stack"
/// section lists each distinct top frame once.
pub(crate) fn parked_in_read(report: &str) -> bool {
    report
        .lines()
        .skip_while(|line| !line.starts_with("Sort by top of stack"))
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| line.split_whitespace().next())
        .any(|top| READS.contains(&top))
}

/// `sample` takes about a second a process, so this is asked only once a run has gone quiet.
pub(crate) fn waiting(state: &ProcState, sample: impl Fn(u32) -> Option<String> + Sync) -> Waiting {
    let Some(tty) = state.tty.as_deref() else {
        return Waiting::Unknown;
    };
    let reading: Vec<u32> = state
        .procs
        .iter()
        .filter(|p| p.fd0.as_deref() == Some(tty))
        .map(|p| p.pid)
        .collect();
    let reports: Vec<Option<String>> = std::thread::scope(|scope| {
        let sample = &sample;
        let threads: Vec<_> = reading
            .iter()
            .map(|pid| scope.spawn(move || sample(*pid)))
            .collect();
        threads.into_iter().map(|t| t.join().ok().flatten()).collect()
    });
    match reports.iter().flatten().collect::<Vec<_>>() {
        read if read.iter().any(|r| parked_in_read(r)) => Waiting::Waiting,
        read if read.is_empty() => Waiting::Unknown,
        _ => Waiting::Busy,
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn sample(pid: u32) -> Option<String> {
    let out = std::process::Command::new("/usr/bin/sample")
        .args([&pid.to_string(), "1", "10", "-mayDie", "-file", "/dev/stdout"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn sample(_pid: u32) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use kampr_keep::Proc;

    const CAT: &str = include_str!("../tests/fixtures/sample-cat.txt");
    const SLEEP: &str = include_str!("../tests/fixtures/sample-sleep.txt");
    const PYTHON: &str = include_str!("../tests/fixtures/sample-python-input.txt");

    #[test]
    fn a_read_on_any_thread_is_parked_and_a_sleep_is_not() {
        assert!(parked_in_read(CAT));
        assert!(
            parked_in_read(PYTHON),
            "fgets ends in __read_nocancel beside a thread in select"
        );
        assert!(!parked_in_read(SLEEP));
        assert!(!parked_in_read(""));
    }

    fn proc(pid: u32, fd0: &str) -> Proc {
        Proc {
            pid,
            children: Vec::new(),
            stat: None,
            syscall: None,
            wchan: None,
            fd0: Some(fd0.into()),
        }
    }

    fn state(procs: Vec<Proc>) -> ProcState {
        ProcState {
            tty: Some("/dev/ttys004".into()),
            procs,
        }
    }

    #[test]
    fn only_a_process_reading_the_runs_own_pty_is_sampled() {
        let reports = |pid: u32| match pid {
            1 => Some(SLEEP.to_string()),
            2 => Some(CAT.to_string()),
            _ => None,
        };
        let shell_and_reader = state(vec![proc(1, "/dev/ttys004"), proc(2, "/dev/ttys004")]);
        assert_eq!(waiting(&shell_and_reader, reports), Waiting::Waiting);

        let reader_on_a_pipe = state(vec![proc(1, "/dev/ttys004"), proc(2, "pipe:[7]")]);
        assert_eq!(waiting(&reader_on_a_pipe, reports), Waiting::Busy);
    }

    #[test]
    fn nothing_sampled_is_unknown_rather_than_busy() {
        let refused = state(vec![proc(1, "/dev/ttys004")]);
        assert_eq!(waiting(&refused, |_| None), Waiting::Unknown);
        let no_tty = ProcState {
            tty: None,
            procs: vec![proc(2, "/dev/ttys004")],
        };
        assert_eq!(waiting(&no_tty, |_| Some(CAT.to_string())), Waiting::Unknown);
    }
}
