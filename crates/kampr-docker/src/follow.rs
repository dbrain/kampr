//! A detail pushed rather than asked for (docs/19): the whole of it first, then a delta whenever
//! the container moved — new output, an event, a probe, or the usage while it runs.

use crate::detail::{KEPT_KEYS, detail};
use crate::directory::Directory;
use anyhow::Result;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// How often a running container's usage is read; a stopped one is read only when Docker says
/// something happened to it.
pub const TICK: Duration = Duration::from_secs(3);
/// Output comes in bursts, and one delta for a burst is what a reader sees anyway.
const SETTLE: Duration = Duration::from_millis(250);

/// Until `out` closes. An error is the container gone or Docker not answering.
pub async fn follow(directory: Arc<Directory>, id: String, out: mpsc::Sender<Value>) -> Result<()> {
    let mut revision = directory.subscribe();
    let first = detail(&directory, &id, None).await?;
    let mut cursor = first["cursor"].as_str().map(str::to_string);
    let mut running = first["state"] == "running";
    let mut sent = still(&first);
    if out.send(first).await.is_err() {
        return Ok(());
    }
    let mut wakes = None;
    loop {
        if running && wakes.is_none() {
            wakes = directory.client().log_wakes(&id).await.ok();
        }
        tokio::select! {
            _ = out.closed() => return Ok(()),
            changed = revision.changed() => if changed.is_err() { return Ok(()) },
            woke = async {
                match wakes.as_mut() {
                    Some(w) => w.next().await,
                    None => std::future::pending().await,
                }
            } => {
                if !woke {
                    wakes = None;
                }
                tokio::time::sleep(SETTLE).await;
            }
            _ = tokio::time::sleep(TICK), if running => {}
        }
        let delta = detail(&directory, &id, cursor.as_deref()).await?;
        running = delta["state"] == "running";
        let now = still(&delta);
        // An unsent delta leaves the cursor where the reader's is, so the next one carries it too.
        if now != sent || moved(&delta) {
            cursor = delta["cursor"].as_str().map(str::to_string);
            sent = now;
            if out.send(delta).await.is_err() {
                return Ok(());
            }
        }
    }
}

/// The part of an answer that is replaced each time rather than appended or kept.
fn still(answer: &Value) -> Value {
    let mut still = answer.clone();
    if let Some(map) = still.as_object_mut() {
        for key in ["logs", "events", "cursor", "since", "kept", "delta"]
            .iter()
            .chain(KEPT_KEYS.iter())
        {
            map.remove(*key);
        }
        // A whole answer leaves out what a delta has to say is null.
        map.retain(|_, value| !value.is_null());
    }
    still
}

fn moved(delta: &Value) -> bool {
    let grew = |key: &str| delta[key].as_array().is_some_and(|a| !a.is_empty());
    let resent = delta["kept"].as_array().map_or(0, Vec::len) < KEPT_KEYS.len();
    grew("logs") || grew("events") || resent
}
