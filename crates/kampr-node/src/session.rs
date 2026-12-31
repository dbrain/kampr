pub(crate) mod agents;
mod chunked_paste;
mod lanes;
pub(crate) mod managing;
mod notices;
mod parked;
mod pulls;

use crate::convo::{self, ConvoCtx};
use crate::herd::Reach;
use crate::lost::Lost;
use crate::manage::ManageOp;
use crate::outbox::{Frame, Outbox};
use crate::pending;
use crate::state::{BUILD, Node};
use crate::submit::Submit;
use crate::wire::Wire;
use base64::Engine;
use kampr_auth::{Device, Entry, Role};
use kampr_core::PaneRegistry;
use kampr_core::conversation::{InputState, Reply, Steer, SuggestKind};
use kampr_core::provider::Input;
use kampr_core::registry::{PaneHold, Source, Written};
use kampr_core::wire::{ClientMsg, ErrorCode, PROTOCOL, PendingSource, ServerMsg};
use kampr_journal::ListeningReader;
use kampr_mesh::peers::PeerHold;
use kampr_mesh::{Incoming, Outgoing, Peers};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use managing::Ran;

/// The least time between two `scrollback` frames on one socket.
///
/// Not a poll — the ring says when it has moved ([`kampr_core::PaneRegistry::scrollback_changes`])
/// and this socket is woken then. What it is, is a **floor** on how often a busy pane's ring is
/// laid out and sent to one socket.
///
/// It was three seconds, and three seconds was the whole cost of laying twenty thousand rows out
/// per socket per move — a tokio worker with no `.await` in it. That is no longer what a send
/// costs: the lay-out is incremental and a socket is handed only the rows it has not had
/// ([`kampr_core::PaneRegistry::scrollback_since`]), so the work scales with what the pane just
/// produced rather than with everything it has ever produced.
///
/// What the floor was buying instead was a reader whose history ran seconds behind the grid drawn
/// directly beneath it — 158 rows of output in neither half of the surface at forty rows a second
/// (probe #529). At the ring's own fastest cadence there is nothing to coalesce, so the floor is
/// now that cadence and no slower.
const SCROLLBACK_FLOOR: Duration = Duration::from_millis(100);

/// How soon a reflowed watch notices that a harness started or a full-screen program took the
/// screen when the pane said nothing else; output and a native pane's `screen` pulse re-check at
/// once.
const REFLOW_RECHECK: Duration = Duration::from_secs(1);
/// A native pane's `screen` pulse moves on every job change, so its re-check is only a backstop:
/// for a harness its wrapper starts after becoming the job, which no job change announces.
const REFLOW_BACKSTOP: Duration = Duration::from_secs(30);
/// How often, and how many times, a blocked pane is re-read for a question its screen had not
/// finished painting. Bounded so a harness whose dialog Kampr cannot parse costs a handful of
/// reads rather than one every half second for as long as it sits there. A frame whose grid shows
/// a new dialog is read at once; this is for the dialog the stream's grid cannot be parsed for,
/// a reflowed view's re-wrapped one.
const PENDING_RETRY: Duration = Duration::from_millis(500);
const PENDING_ATTEMPTS: u32 = 12;

// A hook reaches the node 150-275 ms after Claude spawns it on a 2016 Intel Mac and 4 ms on Linux
// (#643): five times the Mac's worst, for a loaded machine.
const HOOK_GRACE: Duration = Duration::from_millis(1500);

/// How long input waits for a harness to start reading its keys.
///
/// Claude 2.1.268 drew its composer 0.8-4.5 s after it was started, and a reply sent the frame
/// after the box appeared submitted every time (#535). The ceiling bounds what a harness that never
/// starts reading costs: a layout nobody measured, or a screen this build parses as neither a
/// composer nor a question. It bounds the wait and not the socket — inputs are parked off the
/// session loop — but a keystroke held for the whole of it reads as a keyboard that died (#549),
/// so the readings that end it early are the load-bearing half of this, not the number. Input a
/// client marks `typed` — keys pressed at the grid, where the operator can see what they land on —
/// never starts one.
const BOOT_HOLD: Duration = Duration::from_secs(8);
/// A pane nobody streams has no grid and so no frames to wake on: its screen is asked for.
const BOOT_LOOK: Duration = Duration::from_millis(50);
/// A streamed pane is re-read on its frames; this is for a stream that ends mid-hold.
const BOOT_BACKSTOP: Duration = Duration::from_millis(500);

/// How often a live session re-reads its own device row when the store cannot be watched. The
/// broadcast covers a revocation made in this process, the store's watch one made by `kampr setup`
/// in another, and a deadline at the device's expiry a Tier 0 token that nothing announces.
const DEVICE_RECHECK: Duration = Duration::from_secs(2);
/// The re-read a watched store still gets, for a write the watch cannot see: the file replaced
/// under a restore leaves the watch on the inode the pool no longer has.
const DEVICE_BACKSTOP: Duration = Duration::from_secs(30);
/// One commit is several writes to `-wal`; a session re-reads once per commit rather than once
/// per write, which matters because three failed reads in a row close it.
const DEVICE_SETTLE: Duration = Duration::from_millis(20);

/// How many consecutive re-reads of the session's own device row may fail before the socket is
/// closed, once they have gone on for [`DEVICE_READ_SPAN`]: one commit is looked at more than once, so
/// three failures alone are a third of a second.
///
/// A transient database error is not a revocation and one must stay survivable — but nothing here
/// can tell transient from permanent, and *every* condition that keeps the store unreadable (a
/// full disk, a corrupt WAL, the file replaced under a restore, permissions changed) looks the
/// same from this side. Failing open on all of them kept every connected device online for as
/// long as it lasted, revoked ones included, which turns the product's kill switch into a
/// plausible-looking success. A session that has gone this many checks without an answer closes
/// instead, and a client that reconnects is refused at the door for the same reason.
const DEVICE_READ_FAILURES: u32 = 3;
const DEVICE_READ_SPAN: Duration = Duration::from_millis(1500);

/// Keepalives a client may leave unanswered before the node stops serving it.
///
/// Three, the same as the mesh link's, and for the same reason: one missed answer is a scheduling
/// hiccup on a loaded phone, two is a coincidence, three is a peer that is not there. What it
/// bounds is real — an abandoned watcher costs herdr what a live one costs (#284).
const MISSED_PONGS: u32 = 3;

const MAX_PREFS_BYTES: usize = 2048;

/// RFC 3339 with nanoseconds and an offset is 35 bytes; the rest is room for a harness that
/// stamps its finishes some other way.
const MAX_READ_AT_BYTES: usize = 64;

/// The verbs that re-read the device before acting. Every verb [`Session::may_write`] judges is
/// here, which a guard test holds.
const RECHECKED: &[&str] = &[
    "manage",
    "approve",
    "input",
    "input.unqueue",
    "paste",
    "paste.open",
    "answer",
    "answer.submit",
    "convo.steer",
    "convo.say",
    "convo.set",
    "convo.act",
    "convo.suggest",
    "att.fetch",
    "up.open",
    "fwd.open",
];

/// Every `t` [`ClientMsg`] decodes, kept beside it because the enum's own refusal of an unknown
/// variant is indistinguishable from a malformed known one.
/// Turns in a page of a launched conversation. Larger than the pane's own page because a
/// subagent's whole conversation is usually shorter than one exchange of its parent's, and a
/// reader who opened one asked for all of it.
const SUB_PAGE: usize = 200;

/// Matching turns listed by one `convo.find`. The count beside them is every one there is, so this
/// bounds the frame rather than the answer — fifty is a list a reader scrolls, and a hit past it is
/// reached by a narrower query rather than by a longer frame.
const CONVO_MATCHES: usize = 50;

const CLIENT_VERBS: [&str; 26] = [
    "watch",
    "unwatch",
    "answer.submit",
    "input",
    "input.unqueue",
    "paste",
    "paste.open",
    "paste.chunk",
    "paste.stop",
    "answer",
    "convo.load",
    "convo.sub",
    "convo.say",
    "convo.find",
    "convo.steer",
    "convo.set",
    "convo.act",
    "convo.follow",
    "convo.think",
    "convo.whole",
    "convo.suggest",
    "find",
    "done.read",
    "resync",
    "ping",
    "approve",
];

/// `label` is what an agent calls this socket's session (docs/28).
pub async fn run(
    socket: kampr_mesh::ws::ServerSocket,
    node: Arc<Node>,
    device: Device,
    peer: String,
    label: Option<String>,
) {
    let (link, heard) = kampr_mesh::ws::split(socket);
    let (out, incoming) = link.split();
    run_on_watched(
        out,
        incoming,
        node,
        device,
        peer,
        label,
        Caller::Client,
        Some(heard),
    )
    .await;
}

/// One client session, over any framed link.
///
/// Generic over the transport because a **hub is a client of a peer**: it sends `watch` and
/// `input` and receives grids, and it does so over a socket the peer dialled outbound. Serving it
/// with this code rather than a second implementation is what makes the relay free — the
/// read-only refusal, the device re-read before every write, the audit line, the bounded queue and
/// its purge rule all apply at the mesh hop because they are the same code.
///
/// **Only for a transport that cannot be lied to**, which today is an in-process pair in a test.
/// Anything with a socket under it takes [`run_on_watched`] and a `Heard` to record answers in:
/// without one the keepalive arm never runs at all, and a far end that freezes rather than closing
/// is served for ever (#500).
pub async fn run_on<O: Outgoing, I: Incoming>(
    out: O,
    incoming: I,
    node: Arc<Node>,
    device: Device,
    peer: String,
    caller: Caller,
) {
    run_on_watched(out, incoming, node, device, peer, None, caller, None).await;
}

/// [`run_on`], plus the liveness half for a transport that can be lied to.
///
/// **A peer that freezes rather than closing is invisible from every other angle** (#284). Its
/// kernel stays alive and ACKs each of TCP's window probes with a zero window, which resets the
/// probe counter, so the connection never times out and a write never errors; the writer never
/// breaks, `outbox.close()` is never reached, and the node serves its watches for ever — measured
/// still held after twenty-five minutes, costing herdr exactly what a live watcher costs and
/// holding one of the node's socket permits. The application backpressure cannot notice either,
/// because `pump_pane` *purges* a congested pane's frames rather than queueing them, so the
/// bounded queue never reaches the cap that would close it.
///
/// So the node asks. Two questions, because the two states fail differently: a **ping**, for a
/// peer with nothing queued for it, whose socket is idle and will never time out on its own; and a
/// **deadline on the send itself**, for a peer that is being written to, where the write is what
/// hangs and the ticker below is never polled again. `heard` is `None` for a transport that has
/// its own liveness or cannot be lied to.
///
/// The ping is what the tests pin, both cases. The send deadline is not reproduced by any of them
/// — at test volumes `pump_pane`'s purge keeps the socket from filling — and it stands instead on
/// #284's `ss` capture of a real one in that state and on the `select!` below being unable to
/// reach the ticker from inside a pending `send`. It is the only guard covering that state.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_on_watched<O: Outgoing, I: Incoming>(
    mut out: O,
    mut incoming: I,
    node: Arc<Node>,
    device: Device,
    peer: String,
    label: Option<String>,
    caller: Caller,
    heard: Option<Arc<kampr_mesh::Heard>>,
) {
    let _scanned = node.listening.hold();
    let outbox = Arc::new(Outbox::new(node.config.limits.client_queue));
    let wire = Arc::new(Wire::new(outbox.clone()));

    let every = Duration::from_secs(node.config.limits.client_keepalive_secs.max(1));
    let patience = every * MISSED_PONGS;
    let writer = tokio::spawn({
        let outbox = outbox.clone();
        let who = peer.clone();
        async move {
            let mut ticker = tokio::time::interval(every);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;
            let mut unanswered = 0u32;
            loop {
                tokio::select! {
                    frame = outbox.next() => {
                        let Some(frame) = frame else { break };
                        match tokio::time::timeout(patience, out.send(frame.json)).await {
                            Ok(true) => {}
                            Ok(false) => break,
                            Err(_) => {
                                warn!(peer = %who, "a client stopped reading; dropping it");
                                break;
                            }
                        }
                    }
                    _ = ticker.tick(), if heard.is_some() => {
                        if heard.as_ref().is_some_and(|h| h.take()) {
                            unanswered = 0;
                        } else {
                            unanswered += 1;
                            if unanswered >= MISSED_PONGS {
                                warn!(peer = %who, "a client stopped answering keepalives");
                                break;
                            }
                        }
                        match tokio::time::timeout(patience, out.ping()).await {
                            Ok(true) => {}
                            _ => break,
                        }
                    }
                }
            }
            outbox.close();
            out.close().await;
        }
    });
    // The writer owns the sending half of the socket, so it has to die with this session — and a
    // session can be *cancelled* rather than returning, which is what happens when a node stops
    // while a mesh link is up. Without this the socket stays open and the far end never notices.
    let _writer_guard = crate::mesh::AbortOnDrop(writer.abort_handle());

    let mut session = Session {
        node: node.clone(),
        wire: wire.clone(),
        device,
        peer,
        label,
        caller,
        visits: crate::visits::Told::default(),
        panes: HashMap::new(),
        parked: HashMap::new(),
        conversations: crate::conversations::Conversations::default(),
        held: HashMap::new(),
        matched: HashMap::new(),
        taken: HashSet::new(),
        sending: HashMap::new(),
        receiving: HashMap::new(),
        forwarding: HashMap::new(),
        docker_watches: HashMap::new(),
        notices: None,
        pulls: None,
        pastes: chunked_paste::Pastes::default(),
        lanes: lanes::Lanes::default(),
        boot_holds: HashMap::new(),
        looking: HashMap::new(),
        lines: HashMap::new(),
        origin: ulid::Ulid::generate().to_string(),
        unreadable: 0,
        unreadable_since: None,
    };
    // **Subscribed before the herd is read, and the read is the subscription's own.** `greet`
    // awaits a database round trip after it has sent the model, and a rebuild landing in that
    // window used to be seen by neither: the client held V while the feed started at V+1, so the
    // V→V+1 delta was never sent and every later patch diffed against a model the client had
    // never been given. `state.rs` calls out the same trap one file over.
    let mut herd_rx = node.subscribe_herd();
    let greeting = herd_rx.borrow_and_update().clone();
    let mut visits_rx = node.visits.subscribe();
    visits_rx.borrow_and_update();
    session.greet(&greeting).await;
    let herd_task = tokio::spawn(herd_updates(herd_rx, greeting, wire.clone()));
    let _herd_guard = crate::mesh::AbortOnDrop(herd_task.abort_handle());

    // The book is the node's rather than the device's, so a save made on the phone has to reach
    // the desktop looking at the same node right now — not at its next connection.
    let mut book_rx = node.subscribe_book();
    book_rx.borrow_and_update();
    let mut approvals_rx = node.approvals.subscribe();
    approvals_rx.borrow_and_update();

    let mut lost = crate::lost::LostFeed::subscribe(&node);
    let mut copied = crate::clipboard::CopiedFeed::subscribe(&node);
    let mut links = node.subscribe_herd();
    links.borrow_and_update();
    let mut changes = node.auth.device_changes();
    let store = crate::device_watch::store(&crate::config::Config::state_db(&node.state_dir));
    let mut store_rx = store.as_ref().map(|w| w.changes.clone());
    let recheck = match store {
        Some(_) => DEVICE_BACKSTOP,
        None => DEVICE_RECHECK,
    };
    // Now rather than one interval out: a write between the handshake's read of the row and the
    // watch above is news nothing will announce.
    let mut look_at = tokio::time::Instant::now();

    loop {
        let paste_due = session.paste_due();
        tokio::select! {
            () = tokio::time::sleep_until(paste_due.unwrap_or_else(tokio::time::Instant::now)), if paste_due.is_some() => {
                if !session.expire_pastes().await {
                    break;
                }
            }
            text = incoming.recv() => {
                let Some(text) = text else { break };
                if !session.dispatch(&text).await {
                    break;
                }
            }
            changed = changes.recv() => {
                let mine = match changed {
                    Ok(id) => id == session.device.id,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    // Lagged: something changed and we do not know what, so look.
                    Err(_) => true,
                };
                if mine && !session.refresh().await {
                    break;
                }
            }
            written = device_due(&mut store_rx, look_at, &session.device) => {
                if written {
                    tokio::time::sleep(DEVICE_SETTLE).await;
                    if let Some(rx) = &mut store_rx {
                        rx.seen();
                    }
                }
                look_at = tokio::time::Instant::now() + recheck;
                if !session.refresh().await {
                    break;
                }
            }
            changed = book_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                session.publish_book().await;
            }
            changed = approvals_rx.changed(), if session.caller != Caller::Hub => {
                if changed.is_err() {
                    break;
                }
                session.publish_approvals();
            }
            changed = visits_rx.changed(), if session.hears_visits() => {
                if changed.is_err() {
                    break;
                }
                session.publish_visits();
            }
            lost = lost.recv() => session.lost(&lost),
            (pane, clip) = copied.recv() => session.copied(pane, &clip),
            changed = links.changed() => {
                if changed.is_err() {
                    break;
                }
                session.relink().await;
                session.watch_parked().await;
            }
        }
        if outbox.is_closed() {
            break;
        }
    }

    session.audit("session.closed", None, None);
    for handle in session.panes.into_values() {
        handle.stop();
    }
    for link in session.conversations.drain() {
        link.stop();
    }
    herd_task.abort();
    outbox.close();
    let _ = writer.await;
}

/// True on a write to the store, false at the next look or the device's expiry.
async fn device_due(
    store: &mut Option<kampr_core::push::PulseRx>,
    look_at: tokio::time::Instant,
    device: &Device,
) -> bool {
    let until = crate::device_watch::expiry(device).map_or(look_at, |e| e.min(look_at));
    match store {
        Some(rx) => rx.changed_before(until).await,
        None => {
            tokio::time::sleep_until(until).await;
            false
        }
    }
}

struct PaneHandle {
    pane: String,
    outbox: Arc<Outbox>,
    tasks: Vec<JoinHandle<()>>,
    scrollback: bool,
    conversation: bool,
    /// Set only on a local terminal watched for its conversation, which [`Session::relink`] keeps
    /// following.
    linked: Option<Linked>,
    reflow: Option<u16>,
    convo: convo::Open,
    /// What this pane's conversation cost to open, on loan from the node for as long as this
    /// handle holds the pane and handed back when it drops. See [`crate::warm`].
    warm: convo::Warmth,
    warmth: Arc<crate::warm::ConvoWarmth>,
    /// The launched conversation this client has open on the pane, followed while it has it.
    followed: convo::Followed,
    _hold: Option<Hold>,
}

/// The source's own pane a watched terminal's conversation is served from (a muffit TUI's
/// session), or `None` for the one read off the terminal itself.
#[derive(Clone, PartialEq)]
struct Linked(Option<String>);

/// What keeps a pane open across a handover, on whichever side of the mesh streams it. Dropping it
/// is what releases the pane, so it lives in the [`PaneHandle`] that replaced the old one and goes
/// when that handle does — an unwatch, a disconnect, or the next handover, which takes its own
/// hold before this one is stopped.
enum Hold {
    Local { _pane: PaneHold },
    Peer { _pane: PeerHold },
}

/// Where the pane about to be handed over is streamed from, and therefore who can hold it open.
enum Streams<'a> {
    Local(&'a PaneRegistry, &'a str),
    Peer(&'a Peers, &'a str),
}

/// Stops whatever is streaming this pane and hands back what keeps it open until the replacement
/// has attached.
///
/// **A re-watch must not be a re-open.** The old pump owns the watcher for the pane and `stop`
/// aborts it, so if it was the only one the pane goes with it. Locally that is the emulator, the
/// ring and the spawned `observe` behind them, and what the new pump opens is a *fresh* pane whose
/// flush publishes a blank grid at the pane's real geometry over content the client is already
/// looking at (#252). For a peer's pane it is the hub's shadow, the history it has stitched, and
/// one `unwatch` plus one `watch` back across the WAN.
///
/// The two differ in how reliably they bite. Locally the old pump is stopped synchronously, so it
/// fires every time. Over the mesh the pump is a task and `JoinHandle::abort` is not synchronous,
/// so the aborted pump usually still holds the pane when the replacement watches — one relayed
/// pane survives a resync on its own. `resync` spawns a pump per pane, though, and the second
/// spawn displaces the first from the scheduler slot that was polling it first: from two panes
/// upwards every pane of every resync is re-opened.
fn hand_over(
    panes: &mut HashMap<String, PaneHandle>,
    outbox: &Outbox,
    streams: Streams<'_>,
    pane: &str,
) -> Option<Hold> {
    let stop = || {
        if let Some(old) = panes.remove(pane) {
            old.stop();
        }
    };
    let hold = match streams {
        Streams::Local(registry, local) => registry
            .hold_while(local, stop)
            .map(|pane| Hold::Local { _pane: pane }),
        Streams::Peer(peers, global) => peers
            .hold_while(global, stop)
            .map(|pane| Hold::Peer { _pane: pane }),
    };
    // The previous handle stopped this pane in the outbox, and a straggling frame from its pump
    // must not outlive that. Reopening it is the last thing before the new pump exists.
    outbox.resume_pane(pane);
    hold
}

/// How an `input` arrived: `typed` at the grid rather than a reply, and `paste`, one bracketed
/// paste for the pane's node to frame again (docs/04 `input`).
#[derive(Default, Clone, Copy)]
struct Typing {
    typed: bool,
    paste: bool,
}

impl PaneHandle {
    /// Aborting is not enough on its own. `JoinHandle::abort` lands at the task's next await, and
    /// a pump that has already taken an update off its watcher reaches the outbox without one — so
    /// the pane is stopped in the outbox too, which is where a push and a stop are serialised.
    fn stop(&self) {
        for task in &self.tasks {
            task.abort();
        }
        self.outbox.stop_pane(&self.pane);
    }
}

/// Same reason as the writer guard: a session that is cancelled rather than closed must not leave
/// pane pumps running against a socket nobody is reading.
///
/// And the conversation goes back to the node on the way out, so that the next watcher of this
/// pane — this client returning to it, or the same client on the socket it opens after a
/// reconnect — is served off a parse and a fold that already exist (#409). Synchronously, and
/// before this returns, because the re-watch that wants it is the very next thing the session
/// does: `hand_over` drops the handle it is replacing and takes the pane's warmth back one line
/// later.
impl Drop for PaneHandle {
    fn drop(&mut self) {
        self.stop();
        self.warmth.put(&self.pane, self.warm.clone());
    }
}

/// One terminal view's standing claim on a pane's geometry, for as long as that view is open.
///
/// A lease is *scoped*, and that is the whole of "newest holder wins": a viewer displaced by a
/// later one still runs this on the way out and it lands on nothing, so the earlier viewer never
/// takes the later one's hold down with it and never fights back for the pane.
///
/// The peer arm sends the same scoped release down the mesh, because a hub's link to a peer
/// outlives any one phone that was looking through it — without this a client that closed its
/// laptop would leave a pane on another host held at that laptop's size until the link dropped.
enum MatchLease {
    Local {
        node: Arc<Node>,
        /// herdr's own id, which is what [`crate::holds::PaneHolds`] is keyed by.
        local: String,
        token: crate::holds::HoldToken,
    },
    Peer {
        node: Arc<Node>,
        target: String,
        global: String,
        token: u64,
    },
    Native {
        native: Arc<kampr_native::NativeProvider>,
        local: String,
        token: u64,
    },
}

