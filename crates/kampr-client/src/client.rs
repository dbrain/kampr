use crate::dial::{self, Socket};
use crate::frames::{
    ClaudeHooks, Clipboard, ConvoPage, Event, Failure, FleetBook, Hello, Managed, NodeCaps, Pasted, Pending,
    Role, Visits,
};
use crate::herd::Herd;
use crate::pane::PaneState;
use crate::pastes::{Paste, Pastes};
use crate::resolve::Session;
use kampr_core::scrollback::ScrollbackDoc;
use kampr_core::wire::{Cursor, HerdDelta, NodeEntry, PaneEntry, RowRuns, Styles};
use kampr_core::{Backoff, deadline};
use kampr_mesh::shadow::{StyleTable, decode_row};
use kampr_mesh::{Incoming, Outgoing};
use kampr_term::RowDiff;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, warn};

/// How long a connection must stand before it counts as a success worth resetting the backoff
/// for. A socket that closed as soon as it opened is a refusal wearing a connection's clothes.
const SETTLED_AFTER: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct Policy {
    pub backoff: Backoff,
    pub connect_timeout: Duration,
    pub manage_timeout: Duration,
    /// How many events may go un-read before the slowest consumer is told it lagged. A consumer
    /// that lags redraws from [`State`], which is authoritative — the same repair the protocol's
    /// own backpressure rule uses.
    pub event_capacity: usize,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            backoff: Backoff {
                initial: Duration::from_millis(250),
                max: Duration::from_secs(10),
            },
            connect_timeout: Duration::from_secs(15),
            manage_timeout: Duration::from_secs(10),
            event_capacity: 1024,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ManageError {
    #[error("the node is not connected")]
    Offline,
    #[error("{op} was not acknowledged")]
    NoAck { op: String },
    /// Every refusal is acknowledged, including the ones a node decides before it looks at the op.
    /// It is an error here so that a caller cannot mistake arrival for success.
    #[error("{op}: {message}")]
    Refused {
        op: String,
        code: String,
        message: String,
        /// With `approval_required`: the approval to wait on before sending the op again.
        approval: Option<String>,
    },
}

/// Which of the three greeting frames is next. The third is pushed unasked, and a client that
/// took it for the answer to its own `prefs` write would apply somebody else's zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Greeting {
    Hello,
    Herd,
    Prefs,
    Done,
}

/// Everything the client knows, and the only authoritative copy of it.
///
/// [`Event`]s say *that* something changed; this says what is true. A consumer that misses an
/// event redraws from here.
#[derive(Debug)]
pub struct State {
    pub hello: Option<Hello>,
    pub role: Role,
    pub herd: Herd,
    /// Per-pane, per-device render preferences, as the node last published them. Values are
    /// opaque JSON: `1.6` and `"1.6"` both round-trip and a client reads either.
    pub prefs: BTreeMap<String, Value>,
    pub book: FleetBook,
    /// Agent approvals as the node last listed them: every one for a person's device, its own
    /// for an agent's (docs/28).
    pub approvals: Vec<kampr_core::wire::Approval>,
    /// When each session was last looked at from any device, by pane id, in unix seconds.
    pub visits: HashMap<String, i64>,
    /// Every stretch of more than four hours with no visit, from and to, oldest first. Time in one
    /// does not count towards how long ago anything was (docs/36 §2).
    pub rests: Vec<(i64, i64)>,
    pub connected: bool,
    panes: HashMap<String, PaneState>,
    styles: StyleTable,
    greeting: Greeting,
}

impl Default for State {
    fn default() -> Self {
        Self {
            hello: None,
            role: Role::Readonly,
            herd: Herd::default(),
            prefs: BTreeMap::new(),
            book: FleetBook::default(),
            approvals: Vec::new(),
            visits: HashMap::new(),
            rests: Vec::new(),
            connected: false,
            panes: HashMap::new(),
            styles: StyleTable::default(),
            greeting: Greeting::Hello,
        }
    }
}

impl State {
    pub fn pane(&self, id: &str) -> Option<&PaneState> {
        self.panes.get(id)
    }

    /// What this node claims it can do. Every affordance is gated on one of these, and what a
    /// node does not claim is hidden rather than disabled.
    pub fn caps(&self) -> crate::frames::Caps {
        self.hello.as_ref().map(|h| h.caps.clone()).unwrap_or_default()
    }

