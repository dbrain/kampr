//! What a transcript's turns say in words, without what their tools printed: a tool's output is
//! nearly all of a transcript's bytes and little of what a search over conversations is for
//! (docs/30).

use serde::{Deserialize, Serialize};

use crate::model::{Block, CodeRole, Role, Turn, TurnKind};

/// Bytes kept of one turn, so a log pasted into a prompt is not most of an index.
const LONGEST: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub turn: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The turn's tool cards as a client heads them, one a line, or a summary the harness wrote.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cards: String,
}

pub fn said(turn: &Turn) -> Option<Said> {
    let (mut text, mut cards) = (String::new(), String::new());
    for block in &turn.blocks {
        match block {
            Block::Md {
                text: words,
                att: None,
            } => add(&mut text, &[words]),
            Block::Md { att: Some(att), .. } => add(&mut cards, &[att.name.as_deref().unwrap_or_default()]),
            Block::Code {
                text: words,
                role: Some(CodeRole::Plan),
                ..
            } => add(&mut text, &[words]),
            Block::Tool { name, summary, .. } => {
                add(&mut cards, &[name, summary.as_deref().unwrap_or_default()]);
            }
            Block::Sub { title, .. } => add(&mut cards, &[title.as_deref().unwrap_or_default()]),
            Block::Diff { path, .. } => add(&mut cards, &[path.as_deref().unwrap_or_default()]),
            Block::Code { .. } | Block::Think { .. } => {}
        }
    }
    // Everything asked is in a summary again, so as words it would come before the asking.
    if turn.kind == Some(TurnKind::Compact) {
        add(&mut cards, &[&std::mem::take(&mut text)]);
    }
    (!text.is_empty() || !cards.is_empty()).then(|| Said {
        turn: turn.id.clone(),
        role: turn.role,
        at: turn.at.clone(),
        text,
        cards,
    })
}

fn add(to: &mut String, words: &[&str]) {
    let words: Vec<&str> = words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()).collect();
    let room = LONGEST.saturating_sub(to.len() + 1);
    if words.is_empty() || room == 0 {
        return;
    }
    if !to.is_empty() {
        to.push('\n');
    }
    let line = words.join(" ");
    to.push_str(&line[..line.floor_char_boundary(room)]);
}
