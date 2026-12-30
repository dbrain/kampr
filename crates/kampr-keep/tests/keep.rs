mod common;

use common::{COUNTER, Live, contains, count, proc_alive, root, sh, until};
use kampr_keep::{
    Host, How, Launch, Mode, PipeDir, PipeRead, Replay, SEGMENT, SeqReader, Size, SizedReader, borrow,
    claim_size, close, list, register_host, segments, write,
};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(10);

#[test]
fn exit_json_records_how_the_child_ended() {
    let root = root();
    for (script, code, signal) in [
        ("exit 0", Some(0), None),
        ("exit 3", Some(3), None),
        ("kill -TERM $$", None, Some(15)),
    ] {
        let live = Live::spawn(root.path(), sh(script), Launch::Detached);
        let exit = live.exit(SOON);
        assert_eq!((exit.code, exit.signal), (code, signal), "{script}");
        assert!(!exit.status_lost, "{script}");
        // exit.json is written before the socket is taken down (launch relies on that order).
        let keeper = live.keeper_pid();
        assert!(
            until(SOON, || !proc_alive(keeper)),
            "{script}: the keeper never ended"
        );
        assert!(!live.session.path().join("ctl.sock").exists(), "{script}");
        assert!(!live.session.alive(), "{script}");
    }
}

#[test]
fn the_log_keeps_every_byte_at_its_absolute_offset_across_rollover_and_the_cap() {
    let root = root();
    let mut spec = sh("stty -opost; seq 1 700000");
    spec.log_cap = Some(2 * SEGMENT);
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    assert_eq!(live.exit(SOON).code, Some(0));

    let expected: Vec<u8> = (1..=700000).flat_map(|n| format!("{n}\n").into_bytes()).collect();
    let dir = live.session.path();
    let offsets = segments(dir).expect("segments");
    assert!(offsets.iter().all(|o| o % SEGMENT == 0), "{offsets:?}");
    assert!(offsets.len() <= 3, "the cap kept {offsets:?}");

    let reader = SizedReader::at(dir, 0).expect("reader");
    assert_eq!(reader.end().expect("end"), expected.len() as u64);
    let oldest = reader.start().expect("start");
    assert_eq!(oldest, offsets[0]);
    assert!(oldest > 0, "nothing was deleted past the cap");
    assert!(expected.len() as u64 - oldest <= 2 * SEGMENT);

    let (start, bytes) = live.log();
    assert_eq!(start, oldest, "a reader at 0 is told where the log now starts");
    assert_eq!(bytes, expected[oldest as usize..]);

    for at in [
        oldest - 1,
        oldest,
        oldest + SEGMENT - 3,
        expected.len() as u64 - 1,
    ] {
        let mut reader = SizedReader::at(dir, at).expect("reader");
        let mut buf = vec![0u8; 8];
        let mut got = Vec::new();
        let mut truncated = None;
        while got.len() < 6 {
            match reader.read(&mut buf).expect("read") {
                Replay::Data(n) => got.extend_from_slice(&buf[..n]),
                Replay::Truncated { oldest, .. } => truncated = Some(oldest),
                Replay::Resize(_) => {}
                Replay::CaughtUp => break,
            }
        }
        let from = truncated.unwrap_or(at) as usize;
        assert_eq!(truncated.is_some(), at < oldest, "at {at}");
        let want = &expected[from..(from + 6).min(expected.len())];
        assert_eq!(&got[..want.len()], want, "at {at}");
    }
}

#[test]
fn a_borrowed_master_types_into_the_child_and_its_echo_lands_in_the_log() {
    let root = root();
    let live = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    let master = borrow(&live.session).expect("borrow");
    rustix::io::write(&master, b"kampr-hello\n").expect("write");
    let log = live.wait_for_log("kampr-hello\r\nkampr-hello\r\n", SOON);
    assert!(contains(&log, b"kampr-hello"));
}

#[test]
fn a_resize_reaches_the_child_and_names_its_holder() {
    let root = root();
    let mut spec = sh("stty size; while read l; do stty size; done");
    spec.cols = 90;
    spec.rows = 30;
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    live.wait_for_log("30 90", SOON);
    assert_eq!(
        live.session.size(),
        Some(Size {
            cols: 90,
            rows: 30,
            holder: "spawn".into()
        })
    );

    let master = borrow(&live.session).expect("borrow");
    claim_size(&live.session, 100, 40, "phone:test").expect("claim");
    rustix::io::write(&master, b"\n").expect("write");
    live.wait_for_log("40 100", SOON);
    assert_eq!(live.session.size().expect("size").holder, "phone:test");
}

