use crate::manage::{ManageError, ManageOp};
use kampr_auth::{Auth, Store};
use kampr_core::wire::NodeEntry;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;

/// Checked before a manage op is routed: the order is this hub's, so one naming a peer must not be
/// relayed to it.
pub const OP: &str = "herd.order";

/// docs/30 §4: a machine's tags are this hub's as well, and kept beside the order.
pub const TAGS_OP: &str = "herd.tags";

const MAX_NODES: usize = 256;
const MAX_ID_BYTES: usize = 128;

pub async fn apply(store: &Store, op: &ManageOp) -> Result<(), ManageError> {
    let sent = op.nodes.as_deref().unwrap_or_default();
    if sent.is_empty() || sent.len() > MAX_NODES {
        return Err(ManageError::BadRequest(format!(
            "herd.order needs `nodes`, 1 to {MAX_NODES} node ids in order"
        )));
    }
    if sent.iter().any(|id| id.is_empty() || id.len() > MAX_ID_BYTES) {
        return Err(ManageError::BadRequest(
            "herd.order was sent something that is not a node id".into(),
        ));
    }
    let failed = |e: kampr_auth::StoreError| ManageError::BadRequest(e.to_string());
    let kept = store.herd_order().await.map_err(failed)?;
    store.set_herd_order(&merged(&kept, sent)).await.map_err(failed)
}

pub async fn apply_tags(store: &Store, op: &ManageOp) -> Result<(), ManageError> {
    let node = op
        .node
        .as_deref()
        .filter(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES)
        .ok_or_else(|| ManageError::BadRequest("herd.tags needs `node`, a node id".into()))?;
    let tags =
        crate::tags::checked(op.tags.as_deref().unwrap_or_default()).map_err(ManageError::BadRequest)?;
    store
        .set_machine_tags(node, &tags)
        .await
        .map_err(|e| ManageError::BadRequest(e.to_string()))
}

/// A machine the sender could not see, because its link has not been up since this hub started,
/// keeps its place after the machine it followed.
fn merged(kept: &[String], sent: &[String]) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    for id in sent {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    for (at, id) in kept.iter().enumerate() {
        if order.len() >= MAX_NODES {
            break;
        }
        if order.contains(id) {
            continue;
        }
        let after = at
            .checked_sub(1)
            .and_then(|before| order.iter().position(|o| *o == kept[before]))
            .map_or(0, |i| i + 1);
        order.insert(after, id.clone());
    }
    order
}

pub struct Order {
    auth: Arc<Auth>,
    changed: watch::Receiver<u64>,
    nodes: Vec<String>,
    tags: HashMap<String, Vec<String>>,
    read: bool,
}

impl Order {
    pub fn new(auth: Arc<Auth>, changed: watch::Receiver<u64>) -> Self {
        Self {
            auth,
            changed,
            nodes: Vec::new(),
            tags: HashMap::new(),
            read: false,
        }
    }

    pub async fn moved(&mut self) {
        if self.changed.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
        self.read = false;
    }

    pub async fn arrange(&mut self, nodes: &mut [NodeEntry]) {
        self.read &= !self.changed.has_changed().unwrap_or(false);
        if !self.read {
            self.changed.borrow_and_update();
            let store = self.auth.store();
            match (store.herd_order().await, store.machine_tags().await) {
                (Ok(order), Ok(tags)) => {
                    self.nodes = order;
                    self.tags = tags;
                    self.read = true;
                }
                (Err(e), _) | (_, Err(e)) => {
                    tracing::warn!(error = %e, "could not read the machines' order and tags")
                }
            }
        }
        for node in nodes.iter_mut() {
            node.order = self
                .nodes
                .iter()
                .position(|id| *id == node.id)
                .map(|at| at as u32);
            node.tags = self.tags.get(&node.id).cloned().unwrap_or_default();
        }
        nodes.sort_by(NodeEntry::cmp_listed);
    }
}

#[cfg(test)]
mod tests {
    use super::merged;

    #[test]
    fn a_machine_that_was_not_sent_keeps_its_place() {
        for (kept, sent, want) in [
            ("", "b a", "b a"),
            ("a b c", "c b a", "c b a"),
            ("a b c", "c a", "c a b"),
            ("a b c", "c b", "a c b"),
            ("a x y b", "b a", "b a x y"),
            ("a b", "b n a", "b n a"),
            ("a b", "b b a", "b a"),
        ] {
            let list = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
            assert_eq!(merged(&list(kept), &list(sent)), list(want), "{kept} then {sent}");
        }
    }
}
