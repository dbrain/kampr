use crate::conversation::abilities::Abilities;
use crate::conversation::ask::Ask;
use crate::conversation::command::{BlockAt, SuggestKind};
use crate::conversation::control::{Action, Control};
use crate::conversation::facts::{
    ContextUse, Cost, Limits, RunState, SessionFacts, Suggestion, Task, TaskEnd, Trouble,
};
use kampr_journal::carried::Piece;
use kampr_journal::{Composed, ConvoFound, Facets, Page, Turn};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Abilities(Abilities),
    Page(Page),
    Turns(Vec<Turn>),
    Older(Page),
    Live(Live),
    Facets(Facets),
    Composer(Option<Composed>),
    Heard(String),
    ClaudeHooks(ClaudeHooks),
    Asks(Vec<Ask>),
    Found {
        query: String,
        found: ConvoFound,
    },
    SubPage {
        id: String,
        page: Page,
    },
    SubTurns {
        id: String,
        turns: Vec<Turn>,
    },
    SubLive {
        id: String,
        live: Live,
    },
    /// The words of a thinking this client opened. `sub` is the launched conversation it is in.
    Thought {
        sub: Option<String>,
        id: String,
        /// `text` replaces what was sent of it before, rather than following it.
        start: bool,
        text: String,
    },
    /// A part of a block, or `None` where it is no longer held.
    Whole(BlockAt, Option<Piece>),
    Tasks(Vec<Task>),
    TaskOutput {
        id: String,
        at: u64,
        text: String,
        /// `text` replaces what was sent of this task before, rather than following it.
        start: bool,
        ended: Option<TaskEnd>,
    },
    State(RunState),
    Trouble(Option<Trouble>),
    Session(SessionFacts),
    Controls(Vec<Control>),
    Actions(Vec<Action>),
    Limits(Limits),
    Context(ContextUse),
    Cost(Cost),
    Suggested {
        kind: SuggestKind,
        query: String,
        items: Vec<Suggestion>,
    },
    Acted {
        action: String,
        ok: bool,
        text: Option<String>,
    },
    Said {
        sub: String,
        msg_id: String,
        ok: bool,
        text: Option<String>,
    },
    /// Where a message the composer sent stands, named by the id it was sent under.
    Input {
        msg_id: String,
        state: InputState,
        text: Option<String>,
    },
    /// A conversation just opened has said everything standing: what it has not said stands at
    /// nothing, and a client may hold something older.
    Standing,
    Notice(Notice),
    Missing(String),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputState {
    /// The source has it, and may not have read it.
    Queued,
    /// It was a command, which has been run: it leaves no record.
    Done,
    /// The source did not take it.
    Refused,
    /// Taken back before it was read.
    Withdrawn,
    /// Too late to take back: it has been read, or will be.
    Kept,
    /// The box it was typed into took it, which is not yet a turn.
    Submitted,
    /// Its Enter went and nothing read afterwards says what became of it.
    Unconfirmed,
}

/// The message being written: its text so far, and its tool calls as their arguments arrive.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Live {
    pub text: String,
    /// About how many tokens have been thought.
    pub thinking: Option<u64>,
    /// What to ask for the words of it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought: Option<String>,
    pub tools: Vec<LiveTool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveTool {
    pub id: String,
    pub tool: String,
    pub args: String,
    pub state: kampr_journal::ToolState,
}

/// Something the conversation wants said that no other update carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: String,
}

/// The state of Claude's hooks on a terminal pane, as the node measures it: where they are
/// installed, whether they will answer, and the project they were told about.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeHooks {
    pub state: crate::wire::HooksState,
    pub scope: Option<crate::wire::HooksScope>,
    pub ask: bool,
    pub project: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_update_is_cloneable() {
        let turns = vec![Turn::new("t1", kampr_journal::Role::User, None)];
        let updates = vec![
            Update::Abilities(Abilities::default()),
            Update::Page(Page {
                turns: turns.clone(),
                cursor: None,
                more: false,
            }),
            Update::Turns(turns.clone()),
            Update::Older(Page {
                turns: Vec::new(),
                cursor: None,
                more: false,
            }),
            Update::Live(Live::default()),
            Update::Facets(Facets::default()),
            Update::Composer(None),
            Update::Heard("h".into()),
            Update::ClaudeHooks(ClaudeHooks {
                state: crate::wire::HooksState::Current,
                scope: None,
                ask: true,
                project: None,
            }),
            Update::Asks(Vec::new()),
            Update::Found {
                query: "q".into(),
                found: ConvoFound {
                    total: 0,
                    hits: Vec::new(),
                },
            },
            Update::SubPage {
                id: "s1".into(),
                page: Page {
                    turns: Vec::new(),
                    cursor: None,
                    more: false,
                },
            },
            Update::SubTurns {
                id: "s1".into(),
                turns,
            },
            Update::SubLive {
                id: "s1".into(),
                live: Live::default(),
            },
            Update::Thought {
                sub: None,
                id: "live".into(),
                start: true,
                text: "hm".into(),
            },
            Update::Whole(
                BlockAt {
                    sub: None,
                    turn: "t".into(),
                    block: 0,
                    at: 0,
                },
                None,
            ),
            Update::Tasks(Vec::new()),
            Update::TaskOutput {
                id: "t".into(),
                at: 0,
                text: "out".into(),
                start: true,
                ended: None,
            },
            Update::Standing,
            Update::State(RunState::Running),
            Update::Trouble(None),
            Update::Session(SessionFacts {
                id: "s1".into(),
                cwd: None,
                title: None,
                model: None,
                mode: None,
                version: None,
                account: None,
                billing: Default::default(),
                started: None,
            }),
            Update::Controls(Vec::new()),
            Update::Actions(Vec::new()),
            Update::Limits(Limits::default()),
            Update::Context(ContextUse { used: 0, total: 0 }),
            Update::Cost(Cost {
                usd: 0.0,
                input_tokens: 0,
                output_tokens: 0,
            }),
            Update::Suggested {
                kind: SuggestKind::Files,
                query: "q".into(),
                items: Vec::new(),
            },
            Update::Acted {
                action: "a".into(),
                ok: true,
                text: None,
            },
            Update::Said {
                sub: "s".into(),
                msg_id: "m".into(),
                ok: true,
                text: None,
            },
            Update::Input {
                msg_id: "m".into(),
                state: InputState::Queued,
                text: None,
            },
            Update::Notice(Notice { text: "n".into() }),
            Update::Missing("m".into()),
            Update::Failed("f".into()),
        ];
        for update in updates {
            let _ = update.clone();
        }
    }
}
