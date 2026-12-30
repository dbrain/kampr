//! Moving a Kampr session between splits and workspaces. Nothing here touches a PTY.

use super::*;

impl Client {
    async fn ok(&mut self, op: Value) -> Value {
        let ack = self.manage(op.clone()).await;
        assert_eq!(ack["ok"], json!(true), "{op}: {ack}");
        ack
    }

    async fn refused(&mut self, op: Value) -> String {
        let ack = self.manage(op.clone()).await;
        assert_eq!(ack["ok"], json!(false), "{op}: {ack}");
        ack["message"].as_str().expect("a sentence").to_string()
    }

    async fn beside(&mut self, at: &str, direction: &str) -> String {
        let ack = self
            .ok(json!({ "op": "pane.split", "at": at, "direction": direction }))
            .await;
        let id = ack["id"].as_str().unwrap().to_string();
        self.pane(&id, |p| p["tile"].is_object()).await;
        id
    }

    async fn path(&mut self, id: &str, want: &[(&str, bool)]) -> Value {
        let want: Vec<Value> = want
            .iter()
            .map(|(split, second)| json!([split, second]))
            .collect();
        self.pane(id, |p| {
            let got: Vec<Value> = p["tile"]["path"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| json!([c["split"], c["second"] == json!(true)]))
                .collect();
            got == want
        })
        .await
    }

    async fn alone(&mut self, id: &str) -> Value {
        let tab = format!(
            "{NODE}/{}",
            id.rsplit('/').next().unwrap().replacen("n:", "k:", 1)
        );
        self.pane(id, |p| p["tile"].is_null() && p["tab_id"] == json!(tab))
            .await
    }
}

/// A tab is named for a session in it, so the first one leaving must take its name with it: left
/// behind, it is the name of the tab the session now has to itself.
#[tokio::test]
async fn a_session_taken_out_of_its_split_stands_alone_under_a_name_nobody_else_has() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let a = client.create(&["cat"], json!({})).await;
    let b = client.beside(&a, "right").await;
    let c = client.beside(&b, "down").await;
    let size = client.pane(&a, |_| true).await["cols"].clone();

    client.ok(json!({ "op": "native.move", "at": a })).await;
    let alone = client.alone(&a).await;
    assert_eq!(alone["cols"], size, "no PTY is touched");
    let left = client.path(&b, &[("down", false)]).await;
    let under = client.path(&c, &[("down", true)]).await;
    assert_eq!(left["tab_id"], under["tab_id"]);
    assert_ne!(left["tab_id"], alone["tab_id"]);

    let d = client.beside(&a, "right").await;
    let split = client.path(&d, &[("right", true)]).await;
    assert_ne!(split["tab_id"], left["tab_id"], "two tabs under one name");

    client
        .ok(json!({ "op": "native.move", "at": b, "beside": d, "direction": "down" }))
        .await;
    client.alone(&c).await;
    let moved = client.path(&b, &[("right", true), ("down", true)]).await;
    assert_eq!(moved["tab_id"], split["tab_id"], "{moved}");

    drop(client);
    let h = h.restart().await;
    let mut client = h.client().await;
    client.path(&b, &[("right", true), ("down", true)]).await;
    client.alone(&c).await;

    for (op, why) in [
        (json!({ "op": "native.move", "at": c }), "split"),
        (
            json!({ "op": "native.move", "at": c, "beside": c, "direction": "right" }),
            "itself",
        ),
        (
            json!({ "op": "native.move", "at": c, "beside": a, "direction": "left" }),
            "direction",
        ),
        (
            json!({ "op": "native.move", "at": c, "beside": "01JELSEWHERE/n:x", "direction": "right" }),
            "machine",
        ),
        (
            json!({ "op": "native.move", "at": c, "beside": a, "direction": "right", "workspace": null }),
            "workspace",
        ),
    ] {
        let said = client.refused(op.clone()).await;
        assert!(said.contains(why), "{op}: {said}");
    }
}

