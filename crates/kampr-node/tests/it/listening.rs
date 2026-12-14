//! The listening-port scan (docs/31 §5) is for the herd a session is sent, and runs only while one is.

use crate::limits::Harness;
use kampr_auth::Role;
use std::time::Duration;

#[tokio::test]
async fn the_machine_is_scanned_for_ports_only_once_a_session_is_served() {
    let h = Harness::start(|_| {}).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        h.node.listening.scans(),
        0,
        "a node nobody is connected to scanned the machine"
    );

    let device = h
        .node
        .auth
        .store()
        .create_device("looking", Role::Full, kampr_auth::now(), None, None, None)
        .await
        .expect("a device");
    let (node_side, _client_side) = kampr_mesh::transport::pair();
    let (out, incoming) = node_side.split();
    let session = tokio::spawn(kampr_node::session::run_on(
        out,
        incoming,
        h.node.clone(),
        device,
        "test".into(),
        kampr_node::session::Caller::Client,
    ));
    let scanned = tokio::time::timeout(Duration::from_secs(1), async {
        while h.node.listening.scans() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    session.abort();
    assert!(
        scanned.is_ok(),
        "a session arriving was not scanned for within a second"
    );
}
