//! What a daemon streams of a reply, put on the seam's live edge.

use crate::wire::{ContentBlock, ToolCallStatus};
use kampr_core::conversation::{Edge, Words};
use kampr_journal::ToolState;

/// The words are what a client that has the thinking open is owed.
pub fn write(edge: &mut Edge, block: &ContentBlock) -> Option<Words> {
    match block {
        ContentBlock::Text { text } => edge.text(text),
        ContentBlock::Thinking { text } => return edge.think(text),
        ContentBlock::ToolCall {
            id,
            tool,
            args,
            status,
        } => {
            let state = match status {
                ToolCallStatus::Started | ToolCallStatus::Running | ToolCallStatus::Unknown => {
                    ToolState::Running
                }
                ToolCallStatus::Finished => ToolState::Done,
                ToolCallStatus::Failed => ToolState::Error,
            };
            edge.tool(id, tool, args, state);
        }
        ContentBlock::ToolCallDelta { call_id, tool, delta } => edge.args(call_id, tool, delta),
        _ => {}
    }
    None
}
