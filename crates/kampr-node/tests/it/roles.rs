//! What a device's role allows, judged on the role it holds when the frame arrives.

use crate::done_read::{connect_as, node_at};
use kampr_auth::Role;
use serde_json::{Value, json};

const PANE: &str = "01J/w1:p1";

fn refused(said: &[Value]) -> bool {
    said.iter()
        .any(|m| m["t"] == "error" && m["code"] == "not_writer" && m["pane"] == PANE)
}

/// File names are what a writer types into a reply; a reader has no reply to type them into.
#[tokio::test]
async fn a_read_only_device_is_refused_file_suggestions_but_not_commands() {
    let home = tempfile::tempdir().unwrap();
    let node = node_at(home.path()).await;
    let mut reader = connect_as(&node, "reader", Role::Readonly).await;

    reader
        .send(json!({ "t": "convo.suggest", "pane": PANE, "kind": "files", "query": "src/" }))
        .await;
    let said = reader.answers().await;
    assert!(refused(&said), "{said:?}");

    reader
        .send(json!({ "t": "convo.suggest", "pane": PANE, "kind": "commands", "query": "re" }))
        .await;
    let said = reader.answers().await;
    assert!(!refused(&said), "{said:?}");
}
