//! `kampr ssh` and `kampr doctor`'s ssh checks, against a fake ssh that runs the real `kampr hosted`
//! in a home of its own.

use crate::cli::{Cli, check, stdout};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

const FAKE: &str = r#"#!/bin/sh
while [ "$1" != "--" ]; do shift; done
shift
target=$1
shift
echo "$target" >> ROOT/calls
[ "$target" = auth@box ] && { echo "$target: Permission denied (publickey)." >&2; exit 255; }
[ "$target" = agent@box ] && [ -z "$SSH_AUTH_SOCK" ] && { echo "$target: Permission denied (publickey)." >&2; exit 255; }
[ "$target" = old@box ] && { echo "error: unrecognized subcommand 'hosted'" >&2; exit 2; }
printf welcome
exec env -i HOME="ROOT/${target#*@}" PATH=/usr/bin:/bin USER=dan KAMPR_LINGER_DIR=ROOT/linger sh -c "$*"
"#;

struct Far {
    cli: Cli,
    root: tempfile::TempDir,
}

impl Far {
    fn new() -> Self {
        Self::through(Cli::new())
    }

    fn through(cli: Cli) -> Self {
        let root = tempfile::tempdir().expect("a root");
        let ssh = root.path().join("ssh");
        std::fs::write(&ssh, FAKE.replace("ROOT", &root.path().display().to_string())).expect("a fake ssh");
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).expect("+x");
        std::fs::create_dir_all(root.path().join("linger")).expect("a linger directory");
        std::fs::write(root.path().join("linger/dan"), "").expect("lingering");
        cli.init();
        Self { cli, root }
    }

    fn home(&self, host: &str) -> PathBuf {
        let home = self.root.path().join(host);
        std::fs::create_dir_all(&home).expect("a home");
        home
    }

    fn add(&self, target: &str, more: &[&str]) -> Output {
        let program = self.root.path().join("ssh").display().to_string();
        let mut args = vec!["ssh", "add", target, "--program", &program];
        if !more.contains(&"--path") {
            args.extend(["--path", env!("CARGO_BIN_EXE_kampr")]);
        }
        args.extend(more);
        self.cli.run(&args)
    }

    fn list(&self) -> String {
        stdout(&self.cli.run(&["ssh", "list"]))
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.root.path().join("calls")).map_or(0, |c| c.lines().count())
    }

    fn doctor(&self) -> serde_json::Value {
        let out = self.cli.run(&["doctor", "--json"]);
        serde_json::from_str(&stdout(&out)).expect("json")
    }
}

fn said(out: &Output) -> String {
    format!("{}{}", stdout(out), String::from_utf8_lossy(&out.stderr))
}

fn empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).expect("a home").next().is_none()
}

#[test]
fn a_machine_is_asked_added_listed_checked_and_removed() {
    let far = Far::new();
    let home = far.home("box");
    assert!(far.list().contains("no machines"), "{}", far.list());

    let added = far.add("dan@box", &["--name", "shed"]);
    assert!(added.status.success(), "{}", said(&added));
    assert!(
        said(&added).contains("added shed (dan@box), which runs kampr "),
        "{}",
        said(&added)
    );
    assert!(!said(&added).contains("linger"), "{}", said(&added));
    assert!(empty(&home), "adding a machine wrote to it");
    assert!(far.list().contains("shed"), "{}", far.list());
    let doctor = far.doctor();
    let answered = check(&doctor, "ssh");
    assert_eq!(answered["status"], "ok", "{answered}");
    assert!(empty(&home), "checking a machine wrote to it");

    for (target, name, why) in [
        ("dan@box", "other", "is already here"),
        ("dan@attic", "shed", "already a machine called shed"),
    ] {
        let again = far.add(target, &["--name", name]);
        assert!(
            !again.status.success() && said(&again).contains(why),
            "{}",
            said(&again)
        );
    }

    std::fs::remove_file(far.root.path().join("linger/dan")).expect("no longer lingering");
    if Path::new("/run/systemd/system").is_dir() {
        let doctor = far.doctor();
        let warned = check(&doctor, "ssh");
        assert_eq!(warned["status"], "warn", "{warned}");
        assert_eq!(warned["fix"], "loginctl enable-linger dan, on dan@box");
    }

    let removed = far.cli.run(&["ssh", "remove", "shed"]);
    assert!(removed.status.success(), "{}", said(&removed));
    assert!(far.list().contains("no machines"), "{}", far.list());
    assert!(!far.cli.run(&["ssh", "remove", "shed"]).status.success());
}

