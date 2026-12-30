//! How long the far end of a manage op may take to answer it.

use std::time::Duration;

/// Deleting a checkout with a large `target/` in it, or writing one out, outlasts every other op.
pub const SLOW: Duration = Duration::from_secs(120);

/// A commit runs the repository's hooks, and a push its tests as often as not.
pub const GIT: Duration = Duration::from_secs(600);

/// How long is given to an op that runs git over a working tree, starts a session for every leaf of
/// a layout, or waits on a container to stop, a shell for one to be pulled or a node to be put in
/// one, every transcript on a machine to be read, a directory to be measured or a model to answer. `None` is every other op, which answers at once.
pub fn of(op: &str) -> Option<Duration> {
    match op {
        "git.commit" | "git.switch" | "git.fetch" | "git.pull" | "git.push" | "git.pr" => Some(GIT),
        "worktree.list" | "worktree.create" | "worktree.open" | "worktree.remove" | "layout.apply"
        | "docker.stop" | "docker.restart" | "docker.shell" | "docker.adopt" | "docker.release"
        | "mcp.install" | "git.stage" | "git.unstage" | "git.discard" | "git.apply" | "away.digest"
        | "away.summary" | "prs.logins" | "prs.news" | "auto.about" | "auto.try" | "auto.now"
        | "auto.run" | "pane.say" | "prs.read" | "prs.list" | "prs.look" | "prs.one" | "file.copy"
        | "file.stat" => Some(SLOW),
        _ => None,
    }
}
