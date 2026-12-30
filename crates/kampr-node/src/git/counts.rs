//! How many lines the uncommitted changes add and remove: the sum of the diffs a client reads them as.

use super::{GitError, MAX_BYTES, RepoChange, run};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

#[derive(Default)]
struct Lines {
    added: u64,
    removed: u64,
}

/// `changes` are the ones the summary lists, so nothing it left out is counted.
pub(super) fn of(root: &Path, changes: &[RepoChange]) -> Result<(u64, u64), GitError> {
    let listed: HashSet<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    let mut lines = Lines::default();
    if changes.iter().any(|c| c.staged != "?") {
        for between in [Some("--cached"), None] {
            // A client asks for a renamed file by its new name alone, which git answers as all new.
            let args = [
                "diff",
                "--numstat",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--no-relative",
            ];
            let raw = run(root, args.into_iter().chain(between))?;
            lines.count(&raw, &listed);
        }
    }
    let mut left = MAX_BYTES as u64;
    for change in changes.iter().filter(|c| c.staged == "?") {
        lines.added += untracked(Path::new(&change.abs), &mut left);
    }
    Ok((lines.added, lines.removed))
}

impl Lines {
    /// `added⇥removed⇥path` each, with `-` for both of a binary file.
    fn count(&mut self, raw: &[u8], listed: &HashSet<&str>) {
        for record in String::from_utf8_lossy(raw).split('\0') {
            let mut fields = record.splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if listed.contains(path) {
                self.added += added.parse().unwrap_or(0);
                self.removed += removed.parse().unwrap_or(0);
            }
        }
    }
}

/// A file git has no diff for is drawn as all new, where it is text. `left` is what may still be
/// read of them all, and a file larger than that counts for nothing.
fn untracked(path: &Path, left: &mut u64) -> u64 {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0;
    };
    if !meta.is_file() || meta.len() > *left {
        return 0;
    }
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| file.take(*left).read_to_end(&mut bytes));
    *left = left.saturating_sub(bytes.len() as u64);
    if read.is_err() || bytes.is_empty() || bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
        return 0;
    }
    let ends = bytes.iter().filter(|b| **b == b'\n').count() as u64;
    ends + u64::from(!bytes.ends_with(b"\n"))
}