    pub fn node_name(&self) -> &str {
        self.hello.as_ref().map_or("", |h| h.node_name.as_str())
    }
}

#[derive(Clone, Copy)]
struct Watch {
    scrollback: bool,
    conversation: bool,
    reflow: Option<u16>,
}

impl Watch {
    fn frame(&self, pane: &str) -> Value {
        let mut frame = json!({
            "t": "watch", "pane": pane,
            "scrollback": self.scrollback, "conversation": self.conversation
        });
        if let Some(cols) = self.reflow {
            frame["reflow"] = json!({ "cols": cols });
        }
        frame
    }
}

/// One connection's writing half.
pub(crate) struct Link {
    tx: mpsc::UnboundedSender<String>,
    /// Sent only when nothing on `tx` is waiting, and only as much as the node has asked for.
    bulk: mpsc::UnboundedSender<String>,
}

impl Link {
    fn send(&self, message: Value) -> bool {
        self.tx.send(message.to_string()).is_ok()
    }

    pub(crate) fn bulk(&self, message: Value) {
        let _ = self.bulk.send(message.to_string());
    }
}

struct Inner {
    session: Session,
    label: Option<String>,
    config: Policy,
    state: Mutex<State>,
    events: broadcast::Sender<Event>,
    link: Mutex<Option<Link>>,
    pastes: Mutex<Pastes>,
    watched: Mutex<HashMap<String, Watch>>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Managed>>>,
    next_rid: AtomicU64,
}

/// A node, kept connected.
///
/// Dropping it closes the socket and stops the supervisor.
pub struct Client {
    inner: Arc<Inner>,
    supervisor: tokio::task::JoinHandle<()>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.supervisor.abort();
    }
}

/// An older node has no id to name and would read an unknown one as a stranger's question, so an
/// absent id is left out rather than sent as null.
fn question(mut message: Value, id: Option<&str>) -> Value {
    if let Some(id) = id {
        message["id"] = json!(id);
    }
    message
}

impl Client {
    pub fn start(session: Session) -> Self {
        Self::with_policy(session, Policy::default())
    }

    pub fn with_policy(session: Session, config: Policy) -> Self {
        Self::build(session, config, None)
    }

    /// A client whose socket names its session `label` to the node (docs/28).
    pub fn labelled(session: Session, label: Option<String>) -> Self {
        Self::build(session, Policy::default(), label)
    }

    fn build(session: Session, config: Policy, label: Option<String>) -> Self {
        let (events, _) = broadcast::channel(config.event_capacity);
        let inner = Arc::new(Inner {
            session,
            label,
            config,
            state: Mutex::new(State::default()),
            events,
            link: Mutex::new(None),
            pastes: Mutex::new(Pastes::default()),
            watched: Mutex::new(HashMap::new()),
            waiting: Mutex::new(HashMap::new()),
            next_rid: AtomicU64::new(1),
        });
        let supervisor = tokio::spawn(supervise(inner.clone()));
        Self { inner, supervisor }
    }

    pub fn session(&self) -> &Session {
        &self.inner.session
    }

