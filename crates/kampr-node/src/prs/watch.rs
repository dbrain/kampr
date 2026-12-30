//! `prs.watch` (docs/37 §3): the list, to a client that is showing it, each time it changes.

use crate::state::Node;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// A machine that joined, or a branch checked out, moves nothing here by itself.
const LOOK: Duration = Duration::from_secs(15);

struct Watching<'a>(&'a watch::Sender<usize>);

impl<'a> Watching<'a> {
    fn of(watched: &'a watch::Sender<usize>) -> Self {
        watched.send_modify(|n| *n += 1);
        Self(watched)
    }
}

impl Drop for Watching<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

pub(crate) async fn watch(node: Arc<Node>, tell: impl Fn(&Value) -> bool) {
    let mut moved = node.prs.moved.subscribe();
    let mut told = Value::Null;
    let mut watching = None;
    loop {
        let (pulls, checkouts) = tokio::join!(node.prs.standing(&node), node.prs.checkouts.now(&node));
        let now = json!({ "t": "prs", "pulls": pulls.on(&checkouts) });
        if now != told {
            if !tell(&now) {
                return;
            }
            told = now;
        }
        // Counted once it is told, or what is held would wait on the read that counting it sets off.
        watching.get_or_insert_with(|| Watching::of(&node.prs.watched));
        let _ = tokio::time::timeout(LOOK, moved.changed()).await;
    }
}
