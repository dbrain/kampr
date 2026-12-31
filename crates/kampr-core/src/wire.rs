use crate::program::{ProgramRecords, ProgramState, ProgramStatus};
use crate::provider::{AgentStatus, PaneInfo};
use crate::registry::PaneUpdate;
use crate::scrollback::ScrollbackDoc;
use kampr_journal::carried::{Carried, Piece, batches};
use kampr_journal::{Page, Turn};
use kampr_term::{Cell, CellAttrs, Color, RowDiff};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const PROTOCOL: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    #[serde(flatten)]
    pub attrs: CellAttrs,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Styles {
    pub from: u32,
    pub styles: Vec<Style>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub s: u32,
    pub x: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub l: Option<u32>,
    /// Columns per character in `x`, 1 or 2. A client has no Unicode width table and must not
    /// need one: this is how it learns that the column after a double-width glyph belongs to that
    /// glyph and not to the next one (probe #210). Omitted when 1, so `x` stays exactly one code
    /// point per cell and every path that reads it — copy, find, link detection — reads it
    /// unchanged rather than stripping a sentinel out of it.
    #[serde(default = "narrow", skip_serializing_if = "is_narrow")]
    pub w: u8,
    /// The zero-width code points each cell of this run is wearing — combining marks, ZWJ,
    /// variation selectors — by position, empty where a cell wears none and truncated after the
    /// last one (probe #223). It rides beside `x` rather than in it so that `x` stays exactly one
    /// code point per cell: a row is still `sum(codepoints(x) * w)` columns wide, and a client
    /// that has never heard of this field draws the bases it already drew instead of a row shifted
    /// one column per accent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub m: Vec<String>,
}

fn coarse(style: Style) -> Style {
    Style {
        fg: quantise(style.fg),
        bg: quantise(style.bg),
        attrs: style.attrs,
    }
}

fn quantise(colour: Color) -> Color {
    match colour {
        Color::Rgb(r, g, b) => {
            let mask = !0u8 << (8 - COARSE_BITS);
            Color::Rgb(r & mask, g & mask, b & mask)
        }
        other => other,
    }
}

fn narrow() -> u8 {
    1
}

fn is_narrow(w: &u8) -> bool {
    *w == 1
}

fn is_first_era(era: &u32) -> bool {
    *era == 0
}

/// One hit, positioned the way a client can use it.
///
/// One turn of a transcript that holds what a `convo.find` was looking for.
///
/// `turn` is the id a client aims at: it either holds that turn already or pages backwards until it
/// does, which is the same `convo.load` walk the reader makes by scrolling. `from_end` is how far
/// back that is, so the walk is bounded and the hit can say how old it is before anybody holds it;
/// `text` is the line the first match is on, so a hit deeper than the client's window can be read
/// where it cannot yet be scrolled to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvoMatch {
    pub turn: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub from_end: u32,
    /// Occurrences inside this turn. A turn is one result however many times it says the word.
    pub hits: u32,
    pub text: String,
}

/// `from_bottom` is the row's distance from the live row, which is what makes this portable between
/// herdr's scrollback and a client's ring without either having to know the other's indexing. A
/// match that spans a wrap ends on a different row, so `end_from_bottom` is carried rather than
/// assumed equal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindMatch {
    pub from_bottom: u32,
    pub col: u16,
    pub end_from_bottom: u32,
    pub end_col: u16,
    /// The matching row's text, so a client can list results it is not deep enough to scroll to.
    pub text: String,
}

