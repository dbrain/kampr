//! Worktree ops over a git that takes as long as a test wants it to, on this node and through a hub.

use super::structure::{git, repo_at};
use super::*;
use crate::paste_mesh::Fixture;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering};

/// Holds every git run in a repository for as long as it is shut: its config includes a FIFO, whose
/// open waits for a writer.
struct Gate {
    fifo: PathBuf,
    open: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl Gate {
    fn on(repo: &Path) -> Self {
        let fifo = repo.join(".git/gate");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.expect("mkfifo").success());
        let config = repo.join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str(&format!("[include]\n\tpath = {}\n", fifo.display()));
        std::fs::write(&config, text).unwrap();
        let gate = Self {
            fifo,
            open: Arc::default(),
            done: Arc::default(),
        };
        let (fifo, open, done) = (gate.fifo.clone(), gate.open.clone(), gate.done.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                if open.load(Ordering::Relaxed) {
                    let writer = std::fs::OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&fifo);
                    drop(writer);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        gate
    }

    fn set(&self, open: bool) {
        self.open.store(open, Ordering::Relaxed);
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        // A git left blocked would hold the runtime open past a failed assertion.
        if std::thread::panicking() {
            self.set(true);
            std::thread::sleep(Duration::from_secs(1));
        }
        self.done.store(true, Ordering::Relaxed);
    }
}

struct Trees {
    repo: PathBuf,
    spare: PathBuf,
    old: PathBuf,
    gate: Gate,
    _dir: tempfile::TempDir,
}

impl Trees {
    fn new() -> Self {
        let dir = Harness::home();
        let repo = dir.path().join("repo");
        repo_at(&repo);
        let tree = |name: &str| {
            let path = dir.path().join(name);
            git(
                &repo,
                &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()],
            );
            path
        };
        let (spare, old) = (tree("spare"), tree("old"));
        let gate = Gate::on(&repo);
        Self {
            repo,
            spare,
            old,
            gate,
            _dir: dir,
        }
    }
}

/// The socket is read, and the pane typed into, for as long as git has not answered.
async fn served_while_git_waits(client: &mut Client, node: &str, pane: &str) {
    let trees = Trees::new();
    for (n, op) in [
        json!({ "op": "worktree.list", "cwd": trees.repo }),
        json!({ "op": "worktree.create", "cwd": trees.repo, "branch": "made", "args": ["cat"] }),
        json!({ "op": "worktree.open", "path": trees.spare, "args": ["cat"] }),
        json!({ "op": "worktree.remove", "path": trees.old }),
    ]
    .into_iter()
    .enumerate()
    {
        let mut op = op;
        op["t"] = json!("manage");
        op["node"] = json!(node);
        op["rid"] = json!(format!("slow-{n}"));
        trees.gate.set(false);
        client.send(op.clone()).await;
        client.send(json!({ "t": "ping", "n": n })).await;
        assert_eq!(client.reply("pong").await["n"], n, "{op}");
        client
            .send(json!({ "t": "input", "pane": pane, "text": format!("KEY{n}\n") }))
            .await;
        client.shows(pane, &format!("KEY{n}")).await;
        assert!(
            !client.others.iter().any(|v| v["t"] == "managed"),
            "{op} was not held: {:?}",
            client.others
        );
        trees.gate.set(true);
        let ack = client.reply("managed").await;
        assert_eq!(
            (&ack["ok"], &ack["op"], &ack["rid"]),
            (&json!(true), &op["op"], &op["rid"]),
            "{ack}"
        );
    }
    assert!(!trees.old.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_op_leaves_the_socket_read_while_git_works() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let pane = client
        .create(&["sh", "-c", "stty -echo; echo READY; exec cat"], json!({}))
        .await;
    client.watch(&pane, false).await;
    client.shows(&pane, "READY").await;
    served_while_git_waits(&mut client, NODE, &pane).await;
}

/// The hub's socket with the peer and the client's with the hub both: the peer answers the hub's
/// keepalive on the one, and a person types on the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_op_on_a_peer_leaves_both_sockets_read_while_git_works() {
    let mut f = Fixture::start().await;
    let pane = f.pane().await;
    let peer = f.herd.peer_id();
    served_while_git_waits(&mut f.client, &peer, &pane).await;
}

/// Each checkout's `git status` runs beside the others': the hook each runs waits to meet another.
#[tokio::test(flavor = "multi_thread")]
async fn the_worktrees_of_a_list_are_read_side_by_side() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::start().await;
    let repo = h.work().join("repo");
    repo_at(&repo);
    for name in ["a", "b", "c"] {
        let path = h.work().join(name);
        git(
            &repo,
            &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()],
        );
    }
    let (inside, met) = (h.work().join("inside"), h.work().join("met"));
    std::fs::create_dir(&inside).unwrap();
    let hook = h.work().join("hook");
    let script = format!(
        "#!/bin/sh\ntouch {0}/$$\nn=0\nwhile [ $n -lt 20 ]; do\n[ $(ls {0} | wc -l) -gt 1 ] && {{ touch {1}; break; }}\nn=$((n+1)); sleep 0.1\ndone\nsleep 0.3\nrm {0}/$$\nprintf '/\\0'\n",
        inside.display(),
        met.display()
    );
    std::fs::write(&hook, script).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&repo, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
    let mut client = h.client().await;
    let ack = client
        .manage(json!({ "op": "worktree.list", "node": NODE, "cwd": repo }))
        .await;
    assert_eq!(ack["worktrees"].as_array().map(Vec::len), Some(4), "{ack}");
    let order: Vec<_> = ack["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["path"].as_str().unwrap().rsplit('/').next().unwrap())
        .collect();
    assert_eq!(order, ["repo", "a", "b", "c"]);
    assert!(met.exists(), "one status was run at a time");
}
