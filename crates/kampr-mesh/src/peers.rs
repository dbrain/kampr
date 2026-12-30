use crate::fanout::{Delivery, Fanout, Subscriber};
use crate::handshake::Accepted;
use crate::shadow::{History, Shadow, StyleTable};
use crate::transport::{Incoming, Outgoing};
use base64::Engine;
use kampr_auth::{CutOff, Store};
use kampr_core::push::{Pulse, PulseRx};
use kampr_core::registry::PaneUpdate;
use kampr_core::scrollback::ScrollbackDoc;
use kampr_core::wire::{Cursor, ErrorCode, HerdDelta, NodeEntry, PaneEntry, RowRuns, Styles};
use kampr_core::{Reflow, deadline};
use kampr_term::RowDiff;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tracing::{debug, info, warn};

mod docker;
mod forward;
pub use docker::{DockerWatch, WatchError};
mod paste;
mod upload;
pub use paste::{PasteEvent, PasteEvents, RelayedPaste};
pub use upload::Upload;

/// Per-pane fan-out depth on the hub. Overflowing it costs a client one `grid.reset` out of the
/// hub's own shadow — never a stall, and never a round trip to the peer. Only grid frames are
/// spent that way; see [`crate::fanout`].
const PANE_FANOUT: usize = 64;
const LOST_DEPTH: usize = 64;

/// Requests the hub may have outstanding towards one peer. These are `watch`, `input` and
/// `manage` — keystrokes and structure, never frames — so the bound is generous and reaching it
/// means the link is wedged rather than busy.
const REQUEST_QUEUE: usize = 256;

const PING_INTERVAL: Duration = Duration::from_secs(5);
/// How often a link re-reads its enrolment when nothing said the store was written: a write the
/// watch cannot see, such as the file replaced under a restore.
const ENROLMENT_BACKSTOP: Duration = Duration::from_secs(60);
/// The least time between two enrolment reads woken by writes; the node's own bookkeeping writes
/// the same store.
const ENROLMENT_FLOOR: Duration = Duration::from_millis(250);
/// How far a round trip moves before it is worth a herd rebuild: the larger of these.
const RTT_MOVED_MS: f64 = 5.0;
const RTT_MOVED_SHARE: f64 = 0.25;
const MANAGE_TIMEOUT: Duration = Duration::from_secs(10);

/// How much of an attachment one `att.chunk` carries, decoded.
///
/// This is the unit of fairness at the WAN hop: a terminal frame queued while a transfer is in
/// progress waits for one chunk to be written, never for the record. The largest attachment ever
/// measured is 2.22 MB (#247), so that record is 36 chunks rather than one message that stops
/// every pane on the link for as long as the link takes to drain it.
pub const ATT_CHUNK_BYTES: usize = 64 * 1024;

/// Chunks a peer may have sent that the hub has not yet asked to replace.
///
/// The hub grants one back for each chunk it has handed to the client, so this is at once the
/// most the hub will ever hold for a transfer — 256 KiB, whatever the attachment's size — and the
/// in-flight window that keeps a WAN round trip from costing a chunk of throughput.
pub const ATT_WINDOW: u32 = 4;

/// Attachments a peer will be chunking towards one hub at a time, and uploads it will be writing.
///
/// A record transfer holds one decoded record (at most 8 MiB) until the hub has read it; a file
/// or a zip holds the window and a read-ahead, never the file. So this bounds the memory a hub
/// can make a peer hold. The peer refuses past it as `busy`, so the hub queues its own asks to the
/// same number rather than turning a refusal into a 404.
pub const ATT_TRANSFERS: usize = 4;

/// Keepalive rounds a peer may leave unanswered before the link is dropped. At the default five
/// second interval that is fifteen seconds of silence: long enough to sit out a stalled writer or
/// a paused process, short enough that a client is told a node is gone rather than left reading a
/// frozen grid and an `rtt_ms` that stopped moving.
const MISSED_PONGS: u64 = 3;

/// What one link may advertise. Every entry is held for the life of the link and searched
/// linearly on each patch, so an unbounded list is a peer spending this hub's memory and CPU;
/// a peer past either is closed rather than trimmed, since a herd with entries missing would be
/// served as if it were whole.
const MAX_LINK_NODES: usize = 256;
const MAX_LINK_PANES: usize = 4096;

#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error("no node in this herd owns {0}")]
    Unknown(String),
    #[error("{0}")]
    Offline(String),
    #[error("the link to that node is not accepting requests")]
    Wedged,
    #[error("that node did not answer")]
    NoAnswer,
}

impl RelayError {
    /// The wire's own error codes, so a relayed failure reads to a client exactly like a local one.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Unknown(_) => ErrorCode::UnknownPane,
            Self::Offline(_) | Self::Wedged | Self::NoAnswer => ErrorCode::NodeOffline,
        }
    }
}

/// Why a relayed attachment did not arrive.
///
/// Nothing here is shown to a client as itself. The route that serves an attachment answers every
/// refusal the same way on purpose — an escape, a stale id and an id for somebody else's
/// transcript must not be distinguishable from outside — and a hop across the mesh must not be
/// the one that says which. This exists so the *log* can, and so the one refusal that is already
/// its own status locally (too large) still is.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error(transparent)]
    Link(#[from] RelayError),
    #[error("this attachment is larger than the node will serve")]
    TooLarge(u64),
    #[error("that node refused the attachment: {0}")]
    Refused(String),
    /// Why a copy (docs/28) stopped, in the peer's own words.
    #[error("{0}")]
    Said(String),
    #[error("that node stopped sending the attachment")]
    Truncated,
    #[error("the range asked for starts past the end of a {0}-byte file")]
    Unsatisfiable(u64),
}

/// What the peer says its attachment is. Every field is the peer's own claim and none of it
/// decides what this hub serves: the media type is run through the same allowlist a local one is,
/// and `bytes` is checked against the ceiling before a byte is pulled and again as they arrive.
///
/// `bytes` is `None` for a body whose length nobody knows until it ends — a zip built as it is
/// sent — and the ceiling is then held against the running count instead. `total` is the whole
/// file's size, present only when the peer answered a range.
#[derive(Debug, Clone, Default)]
pub struct AttHeader {
    pub kind: String,
    pub mime: Option<String>,
    pub name: Option<String>,
    pub bytes: Option<u64>,
    pub total: Option<u64>,
    pub cells: Option<(u16, u16)>,
}

/// The slice of a file a hub asks a peer for: `start` and an inclusive `end`, as HTTP has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: u64,
    pub end: Option<u64>,
}

#[derive(Debug)]
enum AttEvent {
    Open(AttHeader),
    Chunk(Vec<u8>),
    End,
    Refused(String),
    Said(String),
    Unsatisfiable(u64),
}

#[derive(Debug, Clone)]
pub enum RemoteEvent {
    Update(PaneUpdate),
    Scrollback(ScrollbackDoc),
    /// Forwarded verbatim: a pending prompt is already addressed by a global pane id, so the hub
    /// has nothing to rewrite.
    Passthrough(Value),
    Error {
        code: String,
        message: String,
    },
}

