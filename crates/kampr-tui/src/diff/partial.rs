//! Some of a file's patch, as a patch `git apply` takes on its own.

use std::collections::BTreeSet;

/// Which side of the patch the tree it is put to already holds: the old one, or the new one where the
/// patch is applied reversed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Old,
    New,
}

/// Lines of one hunk, counted as [`super::Hunk::lines`] counts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub hunk: usize,
    pub lines: BTreeSet<usize>,
}

/// A patch of several files as a patch of each.
pub fn by_file(patch: &str) -> Vec<&str> {
    let mut starts = Vec::new();
    let mut owed = (0, 0);
    let mut at = 0;
    for line in patch.split_inclusive('\n') {
        if owed != (0, 0) {
            owe(&mut owed, line);
        } else if line.starts_with("diff --") {
            starts.push(at);
        } else if let Some(range) = Range::of(line) {
            owed = (range.old.1, range.new.1);
        }
        at += line.len();
    }
    let ends = starts.iter().skip(1).copied().chain([patch.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&from, to)| &patch[from..to])
        .collect()
}

/// `None` where those lines change nothing, or the patch is not one of lines.
pub fn partial(patch: &str, parts: &[Part], holds: Holds) -> Option<String> {
    let (heading, hunks) = read(patch);
    let changed = hunks
        .iter()
        .map(|h| h.lines.iter().filter(|l| l.sign != ' ').count());
    let total: usize = changed.sum();
    let mut taken = 0;
    let mut shift = 0i64;
    let mut body = String::new();
    for (i, hunk) in hunks.iter().enumerate() {
        let Some(part) = parts.iter().find(|p| p.hunk == i) else {
            continue;
        };
        let lines = narrowed(hunk, &part.lines, holds);
        let count = lines.iter().filter(|l| l.sign != ' ').count();
        if count == 0 {
            continue;
        }
        taken += count;
        body.push_str(&hunk.written(&lines, holds, &mut shift));
    }
    match taken {
        0 => None,
        _ => Some(format!("{}{body}", headed(&heading, taken == total, holds)?)),
    }
}

pub(super) struct Range<'a> {
    pub old: (i64, i64),
    pub new: (i64, i64),
    context: &'a str,
}

impl<'a> Range<'a> {
    fn of(line: &'a str) -> Option<Self> {
        let (ranges, context) = line.strip_prefix("@@ ")?.split_once(" @@")?;
        let (old, new) = ranges.split_once(' ')?;
        let pair = |said: &str| match said.split_once(',') {
            Some((at, count)) => Some((at.parse().ok()?, count.parse().ok()?)),
            None => Some((said.parse().ok()?, 1)),
        };
        Some(Self {
            old: pair(old.strip_prefix('-')?)?,
            new: pair(new.strip_prefix('+')?)?,
            context,
        })
    }
}

