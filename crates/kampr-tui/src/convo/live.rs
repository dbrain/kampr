//! The message being written and the thinking behind it, for the pane's own conversation and for the
//! launched one on screen, with what else the app says about how a transcript is read.

use super::thoughts::LIVE_THOUGHT;
use super::{Block, Convo, LIVE, Transcript, Turn};
use kampr_client::ConvoUpdate;
use kampr_client::convo::Live;

const PAN: u16 = 8;

/// A thought to ask the node for, by the launched conversation it is in.
pub type Asked = (Option<String>, String);

impl Transcript {
    fn write(&mut self, live: &Live) {
        self.live = turn(live);
        if live.thinking.is_none() {
            self.thoughts.ended();
        }
        self.touch();
    }
}

fn turn(live: &Live) -> Option<Turn> {
    let mut blocks = Vec::new();
    if let Some(tokens) = live.thinking {
        blocks.push(Block::Think {
            id: live.thought.clone(),
            tokens,
            running: live.text.is_empty() && live.tools.is_empty(),
        });
    }
    if !live.text.is_empty() {
        blocks.push(Block::Md {
            text: live.text.clone(),
            att: None,
            cut: None,
        });
    }
    blocks.extend(live.tools.iter().map(|tool| Block::Tool {
        name: tool.tool.clone(),
        summary: Some(tool.args.clone()).filter(|args| !args.trim().is_empty()),
        lines: None,
        state: tool.state.clone(),
    }));
    (!blocks.is_empty()).then(|| Turn {
        id: LIVE.to_string(),
        role: "assistant".to_string(),
        at: None,
        kind: None,
        blocks,
        cut: Vec::new(),
    })
}

impl Convo {
    pub(super) fn absorb_live(&mut self, pane: &str, update: &ConvoUpdate) {
        match update {
            ConvoUpdate::Live(live) => self.panes.entry(pane.to_string()).or_default().write(live),
            ConvoUpdate::SubLive { sub, live } => {
                if let Some(held) = self.receiving(pane, Some(sub)) {
                    held.write(live);
                }
            }
            ConvoUpdate::Thought { sub, id, start, text } => {
                if let Some(held) = self.receiving(pane, sub.as_deref())
                    && held.thoughts.said(id, *start, text)
                {
                    held.touch();
                }
            }
            ConvoUpdate::Piece(piece) => self.piece(pane, piece),
            _ => {}
        }
    }

    /// The thoughts a reader still has open, asked for again: the node forgets them with each
    /// opening of the conversation they are in.
    pub fn standing_thoughts(&self, pane: &str, sub: Option<&str>) -> Vec<Asked> {
        let held = match sub {
            None => self.panes.get(pane),
            Some(sub) => self.launched.get(pane).filter(|r| r.id == sub).map(|r| &r.held),
        };
        let ids = held.map(|held| held.thoughts.standing()).unwrap_or_default();
        ids.into_iter().map(|id| (sub.map(str::to_string), id)).collect()
    }

    /// The live thought of a launched conversation being left, which the node would go on sending.
    pub fn left_thinking(&self, pane: &str) -> Option<Asked> {
        let reading = self.launched.get(pane)?;
        let ids = reading.held.thoughts.standing();
        ids.into_iter()
            .find(|id| id == LIVE_THOUGHT)
            .map(|id| (Some(reading.id.clone()), id))
    }

    /// Whether the pane's agent is at work, which draws how long it has been.
    pub fn working(&mut self, pane: &str, working: bool) {
        if let Some(held) = self.panes.get_mut(pane)
            && held.working != working
        {
            held.working = working;
            held.touch();
        }
    }

    /// The words a search is standing on, lit wherever they are and unfolded.
    pub fn seek(&mut self, pane: &str, words: Option<&str>) {
        let words = words.map(str::to_lowercase).filter(|w| w.trim().len() > 1);
        if let Some(held) = self.showing_mut(pane)
            && held.seek != words
        {
            held.seek = words;
            held.touch();
        }
    }

    /// Wraps code and patches, or keeps them to a row a line; and whether they now wrap.
    pub fn toggle_wrap(&mut self) -> bool {
        self.wide = match self.wide {
            None => Some(0),
            Some(_) => None,
        };
        self.wide.is_none()
    }

    /// Moves the unwrapped code sideways. Nothing to move while it wraps.
    pub fn sideways(&mut self, right: bool) -> bool {
        let Some(pan) = self.wide.as_mut() else {
            return false;
        };
        *pan = match right {
            true => pan.saturating_add(PAN).min(1000),
            false => pan.saturating_sub(PAN),
        };
        true
    }
}
