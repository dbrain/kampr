use kampr_core::registry::PaneUpdate;
use kampr_core::scrollback::ScrollbackDoc;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// This device's role, as `hello` gave it or as a mid-connection `role` frame changed it.
///
/// Anything that is not the exact string `full` or `agent` reads as read-only. A node one release ahead may
/// name a role this build has never heard of, and the only safe reading of an unknown permission
/// is the one that draws no write affordances — the same rule the store applies to an unparseable
/// role row (`08-threat-model.md` §7.6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Role {
    Full,
    #[default]
    Readonly,
    Agent,
}

impl Role {
    pub fn writes(self) -> bool {
        matches!(self, Self::Full | Self::Agent)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Readonly => "readonly",
            Self::Agent => "agent",
        }
    }
}

impl<'de> Deserialize<'de> for Role {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Ok(match name.as_str() {
            "full" => Self::Full,
            "agent" => Self::Agent,
            _ => Self::Readonly,
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Caps {
    pub push: bool,
    pub scrollback: bool,
    pub conversation: bool,
    pub manage: bool,
    pub mesh: bool,
    pub attachments: bool,
    /// **The one verb on this wire that owes an answer.** Everything else is fire-and-forget, and
    /// an unknown `t` being ignored is what makes that safe; a `find` sent to a node with no verb
    /// for it leaves a search waiting for a frame that will never arrive. Defaults false.
    pub find: bool,
    /// The transcript search beside it, promised **separately**: a peer can be new enough for one
    /// and predate the other, and one promise standing in for the other is a search that hangs.
    #[serde(rename = "convo.find")]
    pub convo_find: bool,
    #[serde(rename = "herd.order")]
    pub herd_order: bool,
    #[serde(rename = "herd.tags")]
    pub herd_tags: bool,
    /// Absent, this node keeps no visits and a client keeps its own (docs/36 §3).
    #[serde(rename = "herd.visits")]
    pub herd_visits: bool,
    /// Absent, a file goes as the one `paste` frame and everything else waits behind it.
    #[serde(rename = "paste.chunk")]
    pub paste_chunk: bool,
    /// Absent, a container's detail is asked for every few seconds instead of pushed.
    #[serde(rename = "docker.watch")]
    pub docker_watch: bool,
    /// The node this client is connected to serves forwards (docs/31).
    pub forward: bool,
    /// The node this client is connected to lists pull requests (docs/37).
    #[serde(rename = "prs.list")]
    pub prs_list: bool,
    /// And reads the one a branch has.
    #[serde(rename = "prs.one")]
    pub prs_one: bool,
    /// The node this client is connected to keeps automations (docs/38).
    pub autos: bool,
    /// The node this client is connected to answers `notices.watch` (docs/16).
    pub notices: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Security {
    pub tier: u8,
    pub origin: String,
    pub encrypted: bool,
    pub unencrypted_banner: bool,
    pub passkeys: bool,
    pub push: bool,
    pub installable: bool,
    pub unlocks: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub node_id: String,
    #[serde(default)]
    pub node_name: String,
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    pub role: Role,
    #[serde(default)]
    pub caps: Caps,
    #[serde(default)]
    pub device: DeviceInfo,
    #[serde(default)]
    pub security: Security,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Managed {
    pub op: String,
    pub ok: bool,
    pub id: Option<String>,
    /// Open, exactly as `error.code` is: a refusal a hub forwarded from a peer may name a code
    /// this build has never seen, and the `message` beside it is what a person reads either way.
    pub code: Option<String>,
    pub message: Option<String>,
    pub layout: Option<Value>,
    pub detail: Option<Value>,
    /// `claude.resumable` and `native.resumable` answer with a list under this one name.
    pub resumable: Option<Value>,
    pub worktrees: Option<Value>,
    pub approval: Option<String>,
    /// `mcp.install`: false when Claude already had Kampr's server.
    pub installed: Option<bool>,
    /// `away.digest` and `away.summary` (docs/35).
    pub agents: Option<Vec<crate::AwayAgent>>,
    pub summary: Option<crate::AwaySummary>,
    /// `prs.list` (docs/37).
    pub pulls: Option<crate::PullList>,
    /// `prs.one`: absent where the branch has none.
    pub pull: Option<crate::BranchPull>,
    /// `auto.list`, `auto.about` and `auto.try` (docs/38).
    pub autos: Option<crate::AutoList>,
    pub about: Option<crate::AutoAbout>,
    pub would: Option<Vec<crate::AutoWould>>,
    /// `auto.run`: what it waits for, where it could not go at once.
    pub queued: Option<String>,
    pub history: Option<Vec<crate::HistoryEntry>>,
    pub more: Option<bool>,
    /// `history.search`: what it found, how many in all, what it read, and why it stopped early.
    pub hits: Option<Vec<crate::history::SearchHit>>,
    pub total: Option<u64>,
    pub scanned_bytes: Option<u64>,
    pub stopped: Option<String>,
    /// `search.convos`: conversations it answered without, which it is reading now.
    pub unread: Option<u32>,
    /// `git.commit`: the commit made.
    pub sha: Option<String>,
    /// `git.pr`: the pull request opened.
    pub url: Option<String>,
    /// `file.copy`: the ticket its bytes go under, and what they are (docs/28).
    pub copy: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PendingOption {
    pub key: String,
    pub label: String,
    /// What the dialog says the option means. Absent on a prompt that draws none.
    pub detail: Option<String>,
    /// Whether it is ticked, on a question that takes several answers.
    pub chosen: bool,
    /// Answered with words the operator types, sent as the answer's `text`.
    pub text: bool,
}

/// What a node can be asked to make, as opposed to what it can do — the answer to a `caps`
/// request. `served` is the difference between a session that is running and one this node is
/// serving as a node of its own, and a client must not offer to open a pane on the latter.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NodeCaps {
    pub node: String,
    pub agent_kinds: Vec<String>,
    /// The harnesses `agent.start` can run as a Kampr session, herdr or not.
    pub native_agents: Vec<String>,
    pub sessions: Vec<SessionCaps>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SessionCaps {
    pub name: String,
    pub running: bool,
    pub served: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Pending {
    pub pane: String,
    pub question: Option<String>,
    pub options: Vec<PendingOption>,
    pub source: String,
    /// The dialog's own title, where it draws one.
    pub header: Option<String>,
    /// Whether it takes several answers at once.
    ///
    /// **A press means something different here.** On a single-answer question the key this
    /// client sends answers it and the dialog closes; on this one the same key *ticks a box* and
    /// the dialog stays up until `answer.submit` commits it (#421).
    pub multi: bool,
    /// What a hook-owned request would act on: a command, a path, a URL, or its input as JSON.
    pub context: Option<String>,
    /// Which question this is, where the node names one. An answer carries it back so the node can
    /// refuse a press aimed at a question that has since been replaced.
    pub id: Option<String>,
    /// `permission`, `question`, `plan` or `form`, where the node knows. An open string: a
    /// word this build has never heard of is answered by its keys, as before there was one.
    pub kind: Option<String>,
    pub fields: Vec<PendingField>,
}

impl Pending {
    /// A prompt is cleared by the same message with a null question; there is no resolved event.
    pub fn outstanding(&self) -> bool {
        self.question.is_some()
    }

    /// A form answered from here: its `1` is sent with the values of its `fields`. A hooked
    /// form publishes none, and is the terminal's.
    pub fn form(&self) -> bool {
        self.kind.as_deref() == Some("form") && !self.fields.is_empty()
    }

    /// What it acts on: its context, or a form's fields one per line.
    pub fn described(&self) -> Option<String> {
        match self.context.as_deref().filter(|c| !c.trim().is_empty()) {
            Some(context) => Some(context.to_string()),
            None if self.fields.is_empty() => None,
            None => Some(
                self.fields
                    .iter()
                    .map(PendingField::described)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        }
    }
}

/// One input of a form, as `pending.fields` carries it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PendingField {
    pub name: String,
    pub title: Option<String>,
    pub detail: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub required: bool,
    pub choices: Vec<String>,
}

impl PendingField {
    pub fn label(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }

    /// `Colour (colour) · string · required · red|teal`, the hook card's wording for a field.
    pub fn described(&self) -> String {
        let mut parts = vec![match &self.title {
            Some(title) => format!("{title} ({})", self.name),
            None => self.name.clone(),
        }];
        parts.push(self.kind.clone());
        if self.required {
            parts.push("required".into());
        }
        if !self.choices.is_empty() {
            parts.push(self.choices.join("|"));
        }
        parts.extend(self.detail.clone());
        parts.join(" · ")
    }
}

/// Where Kampr's Claude hooks stand for a pane's Claude. `state` and `scope` are open strings: a
/// word this build does not know offers nothing rather than a guess.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ClaudeHooks {
    pub pane: String,
    pub state: String,
    pub scope: Option<String>,
    pub ask: bool,
    pub project: Option<String>,
}

/// One page of a transcript, envelope decoded and turns left as they arrived.
///
/// The merge rule lives here in the envelope — `fresh` replaces, absent merges by id — and the
/// blocks inside a turn are the conversation renderer's business.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ConvoPage {
    pub pane: String,
    pub cursor: Option<String>,
    pub more: bool,
    pub fresh: bool,
    pub turns: Vec<Value>,
    /// The handle of a conversation the pane's agent **launched**, absent on the pane's own. A
    /// page wearing one is always `fresh`: a launched conversation shares no turn id with the
    /// transcript it was launched from, so there is nothing to merge it into.
    pub sub: Option<String>,
}

/// Why a pane has no picture, or why an op was refused.
///
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Found {
    pub pane: String,
    pub query: String,
    pub matches: Vec<kampr_core::wire::FindMatch>,
    pub total: u32,
    pub current: Option<u32>,
}

/// `code` is a **String** and not an enum on purpose: the vocabulary is open, a hub forwards a
/// peer's codes verbatim, and a client that failed on one it did not know would hide the
/// diagnosis it was sent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Failure {
    pub code: String,
    pub message: String,
    pub pane: Option<String>,
    /// The machine it is about, where it is about one rather than a pane or an op.
    pub node: Option<String>,
    pub approval: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Pasted {
    pub pane: String,
    pub id: Option<String>,
    /// What a reply says for the file, which is the node's call.
    pub text: Option<String>,
    pub refused: Option<String>,
}

/// What a program in a pane copied. `text` is absent when it was more than the wire carries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Clipboard {
    pub pane: String,
    pub text: Option<String>,
    pub bytes: usize,
}

/// The commands this node remembers: the last few run, and the ones somebody kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FleetBook {
    pub recent: Vec<BookEntry>,
    pub saved: Vec<BookEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BookEntry {
    pub id: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub label: Option<String>,
}

impl BookEntry {
    /// A typed line is stored as its single argument, so this is the line as it was typed.
    pub fn command(&self) -> String {
        self.args.join(" ")
    }
}

impl FleetBook {
    pub fn entry(&self, id: &str) -> Option<&BookEntry> {
        self.saved.iter().chain(&self.recent).find(|e| e.id == id)
    }
}

/// `at` is what changed and is merged; `rests` is every one, and absent while there is no new one.
#[derive(Debug, Deserialize)]
pub(crate) struct Visits {
    #[serde(default)]
    pub at: std::collections::HashMap<String, i64>,
    pub rests: Option<Vec<(i64, i64)>>,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The socket is up and the node has greeted it.
    Connected(Box<Hello>),
    /// The socket is gone. Cached grids are kept and marked stale; there is no spinner, and the
    /// swap happens on the `grid.reset` that follows the next greeting.
    Disconnected {
        reason: String,
    },
    /// The node turned this device's token away. Follows the `Disconnected` it caused, on every
    /// attempt, because the token will not get better by itself.
    Refused {
        origin: String,
    },
    Herd,
    /// A mid-connection permission change. Not a second greeting: the herd and the preferences
    /// are untouched, and only the write affordances move.
    Role(Role),
    /// `greeting` marks the unasked third frame of the greeting, which is **not** the answer to
    /// this client's own write.
    Prefs {
        greeting: bool,
    },
    Grid {
        pane: String,
        update: PaneUpdate,
    },
    Scrollback {
        pane: String,
        doc: ScrollbackDoc,
    },
    /// What a `find` matched over the pane's whole scrollback. Positions are rows from the live
    /// row, which is the coordinate a client's own ring shares with the node's history.
    Found {
        pane: String,
        query: String,
        matches: Vec<kampr_core::wire::FindMatch>,
        total: u32,
        current: Option<u32>,
    },
    Convo(ConvoPage),
    /// What a `convo.find` matched over the pane's whole transcript. `total` is every matching
    /// **turn**; `matches` is a capped list of them, newest first.
    ConvoFound {
        pane: String,
        query: String,
        matches: Vec<kampr_core::wire::ConvoMatch>,
        total: u32,
    },
    /// What a harness wrote down about the *session* rather than about a turn. Sent when a
    /// conversation opens and again whenever it moves, and the newest one **replaces** what is
    /// held rather than merging into it.
    ConvoFacets {
        pane: String,
        facets: kampr_journal::Facets,
    },
    ConvoTurn {
        pane: String,
        turns: Vec<Value>,
        /// Which conversation these turns belong to: absent for the pane's own, and the handle of
        /// a launched one the node is following for a reader who opened it.
        sub: Option<String>,
    },
    /// The line the operator has half-typed at the pane's own keyboard and not yet sent. `text` is
    /// `None` when the composer is empty, and `clear` is the keystroke measured to empty it —
    /// absent for a harness nobody has measured one for.
    ConvoComposer {
        pane: String,
        text: Option<String>,
        clear: Option<String>,
    },
    Pending(Pending),
    /// Claude's own hook saying it accepted this prompt, ahead of the transcript's record of it.
    ConvoHeard {
        pane: String,
        text: String,
    },
    ClaudeHooks(ClaudeHooks),
    /// One of the frames a conversation's source declares beyond its turns (docs/21 Phase 2).
    ConvoUpdate {
        pane: String,
        update: crate::convo::ConvoUpdate,
    },
    /// The answer to a `caps` request: the agent kinds this node knows and the sessions it has.
    Caps(NodeCaps),
    /// A `managed` ack nothing was waiting on — one sent without an `rid`, or one whose caller
    /// stopped waiting.
    Managed(Box<Managed>),
    Error(Failure),
    Pong {
        n: u64,
    },
    /// Where a file handed over with an `id` landed, or why it did not.
    Pasted(Pasted),
    /// A program copied, and this is the device last used on its pane.
    Copied(Clipboard),
    /// The node's fleet book moved; it is on the state.
    Book,
    /// The agent approvals moved; they are on the state.
    Approvals,
    /// Sessions were visited on some device; when is on the state.
    Visits,
    /// Somebody else took a pane this client was holding at its window's size.
    HoldLost {
        pane: String,
    },
    /// A `docker.detail` or `docker.error` under the `rid` of a `docker.watch`, as it came.
    Docker(Value),
    /// What the node would have notified this device of, under `notices.watch`.
    Notice(Box<crate::Notice>),
}
