//! docs/38 through a hub: something happens on or to one machine, and a rule kept by the hub does
//! something else on another.

use crate::limits::request;
use crate::native::Client;
use crate::paste_mesh::connect;
use crate::prs::{Desk, by, date, pull};
use kampr_auth::Role;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// Another read within this is given the last one (docs/37 §3).
const JUST_NOW: Duration = Duration::from_millis(5100);

fn asked(number: u64) -> Value {
    pull(
        number,
        "sam",
        json!([{ "__typename": "ReviewRequestedEvent", "createdAt": date(0), "actor": by("sam"), "requestedReviewer": { "login": "dana" } }]),
    )
}

/// What a run wrote down: each of its arguments on a line.
fn writes(node: &str, dir: &Path, file: &str, field: &str) -> Value {
    let line = format!("printf '%s\\n' \"$1\" >> {file}");
    json!({ "act": "run", "node": node, "args": ["sh", "-c", line, "sh", field], "cwd": dir })
}

async fn wrote(client: &mut Client, path: &Path) -> String {
    client
        .until("a run's file", |_| {
            std::fs::read_to_string(path).ok().filter(|s| !s.is_empty())
        })
        .await
}

async fn note(client: &mut Client, what: &str, want: impl Fn(&Value) -> bool) -> Value {
    client
        .until(what, |c| {
            let notes = c
                .others
                .iter()
                .rev()
                .filter(|m| m["t"] == "notice")
                .map(|m| &m["note"]);
            notes.filter(|n| n["kind"] == "rule").find(|n| want(n)).cloned()
        })
        .await
}

async fn press(desk: &Desk, token: &str, id: &Value, key: &str) -> (String, Value) {
    let auth = format!("Bearer {token}");
    let body = json!({ "id": id, "key": key }).to_string();
    let headers = [("Authorization", auth.as_str())];
    request(&desk.herd.c.h.origin, "POST", "/api/act", &headers, Some(&body)).await
}

impl Desk {
    async fn set(&mut self, rule: Value) -> String {
        let ack = self.op("auto.set", json!({ "rule": rule })).await;
        assert_eq!(ack["ok"], true, "{ack}");
        ack["id"].as_str().expect("an id").to_string()
    }

    async fn autos(&mut self) -> Value {
        self.op("auto.list", json!({})).await["autos"].clone()
    }

