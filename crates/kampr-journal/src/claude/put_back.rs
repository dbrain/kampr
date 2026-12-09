//! The prompts Claude put back in its box when a turn was stopped before it wrote anything (#700).

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use crate::model::{Block, Role, Turn};

/// The transcript keeps the prompt's record and nothing after it says it was taken back, so every
/// read of it, by any client, must be told. Held by the process rather than by the adapter because
/// a node builds its registry again on every herd sweep. A record's uuid is unique, so one set
/// serves every transcript.
static TAKEN_BACK: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

pub fn taken_back(id: &str) -> bool {
    TAKEN_BACK.lock().unwrap().contains(id)
}

pub fn take_back(id: &str) {
    TAKEN_BACK.lock().unwrap().insert(id.to_string());
}

/// Whether the box reads this prompt. Only what is not space is compared: the box draws the words
/// wrapped to its width.
pub fn is_its_prompt(turn: &Turn, words: &str) -> bool {
    let solid = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let said: String = turn
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Md { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let words = solid(words);
    turn.role == Role::User && turn.kind.is_none() && !words.is_empty() && solid(&said) == words
}