#[test]
fn close_hangs_the_session_up() {
    let root = root();
    let live = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    assert!(live.session.alive());
    close(&live.session).expect("close");
    let exit = live.exit(SOON);
    assert_eq!((exit.code, exit.signal), (None, Some(libc::SIGHUP)));
    assert!(!proc_alive(live.child()));
    close(&live.session).expect("closing an ended session is not an error");
}

#[test]
fn the_child_gets_its_session_id_and_none_of_herdrs_variables() {
    let root = root();
    let mut spec = sh("stty -opost; env; echo END");
    spec.env.push(("HERDR_PANE_ID".into(), "w1:p1".into()));
    spec.env.push(("KAMPR_TEST_KEPT".into(), "yes".into()));
    spec.env.push(("TERM".into(), "dumb".into()));
    let id = spec.id.clone();
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    live.exit(SOON);
    let env = String::from_utf8(live.log().1).expect("utf8");
    let lines: Vec<&str> = env.lines().collect();
    for want in [
        format!("KAMPR_SESSION_ID={id}"),
        "TERM=xterm-256color".into(),
        "COLORTERM=truecolor".into(),
        "KAMPR_TEST_KEPT=yes".into(),
    ] {
        assert!(lines.contains(&want.as_str()), "{want} missing from {env}");
    }
    for gone in ["HERDR_", "KAMPR_KEEP_HANDOVER", "NOTIFY_SOCKET", "TERM=dumb"] {
        assert!(!lines.iter().any(|l| l.starts_with(gone)), "{gone} leaked: {env}");
    }
}