/// Every node this hub reaches over a mesh link, live or remembered.
#[derive(Debug, Clone, Default)]
pub struct PeerHerd {
    pub nodes: Vec<NodeEntry>,
    pub panes: Vec<PaneEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerState {
    Live,
    Offline,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct PeersConfig {
    pub ping_interval: Duration,
    pub pane_fanout: usize,
    /// The node id of the machine this hub is running on.
    ///
    /// A peer's `herd` is checked against the ids the *links* hold, and the hub's own is not one
    /// of them — so without this a peer may advertise the operator's own machine and have it
    /// merged in beside the real entry, where a client keyed on node id keeps whichever arrived
    /// last. `None` is a `Peers` that is not a node's, and only tests have one.
    pub own_node_id: Option<String>,
    pub enrolment_backstop: Duration,
}

impl Default for PeersConfig {
    fn default() -> Self {
        Self {
            ping_interval: PING_INTERVAL,
            pane_fanout: PANE_FANOUT,
            own_node_id: None,
            enrolment_backstop: ENROLMENT_BACKSTOP,
        }
    }
}

#[derive(Debug, Default)]
struct Remembered {
    nodes: Vec<NodeEntry>,
    panes: Vec<PaneEntry>,
    detail: String,
}

/// The hub's side of the mesh: the live links, and what it remembers of the ones that dropped.
///
/// A peer going away is one node in the herd going offline. It costs its own panes and nothing
/// else — every other link, and the hub's own sessions, are untouched by construction, because a
/// link owns nothing but its own tasks.
pub struct Peers {
    config: PeersConfig,
    links: Mutex<Vec<Arc<PeerLink>>>,
    remembered: Mutex<HashMap<String, Remembered>>,
    /// Node id to the key enrolled with it. Nothing but that key may answer for the id, live or
    /// not: a neighbour's advertisement is how an id a down node holds would otherwise be taken.
    bound: Mutex<HashMap<String, String>>,
    herd: watch::Sender<Arc<PeerHerd>>,
    lost: broadcast::Sender<(String, u64)>,
    enrolment: Pulse,
}

impl Peers {
    pub fn new(config: PeersConfig) -> Arc<Self> {
        let (herd, _) = watch::channel(Arc::new(PeerHerd::default()));
        Arc::new(Self {
            config,
            links: Mutex::new(Vec::new()),
            remembered: Mutex::new(HashMap::new()),
            bound: Mutex::new(HashMap::new()),
            herd,
            lost: broadcast::channel(LOST_DEPTH).0,
            enrolment: Pulse::new(),
        })
    }

    /// The store the enrolments are in was written, perhaps by `kampr mesh revoke` in another
    /// process: every link re-reads its own row.
    pub fn enrolment_written(&self) {
        self.enrolment.bump();
    }

    /// Every hold a peer says was taken from one of this hub's viewers, as the global pane id and
    /// the peer's lease.
    pub fn subscribe_lost(&self) -> broadcast::Receiver<(String, u64)> {
        self.lost.subscribe()
    }

    /// Only about a pane of the node this link is, since nothing else checks what a peer names.
    fn hold_lost(&self, link: &Arc<PeerLink>, message: &Value) {
        let (Some(pane), Some(lease)) = (message["pane"].as_str(), message["lease"].as_u64()) else {
            return;
        };
        if self.link_for(pane).is_some_and(|owner| Arc::ptr_eq(&owner, link)) {
            let _ = self.lost.send((pane.to_string(), lease));
        }
    }

    pub fn herd(&self) -> Arc<PeerHerd> {
        self.herd.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<PeerHerd>> {
        self.herd.subscribe()
    }

    pub fn links(&self) -> Vec<Arc<PeerLink>> {
        self.links.lock().unwrap().clone()
    }

    /// The node id behind a node id or a global pane id. A pane id is `<node_id>/<pane_id>` and a
    /// herdr pane id never contains a slash, so the first one separates them.
    fn node_of(id: &str) -> &str {
        id.split_once('/').map_or(id, |(node, _)| node)
    }

    /// The handshake is the only thing that says which link answers for a node id, so it is asked
    /// first and the peer's own advertisement is only the fallback — and only from the key the id
    /// is bound to, when it is bound to one.
    pub fn link_for(&self, id: &str) -> Option<Arc<PeerLink>> {
        let node = Self::node_of(id);
        let owner = self.owner_of(node);
        let links = self.links.lock().unwrap();
        links
            .iter()
            .find(|link| link.node_id == node)
            .or_else(|| {
                links.iter().find(|link| {
                    owner.as_ref().is_none_or(|key| *key == link.pubkey) && link.advertises(node)
                })
            })
            .cloned()
    }

    /// Replaces the node ids bound to enrolled keys, as `(node_id, pubkey)` of every active row.
    pub fn bind(&self, rows: impl IntoIterator<Item = (String, String)>) {
        *self.bound.lock().unwrap() = rows.into_iter().collect();
    }

    /// The key a node id belongs to: the one enrolled with it, or the one whose dropped link last
    /// advertised it.
    fn owner_of(&self, node: &str) -> Option<String> {
        if let Some(key) = self.bound.lock().unwrap().get(node) {
            return Some(key.clone());
        }
        self.remembered
            .lock()
            .unwrap()
            .iter()
            .find(|(_, away)| away.nodes.iter().any(|n| n.id == node))
            .map(|(key, _)| key.clone())
    }

    pub fn state(&self, id: &str) -> PeerState {
        let node = Self::node_of(id);
        if self.link_for(node).is_some() {
            return PeerState::Live;
        }
        match self
            .remembered
            .lock()
            .unwrap()
            .values()
            .any(|r| r.nodes.iter().any(|n| n.id == node))
        {
            true => PeerState::Offline,
            false => PeerState::Unknown,
        }
    }

    /// Why a node is unreachable, in the words the log would use.
    pub fn detail(&self, id: &str) -> Option<String> {
        let node = Self::node_of(id);
        self.remembered
            .lock()
            .unwrap()
            .values()
            .find(|r| r.nodes.iter().any(|n| n.id == node))
            .map(|r| r.detail.clone())
    }

    pub fn watch(&self, pane: &str, conversation: bool) -> Result<RemoteWatcher, RelayError> {
        self.resolve(pane)?
            .watch(pane, conversation, self.config.pane_fanout)
    }

    /// A pane re-laid at `cols` by the peer, relayed as a pane of its own on the link (the id
    /// [`Self::relayed_as`] names), so every watcher of one width on this hub shares one stream.
    /// A peer whose build cannot serve one is watched as the pane itself, labelled `unsupported`.
    pub fn watch_view(&self, pane: &str, cols: u16, conversation: bool) -> Result<RemoteWatcher, RelayError> {
        let link = self.resolve(pane)?;
        match link.serves_reflow() {
            true => link.watch(
                &kampr_core::view_key(pane, cols),
                conversation,
                self.config.pane_fanout,
            ),
            false => link
                .watch(pane, conversation, self.config.pane_fanout)
                .map(|watcher| watcher.labelled(Reflow::Unsupported)),
        }
    }

    /// The id a watch of `pane` asking for `reflow` is relayed under, and so the id every verb
    /// about that watch's grid (`find`, `convo.*`) has to name on the link to reach the same view.
    pub fn relayed_as(&self, pane: &str, reflow: Option<u16>) -> String {
        match reflow {
            Some(cols) if self.link_for(pane).is_some_and(|link| link.serves_reflow()) => {
                kampr_core::view_key(pane, cols)
            }
            _ => pane.to_string(),
        }
    }

    /// Re-watching a relayed pane must not close it in between — the mesh twin of #252.
    ///
    /// A [`RemotePane`] is kept alive by its watchers and by nothing else, so a caller that stops
    /// its old watch before starting the new one *is* the last watcher: the hub's shadow of the
    /// pane, the history it has stitched and the upstream `watch` all go with it, and what the
    /// replacement gets is a freshly minted pane — a blank grid over content a viewer was already
    /// looking at, an empty history, and a second crossing of the WAN. Taken across the swap, a
    /// re-watch is a re-attach: the peer is asked nothing at all.
    ///
    /// The hold is a strong reference and nothing more. It sends no request, so it cannot become a
    /// second upstream watch, and it releases the pane exactly as a watcher does — a relayed pane
    /// nobody is watching and nobody is holding is still unwatched upstream.
    pub fn hold_while(&self, pane: &str, stop: impl FnOnce()) -> Option<PeerHold> {
        let hold = self.link_for(pane).and_then(|link| link.hold(pane));
        stop();
        hold
    }

    /// Keystrokes and answers: fire and forget, exactly as they are locally. The peer's own
    /// session decides whether they are allowed, and says so on its own error channel.
    pub fn relay(&self, addressed_to: &str, message: Value) -> Result<(), RelayError> {
        self.resolve(addressed_to)?.request(message)
    }

    pub async fn manage(&self, addressed_to: &str, message: Value) -> Result<Value, RelayError> {
        self.resolve(addressed_to)?.manage(message).await
    }

    /// Whether a pane's node can hand this hub the bytes behind an attachment id.
    ///
    /// False for a node that is offline, for one this hub has never met, and for one whose build
    /// predates `att.fetch` — three different reasons the button must be absent rather than
    /// present and answering 404. It is the peer's own `hello` that says so, which is the only
    /// claim about a build that arrives after the handshake and before the first pane.
    pub fn can_serve_attachments(&self, id: &str) -> bool {
        self.link_for(id).is_some_and(|link| link.serves_attachments())
    }

    /// Whether a pane's node can answer a `find`. False for a node that is offline, one this hub
    /// has never met, and one whose build predates the verb — and the last of those is why this is
    /// asked at all: every other relayed verb is fire-and-forget, so an older peer ignoring one
    /// costs nothing, where an ignored `find` is a search that never comes back.
    pub fn can_find(&self, id: &str) -> bool {
        self.link_for(id).is_some_and(|link| link.serves_find())
    }

    /// The same question for the transcript search, asked separately: a peer can be new enough to
    /// answer `find` and predate `convo.find`, and one promise standing in for the other is a
    /// client left waiting for a frame that is never coming.
    pub fn can_convo_find(&self, id: &str) -> bool {
        self.link_for(id).is_some_and(|link| link.serves_convo_find())
    }

    /// `pane.size`'s `grow` mode, which a peer that predates it refuses as an unknown mode. `None`
    /// when no link serves `id` at all, which is a different answer.
    pub fn can_grow(&self, id: &str) -> Option<bool> {
        self.link_for(id).map(|link| link.serves_grow())
    }

    /// Pulls one attachment off a peer, a chunk at a time.
    ///
    /// `ceiling` is the caller's own decoded-bytes limit, enforced *before* anything is pulled —
    /// the peer's header is a claim, so it is refused on the claim and then again on the arithmetic
    /// as chunks arrive, because a peer that lied about the size would otherwise stream for ever.
    pub async fn fetch_attachment(
        &self,
        pane: &str,
        id: &str,
        ceiling: u64,
        span: Option<Span>,
    ) -> Result<Transfer, FetchError> {
        let link = self.resolve(pane)?;
        // The same fact the promise is keyed on, asked again at the moment it is relied on: a
        // build with no `att.fetch` would leave this request waiting out its deadline for an
        // answer that is never coming.
        if !link.serves_attachments() {
            return Err(FetchError::Refused("that node has no attachment route".into()));
        }
        link.fetch_attachment(pane, id, ceiling, span).await
    }

    fn resolve(&self, id: &str) -> Result<Arc<PeerLink>, RelayError> {
        if let Some(link) = self.link_for(id) {
            return Ok(link);
        }
        match self.state(id) {
            PeerState::Offline => {
                Err(RelayError::Offline(self.detail(id).unwrap_or_else(|| {
                    "that node is not connected to this hub".into()
                })))
            }
            _ => Err(RelayError::Unknown(id.to_string())),
        }
    }

    /// Ends every live link to a node, by key, id, name or fingerprint. Revoking a peer has to
    /// bite on the connection that is already open, not at the next handshake.
    pub fn disconnect(&self, needle: &str) -> bool {
        let mut ended = false;
        for link in self.links() {
            if link.pubkey == needle || link.node_id == needle || link.name == needle {
                link.close("revoked");
                ended = true;
            }
        }
        ended
    }

    /// Drops what the herd remembers of a peer's link that has ended, for a peer that is not coming
    /// back: a released child, whose nodes would otherwise stay listed offline.
    pub fn forget(&self, pubkey: &str) {
        let forgotten = self.remembered.lock().unwrap().remove(pubkey).is_some();
        if forgotten {
            self.publish();
        }
    }

    /// [`Self::forget`] for each of `keys` that is not a node this one hosts, which says itself
    /// why it is cut off.
    pub fn forget_away(&self, keys: &[String]) {
        let own = self.config.own_node_id.as_deref();
        let hosted = |away: &Remembered| {
            away.nodes
                .iter()
                .any(|n| own.is_some() && n.parent.as_deref() == own)
        };
        let mut remembered = self.remembered.lock().unwrap();
        let before = remembered.len();
        remembered.retain(|key, away| !keys.contains(key) || hosted(away));
        let forgotten = remembered.len() < before;
        drop(remembered);
        if forgotten {
            self.publish();
        }
    }

    /// Serves one authenticated mesh link until it ends. Every failure inside is this link's
    /// alone: it detaches, its nodes go offline, and the rest of the herd never notices.
    pub async fn serve<O: Outgoing, I: Incoming>(self: &Arc<Self>, accepted: Accepted, out: O, incoming: I) {
        self.serve_link(accepted, out, incoming, Hosted::default()).await;
    }

    /// [`Self::serve`] for a node this one spawned and hosts: everything the link's own node
    /// advertises is published as this node's child. Only the spawning side can say so, which is
    /// why it is a different call rather than anything the peer sends.
    pub async fn serve_adopted<O: Outgoing, I: Incoming>(
        self: &Arc<Self>,
        accepted: Accepted,
        out: O,
        incoming: I,
        via: Option<&str>,
    ) {
        let hosted = Hosted {
            parent: self.config.own_node_id.clone(),
            via: via.map(str::to_string),
        };
        self.serve_link(accepted, out, incoming, hosted).await;
    }

    /// Lists a hosted node that has no link, with why. The nodes its last link advertised stay
    /// listed and take the new reason; a node that has never linked is listed as `entry`.
    pub fn absent(&self, pubkey: &str, entry: NodeEntry, why: &str) {
        let links = self.links.lock().unwrap();
        if links.iter().any(|link| link.pubkey == pubkey) {
            return;
        }
        let mut remembered = self.remembered.lock().unwrap();
        drop(links);
        let record = remembered.entry(pubkey.to_string()).or_default();
        if record.nodes.is_empty() {
            record.nodes.push(entry);
        }
        record.detail = why.to_string();
        drop(remembered);
        self.publish();
    }

    async fn serve_link<O: Outgoing, I: Incoming>(
        self: &Arc<Self>,
        accepted: Accepted,
        mut out: O,
        mut incoming: I,
        hosted: Hosted,
    ) {
        let (requests, mut outbound) = mpsc::channel(REQUEST_QUEUE);
        let (bulk, mut bulk_out) = mpsc::channel::<String>(paste::BULK_QUEUE);
        let link = Arc::new(PeerLink {
            node_id: accepted.node.node_id.clone(),
            name: accepted.node.name.clone(),
            pubkey: accepted.node.pubkey.clone(),
            build: accepted.build.clone(),
            hosted,
            requests,
            bulk,
            state: Mutex::new(LinkState::default()),
            panes: Mutex::new(HashMap::new()),
            manages: Mutex::new(HashMap::new()),
            transfers: Mutex::new(HashMap::new()),
            uploads: Mutex::new(HashMap::new()),
            forwards: Mutex::new(HashMap::new()),
            forward_slots: Arc::new(tokio::sync::Semaphore::new(crate::forward::FWD_HUB_STREAMS)),
            docker_watches: Mutex::new(HashMap::new()),
            pastes: Mutex::new(HashMap::new()),
            transfer_slots: Arc::new(tokio::sync::Semaphore::new(ATT_TRANSFERS)),
            next_request: AtomicU64::new(1),
            closed: Arc::new(tokio::sync::Notify::new()),
            closed_reason: Mutex::new(None),
            superseded: AtomicBool::new(false),
            forgotten: AtomicBool::new(false),
            gone: AtomicBool::new(false),
        });
        // A key is a node's identity, so a second link holding the same one is that node dialling
        // again before this hub noticed the first socket die. Two rows for one peer publish it
        // twice and route to whichever the scan reaches first, which may be the dead one.
        for stale in self.take_links(|other| other.pubkey == link.pubkey) {
            stale.superseded.store(true, Ordering::Relaxed);
            stale.close("the same node dialled again");
        }
        // Nothing after the handshake constrains what a peer says about itself, so the node id a
        // link answers for is the authenticated one and no two links may hold it. An enrolled but
        // hostile machine claiming another's id would otherwise be handed its watch, input and
        // manage traffic — one compromised host reading another's terminals through the hub that
        // exists to join them.
        if let Some(holder) = self.holder_of(&link.node_id) {
            warn!(
                node = %link.node_id, name = %link.name,
                fingerprint = %accepted.node.fingerprint(),
                held_by = %holder.name, "refused a mesh link claiming a node id another link holds",
            );
            out.close().await;
            return;
        }
        self.links.lock().unwrap().push(link.clone());
        self.bound
            .lock()
            .unwrap()
            .insert(link.node_id.clone(), link.pubkey.clone());
        self.evict_claims(&link);
        // Forget the old record by key *and* by node id: a node that regenerated its identity is
        // a new row here, and leaving the previous one would list it twice, once offline forever.
        self.remembered.lock().unwrap().retain(|key, remembered| {
            *key != link.pubkey && !remembered.nodes.iter().any(|n| n.id == link.node_id)
        });
        info!(node = %link.node_id, name = %link.name, "peer joined the herd");
        self.publish();

        let writer = tokio::spawn(async move {
            loop {
                let text = tokio::select! {
                    biased;
                    Some(text) = outbound.recv() => text,
                    Some(text) = bulk_out.recv() => text,
                    else => break,
                };
                if !out.send(text).await {
                    break;
                }
            }
            out.close().await;
        });
        let pinger = tokio::spawn(keepalive(link.clone(), self.config.ping_interval));
        let enrolled = tokio::spawn(stays_enrolled(
            link.clone(),
            accepted.store.clone(),
            self.enrolment.subscribe(),
            self.config.enrolment_backstop,
        ));

        let closed = link.closed.clone();
        let reason = loop {
            tokio::select! {
                text = incoming.recv() => {
                    let Some(text) = text else { break "the peer closed the link".to_string() };
                    self.receive(&link, &text);
                }
                () = closed.notified() => break link
                    .closed_reason
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| "the link was closed by this hub".into()),
            }
        };

        pinger.abort();
        enrolled.abort();
        writer.abort();
        self.detach(&link, &reason);
    }

    fn detach(&self, link: &Arc<PeerLink>, reason: &str) {
        self.links
            .lock()
            .unwrap()
            .retain(|other| !Arc::ptr_eq(other, link));
        let state = link.state.lock().unwrap();
        let detail = format!("{} is not connected: {reason}", link.name);
        for pane in link.panes.lock().unwrap().values().filter_map(Weak::upgrade) {
            pane.gone("node_offline", &detail);
        }
        // A half-served attachment ends with the link rather than waiting out its own deadline:
        // the request behind it is a client holding a socket open for bytes that cannot arrive.
        link.transfers.lock().unwrap().clear();
        link.uploads.lock().unwrap().clear();
        // And a manage op in flight, for the same reason and one more: it is a control the
        // operator is watching a spinner on. Dropping its waiter answers it now instead of after
        // `MANAGE_TIMEOUT`, and the flag is what makes that answer *"that node is not connected"*
        // rather than *"that node did not answer"* — which is a peer that is there and slow, and
        // the wrong thing to tell somebody whose laptop just closed.
        link.gone.store(true, Ordering::Relaxed);
        link.manages.lock().unwrap().clear();
        link.pastes.lock().unwrap().clear();
        // A superseded link is the same node's previous socket, and its successor is already
        // serving: remembering it would list that node twice, once offline for ever.
        let forgotten = link.forgotten.load(Ordering::Relaxed) && link.hosted.parent.is_none();
        if !link.superseded.load(Ordering::Relaxed) && !forgotten {
            self.remembered.lock().unwrap().insert(
                link.pubkey.clone(),
                Remembered {
                    nodes: state
                        .nodes
                        .iter()
                        .map(|node| NodeEntry {
                            parent: link.hosted_as(node).parent,
                            via: link.hosted_as(node).via,
                            ..node.clone()
                        })
                        .collect(),
                    panes: state.panes.clone(),
                    detail: detail.clone(),
                },
            );
        }
        drop(state);
        warn!(node = %link.node_id, name = %link.name, %reason, "peer left the herd");
        self.publish();
    }

    /// Everything a peer says that changes the herd, applied and republished; everything it says
    /// about a pane, handed to that pane's watchers.
    fn receive(&self, link: &Arc<PeerLink>, text: &str) {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            debug!(node = %link.node_id, "a peer sent something that is not JSON");
            return;
        };
        match message["t"].as_str().unwrap_or_default() {
            "herd" => {
                let mut nodes: Vec<NodeEntry> = from_value(message.get("nodes"));
                let mut panes: Vec<PaneEntry> = from_value(message.get("panes"));
                self.keep_own(link, &mut nodes, &mut panes);
                if nodes.len() > MAX_LINK_NODES || panes.len() > MAX_LINK_PANES {
                    link.close("it advertised more than one link may hold");
                    return;
                }
                let mut state = link.state.lock().unwrap();
                state.nodes = nodes;
                state.panes = panes;
                drop(state);
                self.publish();
            }
            "herd.patch" => {
                let mut added: HerdDelta = from_one(message.get("added"));
                let mut changed: HerdDelta = from_one(message.get("changed"));
                let removed: Vec<String> = from_value(message.get("removed_ids"));
                self.keep_own(link, &mut added.nodes, &mut added.panes);
                self.keep_own(link, &mut changed.nodes, &mut changed.panes);
                let mut state = link.state.lock().unwrap();
                let held = state.apply(added, changed, &removed);
                drop(state);
                if !held {
                    link.close("it advertised more than one link may hold");
                    return;
                }
                self.publish();
            }
            "styles" => {
                if let Ok(styles) = serde_json::from_value::<Styles>(message) {
                    let absorbed = link.state.lock().unwrap().styles.absorb(&styles);
                    if !absorbed {
                        warn!(
                            node = %link.node_id, from = styles.from,
                            "a peer's styles did not continue the table it was appending to",
                        );
                        link.close("a styles message skipped past the table it appends to");
                    }
                }
            }
            "grid.reset" => link.grid_reset(&message),
            "grid.patch" => link.grid_patch(&message),
            "scrollback" => link.scrollback(&message),
            "pending" | "convo" | "claude.hooks" | "find" | "pasted" => link.passthrough(&message),
            "convo.input" | "clipboard" => link.every_view(&message),
            // By prefix, so a frame a peer newer than this hub adds still reaches its pane's readers.
            t if t.starts_with("convo.") => link.passthrough(&message),
            "error" => link.error(&message),
            "managed" => link.managed(message),
            "att.open" | "att.chunk" | "att.end" | "att.error" => link.attachment(&message),
            "up.more" | "up.ok" | "up.error" => link.upload_event(&message),
            t if t.starts_with("fwd.") => link.forward_event(&message),
            "docker.detail" | "docker.error" => link.docker_event(message),
            "paste.more" | "paste.stop" => link.paste_event(&message),
            "hold.lost" => self.hold_lost(link, &message),
            // The one thing in `hello` the handshake did not already establish: whether this
            // peer's build answers `att.fetch`. A hub that guessed would advertise an attachment
            // button an older peer cannot serve, which is the bug this whole path exists to fix.
            "hello" => link.absorb_hello(&message),
            // A round trip is what a client renders to say how far away a node is, but only one that
            // moved enough to read differently is worth rebuilding the herd for.
            "pong" => {
                let measured = link.pong(&message);
                if measured {
                    self.publish();
                }
            }
            // An unknown `t` is ignored rather than refused — the same forward-compatibility rule
            // as everywhere.
            _ => {}
        }
    }

    fn take_links(&self, doomed: impl Fn(&Arc<PeerLink>) -> bool) -> Vec<Arc<PeerLink>> {
        let mut links = self.links.lock().unwrap();
        let (taken, kept) = links.iter().cloned().partition(doomed);
        *links = kept;
        taken
    }

    fn holder_of(&self, node_id: &str) -> Option<Arc<PeerLink>> {
        self.links().into_iter().find(|link| link.node_id == node_id)
    }

    /// Drops everything a peer advertised that belongs to some *other* link's authenticated node,
    /// or to the machine this hub is running on. A `herd` message is the peer's own words about
    /// itself and nothing verifies them, so it may name any node it likes and only its own id is
    /// evidence.
    fn keep_own(&self, link: &Arc<PeerLink>, nodes: &mut Vec<NodeEntry>, panes: &mut Vec<PaneEntry>) {
        let claimed = |id: &str| {
            self.config.own_node_id.as_deref() == Some(id)
                || self
                    .links()
                    .iter()
                    .any(|other| !Arc::ptr_eq(other, link) && other.node_id == id)
                || self.owner_of(id).is_some_and(|key| key != link.pubkey)
        };
        nodes.retain(|node| {
            let mine = !claimed(&node.id);
            if !mine {
                warn!(
                    node = %link.node_id, name = %link.name, claimed = %node.id,
                    "a peer advertised a node it does not answer for; dropping it",
                );
            }
            mine
        });
        panes.retain(|pane| !claimed(&pane.node_id) && !claimed(Self::node_of(&pane.id)));
    }

    /// A link that authenticates as a node id takes it back from anything that had merely claimed
    /// it, so the order two peers connected in cannot decide which one a client reaches.
    fn evict_claims(&self, link: &Arc<PeerLink>) {
        for other in self.links() {
            if Arc::ptr_eq(&other, link) {
                continue;
            }
            let mut state = other.state.lock().unwrap();
            let before = state.nodes.len() + state.panes.len();
            state.nodes.retain(|node| node.id != link.node_id);
            state
                .panes
                .retain(|pane| pane.node_id != link.node_id && Self::node_of(&pane.id) != link.node_id);
            let dropped = before - (state.nodes.len() + state.panes.len());
            drop(state);
            if dropped > 0 {
                warn!(
                    node = %other.node_id, name = %other.name, claimed = %link.node_id,
                    dropped, "a peer had advertised a node that has now authenticated elsewhere",
                );
            }
        }
    }

    /// The merged view: every live link's nodes marked `peer` and stamped with the link's own
    /// round trip, plus the nodes of every link that dropped, marked offline with a reason.
    ///
    /// A dropped peer's panes stay listed on purpose. Dropping them empties a node out of the UI
    /// at the moment the user most needs to see that it exists and is unreachable.
    fn publish(&self) {
        let mut herd = PeerHerd::default();
        for link in self.links() {
            let state = link.state.lock().unwrap();
            for node in &state.nodes {
                herd.nodes.push(NodeEntry {
                    kind: "peer".into(),
                    // The link is up, so the peer's node process is answering — whatever its own
                    // herdr is doing. A peer that reports its own `reachable: false` is believed.
                    reachable: Some(node.is_reachable()),
                    rtt_ms: state.rtt_ms.map(|link_rtt| link_rtt + node.rtt_ms.unwrap_or(0.0)),
                    build: node.build.clone().or_else(|| Some(link.build.clone())),
                    parent: link.hosted_as(node).parent,
                    via: link.hosted_as(node).via,
                    order: None,
                    tags: Vec::new(),
                    ..node.clone()
                });
            }
            herd.panes.extend(state.panes.iter().cloned());
        }
        let remembered = self.remembered.lock().unwrap();
        let mut away: Vec<_> = remembered.iter().collect();
        away.sort_by_key(|(key, _)| *key);
        for (_, remembered) in away {
            for node in &remembered.nodes {
                herd.nodes.push(NodeEntry {
                    kind: "peer".into(),
                    online: false,
                    // Served from memory with the link down: nothing can be asked of it at all.
                    reachable: Some(false),
                    rtt_ms: None,
                    detail: Some(remembered.detail.clone()),
                    order: None,
                    tags: Vec::new(),
                    ..node.clone()
                });
            }
            herd.panes.extend(remembered.panes.iter().cloned());
        }
        self.herd.send_replace(Arc::new(herd));
    }
}

fn from_value<T: serde::de::DeserializeOwned + Default>(value: Option<&Value>) -> T {
    value
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn from_one(value: Option<&Value>) -> HerdDelta {
    from_value(value)
}

#[derive(Debug, Default)]
struct LinkState {
    styles: StyleTable,
    nodes: Vec<NodeEntry>,
    panes: Vec<PaneEntry>,
    rtt_ms: Option<f64>,
    /// The round trip the herd was last published with.
    published_rtt: Option<f64>,
    pings: HashMap<u64, Instant>,
    attachments: bool,
    uploads: bool,
    paste_chunk: bool,
    find: bool,
    convo_find: bool,
    grow: bool,
    reflow: bool,
    forward: bool,
    docker_watch: bool,
}

impl LinkState {
    #[must_use]
    fn apply(&mut self, added: HerdDelta, changed: HerdDelta, removed: &[String]) -> bool {
        for node in added.nodes.into_iter().chain(changed.nodes) {
            match self.nodes.iter().position(|n| n.id == node.id) {
                Some(at) => self.nodes[at] = node,
                None if self.nodes.len() < MAX_LINK_NODES => self.nodes.push(node),
                None => return false,
            }
        }
        for pane in added.panes.into_iter().chain(changed.panes) {
            match self.panes.iter().position(|p| p.id == pane.id) {
                Some(at) => self.panes[at] = pane,
                None if self.panes.len() < MAX_LINK_PANES => self.panes.push(pane),
                None => return false,
            }
        }
        // A removal names a pane or a node, and a client drops it from whichever list holds it.
        self.panes.retain(|p| !removed.contains(&p.id));
        self.nodes.retain(|n| !removed.contains(&n.id));
        true
    }
}

#[derive(Debug, Clone, Default)]
struct Hosted {
    parent: Option<String>,
    via: Option<String>,
}

/// One authenticated peer, and the panes the hub is currently relaying from it.
pub struct PeerLink {
    pub node_id: String,
    pub name: String,
    pub pubkey: String,
    pub build: String,
    hosted: Hosted,
    requests: mpsc::Sender<String>,
    /// Sent only when nothing on `requests` is waiting.
    bulk: mpsc::Sender<String>,
    state: Mutex<LinkState>,
    panes: Mutex<HashMap<String, Weak<RemotePane>>>,
    manages: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    transfers: Mutex<HashMap<u64, mpsc::Sender<AttEvent>>>,
    uploads: Mutex<HashMap<u64, mpsc::Sender<upload::UpEvent>>>,
    forwards: Mutex<HashMap<u64, mpsc::Sender<forward::FwdEvent>>>,
    forward_slots: Arc<tokio::sync::Semaphore>,
    docker_watches: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    pastes: Mutex<HashMap<u64, mpsc::Sender<PasteEvent>>>,
    transfer_slots: Arc<tokio::sync::Semaphore>,
    next_request: AtomicU64,
    closed: Arc<tokio::sync::Notify>,
    closed_reason: Mutex<Option<String>>,
    /// Set when the link has been taken out of service, so a request that was in flight reports
    /// *why* it will not be answered. `closed_reason` cannot: it is set by [`Self::close`] alone,
    /// and a peer that simply stops talking never goes through it.
    gone: AtomicBool,
    superseded: AtomicBool,
    /// Its row was deleted, so nothing of it is kept in the herd once the link ends.
    forgotten: AtomicBool,
}

impl PeerLink {
    pub fn nodes(&self) -> Vec<NodeEntry> {
        self.state.lock().unwrap().nodes.clone()
    }

    pub fn rtt_ms(&self) -> Option<f64> {
        self.state.lock().unwrap().rtt_ms
    }

    /// A node's own word on its parent is never taken for itself, only for the nodes it relays
    /// from further down, which is how a chain of hosts reaches the top with each one's parent.
    fn hosted_as(&self, node: &NodeEntry) -> Hosted {
        let own = node.id == self.node_id
            || node
                .id
                .strip_prefix(self.node_id.as_str())
                .is_some_and(|rest| rest.starts_with('.'));
        match own {
            true => self.hosted.clone(),
            false => Hosted {
                parent: node.parent.clone(),
                via: node.via.clone(),
            },
        }
    }

    /// What the peer says it holds, which is evidence about nothing until it has been checked
    /// against what the links around it authenticated as. Its own [`Self::node_id`] is the part
    /// the handshake proved, and a client may address that before the first `herd` message.
    fn advertises(&self, node_id: &str) -> bool {
        self.state.lock().unwrap().nodes.iter().any(|n| n.id == node_id)
    }

    /// The reason reaches a client: it is what the herd shows beside a node that has gone, and
    /// "revoked" or "it stopped answering keepalives" is the whole of what an operator can act on.
    pub fn close(&self, reason: &str) {
        debug!(node = %self.node_id, %reason, "closing a mesh link");
        self.closed_reason
            .lock()
            .unwrap()
            .get_or_insert_with(|| reason.to_string());
        // `notify_one` leaves a permit behind, and that is the whole point: the serving loop only
        // waits on this between messages, so a `notify_waiters` fired while it was busy would be
        // dropped on the floor — and a revocation that is dropped on the floor is a peer that
        // keeps typing into terminals it has been cut off from.
        self.closed.notify_one();
    }

    fn request(&self, message: Value) -> Result<(), RelayError> {
        self.requests
            .try_send(message.to_string())
            .map_err(|_| RelayError::Wedged)
    }

    fn ended(&self) -> RelayError {
        RelayError::Offline(format!("{} is not connected", self.name))
    }

    async fn manage(&self, mut message: Value) -> Result<Value, RelayError> {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        message["rid"] = json!(id);
        let patience = deadline::of(message["op"].as_str().unwrap_or_default()).unwrap_or(MANAGE_TIMEOUT);
        let (tx, rx) = oneshot::channel();
        self.manages.lock().unwrap().insert(id, tx);
        if let Err(e) = self.request(message) {
            self.manages.lock().unwrap().remove(&id);
            return Err(e);
        }
        match tokio::time::timeout(patience, rx).await {
            Ok(Ok(reply)) => Ok(reply),
            _ => {
                self.manages.lock().unwrap().remove(&id);
                match self.gone.load(Ordering::Relaxed) {
                    true => Err(self.ended()),
                    false => Err(RelayError::NoAnswer),
                }
            }
        }
    }

    fn managed(&self, message: Value) {
        let Some(id) = message["rid"].as_u64() else {
            debug!(node = %self.node_id, "a peer answered a manage op without echoing its rid");
            return;
        };
        if let Some(waiter) = self.manages.lock().unwrap().remove(&id) {
            let _ = waiter.send(message);
        }
    }

    fn serves_attachments(&self) -> bool {
        self.state.lock().unwrap().attachments
    }

    /// The one thing in a peer's `hello` the handshake did not already establish: which of the
    /// verbs that owe an answer this peer's build has. A hub that guessed would relay one into
    /// silence and leave the client waiting for a frame nobody is going to send — and a herd
    /// routinely runs mixed builds, which is the whole reason these fields exist.
    ///
    /// Read one by one rather than as a set, because they arrived one at a time: a peer can be new
    /// enough to answer `find` and predate `convo.find` entirely.
    fn absorb_hello(&self, message: &Value) {
        let mut state = self.state.lock().unwrap();
        state.attachments = message["caps"]["attachments"].as_bool().unwrap_or(false);
        state.uploads = message["caps"]["upload"].as_bool().unwrap_or(false);
        state.paste_chunk = message["caps"]["paste.chunk"].as_bool().unwrap_or(false);
        state.find = message["caps"]["find"].as_bool().unwrap_or(false);
        state.convo_find = message["caps"]["convo.find"].as_bool().unwrap_or(false);
        state.grow = message["caps"]["pane.grow"].as_bool().unwrap_or(false);
        state.reflow = message["caps"]["reflow"].as_bool().unwrap_or(false);
        state.forward = message["caps"]["forward"].as_bool().unwrap_or(false);
        state.docker_watch = message["caps"]["docker.watch"].as_bool().unwrap_or(false);
    }

    fn serves_find(&self) -> bool {
        self.state.lock().unwrap().find
    }

    fn serves_convo_find(&self) -> bool {
        self.state.lock().unwrap().convo_find
    }

    fn serves_grow(&self) -> bool {
        self.state.lock().unwrap().grow
    }

    fn serves_reflow(&self) -> bool {
        self.state.lock().unwrap().reflow
    }

    async fn fetch_attachment(
        self: &Arc<Self>,
        pane: &str,
        id: &str,
        ceiling: u64,
        span: Option<Span>,
    ) -> Result<Transfer, FetchError> {
        let slot = self
            .transfer_slots
            .clone()
            .acquire_owned()
            .await
            .expect("the transfer slots are never closed");
        let rid = self.next_request.fetch_add(1, Ordering::Relaxed);
        // One slot per chunk the peer is allowed to have in flight, plus the two events that are
        // not chunks. A peer that fills it has sent more than it was granted, which is the one
        // way this queue can grow and the reason the transfer ends rather than buffering.
        let (tx, rx) = mpsc::channel(ATT_WINDOW as usize + 2);
        self.transfers.lock().unwrap().insert(rid, tx);
        let mut ask = json!({
            "t": "att.fetch", "rid": rid, "pane": pane, "id": id, "window": ATT_WINDOW
        });
        if let Some(span) = span {
            ask["start"] = json!(span.start);
            if let Some(end) = span.end {
                ask["end"] = json!(end);
            }
        }
        let asked = self.request(ask);
        if let Err(e) = asked {
            self.transfers.lock().unwrap().remove(&rid);
            return Err(e.into());
        }
        let mut transfer = Transfer {
            link: self.clone(),
            _slot: slot,
            rid,
            header: AttHeader::default(),
            rx,
            remaining: None,
            ceiling,
            received: 0,
            done: false,
        };
        match tokio::time::timeout(MANAGE_TIMEOUT, transfer.rx.recv()).await {
            Ok(Some(AttEvent::Open(header))) => {
                // The ceiling is checked on the peer's claim, before a chunk is asked for, so a
                // record naming a gigabyte costs a comparison here exactly as it does locally.
                if let Some(bytes) = header.bytes.filter(|bytes| *bytes > ceiling) {
                    return Err(FetchError::TooLarge(bytes));
                }
                transfer.remaining = header.bytes;
                transfer.header = header;
                Ok(transfer)
            }
            Ok(Some(AttEvent::Refused(code))) => Err(FetchError::Refused(code)),
            Ok(Some(AttEvent::Said(why))) => Err(FetchError::Said(why)),
            Ok(Some(AttEvent::Unsatisfiable(total))) => Err(FetchError::Unsatisfiable(total)),
            Ok(Some(_)) => Err(FetchError::Refused("out of order".into())),
            Ok(None) => Err(RelayError::Offline("that node left the herd".into()).into()),
            Err(_) => Err(RelayError::NoAnswer.into()),
        }
    }

    fn attachment(&self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            debug!(node = %self.node_id, "a peer sent an attachment frame without an rid");
            return;
        };
        let event = match message["t"].as_str().unwrap_or_default() {
            "att.open" => AttEvent::Open(AttHeader {
                kind: message["kind"].as_str().unwrap_or_default().to_string(),
                mime: message["mime"].as_str().map(str::to_string),
                name: message["name"].as_str().map(str::to_string),
                bytes: message["bytes"].as_u64(),
                total: message["total"].as_u64(),
                cells: cells(&message["cells"]),
            }),
            "att.chunk" => match message["b64"]
                .as_str()
                .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok())
            {
                Some(data) => AttEvent::Chunk(data),
                None => AttEvent::Refused("unreadable chunk".into()),
            },
            "att.end" => AttEvent::End,
            _ if message["code"] == "unsatisfiable" => {
                AttEvent::Unsatisfiable(message["total"].as_u64().unwrap_or_default())
            }
            _ if message["message"].is_string() => {
                AttEvent::Said(message["message"].as_str().unwrap_or_default().to_string())
            }
            _ => AttEvent::Refused(message["code"].as_str().unwrap_or("refused").to_string()),
        };
        let sink = self.transfers.lock().unwrap().get(&rid).cloned();
        // A transfer nobody is waiting for is one the client walked away from, and the `att.stop`
        // that said so is still crossing the link — dropping what is already in flight is what
        // that costs, and it is not an error.
        let Some(sink) = sink else { return };
        if sink.try_send(event).is_err() {
            debug!(node = %self.node_id, rid, "a peer overran its attachment window");
            self.transfers.lock().unwrap().remove(&rid);
        }
    }