impl MatchLease {
    fn token(&self) -> u64 {
        match self {
            Self::Local { token, .. } | Self::Peer { token, .. } | Self::Native { token, .. } => *token,
        }
    }

    fn ended_by(&self, lost: &Lost) -> bool {
        match (self, lost) {
            (Self::Local { local, token, .. }, Lost::Herdr { local: l, token: t })
            | (Self::Native { local, token, .. }, Lost::Native { local: l, token: t })
            | (
                Self::Peer {
                    global: local, token, ..
                },
                Lost::Peer { global: l, token: t },
            ) => local == l && token == t,
            _ => false,
        }
    }
}

impl Drop for MatchLease {
    fn drop(&mut self) {
        match self {
            Self::Local { node, local, token } => {
                node.holds.let_go(local, *token);
            }
            Self::Native { native, local, token } => {
                let (native, local, token) = (native.clone(), local.clone(), *token);
                tokio::spawn(async move {
                    if let Err(e) = native.let_go(&local, Some(token)).await {
                        warn!(pane = %local, error = %format!("{e:#}"), "letting go of a matched native session");
                    }
                });
            }
            Self::Peer {
                node,
                target,
                global,
                token,
            } => {
                let (node, target, global, token) = (node.clone(), target.clone(), global.clone(), *token);
                // Spawned rather than awaited, because this runs from a `Drop` that is itself
                // often running inside a cancelled task. The runtime outlives the session.
                tokio::spawn(async move {
                    let release = json!({ "t": "manage", "op": "pane.size",
                                          "at": global, "mode": "release", "lease": token });
                    if let Err(e) = node.peers.manage(&target, release).await {
                        warn!(pane = %global, error = %e, "letting go of a matched pane on a peer");
                    }
                });
            }
        }
    }
}

/// Who is on the other end of a session.
///
/// The whole of the difference is `att.*`: a browser has `GET /api/attachment` and must use it,
/// because bytes on the socket that carries frames is the thing that route exists to avoid. A hub
/// has no inbound path to a peer (ADR 0007), so for it the socket is the only way, and the
/// chunking and the bulk lane are what make that safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Client,
    Hub,
}

struct Session {
    node: Arc<Node>,
    wire: Arc<Wire>,
    device: Device,
    peer: String,
    label: Option<String>,
    caller: Caller,
    /// The visits this client has been told of.
    visits: crate::visits::Told,
    panes: HashMap<String, PaneHandle>,
    parked: HashMap<String, parked::Parked>,
    /// The conversations this socket has open, by the pane it watches them under.
    conversations: crate::conversations::Conversations,
    /// What this client is holding from each pane's conversation, kept past the pump that sent it
    /// and past the `unwatch` that stopped the pump. See [`convo::Held`].
    held: HashMap<String, convo::Held>,
    /// The panes this client's terminal views are holding at their own geometry, by global id.
    ///
    /// **This map is the release-on-disconnect.** Dropping a lease lets its hold go, and the map
    /// is dropped on every path out of a session — the ordinary close below, a `break` in the
    /// dispatch loop, the keepalive giving up on a peer that froze rather than closed (#284), and
    /// the whole task being cancelled when the node stops. A closed laptop is a socket that stops
    /// answering, and that is what ends the hold rather than anything the client remembered to
    /// send. See [ADR 0013](../../../docs/adr/0013-a-standing-intent-to-match-the-view.md).
    matched: HashMap<String, MatchLease>,
    /// Panes whose lease somebody else took. The client's release for one is already on its way
    /// and names no lease, which the node reads as the panel's release of whatever hold stands.
    taken: HashSet<String>,
    sending: HashMap<u64, Sending>,
    /// Uploads a hub is pushing into this node, by rid. Dropping one is the cancellation: its task
    /// sees the channel close and removes what it had written.
    receiving: HashMap<u64, mpsc::Sender<crate::upload_peer::Up>>,
    forwarding: HashMap<u64, crate::forward::peer::Forwarding>,
    docker_watches: HashMap<u64, crate::mesh::AbortOnDrop>,
    notices: Option<crate::mesh::AbortOnDrop>,
    pulls: Option<crate::mesh::AbortOnDrop>,
    pastes: chunked_paste::Pastes,
    lanes: lanes::Lanes,
    /// The pane's boot episode, by global id: the inputs it is holding and the task flushing
    /// them. Dropped with the session, which is what aborts the task.
    boot_holds: HashMap<String, BootHoldEntry>,
    /// The panes this socket watches, which is what puts it in line for what they copy.
    looking: HashMap<String, crate::clipboard::Looking>,
    /// What this socket has typed into each conversation pane since its last carriage return.
    lines: HashMap<(String, Option<String>), kampr_core::conversation::composer::Line>,
    /// Names this socket's typing to a peer, when a pane it relays keeps a line per typist.
    origin: String,
    unreadable: u32,
    unreadable_since: Option<Instant>,
}

/// One attachment this node is chunking towards a hub: the credits it is waiting for, and a task
/// that dies with the entry.
struct Sending {
    credit: mpsc::Sender<u32>,
    _task: crate::mesh::AbortOnDrop,
}

/// One boot episode: the inputs parked while a pane's harness draws its composer, and the task
/// that flushes them in order.
///
/// Parked rather than held inline because the hold is the #535 protection and the socket this
/// input came in on must keep being read while it runs. The session loop that used to own the
/// wait went deaf for the whole of it: the hub's keepalives, the close, and the rest of the
/// typing all queued behind it, and the hub answered the silence by dropping the node from the
/// herd. The episode's deadline starts at its first input, so a burst pays one hold, not one per
/// keystroke.
struct BootHold {
    inputs: Mutex<VecDeque<Parked>>,
    notify: Notify,
    listening: ListeningReader,
    /// Which harness this is, because a dialog is read per harness: omp asks with a cursor and
    /// publishes a numbered list of its own that is not a question (#489).
    agent: Option<String>,
    deadline: tokio::time::Instant,
}

struct Parked {
    input: Input,
    submit: Option<Arc<Submit>>,
}

impl Parked {
    async fn send(self, session: &crate::sessions::SessionNode, local: &str, source: Source) -> Written {
        match self.submit {
            Some(submit) => submit.send().await,
            None => session.registry.send(local, self.input, source).await,
        }
    }
}

/// The map entry: the episode and the task that flushes it, which dies with the session.
struct BootHoldEntry {
    hold: Arc<BootHold>,
    _drain: crate::mesh::AbortOnDrop,
}

impl Session {
    /// `hello`, the herd, this device's stored preferences, and the fleet book — the last two
    /// unasked, because there is no other way for a client to learn the zoom it left a pane at or
    /// the commands it is about to offer. A client that has to ask has already painted.
    ///
    /// The book is last because it is the only one of the four that is not about this device: it
    /// is the node's, so that it is the same list on the operator's phone and on their desktop.
    async fn greet(&mut self, herd: &crate::herd::HerdModel) {
        self.wire.send_json(&hello(&self.node, &self.device, self.caller));
        self.wire.send(&herd.message());
        self.wire.send_json(&self.stored_prefs().await);
        self.publish_book().await;
        if self.caller != Caller::Hub {
            self.publish_approvals();
        }
        if self.hears_visits() {
            self.publish_visits();
        }
        self.audit("session.opened", None, None);
    }

    /// What somebody looked at, and when, is for their own devices.
    fn hears_visits(&self) -> bool {
        self.caller == Caller::Client && self.device.role != Role::Agent
    }

    fn publish_visits(&mut self) {
        let frame = self.node.visits.frame(&mut self.visits);
        self.wire.send_json(&frame);
    }

    /// Refused on its ack alone: a client says this on every session it opens, and an `error`
    /// is a strip across it.
    async fn visit(&self, op: &ManageOp, rid: Option<&Value>) {
        let mut ack = json!({ "t": "managed", "op": op.op, "ok": true });
        let at = op.at.as_deref().unwrap_or_default();
        let refused = match (self.device.role.writes() && self.hears_visits(), at.is_empty()) {
            (false, _) => Some((
                ErrorCode::NotWriter,
                "this device's visits are not kept".to_string(),
            )),
            (true, true) => Some((ErrorCode::BadRequest, "herd.visit needs `at`, a pane".to_string())),
            // A session that closed under its reader is left like any other, and has no visit to keep.
            (true, false) if self.node.herd().pane(at).is_none() => None,
            (true, false) => match self.node.visits.record(at, kampr_auth::now()).await {
                Ok(()) => None,
                Err(e) => Some((ErrorCode::BadRequest, e.to_string())),
            },
        };
        if let Some((code, message)) = refused {
            ack["ok"] = json!(false);
            ack["code"] = json!(code);
            ack["message"] = json!(message);
        }
        if let Some(rid) = rid {
            ack["rid"] = rid.clone();
        }
        self.wire.send_json(&ack);
    }

    async fn publish_book(&self) {
        self.wire
            .send_json(&crate::book::frame(self.node.auth.store()).await);
    }

    async fn stored_prefs(&self) -> Value {
        let panes = self
            .node
            .auth
            .store()
            .pane_prefs(&self.device.id)
            .await
            .unwrap_or_else(|_| json!({}));
        json!({ "t": "prefs", "panes": panes })
    }

    fn audit(&self, action: &str, pane: Option<&str>, detail: Option<Value>) {
        let mut entry = Entry::new(action)
            .device(&self.device.id, &self.device.name, self.device.role.as_str())
            .peer(&self.peer);
        if let Some(pane) = pane {
            entry = entry.pane(pane);
        }
        if let Some(detail) = detail {
            entry = entry.detail(detail);
        }
        self.node.auth.audit().record(&entry);
    }

    /// `readonly` receives every server → client message and is refused every write. The refusal
    /// is here rather than at the transport, so a read-only device keeps its stream.
    fn may_write(&self, verb: &str, pane: Option<&str>) -> bool {
        if self.device.role == Role::Agent && pane.is_some_and(|p| self.asks_for_a_secret(p)) {
            self.audit_refused(verb, pane, ErrorCode::NotWriter, json!({ "secret": true }));
            self.wire.error(
                ErrorCode::NotWriter,
                "this pane is asking for a password, which only a person may type (docs/28)",
                pane,
            );
            return false;
        }
        if self.device.role.writes() {
            return true;
        }
        self.audit_refused(verb, pane, ErrorCode::NotWriter, json!({}));
        self.wire
            .error(ErrorCode::NotWriter, "this device is read-only", pane);
        false
    }

    fn asks_for_a_secret(&self, pane: &str) -> bool {
        let herd = self.node.herd();
        let asked = herd.pane(pane).and_then(|p| p.fleet.as_ref()?.question.as_ref());
        asked.is_some_and(|q| q.shape == kampr_core::question::Shape::Secret)
    }

    /// A device that is refused used to leave no trace at all — not what it tried, not on what,
    /// not that it tried again (probe #125). The loop rule lives in [`kampr_auth::Refusals`], so
    /// a client retrying forever costs a line per doubling rather than a line per attempt.
    fn audit_refused(&self, verb: &str, pane: Option<&str>, code: ErrorCode, detail: Value) {
        audit_refused(&self.node, &self.device, &self.peer, verb, pane, code, detail);
    }

    /// Re-reads this session's device. `false` means the socket must close: the row is gone,
    /// revoked, past its expiry — or unreadable for [`DEVICE_READ_FAILURES`] checks running, which
    /// is a store that cannot be asked whether this device is still allowed.
    async fn refresh(&mut self) -> bool {
        let device = match self.node.auth.store().device(&self.device.id).await {
            Ok(device) => {
                self.unreadable = 0;
                self.unreadable_since = None;
                device
            }
            Err(e) => {
                self.unreadable += 1;
                let since = *self.unreadable_since.get_or_insert_with(Instant::now);
                if self.unreadable < DEVICE_READ_FAILURES || since.elapsed() < DEVICE_READ_SPAN {
                    debug!(error = %e, "could not re-read the session device");
                    return true;
                }
                tracing::error!(
                    error = %e,
                    device = %self.device.id,
                    checks = self.unreadable,
                    "the device store cannot say whether this device is still authorised; closing"
                );
                self.audit(
                    "session.unverifiable",
                    None,
                    Some(json!({ "checks": self.unreadable })),
                );
                return false;
            }
        };
        match device.filter(|d| d.active(kampr_auth::now())) {
            Some(device) => {
                if device.role != self.device.role {
                    self.device = device;
                    // Enforcement alone leaves a demoted device holding affordances that no
                    // longer work, and a promoted one waiting for a reconnect it has no reason
                    // to make. `hello` is the first message on a connection, so the change
                    // travels on its own frame.
                    self.wire.send(&ServerMsg::RoleChanged {
                        role: wire_role(self.device.role),
                    });
                    self.audit(
                        "session.role_changed",
                        None,
                        Some(json!({ "role": self.device.role.as_str() })),
                    );
                } else {
                    self.device = device;
                }
                true
            }
            None => {
                self.wire
                    .error(ErrorCode::Revoked, "this device is no longer authorised", None);
                self.audit("session.revoked", None, None);
                false
            }
        }
    }

