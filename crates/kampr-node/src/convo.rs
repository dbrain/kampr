use crate::claude_mode;
use crate::herd::HerdModel;
use crate::sessions::SessionNode;
use crate::wire::Wire;
use hooked::HookedLive;
use kampr_core::PaneRegistry;
use kampr_core::provider::{AgentStatus, Input};
use kampr_core::registry::{Source, Written};
use kampr_core::wire::ServerMsg;
use kampr_journal::{
    Change, Composed, ComposerFeed, ComposerReader, FacetFeed, Facets, Harness, Journal, JournalError,
    PaneProcess, Registry as Journals, Role, SessionKind, SessionMarker, SessionRef, TroubleNews, Turn,
    Watch,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::watch;
use tokio::time::Instant;
use tracing::debug;
use wake::{Dirs, Paced, Tail};

mod hooked;
mod wake;

/// Turns in a page, as a floor rather than a ceiling. A client pages backwards from the cursor
/// with `convo.load { before }`, and a page runs back past this to the question that opens the
/// reply it landed in — see `FileJournal::page_before`, where the rule and its bound live.
const PAGE: usize = 40;

/// Turns in a page of a launched conversation: larger than the pane's own, because a
/// subagent's whole conversation is usually shorter than one exchange of its parent's.
const SUB_PAGE: usize = 200;

/// How soon after one stop another is taken for a new one.
const STOP_AGAIN: Duration = Duration::from_secs(2);

/// How often a followed transcript is re-read where no watch could be put on it, and how often the
/// launched conversation a reader opens is looked for (the session sets it and says nothing).
const POLL: Duration = Duration::from_millis(400);

/// The fastest a watched transcript is re-read: a write after a quiet spell is read at once, and a
/// harness writing record after record is read ten times a second rather than once a record.
const FOLLOW_FLOOR: Duration = Duration::from_millis(100);

/// A watched transcript is re-read this often with nothing announced, so a write the watch missed
/// (a file replaced under the same name between two looks) costs this much and not the turn.
const SAFETY_NET: Duration = Duration::from_secs(5);

/// The fastest the pane's own box is re-read off its frames: keystrokes echo as fast as a person
/// types without a repaint storm reading the grid once a frame.
const DESK_FLOOR: Duration = Duration::from_millis(25);

/// How long the screen readers wait for a frame before asking the registry for the pane's frame
/// signal again: a pane re-opened under the same id is a new signal, and the old one never fires.
const FRAME_NET: Duration = Duration::from_secs(5);

/// How often the pane is asked which transcript it is on when its harness's directories are
/// watched, which is only for a change the watch could not see.
const RECHECK_NET: Duration = Duration::from_secs(60);

/// The fastest the visible screen is re-read for a preview while a turn is in progress, which is
/// on each frame of the pane: a client does not want every revision of a message it is drawing.
///
/// Not a re-parse of the pane: the emulator already holds the grid the client is watching, so a
/// read copies forty rows of text out of it and walks them upwards from the composer. It runs only
/// while the pane reports `working`, and only for a client that asked for the conversation — an
/// idle pane and a pane nobody is reading the conversation of both cost nothing at all.
const LIVE_POLL: Duration = Duration::from_millis(200);

/// How often the pane's own box is re-read where there is no frame signal to read it on, or while
/// the socket is congested or the box is missing. The reply box mirrors it as the operator types,
/// so a read's lag is the lag between a key at the desk and the same key in the reply box (#566).
const DESK_POLL: Duration = Duration::from_millis(100);

/// How often the pane is asked which transcript it is on *now* where its harness's directories
/// cannot be watched. `/clear` opens a new file under the same working directory and nothing else
/// announces it (#259) — but deriving the answer reads directories, so it does not happen at the
/// follow rate.
const RESOLVE_EVERY: Duration = Duration::from_secs(15);

/// How often to look again while there is nothing open, and the fastest a change in the watched
/// directories is looked at. A harness started a moment ago has not written its transcript yet,
/// and the first page should not wait a whole [`RESOLVE_EVERY`].
const RETRY_EVERY: Duration = Duration::from_secs(2);

/// How many of those fast retries a pane gets before it falls back to [`RESOLVE_EVERY`]. Deriving
/// a transcript from a working directory nothing has ever run in is the one case that scans every
/// project directory, and it is also the case that never succeeds — so it must not stay hot.
const FAST_RETRIES: u32 = 5;

/// The open transcript behind one watched pane, shared between its pump and `convo.load`.
pub type Open = Arc<Mutex<Option<Box<dyn Journal>>>>;

pub fn open() -> Open {
    Arc::new(Mutex::new(None))
}

/// Everything one pane's conversation cost to find, parse and fold, kept past the pump that did
/// it so that coming back to a pane is not doing it again. See [`crate::warm`] for why it is the
/// node that keeps this and not the session.
///
/// The pump owns this for as long as it runs. It is deliberately the whole of what an open costs
/// and nothing that merely describes one: `opened` and `handle` are what say the transcript below
/// is still the right transcript, and without them a warm pump would page the conversation of a
/// session the pane has since left.
pub struct Warm {
    pub journal: Open,
    pub opened: Option<PathBuf>,
    pub handle: Option<Handle>,
    pub facets: Option<FacetFeed>,
    /// Whether the pump running now has checked that the transcript in `journal` is this pane's
    /// current one, rather than the one a previous pump left warm here.
    ///
    /// **A warm parse is presence, not currency.** It is the whole point of [`crate::warm`] that it
    /// outlives the pump that built it, so on a re-watch the handle's journal is already open and
    /// already answers — with the conversation of whatever session last ran in this pane. The two
    /// checks in [`pump_convo`] are what settle it, and nothing may page the journal until they
    /// have run: a `convo.load` arrives the moment a conversation screen opens, which is the same
    /// moment a pane is re-watched.
    pub confirmed: bool,
}

impl Warm {
    /// Nothing here was ever opened, so there is nothing here to keep.
    pub fn cold(&self) -> bool {
        self.opened.is_none()
    }

    /// The transcript went away, moved, or was never found: whatever was parsed off it is not this
    /// pane's conversation any more.
    fn forget(&mut self) {
        self.opened = None;
        self.facets = None;
    }
}

pub type Warmth = Arc<Mutex<Warm>>;

pub fn warmth() -> Warmth {
    Arc::new(Mutex::new(Warm {
        journal: open(),
        opened: None,
        handle: None,
        facets: None,
        confirmed: false,
    }))
}

/// The transcript this client is holding turns from, and their ids.
///
/// **Kept by the client rather than by the pump, because the two have different lifetimes.** A
/// pump is created by `watch` and aborted by `unwatch` — which is what leaving a pane's screen
/// does — while the turns already drawn live as long as the app does: nothing on the client
/// prunes a pane it has stopped watching. A transcript that moves in that gap is therefore served
/// by a pump that has shown this client nothing and would withdraw nothing, and the new page
/// lands above a conversation that is still on the screen. See [`withdraw`].
pub type Held = Arc<Mutex<Option<(PathBuf, Vec<String>)>>>;

pub fn held() -> Held {
    Arc::new(Mutex::new(None))
}

/// The launched conversation this client currently has open on a pane, if any, followed for as
/// long as it has it open.
///
/// **A subagent's transcript grows while it runs**, and the reason to open one is to watch it
/// work — so a reader who has to close and re-open it to see the next step is being handed a
/// snapshot of something live. One at a time is the whole rule: opening another replaces this,
/// leaving the pane replaces it with nothing, and a client that never opens one pays for none of
/// it.
pub type Followed = Arc<Mutex<Option<(String, Box<dyn Journal>)>>>;

pub fn followed() -> Followed {
    Arc::new(Mutex::new(None))
}

/// Everything the pane's host knows about *which session* the pane is having, as opposed to which
/// directory it is in.
///
/// **Only what identifies a session belongs here, because this is compared.** A [`Handle`] that
/// differs is a different conversation, and the pump answers that by taking the open transcript
/// off the client and paging a fresh one — so a field that merely *describes* the session and
/// changes while it runs, such as the marker's `status` flipping between busy and idle, would tear
/// a conversation down and re-page it mid-turn. That is #314's defect wearing a different hat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    /// The session a pane has announced to herdr, when it has announced one. Herdr 0.8.2 detects
    /// both harnesses by scraping the screen and leaves `agent_session` null (probe #75), so in
    /// practice this is empty — but an announcement is exact, so it wins whenever a harness
    /// starts making one.
    pub announced: Option<SessionRef>,
    /// The harness process in the pane. This is what actually identifies a session, and it is
    /// what changes when an agent is quit and a fresh one started in the same pane.
    pub harness: Harness,
}

/// What the pane's own harness says it is on, when it says anything.
///
/// **This is the exact handle, and it exists before the transcript does.** Herdr detects an agent
/// by scraping the screen, so a pane is not looked up at all until that scrape lands (#75), and
/// `has_conversation` then means *a transcript file resolves* — which it does not for the whole
/// gap between a session opening and its first prompt, measured at 2 min 42 s (#311). Matching the
/// pane's whole pipeline against the markers the harness itself writes closes both, and it closes
/// them on **pid** rather than on a name, so a pane ble.sh lets herdr describe only as `bash`
/// (#297) is still identified exactly.
///
/// Cheap enough for the pump's own loop, which is where it runs: the marker file is opened by pid
/// rather than searched for, and only a hit goes on to scan the project directories. Measured on
/// this machine at **34 us on a hit and 1.7 us on a miss**, against a loop that turns at most five
/// times a second per watched pane — and a miss is every pane that is not an agent.
pub fn marker_of(journals: &Journals, session: &SessionNode, local: &str) -> Option<SessionMarker> {
    journals.marker(&session.pane_processes(local))
}

pub fn identity(journals: &Journals, session: &SessionNode, local: &str) -> Identity {
    let snapshot = session.provider.snapshot();
    let announced = snapshot
        .pane(local)
        .and_then(|p| p.agent_session.as_ref())
        .map(|session| SessionRef {
            agent: session.agent.clone(),
            kind: match session.kind.as_str() {
                "path" => SessionKind::Path,
                _ => SessionKind::Id,
            },
            value: session.value.clone(),
        });
    Identity {
        // Herdr's own announcement first where there is one — it is the harness speaking through
        // the host that owns the pane — and the marker underneath it, which is every case herdr
        // has not spoken about yet and (today) every case at all.
        announced: announced
            .or_else(|| marker_of(journals, session, local).map(|m| SessionRef::id(m.agent, m.session))),
        harness: session.agent_harness(local),
    }
}

