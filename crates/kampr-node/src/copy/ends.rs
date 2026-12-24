use super::peer::{moved, still};
use crate::session::agents::Asker;
use crate::state::Node;
use futures_util::stream::{Stream, StreamExt, unfold};
use kampr_auth::Role;
use kampr_copy::{CHUNK, Fault, Landed, Landing, Source, Target};
use kampr_mesh::{FetchError, RelayError, Upload};
use serde_json::json;
use std::pin::Pin;
use std::time::Duration;

pub(super) type Chunks = Pin<Box<dyn Stream<Item = Result<Vec<u8>, Fault>> + Send>>;

/// How often a copy under way asks whether its agent may still make it, which is as often as a
/// socket whose device store cannot be watched does.
const RECHECK: Duration = Duration::from_secs(2);

pub(super) async fn open(node: &Node, id: &str, name: &str, at: &Source) -> Result<Chunks, Fault> {
    if node.route(id).is_some() {
        if moved(&at.path) {
            return Err(Fault::new(format!(
                "{} leads somewhere else than when it was allowed",
                at.path.display()
            )));
        }
        let chunks = kampr_copy::pack(&at.path, at.dir);
        return Ok(Box::pin(unfold(chunks, |mut chunks| async move {
            chunks.recv().await.map(|chunk| (chunk, chunks))
        })));
    }
    let pack = kampr_journal::Source::Copy(kampr_journal::FileRef::new(&at.path)).encode();
    let transfer = node
        .peers
        .fetch_attachment(&format!("{id}/_"), &pack, u64::MAX, None)
        .await
        .map_err(|e| blamed(name, e))?;
    let name = name.to_string();
    Ok(Box::pin(unfold(transfer, move |mut transfer| {
        let name = name.clone();
        async move {
            let chunk = transfer.next_chunk().await?;
            Some((chunk.map_err(|e| blamed(&name, e)), transfer))
        }
    })))
}

/// Where the bytes of a copy go: this node's own disk, or a peer that writes them to its.
pub(super) enum Sink {
    Here(Landing),
    There {
        upload: Upload,
        name: String,
        /// Short of a chunk. A body arrives in whatever pieces a socket read, and each piece sent
        /// on its own would spend a whole chunk of the peer's window.
        held: Vec<u8>,
    },
}

impl Sink {
    pub async fn open(node: &Node, id: &str, name: &str, at: Target) -> Result<Self, Fault> {
        if node.route(id).is_some() {
            let at = still(at).await?;
            return Ok(Self::Here(Landing::open(
                at,
                Some(crate::upload::ledger(&node.state_dir)),
            )));
        }
        let upload = node
            .peers
            .land(id, &json!(at))
            .await
            .map_err(|e| blamed(name, e))?;
        Ok(Self::There {
            upload,
            name: name.to_string(),
            held: Vec::new(),
        })
    }

    async fn send(&mut self, chunk: Vec<u8>) -> Result<(), Fault> {
        match self {
            Self::Here(landing) => landing.send(chunk).await,
            Self::There { upload, name, held } => {
                held.extend_from_slice(&chunk);
                let whole = held.len() - held.len() % CHUNK;
                if whole == 0 {
                    return Ok(());
                }
                let rest = held.split_off(whole);
                let full = std::mem::replace(held, rest);
                upload.send(&full).await.map_err(|e| blamed(name, e))
            }
        }
    }

    async fn finish(self) -> Result<Landed, Fault> {
        match self {
            Self::Here(landing) => landing.finish().await,
            Self::There {
                mut upload,
                name,
                held,
            } => {
                upload.send(&held).await.map_err(|e| blamed(&name, e))?;
                let landed = upload.finish().await.map_err(|e| blamed(&name, e))?;
                serde_json::from_value(landed)
                    .map_err(|_| Fault::new(format!("{name} did not say what it wrote")))
            }
        }
    }
}

/// Every byte of `from` into `into`, which holds back whoever `from` is when it is slow.
pub(super) async fn pour(mut from: Chunks, mut into: Sink) -> Result<Landed, Fault> {
    while let Some(chunk) = from.next().await {
        into.send(chunk?).await?;
    }
    into.finish().await
}

/// Returns only once the device making a copy may no longer: it was revoked, or its grant was
/// turned down to look only, while the copy ran.
pub(super) async fn cut_off(node: &Node, asker: &Asker) -> Fault {
    loop {
        tokio::time::sleep(RECHECK).await;
        let store = node.auth.store();
        // A store that cannot be read says nothing about the device; its socket closes over that.
        let Ok(device) = store.device(&asker.device.id).await else {
            continue;
        };
        let Some(device) = device.filter(|d| d.active(kampr_auth::now()) && d.role.writes()) else {
            return Fault::new("this grant was revoked while the copy ran");
        };
        if device.role == Role::Agent && crate::session::agents::changing(node, &device).await.is_err() {
            return Fault::new("this grant was made read-only while the copy ran");
        }
    }
}

/// What went wrong on another machine, naming it.
fn blamed(name: &str, e: FetchError) -> Fault {
    Fault::new(match e {
        FetchError::Said(why) => format!("on {name}: {why}"),
        FetchError::Link(RelayError::NoAnswer) => {
            format!("{name} stopped answering part way, so nothing was written")
        }
        FetchError::Link(_) | FetchError::Truncated => {
            format!("the link to {name} dropped part way, so nothing was written")
        }
        FetchError::Refused(code) if code == "busy" => {
            format!("{name} is already moving as many files as it will at once: try again when they are done")
        }
        FetchError::Refused(code) if code == "read_only" => {
            format!("{name} does not let this hub change anything on it")
        }
        FetchError::Refused(code) if code == "idle" => format!("the copy to {name} stopped moving"),
        e => format!("{name} refused the copy: {e}"),
    })
}