    /// `false` closes the socket.
    async fn dispatch(&mut self, text: &str) -> bool {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            self.wire.error(ErrorCode::BadRequest, "not JSON", None);
            return true;
        };
        let tag = value["t"].as_str().map(str::to_string);
        // Anything that types into a terminal re-reads the device first. The handshake snapshot
        // is a cache, and a revoked token or a demoted role has to bite between two frames rather
        // than at the next connection.
        // `att.fetch` is here because the file-id form reads any path on this machine, and the
        // whole argument for serving one is that it is equivalent to typing — so it is gated like
        // typing. An operator demoting a hub writes SQLite in another process and tells this
        // session nothing, and a gate that waited for the next recheck is a two-second window on
        // an arbitrary read.
        if tag.as_deref().is_some_and(|t| RECHECKED.contains(&t)) && !self.refresh().await {
            return false;
        }
        // Unknown `t` values are ignored rather than refused — that is how a v1 client survives a
        // later node, and it has to work in this direction too. The tagged enum refuses a variant
        // it does not know, so the vocabulary is checked *before* it, and only a verb this node
        // does know is allowed to fail decoding.
        match tag.as_deref() {
            Some("manage") => self.manage(value).await,
            Some("caps") => self.caps().await,
            Some("prefs") => self.prefs(&value).await,
            // Only a hub asks for these, and a session that is not one has no verb for them —
            // which is the same thing it does with any other `t` it does not know.
            Some("att.fetch" | "att.more" | "att.stop") if self.caller == Caller::Hub => {
                self.attachment(&value);
            }
            Some("up.open" | "up.chunk" | "up.done" | "up.stop") if self.caller == Caller::Hub => {
                self.upload(&value);
            }
            Some(t) if t.starts_with("fwd.") && self.caller == Caller::Hub => self.forward(&value),
            Some("docker.watch") => self.docker_watch(&value),
            Some("notices.watch") if self.device.role != Role::Agent => self.watch_notices().await,
            Some("notices.unwatch") => self.notices = None,
            Some(crate::prs::WATCH) if self.caller == Caller::Client && self.device.role != Role::Agent => {
                self.watch_pulls();
            }
            Some("prs.unwatch") => self.pulls = None,
            Some("docker.unwatch") => {
                if let Some(rid) = value["rid"].as_u64() {
                    self.docker_watches.remove(&rid);
                }
            }
            Some(known) if CLIENT_VERBS.contains(&known) => {
                match serde_json::from_value::<ClientMsg>(value) {
                    Ok(ClientMsg::PasteChunk { rid, b64 }) => return self.paste_chunk(rid, &b64).await,
                    Ok(ClientMsg::PasteStop { rid }) => return self.paste_stopped(rid).await,
                    Ok(msg) => {
                        if let Some(msg) = self.hold_behind_paste(msg).await {
                            self.run_msg(msg).await;
                        }
                    }
                    Err(e) => {
                        self.wire.error(ErrorCode::BadRequest, &e.to_string(), None);
                    }
                }
            }
            Some(unknown) => debug!(t = %unknown, "ignoring a message this node has no verb for"),
            None => {
                self.wire.error(ErrorCode::BadRequest, "message has no `t`", None);
            }
        }
        true
    }

    fn looks(&mut self, msg: &ClientMsg) {
        match msg {
            // An agent has no clipboard, and must not stand between a copy and the person who has one.
            _ if self.device.role == Role::Agent => {}
            ClientMsg::Watch { pane, .. } => {
                let looking = crate::clipboard::Looking::at(&self.node, pane, &self.origin);
                self.looking.insert(pane.clone(), looking);
            }
            ClientMsg::Unwatch { pane } => {
                self.looking.remove(pane);
            }
            ClientMsg::Input { pane, .. }
            | ClientMsg::Paste { pane, .. }
            | ClientMsg::PasteOpen { pane, .. }
            | ClientMsg::Answer { pane, .. }
            | ClientMsg::AnswerSubmit { pane, .. }
            | ClientMsg::ConvoSay { pane, .. }
            | ClientMsg::ConvoAct { pane, .. } => self.node.clipboards.used(pane, &self.origin),
            _ => {}
        }
    }

    fn copied(&self, pane: String, clip: &kampr_core::clipboard::Clip) {
        if self.node.clipboards.takes(&pane, &self.origin) {
            self.wire.send(&ServerMsg::Clipboard {
                pane,
                text: clip.text.clone(),
                bytes: clip.bytes,
            });
        }
    }

    async fn run_msg(&mut self, msg: ClientMsg) {
        if self.device.role == Role::Agent
            && let Some(frame) = self.agent_frame_write(&msg)
            && let Err(refusal) = self.judge_agent(frame.write).await
        {
            self.refused_frame(frame.verb, &frame.pane, refusal);
            return;
        }
        self.looks(&msg);
        match msg {
            ClientMsg::Watch {
                pane,
                scrollback,
                conversation,
                reflow,
            } => {
                self.watch(&pane, scrollback, conversation, reflow.map(|r| r.cols))
                    .await
            }
            ClientMsg::Unwatch { pane } => self.unwatch(&pane),
            ClientMsg::Input {
                pane,
                text,
                b64,
                keys,
                typed,
                paste,
                from,
                id,
                when,
            } => {
                self.input(&pane, text, b64, keys, Typing { typed, paste }, from, id, when)
                    .await;
            }
            ClientMsg::InputUnqueue { pane, id } => self.input_unqueue(&pane, &id),
            ClientMsg::Paste {
                pane,
                b64,
                name,
                typed,
                id,
            } => self.paste(&pane, &b64, name.as_deref(), typed, id).await,
            ClientMsg::PasteOpen {
                rid,
                pane,
                size,
                name,
                typed,
                id,
                from,
            } => {
                let opening = chunked_paste::Opening {
                    pane,
                    size,
                    name,
                    typed,
                    id,
                    from,
                };
                self.open_paste(rid, opening).await;
            }
            ClientMsg::PasteChunk { .. } | ClientMsg::PasteStop { .. } => {
                unreachable!("dispatch answers these, as either may close the socket")
            }
            ClientMsg::Answer {
                pane,
                key,
                id,
                text,
                reply,
            } => {
                self.answer(&pane, &key, id.as_deref(), text.as_deref(), reply.as_ref())
                    .await
            }
            ClientMsg::AnswerSubmit { pane, id } => self.answer_submit(&pane, id.as_deref()).await,
            ClientMsg::ConvoLoad { pane, before } => self.convo_load(&pane, before.as_deref()),
            ClientMsg::Find {
                pane,
                query,
                backward,
                from,
            } => self.find(&pane, &query, backward, from).await,
            ClientMsg::ConvoFind { pane, query } => self.convo_find(&pane, &query),
            ClientMsg::ConvoSub { pane, id, before } => self.convo_sub(&pane, &id, before.as_deref()),
            ClientMsg::ConvoSay { pane, sub, text, id } => self.convo_say(&pane, sub, &text, id),
            ClientMsg::ConvoSteer { pane, steer, text } => self.convo_steer(&pane, steer, text),
            ClientMsg::ConvoSet { pane, control, value } => self.convo_set(&pane, control, value),
            ClientMsg::ConvoAct { pane, action, args } => self.convo_act(&pane, action, args),
            ClientMsg::ConvoFollow { pane, id, from } => self.convo_follow(&pane, &id, from),
            ClientMsg::ConvoThink { pane, sub, id, open } => self.convo_think(&pane, sub, id, open),
            ClientMsg::ConvoWhole { pane, slot } => self.convo_whole(&pane, slot),
            ClientMsg::ConvoSuggest { pane, kind, query } => self.convo_suggest(&pane, kind, &query),
            ClientMsg::DoneRead { pane, at } => self.done_read(&pane, at).await,
            ClientMsg::Resync => self.resync().await,
            ClientMsg::Approve { id, decision } => self.approve(&id, decision).await,
            ClientMsg::Ping { n } => {
                self.wire.send(&ServerMsg::Pong { n });
            }
        }
    }

    async fn watch(&mut self, pane: &str, scrollback: bool, conversation: bool, reflow: Option<u16>) {
        // A hub relays a reflowed view as a pane of its own on the link, so watchers of different
        // widths on it are different streams here too. See [`kampr_mesh::Peers::watch_view`].
        let (target, view) = match self.caller {
            Caller::Hub => kampr_core::split_view(pane),
            _ => (pane, None),
        };
        let reflow = view.or(reflow);
        self.parked.remove(pane);
        let Some((session, local)) = self.node.resolve(target) else {
            self.watch_peer(pane, scrollback, conversation, reflow).await;
            return;
        };
        // An archived session has left the herd and is still watched, from its copy (docs/30).
        let herdrs = match self.node.herd().pane(target) {
            Some(p) => Some(p.provider.is_none() && p.fleet.is_none()),
            None => session
                .archived(&local)
                .then_some(false)
                .or_else(|| crate::search::past::is_past(&local).then_some(false)),
        };
        let Some(herdrs) = herdrs else {
            self.wire
                .error(ErrorCode::UnknownPane, "no such pane", Some(pane));
            self.park(
                pane,
                parked::Parked {
                    scrollback,
                    conversation,
                    reflow,
                },
            );
            return;
        };
        let past = || {
            crate::search::past::is_past(&local).then(|| crate::conversations::ConversationRef {
                source: Arc::new(crate::search::past::PastSource {
                    journals: self.node.journals(),
                }),
                pane: local.clone(),
                terminal: false,
            })
        };
        if let Some(convo) = session.conversation(&local).or_else(past)
            && !convo.terminal
        {
            self.watch_conversation(convo, pane, scrollback, conversation)
                .await;
            return;
        }
        if herdrs && !session.online() {
            self.wire.error(
                ErrorCode::NodeOffline,
                "the herdr serving this pane is not reachable",
                Some(pane),
            );
        }
        // Watching a pane is reading a terminal, and with `scrollback` it is reading its history
        // and with `conversation` its transcript. For a read-only device it is the *only* thing it
        // can do, so it is the only thing there is to record.
        self.audit(
            "watch",
            Some(pane),
            Some(json!({ "scrollback": scrollback, "conversation": conversation, "reflow": reflow })),
        );
        if let Some(old) = self.conversations.take(pane) {
            old.stop();
        }
        let hold = hand_over(
            &mut self.panes,
            self.wire.outbox(),
            Streams::Local(&session.registry, &local),
            pane,
        );
        let tasks = vec![tokio::spawn(pump_pane(PaneStreamCtx {
            registry: session.registry.clone(),
            screen: pending::Screen::of(&session, &local),
            herd: self.node.subscribe_herd(),
            wire: self.wire.clone(),
            global: pane.to_string(),
            local: local.clone(),
            scrollback,
            reflow,
            changes: crate::wake::native_changes(&session, &local),
            hooks: self.node.hooks.clone(),
        }))];
        // Taken from the node rather than made here: on a re-watch this is the transcript already
        // found, already parsed and already folded, and taking it is what makes it this handle's
        // alone until it drops (#409).
        let warm = self.node.convo_warmth.take(pane);
        let convo = warm.lock().unwrap().journal.clone();
        let followed = convo::followed();
        let linked = match conversation {
            true => Some(Linked(
                self.open_terminal_conversation(&session, &local, pane, &warm, &followed)
                    .await,
            )),
            false => None,
        };
        self.panes.insert(
            pane.to_string(),
            PaneHandle {
                pane: pane.to_string(),
                outbox: self.wire.outbox().clone(),
                tasks,
                scrollback,
                conversation,
                linked,
                reflow,
                convo,
                warm,
                warmth: self.node.convo_warmth.clone(),
                followed,
                _hold: hold,
            },
        );
    }

    /// Opens a watched terminal's conversation: the session its muffit TUI holds when it holds one,
    /// else the one read off the terminal. Says which source's pane it opened, for [`Self::relink`].
    async fn open_terminal_conversation(
        &mut self,
        session: &Arc<crate::sessions::SessionNode>,
        local: &str,
        pane: &str,
        warm: &convo::Warmth,
        followed: &convo::Followed,
    ) -> Option<String> {
        if let Some(convo) = session.conversation(local).filter(|convo| convo.terminal) {
            self.conversations.open(&convo, pane, &self.wire).await;
            return Some(convo.pane);
        }
        let for_identity = self.node.journals();
        let for_marker = self.node.journals();
        let identity_session = session.clone();
        let marker_session = session.clone();
        let held = self
            .held
            .entry(pane.to_string())
            .or_insert_with(convo::held)
            .clone();
        let ctx = ConvoCtx {
            state_dir: self.node.state_dir.clone(),
            journals: self.node.journals(),
            panes: session.registry.clone(),
            herd: self.node.subscribe_herd(),
            identity: Box::new(move |local| convo::identity(&for_identity, &identity_session, local)),
            describe: Box::new(move |local| convo::marker_of(&for_marker, &marker_session, local)),
            wire: self.wire.clone(),
            global: pane.to_string(),
            local: local.to_string(),
            warm: warm.clone(),
            held,
            followed: followed.clone(),
            relayed: self.caller == Caller::Hub,
            hooks: self.node.hooks.clone(),
        };
        self.conversations
            .open(
                &crate::conversations::ConversationRef {
                    source: Arc::new(convo::PaneSource::new(ctx)),
                    pane: local.to_string(),
                    terminal: true,
                },
                pane,
                &self.wire,
            )
            .await;
        None
    }

    /// A muffit TUI is usually started in a terminal somebody is already watching, and leaves it
    /// while they still are, so a watched terminal's conversation follows the link as the herd
    /// changes rather than keeping whatever it was at the watch.
    async fn relink(&mut self) {
        let watched: Vec<(String, Linked)> = self
            .panes
            .iter()
            .filter_map(|(pane, handle)| Some((pane.clone(), handle.linked.clone()?)))
            .collect();
        for (pane, linked) in watched {
            let Some((session, local)) = self.node.resolve(&pane) else {
                continue;
            };
            let now = session
                .conversation(&local)
                .filter(|convo| convo.terminal)
                .map(|convo| convo.pane);
            if Linked(now) == linked {
                continue;
            }
            if let Some(old) = self.conversations.take(&pane) {
                old.stop();
            }
            if linked.0.is_some() {
                crate::conversations::withdraw(&self.wire, &pane);
            }
            let Some(handle) = self.panes.get(&pane) else {
                continue;
            };
            let (warm, followed) = (handle.warm.clone(), handle.followed.clone());
            let opened = self
                .open_terminal_conversation(&session, &local, &pane, &warm, &followed)
                .await;
            if let Some(handle) = self.panes.get_mut(&pane) {
                handle.linked = Some(Linked(opened));
            }
        }
    }

    /// A conversation with no terminal beside it: it is followed whether or not the watch asked for
    /// one, because it is all there is.
    async fn watch_conversation(
        &mut self,
        convo: crate::conversations::ConversationRef,
        pane: &str,
        scrollback: bool,
        conversation: bool,
    ) {
        self.audit(
            "watch",
            Some(pane),
            Some(json!({ "scrollback": scrollback, "conversation": conversation, "convo": true })),
        );
        if let Some(old) = self.panes.remove(pane) {
            old.stop();
        }
        if let Some(old) = self.conversations.take(pane) {
            old.stop();
        }
        self.wire.outbox().resume_pane(pane);
        self.conversations.open(&convo, pane, &self.wire).await;
        self.panes.insert(
            pane.to_string(),
            PaneHandle {
                pane: pane.to_string(),
                outbox: self.wire.outbox().clone(),
                tasks: Vec::new(),
                scrollback,
                conversation,
                linked: None,
                reflow: None,
                convo: crate::convo::open(),
                warm: crate::convo::warmth(),
                warmth: self.node.convo_warmth.clone(),
                followed: crate::convo::followed(),
                _hold: None,
            },
        );
    }

    /// The conversation a verb about a pane's conversation goes to, or the refusal every
    /// unwatched pane gets and its words.
    fn convo_command(&self, pane: &str, command: kampr_core::conversation::Command) -> Option<&'static str> {
        let (code, why) = match self.conversations.command(pane, command) {
            Ok(()) => return None,
            Err(crate::conversations::CommandError::Busy) => {
                (ErrorCode::SessionUnavailable, "this conversation is busy")
            }
            Err(crate::conversations::CommandError::Closed) => {
                (ErrorCode::NotFound, "no conversation open for this pane")
            }
        };
        self.wire.error(code, why, Some(pane));
        Some(why)
    }

    /// A paste the composer held is a path in the text: the image becomes a content block, and what
    /// is left is a file the agent reads by its @-ref. The id the client minted is the one an
    /// `input.unqueue` can name.
    fn convo_submit(&self, pane: &str, text: &str, id: Option<String>, when: Option<&str>) {
        use kampr_core::conversation::{Command, FileRef, When};
        let (text, images) = lifted(&self.node.state_dir, text);
        let files = crate::paste::paste_files(&self.node.state_dir, &text);
        let refused = self.convo_command(
            pane,
            Command::Input {
                text,
                msg_id: id.clone().unwrap_or_else(|| ulid::Ulid::generate().to_string()),
                images,
                files: files
                    .into_iter()
                    .map(|path| FileRef { path: path.into() })
                    .collect(),
                when: match when {
                    Some("now") => When::Now,
                    Some("next") => When::Next,
                    _ => When::Idle,
                },
            },
        );
        if let (Some(why), Some(id)) = (refused, id) {
            self.input_stands(pane, &id, InputState::Refused, why);
        }
    }

    fn input_stands(&self, pane: &str, id: &str, state: InputState, why: &str) {
        let frame = crate::conversations::input(pane, id.into(), state, Some(why.into()));
        self.wire.send(&frame);
    }

    fn has_conversation(&self, pane: &str) -> bool {
        self.conversations.has(pane)
    }

    /// A pane on another host. The hub holds one relay per pane however many clients are looking
    /// at it, so this costs the WAN hop nothing beyond the first watcher.
    async fn watch_peer(&mut self, pane: &str, scrollback: bool, conversation: bool, reflow: Option<u16>) {
        if self.node.peers.state(pane) == kampr_mesh::PeerState::Unknown {
            self.wire.error(
                ErrorCode::UnknownPane,
                "no node in this herd serves that pane",
                Some(pane),
            );
            self.park(
                pane,
                parked::Parked {
                    scrollback,
                    conversation,
                    reflow,
                },
            );
            return;
        }
        self.audit(
            "watch",
            Some(pane),
            Some(json!({
                "scrollback": scrollback, "conversation": conversation, "reflow": reflow, "peer": true
            })),
        );
        let upstream = self.upstream(pane).0;
        let hold = hand_over(
            &mut self.panes,
            self.wire.outbox(),
            Streams::Peer(&self.node.peers, &self.node.peers.relayed_as(upstream, reflow)),
            pane,
        );
        let tasks = vec![tokio::spawn(crate::relay::pump_peer_pane(
            crate::relay::PeerPaneCtx {
                peers: self.node.peers.clone(),
                wire: self.wire.clone(),
                global: pane.to_string(),
                upstream: upstream.to_string(),
                conversation,
                reflow,
                clipboards: self.node.clipboards.clone(),
                session: self.origin.clone(),
            },
        ))];
        self.panes.insert(
            pane.to_string(),
            PaneHandle {
                pane: pane.to_string(),
                outbox: self.wire.outbox().clone(),
                tasks,
                scrollback,
                conversation,
                linked: None,
                reflow,
                convo: convo::open(),
                // A pane on another host is followed by the node that owns it — this side only
                // relays, so there is nothing here to poll and nothing to keep warm.
                warm: convo::warmth(),
                warmth: self.node.convo_warmth.clone(),
                followed: convo::followed(),
                _hold: hold,
            },
        );
    }

    /// What a verb about this client's watch of a peer's pane names on the link: the view it is
    /// relayed as, when it asked for one.
    fn relayed_as(&self, pane: &str) -> String {
        let (upstream, view) = self.upstream(pane);
        let reflow = self.panes.get(pane).and_then(|h| h.reflow).or(view);
        self.node.peers.relayed_as(upstream, reflow)
    }

    /// A hub names a reflowed view as `<pane>~<cols>`, and a node relaying it on to the pane's own
    /// node asks for the view of the pane, not a view of the view.
    fn upstream<'a>(&self, pane: &'a str) -> (&'a str, Option<u16>) {
        match self.caller {
            Caller::Hub => kampr_core::split_view(pane),
            _ => (pane, None),
        }
    }

    /// Anything addressed at a pane this process does not serve goes to the node that does,
    /// exactly as the client sent it. The peer's own session decides whether it is allowed and
    /// answers on its own error channel, so a relayed refusal reads like a local one.
    fn relay_to_peer(&self, pane: &str, message: Value) {
        if let Err(e) = self.node.peers.relay(pane, message) {
            self.wire.error(e.code(), &e.to_string(), Some(pane));
        }
    }

    /// Pages backwards through a transcript the pump already has open. A pane that is not watched
    /// with `conversation` has nothing to page, which is `not_found` rather than `unsupported` —
    /// the node implements the op.
    /// A page of a conversation this pane's agent launched.
    ///
    /// **Containment is proved against the pane's own transcript, not against the handle.** The
    /// id arrives from the network, so the only thing that makes it safe is that the file it
    /// resolves to has to sit under the session tree of the transcript *this node* derived for
    /// this pane — which the request had no say in. Everything else is the ordinary refusal.
    fn convo_sub(&self, pane: &str, id: &str, before: Option<&str>) {
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.sub", "pane": via, "id": id, "before": before }),
            );
            return;
        }
        if self.has_conversation(pane) {
            let id = id.to_string();
            let before = before.map(str::to_string);
            self.convo_command(pane, kampr_core::conversation::Command::Sub { id, before });
            return;
        }
        // The same gate `convo_load` takes, because this is the same `Arc` and here it is the
        // *containment root*: a sub id is a network-supplied path fragment, and what makes serving
        // one safe is that it resolves under the session tree of the transcript this node derived
        // for this pane. A warm parse nobody has checked yet is the previous session's transcript,
        // so proving containment against it proves the wrong thing in both directions — a sub of
        // the session the pane has left resolves and is served, and a sub of the one it is on now
        // fails as "no such conversation" on a card the reader can see. See
        // [`convo::Warm::confirmed`].
        let Some(transcript) = self
            .panes
            .get(pane)
            .filter(|handle| handle.warm.lock().unwrap().confirmed)
            .and_then(|handle| {
                let guard = handle.convo.lock().unwrap();
                guard.as_ref().map(|open| open.path().to_path_buf())
            })
        else {
            self.wire
                .error(ErrorCode::NotFound, "this pane has no conversation", Some(pane));
            return;
        };
        match self
            .node
            .journals()
            .open_sub(id, &transcript)
            .map(|opened| crate::pasted::Shown::over(opened, &self.node.state_dir))
        {
            Ok(mut journal) => {
                if journal.poll().is_err() {
                    self.wire
                        .error(ErrorCode::NotFound, "that conversation is unreadable", Some(pane));
                    return;
                }
                let page = journal.page_before(before, SUB_PAGE);
                if !self.wire.send(&ServerMsg::convo_sub(pane, id, page)) {
                    return;
                }
                // Kept, so the pump follows it while the reader has it open. One at a time: asking
                // for another replaces this, which is what closing one and opening the next does.
                if let Some(handle) = self.panes.get(pane) {
                    *handle.followed.lock().unwrap() = Some((id.to_string(), journal));
                }
            }
            Err(e) => {
                debug!(pane = %pane, error = %e, "refusing a launched conversation");
                self.wire
                    .error(ErrorCode::NotFound, "no such conversation", Some(pane));
            }
        }
    }

    /// Search the pane's whole scrollback, on the machine that owns it.
    ///
    /// Relayed rather than answered when the pane is a peer's, for the same reason `convo.load` is:
    /// the history lives where the pane does, and a hub holds no ring of its own to search.
    async fn find(&self, pane: &str, query: &str, backward: bool, from: Option<u32>) {
        let Some((session, local)) = self.node.resolve(pane) else {
            // Relayed only to a peer that says it can answer. Every other verb this hub forwards is
            // fire-and-forget, so an older peer ignoring one costs nothing; an ignored `find` is a
            // search that never comes back, with nothing on the client to say why.
            if !self.node.peers.can_find(pane) {
                self.wire.error(
                    ErrorCode::Unsupported,
                    "that machine's node is older than this one and has no search",
                    Some(pane),
                );
                return;
            }
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "find", "pane": via, "query": query, "backward": backward, "from": from }),
            );
            return;
        };
        // A reflowed watch scrolls rows of its own width, and `from_bottom` is counted in them.
        let local = kampr_core::split_view(&local).0.to_string();
        let key = match self.panes.get(pane).and_then(|h| h.reflow) {
            Some(cols) if session.registry.reflow(&local) == kampr_core::Reflow::On => {
                kampr_core::view_key(&local, cols)
            }
            _ => local.clone(),
        };
        match session.registry.find(&key, query, backward, from).await {
            Ok(Some(found)) => self.wire.send(&ServerMsg::Find {
                pane: pane.into(),
                query: query.into(),
                matches: found
                    .hits
                    .into_iter()
                    .map(|h| kampr_core::wire::FindMatch {
                        from_bottom: h.from_bottom,
                        col: h.col,
                        end_from_bottom: h.end_from_bottom,
                        end_col: h.end_col,
                        text: h.text,
                    })
                    .collect(),
                total: found.total,
                current: found.current,
            }),
            // A provider with no history to search is not a failure of the search — the fleet's
            // panes are ptys this process forked and have no herdr behind them.
            Ok(None) => self.wire.send(&ServerMsg::Find {
                pane: pane.into(),
                query: query.into(),
                matches: Vec::new(),
                total: 0,
                current: None,
            }),
            // `stale_content` is the pane having scrolled between the revision and the search
            // (#511). It is a retry, not a failure of the query, and the message says so.
            Err(e) => self.wire.error(failure_code(&local), &e.to_string(), Some(pane)),
        };
    }

    /// Search the pane's whole transcript, on the machine the harness wrote it on.
    ///
    /// Relayed for a peer's pane exactly as `find` is, and gated on the same kind of promise: the
    /// transcript lives where the pane does, and a hub holds only the window it relayed.
    fn convo_find(&self, pane: &str, query: &str) {
        if self.node.resolve(pane).is_none() {
            if !self.node.peers.can_convo_find(pane) {
                self.wire.error(
                    ErrorCode::Unsupported,
                    "that machine's node is older than this one and cannot search a transcript",
                    Some(pane),
                );
                return;
            }
            let via = self.relayed_as(pane);
            self.relay_to_peer(pane, json!({ "t": "convo.find", "pane": via, "query": query }));
            return;
        }
        if self.has_conversation(pane) {
            let query = query.to_string();
            let cap = crate::conversations::MATCHES;
            self.convo_command(pane, kampr_core::conversation::Command::Find { query, cap });
            return;
        }
        // The same `confirmed` gate `convo.load` takes, and for the same reason: the handle a
        // re-watch inherits is the previous pump's parse, so a search run across that window would
        // answer about the transcript the pane was on rather than the one it is on now (#233).
        let found = self
            .panes
            .get(pane)
            .filter(|handle| handle.warm.lock().unwrap().confirmed)
            .and_then(|handle| {
                let guard = handle.convo.lock().unwrap();
                guard.as_ref().map(|open| open.search(query, CONVO_MATCHES))
            });
        match found {
            Some(found) => {
                self.wire.send(&convo::found(pane, query, found));
            }
            // Said rather than left silent, because this verb owes an answer: a pane with no
            // transcript open is the one case a client cannot tell from a search still in flight.
            None => {
                self.wire.error(
                    ErrorCode::NotFound,
                    "no conversation open for this pane",
                    Some(pane),
                );
            }
        }
    }

    fn input_unqueue(&self, pane: &str, id: &str) {
        if !self.may_write("input.unqueue", Some(pane)) {
            return;
        }
        self.audit("input.unqueue", Some(pane), None);
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(pane, json!({ "t": "input.unqueue", "pane": via, "id": id }));
            return;
        }
        let refused = self.convo_command(
            pane,
            kampr_core::conversation::Command::Unqueue {
                msg_id: id.to_string(),
            },
        );
        if let Some(why) = refused {
            self.input_stands(pane, id, InputState::Kept, why);
        }
    }

    fn convo_steer(&self, pane: &str, steer: Steer, text: Option<String>) {
        if !self.may_write("convo.steer", Some(pane)) {
            return;
        }
        self.audit("convo.steer", Some(pane), Some(json!({ "steer": steer })));
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.steer", "pane": via, "steer": steer, "text": text }),
            );
            return;
        }
        self.convo_command(pane, kampr_core::conversation::Command::Steer(steer, text));
    }

    fn convo_say(&self, pane: &str, sub: String, text: &str, id: String) {
        if !self.may_write("convo.say", Some(pane)) {
            return;
        }
        self.audit(
            "convo.say",
            Some(pane),
            Some(json!({ "sub": sub, "bytes": text.len() })),
        );
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.say", "pane": via, "sub": sub, "text": text, "id": id }),
            );
            return;
        }
        let (text, images) = lifted(&self.node.state_dir, text);
        self.convo_command(
            pane,
            kampr_core::conversation::Command::Say {
                sub,
                text,
                msg_id: id,
                images,
            },
        );
    }

    fn convo_set(&self, pane: &str, control: String, value: Value) {
        if !self.may_write("convo.set", Some(pane)) {
            return;
        }
        self.audit("convo.set", Some(pane), Some(json!({ "control": control })));
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.set", "pane": via, "control": control, "value": value }),
            );
            return;
        }
        self.convo_command(pane, kampr_core::conversation::Command::Set { control, value });
    }

    fn convo_act(&self, pane: &str, action: String, args: Value) {
        if !self.may_write("convo.act", Some(pane)) {
            return;
        }
        self.audit("convo.act", Some(pane), Some(json!({ "action": action })));
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.act", "pane": via, "action": action, "args": args }),
            );
            return;
        }
        self.convo_command(pane, kampr_core::conversation::Command::Act { action, args });
    }

    fn convo_follow(&self, pane: &str, id: &str, from: u64) {
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.follow", "pane": via, "id": id, "from": from }),
            );
            return;
        }
        self.convo_command(
            pane,
            kampr_core::conversation::Command::Task {
                id: id.to_string(),
                from,
            },
        );
    }

    fn convo_think(&self, pane: &str, sub: Option<String>, id: String, open: bool) {
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.think", "pane": via, "sub": sub, "id": id, "open": open }),
            );
            return;
        }
        self.convo_command(pane, kampr_core::conversation::Command::Think { sub, id, open });
    }

    fn convo_whole(&self, pane: &str, slot: kampr_core::conversation::BlockAt) {
        if self.node.resolve(pane).is_none() {
            let message = ClientMsg::ConvoWhole {
                pane: self.relayed_as(pane).to_string(),
                slot,
            };
            self.relay_to_peer(pane, json!(message));
            return;
        }
        self.convo_command(pane, kampr_core::conversation::Command::Whole(slot));
    }

    /// File names are a writer's to type into a reply; commands and agents are open to every role.
    fn convo_suggest(&self, pane: &str, kind: SuggestKind, query: &str) {
        if kind == SuggestKind::Files && !self.may_write("convo.suggest", Some(pane)) {
            return;
        }
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(
                pane,
                json!({ "t": "convo.suggest", "pane": via, "kind": kind, "query": query }),
            );
            return;
        }
        self.convo_command(
            pane,
            kampr_core::conversation::Command::Suggest {
                kind,
                query: query.to_string(),
            },
        );
    }

    fn convo_load(&self, pane: &str, before: Option<&str>) {
        // A transcript lives on the host that runs the harness, so paging one is a question for
        // the node that owns the pane rather than for the hub relaying it.
        if self.node.resolve(pane).is_none() {
            let via = self.relayed_as(pane);
            self.relay_to_peer(pane, json!({ "t": "convo.load", "pane": via, "before": before }));
            return;
        }
        if self.has_conversation(pane) {
            let before = before.map(str::to_string);
            self.convo_command(pane, kampr_core::conversation::Command::Older { before });
            return;
        }
        let page = self
            .panes
            .get(pane)
            // Older turns from the transcript already on the screen: a page that merges — but only
            // once this pane's pump has said the transcript under the handle is the one the pane
            // is on *now*. A re-watch hands the handle the previous pump's parse, already open and
            // already answering, and a conversation screen asks for older turns the moment it
            // opens — so the unchecked window is reached by opening a pane rather than by any race
            // an operator could avoid. See [`convo::Warm::confirmed`].
            .filter(|handle| handle.warm.lock().unwrap().confirmed)
            .and_then(|handle| convo::page(&handle.convo, pane, before, false));
        match page {
            Some(page) => {
                self.wire.send(&page);
            }
            None => {
                self.wire.error(
                    ErrorCode::NotFound,
                    "no conversation open for this pane",
                    Some(pane),
                );
            }
        }
    }

    /// The three verbs a hub uses to pull an attachment off this node: ask, grant, cancel.
    ///
    /// Everything expensive is on a task of its own. `att.fetch` walks project directories and
    /// reads a transcript, and doing that here would stop this node answering the hub's keystrokes
    /// for as long as it took.
    fn attachment(&mut self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        match message["t"].as_str().unwrap_or_default() {
            "att.more" => {
                if let Some(sending) = self.sending.get(&rid) {
                    let _ = sending.credit.try_send(message["n"].as_u64().unwrap_or(1) as u32);
                }
            }
            "att.stop" => {
                self.sending.remove(&rid);
            }
            _ => self.send_attachment(rid, message),
        }
    }

    fn send_attachment(&mut self, rid: u64, message: &Value) {
        let (Some(pane), Some(id)) = (message["pane"].as_str(), message["id"].as_str()) else {
            return;
        };
        // The same line the HTTP route holds: an id that names a path names *any* path on this
        // machine, so it is answered only for a hub whose device may send input here — one that has
        // been demoted to read-only gets the single refusal, which is what the route it is relaying
        // for gives too.
        //
        // **Every path-shaped variant, not the one that existed first.** This is #304's shape: a
        // verb that reaches the filesystem while the gate in front of it enumerates one case.
        let path_form = kampr_journal::Source::decode(id)
            .ok()
            .filter(kampr_journal::Source::is_path_form);
        if path_form.is_some() && !self.device.role.writes() {
            self.audit_refused(
                "att.fetch",
                Some(pane),
                ErrorCode::NotWriter,
                json!({ "rid": rid }),
            );
            self.wire
                .send_json(&json!({ "t": "att.error", "rid": rid, "code": "not_found" }));
            return;
        }
        if let Some(kampr_journal::Source::Copy(path)) = &path_form {
            self.audit(crate::copy::OP, None, Some(json!({ "from": path.path })));
        }
        self.sending.retain(|_, sending| !sending.credit.is_closed());
        if self.sending.len() >= kampr_mesh::ATT_TRANSFERS {
            debug!(
                rid,
                "refusing an attachment: this node is already sending as many as it will"
            );
            self.wire
                .send_json(&json!({ "t": "att.error", "rid": rid, "code": "busy" }));
            return;
        }
        let window = message["window"]
            .as_u64()
            .unwrap_or(1)
            .clamp(1, u64::from(kampr_mesh::ATT_WINDOW)) as u32;
        let span = message["start"]
            .as_u64()
            .and_then(|start| match message["end"].as_u64() {
                Some(end) if end < start => None,
                end => Some(kampr_mesh::Span { start, end }),
            });
        let (credit, granted) = mpsc::channel(kampr_mesh::ATT_WINDOW as usize);
        let task = match self.further_down(pane) {
            true => tokio::spawn(crate::relay_transfer::fetch(crate::relay_transfer::Fetch {
                peers: self.node.peers.clone(),
                outbox: self.wire.outbox().clone(),
                rid,
                pane: pane.to_string(),
                id: id.to_string(),
                span,
                window,
                granted,
            })),
            false => tokio::spawn(pump_attachment(AttachmentCtx {
                node: self.node.clone(),
                outbox: self.wire.outbox().clone(),
                rid,
                pane: pane.to_string(),
                id: id.to_string(),
                path_form,
                span,
                window,
                granted,
            })),
        };
        self.sending.insert(
            rid,
            Sending {
                credit,
                _task: crate::mesh::AbortOnDrop(task.abort_handle()),
            },
        );
    }

    /// The hub pushing a file into this node: open, chunks against credit, done or stop.
    ///
    /// **Gated here against the hub's own device row**, re-read for `up.open` like every verb
    /// that writes — the hub has already held the same line against its client's row, and this is
    /// the second, independent one.
    fn upload(&mut self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        match message["t"].as_str().unwrap_or_default() {
            "up.open" => self.open_upload(rid, message),
            "up.chunk" => {
                let data = message["b64"]
                    .as_str()
                    .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok());
                let delivered = match (data, self.receiving.get(&rid)) {
                    (Some(data), Some(sink)) => sink.try_send(crate::upload_peer::Up::Chunk(data)).is_ok(),
                    _ => false,
                };
                if !delivered && self.receiving.remove(&rid).is_some() {
                    self.wire
                        .send_json(&json!({ "t": "up.error", "rid": rid, "code": "overrun" }));
                }
            }
            "up.done" => {
                if let Some(sink) = self.receiving.remove(&rid) {
                    let _ = sink.try_send(crate::upload_peer::Up::Done);
                }
            }
            _ => {
                self.receiving.remove(&rid);
            }
        }
    }

    /// A hub carrying a forwarded port's bytes (docs/31 §4). Gated on the hub's own device row,
    /// like an upload: the hub held the same line against its client's row first.
    fn forward(&mut self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        if message["t"] != "fwd.open" {
            let delivered = match (
                kampr_mesh::forward::Fwd::parse(message),
                self.forwarding.get(&rid),
            ) {
                (Some(event), Some(open)) => open.events.try_send(event).is_ok(),
                _ => false,
            };
            if !delivered && self.forwarding.remove(&rid).is_some() {
                self.wire.send_json(&json!({ "t": "fwd.stop", "rid": rid }));
            }
            return;
        }
        let refuse = |wire: &Wire, code: &str| {
            wire.send_json(&json!({ "t": "fwd.error", "rid": rid, "code": code }));
        };
        if !self.device.role.writes() {
            self.audit_refused("fwd.open", None, ErrorCode::NotWriter, json!({ "rid": rid }));
            return refuse(&self.wire, "read_only");
        }
        self.forwarding.retain(|_, open| !open.events.is_closed());
        if self.forwarding.len() >= kampr_mesh::forward::FWD_STREAMS {
            return refuse(&self.wire, "busy");
        }
        let (Some(target), Some(port)) = (
            message["node"].as_str(),
            message["port"]
                .as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0),
        ) else {
            return refuse(&self.wire, "not_found");
        };
        let open = crate::forward::peer::open(crate::forward::peer::Open {
            node: self.node.clone(),
            outbox: self.wire.outbox().clone(),
            rid,
            target: target.to_string(),
            port,
            window: message["window"].as_u64().unwrap_or(1) as u32,
        });
        self.forwarding.insert(rid, open);
    }

    /// A container's detail pushed under `rid` until `docker.unwatch` or the connection ends
    /// (docs/19). Read-only devices are refused it as they are `docker.detail`.
    fn docker_watch(&mut self, message: &Value) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        let refuse = |wire: &Wire, code: Value, why: &str| {
            wire.send_json(&json!({ "t": "docker.error", "rid": rid, "code": code, "message": why }));
        };
        if !self.device.role.writes() {
            return refuse(
                &self.wire,
                json!(ErrorCode::NotWriter),
                "this device is read-only",
            );
        }
        let (Some(target), Some(id)) = (message["node"].as_str(), message["id"].as_str()) else {
            return refuse(
                &self.wire,
                json!(ErrorCode::BadRequest),
                "docker.watch needs `node` and `id`",
            );
        };
        self.docker_watches.remove(&rid);
        if self.docker_watches.len() >= crate::docker::watch::PER_SESSION {
            return refuse(
                &self.wire,
                json!("busy"),
                "this connection follows as many containers as it may",
            );
        }
        let watch = crate::docker::watch::start(
            self.node.clone(),
            self.wire.outbox().clone(),
            rid,
            target.to_string(),
            id.to_string(),
        );
        self.docker_watches.insert(rid, watch);
    }

    fn open_upload(&mut self, rid: u64, message: &Value) {
        let refuse = |wire: &Wire, code: &str| {
            wire.send_json(&json!({ "t": "up.error", "rid": rid, "code": code }));
        };
        if !self.device.role.writes() {
            self.audit_refused("up.open", None, ErrorCode::NotWriter, json!({ "rid": rid }));
            return refuse(&self.wire, "read_only");
        }
        self.receiving.retain(|_, sink| !sink.is_closed());
        if self.receiving.len() >= kampr_mesh::ATT_TRANSFERS {
            return refuse(&self.wire, "busy");
        }
        let (sink, chunks) = mpsc::channel(kampr_mesh::ATT_WINDOW as usize + 1);
        let dir = message["dir"].as_str().unwrap_or_default().to_string();
        let name = message["name"].as_str().unwrap_or_default().to_string();
        let copy = message["copy"].clone();
        match message["node"].as_str().filter(|node| self.further_down(node)) {
            Some(node) => {
                tokio::spawn(crate::relay_transfer::push(crate::relay_transfer::Push {
                    peers: self.node.peers.clone(),
                    outbox: self.wire.outbox().clone(),
                    rid,
                    node: node.to_string(),
                    dir,
                    name,
                    copy,
                    chunks,
                }));
            }
            None if !copy.is_null() => {
                tokio::spawn(crate::copy::receive(crate::copy::Receiving {
                    node: self.node.clone(),
                    asker: self.asker(),
                    outbox: self.wire.outbox().clone(),
                    rid,
                    target: copy,
                    chunks,
                }));
            }
            None => {
                tokio::spawn(crate::upload_peer::receive(crate::upload_peer::Receiving {
                    node: self.node.clone(),
                    device: self.device.clone(),
                    peer: self.peer.clone(),
                    outbox: self.wire.outbox().clone(),
                    rid,
                    dir,
                    name,
                    chunks,
                }));
            }
        }
        self.receiving.insert(rid, sink);
    }

    /// A node or pane a hub asked this node about that is not this node's own, but one it reaches
    /// over a link of its own.
    fn further_down(&self, id: &str) -> bool {
        self.node.route(id).is_none() && self.node.peers.link_for(id).is_some()
    }

    fn unwatch(&mut self, pane: &str) {
        // **The lease is not dropped here, and a watch is not what bounds it.** A pane switch
        // unwatches the pane being left, so letting go here put the pane back the moment the
        // operator looked at anything else — while the client goes on holding it for
        // `MATCH_LINGER_MS`, which is what stops a switch away and back writing two geometries
        // onto two panes and bouncing them. Coming back inside that window therefore found a pane
        // the node had already restored and a client that knew it was still held and so asked for
        // nothing: *"switching to a pane does not resize, so i end up with an itty bitty view of
        // something that was previously large"*.
        //
        // ADR 0013 point 1 says which side is wrong. The lease is owned by the **socket** — the
        // client's scoped release ends it, and the socket going away is its ceiling, which is what
        // covers the closed laptop that never sends one. Keeping the token here is also what keeps
        // that release scoped: an unscoped one supersedes whatever hold is standing, including a
        // newer viewer's, which is the failure ADR 0013 files under "a bug in the token".
        self.parked.remove(pane);
        if let Some(handle) = self.panes.remove(pane) {
            handle.stop();
            if let Some(link) = self.conversations.take(pane) {
                link.stop();
            }
            self.audit("unwatch", Some(pane), None);
        }
    }

    // too_many_arguments: the pane's wiring is one flat hand-off; a params struct would hide which caller owns each piece
    #[allow(clippy::too_many_arguments)]
    async fn input(
        &mut self,
        pane: &str,
        text: Option<String>,
        b64: Option<String>,
        keys: Option<Vec<String>>,
        Typing { typed, paste }: Typing,
        from: Option<String>,
        id: Option<String>,
        when: Option<String>,
    ) -> bool {
        if !self.may_write("input", Some(pane)) {
            return false;
        }
        let Some((session, local)) = self.node.resolve(pane) else {
            self.audit("input", Some(pane), Some(json!({ "peer": true })));
            let from = from.unwrap_or_else(|| self.origin.clone());
            self.relay_to_peer(
                pane,
                json!({
                    "t": "input", "pane": pane, "text": text, "b64": b64, "keys": keys,
                    "typed": typed, "paste": paste, "from": from, "id": id, "when": when,
                }),
            );
            return true;
        };
        let supplied = [text.is_some(), b64.is_some(), keys.is_some()]
            .iter()
            .filter(|s| **s)
            .count();
        if supplied != 1 {
            self.wire.error(
                ErrorCode::BadRequest,
                "input takes exactly one of text, b64, keys",
                Some(pane),
            );
            return false;
        }
        let input = match (text, b64, keys) {
            (Some(text), _, _) => Input::Bytes(text.into_bytes()),
            // `b64` is a convenience for control characters, not a raw-byte escape hatch:
            // `pane.send_text` takes a JSON string, so bytes that are not valid UTF-8 have no
            // representation on the wire to herdr and are refused rather than mangled.
            (_, Some(b64), _) => {
                match base64::engine::general_purpose::STANDARD
                    .decode(&b64)
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                {
                    Some(text) => Input::Bytes(text.into_bytes()),
                    None => {
                        self.wire.error(
                            ErrorCode::BadRequest,
                            "b64 must decode to valid UTF-8",
                            Some(pane),
                        );
                        return false;
                    }
                }
            }
            (_, _, Some(keys)) => Input::Keys(keys),
            _ => unreachable!("exactly one was supplied"),
        };
        let input = match input {
            Input::Bytes(bytes) if paste => match std::str::from_utf8(&bytes)
                .ok()
                .and_then(kampr_core::paste::unbracketed)
            {
                Some(text) => Input::Paste(text.to_string()),
                None => Input::Bytes(bytes),
            },
            input => input,
        };
        // How much was typed, never what. `keys` is herdr's key grammar and probe #7 says that
        // grammar includes single characters, so recording the names typed a password into the
        // one file an operator hands to somebody else during an investigation.
        let detail = match &input {
            Input::Bytes(bytes) => json!({ "bytes": bytes.len() }),
            Input::Paste(text) => json!({ "bytes": text.len(), "paste": true }),
            Input::Keys(keys) => json!({ "keys": keys.len() }),
        };
        self.audit("input", Some(pane), Some(detail));
        // Beside the terminal a conversation is taken over, so a whole message is its source's and
        // never keys for the program in the terminal: no carriage return comes with one.
        if let Some(id) = &id
            && session.conversation(&local).is_some_and(|c| c.terminal)
            && let Some(text) = whole(&input)
        {
            self.convo_submit(pane, &text, Some(id.clone()), when.as_deref());
            return true;
        }
        if let Some(provider) = session.muffit_of(&local) {
            let typist = from.filter(|_| self.caller == Caller::Hub);
            crate::muffit::input(
                &mut self.lines,
                provider,
                pane,
                &local,
                input,
                typist,
                id,
                &self.conversations,
                &self.wire,
                &self.node.state_dir,
            )
            .await;
            return true;
        }
        // A headless Claude pane has no terminal: its input is the conversation's, not a keystroke to a
        // pane there is none behind. A muffit session pane is also terminal-less, so the Claude
        // pane id is the discriminator, not `terminal` alone.
        if let Some(ref_) = session.conversation(&local)
            && !ref_.terminal
            && kampr_claude::provider::session_of(&local).is_some()
        {
            use kampr_core::conversation::composer::Step;
            // The composer sends a whole message; named keys are a line the conversation model
            // reads, where Enter sends it and a key with no text meaning is dropped.
            let steps = match input {
                Input::Bytes(bytes) => vec![Step::Submit(String::from_utf8_lossy(&bytes).to_string())],
                Input::Paste(text) => vec![Step::Submit(text)],
                Input::Keys(keys) => self
                    .lines
                    .entry((pane.to_string(), None))
                    .or_default()
                    .keys(&keys),
            };
            for step in steps {
                let text = match step {
                    Step::Submit(text) => text,
                    Step::Interrupt => {
                        self.convo_command(
                            pane,
                            kampr_core::conversation::Command::Steer(
                                kampr_core::conversation::Steer::Interrupt,
                                None,
                            ),
                        );
                        continue;
                    }
                };
                self.convo_submit(pane, &text, id.clone(), when.as_deref());
            }
            return true;
        }
        let source = if typed { Source::Terminal } else { Source::Reply };
        let reader = (!typed).then(|| self.boot_hold_reader(pane)).flatten();
        let id = id.as_deref().filter(|_| !typed);
        let submit = id
            .filter(|_| matches!(&input, Input::Bytes(bytes) if bytes == b"\r"))
            .and_then(|id| {
                let (wire, at, id) = (self.wire.clone(), pane.to_string(), id.to_string());
                let tell = move |state, why| {
                    wire.send(&crate::conversations::input(&at, id.clone(), state, why));
                };
                Submit::of(&self.node, &session, pane, &local, Box::new(tell))
            });
        let input = Parked { input, submit };
        match reader {
            Some((listening, agent)) => {
                self.park_input(pane, local, &session, input, listening, agent);
                true
            }
            // The episode is already holding this pane's input: park behind it, so a keystroke
            // that arrives after the pane stopped being booted — the harness quit, the shell is
            // the foreground now — cannot pass the text it is holding and the carriage return
            // that follows it.
            None if self.boot_holds.contains_key(pane) => {
                let entry = self.boot_holds.get(pane).expect("checked above");
                entry.hold.inputs.lock().unwrap().push_back(input);
                entry.hold.notify.notify_one();
                true
            }
            None => match input.send(&session, &local, source).await {
                Written::Done(Ok(())) => true,
                Written::Done(Err(e)) => {
                    self.wire
                        .error(offline_code(&session, &local), &e.to_string(), Some(pane));
                    false
                }
                Written::Held(enter) => {
                    let wire = self.wire.clone();
                    let pane = pane.to_string();
                    tokio::spawn(async move {
                        if let Ok(Err(e)) = enter.await {
                            wire.error(offline_code(&session, &local), &e.to_string(), Some(&pane));
                        }
                    });
                    true
                }
            },
        }
    }

    /// The listening reader of a pane that is measured booting, or `None` for a pane whose input
    /// goes straight to the herdr socket: a harness measured booting, no transcript yet, and that
    /// harness still the pane's foreground job. A label outlives the harness it names, and a shell
    /// left behind by a `claude` that quit before its first prompt would otherwise hold every
    /// keystroke typed into it for the whole ceiling.
    fn boot_hold_reader(&self, pane: &str) -> Option<(ListeningReader, Option<String>)> {
        self.node.herd().pane(pane).and_then(|entry| {
            let booting = !entry.has_conversation && entry.cmd.is_some() && entry.cmd == entry.agent;
            booting
                .then(|| {
                    self.node
                        .journals()
                        .listening(entry.agent.as_deref())
                        .map(|listening| (listening, entry.agent.clone()))
                })
                .flatten()
        })
    }

    /// Parks the input in the pane's boot episode. The episode's task flushes it, in order, when the
    /// harness starts reading its keys — or the episode's deadline passes — while this socket keeps
    /// being read for the whole of the wait: pings, closes and the rest of the typing no longer queue
    /// behind the hold.
    fn park_input(
        &mut self,
        pane: &str,
        local: String,
        session: &Arc<crate::sessions::SessionNode>,
        input: Parked,
        listening: ListeningReader,
        agent: Option<String>,
    ) {
        let hold = match self.boot_holds.get(pane) {
            Some(entry) => entry.hold.clone(),
            None => {
                let hold = Arc::new(BootHold {
                    inputs: Mutex::new(VecDeque::new()),
                    notify: Notify::new(),
                    listening,
                    agent,
                    deadline: tokio::time::Instant::now() + BOOT_HOLD,
                });
                let task = tokio::spawn(Self::drain_boot_hold(
                    pane.to_string(),
                    local,
                    session.clone(),
                    self.wire.clone(),
                    hold.clone(),
                ));
                self.boot_holds.insert(
                    pane.to_string(),
                    BootHoldEntry {
                        hold: hold.clone(),
                        _drain: crate::mesh::AbortOnDrop(task.abort_handle()),
                    },
                );
                hold
            }
        };
        hold.inputs.lock().unwrap().push_back(input);
        hold.notify.notify_one();
    }

    /// **A reply written to a harness that has not drawn its composer does not submit** (#535): on
    /// Claude 2.1.268 every one sent before the box appeared sat unsubmitted in it or was lost
    /// outright, and every one sent after it submitted. The conversation view offers a fresh agent
    /// the moment herdr names it, up to four seconds before Claude draws its box, so a first reply
    /// typed quickly was exactly this.
    ///
    /// The episode's task, flushed one input at a time from the pane's screen: the same read the
    /// session loop used to make inline, off the loop. The deadline is the episode's rather than the
    /// keystroke's, so a burst into a harness that really is not reading yet flushes in one hold
    /// rather than one per keystroke.
    async fn drain_boot_hold(
        pane: String,
        local: String,
        session: Arc<crate::sessions::SessionNode>,
        wire: Arc<Wire>,
        hold: Arc<BootHold>,
    ) {
        let mut warned = false;
        loop {
            let input = loop {
                if let Some(next) = hold.inputs.lock().unwrap().pop_front() {
                    break next;
                }
                hold.notify.notified().await;
            };
            let mut status = crate::wake::native_changes(&session, &local).status;
            let mut frames = None;
            loop {
                if frames.is_none() {
                    frames = session.registry.frames(&local);
                }
                for rx in [&mut frames, &mut status].into_iter().flatten() {
                    rx.seen();
                }
                if tokio::time::Instant::now() >= hold.deadline {
                    if !warned {
                        warn!(pane = %pane, "the harness never started reading its keys; the input goes anyway");
                        warned = true;
                    }
                    break;
                }
                if Self::reading(&session, &local, &hold).await {
                    break;
                }
                let look = match frames {
                    Some(_) => BOOT_BACKSTOP,
                    None => BOOT_LOOK,
                };
                let until = (tokio::time::Instant::now() + look).min(hold.deadline);
                crate::wake::either_before(&mut frames, &mut status, until).await;
            }
            let written = match input.send(&session, &local, Source::Reply).await {
                Written::Done(written) => written,
                Written::Held(write) => write.await.unwrap_or_else(|e| Err(e.into())),
            };
            if let Err(e) = written {
                wire.error(offline_code(&session, &local), &e.to_string(), Some(&pane));
            }
        }
    }

    /// Whether this harness is reading its keys **right now**, which is the only thing the hold is
    /// for — and a screen asking a question is a harness reading its keys.
    ///
    /// Two readings answer it. The composer, off the grid this node is already painting, is #535's
    /// measurement. The dialog is the same screen read the other way: `pending` publishes its
    /// question and options to the client that is offering to answer them, so a keystroke held
    /// behind that is a keystroke held against a harness demonstrably waiting for it — measured as
    /// 8.0 s on the first press and 21 ms on the ones after, once per client socket, which is what
    /// an operator reports as a keyboard that dies when Claude asks anything (#549).
    ///
    /// A pane nobody is streaming has no grid here, and that is not an absence of a composer: the
    /// dialog is asked of herdr instead, the same read `answer` makes at the moment of a press.
    async fn reading(session: &crate::sessions::SessionNode, local: &str, hold: &BootHold) -> bool {
        match session.registry.screen(local) {
            Some(screen) => {
                let rows: Vec<&str> = screen.rows.iter().map(String::as_str).collect();
                if (hold.listening)(&rows, screen.caret) {
                    return true;
                }
                pending::detect_for(hold.agent.as_deref(), &screen.rows.join("\n")).is_some()
            }
            None => pending::read(&pending::Screen::of(session, local), local, hold.agent.as_deref())
                .await
                .is_some(),
        }
    }

    /// Bytes from a client, written to a file on the pane's own node and typed in as its path —
    /// or, when not `typed`, typed nowhere. Either is answered with the path as `pasted` when the
    /// client numbered it with an `id`.
    ///
    /// A picture for a harness that takes one from a bracketed paste is one, typed now or held for
    /// the reply, so the harness draws `[Image #n]` and sends the picture rather than its path
    /// (#620).
    ///
    /// **This is typing, and it is gated as typing** — the same `may_write` and the same
    /// dispatch-time device refresh, because the alternative is the shape of #304: a verb that
    /// reaches the filesystem while the arm that re-reads the device row does not cover it. A quiet
    /// paste keeps the gate: its whole purpose is the next reply, which is typing.
    ///
    /// A pane on a peer is relayed rather than written here. The file has to land on the machine
    /// the harness will read it from, so the frame travels and that node writes it — a path this
    /// node chose would name nothing on the machine that matters.
    async fn paste(&mut self, pane: &str, b64: &str, name: Option<&str>, typed: bool, id: Option<String>) {
        if !self.may_write("paste", Some(pane)) {
            return;
        }
        let Some((session, local)) = self.node.resolve(pane) else {
            self.audit("paste", Some(pane), Some(json!({ "peer": true })));
            self.relay_paste(pane, b64, name, typed, id);
            return;
        };
        let refuse = |why: &str| self.refuse_paste(pane, id.clone(), typed, why);
        // The length is read off the base64 before anything is allocated, so a body claiming a
        // gigabyte costs a comparison rather than a gigabyte.
        if kampr_journal::attach::decoded_len(b64) > kampr_journal::attach::MAX_BYTES {
            refuse("that is larger than this node will take");
            return;
        }
        let Ok(body) = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(b64))
        else {
            refuse("the body was not base64");
            return;
        };
        let path = match crate::paste::write(&self.node.state_dir, &body, name) {
            Ok(path) => path,
            Err(e) => {
                refuse(&e.to_string());
                return;
            }
        };
        self.audit(
            "paste",
            Some(pane),
            Some(json!({ "bytes": body.len(), "path": path.display().to_string(), "typed": typed })),
        );
        let agent = self.node.herd().pane(pane).and_then(|entry| entry.agent.clone());
        let pictured = crate::paste::is_image(&path) && self.node.journals().pastes_images(agent.as_deref());
        let text = match session.muffit_link(&local) {
            Some(tui) if tui.terminal => crate::paste::bracketed(&path),
            _ if pictured => crate::paste::bracketed(&path),
            _ => crate::paste::typed(&path),
        };
        if typed
            && !self
                .input(
                    pane,
                    Some(text.clone()),
                    None,
                    None,
                    Typing::default(),
                    None,
                    None,
                    None,
                )
                .await
        {
            if id.is_some() {
                self.refuse_paste(pane, id, typed, "the pane did not take it");
            }
            return;
        }
        if !typed || id.is_some() {
            self.wire.send(&ServerMsg::Pasted {
                pane: pane.to_string(),
                id,
                path: Some(path.display().to_string()),
                text: Some(text),
                refused: None,
            });
        }
    }

    async fn answer(
        &mut self,
        pane: &str,
        key: &str,
        id: Option<&str>,
        text: Option<&str>,
        reply: Option<&Reply>,
    ) {
        if !self.may_write("answer", Some(pane)) {
            return;
        }
        let Some((session, local)) = self.node.resolve(pane) else {
            self.audit("answer", Some(pane), Some(json!({ "key": key, "peer": true })));
            // The submit key is per harness and the *owning* node knows which harness this pane
            // is running, so the answer is relayed as an answer rather than pre-expanded here.
            let mut relayed = json!({ "t": "answer", "pane": pane, "key": key });
            if let Some(id) = id {
                relayed["id"] = json!(id);
            }
            if let Some(text) = text {
                relayed["text"] = json!(text);
            }
            if let Some(reply) = reply {
                relayed["reply"] = serde_json::to_value(reply).unwrap_or_default();
            }
            self.relay_to_peer(pane, relayed);
            return;
        };
        // A pane with an open conversation answers through it, not through hooks: the id the
        // conversation's pending frame carries would be read as a stale hook press.
        let on_screen = id.filter(|id| pending::plan::names(id));
        if session.conversation(&local).is_none()
            && on_screen.is_none()
            && let Some(answered) = self.node.hooks.answer(pane, key, id, text)
        {
            self.audit(
                "answer",
                Some(pane),
                Some(json!({ "key": key, "hook": true, "id": id, "text": text })),
            );
            if let Err(why) = answered {
                self.wire.error(ErrorCode::BadRequest, &why, Some(pane));
            }
            return;
        }
        if headless_claude(&session, &local) {
            let ask = id.unwrap_or_default().to_string();
            // Clients send beside every press the permission reply its key would mean, so a bare
            // allow or deny is the key, and only the conversation knows what the key means there.
            let command = match reply {
                Some(Reply::Allow { input: None, .. } | Reply::Deny { message: None }) | None => {
                    kampr_core::conversation::Command::Press {
                        ask,
                        key: key.to_string(),
                        text: text.map(str::to_string),
                    }
                }
                Some(reply) => kampr_core::conversation::Command::Answer {
                    ask,
                    reply: reply.clone(),
                },
            };
            self.convo_command(pane, command);
            return;
        }
        if let Some(link) = session.muffit_link(&local) {
            self.audit(
                "answer",
                Some(pane),
                Some(json!({ "key": key, "id": id, "convo": true })),
            );
            crate::muffit::answer(&link, &self.conversations, &self.wire, pane, key, id, text, reply).await;
            return;
        }
        if let Some(id) = on_screen {
            let agent = self.node.herd().pane(pane).and_then(|p| p.agent.clone());
            let standing =
                pending::read(&pending::Screen::of(&session, &local), &local, agent.as_deref()).await;
            if standing.and_then(|p| p.id).as_deref() != Some(id) {
                self.wire
                    .error(ErrorCode::BadRequest, pending::plan::GONE, Some(pane));
                return;
            }
        }
        if let Some(words) = text.filter(|t| !t.trim().is_empty()) {
            self.answer_in_words(session, local, pane, key, words).await;
            return;
        }
        if key.is_empty() || key.chars().count() > 2 {
            self.wire.error(
                ErrorCode::BadRequest,
                "an answer key is one or two characters",
                Some(pane),
            );
            return;
        }
        // The node decides whether a submit key follows, per harness — the client sends only the
        // key it was offered.
        let agent = self.node.herd().pane(pane).and_then(|p| p.agent.clone());
        self.audit("answer", Some(pane), Some(json!({ "key": key })));
        let keystrokes = match pending::cursor_dialogs(agent.as_deref()) {
            true => match self
                .moves_to(
                    &pending::Screen::of(&session, &local),
                    &local,
                    agent.as_deref(),
                    key,
                )
                .await
            {
                Some(keys) => keys,
                None => {
                    self.wire.error(
                        ErrorCode::BadRequest,
                        "this harness answers by moving a cursor, and its dialog is no longer on \
                         the screen to move it in",
                        Some(pane),
                    );
                    return;
                }
            },
            false => numbered_keys(agent.as_deref(), key),
        };
        for stroke in keystrokes {
            if let Err(e) = session
                .registry
                .write(&local, Input::Bytes(stroke.into_bytes()), Source::Reply)
                .await
            {
                self.wire
                    .error(offline_code(&session, &local), &e.to_string(), Some(pane));
                return;
            }
        }
    }

    /// Off the socket's own task: each step waits for the screen to show the one before it.
    async fn answer_in_words(
        &self,
        session: Arc<crate::sessions::SessionNode>,
        local: String,
        pane: &str,
        key: &str,
        words: &str,
    ) {
        let agent = self.node.herd().pane(pane).and_then(|p| p.agent.clone());
        let screen = pending::Screen::of(&session, &local);
        let takes = pending::read(&screen, &local, agent.as_deref())
            .await
            .is_some_and(|p| p.options.iter().any(|o| o.text && o.key == key));
        if !takes {
            self.wire
                .error(ErrorCode::BadRequest, "this answer takes no words", Some(pane));
            return;
        }
        self.audit("answer", Some(pane), Some(json!({ "key": key, "text": words })));
        let (wire, pane) = (self.wire.clone(), pane.to_string());
        let (key, words) = (key.to_string(), words.to_string());
        tokio::spawn(async move {
            if let Err(why) = pending::plan::say(&session, &local, &key, &words).await {
                wire.error(ErrorCode::BadRequest, &why, Some(&pane));
            }
        });
    }

    /// The keystrokes that get a cursor-driven dialog from wherever its cursor is **now** to the
    /// option the operator pressed, and commit it.
    ///
    /// **Read fresh, not remembered.** The last frame this socket published may be seconds old and
    /// somebody at the desk may have moved the cursor since; the arrows are counted from a read
    /// taken at the moment of the press, and a dialog that has gone in the meantime answers
    /// nothing rather than pressing Enter into whatever replaced it.
    ///
    /// **Claude asks both ways** (#550), so the dialog read is what says which: a numbered one takes
    /// its digit, and a screen with no dialog on it takes the digit Claude has always been sent.
    async fn moves_to(
        &self,
        screen: &pending::Screen,
        local: &str,
        agent: Option<&str>,
        key: &str,
    ) -> Option<Vec<String>> {
        match pending::read(screen, local, agent).await {
            Some(found) if found.cursor.is_some() => cursor_moves(&found, key),
            None if agent == Some(kampr_journal::omp::AGENT) => None,
            _ => Some(numbered_keys(agent, key)),
        }
    }

    /// Commits a question that takes several answers, after the operator has ticked what they want.
    ///
    /// The keys are the node's because they are a measurement (#421): on Claude a digit toggles a
    /// checkbox and Enter toggles the *focused* row rather than submitting — the dialog draws its
    /// own `Submit` control in a header row, reached sideways — so the sequence is right-arrow and
    /// then Enter. A harness nobody has measured this on is refused rather than guessed at, which
    /// leaves the operator answering at the pane instead of pressing something that does nothing.
    async fn answer_submit(&mut self, pane: &str, id: Option<&str>) {
        if !self.may_write("answer.submit", Some(pane)) {
            return;
        }
        let Some((session, local)) = self.node.resolve(pane) else {
            self.audit("answer.submit", Some(pane), Some(json!({ "peer": true })));
            let mut relayed = json!({ "t": "answer.submit", "pane": pane });
            if let Some(id) = id {
                relayed["id"] = json!(id);
            }
            self.relay_to_peer(pane, relayed);
            return;
        };
        if headless_claude(&session, &local) {
            self.convo_command(
                pane,
                kampr_core::conversation::Command::Submit {
                    ask: id.unwrap_or_default().to_string(),
                },
            );
            return;
        }
        if let Some(submitted) = self.node.hooks.submit(pane, id) {
            self.audit(
                "answer.submit",
                Some(pane),
                Some(json!({ "hook": true, "id": id })),
            );
            if let Err(why) = submitted {
                self.wire.error(ErrorCode::BadRequest, &why, Some(pane));
            }
            return;
        }
        if session.muffit_link(&local).is_some() {
            self.wire.error(
                ErrorCode::BadRequest,
                "a muffit prompt takes one answer",
                Some(pane),
            );
            return;
        }
        let agent = self.node.herd().pane(pane).and_then(|p| p.agent.clone());
        let Some(keys) = commit_keys(agent.as_deref()) else {
            self.wire.error(
                ErrorCode::BadRequest,
                "nobody has measured what commits a multiple-answer question on this harness, so \
                 it has to be submitted at the pane",
                Some(pane),
            );
            return;
        };
        // **Read fresh, exactly as [`Self::moves_to`] does and for the same reason.** A commit is
        // right-arrow and then Enter (#421), and Enter into a shell runs whatever line is sitting
        // in it. Its only gate was which harness the pane is running, which says nothing about
        // whether the question is still there.
        //
        // It arrives late by ordinary means rather than by a race: a client queues this across a
        // dropped socket and sends it on reconnect, measured at twenty seconds. So the question
        // has to still be on the screen, or this presses Enter into whatever replaced it — a shell
        // line the operator never submitted, or an agent's prompt box they were still writing in.
        let standing = pending::read(&pending::Screen::of(&session, &local), &local, agent.as_deref()).await;
        if !standing.is_some_and(|p| p.multi) {
            self.wire.error(
                ErrorCode::BadRequest,
                "the question this was committing is no longer on the screen",
                Some(pane),
            );
            return;
        }
        self.audit("answer.submit", Some(pane), Some(json!({ "agent": agent })));
        for stroke in keys {
            if let Err(e) = session
                .registry
                .write(&local, Input::Bytes(stroke.as_bytes().to_vec()), Source::Reply)
                .await
            {
                self.wire
                    .error(offline_code(&session, &local), &e.to_string(), Some(pane));
                return;
            }
        }
    }

    /// Every watched pane restarts, which is exactly what the protocol promises: a fresh `herd`
    /// and one `grid.reset` per pane, with no patch that could reference state the client threw
    /// away.
    async fn resync(&mut self) {
        self.wire.send(&self.node.herd().message());
        let watched: Vec<(String, bool, bool, Option<u16>)> = self
            .panes
            .iter()
            .map(|(id, h)| (id.clone(), h.scrollback, h.conversation, h.reflow))
            .collect();
        for (pane, scrollback, conversation, reflow) in watched {
            self.watch(&pane, scrollback, conversation, reflow).await;
        }
    }

    async fn manage(&mut self, value: Value) {
        // `rid` is an opaque correlation token: a caller that sends one gets it back on the
        // `managed` ack. A browser never needs it; a hub relaying for several clients at once
        // does, and it is additive to the protocol either way.
        let rid = value.get("rid").cloned();
        let mut raw = value.clone();
        let Ok(mut op) = serde_json::from_value::<ManageOp>(value) else {
            self.refuse(
                raw["op"].as_str().unwrap_or_default(),
                None,
                ErrorCode::BadRequest,
                "unreadable manage op",
                rid.as_ref(),
            );
            return;
        };
        if op.op.trim() == crate::visits::OP {
            self.visit(&op, rid.as_ref()).await;
            return;
        }
        // A refused op is acknowledged too: a client that clears its in-flight state on the ack —
        // which is what the protocol tells it to do — hangs forever on an `error` alone.
        if !self.device.role.writes() && !crate::history::reads(&op.op) && op.op != crate::search::CONVOS {
            self.audit_refused(
                "manage",
                op.at.as_deref(),
                ErrorCode::NotWriter,
                json!({ "op": op.op }),
            );
            self.refuse(
                &op.op,
                op.at.as_deref(),
                ErrorCode::NotWriter,
                "this device is read-only",
                rid.as_ref(),
            );
            return;
        }
        // Only the hub knows the device behind a relayed op, so a peer takes its word and nobody
        // else's.
        // `history.list`'s `grant` is a filter, and a read says nothing about who it is for.
        if self.caller != Caller::Hub && !crate::history::reads(&op.op) {
            op.grant = (self.device.role == Role::Agent).then(|| self.device.name.clone());
            raw["grant"] = json!(op.grant);
            op.agent_label = op.grant.as_ref().and(self.label.clone());
            raw["agent_label"] = json!(op.agent_label);
        }
        if self.device.role == Role::Agent && op.op == crate::asking::OP {
            self.audit_refused(
                "manage",
                op.at.as_deref(),
                ErrorCode::NotWriter,
                json!({ "op": op.op }),
            );
            self.refuse(
                &op.op,
                op.at.as_deref(),
                ErrorCode::NotWriter,
                "a question put to the operator is not an agent's to answer",
                rid.as_ref(),
            );
            return;
        }
        // What a rule may do is anything, so writing one is not something a grant can cover.
        if self.device.role == Role::Agent
            && ((crate::auto::is_op(&op.op) && !crate::auto::reads(&op.op)) || op.op == crate::say::OP)
        {
            self.audit_refused(
                "manage",
                op.at.as_deref(),
                ErrorCode::NotWriter,
                json!({ "op": op.op }),
            );
            self.refuse(
                &op.op,
                op.at.as_deref(),
                ErrorCode::NotWriter,
                "that is the operator's to do, not an agent's",
                rid.as_ref(),
            );
            return;
        }
        if op.op == crate::copy::LOOK || op.op == crate::copy::OP {
            self.copy(op, raw, rid);
            return;
        }
        if self.device.role == Role::Agent
            && let Some(write) = self.agent_op_write(&op)
            && let Err(refusal) = self.judge_agent(write).await
        {
            self.refused_op(&op, rid.as_ref(), refusal);
            return;
        }
        // Read-only and polled every 3 s while a sheet is open (docs/19), so not audited; a search
        // goes out on every pause in typing.
        let searches = crate::search::is_search_op(&op.op);
        if op.op != "docker.detail" && !searches && !crate::history::reads(&op.op) {
            // `op` and a label say that something ran. `cwd`, `env`, `args`, `path` and `branch`
            // are what it ran, where, and against which tree — which is the whole question the
            // log exists to answer.
            self.audit("manage", op.at.as_deref(), Some(manage_detail(&op)));
        }
        if op.op == crate::mcp_install::OP {
            let (node, asked) = (self.node.clone(), op.clone());
            self.answer_later(op, rid, async move {
                crate::mcp_install::served(&node, &asked, raw).await
            });
            return;
        }
        if crate::auto::is_op(&op.op) || op.op == crate::say::OP {
            let (node, asked) = (self.node.clone(), op.clone());
            self.answer_later(op, rid, async move {
                match asked.op == crate::say::OP {
                    true => crate::say::served(&node, &asked, raw).await,
                    false => crate::auto::served(&node, &asked, raw).await,
                }
            });
            return;
        }
        if searches {
            let (node, asked) = (self.node.clone(), op.clone());
            self.answer_later(
                op,
                rid,
                async move { crate::search::served(&node, &asked, raw).await },
            );
            return;
        }
        if crate::docker::off_the_loop(&op.op) {
            let (node, asked) = (self.node.clone(), op.clone());
            self.answer_later(
                op,
                rid,
                async move { crate::docker::served(&node, &asked, raw).await },
            );
            return;
        }
        if lanes::unordered(&op.op) {
            let (node, device, asked) = (self.node.clone(), self.device.name.clone(), op.clone());
            self.answer_later(op, rid, async move {
                managing::served(&node, &device, &asked, raw).await
            });
            return;
        }
        // **Before routing, deliberately.** The book is this node's and names no host, so a
        // `fleet.save` carrying a `node` must not be relayed to it — the operator's list would
        // then live on whichever machine their last pane happened to be on. It reaches herdr for
        // nothing either, so it must not wake one.
        if crate::book::is_book_op(&op.op) {
            let result = crate::book::apply(self.node.auth.store(), &op, kampr_auth::now()).await;
            match result {
                Ok(reply) => {
                    let mut ack = json!({ "t": "managed", "op": op.op, "ok": true });
                    if let Some(entry) = reply["entry"].as_str() {
                        ack["id"] = json!(entry);
                    }
                    if let Some(rid) = &rid {
                        ack["rid"] = rid.clone();
                    }
                    self.wire.send_json(&ack);
                    self.node.book_changed();
                }
                Err(e) => self.refuse(&op.op, None, e.code(), &e.to_string(), rid.as_ref()),
            }
            return;
        }
        if op.op.trim() == crate::order::OP || op.op.trim() == crate::order::TAGS_OP {
            let store = self.node.auth.store();
            let applied = match op.op.trim() == crate::order::OP {
                true => crate::order::apply(store, &op).await,
                false => crate::order::apply_tags(store, &op).await,
            };
            match applied {
                Ok(()) => {
                    let mut ack = json!({ "t": "managed", "op": op.op, "ok": true });
                    if let Some(rid) = &rid {
                        ack["rid"] = rid.clone();
                    }
                    self.wire.send_json(&ack);
                    self.node.order_changed();
                }
                Err(e) => self.refuse(&op.op, None, e.code(), &e.to_string(), rid.as_ref()),
            }
            return;
        }
        if op.op == "pane.size"
            && op.mode.as_deref() == Some("release")
            && op.lease.is_none()
            && let Some(at) = op.at.as_deref()
            && !self.matched.contains_key(at)
            && self.taken.remove(at)
        {
            let mut ack = json!({ "t": "managed", "op": op.op, "ok": true, "was_held": false });
            if let Some(rid) = &rid {
                ack["rid"] = rid.clone();
            }
            self.wire.send_json(&ack);
            return;
        }
        // **A release is scoped to this view's own hold, and only this view's.** The panel's
        // release still lets go of whatever is standing — that is an operator asking by name —
        // but a terminal view turning matching off is answering for its own claim, and a viewer
        // that has already been displaced by a newer one must not take the newer one's hold down
        // with it on the way past.
        //
        // **A caller that named a lease has already answered that question**, and the answer is
        // about a hold this session may no longer be the one standing on. A hub sends one for
        // every lease it replaces, which is every re-claim of a pane a browser is already
        // holding — a window dragged, a banner closing — and re-scoping it to the lease that
        // *replaced* it let go of the hold thirty milliseconds after it was taken, left the pane
        // back at the geometry it was found at, and left the client believing it still held the
        // view's size and therefore never asking again.
        //
        // A `grow` is scoped the same way, because it is measured against what this socket's own
        // hold will put back and against what anybody else's is holding.
        if op.op == "pane.size"
            && matches!(op.mode.as_deref(), Some("release" | "grow"))
            && op.lease.is_none()
            && let Some(token) = op
                .at
                .as_deref()
                .and_then(|at| self.matched.get(at))
                .map(MatchLease::token)
        {
            op.lease = Some(token);
            raw["lease"] = json!(token);
        }

        let primary = self.node.primary();
        if crate::desk::about_the_desk(&op.op)
            && let Some(local) = op.at.as_deref().and_then(|at| primary.local_pane(at))
            && local.starts_with(kampr_native::PREFIX)
        {
            let host = primary
                .native
                .as_ref()
                .and_then(|native| crate::desk::host_pane(&self.node.sessions, native, &local));
            let Some(host) = host else {
                self.refuse(
                    &op.op,
                    op.at.as_deref(),
                    ErrorCode::BadRequest,
                    "this session is not on the desk",
                    rid.as_ref(),
                );
                return;
            };
            raw["at"] = json!(host);
            op.at = Some(host);
        }
        // Every session is its own herdr server, so an op is addressed at the session that owns
        // its target rather than at whichever socket the node happens to have started with.
        let target = op.at.as_deref().or(op.node.as_deref());
        let session = match target.and_then(|t| self.node.route(t)) {
            Some(session) => session,
            None if target.is_none() => self.node.primary(),
            None if !lanes::inline(&op.op) => {
                self.run_in_turn(op, raw, rid, None);
                return;
            }
            None => {
                self.manage_peer(target.unwrap_or_default(), &op, raw, rid).await;
                return;
            }
        };
        if let Some(done) = self.claude_hooks(&op, &session) {
            match done {
                Ok(()) => {
                    let mut ack = json!({ "t": "managed", "op": op.op, "ok": true });
                    if let Some(rid) = &rid {
                        ack["rid"] = rid.clone();
                    }
                    self.wire.send_json(&ack);
                }
                Err(why) => self.refuse(
                    &op.op,
                    op.at.as_deref(),
                    ErrorCode::BadRequest,
                    &why,
                    rid.as_ref(),
                ),
            }
            return;
        }
        // On the node that runs it, so a session made through a hub starts in that machine's home.
        if op.op == "muffit.create" && op.cwd.as_deref().is_none_or(str::is_empty) {
            op.cwd = Some(self.node.config.journal_home().display().to_string());
        }
        if !lanes::inline(&op.op) {
            self.run_in_turn(op, raw, rid, Some(session));
            return;
        }
        match managing::run(&self.node, &session, &self.device.name, &op).await {
            Ok(Ran { reply, mut ack, .. }) => {
                self.note_match(&op, &reply);
                if op.op == "pane.clear"
                    && let Some(local) = op.at.as_deref().and_then(|at| session.local_pane(at))
                {
                    session.registry.clear_history(&local);
                }
                if let Some(rid) = &rid {
                    ack["rid"] = rid.clone();
                }
                self.wire.send_json(&ack);
            }
            Err(e) => self.refuse(&op.op, op.at.as_deref(), e.code(), &e.to_string(), rid.as_ref()),
        }
    }

    /// Beside the loop: both look at paths, on this node or another, before anything is judged.
    fn copy(&self, op: ManageOp, raw: Value, rid: Option<Value>) {
        let (node, asker, wire) = (self.node.clone(), self.asker(), self.wire.clone());
        if op.op == crate::copy::OP {
            tokio::spawn(async move {
                match crate::copy::ask(&node, &asker, &op).await {
                    Ok(mut ack) => {
                        if let Some(rid) = rid {
                            ack["rid"] = rid;
                        }
                        wire.send_json(&ack);
                    }
                    Err(refusal) => agents::refuse_op(&node, &asker, &wire, &op, rid.as_ref(), refusal),
                }
            });
            return;
        }
        // It says what is at any path, which only a hub that has judged its own client may ask.
        if self.caller != Caller::Hub {
            let message = "file.stat is for a hub to ask a node";
            self.refuse(&op.op, None, ErrorCode::Unsupported, message, rid.as_ref());
            return;
        }
        let asked = op.clone();
        self.answer_later(
            op,
            rid,
            async move { crate::copy::looked(&node, &asked, raw).await },
        );
    }

    fn claude_hooks(
        &self,
        op: &ManageOp,
        session: &crate::sessions::SessionNode,
    ) -> Option<Result<(), String>> {
        let decline = match op.op.as_str() {
            "claude.hooks.install" => false,
            "claude.hooks.decline" => true,
            _ => return None,
        };
        if decline {
            return Some(self.node.hooks.decline());
        }
        let Some((at, local)) = op
            .at
            .as_deref()
            .and_then(|at| Some((at, session.local_pane(at)?)))
        else {
            return Some(Err("claude.hooks.install names the pane it is for in at".into()));
        };
        let Some(pane) = self.node.herd().pane(at).cloned() else {
            return Some(Err("no such pane".into()));
        };
        let project = convo::marker_of(&self.node.journals(), session, &local)
            .and_then(|m| m.cwd)
            .or_else(|| pane.cwd.map(std::path::PathBuf::from));
        Some(
            self.node
                .hooks
                .install(project.as_deref(), op.mode.as_deref().unwrap_or_default()),
        )
    }

    fn refuse(&self, op: &str, at: Option<&str>, code: ErrorCode, message: &str, rid: Option<&Value>) {
        refuse_on(&self.wire, op, at, code, message, rid);
    }

    /// A structural op against a pane on another host. Unlike input this one has an answer, so
    /// the hub waits for the peer's `managed` and hands it back — with the *caller's* correlation
    /// token, never the one the hub minted for its own bookkeeping.
    async fn manage_peer(&mut self, target: &str, op: &ManageOp, raw: Value, rid: Option<Value>) {
        // The same promise `hello` makes, kept for a peer that cannot: a phone growing a pane is a
        // default rather than a request, so a peer too old to grow one is a pane that is not held,
        // which is what the ack says.
        if op.op == "pane.size"
            && op.mode.as_deref() == Some("grow")
            && self.node.peers.can_grow(target) == Some(false)
        {
            let mut ack = json!({ "t": "managed", "op": op.op, "ok": true, "held": false });
            if let Some(rid) = rid {
                ack["rid"] = rid;
            }
            self.wire.send_json(&ack);
            return;
        }
        let mut reply = match managing::relayed(&self.node, target, raw).await {
            Ok(reply) => reply,
            Err((code, message)) => {
                self.refuse(&op.op, op.at.as_deref(), code, &message, rid.as_ref());
                return;
            }
        };
        match rid {
            Some(rid) => reply["rid"] = rid,
            None => {
                if let Some(object) = reply.as_object_mut() {
                    object.remove("rid");
                }
            }
        }
        if reply["ok"] == true {
            self.note_peer_match(target, op, &reply);
        }
        self.wire.send_json(&reply);
    }

    /// Takes ownership of a matched hold the node just took on this client's behalf, and gives one
    /// up when the client says it is done with the view.
    ///
    /// Keyed by the *global* pane id because that is what an `unwatch` and a `release` name; the
    /// local id inside the lease is what herdr and [`crate::holds::PaneHolds`] are keyed by.
    fn note_match(&mut self, op: &ManageOp, reply: &Value) {
        if op.op != "pane.size" {
            return;
        }
        let Some(at) = op.at.clone() else { return };
        match (reply["lease"].as_u64(), reply["pane_id"].as_str()) {
            (Some(token), Some(local))
                if local.starts_with(kampr_native::PREFIX)
                    && let Some(native) = self.node.primary().native.clone() =>
            {
                let lease = MatchLease::Native {
                    native,
                    local: local.to_string(),
                    token,
                };
                self.lease(at, lease);
            }
            (Some(token), Some(local)) => {
                let lease = MatchLease::Local {
                    node: self.node.clone(),
                    local: local.to_string(),
                    token,
                };
                self.lease(at, lease);
            }
            // A `release` this session's own lease answered for. Dropping it here rather than
            // before the op is what lets the ack say `was_held: true` honestly.
            //
            // **Only the lease the release named.** Forgetting one is letting go of it — that is
            // what `MatchLease`'s `Drop` is for — so forgetting a *newer* lease because a release
            // for the one it superseded went past is the same defect as honouring that release
            // would have been, one step further along.
            _ if let_go_by(op, reply) && self.named_our_lease(&at, op) => {
                self.matched.remove(&at);
            }
            _ => {}
        }
    }

    /// A hub's link is every viewer behind that hub, so a lease it replaces may be another
    /// viewer's, and only the hub knows whose.
    fn lease(&mut self, at: String, lease: MatchLease) {
        self.taken.remove(&at);
        let token = lease.token();
        let replaced = self.matched.insert(at.clone(), lease);
        if self.caller == Caller::Hub
            && let Some(old) = replaced.filter(|old| old.token() != token)
        {
            self.tell_lost(&at, old.token());
        }
    }

    fn lost(&mut self, lost: &Lost) {
        let Some(at) = self
            .matched
            .iter()
            .find(|(_, lease)| lease.ended_by(lost))
            .map(|(at, _)| at.clone())
        else {
            return;
        };
        if let Some(lease) = self.matched.remove(&at) {
            // A hub scopes every release it sends for a view, so the bare one it may still send
            // is an operator's at the panel, and that is meant.
            if self.caller == Caller::Client {
                self.taken.insert(at.clone());
            }
            self.tell_lost(&at, lease.token());
        }
    }

    fn tell_lost(&self, at: &str, lease: u64) {
        self.wire
            .send_json(&json!({ "t": "hold.lost", "pane": at, "lease": lease }));
    }

    fn named_our_lease(&self, at: &str, op: &ManageOp) -> bool {
        op.lease == self.matched.get(at).map(MatchLease::token)
    }

    fn note_peer_match(&mut self, target: &str, op: &ManageOp, reply: &Value) {
        if op.op != "pane.size" {
            return;
        }
        let Some(at) = op.at.clone() else { return };
        match reply["lease"].as_u64() {
            Some(token) => {
                let lease = MatchLease::Peer {
                    node: self.node.clone(),
                    target: target.to_string(),
                    global: at.clone(),
                    token,
                };
                self.lease(at, lease);
            }
            None if let_go_by(op, reply) && self.named_our_lease(&at, op) => {
                self.matched.remove(&at);
            }
            None => {}
        }
    }

    async fn caps(&self) {
        self.wire.send_json(&self.node.caps().await);
    }

    async fn done_read(&self, pane: &str, at: Option<String>) {
        if self.node.herd().pane(pane).is_none() {
            self.wire
                .error(ErrorCode::UnknownPane, "no such pane", Some(pane));
            return;
        }
        if at.as_ref().is_some_and(|at| at.len() > MAX_READ_AT_BYTES) {
            self.wire.error(
                ErrorCode::BadRequest,
                "a finish is named by a timestamp of at most 64 bytes",
                Some(pane),
            );
            return;
        }
        self.node.mark_read(pane, at).await;
    }

    /// Per-pane render preferences, kept per device so a phone and a desktop can disagree about
    /// zoom on the same pane. Read-only devices keep theirs too — refusing them here would cost a
    /// real feature and fix nothing, because the defect is the unbounded write, not the role.
    ///
    /// So both bounds are on the write itself: the pane has to be one this node actually serves,
    /// and the blob has to fit. Otherwise any device, of any role, fills the disk one arbitrary
    /// pane id at a time.
    async fn prefs(&self, value: &Value) {
        if let (Some(pane), Some(Value::Object(incoming))) = (value["pane"].as_str(), value.get("prefs")) {
            if self.node.herd().pane(pane).is_none() {
                self.wire
                    .error(ErrorCode::UnknownPane, "no such pane on this node", Some(pane));
                return;
            }
            let stored = self.stored_prefs().await;
            let mut merged = match &stored["panes"][pane] {
                Value::Object(existing) => existing.clone(),
                _ => serde_json::Map::new(),
            };
            // A write names the keys it is changing and nothing else — a client that sets zoom
            // must not thereby forget the view. `null` is how one key is cleared, since a merge
            // leaves no other way back.
            for (key, value) in incoming {
                match value {
                    Value::Null => {
                        merged.remove(key);
                    }
                    value => {
                        merged.insert(key.clone(), value.clone());
                    }
                }
            }
            let merged = Value::Object(merged);
            // The bound is on what is stored, not on what arrived: merging is what can grow it.
            if merged.to_string().len() > MAX_PREFS_BYTES {
                self.wire.error(
                    ErrorCode::BadRequest,
                    "preferences for one pane must fit in 2 KiB",
                    Some(pane),
                );
                return;
            }
            let _ = self
                .node
                .auth
                .store()
                .set_pane_prefs(&self.device.id, pane, &merged, kampr_auth::now())
                .await;
        }
        self.wire.send_json(&self.stored_prefs().await);
    }
}

