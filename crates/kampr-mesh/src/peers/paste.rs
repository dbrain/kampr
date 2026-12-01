//! A paste pushed from the hub to a peer a chunk at a time, behind everything else on the link.
//!
//! The hub sends `paste.open` on the ordinary queue, so it keeps its place among the keystrokes
//! around it, and `paste.chunk` on the bulk one, only against the credit the peer grants with
//! `paste.more`. The chunks are slices of the base64 the client sent, so no hop decodes them.

use super::{PeerLink, Peers, RelayError};
use kampr_core::paste::CHUNK_WINDOW;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::mpsc;

/// Chunks waiting for the link. What a peer grants holds the real bound far below this.
pub(super) const BULK_QUEUE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteEvent {
    More(u32),
    Stop,
}

/// One paste in flight towards a peer. Dropping it unfinished tells the peer to forget it.
pub struct RelayedPaste {
    link: Arc<PeerLink>,
    rid: u64,
    left: usize,
}

/// What the peer says of it, until it has been sent or the link has gone.
pub struct PasteEvents {
    link: Arc<PeerLink>,
    events: mpsc::Receiver<PasteEvent>,
}

impl PasteEvents {
    /// `Ok(None)` once there is nothing more to hear, and an error when that is because the peer left.
    pub async fn next(&mut self) -> Result<Option<PasteEvent>, RelayError> {
        match self.events.recv().await {
            Some(event) => Ok(Some(event)),
            None => match self.link.gone.load(Ordering::Relaxed) {
                true => Err(self.link.ended()),
                false => Ok(None),
            },
        }
    }
}

impl Peers {
    /// Whether a paste for `pane` can cross to its node in chunks, or has to go as one frame.
    pub fn can_chunk_pastes(&self, pane: &str) -> bool {
        self.link_for(pane)
            .is_some_and(|link| link.state.lock().unwrap().paste_chunk)
    }

    /// Opens a paste of `open["size"]` characters of base64 on the pane's own node.
    pub fn open_paste(&self, pane: &str, mut open: Value) -> Result<(RelayedPaste, PasteEvents), RelayError> {
        let link = self.resolve(pane)?;
        let rid = link.next_request.fetch_add(1, Ordering::Relaxed);
        open["t"] = json!("paste.open");
        open["rid"] = json!(rid);
        let (tx, events) = mpsc::channel(CHUNK_WINDOW as usize + 2);
        link.pastes.lock().unwrap().insert(rid, tx);
        let paste = RelayedPaste {
            link: link.clone(),
            rid,
            left: open["size"].as_u64().unwrap_or_default() as usize,
        };
        link.request(open)?;
        Ok((paste, PasteEvents { link, events }))
    }
}

impl RelayedPaste {
    pub fn chunk(&mut self, b64: &str) -> Result<(), RelayError> {
        self.left = self.left.saturating_sub(b64.len());
        self.link
            .bulk
            .try_send(json!({ "t": "paste.chunk", "rid": self.rid, "b64": b64 }).to_string())
            .map_err(|e| match e {
                mpsc::error::TrySendError::Closed(_) => self.link.ended(),
                mpsc::error::TrySendError::Full(_) => RelayError::Wedged,
            })
    }

    pub fn sent(&self) -> bool {
        self.left == 0
    }
}

impl Drop for RelayedPaste {
    fn drop(&mut self) {
        let heard = self.link.pastes.lock().unwrap().remove(&self.rid).is_some();
        if heard && !self.sent() {
            let _ = self.link.request(json!({ "t": "paste.stop", "rid": self.rid }));
        }
    }
}

impl PeerLink {
    pub(super) fn paste_event(&self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        let mut pastes = self.pastes.lock().unwrap();
        if message["t"] == "paste.stop" {
            if let Some(sink) = pastes.remove(&rid) {
                let _ = sink.try_send(PasteEvent::Stop);
            }
            return;
        }
        let more = message["n"].as_u64().unwrap_or(1).min(u64::from(CHUNK_WINDOW)) as u32;
        if let Some(sink) = pastes.get(&rid) {
            let _ = sink.try_send(PasteEvent::More(more));
        }
    }
}