fn owe(owed: &mut (i64, i64), line: &str) {
    match line.as_bytes().first() {
        Some(b'-') => owed.0 -= 1,
        Some(b'+') => owed.1 -= 1,
        Some(b'\\') => {}
        _ => {
            owed.0 -= 1;
            owed.1 -= 1;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Line<'a> {
    pub at: usize,
    pub sign: char,
    /// With its line end, so a carriage return in the file stays one.
    pub text: &'a str,
    /// The file ends in this line, and not with a newline.
    pub last: bool,
}

pub(super) struct Hunk<'a> {
    pub range: Range<'a>,
    pub lines: Vec<Line<'a>>,
}

pub(super) fn read(patch: &str) -> (Vec<&str>, Vec<Hunk<'_>>) {
    let (mut heading, mut hunks) = (Vec::new(), Vec::<Hunk>::new());
    let mut owed = (0, 0);
    let mut at = 0;
    for line in patch.split_inclusive('\n') {
        if owed == (0, 0)
            && let Some(range) = Range::of(line)
        {
            owed = (range.old.1, range.new.1);
            at = 0;
            hunks.push(Hunk {
                range,
                lines: Vec::new(),
            });
            continue;
        }
        let Some(hunk) = hunks.last_mut() else {
            heading.push(line);
            continue;
        };
        if line.starts_with('\\') {
            if let Some(before) = hunk.lines.last_mut() {
                before.last = true;
            }
        } else if owed != (0, 0) {
            owe(&mut owed, line);
            let sign = match line.as_bytes().first() {
                Some(b'-') => '-',
                Some(b'+') => '+',
                _ => ' ',
            };
            let text = line.strip_prefix([' ', '-', '+']).unwrap_or(line);
            hunk.lines.push(Line {
                at,
                sign,
                text,
                last: false,
            });
        }
        at += 1;
    }
    (heading, hunks)
}

/// The hunk with only `wanted` changed in it. What is not wanted is still there on the side the tree
/// holds, so there it is context, and on the other it never was.
fn narrowed<'a>(hunk: &Hunk<'a>, wanted: &BTreeSet<usize>, holds: Holds) -> Vec<Line<'a>> {
    let (held, made) = match holds {
        Holds::Old => ('-', '+'),
        Holds::New => ('+', '-'),
    };
    let kept: Vec<Line> = hunk
        .lines
        .iter()
        .filter(|l| l.sign != made || wanted.contains(&l.at))
        .map(|l| Line {
            sign: if wanted.contains(&l.at) { l.sign } else { ' ' },
            ..*l
        })
        .collect();
    let mut out = Vec::new();
    for (i, line) in kept.iter().enumerate() {
        let ends = !kept[i + 1..].iter().any(|l| l.sign != held);
        match line.sign {
            // It ended the file, and now something comes after it: it gains a newline.
            ' ' if line.last && !ends => {
                let with = |sign, last| Line { sign, last, ..*line };
                out.push(with('-', held == '-'));
                out.push(with('+', held == '+'));
            }
            sign if sign == made && line.last && !ends => out.push(Line { last: false, ..*line }),
            _ => out.push(*line),
        }
    }
    out
}

impl Hunk<'_> {
    pub(super) fn written(&self, lines: &[Line<'_>], holds: Holds, shift: &mut i64) -> String {
        let count = |without: char| lines.iter().filter(|l| l.sign != without).count() as i64;
        let (old, new) = (count('+'), count('-'));
        // A side with nothing in it is written as the line before where it would be.
        let first = |(at, count): (i64, i64)| at + i64::from(count == 0);
        let (old_at, new_at) = match holds {
            Holds::Old => (first(self.range.old), first(self.range.old) + *shift),
            Holds::New => (first(self.range.new) - *shift, first(self.range.new)),
        };
        *shift += new - old;
        let start = |at: i64, count: i64| at - i64::from(count == 0);
        let mut out = format!(
            "@@ -{},{old} +{},{new} @@{}",
            start(old_at, old),
            start(new_at, new),
            self.range.context
        );
        if !out.ends_with('\n') {
            out.push('\n');
        }
        for line in lines {
            out.push(line.sign);
            out.push_str(line.text);
            if !line.text.ends_with('\n') {
                out.push('\n');
            }
            if line.last {
                out.push_str("\\ No newline at end of file\n");
            }
        }
        out
    }
}