/// The environment is a spawn's input and nothing else reads it, so it is on disk only until the
/// child has it: a token exported in the shell that ran `kampr new` is not kept in `spec.json`.
#[test]
fn the_environment_reaches_the_child_and_is_not_left_on_disk() {
    let root = root();
    let mut spec = sh(r#"stty -opost; echo "GOT=$KAMPR_TEST_SECRET"; exec cat"#);
    spec.env.push(("KAMPR_TEST_SECRET".into(), "hunter2-kept".into()));
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    live.wait_for_log("GOT=hunter2-kept", SOON);
    let written = std::fs::read_to_string(live.session.path().join("spec.json")).expect("spec.json");
    assert!(!written.contains("hunter2"), "{written}");
    assert!(live.session.spec().expect("a spec").env.is_empty(), "{written}");
    kampr_keep::close(&live.session).expect("close");
    live.exit(SOON);
}

// A Mac's /tmp sweep took spec.json from a session three days old, and the next update's re-exec ended
// the shell over it.
#[test]
fn a_re_execd_keeper_whose_spec_was_swept_keeps_its_child() {
    for pipe in [false, true] {
        let root = root();
        let mut spec = sh("echo READY; exec cat");
        spec.mode = if pipe { Mode::Pipe } else { Mode::Pty };
        spec.cwd = Some(root.path().to_string_lossy().into_owned());
        let live = Live::spawn(root.path(), spec.clone(), Launch::Detached);
        let (keeper, child) = (live.keeper_pid(), live.child());
        live.wait_for_log("READY", SOON);
        std::fs::remove_file(live.session.path().join("spec.json")).expect("sweep");

        unsafe { libc::kill(keeper as i32, libc::SIGUSR1) };
        assert!(
            until(SOON, || live
                .session
                .keeper()
                .is_some_and(|k| k.how == How::ReExec)),
            "pipe {pipe}: no re-exec: {:?}",
            std::fs::read_to_string(live.session.path().join("keeper.err"))
        );
        assert_eq!((live.keeper_pid(), live.child()), (keeper, child));
        assert!(live.session.alive(), "pipe {pipe}");
        let written = live.session.spec().expect("spec.json is written again");
        assert_eq!((written.id, written.mode), (spec.id, spec.mode));
        assert_eq!(written.argv, ["cat"], "pipe {pipe}: what the child runs now");
        kampr_keep::close(&live.session).expect("close");
        live.exit(SOON);
    }
}

// A sweep that took the spec of a session that then ended left a directory nothing listed or removed.
#[test]
fn what_is_left_of_a_swept_session_is_an_orphan_once_it_has_ended() {
    let root = root();
    let live = Live::spawn(root.path(), sh("echo READY; exec cat"), Launch::Detached);
    live.wait_for_log("READY", SOON);
    let orphans = |idle| kampr_keep::orphans(root.path(), idle).expect("orphans").len();
    std::fs::remove_file(live.session.path().join("spec.json")).expect("sweep");
    assert_eq!(orphans(Duration::ZERO), 0, "still running");

    kampr_keep::close(&live.session).expect("close");
    live.exit(SOON);
    assert!(list(root.path()).expect("list").is_empty());
    assert_eq!(orphans(Duration::from_secs(3600)), 0, "only just ended");
    assert_eq!(orphans(Duration::ZERO), 1);
}

// What the first start of a release that left /tmp does to a Mac's open shells (kampr-keep/src/boot.rs).
#[test]
fn a_session_whose_root_moved_behind_a_link_goes_on_under_both_paths() {
    let at = root();
    let (old, new) = (at.path().join("old"), at.path().join("new"));
    kampr_keep::make_private_dir(&old).expect("root");
    let live = Live::spawn(&old, sh("echo READY; exec cat"), Launch::Detached);
    live.wait_for_log("READY", SOON);
    std::fs::rename(&old, &new).expect("move");
    std::os::unix::fs::symlink(&new, &old).expect("link");

    let moved = list(&new).expect("list").remove(0);
    let (keeper, child) = (live.keeper_pid(), live.child());
    for how in [How::Spawn, How::ReExec] {
        assert!(
            until(SOON, || moved.keeper().is_some_and(|k| k.how == how)),
            "{how:?}"
        );
        assert!(
            until(SOON, || borrow(&moved).is_ok() && borrow(&live.session).is_ok()),
            "{how:?}"
        );
        unsafe { libc::kill(keeper as i32, libc::SIGUSR1) };
    }
    assert_eq!(
        (live.keeper_pid(), moved.keeper().expect("keeper").child),
        (keeper, child)
    );
    close(&moved).expect("close");
    live.exit(SOON);
}

#[test]
fn usr1_re_execs_the_keeper_with_the_same_child_and_no_lost_bytes() {
    let root = root();
    let mut spec = sh(COUNTER);
    spec.log_cap = Some(1 << 30);
    spec.cwd = Some(root.path().join(&spec.id).to_string_lossy().into_owned());
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    let (keeper, child) = (live.keeper_pid(), live.child());
    live.wait_for_log("SEQ 1000\n", SOON);

    for round in 1..=3 {
        let before = live.log().1.len();
        unsafe { libc::kill(keeper as i32, libc::SIGUSR1) };
        assert!(
            until(SOON, || live.log().1.len() > before + 100_000),
            "round {round}: output stopped"
        );
        let info = live.session.keeper().expect("keeper.json");
        assert_eq!((info.how, info.keeper, info.child), (How::ReExec, keeper, child));
    }
    borrow(&live.session).expect("the re-exec'd keeper answers ctl.sock");
    assert!(!live.session.path().join("hup").exists(), "the child was hung up");

    close(&live.session).expect("close");
    live.exit(SOON);
    let counted = count(&live.log().1);
    assert_eq!(
        counted.gaps, 0,
        "{} lines, last {:?}",
        counted.lines, counted.last
    );
    assert!(counted.lines > 30_000, "{} lines", counted.lines);
}

// `/proc/<pid>/syscall` has no macOS counterpart, and nor yet does the rest of the tree.
#[cfg(target_os = "linux")]
#[test]
fn state_reads_the_childs_proc_files_as_its_ancestor() {
    let root = root();
    let live = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    let child = live.child();
    let mut got = None;
    assert!(
        until(SOON, || {
            got = kampr_keep::state(&live.session).ok();
            // A shell that has not yet become `cat` makes the same call.
            got.as_ref().and_then(|s| s.procs.first()).is_some_and(|p| {
                p.stat.as_deref().is_some_and(|s| s.contains("(cat)"))
                    && p.syscall
                        .as_deref()
                        .is_some_and(|s| s.split(' ').nth(1) == Some("0x0"))
            })
        }),
        "{got:?}"
    );
    let got = got.expect("state");
    let me = &got.procs[0];
    assert_eq!(me.pid, child);
    assert_eq!(me.fd0, got.tty);
    assert!(got.tty.as_deref().is_some_and(|t| t.starts_with("/dev/pts/")));
}

#[test]
fn hosts_are_listed_while_registered_and_a_dead_ones_file_is_ignored() {
    let root = root();
    let live = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    let host = |pid| Host {
        pid,
        herdr_pane: Some("w1:p2".into()),
        herdr_socket: None,
        cols: 80,
        rows: 24,
        answers_from: Some(0),
    };
    let mut guard = register_host(&live.session, host(std::process::id())).expect("register");
    let _stale = register_host(&live.session, host(i32::MAX as u32)).expect("register stale");
    assert_eq!(live.session.hosts(), vec![host(std::process::id())]);
    guard.update(120, 50).expect("update");
    assert_eq!(live.session.hosts()[0].cols, 120);
    let path = guard.path().to_path_buf();
    drop(guard);
    assert!(!path.exists());
    assert!(live.session.hosts().is_empty());
}

/// A host answers the queries that end past the log's end at the moment it registered and none
/// before, so a question the program asked before anybody attached stays the node's (docs/17 §4).
#[test]
fn a_host_takes_the_questions_asked_after_it_registered_and_not_before() {
    let root = root();
    let live = Live::spawn(root.path(), sh("printf abc; exec cat"), Launch::Detached);
    assert!(until(SOON, || live.log().1 == b"abc"));
    let guard = register_host(
        &live.session,
        Host {
            pid: std::process::id(),
            herdr_pane: None,
            herdr_socket: None,
            cols: 80,
            rows: 24,
            answers_from: None,
        },
    )
    .expect("register");
    assert_eq!(guard.host().answers_from, Some(3));
    let settled = live.session.hosts_settled().expect("hosts");
    assert_eq!(settled, vec![guard.host().clone()]);
    assert!(!settled[0].covers(3), "a query that ended before it registered");
    assert!(settled[0].covers(4));
    let legacy = Host {
        answers_from: None,
        ..settled[0].clone()
    };
    assert!(
        legacy.covers(0),
        "an attach older than the field answers everything"
    );
}

#[test]
fn a_reader_waits_for_output_and_times_out_when_there_is_none() {
    let root = root();
    let live = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    let mut reader = SizedReader::at(live.session.path(), 0).expect("reader");
    let t = std::time::Instant::now();
    assert!(!reader.wait(Duration::from_millis(300)).expect("wait"));
    assert!(t.elapsed() >= Duration::from_millis(250));

    let master = borrow(&live.session).expect("borrow");
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        rustix::io::write(&master, b"x\n").expect("write");
    });
    let t = std::time::Instant::now();
    assert!(reader.wait(SOON).expect("wait"));
    assert!(t.elapsed() < Duration::from_secs(5));
    writer.join().expect("writer");
}

