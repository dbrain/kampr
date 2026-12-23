//! The words of a conversation's thinking, which a node sends only for what was opened.

use std::collections::{HashMap, HashSet};

/// The node's handle for the thinking in progress, whichever message it belongs to.
pub(super) const LIVE_THOUGHT: &str = "live";

#[derive(Debug, Default)]
pub(super) struct Thoughts {
    held: HashMap<String, String>,
    asked: HashSet<String>,
}

impl Thoughts {
    pub fn get(&self, id: &str) -> Option<&str> {
        self.held.get(id).map(String::as_str)
    }

    pub fn open(&mut self, id: &str, open: bool) {
        match open {
            true => {
                self.asked.insert(id.to_string());
            }
            false => {
                self.asked.remove(id);
                self.held.remove(id);
            }
        }
    }

    /// Another client of the same hub may have opened one this client did not.
    pub fn said(&mut self, id: &str, start: bool, text: &str) -> bool {
        if !self.asked.contains(id) {
            return false;
        }
        let words = self.held.entry(id.to_string()).or_default();
        if start {
            words.clear();
        }
        words.push_str(text);
        true
    }

    pub fn ended(&mut self) {
        self.held.remove(LIVE_THOUGHT);
    }

    /// What to ask for again: a node forgets it with each opening of the conversation.
    pub fn standing(&self) -> Vec<String> {
        self.asked.iter().cloned().collect()
    }
}
