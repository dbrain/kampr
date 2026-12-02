//! Machines a node runs over ssh (docs/15 "A machine reached over ssh"), seen from a hub two hops up.
//! The ssh is a script that runs the rest of its argv through a shell, as sshd does, in a home of
//! its own; what it runs is the real `kampr hosted`.

mod sshd;

use crate::adopted::{grandchild_config, link, reset_where, settles};
use crate::attachment::Harness;
use crate::native::Client;
use crate::streaming;
use kampr_auth::Role;
use kampr_core::wire::NodeEntry;
use kampr_node::Config;
use kampr_node::config::ssh::{self as entries, SshHost};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio_tungstenite::tungstenite;

const FAKE: &str = r#"#!/bin/sh
while [ "$1" != "--" ]; do shift; done
shift
target=$1
shift
echo "$target" >> ROOT/calls
case $target in
auth@*) echo "$target: Permission denied (publickey)." >&2; exit 255 ;;
key@*) echo "Host key verification failed." >&2; exit 255 ;;
old@*) echo "error: unrecognized subcommand 'hosted'" >&2; exit 2 ;;
slow@*)
  [ "$(grep -c '^slow@' ROOT/calls)" -eq 5 ] && sleep 10.5
  echo "ssh: connect to host slow port 22: Connection timed out" >&2
  exit 255 ;;
esac
host=${target#*@}
home=ROOT/$host
echo $$ > "$home/ssh.pid"
printf 'welcome to %s' "$target"
run=
[ "$host" = dropped ] && run="exec "
set -- env -i HOME="$home" PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$home/run" KAMPR_KEEP_LAUNCH=detached \
  KAMPR_LINGER_DIR="$home/linger" KAMPR_LOG=debug sh -c "$run$*"
[ "$host" = frozen ] || exec "$@"
mkfifo "$home/in.$$" "$home/out.$$"
sleep 60 <>"$home/in.$$" >/dev/null 2>&1 &
sleep 60 <>"$home/out.$$" >/dev/null 2>&1 &
exec 3<&0
cat <&3 >"$home/in.$$" &
echo $! >> "$home/ssh.pid"
cat "$home/out.$$" &
echo $! >> "$home/ssh.pid"
"$@" <"$home/in.$$" >"$home/out.$$" 3<&-
"#;

struct Far {
    top: streaming::Client,
    middle: Harness,
    root: tempfile::TempDir,
}

impl Drop for Far {
    fn drop(&mut self) {
        for home in std::fs::read_dir(self.root.path()).expect("the root").flatten() {
            kampr_testkit::stop_keepers(&home.path().join("native"));
        }
    }
}

impl Far {
    async fn start() -> Self {
        let top = streaming::Client::start_with(|config| config.mesh.accept = true).await;
        let middle = Harness::start().await;
        link(&top.h.node, &top.h.origin, &middle.node).await;
        let root = tempfile::Builder::new()
            .prefix("ksh")
            .tempdir_in("/tmp")
            .expect("a root");
        let script = FAKE.replace("ROOT", &root.path().display().to_string());
        std::fs::write(root.path().join("ssh"), script).expect("a fake ssh");
        std::fs::set_permissions(root.path().join("ssh"), std::fs::Permissions::from_mode(0o755))
            .expect("+x");
        Self { top, middle, root }
    }

    /// The machine's home, with a config of its own whose node is not running.
    fn machine(&self, host: &str, tweak: impl FnOnce(&mut Config)) -> PathBuf {
        let home = self.root.path().join(host);
        std::fs::create_dir_all(home.join("run")).expect("a home");
        grandchild_config(&home);
        let mut config = Config::load(&home.join("config")).expect("the config");
        tweak(&mut config);
        config.save(&home.join(".config/kampr")).expect("its own config");
        home
    }

    fn entry(&self, name: &str, target: &str) -> SshHost {
        SshHost {
            program: self.root.path().join("ssh").display().to_string(),
            path: kampr_testkit::kampr().display().to_string(),
            ..SshHost::new(name, target)
        }
    }

    fn calls(&self, target: &str) -> usize {
        std::fs::read_to_string(self.root.path().join("calls"))
            .map_or(0, |calls| calls.lines().filter(|l| *l == target).count())
    }

    fn add(&self, host: &SshHost) {
        entries::add(Path::new(&self.middle.node.config.config_dir), host).expect("added");
    }

    fn id(&self, name: &str) -> String {
        format!("{}-c-ssh-{name}", self.middle.node.node_id())
    }

    fn at_top(&self, name: &str) -> Option<NodeEntry> {
        self.top.h.node.herd().node(&self.id(name)).cloned()
    }

    async fn reachable(&self, name: &str, want: bool) {
        settles(&format!("{name} reachable: {want}"), || {
            self.at_top(name).is_some_and(|n| n.is_reachable() == want)
        })
        .await;
    }

    async fn client(&self) -> Client {
        let token = self.top.h.token_for(Role::Full).await;
        let url = self.top.h.origin.replacen("http", "ws", 1) + "/ws";
        let mut request = tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            format!("kampr.token.{token}").parse().unwrap(),
        );
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("a websocket");
        Client::over(socket, token)
    }
}

