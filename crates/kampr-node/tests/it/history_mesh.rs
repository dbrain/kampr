//! docs/30's history ops through a hub: relayed to the node they name, their answers passed back.

use crate::paste_mesh::{Fixture, connect};
use kampr_auth::Role;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

async fn asked(client: &mut crate::native::Client, op: Value) -> Value {
    let mut op = op;
    op["t"] = json!("manage");
    client.send(op).await;
    client.reply("managed").await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_relays_history_list_and_search_to_the_node_they_name() {
    let mut f = Fixture::start().await;
    let peer = f.herd.peer_id();
    let id = f.pane().await;
    f.client
        .send(json!({ "t": "input", "pane": id, "text": "relayed-needle\n\u{4}" }))
        .await;
    f.client
        .until("the session gone", |c| {
            c.panes_where(|p| p["id"] == id).is_none().then_some(())
        })
        .await;

    let mut reader = connect(&f.herd, Role::Readonly).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    let listed = loop {
        let listed = asked(&mut reader, json!({ "op": "history.list", "node": peer })).await;
        assert_eq!(listed["ok"], json!(true), "{listed}");
        if listed["history"].as_array().is_some_and(|h| !h.is_empty()) {
            break listed;
        }
        assert!(
            Instant::now() < deadline,
            "nothing reached the peer's history: {listed}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(listed["history"][0]["id"], id, "{listed}");
    assert_eq!(listed["history"][0]["node_id"], peer, "{listed}");
    assert_eq!(listed["more"], json!(false), "{listed}");

    let found = asked(
        &mut reader,
        json!({ "op": "history.search", "node": peer, "query": "relayed-needle" }),
    )
    .await;
    assert_eq!(found["ok"], json!(true), "{found}");
    assert_eq!(found["hits"][0]["pane"], id, "{found}");
    assert!(found["total"].as_u64() >= Some(1), "{found}");
    assert!(found["scanned_bytes"].as_u64() > Some(0), "{found}");

    let away = asked(
        &mut reader,
        json!({ "op": "away.digest", "node": peer, "since": "0" }),
    )
    .await;
    assert_eq!(away["ok"], json!(true), "{away}");
    assert_eq!(away["agents"], json!([]), "{away}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_relays_a_search_of_conversations_and_the_past_one_it_found() {
    let home = tempfile::tempdir().expect("a home");
    crate::native::searched::transcript(
        home.path(),
        "0b000000-0000-4000-8000-000000000001",
        &[
            json!({ "type": "user", "uuid": "u1", "timestamp": "2026-01-01T00:00:00Z",
                  "message": { "role": "user", "content": "a relayed question" } }),
        ],
    );
    let at = home.path().display().to_string();
    let f = Fixture::start_tweaked(|config| config.journals.home = at).await;
    let peer = f.herd.peer_id();
    let mut reader = connect(&f.herd, Role::Readonly).await;
    let found = asked(
        &mut reader,
        json!({ "op": "search.convos", "node": peer, "query": "relayed question", "ask": "b" }),
    )
    .await;
    let hit = &found["hits"][0];
    let pane = hit["pane"].as_str().unwrap_or_else(|| panic!("{found}"));
    assert!(pane.starts_with(&format!("{peer}/past:")), "{found}");
    reader
        .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    let page = reader.reply("convo").await;
    assert_eq!(page["turns"][0]["id"], hit["turn"], "{page}");
    reader
        .send(json!({ "t": "convo.whole", "pane": pane, "turn": hit["turn"], "block": 0 }))
        .await;
    assert_eq!(reader.reply("convo.piece").await["text"], "a relayed question");

    let refused = asked(
        &mut reader,
        json!({ "op": "search.files", "node": peer, "query": "anything" }),
    )
    .await;
    assert_eq!(refused["ok"], json!(false), "{refused}");
}
