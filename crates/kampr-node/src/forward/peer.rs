//! The far end of a forwarded stream: the node that owns the port, or one relaying it further down
//! (docs/31 §4).

use crate::mesh::AbortOnDrop;
use crate::outbox::{Frame, Outbox};
use crate::state::Node;
use kampr_mesh::forward::{FWD_WINDOW, Fwd, Lane, pump};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

pub struct Forwarding {
    pub events: mpsc::Sender<Fwd>,
    _task: AbortOnDrop,
}

pub struct Open {
    pub node: Arc<Node>,
    pub outbox: Arc<Outbox>,
    pub rid: u64,
    pub target: String,
    pub port: u16,
    pub window: u32,
}

struct NodeLane(Arc<Outbox>);

impl Lane for NodeLane {
    fn control(&self, frame: Value) -> bool {
        self.0.push(Frame::plain(frame.to_string()))
    }

    /// The bulk lane refuses when full as well as when closed, and a full one only means the link
    /// is busy with other streams' chunks.
    async fn data(&self, frame: Value) -> bool {
        let text = frame.to_string();
        for _ in 0..6000 {
            if self.0.push_bulk(Frame::plain(text.clone())) {
                return true;
            }
            if self.0.is_closed() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        false
    }
}

trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static> Stream for T {}

async fn connect(node: &Node, target: &str, port: u16) -> Result<Box<dyn Stream>, &'static str> {
    if node.route(target).is_some() {
        return super::dial::dial(port, super::proxy::DIAL)
            .await
            .map(|s| Box::new(s) as Box<dyn Stream>)
            .map_err(|_| "refused");
    }
    if node.peers.link_for(target).is_none() {
        return Err("not_found");
    }
    node.peers
        .forward(target, port)
        .await
        .map(|s| Box::new(s) as Box<dyn Stream>)
        .map_err(|_| "refused")
}

pub fn open(ctx: Open) -> Forwarding {
    let (events, rx) = mpsc::channel(FWD_WINDOW as usize + 8);
    let task = tokio::spawn(async move {
        let Open {
            node,
            outbox,
            rid,
            target,
            port,
            window,
        } = ctx;
        match connect(&node, &target, port).await {
            Ok(stream) => {
                outbox.push(Frame::plain(json!({ "t": "fwd.ok", "rid": rid }).to_string()));
                pump(stream, rid, rx, NodeLane(outbox), window.clamp(1, FWD_WINDOW)).await;
            }
            Err(code) => {
                outbox.push(Frame::plain(
                    json!({ "t": "fwd.error", "rid": rid, "code": code }).to_string(),
                ));
            }
        }
    });
    Forwarding {
        events,
        _task: AbortOnDrop(task.abort_handle()),
    }
}
