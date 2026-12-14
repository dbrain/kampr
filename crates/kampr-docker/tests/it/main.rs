//! Against the machine's own Docker daemon, with throwaway `kt-*` containers. Skipped where there
//! is no daemon or no `nats:2.15.2-alpine` to make them from.

use kampr_core::wire::ContainerEntry;
use kampr_docker::{Client, Directory, Journal};
use kampr_testkit::docker::Container;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

mod pull;
mod shell;

const SOON: Duration = Duration::from_secs(30);

fn available() -> bool {
    kampr_docker::socket::resolve("", std::env::var("DOCKER_HOST").ok().as_deref()).exists()
        && kampr_testkit::docker::available()
}

fn follow(journal: &Path) -> Arc<Directory> {
    let socket = kampr_docker::socket::resolve("", std::env::var("DOCKER_HOST").ok().as_deref());
    Directory::follow(Client::new(socket), Journal::open(journal), false)
}

async fn until(directory: &Directory, name: &str, want: impl Fn(&ContainerEntry) -> bool) -> ContainerEntry {
    let mut revision = directory.subscribe();
    let deadline = tokio::time::Instant::now() + SOON;
    loop {
        let found = directory.containers().into_iter().find(|c| c.name == name);
        if let Some(found) = found.filter(|c| want(c)) {
            return found;
        }
        let last = directory.containers().into_iter().find(|c| c.name == name);
        assert!(
            tokio::time::Instant::now() < deadline,
            "{name} never as wanted: {last:?}"
        );
        let _ = tokio::time::timeout(Duration::from_millis(500), revision.changed()).await;
    }
}

#[tokio::test]
async fn a_crash_loop_is_journalled_and_counted() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let directory = follow(&dir.path().join("events.jsonl"));
    until_up(&directory).await;
    let looping = Container::run(&["--restart", "on-failure:3", "--", "exit 3"]);
    let entry = until(&directory, &looping.0, |c| c.crashes >= 4 && c.state == "exited").await;
    assert_eq!(entry.restarts, 3);
    assert_eq!(entry.exit_code, Some(3));
    let last = entry.last_crash.expect("a last crash");
    assert_eq!((last.exit_code, last.oom), (3, false));
    let journal = std::fs::read_to_string(dir.path().join("events.jsonl")).unwrap();
    let dies = journal
        .lines()
        .filter(|l| l.contains(&looping.0) && l.contains("\"action\":\"die\""))
        .count();
    assert_eq!(dies, 4, "{journal}");
}

