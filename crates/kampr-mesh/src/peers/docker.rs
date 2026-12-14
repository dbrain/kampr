//! The hub's end of a followed container (docs/19): `docker.watch` towards the peer that runs it,
//! and the `docker.detail` frames it pushes back under the same `rid`.

use super::{PeerLink, Peers, RelayError};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::mpsc;
use tracing::debug;

/// Frames a peer may push ahead of a slow reader before the watch is ended; the reader then
/// watches again and starts from a whole answer.
const BACKLOG: usize = 64;

/// What a peer pushes for one watch. Dropping it tells the peer to stop.
pub struct DockerWatch {
    pub frames: mpsc::Receiver<Value>,
    link: Arc<PeerLink>,
    rid: u64,
}

impl Drop for DockerWatch {
    fn drop(&mut self) {
        if self
            .link
            .docker_watches
            .lock()
            .unwrap()
            .remove(&self.rid)
            .is_some()
        {
            let _ = self
                .link
                .request(json!({ "t": "docker.unwatch", "rid": self.rid }));
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error(transparent)]
    Relay(#[from] RelayError),
    /// The peer's build predates `docker.watch`, so its reader goes back to asking.
    #[error("that node answers docker.detail only when asked")]
    Unsupported,
}

impl Peers {
    pub fn docker_watch(&self, node: &str, id: &str) -> Result<DockerWatch, WatchError> {
        let link = self.resolve(node)?;
        if !link.state.lock().unwrap().docker_watch {
            return Err(WatchError::Unsupported);
        }
        let rid = link.next_request.fetch_add(1, Ordering::Relaxed);
        let (tx, frames) = mpsc::channel(BACKLOG);
        link.docker_watches.lock().unwrap().insert(rid, tx);
        let watch = DockerWatch {
            frames,
            link: link.clone(),
            rid,
        };
        link.request(json!({ "t": "docker.watch", "rid": rid, "node": Self::node_of(node), "id": id }))?;
        Ok(watch)
    }
}

impl PeerLink {
    pub(super) fn docker_event(&self, message: Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        let sink = self.docker_watches.lock().unwrap().get(&rid).cloned();
        let Some(sink) = sink else { return };
        let last = message["t"] == "docker.error";
        if sink.try_send(message).is_err() || last {
            debug!(node = %self.node_id, rid, last, "a docker watch ended on the hub");
            self.docker_watches.lock().unwrap().remove(&rid);
        }
    }
}
