//! `docker.watch` (docs/19): a container's detail pushed to one reader under its `rid`, from this
//! node's own Docker or relayed from the peer that runs it.

use crate::mesh::AbortOnDrop;
use crate::outbox::{Frame, Outbox};
use crate::state::Node;
use kampr_core::wire::ErrorCode;
use kampr_mesh::peers::WatchError;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Containers one connection may follow at once; a sheet follows one.
pub const PER_SESSION: usize = 8;

const BACKLOG: usize = 64;

/// Why a watch ended, said to its reader as a `docker.error` under the watch's `rid`.
struct Ended(Value, String);

pub fn start(node: Arc<Node>, outbox: Arc<Outbox>, rid: u64, target: String, id: String) -> AbortOnDrop {
    let task = tokio::spawn(async move {
        let ended = match node.route(&target) {
            Some(_) => local(&node, &id, &outbox, rid).await,
            None => relayed(&node, &target, &id, &outbox, rid).await,
        };
        if let Some(Ended(code, message)) = ended {
            outbox.push(Frame::plain(
                json!({ "t": "docker.error", "rid": rid, "code": code, "message": message }).to_string(),
            ));
        }
    });
    AbortOnDrop(task.abort_handle())
}

async fn local(node: &Node, id: &str, outbox: &Outbox, rid: u64) -> Option<Ended> {
    let Some(directory) = node.primary().docker.clone() else {
        return Some(Ended(
            json!(ErrorCode::BadRequest),
            "this node does not follow a docker daemon".into(),
        ));
    };
    let (tx, mut rx) = mpsc::channel(BACKLOG);
    let followed = tokio::spawn(kampr_docker::follow::follow(directory, id.to_string(), tx));
    let _stop = AbortOnDrop(followed.abort_handle());
    if pump(&mut rx, outbox, rid).await {
        return None;
    }
    match followed.await {
        Ok(Err(e)) if kampr_docker::is_not_found(&e) => {
            Some(Ended(json!(ErrorCode::UnknownPane), format!("{e:#}")))
        }
        Ok(Err(e)) => Some(Ended(json!(ErrorCode::BadRequest), format!("{e:#}"))),
        _ => None,
    }
}

async fn relayed(node: &Node, target: &str, id: &str, outbox: &Outbox, rid: u64) -> Option<Ended> {
    let mut watch = match node.peers.docker_watch(target, id) {
        Ok(watch) => watch,
        Err(WatchError::Unsupported) => {
            return Some(Ended(json!("unsupported"), WatchError::Unsupported.to_string()));
        }
        Err(WatchError::Relay(e)) => return Some(Ended(json!(e.code()), e.to_string())),
    };
    match pump(&mut watch.frames, outbox, rid).await {
        true => None,
        false => Some(Ended(
            json!(ErrorCode::NodeOffline),
            format!("{target} stopped following {id}"),
        )),
    }
}

/// `true` when the reader has gone or was already told why it ended.
async fn pump(frames: &mut mpsc::Receiver<Value>, outbox: &Outbox, rid: u64) -> bool {
    while let Some(mut frame) = frames.recv().await {
        let last = frame["t"] == "docker.error";
        // A peer's frames come as they go out; this node's own Docker gives bare details.
        if frame.get("t").is_none() {
            frame = json!({ "t": "docker.detail", "detail": frame });
        }
        frame["rid"] = json!(rid);
        if !outbox.push(Frame::plain(frame.to_string())) || last {
            return true;
        }
    }
    false
}
