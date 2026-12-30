//! docs/37 §8: a branch's own pull request, read by the machine that was let in.

use super::{Desk, Machine, by, date};
use crate::paste_mesh::connect;
use kampr_auth::Role;
use serde_json::{Value, json};
use std::time::Duration;

const KLAXON: &str = "github.com/Work/klaxon";

fn bot(login: &str) -> Value {
    json!({ "__typename": "Bot", "login": login })
}

/// One of a branch's pull requests, from `from`'s copy of the repository.
fn from(number: u64, from: &str, state: &str, days_ago: i64) -> Value {
    into("Work/klaxon", number, from, state, days_ago)
}

fn into(repo: &str, number: u64, from: &str, state: &str, days_ago: i64) -> Value {
    json!({
        "id": format!("PR_{number}"), "number": number, "title": "A\u{1b} change", "state": state, "isDraft": false,
        "url": format!("https://{KLAXON}/pull/{number}"), "createdAt": date(days_ago), "author": by("sam"),
        "headRepository": { "nameWithOwner": format!("{from}/klaxon") }, "repository": { "nameWithOwner": repo },
    })
}

impl Machine {
    fn answers(&self, name: &str, data: Value) {
        self.put(name, &json!({ "data": data }).to_string());
    }

    fn has(&self, pulls: &[Value]) {
        self.repository(pulls, &[], Value::Null);
    }

    fn repository(&self, pulls: &[Value], of_ref: &[Value], parent: Value) {
        self.answers(
            "branch",
            json!({ "repository": {
                "nameWithOwner": "Work/klaxon", "defaultBranchRef": { "name": "main" },
                "pullRequests": { "nodes": pulls }, "parent": parent,
                "ref": { "associatedPullRequests": { "nodes": of_ref } },
            } }),
        );
    }

    fn checked(&self, name: &str, state: &str, next: bool, contexts: Value) {
        let page = json!({ "hasNextPage": next, "endCursor": "more" });
        let rollup = json!({ "state": state, "contexts": { "pageInfo": page, "nodes": contexts } });
        self.answers(
            name,
            json!({ "node": { "commits": { "nodes": [{ "commit": { "statusCheckRollup": rollup } }] } } }),
        );
    }

    fn threaded(&self, name: &str, next: bool, threads: &[Value]) {
        let page = json!({ "hasNextPage": next, "endCursor": "more" });
        self.answers(
            name,
            json!({ "node": { "reviewThreads": { "totalCount": 250, "pageInfo": page, "nodes": threads } } }),
        );
    }

    fn said(&self, verdicts: Value, remarks: Value, comments: Value) {
        self.answers(
            "said",
            json!({ "node": {
                "reviewDecision": "CHANGES_REQUESTED",
                "verdicts": { "totalCount": 2, "nodes": verdicts }, "remarks": { "nodes": remarks },
                "comments": { "totalCount": 9, "nodes": comments },
            } }),
        );
    }

