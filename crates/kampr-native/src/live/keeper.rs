use kampr_keep::SessionDir;
use kampr_watch::Exit;
use std::time::Duration;

/// What is asked of the machine about a session's keeper. A test answers for itself: a Mac lists a
/// process as running for as long as its exit takes, after the exit has been announced and while it
/// can no longer be watched, and Linux does neither.
pub(super) struct KeeperWatch {
    pub kept: Box<dyn Fn(&SessionDir) -> bool + Send + Sync>,
    pub open: Box<dyn Fn(u32) -> Option<Exit> + Send + Sync>,
    /// How long a keeper systemd restarts may take to be back and take the terminal up again.
    pub retaken: Duration,
}

impl Default for KeeperWatch {
    fn default() -> Self {
        Self {
            kept: Box::new(SessionDir::kept),
            open: Box::new(|pid| Exit::open(pid).ok().flatten()),
            retaken: Duration::from_secs(4),
        }
    }
}
