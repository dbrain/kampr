//! docs/28 §"Copying files": `kampr_copy` over MCP and the op under it, through a real hub to a real
//! peer.

use crate::approvals::{answer, api, approval, mode};
use crate::mcp::{Agent, call};
use crate::mesh_files::Joined;
use crate::paste_mesh::{Fixture, connect};
use kampr_auth::Role;
use serde_json::{Value, json};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FAST: usize = usize::MAX;
const MIB: usize = 1024 * 1024;
/// Every wait here is for something that happens, so this only bounds a test that has failed.
const LONG: Duration = Duration::from_secs(150);

async fn herd(bytes_per_second: usize) -> Fixture {
    Fixture::start_over(Role::Full, bytes_per_second, 60, |_| {}).await
}

/// One directory for the machine the agent runs on and one for each it copies to and from. They
/// are one filesystem in a test, and every path is absolute.
struct Dirs {
    root: PathBuf,
    _dir: tempfile::TempDir,
}

impl Dirs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in ["here", "there"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        Self { root, _dir: dir }
    }

    fn at(&self, path: &str) -> String {
        self.root.join(path).display().to_string()
    }

    fn write(&self, path: &str, holds: &[u8]) -> String {
        let at = self.root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, holds).unwrap();
        at.display().to_string()
    }

    fn read(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn listing(&self, path: &str) -> Vec<String> {
        let at = self.root.join(path);
        match at.exists() {
            true => crate::upload::listing(&at),
            false => Vec::new(),
        }
    }

    async fn until_empty(&self, path: &str) {
        let emptied = async {
            while !self.listing(path).is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let left = tokio::time::timeout(LONG, emptied).await;
        left.unwrap_or_else(|_| panic!("left behind: {:?}", self.listing(path)));
    }
}

fn bytes(len: usize) -> Vec<u8> {
    crate::streaming::pattern(len)
}

async fn second_peer(f: &Fixture) -> Joined {
    Joined::to(
        &f.herd.c,
        &"4".repeat(64),
        "second",
        Role::Full,
        |c| c.docker.enabled = Some(false),
        |out| out,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_file_goes_out_comes_back_and_crosses_between_two_peers_whole() {
    let a = Agent::over(herd(FAST).await).await;
    let second = second_peer(&a.f).await;
    let d = Dirs::new();
    let big = bytes(40 * MIB + 7);
    let from = d.write("here/big", &big);
    std::fs::set_permissions(&from, std::fs::Permissions::from_mode(0o755)).unwrap();
    let second_id = second.peer.node_id().to_string();

    let there = d.at("there/new/dir/big");
    let said = a
        .ok(
            "kampr_copy",
            json!({ "from": from, "to": format!("peer:{there}") }),
        )
        .await;
    assert!(said.contains(&format!("copied {from} to peer:{there}")), "{said}");
    assert!(
        said.contains(&format!("1 file, 41.9 MB ({} bytes)", big.len())),
        "{said}"
    );
    let across = d.at("there/across");
    let said = a
        .ok(
            "kampr_copy",
            json!({ "from": format!("peer:{there}"), "to": format!("{second_id}:{across}") }),
        )
        .await;
    assert!(
        said.contains(&format!("copied peer:{there} to second:{across}")),
        "{said}"
    );
    let back = d.at("here/back");
    a.ok(
        "kampr_copy",
        json!({ "from": format!("second:{across}"), "to": back }),
    )
    .await;
    for copy in ["there/new/dir/big", "there/across", "here/back"] {
        assert!(d.read(copy) == big, "{copy} is not what was sent");
        let mode = std::fs::metadata(d.root.join(copy)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "{copy}");
    }
}

/// The hub, the peer and the agent's end are all in this process, so what it grew by is what all
/// three held between them.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_holds_a_small_part_of_what_it_carries() {
    fn peak() -> usize {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap();
        line.trim().trim_end_matches(" kB").parse::<usize>().unwrap() * 1024
    }
    let a = Agent::over(herd(FAST).await).await;
    let d = Dirs::new();
    let from = d.at("here/sparse");
    let len = 96 * MIB as u64;
    std::fs::File::create(&from).unwrap().set_len(len).unwrap();
    a.ok(
        "kampr_copy",
        json!({ "from": d.write("here/warm", b"x"), "to": format!("peer:{}", d.at("there/warm")) }),
    )
    .await;
    let before = peak();
    let there = format!("peer:{}", d.at("there/sparse"));
    a.ok("kampr_copy", json!({ "from": from, "to": there })).await;
    a.ok("kampr_copy", json!({ "from": there, "to": d.at("here/back") }))
        .await;
    assert_eq!(std::fs::metadata(d.at("here/back")).unwrap().len(), len);
    let grew = peak() - before;
    assert!(grew < 32 * MIB, "it held {} MiB", grew / MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_goes_with_its_links_and_leaves_out_what_points_out_of_it() {
    let a = Agent::over(herd(FAST).await).await;
    let d = Dirs::new();
    d.write("here/tree/bin/run", b"#!/bin/sh\n");
    d.write("here/tree/notes/a.txt", b"a");
    d.write("here/secret", b"secret");
    symlink("bin/run", d.at("here/tree/run")).unwrap();
    symlink("../secret", d.at("here/tree/out")).unwrap();
    symlink(".", d.at("here/tree/loop")).unwrap();
    let (from, there) = (d.at("here/tree"), d.at("there/tree"));
    for (from, to, lands) in [
        (from.clone(), format!("peer:{}/", d.at("there")), "there/tree"),
        (format!("peer:{there}"), d.at("here/back"), "here/back"),
    ] {
        let out = lands == "there/tree";
        let said = a.ok("kampr_copy", json!({ "from": from, "to": to })).await;
        assert!(said.contains(&d.at(lands)) && said.contains("4 files"), "{said}");
        assert_eq!(
            said.contains("left out: out (a link out of the directory)"),
            out,
            "{said}"
        );
        assert_eq!(d.listing(lands), ["bin", "loop", "notes", "run"]);
        assert_eq!(d.read(&format!("{lands}/run")), b"#!/bin/sh\n");
        assert_eq!(d.read(&format!("{lands}/notes/a.txt")), b"a");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_in_the_way_is_said_and_kept_until_it_may_be_replaced() {
    let a = Agent::over(herd(FAST).await).await;
    let d = Dirs::new();
    let from = d.write("here/new", b"new");
    let (there, here) = (d.write("there/old", b"old"), d.write("here/old", b"old"));
    let remote = format!("peer:{from}");
    for (from, to, lands) in [
        (from.clone(), format!("peer:{there}"), "there/old"),
        (remote, here, "here/old"),
    ] {
        // Said before the operator is asked: ask_each would hold the call for an answer.
        mode(&a.f, "ask_each").await;
        let (said, failed) = a.call("kampr_copy", json!({ "from": from, "to": to })).await;
        assert!(
            failed && said.contains(&format!("{} already exists", d.at(lands))),
            "{said}"
        );
        assert_eq!(d.read(lands), b"old");
        mode(&a.f, "yolo").await;
        a.ok("kampr_copy", json!({ "from": from, "to": to, "overwrite": true }))
            .await;
        assert_eq!(d.read(lands), b"new");
    }
    let asked =
        a.f.client
            .others
            .iter()
            .any(|v| v["items"].as_array().is_some_and(|i| !i.is_empty()));
    assert!(
        !asked,
        "the operator was asked about a copy that could not be made"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_cannot_be_made_says_why_in_words() {
    let a = Agent::over(herd(FAST).await).await;
    let d = Dirs::new();
    let file = d.write("here/file", b"x");
    let pipe = d.at("there/pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    let gone = d.at("there/gone");
    for (from, to, why) in [
        (
            format!("peer:{gone}"),
            d.at("here/x"),
            format!("on peer: no such file or directory: {gone}"),
        ),
        (
            d.at("here/gone"),
            format!("peer:{gone}"),
            "no such file or directory".into(),
        ),
        (format!("peer:{pipe}"), d.at("here/x"), "is a named pipe".into()),
        (
            file.clone(),
            format!("nobody:{gone}"),
            "no machine is called \"nobody\"".into(),
        ),
        (
            file.clone(),
            format!("peer:{}", d.at("there")),
            "end it with / to copy into it".into(),
        ),
        (file.clone(), d.at("here/x"), "use cp".into()),
        (
            format!("peer:{file}"),
            format!("peer:{file}"),
            "already exists".into(),
        ),
        (file.clone(), "peer:/proc/kampr".into(), "on peer: ".into()),
    ] {
        let (said, failed) = a.call("kampr_copy", json!({ "from": from, "to": to })).await;
        assert!(failed && said.contains(&why), "{from} to {to}: {said}");
    }
    assert_eq!(d.listing("there"), ["pipe"]);
}

/// `~` is the machine's own home, and what is relative is from there or, on the agent's machine,
/// from the directory its MCP server runs in.
#[tokio::test(flavor = "multi_thread")]
async fn a_path_is_read_on_the_machine_it_names() {
    let a = Agent::over(herd(FAST).await).await;
    let d = Dirs::new();
    let home = a.f.herd.peer.config.journal_home().canonicalize().unwrap();
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let up: PathBuf = cwd.components().skip(1).map(|_| "..").collect();
    let file = d.write("here/file", b"x");
    let relative = up.join(file.trim_start_matches('/'));
    let said = a
        .ok(
            "kampr_copy",
            json!({ "from": relative.display().to_string(), "to": "peer:~/in/home" }),
        )
        .await;
    assert!(
        said.contains(&format!("peer:{}", home.join("in/home").display())),
        "{said}"
    );
    a.ok(
        "kampr_copy",
        json!({ "from": "peer:in/home", "to": d.at("here/back") }),
    )
    .await;
    assert_eq!(d.read("here/back"), b"x");
}

/// The op as `kampr mcp` sends it, so what the hub decides is seen without the tool's own checks.
async fn asks(agent: &mut crate::native::Client, from: Value, to: Value) -> Value {
    agent
        .send(json!({ "t": "manage", "op": "file.copy", "copy": { "from": from, "to": to } }))
        .await;
    let ack = agent.reply("managed").await;
    if ack["ok"] == false {
        agent.reply("error").await;
    }
    ack
}

fn mine(path: &str, bytes: u64) -> Value {
    let name = Path::new(path).file_name().unwrap().to_str().unwrap();
    json!({ "path": path, "found": { "path": path, "name": name, "bytes": bytes, "files": 1 } })
}

fn on(node: &str, path: &str) -> Value {
    json!({ "node": node, "path": path })
}

fn asked(ack: &Value) -> String {
    assert_eq!(ack["code"], "approval_required", "{ack}");
    ack["approval"].as_str().expect("an approval").to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_mode_judges_reading_a_file_as_it_judges_writing_one() {
    let mut f = herd(FAST).await;
    let peer = f.herd.peer_id();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let d = Dirs::new();
    let secret = d.write("there/secret", b"0123456789");
    let new = d.at("there/new");
    let ends = [
        (
            "read",
            on(&peer, &secret),
            json!({ "path": "/x/secret" }),
            &secret,
            format!("copy {secret} (10 bytes) from peer to /x/secret on the agent's machine"),
        ),
        (
            "write",
            mine("/x/new", 12_400_000),
            on(&peer, &new),
            &new,
            format!("copy /x/new (12.4 MB) from the agent's machine to {new} on peer"),
        ),
    ];
    for (action, from, to, path, summary) in ends {
        mode(&f, "yolo").await;
        let ack = asks(&mut agent, from.clone(), to.clone()).await;
        assert!(ack["copy"]["ticket"].is_string(), "{action}: {ack}");

        mode(&f, "read_only").await;
        let ack = asks(&mut agent, from.clone(), to.clone()).await;
        assert_eq!(
            (&ack["code"], ack.get("approval")),
            (&json!("not_writer"), None),
            "{action}: {ack}"
        );
        assert!(ack["message"].as_str().unwrap().contains("read-only"), "{ack}");

        mode(&f, "ask_each").await;
        let id = asked(&asks(&mut agent, from.clone(), to.clone()).await);
        let seen = approval(&mut f.client, &id, "pending").await;
        assert_eq!(
            (&seen["action"], &seen["node"], &seen["cwd"], &seen["summary"]),
            (&json!(action), &json!(peer), &json!(path), &json!(summary)),
            "{seen}"
        );
        answer(&mut f, &id, "allow").await;
        approval(&mut agent, &id, "allowed").await;
        let ack = asks(&mut agent, from.clone(), to.clone()).await;
        assert!(ack["copy"]["ticket"].is_string(), "{action}: {ack}");
        let again = asked(&asks(&mut agent, from.clone(), to.clone()).await);
        assert_ne!(id, again, "an allow is spent");
        answer(&mut f, &again, "deny").await;
        approval(&mut agent, &again, "denied").await;
        let ack = asks(&mut agent, from.clone(), to.clone()).await;
        assert!(ack["message"].as_str().unwrap().contains("said no"), "{ack}");

        mode(&f, "ask_new").await;
        let id = asked(&asks(&mut agent, from.clone(), to.clone()).await);
        answer(&mut f, &id, "allow").await;
        approval(&mut agent, &id, "allowed").await;
        for _ in 0..2 {
            let ack = asks(&mut agent, from.clone(), to.clone()).await;
            assert!(ack["copy"]["ticket"].is_string(), "{action} is remembered: {ack}");
        }
    }
}

/// A rule about a path is about where the path leads, by whole names.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_covers_its_path_and_no_way_round_it() {
    let mut f = herd(FAST).await;
    let peer = f.herd.peer_id();
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;
    let d = Dirs::new();
    for file in [
        "there/dist/app",
        "there/dist/sub/app",
        "there/distant/app",
        "there/secret",
    ] {
        d.write(file, b"x");
    }
    symlink("../secret", d.at("there/dist/link")).unwrap();
    let to = json!({ "path": "/x/y" });
    let id = asked(&asks(&mut agent, on(&peer, &d.at("there/dist")), to.clone()).await);
    answer(&mut f, &id, "always").await;
    approval(&mut agent, &id, "allowed").await;
    for (path, covered) in [
        ("there/dist/app", true),
        ("there/dist/sub/../sub/app", true),
        ("there/distant/app", false),
        ("there/dist/../secret", false),
        ("there/dist/link", false),
    ] {
        let ack = asks(&mut agent, on(&peer, &d.at(path)), to.clone()).await;
        assert_eq!(ack["ok"], covered, "{path}: {ack}");
    }
    let ack = asks(&mut agent, mine("/x/app", 1), on(&peer, &d.at("there/dist/new"))).await;
    asked(&ack);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_between_two_nodes_is_one_question_about_both() {
    let mut f = herd(FAST).await;
    let (peer, hub) = (f.herd.peer_id(), f.herd.c.h.node.node_id().to_string());
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;
    let d = Dirs::new();
    let (from, to) = (d.write("there/from", b"x"), d.at("there/to"));
    let id = asked(&asks(&mut agent, on(&peer, &from), on(&hub, &to)).await);
    let seen = approval(&mut f.client, &id, "pending").await;
    assert_eq!(
        (&seen["action"], &seen["node"], &seen["cwd"], &seen["also"]),
        (
            &json!("write"),
            &json!(hub),
            &json!(to),
            &json!({ "action": "read", "node": peer, "cwd": from })
        ),
        "{seen}"
    );
    answer(&mut f, &id, "always").await;
    approval(&mut agent, &id, "allowed").await;
    let ack = asks(&mut agent, on(&peer, &from), on(&hub, &to)).await;
    assert_eq!(ack["ok"], true, "{ack}");
    let (_, listed) = api(&f, f.client.token(), "GET", "/api/grants", None).await;
    let rules: Vec<_> = listed["grants"][0]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["action"].clone(), r["node"].clone(), r["cwd"].clone()))
        .collect();
    assert_eq!(
        rules,
        [
            (json!("write"), json!(hub), json!(to)),
            (json!("read"), json!(peer), json!(from))
        ]
    );
    // With one end covered, the question is only about the other.
    let id = asked(&asks(&mut agent, on(&peer, &from), on(&hub, &d.at("there/other"))).await);
    let seen = approval(&mut f.client, &id, "pending").await;
    assert_eq!(
        (&seen["action"], seen.get("also")),
        (&json!("write"), None),
        "{seen}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_call_waits_for_the_operator_and_the_audit_names_the_grant() {
    let mut a = Agent::over(herd(FAST).await).await;
    let grant = mode(&a.f, "ask_each").await;
    let d = Dirs::new();
    let there = d.write("there/file", b"0123456789");
    let args = json!({ "from": format!("peer:{there}"), "to": d.at("here/file") });
    let (mcp, f) = (&a.mcp, &mut a.f);
    let answering = async {
        let asked = f
            .client
            .until("an approval", |c| {
                let newest = c.others.iter().rev().find(|v| v["t"] == "approvals")?;
                newest["items"].get(0).cloned()
            })
            .await;
        assert_eq!(asked["session"], "~/dev/kampr", "{asked}");
        answer(f, asked["id"].as_str().unwrap(), "allow").await;
    };
    let ((said, failed), ()) = tokio::join!(call(mcp, "kampr_copy", args), answering);
    assert!(!failed, "{said}");
    assert_eq!(d.read("here/file"), b"0123456789");

    let path = format!("/api/audit?device={grant}&limit=50");
    let line = tokio::time::timeout(LONG, async {
        loop {
            let (_, audit) = api(&a.f, a.f.client.token(), "GET", &path, None).await;
            let entries = audit["entries"].as_array().unwrap();
            if let Some(line) = entries.iter().find(|e| e["action"] == "file.copy") {
                return line.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("an audit line");
    let detail = &line["detail"];
    assert_eq!(detail["from"], format!("peer:{there}"), "{line}");
    assert_eq!(
        (&detail["size"], detail.get("failed")),
        (&json!(10), None),
        "{line}"
    );
    let log = std::fs::read_to_string(a.f.herd.peer.state_dir.join("audit.jsonl")).unwrap();
    assert!(
        log.contains("\"action\":\"file.copy\"") && log.contains(&there),
        "{log}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_hub_that_judged_it_can_reach_a_copys_bytes() {
    let f = herd(FAST).await;
    let peer = f.herd.peer_id();
    let hub = f.herd.c.h.node.node_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let d = Dirs::new();
    let secret = d.write("there/secret", b"secret");
    let ack = asks(&mut agent, on(&peer, &secret), json!({ "path": "/x" })).await;
    let ticket = format!("/api/copy/{}", ack["copy"]["ticket"].as_str().unwrap());

    let other = f.herd.c.h.token_named(Role::Agent, "another").await;
    let readonly = f.herd.c.h.token_for(Role::Readonly).await;
    let form = kampr_journal::Source::Copy(kampr_journal::FileRef::new(&secret)).encode();
    let forms = [&peer, &hub].map(|node| format!("/api/attachment/{node}/_/{form}"));
    for (token, path, status) in [
        (other.as_str(), ticket.as_str(), "404"),
        (readonly.as_str(), ticket.as_str(), "403"),
        (agent.token(), forms[0].as_str(), "404"),
        (agent.token(), forms[1].as_str(), "404"),
    ] {
        let (said, _) = api(&f, token, "GET", path, None).await;
        assert!(said.contains(status), "{path}: {said}");
    }
    let (said, _) = api(&f, agent.token(), "POST", &forms[0], None).await;
    assert!(said.contains("404"), "a stream ticket: {said}");
    for node in [&peer, &hub] {
        agent
            .send(json!({ "t": "manage", "op": "file.stat", "node": node, "copy": { "from": { "path": secret } } }))
            .await;
        let ack = agent.reply("managed").await;
        assert_eq!(
            (&ack["ok"], &ack["code"]),
            (&json!(false), &json!("unsupported")),
            "{ack}"
        );
    }
    let (said, _) = api(&f, agent.token(), "GET", &ticket, None).await;
    assert!(said.contains("200"), "the one it was for: {said}");
    let (said, _) = api(&f, agent.token(), "GET", &ticket, None).await;
    assert!(said.contains("404"), "and once: {said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_would_not_fit_is_refused_before_anybody_is_asked() {
    let f = herd(FAST).await;
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;
    let d = Dirs::new();
    let to = on(&f.herd.peer_id(), &d.at("there/huge"));
    let ack = asks(&mut agent, mine("/x/huge", 1 << 60), to).await;
    let said = ack["message"].as_str().unwrap();
    assert!(
        said.starts_with("no space on peer: the copy is 1152921.5 TB and "),
        "{said}"
    );
}

/// What was allowed is where the path led when it was asked about, not whatever stands there by the
/// time the bytes come.
#[tokio::test(flavor = "multi_thread")]
async fn a_path_that_leads_elsewhere_once_it_is_allowed_is_refused() {
    let f = herd(FAST).await;
    let hub = f.herd.c.h.node.node_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    for node in [f.herd.peer_id(), hub] {
        let d = Dirs::new();
        d.write("there/secret", b"secret");
        let allowed = d.write("there/allowed", b"fine");
        let ack = asks(&mut agent, on(&node, &allowed), json!({ "path": "/x" })).await;
        let ticket = format!("/api/copy/{}", ack["copy"]["ticket"].as_str().unwrap());
        std::fs::remove_file(&allowed).unwrap();
        symlink("secret", &allowed).unwrap();
        let (status, said) = api(&f, agent.token(), "GET", &ticket, None).await;
        assert!(status.contains("409"), "{status} {said}");

        std::fs::create_dir(d.at("there/dir")).unwrap();
        let ack = asks(&mut agent, mine("/x", 1), on(&node, &d.at("there/dir/x"))).await;
        let ticket = format!("/api/copy/{}", ack["copy"]["ticket"].as_str().unwrap());
        std::fs::remove_dir(d.at("there/dir")).unwrap();
        std::fs::create_dir(d.at("there/other")).unwrap();
        symlink("other", d.at("there/dir")).unwrap();
        let (_, said) = api(&f, agent.token(), "POST", &ticket, None).await;
        let why = said["error"].as_str().unwrap_or_default();
        assert!(
            why.contains("leads somewhere else than when it was allowed"),
            "{said}"
        );
        assert!(d.listing("there/other").is_empty());
    }
}

/// Starts a copy over a link slow enough to be caught at it, and returns once the peer is writing.
async fn under_way(a: &Agent, d: &Dirs) -> tokio::task::JoinHandle<(String, bool)> {
    let from = d.write("here/big", &bytes(16 * MIB));
    let args = json!({ "from": from, "to": format!("peer:{}", d.at("there/dir/big")) });
    let copying = tokio::spawn({
        let peer = a.mcp.peer().clone();
        async move { crate::mcp::call_as(&peer, "kampr_copy", args).await }
    });
    let writing = async {
        while d.listing("there/dir").is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(LONG, writing)
        .await
        .expect("a copy under way");
    copying
}

/// How much of a copy under way into `dir` is on the disk.
fn landed(d: &Dirs, dir: &str) -> u64 {
    let stages = std::fs::read_dir(d.at(dir)).into_iter().flatten().flatten();
    let written = stages.filter_map(|stage| std::fs::metadata(stage.path().join("root")).ok());
    written.map(|meta| meta.len()).sum()
}

/// Order rather than time: the whole file would have to land before a key queued behind it did.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_for_a_pane_crosses_while_a_copy_does() {
    let mut a = Agent::over(Fixture::start_tweaked(|_| {}).await).await;
    let pane = a.f.pane().await;
    let d = Dirs::new();
    let copying = under_way(&a, &d).await;
    // By now a hub that read ahead of the link would have the rest of it queued.
    while landed(&d, "there/dir") < 2 * MIB as u64 {
        assert!(!copying.is_finished(), "the copy ended early");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    a.f.client
        .send(json!({ "t": "input", "pane": pane, "text": "KEYSTROKE\n", "typed": true }))
        .await;
    a.f.client.shows(&pane, "KEYSTROKE").await;
    let landed = landed(&d, "there/dir");
    assert!(
        !copying.is_finished() && landed > 0 && landed < 15 * MIB as u64,
        "the key got through once {landed} bytes had"
    );
    copying.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_lost_half_way_leaves_nothing_and_is_said() {
    let a = Agent::over(Fixture::start_tweaked(|_| {}).await).await;
    let d = Dirs::new();
    let copying = under_way(&a, &d).await;
    a.f.herd.cut();
    let (said, failed) = tokio::time::timeout(LONG, copying)
        .await
        .expect("an end")
        .unwrap();
    assert!(
        failed && said.contains("the link to peer dropped part way"),
        "{said}"
    );
    d.until_empty("there").await;
}

/// The bytes come from the peer, so the hub's end of the link is not what holds them back: the
/// file is, by being too big to cross before the link is cut.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_lost_half_way_through_a_copy_here_leaves_nothing_here() {
    let a = Agent::over(herd(FAST).await).await;
    let d = Dirs::new();
    let from = d.at("there/huge");
    std::fs::File::create(&from).unwrap().set_len(8 << 30).unwrap();
    let args = json!({ "from": format!("peer:{from}"), "to": d.at("here/huge") });
    let peer = a.mcp.peer().clone();
    let copying = tokio::spawn(async move { crate::mcp::call_as(&peer, "kampr_copy", args).await });
    let writing = async {
        while d.listing("here").is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(LONG, writing)
        .await
        .expect("a copy under way");
    a.f.herd.cut();
    let (said, failed) = tokio::time::timeout(LONG, copying)
        .await
        .expect("an end")
        .unwrap();
    assert!(
        failed && said.contains("the link to peer dropped part way"),
        "{said}"
    );
    d.until_empty("here").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_turned_down_to_look_only_ends_the_copy_it_is_making() {
    let a = Agent::over(Fixture::start_tweaked(|_| {}).await).await;
    let d = Dirs::new();
    let copying = under_way(&a, &d).await;
    mode(&a.f, "read_only").await;
    let (said, failed) = tokio::time::timeout(LONG, copying)
        .await
        .expect("an end")
        .unwrap();
    assert!(
        failed && said.contains("made read-only while the copy ran"),
        "{said}"
    );
    d.until_empty("there").await;
}

/// A node from before copies lists no `file.copy`, and is named rather than sent something it would
/// take for an upload.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_too_old_to_copy_is_named() {
    use kampr_mesh::Outgoing;
    let a = Agent::over(herd(FAST).await).await;
    let c = &a.f.herd.c;
    let store = c.h.node.auth.store().clone();
    let enrolled = store
        .mesh()
        .enrol(
            &"5".repeat(64),
            "01JOLD",
            "old",
            kampr_auth::MeshRole::Peer,
            None,
            kampr_auth::now(),
        )
        .await
        .unwrap();
    let (hub_side, peer_side) = kampr_mesh::transport::pair();
    let (out, incoming) = hub_side.split();
    let accepted = kampr_mesh::handshake::Accepted {
        node: enrolled,
        build: "0.1.196".into(),
        enrolled: false,
        store,
    };
    let peers = c.h.node.peers.clone();
    let serving = tokio::spawn(async move { peers.serve(accepted, out, incoming).await });
    let (mut old, _incoming) = peer_side.split();
    let caps = json!({ "attachments": true, "upload": true });
    assert!(
        old.send(json!({ "t": "hello", "node_id": "01JOLD", "caps": caps }).to_string())
            .await
    );
    let node = json!({ "id": "01JOLD", "name": "old", "kind": "local", "online": true, "reachable": true,
                       "build": "0.1.196", "ops": ["history.list"] });
    assert!(
        old.send(json!({ "t": "herd", "nodes": [node], "panes": [] }).to_string())
            .await
    );
    tokio::time::timeout(LONG, async {
        while !a.ok("kampr_nodes", json!({})).await.contains("old (reachable") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the old node in the herd");
    let d = Dirs::new();
    let file = d.write("here/file", b"x");
    for (from, to) in [
        (file, "old:/tmp/x".to_string()),
        ("old:/etc/hosts".into(), d.at("here/x")),
    ] {
        let (said, failed) = a.call("kampr_copy", json!({ "from": from, "to": to })).await;
        assert!(
            failed && said.contains("old runs Kampr 0.1.196, which is too old to copy files"),
            "{said}"
        );
    }
    serving.abort();
}
