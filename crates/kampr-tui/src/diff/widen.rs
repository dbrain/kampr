//! More of the file around each change, for a patch the node gives no more of than git's three lines.

use super::partial::{Holds, Hunk, Line, read};

/// The lines git sets around a change by itself.
const GIVEN: usize = 3;

/// One file's patch with `by` lines around each change, out of `file` as it is after them. The patch as
/// it was, where that is not the file it is of.
pub fn widen(patch: &str, file: &str, by: usize) -> String {
    widened(patch, file, by.saturating_sub(GIVEN)).unwrap_or_else(|| patch.to_owned())
}

/// Where a hunk begins, counted from nothing: a side with no lines names the line before it.
fn begins((at, count): (i64, i64)) -> i64 {
    at - i64::from(count > 0)
}

fn widened(patch: &str, file: &str, more: usize) -> Option<String> {
    let rows: Vec<&str> = file.split_inclusive('\n').collect();
    let (heading, hunks) = read(patch);
    let context = |from: usize, to: usize| {
        rows[from..to].iter().map(|text| Line {
            at: 0,
            sign: ' ',
            text,
            last: !text.ends_with('\n'),
        })
    };
    let mut out: Vec<Hunk> = Vec::new();
    // Where the last hunk ends in the file, and where it ended before it was widened.
    let (mut end, mut was) = (0, 0);
    for mut hunk in hunks {
        let start = usize::try_from(begins(hunk.range.new)).ok()?;
        let stop = start + usize::try_from(hunk.range.new.1).ok()?;
        let held = hunk
            .lines
            .iter()
            .filter(|l| l.sign != '-')
            .map(|l| l.text.trim_end_matches('\n'));
        if !held.eq(rows.get(start..stop)?.iter().map(|l| l.trim_end_matches('\n'))) {
            return None;
        }
        let from = start.saturating_sub(more);
        let to = (stop + more).min(rows.len());
        match out.last_mut() {
            Some(before) if from <= end => {
                before.lines.truncate(before.lines.len() - (end - was));
                before.lines.extend(context(was, start));
                before.lines.append(&mut hunk.lines);
                before.lines.extend(context(stop, to));
            }
            _ => {
                let back = (start - from) as i64;
                hunk.lines = context(from, start)
                    .chain(hunk.lines)
                    .chain(context(stop, to))
                    .collect();
                hunk.range.old = (begins(hunk.range.old) - back + 1, 1);
                hunk.range.new = (from as i64 + 1, 1);
                out.push(hunk);
            }
        }
        (end, was) = (to, stop);
    }
    let mut text: String = heading.concat();
    for hunk in &out {
        // Each start is the hunk's own here, so nothing is carried from one to the next.
        let shift = &mut (hunk.range.new.0 - hunk.range.old.0);
        text.push_str(&hunk.written(&hunk.lines, Holds::Old, shift));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn diff(old: &str, new: &str, context: usize) -> String {
        let dir = tempfile::tempdir().expect("a directory");
        for (name, text) in [("a", old), ("b", new)] {
            std::fs::write(dir.path().join(name), text).expect("written");
        }
        let out = Command::new("git")
            .current_dir(dir.path())
            .args([
                "diff",
                "--no-index",
                "--no-color",
                &format!("-U{context}"),
                "a",
                "b",
            ])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git");
        String::from_utf8(out.stdout).expect("text")
    }

    /// What a hunk's heading says it is inside of is git's own guess, and no part of this.
    fn plain(patch: &str) -> Vec<String> {
        let range = |line: &str| match line.strip_prefix("@@").and_then(|l| l.split_once(" @@")) {
            Some((range, _)) => format!("@@{range} @@"),
            None => line.to_owned(),
        };
        patch.lines().map(range).collect()
    }

    #[test]
    fn a_widened_patch_is_the_one_git_makes_with_that_context() {
        let old: String = (1..=80).map(|n| format!("line {n}\n")).collect();
        let edits: [&[(&str, &str)]; 5] = [
            &[("line 40\n", "changed\n")],
            &[
                ("line 10\n", ""),
                ("line 30\n", "one\ntwo\n"),
                ("line 75\n", "x\n"),
            ],
            &[("line 1\n", "first\n"), ("line 80\n", "last")],
            &[("line 20\n", "a\n"), ("line 32\n", "b\n"), ("line 60\n", "")],
            &[("line 79\n", "line 79\nline 79 and a half\n")],
        ];
        for edits in edits {
            let new = edits
                .iter()
                .fold(old.clone(), |text, (from, to)| text.replacen(from, to, 1));
            for by in [3, 10, 25, 100_000] {
                let got = widen(&diff(&old, &new, 3), &new, by);
                assert_eq!(plain(&got), plain(&diff(&old, &new, by)), "{edits:?} by {by}");
            }
        }
    }

    #[test]
    fn a_patch_of_some_other_file_is_left_alone() {
        let patch = diff("a\nb\n", "a\nc\n", 3);
        for file in ["", "a\nd\n"] {
            assert_eq!(widen(&patch, file, 25), patch);
        }
    }
}