fn audit_refused(
    node: &Node,
    device: &Device,
    peer: &str,
    verb: &str,
    pane: Option<&str>,
    code: ErrorCode,
    mut detail: Value,
) {
    detail["code"] = serde_json::to_value(code).expect("an error code serialises");
    node.auth.record_refusal(device, peer, verb, pane, detail);
}

/// A release, or a `grow` whose view no longer needs more than the pane has on its own — which the
/// node answers by letting this socket's hold go.
fn let_go_by(op: &ManageOp, reply: &Value) -> bool {
    match op.mode.as_deref() {
        Some("release") => true,
        Some("grow") => reply["was_held"] == json!(true),
        _ => false,
    }
}

/// The `managed` ack and the `error` frame that follows it, in the order the protocol names
/// them, with the caller's correlation token on the ack wherever there is one.
fn refuse_on(wire: &Wire, op: &str, at: Option<&str>, code: ErrorCode, message: &str, rid: Option<&Value>) {
    let mut ack = json!({ "t": "managed", "op": op, "ok": false,
                          "code": code, "message": message });
    if let Some(rid) = rid {
        ack["rid"] = rid.clone();
    }
    wire.send_json(&ack);
    wire.error(code, message, at);
}

const AUDITED_PATHS: usize = 50;

fn manage_detail(op: &ManageOp) -> Value {
    let mut detail = json!({ "op": op.op });
    let some = |paths: &[String]| json!(paths.iter().take(AUDITED_PATHS).collect::<Vec<_>>());
    let fields: [(&str, Value); 34] = [
        ("key", json!(op.key)),
        ("text", json!(op.text)),
        ("node", json!(op.node)),
        ("nodes", json!(op.nodes)),
        ("id", json!(op.id)),
        ("entry", json!(op.entry)),
        ("label", json!(op.label)),
        ("cwd", json!(op.cwd)),
        ("env", op.env.clone().unwrap_or(Value::Null)),
        ("direction", json!(op.direction)),
        ("mode", json!(op.mode)),
        ("kind", json!(op.kind)),
        ("name", json!(op.name)),
        ("args", json!(op.args)),
        ("branch", json!(op.branch)),
        ("base", json!(op.base)),
        ("path", json!(op.path)),
        ("cols", json!(op.cols)),
        ("rows", json!(op.rows)),
        (
            "workspace",
            json!(op.workspace.as_ref().map(|w| w.as_deref().unwrap_or("none"))),
        ),
        ("beside", json!(op.beside)),
        ("with", json!(op.with)),
        ("force", json!(op.force)),
        ("shell", json!(op.shell)),
        ("root", json!(op.root)),
        ("paths", op.paths.as_deref().map_or(Value::Null, some)),
        // Which files a patch was for; what it says is the repository's own.
        (
            "patched",
            op.patch
                .as_deref()
                .map_or(Value::Null, |p| some(&crate::git::patched(p))),
        ),
        ("to", json!(op.to)),
        ("reverse", json!(op.reverse)),
        ("message", json!(op.message)),
        ("amend", json!(op.amend)),
        ("create", json!(op.create)),
        ("title", json!(op.title)),
        ("draft", json!(op.draft)),
    ];
    for (key, value) in fields {
        if !value.is_null() {
            detail[key] = value;
        }
    }
    detail
}

