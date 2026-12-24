//! Finding lines of a file in its patch, by number and by what they say.

use super::{FileDiff, Hunk, Kind, Line};
use crate::review::{Comment, Side};

/// A run of lines on one side of one hunk, to say something about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub path: String,
    pub side: Side,
    pub first: u32,
    pub last: u32,
    pub text: String,
}

fn on(line: &Line, side: Side) -> Option<u32> {
    match side {
        Side::Old => line.old.filter(|_| line.kind != Kind::Added),
        Side::New => line.new.filter(|_| line.kind != Kind::Removed),
    }
}

/// The lines `wanted` of a hunk on one side. All context is the file as it now is, whichever half of the
/// screen it was picked on.
pub fn lines(file: &FileDiff, hunk: usize, wanted: &[usize], side: Side) -> Option<Span> {
    let hunk = file.hunks.get(hunk)?;
    let picked = |side| -> Vec<&Line> {
        let found = wanted.iter().filter_map(|&i| hunk.lines.get(i));
        found.filter(|l| on(l, side).is_some()).collect()
    };
    let gone = picked(Side::Old).iter().any(|l| l.kind == Kind::Removed);
    let side = match side {
        Side::Old if gone => Side::Old,
        _ if picked(Side::New).is_empty() => Side::Old,
        _ => Side::New,
    };
    let found = picked(side);
    let path = match (side, &file.from) {
        (Side::Old, Some(from)) => from,
        _ => &file.path,
    };
    Some(Span {
        path: path.clone(),
        side,
        first: on(found.first()?, side)?,
        last: on(found.last()?, side)?,
        text: found
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    })
}

/// The line a comment now ends at, and whether that is somewhere other than where it was written.
/// `None` where the patch has its lines no more.
pub(super) fn found(file: &FileDiff, comment: &Comment) -> Option<(u32, bool)> {
    let said: Vec<&str> = comment.text.split('\n').collect();
    let runs = |hunk: &Hunk| -> Vec<u32> {
        let side: Vec<(u32, &str)> = hunk
            .lines
            .iter()
            .filter_map(|l| Some((on(l, comment.side)?, l.text.as_str())))
            .collect();
        side.windows(said.len())
            .filter(|run| run.iter().map(|(_, text)| *text).eq(said.iter().copied()))
            .filter_map(|run| run.last().map(|(n, _)| *n))
            .collect()
    };
    let all: Vec<u32> = file.hunks.iter().flat_map(runs).collect();
    let nearest = all.into_iter().min_by_key(|n| n.abs_diff(comment.last))?;
    Some((nearest, nearest != comment.last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse;

    const PATCH: &str =
        "--- a/x\n+++ b/x\n@@ -1,4 +1,4 @@\n a\n-b\n-c\n+B\n+C\n d\n@@ -20,2 +20,3 @@\n e\n+B\n f\n";

    #[test]
    fn lines_are_named_on_the_side_they_were_picked_on() {
        let file = &parse(PATCH)[0];
        for (hunk, wanted, side, want) in [
            (0, &[3, 4][..], Side::New, (Side::New, 2, 3, "B\nC")),
            (0, &[1, 2], Side::New, (Side::Old, 2, 3, "b\nc")),
            (0, &[1, 3], Side::Old, (Side::Old, 2, 2, "b")),
            (0, &[1, 3], Side::New, (Side::New, 2, 2, "B")),
            (0, &[5], Side::Old, (Side::New, 4, 4, "d")),
            (1, &[1, 2], Side::New, (Side::New, 21, 22, "B\nf")),
        ] {
            let got = lines(file, hunk, wanted, side).expect("lines");
            assert_eq!((got.side, got.first, got.last, got.text.as_str()), want);
        }
        assert_eq!(lines(file, 0, &[], Side::New), None);
    }

    #[test]
    fn a_comment_follows_its_lines_and_says_when_they_moved() {
        let file = &parse(PATCH)[0];
        let at = |last: u32, text: &str, side| {
            let comment = Comment {
                path: "x".into(),
                side,
                first: last,
                last,
                text: text.into(),
                said: String::new(),
            };
            found(file, &comment)
        };
        assert_eq!(at(2, "B", Side::New), Some((2, false)));
        assert_eq!(at(21, "B", Side::New), Some((21, false)));
        assert_eq!(at(19, "B", Side::New), Some((21, true)));
        assert_eq!(at(3, "B\nC", Side::New), Some((3, false)));
        assert_eq!(at(2, "b", Side::Old), Some((2, false)));
        assert_eq!(at(2, "b", Side::New), None);
    }
}
