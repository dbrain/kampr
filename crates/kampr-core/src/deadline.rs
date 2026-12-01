//! How long the far end of a manage op may take to answer it.

use std::time::Duration;

/// Deleting a checkout with a large `target/` in it, or writing one out, outlasts every other op.
pub const SLOW: Duration = Duration::from_secs(120);

/// Whether an op runs git over a working tree, and so is answered off the loop that read it.
pub fn slow(op: &str) -> bool {
    matches!(
        op,
        "worktree.list" | "worktree.create" | "worktree.open" | "worktree.remove"
    )
}
