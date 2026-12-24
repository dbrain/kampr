//! How long the far end of a manage op may take to answer it.

use std::time::Duration;

/// Deleting a checkout with a large `target/` in it, or writing one out, outlasts every other op.
pub const SLOW: Duration = Duration::from_secs(120);

/// Whether an op runs git over a working tree, starts a session for every leaf of a layout, or waits
/// on a container to stop, a shell for one to be pulled, a node to be put in one, every transcript
/// on a machine to be read or a model to answer.
pub fn slow(op: &str) -> bool {
    matches!(
        op,
        "worktree.list"
            | "worktree.create"
            | "worktree.open"
            | "worktree.remove"
            | "layout.apply"
            | "docker.stop"
            | "docker.restart"
            | "docker.shell"
            | "docker.adopt"
            | "docker.release"
            | "mcp.install"
            | "away.digest"
            | "away.summary"
    )
}
