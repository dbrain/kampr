use crate::session::agents::Asker;
use crate::state::Node;
use kampr_auth::Entry;
use kampr_copy::{Fault, Landed};
use serde_json::{Value, json};
use std::sync::Arc;

/// The audit line of a copy this node carried, written however it ends: an agent that goes away
/// part way drops it.
pub(super) struct Record {
    node: Arc<Node>,
    asker: Asker,
    said: Value,
}

impl Record {
    pub fn new(node: Arc<Node>, asker: Asker, mut said: Value) -> Self {
        said["failed"] = json!("the agent's end went away");
        Self { node, asker, said }
    }

    pub fn landed(&mut self, landed: &Landed) {
        self.done();
        self.said["bytes"] = json!(landed.bytes);
        self.said["files"] = json!(landed.files);
    }

    /// All of it was handed to the agent's machine, which writes it.
    pub fn done(&mut self) {
        if let Some(said) = self.said.as_object_mut() {
            said.remove("failed");
        }
    }

    pub fn failed(&mut self, why: &Fault) {
        self.said["failed"] = json!(why.0);
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        let device = &self.asker.device;
        self.node.auth.audit().record(
            &Entry::new(super::OP)
                .device(&device.id, &device.name, device.role.as_str())
                .peer(&self.asker.peer)
                .detail(self.said.take()),
        );
    }
}
