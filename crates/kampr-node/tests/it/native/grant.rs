//! An agent asking for a grant (docs/28): `kampr mcp` sends `KamprGrant` from inside the pane its
//! Claude runs in, the node shows the operator a card there, and the answer goes back on the
//! socket. Nobody edits a file to say yes.

use super::hooks::Hooked;
use super::*;

fn grant_request() -> Value {
    json!({ "hook_event_name": "KamprGrant", "host": "dev", "agent": "Claude" })
}

#[tokio::test]
async fn a_grant_is_asked_on_the_agents_own_pane_and_allowed_from_there() {
    let mut c = Hooked::start().await;
    c.watch(false).await;
    let held = c.fire(grant_request());
    let card = c.question().await;
    assert!(
        card["question"]
            .as_str()
            .is_some_and(|q| q.contains("reach your herd")),
        "{card}"
    );
    let keys: Vec<&str> = card["options"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["key"].as_str())
        .collect();
    assert_eq!(
        keys,
        ["ask_new", "ask_each", "yolo", "read_only", "deny"],
        "{card}"
    );

    c.answer_to(&card, "ask_new", None).await;
    let ran = c.ran(&held).await;
    let said: Value = serde_json::from_str(&ran.out).unwrap_or_else(|_| panic!("{ran:?}"));
    assert_eq!(said["grant"], "ask_new", "{said}");
    c.cleared().await;
}

#[tokio::test]
async fn a_grant_denied_says_so() {
    let mut c = Hooked::start().await;
    c.watch(false).await;
    let held = c.fire(grant_request());
    let card = c.question().await;
    c.answer_to(&card, "deny", None).await;
    let ran = c.ran(&held).await;
    let said: Value = serde_json::from_str(&ran.out).unwrap_or_else(|_| panic!("{ran:?}"));
    assert_eq!(said["grant"], "deny", "{said}");
}

/// `kampr mcp` asks for the grant in Claude's own terminal as well, and Claude tells the node about
/// that form as it does any other (#637). It is the card's own question, so it is not a second card.
#[tokio::test]
async fn kampr_mcps_own_form_is_not_a_second_card_beside_the_grant() {
    let mut c = Hooked::start().await;
    c.watch(false).await;
    let held = c.fire(grant_request());
    let card = c.question().await;
    let form = c.fire(json!({
        "hook_event_name": "Elicitation", "mcp_server_name": "kampr", "mode": "form",
        "message": "Claude on dev wants to reach your herd",
        "requested_schema": { "type": "object", "properties": { "mode": { "type": "string" } } }
    }));
    c.ran(&form).await;
    c.answer_to(&card, "yolo", None).await;
    c.ran(&held).await;
    c.cleared().await;
}

/// The grant is asked as `kampr mcp` starts, while the operator may still be typing their first
/// prompt to that Claude: the turn starting or ending is not an answer either.
#[tokio::test]
async fn a_grant_outlasts_claudes_turns() {
    let mut c = Hooked::start().await;
    c.watch(false).await;
    let held = c.fire(grant_request());
    let card = c.question().await;
    for event in ["UserPromptSubmit", "Stop", "StopFailure"] {
        c.fire(json!({ "hook_event_name": event, "prompt": "next" }));
    }
    c.settle(Duration::from_millis(500)).await;
    assert!(!c.exited(&held), "the grant was let go unanswered");
    c.answer_to(&card, "ask_new", None).await;
    let ran = c.ran(&held).await;
    assert!(ran.out.contains("ask_new"), "{ran:?}");
}

/// Claude's own dialog coming and going on the pane is not an answer to the grant, which stays
/// until somebody gives one.
#[tokio::test]
async fn a_grant_outlasts_the_pane_going_blocked_and_idle() {
    let mut c = Hooked::start().await;
    c.watch(false).await;
    let held = c.fire(grant_request());
    let card = c.question().await;
    let pane = c.pane.clone();
    c.status("waiting");
    c.client.pane(&pane, |p| p["agent_status"] == "blocked").await;
    c.status("idle");
    c.client.pane(&pane, |p| p["agent_status"] != "blocked").await;
    c.settle(Duration::from_millis(500)).await;
    assert!(!c.exited(&held), "the grant was let go unanswered");
    c.answer_to(&card, "yolo", None).await;
    let ran = c.ran(&held).await;
    assert!(ran.out.contains("yolo"), "{ran:?}");
}
