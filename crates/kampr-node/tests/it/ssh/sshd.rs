//! A machine behind a real sshd, in a container of the test's own, through the host's own `ssh`
//! with a config, key and known_hosts of the test's own. Left out of the fast profile, since it
//! takes a static build.

use super::*;
use kampr_testkit::docker::{Container, IMAGE, Image, available};
use std::process::{Command, Output};
use std::time::Duration;

/// Kept going by a loop that is not sshd, so every sshd can be killed with the machine left up.
const DOCKERFILE: &str = r#"
RUN apk add --no-cache openssh-server
RUN adduser -D dan && echo dan:unused | chpasswd && ssh-keygen -A
RUN install -d -o dan -g dan -m 700 /home/dan/.ssh /home/dan/.local /home/dan/.local/bin
ENTRYPOINT ["sh", "-c", "while :; do [ -e /down ] || /usr/sbin/sshd -D; sleep 0.2; done"]
"#;

const KAMPR: &str = "~/.local/bin/kampr";

fn ran(command: &mut Command) -> Output {
    let out = command.output().expect("a command");
    assert!(out.status.success(), "{command:?}: {out:?}");
    out
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

struct Sshd {
    container: Container,
    _image: Image,
    port: String,
    dir: tempfile::TempDir,
}

impl Sshd {
    fn start() -> Self {
        let image = Image::build(&format!("FROM {IMAGE}{DOCKERFILE}"));
        let container = Container::of(&["-p", "127.0.0.1::22", &image.0]);
        let mapped = ran(Command::new("docker").args(["port", &container.0, "22"]));
        let mapped = String::from_utf8_lossy(&mapped.stdout).trim().to_string();
        let port = mapped.rsplit(':').next().expect("a port").to_string();
        let dir = tempfile::tempdir().expect("a directory");
        let sshd = Self {
            container,
            _image: image,
            port,
            dir,
        };
        ran(Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(sshd.path("id")));
        let config = format!(
            "Host shed\n  HostName 127.0.0.1\n  Port {}\n  User dan\n  IdentityFile {}\n  IdentitiesOnly yes\n  \
             IdentityAgent none\n  UserKnownHostsFile {}\n  GlobalKnownHostsFile /dev/null\n  StrictHostKeyChecking yes\n",
            sshd.port,
            sshd.path("id").display(),
            sshd.path("known_hosts").display()
        );
        std::fs::write(sshd.path("config"), config).expect("an ssh config");
        let wrapper = format!(
            "#!/bin/sh\nexec ssh -F {} \"$@\"\n",
            sshd.path("config").display()
        );
        std::fs::write(sshd.program(), wrapper).expect("an ssh");
        std::fs::set_permissions(sshd.program(), std::fs::Permissions::from_mode(0o755)).expect("+x");
        sshd
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn program(&self) -> PathBuf {
        self.path("ssh")
    }

    fn inside(&self, script: &str) -> String {
        let out = ran(Command::new("docker").args(["exec", &self.container.0, "sh", "-c", script]));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn copy(&self, from: &Path, to: &str, mode: &str) {
        let at = format!("{}:{to}", self.container.0);
        ran(Command::new("docker").arg("cp").arg(from).arg(at));
        self.inside(&format!("chown dan:dan {to} && chmod {mode} {to}"));
    }

    /// The host key a person would have accepted at the prompt.
    fn accept_host_key(&self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            let out = Command::new("ssh-keyscan")
                .args(["-t", "ed25519", "-p", &self.port, "127.0.0.1"])
                .output()
                .expect("ssh-keyscan");
            if !out.stdout.is_empty() {
                return std::fs::write(self.path("known_hosts"), out.stdout).expect("known_hosts");
            }
            assert!(
                std::time::Instant::now() < deadline,
                "sshd never answered: {out:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Every sshd, the listener and the sessions, and no other is started until [`Self::up`].
    fn down(&self) {
        self.inside("touch /down; kill -9 $(pidof sshd sshd-session sshd-auth)");
    }

    fn up(&self) {
        self.inside("rm /down");
    }

    fn running(&self, pid: &str) -> bool {
        let seen = self.inside(&format!(
            "grep -q '^State:.*Z' /proc/{pid}/status 2>/dev/null || ls -d /proc/{pid} 2>/dev/null || true"
        ));
        !seen.is_empty()
    }

    fn hosted(&self) -> String {
        let held = self.inside("cat /home/dan/.local/state/kampr/hosted/hosted.lock");
        let held: serde_json::Value = serde_json::from_str(&held).expect("the hosted node's lock");
        held["pid"].to_string()
    }
}

struct Cli<'a> {
    node: &'a kampr_node::Node,
}

impl Cli<'_> {
    fn run(&self, words: &[&str]) -> Output {
        Command::new(kampr_testkit::kampr())
            .args(words)
            .arg("--config-dir")
            .arg(&self.node.config.config_dir)
            .arg("--state-dir")
            .arg(&self.node.state_dir)
            .env_remove("SSH_AUTH_SOCK")
            .output()
            .expect("kampr")
    }

    fn refused(&self, words: &[&str], why: &str) {
        let out = self.run(words);
        assert!(
            !out.status.success() && text(&out).contains(why),
            "{why}: {out:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_behind_a_real_sshd_is_added_used_dropped_and_forgotten() {
    if !available() {
        return;
    }
    for tool in ["ssh", "ssh-keygen", "ssh-keyscan"] {
        if kampr_testkit::on_path(tool).is_none() {
            eprintln!("skipped: no {tool}");
            return;
        }
    }
    let binary = match kampr_testkit::static_kampr() {
        Ok(binary) => binary,
        Err(why) => {
            eprintln!("skipped: no static kampr to install on the machine: {why}");
            return;
        }
    };
    let far = Far::start().await;
    let sshd = Sshd::start();
    let node = &far.middle.node;
    let kampr = Cli { node };
    let program = sshd.program().display().to_string();
    let add = [
        "ssh",
        "add",
        "shed",
        "--name",
        "box",
        "--path",
        KAMPR,
        "--program",
        &program,
    ];

    sshd.accept_host_key();
    let accepted = std::fs::read_to_string(sshd.path("known_hosts")).expect("the host key");
    std::fs::remove_file(sshd.path("known_hosts")).expect("not accepted yet");
    kampr.refused(&add, "the host key of shed is not known here");
    let other = std::fs::read_to_string(sshd.path("id.pub")).expect("another key");
    let other = other.split_whitespace().nth(1).expect("its body");
    std::fs::write(
        sshd.path("known_hosts"),
        format!("[127.0.0.1]:{} ssh-ed25519 {other}\n", sshd.port),
    )
    .expect("another host's key");
    kampr.refused(&add, "the host key of shed has changed");
    std::fs::write(sshd.path("known_hosts"), accepted).expect("accepted");
    kampr.refused(&add, "shed refused the login");
    sshd.copy(&sshd.path("id.pub"), "/home/dan/.ssh/authorized_keys", "600");
    kampr.refused(&add, "there is no kampr at");
    sshd.copy(&binary, "/home/dan/.local/bin/kampr", "755");
    assert!(text(&kampr.run(&["ssh", "list"])).contains("no machines"));

    let added = kampr.run(&add);
    assert!(
        added.status.success() && text(&added).contains("added box (shed), which runs kampr "),
        "{added:?}"
    );
    far.reachable("box", true).await;
    let entry = far.at_top("box").expect("the machine");
    assert_eq!(
        (entry.parent.as_deref(), entry.via.as_deref()),
        (Some(node.node_id()), Some("ssh")),
        "{entry:?}"
    );

    let mut client = far.client().await;
    client
        .send(json!({ "t": "manage", "op": "native.create", "node": far.id("box"), "cols": 80, "rows": 24 }))
        .await;
    let ack = client.reply("managed").await;
    assert_eq!(ack["ok"], true, "{ack}");
    let pane = ack["id"].as_str().expect("a pane").to_string();
    let types = async |client: &mut Client, text: &str, shown: &str| {
        client
            .send(json!({ "t": "input", "pane": pane, "text": format!("{text}\r") }))
            .await;
        client.shows(&pane, shown).await;
    };
    client.pane(&pane, |_| true).await;
    client.send(json!({ "t": "watch", "pane": pane })).await;
    reset_where(&mut client, &pane, |_| true).await;
    types(
        &mut client,
        "kept=$((40+2)); echo first-$kept-$(id -un)",
        "first-42-dan",
    )
    .await;

    let was = sshd.hosted();
    sshd.down();
    settles("the dropped link said", || {
        far.at_top("box").is_some_and(|n| {
            !n.is_reachable()
                && n.detail
                    .as_deref()
                    .is_some_and(|d| d.contains("shed was not reached"))
        })
    })
    .await;
    settles("the hosted node of a dropped link ended", || !sshd.running(&was)).await;
    sshd.up();
    far.reachable("box", true).await;
    assert_ne!(sshd.hosted(), was);
    let mut again = far.client().await;
    again.pane(&pane, |_| true).await;
    again.send(json!({ "t": "watch", "pane": pane })).await;
    again.shows(&pane, "first-42-dan").await;
    types(&mut again, "echo second-$kept", "second-42").await;

    let hosted = sshd.hosted();
    let forgot = kampr.run(&["mesh", "forget", "box"]);
    assert!(forgot.status.success(), "{forgot:?}");
    settles("the machine gone from the top", || far.at_top("box").is_none()).await;
    settles("its hosted node ended", || !sshd.running(&hosted)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(far.at_top("box").is_none());
    assert_eq!(sshd.hosted(), hosted, "a forgotten machine was run again");

    let said = text(&forgot);
    let back = said
        .lines()
        .find_map(|l| l.trim().strip_prefix("kampr "))
        .unwrap_or_else(|| panic!("no way back:\n{said}"));
    // As a shell would read it: the far side's `~` is quoted from this one's.
    let back: Vec<String> = back.split_whitespace().map(|w| w.replace('\'', "")).collect();
    let added = kampr.run(&back.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(added.status.success(), "{back:?}: {added:?}");
    far.reachable("box", true).await;
    let mut third = far.client().await;
    third.pane(&pane, |_| true).await;
    third.send(json!({ "t": "watch", "pane": pane })).await;
    types(&mut third, "echo third-$kept", "third-42").await;
}
