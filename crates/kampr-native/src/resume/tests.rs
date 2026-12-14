use super::store::{Owner, Store};
use super::{Mode, Resume, stores_for};
use kampr_core::resume::Command;
use std::collections::HashSet;
use std::sync::{Arc, Barrier};
use std::time::Duration;

#[test]
fn nothing_is_stored_for_root_and_everything_for_anyone_else() {
    for (uid, stored) in [(0, false), (1, true), (1000, true), (65534, true)] {
        assert_eq!(
            stores_for(rustix::process::Uid::from_raw(uid)),
            stored,
            "uid {uid}"
        );
    }
}

fn owner(pid: u32) -> Owner {
    Owner {
        pid,
        start: None,
        time: 1,
        command: Command {
            argv: vec!["true".into()],
            cwd: None,
        },
        at: 1,
        tried: false,
        kampr: false,
    }
}

// Each taker opens its own store, as `kampr attach --restored` in another process does.
#[test]
fn a_record_raced_for_by_separate_stores_is_taken_once() {
    for round in 0..40 {
        let dir = tempfile::tempdir().unwrap();
        let resume = Resume {
            mode: Mode::Ask,
            shells: false,
            dir: dir.path().to_path_buf(),
        };
        Store::new(resume.dir.clone())
            .update("abc", |file| {
                file.offset = 1;
                file.owners = vec![owner(7), owner(8)];
            })
            .unwrap();
        let takers = 8;
        let gate = Arc::new(Barrier::new(takers));
        let taken = (0..takers)
            .map(|_| {
                let (resume, gate) = (resume.clone(), gate.clone());
                std::thread::spawn(move || {
                    gate.wait();
                    super::take(&resume, &HashSet::new(), "abc/7").is_some()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|&t| t)
            .count();
        assert_eq!(taken, 1, "round {round}: one record was launched {taken} times");
        let left = Store::new(resume.dir.clone()).read("abc");
        assert_eq!(
            left.owners.iter().map(|o| o.pid).collect::<Vec<_>>(),
            [8],
            "round {round}: the other owner was lost"
        );
    }
}

#[cfg(target_os = "linux")]
fn resume_wakes() -> u64 {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.starts_with("kampr-resume-"))
        })
        .filter_map(|t| std::fs::read_to_string(t.path().join("status")).ok())
        .flat_map(|s| {
            s.lines()
                .filter(|l| l.starts_with("voluntary_ctxt_switches"))
                .filter_map(|l| l.split_whitespace().last()?.parse::<u64>().ok())
                .collect::<Vec<_>>()
        })
        .sum()
}

// Every Claude a node keeps a record for has one of these for as long as it runs, which is days.
// Reads this process's own threads, which is one test's alone under nextest.
#[cfg(target_os = "linux")]
#[test]
fn a_running_owner_is_waited_on_rather_than_polled() {
    use kampr_proc::Table as _;
    let dir = tempfile::tempdir().unwrap();
    let session = kampr_keep::SessionDir::at(dir.path().join("01wakeswakeswakeswakeswake"));
    std::fs::create_dir_all(session.path()).unwrap();
    let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let pid = child.id();
    let start = kampr_proc::here().start(pid).map(|s| s.token);
    let (ended, done) = std::sync::mpsc::channel();
    super::watch::watch(
        Store::new(dir.path().join("records")),
        session,
        pid,
        start,
        || false,
        move || {
            let _ = ended.send(());
        },
    );
    std::thread::sleep(Duration::from_millis(300));
    let before = resume_wakes();
    std::thread::sleep(Duration::from_secs(3));
    let woke = resume_wakes() - before;
    child.kill().unwrap();
    child.wait().unwrap();
    done.recv_timeout(Duration::from_secs(10))
        .expect("the owner's end was never noticed");
    // A poll every 500 ms is six; one is a loaded machine reaching the first wait late.
    assert!(
        woke <= 1,
        "the watcher woke {woke} times in three seconds of a running owner"
    );
}