fn wire_role(role: Role) -> kampr_core::wire::Role {
    match role {
        Role::Full => kampr_core::wire::Role::Full,
        Role::Readonly => kampr_core::wire::Role::Readonly,
        Role::Agent => kampr_core::wire::Role::Agent,
    }
}

fn hello(node: &Node, device: &Device, caller: Caller) -> Value {
    let hello = ServerMsg::Hello(kampr_core::wire::Hello {
        protocol: PROTOCOL,
        node_id: node.config.node_id.clone(),
        node_name: node.config.node_name.clone(),
        build: BUILD.to_string(),
        role: wire_role(device.role),
        caps: kampr_core::wire::Caps {
            // Reality, not intent. Push needs a secure context *and* a VAPID key, and a client
            // that trusts this to hide the control must never see it claimed where it cannot
            // work — `security.push` says whether the origin allows it, this says whether the
            // node can actually do it.
            push: node.push.available(),
            scrollback: true,
            // Both this and every pane's `has_conversation` are answered from the same adapter
            // registry, so a pane can never claim a conversation the node cannot serve.
            conversation: node.journals().serves_any(),
        },
    });
    let mut value = serde_json::to_value(hello).expect("hello serialises");
    // `manage` is not on the v1 `Caps` struct and `security` is not on `hello` at all; both are
    // additive, and unknown fields are ignored by construction.
    value["caps"]["manage"] = json!(true);
    // A client that knows about the mesh can show a per-node latency and a version skew; one that
    // does not ignores the field and sees a herd it cannot tell apart, which is still correct.
    value["caps"]["mesh"] = json!(node.config.mesh.accept);
    // **A search has an answer, so a client has to know whether one is coming.** Every other verb
    // on this wire is fire-and-forget, and an unknown `t` being ignored is exactly what makes it
    // safe. `find` is not: a client that sends one to a node with no verb for it waits for a frame
    // that will never arrive, and the phones this ships to update on their own schedule — a client
    // newer than the node it dials is the ordinary case, not the exotic one. So the affordance is
    // gated on this rather than on the client's own build.
    value["caps"]["find"] = json!(true);
    // The same promise for the transcript search, and a separate one: a node can be new enough to
    // answer `find` and too old to have heard of this, and a client that read one for the other
    // would offer a count it never gets. See [`ClientMsg::ConvoFind`].
    value["caps"]["convo.find"] = json!(true);
    // `pane.size`'s `grow`, which a phone sends by default: a node that predates it refuses it as
    // an unknown mode, and a refusal is a strip over a pane on a phone whose operator asked for
    // nothing.
    value["caps"]["pane.grow"] = json!(true);
    // A hub reads this to decide whether it may relay a reflowed watch as a view of its own
    // (`<pane>~<cols>`), which an older node would answer as an unknown pane.
    value["caps"]["reflow"] = json!(true);
    // Read by a client and by a hub alike: without it a file goes as the one `paste` frame.
    value["caps"]["paste.chunk"] = json!(true);
    value["caps"]["herd.order"] = json!(true);
    value["caps"]["herd.tags"] = json!(true);
    value["caps"][crate::prs::LIST] = json!(true);
    value["caps"][crate::prs::ONE] = json!(true);
    value["caps"][crate::auto::CAP] = json!(true);
    if node.primary().muffit.is_some() {
        value["caps"]["muffit"] = json!(true);
    }
    if node.primary().docker.is_some() {
        value["caps"]["docker"] = json!(true);
    }
    // Answered whether or not this node has a Docker of its own: a hub relays it to the peer that
    // does. Without it a reader asks `docker.detail` every few seconds instead.
    value["caps"]["docker.watch"] = json!(true);
    if caller == Caller::Client {
        value["caps"]["notices"] = json!(true);
        value["caps"][crate::prs::WATCH] = json!(true);
        value["caps"]["herd.visits"] = json!(device.role != Role::Agent);
    }
    // A hub reads this to decide whether it may keep an `att` on a block it relays. It is said
    // only to a hub because `att.fetch` is answered only for one: a browser has the HTTP route,
    // and the point of that route is that bytes never share a queue with terminal frames.
    if caller == Caller::Hub {
        value["caps"]["attachments"] = json!(true);
        value["caps"]["upload"] = json!(true);
    }
    // To a hub: this node answers `fwd.open`. To a client: this node mints forward URLs.
    if caller == Caller::Hub || node.forwards.domain().is_some() {
        value["caps"]["forward"] = json!(true);
    }
    let tier = node.auth.tier();
    // A browser needs the application server key before it may call `pushManager.subscribe`, and
    // it is a public value — sending it with `hello` saves a round trip on the one path where a
    // round trip is most likely to be interrupted.
    if let Some(key) = node.push.public_key() {
        value["push"] = json!({ "key": key });
    }
    value["security"] = json!({
        "tier": tier.tier,
        "origin": tier.origin,
        "encrypted": tier.secure_context,
        "unencrypted_banner": !tier.secure_context,
        "passkeys": tier.passkeys,
        "push": tier.push,
        "installable": tier.installable,
        "unlocks": tier.locked(),
    });
    value["device"] = json!({
        "id": device.id,
        "name": device.name,
        "expires_at": device.expires_at,
    });
    value
}