#[test]
fn list_finds_every_session_under_the_root() {
    let root = root();
    let a = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    let b = Live::spawn(root.path(), sh("exit 0"), Launch::Detached);
    b.exit(SOON);
    let found = list(root.path()).expect("list");
    let mut want = vec![a.session.id().to_string(), b.session.id().to_string()];
    want.sort();
    assert_eq!(found.iter().map(|s| s.id().to_string()).collect::<Vec<_>>(), want);
    let alive = |id: &str| found.iter().find(|s| s.id() == id).map(|s| s.alive());
    assert_eq!(alive(a.session.id()), Some(true));
    assert_eq!(alive(b.session.id()), Some(false));
}

#[test]
fn a_command_that_cannot_start_fails_the_spawn_and_leaves_no_directory() {
    let root = root();
    let mut spec = sh("");
    spec.argv = vec!["/nonexistent/kampr-keep-test".into()];
    let path = root.path().join(&spec.id);
    let err = kampr_keep::spawn(
        root.path(),
        spec,
        Launch::Detached,
        std::path::Path::new(common::EXE),
    )
    .expect_err("spawn of a missing command");
    assert!(format!("{err:#}").contains("nonexistent"), "{err:#}");
    assert!(!path.exists());
}

#[test]
fn a_root_another_uid_could_replace_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let base = root();
    let open = base.path().join("open");
    std::fs::create_dir(&open).expect("open dir");
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).expect("chmod");
    let inside = open.join("s");
    let spawned = kampr_keep::spawn(
        &inside,
        sh("exec cat"),
        Launch::Detached,
        std::path::Path::new(common::EXE),
    );
    assert!(spawned.is_err(), "spawned under a world-writable parent");
    assert!(list(&inside).is_err(), "listed under a world-writable parent");

    let sticky = base.path().join("sticky");
    std::fs::create_dir(&sticky).expect("sticky dir");
    std::fs::set_permissions(&sticky, std::fs::Permissions::from_mode(0o1777)).expect("chmod");
    let live = Live::spawn(&sticky.join("s"), sh("exec cat"), Launch::Detached);
    assert!(live.session.alive());

    let link = base.path().join("link");
    std::os::unix::fs::symlink(sticky.join("s"), &link).expect("symlink");
    assert!(list(&link).is_err(), "followed a symlinked root");
}