    /// A consumer that sees [`broadcast::error::RecvError::Lagged`] has missed frames and must
    /// redraw from [`Client::state`] rather than trying to catch up.
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().expect("the client state lock")
    }

    pub fn connected(&self) -> bool {
        self.inner.link.lock().expect("the link lock").is_some()
    }

    /// Records the watch and issues it. It is re-issued on every reconnection, so a caller states
    /// what it wants to see once.
    pub fn watch(&self, pane: &str, scrollback: bool, conversation: bool) -> bool {
        let watch = Watch {
            scrollback,
            conversation,
            reflow: None,
        };
        self.inner
            .watched
            .lock()
            .expect("watched")
            .insert(pane.to_string(), watch);
        self.send(watch.frame(pane))
    }

    /// A watched native pane re-laid at `cols` by the node, or its own grid again with `None`
    /// (docs/17 §3). It is the watch re-sent, which the node re-attaches rather than re-opens, so
    /// only a change is sent: each one costs a `grid.reset`.
    pub fn reflow(&self, pane: &str, cols: Option<u16>) -> bool {
        let watch = {
            let mut watched = self.inner.watched.lock().expect("watched");
            let Some(watch) = watched.get_mut(pane).filter(|w| w.reflow != cols) else {
                return false;
            };
            watch.reflow = cols;
            *watch
        };
        self.send(watch.frame(pane))
    }

    pub fn done_read(&self, pane: &str, at: Option<&str>) -> bool {
        self.send(json!({ "t": "done.read", "pane": pane, "at": at }))
    }

    pub fn unwatch(&self, pane: &str) -> bool {
        self.inner.watched.lock().expect("watched").remove(pane);
        self.send(json!({ "t": "unwatch", "pane": pane }))
    }

    /// Text is what herdr's `pane.send_text` takes. Everything its key grammar rejects — Home,
    /// End, PageUp, PageDown, Insert, Delete — goes as its escape sequence through here rather
    /// than through [`Client::keys`] (probes #8/#9).
    pub fn approve(&self, id: &str, decision: kampr_core::wire::Decision) -> bool {
        self.send(json!({ "t": "approve", "id": id, "decision": decision }))
    }

    pub fn input(&self, pane: &str, text: &str) -> bool {
        self.send(json!({ "t": "input", "pane": pane, "text": text }))
    }

    /// [`Client::input`] typed at the grid, which the node never holds for a harness that has not
    /// drawn its composer: the person typing is looking at the screen it lands on. A reply keeps
    /// the hold (#535).
    pub fn typed(&self, pane: &str, text: &str) -> bool {
        self.send(json!({ "t": "input", "pane": pane, "text": text, "typed": true }))
    }

    /// Pasted text, sent framed and marked so the pane's own node frames it as the program there
    /// asked, and so a node that predates the mark still gets the framing every node used to.
    pub fn pasted(&self, pane: &str, text: &str, typed: bool) -> bool {
        self.send(json!({
            "t": "input", "pane": pane, "text": kampr_core::paste::bracketed(text),
            "paste": true, "typed": typed,
        }))
    }

    /// Bytes for the pane's agent: the node writes them to a file on the pane's own machine and
    /// types the path in.
    pub fn paste(&self, pane: &str, bytes: &[u8], name: &str) -> bool {
        self.send_paste(Paste {
            pane,
            bytes,
            name,
            quiet: None,
        })
    }

    /// The same, typing nothing: the answer is an [`Event::Pasted`] carrying `id` and what the reply
    /// should say for the file.
    pub fn hand_over(&self, pane: &str, bytes: &[u8], name: &str, id: &str) -> bool {
        self.send_paste(Paste {
            pane,
            bytes,
            name,
            quiet: Some(id),
        })
    }

    fn send_paste(&self, paste: Paste<'_>) -> bool {
        let chunks = {
            let state = self.state();
            state.connected && state.caps().paste_chunk
        };
        if !chunks {
            return self.send(paste.whole());
        }
        let link = self.inner.link.lock().expect("the link lock");
        let Some(link) = link.as_ref() else {
            return false;
        };
        let open = self.inner.pastes.lock().expect("the pastes lock").open(&paste);
        link.send(open)
    }

    /// Search this pane's whole scrollback. The answer arrives as an [`Event::Found`], not as a
    /// return value: a search of history that is not held here is a question for the node.
    pub fn find(&self, pane: &str, query: &str, backward: bool, from: Option<u32>) -> bool {
        self.send(json!({
            "t": "find", "pane": pane, "query": query, "backward": backward, "from": from
        }))
    }

    /// Named keys typed at the grid, which the node never holds for a harness that has not drawn
    /// its composer, the way [`Client::typed`] does for text (#535).
    pub fn keys(&self, pane: &str, keys: &[&str]) -> bool {
        self.send(json!({ "t": "input", "pane": pane, "keys": keys, "typed": true }))
    }

    /// The node decides whether a submit key follows, per harness, so only a key that was offered
    /// in `pending.options` may be sent and an Enter is never synthesised.
    pub fn answer(&self, pane: &str, key: &str, id: Option<&str>, text: Option<&str>) -> bool {
        let mut message = question(json!({ "t": "answer", "pane": pane, "key": key }), id);
        if let Some(text) = text {
            message["text"] = json!(text);
        }
        self.send(message)
    }

    /// A form's submit key, with its values by field name.
    pub fn answer_form(&self, pane: &str, key: &str, id: Option<&str>, values: Value) -> bool {
        let mut message = question(json!({ "t": "answer", "pane": pane, "key": key }), id);
        message["reply"] = json!({ "form": { "values": values } });
        self.send(message)
    }

    /// Commits the ticks on a question that takes several answers.
    pub fn answer_submit(&self, pane: &str, id: Option<&str>) -> bool {
        self.send(question(json!({ "t": "answer.submit", "pane": pane }), id))
    }

    /// Search this pane's whole **transcript** — the conversation the harness recorded, which is
    /// not the scrollback [`Client::find`] searches. The answer arrives as an
    /// [`Event::ConvoFound`], so it is gated on `caps.convo_find` for the same reason `find` is.
    pub fn convo_find(&self, pane: &str, query: &str) -> bool {
        self.send(json!({ "t": "convo.find", "pane": pane, "query": query }))
    }

    pub fn convo_load(&self, pane: &str, before: Option<&str>) -> bool {
        self.send(json!({ "t": "convo.load", "pane": pane, "before": before }))
    }

    /// A page of a conversation the pane's agent launched, named by the handle a `sub` block
    /// carried. **The handle is opaque and resolved by handing it back** — it is not a path and a
    /// client must not build one. The node then follows what it answers with, one at a time, and
    /// asking for another replaces it.
    pub fn convo_sub(&self, pane: &str, id: &str, before: Option<&str>) -> bool {
        self.send(json!({ "t": "convo.sub", "pane": pane, "id": id, "before": before }))
    }

    /// A merge, not a replacement: it names the keys it is changing and a `null` value removes
    /// one. With no `pane` it stores nothing and just asks for the current set.
    pub fn write_prefs(&self, pane: &str, prefs: Value) -> bool {
        self.send(json!({ "t": "prefs", "pane": pane, "prefs": prefs }))
    }

    /// Asks what this node can be told to make. The answer arrives as [`Event::Caps`], and the
    /// kinds in it come from the node rather than from a list compiled into a client.
    pub fn request_caps(&self) -> bool {
        self.send(json!({ "t": "caps" }))
    }

    pub fn resync(&self) -> bool {
        self.send(json!({ "t": "resync" }))
    }

    pub fn ping(&self, n: u64) -> bool {
        self.send(json!({ "t": "ping", "n": n }))
    }

    /// One `manage` op, awaited to its ack.
    ///
    /// `op` is the body — `{"op": "...", "at": "..."}` — and the `t` and the `rid` are this
    /// client's to add. The herd is **not** mutated here: the structure change arrives as an
    /// ordinary `herd.patch` and the node stays authoritative.
    pub async fn manage(&self, op: Value) -> Result<Managed, ManageError> {
        let name = op["op"].as_str().unwrap_or_default().to_string();
        let rid = self.inner.next_rid.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let mut message = op;
        message["t"] = json!("manage");
        message["rid"] = json!(rid);
        self.inner.waiting.lock().expect("waiting").insert(rid, tx);
        if !self.send(message) {
            self.inner.waiting.lock().expect("waiting").remove(&rid);
            return Err(ManageError::Offline);
        }
        // A hub in between waits as long for its peer, and its answer still has to get here.
        let patience = deadline::of(&name).unwrap_or_default() + self.inner.config.manage_timeout;
        let ack = match tokio::time::timeout(patience, rx).await {
            Ok(Ok(ack)) => ack,
            _ => {
                self.inner.waiting.lock().expect("waiting").remove(&rid);
                return Err(ManageError::NoAck { op: name });
            }
        };
        match ack.ok {
            true => Ok(ack),
            false => Err(ManageError::Refused {
                op: ack.op,
                code: ack.code.unwrap_or_default(),
                message: ack.message.unwrap_or_default(),
                approval: ack.approval,
            }),
        }
    }

    /// Somebody at this client looked at `pane`. The hub stamps the time and says so in `visits`;
    /// its ack is dropped.
    pub fn visit(&self, pane: &str) -> bool {
        let rid = self.inner.next_rid.fetch_add(1, Ordering::Relaxed);
        self.inner
            .waiting
            .lock()
            .expect("waiting")
            .insert(rid, oneshot::channel().0);
        self.send(json!({ "t": "manage", "op": "herd.visit", "at": pane, "rid": rid }))
    }

    /// `false` means the socket is down and nothing was sent. Nothing is queued across an outage
    /// on purpose: replaying a keystroke into a shell minutes after it was typed is worse than
    /// dropping it.
    pub fn send(&self, message: Value) -> bool {
        self.inner.send(message)
    }
}

