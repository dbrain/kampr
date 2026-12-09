use super::store::Store;
use kampr_keep::SessionDir;
use kampr_proc::Table as _;
use std::time::Duration;

/// Between the owner ending and its record going: a keeper that is going down takes its child with
/// it, and that is not the program deciding it needs no resuming.
const GRACE: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(500);

/// Removes `pid`'s record once it ends by itself, with its session still running. `ended` runs
/// whatever became of the record.
pub(super) fn watch(
    store: Store,
    session: SessionDir,
    pid: u32,
    start: Option<String>,
    stopped: impl Fn() -> bool + Send + 'static,
    ended: impl FnOnce() + Send + 'static,
) {
    let name = format!("kampr-resume-{}", session.id());
    let spawned = std::thread::Builder::new().name(name).spawn(move || {
        loop {
            while lives(pid, &start) {
                if stopped() {
                    return ended();
                }
                std::thread::sleep(POLL);
            }
            std::thread::sleep(GRACE);
            if !lives(pid, &start) {
                break;
            }
        }
        if !stopped() && session.exit().is_none() && session.alive() {
            let _ = store.update(session.id(), |file| {
                file.owners.retain(|o| !(o.pid == pid && o.start == start))
            });
        }
        ended();
    });
    if let Err(e) = spawned {
        tracing::debug!(error = %e, "watching a resume owner");
    }
}

/// A process mid-`exec` reads with an empty command line for a moment, so one look is no proof
/// it has gone; the watcher looks again after [`GRACE`].
pub(super) fn lives(pid: u32, start: &Option<String>) -> bool {
    let table = kampr_proc::here();
    table.argv(pid).is_some() && table.start(pid).map(|s| s.token) == *start
}