#[test]
fn a_machine_that_cannot_be_run_is_not_added_and_says_why() {
    let far = Far::new();
    far.home("box");
    let served = far.home("served");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("a port")
        .local_addr()
        .expect("an address")
        .port();
    let config = served.join(".config/kampr");
    std::fs::create_dir_all(&config).expect("its config");
    std::fs::write(
        config.join("config.toml"),
        format!(
            "node_id = \"01JSERVED\"\nnode_name = \"workshop\"\n[server]\nbind = \"127.0.0.1:{port}\"\n\
             [herdr]\nenabled = false\n[docker]\nenabled = false\n[muffit]\nenabled = false\n[update]\ncheck = false\n"
        ),
    )
    .expect("its config");
    let mut service = std::process::Command::new(env!("CARGO_BIN_EXE_kampr"))
        .arg("serve")
        .env_clear()
        .env("HOME", &served)
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_RUNTIME_DIR", served.join("run"))
        .env("KAMPR_KEEP_ROOT", far.cli.keep_root())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("its own node");
    let up = (0..1200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    assert!(up, "its own node never answered");

    for (target, more, why) in [
        ("auth@box", &[][..], "refused the login"),
        ("old@box", &[][..], "too old"),
        (
            "dan@box",
            &["--path", "/nowhere/kampr"][..],
            "there is no kampr at",
        ),
        ("dan@served", &[][..], "already runs its own kampr node, workshop"),
    ] {
        let out = far.add(target, more);
        assert!(
            !out.status.success() && said(&out).contains(why),
            "{target}: {}",
            said(&out)
        );
    }
    let _ = service.kill();
    let _ = service.wait();
    assert!(far.list().contains("no machines"), "{}", far.list());

    let asked = far.calls();
    for target in ["dan@-oProxyCommand=sh", "box;sh"] {
        assert!(!far.add(target, &[]).status.success(), "{target}");
    }
    assert_eq!(far.calls(), asked, "ssh was run for a target that is not one");
}

#[test]
fn doctor_fails_a_machine_that_stopped_answering() {
    let far = Far::new();
    far.home("box");
    assert!(far.add("dan@box", &[]).status.success());
    let ssh = far.root.path().join("ssh");
    std::fs::write(
        &ssh,
        "#!/bin/sh\necho 'Host key verification failed.' >&2\nexit 255\n",
    )
    .expect("a fake ssh");
    let doctor = far.doctor();
    let failed = check(&doctor, "ssh");
    assert_eq!(failed["status"], "fail", "{failed}");
    assert!(
        failed["detail"]
            .as_str()
            .is_some_and(|d| d.contains("box: the host key of dan@box is not known here")),
        "{failed}"
    );
}

#[test]
fn a_login_only_this_shells_agent_can_make_is_said_to_be_one() {
    if !Path::new("/run/systemd/system").is_dir() {
        return;
    }
    let far = Far::through(Cli::new().with_env("SSH_AUTH_SOCK", "/nowhere/agent.sock"));
    far.home("box");
    let own = far.add("dan@box", &["--name", "own"]);
    assert!(
        own.status.success() && !said(&own).contains("ssh agent"),
        "{}",
        said(&own)
    );
    assert_eq!(check(&far.doctor(), "ssh")["status"], "ok");
    assert!(far.cli.run(&["ssh", "remove", "own"]).status.success());

    let added = far.add("agent@box", &[]);
    assert!(
        added.status.success() && said(&added).contains("only this shell's ssh agent"),
        "{}",
        said(&added)
    );
    let doctor = far.doctor();
    let warned = check(&doctor, "ssh");
    assert_eq!(warned["status"], "warn", "{warned}");
    assert!(
        warned.to_string().contains("only this shell's ssh agent"),
        "{warned}"
    );
}

#[test]
fn a_login_refused_outright_says_what_key_is_needed() {
    let far = Far::new();
    far.home("box");
    let refused = far.add("auth@box", &[]);
    assert!(
        said(&refused).contains("without your shell's ssh agent"),
        "{}",
        said(&refused)
    );
}

#[test]
fn forgetting_a_machine_takes_its_entry_and_revoking_one_says_how_it_comes_back() {
    let far = Far::new();
    far.home("box");
    assert!(far.add("dan@box", &["--name", "shed"]).status.success());
    let state = far.cli.state_dir();
    let key = kampr_node::ssh::key(state, "shed");
    let pubkey = kampr_auth::NodeIdentity::load_or_create(&key)
        .unwrap()
        .public_hex();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let store = runtime
        .block_on(kampr_auth::Store::open(&kampr_node::Config::state_db(state)))
        .unwrap();
    runtime
        .block_on(store.mesh().enrol(
            &pubkey,
            "01J-c-ssh-shed",
            "shed",
            kampr_auth::MeshRole::Peer,
            None,
            1,
        ))
        .unwrap();

    let revoked = far.cli.run(&["mesh", "revoke", "shed"]);
    assert!(
        revoked.status.success() && said(&revoked).contains("kampr ssh add dan@box --name shed --path "),
        "{}",
        said(&revoked)
    );
    assert!(far.list().contains("shed"), "{}", far.list());

    let forgot = far.cli.run(&["mesh", "forget", "shed"]);
    assert!(
        forgot.status.success()
            && said(&forgot).contains("no longer run over ssh")
            && said(&forgot).contains("kampr ssh add dan@box --name shed --path "),
        "{}",
        said(&forgot)
    );
    assert!(far.list().contains("no machines"), "{}", far.list());
    assert!(!key.exists(), "its key is still here");
    assert!(runtime.block_on(store.mesh().node(&pubkey)).unwrap().is_none());
    assert!(!far.cli.run(&["mesh", "forget", "shed"]).status.success());

    let ledger = kampr_node::adopt::Ledger::open(&state.join("docker"));
    ledger
        .remember(kampr_node::adopt::Record {
            name: "db".into(),
            node_id: "01J-c-db".into(),
        })
        .unwrap();
    let held = kampr_auth::NodeIdentity::load_or_create(&ledger.key("db")).unwrap();
    runtime
        .block_on(store.mesh().enrol(
            &held.public_hex(),
            "01J-c-db",
            "db",
            kampr_auth::MeshRole::Peer,
            None,
            1,
        ))
        .unwrap();
    for gesture in ["revoke", "forget"] {
        let out = far.cli.run(&["mesh", gesture, "db"]);
        assert!(
            out.status.success() && said(&out).contains("until it is released and adopted again"),
            "{}",
            said(&out)
        );
    }
}