#[tokio::test]
async fn an_oom_kill_says_so() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let directory = follow(&dir.path().join("events.jsonl"));
    until_up(&directory).await;
    // The daemon's own OOM detection misses some kills under load (measured once in eight: an
    // exit 137 with no `oom` event and no OOMKilled, and no later event to make a follower re-read
    // it) — a race in the daemon, not in what the node reports, so the kill is retried. An attempt
    // the daemon *does* report as an OOM must be one the node reports as one, at once.
    for _ in 0..4 {
        let oom = Container::run(&["-m", "16m", "--", r#"x=a; while true; do x="$x$x"; done"#]);
        let entry = until(&directory, &oom.0, |c| c.last_crash.is_some()).await;
        assert_eq!(
            entry.exit_code,
            Some(137),
            "the 16m container was not killed: {entry:?}"
        );
        if entry.oom {
            assert_eq!(
                entry.last_crash.as_ref().map(|c| (c.exit_code, c.oom)),
                Some((137, true))
            );
            return;
        }
        let daemon_said_oom = directory
            .events_of(&entry.id, 32)
            .iter()
            .any(|e| e.action == "oom");
        assert!(
            !daemon_said_oom,
            "the daemon journalled an OOM and the node did not say so: {entry:?}"
        );
    }
    panic!("the daemon never reported an OOM in four 16m kills");
}

/// A listing can show a container running before the event stream has journalled its start.
async fn until_journalled(directory: &Directory, id: &str) {
    let deadline = tokio::time::Instant::now() + SOON;
    while directory.events_of(id, 1).is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{id}'s start was never journalled"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_node_that_was_away_reads_what_it_missed_from_where_it_stopped() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let first = follow(&path);
    until_up(&first).await;
    let marker = Container::run(&["--", "sleep 600"]);
    let entry = until(&first, &marker.0, |c| c.state == "running").await;
    until_journalled(&first, &entry.id).await;
    drop(first);

    let missed = Container::run(&["--", "exit 5"]);
    wait_exited(&missed).await;
    let second = follow(&path);
    let entry = until(&second, &missed.0, |c| c.last_crash.is_some()).await;
    assert_eq!(entry.last_crash.unwrap().exit_code, 5);
}

#[tokio::test]
async fn a_detail_reads_logs_stats_env_and_the_journal() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let directory = follow(&dir.path().join("events.jsonl"));
    until_up(&directory).await;
    let running = Container::run(&[
        "-e",
        "KT_SEEN=yes",
        "--",
        "echo hello-kt; echo oops >&2; sleep 600",
    ]);
    let entry = until(&directory, &running.0, |c| c.state == "running").await;
    until_journalled(&directory, &entry.id).await;
    let detail = kampr_docker::detail(&directory, &entry.id, None).await.unwrap();
    assert_eq!(detail["name"], running.0.as_str());
    assert!(
        detail["env"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e == "KT_SEEN=yes"),
        "{detail}"
    );
    let lines: Vec<(String, String)> = detail["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["stream"].as_str().unwrap().into(),
                l["line"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert!(lines.contains(&("stdout".into(), "hello-kt".into())), "{lines:?}");
    assert!(lines.contains(&("stderr".into(), "oops".into())), "{lines:?}");
    assert!(detail["stats"]["mem_used"].as_u64().unwrap() > 0, "{detail}");
    assert!(detail["stats"]["pids"].as_u64().unwrap() >= 1, "{detail}");
    assert_eq!(
        detail["events"].as_array().unwrap().last().unwrap()["action"],
        "start"
    );
}

/// A sheet asks every three seconds, and each whole answer is 200 log lines, the environment and
/// the mounts again: after the first it gets what moved, and what it holds stays exactly what a
/// whole answer would say.
#[tokio::test]
async fn a_detail_asked_with_a_cursor_carries_only_what_moved() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let directory = follow(&dir.path().join("events.jsonl"));
    until_up(&directory).await;
    let counting = Container::run(&[
        "-e",
        "KT_SEEN=yes",
        "--",
        "i=0; while [ $i -lt 40 ]; do echo line-$i; echo err-$i >&2; i=$((i+1)); sleep 0.05; done; sleep 600",
    ]);
    let entry = until(&directory, &counting.0, |c| c.state == "running").await;
    let ask = |since: Option<String>| {
        let (directory, id) = (directory.clone(), entry.id.clone());
        async move {
            kampr_docker::detail(&directory, &id, since.as_deref())
                .await
                .unwrap()
        }
    };
    let mut held = ask(None).await;
    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let delta = ask(held["cursor"].as_str().map(str::to_string)).await;
        assert_eq!(delta["delta"], true, "{delta}");
        assert!(
            delta.get("env").is_none() && delta.get("mounts").is_none(),
            "unchanged and sent again: {delta}"
        );
        assert!(delta["stats"]["pids"].as_u64().is_some(), "{delta}");
        held = kampr_core::docker_detail::merge(Some(&held), &delta).expect("follows from what is held");
    }
    let quiet = ask(held["cursor"].as_str().map(str::to_string)).await;
    assert!(
        quiet["logs"].as_array().is_none_or(Vec::is_empty),
        "nothing was logged since: {quiet}"
    );
    let whole = ask(None).await;
    let lines = |d: &serde_json::Value| -> Vec<(String, String)> {
        d["logs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l["stream"].to_string(), l["line"].to_string()))
            .collect()
    };
    assert_eq!(lines(&held).len(), 80, "{held}");
    assert_eq!(lines(&held), lines(&whole));
    assert_eq!(held["env"], whole["env"]);
}

/// Nobody asks after the first: what a sheet holds moves when the container does, and a container
/// that does nothing sends nothing.
#[tokio::test]
async fn a_followed_container_pushes_what_moved_and_nothing_while_it_is_still() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let directory = follow(&dir.path().join("events.jsonl"));
    until_up(&directory).await;
    let counting = Container::run(&[
        "--",
        "sleep 1; i=0; while [ $i -lt 20 ]; do echo line-$i; i=$((i+1)); sleep 0.1; done; sleep 2; exit 3",
    ]);
    let entry = until(&directory, &counting.0, |c| c.state == "running").await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let followed = tokio::spawn(kampr_docker::follow::follow(
        directory.clone(),
        entry.id.clone(),
        tx,
    ));
    let mut held = tokio::time::timeout(SOON, rx.recv())
        .await
        .unwrap()
        .expect("the whole first");
    assert!(held.get("delta").is_none(), "{held}");
    let deadline = tokio::time::Instant::now() + SOON;
    // Its exit, then what the journal makes of it (`crashes`, `last_crash`), each pushed as it
    // lands; once those are in, a stopped container has nothing more to say.
    while held["state"] != "exited" || held["last_crash"].is_null() {
        let next = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("pushed")
            .expect("open");
        held = kampr_core::docker_detail::merge(Some(&held), &next).expect("each delta follows the last");
    }
    let lines: Vec<&str> = held["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["line"].as_str().unwrap())
        .collect();
    let want: Vec<String> = (0..20).map(|n| format!("line-{n}")).collect();
    assert_eq!(lines, want, "{held}");
    assert_eq!(held["exit_code"], 3, "{held}");
    let quiet = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
    assert!(quiet.is_err(), "a stopped container pushed {quiet:?}");
    followed.abort();
}

/// Docker's events wake every follower, and one about another container is not news to this one.
#[tokio::test]
async fn a_stopped_container_pushes_nothing_when_another_one_moves() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let directory = follow(&dir.path().join("events.jsonl"));
    until_up(&directory).await;
    let done = Container::run(&["--", "echo done; exit 0"]);
    let entry = until(&directory, &done.0, |c| c.state == "exited").await;
    let deadline = tokio::time::Instant::now() + SOON;
    while !directory
        .events_of(&entry.id, 10)
        .iter()
        .any(|e| e.action == "die")
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "its die was never journalled"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let followed = tokio::spawn(kampr_docker::follow::follow(
        directory.clone(),
        entry.id.clone(),
        tx,
    ));
    tokio::time::timeout(SOON, rx.recv())
        .await
        .unwrap()
        .expect("the whole first");
    let revision = *directory.subscribe().borrow();
    let other = Container::run(&["--", "sleep 600"]);
    until(&directory, &other.0, |c| c.state == "running").await;
    assert_ne!(
        *directory.subscribe().borrow(),
        revision,
        "the other container never moved the directory"
    );
    let pushed = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
    assert!(
        pushed.is_err(),
        "another container's start was pushed as this one's: {pushed:?}"
    );
    followed.abort();
}

#[tokio::test]
async fn a_socket_nobody_answers_is_an_empty_list_and_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let journal = || Journal::open(&dir.path().join("events.jsonl"));
    let missing = dir.path().join("no-docker.sock");
    let optional = Directory::follow(Client::new(&missing), journal(), false);
    let required = Directory::follow(Client::new(&missing), journal(), true);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(optional.reported(), None);
    assert_eq!(required.reported(), Some(false));
    assert!(required.containers().is_empty());
}

async fn until_up(directory: &Directory) {
    let deadline = tokio::time::Instant::now() + SOON;
    while directory.reported() != Some(true) {
        assert!(tokio::time::Instant::now() < deadline, "docker never answered");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_exited(container: &Container) {
    let deadline = tokio::time::Instant::now() + SOON;
    while container.status() != "exited" {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{} never exited",
            container.0
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
