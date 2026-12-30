//! docs/37 §8: which sessions have a pull request's branch checked out.

use super::{Desk, pull};
use kampr_mesh::Outgoing;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) {
    let ran = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=Tester"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git");
    assert!(
        ran.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

impl Desk {
    fn checkout(&self, name: &str, remote: &str, branch: &str) -> PathBuf {
        let dir = self.peer.at(name);
        std::fs::create_dir(&dir).expect("a directory");
        let dir = dir.canonicalize().expect("a real path");
        git(&dir, &["init", "-q", "-b", branch]);
        git(&dir, &["remote", "add", "origin", remote]);
        dir
    }

    async fn session(&mut self, dir: &Path) -> String {
        let dir = dir.display().to_string();
        let op = json!({ "op": "native.create", "node": self.herd.peer_id(), "args": ["cat"], "cwd": dir });
        let ack = self.client.manage(op).await;
        let id = ack["id"].as_str().unwrap_or_else(|| panic!("{ack}")).to_string();
        self.client.pane(&id, |pane| pane["cwd"] == dir.as_str()).await;
        id
    }

    async fn asks(&mut self, dirs: Value) -> Value {
        let op = json!({ "op": "git.where", "node": self.herd.peer_id(), "args": dirs });
        self.client.manage(op).await
    }
}

fn on(number: u64, from: &str, branch: &str) -> Value {
    let mut pull = pull(number, "sam", json!([]));
    pull["headRefName"] = json!(branch);
    pull["headRepository"] = json!({ "nameWithOwner": from });
    pull
}

fn panes(pulls: &Value) -> Vec<(u64, Value)> {
    let rows = pulls["prs"].as_array().expect("rows").iter();
    let mut rows: Vec<(u64, Value)> = rows
        .map(|row| (row["number"].as_u64().expect("a number"), row["panes"].clone()))
        .collect();
    rows.sort_by_key(|(number, _)| *number);
    rows
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_names_the_sessions_that_have_its_branch_checked_out() {
    let mut desk = Desk::start().await;
    let own = desk.checkout("own", "git@github.com:work/klaxon.git", "feat");
    let fork = desk.checkout("fork", "https://github.com/sam/klaxon", "fix");
    let main = desk.checkout("main", "git@github.com:Work/klaxon.git", "main");
    std::fs::create_dir(own.join("src")).expect("a directory");
    let a = desk.session(&own).await;
    let b = desk.session(&own.join("src")).await;
    let c = desk.session(&fork).await;
    desk.session(&main).await;
    desk.peer.finds(
        "direct",
        3,
        &[
            on(1, "Work/klaxon", "feat"),
            on(2, "sam/klaxon", "fix"),
            on(3, "Work/klaxon", "fix"),
        ],
    );
    let mut both = [a, b];
    both.sort();
    let wanted = [(1, json!(both)), (2, json!([c])), (3, Value::Null)];
    assert_eq!(panes(&desk.list(None).await), wanted);
    let asked = std::fs::read_to_string(desk.peer.at("bodies")).expect("what was asked");
    let searches = asked.lines().filter(|body| body.contains("search("));
    assert!(
        searches.clone().count() > 0
            && searches
                .clone()
                .all(|body| body.contains("headRepository{nameWithOwner}")),
        "{asked}"
    );

    git(&own, &["symbolic-ref", "HEAD", "refs/heads/elsewhere"]);
    assert_eq!(
        panes(&desk.list(None).await),
        wanted,
        "asked no more than every half minute"
    );
}

/// A link that never carries `git.where`, as to a machine that has gone to sleep.
struct Mute<O>(O);

impl<O: Outgoing> Outgoing for Mute<O> {
    async fn send(&mut self, text: String) -> bool {
        text.contains("git.where") || self.0.send(text).await
    }

    async fn close(&mut self) {
        self.0.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_does_not_say_holds_the_list_up_once_and_not_for_long() {
    let mut desk = Desk::start_over(Mute).await;
    let own = desk.checkout("own", "git@github.com:Work/klaxon.git", "feat");
    desk.session(&own).await;
    desk.peer.finds("direct", 1, &[on(1, "Work/klaxon", "feat")]);
    for (what, within) in [("waited for", 3500), ("not asked again", 1000)] {
        let began = Instant::now();
        assert_eq!(panes(&desk.list(None).await), [(1, Value::Null)], "{what}");
        let took = began.elapsed();
        assert!(took < Duration::from_millis(within), "{what}: {took:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_says_what_is_checked_out_in_the_directories_it_is_asked_about() {
    let mut desk = Desk::start().await;
    let own = desk.checkout(
        "own",
        "https://dana:ghp_secret@github.com/Work/klaxon.git",
        "feat",
    );
    std::fs::create_dir(own.join("src")).expect("a directory");
    let several = desk.checkout("several", "https://github.com/Work/klaxon", "feat");
    git(
        &several,
        &["remote", "add", "fork", "ssh://git@github.com/sam/klaxon.git"],
    );
    git(&several, &["config", "branch.feat.remote", "fork"]);
    let bare = desk.checkout("addressed", "https://github.com/Work/klaxon", "feat");
    git(
        &bare,
        &["config", "branch.feat.remote", "https://github.com/mo/klaxon.git"],
    );
    let detached = desk.checkout("detached", "/srv/klaxon.git", "feat");
    git(&detached, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(&detached, &["checkout", "-q", "--detach"]);
    // Git waits for ever on a config that is a pipe nobody writes to.
    let stuck = desk.checkout("stuck", "https://github.com/Work/klaxon", "feat");
    git(&stuck, &["config", "include.path", "pipe"]);
    let made = Command::new("mkfifo").arg(stuck.join(".git/pipe")).status();
    assert!(made.expect("mkfifo").success());

    let text = |dir: &Path| dir.display().to_string();
    let (src, plain) = (own.join("src"), desk.peer.at(""));
    let began = Instant::now();
    let ack = desk
        .asks(json!([
            text(&stuck),
            text(&own),
            text(&src),
            text(&several),
            text(&bare),
            text(&detached),
            text(&plain),
            "/no/such",
            "src"
        ]))
        .await;
    assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    let mut said = ack["where"].as_array().unwrap_or_else(|| panic!("{ack}")).clone();
    said.sort_by_key(|place| place["dir"].as_str().map(str::to_string));
    let place = |dir: &Path, root: &Path, repo: &str| json!({ "dir": text(dir), "root": text(root), "repo": repo, "branch": "feat" });
    assert_eq!(
        said,
        [
            place(&bare, &bare, "github.com/mo/klaxon"),
            json!({ "dir": text(&detached), "root": text(&detached) }),
            place(&own, &own, "github.com/Work/klaxon"),
            place(&src, &own, "github.com/Work/klaxon"),
            place(&several, &several, "github.com/sam/klaxon"),
        ],
        "{ack}"
    );
    for dirs in [json!([]), json!(vec!["/"; 201])] {
        assert_eq!(desk.asks(dirs).await["code"], "bad_request");
    }
}