impl Inner {
    fn send(&self, message: Value) -> bool {
        let link = self.link.lock().expect("the link lock");
        match link.as_ref() {
            Some(link) => link.send(message),
            None => false,
        }
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// A fresh socket starts a fresh greeting and a fresh style table — ids are only promised to
    /// be stable for the life of a connection. The **grids are kept**: their cells carry resolved
    /// colours, so a new table cannot invalidate them, and they are what is on screen until the
    /// `grid.reset` swaps them.
    fn opening(&self) {
        let mut state = self.state.lock().expect("state");
        state.styles = StyleTable::default();
        state.greeting = Greeting::Hello;
        state.connected = false;
    }

    fn closed(&self, reason: &str) {
        {
            let mut state = self.state.lock().expect("state");
            state.connected = false;
            state.herd.stale = true;
            for pane in state.panes.values_mut() {
                pane.set_stale(true);
            }
        }
        self.waiting.lock().expect("waiting").clear();
        self.emit(Event::Disconnected {
            reason: reason.to_string(),
        });
        let lost = self.pastes.lock().expect("the pastes lock").abandon();
        for event in lost {
            self.emit(event);
        }
    }

    fn resubscribe(&self) {
        let watched: Vec<(String, Watch)> = self
            .watched
            .lock()
            .expect("watched")
            .iter()
            .map(|(pane, w)| (pane.clone(), *w))
            .collect();
        for (pane, watch) in watched {
            self.send(watch.frame(&pane));
        }
    }

    async fn serve(self: &Arc<Self>, socket: Socket) -> String {
        let (mut out, mut incoming) = kampr_mesh::ws::split(socket).0.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (bulk, mut bulk_rx) = mpsc::unbounded_channel::<String>();
        self.opening();
        *self.link.lock().expect("the link lock") = Some(Link { tx, bulk });
        self.resubscribe();
        let writer = tokio::spawn(async move {
            loop {
                let text = tokio::select! {
                    biased;
                    Some(text) = rx.recv() => text,
                    Some(text) = bulk_rx.recv() => text,
                    else => break,
                };
                if !out.send(text).await {
                    break;
                }
            }
        });
        let reason = loop {
            match incoming.recv().await {
                Some(text) => {
                    if let Some(close) = self.receive(&text) {
                        break close;
                    }
                }
                None => break "the node closed the socket".into(),
            }
        };
        writer.abort();
        *self.link.lock().expect("the link lock") = None;
        reason
    }

    /// `Some` is a reason to drop the socket and dial again.
    ///
    /// **An unknown `t` is ignored, not an error.** That is how a client older than a node keeps
    /// working, and it is the same rule the node applies in the other direction.
    fn receive(&self, text: &str) -> Option<String> {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            debug!("the node sent something that is not JSON");
            return None;
        };
        match message["t"].as_str().unwrap_or_default() {
            "hello" => self.hello(message),
            "role" => self.role(&message),
            "herd" => self.herd(message),
            "herd.patch" => self.herd_patch(&message),
            "prefs" => self.prefs(&message),
            "styles" => return self.styles(message),
            "grid.reset" => self.grid_reset(&message),
            "grid.patch" => self.grid_patch(&message),
            "scrollback" => self.scrollback(&message),
            "find" => self.found(message),
            "convo" => self.convo(message),
            "convo.find" => self.convo_found(&message),
            "convo.turn" => self.convo_turn(&message),
            "convo.facets" => self.convo_facets(&message),
            "convo.composer" => self.convo_composer(&message),
            "pending" => self.pending(message),
            "convo.heard" => self.convo_heard(&message),
            "claude.hooks" => self.claude_hooks(message),
            "pasted" => {
                if let Ok(pasted) = serde_json::from_value::<Pasted>(message) {
                    if let Some(id) = &pasted.id {
                        self.pastes.lock().expect("the pastes lock").answered(id);
                    }
                    self.emit(Event::Pasted(pasted));
                }
            }
            "clipboard" => {
                if let Ok(copied) = serde_json::from_value::<Clipboard>(message) {
                    self.emit(Event::Copied(copied));
                }
            }
            "paste.more" | "paste.stop" => {
                if let Some(link) = self.link.lock().expect("the link lock").as_ref() {
                    self.pastes.lock().expect("the pastes lock").heard(&message, link);
                }
            }
            "fleet.book" => {
                if let Ok(book) = serde_json::from_value::<FleetBook>(message) {
                    self.state.lock().expect("state").book = book;
                    self.emit(Event::Book);
                }
            }
            "approvals" => {
                if let Ok(items) =
                    serde_json::from_value::<Vec<kampr_core::wire::Approval>>(message["items"].clone())
                {
                    self.state.lock().expect("state").approvals = items;
                    self.emit(Event::Approvals);
                }
            }
            "visits" => {
                if let Ok(told) = serde_json::from_value::<Visits>(message) {
                    {
                        let mut state = self.state.lock().expect("state");
                        state.visits.extend(told.at);
                        if let Some(rests) = told.rests {
                            state.rests = rests;
                        }
                    }
                    self.emit(Event::Visits);
                }
            }
            "caps" => self.node_caps(message),
            "managed" => self.managed(message),
            "error" => self.error(message),
            "pong" => {
                if let Some(n) = message["n"].as_u64() {
                    self.emit(Event::Pong { n });
                }
            }
            t if let Some((pane, update)) = crate::convo::decode(t, &message) => {
                self.emit(Event::ConvoUpdate { pane, update });
            }
            "docker.detail" | "docker.error" => self.emit(Event::Docker(message)),
            "notice" => {
                if let Ok(note) = serde_json::from_value(message["note"].clone()) {
                    self.emit(Event::Notice(Box::new(note)));
                }
            }
            "hold.lost" => {
                if let Some(pane) = message["pane"].as_str() {
                    self.emit(Event::HoldLost {
                        pane: pane.to_string(),
                    });
                }
            }
            _ => {}
        }
        None
    }

