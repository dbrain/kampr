use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolState {
    Running,
    Done,
    Error,
}

/// The header of something the wire will not carry. `id` resolves at
/// `GET /api/attachment/{pane}/{id}` and nothing else about it is a promise: it is opaque, it is
/// minted by the node that served the turn, and it stops resolving when the pane moves to another
/// transcript.
///
/// `kind` is an open string. A client that does not recognise one offers a download rather than
/// dropping the block, so a future `video` needs no protocol change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Attachment {
    pub id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Which side of a tool call a `code` block sits on.
///
/// A tool card's `lines` has always counted the *result*, and until now the only block beside it
/// was the call's own input — so a `Bash` card read "13 lines" over a one-line command. `Output`
/// names the block that carries what the call produced, and its absence names everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeRole {
    Output,
    /// The plan an agent presented for approval, in markdown, under the card of the call that
    /// presented it.
    Plan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "b", rename_all = "lowercase")]
pub enum Block {
    Md {
        text: String,
        /// Additive: the `text` beside it is the marker an installed client already renders, so a
        /// client that has never heard of this field shows what it showed before.
        #[serde(skip_serializing_if = "Option::is_none")]
        att: Option<Attachment>,
    },
    Code {
        #[serde(skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        text: String,
        /// Additive: absent is the ordinary case, and the ordinary case is every `code` block an
        /// installed client has ever been sent. One that has never heard of the field reads this
        /// as the code block it already reads.
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<CodeRole>,
    },
    Tool {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
        state: ToolState,
    },
    Diff {
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        text: String,
    },
    /// A conversation this turn launched, offered for opening rather than spoken here.
    ///
    /// Its own turns are deliberately **not** inlined: an installed phone would render them as
    /// this turn's reply, which is a lie about who said what. A client that has never heard of
    /// this `b` value drops the block and shows the tool card above it exactly as it does today,
    /// which is the whole of what it shows now.
    Sub {
        /// Opaque, minted by the node that served the turn, and resolved by handing it back.
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        depth: Option<u32>,
    },
    /// Thinking, by its size. Its words are asked for by `id`, which is absent where the harness
    /// kept them to itself.
    Think {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        tokens: u64,
    },
}

/// What a turn is, where that is not the same question as who filed it.
///
/// **Additive, and deliberately not a `Role`.** A harness files its compaction summary under a
/// `user` record and nothing but `isCompactSummary` separates it from a prompt (#259) — so `role`
/// keeps meaning what it has always meant, and a client that has never heard of this field renders
/// exactly the turn it rendered before rather than a value it has to guess at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnKind {
    /// The harness's own summary of the conversation it then dropped. Nobody spoke it and nobody
    /// typed it, and it is the one turn worth keeping and not worth a screenful.
    Compact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Turn {
    pub id: String,
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<TurnKind>,
    pub blocks: Vec<Block>,
}

/// A slice of the transcript running backwards from the newest turn. `cursor` is the id of the
/// oldest turn in `turns` and is what a client echoes back as `convo.load { before }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page {
    pub turns: Vec<Turn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    pub more: bool,
}

/// What went wrong with a turn, read off what the harness itself wrote down.
///
/// `kind` is an open string the way [`Mode`]'s are: the words are Claude's measured vocabulary
/// for now, and a client renders the word it is given rather than matching an enum it would have
/// to be reinstalled to extend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<Retry>,
}

/// A retry of the refused call: which attempt, of how many, and the delay before the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retry {
    pub attempt: u32,
    pub of: u32,
    pub in_ms: u64,
}

/// What one read of the transcript learned about trouble. `Clear` is a word of its own rather
/// than an empty answer, because a read that learned nothing must not take a trouble off the
/// screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TroubleNews {
    Trouble(Trouble),
    Clear,
}

impl Block {
    pub fn md(text: impl Into<String>) -> Self {
        Self::Md {
            text: text.into(),
            att: None,
        }
    }
}

impl Turn {
    pub fn new(id: impl Into<String>, role: Role, at: Option<String>) -> Self {
        Self {
            id: id.into(),
            role,
            at,
            kind: None,
            blocks: Vec::new(),
        }
    }

    /// The tool card at `at`, when that is what sits there, without taking the turn.
    pub fn tool_block(&self, at: usize) -> Option<&Block> {
        match self.blocks.get(at) {
            block @ Some(Block::Tool { .. }) => block,
            _ => None,
        }
    }

    /// The tool card at `at`, when that is what sits there.
    ///
    /// **A turn can hold several.** Claude emits parallel `tool_use` blocks in one assistant
    /// record and their results come back separately, in whatever order the calls finish — so a
    /// result that took the *first* card put its state and its line count on somebody else's
    /// tool, and left its own running for ever. Every parser records where its call's card went.
    pub fn tool_block_mut(&mut self, at: usize) -> Option<&mut Block> {
        match self.blocks.get_mut(at) {
            block @ Some(Block::Tool { .. }) => block,
            _ => None,
        }
    }
}
