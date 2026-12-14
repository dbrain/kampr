use super::store::Store;
use kampr_keep::SessionDir;
use kampr_proc::Table as _;
use std::time::Duration;

/// Between the owner ending and its record going: a keeper that is going down takes its child with
/// it, and that is not the program deciding it needs no resuming.
const GRACE: Duration = Duration::from_millis(1500);
/// Only how soon a watcher whose node stopped caring ends; the owner's end wakes it at once.
const STOPPED_LOOK: Duration = Duration::from_secs(10);
/// Where the kernel gives no watch on the owner (kqueue refuses some, `Exit::open`).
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
            let exit = lives(pid, &start)
                .then(|| kampr_watch::Exit::open(pid).ok().flatten())
                .flatten();
            while lives(pid, &start) {
                if stopped() {
                    return ended();
                }
                match &exit {
                    Some(exit) => {
                        let _ = exit.wait(Some(STOPPED_LOOK));
                    }
                    None => std::thread::sleep(POLL),
                }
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