    /// The outcomes logged for a rule, once there are as many as `count`.
    async fn logged(&mut self, rule: &str, count: usize) -> Vec<Value> {
        for _ in 0..400 {
            let autos = self.autos().await;
            let log = autos["log"].as_array().expect("a log").iter();
            let of: Vec<Value> = log.filter(|l| l["rule"] == rule).cloned().collect();
            if of.len() >= count {
                return of;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{rule} never came to {count}: {}", self.autos().await["log"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_asked_for_runs_there_or_waits_to_be_allowed_and_once_each() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    let dir = desk.peer.at("");
    let first = asked(1);
    desk.peer.finds("direct", 1, std::slice::from_ref(&first));
    desk.list(None).await;

    let on = json!([{ "field": "repo", "is": "like", "value": "work/*" }]);
    let rule = |name: &str, start: &str, file: &str| {
        json!({
            "name": name, "on": ["pr.asked"], "when": on, "start": start,
            "do": [{ "act": "notify" }, writes(&node, &dir, file, "{url}")],
        })
    };
    let runs = desk.set(rule("Review it", "auto", "ran")).await;
    let asks = desk.set(rule("Ask me", "tap", "allowed")).await;
    let other = json!([{ "field": "repo", "is": "not", "value": "work/klaxon" }]);
    let never = desk
        .set(json!({ "name": "Elsewhere", "on": ["pr.asked"], "when": other, "start": "auto", "do": [writes(&node, &dir, "ran", "no")] }))
        .await;
    desk.client.send(json!({ "t": "notices.watch" })).await;

    tokio::time::sleep(JUST_NOW).await;
    desk.peer.finds("direct", 2, &[first, asked(2)]);
    desk.list(Some("fresh")).await;
    let url = "https://github.com/Work/klaxon/pull/2\n";
    assert_eq!(
        wrote(&mut desk.client, &desk.peer.at("ran")).await,
        url,
        "not for the one that stood already"
    );

    let started = note(&mut desk.client, "the run", |n| {
        n["title"] == "Review it: started"
    })
    .await;
    assert!(
        started["pane"].as_str().is_some_and(|p| p.starts_with(&node)),
        "{started}"
    );
    let plain = note(&mut desk.client, "the built-in rule", |n| {
        n["title"] == "sam asked for your review"
    })
    .await;
    assert_eq!(
        (&plain["url"], &plain["body"]),
        (&json!(url.trim()), &json!("klaxon#2 A change")),
        "{plain}"
    );

    let waiting = note(&mut desk.client, "the question", |n| n["act"].is_object()).await;
    assert_eq!(waiting["title"], "Ask me?", "{waiting}");
    assert!(!desk.peer.at("allowed").exists(), "nobody has said so");
    let id = &waiting["act"]["id"];
    let readonly = connect(&desk.herd, Role::Readonly).await.token().to_string();
    let full = desk.client.token().to_string();
    for (token, key, status) in [
        (&readonly, "run", "403"),
        (&full, "sudo", "409"),
        (&full, "run", "200"),
        (&full, "run", "409"),
    ] {
        let (said, why) = press(&desk, token, id, key).await;
        assert!(said.contains(status), "{key}: {said} {why}");
    }
    assert_eq!(wrote(&mut desk.client, &desk.peer.at("allowed")).await, url);
    let tag = &waiting["tag"];
    note(&mut desk.client, "the question taken down", |n| {
        n["tag"] == *tag && n["count"] == 0
    })
    .await;

    let tag = &plain["tag"];
    desk.op("prs.seen", json!({ "args": [url.trim()] })).await;
    note(&mut desk.client, "what was seen taken down", |n| {
        n["tag"] == *tag && n["count"] == 0
    })
    .await;

    tokio::time::sleep(JUST_NOW).await;
    desk.list(Some("fresh")).await;
    for (rule, times) in [(&runs, 1), (&asks, 1), (&never, 0)] {
        assert_eq!(desk.logged(rule, times).await.len(), times, "{rule}");
    }
    assert_eq!(desk.autos().await["waiting"], json!([]));
    assert_eq!(
        std::fs::read_to_string(desk.peer.at("ran")).unwrap(),
        url,
        "done twice"
    );
}

fn fire(desk: &Desk, name: &str, fields: Value) -> String {
    let event = json!({ "hook_event_name": "KamprFire", "name": name, "fields": fields });
    let said = kampr_client::hooks::exchange(&desk.peer.at("hooks.sock"), event.to_string().as_bytes());
    String::from_utf8(said.expect("an answer")).expect("text")
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_peer_fires_sets_off_a_rule_and_what_a_rule_starts_does_not() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    let dir = desk.peer.at("");
    let prod = json!([{ "field": "env", "is": "is", "value": "prod" }]);
    let deploy = desk
        .set(json!({
            "name": "Deployed", "on": ["fired"], "when": prod, "start": "auto", "once": true,
            "do": [writes(&node, &dir, "deployed", "{env} {name}")],
        }))
        .await;
    let runs = writes(&node, &dir, "looped", "again");
    let looped = desk
        .set(json!({ "name": "Loop", "on": ["run.finished"], "start": "auto", "do": [runs] }))
        .await;
    let told = desk
        .set(json!({
            "name": "Finished", "on": ["run.finished"], "start": "auto", "do": [{ "act": "notify" }],
            "when": [{ "field": "rule", "is": "is", "value": "Deployed" }],
        }))
        .await;

    // A peer's panes are not news until the hub has known it a while.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(fire(&desk, "deploy-done", json!({ "env": "test" })), "ok");
    for env in ["prod", "prod"] {
        assert_eq!(fire(&desk, "deploy-done", json!({ "env": env })), "ok");
    }
    assert!(fire(&desk, "no spaces", json!({})).contains("a name is"));
    assert!(fire(&desk, "x", json!({ "Bad": "1" })).contains("not a field's name"));

    assert_eq!(
        wrote(&mut desk.client, &desk.peer.at("deployed")).await,
        "prod deploy-done\n"
    );
    let finished = desk.logged(&told, 1).await;
    assert_eq!(finished[0]["outcome"], "done", "{finished:?}");
    assert_eq!(desk.logged(&deploy, 1).await.len(), 1);
    assert!(desk.logged(&looped, 0).await.is_empty());
    assert_eq!(
        std::fs::read_to_string(desk.peer.at("deployed")).unwrap(),
        "prod deploy-done\n"
    );
    let autos = desk.autos().await;
    let mut triggers = autos["triggers"].as_array().unwrap().iter();
    let fired = triggers.find(|t| t["name"] == "fired").unwrap();
    let fields = fired["fields"].as_array().unwrap();
    assert!(
        fields.iter().any(|f| f["name"] == "env"),
        "what it was given cannot be picked: {fired}"
    );
    assert!(autos["fills"].as_array().unwrap().contains(&json!("env")));
    let left: Vec<&Value> = autos["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["id"] == *deploy)
        .collect();
    assert!(left.is_empty(), "a rule for once is still there");
}

fn held(dir: &Path) -> String {
    format!(
        "echo \"$1\" >> {0}/began; while [ ! -e {0}/go ]; do sleep 0.05; done; echo \"$1\" >> {0}/ended",
        dir.display()
    )
}

fn lines(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

impl Desk {
    /// The queue, once it looks like this.
    async fn queue(&mut self, what: &str, is: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        for _ in 0..400 {
            let queue = self.autos().await["queue"].as_array().expect("a queue").clone();
            if is(&queue) {
                return queue;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the queue was never {what}: {}", self.autos().await["queue"]);
    }
}

async fn until_lines(path: &Path, count: usize) -> Vec<String> {
    for _ in 0..400 {
        if lines(path).len() >= count {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    lines(path)
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_go_one_after_another_or_together_as_the_rule_says() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    for (at_once, first) in [(1, 1), (2, 2), (0, 4)] {
        let dir = desk.peer.at(&format!("at-once-{at_once}"));
        std::fs::create_dir_all(&dir).unwrap();
        let run = json!({ "act": "run", "node": node, "args": ["sh", "-c", held(&dir), "sh", "{n}"] });
        let rule = desk
            .set(json!({ "name": "Hold", "on": ["fired"], "start": "auto", "at_once": at_once, "do": [run] }))
            .await;
        for n in 1..=4 {
            assert_eq!(fire(&desk, "held", json!({ "n": n.to_string() })), "ok");
        }
        let began = dir.join("began");
        until_lines(&began, first).await;
        let queue = desk.queue("as long as that", |q| q.len() == 4 - first).await;
        assert!(queue.iter().all(|q| q["why"] == "turn"), "{at_once}: {queue:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(lines(&began).len(), first, "{at_once} at once");
        if at_once == 1 {
            let last = queue.last().unwrap()["id"].clone();
            let ack = desk.op("auto.run", json!({ "id": last })).await;
            assert_eq!(ack["ok"], true, "{ack}");
            assert_eq!(until_lines(&began, 2).await, ["1", "4"], "out of turn");
            let next = desk.queue("two long", |q| q.len() == 2).await[0]["id"].clone();
            let ack = desk.op("auto.dismiss", json!({ "id": next })).await;
            assert_eq!(ack["ok"], true, "{ack}");
        }
        std::fs::write(dir.join("go"), "").unwrap();
        let all = if at_once == 1 { 3 } else { 4 };
        let mut ended = until_lines(&dir.join("ended"), all).await;
        ended.sort();
        assert_eq!(ended.len(), all, "{at_once}: {ended:?}");
        assert_eq!(ended.contains(&"2".to_string()), at_once != 1, "{ended:?}");
        desk.op("auto.drop", json!({ "id": rule })).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_does_not_start_lets_the_next_one_go() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    let run = json!({ "act": "run", "node": node, "args": ["true"], "cwd": "/no/such/place" });
    let rule = desk
        .set(json!({ "name": "Nowhere", "on": ["fired"], "start": "auto", "do": [run] }))
        .await;
    for _ in 0..3 {
        assert_eq!(fire(&desk, "go", json!({})), "ok");
    }
    let began = std::time::Instant::now();
    let logged = desk.logged(&rule, 3).await;
    assert!(logged.iter().all(|l| l["outcome"] == "failed"), "{logged:?}");
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_waits_acts_once_for_the_newest_after_it_goes_quiet() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    let dir = desk.peer.at("");
    let run = writes(&node, &dir, "waited", "{name} {n}");
    let rule =
        json!({ "name": "Settle", "on": ["fired"], "start": "auto", "wait": 4, "most": 2, "do": [run] });
    let id = desk.set(rule.clone()).await;
    for (name, n) in [("push", "1"), ("other", "1"), ("push", "2"), ("push", "3")] {
        assert_eq!(fire(&desk, name, json!({ "n": n })), "ok");
    }
    desk.queue("waiting", |q| {
        q.len() == 2 && q.iter().all(|q| q["why"] == "wait" && q["due"].is_i64())
    })
    .await;
    let mut waited = until_lines(&dir.join("waited"), 2).await;
    waited.sort();
    assert_eq!(waited, ["other 1", "push 3"]);
    assert_eq!(
        desk.logged(&id, 2).await.len(),
        2,
        "what was folded in is not a run of its own"
    );

    for (what, change) in [("changed", json!({ "enabled": false })), ("dropped", json!(null))] {
        let id = desk.set(json!({ "name": "Settle", "on": ["fired"], "start": "auto", "wait": 60, "do": [run_of(&rule)] })).await;
        fire(&desk, "push", json!({ "n": "4" }));
        desk.queue("waiting", |q| q.len() == 1).await;
        match change.is_null() {
            true => drop(desk.op("auto.drop", json!({ "id": id })).await),
            false => {
                let off = json!({ "id": id, "name": "Settle", "on": ["fired"], "do": [run_of(&rule)], "enabled": false });
                desk.set(off).await;
            }
        }
        desk.queue(what, <[Value]>::is_empty).await;
    }
    let never = json!({ "name": "x", "on": ["agent.done"], "wait": 5, "do": [{ "act": "notify" }] });
    let ack = desk.op("auto.set", json!({ "rule": never })).await;
    assert!(
        ack["message"].as_str().is_some_and(|m| m.contains("cannot wait")),
        "{ack}"
    );
}

fn run_of(rule: &Value) -> Value {
    rule["do"][0].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_for_a_machine_that_is_away_is_done_when_it_is_back() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    let dir = desk.peer.at("");
    let rule = |name: &str, more: Value| {
        let mut rule = json!({ "name": name, "on": ["fired"], "do": [writes(&node, &dir, "back", name)] });
        rule.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        rule
    };
    let by_itself = desk
        .set(rule("itself", json!({ "start": "auto", "wait": 2 })))
        .await;
    desk.set(rule("allowed", json!({ "start": "tap" }))).await;
    assert_eq!(fire(&desk, "go", json!({})), "ok");
    desk.queue("waiting", |q| q.len() == 1).await;
    let waiting = desk.autos().await["waiting"][0]["id"].clone();
    desk.herd.cut();

    let queue = desk
        .queue("held for it", |q| q.iter().any(|q| q["why"] == "offline"))
        .await;
    assert_eq!(queue[0]["on"], "peer", "{queue:?}");
    let ack = desk.op("auto.run", json!({ "id": waiting })).await;
    assert_eq!(
        (&ack["ok"], &ack["queued"]),
        (&json!(true), &json!("offline")),
        "{ack}"
    );
    let held = desk.queue("both", |q| q.len() == 2).await;
    let ack = desk.op("auto.run", json!({ "id": held[0]["id"] })).await;
    assert_eq!(ack["queued"], "offline", "{ack}");
    assert_eq!(
        desk.autos().await["waiting"],
        json!([]),
        "a press is not asked for twice"
    );
    let now = json!({ "name": "now", "on": ["machine.online"], "do": [writes(&node, &dir, "back", "now")] });
    let hub = desk.herd.c.h.node.node_id().to_string();
    let ack = desk.op("auto.now", json!({ "rule": now, "key": hub })).await;
    assert_eq!(ack["queued"], "offline", "{ack}");
    assert!(lines(&dir.join("back")).is_empty());

    desk.herd.rejoin().await;
    let mut back = until_lines(&dir.join("back"), 3).await;
    back.sort();
    assert_eq!(back, ["allowed", "itself", "now"]);
    assert_eq!(desk.logged(&by_itself, 1).await[0]["outcome"], "done");
    desk.queue("done with", <[Value]>::is_empty).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_cannot_run_says_why_and_can_be_tried_again() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    desk.peer.finds("direct", 1, &[asked(1)]);
    desk.list(None).await;
    let url = "https://github.com/Work/klaxon/pull/1";
    let rule = json!({ "name": "Review", "on": ["pr.asked"], "do": [{ "act": "run", "node": "01NOBODY", "args": ["true"] }] });
    desk.client.send(json!({ "t": "notices.watch" })).await;

    let about = desk.op("auto.about", json!({ "key": url })).await;
    assert_eq!(about["about"]["fields"]["repo"], "Work/klaxon", "{about}");
    assert_eq!(about["about"]["rules"], json!(["prs"]), "{about}");
    let would = desk.op("auto.try", json!({ "rule": rule })).await;
    assert_eq!(would["would"].as_array().map(Vec::len), Some(1), "{would}");

    let ack = desk.op("auto.now", json!({ "rule": rule, "key": url })).await;
    assert_eq!(ack["ok"], false, "{ack}");
    let failed = note(&mut desk.client, "the failure", |n| {
        n["title"] == "Review did not run"
    })
    .await;
    assert_eq!(failed["act"]["choices"][0]["label"], "Try again", "{failed}");
    let waiting = desk.autos().await["waiting"].clone();
    assert_eq!(waiting[0]["id"], failed["act"]["id"], "{waiting}");
    let ack = desk.op("auto.dismiss", json!({ "id": waiting[0]["id"] })).await;
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(desk.autos().await["waiting"], json!([]));

    let mut good = rule.clone();
    let here = desk.peer.at("where");
    let says = format!("pwd > {}", here.display());
    good["do"][0] = json!({ "act": "run", "node": node, "args": ["sh", "-c", says], "cwd": "~/src" });
    let home = desk.herd.peer.config.journal_home();
    std::fs::create_dir_all(home.join("src")).unwrap();
    let ack = desk.op("auto.now", json!({ "rule": good, "key": url })).await;
    assert!(
        ack["pane"].as_str().is_some_and(|p| p.starts_with(&node)),
        "{ack}"
    );
    let ran_in = wrote(&mut desk.client, &here).await;
    assert_eq!(
        ran_in.trim(),
        home.join("src").canonicalize().unwrap().display().to_string()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rules_are_the_operators_to_write_and_the_built_in_ones_stay() {
    let mut desk = Desk::start().await;
    let hub = desk.herd.c.h.node.node_id().to_string();
    let rule = json!({ "name": "x", "on": ["agent.done"], "do": [{ "act": "notify" }] });
    for role in [Role::Readonly, Role::Agent] {
        let mut client = connect(&desk.herd, role).await;
        for op in [
            "auto.set",
            "auto.drop",
            "auto.pause",
            "auto.now",
            "auto.run",
            "auto.dismiss",
            "pane.say",
        ] {
            let ack = client
                .manage(json!({ "op": op, "node": hub, "rule": rule, "id": "done", "mode": "on", "key": "x", "text": "x" }))
                .await;
            assert_eq!(ack["code"], "not_writer", "{role:?} {op}: {ack}");
        }
        let ack = client.manage(json!({ "op": "auto.list", "node": hub })).await;
        assert_eq!(ack["ok"], true, "{role:?}: {ack}");
    }
    let ack = desk.op("auto.set", json!({ "rule": { "id": "new", "name": "x", "on": ["agent.done"], "do": [{ "act": "notify" }], "builtin": true } })).await;
    assert_eq!(ack["ok"], false, "{ack}");
    let bad = json!({ "name": "x", "on": ["pr.asked"], "do": [{ "act": "run", "node": hub, "args": ["{title}"] }] });
    let ack = desk.op("auto.set", json!({ "rule": bad })).await;
    assert!(
        ack["message"]
            .as_str()
            .is_some_and(|m| m.contains("somebody else's words")),
        "{ack}"
    );
    desk.op("auto.drop", json!({ "id": "done" })).await;
    let autos = desk.autos().await;
    let done = autos["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "done")
        .unwrap();
    assert_eq!(
        (&done["enabled"], &done["builtin"]),
        (&json!(false), &json!(true)),
        "{done}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_has_not_moved_says_nothing() {
    let mut desk = Desk::start().await;
    let node = desk.herd.peer_id();
    let id = "github.com/dana#file";
    let mut ask = async |etag: &str| {
        let op = json!({ "op": "prs.news", "node": node, "args": [format!("{etag} {id}")] });
        desk.client.manage(op).await["news"][0].clone()
    };
    std::fs::write(desk.peer.at("feed"), "W/\"one\"").unwrap();
    assert_eq!(ask("-").await, json!({ "id": id, "etag": "W/\"one\"" }));
    assert_eq!(ask("W/\"one\"").await, json!({ "id": id }));
    std::fs::write(desk.peer.at("feed"), "W/\"two\"").unwrap();
    assert_eq!(ask("W/\"one\"").await["etag"], "W/\"two\"");
}
