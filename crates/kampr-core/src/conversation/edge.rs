use crate::conversation::update::{Live, LiveTool};
use kampr_journal::ToolState;

/// The handle of the thinking in progress. A recorded one is named by its turn.
pub const LIVE_THOUGHT: &str = "live";

/// A client draws one line of a call, and the whole call follows in the record.
const ARGS: usize = 4096;
const CHARS_PER_TOKEN: usize = 4;
/// How far a count moves before it is said again: a model thinks for minutes at sixty pieces a second.
const TOKEN_STEP: u64 = 50;

pub fn tokens_of(text: &str) -> u64 {
    text.chars().count().div_ceil(CHARS_PER_TOKEN) as u64
}

/// A piece of the thinking in progress, for a client that opened it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    /// Replaces what was sent before, rather than following it.
    pub start: bool,
    pub text: String,
}

impl Words {
    /// The answer for thinking whose words are no longer held.
    pub fn gone() -> Self {
        Self {
            start: true,
            text: String::new(),
        }
    }
}

/// The message being written, put together from its pieces. Its thinking is in `Live` as a count:
/// the words go only to who opened them.
#[derive(Debug, Default)]
pub struct Edge {
    live: Live,
    told: Live,
    thought: String,
    open: bool,
    /// How much of the text and how many of the calls belong to finished blocks.
    finished: (usize, usize),
    /// It has thought since the last finished block.
    thinking: bool,
}

impl Edge {
    pub fn text(&mut self, text: &str) {
        self.live.text.push_str(text);
    }

    /// The text of a finished block, which the pieces may have said already.
    pub fn finished_text(&mut self, text: &str) {
        if !self.live.text.ends_with(text) {
            self.text(text);
        }
    }

    pub fn think(&mut self, words: &str) -> Option<Words> {
        let start = self.thought.is_empty();
        self.thought.push_str(words);
        self.counted(tokens_of(&self.thought));
        (self.open && !words.is_empty()).then(|| Words {
            start,
            text: words.to_string(),
        })
    }

    /// Thinking whose size the source says and whose words it may keep.
    pub fn counted(&mut self, tokens: u64) {
        let tokens = tokens / TOKEN_STEP * TOKEN_STEP;
        self.live.thinking = self.live.thinking.max(Some(tokens));
        self.live.thought = Some(LIVE_THOUGHT.into());
        self.thinking = true;
    }

    /// A block is finished, and everything before it.
    pub fn settle(&mut self) {
        self.finished = (self.live.text.len(), self.live.tools.len());
        self.thinking = false;
    }

    /// The record holds the finished blocks, which leaves the one being written.
    pub fn recorded(&mut self) {
        let (text, tools) = std::mem::take(&mut self.finished);
        self.live.text.drain(..text);
        self.live.tools.drain(..tools);
        if !self.thinking {
            self.forget_thinking();
        }
    }

    fn forget_thinking(&mut self) {
        self.live.thinking = None;
        self.live.thought = None;
        self.thought.clear();
    }

    /// What is held of the thinking, for a client that has just opened it.
    pub fn open(&mut self, open: bool) -> Option<Words> {
        self.open = open;
        open.then(|| Words {
            start: true,
            text: self.thought.clone(),
        })
    }

    /// A call as far as it is known. Empty `args` leave the ones held.
    pub fn tool(&mut self, id: &str, tool: &str, args: &str, state: ToolState) {
        let at = self.call(id, tool);
        at.state = state;
        if !args.is_empty() {
            at.args = head(args).to_string();
        }
    }

    pub fn args(&mut self, id: &str, tool: &str, delta: &str) {
        let at = self.call(id, tool);
        append(at, delta);
    }

    /// More of the newest call's arguments, from a source that does not name it again.
    pub fn more_args(&mut self, delta: &str) {
        if let Some(at) = self.live.tools.last_mut() {
            append(at, delta);
        }
    }

