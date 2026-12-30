//! `prs.watch`: the herd's pull requests, down the socket of a client that is showing them (docs/37).

use super::Session;
use crate::mesh::AbortOnDrop;

impl Session {
    pub(super) fn watch_pulls(&mut self) {
        let wire = self.wire.clone();
        let task = tokio::spawn(crate::prs::watch(self.node.clone(), move |list| {
            wire.send_json(list)
        }));
        self.pulls = Some(AbortOnDrop(task.abort_handle()));
    }
}