#[tokio::test]
async fn two_sessions_trade_places_and_each_tab_keeps_a_name_of_its_own() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let a = client.create(&["cat"], json!({})).await;
    let b = client.beside(&a, "right").await;
    let x = client.create(&["cat"], json!({})).await;
    let y = client.beside(&x, "down").await;
    let alone = client.create(&["cat"], json!({})).await;

    client
        .ok(json!({ "op": "native.swap", "at": a, "with": b }))
        .await;
    client.path(&b, &[("right", false)]).await;
    client.path(&a, &[("right", true)]).await;

    client
        .ok(json!({ "op": "native.swap", "at": a, "with": x }))
        .await;
    let a_now = client.path(&a, &[("down", false)]).await;
    let x_now = client.path(&x, &[("right", true)]).await;
    let y_now = client.path(&y, &[("down", true)]).await;
    assert_eq!(a_now["tab_id"], y_now["tab_id"]);
    assert_ne!(a_now["tab_id"], x_now["tab_id"]);

    client
        .ok(json!({ "op": "native.swap", "at": alone, "with": y }))
        .await;
    client.path(&alone, &[("down", true)]).await;
    client.alone(&y).await;
    client.ok(json!({ "op": "native.move", "at": a })).await;
    client.alone(&a).await;
    client.alone(&alone).await;

    for (op, why) in [
        (json!({ "op": "native.swap", "at": a, "with": a }), "itself"),
        (json!({ "op": "native.swap", "at": a, "with": y }), "split"),
        (
            json!({ "op": "native.swap", "at": a, "with": "01JELSEWHERE/n:x" }),
            "machine",
        ),
        (json!({ "op": "native.swap", "at": a }), "with"),
    ] {
        let said = client.refused(op.clone()).await;
        assert!(said.contains(why), "{op}: {said}");
    }
}

/// Two workspaces may have one name, so a move between them changes nothing on the row but its id.
#[tokio::test]
async fn a_session_joins_a_workspace_changes_it_and_leaves_it() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let mut made = Vec::new();
    for _ in 0..2 {
        let ack = client
            .ok(json!({ "op": "workspace.create", "label": "same" }))
            .await;
        let id = ack["id"].as_str().unwrap().to_string();
        made.push(client.pane(&id, |_| true).await);
    }
    let (first, second) = (made[0]["workspace_id"].clone(), made[1]["workspace_id"].clone());
    assert_ne!(first, second);
    let loose = client.create(&["cat"], json!({})).await;

    for space in [&first, &second] {
        client
            .ok(json!({ "op": "native.move", "at": loose, "workspace": space }))
            .await;
        client.pane(&loose, |p| p["workspace_id"] == *space).await;
    }
    let beside = client.beside(&loose, "right").await;
    client.pane(&beside, |p| p["workspace_id"] == second).await;
    client
        .ok(json!({ "op": "native.move", "at": beside, "workspace": null }))
        .await;
    client.alone(&beside).await;
    client
        .pane(&beside, |p| {
            p["workspace_id"].is_null() && p["workspace"].is_null()
        })
        .await;
    client.alone(&loose).await;

    client
        .ok(json!({ "op": "native.move", "at": beside, "beside": made[0]["id"], "direction": "right" }))
        .await;
    client.pane(&beside, |p| p["workspace_id"] == first).await;
    client
        .ok(json!({ "op": "native.swap", "at": beside, "with": loose }))
        .await;
    client.pane(&loose, |p| p["workspace_id"] == first).await;
    client.pane(&beside, |p| p["workspace_id"] == second).await;

    let stale = client
        .refused(json!({ "op": "native.move", "at": loose, "workspace": format!("{NODE}/kw:gone") }))
        .await;
    assert!(stale.contains("workspace"), "{stale}");

    drop(client);
    let h = h.restart().await;
    let mut client = h.client().await;
    client.pane(&loose, |p| p["workspace_id"] == first).await;
    client.pane(&beside, |p| p["workspace_id"] == second).await;
}

#[tokio::test]
async fn a_node_says_which_of_these_it_takes() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let node = client.until("the node", |c| c.nodes.get(NODE).cloned()).await;
    let ops = node["ops"].as_array().expect("ops").iter();
    // Which git ops there are, and whether a summary can be written, is this machine's:
    // git_writes.rs and away.rs say what they are.
    let ops: Vec<&Value> = ops
        .filter(|op| {
            !op.as_str()
                .is_some_and(|op| op.starts_with("git.") || op.starts_with("prs.") || op == "away.summary")
        })
        .collect();
    assert_eq!(
        json!(ops),
        json!([
            "away.digest",
            "file.copy",
            "history.list",
            "history.search",
            "native.move",
            "native.swap",
            "pane.answer",
            "pane.clear",
            "pane.say",
            "pane.tags",
            "search.convos",
            "search.files",
            "worktree.list",
            "worktree.remove"
        ]),
        "{node}"
    );
}
