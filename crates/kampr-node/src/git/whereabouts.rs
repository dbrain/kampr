//! `git.where`: which repository and branch each of some directories has checked out (docs/37 §8).

use super::{GitError, run_while, standing, toplevel};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const WHERE: &str = "git.where";
/// How many directories one question may name.
pub const MOST: usize = 200;
const AT_ONCE: usize = 8;
/// Sooner than a hub stops waiting, so one slow disk costs only its own directories.
const WITHIN: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// As it was asked for.
    pub dir: String,
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

fn place(dir: &str, wanted: &dyn Fn() -> bool) -> Result<Place, GitError> {
    let at = Path::new(dir);
    if !at.is_absolute() {
        return Err(GitError::None);
    }
    let root = toplevel(at, wanted)?;
    let said = |args: &[&str]| {
        let said = String::from_utf8(run_while(&root, args, wanted).ok()?).ok()?;
        Some(said.trim().to_string()).filter(|said| !said.is_empty())
    };
    let branch = said(&["symbolic-ref", "-q", "--short", "HEAD"]);
    Ok(Place {
        dir: dir.to_string(),
        repo: standing::repo(&said, branch.as_deref()),
        root: root.display().to_string(),
        branch,
    })
}

/// Blocking, and not for long. A directory in no repository, or slow to say, is left out.
pub fn places(dirs: &[String]) -> Result<Vec<Place>, String> {
    if dirs.is_empty() || dirs.len() > MOST {
        return Err(format!("{WHERE} needs `args`, from 1 to {MOST} directories"));
    }
    let until = Instant::now() + WITHIN;
    let next = AtomicUsize::new(0);
    let work = || {
        let mut found = Vec::new();
        while let Some(dir) = dirs.get(next.fetch_add(1, Ordering::Relaxed)) {
            let wanted = || Instant::now() < until;
            if !wanted() {
                break;
            }
            found.extend(place(dir, &wanted));
        }
        found
    };
    Ok(thread::scope(|scope| {
        let workers: Vec<_> = (0..AT_ONCE.min(dirs.len())).map(|_| scope.spawn(work)).collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().ok())
            .flatten()
            .collect()
    }))
}
