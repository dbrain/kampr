//! What of a turn goes on a socket. The journal keeps every block whole, because search and the
//! digests read them; a message is bounded, and one over the mesh link's ceiling cannot be sent.

use crate::digest::tally;
use crate::model::{Block, Turn};
use crate::summary::floor_boundary;
use serde::Serialize;

const PATCH_LINE_BYTES: usize = 2 * 1024;
const PATCH_BYTES: usize = 32 * 1024;
const TEXT_BYTES: usize = 256 * 1024;

/// What the turns of one message may add up to, past which it holds fewer of them. Probe #257: 1 MiB
/// in one message stopped a pane repainting for 1.3 s on a 1 MB/s link.
pub const MESSAGE_BYTES: usize = 1024 * 1024;

/// How much of a cut block goes in answer to one request for it. The reader asks for the next when
/// this one is there, so a slow link holds one of them and never a queue.
const PIECE_BYTES: usize = 128 * 1024;

/// A turn as it is sent, and which of its blocks were cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Carried {
    #[serde(flatten)]
    pub turn: Turn,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cut: Vec<Cut>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cut {
    /// Its place in the turn's `blocks`, which is what it is asked for by.
    pub block: usize,
    /// How long the whole of it is.
    pub bytes: usize,
    /// How much of the beginning was sent. Absent on a patch, which is cut inside its lines too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<usize>,
    /// The lines the whole of a patch adds and removes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
}

/// Part of a block, and where the next part begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub next: Option<usize>,
}

impl From<Turn> for Carried {
    fn from(mut turn: Turn) -> Self {
        let mut cut = Vec::new();
        for (at, block) in turn.blocks.iter_mut().enumerate() {
            match block {
                Block::Diff { text, .. } => {
                    if let Some(clipped) = clip_patch(text) {
                        let (added, removed) = tally(text);
                        cut.push(Cut {
                            block: at,
                            bytes: text.len(),
                            shown: None,
                            added: Some(added),
                            removed: Some(removed),
                        });
                        *text = clipped;
                    }
                }
                Block::Md { text, .. } | Block::Code { text, .. } if text.len() > TEXT_BYTES => {
                    cut.push(Cut {
                        block: at,
                        bytes: text.len(),
                        shown: Some(floor_boundary(text, TEXT_BYTES)),
                        added: None,
                        removed: None,
                    });
                    *text = cut_line(text, TEXT_BYTES);
                }
                _ => {}
            }
        }
        Self { turn, cut }
    }
}

/// `None` where there is no such text to give.
pub fn piece(turn: &Turn, block: usize, at: usize) -> Option<Piece> {
    let (Block::Diff { text, .. } | Block::Md { text, .. } | Block::Code { text, .. }) =
        turn.blocks.get(block)?
    else {
        return None;
    };
    let rest = text.get(at..)?;
    let end = floor_boundary(rest, PIECE_BYTES);
    Some(Piece {
        text: rest[..end].to_string(),
        next: (end < rest.len()).then_some(at + end),
    })
}

fn weight(turn: &Turn) -> usize {
    let block = |block: &Block| match block {
        Block::Diff { text, .. } => text.len().min(PATCH_BYTES),
        Block::Md { text, .. } | Block::Code { text, .. } => text.len().min(TEXT_BYTES),
        _ => 0,
    };
    turn.blocks.iter().map(block).sum()
}

/// How many turns off the end of `turns` one message holds: never none, so a reader always moves.
pub fn newest_that_fit(turns: &[Turn]) -> usize {
    fitting(turns.iter().rev())
}

/// `turns` in order, in as many messages as they need.
pub fn batches(mut turns: Vec<Turn>) -> Vec<Vec<Turn>> {
    let mut out = Vec::new();
    loop {
        let rest = turns.split_off(fitting(turns.iter()));
        out.push(turns);
        if rest.is_empty() {
            return out;
        }
        turns = rest;
    }
}

fn fitting<'a>(turns: impl Iterator<Item = &'a Turn>) -> usize {
    let mut held = 0;
    let mut count = 0;
    for turn in turns {
        held += weight(turn);
        if held > MESSAGE_BYTES && count > 0 {
            break;
        }
        count += 1;
    }
    count
}

/// `None` where the patch goes as it is. What was cut is said on a `\` line, which every patch
/// reader takes as a remark rather than as a line of the file.
fn clip_patch(patch: &str) -> Option<String> {
    if patch.len() <= PATCH_BYTES && patch.lines().all(|line| line.len() <= PATCH_LINE_BYTES) {
        return None;
    }
    let mut out = String::new();
    for (n, line) in patch.lines().enumerate() {
        let line = cut_line(line, PATCH_LINE_BYTES);
        if out.len() + line.len() > PATCH_BYTES {
            let left = patch.lines().count() - n;
            out.push_str(&format!("\\ {left} more lines not shown\n"));
            break;
        }
        out.push_str(&line);
        out.push('\n');
    }
    Some(out)
}

fn cut_line(text: &str, at: usize) -> String {
    let kept = floor_boundary(text, at);
    match text.len() - kept {
        0 => text.to_string(),
        left => format!("{}… {} KB more", &text[..kept], left.div_ceil(1000)),
    }
}
