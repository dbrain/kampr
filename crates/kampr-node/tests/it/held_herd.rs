//! A node whose herd only a test publishes.

use kampr_node::Node;
use std::time::Duration;

/// The node's own rebuild publishes an empty herd for a node with no herdr, and one landing after
/// `publish_herd` takes the test's pane away under it: the rebuild runs on its own clock, and a
/// wake as early as the first listening-port scan lands it seconds in, on a loaded runner before the
/// test has asked for anything. Its tasks are stopped and the last rebuild let land first.
pub(crate) async fn stop_rebuilds(node: &Node) {
    node.shutdown();
    let mut settling = node.subscribe_herd();
    while tokio::time::timeout(Duration::from_millis(200), settling.changed())
        .await
        .is_ok()
    {}
}