/// A page of turns running backwards from `before`, or from the newest turn when it is `None`.
/// `None` means this pane has no transcript open at all.
pub fn page(journal: &Open, pane: &str, before: Option<&str>, fresh: bool) -> Option<ServerMsg> {
    let guard = journal.lock().unwrap();
    Some(ServerMsg::convo(
        pane,
        guard.as_ref()?.page_before(before, PAGE),
        fresh,
    ))
}

/// The first message a re-opened transcript sends the client.
///
/// **A page merges by prepending what the client does not recognise**, which is a rule written for
/// `convo.load` — that pages *backwards*, so everything unknown in it really is older. Re-opening
/// the transcript a client is already holding pages *forwards*: what it is missing is whatever was
/// written while the pump was down, and a page files those at the top, above a conversation from
/// hours earlier, on a view pinned to the bottom. The turn is then recorded as delivered and never
/// re-sent, so it is not lost so much as permanently misfiled — which is exactly how it was
/// reported: an answer that never appeared while every later turn arrived perfectly well.
///
/// Clients already installed on phones cannot be fixed from here, so the node does not send them a
/// page it knows they will misfile. The turns go out as `convo.turn` instead, which replaces by id
/// and **appends** the rest — the shape the tail already uses, so nothing on the wire is new.
///
/// Only while the two still overlap. A gap wide enough that nothing in the page is on the client's
/// screen cannot be ordered from either end, and that is a replacing page saying so.
///
/// **And only for a socket that is a screen.** A hub's record of this transcript is a fan-out cache
/// no operator is looking at: its clients arrive one at a time, each holding nothing, and each is
/// handed whatever this delivery is. A revision carries no `cursor` and no `more`, so a client
/// given one can never reach anything older than the window it opened on — and that window covers
/// less of the conversation the longer the transcript grows, which is how it was reported: *"every
/// time I look at it there seems to be less history"* (#464). So a relay is paged, every time.
///
/// Not `fresh`, which would take a client's own paged-back history away on every joiner. Whether
/// this page replaces what a client holds is the *hub's* to decide and it already decides it —
/// `relay::first_page` marks the first page each client is handed and leaves every later one to
/// merge by id.
fn reopened(
    journal: &Open,
    showing: Option<&[String]>,
    relayed: bool,
) -> Option<kampr_core::conversation::Update> {
    use kampr_core::conversation::Update;
    let Some(ids) = showing else {
        return page_update(journal, None, true);
    };
    if relayed {
        return page_update(journal, None, false);
    }
    let turns = journal.lock().unwrap().as_ref()?.page_before(None, PAGE).turns;
    match turns.iter().any(|turn| ids.contains(&turn.id)) {
        true => Some(Update::Turns(turns)),
        false => page_update(journal, None, true),
    }
}

/// A page of the open transcript as an update: `fresh` is what the client is told it replaces.
fn page_update(
    journal: &Open,
    before: Option<&str>,
    fresh: bool,
) -> Option<kampr_core::conversation::Update> {
    use kampr_core::conversation::Update;
    let guard = journal.lock().unwrap();
    let page = guard.as_ref()?.page_before(before, PAGE);
    Some(match fresh {
        true => Update::Page(page),
        false => Update::Older(page),
    })
}

/// What a pane has to keep for its conversation to be the same conversation: the harness, the
/// working directory, and the session inside them. A change to any of the three is a different
/// transcript, and the one the client is holding has to be taken off the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handle {
    agent: Option<String>,
    cwd: Option<String>,
    /// The pane this handle is for: the key of the node's own record of what it was last seen on.
    pane: String,
    identity: Identity,
}

type Look = Box<dyn Fn(&str) -> Identity + Send>;

/// The session marker, asked for separately from [`Identity`] and deliberately so: it carries what
/// *describes* a session rather than what identifies one, and putting it where the pump compares
/// would tear a conversation down every time the harness went from busy to idle.
type Describe = Box<dyn Fn(&str) -> Option<SessionMarker> + Send>;

pub struct ConvoCtx {
    pub journals: Arc<Journals>,
    /// This node's own, and the only reason the pump needs it: `pastes/` under it is what tells a
    /// path in the operator's own turn from a path they typed (`pasted::Shown`).
    pub state_dir: PathBuf,
    pub panes: Arc<PaneRegistry>,
    pub herd: watch::Receiver<Arc<HerdModel>>,
    pub identity: Look,
    pub describe: Describe,
    pub wire: Arc<Wire>,
    pub global: String,
    pub local: String,
    /// Everything this pane's conversation last cost to open, which on a re-watch is everything
    /// this pump does not have to do again.
    pub warm: Warmth,
    pub held: Held,
    pub followed: Followed,
    /// Whether the far end of this socket is a hub relaying to clients of its own rather than a
    /// screen. See [`reopened`].
    pub relayed: bool,
    pub hooks: Arc<crate::hooks::Hooks>,
}

/// A terminal pane's conversation: its transcript, its live preview and its hooks, behind the
/// seam. The pump is its inside; what it cannot do structurally it does not declare.
pub struct TerminalClaude(ConvoCtx);

/// The seam's source for a terminal pane: one per watch, holding the context the pane's
/// conversation runs on.
pub struct PaneSource(Mutex<Option<ConvoCtx>>);

impl PaneSource {
    pub fn new(ctx: ConvoCtx) -> Self {
        Self(Mutex::new(Some(ctx)))
    }
}

#[async_trait::async_trait]
impl kampr_core::conversation::Source for PaneSource {
    fn kind(&self) -> &'static str {
        "pane"
    }
    async fn open(
        &self,
        _pane: &str,
    ) -> Result<Box<dyn kampr_core::conversation::Conversation>, kampr_core::conversation::Refusal> {
        Ok(Box::new(TerminalClaude(
            self.0.lock().unwrap().take().ok_or_else(|| {
                kampr_core::conversation::Refusal::new("this pane's conversation is closed")
            })?,
        )))
    }
    async fn create(
        &self,
        _new: kampr_core::conversation::NewSession,
    ) -> Result<String, kampr_core::conversation::Refusal> {
        Err(kampr_core::conversation::Refusal::new(
            "a terminal pane's conversation is its harness's, not one to create",
        ))
    }
    async fn resumable(&self, _cwd: Option<&std::path::Path>) -> Vec<kampr_core::conversation::Stored> {
        Vec::new()
    }
    async fn end(
        &self,
        _pane: &str,
        _how: kampr_core::conversation::Ending,
    ) -> Result<(), kampr_core::conversation::Refusal> {
        Err(kampr_core::conversation::Refusal::new(
            "a terminal pane's conversation ends with its harness",
        ))
    }
}

#[async_trait::async_trait]
impl kampr_core::conversation::Conversation for TerminalClaude {
    async fn run(
        self: Box<Self>,
        commands: tokio::sync::mpsc::Receiver<kampr_core::conversation::Command>,
        emit: kampr_core::conversation::Emit,
    ) {
        pump(self.0, commands, emit).await;
    }
}

/// What a terminal pane's conversation can do, as the harness the pane runs says it: what it
/// takes from the pane by a command is declared, and what it does only by a key the operator
/// types at the terminal is not.
fn terminal_abilities(agent: Option<&str>) -> kampr_core::conversation::Abilities {
    use kampr_core::conversation::abilities::{AskAbility, Fact, Stream};
    let mut abilities = kampr_core::conversation::Abilities::default();
    abilities.streams.insert(Stream::Text);
    abilities.facts.insert(Fact::Trouble);
    if agent == Some("claude") {
        abilities.asks.insert(AskAbility::Permission);
        abilities.asks.insert(AskAbility::Always);
        abilities.asks.insert(AskAbility::EditInput);
        abilities.asks.insert(AskAbility::Question);
        abilities.asks.insert(AskAbility::FreeText);
        abilities.asks.insert(AskAbility::Plan);
        abilities.streams.insert(Stream::TaskOutput);
        abilities.streams.insert(Stream::SubLive);
    }
    if stops_by_escape(agent) {
        abilities.steer.insert(kampr_core::conversation::Steer::Interrupt);
    }
    abilities
}

/// The harnesses whose permission mode is on the screen and moved by its own key.
fn moves_by_mode(agent: Option<&str>) -> bool {
    agent == Some("claude")
}

/// Whether the pane's Claude was started able to bypass permissions, which puts it in its cycle.
fn bypasses(now: &Handle) -> bool {
    let Some(process) = now.identity.harness.process() else {
        return false;
    };
    kampr_proc::Table::argv(&kampr_proc::here(), process.pid).is_some_and(|args| {
        args.iter()
            .any(|a| a.ends_with("dangerously-skip-permissions") || a == claude_mode::BYPASS)
    })
}

/// The harnesses one Escape stops a turn of, keeping whatever is half-typed in the box (#700, #701).
fn stops_by_escape(agent: Option<&str>) -> bool {
    matches!(agent, Some("claude" | "codex"))
}

fn run_state(status: AgentStatus) -> kampr_core::conversation::RunState {
    use kampr_core::conversation::RunState;
    match status {
        AgentStatus::Working => RunState::Running,
        AgentStatus::Blocked => RunState::Waiting,
        _ => RunState::Idle,
    }
}