/// A herd outage has to be *visible*: without this a client watching a pane through a herdr that
/// died just froze, with `online` still true and no error at all (probe #70).
async fn herd_updates(
    mut rx: tokio::sync::watch::Receiver<Arc<crate::herd::HerdModel>>,
    mut last: Arc<crate::herd::HerdModel>,
    wire: Arc<Wire>,
) {
    loop {
        if rx.changed().await.is_err() {
            return;
        }
        let current = rx.borrow_and_update().clone();
        for (id, reach) in current.reachability_changes(&last) {
            let name = current.node(&id).map_or(id.as_str(), |n| n.name.as_str());
            let sent = match reach {
                // The protocol's own recovery rule: a reconnect re-sends the whole herd, so a
                // client that gave up on patches lands back on solid ground.
                Reach::Back => wire.send(&current.message()),
                Reach::HerdrDown => wire.node_error(
                    ErrorCode::HerdrUnavailable,
                    &current
                        .node(&id)
                        .and_then(|n| n.detail.clone())
                        .unwrap_or_else(|| format!("{name} is not reachable")),
                    &id,
                ),
                Reach::Offline => wire.node_error(ErrorCode::NodeOffline, &format!("{name} is offline"), &id),
            };
            if !sent {
                return;
            }
        }
        if let Some(patch) = current.diff(&last)
            && !wire.send(&patch)
        {
            return;
        }
        last = current;
    }
}

fn pane_fault(herd: &crate::herd::HerdModel, pane: &str) -> Option<String> {
    herd.pane(pane).and_then(|p| p.detail.clone())
}

/// A write that failed while the session is down is the herd being unreachable, not a bad pane.
fn offline_code(session: &crate::sessions::SessionNode, local: &str) -> ErrorCode {
    match failure_code(local) {
        ErrorCode::HerdrUnavailable if !session.online() => ErrorCode::NodeOffline,
        code => code,
    }
}

/// A pane with no herdr behind it, only its keeper.
fn failure_code(local: &str) -> ErrorCode {
    match crate::conversations::session_pane(local) {
        true => ErrorCode::SessionUnavailable,
        false => ErrorCode::HerdrUnavailable,
    }
}

struct AttachmentCtx {
    node: Arc<Node>,
    outbox: Arc<Outbox>,
    rid: u64,
    pane: String,
    id: String,
    /// Set when the id named a path rather than a record, and already gated on the hub's role by
    /// the session that decoded it.
    path_form: Option<kampr_journal::Source>,
    span: Option<kampr_mesh::Span>,
    window: u32,
    granted: mpsc::Receiver<u32>,
}

/// One attachment, chunked towards a hub at the rate the hub asks for it.
///
/// **A record keeps the transcript's own ceiling.** `attach::fetch` reads the decoded length off
/// the record's base64 and refuses past 8 MiB *before* decoding, so a record claiming a gigabyte
/// costs a comparison here exactly as it does on the local HTTP route. **A file or a zip is never
/// held at all**: its body is read a chunk at a time, and only when the hub has granted credit
/// for it — so what this pump holds is one chunk, plus the read-ahead a zip keeps, whatever the
/// file's size.
///
/// **Chunks go down the bulk lane and everything else does not.** A frame enqueued while this is
/// running overtakes every chunk already queued, so a pane on this link repaints during a transfer
/// rather than after it. `att.end` rides the same lane as the chunks, or it would arrive first —
/// and so does an `att.error` that ends a body part way, so the hub cannot mistake a zip that
/// stopped for one that finished.
async fn pump_attachment(ctx: AttachmentCtx) {
    let AttachmentCtx {
        node,
        outbox,
        rid,
        pane,
        id,
        path_form,
        span,
        window,
        mut granted,
    } = ctx;
    let refuse = |code: &str| {
        outbox.push(Frame::plain(
            json!({ "t": "att.error", "rid": rid, "code": code }).to_string(),
        ));
    };
    // The same file reads the local route makes, on the same blocking pool and for the same
    // reason: a miss walks every project directory and reads both ends of up to 64 transcripts.
    let read = tokio::task::spawn_blocking({
        let node = node.clone();
        move || {
            // A path has no transcript behind it, so the lookup that resolves one is skipped
            // rather than made and ignored — a pane with no agent on it can still serve a file.
            if let Some(source) = path_form {
                return crate::attach::open_path_form(
                    node.sessions.git(),
                    &source,
                    &node.config.journal_home(),
                    span,
                );
            }
            match kampr_journal::Source::decode(&id) {
                Ok(kampr_journal::Source::Graphic(image)) => {
                    return crate::attach::open_graphic(&node, &pane, image, false);
                }
                Ok(kampr_journal::Source::Original(image)) => {
                    return crate::attach::open_graphic(&node, &pane, image, true);
                }
                _ => {}
            }
            let transcript =
                crate::http::transcript_of(&node, &pane).ok_or(crate::served::Refused::Missing)?;
            Ok(crate::served::Served::whole(kampr_journal::attach::fetch(
                &node.journals(),
                &id,
                &transcript,
            )?))
        }
    })
    .await;
    let mut served = match read {
        Ok(Ok(served)) => served,
        Ok(Err(crate::served::Refused::TooLarge(bytes))) => {
            debug!(rid, bytes, "refusing a relayed attachment past the ceiling");
            return refuse("too_large");
        }
        Ok(Err(crate::served::Refused::Unsatisfiable(total))) => {
            outbox.push(Frame::plain(
                json!({ "t": "att.error", "rid": rid, "code": "unsatisfiable", "total": total }).to_string(),
            ));
            return;
        }
        // Every other refusal is one answer here for the same reason it is one answer over HTTP:
        // an escape, a stale id and an id for somebody else's transcript are the same sentence.
        Ok(Err(crate::served::Refused::Missing)) | Err(_) => {
            debug!(rid, "refusing a relayed attachment");
            return refuse("not_found");
        }
    };

    let mut open = json!({
        "t": "att.open", "rid": rid, "bytes": served.length, "kind": served.kind,
    });
    if let Some(mime) = &served.mime {
        open["mime"] = json!(mime);
    }
    if let Some(name) = &served.name {
        open["name"] = json!(name);
    }
    if let Some(slice) = served.slice {
        open["total"] = json!(slice.total);
    }
    if let Some((cols, rows)) = served.cells {
        open["cells"] = json!([cols, rows]);
    }
    if !outbox.push(Frame::plain(open.to_string())) {
        return;
    }
    let mut credit = window;
    let mut seq = 0u64;
    loop {
        while credit == 0 {
            // `None` is the hub cancelling or the session ending. Either way nobody wants the
            // rest of these bytes.
            let Some(more) = granted.recv().await else { return };
            credit += more;
        }
        let frame = match futures_util::StreamExt::next(&mut served.body).await {
            None => json!({ "t": "att.end", "rid": rid }),
            Some(Err(e)) => {
                debug!(rid, error = %e, "a relayed attachment stopped part way");
                crate::copy::stopped(rid, crate::copy::fault_in(&e))
            }
            Some(Ok(chunk)) => {
                credit -= 1;
                seq += 1;
                json!({
                    "t": "att.chunk", "rid": rid, "seq": seq - 1,
                    "b64": base64::engine::general_purpose::STANDARD.encode(&chunk),
                })
            }
        };
        let last = frame["t"] != "att.chunk";
        if !outbox.push_bulk(Frame::plain(frame.to_string())) || last {
            return;
        }
    }
}

