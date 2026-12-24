use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use kampr_keep::{SeqReader, SessionDir};

use crate::conversation::activity::Activity;
use crate::provider::{Doing, Shared};

/// How often a session that says nothing is looked at for having been let go; its words wake it.
const QUIET: Duration = Duration::from_secs(5);

/// Follows a session's log for as long as the herd has it, so what it is doing and what it asks
/// are known with nobody watching.
pub(crate) fn spawn(herd: &Arc<Shared>, path: PathBuf, id: &str) {
    let (herd, id) = (Arc::downgrade(herd), id.to_string());
    let named = std::thread::Builder::new().name("claude-follow".into());
    if let Err(e) = named.spawn(move || follow(herd, path, &id)) {
        tracing::warn!(error = %e, "a headless Claude session is not followed");
    }
}

fn follow(herd: Weak<Shared>, path: PathBuf, id: &str) {
    let session = SessionDir::at(&path);
    let Ok(mut reader) = SeqReader::at(&path, 0) else {
        return;
    };
    let mut activity = Activity::default();
    loop {
        // Asked before the read, so whatever the child wrote before it went has been read.
        let exited = session.exit().is_some();
        let readable = activity.catch_up(&mut reader);
        let ended = exited || !readable;
        let doing = match ended {
            true => Doing::default(),
            false => Doing {
                status: activity.status(),
                asked: activity.asked(),
            },
        };
        let held = herd.upgrade().is_some_and(|herd| herd.doing(id, doing));
        if ended || !held {
            return;
        }
        let _ = reader.wait(QUIET);
    }
}
