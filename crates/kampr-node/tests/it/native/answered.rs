//! A question answered from outside the app (docs/16): the note a client is sent down its own
//! socket, and the press that answers it over HTTP, over the socket, and across the mesh.

use super::hooks::{Hooked, claude_args, fire_at};
use super::*;
use crate::limits::request;
use crate::paste_mesh::Fixture;

fn permission(id: &str, command: &str) -> Value {
    json!({
        "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_use_id": id,
        "tool_input": { "command": command, "description": "Tidy up" },
    })
}

async fn post(origin: &str, token: &str, body: Value) -> (String, Value) {
    let auth = format!("Bearer {token}");
    let headers = [("Authorization", auth.as_str())];
    request(origin, "POST", "/api/answer", &headers, Some(&body.to_string())).await
}

/// The newest blocked note this client was sent, once it is as wanted.
async fn note(client: &mut Client, what: &str, want: impl Fn(&Value) -> bool) -> Value {
    client
        .until(what, |c| {
            let newest = c
                .others
                .iter()
                .rev()
                .find(|m| m["t"] == "notice" && m["note"]["kind"] == "blocked")?;
            want(&newest["note"]).then(|| newest["note"].clone())
        })
        .await
}

fn decision(out: &str) -> Value {
    let said: Value = serde_json::from_str(out).unwrap_or_else(|_| panic!("a decision, not {out:?}"));
    said["hookSpecificOutput"]["decision"]["behavior"].clone()
}

#[tokio::test]
async fn a_client_is_told_of_a_question_and_answers_that_one_only() {
    let mut c = Hooked::start().await;
    c.client.send(json!({ "t": "notices.watch" })).await;
    note(&mut c.client, "the standing set", |n| n["count"] == 0).await;

    let held = c.fire(permission("toolu_1", "rm -rf build"));
    c.status("waiting");
    let first = note(&mut c.client, "the question", |n| n["answer"].is_object()).await;
    assert_eq!(first["pane"], c.pane.as_str(), "{first}");
    assert_eq!(first["body"], "Bash: rm -rf build\nTidy up", "{first}");
    let id = first["answer"]["id"].as_str().unwrap().to_string();
    let labels: Vec<&Value> = first["answer"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| &o["label"])
        .collect();
    assert_eq!(labels, ["Allow", "Deny"], "{first}");

    let origin = c.h.origin.clone();
    let full = c.client.token().to_string();
    let readonly = c.h.client_as(Role::Readonly).await.token().to_string();
    let agent = c.h.client_as(Role::Agent).await.token().to_string();
    let pane = c.pane.clone();
    let press = |id: &str, key: &str| json!({ "pane": pane, "id": id, "key": key });
    for (token, body, status) in [
        (&readonly, press(&id, "1"), "403"),
        (&agent, press(&id, "1"), "403"),
        (&full, press("toolu_0", "1"), "409"),
        (&full, press(&id, "2"), "409"),
        (&full, json!({ "pane": c.pane, "key": "1" }), "422"),
    ] {
        let (said, why) = post(&origin, token, body.clone()).await;
        assert!(said.contains(status), "{body}: {said} {why}");
    }
    assert!(!c.exited(&held), "a refused press decided something");

    let (status, said) = post(&origin, &full, press(&id, "3")).await;
    assert!(status.contains("200"), "{status} {said}");
    assert_eq!(decision(&c.ran(&held).await.out), "deny");

    // Still blocked, and asked something else: news under the same tag, and the old press is spent.
    let held = c.fire(permission("toolu_2", "make"));
    let second = note(&mut c.client, "the next question", |n| {
        n["body"].as_str().is_some_and(|b| b.starts_with("Bash: make"))
    })
    .await;
    assert_eq!(second["alert"], true, "{second}");
    let (status, why) = post(&origin, &full, press(&id, "1")).await;
    assert!(status.contains("409"), "{status}");
    assert_eq!(why["error"], "that question has already been answered");
    assert!(!c.exited(&held), "a stale press allowed the next question");

    let ack = c
        .client
        .manage(json!({ "op": "pane.answer", "at": c.pane, "id": second["answer"]["id"], "key": "1" }))
        .await;
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(decision(&c.ran(&held).await.out), "allow");
    c.status("idle");
    note(&mut c.client, "the note taken down", |n| n["count"] == 0).await;
}