/// The launch learns of a keeper that died before answering when it dies, not when the wait for its
/// answer runs out.
#[test]
fn a_keeper_that_dies_before_answering_fails_its_launch_at_once() {
    let root = root();
    let started = std::time::Instant::now();
    let err = kampr_keep::spawn(
        root.path(),
        sh("exec cat"),
        Launch::Detached,
        std::path::Path::new("/bin/false"),
    )
    .expect_err("a keeper that never answered");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "took {:?}: {err:#}",
        started.elapsed()
    );
}

/// A resize drains the master before it journals, so output that arrived in the same wake as the
/// request is gone by the time the loop would read it; reading it after the request blocked the
/// keeper on an empty master, and no request was answered until the program wrote again.
#[test]
fn output_and_a_resize_arriving_together_leave_the_keeper_answering() {
    let root = root();
    let live = Live::spawn(root.path(), sh("exec cat"), Launch::Detached);
    let master = borrow(&live.session).expect("borrow");
    let keeper = live.keeper_pid() as i32;
    unsafe { libc::kill(keeper, libc::SIGSTOP) };
    let stopped = || {
        std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &keeper.to_string()])
            .output()
            .is_ok_and(|out| out.stdout.trim_ascii_start().starts_with(b"T"))
    };
    assert!(until(SOON, stopped), "the keeper never stopped");
    rustix::io::write(&master, b"x\n").expect("write");
    std::thread::sleep(Duration::from_millis(200));
    let resize = std::thread::spawn({
        let session = live.session.clone();
        move || claim_size(&session, 100, 30, "together")
    });
    std::thread::sleep(Duration::from_millis(200));
    unsafe { libc::kill(keeper, libc::SIGCONT) };
    resize.join().expect("resize thread").expect("resize");

    let asked = std::time::Instant::now();
    kampr_keep::state(&live.session).expect("the keeper answered");
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "answered after {:?}",
        asked.elapsed()
    );
}