    /// Stops caring about a transfer, and tells the peer so unless it has already finished.
    fn end_transfer(&self, rid: u64, tell_the_peer: bool) {
        self.transfers.lock().unwrap().remove(&rid);
        if tell_the_peer {
            let _ = self.request(json!({ "t": "att.stop", "rid": rid }));
        }
    }

    fn watch(
        self: &Arc<Self>,
        pane: &str,
        conversation: bool,
        fanout: usize,
    ) -> Result<RemoteWatcher, RelayError> {
        let mut panes = self.panes.lock().unwrap();
        if let Some(existing) = panes.get(pane).and_then(Weak::upgrade) {
            drop(panes);
            // **Subscribed before the ask**, so a page sent in answer to it cannot arrive before
            // there is a watcher to hand it to.
            let watcher = RemoteWatcher::attach(existing.clone());
            // One `watch` per pane per link is what keeps the WAN hop carrying one copy — but a
            // grid can be replayed from the hub's shadow and a transcript cannot: `convo` is
            // passed straight through to whoever is listening at the time, and the peer sends a
            // page when the pane's pump *opens* a transcript and never again. So every joiner
            // that wants the transcript re-asks, not only the first one to want it, and what
            // comes back is a page the viewers who already had it merge by id. Recorded only once
            // the ask is away, because a request that was never sent has bought this pane
            // nothing.
            if conversation {
                self.request(json!({
                    "t": "watch", "pane": pane, "scrollback": true, "conversation": true
                }))?;
            }
            return Ok(watcher);
        }
        let remote = Arc::new(RemotePane {
            pane: pane.to_string(),
            view: kampr_core::split_view(pane).1.is_some(),
            label: Mutex::new(None),
            shadow: Mutex::new(Shadow::default()),
            history: Mutex::new(History::default()),
            fanout: Fanout::new(fanout),
            requests: self.requests.clone(),
        });
        panes.insert(pane.to_string(), Arc::downgrade(&remote));
        drop(panes);
        let watcher = RemoteWatcher::attach(remote);
        self.request(json!({
            "t": "watch", "pane": pane, "scrollback": true, "conversation": conversation
        }))?;
        Ok(watcher)
    }