    fn hello(&self, message: Value) {
        let Ok(hello) = serde_json::from_value::<Hello>(message) else {
            warn!("a node greeted this client with a hello it could not read");
            return;
        };
        {
            let mut state = self.state.lock().expect("state");
            state.role = hello.role;
            // Every visit is sent again after a greeting, less the ones since forgotten.
            state.visits.clear();
            state.rests.clear();
            state.hello = Some(hello.clone());
            state.connected = true;
            state.greeting = Greeting::Herd;
        }
        self.emit(Event::Connected(Box::new(hello)));
    }

    /// **Not a second greeting.** Re-running one would throw the herd and the preferences away
    /// over a permission change, so this carries the role and nothing else.
    fn role(&self, message: &Value) {
        let Some(role) = message.get("role").cloned() else {
            return;
        };
        let Ok(role) = serde_json::from_value::<Role>(role) else {
            return;
        };
        {
            let mut state = self.state.lock().expect("state");
            state.role = role;
            if let Some(hello) = state.hello.as_mut() {
                hello.role = role;
            }
        }
        self.emit(Event::Role(role));
    }

    fn herd(&self, message: Value) {
        let nodes: Vec<NodeEntry> = decode(message.get("nodes"));
        let panes: Vec<PaneEntry> = decode(message.get("panes"));
        {
            let mut state = self.state.lock().expect("state");
            state.herd.apply(nodes, panes);
            if state.greeting == Greeting::Herd {
                state.greeting = Greeting::Prefs;
            }
        }
        self.emit(Event::Herd);
    }

