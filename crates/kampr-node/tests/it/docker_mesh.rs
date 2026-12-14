//! A container's detail read through a hub: the sheet's whole payload rides the peer's `managed`
//! ack, and a hub that rebuilt the ack from fields it knows would drop it.

use crate::mesh_files::Herd;
use kampr_auth::Role;
use kampr_node::manage::ManageOp;
use kampr_testkit::docker::{Container, available};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_peers_container_detail_crosses_the_hub_whole() {
    if !available() {
        return;
    }
    let herd = Herd::start_with(Role::Full, |config| config.docker.enabled = Some(true)).await;
    let running = Container::run(&["-e", "KT_SEEN=yes", "--", "echo over-the-mesh; sleep 600"]);
    let raw = json!({ "t": "manage", "op": "docker.detail", "node": herd.peer_id(), "id": running.0 });
    let op: ManageOp = serde_json::from_value(raw.clone()).unwrap();

    let ack = kampr_node::docker::served(&herd.c.h.node, &op, raw)
        .await
        .expect("an ack from the peer");
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["detail"]["name"], running.0.as_str(), "{ack}");
    assert!(
        ack["detail"]["env"]
            .as_array()
            .unwrap()
            .contains(&json!("KT_SEEN=yes")),
        "{ack}"
    );
    assert!(
        ack["detail"]["logs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["line"] == "over-the-mesh"),
        "{ack}"
    );

    let raw = json!({ "t": "manage", "op": "docker.detail", "node": herd.peer_id(), "id": running.0,
                      "since": ack["detail"]["cursor"] });
    let op: ManageOp = serde_json::from_value(raw.clone()).unwrap();
    let again = kampr_node::docker::served(&herd.c.h.node, &op, raw)
        .await
        .expect("an ack from the peer");
    assert_eq!(
        again["detail"]["delta"], true,
        "a cursor lost on the way: {again}"
    );
    assert!(again["detail"].get("env").is_none(), "{again}");
}

/// A watch crosses the hub by `rid`, and the peer's pushes come back under the reader's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_peers_container_is_pushed_through_the_hub() {
    if !available() {
        return;
    }
    let herd = Herd::start_with(Role::Full, |config| config.docker.enabled = Some(true)).await;
    let running = Container::run(&["--", "echo over-the-mesh; sleep 2; echo pushed-later; sleep 600"]);
    let outbox = std::sync::Arc::new(kampr_node::outbox::Outbox::new(256));
    let watch = kampr_node::docker::watch::start(
        herd.c.h.node.clone(),
        outbox.clone(),
        41,
        herd.peer_id(),
        running.0.clone(),
    );
    let frame = || async {
        let next = tokio::time::timeout(std::time::Duration::from_secs(30), outbox.next())
            .await
            .expect("a frame")
            .expect("open");
        serde_json::from_str::<serde_json::Value>(&next.json).unwrap()
    };
    let first = frame().await;
    assert_eq!(
        (&first["t"], &first["rid"]),
        (&json!("docker.detail"), &json!(41)),
        "{first}"
    );
    assert_eq!(first["detail"]["name"], running.0.as_str(), "{first}");
    loop {
        let next = frame().await;
        assert_eq!(
            (&next["t"], &next["rid"]),
            (&json!("docker.detail"), &json!(41)),
            "{next}"
        );
        if next["detail"]["logs"]
            .as_array()
            .is_some_and(|l| l.iter().any(|l| l["line"] == "pushed-later"))
        {
            break;
        }
    }
    drop(watch);
}