    fn hold(&self, pane: &str) -> Option<PeerHold> {
        self.panes
            .lock()
            .unwrap()
            .get(pane)
            .and_then(Weak::upgrade)
            .map(|pane| PeerHold { _pane: pane })
    }

    fn pane(&self, message: &Value) -> Option<Arc<RemotePane>> {
        let id = message["pane"].as_str()?;
        self.panes.lock().unwrap().get(id).and_then(Weak::upgrade)
    }

    fn grid_reset(&self, message: &Value) {
        let Some(pane) = self.pane(message) else { return };
        let cols = message["cols"].as_u64().unwrap_or_default() as u16;
        let rows = message["rows"].as_u64().unwrap_or_default() as u16;
        let rows_data: Vec<RowRuns> = from_value(message.get("rows_data"));
        let links: Vec<String> = from_value(message.get("links"));
        // A label this build has no name for is still a peer saying which grid this is, and every
        // one but `on` is the pane's own.
        let label = message
            .get("reflow")
            .map(|label| serde_json::from_value(label.clone()).unwrap_or(Reflow::Unsupported));
        let styles = self.state.lock().unwrap();
        let mut shadow = pane.shadow.lock().unwrap();
        let update = shadow.reset(cols, rows, &rows_data, cursor(message), links, &styles.styles);
        if pane.view {
            *pane.label.lock().unwrap() = label;
            pane.fanout.label(label);
        }
        // Under the shadow's lock, as a joiner subscribes: a grid that already holds an update
        // is never followed by it, whose links would be appended a second time.
        pane.emit(RemoteEvent::Update(update));
    }