/// A command that is over before its keeper answers is still a launch that worked: the keeper
/// takes its socket down only once `exit.json` says how the command ended.
#[test]
fn a_command_over_before_its_keeper_answers_is_still_launched() {
    let root = root();
    // macOS fails a pty open now and then with ENXIO when many keepers start at once, which is
    // not the race this is about.
    let threads = if cfg!(target_os = "macos") { 4 } else { 16 };
    let launches: Vec<_> = (0..threads)
        .map(|_| {
            let root = root.path().to_path_buf();
            std::thread::spawn(move || {
                (0..50)
                    .filter_map(|_| {
                        kampr_keep::spawn(
                            &root,
                            sh("exit 3"),
                            Launch::Detached,
                            std::path::Path::new(common::EXE),
                        )
                        .err()
                        .map(|e| format!("{e:#}"))
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let failed: Vec<String> = launches
        .into_iter()
        .flat_map(|l| l.join().expect("launcher"))
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} failed: {:?}",
        failed.len(),
        threads * 50,
        failed.first()
    );
}

fn next_entry(reader: &mut SeqReader, within: Duration) -> Option<(u64, PipeDir, String)> {
    let deadline = Instant::now() + within;
    loop {
        match reader.read().expect("reading the pipe log") {
            PipeRead::Entry(entry) => {
                return Some((entry.seq, entry.dir, entry.line));
            }
            PipeRead::Truncated { .. } => {}
            PipeRead::CaughtUp => {
                if !reader
                    .wait(Duration::from_millis(20))
                    .expect("waiting on the pipe log")
                    && Instant::now() >= deadline
                {
                    return None;
                }
            }
        }
    }
}

fn entry_named(reader: &mut SeqReader, needle: &str, within: Duration) -> Option<(u64, PipeDir, String)> {
    let deadline = Instant::now() + within;
    while let Some(entry) = next_entry(reader, deadline.saturating_duration_since(Instant::now())) {
        if entry.2.contains(needle) {
            return Some(entry);
        }
    }
    None
}

/// A line-speaking child: it starts a turn, stands a permission request, and finishes the turn
/// once the request is answered. It speaks only on its pipes, so it is a stand-in for a
/// stream-json agent with no network.
const FAKE_TURN: &str = r#"
read message
printf 'turn:started %s\n' "$message"
printf 'request:may I proceed\n'
read answer
printf 'turn:answered %s\n' "$answer"
printf 'turn:done\n'
"#;

/// The node that reads the log goes down mid-turn, with a permission request standing, and comes
/// back to that same request and to the rest of the turn: the keeper, and the log it drains the
/// child into, are not the node's, so nothing the turn said is lost to the restart.
#[test]
fn a_node_restarting_mid_turn_comes_back_to_the_standing_request_and_the_rest_of_the_turn() {
    let root = root();
    let mut spec = sh(FAKE_TURN);
    spec.mode = Mode::Pipe;
    let live = Live::spawn(root.path(), spec, Launch::Detached);

    let mut reader = SeqReader::at(live.session.path(), 0).expect("a reader from the start");
    write(&live.session, "hello").expect("the first line to the child");
    let (request_seq, request_dir, request) =
        entry_named(&mut reader, "request:may I proceed", SOON).expect("the standing request");
    assert_eq!(request_dir, PipeDir::Out);

    drop(reader);
    let mut reader = SeqReader::at(live.session.path(), request_seq).expect("the restarted node");
    let (same_seq, same_dir, same) = next_entry(&mut reader, SOON).expect("the request comes back");
    assert_eq!((same_seq, same_dir, same), (request_seq, request_dir, request));

    write(&live.session, "yes").expect("the answer to the standing request");
    let mut rest = Vec::new();
    while let Some((_, _, line)) = next_entry(&mut reader, SOON) {
        rest.push(line.clone());
        if line == "turn:done" {
            break;
        }
    }
    assert!(
        rest.iter().any(|l| l == "turn:answered yes"),
        "the rest of the turn is gone: {rest:?}"
    );

    close(&live.session).expect("close");
    live.exit(SOON);
    let (start, log) = live.log();
    assert!(start == 0, "the small log was trimmed: {start}");
    assert!(contains(&log, b"turn:done"));
}

/// A USR1 re-exec of a pipe-mode keeper hands the child and the log back to the new image (v2
/// handover, two fds from the fd store), and a node re-opening from a standing request's seq
/// comes back to that same request and the rest of the turn.
#[test]
fn a_pipe_keeper_re_execd_on_usr1_comes_back_to_the_standing_request() {
    let root = root();
    let mut spec = sh(FAKE_TURN);
    spec.mode = Mode::Pipe;
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    let (keeper, child) = (live.keeper_pid(), live.child());

    let mut reader = SeqReader::at(live.session.path(), 0).expect("a reader from the start");
    write(&live.session, "hello").expect("the first line to the child");
    let (request_seq, request_dir, request) =
        entry_named(&mut reader, "request:may I proceed", SOON).expect("the standing request");
    assert_eq!(request_dir, PipeDir::Out);
    drop(reader);

    unsafe { libc::kill(keeper as i32, libc::SIGUSR1) };
    assert!(
        until(SOON, || live
            .session
            .keeper()
            .is_some_and(|k| k.how == How::ReExec)),
        "the keeper never re-exec'd: {:?}",
        live.session.keeper()
    );
    let info = live.session.keeper().expect("keeper.json");
    assert_eq!(
        (info.keeper, info.child),
        (keeper, child),
        "the child changed across the re-exec"
    );

    let mut reader = SeqReader::at(live.session.path(), request_seq).expect("the restarted node");
    let (same_seq, same_dir, same) = next_entry(&mut reader, SOON).expect("the request comes back");
    assert_eq!((same_seq, same_dir, same), (request_seq, request_dir, request));

    write(&live.session, "yes").expect("the answer to the standing request");
    let mut rest = Vec::new();
    while let Some((_, _, line)) = next_entry(&mut reader, SOON) {
        rest.push(line.clone());
        if line == "turn:done" {
            break;
        }
    }
    assert!(
        rest.iter().any(|l| l == "turn:answered yes"),
        "the rest of the turn is gone: {rest:?}"
    );

    close(&live.session).expect("close");
    live.exit(SOON);
}

#[test]
fn an_overlong_write_is_refused_and_never_reaches_the_child() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let root = root();
    let mut spec = sh("read l; echo \"GOT:$l\"; exec cat");
    spec.mode = Mode::Pipe;
    let live = Live::spawn(root.path(), spec, Launch::Detached);

    // Straight at the socket, past any client cap: the keeper must refuse, not ack.
    let mut stream = UnixStream::connect(live.session.path().join("ctl.sock")).expect("connect");
    // Before the write: macOS refuses setsockopt (EINVAL) on a socket the keeper has hung up.
    stream.set_read_timeout(Some(SOON)).expect("timeout");
    let long = format!("write {}\n", "x".repeat(64 * 1024 + 100));
    // macOS's small socket buffer lets the keeper refuse and hang up before the whole line is
    // written, so the write may end in EPIPE (Linux) or ENOTCONN (macOS) with the refusal already
    // waiting to be read.
    if let Err(e) = stream.write_all(long.as_bytes()) {
        assert!(
            matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::NotConnected
            ),
            "send the overlong request: {e}"
        );
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).expect("a reply");
    assert!(
        reply.starts_with("error"),
        "an overlong write was not refused: {reply:?}"
    );

    close(&live.session).expect("close");
    live.exit(SOON);
    let (_, log) = live.log();
    assert!(!contains(&log, b"GOT:"), "the truncated line reached the child");
}

#[test]
fn the_client_refuses_an_overlong_write() {
    let root = root();
    let mut spec = sh("exec cat");
    spec.mode = Mode::Pipe;
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    let long = "x".repeat(64 * 1024 + 1);
    let err = write(&live.session, &long).expect_err("an overlong line is refused");
    assert!(
        err.to_string().contains("a written line is too long"),
        "the client's own cap did not fire: {err}"
    );
    close(&live.session).expect("close");
    live.exit(SOON);
}

#[test]
fn a_write_to_a_program_that_is_talking_lets_it_finish() {
    let root = root();
    let mut spec = sh("sleep 0.5; head -c 400000 /dev/zero | tr '\\0' x; echo; exec cat");
    spec.mode = Mode::Pipe;
    let live = Live::spawn(root.path(), spec, Launch::Detached);
    // More than a pipe holds, so the last of them waits on a program that has not begun to read.
    for part in ["a", "b", "c"] {
        write(&live.session, &part.repeat(60_000)).expect("a line taken while it talks");
    }
    close(&live.session).expect("close");
    live.exit(SOON);
}

#[test]
fn a_write_at_the_server_boundary_round_trips() {
    let root = root();
    let mut spec = sh("exec cat");
    spec.mode = Mode::Pipe;
    let live = Live::spawn(root.path(), spec, Launch::Detached);

    // The server reads at most 64 KiB of "write <line>\n", so the client's payload cap is that
    // minus the framing: the at-cap line earns the server's own ack, one past it the client's.
    let max = 64 * 1024 - "write \n".len();
    write(&live.session, &"x".repeat(max)).expect("the server acks a line at the boundary");
    let err = write(&live.session, &"x".repeat(max + 1)).expect_err("one past the boundary is refused");
    assert!(
        err.to_string().contains("a written line is too long"),
        "the client's cap did not guard the boundary: {err}"
    );

    close(&live.session).expect("close");
    live.exit(SOON);
}