    fn call(&mut self, id: &str, tool: &str) -> &mut LiveTool {
        let tools = &mut self.live.tools;
        let at = tools.iter().position(|t| t.id == id).unwrap_or_else(|| {
            tools.push(LiveTool {
                id: id.to_string(),
                tool: tool.to_string(),
                args: String::new(),
                state: ToolState::Running,
            });
            tools.len() - 1
        });
        &mut tools[at]
    }

    /// The message as it stands, where that is not what was last told.
    pub fn changed(&mut self) -> Option<Live> {
        (self.live != self.told).then(|| {
            self.told = self.live.clone();
            self.told.clone()
        })
    }

    /// The message is over. A client that has the thinking open is sent the next message's too.
    pub fn clear(&mut self) -> Option<Live> {
        self.live = Live::default();
        self.forget_thinking();
        self.settle();
        self.changed()
    }
}

fn append(at: &mut LiveTool, delta: &str) {
    let room = ARGS.saturating_sub(at.args.len());
    at.args.push_str(&delta[..delta.floor_char_boundary(room)]);
}

fn head(args: &str) -> &str {
    &args[..args.floor_char_boundary(ARGS)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(start: bool, text: &str) -> Option<Words> {
        Some(Words {
            start,
            text: text.into(),
        })
    }

    #[test]
    fn thinking_is_counted_in_steps_and_worded_only_while_open() {
        let mut edge = Edge::default();
        assert_eq!(edge.think("hm"), None);
        let live = edge.changed().expect("the first of it is told at once");
        assert_eq!((live.thinking, live.thought.as_deref()), (Some(0), Some("live")));
        assert_eq!(edge.think(" so"), None);
        assert_eq!(edge.changed(), None, "a few more words are not news");
        edge.think(&"x".repeat(400));
        assert_eq!(edge.changed().unwrap().thinking, Some(100));

        assert!(edge.open(true).unwrap().text.starts_with("hm soxx"));
        assert_eq!(edge.think(" then"), words(false, " then"));
        assert_eq!(edge.clear(), Some(Live::default()));
        assert_eq!(edge.clear(), None, "a withdrawal is owed once");
        assert_eq!(edge.think("next"), words(true, "next"), "still open");
        assert_eq!(edge.open(false), None);
        assert_eq!(edge.think("!"), None);
    }

    #[test]
    fn a_count_the_source_gives_is_not_lowered_by_the_words() {
        let mut edge = Edge::default();
        edge.counted(260);
        edge.think("a summary");
        assert_eq!(edge.changed().unwrap().thinking, Some(250));
    }

    #[test]
    fn what_is_recorded_leaves_the_block_being_written() {
        let mut edge = Edge::default();
        edge.counted(100);
        edge.text("On it.");
        edge.settle();
        edge.tool("c1", "Read", "{}", ToolState::Running);
        edge.recorded();
        let live = edge.changed().unwrap();
        assert_eq!(
            (live.text.as_str(), live.tools.len(), live.thinking),
            ("", 1, None)
        );

        edge.settle();
        edge.counted(50);
        edge.recorded();
        let live = edge.changed().unwrap();
        assert_eq!((live.tools.len(), live.thinking), (0, Some(50)));
        edge.recorded();
        assert_eq!(edge.changed(), None);
    }

    #[test]
    fn a_call_keeps_the_head_of_its_arguments() {
        let mut edge = Edge::default();
        edge.args("c1", "write", "{\"path\":\"é.rs\",\"content\":\"");
        edge.changed();
        for _ in 0..ARGS {
            edge.args("c1", "write", "éé");
        }
        let held = edge.changed().unwrap().tools[0].args.clone();
        assert!(held.len() <= ARGS && held.len() > ARGS - 2, "{}", held.len());
        edge.args("c1", "write", "é");
        assert_eq!(edge.changed(), None);
        edge.tool("c1", "write", "", ToolState::Done);
        assert_eq!(edge.changed().unwrap().tools[0].state, ToolState::Done);
    }
}
