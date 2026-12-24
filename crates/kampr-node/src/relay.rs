use crate::wire::Wire;
use kampr_core::wire::ErrorCode;
use kampr_mesh::{Peers, RemoteEvent, RemoteWatcher};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tracing::debug;

/// How often a relayed pane whose peer has gone asks whether it is back.
///
/// It costs nothing while the peer is away — the check reads the herd this hub already holds — and
/// the task itself lives exactly as long as the watch, so an operator who leaves the pane ends it.
const PEER_RETRY: Duration = Duration::from_secs(1);

/// One peer pane, relayed to one client.
///
/// This is [`crate::session::pump_pane`]'s twin for a pane the hub does not own, and it applies
/// the *same* backpressure rule at this hop: before enqueuing a grid frame it asks whether the
/// client is keeping up, and if it is not, that pane's queued frames are dropped and it rejoins at
/// one `grid.reset` — taken from the hub's shadow of the pane, so the reset costs no round trip to
/// the peer at all.
///
/// Nothing else is ever purged. A `scrollback` message is append-only history that no later reset
/// repairs, and a `pending` prompt is a fact about the pane rather than a repaintable frame.
pub struct PeerPaneCtx {
    pub peers: Arc<Peers>,
    pub wire: Arc<Wire>,
    pub global: String,
    /// The pane as its own node names it, which differs from `global` when a hub asked this node
    /// for a view of a pane further down the chain.
    pub upstream: String,
    pub conversation: bool,
    /// The width a reflowed view was asked for, which the peer re-lays and this hub relays.
    pub reflow: Option<u16>,
    pub clipboards: Arc<crate::clipboard::Clipboards>,
    /// The client this is relayed to, as [`crate::clipboard`] knows it.
    pub session: String,
}

pub async fn pump_peer_pane(ctx: PeerPaneCtx) {
    let PeerPaneCtx {
        peers,
        wire,
        global,
        upstream,
        conversation,
        reflow,
        clipboards,
        session,
    } = ctx;
    // Whether this client has been handed a page for this pane yet. See [`first_page`].
    let mut paged = false;
    let mut watcher = match watch(&peers, &upstream, conversation, reflow) {
        Ok(watcher) => watcher,
        Err(e) => {
            wire.error(e.code(), &e.to_string(), Some(&global));
            rewatch(&peers, &upstream, conversation, reflow).await
        }
    };
    for event in watcher.initial() {
        if !emit(&peers, &wire, &global, &watcher, event, &mut paged) {
            return;
        }
    }
    loop {
        let Some(event) = watcher.recv().await else {
            // Say so on the pane rather than going quiet: a client that is told nothing shows a
            // frozen grid forever. The two ways a relayed stream ends are opposite facts and must
            // not read alike — the peer went away, or this hub refused to hold a transcript for a
            // client that had stopped draining it.
            let overrun = watcher.overrun();
            let (code, detail) = match overrun {
                true => (
                    ErrorCode::StreamUnavailable,
                    "this client fell too far behind this pane for the hub to catch it up",
                ),
                false => (ErrorCode::NodeOffline, "the node serving this pane left the herd"),
            };
            wire.error(code, detail, Some(&global));
            // **A peer that left may come back, and the pane the operator never stopped looking at
            // should move again when it does.** The hub builds a fresh link on a redial with no
            // panes on it, so nothing reattaches a reader that is still here — and until it does,
            // the herd goes green, input still reaches the pane down the new link, and the grid
            // alone stays dead. That is the shape #233 taught this project to fear, and telling
            // the reader once is only half of the answer to it.
            //
            // The ceiling is the opposite case and is not retried: that watcher was ended because
            // *this* client could not keep up, and watching again would only do it again.
            if overrun {
                return;
            }
            watcher = rewatch(&peers, &upstream, conversation, reflow).await;
            for event in watcher.initial() {
                if !emit(&peers, &wire, &global, &watcher, event, &mut paged) {
                    return;
                }
            }
            continue;
        };
        if let RemoteEvent::Passthrough(value) = &event
            && value["t"] == "clipboard"
            && !clipboards.takes(&global, &session)
        {
            continue;
        }
        if matches!(event, RemoteEvent::Update(_)) && wire.outbox().congested() {
            let dropped = wire.outbox().purge_pane(&global);
            debug!(pane = %global, dropped, "client is behind on a relayed pane; resetting instead of buffering");
            match resync(&wire, &global, &mut watcher) {
                true => continue,
                false => return,
            }
        }
        if !emit(&peers, &wire, &global, &watcher, event, &mut paged) {
            return;
        }
    }
}