/// Everything one pane's stream needs, and nothing else — so the pump can be driven in a test
/// against a fake provider rather than only against a live herd.
pub struct PaneStreamCtx {
    pub registry: Arc<kampr_core::PaneRegistry>,
    pub screen: pending::Screen,
    pub herd: tokio::sync::watch::Receiver<Arc<crate::herd::HerdModel>>,
    pub wire: Arc<Wire>,
    pub global: String,
    pub local: String,
    pub scrollback: bool,
    /// The width a reflowed view was asked for, if one was.
    pub reflow: Option<u16>,
    pub changes: kampr_core::push::PaneChanges,
    pub hooks: Arc<crate::hooks::Hooks>,
}

/// One pane's stream for one client.
///
/// The backpressure rule lives here: before encoding an update, the pump asks whether the client
/// is keeping up. If it is not, this pane's queued grid frames are dropped and the pane rejoins at
/// a fresh `grid.reset` — never a queue of patches the client can never drain. Re-joining also
/// clears the registry's own broadcast backlog, so the two bounds do not fight each other.
pub async fn pump_pane(ctx: PaneStreamCtx) {
    let PaneStreamCtx {
        registry,
        screen,
        mut herd,
        wire,
        global,
        local,
        scrollback,
        reflow,
        changes,
        hooks,
    } = ctx;
    // A reflowed view is followed only while one can be served; otherwise this socket follows the
    // pane's own grid, which every other surface (pending, the composer) reads, and is told why.
    let mut mode = reflow.map(|_| registry.reflow(&local));
    let key = |mode: Option<kampr_core::Reflow>| match (reflow, mode) {
        (Some(cols), Some(kampr_core::Reflow::On)) => kampr_core::view_key(&local, cols),
        _ => local.clone(),
    };
    let mut following = key(mode);
    let mut watcher = match registry.watch(&following).await {
        Ok(w) => w,
        Err(e) => {
            wire.error(failure_code(&local), &e.to_string(), Some(&global));
            return;
        }
    };
    if watcher.is_ready() && !wire.send_view(&global, watcher.initial(), mode) {
        return;
    }
    let mut screen_moved = changes.screen;
    let mut recheck = tokio::time::interval(match screen_moved {
        Some(_) => REFLOW_BACKSTOP,
        None => REFLOW_RECHECK,
    });
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut status_moved = changes.status;
    let mut frames = registry.frames(&following);

    // A pane that cannot be streamed carries its reason in the herd, and the herd is state rather
    // than news: a client joining a pane that has been unstreamable for a week would otherwise be
    // handed the state with nothing saying it had arrived. So the state is read once here and the
    // transitions are announced below, which is exactly how an outage is already told.
    // A hub watches a view as a pane of its own, `<pane>~<cols>`, and is answered under that id;
    // the herd knows the pane.
    let herd_pane = kampr_core::split_view(&global).0.to_string();
    let mut fault = pane_fault(&herd.borrow(), &herd_pane);
    if let Some(detail) = &fault
        && !wire.error(ErrorCode::StreamUnavailable, detail, Some(&global))
    {
        return;
    }

    // **The state a watcher arrives into, not only the changes after it.** `blocked` used to start
    // `false` and the strip was published only on a *transition*, so opening a pane that was
    // already blocked showed nothing at all until the next one — and a dialog standing still
    // produces no provider revisions, so that wait was bounded by the herd's reconcile sweep at
    // thirty seconds. The operator's phone exists to answer blocked agents; it cannot be the last
    // thing to hear that one is. This is the same reading the fault above already does, and for
    // the same reason: the herd is state, and a client joining is arriving at it.
    let mut blocked = asks_on_screen(&herd.borrow(), &herd_pane);
    // The harness the pane is running, read once: it decides how a question is spelled and how an
    // answer is pressed, and a pane cannot change harness without the pane itself changing.
    let harness = herd.borrow().pane(&herd_pane).and_then(|p| p.agent.clone());
    // A pane can be reported blocked before its dialog has finished painting, and the question is
    // read off the screen (probe #42). Latching on the first read would leave a blocked agent with
    // no prompt strip at all until its status happened to change again, so an unproductive read is
    // retried for a short while rather than accepted.
    let mut asking = 0u32;
    // What this socket has been told, so a re-read that finds the same dialog costs no frame.
    let mut asked: Option<pending::Pending> = None;
    let mut ask = tokio::time::interval(PENDING_RETRY);
    ask.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut hook_moved = hooks.subscribe();
    // What a hook has asked on this pane, as last published here. While it stands the screen is
    // not read for a question at all.
    let mut hooked_ask = hooks.question(&herd_pane);
    let mut grace: Option<tokio::time::Instant> = None;
    if let Some(asked) = &hooked_ask {
        if !wire.send(&crate::hooks::pending(&global, Some(asked.clone()))) {
            return;
        }
    } else if blocked {
        asking = PENDING_ATTEMPTS;
        // Exactly one screen read, and only for a pane herdr already calls blocked. An unblocked
        // pane costs nothing here: `send_pending` finds nothing, matches what this socket has
        // been told, and sends no frame — so this does not add a read or a frame per watch, and
        // #448's `multi` re-arm is left exactly as it was.
        match send_pending(
            &screen,
            &wire,
            &global,
            &local,
            harness.as_deref(),
            true,
            &mut asked,
        )
        .await
        {
            None => return,
            Some(published) => asking = keep_asking(published, asking),
        }
    }
    // A question that went while this client was not watching was never taken back.
    if wire.asked(&global)
        && hooked_ask.is_none()
        && asked.is_none()
        && !asks_in_conversation(&herd.borrow(), &herd_pane)
        && !wire.send(&pending::frame(&global, None, PendingSource::Screen))
    {
        return;
    }
    // The ring's own signal, so this socket is told when there is history to send instead of
    // asking herdr for it again on a timer. A pane with no accumulator behind it has none, and
    // nothing on a quiet pane ever fires: the old timer rendered the whole ring every three
    // seconds per socket whether or not a row had been added to it.
    let mut history_moved = registry.scrollback_changes(&following);
    // Armed, because the pane may already have a ring: a client joining a pane that has scrolled
    // is arriving at history, and there is no change coming to tell it so.
    let mut history_due = scrollback;
    let mut history_at = tokio::time::Instant::now();
    let mut sent_rows = 0u32;
    let mut sent_era = 0u32;
    // Each grid this socket switches to is a different run of rows: its era is told apart from the
    // last one's even where both rings would call theirs zero.
    let mut switches = 0u32;

    loop {
        let now = reflow.map(|_| registry.reflow(&local));
        if now != mode {
            mode = now;
            following = key(mode);
            watcher = match registry.watch(&following).await {
                Ok(w) => w,
                Err(e) => {
                    wire.error(failure_code(&local), &e.to_string(), Some(&global));
                    return;
                }
            };
            switches = switches.wrapping_add(1);
            sent_rows = 0;
            frames = registry.frames(&following);
            history_moved = registry.scrollback_changes(&following);
            history_due = scrollback;
            if watcher.is_ready() && !wire.send_view(&global, watcher.initial(), mode) {
                return;
            }
        }
        tokio::select! {
            update = watcher.recv() => {
                // **Never a bare `return`.** This is the one place the node learns that a pane's
                // frames have stopped for a reason that is not the socket going away, and for as
                // long as it was silent the pane sat frozen on an old screen while its own
                // conversation kept answering over the same healthy connection — the whole of the
                // browser report behind #268. The pane is dropped either way; saying so is what
                // separates it from a pane nobody is typing in.
                let Ok(update) = update else {
                    wire.error(
                        ErrorCode::StreamUnavailable,
                        "this pane's frames stopped arriving; reopen it to restart the stream",
                        Some(&global),
                    );
                    return;
                };
                if wire.outbox().congested() {
                    let dropped = wire.outbox().purge_pane(&global);
                    debug!(pane = %global, dropped, "client is behind; resetting instead of buffering");
                    match registry.watch(&following).await {
                        Ok(fresh) => watcher = fresh,
                        Err(_) => return,
                    }
                    if !wire.send_view(&global, watcher.initial(), mode) {
                        return;
                    }
                    continue;
                }
                if !wire.send_view(&global, &update, mode) {
                    return;
                }
            }
            _ = recheck.tick(), if reflow.is_some() => {}
            _ = crate::wake::pulsed(&mut screen_moved), if reflow.is_some() => {}
            _ = crate::wake::either(&mut frames, &mut status_moved), if asking > 0 && hooked_ask.is_none() && grace.is_none() => {
                let shown = registry
                    .screen(&following)
                    .and_then(|s| screen.detect(harness.as_deref(), &s.rows.join("\n")));
                if shown.is_some() && shown != asked {
                    match send_pending(&screen, &wire, &global, &local, harness.as_deref(), true, &mut asked).await {
                        None => return,
                        Some(published) => asking = keep_asking(published, asking),
                    }
                }
            }
            _ = ask.tick(), if asking > 0 && hooked_ask.is_none() && grace.is_none() => {
                asking -= 1;
                match send_pending(&screen, &wire, &global, &local, harness.as_deref(), true, &mut asked).await {
                    None => return,
                    Some(published) => asking = keep_asking(published, asking),
                }
            }
            // Two arms rather than one, and the split is what keeps the wake cancel-safe: the
            // first only *records* that the ring moved, so losing the race to another branch
            // cannot lose the news with it.
            _ = ring_moved(&mut history_moved), if scrollback && !history_due => {
                history_due = true;
            }
            _ = tokio::time::sleep_until(history_at), if scrollback && history_due => {
                history_due = false;
                match send_history(&registry, &wire, &global, &following, switches, &mut sent_rows, &mut sent_era)
                    .await
                {
                    None => return,
                    // The floor is spent only on a frame that actually went. A render that
                    // found nothing new — the arm this loop starts with, before the ring has
                    // anything in it — must not push the first real one three seconds out.
                    Some(sent) => {
                        if sent {
                            history_at = tokio::time::Instant::now() + SCROLLBACK_FLOOR;
                        }
                    }
                }
            }
            _ = tokio::time::sleep_until(grace.unwrap_or_else(tokio::time::Instant::now)), if grace.is_some() => {
                grace = None;
                if hooked_ask.is_none() {
                    match send_pending(&screen, &wire, &global, &local, harness.as_deref(), true, &mut asked).await {
                        None => return,
                        Some(published) => asking = keep_asking(published, asking),
                    }
                }
            }
            moved = hook_moved.changed() => {
                if moved.is_err() {
                    return;
                }
                let now = hooks.question(&herd_pane);
                if now != hooked_ask {
                    if !wire.send(&crate::hooks::pending(&global, now.clone())) {
                        return;
                    }
                    // A dialog can outlive its hook — Claude's timeout, a killed hook — and is then
                    // the screen's again. One the node itself answered is still drawn until Claude
                    // repaints, and the pane still blocked until its status catches up, so reading
                    // it would put an answered question back on every client.
                    let answered = hooked_ask
                        .as_ref()
                        .and_then(|asked| asked.id.as_deref())
                        .is_some_and(|id| hooks.decided(&herd_pane, id));
                    asking = match now.is_none() && blocked && !answered {
                        true => {
                            ask.reset();
                            PENDING_ATTEMPTS
                        }
                        false => 0,
                    };
                    hooked_ask = now;
                    asked = None;
                    grace = None;
                }
            }
            changed = herd.changed() => {
                if changed.is_err() {
                    return;
                }
                let (now_blocked, conversed, detail) = {
                    let model = herd.borrow_and_update();
                    (
                        asks_on_screen(&model, &herd_pane),
                        asks_in_conversation(&model, &herd_pane),
                        pane_fault(&model, &herd_pane),
                    )
                };
                if detail != fault {
                    fault = detail;
                    // Recovery says nothing: the herd entry clearing is what takes the notice
                    // down, and an `error` frame has no form that means "never mind".
                    if let Some(detail) = &fault
                        && !wire.error(ErrorCode::StreamUnavailable, detail, Some(&global))
                    {
                        return;
                    }
                }
                // The conversation that took the pane over publishes its own standing ask, so the
                // screen's is forgotten rather than cleared over the top of it.
                if conversed {
                    blocked = false;
                    asking = 0;
                    grace = None;
                    asked = None;
                    continue;
                }
                if now_blocked != blocked {
                    blocked = now_blocked;
                    asking = if blocked { PENDING_ATTEMPTS } else { 0 };
                    grace = None;
                    if hooked_ask.is_some() {
                        asking = 0;
                        continue;
                    }
                    // The hook's question arrives before the pane reports blocked (#623), so a
                    // hooked pane's screen is read only once it has had the chance to.
                    if blocked && hooks.hooked(&herd_pane) {
                        grace = Some(tokio::time::Instant::now() + HOOK_GRACE);
                        continue;
                    }
                    match send_pending(&screen, &wire, &global, &local, harness.as_deref(), blocked, &mut asked).await {
                        None => return,
                        Some(published) => asking = keep_asking(published, asking),
                    }
                }
            }
        }
    }
}

/// Waits for the pane's history ring to move.
///
/// **Never returns for a pane that has no ring behind it, and never again once the accumulator
/// has gone.** A `select!` arm that answered immediately would spin this loop for the life of the
/// stream, which is the shape a closed `watch` already produced once here (`state.rs`'s `moved`).
async fn ring_moved(rx: &mut Option<tokio::sync::watch::Receiver<u64>>) {
    if let Some(rx) = rx.as_mut()
        && rx.changed().await.is_ok()
    {
        return;
    }
    *rx = None;
    std::future::pending().await
}

/// `None` if the socket is gone; otherwise whether a frame actually went.
async fn send_history(
    registry: &kampr_core::PaneRegistry,
    wire: &Wire,
    global: &str,
    local: &str,
    switches: u32,
    sent_rows: &mut u32,
    sent_era: &mut u32,
) -> Option<bool> {
    // The tail this socket has not had yet, trimmed by the ring rather than here — which is what
    // keeps the cost of a send proportional to what the pane just produced.
    //
    // **A new era is news even when the indices say nothing happened.** The ring a harness
    // superseded ends exactly where the rows it dropped ended, so `end` does not move and this
    // socket would be told nothing at all — and the refill that follows lands on the same index
    // again, which is what made the client count the shell era as output the pane had just
    // produced (probe #498). `render_since` answers a restart with the whole ring for that reason:
    // what this socket holds is not this era's, so a tail would leave it holding the era before it
    // underneath the rows it was just sent.
    let ring_era = sent_era.wrapping_sub(switches << 16);
    let Ok(Some(mut doc)) = registry.scrollback_since(local, *sent_rows, ring_era).await else {
        return Some(false);
    };
    doc.era = doc.era.wrapping_add(switches << 16);
    // `total_rows` is a depth, so the ring ends here; `sent_rows` is the same index, one message
    // ago.
    let end = doc.from_top + doc.total_rows;
    if doc.era == *sent_era && end == *sent_rows {
        return Some(false);
    }
    *sent_rows = end;
    *sent_era = doc.era;
    wire.send_scrollback(global, &doc).then_some(true)
}

/// How many more times to re-read the screen, after one attempt at publishing a prompt.
///
/// **A dialog on the screen is re-read for as long as it stands, whatever kind it is.** The bound
/// is for the other case entirely: a pane herdr calls blocked whose screen holds nothing this node
/// can parse costs a handful of reads rather than one every half second for as long as it sits
/// there.
///
/// It used to hold only for a multiple-answer dialog, where every press is a tick (#421) and the
/// checkboxes move under the operator. That was too narrow by exactly one shape, and it is the
/// shape the operator hit: **one `AskUserQuestion` can carry several questions, and answering one
/// does not unblock the pane** — the harness paints the next question in place of the first and
/// goes on waiting. No status edge, no provider revision, and nothing written down until the
/// request is answered (#42), so a strip that latched on the first reading stayed on a question
/// that had already been answered, offering presses that answered whatever was really on screen
/// ([#492](#)).
///
/// The re-read is free to the wire — [`send_pending`] compares against what this socket was last
/// told and sends nothing when the screen has not moved — and it is **not** free to herdr: a
/// blocked pane with a watcher costs one `pane.read` every [`PENDING_RETRY`] for as long as the
/// dialog stands, where a single-answer one used to cost one read in total. That is the price of
/// noticing the next question, it is what a multiple-answer dialog has always cost, and it ends
/// when the pane stops being blocked. A slower cadence once a dialog has been published would buy
/// most of it back and has not been needed.
fn keep_asking(published: bool, asking: u32) -> u32 {
    match published {
        true => PENDING_ATTEMPTS,
        false => asking,
    }
}

/// The words of an input that is a message and not keys.
pub(crate) fn whole(input: &Input) -> Option<String> {
    use kampr_core::conversation::composer::{Line, Step};
    let text = match input {
        Input::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Input::Paste(text) => text.clone(),
        Input::Keys(_) => return None,
    };
    let mut line = Line::default();
    let steps = line.feed(&(text.replace("\r\n", "\n").replace('\r', "\n") + "\r"));
    steps.into_iter().find_map(|step| match step {
        Step::Submit(text) => Some(text),
        Step::Interrupt => None,
    })
}

/// A muffit session's daemon says what it waits on, and the conversation publishes that. Its TUI's
/// screen is never read for it: whatever numbered list the turn printed would go out as the ask.
fn asks_in_conversation(model: &crate::herd::HerdModel, pane: &str) -> bool {
    model
        .pane(pane)
        .is_some_and(|p| p.agent.as_deref() == Some(kampr_muffit::AGENT))
}

fn asks_on_screen(model: &crate::herd::HerdModel, pane: &str) -> bool {
    !asks_in_conversation(model, pane)
        && model.pane(pane).map(|p| p.agent_status) == Some(kampr_core::provider::AgentStatus::Blocked)
}

/// Claude publishes nothing about a pending request until after it is answered (probe #42), so
/// the question comes off the screen and `source` says so. A cleared prompt is the same message
/// with no question, which is the only way a client can tell the strip to go away.
///
/// `None` means the socket is gone. `Some(published)` says whether a prompt actually went out —
/// a blocked pane whose screen has no readable dialog yet publishes nothing and is asked again.
///
/// `last` is what this socket has already been told, and it is what makes a **re-read** free to
/// the wire: a question whose screen has not moved sends nothing. That matters for exactly one
/// shape. A single-answer dialog never changes — the next press closes it — but a multiple-answer
/// one changes on **every press**, because a press is a tick (#421), and a client drawing the
/// checkboxes off the first reading would show the same two ticked for as long as the dialog stood
/// however many times the operator pressed.
async fn send_pending(
    screen: &pending::Screen,
    wire: &Wire,
    global: &str,
    local: &str,
    agent: Option<&str>,
    blocked: bool,
    last: &mut Option<pending::Pending>,
) -> Option<bool> {
    let found = match blocked {
        true => pending::read(screen, local, agent).await,
        false => None,
    };
    if blocked && found.is_none() {
        return Some(false);
    }
    if found == *last {
        return Some(found.is_some());
    }
    *last = found.clone();
    let sent = wire.send(&pending::frame(global, found, PendingSource::Screen));
    sent.then_some(true)
}

/// A line with the pictures pasted into it taken out, for a source that takes them as themselves.
fn lifted(state_dir: &std::path::Path, line: &str) -> (String, Vec<kampr_core::conversation::Image>) {
    let (text, images) = crate::paste::lift_images(state_dir, line);
    let images = images
        .into_iter()
        .map(|image| kampr_core::conversation::Image {
            mime: image.mime,
            data: image.data,
        })
        .collect();
    (text, images)
}

/// A headless Claude pane answers through its conversation, not a terminal keystroke. A muffit
/// session pane is also terminal-less, so the Claude pane id is the discriminator.
fn headless_claude(session: &crate::sessions::SessionNode, local: &str) -> bool {
    session.conversation(local).is_some_and(|c| !c.terminal)
        && kampr_claude::provider::session_of(local).is_some()
}

/// What the node sends after the answer key, per harness — the wire says the node decides and a
/// client sends only the key it was offered.
///
/// Claude selects on the bare digit: verified live twice on 2.1.237, against its trust prompt and
/// against a real Bash permission prompt whose own footer reads "Enter to confirm". Codex holds at
/// "Press enter to confirm" until it gets one (probe #43). A harness nobody has probed gets
/// nothing rather than a guess.
const SUBMIT_KEYS: &[(&str, &str)] = &[("codex", "\r")];

/// What moves and commits a cursor-driven dialog. Measured on omp 18.1.10 against both of the
/// dialogs it blocks on — a tool approval and the `ask` tool ([#487](#)): a digit leaves either of
/// them standing, `↓`/`↑` move the `❯`, and Enter commits the row it is on.
const DOWN: &str = "\u{1b}[B";
const UP: &str = "\u{1b}[A";
const COMMIT: &str = "\r";

/// What ticks a box on a question that takes several answers, where Enter would answer it.
const TOGGLE: &str = " ";

/// The arrows that reach `key` from where the cursor is, and the press that acts on it.
///
/// **A press means different things on the two shapes, and the screen says which.** On a question
/// that takes one answer the cursor is moved onto the row and Enter commits it; on one that takes
/// several, Enter is *next question* and `Space` is the tick — omp's own footer reads
/// `Space toggle · Enter next` ([#494](#)). Pressing Enter on a checkbox row would answer the
/// whole question with nothing ticked.
fn cursor_moves(found: &pending::Pending, key: &str) -> Option<Vec<String>> {
    let wanted = found.options.iter().position(|o| o.key == key)?;
    let cursor = found.cursor?;
    let step = if wanted >= cursor { DOWN } else { UP };
    let mut keys = vec![step.to_string(); wanted.abs_diff(cursor)];
    keys.push(
        match found.multi {
            true => TOGGLE,
            false => COMMIT,
        }
        .to_string(),
    );
    Some(keys)
}

/// What commits a question that takes **several** answers, per harness.
///
/// Measured on Claude 2.1.258 (#421) and on nothing else. Two digits ticked two boxes and the tool
/// did not complete; `\r` toggled the focused row instead of submitting and it still did not; the
/// dialog draws `\u{2190}  \u{2610} Test suites  \u{2714} Submit  \u{2192}` above the question, and right-arrow then
/// Enter completed it with the ticked answers. A harness with no row here has not been probed, and
/// is refused rather than sent a guess into a live dialog.
const COMMIT_KEYS: &[(&str, &[&str])] = &[
    ("claude", &["\u{1b}[C", "\r"]),
    // omp's footer says it outright — `Space toggle · Enter next` — and Enter measured as exactly
    // that: it closed the ticked question and drew the *next* one in the same box, which on the
    // last question is the whole ask completing ([#494](#)). So the same key both commits what is
    // ticked and moves the operator on, which is what a person at the desk presses.
    ("omp", &["\r"]),
];