    fn grid_patch(&self, message: &Value) {
        let Some(pane) = self.pane(message) else { return };
        let rows: Vec<RowRuns> = from_value(message.get("rows"));
        let links: Vec<String> = from_value(message.get("links"));
        let styles = self.state.lock().unwrap();
        let mut shadow = pane.shadow.lock().unwrap();
        if let Some(update) = shadow.patch(&rows, cursor(message), links, &styles.styles) {
            pane.emit(RemoteEvent::Update(update));
        }
    }

    fn scrollback(&self, message: &Value) {
        let Some(pane) = self.pane(message) else { return };
        let rows: Vec<RowRuns> = from_value(message.get("rows"));
        let (cols, _) = pane.geometry();
        let styles = self.state.lock().unwrap();
        let doc = ScrollbackDoc {
            from_top: message["from_top"].as_u64().unwrap_or_default() as u32,
            rows: rows
                .iter()
                .map(|row| RowDiff {
                    row: row.row,
                    cells: crate::shadow::decode_row(&row.runs, &styles.styles, cols),
                })
                .collect(),
            total_rows: message["total_rows"].as_u64().unwrap_or_default() as u32,
            complete: message["complete"].as_bool().unwrap_or(true),
            capped: message["capped"].as_bool().unwrap_or(false),
            era: message["era"].as_u64().unwrap_or_default() as u32,
        };
        drop(styles);
        let mut history = pane.history.lock().unwrap();
        let before = history.end();
        // A ring that replaced what the hub held goes on whole. `since` answers with rows past an
        // index, and an era that replaced the rows below it has nothing past that index to say —
        // so relaying the delta would leave every watcher on this hub holding the era before it.
        let delta = match history.absorb(&doc) {
            true => Some(history.doc()),
            false => history.since(before),
        };
        drop(history);
        if let Some(delta) = delta {
            pane.emit(RemoteEvent::Scrollback(delta));
        }
    }