    fn herd_patch(&self, message: &Value) {
        let added: HerdDelta = decode(message.get("added"));
        let changed: HerdDelta = decode(message.get("changed"));
        let removed: Vec<String> = decode(message.get("removed_ids"));
        self.state
            .lock()
            .expect("state")
            .herd
            .apply_patch(added, changed, &removed);
        self.emit(Event::Herd);
    }

    /// The third greeting frame arrives unasked on every connection, even when nothing is stored.
    /// It is **not** the answer to this client's own write, and a client that treated it as one
    /// would resolve its first write against whatever it happened to be holding.
    fn prefs(&self, message: &Value) {
        let panes = match message.get("panes") {
            Some(Value::Object(map)) => map
                .iter()
                .map(|(pane, value)| (pane.clone(), value.clone()))
                .collect(),
            _ => BTreeMap::new(),
        };
        let greeting = {
            let mut state = self.state.lock().expect("state");
            state.prefs = panes;
            let greeting = state.greeting == Greeting::Prefs;
            if greeting {
                state.greeting = Greeting::Done;
            }
            greeting
        };
        self.emit(Event::Prefs { greeting });
    }

    fn styles(&self, message: Value) -> Option<String> {
        let Ok(styles) = serde_json::from_value::<Styles>(message) else {
            return None;
        };
        let absorbed = self.state.lock().expect("state").styles.absorb(&styles);
        match absorbed {
            true => None,
            // Ids are minted append-only by one encoder per connection, so a batch that starts
            // past the end of the table cannot be honestly filled in. A fresh socket is a fresh
            // table, which is the only repair there is.
            false => Some(format!(
                "a styles message started at {} and this connection's table is shorter",
                styles.from
            )),
        }
    }

