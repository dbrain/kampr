//! An agent device (docs/28): it may do what a person's device does to terminals, and nothing to
//! the device inventory, so a grant cannot mint, revoke or promote devices.

use crate::done_read::{connect_as, node_at};
use crate::limits::{Harness, request};
use kampr_auth::Role;
use serde_json::{Value, json};

const PANE: &str = "01J/w1:p1";

#[tokio::test]
async fn an_agent_is_greeted_as_an_agent_and_may_type() {
    let home = tempfile::tempdir().unwrap();
    let node = node_at(home.path()).await;
    let mut agent = connect_as(&node, "claude", Role::Agent).await;

    agent
        .send(json!({ "t": "input", "pane": PANE, "text": "ls\r" }))
        .await;
    let said = agent.answers().await;
    let hello = said.iter().find(|m| m["t"] == "hello").expect("a hello");
    assert_eq!(hello["role"], "agent", "{hello}");
    assert!(
        !said
            .iter()
            .any(|m| m["t"] == "error" && m["code"] == "not_writer"),
        "{said:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_refused_every_device_and_pairing_route() {
    let h = Harness::start(|_| {}).await;
    let agent = h.token(Role::Agent).await;
    let bearer = format!("Bearer {agent}");
    let headers = [("authorization", bearer.as_str()), ("Origin", h.origin.as_str())];
    for (method, path, body) in [
        ("GET", "/api/devices", None),
        ("POST", "/api/pair", Some(json!({ "role": "full" }))),
        ("POST", "/api/pair", Some(json!({ "role": "agent" }))),
    ] {
        let body = body.map(|b: Value| b.to_string());
        let (status, _) = request(&h.origin, method, path, &headers, body.as_deref()).await;
        assert!(status.contains("403"), "{method} {path}: {status}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_can_pair_an_agent() {
    let h = Harness::start(|_| {}).await;
    let full = h.token(Role::Full).await;
    let bearer = format!("Bearer {full}");
    let headers = [("authorization", bearer.as_str()), ("Origin", h.origin.as_str())];
    let body = json!({ "role": "agent" }).to_string();
    let (status, minted) = request(&h.origin, "POST", "/api/pair", &headers, Some(&body)).await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(minted["role"], "agent");
    let code = minted["code"].as_str().expect("a code");
    let body = json!({ "code": code, "device_name": "Claude on dev" }).to_string();
    let (_, paired) = request(&h.origin, "POST", "/auth/pair", &[], Some(&body)).await;
    let token = paired["token"].as_str().expect("a token");
    let device = h.node.auth.authenticate(token, "test").await.expect("a device");
    assert_eq!(device.role, Role::Agent);
}
