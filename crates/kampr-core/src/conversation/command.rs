use crate::conversation::abilities::{Fact, Steer};
use crate::conversation::facts::{FileRef, Image};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Idle,
    Next,
    Now,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reply {
    Allow {
        input: Option<Value>,
        remember: bool,
    },
    Deny {
        message: Option<String>,
    },
    Choose {
        answers: Vec<String>,
    },
    Plan {
        approve: bool,
        mode: Option<String>,
        feedback: Option<String>,
    },
    Form {
        values: Value,
    },
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuggestKind {
    Files,
    Commands,
}

/// Where in a conversation a part of a block is. `sub` is the launched conversation it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockAt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    pub turn: String,
    pub block: usize,
    #[serde(default)]
    pub at: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Input {
        text: String,
        msg_id: String,
        images: Vec<Image>,
        files: Vec<FileRef>,
        when: When,
    },
    Unqueue {
        msg_id: String,
    },
    Answer {
        ask: String,
        reply: Reply,
    },
    /// An option's key pressed, with the words an option that takes them carries. The source reads
    /// it against what it is asking, as a dialog reads a keystroke: a question's key chooses or
    /// ticks, a plan's revises with the words.
    Press {
        ask: String,
        key: String,
        text: Option<String>,
    },
    /// Commits what is ticked on a question that takes several answers.
    Submit {
        ask: String,
    },
    Steer(Steer, Option<String>),
    Set {
        control: String,
        value: Value,
    },
    Act {
        action: String,
        args: Value,
    },
    Older {
        before: Option<String>,
    },
    Find {
        query: String,
        cap: usize,
    },
    Sub {
        id: String,
        before: Option<String>,
    },
    /// A message to a conversation this one launched.
    Say {
        sub: String,
        text: String,
        msg_id: String,
        images: Vec<Image>,
    },
    Task {
        id: String,
        from: u64,
    },
    Unfollow {
        id: String,
    },
    /// Opens or closes the words of a thinking, by the handle its row carries.
    Think {
        sub: Option<String>,
        id: String,
        open: bool,
    },
    /// The next part of a block that was sent cut.
    Whole(BlockAt),
    Suggest {
        kind: SuggestKind,
        query: String,
    },
    Refresh(Fact),
}
