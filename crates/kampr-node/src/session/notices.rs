//! `notices.watch`: the push payloads, down the socket of a client that raises its own (docs/16).

use super::Session;
use crate::mesh::AbortOnDrop;
use serde_json::json;

impl Session {
    pub(super) async fn watch_notices(&mut self) {
        let mut notes = self
            .node
            .push
            .desks
            .open(self.node.auth.store(), &self.device)
            .await;
        let wire = self.wire.clone();
        let task = tokio::spawn(async move {
            while let Some(note) = notes.recv().await {
                if !wire.send_json(&json!({ "t": "notice", "note": note })) {
                    return;
                }
            }
        });
        self.notices = Some(AbortOnDrop(task.abort_handle()));
    }
}