fn hosted_pid(home: &Path) -> i64 {
    let held = std::fs::read(home.join(".local/state/kampr/hosted/hosted.lock")).unwrap_or_default();
    serde_json::from_slice::<serde_json::Value>(&held)
        .ok()
        .and_then(|held| held["pid"].as_i64())
        .unwrap_or(0)
}

/// A dropped link, seen from this side: the ssh process is gone.
fn drop_ssh(home: &Path) {
    // Anywhere else `sh -c` stands between the fake ssh and kampr, and dash (Ubuntu's /bin/sh) forks
    // rather than execs it, so the kill misses the process holding the link.
    let host = home.file_name().and_then(|h| h.to_str());
    assert!(
        matches!(host, Some("dropped" | "frozen")),
        "{host:?} is not a machine whose link a kill drops"
    );
    let pids = std::fs::read_to_string(home.join("ssh.pid")).expect("the ssh's pids");
    for pid in pids.lines() {
        unsafe { libc::kill(pid.parse().expect("a pid"), libc::SIGKILL) };
    }
}

/// Who a hook that names no socket reaches on the machine.
async fn hooked_pid(home: &Path) -> i64 {
    match tokio::net::UnixStream::connect(home.join("run/kampr/hooks.sock")).await {
        Ok(stream) => stream.peer_cred().ok().and_then(|c| c.pid()).unwrap_or(0).into(),
        Err(_) => 0,
    }
}

