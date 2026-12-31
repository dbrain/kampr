//! A peer's conversation read through the hub.

use super::*;
use crate::native::convo::{FIRST, claude_at_its_box};
use std::io::Write;

/// One `Edit` of a file that is a single line of `bytes`, as Claude records it.
fn edit_of_one_long_line(n: usize, bytes: usize) -> String {
    let line = |sign: char| format!("{sign}{}", "x".repeat(bytes));
    let call = json!({
        "type": "assistant", "uuid": format!("call-{n}"), "timestamp": "2027-01-01T00:00:00.000Z",
        "message": { "content": [
            { "type": "tool_use", "id": format!("t{n}"), "name": "Edit", "input": { "file_path": format!("/x/{n}.json") } }
        ] },
    });
    let result = json!({
        "type": "user", "uuid": format!("result-{n}"), "timestamp": "2027-01-01T00:00:00.000Z",
        "toolUseResult": { "filePath": format!("/x/{n}.json"), "structuredPatch": [
            { "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": [line('-'), line('+')] }
        ] },
        "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": format!("t{n}"), "content": "ok" }
        ] },
    });
    format!("{call}\n{result}\n")
}

/// The newest page of this conversation is larger than a mesh message may be, and sending it ended
/// the link: the machine went offline, came back, was asked for the page again and went again.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_of_enormous_edits_opens_through_the_hub_and_leaves_the_peer_connected() {
    let mesh = NativeMesh::start().await;
    let home = mesh._homes.1.dir.path();
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let claude = claude_at_its_box(&work);
    let mut client = mesh.hub.client().await;
    let ack = client
        .manage(json!({
            "op": "native.create", "node": mesh.peer_node_id, "cwd": work.display().to_string(),
            "args": [claude.display().to_string(), home.display().to_string(), FIRST, "yes"],
        }))
        .await;
    assert_eq!(ack["ok"], true, "{ack}");
    let pane = ack["id"].as_str().expect("a pane id").to_string();
    client.pane(&pane, |p| p["has_conversation"] == json!(true)).await;

    let cwd = work.canonicalize().unwrap().display().to_string();
    let transcript = home
        .join(".claude/projects")
        .join(cwd.replace('/', "-"))
        .join(format!("{FIRST}.jsonl"));
    let mut file = std::fs::File::options().append(true).open(transcript).unwrap();
    for n in 0..20 {
        file.write_all(edit_of_one_long_line(n, 500_000).as_bytes())
            .unwrap();
    }

    let joined = mesh
        .hub
        .node
        .peers
        .link_for(&mesh.peer_node_id)
        .expect("the peer");
    client
        .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    let turn = client
        .until("the newest edit", |c| {
            let pages = c.others.iter().filter(|v| v["pane"] == pane.as_str());
            let mut turns = pages.flat_map(|v| v["turns"].as_array().into_iter().flatten());
            turns
                .find(|t| !t["cut"].is_null() && t["blocks"].to_string().contains("/x/19.json"))
                .cloned()
        })
        .await;
    let cut = turn["cut"][0].clone();
    assert_eq!((&cut["added"], &cut["removed"]), (&json!(1), &json!(1)), "{cut}");

    let mut whole = String::new();
    let mut at = json!(0);
    while !at.is_null() {
        client
            .send(json!({
                "t": "convo.whole", "pane": pane, "turn": turn["id"], "block": cut["block"], "at": at,
            }))
            .await;
        let part = client.reply("convo.piece").await;
        assert_eq!((&part["pane"], &part["at"]), (&json!(pane), &at));
        whole.push_str(part["text"].as_str().unwrap());
        at = part["next"].clone();
    }
    assert_eq!(json!(whole.len()), cut["bytes"]);
    assert!(whole.starts_with("@@ -1,1 +1,1 @@\n-xx") && whole.ends_with("xx\n"));

    client
        .send(json!({ "t": "convo.whole", "pane": pane, "turn": "no such turn", "block": 0 }))
        .await;
    assert_eq!(client.reply("convo.piece").await["gone"], true);
    let link = mesh
        .hub
        .node
        .peers
        .link_for(&mesh.peer_node_id)
        .expect("the peer");
    assert!(
        Arc::ptr_eq(&link, &joined),
        "the peer left the herd and came back"
    );

    mesh.stop();
}