fn commit_keys(agent: Option<&str>) -> Option<&'static [&'static str]> {
    let agent = agent?;
    COMMIT_KEYS
        .iter()
        .find(|(harness, _)| *harness == agent)
        .map(|(_, keys)| *keys)
}

fn numbered_keys(agent: Option<&str>, key: &str) -> Vec<String> {
    let mut keys = vec![key.to_string()];
    keys.extend(submit_key(agent).map(str::to_string));
    keys
}

fn submit_key(agent: Option<&str>) -> Option<&'static str> {
    let agent = agent?;
    SUBMIT_KEYS
        .iter()
        .find(|(harness, _)| *harness == agent)
        .map(|(_, key)| *key)
}

#[cfg(test)]
mod dialog_tests {
    use super::*;

    fn dialog(name: &str) -> pending::Pending {
        let text =
            std::fs::read_to_string(format!("tests/fixtures/dialogs/{name}.txt")).expect("a captured dialog");
        pending::detect_marked(&text).expect("a dialog")
    }

    /// **The client presses the key it was offered and the node does the walking.** On a harness
    /// that answers by moving a cursor there is no key to press, so the wire carries the same
    /// `1`/`2` an installed phone already draws and this turns it into the moves that reach it —
    /// counted from where the cursor is at the moment of the press, not from where a frame said it
    /// was.
    #[test]
    fn an_answer_on_a_cursor_dialog_is_the_moves_that_reach_it() {
        let approval = dialog("omp-approval");
        assert_eq!(cursor_moves(&approval, "1"), Some(vec![COMMIT.to_string()]));
        assert_eq!(
            cursor_moves(&approval, "2"),
            Some(vec![DOWN.to_string(), COMMIT.to_string()])
        );

        // The same dialog with the cursor already moved down: the answer above it now walks back
        // up, and the one under the cursor is a bare Enter.
        let moved = dialog("omp-approval-moved");
        assert_eq!(
            cursor_moves(&moved, "1"),
            Some(vec![UP.to_string(), COMMIT.to_string()])
        );
        assert_eq!(cursor_moves(&moved, "2"), Some(vec![COMMIT.to_string()]));

        // Three options, and the last is two moves away.
        assert_eq!(
            cursor_moves(&dialog("omp-ask"), "3"),
            Some(vec![DOWN.to_string(), DOWN.to_string(), COMMIT.to_string()])
        );
        assert_eq!(cursor_moves(&dialog("omp-ask"), "9"), None);

        // Claude's trust prompt defaults to `No, exit`, so the answer that keeps the session is
        // the one a step away (#550).
        assert_eq!(
            cursor_moves(&dialog("claude-trust"), "2"),
            Some(vec![DOWN.to_string(), COMMIT.to_string()])
        );

        // **A press on a question that takes several answers is a tick.** Enter there is `next
        // question` and would answer the whole thing with whatever happened to be ticked, so the
        // walk ends on `Space` — and the harness's own footer is what says so ([#494](#)).
        assert_eq!(
            cursor_moves(&dialog("omp-ask-multi"), "2"),
            Some(vec![DOWN.to_string(), TOGGLE.to_string()])
        );
        assert_eq!(
            cursor_moves(&dialog("omp-ask-multi-ticked"), "1"),
            Some(vec![TOGGLE.to_string()]),
            "and a press on a row already ticked is the same key, which unticks it"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kampr_core::provider::{PaneEvent, PaneInfo, PaneStream, Provider, RawScrollback};
    use kampr_core::registry::RegistryConfig;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::{mpsc, watch};

    const PANE: &str = "01J/w1:p1";
    const LOCAL: &str = "w1:p1";

    /// The store's watch usually tells a session of a demotion before its next frame, so no wire
    /// test can catch a verb missing from the list: the gap is the moment between the commit and
    /// the watch waking.
    #[test]
    fn every_verb_judged_by_role_rereads_the_device_first() {
        let sources = [
            include_str!("session.rs"),
            include_str!("session/chunked_paste.rs"),
            include_str!("session/managing.rs"),
            include_str!("session/lanes.rs"),
        ];
        let judged: Vec<&str> = sources
            .iter()
            .flat_map(|source| source.split("self.may_write(\"").skip(1))
            .filter_map(|rest| rest.split_once('"').map(|(verb, _)| verb))
            .collect();
        assert!(judged.contains(&"convo.say"), "{judged:?}");
        for verb in judged {
            assert!(
                RECHECKED.contains(&verb),
                "{verb} is judged on a role it has not re-read"
            );
        }
    }

    /// Announces the pane's geometry on every open and then says nothing more of its own, which
    /// is the provider's shape: the `Reset` goes out as soon as `observe` has been spawned, and
    /// the observer's first frame is as far behind it as the machine is busy.
    struct Scripted {
        opens: AtomicUsize,
        feeds: std::sync::Mutex<Vec<mpsc::Sender<PaneEvent>>>,
        topology: watch::Sender<u64>,
        /// What `pane.read recent` would answer. `None` is a pane with no ring yet, which is
        /// where a watcher starts.
        history: std::sync::Mutex<Option<RawScrollback>>,
    }

    #[async_trait::async_trait]
    impl Provider for Scripted {
        async fn list_panes(&self) -> anyhow::Result<Vec<PaneInfo>> {
            Ok(vec![PaneInfo {
                pane_id: LOCAL.into(),
                cols: Some(20),
                rows: 3,
                ..PaneInfo::default()
            }])
        }

        async fn watch_pane(&self, _pane_id: &str) -> anyhow::Result<PaneStream> {
            let (tx, rx) = mpsc::channel(32);
            tx.try_send(PaneEvent::Reset { cols: 20, rows: 3 }).unwrap();
            self.feeds.lock().unwrap().push(tx);
            self.opens.fetch_add(1, Ordering::SeqCst);
            Ok(PaneStream::new(rx))
        }

        async fn write_pane(&self, _pane_id: &str, _input: Input) -> anyhow::Result<()> {
            Ok(())
        }

        async fn read_scrollback(&self, _pane_id: &str) -> anyhow::Result<Option<RawScrollback>> {
            Ok(self.history.lock().unwrap().clone())
        }

        fn topology(&self) -> watch::Receiver<u64> {
            self.topology.subscribe()
        }
    }

    /// A herdr socket that answers exactly one method — `pane.read visible` — and counts how
    /// often it was asked.
    ///
    /// The count is the assertion that matters as much as the frame: a `multi` dialog re-arms its
    /// twelve read attempts on **every** read (#421/#448), so a change that published the state a
    /// watcher arrives into had to be proved not to have bought that with a second standing poll.
    struct FakeHerdr {
        reads: Arc<AtomicUsize>,
        socket: std::path::PathBuf,
        _dir: tempfile::TempDir,
    }

    impl FakeHerdr {
        fn showing(screen: &'static str) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let socket = dir.path().join("herdr.sock");
            let listener = tokio::net::UnixListener::bind(&socket).expect("bind");
            let reads = Arc::new(AtomicUsize::new(0));
            tokio::spawn({
                let reads = reads.clone();
                async move {
                    while let Ok((stream, _)) = listener.accept().await {
                        let reads = reads.clone();
                        tokio::spawn(async move {
                            use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
                            let mut reader = tokio::io::BufReader::new(stream);
                            let mut line = String::new();
                            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            let request: Value = serde_json::from_str(&line).unwrap_or_default();
                            if request["method"] == "pane.read" {
                                reads.fetch_add(1, Ordering::SeqCst);
                            }
                            let reply = json!({ "id": "kampr",
                                "result": { "read": { "text": screen, "truncated": false } } });
                            let mut stream = reader.into_inner();
                            let _ = stream.write_all(format!("{reply}\n").as_bytes()).await;
                        });
                    }
                }
            });
            Self {
                reads,
                socket,
                _dir: dir,
            }
        }

        fn reads(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }
    }

    struct Harness {
        provider: Arc<Scripted>,
        registry: Arc<PaneRegistry>,
        outbox: Arc<Outbox>,
        wire: Arc<Wire>,
        panes: HashMap<String, PaneHandle>,
        herds: Vec<watch::Sender<Arc<crate::herd::HerdModel>>>,
        /// What the herd already says about the pane when a watcher arrives, and where it is
        /// read from — both of them the state, not a change.
        arrives_at: kampr_core::provider::AgentStatus,
        herdr: Option<Arc<FakeHerdr>>,
        scrollback: bool,
        reflow: Option<u16>,
    }

    impl Harness {
        fn new() -> Self {
            let provider = Arc::new(Scripted {
                opens: AtomicUsize::new(0),
                feeds: std::sync::Mutex::default(),
                topology: watch::channel(0).0,
                history: std::sync::Mutex::default(),
            });
            let registry = PaneRegistry::with_config(
                provider.clone(),
                RegistryConfig {
                    // Short enough that a blank flush would land inside the test rather than
                    // after it; the real 300 ms is a whole `observe` spawn wide.
                    reset_flush_after: Duration::from_millis(60),
                    first_grid_wait: Duration::from_millis(500),
                    history: kampr_core::registry::HistoryPolicy {
                        row_budget: 4,
                        fastest: Duration::from_millis(20),
                        quiet: Duration::from_millis(40),
                        idle: Duration::from_millis(200),
                    },
                    ..RegistryConfig::default()
                },
            );
            let outbox = Arc::new(Outbox::new(256));
            let wire = Arc::new(Wire::new(outbox.clone()));
            Self {
                provider,
                registry,
                outbox,
                wire,
                panes: HashMap::new(),
                herds: Vec::new(),
                arrives_at: kampr_core::provider::AgentStatus::Unknown,
                herdr: None,
                scrollback: false,
                reflow: None,
            }
        }

        /// The herd as it already stands when the watcher arrives — the state, never a change.
        /// Nothing in the test sends a second model, so anything the client is told about the
        /// prompt was published because this pump *read* the herd rather than watched it move.
        fn already(mut self, status: kampr_core::provider::AgentStatus, screen: &'static str) -> Self {
            self.arrives_at = status;
            self.herdr = Some(Arc::new(FakeHerdr::showing(screen)));
            self
        }

        fn with_history(mut self) -> Self {
            self.scrollback = true;
            self
        }

        /// What the pane's ring will hand back from now on.
        fn scrolls(&self, lines: &[&str]) {
            *self.provider.history.lock().unwrap() = Some(RawScrollback {
                text: lines.iter().map(|l| format!("{l}\n")).collect(),
                cols: Some(20),
                viewport_rows: 1,
                truncated: false,
                first_row: None,
            });
        }

        fn standing(&self) -> Arc<crate::herd::HerdModel> {
            Arc::new(crate::herd::HerdModel {
                nodes: Vec::new(),
                panes: vec![kampr_core::wire::PaneEntry::new(
                    "01J",
                    &PaneInfo {
                        pane_id: LOCAL.into(),
                        cols: Some(20),
                        rows: 3,
                        agent_status: self.arrives_at,
                        ..PaneInfo::default()
                    },
                    false,
                )],
            })
        }

        /// Exactly what `watch` does once its checks have passed.
        fn watch(&mut self) {
            let hold = hand_over(
                &mut self.panes,
                &self.outbox,
                Streams::Local(&self.registry, LOCAL),
                PANE,
            );
            let (herd, herd_rx) = watch::channel(self.standing());
            self.herds.push(herd);
            let tasks = vec![tokio::spawn(pump_pane(PaneStreamCtx {
                registry: self.registry.clone(),
                // Nothing that does not name a herdr reaches one; a socket that does not exist
                // proves it for every test but the arrival one.
                screen: pending::Screen {
                    drawn: pending::Drawn::Herdr(kampr_herdr::Herdr::new(
                        self.herdr
                            .as_ref()
                            .map(|h| h.socket.clone())
                            .unwrap_or_else(|| "/nonexistent/kampr-test.sock".into()),
                    )),
                    home: Default::default(),
                },
                herd: herd_rx,
                wire: self.wire.clone(),
                global: PANE.into(),
                local: LOCAL.into(),
                scrollback: self.scrollback,
                reflow: self.reflow,
                changes: Default::default(),
                hooks: crate::hooks::unserved(),
            }))];
            self.panes.insert(
                PANE.to_string(),
                PaneHandle {
                    pane: PANE.into(),
                    outbox: self.outbox.clone(),
                    tasks,
                    scrollback: false,
                    conversation: false,
                    linked: None,
                    reflow: None,
                    convo: convo::open(),
                    warm: convo::warmth(),
                    warmth: Arc::new(crate::warm::ConvoWarmth::default()),
                    followed: convo::followed(),
                    _hold: hold,
                },
            );
        }

        async fn paint(&self, text: &str) {
            let feed = self.provider.feeds.lock().unwrap().last().unwrap().clone();
            feed.send(PaneEvent::Bytes {
                full: true,
                bytes: format!("\x1b[1;1H{text}").into_bytes(),
            })
            .await
            .unwrap();
        }

        /// Every frame of one kind the socket was handed inside a window.
        ///
        /// A window rather than a quiet period: the pane's first grid is up to `first_grid_wait`
        /// behind the watch, and a drain that stopped at the first gap would stop before the pump
        /// had even opened the pane.
        async fn published(&self, tag: &str, window_ms: u64) -> Vec<Value> {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(window_ms);
            let mut found = Vec::new();
            while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
                let Ok(Some(frame)) = tokio::time::timeout(left, self.outbox.next()).await else {
                    break;
                };
                let message: Value = serde_json::from_str(&frame.json).unwrap();
                if message["t"] == tag {
                    found.push(message);
                }
            }
            found
        }

        async fn resets(&self) -> Vec<String> {
            let mut texts = Vec::new();
            while let Ok(Some(frame)) =
                tokio::time::timeout(Duration::from_millis(50), self.outbox.next()).await
            {
                let message: Value = serde_json::from_str(&frame.json).unwrap();
                if message["t"] != "grid.reset" {
                    continue;
                }
                texts.push(
                    message["rows_data"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .flat_map(|row| row["runs"].as_array().cloned().unwrap_or_default())
                        .filter_map(|run| run["x"].as_str().map(str::to_string))
                        .collect::<String>()
                        .trim()
                        .to_string(),
                );
            }
            texts
        }
    }

    /// **The state a watcher arrives into, published — not only the changes after it.**
    ///
    /// `blocked` started `false` and the strip went out on a herd *transition*, so a client
    /// opening a pane that was already blocked was told nothing at all. What normally covered
    /// that is a coincidence rather than a mechanism: joining a pane moves the watcher count,
    /// which rebuilds the herd, which looks like a transition from the `false` this pump had
    /// assumed. Nothing here sends a second model — the channel is written once, before the pump
    /// exists — so the prompt below can only have been published because the pump *read* the herd
    /// it arrived at.
    ///
    /// Behind that coincidence is a dialog standing still, which produces no provider revision
    /// and no herd rebuild of its own: the backstop is `HERD_RECONCILE`, thirty seconds, and the
    /// operator's phone exists to answer blocked agents.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pane_that_was_already_blocked_gets_its_prompt_from_the_state_not_from_a_change() {
        let mut h = Harness::new().already(
            kampr_core::provider::AgentStatus::Blocked,
            "\nDo you want to make this edit?\n\n 1. Yes\n 2. No\n",
        );
        h.watch();

        let published = h.published("pending", 2000).await;
        let strip = published
            .first()
            .expect("no prompt strip for an already-blocked pane");
        assert_eq!(strip["pane"], PANE);
        assert_eq!(strip["question"], "Do you want to make this edit?");
        assert_eq!(strip["options"].as_array().unwrap().len(), 2);
        assert_eq!(strip["source"], "screen");
    }

    /// And the other half, which is what stops the fix above from being a second standing poll.
    ///
    /// A pane nobody is blocked on must cost **no read at all** on arrival, and send no frame:
    /// `pane.read[visible]` is already 2/s per socket for as long as a `multi` dialog stands
    /// (#421, #448), and the cheapest way to make that worse is to read a screen per watch.
    #[tokio::test(flavor = "multi_thread")]
    async fn arriving_at_a_pane_nobody_is_blocked_on_costs_no_read_and_no_frame() {
        let mut h = Harness::new().already(
            kampr_core::provider::AgentStatus::Idle,
            "\nDo you want to make this edit?\n\n 1. Yes\n 2. No\n",
        );
        let herdr = h.herdr.clone().expect("a fake herdr");
        h.watch();

        assert!(
            h.published("pending", 2000).await.is_empty(),
            "a pane nobody is blocked on published a strip"
        );
        assert_eq!(
            herdr.reads(),
            0,
            "arriving at an unblocked pane read its screen; #448 counts that per socket"
        );
    }

    /// **History reaches a watching socket because the ring moved, not because a timer went off.**
    ///
    /// The pump used to poll `read_scrollback` on its own three-second timer, **per watching
    /// socket** — the same read [`accumulate_history`] was already making, so three phones on one
    /// pane were three duplicated streams of it (#448) and none of them made the ring any more
    /// current. Now the accumulator says when its document moved and the socket renders what is
    /// already in hand.
    ///
    /// The pane starts with no ring at all, which is where a watcher starts and is what makes
    /// this test load-bearing: the frame below cannot have come from the arm the pump opens with,
    /// because at that moment there was nothing to send.
    #[tokio::test(flavor = "multi_thread")]
    async fn history_reaches_a_watcher_when_the_ring_moves_rather_than_on_a_timer_of_its_own() {
        let mut h = Harness::new().with_history();
        h.watch();
        // Past the pump's opening arm, with the ring still empty: whatever it rendered then, it
        // had nothing to render.
        assert!(
            h.published("scrollback", 300).await.is_empty(),
            "a pane with no ring sent a history frame"
        );

        h.scrolls(&["one", "two", "v"]);
        let frames = h.published("scrollback", 2000).await;
        let first = frames
            .first()
            .expect("the ring gained rows and no watcher was told");
        assert_eq!(first["pane"], PANE);
        assert_eq!(first["from_top"], 0);
        assert_eq!(first["total_rows"], 2, "{first}");
    }

    /// A resync re-watches every pane the client holds. Each of those is a stop and a start
    /// against the same registry, and the stop drops the pane's only watcher — so without a hold
    /// across the swap the pane is re-opened rather than re-attached, and what the client is sent
    /// is an empty grid at the pane's real geometry over the one it was already looking at.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_re_watched_pane_is_re_attached_rather_than_re_opened() {
        for attempt in 0..5 {
            let mut h = Harness::new();
            h.watch();
            tokio::time::sleep(Duration::from_millis(40)).await;
            h.paint("hello").await;
            tokio::time::sleep(Duration::from_millis(40)).await;
            // A slow machine paints the pane before its first output as well as after it.
            assert_eq!(
                h.resets().await.last().map(String::as_str),
                Some("hello"),
                "attempt {attempt}"
            );

            h.watch();
            tokio::time::sleep(Duration::from_millis(200)).await;

            let resets = h.resets().await;
            assert_eq!(
                h.provider.opens.load(Ordering::SeqCst),
                1,
                "attempt {attempt}: a re-watch re-attaches to the pane; it does not re-open it"
            );
            assert!(!resets.is_empty(), "attempt {attempt}: the re-watch repaints");
            assert!(
                resets.iter().all(|text| text == "hello"),
                "attempt {attempt}: a blank grid over a pane that had one: {resets:?}"
            );
        }
    }

    /// A provider that cannot re-lay a pane serves its own grid to a watch that asked, and says so
    /// on every reset; one that did not ask is told nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_reflow_nobody_can_serve_is_the_pane_grid_labelled_as_such() {
        for (asked, want) in [(Some(40), json!("unsupported")), (None, Value::Null)] {
            let mut h = Harness::new();
            h.reflow = asked;
            h.watch();
            tokio::time::sleep(Duration::from_millis(40)).await;
            h.paint("hello").await;
            let resets = h.published("grid.reset", 300).await;
            assert!(!resets.is_empty(), "{asked:?}");
            for reset in resets {
                assert_eq!(reset["reflow"], want, "{asked:?}: {reset}");
                assert_eq!(reset["cols"], json!(20), "{asked:?}: {reset}");
            }
        }
    }

    /// The list gates the tagged enum, so a verb added to one and not the other either goes
    /// unanswered or reintroduces the refusal of an unknown `t`. Serde names the variants it
    /// knows in its own error, which is the only source that cannot drift.
    #[test]
    fn the_verb_list_is_exactly_what_the_enum_decodes() {
        let error =
            serde_json::from_value::<kampr_core::wire::ClientMsg>(serde_json::json!({ "t": "no.such.verb" }))
                .expect_err("an unknown variant")
                .to_string();
        let listed: Vec<String> = error.split('`').skip(3).step_by(2).map(str::to_string).collect();
        assert_eq!(listed, CLIENT_VERBS, "{error}");
    }

    /// The queue words on `input` and `input.unqueue` are additive: a frame minted before them
    /// decodes to the words it always had, and a newer frame keeps the old fields intact.
    #[test]
    fn the_input_queue_words_are_additive_on_the_wire() {
        let old: ClientMsg = serde_json::from_value(serde_json::json!({
            "t": "input", "pane": "c:1", "text": "go",
        }))
        .expect("an input frame without the queue words");
        let ClientMsg::Input { id, when, .. } = old else {
            panic!("wanted input");
        };
        assert!(id.is_none() && when.is_none());

        let new: ClientMsg = serde_json::from_value(serde_json::json!({
            "t": "input", "pane": "c:1", "text": "go", "id": "m1", "when": "now",
        }))
        .expect("an input frame with the queue words");
        let ClientMsg::Input { text, id, when, .. } = new else {
            panic!("wanted input");
        };
        assert_eq!(text.as_deref(), Some("go"));
        assert_eq!(id.as_deref(), Some("m1"));
        assert_eq!(when.as_deref(), Some("now"));

        let unqueue: ClientMsg =
            serde_json::from_value(serde_json::json!({ "t": "input.unqueue", "pane": "c:1", "id": "m1" }))
                .expect("an unqueue frame");
        assert!(matches!(unqueue, ClientMsg::InputUnqueue { .. }));
    }

    #[test]
    fn only_the_harnesses_that_need_a_submit_key_get_one() {
        assert_eq!(submit_key(Some("codex")), Some("\r"), "probe #43");
        assert_eq!(
            submit_key(Some("claude")),
            None,
            "claude selects on the bare digit, verified live against both its dialogs"
        );
        assert_eq!(
            submit_key(Some("gemini")),
            None,
            "an unprobed harness gets no guess"
        );
        assert_eq!(submit_key(None), None);
    }

    /// The other table, and it is a different question with a different answer. A bare digit
    /// *answers* a single-answer dialog and *ticks* a multiple-answer one; `\r` then toggles the
    /// focused row rather than committing, and the dialog's own Submit control is reached sideways
    /// (#421). Two digits and an Enter left the tool uncompleted; right-arrow and Enter completed
    /// it with the ticked answers.
    #[test]
    fn committing_a_multiple_answer_question_is_a_different_key_from_answering_a_single_one() {
        assert_eq!(commit_keys(Some("claude")), Some(["\u{1b}[C", "\r"].as_slice()));
        assert_ne!(
            commit_keys(Some("claude")).map(|k| k.to_vec()),
            Some(vec!["\r"]),
            "Enter alone toggles the focused row and leaves the dialog standing",
        );
        assert_eq!(
            commit_keys(Some("codex")),
            None,
            "nobody has raised a multiple-answer question on codex, so there is nothing to send"
        );
        assert_eq!(
            commit_keys(Some("gemini")),
            None,
            "an unprobed harness gets no guess"
        );
        assert_eq!(commit_keys(None), None);
    }
}
