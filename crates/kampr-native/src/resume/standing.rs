//! Which sessions a resume is for: those whose keeper or program was taken from them.

use kampr_keep::{Ending, SessionDir};
use std::collections::HashSet;
use std::path::Path;

/// Left in a session by `close`, so its end is one somebody asked for.
pub(crate) const CLOSED: &str = "closed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    Running,
    /// Somebody closed it, or its program ended by itself.
    Over,
    /// When, if it is known.
    Lost(Option<u64>),
}

pub(crate) fn of(session: &SessionDir) -> Standing {
    let closed = session.path().join(CLOSED).exists();
    match session.ending() {
        _ if closed => Standing::Over,
        None => Standing::Running,
        Some(Ending::Lost) => Standing::Lost(None),
        Some(Ending::Exited(exit)) if exit.signal.is_some() || exit.error.is_some() => {
            Standing::Lost(Some(exit.at_unix))
        }
        Some(Ending::Exited(_)) => Standing::Over,
    }
}

/// With its keeper or with the machine, so its program neither ended itself nor was killed.
pub(crate) fn gone(root: &Path, session: &str) -> bool {
    let session = SessionDir::at(root.join(session));
    !session.path().exists() || session.ending() == Some(Ending::Lost)
}

pub(crate) fn standing(root: &Path) -> HashSet<String> {
    kampr_keep::list(root)
        .unwrap_or_default()
        .iter()
        .filter(|session| !matches!(of(session), Standing::Lost(_)))
        .map(|session| session.id().to_string())
        .collect()
}