/// serde needs a function for a `true` default.
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowRuns {
    pub row: u32,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub visible: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Caps {
    pub push: bool,
    pub scrollback: bool,
    pub conversation: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Full,
    Readonly,
    Agent,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hello {
    pub protocol: u32,
    pub node_id: String,
    pub node_name: String,
    pub build: String,
    pub role: Role,
    pub caps: Caps,
}

/// Deserialisable because a hub reads one off a peer's own `herd` message and re-publishes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeEntry {
    pub id: String,
    pub name: String,
    /// `local` for a herdr session this process serves, `peer` for one reached over a mesh link.
    pub kind: String,
    /// Whether this node's **herdr** is up. It is not the same question as whether the node can
    /// be reached, and conflating the two is what made a fleet run skip a machine that was
    /// perfectly able to run one — see [`Self::reachable`].
    pub online: bool,
    /// Whether the node *process* is answering: a local session always, a peer whose mesh link is
    /// up, and never a peer being served from memory after its link dropped.
    ///
    /// Additive, and `None` means an older node that never sent it — for which `online` is the
    /// only answer available and therefore the honest fallback. Read it through
    /// [`Self::is_reachable`] rather than directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reachable: Option<bool>,
    /// Whether this node keeps native sessions (docs/17). Those need no herdr, so a node with
    /// `online: false` and this set is serving them; `online` keeps meaning herdr for every client
    /// that reads it that way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<bool>,
    /// Whether this node serves a muffit daemon's sessions (docs/18), so `muffit.create` may be
    /// addressed at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muffit: Option<bool>,
    /// Whether this node starts Claude with no terminal (docs/21), so the `claude.*` ops may be
    /// addressed at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude: Option<bool>,
    /// Whether this node keeps what a boot left (docs/25), so `native.resumable` may be
    /// addressed at it. `native` alone is not enough: 0.1.153 keeps sessions and refuses the op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
    /// Changes whenever what `native.resumable` would answer does, and is absent while that is
    /// nothing. Opaque: a client asks again when it differs from the one it last asked under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumes: Option<u32>,
    /// `Some(false)` is a node with herdr off, by its config or by herdr not being installed:
    /// nothing herdr-shaped is offered on it and nothing says herdr is missing. `None` is an older
    /// node, for which herdr is as on as it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub herdr: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub herdr_version: Option<String>,
    /// The kampr build behind this node. Additive, and the whole of the version-skew story: two
    /// nodes in one herd may be running different releases, and a client can only say so if each
    /// node names its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// The release that supersedes [`Self::build`], named — absent when this node is current,
    /// when it has not managed to ask, and when its operator has turned the check off. All three
    /// are "nothing to say", and a client that renders the field renders nothing for all three.
    ///
    /// **A version, not a flag.** The mesh question is which machines are stale, and a boolean
    /// answers it without saying what they are stale against.
    ///
    /// Filled in by the node it describes, never judged by a hub: only that node knows what it is
    /// actually running, and only that node's own config can say whether it may ask GitHub at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
    /// Why a node is offline, in the words the operator would see in the log. Additive: a v1
    /// client that does not know the field ignores it, and one that does can say *why* the herd
    /// is empty instead of showing an empty herd.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// docs/19: `Some(false)` is a configured socket that does not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub containers: Vec<ContainerEntry>,
    /// The host that adopted this node into one of its containers, or runs it over ssh. Stamped by that host's
    /// `Peers::publish` for the link it spawned, never taken from the node's own claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// How that host reaches this node when it is not one of its containers: `ssh`. Stamped with
    /// [`Self::parent`], by the same host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Where this hub's operator put the node among the machines, never a node's own claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// The manage ops since 0.1.165 this node takes, by name: a client offers one only where it is
    /// listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<String>,
    /// docs/31: the machine's addresses other than loopback and link-local, filled in by the node
    /// it describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addrs: Option<Vec<String>>,
    /// docs/31: TCP ports listening on loopback or a wildcard address, one per port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<ListenPort>>,
    /// docs/30 §4: what this hub's operator tagged the machine with, never a node's own claim. A
    /// `#tag` filter matches every session on a machine carrying it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// docs/38: what `kampr fire` said on this machine lately, newest last. A hub's automations act on
    /// each `id` once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fired: Vec<FiredEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiredEntry {
    pub id: String,
    pub name: String,
    pub at: i64,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenPort {
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Whether it answered HTTP (or TLS) when the node asked it once. `Some(false)` is a port a
    /// forward cannot carry (a database, ssh); absent is a port that has not said yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerEntry {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oom: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub restarts: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub crashes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_crash: Option<CrashEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
    /// Why an adoption cannot come back, while its last attempt failed (docs/19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopt_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashEntry {
    pub at: i64,
    pub exit_code: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oom: bool,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneEntry {
    pub id: String,
    pub node_id: String,
    /// Node-qualified, exactly like `id`, so either can be used as a `manage` op's `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub tab: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_status: AgentStatus,
    /// Absent until measured: the layout rect is not the PTY width in a headless session, and a
    /// client shows the operator this number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    pub rows: u16,
    #[serde(default)]
    pub scrollback_rows: u32,
    /// **The transcript half**: a transcript for this pane resolves on disk *right now*, so
    /// `convo.load` will answer with a page rather than `not_found`.
    #[serde(default)]
    pub has_conversation: bool,
    /// **The adapter half**: this node knows how to read the harness this pane is running, so a
    /// conversation is a view a client may offer — whether or not anything has been written yet.
    ///
    /// The two are not the same question and a client needs both. A `claude` that opened a minute
    /// ago has an adapter and no file, and for the whole of that gap `has_conversation` is the
    /// wrong thing to gate a view on: it hides the conversation from exactly the session somebody
    /// is about to start talking to. Deriving `has_conversation` from the harness instead is the
    /// bug this pair replaced — it promised a page that answered `not_found`.
    ///
    /// Additive: a client that has never heard of the field falls back to `has_conversation` and
    /// behaves as it did.
    #[serde(default)]
    pub converses: bool,
    /// How many viewers this node is streaming the pane to, when it is more than one — so a client
    /// can say the pane is **open** somewhere else. It says nothing about typing: a viewer is
    /// somebody who has the pane on screen, not somebody at the keys. Absent for nought and for
    /// one, which is the overwhelmingly common case and reads as "just me".
    ///
    /// **A floor, never a headcount.** It counts *this node's* watchers, so a pane relayed through
    /// a hub carries the peer's own number and the whole hub is one viewer in it however many
    /// clients sit behind it. Under-counting is the only direction this may fail in: a phone that
    /// claims company when there is none has told a lie about a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watchers: Option<u32>,
    /// Node-stamped; herdr's snapshot carries no timestamp, so whoever assembles the herd message
    /// owns this clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// Why this pane has no picture, in the operator's words — the pane-level twin of
    /// [`NodeEntry::detail`], and absent for exactly the same reason: nothing is wrong.
    ///
    /// A node reaches herdr two ways, over a socket for the model and over a spawned binary for
    /// the screens, and it can have exactly one of them working. A node in that state serves a
    /// correct herd and streams nothing, which is a blank grid and a flashing cursor for ever —
    /// so the half that is broken has to be *said*, on the pane the operator is looking at.
    ///
    /// Additive: a client that has never heard of the field is a client that behaves as it does
    /// today. It clears itself, because the supervisor behind it retries for ever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Present only on a fleet run, and its presence is what groups one.
    ///
    /// Additive in both directions: a client that has never heard of it lists these panes beside
    /// the others and can still watch and answer them, because everything else on the entry is
    /// filled in as usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fleet: Option<FleetEntry>,
    /// The foreground job in this pane: `cmd` is the process name, `argv` the whole command line
    /// with its arguments, and a pipeline joins its members with ` | `.
    ///
    /// **Both are absent far more often than a schema reading suggests, and that is not a fault.**
    /// A pane at its prompt is running its shell and has no job to name; and on a machine that
    /// sources ble.sh — every interactive shell on the operator's own (probe #297) — the job runs
    /// inside the shell's own process group, so herdr reports the shell however busy the pane is.
    /// A client renders what it has and drops the section when it has nothing, which is what
    /// [`crate::naming`]'s `[…]` exists for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<String>,
    /// What the session in this pane is called.
    ///
    /// **The same title the conversation surface resolves, at the same precedence**: a
    /// `custom-title.json` the operator typed, then the `ai-title` the harness generated and keeps
    /// rewriting, then a name — an `agent-name` record, or the marker's, and only where somebody
    /// chose it. A name the harness derived for *itself* at session open — the working directory's
    /// basename and two hex characters, `kampr-44`, `nameSource: "derived"` (#311) — is refused
    /// here, so a pane with nothing better falls through the naming template to the workspace
    /// label rather than showing a string that identifies nothing.
    ///
    /// Still cheap, and that is what took work. The marker is opened by pid; the transcript is
    /// folded incrementally against a byte cursor the node keeps per transcript, so a rebuild
    /// costs the records the file has grown by rather than the whole-transcript read this field
    /// used to leave to the conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `"native"` on a session Kampr keeps itself (docs/17), `"muffit"` on a muffit session
    /// (docs/18), and absent on everything herdr owns. `session_id` is present beside either; the
    /// four after it only beside `native`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_desk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_holder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited: Option<ExitEntry>,
    /// Where the pane sits among its group's (#616): a client lays a tab out the way herdr does,
    /// and native sessions split from one another the way their node keeps them. The group is
    /// node-qualified like `tab_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<crate::tile::Tile>,
    /// docs/19: the name of the container this pane is a shell into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// `true` while what the pane's programs reported over `OSC 7501` folds to `error` (docs/24).
    /// `agent_status` has no such word and an older client draws an unknown one blank, so the
    /// pane's status stays `idle` and this says it failed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub program_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program_msg: Option<String>,
    /// The record set behind the status, most urgent first and at most
    /// [`crate::program::WIRE_ROWS`]; absent while the root record is all there is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<Vec<ProgramEntry>>,
    /// 0–100 from the working record the status folds to, the root's included, which `program`
    /// leaves out while the root is all there is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program_progress: Option<u8>,
    /// What the pane's program asked of the mouse and the cursor keys (docs/26), which is what a
    /// client chooses its wheel, drag and click bytes by. Absent where the node cannot know: a herdr
    /// pane reports none (probe #686), and a node that predates it sends none. A client without it
    /// keeps choosing by `agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<crate::modes::PaneModes>,
    /// The operator's words for the pane (docs/30 §4); absent when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// docs/31: the ports of [`NodeEntry::ports`] held by a process in this pane's tree; absent
    /// when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<u16>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<PaneAsk>,
    /// When the session was made, or when its node first saw it where nothing says. A client lists
    /// by this, oldest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_unix: Option<i64>,
}

/// One record of a pane's `OSC 7501` set; the root record's `id` is empty and `app` is the one it
/// inherits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramEntry {
    pub id: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

impl ProgramEntry {
    fn rows(records: &ProgramRecords) -> Vec<Self> {
        records
            .rows()
            .into_iter()
            .map(|r| Self {
                id: r.id.clone(),
                state: r.state.word().to_string(),
                kind: r.kind.map(|k| k.word().to_string()),
                progress: r.progress,
                app: records.app_of(&r.id).map(str::to_string),
                title: r.title.clone(),
                msg: r.msg.clone(),
            })
            .collect()
    }
}

fn folded(p: &PaneInfo) -> Option<ProgramStatus> {
    p.native.as_ref()?.program.as_ref()?.fold()
}

/// **A signal is reported as a signal**, as on a fleet run, and a keeper that died without
/// recording either is `{}`: ended, how unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetEntry {
    pub cohort: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<String>,
    pub command: String,
    /// `running`, `waiting`, `quiet`, `exited`, or `idle` for an agent's shell at its prompt.
    pub state: String,
    /// Present exactly when `state` is `waiting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<crate::question::Question>,
    /// Present exactly when `state` is `exited`. **A signal is reported as a signal**: a run the
    /// kernel killed has no exit code, and rendering one as `0` would call a death a success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// How long this host has been silent with nothing readable behind it. Present exactly when
    /// `state` is `quiet`, and it is **not** a question — see [`crate::provider::FleetState`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_seconds: Option<u64>,
    /// The supervisor could not read its own child's state (probe #334). Every answer from this
    /// host will be `quiet`, and a board that did not say so would let a waiting host look idle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blind: bool,
    pub started_unix: i64,
    /// The session label of the agent socket that started the run (docs/28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Present on an agent's shell once it has drawn a prompt (docs/28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<FleetShell>,
}

/// `prompts` counts every prompt the shell has drawn, its first included, so a command typed into
/// it has finished once the count moves; `exit_code` is what the shell reported at the latest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetShell {
    pub prompts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

impl From<&crate::provider::FleetPane> for FleetEntry {
    fn from(f: &crate::provider::FleetPane) -> Self {
        use crate::provider::FleetState as S;
        let mut entry = Self {
            cohort: f.cohort.clone(),
            grant: f.grant.clone(),
            command: f.command.clone(),
            state: match &f.state {
                S::Running => "running",
                S::Idle => "idle",
                S::Waiting(_) => "waiting",
                S::Quiet { .. } => "quiet",
                S::Exited { .. } => "exited",
            }
            .to_string(),
            question: None,
            exit_code: None,
            signal: None,
            quiet_seconds: None,
            blind: f.blind,
            started_unix: f.started_unix,
            label: f.label.clone(),
            shell: f.shell.map(|s| FleetShell {
                prompts: s.prompts,
                exit_code: s.exit_code,
            }),
        };
        match &f.state {
            S::Waiting(q) => entry.question = Some((**q).clone()),
            S::Quiet { seconds } => entry.quiet_seconds = Some(*seconds),
            S::Exited { code, signal } => {
                entry.exit_code = *code;
                entry.signal = *signal;
            }
            S::Running | S::Idle => {}
        }
        entry
    }
}

impl PaneEntry {
    pub fn new(node_id: &str, p: &PaneInfo, has_conversation: bool) -> Self {
        Self {
            id: format!("{node_id}/{}", p.pane_id),
            node_id: node_id.to_string(),
            workspace_id: p.workspace_id.as_ref().map(|w| format!("{node_id}/{w}")),
            tab_id: p.tab_id.as_ref().map(|t| format!("{node_id}/{t}")),
            workspace: p.workspace.clone(),
            tab: p.tab.clone(),
            cwd: p.cwd.clone(),
            label: p.label.clone(),
            agent: p.agent.clone(),
            agent_status: p.agent_status,
            cols: p.cols,
            rows: p.rows,
            scrollback_rows: p.scrollback_rows,
            has_conversation,
            converses: has_conversation,
            watchers: None,
            updated_at: None,
            detail: p.detail.clone(),
            fleet: p.fleet.as_ref().map(FleetEntry::from),
            cmd: p.cmd.clone(),
            argv: p.argv.clone(),
            title: None,
            provider: match (&p.native, &p.muffit) {
                (Some(_), _) => Some("native".to_string()),
                (None, Some(_)) => Some("muffit".to_string()),
                (None, None) => None,
            },
            session_id: p
                .native
                .as_ref()
                .map(|n| n.session_id.clone())
                .or_else(|| p.muffit.as_ref().map(|m| m.session_id.clone())),
            on_desk: p.native.as_ref().and_then(|n| n.on_desk.clone()),
            detached: p.native.as_ref().map(|n| n.detached),
            size_holder: p.native.as_ref().and_then(|n| n.size_holder.clone()),
            exited: p.native.as_ref().and_then(|n| n.exited).map(|e| ExitEntry {
                code: e.code,
                signal: e.signal,
            }),
            tile: p.tile.as_ref().map(|t| crate::tile::Tile {
                group: format!("{node_id}/{}", t.group),
                path: t.path.clone(),
            }),
            container: p.native.as_ref().and_then(|n| n.container.clone()),
            program_error: folded(p).is_some_and(|s| s.state == ProgramState::Error),
            program_msg: folded(p)
                .filter(|s| s.state == ProgramState::Error)
                .and_then(|s| s.message),
            program: p
                .native
                .as_ref()
                .and_then(|n| n.program.as_ref())
                .map(ProgramEntry::rows)
                .filter(|rows| !rows.is_empty()),
            program_progress: p
                .native
                .as_ref()
                .and_then(|n| n.program.as_ref())
                .and_then(ProgramRecords::progress),
            modes: p.modes,
            tags: Vec::new(),
            ports: None,
            ask: None,
            created_unix: p.created_unix,
        }
    }

    /// The one place the "omitted below two" rule lives, so the node cannot spell it one way and
    /// the wire document another.
    pub fn with_watchers(mut self, watchers: usize) -> Self {
        self.watchers = (watchers > 1).then_some(watchers as u32);
        self
    }

    /// A transcript always implies an adapter — nothing else could have resolved one — so this
    /// only ever widens what `new` derived.
    pub fn with_converses(mut self, converses: bool) -> Self {
        self.converses = self.converses || converses;
        self
    }

    pub fn with_title(mut self, title: Option<String>) -> Self {
        self.title = title;
        self
    }
}

impl NodeEntry {
    /// The one order of the machines. Kept in step with `Herd.orderedNodes` in the Kotlin client.
    pub fn cmp_listed(&self, other: &Self) -> std::cmp::Ordering {
        let key = |n: &Self| {
            (
                n.order.unwrap_or(u32::MAX),
                n.kind != "local",
                n.name.to_lowercase(),
            )
        };
        key(self).cmp(&key(other)).then_with(|| self.id.cmp(&other.id))
    }

    /// Whether anything can be *asked* of this node.
    ///
    /// A herdr that is down takes the panes with it and leaves the node perfectly able to run a
    /// fleet command, so this is the question a fan-out asks — never `online`.
    pub fn is_reachable(&self) -> bool {
        self.reachable.unwrap_or(self.online)
    }

    /// [`Self::detail`] where it is news. A machine that answers has only its herdr's absence to
    /// report there, and herdr is the optional extra.
    pub fn trouble(&self) -> Option<&str> {
        let answers = self.is_reachable() || self.kind == "local";
        self.detail.as_deref().filter(|_| !answers)
    }

    /// Whether anything on this node can be served: its herdr's panes, its native sessions, or its
    /// muffit daemon's.
    pub fn is_serving(&self) -> bool {
        self.is_reachable() && (self.online || self.native == Some(true) || self.muffit == Some(true))
    }
}

/// `herd.patch` carries the same shape as `herd` under `added` and `changed`, so a node going
/// offline and a pane changing travel the same way.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HerdDelta {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<NodeEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub panes: Vec<PaneEntry>,
}

impl HerdDelta {
    pub fn panes(panes: Vec<PaneEntry>) -> Self {
        Self {
            nodes: Vec::new(),
            panes,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.panes.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingOption {
    pub key: String,
    pub label: String,
    /// What the dialog says the option *means*, which is the half a label cannot carry.
    ///
    /// The harness writes one per option — `AskUserQuestion`'s own input carries a `description`
    /// against every option and draws it under the label — and Kampr published the labels alone,
    /// so an operator answering from a phone chose between four names with nothing to choose on
    /// (#421). Absent where the dialog draws none, which is every permission prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Whether this option is currently ticked, on a question that takes several answers. Always
    /// false on one that takes a single answer, where nothing is ticked until it is answered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,
    /// Answered with words the operator types rather than by the press alone: an
    /// `AskUserQuestion`'s own "Type something", or what to change about a plan. The `answer`
    /// carries them as `text`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
}

/// What answering a `pending` means, where the node knows. A permission is allowed or denied, a
/// question chosen or worded, a plan approved or revised with what to change, and a form filled
/// from its `fields`. Absent on a dialog read off a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingKind {
    Permission,
    Question,
    Plan,
    Form,
}

impl PendingKind {
    pub fn of(ability: crate::conversation::AskAbility) -> Self {
        use crate::conversation::AskAbility as A;
        match ability {
            A::Permission | A::Always | A::EditInput => Self::Permission,
            A::Question | A::FreeText => Self::Question,
            A::Plan => Self::Plan,
            A::Form | A::Url => Self::Form,
        }
    }
}

/// The question a pane is waiting on, where its harness told the node what it was (a hook, muffit,
/// a headless Claude). Never one read off a screen or a transcript, which may be the wrong words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneAsk {
    /// What `pane.answer` names, so an answer to a question that has gone decides nothing.
    pub id: String,
    pub kind: PendingKind,
    /// The question in words, with what it is about. Cut with `…` when long.
    pub text: String,
    /// What it can be answered with in one press by somebody who has read only `text`. Empty when
    /// it has to be seen whole first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<AskChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskChoice {
    pub key: String,
    pub label: String,
    /// Takes the operator's own words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingSource {
    Transcript,
    Screen,
    Hook,
    /// The conversation seam's own question (a headless Claude, Codex or muffit): answered to
    /// the source directly, never by keys into a pane.
    Conversation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HooksState {
    Current,
    Stale,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HooksScope {
    User,
    Project,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "t")]
pub enum ServerMsg {
    #[serde(rename = "hello")]
    Hello(Hello),
    /// A mid-connection role change. `hello` is defined as the first message on a connection and
    /// stays that way, so a demotion or a promotion travels on its own frame rather than as a
    /// second greeting.
    #[serde(rename = "role")]
    RoleChanged { role: Role },
    #[serde(rename = "herd")]
    Herd {
        nodes: Vec<NodeEntry>,
        panes: Vec<PaneEntry>,
    },
    #[serde(rename = "herd.patch")]
    HerdPatch {
        #[serde(skip_serializing_if = "HerdDelta::is_empty")]
        added: HerdDelta,
        #[serde(skip_serializing_if = "HerdDelta::is_empty")]
        changed: HerdDelta,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        removed_ids: Vec<String>,
    },
    #[serde(rename = "styles")]
    Styles(Styles),
    /// What a `find` matched, over the pane's whole scrollback.
    ///
    /// Positions are **rows from the bottom**, the coordinate a client can act on: its own ring is
    /// contiguous and ends on the same row herdr's does, so a match at `from_bottom` is that many
    /// rows up from the end of whatever it holds — and one deeper than its ring goes is a match it
    /// can name but not show, which is worth saying rather than hiding.
    ///
    /// `total` counts every match in the scrollback, not the ones listed: a client shows "3 of 41"
    /// without holding 41 rows.
    #[serde(rename = "find")]
    Find {
        pane: String,
        query: String,
        matches: Vec<FindMatch>,
        total: u32,
        /// Which of `matches` the search landed on, or `None` when nothing matched.
        current: Option<u32>,
    },
    /// Where a `paste` sent with `typed: false` or an `id` landed, or why it did not. `text` is what the
    /// reply carrying it should say for it, which is the node's call: muffit's TUI, Claude and
    /// Codex attach a picture only from a bracketed paste.
    #[serde(rename = "pasted")]
    Pasted {
        pane: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refused: Option<String>,
    },
    /// A program in the pane copied something, sent to the device last used on the pane and to no
    /// other. `text` is left out when `bytes` is more than the wire carries.
    #[serde(rename = "clipboard")]
    Clipboard {
        pane: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        bytes: usize,
    },
    /// How many more chunks of a `paste.open` the node will take.
    #[serde(rename = "paste.more")]
    PasteMore { rid: u64, n: u32 },
    /// The node wants no more of that paste. Why is on the `pasted` or `error` beside it.
    #[serde(rename = "paste.stop")]
    PasteStop { rid: u64 },
    /// What a `convo.find` matched, over the pane's whole transcript.
    ///
    /// `total` is every matching **turn**; `matches` is a capped list of them, newest first —
    /// the end the reader is standing at and the direction `convo.load` pages in.
    #[serde(rename = "convo.find")]
    ConvoFind {
        pane: String,
        query: String,
        matches: Vec<ConvoMatch>,
        total: u32,
    },
    #[serde(rename = "grid.reset")]
    GridReset {
        pane: String,
        cols: u16,
        rows: u16,
        rows_data: Vec<RowRuns>,
        cursor: Cursor,
        links: Vec<String>,
        /// Only on a pane whose `watch` asked for a reflowed view: whether this grid is one.
        #[serde(skip_serializing_if = "Option::is_none")]
        reflow: Option<crate::provider::Reflow>,
    },
    #[serde(rename = "grid.patch")]
    GridPatch {
        pane: String,
        rows: Vec<RowRuns>,
        cursor: Cursor,
        /// Absent unless the pane's link table grew; the protocol document only shows `links` on
        /// `grid.reset`, but a hyperlink can first appear inside a patch.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        links: Vec<String>,
    },
    #[serde(rename = "scrollback")]
    Scrollback {
        pane: String,
        from_top: u32,
        rows: Vec<RowRuns>,
        total_rows: u32,
        complete: bool,
        capped: bool,
        /// Which run of rows this document belongs to — [`ScrollbackDoc::era`]. A client holding
        /// rows of an older era must throw them away rather than append these to them, whatever
        /// the indices look like: a ring that was discarded and filled again serves its refill
        /// exactly where a tail would land (probe #498).
        ///
        /// Additive, and omitted while it is zero: a node that never sends it, and a client that
        /// has never heard of it, both behave as every build before this one did.
        #[serde(default, skip_serializing_if = "is_first_era")]
        era: u32,
    },
    #[serde(rename = "convo")]
    Convo {
        pane: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cursor: Option<String>,
        more: bool,
        /// **This page is the pane's whole conversation, and anything else held for the pane
        /// belongs to a transcript that has been left.**
        ///
        /// A page merges by id, which is what lets `convo.load` prepend older slices of the same
        /// transcript — and what leaves a stale conversation underneath a new one when the pane
        /// has moved. The node takes the stale turns off by name where it knows them, but a
        /// client that reconnects arrives on a socket carrying no history and the node itself
        /// restarts, so there are cases where nothing on this end can name them. Additive: a
        /// client that has never heard of the field merges, exactly as it does today.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
        /// Which launched conversation this page is of, absent for the pane's own. A client that
        /// has never heard of the field only ever receives pages without it, because a page with
        /// one is only ever an answer to a verb such a client cannot send.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sub: Option<String>,
        turns: Vec<Carried>,
    },
    /// Turns added *or revised*. A tool turn is replaced by id when its result lands, so a client
    /// that appends renders every tool twice.
    #[serde(rename = "convo.turn")]
    ConvoTurn {
        pane: String,
        /// Which launched conversation these turns belong to, absent for the pane's own.
        ///
        /// A subagent's transcript grows while it runs, so a reader who opened one wants it to
        /// keep arriving rather than to close and re-open it — but a turn of a *launched*
        /// conversation must never be appended to the pane's own, which would put a subagent's
        /// words in the parent's voice. Absent is what every turn carried before this, so a client
        /// that has never heard of the field only ever receives the turns it already understood.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sub: Option<String>,
        turns: Vec<Carried>,
    },
    /// `question: null` is how a prompt clears, so it is serialised as null rather than omitted.
    #[serde(rename = "pending")]
    Pending {
        pane: String,
        question: Option<String>,
        options: Vec<PendingOption>,
        source: PendingSource,
        /// The dialog's own title — `Indentation`, `Test suites` — which the harness draws above
        /// the question and which says what the question is *about* in two words. Absent on a
        /// dialog that draws none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        header: Option<String>,
        /// Whether this question takes several answers at once.
        ///
        /// **It changes what a press means**, which is why it is on the wire rather than left to
        /// look the same: on a single-answer question a bare digit answers and the dialog closes
        /// (#413), and on a multi-answer one the same digit *toggles* a checkbox and the dialog
        /// stays up until something submits it (#421). A client that cannot tell them apart offers
        /// a press that looks like an answer and silently is not.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        multi: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<String>,
        /// Which question this is, on one a hook asked. An `answer` naming another is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<PendingKind>,
        /// A form's inputs. Its `Submit` is answered with `reply.form.values`, one per field
        /// by `name`, typed as the field says.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<crate::conversation::AskField>,
    },
    /// The harness's own word that a prompt was submitted, with its exact text (#631).
    #[serde(rename = "convo.heard")]
    ConvoHeard { pane: String, text: String },
    #[serde(rename = "claude.hooks")]
    ClaudeHooks {
        pane: String,
        state: HooksState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<HooksScope>,
        ask: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
    },
    /// What the harness wrote down about the *session* rather than about any one turn — its own
    /// title for the conversation, how long each turn took, what is queued behind the one running,
    /// which mode it is in, where it was compacted.
    ///
    /// **Sent once, when a conversation opens.** Collecting it is a whole-transcript read, measured
    /// at 154 ms for 29.4 MB, so it is not something a poll may do — and none of it changes often
    /// enough to be worth re-reading at the follow rate. Every field is optional and a harness with
    /// nothing to say sends an empty object, so a client draws nothing for what it does not get.
    #[serde(rename = "convo.facets")]
    ConvoFacets {
        pane: String,
        facets: kampr_journal::Facets,
    },
    /// The line the operator has half-typed at the pane's own keyboard and not yet sent.
    ///
    /// **`input` appends to whatever is already on that line**, which is herdr's `pane.send_text`
    /// doing exactly what it says — so a sentence started at the desk and a reply sent from a
    /// phone submit as one run-on line, and nothing on the phone showed the first half. This is
    /// that half, published so it can be seen before it is added to.
    ///
    /// **Not the live turn.** That one lifts the message the *harness* is painting; this one lifts
    /// what a *person* left in the box, and the two are read off different halves of the screen.
    ///
    /// `text` is null when the composer is empty, which is how the strip is taken down — the same
    /// shape `pending` uses for a question that has been answered. `clear` is the keystroke
    /// measured to empty this harness's composer, and is **absent where nobody has measured one**:
    /// a client offers the takeover only for a harness that carries it, and never guesses a key.
    /// Sent when the line moves and not on a tick, so a composer nobody is typing into is free.
    ///
    /// `caret` and `keys` ride only on a box that is drawn with the caret in it, empty or not:
    /// where the pane's caret is, in characters into `text`, and the keys measured to edit that
    /// harness's box one character at a time. A client mirrors its reply box into the pane only
    /// while `keys` is present, and a frame without it is a box nothing may be typed into.
    #[serde(rename = "convo.composer")]
    ConvoComposer {
        pane: String,
        text: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        clear: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caret: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        keys: Option<kampr_journal::EditKeys>,
    },
    /// What a conversation can do, as the source says it: a control the client does not draw is an
    /// ability the source does not declare.
    #[serde(rename = "convo.abilities")]
    ConvoAbilities {
        pane: String,
        abilities: crate::conversation::Abilities,
    },
    /// The turn as it is being written: the text so far and the tool calls as their arguments
    /// arrive. Sent on the streaming edge while a turn runs and withdrawn by the recorded turn.
    #[serde(rename = "convo.live")]
    ConvoLive {
        pane: String,
        live: crate::conversation::Live,
    },
    /// The same of a conversation this pane launched, while the client has it open.
    #[serde(rename = "convo.sub.live")]
    ConvoSubLive {
        pane: String,
        sub: String,
        live: crate::conversation::Live,
    },
    /// The words of a thinking the client opened with `convo.think`.
    #[serde(rename = "convo.thought")]
    ConvoThought {
        pane: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub: Option<String>,
        id: String,
        /// `text` is the beginning of it, and what a client holds of it goes.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        start: bool,
        text: String,
    },
    /// Part of a block that was sent cut, in answer to `convo.whole`. `next` is where the part
    /// after it begins, absent on the last.
    #[serde(rename = "convo.piece")]
    ConvoPiece {
        pane: String,
        #[serde(flatten)]
        slot: crate::conversation::BlockAt,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        next: Option<usize>,
        /// The node no longer has it, and `text` is empty.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        gone: bool,
    },
    #[serde(rename = "convo.tasks")]
    ConvoTasks {
        pane: String,
        tasks: Vec<crate::conversation::Task>,
    },
    /// A watched task's output, as it arrives. `ended` is null while it runs and names the end
    /// once, with the summary the task gave.
    #[serde(rename = "convo.task")]
    ConvoTask {
        pane: String,
        id: String,
        at: u64,
        text: String,
        /// `text` is the beginning of what is served, and what a client holds of it goes.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        start: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        ended: Option<crate::conversation::TaskEnd>,
    },
    #[serde(rename = "convo.state")]
    ConvoState {
        pane: String,
        state: crate::conversation::RunState,
    },
    /// `trouble: null` is how a trouble clears, so it is serialised as null rather than omitted.
    #[serde(rename = "convo.trouble")]
    ConvoTrouble {
        pane: String,
        trouble: Option<crate::conversation::Trouble>,
    },
    #[serde(rename = "convo.session")]
    ConvoSession {
        pane: String,
        facts: crate::conversation::SessionFacts,
    },
    #[serde(rename = "convo.controls")]
    ConvoControls {
        pane: String,
        controls: Vec<crate::conversation::Control>,
    },
    #[serde(rename = "convo.actions")]
    ConvoActions {
        pane: String,
        actions: Vec<crate::conversation::Action>,
    },
    #[serde(rename = "convo.limits")]
    ConvoLimits {
        pane: String,
        limits: crate::conversation::Limits,
    },
    #[serde(rename = "convo.context")]
    ConvoContext {
        pane: String,
        context: crate::conversation::ContextUse,
    },
    #[serde(rename = "convo.suggested")]
    ConvoSuggested {
        pane: String,
        kind: crate::conversation::SuggestKind,
        query: String,
        items: Vec<crate::conversation::Suggestion>,
    },
    /// What an action the client sent did, and what it said back.
    #[serde(rename = "convo.acted")]
    ConvoActed {
        pane: String,
        action: String,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// What became of a `convo.say`, named by the id the client gave it: handed to the worker, or
    /// refused and why.
    #[serde(rename = "convo.said")]
    ConvoSaid {
        pane: String,
        sub: String,
        id: String,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Where an `input` that carried an id stands, and what came of an `input.unqueue`.
    #[serde(rename = "convo.input")]
    ConvoInput {
        pane: String,
        id: String,
        state: crate::conversation::InputState,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    #[serde(rename = "error")]
    Error {
        code: ErrorCode,
        message: String,
        pane: Option<String>,
        /// Which node this is about, when it is about a node rather than a pane.
        ///
        /// **The client is the only half that can tell a fault from an interruption.** A node
        /// going unreachable used to be sent with no subject at all, so every client showed it
        /// the only way it could — a strip over whatever screen was open — and a node the
        /// operator was not looking at interrupted a pane on a different one. The node cannot
        /// know which pane is on screen and must not guess; naming itself is what lets the half
        /// that does know decide whether to say it loudly or leave it to the herd screen.
        ///
        /// Additive: absent is what every error carried before this, and a client that has never
        /// heard of the field behaves exactly as it does today.
        #[serde(skip_serializing_if = "Option::is_none")]
        node: Option<String>,
        /// With `approval_required`: the approval the refused write is waiting on, which the
        /// device sees settle in `approvals` (docs/28).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<String>,
    },
    #[serde(rename = "pong")]
    Pong { n: u64 },
    /// What agent grants are waiting on the operator for, and what was answered lately. A full
    /// device is sent every one; an agent only its own (docs/28).
    #[serde(rename = "approvals")]
    Approvals { items: Vec<Approval> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    /// The agent device's name, which is the `grant` on its runs.
    pub grant: String,
    /// Which of the grant's agents asked: one grant serves every agent on its machine, so the
    /// grant alone does not say. `kampr mcp` names it by the directory the agent runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// `start`, `input`, `manage`, `read` or `write`.
    pub action: String,
    pub node: String,
    /// The directory a start runs in, or the path a copy reads or writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The other end of a copy between two nodes, allowed or not by the same answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also: Option<ApprovalPlace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// What a person reads: the command, or the text to be typed and where.
    pub summary: String,
    pub state: ApprovalState,
    pub at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalPlace {
    pub action: String,
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

impl Approval {
    /// The grant, and which of its agents asked when it said.
    pub fn asker(&self) -> String {
        match &self.session {
            Some(session) => format!("{} · {session}", self.grant),
            None => self.grant.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Allowed,
    Denied,
    /// Nobody answered in time; the agent asks again if it still wants to.
    Lapsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and write a rule so the same thing is not asked again.
    Always,
    Deny,
}

impl ServerMsg {
    pub fn convo(pane: &str, page: Page, fresh: bool) -> Self {
        Self::Convo {
            pane: pane.to_string(),
            cursor: page.cursor,
            more: page.more,
            fresh,
            sub: None,
            turns: page.turns.into_iter().map(Carried::from).collect(),
        }
    }

    pub fn convo_piece(pane: &str, slot: crate::conversation::BlockAt, piece: Option<Piece>) -> Self {
        let gone = piece.is_none();
        let (text, next) = piece.map(|p| (p.text, p.next)).unwrap_or_default();
        Self::ConvoPiece {
            pane: pane.to_string(),
            slot,
            text,
            next,
            gone,
        }
    }

    /// Turns added or revised, in as many messages as they need.
    pub fn convo_turns(pane: &str, sub: Option<&str>, turns: Vec<Turn>) -> Vec<Self> {
        batches(turns)
            .into_iter()
            .map(|turns| Self::ConvoTurn {
                pane: pane.to_string(),
                sub: sub.map(str::to_string),
                turns: turns.into_iter().map(Carried::from).collect(),
            })
            .collect()
    }

    /// A page of a conversation the pane's agent launched. Always `fresh`: it is not a slice of
    /// the pane's own transcript and has no turn in common with it, so there is nothing for a
    /// client to merge it into.
    pub fn convo_sub(pane: &str, sub: &str, page: Page) -> Self {
        Self::Convo {
            pane: pane.to_string(),
            cursor: page.cursor,
            more: page.more,
            fresh: true,
            sub: Some(sub.to_string()),
            turns: page.turns.into_iter().map(Carried::from).collect(),
        }
    }
}

/// Every code an `error` frame can carry. One vocabulary rather than two: a node that spelled its
/// codes as strings beside a typed enum nothing constructed had already drifted — the enum was
/// missing three codes production emitted and carried one it never did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotWriter,
    UnknownPane,
    NodeOffline,
    HerdrUnavailable,
    BadRequest,
    NotFound,
    Revoked,
    /// `manage` only: an op this node has no verb for. Not on the v1 list, because v1 had no
    /// `manage`.
    Unsupported,
    /// The herd is reachable and this pane's *screen* is not. Distinct from `herdr_unavailable`,
    /// which is the socket being down and the whole herd with it: here the node is answering, the
    /// pane list is right, and only the frames are missing.
    StreamUnavailable,
    /// A `close` naming a workspace that has linked worktree workspaces open. herdr will not break
    /// the group up (#514), so the only closes available are the whole group or nothing — and
    /// which of those the operator meant is not something a node may decide for them. The message
    /// counts what would go; a client that knows this code offers the group close, and one that
    /// does not renders the sentence, which the wire's rule already required of it.
    WorkspaceGroupCloseRequired,
    /// A native session refused what was asked of it: it has ended, or its keeper is not
    /// answering. Never herdr's fault, so never `herdr_unavailable`.
    SessionUnavailable,
    /// A Claude hand-over that would stop a turn, a question or a command in flight. The message
    /// names what; the same op with `interrupt` stops it and moves.
    Busy,
    /// A `worktree.remove` that would lose changed files. The message counts them; the same op with
    /// `force` removes the worktree.
    WorktreeDirty,
    /// The `git.*` refusals a client acts on (docs/33); `message` is git's own words.
    GitNothingStaged,
    GitConflict,
    GitIdentity,
    GitAuth,
    GitRejected,
    GitHook,
    Git,
    /// An agent's write that its grant's mode sends to the operator. The `error` names the
    /// approval; the same write sent again once it is allowed goes through (docs/28).
    ApprovalRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflowAsk {
    pub cols: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ClientMsg {
    #[serde(rename = "watch")]
    Watch {
        pane: String,
        #[serde(default)]
        scrollback: bool,
        #[serde(default)]
        conversation: bool,
        /// A native pane's primary screen and history re-laid at this width, without touching
        /// the PTY (docs/17 §3). Absent is the pane's own grid.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reflow: Option<ReflowAsk>,
    },
    #[serde(rename = "unwatch")]
    Unwatch { pane: String },
    /// Submit a question that takes several answers, once the operator has ticked the ones they
    /// want with ordinary `answer` presses.
    ///
    /// **A frame of its own rather than a flag on `answer`.** `answer` carries a required key and
    /// a submit carries none, so expressing this as `answer` would mean reinterpreting a field
    /// every installed client already sends — which the wire's own rule forbids. A new `t` is what
    /// this protocol is additive *by*: a node that has never heard of it ignores the frame, which
    /// leaves the operator exactly where they were.
    ///
    /// The keys are the node's, not the client's, for the reason `answer`'s submit key is: it is a
    /// measurement, and a phone already installed cannot be corrected when a harness changes its
    /// mind. Measured for Claude in #421 — a digit toggles, and it is `\u{1b}[C` then `\r` that
    /// commits — and absent for a harness nobody has probed, which refuses rather than guesses.
    #[serde(rename = "answer.submit")]
    AnswerSubmit {
        pane: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    #[serde(rename = "input")]
    Input {
        pane: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        b64: Option<String>,
        #[serde(default)]
        keys: Option<Vec<String>>,
        /// Typed at the grid, by someone looking at the screen it lands on — never held for a
        /// harness that has not drawn its composer. Absent is a reply, or an installed client that
        /// predates this, and both keep #535's hold.
        #[serde(default)]
        typed: bool,
        /// `text` is one bracketed paste, which the pane's own node frames again as the program
        /// asked: bare for one that never turned 2004 on. A node that predates this writes it as
        /// sent, framed, as every node always did.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        paste: bool,
        /// Which of a hub's clients typed this, set by the hub that relays it: a muffit pane holds
        /// each one's composer text apart until its own carriage return (docs/18).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// The message's own id, minted by the client that sends it: a conversation pane queues
        /// under it and an `input.unqueue` names it. Absent is a client that mints none, and the
        /// node mints one, which that client cannot name. On a terminal it goes with the lone Enter
        /// that submits the message, which a native pane answers with `convo.input`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The queue word the pane's composer chose: `now` preempts the turn in flight, `next`
        /// waits behind it. Absent is the word the composer has never drawn, and the message goes
        /// when the conversation is idle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<String>,
    },
    /// Drop a queued conversation message before it goes, by the id its `input` carried. A new
    /// `t` rather than a flag on `input`: a node that has never heard of it ignores the frame,
    /// which leaves the queue exactly where it was.
    #[serde(rename = "input.unqueue")]
    InputUnqueue { pane: String, id: String },
    /// Bytes for the pane to work on, written to a file on the pane's own node and typed in as
    /// the path to it.
    ///
    /// **The path is the point.** An agent reached over ssh reads a local file perfectly well; it
    /// is the terminal's own image-paste protocol that dies, so nothing here tries to speak one.
    /// `name` is a hint at the stem only — the node owns the directory and derives the extension
    /// from the bytes, because an extension the sender chose is an extension the sender chose.
    ///
    /// `typed: false` writes the file and types nothing: a conversation's composer holds the file
    /// until its reply goes, and a path typed now would sit on the harness's input line, which is
    /// read straight back as the desk line. The node answers it with `pasted`, under `id`, and
    /// answers a typed paste the same way when it carries one.
    #[serde(rename = "paste")]
    Paste {
        pane: String,
        b64: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default = "yes")]
        typed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// A `paste` sent a chunk at a time, so nothing else on the link waits behind the whole of it:
    /// `size` characters of base64, each chunk sent against the node's `paste.more`. Only where
    /// `caps["paste.chunk"]` says so.
    #[serde(rename = "paste.open")]
    PasteOpen {
        /// The sender's own, and its socket's.
        rid: u64,
        pane: String,
        size: usize,
        #[serde(default)]
        name: Option<String>,
        #[serde(default = "yes")]
        typed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// As `input`'s.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    /// The next slice of that base64. The last one completes the paste.
    #[serde(rename = "paste.chunk")]
    PasteChunk { rid: u64, b64: String },
    #[serde(rename = "paste.stop")]
    PasteStop { rid: u64 },
    #[serde(rename = "answer")]
    Answer {
        pane: String,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// The seam's own answer, where the source takes more than a key and a line: a plan
        /// approved, a form filled, a question chosen. Absent is what every answer carried
        /// before this, and a node that has never heard of the field decodes exactly the frame
        /// it decoded before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply: Option<crate::conversation::Reply>,
    },
    #[serde(rename = "convo.load")]
    ConvoLoad { pane: String, before: Option<String> },
    /// A page of a conversation this pane's agent *launched*, named by the handle a `sub` block
    /// carried. Its own verb rather than a field on `convo.load`, so that a node which has never
    /// heard of it ignores the frame exactly as it ignores any other unknown `t` — and so the
    /// page it answers with cannot be mistaken for the pane's own.
    #[serde(rename = "convo.sub")]
    ConvoSub {
        pane: String,
        id: String,
        #[serde(default)]
        before: Option<String>,
    },
    /// A message to a conversation this pane launched, where the source declares `workers`. `id`
    /// is the client's own, and `convo.said` answers to it.
    #[serde(rename = "convo.say")]
    ConvoSay {
        pane: String,
        sub: String,
        text: String,
        id: String,
    },
    /// Search this pane's **whole transcript**, not the turns a client happens to hold.
    ///
    /// The sibling of `find`, one model up: `find` searches the scrollback herdr holds and answers
    /// in rows, this searches the transcript the harness wrote and answers in turns. A client's own
    /// search can only cover the page it opened on and whatever it has paged back to, so its count
    /// is short by however much of the session it has not asked for — this is the count that means
    /// what it says, and every hit names a turn the client can page to.
    ///
    /// Gated on `hello.caps["convo.find"]` for the same reason `find` is: it owes an answer, and a
    /// client newer than its node is the ordinary case on phones that update on their own.
    #[serde(rename = "convo.find")]
    ConvoFind { pane: String, query: String },
    /// Steer the running turn, with the words to steer it by. The words are the seam's
    /// `Command::Steer` second arm, and a steer with none is the plain nudge.
    #[serde(rename = "convo.steer")]
    ConvoSteer {
        pane: String,
        steer: crate::conversation::Steer,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Set a control the source listed, by the id `convo.controls` gave it.
    #[serde(rename = "convo.set")]
    ConvoSet {
        pane: String,
        control: String,
        value: serde_json::Value,
    },
    /// Run an action the source listed, by the id `convo.actions` gave it, with its arguments.
    #[serde(rename = "convo.act")]
    ConvoAct {
        pane: String,
        action: String,
        args: serde_json::Value,
    },
    /// Watch a task's output live. `from` is the line to start at; absent is the first.
    #[serde(rename = "convo.follow")]
    ConvoFollow {
        pane: String,
        id: String,
        #[serde(default)]
        from: u64,
    },
    /// Open or close the words of a thinking, by the id its `think` block or `convo.live.thought`
    /// carries; `sub` is the launched conversation it is in.
    #[serde(rename = "convo.think")]
    ConvoThink {
        pane: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sub: Option<String>,
        id: String,
        open: bool,
    },
    /// Ask for part of a block a turn's `cut` names, from byte `at` of it.
    #[serde(rename = "convo.whole")]
    ConvoWhole {
        pane: String,
        #[serde(flatten)]
        slot: crate::conversation::BlockAt,
    },
    /// Ask the source for its suggestions of a kind, for a prefix.
    #[serde(rename = "convo.suggest")]
    ConvoSuggest {
        pane: String,
        kind: crate::conversation::SuggestKind,
        query: String,
    },
    /// Search this pane's **whole** scrollback, not the rows a client happens to hold.
    ///
    /// A verb of its own rather than a field on `watch`, because it is a question with an answer
    /// and `watch` is a subscription — and because a node that has never heard of it must ignore
    /// the frame, which is what a new `t` gets for free.
    ///
    /// `from` is where to search from, in **rows from the bottom** — the one coordinate herdr's
    /// scrollback and a client's ring share exactly, since both are contiguous and both end on the
    /// live row. Absent means the bottom.
    #[serde(rename = "find")]
    Find {
        pane: String,
        query: String,
        /// `true` searches towards the top, which is what `/` means in a pager and what herdr's
        /// own copy mode does.
        #[serde(default = "yes")]
        backward: bool,
        #[serde(default)]
        from: Option<u32>,
    },
    /// The operator has read this pane's finish, on this device.
    ///
    /// herdr's `done` falls only when the pane is focused at the desk, which Kampr may never do,
    /// so without this a finish read on one device stayed unread on every other — and on the
    /// phone's notification. The node keeps it and publishes the pane as `idle` from then on.
    ///
    /// `at` is the pane's `updated_at` as this client saw it, so a pane that finished again
    /// before the frame arrived is not marked read for work nobody has looked at.
    #[serde(rename = "done.read")]
    DoneRead {
        pane: String,
        #[serde(default)]
        at: Option<String>,
    },
    #[serde(rename = "resync")]
    Resync,
    #[serde(rename = "ping")]
    Ping { n: u64 },
    /// A full device's answer to an agent's approval.
    #[serde(rename = "approve")]
    Approve { id: String, decision: Decision },
}

/// How many pens one connection may be told about.
///
/// The wire says ids are stable for the life of a connection, so nothing can ever be evicted from
/// the table — which makes it an unbounded per-connection allocation, and a 24-bit gradient on a
/// 93x40 pane mints up to 3700 pens *per frame*. Real content uses hundreds, so this is far above
/// anything a terminal produces on purpose and still a ceiling.
const MAX_STYLES: usize = 4096;

/// How many bits of each RGB channel survive the fallback lookup. Three is 512 buckets a channel,
/// which puts a gradient's neighbours in the same bucket — the whole point of the degradation.
const COARSE_BITS: u8 = 3;

/// Per-connection style interning. Ids are stable for the life of a connection, and style 0 is
/// always the default pen, so a client can render before the first `styles` message arrives.
#[derive(Debug, Default)]
pub struct Encoder {
    entries: Vec<Style>,
    index: HashMap<Style, u32>,
    sent: u32,
    /// Built once the table fills, and never after: the entries it indexes cannot change again.
    nearest: HashMap<Style, u32>,
}

impl Encoder {
    pub fn new() -> Self {
        let default = Style::default();
        Self {
            entries: vec![default],
            index: HashMap::from([(default, 0)]),
            sent: 1,
            nearest: HashMap::new(),
        }
    }

    fn intern(&mut self, style: Style) -> u32 {
        if let Some(id) = self.index.get(&style) {
            return *id;
        }
        if self.entries.len() >= MAX_STYLES {
            return self.nearest_to(style);
        }
        let id = self.entries.len() as u32;
        self.entries.push(style);
        self.index.insert(style, id);
        id
    }

    /// The closest pen the client already holds. Additive and invisible to an old client: the
    /// wire still only ever names an id it was told about, and a gradient past the ceiling
    /// degrades in colour rather than in correctness.
    fn nearest_to(&mut self, style: Style) -> u32 {
        if self.nearest.is_empty() {
            for (id, held) in self.entries.iter().enumerate() {
                self.nearest.entry(coarse(*held)).or_insert(id as u32);
            }
        }
        self.nearest.get(&coarse(style)).copied().unwrap_or(0)
    }

    pub fn take_styles(&mut self) -> Option<Styles> {
        if self.sent as usize == self.entries.len() {
            return None;
        }
        let from = self.sent;
        self.sent = self.entries.len() as u32;
        Some(Styles {
            from,
            styles: self.entries[from as usize..].to_vec(),
        })
    }

    pub fn rows(&mut self, diffs: &[RowDiff]) -> Vec<RowRuns> {
        diffs
            .iter()
            .map(|d| RowRuns {
                row: d.row,
                runs: self.runs(&d.cells),
            })
            .collect()
    }

    fn runs(&mut self, cells: &[Cell]) -> Vec<Run> {
        let blank = Cell::default();
        let end = cells.iter().rposition(|c| *c != blank).map_or(0, |i| i + 1);
        let mut runs: Vec<Run> = Vec::new();
        let mut at = 0usize;
        for (i, cell) in cells[..end].iter().enumerate() {
            // The right half of a double-width glyph is carried by its lead's `w`, not by a
            // character of its own.
            if cell.is_tail() {
                continue;
            }
            let w = if cells.get(i + 1).is_some_and(Cell::is_tail) {
                2
            } else {
                1
            };
            let s = self.intern(Style {
                fg: cell.fg,
                bg: cell.bg,
                attrs: cell.attrs,
            });
            match runs.last_mut() {
                Some(r) if r.s == s && r.l == cell.link && r.w == w => {
                    r.x.push(cell.ch);
                    at += 1;
                }
                _ => {
                    runs.push(Run {
                        s,
                        x: cell.ch.to_string(),
                        l: cell.link,
                        w,
                        m: Vec::new(),
                    });
                    at = 0;
                }
            }
            let marks = cell.marks();
            if !marks.is_empty() {
                let run = runs.last_mut().expect("just pushed or matched");
                run.m.resize(at, String::new());
                run.m.push(marks.to_string());
            }
        }
        runs
    }

    /// Emits the `styles` message first when the update introduced new pens, so a client never
    /// sees a run referencing a style id it has not been told about.
    pub fn encode(&mut self, pane: &str, update: &PaneUpdate) -> Vec<ServerMsg> {
        let rows = self.rows(update.rows());
        let mut out = Vec::with_capacity(2);
        if let Some(s) = self.take_styles() {
            out.push(ServerMsg::Styles(s));
        }
        out.push(match update {
            PaneUpdate::Reset {
                cols,
                rows: n,
                cursor,
                links,
                ..
            } => ServerMsg::GridReset {
                pane: pane.to_string(),
                cols: *cols,
                rows: *n,
                rows_data: rows,
                cursor: *cursor,
                links: links.as_ref().clone(),
                reflow: None,
            },
            PaneUpdate::Patch {
                cursor, new_links, ..
            } => ServerMsg::GridPatch {
                pane: pane.to_string(),
                rows,
                cursor: *cursor,
                links: new_links.as_ref().clone(),
            },
        });
        out
    }

    pub fn encode_scrollback(&mut self, pane: &str, doc: &ScrollbackDoc) -> Vec<ServerMsg> {
        let rows = self.rows(&doc.rows);
        let mut out = Vec::with_capacity(2);
        if let Some(s) = self.take_styles() {
            out.push(ServerMsg::Styles(s));
        }
        out.push(ServerMsg::Scrollback {
            pane: pane.to_string(),
            from_top: doc.from_top,
            rows,
            total_rows: doc.total_rows,
            complete: doc.complete,
            capped: doc.capped,
            era: doc.era,
        });
        out
    }
}
