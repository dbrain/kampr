//! The hub's end of a forwarded stream (docs/31 §4): `fwd.open` towards the peer that owns the
//! port, then a duplex the caller speaks HTTP over while [`crate::forward::pump`] carries it.

use super::{FetchError, MANAGE_TIMEOUT, PeerLink, Peers, RelayError};
use crate::forward::{FWD_WINDOW, Fwd, Lane, pump};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::io::DuplexStream;
use tokio::sync::mpsc;
use tracing::debug;

#[derive(Debug)]
pub(super) enum FwdEvent {
    Ok,
    Refused(String),
    Stream(Fwd),
}

impl Peers {
    /// Opens a stream to `127.0.0.1:<port>` on the machine behind `node`.
    pub async fn forward(&self, node: &str, port: u16) -> Result<DuplexStream, FetchError> {
        let link = self.resolve(node)?;
        if !link.state.lock().unwrap().forward {
            return Err(FetchError::Refused("that node forwards no ports".into()));
        }
        let slot = link
            .forward_slots
            .clone()
            .acquire_owned()
            .await
            .expect("the forward slots are never closed");
        let rid = link.next_request.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel(FWD_WINDOW as usize + 8);
        link.forwards.lock().unwrap().insert(rid, tx);
        let guard = Forgets {
            link: link.clone(),
            rid,
        };
        link.request(json!({
            "t": "fwd.open", "rid": rid, "node": Self::node_of(node), "port": port, "window": FWD_WINDOW,
        }))?;
        match tokio::time::timeout(MANAGE_TIMEOUT, rx.recv()).await {
            Ok(Some(FwdEvent::Ok)) => {}
            Ok(Some(FwdEvent::Refused(code))) => return Err(FetchError::Refused(code)),
            Ok(Some(FwdEvent::Stream(_))) => return Err(FetchError::Refused("out of order".into())),
            Ok(None) => return Err(RelayError::Offline("that node left the herd".into()).into()),
            Err(_) => return Err(RelayError::NoAnswer.into()),
        }
        let (ours, theirs) = tokio::io::duplex(super::ATT_CHUNK_BYTES * 2);
        let (events, stream_rx) = mpsc::channel(FWD_WINDOW as usize + 8);
        let lane = HubLane(link.clone());
        tokio::spawn(async move {
            let _forgets = guard;
            let _slot = slot;
            let unwrap = tokio::spawn(async move {
                while let Some(event) = rx.recv().await {
                    let FwdEvent::Stream(fwd) = event else { continue };
                    if events.send(fwd).await.is_err() {
                        return;
                    }
                }
            });
            pump(ours, rid, stream_rx, lane, FWD_WINDOW).await;
            unwrap.abort();
        });
        Ok(theirs)
    }
}

struct Forgets {
    link: Arc<PeerLink>,
    rid: u64,
}

impl Drop for Forgets {
    fn drop(&mut self) {
        self.link.forwards.lock().unwrap().remove(&self.rid);
    }
}

struct HubLane(Arc<PeerLink>);

impl Lane for HubLane {
    fn control(&self, frame: Value) -> bool {
        self.0.request(frame).is_ok()
    }

    async fn data(&self, frame: Value) -> bool {
        self.0.bulk.send(frame.to_string()).await.is_ok()
    }
}

impl PeerLink {
    pub(super) fn forward_event(&self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        let event = match message["t"].as_str().unwrap_or_default() {
            "fwd.ok" => FwdEvent::Ok,
            "fwd.error" => FwdEvent::Refused(message["code"].as_str().unwrap_or("refused").to_string()),
            _ => match Fwd::parse(message) {
                Some(fwd) => FwdEvent::Stream(fwd),
                None => FwdEvent::Stream(Fwd::Stop),
            },
        };
        let sink = self.forwards.lock().unwrap().get(&rid).cloned();
        let Some(sink) = sink else { return };
        if sink.try_send(event).is_err() {
            debug!(node = %self.node_id, rid, "a peer overran a forward's window");
            self.forwards.lock().unwrap().remove(&rid);
        }
    }
}