    fn passthrough(&self, message: &Value) {
        if let Some(pane) = self.pane(message) {
            pane.emit(RemoteEvent::Passthrough(message.clone()));
        }
    }

    /// An `input` names the pane and never a view of it, so its answer does too, and whoever sent it
    /// may be watching only a view.
    fn every_view(&self, message: &Value) {
        let Some(id) = message["pane"].as_str() else {
            return;
        };
        let views: Vec<_> = self
            .panes
            .lock()
            .unwrap()
            .iter()
            .filter(|(key, _)| kampr_core::split_view(key).0 == kampr_core::split_view(id).0)
            .filter_map(|(_, pane)| pane.upgrade())
            .collect();
        for view in views {
            view.emit(RemoteEvent::Passthrough(message.clone()));
        }
    }

    fn error(&self, message: &Value) {
        let code = message["code"].as_str().unwrap_or("error").to_string();
        let text = message["message"].as_str().unwrap_or_default().to_string();
        match self.pane(message) {
            Some(pane) => pane.emit(RemoteEvent::Error { code, message: text }),
            None => debug!(node = %self.node_id, %code, %text, "a peer reported an error"),
        }
    }

    fn pong(&self, message: &Value) -> bool {
        let Some(n) = message["n"].as_u64() else {
            return false;
        };
        let mut state = self.state.lock().unwrap();
        match state.pings.remove(&n) {
            Some(sent) => {
                let rtt = sent.elapsed().as_secs_f64() * 1000.0;
                state.rtt_ms = Some(rtt);
                let moved = state
                    .published_rtt
                    .is_none_or(|was| (rtt - was).abs() > RTT_MOVED_MS.max(was * RTT_MOVED_SHARE));
                if moved {
                    state.published_rtt = Some(rtt);
                }
                moved
            }
            None => false,
        }
    }
}

fn cursor(message: &Value) -> Cursor {
    message
        .get("cursor")
        .cloned()
        .and_then(|c| serde_json::from_value(c).ok())
        .unwrap_or_default()
}