/// One pane's transcript for one client: the initial page, then the tail.
///
/// Turns arrive **revised, not appended** — `Journal::poll` returns what the last read added *or
/// changed*, so a tool turn comes back under its own id when its result lands. A client that
/// appends renders every tool twice, which is why the wire says match by id and replace.
pub async fn pump(
    ctx: ConvoCtx,
    mut commands: tokio::sync::mpsc::Receiver<kampr_core::conversation::Command>,
    mut emit: kampr_core::conversation::Emit,
) {
    let ConvoCtx {
        journals,
        state_dir,
        panes,
        mut herd,
        identity,
        describe,
        wire,
        global,
        local,
        warm,
        held,
        followed,
        relayed,
        hooks,
    } = ctx;
    let journal = warm.lock().unwrap().journal.clone();
    let mut hook_moved = hooks.subscribe();
    let mut installs = hooks.subscribe_installs();
    let mut heard = hooks.heard();
    let mut hooked_live = HookedLive::default();
    let mut hooks_told: Option<(Option<PathBuf>, Option<u32>)> = None;

    let mut tail = Tail::default();
    let mut sub = Tail::default();
    let mut dirs = Dirs::default();
    let mut dirs_key = None;
    let mut frames = panes.frames(&local);
    let mut follow = Paced::new(FOLLOW_FLOOR);
    let mut desk_read = Paced::new(DESK_FLOOR);
    let mut desk_blank = 0usize;
    let mut desk_dialog = false;
    let mut live_read = Paced::new(LIVE_POLL);
    let mut screen_facets = Paced::new(LIVE_POLL);
    let mut look = Paced::new(RETRY_EVERY);
    let mut was_live = false;
    let mut was_asking = false;
    let mut live_settle = false;
    let mut follow_net = Instant::now();
    let mut recheck_at = Instant::now() + RESOLVE_EVERY;
    let mut retry_at = Instant::now() + RETRY_EVERY;

    // Where the pump before this one got to, which on a re-watch is a transcript already found,
    // already parsed and already folded (#409). A cold pane answers `None` to both and everything
    // below runs exactly as it did.
    let (mut opened, mut handle) = {
        let warm = warm.lock().unwrap();
        (warm.opened.clone(), warm.handle.clone())
    };
    // The conversation still has to be *sent*: this pump has shown this client nothing, and the
    // resolve below is the only thing that would have. One shot, and only while the handle it was
    // kept under is still the handle the pane is on.
    let mut inherited = opened.is_some();
    // The last session this pane was *seen* on, which is not the same as the last handle it had.
    // An agent quit and run again in the same terminal passes through a tick that names nothing
    // at all — the process is gone and there is no marker to read — so a rule comparing two
    // neighbouring handles saw `A -> none` and then `none -> B`, was certain of neither, and left
    // the first session's conversation on the screen for the reader to page and be refused.
    let mut named = handle.as_ref().and_then(|h| h.identity.announced.clone());
    let mut named_by = handle.as_ref().and_then(namer);
    let mut due = true;
    let mut misses = 0u32;
    let mut emptied = false;
    // What the transcript's own records say is going wrong, and what the client last was told —
    // the hooks' `StopFailure` is folded in at the telling, because the transcript is the side
    // that also says when it is over.
    let mut transcript_trouble: Option<kampr_journal::Trouble> = None;
    let mut trouble_out: Option<kampr_core::conversation::Trouble> = None;
    let mut tasks_out: Vec<kampr_core::conversation::Task> = Vec::new();
    // The task output files this pump has taken up: the file, how much of it is sent, and the
    // tool it runs under, where one names it.
    let mut task_files: std::collections::HashMap<String, (PathBuf, u64, Option<String>)> =
        std::collections::HashMap::new();
    let mut live = Watch::default();
    let mut was_working = false;
    let mut desk = ComposerFeed::default();
    let mut screen_seen: Option<&'static str> = None;

    let herd_pane = kampr_core::split_view(&global).0.to_string();
    let mut declared = herd.borrow().pane(&herd_pane).and_then(|p| p.agent.clone());
    if !emit(kampr_core::conversation::Update::Abilities(terminal_abilities(
        declared.as_deref(),
    ))) {
        return;
    }
    let mut state_out = None;
    let mut stopped: Option<Instant> = None;
    let mut mode_out: Option<&'static str> = None;
    loop {
        let now = pane_of(&herd, &herd_pane, &identity, &local);
        if now.agent != declared && stops_by_escape(now.agent.as_deref()) {
            declared = now.agent.clone();
            if !emit(kampr_core::conversation::Update::Abilities(terminal_abilities(
                declared.as_deref(),
            ))) {
                return;
            }
        }
        // A harness whose only handle on its session is the environment its tools carry (pi)
        // names it only while a tool is running; between tools the marker reads nothing, and
        // re-resolving by directory would latch onto whoever ran last in it. Keep the session the
        // pane was last seen on, for as long as the pane is the same, until the marker names a
        // different one.
        let now = if now.identity.announced.is_none()
            && journals.sticky(now.agent.as_deref())
            && !matches!(now.identity.harness, Harness::Absent)
            && let Some(h) = handle.as_ref()
            && h.agent == now.agent
            && h.cwd == now.cwd
            && h.identity.announced.is_some()
        {
            let mut now = now;
            now.identity.announced = h.identity.announced.clone();
            now
        } else {
            now
        };
        let status = status_of(&herd, &herd_pane);
        if stops_by_escape(now.agent.as_deref()) && state_out != Some(run_state(status)) {
            state_out = Some(run_state(status));
            if !emit(kampr_core::conversation::Update::State(run_state(status))) {
                return;
            }
        }
        if mode_out.is_some() && !moves_by_mode(now.agent.as_deref()) {
            mode_out = None;
            if !emit(kampr_core::conversation::Update::Controls(Vec::new())) {
                return;
            }
        }
        let working = status == AgentStatus::Working;
        // A pane waiting on the operator is not a pane that has stopped. Its screen may be the
        // only account of the message it is asking about: a harness that writes nothing down
        // until the request is answered leaves nothing else (#42 — and #539 for the Claude that
        // no longer waits, which does not make the rule safe to drop, only quieter). Withdrawing
        // the preview there took that message off the conversation at the one moment the operator
        // needed it (#410).
        let asking = status == AgentStatus::Blocked;
        // A harness whose screen is the only state signal is working when its screen says so, and
        // the screen says it between the ticks that read it. The read runs on the live poll below
        // and nowhere else, so this is what makes that poll run for a pane herdr never sees move.
        let screen_working = screen_seen == Some("busy");
        let live_now = working || asking || screen_working;
        // A turn that ends without the status moving is covered by the transcript catching up,
        // but a turn the operator interrupts leaves its half-written text on the screen forever —
        // so leaving `working` withdraws whatever is showing.
        //
        // The transcript is read first, and in this order deliberately: the harness writes the
        // record and *then* goes idle, so withdrawing before that read leaves the client with
        // neither the preview nor its replacement for as long as the follow tick takes to notice.
        if (!live_now || opened.is_none()) && live.showing() {
            let (ok, news) = flush(&journal, &mut emit, &held).await;
            apply_news(&mut transcript_trouble, news);
            if !ok {
                return;
            }
            if send_live(&mut emit, live.stop(), &held).is_err() {
                return;
            }
        }
        // The harness moved, the directory moved, the *session inside them* moved, or the file
        // went away: whatever is open is the wrong conversation. A pane whose agent was quit and
        // restarted looks identical in every field but the process, which is why the process is
        // in the handle.
        if handle.as_ref() != Some(&now) || opened.as_deref().is_some_and(|p| !p.is_file()) {
            let elsewhere = moved(named.as_ref(), now.identity.announced.as_ref());
            let unnamed = named.is_none() && now.identity.announced.is_some();
            let closed = closing(&now, named_by.as_ref());
            if let Some(session) = now.identity.announced.clone() {
                named = Some(session);
                named_by = namer(&now);
            }
            handle = Some(now.clone());
            opened = None;
            inherited = false;
            release(&journal, &held);
            // A transcript found by directory was opened under no name, so a pane that then names
            // a session has nothing to disagree with, and the run before it in the same directory
            // stayed on the screen. Retiring it costs at worst a re-page of the same transcript.
            let elsewhere = elsewhere || unnamed && held.lock().unwrap().is_some();
            {
                let mut warm = warm.lock().unwrap();
                warm.handle = handle.clone();
                warm.forget();
            }
            // The pane named a *different* session, so what the client is holding
            // belongs to the one before it — and the replacement does not exist for
            // as long as it takes to send a first message (#259, #311). Waiting for
            // one leaves the previous conversation on the screen taking no new turns,
            // which is the panel that will not update (#260).
            //
            // Or the pane has no harness at all, which is the case `elsewhere` cannot see: it
            // compares two announcements and a pane whose agent was quit announces nothing, so
            // `something -> nothing` retired nothing and the conversation of a session that had
            // ended stayed on the screen — until another one opened, or for good. `Absent` is
            // this node having looked in procfs and found no harness, which is a fact and not
            // the absence of one, and a pane with no harness has no conversation.
            let gone = matches!(now.identity.harness, Harness::Absent) || closed;
            if (elsewhere || gone) && !retire(&mut emit, &held) {
                return;
            }
            due = true;
            misses = 0;
            emptied = false;
            screen_seen = None;
        }
        // Off the handle on every pass rather than when it moves: a re-watch inherits a handle
        // that has not moved (#409), and readers chosen only on a move were never chosen there,
        // so a pane watched again published nothing of its box.
        let agent = handle.as_ref().and_then(|h| h.agent.as_deref());
        let composer: Option<ComposerReader> = journals.composer(agent);
        let queued = journals.queued(agent);
        let screen_status = journals.status(agent);

        // **An inherited transcript is only this pane's if the pane still resolves to it** — and
        // that is only in doubt where the handle cannot answer. A harness that names its session
        // has already been compared above: `/clear` mints a new id and rewrites the pane's marker
        // in place before the next prompt is submitted (#393), so the handle moved and took the
        // transcript with it. A harness that names nothing is resolved by *working directory*,
        // where a new transcript leaves the handle identical — and serving the old one would be
        // the conversation showing one session while the terminal beside it shows another.
        //
        // Asked only there, because asking is not free: re-deriving from a directory reads the
        // head and the tail of every candidate in it, measured at **290 ms** against the 55 ms the
        // whole warm re-open otherwise costs (#412).
        if inherited && now.identity.announced.is_none() && opened != located(&journals, &now) {
            inherited = false;
            opened = None;
            release(&journal, &held);
            warm.lock().unwrap().forget();
            due = true;
        }

        // Both checks above are what [`Warm`] means by `opened` and `handle` saying the transcript
        // below is still the right transcript. Until they have run, this pump has said nothing
        // about the parse it inherited, and [`Warm::confirmed`] is what stops `convo.load` paging
        // it in the meantime.
        warm.lock().unwrap().confirmed = true;

        // A pane starting a turn is about to have a transcript whether or not it had one before,
        // so the retries a fresh session already spent looking for a file that did not exist yet
        // are given back. Without this a first message waits out [`RESOLVE_EVERY`].
        if working && !was_working && opened.is_none() {
            due = true;
            misses = 0;
        }
        was_working = working;

        if look.due() {
            look.ran();
            if opened.is_some() {
                recheck(&journals, &now, &mut opened, &journal, &held, &warm).await;
                due = true;
            } else if misses < FAST_RETRIES {
                due = true;
            }
        }
        if Instant::now() >= recheck_at {
            recheck_at = Instant::now()
                + if dirs.watching() {
                    RECHECK_NET
                } else {
                    RESOLVE_EVERY
                };
            recheck(&journals, &now, &mut opened, &journal, &held, &warm).await;
            due = true;
        }
        if !dirs.watching() && opened.is_none() && misses < FAST_RETRIES && Instant::now() >= retry_at {
            due = true;
        }

        // A closing harness is left with nothing open: the directory would answer for it with
        // whichever transcript there is newest (#476, #664).
        if due && opened.is_none() && !closing(&now, named_by.as_ref()) {
            retry_at = Instant::now() + RETRY_EVERY;
            due = false;
            match resolve(&journals, &state_dir, &now) {
                // A pane naming a session that has written nothing, or running no harness, has an
                // empty conversation, and the client may hold another one this pump never sent: a
                // phone that reconnected, or a hub relaying for one. Nothing names those turns to
                // withdraw, so an empty `fresh` page is the only thing that takes them off before
                // the first prompt is written.
                None if !emptied && settled_empty(&journals, &now) => {
                    misses += 1;
                    emptied = true;
                    if !empty(&mut emit, &held) {
                        return;
                    }
                }
                None => misses += 1,
                Some(fresh) => {
                    misses = 0;
                    let path = fresh.path().to_path_buf();
                    // Which transcript a pane is being served, and on the strength of which
                    // handle. Nothing recorded this: a pane served the *wrong* conversation left
                    // no trace at all, so an operator who saw a stale panel could only argue
                    // about it from file timestamps afterwards and never establish what the node
                    // actually opened. The audit records that a pane was watched and not what
                    // answered — the #233 shape, where every surface looks healthy and one of the
                    // answers behind them is wrong.
                    tracing::info!(
                        pane = %global,
                        transcript = %path.display(),
                        handle = if now.identity.announced.is_some() { "session" } else { "cwd" },
                        "conversation opened",
                    );
                    opened = Some(path.clone());
                    emptied = false;
                    inherited = false;
                    *journal.lock().unwrap() = Some(fresh);
                    warm.lock().unwrap().opened = opened.clone();
                    task_files.clear();
                    let (delivered, news) =
                        deliver(&journal, &mut emit, &held, &path, relayed, &mut hooked_live).await;
                    apply_news(&mut transcript_trouble, news);
                    if !delivered
                        || !publish_facets(
                            &warm,
                            &journals,
                            &mut emit,
                            &path,
                            now.agent.as_deref(),
                            describe(&local),
                        )
                        .await
                    {
                        return;
                    }
                }
            }
        }

        // A pump that inherited an open transcript has done none of the above, so nothing has put
        // the conversation on this client's socket. The reader gets it now — off a parse and a
        // fold that already exist, which is the whole of what warmth buys.
        if std::mem::take(&mut inherited)
            && let Some(path) = opened.clone()
        {
            let (delivered, news) =
                deliver(&journal, &mut emit, &held, &path, relayed, &mut hooked_live).await;
            apply_news(&mut transcript_trouble, news);
            if !delivered
                || !publish_facets(
                    &warm,
                    &journals,
                    &mut emit,
                    &path,
                    now.agent.as_deref(),
                    describe(&local),
                )
                .await
            {
                return;
            }
        }

        let key = (now.agent.clone(), now.cwd.clone(), opened.clone());
        let key_moved = dirs_key.as_ref() != Some(&key);
        dirs.follow(
            || {
                let mut list = journals.watched(now.agent.as_deref(), now.cwd.as_deref().map(Path::new));
                if let Some(parent) = opened.as_deref().and_then(Path::parent)
                    && !list.iter().any(|d| d == parent)
                {
                    list.push(parent.to_path_buf());
                }
                list
            },
            key_moved,
        );
        dirs_key = Some(key);
        if tail.follow(opened.as_deref()) {
            follow.owe();
        }
        if sub.follow(followed_path(&followed).as_deref()) {
            follow.owe();
        }
        if frames.is_none() {
            frames = panes.frames(&local);
        }

        if follow.due() {
            follow.ran();
            follow_net = Instant::now()
                + match opened.is_none() || tail.watching() {
                    true => SAFETY_NET,
                    false => POLL,
                };
            // The launched conversation the reader has open, on the same tick and by the same
            // rule as the pane's own: whatever it has grown by, under its own name so nothing
            // files a subagent's words as the parent's.
            match drain_sub(&followed).await {
                Some((id, turns)) if !turns.is_empty() => {
                    if !emit(kampr_core::conversation::Update::SubTurns { id, turns }) {
                        return;
                    }
                }
                _ => {}
            }
            // The shells the agent runs write their output to the per-user tmp task directory,
            // not beside the transcript (#649), and a watched one is read for its growth.
            if let Some(path) = opened.clone()
                && !tasks_tick(&path, &hooks, &herd_pane, &mut emit, &mut task_files).await
            {
                return;
            }
            match drain(&journal).await {
                Ok((mut turns, news)) if !turns.is_empty() => {
                    apply_news(&mut transcript_trouble, news);
                    // A record that carries the words the preview is showing replaces it in
                    // this frame. Left to the next screen read, the client files the record
                    // under a preview still standing and draws the message twice until then (#554).
                    if live.showing() && superseded(&journal, &panes, &local) {
                        live.stop();
                        turns.insert(0, kampr_journal::retired());
                    }
                    hooked_live.record(&turns);
                    if hooked_live.superseded() {
                        turns.insert(0, kampr_journal::retired());
                    }
                    holding(&held, &turns);
                    if !emit(kampr_core::conversation::Update::Turns(turns)) {
                        return;
                    }
                }
                Ok((_, news)) => {
                    apply_news(&mut transcript_trouble, news);
                }
                Err(e) => {
                    debug!(pane = %global, error = %e, "transcript unreadable; re-deriving");
                    opened = None;
                    release(&journal, &held);
                    warm.lock().unwrap().forget();
                    due = true;
                    continue;
                }
            }
            screen_facets.owe();
        }

        // What is going wrong with the turn, from the transcript's own records and from the
        // hooks' `StopFailure` folded onto them, sent only when it moves: a trouble is a
        // standing notice, not a stream. The hooks clear it of their own accord — a new prompt,
        // a `Stop`, a `SessionEnd` — so a pane whose transcript has not been written yet can
        // still be told its turn failed.
        let current = trouble_now(transcript_trouble.as_ref(), &hooks, &herd_pane);
        if current != trouble_out {
            if !emit(kampr_core::conversation::Update::Trouble(current.clone())) {
                return;
            }
            trouble_out = current;
        }
        let wanted = tasks_now(&hooks, &herd_pane);
        if wanted != tasks_out {
            if !emit(kampr_core::conversation::Update::Tasks(wanted.clone())) {
                return;
            }
            tasks_out = wanted;
        }

        // What the harness wrote down beside the turns moves while the turns do: a prompt the
        // operator queues mid-turn is a record like any other, and it is one the client cannot
        // see any other way until the harness gets round to it. The fold reads what the
        // transcript has grown by, and answers `None` when nothing it carries has moved.
        if screen_facets.due() {
            screen_facets.ran();
            if let Some(path) = opened.clone()
                && let Some(moved) = refold(
                    &warm,
                    &path,
                    describe(&local),
                    waiting(&panes, &local, queued),
                    screen_seen,
                )
                .await
                && !emit(kampr_core::conversation::Update::Facets(moved))
            {
                return;
            }
        }

        // What is in the pane's own box, read off the grid the client is already streaming —
        // a walk of the rows and no I/O — and published only when it moves. Not held for a
        // transcript: the reply box takes this up as it is typed, and a fresh session's first
        // message is typed before anything is written down.
        // The box is redrawn when a dialog closes, often before the pane stops being blocked, and
        // that frame was read as no box: the dialog going is a read of its own.
        let dialog = asking || hooks.question(&herd_pane).is_some();
        if dialog != desk_dialog {
            desk_dialog = dialog;
            desk_read.owe();
        }
        if composer.is_some() && desk_read.due() {
            if wire.outbox().congested() {
                desk_read.owe_after(DESK_POLL);
            } else {
                desk_read.ran();
                if let Some(now_on) = panes
                    .screen(&local)
                    .filter(|_| moves_by_mode(now.agent.as_deref()) && !dialog)
                    .and_then(|screen| claude_mode::shown(&screen.rows))
                    && mode_out != Some(now_on)
                {
                    mode_out = Some(now_on);
                    let control = claude_mode::control(now_on, bypasses(&now));
                    if !emit(kampr_core::conversation::Update::Controls(vec![control])) {
                        return;
                    }
                }
                let line = desk_line(&panes, &local, composer, now.agent.as_deref(), dialog);
                // A box is published as gone only after `GONE_AFTER` readings without it, because
                // Claude's caret leaves the box for the frame it repaints in (#552). Those readings
                // are taken at the old poll's pace even when no further frame comes, or a box that
                // went with the last frame would never be published as gone.
                desk_blank = if line.is_some() { 0 } else { desk_blank + 1 };
                if line.is_none() && desk_blank < kampr_journal::GONE_AFTER {
                    desk_read.owe_after(DESK_POLL);
                }
                if let Some(moved) = desk.moved(line)
                    && !emit(kampr_core::conversation::Update::Composer(moved))
                {
                    return;
                }
            }
        }

        // A preview is the one thing on this socket that can be dropped without loss: the record
        // behind it is still coming, and a client that is already behind does not want a fifth
        // revision of a message it has not drawn yet.
        // A hooked pane's live turn is what Claude said it drew (#628), never the screen's lift.
        let hooked = hooks.hooked(&herd_pane);
        let reading_live = opened.is_some() && (live_now || screen_status.is_some());
        if reading_live && (!was_live || asking != was_asking) {
            live_read.owe();
            live_settle = true;
        }
        was_live = reading_live;
        was_asking = asking;
        if reading_live && live_read.due() {
            if wire.outbox().congested() {
                live_read.owe_after(LIVE_POLL);
            } else {
                live_read.ran();
                // A block is judged by comparing two readings (`Watch::observe`): a still one on a
                // pane that is asking is shown, a still one on a working pane is not. A screen that
                // stopped with the frame just read sends no other, so one more reading follows at
                // the old pace.
                if std::mem::take(&mut live_settle) {
                    live_read.owe_after(LIVE_POLL);
                }
                let before = screen_seen;
                let change = match panes.screen(&local) {
                    Some(screen) => {
                        let borrowed: Vec<&str> = screen.rows.iter().map(String::as_str).collect();
                        if let Some(reader) = screen_status {
                            screen_seen = reader(&borrowed);
                        }
                        let seen = match hooked {
                            true => None,
                            false => journal
                                .lock()
                                .unwrap()
                                .as_ref()
                                .and_then(|j| j.preview(&borrowed)),
                        };
                        live.observe(seen, asking)
                    }
                    None => live.stop(),
                };
                if send_live(&mut emit, change, &held).is_err() {
                    return;
                }
                if screen_seen != before {
                    screen_facets.owe();
                }
            }
        }

        let change = match hooked && opened.is_some() {
            true => hooked_live.next(hooks.live(&herd_pane)),
            false => hooked_live.next(None),
        };
        if send_live(&mut emit, change, &held).is_err() {
            return;
        }

        if now.agent.as_deref() == Some("claude") {
            let marker = describe(&local);
            let claude = marker.as_ref().map(|m| m.pid);
            let project = marker
                .and_then(|m| m.cwd)
                .or_else(|| now.cwd.clone().map(PathBuf::from));
            let told = (project, claude);
            if hooks_told.as_ref() != Some(&told) {
                if !emit(kampr_core::conversation::Update::ClaudeHooks(
                    hooks.seam_frame(told.0.as_deref(), claude),
                )) {
                    return;
                }
                hooks_told = Some(told);
            }
        }

        let wants_frames = (composer.is_some() && !desk_read.owed())
            || (reading_live && !live_read.owed())
            || (queued.is_some() && opened.is_some() && !screen_facets.owed());
        let owed = [
            Some(&follow),
            composer.is_some().then_some(&desk_read),
            reading_live.then_some(&live_read),
            Some(&screen_facets),
            Some(&look),
        ]
        .into_iter()
        .flatten()
        .filter_map(Paced::at)
        .min();
        let follow_at = match (sub.path().is_some() && !sub.watching(), follow_net) {
            (true, net) => net.min(Instant::now() + POLL),
            (false, net) => net,
        };
        let resolve_at = match !dirs.watching() && opened.is_none() && misses < FAST_RETRIES {
            true => recheck_at.min(retry_at),
            false => recheck_at,
        };
        let following = sub.path().map(Path::to_path_buf);
        tokio::select! {
            changed = herd.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            _ = tail.changed() => follow.owe(),
            _ = sub.changed() => follow.owe(),
            _ = switched(&followed, following.as_deref()) => follow.owe(),
            _ = tokio::time::sleep_until(follow_at) => follow.owe(),
            _ = dirs.changed() => {
                look.owe();
                screen_facets.owe();
                follow.owe();
            }
            woke = wake::frame(frames.as_ref(), FRAME_NET, DESK_POLL), if wants_frames => {
                match (woke, frames.as_mut()) {
                    (true, Some(frames)) => frames.seen(),
                    _ => frames = panes.frames(&local),
                }
                desk_read.owe();
                live_read.owe();
                live_settle = true;
                if queued.is_some() {
                    screen_facets.owe();
                }
            }
            _ = wake::until(owed) => {}
            _ = tokio::time::sleep_until(resolve_at) => {}
            moved = hook_moved.changed() => {
                if moved.is_err() {
                    return;
                }
            }
            moved = installs.changed() => {
                if moved.is_err() {
                    return;
                }
                hooks_told = None;
            }
            said = heard.recv() => match said {
                Ok((pane, text)) if pane == herd_pane => {
                    if !emit(kampr_core::conversation::Update::Heard(text)) {
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                _ => {}
            },
            command = commands.recv() => {
                match command {
                    None => return,
                    Some(kampr_core::conversation::Command::Older { before }) => {
                        if let Some(page) = page_update(&journal, before.as_deref(), false) {
                            if !emit(page) {
                                return;
                            }
                        } else if !emit(kampr_core::conversation::Update::Missing(
                            "no conversation open for this pane".into(),
                        )) {
                            return;
                        }
                    }
                    Some(kampr_core::conversation::Command::Find { query, cap }) => {
                        if let Some(found) =
                            journal.lock().unwrap().as_ref().map(|j| j.search(&query, cap))
                        {
                            if !emit(kampr_core::conversation::Update::Found { query, found }) {
                                return;
                            }
                        } else if !emit(kampr_core::conversation::Update::Missing(
                            "no conversation open for this pane".into(),
                        )) {
                            return;
                        }
                    }
                    Some(kampr_core::conversation::Command::Sub { id, before }) => {
                        let sub = opened
                            .clone()
                            .and_then(|transcript| journals.open_sub(&id, &transcript).ok());
                        if let Some(sub) = sub {
                            let mut sub = crate::pasted::Shown::over(sub, &state_dir);
                            if sub.poll().is_err() {
                                tracing::debug!(pane = %global, "a launched conversation is unreadable");
                            } else if emit(kampr_core::conversation::Update::SubPage {
                                id: id.clone(),
                                page: sub.page_before(before.as_deref(), SUB_PAGE),
                            }) {
                                *followed.lock().unwrap() = Some((id, sub));
                            } else {
                                return;
                            }
                        } else if !emit(kampr_core::conversation::Update::Missing(
                            if opened.is_none() {
                                "this pane has no conversation".into()
                            } else {
                                "no such conversation".into()
                            },
                        )) {
                            return;
                        }
                    }
                    Some(kampr_core::conversation::Command::Steer(
                        kampr_core::conversation::Steer::Interrupt,
                        _,
                    )) if stops_by_escape(now.agent.as_deref()) => {
                        // At rest an Escape arms the rewind and the next one opens it (#700, #701),
                        // and a status lags the stop it follows.
                        if status_of(&herd, &herd_pane) == AgentStatus::Working
                            && stopped.is_none_or(|at| at.elapsed() >= STOP_AGAIN)
                        {
                            stopped = Some(Instant::now());
                            let escape = Input::Keys(vec!["Escape".into()]);
                            if let Written::Done(Err(e)) = panes.send(&local, escape, Source::Terminal).await
                                && !emit(kampr_core::conversation::Update::Failed(format!("{e:#}")))
                            {
                                return;
                            }
                        }
                    }
                    Some(kampr_core::conversation::Command::Set { control, value })
                        if control == claude_mode::CONTROL && moves_by_mode(now.agent.as_deref()) =>
                    {
                        let standing = || match status_of(&herd, &herd_pane) {
                            AgentStatus::Blocked => claude_mode::Standing::Asking,
                            _ if hooks.question(&herd_pane).is_some() => claude_mode::Standing::Asking,
                            AgentStatus::Working => claude_mode::Standing::Working,
                            _ => claude_mode::Standing::Rest,
                        };
                        let wanted = value.as_str().unwrap_or_default();
                        if let Err(why) =
                            claude_mode::set(&panes, &local, wanted, bypasses(&now), standing).await
                            && !emit(kampr_core::conversation::Update::Failed(why))
                        {
                            return;
                        }
                        desk_read.owe();
                    }
                    Some(
                        kampr_core::conversation::Command::Steer(..)
                            | kampr_core::conversation::Command::Set { .. }
                            | kampr_core::conversation::Command::Act { .. }
                            | kampr_core::conversation::Command::Task { .. }
                            | kampr_core::conversation::Command::Say { .. }
                            | kampr_core::conversation::Command::Suggest { .. },
                    )
                    if !emit(kampr_core::conversation::Update::Missing(
                        "no conversation open for this pane".into(),
                    )) =>
                    {
                        return;
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Whether the transcript the pane resolves to now is still the one open, and if not, lets it go
/// so the next pass opens the new one. A `/clear` under a harness that names no session leaves
/// the handle as it was and opens a new file (#259), so this is the only thing that sees it.
///
/// Off the executor: under a working directory the answer reads the head and tail of every
/// candidate in it, measured at 290 ms (#412).
async fn recheck(
    journals: &Arc<Journals>,
    now: &Handle,
    opened: &mut Option<PathBuf>,
    journal: &Open,
    held: &Held,
    warm: &Warmth,
) {
    let (journals, handle) = (journals.clone(), now.clone());
    let Ok(latest) = tokio::task::spawn_blocking(move || located(&journals, &handle)).await else {
        return;
    };
    if latest != *opened {
        *opened = None;
        release(journal, held);
        warm.lock().unwrap().forget();
    }
}

fn followed_path(followed: &Followed) -> Option<PathBuf> {
    followed
        .lock()
        .unwrap()
        .as_ref()
        .map(|(_, j)| j.path().to_path_buf())
}

/// Resolves when the reader opens a different launched conversation, or closes the one it had.
/// `followed` is set by the session and nothing announces it, so this is looked at on the old
/// follow tick; it is a lock and a compare, and the pump itself stays parked.
async fn switched(followed: &Followed, from: Option<&Path>) {
    loop {
        tokio::time::sleep(POLL).await;
        if followed_path(followed).as_deref() != from {
            return;
        }
    }
}

/// Puts the open transcript on this client's socket: whatever it has grown by since the last read,
/// and then the conversation itself.
///
/// One path, because a pump that had to find and parse the file and a pump that inherited one
/// already parsed differ in what it *cost* and in nothing about what the reader is owed. A warm
/// pump that skipped this would sit on a socket that had been sent no conversation at all.
async fn deliver(
    journal: &Open,
    emit: &mut kampr_core::conversation::Emit,
    held: &Held,
    transcript: &Path,
    relayed: bool,
    live: &mut HookedLive,
) -> (bool, Vec<TroubleNews>) {
    // What the client is holding *of this transcript*, when this node knows. A page for a
    // transcript it is already showing merges into it; every other page replaces it. Read before
    // [`withdraw`], which takes the record.
    let showing_already = held
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(path, _)| path == transcript)
        .map(|(_, ids)| ids.clone());
    if !withdraw(emit, held, transcript) {
        return (false, Vec::new());
    }
    // The first read is the page the client is about to be sent, so it must not also arrive behind
    // it as a revision. On a warm pump it is the handful of records written while nobody was
    // watching; on a cold one it is the whole file. Its trouble news is handed back, because a
    // failure at the tail of a resumed session is exactly what the reader wanted to be told.
    let (_, news) = drain(journal).await.unwrap_or_default();
    match reopened(journal, showing_already.as_deref(), relayed) {
        Some(first) if emit(first.clone()) => {
            let turns: &[Turn] = match &first {
                kampr_core::conversation::Update::Page(p) => &p.turns,
                kampr_core::conversation::Update::Older(p) => &p.turns,
                kampr_core::conversation::Update::Turns(turns) => turns.as_slice(),
                _ => &[],
            };
            live.record(turns);
            // The other half of the same blind spot: which shape went out, and how much of it. A
            // page and a revision are the difference between a client drawing the conversation and
            // a client merging into one it is assumed to already have, and a pane reported as
            // showing nothing has no other way to be told apart from a pane sent nothing.
            let (kind, count) = match &first {
                kampr_core::conversation::Update::Page(p) => ("page", p.turns.len()),
                kampr_core::conversation::Update::Older(p) => ("page", p.turns.len()),
                kampr_core::conversation::Update::Turns(turns) => ("revision", turns.len()),
                _ => ("other", 0),
            };
            tracing::info!(kind, turns = count, "conversation delivered");
        }
        _ => return (false, news),
    }
    *held.lock().unwrap() = showing(journal);
    (true, news)
}

/// The facets that go with the conversation just delivered.
///
/// Off the executor: the fold's first read is the whole transcript (154 ms for 29.4 MB), which is
/// a cost a conversation opening can carry and a poll cannot. The fold is kept — across a
/// re-watch as well as across a tick (#409) — so every read after the first costs the records the
/// transcript has grown by.
///
/// A fold that has not moved answers nothing, which is the right answer to the client that has
/// been following it and the wrong one to a client that has just arrived: it has never seen these
/// facets. So an opening publishes what the fold last had when it has nothing newer. A harness
/// with nothing to say sends `{}` and the client draws nothing, so there is no case to suppress.
async fn publish_facets(
    warm: &Warmth,
    journals: &Journals,
    emit: &mut kampr_core::conversation::Emit,
    transcript: &Path,
    agent: Option<&str>,
    marker: Option<SessionMarker>,
) -> bool {
    // Absent on a cold open, and absent on a pump aborted while the fold was out on its blocking
    // read — which is the one way warmth can lose it, and a pane that then published no facets for
    // the rest of its life would be a worse bug than the one this fixes.
    let cold = {
        let mut warm = warm.lock().unwrap();
        match warm.facets.is_none() {
            true => {
                warm.facets = Some(journals.fold(agent));
                true
            }
            false => false,
        }
    };
    // No queue is read here: `publish_facets` runs where the pane's grid is not in hand, and the
    // facets tick fills one in within its own period. An opening that guessed `[]` would tell a
    // client the queue is empty a moment before saying it is not. The status is the same: a
    // screen read the grid is not in hand cannot make, and the first live tick sets it.
    let opening = match refold(warm, transcript, marker, None, None).await {
        Some(moved) => moved,
        None if cold => Facets::default(),
        None => warm
            .lock()
            .unwrap()
            .facets
            .as_ref()
            .map(FacetFeed::last)
            .unwrap_or_default(),
    };
    emit(kampr_core::conversation::Update::Facets(opening))
}

/// Sends whatever the transcript has grown by, if anything, and hands back the trouble news the
/// same read carried, so the caller can file it. A read that fails is left to the
/// follow tick, which re-derives the transcript rather than dropping a turn.
async fn flush(
    journal: &Open,
    emit: &mut kampr_core::conversation::Emit,
    held: &Held,
) -> (bool, Vec<TroubleNews>) {
    match drain(journal).await {
        Ok((turns, news)) if !turns.is_empty() => {
            holding(held, &turns);
            (emit(kampr_core::conversation::Update::Turns(turns)), news)
        }
        Ok((_, news)) => (true, news),
        Err(_) => (true, Vec::new()),
    }
}

fn superseded(journal: &Open, panes: &PaneRegistry, local: &str) -> bool {
    let Some(screen) = panes.screen(local) else {
        return true;
    };
    let rows: Vec<&str> = screen.rows.iter().map(String::as_str).collect();
    journal
        .lock()
        .unwrap()
        .as_ref()
        .is_none_or(|j| j.preview(&rows).is_none())
}

/// A live turn is a *revision* like any other, which is what lets it be withdrawn: the same id
/// with no blocks, and a client that matches by id and replaces is rid of it.
fn send_live(emit: &mut kampr_core::conversation::Emit, change: Change, held: &Held) -> Result<(), ()> {
    let turns = match change {
        Change::Held => return Ok(()),
        Change::Show(turn) => vec![turn],
        Change::Retire => vec![kampr_journal::retired()],
    };
    holding(held, &turns);
    match emit(kampr_core::conversation::Update::Turns(turns)) {
        true => Ok(()),
        false => Err(()),
    }
}

/// The prompts waiting behind the running turn, for a harness that draws them and records nothing.
///
/// Read on the same tick as the composer and off the same grid, so it costs a walk of the rows and
/// no I/O. `None` is a harness whose queue is in its own transcript — where the fold already has
/// it, and with every word rather than the row the screen had space for.
fn waiting(
    panes: &PaneRegistry,
    local: &str,
    reader: Option<kampr_journal::QueuedReader>,
) -> Option<Vec<kampr_journal::Queued>> {
    let reader = reader?;
    let screen = panes.screen(local)?;
    let rows: Vec<&str> = screen.rows.iter().map(String::as_str).collect();
    Some(reader(&rows))
}

/// What the pane's composer holds now, for a harness whose composer has been measured.
///
/// The keystroke that clears it rides back with the text rather than being looked up by the
/// client, because it is a per-harness *measurement* and the node is where measurements live — a
/// phone already installed cannot be corrected when a harness changes its mind about what empties
/// a box, and the three harnesses served here do not agree on it in the first place.
fn desk_line(
    panes: &PaneRegistry,
    local: &str,
    reader: Option<ComposerReader>,
    agent: Option<&str>,
    dialog: bool,
) -> Option<Composed> {
    let reader = reader?;
    if dialog {
        return None;
    }
    let screen = panes.screen(local)?;
    // Claude marks a dialog's focused option with the box's own `❯`, so the option rows under it
    // read as a half-typed line; a dialog drawn where the box was is not one.
    if crate::pending::detect_for(agent, &screen.rows.join("\n")).is_some() {
        return None;
    }
    let rows: Vec<&str> = screen.rows.iter().map(String::as_str).collect();
    reader(&rows, screen.caret, screen.frame)
}

fn status_of(herd: &watch::Receiver<Arc<HerdModel>>, global: &str) -> AgentStatus {
    herd.borrow()
        .pane(global)
        .map(|p| p.agent_status)
        .unwrap_or_default()
}

fn pane_of(herd: &watch::Receiver<Arc<HerdModel>>, global: &str, look: &Look, local: &str) -> Handle {
    let (agent, cwd) = herd
        .borrow()
        .pane(global)
        .map(|p| (p.agent.clone(), p.cwd.clone()))
        .unwrap_or_default();
    let identity = match agent.is_some() {
        true => look(local),
        false => Identity::default(),
    };
    Handle {
        agent,
        cwd,
        pane: global.to_string(),
        identity,
    }
}

/// Which transcript this pane resolves to *now*, without opening it.
///
/// The same ladder [`resolve`] walks and none of the work: a marker read or a directory listing,
/// no parse and no fold. That is what makes it cheap enough to ask before trusting an inherited
/// one.
fn located(journals: &Journals, handle: &Handle) -> Option<PathBuf> {
    journals
        .locate(
            &handle.pane,
            handle.agent.as_deref(),
            handle.identity.announced.as_ref(),
            handle.cwd.as_deref().map(Path::new),
            &handle.identity.harness,
        )
        .ok()
        .flatten()
}

fn resolve(journals: &Journals, state_dir: &Path, handle: &Handle) -> Option<Box<dyn Journal>> {
    let opened = journals
        .open(
            &handle.pane,
            handle.agent.as_deref(),
            handle.identity.announced.as_ref(),
            handle.cwd.as_deref().map(Path::new),
            &handle.identity.harness,
        )
        .ok()
        .flatten()?;
    // Wrapped here rather than at each send: every turn this pane will ever put on the wire comes
    // out of this journal, so a paste shown on one path and not another is not expressible.
    Some(crate::pasted::Shown::over(opened, state_dir))
}

/// Lets go of the open transcript and records what the client is left holding from it.
///
/// A transcript that was never open leaves the record alone: what the client is holding is then
/// whatever an earlier one put there, and it is still on the screen.
fn release(journal: &Open, held: &Held) {
    let Some(old) = journal.lock().unwrap().take() else {
        return;
    };
    *held.lock().unwrap() = Some((old.path().to_path_buf(), old.turn_ids()));
}

/// What the client is holding from the transcript that is open *now*.
fn showing(journal: &Open) -> Option<(PathBuf, Vec<String>)> {
    let guard = journal.lock().unwrap();
    let open = guard.as_ref()?;
    Some((open.path().to_path_buf(), open.turn_ids()))
}

/// Adds to what the client is holding, for as long as it is holding the open transcript.
///
/// The record is kept current at every send rather than only when a transcript is closed, because
/// the pump is *aborted* as often as it finishes: `unwatch` and a re-watch both stop it where it
/// stands, and a record written only on the way out would never be written at all.
fn holding(held: &Held, turns: &[Turn]) {
    let mut guard = held.lock().unwrap();
    let Some((_, ids)) = guard.as_mut() else {
        return;
    };
    for turn in turns {
        if !ids.contains(&turn.id) {
            ids.push(turn.id.clone());
        }
    }
}

/// Takes the previous conversation off the client before a different one is sent.
///
/// **A page merges; it does not replace.** Turns are matched by id, and the ids of another
/// session's transcript match nothing — so a fresh page for a *different* transcript arrives
/// above the old conversation instead of in place of it, which reads exactly like the panel
/// refusing to update. Withdrawing first is the existing retirement mechanism applied to the
/// whole conversation: a turn carrying no blocks is not drawn.
fn withdraw(emit: &mut kampr_core::conversation::Emit, held: &Held, fresh: &Path) -> bool {
    let holding = held.lock().unwrap().take();
    match holding {
        Some((path, _)) if path == fresh => true,
        Some((_, ids)) => send_retirement(emit, ids),
        None => true,
    }
}

/// The same withdrawal with no replacement to compare against: whatever the client is
/// holding, it is holding it of a conversation this pane has left.
///
/// **The facets go with the turns, and nothing else on this socket ever takes them off.** A
/// client's `facets` only changes when a `convo.facets` arrives, and the pump only publishes one
/// while a transcript is open — so the last strip a session published before it was quit stands
/// over whatever comes next, and over nothing at all if the operator never opens another. The
/// operator saw the two background shells of a session they had closed listed as still running
/// (probe #476); a launch is only ever ended by a record ([#418](#)) and a harness that has gone
/// writes none, so this is the only thing that can say so.
///
/// Sent whether or not any turn was held, because the two are not held together: a client that
/// paged away from the transcript still has the strip on its screen.
fn retire(emit: &mut kampr_core::conversation::Emit, held: &Held) -> bool {
    let holding = held.lock().unwrap().take();
    if let Some((_, ids)) = holding
        && !send_retirement(emit, ids)
    {
        return false;
    }
    emit(kampr_core::conversation::Update::Facets(Facets::default()))
}

/// The harness process that announced the pane's session, kept so its losing the name can be told
/// from a different process that never had one.
fn namer(handle: &Handle) -> Option<PaneProcess> {
    handle.identity.announced.as_ref()?;
    handle.identity.harness.process().cloned()
}

/// A running Claude's marker is never missing until `/exit` removes it, a second before the process
/// goes (#476, #664): the process that named a session naming none is that second. Measured for
/// Claude only; omp's handle is a held descriptor nobody has watched for gaps.
fn closing(now: &Handle, named_by: Option<&PaneProcess>) -> bool {
    now.agent.as_deref() == Some("claude")
        && now.identity.announced.is_none()
        && now
            .identity
            .harness
            .process()
            .is_some_and(|p| Some(p) == named_by)
}

/// Whether finding no transcript means the conversation is empty rather than unknown. A sticky
/// harness names its session only while a tool runs (#542), so between tools nothing resolving
/// says nothing about it, and a host that cannot see processes cannot tell either.
fn settled_empty(journals: &Journals, now: &Handle) -> bool {
    now.identity.announced.is_some()
        || match &now.identity.harness {
            Harness::Absent => true,
            Harness::Running(_) => !journals.sticky(now.agent.as_deref()),
            Harness::Unknown => false,
        }
}

fn empty(emit: &mut kampr_core::conversation::Emit, held: &Held) -> bool {
    held.lock().unwrap().take();
    emit(kampr_core::conversation::Update::Page(kampr_journal::Page {
        cursor: None,
        more: false,
        turns: Vec::new(),
    })) && emit(kampr_core::conversation::Update::Facets(Facets::default()))
}

fn send_retirement(emit: &mut kampr_core::conversation::Emit, ids: Vec<String>) -> bool {
    if ids.is_empty() {
        return true;
    }
    let turns = ids
        .into_iter()
        .map(|id| Turn::new(id, Role::Assistant, None))
        .collect();
    emit(kampr_core::conversation::Update::Turns(turns))
}

/// Whether the pane named a *different* session, rather than merely stopped naming the
/// one it had.
///
/// A pane's agent goes absent for real, and more than once: herdr holds `unknown` for
/// **3.3 s** after a label attaches with nothing matching, and hands out one `idle` on
/// the way down when an agent exits (#360). Either leaves the pane with no identity
/// for a tick, and a conversation withdrawn on every one of those is its own defect —
/// a worse one than a dated view. Two names that *disagree* is the case a node is
/// certain about, and the only one worth acting on.
///
/// So `was` is the last name the pane was seen under and not the name it had a tick ago: an
/// absence between the two is exactly the state a restarted agent passes through, and comparing
/// across it is the difference between `/clear` and Ctrl-C followed by `claude`.
fn moved(was: Option<&SessionRef>, now: Option<&SessionRef>) -> bool {
    matches!((was, now), (Some(was), Some(now)) if was != now)
}

/// Whatever the followed conversation has grown by, and which one it was.
///
/// A read that fails takes the follow down rather than retrying: unlike the pane's own transcript
/// there is nothing to re-derive it from — the reader asked for one file by name, and if it has
/// gone the honest answer is to stop rather than to guess at another.
async fn drain_sub(followed: &Followed) -> Option<(String, Vec<Turn>)> {
    let followed = followed.clone();
    let read = tokio::task::spawn_blocking(move || {
        let mut guard = followed.lock().unwrap();
        let (id, journal) = guard.as_mut()?;
        match journal.poll() {
            Ok(turns) => Some((id.clone(), turns)),
            Err(_) => {
                *guard = None;
                None
            }
        }
    })
    .await;
    read.ok().flatten()
}

/// Whatever the transcript has grown by, folded onto the facets already collected off it, and
/// `None` when none of them moved.
///
/// **Off the executor like the tail beside it**, and for a stronger reason than the tail has: the
/// read is normally the handful of records since the last tick, but the fold resets and reads the
/// file whole whenever the transcript it is on shrinks under it — and it opens and stats a file
/// either way, which is not work a tokio worker should be holding.
///
/// A fold whose blocking task did not come back is dropped rather than replaced with a fresh one
/// that would silently re-send everything: the next resolve builds one, and until then this pane
/// publishes no facets rather than the wrong ones.
async fn refold(
    warm: &Warmth,
    transcript: &Path,
    marker: Option<SessionMarker>,
    queued: Option<Vec<kampr_journal::Queued>>,
    status: Option<&'static str>,
) -> Option<Facets> {
    let mut held = warm.lock().unwrap().facets.take()?;
    let transcript = transcript.to_path_buf();
    let (held, moved) = tokio::task::spawn_blocking(move || {
        let moved = held.moved_with(&transcript, marker.as_ref(), queued, status);
        (held, moved)
    })
    .await
    .ok()?;
    warm.lock().unwrap().facets = Some(held);
    moved
}

/// **Off the executor**, because the lock it takes is the one `convo.load` also wants and the
/// work under it is a file read: `poll` re-reads a transcript that can be tens of megabytes, and
/// the first one after a resolve parses the whole file.
///
/// The read's trouble news comes off the same lock: a turn the read refused is a word the client
/// cannot get any other way from the transcript side, and taking it here is what keeps it from
/// sitting in the journal while the pane shows a failure its records no longer carry.
async fn drain(journal: &Open) -> Result<(Vec<Turn>, Vec<TroubleNews>), JournalError> {
    let journal = journal.clone();
    tokio::task::spawn_blocking(move || match journal.lock().unwrap().as_mut() {
        Some(journal) => {
            let turns = journal.poll()?;
            Ok((turns, journal.take_trouble()))
        }
        None => Ok((Vec::new(), Vec::new())),
    })
    .await
    .unwrap_or_else(|e| Err(JournalError::Io(std::io::Error::other(e))))
}

/// Files a read's trouble news onto what the transcript last said is going wrong.
fn apply_news(state: &mut Option<kampr_journal::Trouble>, news: Vec<TroubleNews>) {
    for item in news {
        match item {
            TroubleNews::Trouble(trouble) => *state = Some(trouble),
            TroubleNews::Clear => *state = None,
        }
    }
}

/// What the pane is to be told is going wrong: the transcript's own word, which is also the side
/// that says when it is over, and the hooks' `StopFailure` where the transcript has nothing.
fn trouble_now(
    transcript: Option<&kampr_journal::Trouble>,
    hooks: &crate::hooks::Hooks,
    pane: &str,
) -> Option<kampr_core::conversation::Trouble> {
    transcript.cloned().map(wire_trouble).or_else(|| {
        hooks
            .facts(pane)
            .and_then(|facts| facts.failure)
            .map(wire_failure)
    })
}

/// The transcript's trouble onto the wire's shape, with the fix a known kind names.
fn wire_trouble(trouble: kampr_journal::Trouble) -> kampr_core::conversation::Trouble {
    let fix = match trouble.kind.as_str() {
        "not-logged-in" | "login-expired" => Some(kampr_core::conversation::Fix::Login),
        "rate-limit" | "overloaded" => {
            trouble
                .retry
                .as_ref()
                .map(|retry| kampr_core::conversation::Fix::Wait {
                    until: stamp(SystemTime::now() + Duration::from_millis(retry.in_ms)),
                })
        }
        _ => None,
    };
    kampr_core::conversation::Trouble {
        kind: trouble.kind,
        text: trouble.text,
        status: trouble
            .status
            .map(|status| status.to_string())
            .unwrap_or_default(),
        retry: trouble.retry.map(|retry| kampr_core::conversation::Retry {
            attempt: retry.attempt,
            of: retry.of,
            in_ms: retry.in_ms,
        }),
        fix,
    }
}

/// The hooks' `StopFailure`, in the transcript's own kind words: the hook carries the SDK's word,
/// and the classifier is the one the transcript side already answers with.
fn wire_failure(failure: crate::hooks::Failure) -> kampr_core::conversation::Trouble {
    let kind = kampr_journal::claude::trouble::classify(Some(&failure.kind), None, &failure.text);
    let fix = match kind {
        "not-logged-in" | "login-expired" => Some(kampr_core::conversation::Fix::Login),
        _ => None,
    };
    kampr_core::conversation::Trouble {
        kind: kind.to_string(),
        text: failure.text.clone(),
        status: String::new(),
        retry: None,
        fix,
    }
}

/// The tasks the pane's hooks know about, for the `convo.tasks` frame: the subagents it has
/// launched, and the shells its own `Stop` lists as still running.
fn tasks_now(hooks: &crate::hooks::Hooks, pane: &str) -> Vec<kampr_core::conversation::Task> {
    let Some(facts) = hooks.facts(pane) else {
        return Vec::new();
    };
    let mut tasks = facts
        .subs
        .iter()
        .map(|(id, sub)| kampr_core::conversation::Task {
            id: id.clone(),
            kind: "agent".to_string(),
            call: None,
            parent: None,
            title: sub.kind.clone(),
            since: Some(stamp(sub.since)),
            backgrounded: true,
            state: if sub.ended.is_some() {
                kampr_core::conversation::TaskState::Ended
            } else {
                kampr_core::conversation::TaskState::Running
            },
        })
        .collect::<Vec<_>>();
    tasks.extend(facts.bg.iter().map(|bg| kampr_core::conversation::Task {
        id: bg.id.clone(),
        kind: "shell".to_string(),
        call: None,
        parent: None,
        title: bg.description.clone(),
        since: None,
        backgrounded: true,
        state: if bg.status == "running" {
            kampr_core::conversation::TaskState::Running
        } else {
            kampr_core::conversation::TaskState::Ended
        },
    }));
    tasks
}

/// An instant in the transcript's own timestamp words: RFC 3339 at the UTC offset, which the
/// transcript spells with a `Z`.
fn stamp(at: SystemTime) -> String {
    let Ok(elapsed) = at.duration_since(SystemTime::UNIX_EPOCH) else {
        return String::new();
    };
    time::OffsetDateTime::from_unix_timestamp(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .ok()
        .map(|at| {
            at.to_offset(time::UtcOffset::UTC)
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default()
                .replace("+00:00", "Z")
        })
        .unwrap_or_default()
}

/// One task output file's movement since the last tick: what it has grown by, and whether the
/// tool it runs under has come back.
struct TaskTick {
    id: String,
    path: PathBuf,
    offset: u64,
    text: String,
    ended: Option<bool>,
    tool: Option<String>,
}

/// The shells the pane's agent runs write their output to the harness's per-user tmp task
/// directory, `<tmp>/claude-<uid>/<cwd-slug>/<session>/tasks` — never beside the transcript,
/// which Claude writes no task file to (#649, #310) — where the transcript's parent name is the
/// `<cwd-slug>` and its file stem the `<session>`, and a watched one is read for whatever it
/// has grown by. A file is taken up for the one tool in flight it was written after (#649), or
/// for the shell Claude's own `Stop` names it by, and it is let go when that tool comes back.
async fn tasks_tick(
    transcript: &Path,
    hooks: &crate::hooks::Hooks,
    pane: &str,
    emit: &mut kampr_core::conversation::Emit,
    files: &mut std::collections::HashMap<String, (PathBuf, u64, Option<String>)>,
) -> bool {
    let dir = std::env::temp_dir()
        .join(format!("claude-{}", rustix::process::getuid().as_raw()))
        .join(transcript.parent().and_then(Path::file_name).unwrap_or_default())
        .join(transcript.file_stem().unwrap_or_default())
        .join("tasks");
    let facts = hooks.facts(pane).unwrap_or_default();
    let known: Vec<(String, u64, Option<String>)> = files
        .iter()
        .map(|(id, (_path, offset, tool))| (id.clone(), *offset, tool.clone()))
        .collect();
    let ticks = tokio::task::spawn_blocking(move || {
        let mut entries: Vec<(String, PathBuf, Option<SystemTime>)> = Vec::new();
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".output") else {
                continue;
            };
            let mtime = entry.metadata().and_then(|m| m.modified()).ok();
            entries.push((stem.to_string(), entry.path(), mtime));
        }
        // The file a shell writes can land before its `PreToolUse` reaches the node, so a file
        // that does not postdate the one tool in flight is taken up where it is the newest one
        // not already followed: one foreground command at a time, the newest file is the answer
        // (#649).
        let newest = entries
            .iter()
            .filter(|(stem, _, _)| !known.iter().any(|(id, _, _)| id == stem))
            .filter_map(|(stem, _, mtime)| (*mtime).map(|m| (stem.as_str(), m)))
            .max_by_key(|(_, mtime)| *mtime)
            .map(|(stem, _)| stem.to_string());
        let mut ticks = Vec::new();
        for (stem, path, mtime) in entries {
            match known.iter().find(|(id, _, _)| id == &stem) {
                Some((_, offset, tool)) => {
                    let (text, ended) = grown(&path, *offset, tool.as_deref(), &facts);
                    // A shell Claude's own `Stop` still names as running keeps going after its
                    // tool call came back: it was backgrounded, not finished.
                    let ended = ended.filter(|_| !facts.bg.iter().any(|b| b.id == stem));
                    ticks.push(TaskTick {
                        id: stem,
                        offset: text_end(&path, *offset),
                        text,
                        ended,
                        tool: tool.clone(),
                        path,
                    });
                }
                None => {
                    let bound = bind(&stem, mtime.as_ref(), newest.as_deref(), &facts);
                    if bound.is_some() || facts.bg.iter().any(|b| b.id == stem) {
                        let (text, ended) = grown(&path, 0, bound.as_deref(), &facts);
                        let offset = text_end(&path, 0);
                        ticks.push(TaskTick {
                            id: stem,
                            path,
                            offset,
                            text,
                            ended,
                            tool: bound,
                        });
                    }
                }
            }
        }
        ticks
    })
    .await
    .unwrap_or_default();
    for tick in ticks {
        let ended = tick.ended;
        let text = tick.text;
        let moved = !text.is_empty() || ended.is_some();
        if !moved {
            continue;
        }
        // The stream is the file's, but it goes out under the call's own id, which is what the
        // client's tool card carries; a shell Claude's `Stop` names by id has no call, and keeps
        // its own (#649).
        let id = tick.tool.clone().unwrap_or_else(|| tick.id.clone());
        match ended {
            Some(ok) => {
                files.remove(&tick.id);
                if !emit(kampr_core::conversation::Update::TaskOutput {
                    id,
                    at: now_ms(),
                    text,
                    ended: Some(kampr_core::conversation::TaskEnd { ok, summary: None }),
                }) {
                    return false;
                }
            }
            None => {
                files.insert(tick.id.clone(), (tick.path, tick.offset, tick.tool));
                if text.is_empty() {
                    continue;
                }
                if !emit(kampr_core::conversation::Update::TaskOutput {
                    id,
                    at: now_ms(),
                    text,
                    ended: None,
                }) {
                    return false;
                }
            }
        }
    }
    true
}

/// A file the pump has not taken up, bound to the tool it was written for: the one tool in
/// flight, where the file postdates it — or, where it does not, where it is the newest file not
/// already followed (#649). A shell Claude's own `Stop` names by id is never bound: it has no
/// tool call, and binding it would end the shell under the tool's id.
fn bind(
    stem: &str,
    mtime: Option<&SystemTime>,
    newest: Option<&str>,
    facts: &crate::hooks::Facts,
) -> Option<String> {
    if facts.bg.iter().any(|b| b.id == stem) {
        return None;
    }
    let mut in_flight: Vec<String> = facts.tools.keys().cloned().collect();
    in_flight.sort();
    if in_flight.len() != 1 {
        return None;
    }
    let tool = in_flight.pop().unwrap();
    let postdates = mtime.is_some_and(|mtime| facts.tools.get(&tool).is_some_and(|started| mtime >= started));
    (postdates || Some(stem) == newest).then_some(tool)
}

/// How much a taken-up file has grown, and whether its tool has come back.
fn grown(
    path: &Path,
    offset: u64,
    tool: Option<&str>,
    facts: &crate::hooks::Facts,
) -> (String, Option<bool>) {
    let ended = tool
        .filter(|t| !facts.tools.contains_key(*t))
        .and_then(|t| facts.tools_done.get(t).copied());
    let mut text = String::new();
    if ended.is_none()
        && let Ok(mut file) = std::fs::File::open(path)
    {
        use std::io::{Read, Seek, SeekFrom};
        if let Ok(len) = file.metadata().map(|m| m.len())
            && len > offset
        {
            let mut buf = Vec::new();
            let _ = file.seek(SeekFrom::Start(offset));
            let _ = file.read_to_end(&mut buf);
            text = String::from_utf8_lossy(&buf).into_owned();
        }
    }
    (text, ended)
}

/// Where a file's read has reached after taking its growth.
fn text_end(path: &Path, offset: u64) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(offset)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn found(pane: &str, query: &str, found: kampr_journal::ConvoFound) -> ServerMsg {
    ServerMsg::ConvoFind {
        pane: pane.into(),
        query: query.into(),
        matches: found
            .hits
            .into_iter()
            .map(|hit| kampr_core::wire::ConvoMatch {
                turn: hit.turn,
                role: match hit.role {
                    kampr_journal::Role::User => "user".into(),
                    kampr_journal::Role::Assistant => "assistant".into(),
                },
                at: hit.at,
                from_end: hit.from_end,
                hits: hit.hits,
                text: hit.text,
            })
            .collect(),
        total: found.total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(session: &str) -> SessionRef {
        SessionRef::id("claude", session)
    }

    /// A pane's agent goes absent and comes back — herdr's 3.3 s of `unknown` after a
    /// label attaches, and the single `idle` it emits as one exits (#360). The pane has
    /// not gone anywhere, and a conversation that empties itself while nothing is wrong
    /// is its own defect.
    #[test]
    fn a_pane_that_stops_naming_its_session_keeps_the_conversation_it_had() {
        let named = on("a");
        assert!(!moved(Some(&named), None));
        assert!(!moved(None, Some(&named)));
        assert!(!moved(Some(&named), Some(&named)));
    }

    /// Two names that disagree is the case this node is certain about: whatever the
    /// client is holding, it is not of the session the pane is on now.
    #[test]
    fn a_pane_that_names_a_different_session_has_left_the_one_on_the_screen() {
        assert!(moved(Some(&on("a")), Some(&on("b"))));
    }

    /// The restart, which is the shape the last-seen name exists for: quitting an agent
    /// leaves the pane naming nothing for as long as it takes to start another, so the
    /// two sessions either side of that gap are never neighbours.
    #[test]
    fn an_agent_quit_and_run_again_is_a_different_session_across_the_gap() {
        assert!(!moved(Some(&on("a")), None));
        assert!(moved(Some(&on("a")), Some(&on("b"))));
    }
}