async fn hooks_reach(home: &Path, pid: i64) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let reached = hooked_pid(home).await;
        if reached == pid {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "a hook reaches {reached}, not {pid}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

async fn a_session_outlives_the_link(host: &str) {
    let far = Far::start().await;
    let home = far.machine(host, |_| {});
    let own = std::fs::read(home.join(".config/kampr/config.toml")).expect("its config");
    far.add(&far.entry("box", &format!("dan@{host}")));
    far.reachable("box", true).await;
    let entry = far.at_top("box").expect("the machine");
    assert_eq!(
        entry.parent.as_deref(),
        Some(far.middle.node.node_id()),
        "{entry:?}"
    );
    assert_eq!(
        (entry.via.as_deref(), entry.name.as_str()),
        (Some("ssh"), "box"),
        "{entry:?}"
    );

    let mut client = far.client().await;
    client
        .send(json!({
            "t": "manage", "op": "native.create", "node": far.id("box"),
            "args": ["sh", "-c", "exec cat"], "cols": 80, "rows": 24,
        }))
        .await;
    let ack = client.reply("managed").await;
    assert_eq!(ack["ok"], true, "{ack}");
    let pane = ack["id"].as_str().expect("a pane").to_string();
    client.pane(&pane, |_| true).await;
    client.send(json!({ "t": "watch", "pane": pane })).await;
    reset_where(&mut client, &pane, |_| true).await;
    client
        .send(json!({ "t": "input", "pane": pane, "text": "before the drop\r" }))
        .await;
    client.shows(&pane, "before the drop").await;

    let was = hosted_pid(&home);
    drop_ssh(&home);
    settles("a hosted node in place of the last", || {
        ![0, was].contains(&hosted_pid(&home))
    })
    .await;
    far.reachable("box", true).await;
    hooks_reach(&home, hosted_pid(&home)).await;
    let mut again = far.client().await;
    again.pane(&pane, |_| true).await;
    again.send(json!({ "t": "watch", "pane": pane })).await;
    again.shows(&pane, "before the drop").await;
    again
        .send(json!({ "t": "input", "pane": pane, "text": "after it\r" }))
        .await;
    again.shows(&pane, "after it").await;

    assert_eq!(
        std::fs::read(home.join(".config/kampr/config.toml")).expect("its config"),
        own,
        "the machine's own config was written to"
    );
    assert!(
        !home.join(".config/kampr/node.key").exists(),
        "its own key was made"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_over_ssh_is_a_child_whose_sessions_outlive_the_link() {
    a_session_outlives_the_link("dropped").await;
}

/// The network went away and sshd has not noticed: the last child still holds the machine.
#[tokio::test(flavor = "multi_thread")]
async fn a_child_left_behind_by_a_frozen_link_makes_way_for_the_next() {
    a_session_outlives_the_link("frozen").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_cannot_be_run_is_listed_with_why_all_the_way_up() {
    let far = Far::start().await;
    for (name, target, path, why) in [
        ("auth", "auth@auth", None, "auth@auth refused the login"),
        (
            "key",
            "key@key",
            None,
            "the host key of key@key is not known here",
        ),
        ("old", "old@old", None, "kampr on old@old is too old"),
        (
            "missing",
            "dan@missing",
            Some("/nowhere/kampr"),
            "there is no kampr at \"/nowhere/kampr\" on dan@missing",
        ),
        (
            "silent",
            "dan@silent",
            Some("true"),
            "the command ended before kampr answered",
        ),
    ] {
        far.machine(name, |_| {});
        let mut host = far.entry(name, target);
        host.path = path.map(str::to_string).unwrap_or(host.path);
        far.add(&host);
        settles(&format!("{name} saying {why:?}"), || {
            far.at_top(name).is_some_and(|n| {
                !n.is_reachable()
                    && n.parent.as_deref() == Some(far.middle.node.node_id())
                    && n.via.as_deref() == Some("ssh")
                    && n.detail.as_deref().is_some_and(|d| d.contains(why))
            })
        })
        .await;
    }
    let calls = std::fs::read_to_string(far.root.path().join("calls")).expect("the calls");
    for target in ["auth@auth", "key@key", "dan@missing"] {
        let asked = calls.lines().filter(|l| *l == target).count();
        assert_eq!(asked, 1, "{target} was asked again at once:\n{calls}");
    }
    let mut client = far.client().await;
    client
        .send(json!({ "t": "manage", "op": "native.create", "node": far.id("auth"), "cols": 80, "rows": 24 }))
        .await;
    let ack = client.reply("managed").await;
    assert_eq!(ack["ok"], false, "{ack}");
    assert!(ack["message"].to_string().contains("refused the login"), "{ack}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_whose_own_node_is_running_is_left_to_it() {
    let far = Far::start().await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("a port")
        .local_addr()
        .expect("an address")
        .port();
    let home = far.machine("served", |config| {
        config.node_name = "workshop".into();
        config.server.bind = format!("127.0.0.1:{port}");
        config.mesh.accept = false;
    });
    far.add(&far.entry("box", "dan@served"));
    far.reachable("box", true).await;
    hooks_reach(&home, hosted_pid(&home)).await;

    let mut service = tokio::process::Command::new(kampr_testkit::kampr())
        .arg("serve")
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("KAMPR_KEEP_LAUNCH", "detached")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("its own node");
    let why = "already runs its own kampr node, workshop. Join that one instead";
    settles("the machine's own node standing", || {
        far.at_top("box")
            .is_some_and(|n| !n.is_reachable() && n.detail.as_deref().is_some_and(|d| d.contains(why)))
    })
    .await;
    assert!(
        service.try_wait().expect("a status").is_none(),
        "its own node ended"
    );
    hooks_reach(&home, service.id().expect("its pid").into()).await;

    service.kill().await.expect("its own node stopped");
    let dir = PathBuf::from(&far.middle.node.config.config_dir);
    assert!(entries::remove(&dir, "box").expect("removed"));
    settles("the machine gone from the top", || far.at_top("box").is_none()).await;
    far.add(&far.entry("box", "dan@served"));
    far.reachable("box", true).await;
    hooks_reach(&home, hosted_pid(&home)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_machine_stays_cut_off_until_it_is_removed_and_added_again() {
    let far = Far::start().await;
    far.machine("cut", |_| {});
    far.add(&far.entry("box", "dan@cut"));
    far.reachable("box", true).await;
    let store = far.middle.node.auth.store();
    let state = far.middle.node.state_dir.clone();
    let dir = PathBuf::from(&far.middle.node.config.config_dir);

    for by_command in [true, false] {
        let pubkey = kampr_auth::NodeIdentity::load(&kampr_node::ssh::key(&state, "box"))
            .unwrap()
            .unwrap()
            .public_hex();
        store
            .mesh()
            .revoke(&pubkey, kampr_auth::now())
            .await
            .expect("revoked");
        settles("the machine said to be revoked", || {
            far.at_top("box").is_some_and(|n| {
                !n.is_reachable()
                    && n.detail
                        .as_deref()
                        .is_some_and(|d| d.contains("revoked here") && d.contains("kampr ssh remove box"))
            })
        })
        .await;
        let asked = far.calls("dan@cut");
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        assert_eq!(far.calls("dan@cut"), asked, "it was asked again");
        let row = store.mesh().node(&pubkey).await.unwrap().expect("its row");
        assert!(!row.active(), "{row:?}");

        if by_command {
            let removed = tokio::process::Command::new(kampr_testkit::kampr())
                .args(["ssh", "remove", "box", "--config-dir"])
                .arg(&dir)
                .arg("--state-dir")
                .arg(&state)
                .output()
                .await
                .expect("kampr ssh remove");
            assert!(removed.status.success(), "{removed:?}");
        } else {
            assert!(entries::remove(&dir, "box").expect("removed"));
            settles("the machine gone from the top", || far.at_top("box").is_none()).await;
        }
        far.add(&far.entry("box", "dan@cut"));
        far.reachable("box", true).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_forgotten_in_the_store_stays_out_across_a_changed_entry_and_a_restart() {
    let far = Far::start().await;
    far.machine("lost", |_| {});
    far.add(&far.entry("box", "dan@lost"));
    far.reachable("box", true).await;
    let node = &far.middle.node;
    let store = node.auth.store();
    let pubkey = kampr_auth::NodeIdentity::load(&kampr_node::ssh::key(&node.state_dir, "box"))
        .unwrap()
        .unwrap()
        .public_hex();
    store
        .mesh()
        .forget(&pubkey, kampr_auth::now())
        .await
        .expect("the store")
        .expect("a row");
    let says = |herd: &kampr_node::Node| {
        herd.herd().node(&far.id("box")).is_some_and(|n| {
            !n.is_reachable()
                && n.detail
                    .as_deref()
                    .is_some_and(|d| d.contains("forgotten here") && d.contains("kampr ssh add dan@lost"))
        })
    };
    settles("the machine said to be forgotten", || says(node)).await;
    let asked = far.calls("dan@lost");

    let dir = PathBuf::from(&node.config.config_dir);
    let link = far.root.path().join("ssh-too");
    std::os::unix::fs::symlink(far.root.path().join("ssh"), &link).expect("another name for it");
    let path = Config::path(&dir);
    let text = std::fs::read_to_string(&path).expect("the config");
    let was = far.entry("box", "dan@lost").program;
    std::fs::write(&path, text.replace(&was, &link.display().to_string())).expect("a changed entry");
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    settles("the changed entry's machine said to be forgotten", || says(node)).await;

    node.shutdown();
    let config = Config::load(&dir).expect("the config");
    let again = kampr_node::Node::start(config, &node.state_dir)
        .await
        .expect("the node again");
    settles("the machine still forgotten after a restart", || says(&again)).await;
    assert_eq!(far.calls("dan@lost"), asked, "it was asked again");
    assert!(store.mesh().node(&pubkey).await.unwrap().is_none());
    again.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn kampr_mesh_forget_lets_a_machine_go_for_good_and_says_how_to_bring_it_back() {
    let far = Far::start().await;
    let home = far.machine("let-go", |_| {});
    far.add(&far.entry("box", "dan@let-go"));
    far.reachable("box", true).await;
    let node = &far.middle.node;
    let dir = PathBuf::from(&node.config.config_dir);
    let kampr = |args: &[&str]| {
        let mut command = tokio::process::Command::new(kampr_testkit::kampr());
        command.args(args).arg("--config-dir").arg(&dir);
        command.arg("--state-dir").arg(&node.state_dir);
        command
    };
    let forgot = kampr(&["mesh", "forget", "box"])
        .output()
        .await
        .expect("kampr mesh forget");
    let said = String::from_utf8_lossy(&forgot.stdout).to_string();
    assert!(forgot.status.success(), "{forgot:?}");
    let back = said
        .lines()
        .find_map(|l| l.trim().strip_prefix("kampr "))
        .unwrap_or_else(|| panic!("no way back:\n{said}"))
        .to_string();
    settles("the machine gone from the top", || far.at_top("box").is_none()).await;
    let pid = hosted_pid(&home);
    settles("its child ended", || unsafe { libc::kill(pid as i32, 0) } != 0).await;
    let asked = far.calls("dan@let-go");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(far.calls("dan@let-go"), asked, "it was asked again");
    assert!(far.at_top("box").is_none());
    let rows = node
        .auth
        .store()
        .mesh()
        .nodes(kampr_auth::MeshRole::Peer)
        .await
        .unwrap();
    assert!(rows.iter().all(|row| row.name != "box"), "{rows:?}");

    let args: Vec<&str> = back.split_whitespace().collect();
    let added = kampr(&args).output().await.expect("kampr ssh add");
    assert!(added.status.success(), "{back}: {added:?}");
    far.reachable("box", true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_revoked_on_the_machine_itself_stays_revoked_there() {
    let far = Far::start().await;
    let home = far.machine("dropped", |_| {});
    far.add(&far.entry("box", "dan@dropped"));
    far.reachable("box", true).await;
    let there = kampr_auth::Store::open(&Config::state_db(&home.join(".local/state/kampr/hosted")))
        .await
        .expect("the machine's store");
    let hub = far.middle.node.identity().expect("the hub's key").public_hex();
    there
        .mesh()
        .revoke(&hub, kampr_auth::now())
        .await
        .expect("the store")
        .expect("the hub's row");
    drop_ssh(&home);
    settles("the machine said to have revoked its hub", || {
        far.at_top("box").is_some_and(|n| {
            !n.is_reachable() && n.detail.as_deref().is_some_and(|d| d.contains("has revoked"))
        })
    })
    .await;
    let row = there.mesh().node(&hub).await.unwrap().expect("its row");
    assert!(!row.active(), "{row:?}");

    there
        .mesh()
        .forget(&hub, kampr_auth::now())
        .await
        .expect("forgotten");
    let dir = PathBuf::from(&far.middle.node.config.config_dir);
    assert!(entries::remove(&dir, "box").expect("removed"));
    settles("the machine gone from the top", || far.at_top("box").is_none()).await;
    far.add(&far.entry("box", "dan@dropped"));
    far.reachable("box", true).await;
}

/// An attempt that takes as long as a link has to stand is still an attempt that failed.
#[tokio::test]
async fn a_machine_that_times_out_is_asked_ever_less_often_and_warned_of_once() {
    // With one subscriber alive, tracing lets whichever thread first logs a line decide whether
    // anybody hears it.
    let _another = tracing::Dispatch::new(tracing_subscriber::registry());
    let (warnings, _guard) = crate::muffit::warnings::Warnings::capture();
    let far = Far::start().await;
    far.machine("slow", |_| {});
    far.add(&far.entry("box", "slow@slow"));
    settles("the attempt that times out", || far.calls("slow@slow") == 5).await;
    let began = tokio::time::Instant::now();
    settles("the attempt after it", || far.calls("slow@slow") > 5).await;
    let gap = began.elapsed();
    assert!(
        gap.as_secs_f32() > 13.0,
        "asked again {gap:?} after one that took 10.5 s"
    );
    let warned = warnings.naming("was not reached");
    assert_eq!(warned.len(), 1, "{warned:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_entry_takes_its_machine_out_of_the_herd_and_its_key_with_it() {
    let far = Far::start().await;
    let home = far.machine("gone", |_| {});
    far.add(&far.entry("box", "dan@gone"));
    far.reachable("box", true).await;
    let key = kampr_node::ssh::key(&far.middle.node.state_dir, "box");
    let pubkey = kampr_auth::NodeIdentity::load(&key)
        .unwrap()
        .unwrap()
        .public_hex();
    let pid = hosted_pid(&home);

    assert!(entries::remove(Path::new(&far.middle.node.config.config_dir), "box").expect("removed"));
    settles("the machine gone from the top", || far.at_top("box").is_none()).await;
    settles("its key gone", || !key.exists()).await;
    let row = far.middle.node.auth.store().mesh().node(&pubkey).await.unwrap();
    assert!(row.is_none_or(|row| !row.active()));
    settles("its child ended", || unsafe { libc::kill(pid as i32, 0) } != 0).await;

    far.add(&far.entry("box", "dan@gone"));
    far.reachable("box", true).await;
}
