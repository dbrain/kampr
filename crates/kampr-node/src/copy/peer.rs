//! A node's own end of a copy its hub is making.

use crate::outbox::{Frame, Outbox};
use crate::served::{Refused, Served};
use crate::session::agents::Asker;
use crate::state::Node;
use crate::upload::{idle, ledger};
use crate::upload_peer::Up;
use futures_util::stream::unfold;
use kampr_auth::Entry;
use kampr_copy::{Fault, Landing, Target, Wanted};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Well inside how long a hub waits to hear from an upload before it gives up on the peer.
const STILL_GOING: Duration = Duration::from_secs(3);

pub(super) fn moved(path: &Path) -> bool {
    std::fs::canonicalize(path).ok().as_deref() != Some(path)
}

/// The reading end. The path is one this node resolved when the copy was asked about, so one that
/// resolves to somewhere else now was changed under it.
pub(crate) fn served(path: &Path) -> Result<Served, Refused> {
    if moved(path) {
        return Err(Refused::Missing);
    }
    let chunks = kampr_copy::pack(path, path.is_dir());
    let body = unfold(chunks, |mut chunks| async move {
        let chunk = chunks.recv().await?;
        Some((chunk.map_err(std::io::Error::from), chunks))
    });
    Ok(Served {
        kind: crate::zipped::ARCHIVE.to_string(),
        mime: Some(crate::zipped::TAR.to_string()),
        name: None,
        length: None,
        slice: None,
        ranges: false,
        cells: None,
        body: Box::pin(body),
    })
}

/// The frame that ends a body part way, with why when it was a copy that did.
pub(crate) fn stopped(rid: u64, why: Option<String>) -> Value {
    let mut frame = json!({ "t": "att.error", "rid": rid, "code": "not_found" });
    if let Some(why) = why {
        frame["message"] = json!(why);
    }
    frame
}

pub(crate) fn fault_in(e: &std::io::Error) -> Option<String> {
    let fault = e.get_ref()?.downcast_ref::<Fault>()?;
    Some(fault.0.clone())
}

pub(crate) struct Receiving {
    pub node: Arc<Node>,
    pub asker: Asker,
    pub outbox: Arc<Outbox>,
    pub rid: u64,
    pub target: Value,
    pub chunks: mpsc::Receiver<Up>,
}

/// The writing end: an upload whose bytes are a sealed tar, answered as an upload is and with why
/// in words when it fails.
pub(crate) async fn receive(receiving: Receiving) {
    let Receiving {
        node,
        asker,
        outbox,
        rid,
        target,
        chunks,
    } = receiving;
    let say = |frame: Value| outbox.push(Frame::plain(frame.to_string()));
    let more = |n: u32| say(json!({ "t": "up.more", "rid": rid, "n": n }));
    match land(&node, target, chunks, &more).await {
        Ok(None) => {}
        Ok(Some(landed)) => {
            node.auth.audit().record(
                &Entry::new(super::OP)
                    .device(&asker.device.id, &asker.device.name, asker.device.role.as_str())
                    .peer(&asker.peer)
                    .detail(json!({ "to": landed.path, "files": landed.files, "bytes": landed.bytes })),
            );
            let mut said = json!(landed);
            said["t"] = json!("up.ok");
            said["rid"] = json!(rid);
            say(said);
        }
        Err(why) => {
            say(json!({ "t": "up.error", "rid": rid, "code": "failed", "message": why.0 }));
        }
    }
}

/// `None` when the hub called it off, which needs no answer.
async fn land(
    node: &Node,
    target: Value,
    mut chunks: mpsc::Receiver<Up>,
    more: &impl Fn(u32) -> bool,
) -> Result<Option<kampr_copy::Landed>, Fault> {
    let allowed =
        serde_json::from_value(target).map_err(|_| Fault::new("the hub did not say where to put it"))?;
    let mut landing = Landing::open(still(allowed).await?, Some(ledger(&node.state_dir)));
    more(kampr_mesh::ATT_WINDOW);
    loop {
        let up = tokio::time::timeout(idle(node), chunks.recv())
            .await
            .map_err(|_| Fault::new("the copy stopped moving, so nothing was written"))?;
        match up {
            None => return Ok(None),
            Some(Up::Chunk(chunk)) => {
                kept_going(landing.send(chunk), more).await?;
                more(1);
            }
            Some(Up::Done) => return kept_going(landing.finish(), more).await.map(Some),
        }
    }
}

/// `work`, telling the hub every few seconds that a slow disk is not a dead peer.
async fn kept_going<T>(work: impl Future<Output = T>, more: &impl Fn(u32) -> bool) -> T {
    let mut work = std::pin::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return done,
            () = tokio::time::sleep(STILL_GOING) => {
                more(0);
            }
        }
    }
}

/// The target the operator allowed, resolved again: a link put in its way since would have the copy
/// land somewhere nobody was asked about.
pub(super) async fn still(allowed: Target) -> Result<Target, Fault> {
    let resolved = tokio::task::spawn_blocking(move || {
        let nowhere = Path::new("/");
        let path = allowed.path.display().to_string();
        let wanted = Wanted {
            path: &path,
            name: None,
            dir: Some(allowed.dir),
            overwrite: allowed.overwrite,
        };
        let now = kampr_copy::target(&wanted, nowhere, nowhere)?;
        match now.path == allowed.path {
            true => Ok(now),
            false => Err(Fault::new(format!(
                "{path} leads somewhere else than when it was allowed"
            ))),
        }
    });
    resolved
        .await
        .unwrap_or_else(|_| Err(Fault::new("it broke off while it looked")))
}