/// Waits for this pane's node to rejoin the herd, then watches it again.
///
/// **Every refusal is retried, including "no node owns that pane".** A redial takes the peer's
/// remembered row out before its new link has said what it holds, so the pane is briefly owned by
/// nothing at all — and giving up on that answer would lose the reader to the one instant the
/// recovery exists for. Nothing here needs its own ceiling: this task is the watch, so it ends
/// when the operator leaves the pane or the socket goes.
async fn rewatch(peers: &Arc<Peers>, global: &str, conversation: bool, reflow: Option<u16>) -> RemoteWatcher {
    loop {
        tokio::time::sleep(PEER_RETRY).await;
        if let Ok(watcher) = watch(peers, global, conversation, reflow) {
            return watcher;
        }
    }
}

fn watch(
    peers: &Peers,
    global: &str,
    conversation: bool,
    reflow: Option<u16>,
) -> Result<RemoteWatcher, kampr_mesh::RelayError> {
    match reflow {
        Some(cols) => peers.watch_view(global, cols, conversation),
        None => peers.watch(global, conversation),
    }
}

fn resync(wire: &Wire, global: &str, watcher: &mut RemoteWatcher) -> bool {
    match watcher.resync() {
        Some(full) => wire.send_view(global, &full, watcher.reflow()),
        None => true,
    }
}

fn emit(
    peers: &Peers,
    wire: &Wire,
    global: &str,
    watcher: &RemoteWatcher,
    event: RemoteEvent,
    paged: &mut bool,
) -> bool {
    match event {
        RemoteEvent::Update(update) => wire.send_view(global, &update, watcher.reflow()),
        RemoteEvent::Scrollback(doc) => wire.send_scrollback(global, &doc),
        RemoteEvent::Passthrough(mut value) => {
            // A view is answered under the id it is relayed as; the client asked about the pane.
            if value.get("pane").is_some() {
                value["pane"] = Value::from(global);
            }
            let value = first_page(value, paged);
            match peers.can_serve_attachments(global) {
                true => wire.send_json(&value),
                false => wire.send_json(&without_attachment_promises(value, global)),
            }
        }
        // A peer's code is forwarded verbatim rather than narrowed to this build's vocabulary:
        // a newer peer may name one this hub has no variant for, and dropping it is the same
        // forward-compatibility failure as refusing an unknown `t`.
        RemoteEvent::Error { code, message } => wire.send_json(&serde_json::json!({
            "t": "error", "code": code, "message": message, "pane": global
        })),
    }
}

/// Marks the first `convo` page this client is handed for this pane as replacing what it holds.
///
/// **Only this hop knows.** A page merges by id, and the node that owns the pane decides whether
/// one replaces from its own record of what it has sent — which is a record of what it sent *the
/// hub*, not what any of the hub's clients have on screen. A phone that reconnects re-watches
/// every pane it holds and keeps its turns, so the page it is about to be handed can be a
/// conversation it left; a second phone opening the same pane has never been sent one at all. The
/// pump is per client per pane, so "this client has not been paged yet" is exactly the fact here,
/// and it is the same reasoning `kampr-node::convo` applies to a pane it owns.
///
/// A `fresh` the peer set is never cleared: it knows the transcript moved and this hop does not.
fn first_page(mut value: Value, paged: &mut bool) -> Value {
    if value.get("t").and_then(Value::as_str) != Some("convo") {
        return value;
    }
    let already = std::mem::replace(paged, true);
    if !already && let Some(page) = value.as_object_mut() {
        page.insert("fresh".into(), Value::Bool(true));
    }
    value
}

/// **The promise is this hop's to make, and it is only made when this hub can keep it.**
///
/// `GET /api/attachment/{pane}/{id}` pulls a relayed pane's bytes off the peer over the link the
/// peer dialled, so the button works — but only while there *is* a link, and only if the build at
/// the far end of it answers `att.fetch`. For a peer that is offline, one this hub has never met,
/// and one running a build from before that verb, the id resolves to nothing here and comes back
/// as the one 404 every refusal wears — reaching the operator as a dead button on a picture that
/// is intact one hop away.
///
/// A client renders a button for exactly as long as an `att` is present, so relaying one in those
/// three cases is offering a control that cannot work, which is the #233 shape. The marker text is
/// the peer's own and stays either way: the image was there, this hub just cannot fetch it.
fn without_attachment_promises(mut message: Value, global: &str) -> Value {
    let mut dropped = 0;
    let turns = message.get_mut("turns").and_then(Value::as_array_mut);
    for turn in turns.into_iter().flatten() {
        let blocks = turn.get_mut("blocks").and_then(Value::as_array_mut);
        for block in blocks.into_iter().flatten() {
            if block.as_object_mut().is_some_and(|b| b.remove("att").is_some()) {
                dropped += 1;
            }
        }
    }
    if dropped > 0 {
        debug!(pane = %global, dropped, "a relayed pane's attachments are not carried by this hub");
    }
    message
}