/// A whole change keeps what git said of the file. Part of one is a change to a file that is there
/// before and after, whether the whole of it made, removed or renamed the file.
fn headed(heading: &[&str], whole: bool, holds: Holds) -> Option<String> {
    if whole {
        // Its blobs are not the ones `index` names once other changes stand beside it.
        return Some(
            heading
                .iter()
                .filter(|l| !l.starts_with("index "))
                .copied()
                .collect(),
        );
    }
    let named = |mark: &str| heading.iter().find_map(|l| l.strip_prefix(mark));
    let (side, name) = match holds {
        Holds::Old => ("a/", named("--- ")?),
        Holds::New => ("b/", named("+++ ")?),
    };
    let name = name.trim_end_matches('\n');
    let (quote, name) = match name.strip_prefix('"') {
        Some(name) => ("\"", name),
        None => ("", name),
    };
    let path = name.strip_prefix(side)?;
    let plain = path.trim_end_matches('\t');
    Some(format!(
        "diff --git {quote}a/{plain} {quote}b/{plain}\n--- {quote}a/{path}\n+++ {quote}b/{path}\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::{Command, Stdio};

    fn git(dir: &Path, args: &[&str], stdin: &str) -> String {
        use std::io::Write;
        let mut child = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=T",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("git");
        let mut pipe = child.stdin.take().expect("a pipe");
        pipe.write_all(stdin.as_bytes()).expect("written");
        drop(pipe);
        let out = child.wait_with_output().expect("git ran");
        assert!(
            out.status.success(),
            "{args:?}: {}\n{stdin}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("text")
    }

    struct Tree(tempfile::TempDir);

    impl Tree {
        fn new(name: &str, was: Option<&str>, now: Option<&str>) -> Self {
            let dir = tempfile::tempdir().expect("a directory");
            git(dir.path(), &["init", "-q"], "");
            std::fs::write(dir.path().join("other"), "x\n").expect("written");
            if let Some(was) = was {
                std::fs::write(dir.path().join(name), was).expect("written");
            }
            git(dir.path(), &["add", "-A"], "");
            git(dir.path(), &["commit", "-qm", "one"], "");
            match now {
                Some(now) => std::fs::write(dir.path().join(name), now).expect("written"),
                None => std::fs::remove_file(dir.path().join(name)).expect("removed"),
            }
            Self(dir)
        }

        fn git(&self, args: &[&str], stdin: &str) -> String {
            git(self.0.path(), args, stdin)
        }

        /// The lines of the patch whose text is one of `said`, as the parts a view would name.
        fn parts(patch: &str, said: &[&str]) -> Vec<Part> {
            let files = crate::diff::parse(patch);
            files[0]
                .hunks
                .iter()
                .enumerate()
                .map(|(hunk, h)| Part {
                    hunk,
                    lines: (0..h.lines.len())
                        .filter(|&i| {
                            let line = &h.lines[i];
                            let sign = match line.kind {
                                crate::diff::Kind::Added => '+',
                                crate::diff::Kind::Removed => '-',
                                _ => return false,
                            };
                            said.contains(&format!("{sign}{}", line.text).as_str())
                        })
                        .collect(),
                })
                .collect()
        }
    }

    const NUMBERS: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n";

    #[test]
    fn lines_chosen_are_staged_unstaged_and_discarded_and_no_others() {
        let edited = NUMBERS
            .replace("2\n3\n", "two\nmore\n3\n")
            .replace("13\n", "thirteen\n");
        type Case<'a> = (&'a str, &'a str, &'a str, &'a [&'a str], &'a str, &'a str);
        let table: &[Case] = &[
            // name, was, now, chosen, the old side with them, the new side without them
            (
                "one added line of a replaced pair",
                NUMBERS,
                &edited,
                &["+more"],
                &NUMBERS.replace("2\n3\n", "2\nmore\n3\n"),
                &edited.replace("more\n", ""),
            ),
            (
                "the second hunk alone",
                NUMBERS,
                &edited,
                &["-13", "+thirteen"],
                &NUMBERS.replace("13\n", "thirteen\n"),
                &edited.replace("thirteen\n", "13\n"),
            ),
            (
                "a removal, and an addition in another hunk",
                NUMBERS,
                &edited,
                &["-2", "+thirteen"],
                &NUMBERS.replace("\n2\n", "\n").replace("13\n", "13\nthirteen\n"),
                &edited
                    .replace("two\nmore\n", "2\ntwo\nmore\n")
                    .replace("thirteen\n", ""),
            ),
            (
                "no newline, left behind",
                "a\nb",
                "a\nb\nc\nd",
                &["+c"],
                "a\nb\nc\n",
                "a\nb\nd",
            ),
            ("no newline, taken", "a\nb\n", "a\nc", &["+c"], "a\nb\nc", "a\n"),
            (
                "no newline, and the line before",
                "a\ny",
                "a\nz\nx",
                &["-y", "+z"],
                "a\nz\n",
                "a\ny\nx",
            ),
            (
                "carriage returns",
                "a\r\nb\r\n",
                "a\r\nc\r\nd\r\n",
                &["+d\r", "+d"],
                "a\r\nb\r\nd\r\n",
                "a\r\nc\r\n",
            ),
            ("emptied", "a\nb\n", "", &["-a"], "b\n", "a\n"),
        ];
        for (name, was, now, chosen, staged, left) in table {
            let tree = Tree::new("a file.txt", Some(was), Some(now));
            let patch = tree.git(&["diff"], "");
            let parts = Tree::parts(&patch, chosen);
            let some = partial(&patch, &parts, Holds::Old).expect(name);
            tree.git(&["apply", "--cached", "-"], &some);
            assert_eq!(
                tree.git(&["show", ":a file.txt"], ""),
                *staged,
                "{name}: staged\n{some}"
            );

            tree.git(&["add", "-A"], "");
            let back = partial(&patch, &parts, Holds::New).expect(name);
            tree.git(&["apply", "--cached", "--reverse", "-"], &back);
            assert_eq!(
                tree.git(&["show", ":a file.txt"], ""),
                *left,
                "{name}: unstaged\n{back}"
            );
            tree.git(&["apply", "--reverse", "-"], &back);
            let held = std::fs::read_to_string(tree.0.path().join("a file.txt")).expect("read");
            assert_eq!(held, *left, "{name}: discarded\n{back}");
        }
    }

    #[test]
    fn part_of_a_new_or_a_removed_file_leaves_it_there() {
        let new = Tree::new("né w", None, Some("a\nb\n"));
        new.git(&["add", "-A"], "");
        let patch = new.git(&["diff", "--cached"], "");
        let back = partial(&patch, &Tree::parts(&patch, &["+b"]), Holds::New).expect("a patch");
        new.git(&["apply", "--cached", "--reverse", "-"], &back);
        assert_eq!(new.git(&["show", ":né w"], ""), "a\n", "{back}");

        let whole = new.git(&["diff", "--cached"], "");
        let back = partial(&whole, &Tree::parts(&whole, &["+a"]), Holds::New).expect("a patch");
        new.git(&["apply", "--cached", "--reverse", "-"], &back);
        assert_eq!(
            new.git(&["ls-files"], ""),
            "other\n",
            "all of it taken out is the file taken out"
        );

        let gone = Tree::new("gone", Some("a\nb\n"), None);
        let patch = gone.git(&["diff"], "");
        let some = partial(&patch, &Tree::parts(&patch, &["-a"]), Holds::Old).expect("a patch");
        gone.git(&["apply", "--cached", "-"], &some);
        assert_eq!(gone.git(&["show", ":gone"], ""), "b\n", "{some}");
    }

    #[test]
    fn nothing_chosen_is_no_patch_and_files_are_told_apart() {
        let tree = Tree::new("a", Some("diff --git\n1\n"), Some("diff --git a\n2\n"));
        std::fs::write(tree.0.path().join("other"), "y\n").expect("written");
        let patch = tree.git(&["diff"], "");
        assert_eq!(partial(&patch, &[], Holds::Old), None);
        assert_eq!(partial(&patch, &Tree::parts(&patch, &["+no"]), Holds::Old), None);
        let files = by_file(&patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files.concat(), patch);
        assert!(files[1].starts_with("diff --git a/other"));
    }
}