/// The link's own round trip, measured over the same socket the frames use, so a client's
/// `rtt_ms` for a peer is the number that actually explains why its pane feels slower — and the
/// tick that notices a peer has stopped answering.
async fn keepalive(link: Arc<PeerLink>, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut n = 0u64;
    let mut wedged = 0u64;
    loop {
        ticker.tick().await;
        n += 1;
        let silent = {
            let mut state = link.state.lock().unwrap();
            // An answer that never came is not a measurement; keeping one past the deadline it is
            // evidence for would only grow the map.
            state.pings.retain(|id, _| n.saturating_sub(*id) <= MISSED_PONGS);
            state.pings.keys().any(|id| n.saturating_sub(*id) >= MISSED_PONGS)
        };
        if silent {
            warn!(node = %link.node_id, name = %link.name, "a peer stopped answering keepalives");
            link.close("it stopped answering keepalives");
            return;
        }
        match link.requests.try_send(json!({ "t": "ping", "n": n }).to_string()) {
            // Only a ping that left the hub is evidence about the peer, so only that one is held
            // against the deadline above.
            Ok(()) => {
                wedged = 0;
                link.state.lock().unwrap().pings.insert(n, Instant::now());
            }
            // A full queue is a moment of congestion on a link that is otherwise alive, and
            // ending the task here froze `rtt_ms` at its last reading for the life of the link —
            // which reads to a client as a node that is nearby and merely slow. A queue that
            // stays full for as long as the pong deadline is the wedged link its bound names.
            Err(mpsc::error::TrySendError::Full(_)) => {
                wedged += 1;
                debug!(node = %link.node_id, wedged, "the outbound queue to a peer is full");
                if wedged >= MISSED_PONGS {
                    warn!(node = %link.node_id, name = %link.name, "a peer's outbound queue never drained");
                    link.close("its outbound queue never drained");
                    return;
                }
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return,
        }
    }
}

/// Ends the link once its key is revoked or forgotten. The operator's `kampr mesh revoke` runs in a
/// different process and only writes SQLite, so the row is re-read whenever the store is written.
async fn stays_enrolled(link: Arc<PeerLink>, store: Store, mut written: PulseRx, backstop: Duration) {
    let mut woken = false;
    loop {
        written.seen();
        let read = tokio::time::Instant::now();
        if let Some(cut_off) = cut_off(&store, &link.pubkey).await {
            link.forgotten
                .store(cut_off == CutOff::Forgotten, Ordering::Relaxed);
            link.close(&cut_off.to_string());
            return;
        }
        let again = written.changed_before(read + backstop).await;
        if again && woken {
            tokio::time::sleep_until(read + ENROLMENT_FLOOR).await;
        }
        woken = again;
    }
}

/// Whether this hub still serves that key.
///
/// A row that is *gone* counts as revoked — `kampr mesh forget` is the same decision spelled
/// differently — but a database that cannot be read counts as nothing, because dropping every
/// mesh link on a transient sqlite error is worse than asking again on the next tick.
async fn cut_off(store: &Store, pubkey: &str) -> Option<CutOff> {
    match store.mesh().node(pubkey).await {
        Ok(Some(node)) => (!node.active()).then_some(CutOff::Revoked),
        Ok(None) => Some(CutOff::Forgotten),
        Err(e) => {
            warn!(error = %e, "could not check whether a peer is still enrolled");
            None
        }
    }
}

/// One attachment being pulled off a peer, a chunk at a time.
///
/// **Nothing here ever holds the whole record.** The hub asks for [`ATT_WINDOW`] chunks, and
/// grants one more for each chunk it has handed downstream — so the memory it spends is the
/// window, whether the attachment is 68 bytes or the 2.22 MB largest measured (#247), and the
/// rate it pulls at is the rate the client is reading at.
///
/// Dropping it is the cancellation: the client that walked away is the last thing keeping this
/// alive, and the peer is told to stop rather than left streaming into a hub that will discard it.
pub struct Transfer {
    link: Arc<PeerLink>,
    _slot: tokio::sync::OwnedSemaphorePermit,
    rid: u64,
    header: AttHeader,
    rx: mpsc::Receiver<AttEvent>,
    remaining: Option<u64>,
    ceiling: u64,
    received: u64,
    done: bool,
}

impl Transfer {
    pub fn header(&self) -> &AttHeader {
        &self.header
    }

    /// The next chunk, `None` at a clean end. A peer that stalls ends the transfer rather than
    /// hanging the request, on the same bound a manage op waits on.
    pub async fn next_chunk(&mut self) -> Option<Result<Vec<u8>, FetchError>> {
        if self.done {
            return None;
        }
        let event = match tokio::time::timeout(MANAGE_TIMEOUT, self.rx.recv()).await {
            Ok(Some(event)) => event,
            Ok(None) => return Some(self.fail(FetchError::Truncated)),
            Err(_) => return Some(self.fail(RelayError::NoAnswer.into())),
        };
        match event {
            AttEvent::Chunk(data) => {
                // The peer's header was a claim and this is the arithmetic. A peer that keeps
                // sending past the size it announced is one this hub stops reading from.
                self.received += data.len() as u64;
                if self.received > self.ceiling {
                    return Some(self.fail(FetchError::TooLarge(self.received)));
                }
                if let Some(remaining) = self.remaining {
                    let Some(left) = remaining.checked_sub(data.len() as u64) else {
                        return Some(self.fail(FetchError::Refused("more bytes than it announced".into())));
                    };
                    self.remaining = Some(left);
                }
                if let Err(e) = self
                    .link
                    .request(json!({ "t": "att.more", "rid": self.rid, "n": 1 }))
                {
                    return Some(self.fail(e.into()));
                }
                Some(Ok(data))
            }
            AttEvent::End => {
                self.done = true;
                self.link.end_transfer(self.rid, false);
                match self.remaining {
                    None | Some(0) => None,
                    Some(_) => Some(Err(FetchError::Truncated)),
                }
            }
            AttEvent::Refused(code) => Some(self.fail(FetchError::Refused(code))),
            AttEvent::Said(why) => Some(self.fail(FetchError::Said(why))),
            AttEvent::Unsatisfiable(_) => Some(self.fail(FetchError::Refused("out of order".into()))),
            AttEvent::Open(_) => Some(self.fail(FetchError::Refused("out of order".into()))),
        }
    }

    fn fail(&mut self, e: FetchError) -> Result<Vec<u8>, FetchError> {
        self.done = true;
        self.link.end_transfer(self.rid, true);
        Err(e)
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if !self.done {
            self.link.end_transfer(self.rid, true);
        }
    }
}

/// A relayed pane kept open while one watcher is handed over to the next. See
/// [`Peers::hold_while`].
#[derive(Debug)]
pub struct PeerHold {
    _pane: Arc<RemotePane>,
}

#[derive(Debug)]
struct RemotePane {
    pane: String,
    /// A reflowed view of a pane rather than the pane, so every `grid.reset` carries a label.
    view: bool,
    /// The label on the grid the shadow holds. Written under the shadow's lock.
    label: Mutex<Option<Reflow>>,
    shadow: Mutex<Shadow>,
    history: Mutex<History>,
    fanout: Fanout,
    requests: mpsc::Sender<String>,
}

impl RemotePane {
    fn emit(&self, event: RemoteEvent) {
        self.fanout.send(event);
    }

    fn fail(&self, code: &str, message: &str) {
        self.emit(RemoteEvent::Error {
            code: code.to_string(),
            message: message.to_string(),
        });
    }

    /// The error, and then the end of the stream — in that order, because a queue drains what it
    /// is owed before it reports the ending. See [`Fanout::end`].
    fn gone(&self, code: &str, message: &str) {
        self.fail(code, message);
        self.fanout.end();
    }

    fn geometry(&self) -> (u16, u16) {
        self.shadow.lock().unwrap().geometry()
    }
}

/// The last watcher going away is what stops the peer streaming this pane. One `watch` per pane
/// per link, however many clients are looking at it — the WAN hop carries one copy.
impl Drop for RemotePane {
    fn drop(&mut self) {
        let _ = self
            .requests
            .try_send(json!({ "t": "unwatch", "pane": self.pane }).to_string());
    }
}

#[derive(Debug)]
pub struct RemoteWatcher {
    pane: Arc<RemotePane>,
    subscriber: Arc<Subscriber>,
    initial: Vec<RemoteEvent>,
    ready: bool,
    sent_history: u32,
    label: Option<Reflow>,
}

impl RemoteWatcher {
    fn attach(pane: Arc<RemotePane>) -> Self {
        // Subscribing under the shadow lock is what stops the grid a joiner is handed and the
        // stream that follows it from interleaving.
        let shadow = pane.shadow.lock().unwrap();
        let subscriber = pane.fanout.subscribe();
        let ready = shadow.is_ready();
        let label = *pane.label.lock().unwrap();
        let mut initial = Vec::new();
        if ready {
            initial.push(RemoteEvent::Update(shadow.full()));
        }
        drop(shadow);
        let history = pane.history.lock().unwrap();
        let sent_history = history.end();
        // **On having been told, not on holding rows** (#537). A harness that takes the alternate
        // screen leaves the peer's ring empty in a *new era*, and a joiner handed nothing at all
        // goes on drawing whatever it already had — the shell session from before the harness,
        // under a live conversation, with the wheel still spending itself on those rows because
        // `historyRows` never reached zero.
        if history.seen() {
            initial.push(RemoteEvent::Scrollback(history.doc()));
        }
        drop(history);
        Self {
            pane,
            subscriber,
            initial,
            ready,
            sent_history,
            label,
        }
    }

    fn labelled(mut self, label: Reflow) -> Self {
        self.label = Some(label);
        self
    }

    /// What to say a `grid.reset` handed out by this watcher is, on a watch that asked for a
    /// reflowed view: `None` for one that did not, and for a peer older than the label.
    pub fn reflow(&self) -> Option<Reflow> {
        self.label
    }

    /// What this pane looked like at the moment of joining. Empty when the hub has not yet been
    /// sent a frame for it, which is the one case a client waits for.
    pub fn initial(&mut self) -> Vec<RemoteEvent> {
        std::mem::take(&mut self.initial)
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn history_sent(&self) -> u32 {
        self.sent_history
    }

    /// Why [`Self::recv`] ended: this hub could not hold what this watcher was not reading, rather
    /// than the pane's node going away. The two are the same silence to a client and mean opposite
    /// things to whoever has to fix it.
    pub fn overrun(&self) -> bool {
        self.subscriber.overrun()
    }

    /// A watcher that falls behind is caught up from the hub's shadow — one full grid, out of
    /// memory, with no round trip to the peer. Only its *grid* frames were spent to get there.
    pub async fn recv(&mut self) -> Option<RemoteEvent> {
        loop {
            match self.subscriber.recv().await {
                Delivery::Event(event) => {
                    self.ready |= matches!(&event, RemoteEvent::Update(u) if u.is_reset());
                    return Some(event);
                }
                Delivery::Label(label) => self.label = label,
                Delivery::Resync(dropped) => {
                    debug!(pane = %self.pane.pane, dropped, "hub fan-out lagged; resetting from the shadow");
                    if let Some(full) = self.resync() {
                        return Some(RemoteEvent::Update(full));
                    }
                }
                Delivery::Ended => return None,
            }
        }
    }

    /// The full grid the hub holds, for a client whose queue had to be purged, in place of the grid
    /// frames still queued here. [`Self::reflow`] is its label from here on.
    pub fn resync(&mut self) -> Option<PaneUpdate> {
        let shadow = self.pane.shadow.lock().unwrap();
        if self.pane.view {
            self.label = *self.pane.label.lock().unwrap();
        }
        if !shadow.is_ready() {
            return None;
        }
        self.subscriber.skip_grid();
        self.ready = true;
        Some(shadow.full())
    }
}

/// A terminal picture's box on `att.open`, `[cols, rows]` (docs/32).
fn cells(value: &Value) -> Option<(u16, u16)> {
    let [cols, rows] = value.as_array()?.as_slice() else {
        return None;
    };
    Some((
        u16::try_from(cols.as_u64()?).ok()?,
        u16::try_from(rows.as_u64()?).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kampr_auth::MeshRole;

    const KEY: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    async fn enrolled() -> Store {
        let store = Store::open_memory().await.expect("a store");
        store
            .mesh()
            .enrol(KEY, "01JA", "laptop", MeshRole::Peer, None, kampr_auth::now())
            .await
            .expect("an enrolment");
        store
    }

    fn link(requests: mpsc::Sender<String>) -> Arc<PeerLink> {
        Arc::new(PeerLink {
            node_id: "01JA".into(),
            name: "laptop".into(),
            pubkey: KEY.into(),
            build: "0.1.0".into(),
            hosted: Hosted::default(),
            requests,
            bulk: mpsc::channel(paste::BULK_QUEUE).0,
            state: Mutex::new(LinkState::default()),
            panes: Mutex::new(HashMap::new()),
            manages: Mutex::new(HashMap::new()),
            transfers: Mutex::new(HashMap::new()),
            uploads: Mutex::new(HashMap::new()),
            forwards: Mutex::new(HashMap::new()),
            forward_slots: Arc::new(tokio::sync::Semaphore::new(crate::forward::FWD_HUB_STREAMS)),
            docker_watches: Mutex::new(HashMap::new()),
            pastes: Mutex::new(HashMap::new()),
            transfer_slots: Arc::new(tokio::sync::Semaphore::new(ATT_TRANSFERS)),
            next_request: AtomicU64::new(1),
            closed: Arc::new(tokio::sync::Notify::new()),
            closed_reason: Mutex::new(None),
            superseded: AtomicBool::new(false),
            forgotten: AtomicBool::new(false),
            gone: AtomicBool::new(false),
        })
    }

    #[tokio::test]
    async fn a_peer_never_says_for_itself_that_it_is_hosted_and_a_live_one_is_not_absent() {
        let node = |id: &str| -> NodeEntry {
            from_one_node(
                json!({ "id": id, "name": id, "kind": "local", "online": false, "parent": "01JB", "via": "ssh" }),
            )
        };
        let peers = Peers::new(PeersConfig::default());
        let link = link(mpsc::channel(1).0);
        let claimed = link.hosted_as(&node("01JA"));
        assert_eq!((claimed.parent, claimed.via), (None, None));
        let relayed = link.hosted_as(&node("01JA-c-ssh-shed"));
        assert_eq!(
            (relayed.parent.as_deref(), relayed.via.as_deref()),
            (Some("01JB"), Some("ssh"))
        );

        peers.absent(KEY, node("01JA"), "refused");
        assert_eq!(peers.herd().nodes[0].detail.as_deref(), Some("refused"));
        assert_eq!(peers.state("01JA"), PeerState::Offline);
        peers.remembered.lock().unwrap().clear();
        peers.links.lock().unwrap().push(link);
        peers.absent(KEY, node("01JA"), "refused");
        assert!(peers.remembered.lock().unwrap().is_empty());
    }

    fn from_one_node(value: Value) -> NodeEntry {
        serde_json::from_value(value).expect("a node")
    }

    /// The waiter is registered before the request is sent, so the send failing has to unregister
    /// it. It used to return through `?`, and every manage op against a congested link left a
    /// sender behind that nothing would ever remove.
    #[tokio::test]
    async fn a_manage_op_that_never_left_the_hub_leaves_no_waiter_behind() {
        let (requests, rx) = mpsc::channel(1);
        drop(rx);
        let link = link(requests);

        let error = link
            .manage(json!({ "t": "manage", "op": "pane.close" }))
            .await
            .expect_err("nothing can be sent on a closed link");
        assert!(matches!(error, RelayError::Wedged), "{error}");
        assert!(
            link.manages.lock().unwrap().is_empty(),
            "a manage op that was never sent is still waiting for an answer",
        );
    }

    #[tokio::test]
    async fn a_paste_chunk_for_a_link_that_has_ended_is_said_to_be_offline() {
        let (requests, _rx) = mpsc::channel(1);
        let mut live = Arc::into_inner(link(requests)).expect("the only one");
        let (bulk, waiting) = mpsc::channel(1);
        live.bulk = bulk;
        let peers = Peers::new(PeersConfig::default());
        peers.links.lock().unwrap().push(Arc::new(live));
        let (mut paste, _events) = peers
            .open_paste("01JA/p", json!({ "size": 12 }))
            .expect("a paste");

        paste.chunk("AAAA").expect("room");
        let full = paste.chunk("AAAA").expect_err("no room");
        assert!(matches!(full, RelayError::Wedged), "{full}");
        drop(waiting);
        let ended = paste.chunk("AAAA").expect_err("nothing reads it");
        assert_eq!(ended.to_string(), "laptop is not connected");
    }

    /// A checkout with a large `target/` takes far longer to delete than any other op takes to answer.
    #[tokio::test(start_paused = true)]
    async fn a_worktree_op_is_waited_on_longer_than_any_other() {
        for (op, waited) in [
            ("pane.close", MANAGE_TIMEOUT),
            ("worktree.list", deadline::SLOW),
            ("worktree.create", deadline::SLOW),
            ("worktree.open", deadline::SLOW),
            ("worktree.remove", deadline::SLOW),
            ("layout.apply", deadline::SLOW),
            ("docker.stop", deadline::SLOW),
            ("docker.restart", deadline::SLOW),
            ("docker.shell", deadline::SLOW),
            ("docker.adopt", deadline::SLOW),
            ("docker.release", deadline::SLOW),
            ("git.stage", deadline::SLOW),
            ("git.push", deadline::GIT),
            ("away.digest", deadline::SLOW),
            ("away.summary", deadline::SLOW),
            ("prs.read", deadline::SLOW),
            ("prs.look", deadline::SLOW),
        ] {
            let (requests, _rx) = mpsc::channel(1);
            let link = link(requests);
            let began = tokio::time::Instant::now();
            let error = link
                .manage(json!({ "t": "manage", "op": op }))
                .await
                .expect_err("nobody answers");
            assert!(matches!(error, RelayError::NoAnswer), "{error}");
            assert_eq!(began.elapsed(), waited, "{op}");
            assert!(link.manages.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn a_watcher_that_joins_while_patches_land_is_given_each_hyperlink_once() {
        let pane = "01JA/w1:p1";
        for _ in 0..20 {
            let (requests, _rx) = mpsc::channel(4096);
            let link = link(requests);
            let _first = link.watch(pane, false, 1 << 14).expect("a watcher");
            link.grid_reset(&json!({ "pane": pane, "cols": 8, "rows": 2 }));
            let patching = {
                let link = link.clone();
                std::thread::spawn(move || {
                    for n in 0..200 {
                        link.grid_patch(&json!({ "pane": pane, "links": [format!("https://{n}")] }));
                    }
                })
            };
            let mut joined = Vec::new();
            while !patching.is_finished() {
                joined.push(link.watch(pane, false, 1 << 14).expect("a watcher"));
            }
            patching.join().expect("the patches");
            let want: Vec<String> = (0..200).map(|n| format!("https://{n}")).collect();
            for mut watcher in joined {
                let mut table = Vec::new();
                let first = watcher.initial();
                let rest =
                    std::iter::from_fn(|| futures_util::FutureExt::now_or_never(watcher.recv()).flatten());
                for event in first.into_iter().chain(rest) {
                    match event {
                        RemoteEvent::Update(PaneUpdate::Reset { links, .. }) => table.clone_from(&links),
                        RemoteEvent::Update(PaneUpdate::Patch { new_links, .. }) => {
                            table.extend(new_links.iter().cloned());
                        }
                        other => panic!("{other:?}"),
                    }
                }
                assert!(table == want, "a joiner holds {table:?}");
            }
        }
    }

    /// Every verb that owes an answer is promised separately, because they arrived separately: the
    /// herd here runs four machines that update when their operator gets round to them, and a hub
    /// that read one promise for the other would relay a `convo.find` into silence.
    #[tokio::test]
    async fn a_peer_promises_each_answering_verb_on_its_own() {
        let (requests, _rx) = mpsc::channel(1);
        let link = link(requests);
        assert!(
            !link.serves_find(),
            "a link says nothing until a hello has been read"
        );
        assert!(!link.serves_convo_find());

        link.absorb_hello(&json!({ "t": "hello", "caps": { "find": true } }));
        assert!(link.serves_find(), "the peer said it answers find");
        assert!(
            !link.serves_convo_find(),
            "a build with `find` and no `convo.find` must not be credited with both",
        );

        link.absorb_hello(&json!({ "t": "hello", "caps": { "find": true, "convo.find": true } }));
        assert!(
            link.serves_convo_find(),
            "the peer said it searches transcripts too"
        );
        assert!(!link.serves_grow(), "nothing said the peer grows a pane");
        link.absorb_hello(&json!({ "t": "hello", "caps": { "pane.grow": true } }));
        assert!(link.serves_grow());
    }

    /// An advertisement the hub took before it knew whose an id was stays in the link's state, and
    /// an id bound since is not routed on it.
    #[tokio::test]
    async fn an_advertisement_routes_no_id_bound_to_another_key() {
        let peers = Peers::new(PeersConfig::default());
        let link = link(mpsc::channel(1).0);
        link.state.lock().unwrap().nodes.push(from_one_node(
            json!({ "id": "01JB", "name": "b", "kind": "local", "online": true }),
        ));
        peers.links.lock().unwrap().push(link);
        assert!(peers.link_for("01JB/w1:p1").is_some(), "nothing is bound yet");
        peers.bind([("01JB".to_string(), "2".repeat(64))]);
        assert!(peers.link_for("01JB/w1:p1").is_none());
        peers.bind([("01JB".to_string(), KEY.to_string())]);
        assert!(
            peers.link_for("01JB/w1:p1").is_some(),
            "its own key may advertise it"
        );
    }

    /// A `herd.patch` adds what it names and nothing removes it but the peer, so a peer that kept
    /// adding made the hub hold, and search linearly, every entry it ever invented.
    #[tokio::test]
    async fn a_peer_advertising_past_the_cap_loses_its_link() {
        let pane = |n: usize| json!({ "id": format!("01JA/w1:p{n}"), "node_id": "01JA", "rows": 24 });
        let node =
            |n: usize| json!({ "id": format!("01JA.c{n}"), "name": "n", "kind": "local", "online": true });
        let flood = |t: &str, nodes: usize, panes: usize| {
            let (nodes, panes): (Vec<_>, Vec<_>) =
                ((0..nodes).map(node).collect(), (0..panes).map(pane).collect());
            match t {
                "herd" => json!({ "t": "herd", "nodes": nodes, "panes": panes }),
                _ => json!({ "t": "herd.patch", "added": { "nodes": nodes, "panes": panes } }),
            }
        };
        for t in ["herd", "herd.patch"] {
            for (nodes, panes, refused) in [
                (MAX_LINK_NODES, MAX_LINK_PANES, false),
                (MAX_LINK_NODES + 1, 0, true),
                (0, MAX_LINK_PANES + 1, true),
            ] {
                let peers = Peers::new(PeersConfig::default());
                let link = link(mpsc::channel(1).0);
                peers.links.lock().unwrap().push(link.clone());
                peers.receive(&link, &flood(t, nodes, panes).to_string());
                assert_eq!(
                    link.closed_reason.lock().unwrap().is_some(),
                    refused,
                    "{t} with {nodes} nodes and {panes} panes",
                );
                let state = link.state.lock().unwrap();
                assert!(state.nodes.len() <= MAX_LINK_NODES && state.panes.len() <= MAX_LINK_PANES);
            }
        }
    }

    /// Every peer answers a ping every five seconds, and each publish rebuilt the hub's whole herd
    /// for a round trip that clients are only told of in a greeting.
    #[tokio::test]
    async fn a_round_trip_that_barely_moved_is_not_published() {
        let peers = Peers::new(PeersConfig::default());
        let link = link(mpsc::channel(8).0);
        peers.links.lock().unwrap().push(link.clone());
        let mut herd = peers.subscribe();
        herd.borrow_and_update();
        let mut published = Vec::new();
        for (n, ms) in [(1, 10), (2, 11), (3, 9), (4, 13), (5, 60)] {
            let sent = Instant::now() - Duration::from_millis(ms);
            link.state.lock().unwrap().pings.insert(n, sent);
            peers.receive(&link, &json!({ "t": "pong", "n": n }).to_string());
            if herd.has_changed().expect("the herd") {
                herd.borrow_and_update();
                published.push(ms);
            }
        }
        assert_eq!(published, [10, 60]);
    }

    /// Every link re-read its row from SQLite on every keepalive, so an idle hub queried the store
    /// every five seconds per peer for a revocation that is a rare, written, announced event.
    #[tokio::test]
    async fn a_revocation_is_read_when_the_store_is_written_and_not_on_every_tick() {
        for (backstop, bump, cut_off) in [
            (Duration::from_secs(60), false, false),
            (Duration::from_secs(60), true, true),
            (Duration::from_millis(100), false, true),
        ] {
            let store = enrolled().await;
            let link = link(mpsc::channel(8).0);
            let written = Pulse::new();
            let task = tokio::spawn(stays_enrolled(
                link.clone(),
                store.clone(),
                written.subscribe(),
                backstop,
            ));
            tokio::time::sleep(Duration::from_millis(100)).await;
            store
                .mesh()
                .revoke(KEY, kampr_auth::now())
                .await
                .expect("the store")
                .expect("the row");
            if bump {
                written.bump();
            }
            let ended = tokio::time::timeout(Duration::from_millis(700), task)
                .await
                .is_ok();
            assert_eq!(ended, cut_off, "backstop {backstop:?}, written {bump}");
            if cut_off {
                let reason = link.closed_reason.lock().unwrap().clone().unwrap_or_default();
                assert!(reason.contains("revoked"), "{reason}");
            }
        }
    }

    #[tokio::test]
    async fn one_full_outbound_queue_does_not_end_the_keepalives() {
        let (requests, mut rx) = mpsc::channel(2);
        requests.try_send("a queued watch".into()).expect("room");
        requests.try_send("a queued input".into()).expect("room");
        let link = link(requests);

        // The first tick is due immediately and finds nowhere to put its ping.
        let task = tokio::spawn(keepalive(link.clone(), Duration::from_millis(500)));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(rx.recv().await.expect("the queue"), "a queued watch");
        assert_eq!(rx.recv().await.expect("the queue"), "a queued input");

        let text = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("the keepalives ended at the first full queue")
            .expect("a ping");
        assert_eq!(serde_json::from_str::<Value>(&text).expect("json")["t"], "ping",);
        task.abort();
    }
}