    fn grid_reset(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        let cols = message["cols"].as_u64().unwrap_or_default() as u16;
        let rows = message["rows"].as_u64().unwrap_or_default() as u16;
        let rows_data: Vec<RowRuns> = decode(message.get("rows_data"));
        // **A reset carries the whole link table and replaces the pane's.** Appending it instead
        // puts every later id out by the length of the previous table, which resolves links to
        // the wrong URL rather than failing visibly.
        let links: Vec<String> = decode(message.get("links"));
        let update = {
            let mut state = self.state.lock().expect("state");
            let State { styles, panes, .. } = &mut *state;
            let entry = panes.entry(pane.to_string()).or_default();
            entry.set_stale(false);
            entry.set_reflow(decode(message.get("reflow")));
            entry
                .shadow_mut()
                .reset(cols, rows, &rows_data, cursor(message), links, styles)
        };
        self.emit(Event::Grid {
            pane: pane.to_string(),
            update,
        });
    }

    fn grid_patch(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        let rows: Vec<RowRuns> = decode(message.get("rows"));
        // A patch carries only the entries discovered since the last message, so it **appends**.
        let links: Vec<String> = decode(message.get("links"));
        let update = {
            let mut state = self.state.lock().expect("state");
            let State { styles, panes, .. } = &mut *state;
            let entry = panes.entry(pane.to_string()).or_default();
            entry.shadow_mut().patch(&rows, cursor(message), links, styles)
        };
        if let Some(update) = update {
            self.emit(Event::Grid {
                pane: pane.to_string(),
                update,
            });
        }
    }

    fn scrollback(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        let rows: Vec<RowRuns> = decode(message.get("rows"));
        let delta = {
            let mut state = self.state.lock().expect("state");
            let State { styles, panes, .. } = &mut *state;
            let entry = panes.entry(pane.to_string()).or_default();
            let (cols, _) = entry.geometry();
            let doc = ScrollbackDoc {
                from_top: message["from_top"].as_u64().unwrap_or_default() as u32,
                rows: rows
                    .iter()
                    .map(|row| RowDiff {
                        row: row.row,
                        cells: decode_row(&row.runs, styles, cols),
                    })
                    .collect(),
                total_rows: message["total_rows"].as_u64().unwrap_or_default() as u32,
                complete: message["complete"].as_bool().unwrap_or(true),
                capped: message["capped"].as_bool().unwrap_or(false),
                era: message["era"].as_u64().unwrap_or_default() as u32,
            };
            let history = entry.history_mut();
            let before = history.end();
            // The ring the node holds was replaced rather than added to, so what this client holds
            // is not its ancestor however adjacent the indices look (probe #498). The whole
            // document goes on; a delta past the old end would leave the era before it underneath.
            match history.absorb(&doc) {
                true => Some(history.doc()),
                false => history.since(before),
            }
        };
        if let Some(doc) = delta {
            self.emit(Event::Scrollback {
                pane: pane.to_string(),
                doc,
            });
        }
    }

    fn convo(&self, message: Value) {
        if let Ok(page) = serde_json::from_value::<ConvoPage>(message) {
            self.emit(Event::Convo(page));
        }
    }

