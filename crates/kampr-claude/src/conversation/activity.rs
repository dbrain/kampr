use std::path::Path;

use kampr_core::conversation::Ask;
use kampr_core::provider::AgentStatus;
use kampr_keep::{PipeDir, PipeRead, SeqReader};
use serde_json::Value;

use super::asks::Standing;
use crate::request;
use crate::wire::Line;

/// What the keeper's log says the child is in the middle of, read the way a conversation's
/// replay reads it, for a pane nobody may have open.
#[derive(Default)]
pub struct Activity {
    pub turn: bool,
    ended: bool,
    asks: Vec<Standing>,
}

/// A question the child is waiting on, and whether one press is its whole answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub ask: Ask,
    pub alone: bool,
}

/// The question one line of the child's puts, if it puts one.
pub fn asked_by(line: &str) -> Option<Asked> {
    let mut activity = Activity::default();
    activity.out(line);
    activity.asked()
}

impl Activity {
    pub fn read(session: &Path) -> Self {
        let mut activity = Self::default();
        if let Ok(mut reader) = SeqReader::at(session, 0) {
            activity.catch_up(&mut reader);
        }
        activity
    }

    /// Reads to the end of the log as it stands; false once it can be read no further.
    pub fn catch_up(&mut self, reader: &mut SeqReader) -> bool {
        loop {
            match reader.read() {
                Ok(PipeRead::Entry(entry)) => match entry.dir {
                    PipeDir::Out => self.out(&entry.line),
                    PipeDir::In => self.sent(&entry.line),
                },
                Ok(PipeRead::Truncated { .. }) => {}
                Ok(PipeRead::CaughtUp) => return true,
                Err(_) => return false,
            }
        }
    }

    /// What a hand-over now would stop, in words; empty when the child is at rest.
    pub fn stopping(&self) -> Vec<String> {
        let turn = self.turn.then(|| "the turn in progress".to_string());
        turn.into_iter()
            .chain(self.asks.iter().filter_map(Standing::stops))
            .collect()
    }

    pub fn status(&self) -> AgentStatus {
        match (self.asks.is_empty(), self.turn, self.ended) {
            (false, ..) => AgentStatus::Blocked,
            (_, true, _) => AgentStatus::Working,
            (.., true) => AgentStatus::Done,
            _ => AgentStatus::Idle,
        }
    }

    pub fn asked(&self) -> Option<Asked> {
        let standing = self.asks.first()?;
        Some(Asked {
            ask: standing.asks().into_iter().next()?,
            alone: standing.alone(),
        })
    }

    /// The line that answers the ask with this press, or why nothing does.
    pub fn answer(&mut self, ask: &str, key: &str, text: Option<&str>) -> Result<String, String> {
        self.asks
            .iter_mut()
            .find(|standing| standing.owns(ask))
            .ok_or("that question has already been answered")?
            .answered_by(ask, key, text)
    }

    fn out(&mut self, raw: &str) {
        match Line::parse(raw) {
            Some(Line::Init(_)) => self.turn = true,
            Some(Line::Result(_)) => {
                self.turn = false;
                self.ended = true;
            }
            Some(Line::ControlRequest(request)) => self.asks.extend(Standing::of(request)),
            _ => {}
        }
    }

    fn sent(&mut self, raw: &str) {
        let Ok(line) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        match line.get("type").and_then(Value::as_str) {
            Some("user") => self.turn = true,
            _ => {
                if let Some(id) = request::answers(&line) {
                    self.asks.retain(|s| !s.owns_request(id));
                }
            }
        }
    }
}
