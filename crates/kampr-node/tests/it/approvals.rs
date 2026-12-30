//! docs/28 phase 2: an agent's writes judged by its grant's mode, on the hub, with the operator's
//! answer coming from their own device and the agent's retry going through once.

use crate::limits::request;
use crate::native::Client;
use crate::paste_mesh::{Fixture, connect, connect_at};
use kampr_auth::Role;
use serde_json::{Value, json};

pub(crate) async fn api(
    f: &Fixture,
    token: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (String, Value) {
    let auth = format!("Bearer {token}");
    let body = body.map(|b| b.to_string());
    request(
        &f.herd.c.h.origin,
        method,
        path,
        &[("Authorization", &auth)],
        body.as_deref(),
    )
    .await
}

/// The one agent grant on the hub, set to `mode`.
pub(crate) async fn mode(f: &Fixture, mode: &str) -> String {
    let (status, listed) = api(f, f.client.token(), "GET", "/api/grants", None).await;
    assert!(status.contains("200"), "{status} {listed}");
    let id = listed["grants"][0]["device"]["id"]
        .as_str()
        .expect("one grant")
        .to_string();
    let (status, body) = api(
        f,
        f.client.token(),
        "PUT",
        &format!("/api/grants/{id}/mode"),
        Some(json!({ "mode": mode })),
    )
    .await;
    assert!(status.contains("200"), "{status} {body}");
    id
}

async fn start(agent: &mut Client, node: &str, line: &str, cwd: Option<&str>) -> Value {
    let mut op = json!({
        "t": "manage", "op": "fleet.run", "node": node,
        "cohort": ulid::Ulid::generate().to_string(), "command": line,
    });
    if let Some(cwd) = cwd {
        op["cwd"] = json!(cwd);
    }
    agent.send(op).await;
    let ack = agent.reply("managed").await;
    // A refused op is an ack and an `error`; the error is taken here, so a test's next `error`
    // is its own.
    if ack["ok"] == false {
        agent.reply("error").await;
    }
    ack
}

fn asked(ack: &Value) -> String {
    assert_eq!(ack["ok"], false, "{ack}");
    assert_eq!(ack["code"], "approval_required", "{ack}");
    ack["approval"]
        .as_str()
        .expect("the approval it waits on")
        .to_string()
}

/// The newest word this client has had about approval `id`.
pub(crate) async fn approval(client: &mut Client, id: &str, state: &str) -> Value {
    client
        .until(&format!("approval {id} {state}"), |c| {
            let newest = c.others.iter().rev().find(|v| v["t"] == "approvals")?;
            let item = newest["items"].as_array()?.iter().find(|a| a["id"] == id)?;
            (item["state"] == state).then(|| item.clone())
        })
        .await
}

pub(crate) async fn answer(f: &mut Fixture, id: &str, decision: &str) {
    f.client
        .send(json!({ "t": "approve", "id": id, "decision": decision }))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ask_each_holds_a_run_until_the_operator_allows_it_and_then_lets_it_through_once() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;

    let id = asked(&start(&mut agent, &peer, "echo approved", None).await);
    let seen = approval(&mut f.client, &id, "pending").await;
    assert_eq!(
        (&seen["summary"], &seen["action"], &seen["node"], &seen["grant"]),
        (
            &json!("echo approved"),
            &json!("start"),
            &json!(peer),
            &json!("attachment")
        ),
        "{seen}"
    );
    approval(&mut agent, &id, "pending").await;
    assert_eq!(
        id,
        asked(&start(&mut agent, &peer, "echo approved", None).await),
        "asking again waits on the same approval"
    );

    answer(&mut f, &id, "allow").await;
    approval(&mut agent, &id, "allowed").await;
    let ack = start(&mut agent, &peer, "echo approved", None).await;
    assert_eq!(ack["ok"], true, "{ack}");
    assert_ne!(
        id,
        asked(&start(&mut agent, &peer, "echo approved", None).await),
        "an allow is spent"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notification_answers_the_approval_it_named_and_only_for_a_person() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;
    f.client.send(json!({ "t": "notices.watch" })).await;
    let id = asked(&start(&mut agent, &peer, "echo approved", None).await);
    let note = f
        .client
        .until("the approval's note", |c| {
            let told = c.others.iter().find(|m| m["note"]["approval"] == id.as_str())?;
            Some(told["note"].clone())
        })
        .await;
    assert_eq!(note["body"], "echo approved", "{note}");
    assert_eq!(note["answer"]["id"], id.as_str(), "{note}");
    assert_eq!(note["answer"]["options"][0]["key"], "allow", "{note}");

    let person = f.client.token().to_string();
    for (token, id, status) in [
        (agent.token(), id.as_str(), "403"),
        (person.as_str(), "01GONE", "409"),
        (person.as_str(), id.as_str(), "200"),
        (person.as_str(), id.as_str(), "409"),
    ] {
        let body = json!({ "id": id, "decision": "allow" });
        let (said, why) = api(&f, token, "POST", "/api/approve", Some(body)).await;
        assert!(said.contains(status), "{id}: {said} {why}");
    }
    approval(&mut agent, &id, "allowed").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_names_the_session_that_asked_and_two_sessions_ask_apart() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let token = f.herd.c.h.token_for(Role::Agent).await;
    let mut here = connect_at(&f.herd, token.clone(), "/ws?session=%7E%2Fdev%2Fkampr").await;
    let mut there = connect_at(&f.herd, token, "/ws?session=%7E%2Fdev%2Fmuffit").await;
    mode(&f, "ask_each").await;

    let id = asked(&start(&mut here, &peer, "make", None).await);
    let other = asked(&start(&mut there, &peer, "make", None).await);
    assert_ne!(id, other, "one grant, two sessions, two questions");
    let seen = approval(&mut f.client, &id, "pending").await;
    assert_eq!(seen["session"], "~/dev/kampr", "{seen}");
    let seen = approval(&mut f.client, &other, "pending").await;
    assert_eq!(seen["session"], "~/dev/muffit", "{seen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn always_writes_a_rule_the_operator_can_take_back() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let grant = mode(&f, "ask_each").await;

    let id = asked(&start(&mut agent, &peer, "echo one", Some("/tmp")).await);
    answer(&mut f, &id, "always").await;
    approval(&mut agent, &id, "allowed").await;
    for line in ["echo one", "echo two"] {
        let ack = start(&mut agent, &peer, line, Some("/tmp")).await;
        assert_eq!(ack["ok"], true, "{line}: {ack}");
    }
    asked(&start(&mut agent, &peer, "echo three", None).await);

    let (_, listed) = api(&f, f.client.token(), "GET", "/api/grants", None).await;
    let rule = &listed["grants"][0]["rules"][0];
    assert_eq!(
        (&rule["action"], &rule["node"], &rule["cwd"]),
        (&json!("start"), &json!(peer), &json!("/tmp")),
        "{listed}"
    );
    let path = format!("/api/grants/{grant}/rules/{}", rule["id"].as_str().unwrap());
    let (status, _) = api(&f, f.client.token(), "DELETE", &path, None).await;
    assert!(status.contains("200"), "{status}");
    asked(&start(&mut agent, &peer, "echo one", Some("/tmp")).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn ask_new_remembers_what_it_allowed() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_new").await;

    let id = asked(&start(&mut agent, &peer, "echo one", Some("/tmp")).await);
    answer(&mut f, &id, "allow").await;
    approval(&mut agent, &id, "allowed").await;
    for line in ["echo one", "echo two"] {
        let ack = start(&mut agent, &peer, line, Some("/tmp")).await;
        assert_eq!(ack["ok"], true, "{line}: {ack}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_refuses_the_retry_and_only_a_person_may_answer() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;

    let id = asked(&start(&mut agent, &peer, "rm -rf build", None).await);
    agent
        .send(json!({ "t": "approve", "id": id, "decision": "allow" }))
        .await;
    let refused = agent.reply("error").await;
    assert_eq!(refused["code"], "not_writer", "{refused}");
    approval(&mut f.client, &id, "pending").await;

    answer(&mut f, &id, "deny").await;
    approval(&mut agent, &id, "denied").await;
    let ack = start(&mut agent, &peer, "rm -rf build", None).await;
    assert_eq!(
        (&ack["ok"], &ack["code"]),
        (&json!(false), &json!("not_writer")),
        "{ack}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_refuses_without_asking_and_ask_each_leaves_an_agents_own_run_alone() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let person = f.pane().await;

    mode(&f, "read_only").await;
    let ack = start(&mut agent, &peer, "echo hi", None).await;
    assert_eq!(
        (&ack["code"], ack.get("approval")),
        (&json!("not_writer"), None),
        "{ack}"
    );

    mode(&f, "ask_each").await;
    let id = asked(&start(&mut agent, &peer, "read line; echo got:$line", None).await);
    answer(&mut f, &id, "allow").await;
    approval(&mut agent, &id, "allowed").await;
    let ack = start(&mut agent, &peer, "read line; echo got:$line", None).await;
    let own = ack["id"].as_str().expect("the run").to_string();
    agent.pane(&own, |p| p["fleet"]["state"] == "waiting").await;
    agent
        .send(json!({ "t": "input", "pane": own, "text": "hi\r" }))
        .await;
    agent.pane(&own, |p| p["fleet"]["state"] == "exited").await;

    agent
        .send(json!({ "t": "input", "pane": person, "text": "hi\r" }))
        .await;
    let refused = agent.reply("error").await;
    assert_eq!(
        (&refused["code"], &refused["pane"]),
        (&json!("approval_required"), &json!(person)),
        "{refused}"
    );
    let item = approval(&mut f.client, refused["approval"].as_str().unwrap(), "pending").await;
    assert_eq!(item["action"], "input", "{item}");
}

#[tokio::test(flavor = "multi_thread")]
async fn grants_and_the_audit_are_a_persons_to_read() {
    let f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let grant = mode(&f, "read_only").await;
    start(&mut agent, &peer, "echo hi", None).await;

    let (status, _) = api(&f, agent.token(), "GET", "/api/grants", None).await;
    assert!(status.contains("403"), "{status}");
    let (status, _) = api(&f, agent.token(), "GET", "/api/audit", None).await;
    assert!(status.contains("403"), "{status}");
    let (status, _) = api(
        &f,
        f.client.token(),
        "PUT",
        &format!("/api/grants/{grant}/mode"),
        Some(json!({ "mode": "lax" })),
    )
    .await;
    assert!(status.contains("400"), "{status}");

    let (_, audit) = api(
        &f,
        f.client.token(),
        "GET",
        &format!("/api/audit?device={grant}&limit=5"),
        None,
    )
    .await;
    let entries = audit["entries"].as_array().expect("entries");
    assert!(
        !entries.is_empty() && entries.iter().all(|e| e["device"] == grant.as_str()),
        "{audit}"
    );
}

/// `file.copy` is judged and these are not, so an agent's token is refused them in every mode.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_token_reaches_no_file_but_by_a_copy() {
    use kampr_journal::attach::{FileRef, Source};
    let f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let hub = f.herd.c.h.node.node_id().to_string();
    let agent = connect(&f.herd, Role::Agent).await;
    let dir = tempfile::tempdir().expect("a directory");
    let kept = dir.path().join("kept");
    std::fs::write(&kept, "kept").expect("a file");
    let into = dir.path().display();
    for wanted in ["yolo", "ask_each", "read_only"] {
        mode(&f, wanted).await;
        for node in [&peer, &hub] {
            let forms = [
                Source::File(FileRef::new(&kept)),
                Source::Ls(FileRef::new(dir.path())),
                Source::Zip(FileRef::new(dir.path())),
            ];
            let mut asks: Vec<(&str, String)> = Vec::new();
            for form in forms {
                let path = format!("/api/attachment/{node}/_/{}", form.encode());
                asks.extend([("GET", path.clone()), ("POST", path)]);
            }
            asks.push(("POST", format!("/api/upload/{node}/_?dir={into}&name=new")));
            for (method, path) in asks {
                let (status, said) = api(&f, agent.token(), method, &path, None).await;
                assert!(
                    status.contains("403"),
                    "{wanted} {method} {path}: {status} {said}"
                );
            }
        }
    }
    assert!(!dir.path().join("new").exists());
    let path = format!(
        "/api/attachment/{peer}/_/{}",
        Source::Ls(FileRef::new(dir.path())).encode()
    );
    let (status, _) = api(&f, f.client.token(), "GET", &path, None).await;
    assert!(status.contains("200"), "a person's own device: {status}");
}

async fn hub_op(f: &mut Fixture, op: &str, more: Value) -> Value {
    let mut sent = more;
    sent["op"] = json!(op);
    sent["node"] = json!(f.herd.c.h.node.node_id());
    f.client.manage(sent).await
}

/// How many approvals the newest note about them says are waiting.
fn told(client: &Client) -> u64 {
    let mut notes = client.others.iter().rev().filter(|m| m["t"] == "notice");
    let newest = notes.find(|m| m["note"]["kind"] == "approval");
    newest.and_then(|m| m["note"]["count"].as_u64()).unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_decides_whether_an_approval_is_told_and_never_whether_it_waits() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    mode(&f, "ask_each").await;
    f.client.send(json!({ "t": "notices.watch" })).await;

    let ran = tempfile::tempdir().unwrap();
    let heard = ran.path().join("heard");
    let line = format!("echo heard >> {}", heard.display());
    let hears = json!({
        "name": "Hears it", "on": ["agent.asks"], "start": "auto",
        "when": [{ "field": "action", "is": "is", "value": "start" }],
        "do": [{ "act": "run", "node": peer, "args": ["sh", "-c", line] }],
    });
    let ack = hub_op(&mut f, "auto.set", json!({ "rule": hears })).await;
    assert_eq!(ack["ok"], true, "{ack}");
    let builtin = |enabled: bool, action: &str| {
        json!({ "rule": {
            "id": "asks", "name": "An agent asks permission", "on": ["agent.asks"], "enabled": enabled,
            "when": [{ "field": "action", "is": "is", "value": action }],
            "do": [{ "act": "notify" }],
        } })
    };

    for (enabled, action) in [(false, "start"), (true, "read")] {
        let ack = hub_op(&mut f, "auto.set", builtin(enabled, action)).await;
        assert_eq!(ack["ok"], true, "{ack}");
        let line = format!("echo {enabled}");
        let id = asked(&start(&mut agent, &peer, &line, None).await);
        approval(&mut f.client, &id, "pending").await;
        tokio::time::sleep(kampr_push::WINDOW * 2).await;
        f.client
            .manage(json!({ "op": "auto.list", "node": f.herd.c.h.node.node_id() }))
            .await;
        assert_eq!(told(&f.client), 0, "enabled {enabled}, only {action}");
    }
    f.client
        .until("the other rule's run", |_| {
            std::fs::read_to_string(&heard)
                .ok()
                .filter(|s| s.lines().count() == 2)
        })
        .await;

    let ack = hub_op(&mut f, "auto.set", builtin(true, "start")).await;
    assert_eq!(ack["ok"], true, "{ack}");
    f.client
        .until("what already waits, once a rule tells it", |c| {
            (told(c) == 2).then_some(())
        })
        .await;
}