    fn convo_found(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        // **One at a time, and a hit that will not parse is dropped rather than taking the answer
        // down with it.** All-or-nothing would turn one unreadable match into "nothing in this
        // transcript" standing beside a total of forty-one, which is a lie in the one shape this
        // project has paid for before: a plausible-looking success.
        let matches: Vec<kampr_core::wire::ConvoMatch> = message["matches"]
            .as_array()
            .map(|hits| {
                hits.iter()
                    .filter_map(|hit| serde_json::from_value(hit.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        self.emit(Event::ConvoFound {
            pane: pane.to_string(),
            query: message["query"].as_str().unwrap_or_default().to_string(),
            matches,
            total: message["total"].as_u64().unwrap_or_default() as u32,
        });
    }

    fn convo_turn(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        self.emit(Event::ConvoTurn {
            pane: pane.to_string(),
            turns: decode(message.get("turns")),
            sub: message["sub"].as_str().map(str::to_string),
        });
    }

    fn convo_facets(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        let Ok(facets) = serde_json::from_value(message["facets"].clone()) else {
            return;
        };
        self.emit(Event::ConvoFacets {
            pane: pane.to_string(),
            facets,
        });
    }

    fn convo_composer(&self, message: &Value) {
        let Some(pane) = message["pane"].as_str() else {
            return;
        };
        self.emit(Event::ConvoComposer {
            pane: pane.to_string(),
            text: message["text"].as_str().map(str::to_string),
            clear: message["clear"].as_str().map(str::to_string),
        });
    }

    fn pending(&self, message: Value) {
        if let Ok(pending) = serde_json::from_value::<Pending>(message) {
            self.emit(Event::Pending(pending));
        }
    }

    fn convo_heard(&self, message: &Value) {
        let (Some(pane), Some(text)) = (message["pane"].as_str(), message["text"].as_str()) else {
            return;
        };
        self.emit(Event::ConvoHeard {
            pane: pane.to_string(),
            text: text.to_string(),
        });
    }

    fn claude_hooks(&self, message: Value) {
        if let Ok(hooks) = serde_json::from_value::<ClaudeHooks>(message) {
            self.emit(Event::ClaudeHooks(hooks));
        }
    }

    fn node_caps(&self, message: Value) {
        if let Ok(caps) = serde_json::from_value::<NodeCaps>(message) {
            self.emit(Event::Caps(caps));
        }
    }

    fn managed(&self, message: Value) {
        let rid = message["rid"].as_u64();
        let Ok(ack) = serde_json::from_value::<Managed>(message) else {
            return;
        };
        if let Some(waiter) = rid.and_then(|rid| self.waiting.lock().expect("waiting").remove(&rid)) {
            // A caller that stopped waiting is not an error: the ack and the timeout crossed.
            let _ = waiter.send(ack);
            return;
        }
        self.emit(Event::Managed(Box::new(ack)));
    }

    /// An unrecognised code renders its `message`. The vocabulary is open — a hub forwards a
    /// peer's codes verbatim — so failing on one this build has never seen would hide the
    /// diagnosis the node went to the trouble of sending.
    fn found(&self, message: Value) {
        let Ok(found) = serde_json::from_value::<crate::frames::Found>(message) else {
            return;
        };
        self.emit(Event::Found {
            pane: found.pane,
            query: found.query,
            matches: found.matches,
            total: found.total,
            current: found.current,
        });
    }

    fn error(&self, message: Value) {
        let Ok(failure) = serde_json::from_value::<Failure>(message) else {
            return;
        };
        self.emit(Event::Error(failure));
    }
}

async fn supervise(inner: Arc<Inner>) {
    let mut backoff = inner.config.backoff.start();
    loop {
        let dialled = dial::connect(
            &inner.session.address(),
            &inner.session.token,
            inner.label.as_deref(),
            inner.config.connect_timeout,
        )
        .await;
        match dialled {
            Ok(socket) => {
                let at = Instant::now();
                let reason = inner.serve(socket).await;
                inner.closed(&reason);
                if at.elapsed() >= SETTLED_AFTER {
                    backoff.reset();
                }
            }
            Err(dial::DialError::Gated(origin)) => {
                inner.closed(&dial::DialError::Gated(origin.clone()).to_string());
                inner.emit(Event::Refused { origin });
            }
            Err(dial::DialError::Refused(origin)) => {
                inner.closed(&format!("{origin} no longer accepts this device"));
                inner.emit(Event::Refused { origin });
            }
            Err(e) => inner.closed(&e.to_string()),
        }
        backoff.sleep().await;
    }
}

fn decode<T: serde::de::DeserializeOwned + Default>(value: Option<&Value>) -> T {
    value
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn cursor(message: &Value) -> Cursor {
    message
        .get("cursor")
        .cloned()
        .and_then(|c| serde_json::from_value(c).ok())
        .unwrap_or_default()
}