#[tokio::test]
async fn a_muted_pane_is_not_told_of_and_an_agent_may_not_answer_over_the_socket() {
    let mut c = Hooked::start().await;
    let mut quiet = c.h.client().await;
    let auth = format!("Bearer {}", quiet.token());
    let rule = json!({ "pane_id": c.pane, "muted": true }).to_string();
    let headers = [("Authorization", auth.as_str())];
    let (status, _) = request(&c.h.origin, "POST", "/api/push/rules", &headers, Some(&rule)).await;
    assert!(status.contains("200"), "{status}");
    let held = c.fire(permission("toolu_1", "ls"));
    c.status("waiting");
    c.client.send(json!({ "t": "notices.watch" })).await;
    let told = note(&mut c.client, "the question", |n| n["answer"].is_object()).await;
    quiet.send(json!({ "t": "notices.watch" })).await;
    note(&mut quiet, "a set without the muted pane", |n| n["count"] == 0).await;

    let mut agent = c.h.client_as(Role::Agent).await;
    let ack = agent
        .manage(json!({ "op": "pane.answer", "at": c.pane, "id": told["answer"]["id"], "key": "1" }))
        .await;
    assert_eq!(
        (&ack["ok"], &ack["code"]),
        (&json!(false), &json!("not_writer")),
        "{ack}"
    );
    assert!(!c.exited(&held));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peers_question_is_said_by_the_hub_and_answered_through_it() {
    let dir = tempfile::Builder::new().prefix("kp").tempdir_in("/tmp").unwrap();
    let home = dir.path().to_path_buf();
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut f = Fixture::start_tweaked(|config| {
        config.journals.home = home.display().to_string();
        config.hooks.socket = home.join("hooks.sock").display().to_string();
    })
    .await;
    let inbox = home.join("box");
    let argv: Vec<String> = std::iter::once("env".to_string())
        .chain(claude_args(&home, &work, &inbox))
        .collect();
    let ack = f
        .client
        .manage(json!({ "op": "native.create", "node": f.herd.peer_id(), "args": argv, "cwd": work }))
        .await;
    assert_eq!(ack["ok"], true, "{ack}");
    let pane = ack["id"].as_str().unwrap().to_string();
    f.client
        .pane(&pane, |p| p["agent"] == "claude" && p["has_conversation"] == true)
        .await;
    f.client.send(json!({ "t": "notices.watch" })).await;

    let cwd = work.canonicalize().unwrap().display().to_string();
    fire_at(&inbox, "e1", &cwd, permission("toolu_far", "make deploy"));
    std::fs::write(inbox.join("status"), "waiting").unwrap();
    let told = note(&mut f.client, "the peer's question", |n| n["answer"].is_object()).await;
    assert_eq!(told["body"], "Bash: make deploy\nTidy up", "{told}");
    assert_eq!(told["pane"], pane.as_str(), "{told}");

    let origin = f.herd.c.h.origin.clone();
    let token = f.client.token().to_string();
    let (status, why) = post(
        &origin,
        &token,
        json!({ "pane": pane, "id": "toolu_gone", "key": "1" }),
    )
    .await;
    assert!(status.contains("409"), "{status} {why}");
    assert_eq!(why["error"], "that question has already been answered");
    let press = json!({ "pane": pane, "id": told["answer"]["id"], "key": "1" });
    let (status, said) = post(&origin, &token, press).await;
    assert!(status.contains("200"), "{status} {said}");
    let out = inbox.join("e1.out");
    let said = f
        .client
        .until("the hook's reply", |_| {
            std::fs::read_to_string(&out)
                .ok()
                .filter(|o| !o.trim().is_empty())
        })
        .await;
    assert_eq!(decision(&said), "allow");
}
