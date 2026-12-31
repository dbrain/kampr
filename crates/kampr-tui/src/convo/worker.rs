//! Messages sent to a conversation the pane's agent launched (`convo.say`), drawn at the foot of its
//! transcript until it records them.

use kampr_client::Event;
use std::collections::HashMap;

use super::context::CONTEXT;
use super::{Block, Convo, QUEUED, Reading, Turn};

/// The launched conversation a reply box is talking to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worker {
    pub id: String,
    pub head: String,
    pub running: bool,
}

type Whose = (String, String);

#[derive(Debug, Default)]
pub(super) struct Said {
    waiting: HashMap<Whose, Vec<Saying>>,
    /// The last message that got no answer, whose id goes out again with the same words: the node
    /// delivers one id once, so its turn may be one recorded before the second send.
    unanswered: HashMap<Whose, Saying>,
}

#[derive(Debug)]
struct Saying {
    id: String,
    text: String,
    handed: bool,
    after: After,
}

/// The turn a message was sent after. Anything up to it is older, however alike it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum After {
    /// Sent before the transcript landed.
    Unlanded,
    Start,
    Turn(String),
}

/// A message of this client's that nothing answered, whose words go back to its box.
#[derive(Debug, PartialEq, Eq)]
pub struct Lost {
    pub pane: String,
    pub sub: String,
    pub text: String,
}

impl Convo {
    /// The launched conversation on screen for this pane, and what it is called.
    pub fn open_worker(&self, pane: &str) -> Option<(&str, &str)> {
        let reading = self.launched.get(pane).filter(|r| r.id != CONTEXT)?;
        Some((&reading.id, &reading.head))
    }

    pub fn saying(&mut self, pane: &str, sub: &str, id: String, text: String) {
        let after = match self.launched.get(pane).filter(|r| r.id == sub && r.landed) {
            Some(reading) => newest(reading),
            None => After::Unlanded,
        };
        let whose = (pane.to_string(), sub.to_string());
        let after = match self.said.unanswered.remove(&whose) {
            Some(first) if first.id == id => first.after,
            _ => after,
        };
        self.said.waiting.entry(whose).or_default().push(Saying {
            id,
            text,
            handed: false,
            after,
        });
        self.settle_said(pane);
    }

    pub fn handed(&mut self, pane: &str, sub: &str, id: &str) {
        let whose = (pane.to_string(), sub.to_string());
        if let Some(saying) = self
            .said
            .waiting
            .get_mut(&whose)
            .and_then(|w| w.iter_mut().find(|s| s.id == id))
        {
            saying.handed = true;
        }
    }

    /// The words of a message the worker would not take, which no longer wait.
    pub fn refused(&mut self, pane: &str, sub: &str, id: &str) -> Option<String> {
        let whose = (pane.to_string(), sub.to_string());
        let waiting = self.said.waiting.get_mut(&whose)?;
        let at = waiting.iter().position(|s| s.id == id)?;
        let refused = waiting.remove(at);
        self.settle_said(pane);
        Some(refused.text)
    }

    /// Takes back every message nothing has answered, on one pane or on all of them.
    pub fn lost(&mut self, pane: Option<&str>) -> Vec<Lost> {
        let mut lost = Vec::new();
        for (whose, waiting) in &mut self.said.waiting {
            if pane.is_some_and(|pane| pane != whose.0) {
                continue;
            }
            for saying in waiting.extract_if(.., |s| !s.handed) {
                lost.push(Lost {
                    pane: whose.0.clone(),
                    sub: whose.1.clone(),
                    text: saying.text.clone(),
                });
                self.said.unanswered.insert(whose.clone(), saying);
            }
        }
        for gone in &lost {
            self.settle_said(&gone.pane);
        }
        lost
    }

    /// The id to send these words under again, if they are the ones that got no answer.
    pub fn again(&self, pane: &str, sub: &str, text: &str) -> Option<String> {
        let whose = (pane.to_string(), sub.to_string());
        let first = self.said.unanswered.get(&whose)?;
        (first.text == text).then(|| first.id.clone())
    }

    /// The launched conversations to ask a new socket for.
    pub fn reading_workers(&self) -> Vec<(String, String)> {
        self.launched
            .iter()
            .filter(|(_, r)| r.id != CONTEXT)
            .map(|(pane, r)| (pane.clone(), r.id.clone()))
            .collect()
    }

    pub(super) fn follow_said(&mut self, event: &Event) {
        match event {
            Event::Convo(page) => {
                let sub = page.sub.as_deref();
                if let Some(reading) = self
                    .launched
                    .get_mut(&page.pane)
                    .filter(|r| sub == Some(r.id.as_str()))
                {
                    reading.landed = true;
                    self.settle_said(&page.pane);
                }
            }
            Event::ConvoTurn {
                pane, sub: Some(_), ..
            } => self.settle_said(pane),
            _ => {}
        }
    }

    /// Drops what the open transcript has recorded, and draws the rest at its foot.
    pub(super) fn settle_said(&mut self, pane: &str) {
        let Some(reading) = self.launched.get_mut(pane) else {
            return;
        };
        let whose = (pane.to_string(), reading.id.clone());
        let Some(waiting) = self.said.waiting.get_mut(&whose) else {
            return;
        };
        if reading.landed {
            let newest = newest(reading);
            for saying in waiting.iter_mut().filter(|s| s.after == After::Unlanded) {
                saying.after = newest.clone();
            }
        }
        for (at, turn) in reading.held.turns.iter().enumerate().filter(|(_, t)| t.person()) {
            let later = |s: &Saying| match &s.after {
                After::Unlanded => false,
                After::Start => true,
                After::Turn(id) => reading.held.at(id).is_none_or(|was| was < at),
            };
            let words = turn.text();
            let mut from = 0;
            let before = waiting.len();
            waiting.retain(
                |s| match later(s).then(|| part(&words, &s.text, from)).flatten() {
                    Some(end) => {
                        from = end;
                        false
                    }
                    None => true,
                },
            );
            if waiting.len() == before {
                continue;
            }
            // A turn is recorded whole, so what it does not hold is in a later one.
            let spent: Vec<usize> = (0..waiting.len()).filter(|i| later(&waiting[*i])).collect();
            for i in spent {
                waiting[i].after = After::Turn(turn.id.clone());
            }
        }
        reading.held.queued = waiting
            .iter()
            .map(|s| Turn {
                id: format!("said:{}", s.id),
                role: "user".into(),
                at: None,
                kind: Some(QUEUED.into()),
                blocks: vec![Block::Md {
                    text: s.text.clone(),
                    att: None,
                    cut: None,
                }],
                cut: Vec::new(),
            })
            .collect();
        reading.held.touch();
    }
}

fn newest(reading: &Reading) -> After {
    match reading.held.turns.iter().rev().find(|t| t.id != super::LIVE) {
        Some(turn) => After::Turn(turn.id.clone()),
        None => After::Start,
    }
}

/// Where a message ends in a turn that may hold several, each apart from the next by a blank line.
fn part(words: &str, text: &str, from: usize) -> Option<usize> {
    let text = text.trim();
    words[from..].match_indices(text).find_map(|(at, _)| {
        let (start, end) = (from + at, from + at + text.len());
        let (before, after) = (&words[..start], &words[end..]);
        let opens = before.trim().is_empty() || before.ends_with("\n\n");
        let closes = after.trim().is_empty() || after.starts_with("\n\n");
        (opens && closes).then_some(end)
    })
}
