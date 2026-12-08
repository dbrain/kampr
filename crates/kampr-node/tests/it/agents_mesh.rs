//! A fleet run an agent starts through the hub carries its grant's name to the peer (docs/28). The
//! hub is the only node that knows the device, so the label is the hub's word, never the client's.

use crate::paste_mesh::{Fixture, connect};
use kampr_auth::Role;
use serde_json::{Value, json};

async fn run(client: &mut crate::native::Client, node: &str, extra: Value) -> Value {
    run_line(client, node, "echo hi", extra).await
}

async fn run_line(client: &mut crate::native::Client, node: &str, line: &str, extra: Value) -> Value {
    let cohort = ulid::Ulid::generate().to_string();
    let mut op = json!({
        "t": "manage", "op": "fleet.run", "node": node, "cohort": cohort, "command": line,
    });
    for (k, v) in extra.as_object().into_iter().flatten() {
        op[k] = v.clone();
    }
    client.send(op).await;
    let ack = client.reply("managed").await;
    assert_eq!(ack["ok"], true, "{ack}");
    client
        .until("the run in the herd", |c| {
            c.panes_where(|p| p["fleet"]["cohort"] == cohort.as_str())
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_run_on_a_peer_is_labelled_with_its_grant() {
    let f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let pane = run(&mut agent, &peer, json!({ "grant": "somebody else" })).await;
    assert_eq!(pane["fleet"]["grant"], "attachment", "{pane}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_persons_run_carries_no_label_whatever_it_says() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let pane = run(&mut f.client, &peer, json!({ "grant": "an agent" })).await;
    assert_eq!(pane["fleet"].get("grant"), None, "{pane}");
}

/// docs/28: a password is never an agent's to type, in any mode. The question is the pane's state
/// on the hub, so the hub refuses before anything is relayed.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_refused_typing_into_a_password_prompt() {
    let f = Fixture::start().await;
    let peer = f.herd.peer_id().to_string();
    let mut agent = connect(&f.herd, Role::Agent).await;
    let line = "stty -echo; printf 'Password: '; read secret; echo; echo got:$secret";
    let pane = run_line(&mut agent, &peer, line, json!({})).await;
    let id = pane["id"].as_str().expect("an id").to_string();
    agent
        .pane(&id, |p| p["fleet"]["question"]["shape"]["shape"] == "secret")
        .await;

    agent
        .send(json!({ "t": "input", "pane": id, "text": "hunter2\r" }))
        .await;
    let refused = agent.reply("error").await;
    assert_eq!(refused["code"], "not_writer", "{refused}");
    assert_eq!(refused["pane"], id.as_str(), "{refused}");
    let still = agent.pane(&id, |_| true).await;
    assert_eq!(still["fleet"]["state"], "waiting", "{still}");
}
