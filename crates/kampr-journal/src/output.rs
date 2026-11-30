use crate::model::{Block, CodeRole, Turn};

/// Where a card's own blocks end: the run of input, patch and launch blocks written between it and
/// the next card. Appending to the turn instead would put one call's answer under the call after
/// it, which is exactly what a reader cannot check.
fn group_end(blocks: &[Block], at: usize) -> usize {
    blocks
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|(_, block)| !matches!(block, Block::Code { .. } | Block::Diff { .. } | Block::Sub { .. }))
        .map_or(blocks.len(), |(n, _)| n)
}

pub fn place(turn: &mut Turn, at: usize, text: String) -> Option<usize> {
    put(
        turn,
        at,
        Block::Code {
            lang: None,
            text,
            role: Some(CodeRole::Output),
        },
    )
}

/// A block of the card at `at`, revised where one of its role is already there and inserted where
/// it is not. `Some(n)` is the index a block was inserted at, and nothing when the existing block
/// was rewritten — a result delivered twice must revise, never append, or the tool renders twice.
pub fn put(turn: &mut Turn, at: usize, block: Block) -> Option<usize> {
    let of = |block: &Block| match block {
        Block::Code { role, .. } => *role,
        _ => None,
    };
    let end = group_end(&turn.blocks, at);
    let role = of(&block);
    if let Some(held) = turn.blocks[at + 1..end].iter_mut().find(|held| of(held) == role) {
        *held = block;
        return None;
    }
    turn.blocks.insert(end, block);
    Some(end)
}