    /// A pull request nobody has said anything about.
    fn quiet(&self, pull: Value) {
        self.has(&[pull]);
        self.answers(
            "checks",
            json!({ "node": { "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] } } }),
        );
        self.answers(
            "threads",
            json!({ "node": { "reviewThreads": { "totalCount": 0, "nodes": [] } } }),
        );
        let none = json!({ "totalCount": 0, "nodes": [] });
        self.answers(
            "said",
            json!({ "node": { "verdicts": none, "remarks": none, "comments": none } }),
        );
    }

    fn looks(&self) -> usize {
        let bodies = std::fs::read_to_string(self.at("bodies")).unwrap_or_default();
        bodies
            .lines()
            .filter(|body| body.contains("headRefName:"))
            .count()
    }
}

impl Desk {
    async fn one(&mut self, branch: &str, mode: Option<&str>) -> Value {
        self.op(
            "prs.one",
            json!({ "name": KLAXON, "args": [branch], "mode": mode }),
        )
        .await
    }
}

fn run(id: &str, name: &str, conclusion: &str, minutes: u8) -> Value {
    json!({
        "__typename": "CheckRun", "id": id, "name": name, "status": "COMPLETED", "conclusion": conclusion,
        "detailsUrl": format!("https://x/{id}"), "title": null, "summary": null,
        "startedAt": format!("2026-12-30T10:{minutes:02}:00Z"),
        "checkSuite": { "workflowRun": { "event": "push", "workflow": { "name": "test" } } },
    })
}

fn comment(who: Value, text: &str) -> Value {
    json!({ "state": "SUBMITTED", "isMinimized": false, "body": text, "url": "https://x/c", "createdAt": "2026-12-30T10:00:00Z", "author": who })
}

fn thread(id: &str, path: &str, line: Option<u32>, resolved: bool, comments: &[Value]) -> Value {
    json!({
        "id": id, "path": path, "line": line, "startLine": line.map(|l| l.saturating_sub(2)), "diffSide": "RIGHT", "subjectType": "LINE",
        "isResolved": resolved, "isOutdated": line.is_none(), "comments": { "nodes": comments },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_branchs_pull_request_comes_with_its_checks_its_threads_and_what_was_said() {
    let mut desk = Desk::start().await;
    let peer = &desk.peer;
    peer.quiet(from(228, "Work", "OPEN", 3));
    let mut titled = run("R4", "bench", "FAILURE", 1);
    titled["title"] = json!("Slower by 5%");
    titled["checkSuite"] = json!({ "workflowRun": null });
    let mut going = run("R5", "slow", "", 1);
    (going["status"], going["conclusion"]) = (json!("IN_PROGRESS"), Value::Null);
    peer.checked(
        "checks",
        "FAILURE",
        true,
        json!([
            run("R1", "unit", "FAILURE", 1),
            run("R2", "lint", "FAILURE", 1),
            run("R3", "lint", "SUCCESS", 9),
            run("R6", "docs", "SKIPPED", 1),
            going,
        ]),
    );
    peer.checked(
        "checks2",
        "FAILURE",
        false,
        json!([
            titled,
            { "__typename": "StatusContext", "context": "ci/old", "state": "ERROR", "targetUrl": "https://x/old", "description": "It broke" },
            { "__typename": "StatusContext", "context": "ci/fine", "state": "SUCCESS", "targetUrl": null, "description": null },
            { "__typename": "StatusContext", "context": "ci/wait", "state": "PENDING", "targetUrl": null, "description": null },
        ]),
    );
    let note = |level: &str, text: &str| json!({ "path": "src/a.rs", "location": { "start": { "line": 42 } }, "annotationLevel": level, "message": text });
    peer.answers(
        "notes",
        json!({ "nodes": [{ "id": "R1", "annotations": { "nodes": [note("WARNING", "old node"), note("FAILURE", "3 != 4")] } }] }),
    );
    let mut unsent = comment(by("dana"), "not sent yet");
    unsent["state"] = json!("PENDING");
    let mut hidden = comment(by("eve"), "spam");
    hidden["isMinimized"] = json!(true);
    let mut old = thread(
        "T4",
        "src/a.rs",
        Some(9),
        false,
        &[comment(bot("linter"), "tidy")],
    );
    (old["diffSide"], old["startLine"]) = (json!("LEFT"), json!(9));
    let mut whole = thread(
        "T5",
        "src/b.rs",
        Some(1),
        false,
        &[comment(Value::Null, "why this file?")],
    );
    whole["subjectType"] = json!("FILE");
    peer.threaded(
        "threads",
        true,
        &[
            thread("T1", "src/a.rs", Some(3), true, &[comment(by("sam"), "done")]),
            thread("T2", "src/z.rs", None, false, &[comment(by("sam"), "gone")]),
            thread(
                "T3",
                "src/a.rs",
                Some(42),
                false,
                &[
                    comment(by("sam"), "Say\r\nwhy\u{7}"),
                    hidden.clone(),
                    comment(by("mo"), "Because"),
                ],
            ),
            thread("T0", "src/a.rs", Some(1), false, &[unsent]),
        ],
    );
    peer.threaded("threads2", false, &[old, whole]);
    let review = |who: Value, state: &str, at: i64, text: &str| json!({ "author": who, "state": state, "submittedAt": date(at), "body": text, "url": "https://x/r", "isMinimized": false });
    let mut plain = comment(bot("cover"), "80%");
    plain["createdAt"] = json!(date(3));
    peer.said(
        json!([
            review(by("kim"), "APPROVED", 4, ""),
            review(by("sam"), "CHANGES_REQUESTED", 1, "Not yet")
        ]),
        json!([
            review(by("sam"), "COMMENTED", 2, " "),
            review(by("mo"), "DISMISSED", 2, "Was fine")
        ]),
        json!([plain, hidden]),
    );

    let ack = desk.one("feat/ospf", None).await;
    assert_eq!(ack["ok"], true, "{ack}");
    let pull = &ack["pull"];
    for (field, wanted) in [
        ("url", json!("https://github.com/Work/klaxon/pull/228")),
        ("number", json!(228)),
        ("title", json!("A change")),
        ("author", json!("sam")),
        ("state", json!("open")),
        ("review", json!("changes")),
        ("checks", json!("fail")),
        ("passed", json!(2)),
        ("pending", json!(2)),
        ("more", json!({ "threads": 244, "said": 7 })),
    ] {
        assert_eq!(pull[field], wanted, "{field}: {pull}");
    }
    assert!(pull["at"].as_i64() > Some(1_700_000_000), "{pull}");
    assert_eq!(
        pull["failing"],
        json!([
            { "name": "test / unit", "url": "https://x/R1", "notes": [{ "path": "src/a.rs", "line": 42, "text": "3 != 4" }] },
            { "name": "bench", "url": "https://x/R4", "summary": "Slower by 5%", "notes": [] },
            { "name": "ci/old", "url": "https://x/old", "summary": "It broke", "notes": [] },
        ]),
        "{pull}"
    );
    let word = |who: &str, bot: bool, text: &str| json!({ "who": who, "bot": bot, "when": 1798624800, "text": text });
    assert_eq!(
        pull["threads"],
        json!([
            { "id": "T4", "path": "src/a.rs", "line": 9, "side": "old", "resolved": false, "outdated": false, "url": "https://x/c", "said": [word("linter", true, "tidy")] },
            { "id": "T3", "path": "src/a.rs", "line": 42, "from": 40, "side": "new", "resolved": false, "outdated": false, "url": "https://x/c",
              "said": [word("sam", false, "Say\nwhy"), word("mo", false, "Because")] },
            { "id": "T5", "path": "src/b.rs", "side": "new", "resolved": false, "outdated": false, "url": "https://x/c", "said": [word("ghost", false, "why this file?")] },
            { "id": "T2", "path": "src/z.rs", "side": "new", "resolved": false, "outdated": true, "url": "https://x/c", "said": [word("sam", false, "gone")] },
            { "id": "T1", "path": "src/a.rs", "line": 3, "from": 1, "side": "new", "resolved": true, "outdated": false, "url": "https://x/c", "said": [word("sam", false, "done")] },
        ]),
        "{pull}"
    );
    let said = pull["said"].as_array().expect("what was said").iter();
    let said: Vec<Value> = said
        .map(|s| json!([s["who"], s["bot"], s["how"], s["text"]]))
        .collect();
    assert_eq!(
        json!(said),
        json!([
            ["kim", false, "approved", ""],
            ["cover", true, "commented", "80%"],
            ["mo", false, "commented", "Was fine"],
            ["sam", false, "changes", "Not yet"],
        ])
    );
    assert!(!ack.to_string().contains("secret"), "{ack}");

    std::fs::remove_file(desk.peer.at("notes")).expect("the notes");
    let ack = desk.one("another", None).await;
    let names = ack["pull"]["failing"].as_array().map(Vec::len);
    assert_eq!(names, Some(3), "a failing check without its notes: {ack}");
    assert_eq!(desk.hub.looks(), 0, "a machine that was not let in is not asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_one_is_the_branchs_then_its_own_then_the_newest() {
    let mut desk = Desk::start().await;
    let parent = json!({ "nameWithOwner": "Up/klaxon", "pullRequests": { "nodes": [into("Up/klaxon", 9, "Work", "OPEN", 5), into("Up/klaxon", 10, "eve", "OPEN", 1)] } });
    type Case<'a> = (&'a str, &'a str, Vec<Value>, Vec<Value>, Value, Value);
    let cases: Vec<Case> = vec![
        ("none", "feat", vec![], vec![], Value::Null, Value::Null),
        (
            "open over newer",
            "feat",
            vec![from(1, "Work", "OPEN", 9), from(2, "Work", "CLOSED", 1)],
            vec![],
            Value::Null,
            json!(1),
        ),
        (
            "the newest of two that are over",
            "feat",
            vec![from(3, "Work", "MERGED", 9), from(4, "Work", "CLOSED", 1)],
            vec![],
            Value::Null,
            json!(4),
        ),
        (
            "a fork's",
            "feat",
            vec![from(5, "sam", "OPEN", 1), from(6, "Work", "MERGED", 2)],
            vec![],
            Value::Null,
            json!(5),
        ),
        (
            "its own over a newer fork's",
            "feat",
            vec![from(7, "sam", "OPEN", 1), from(8, "Work", "OPEN", 2)],
            vec![],
            Value::Null,
            json!(8),
        ),
        (
            "a stranger's main is not this one's",
            "main",
            vec![from(5, "sam", "OPEN", 1)],
            vec![],
            Value::Null,
            Value::Null,
        ),
        (
            "one a fork opened on its parent, and nobody else's there",
            "feat",
            vec![],
            vec![],
            parent,
            json!(9),
        ),
        (
            "somebody else's on the parent",
            "feat",
            vec![],
            vec![],
            json!({ "nameWithOwner": "Up/klaxon", "pullRequests": { "nodes": [into("Up/klaxon", 10, "eve", "OPEN", 1)] } }),
            Value::Null,
        ),
        (
            "one only the branch itself names, and not what a stranger pulls from it",
            "main",
            vec![from(5, "sam", "OPEN", 1)],
            vec![
                into("eve/klaxon", 12, "Work", "OPEN", 1),
                from(11, "Work", "OPEN", 3),
            ],
            Value::Null,
            json!(11),
        ),
    ];
    for (what, branch, pulls, of_ref, parent, wanted) in cases {
        desk.peer.quiet(from(0, "Work", "OPEN", 1));
        desk.peer.repository(&pulls, &of_ref, parent);
        let args = json!([desk.id(), "Work/klaxon", branch]);
        let ack = desk
            .client
            .manage(json!({ "op": "prs.look", "node": desk.herd.peer_id(), "args": args }))
            .await;
        assert_eq!(ack["ok"], true, "{what}: {ack}");
        assert!(
            ack.as_object().is_some_and(|ack| ack.contains_key("pull")),
            "{what}: {ack}"
        );
        assert_eq!(ack["pull"]["number"], wanted, "{what}: {ack}");
    }
    desk.peer.has(&[]);
    let ack = desk.one("feat", None).await;
    assert_eq!(
        (&ack["ok"], ack.get("pull")),
        (&json!(true), Some(&Value::Null)),
        "{ack}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn one_read_answers_everybody_for_a_while_and_refresh_asks_again() {
    let mut desk = Desk::start().await;
    desk.peer.quiet(from(1, "Work", "OPEN", 1));
    desk.peer.put("slow", "1");
    let mut other = connect(&desk.herd, Role::Readonly).await;
    let hub = desk.herd.c.h.node.node_id().to_string();
    let both = json!({ "op": "prs.one", "node": hub, "name": KLAXON, "args": ["feat"] });
    let shouted = json!({ "op": "prs.one", "node": hub, "name": "GitHub.com/work/Klaxon", "args": ["feat"], "mode": "fresh" });
    let (a, b) = tokio::join!(desk.client.manage(both), other.manage(shouted));
    for ack in [&a, &b] {
        assert_eq!(ack["pull"]["number"], 1, "{ack}");
    }
    assert_eq!(desk.peer.looks(), 1, "asked together");
    desk.one("feat", None).await;
    assert_eq!(desk.peer.looks(), 1, "asked again soon after");
    desk.one("other", None).await;
    assert_eq!(desk.peer.looks(), 2, "another branch");

    tokio::time::sleep(Duration::from_millis(5100)).await;
    desk.one("feat", None).await;
    assert_eq!(desk.peer.looks(), 2, "still under half a minute");
    desk.one("feat", Some("fresh")).await;
    assert_eq!(desk.peer.looks(), 3, "asked for");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_machine_is_asked_where_one_fails_and_what_nobody_reads_is_said() {
    let mut desk = Desk::start().await;
    desk.peer.is_let_in_to(&["iflix"]);
    let ack = desk
        .op(
            "prs.one",
            json!({ "name": "github.com/iflix/player", "args": ["feat"] }),
        )
        .await;
    assert_eq!(ack["code"], "bad_request", "{ack}");
    let why = ack["message"].as_str().expect("a reason");
    assert!(
        why.contains("iflix/player") && why.contains("Could not resolve"),
        "{why}"
    );
    assert_eq!(
        (desk.hub.looks(), desk.peer.looks()),
        (1, 1),
        "both were let in to it"
    );

    // The chosen one is tried first, and which that is does not matter here: only one can answer.
    for (works, number) in [(&desk.hub, 4), (&desk.peer, 6)] {
        works.quiet(from(number, "iflix", "OPEN", 1));
        let name = format!("github.com/iflix/{number}");
        let op =
            json!({ "op": "prs.one", "node": desk.herd.c.h.node.node_id(), "name": name, "args": ["feat"] });
        let ack = desk.client.manage(op).await;
        assert_eq!(ack["pull"]["number"], number, "{ack}");
        std::fs::remove_file(works.at("branch")).expect("its branch");
    }

    let ack = desk.one("feat", None).await;
    assert_eq!(ack["ok"], false, "{ack}");
    let why = ack["message"].as_str().expect("a reason");
    assert!(why.contains("work needs SSO") && why.contains("dana"), "{why}");
    desk.peer.is_let_in_to(&["iflix", "Work"]);
    desk.peer.quiet(from(5, "Work", "OPEN", 1));
    tokio::time::sleep(Duration::from_millis(15100)).await;
    assert_eq!(
        desk.one("feat", None).await["ok"],
        false,
        "nobody pressed anything"
    );
    tokio::time::sleep(Duration::from_millis(5100)).await;
    let ack = desk.one("feat", Some("fresh")).await;
    assert_eq!(ack["pull"]["number"], 5, "let in since: {ack}");

    for (name, args) in [
        (KLAXON, json!([])),
        (KLAXON, json!([" "])),
        ("Work/klaxon", json!(["feat"])),
        ("github.com/a/b/c", json!(["feat"])),
    ] {
        let ack = desk.op("prs.one", json!({ "name": name, "args": args })).await;
        assert_eq!(ack["code"], "bad_request", "{name} {args}: {ack}");
    }
    let ack = desk
        .op("prs.one", json!({ "name": "git.example/a/b", "args": ["feat"] }))
        .await;
    let why = ack["message"].as_str().unwrap_or_default();
    assert!(why.contains("git.example"), "{ack}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_role_reads_a_branchs_pull_request_and_the_machine_names_its_half() {
    let mut desk = Desk::start().await;
    desk.peer.quiet(from(1, "Work", "OPEN", 1));
    let (hub, peer) = (desk.herd.c.h.node.node_id().to_string(), desk.herd.peer_id());
    let ops = desk.client.nodes[&peer]["ops"].clone();
    for op in ["prs.look", "git.where"] {
        assert!(
            ops.as_array().is_some_and(|ops| ops.iter().any(|o| o == op)),
            "{op}: {ops}"
        );
    }
    let hello = desk.client.others.iter().find(|m| m["t"] == "hello");
    let hello = hello.expect("a hello");
    assert_eq!(hello["caps"]["prs.one"], true, "{hello}");
    let id = desk.id();
    for role in [Role::Readonly, Role::Agent] {
        let mut client = connect(&desk.herd, role).await;
        for op in [
            json!({ "op": "prs.one", "node": hub, "name": KLAXON, "args": ["feat"] }),
            json!({ "op": "prs.look", "node": peer, "args": [id, "Work/klaxon", "feat"] }),
            json!({ "op": "git.where", "node": peer, "args": ["/"] }),
        ] {
            let ack = client.manage(op).await;
            assert_eq!(ack["ok"], true, "{role:?}: {ack}");
        }
    }
    let told = |args: Value| json!({ "op": "prs.look", "node": peer, "args": args });
    for args in [
        json!([]),
        json!([id, "klaxon", "feat"]),
        json!([id, "Work/klaxon"]),
        json!(["nobody", "Work/klaxon", "feat"]),
    ] {
        let ack = desk.client.manage(told(args)).await;
        assert_eq!(ack["code"], "bad_request", "{ack}");
    }
}
