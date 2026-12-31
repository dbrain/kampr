use super::{Kind, Line};
use std::ops::Range;

/// Past this many words a side, only what both ends share is left unmarked.
const WORDS: usize = 160;

/// Marks what changed within each removed line and the added line that took its place.
pub(super) fn mark(lines: &mut [Line]) {
    let mut at = 0;
    while at < lines.len() {
        let gone = run(lines, at, Kind::Removed);
        let came = run(lines, at + gone, Kind::Added);
        for i in 0..gone.min(came) {
            let (old, new) = changed(&lines[at + i].text, &lines[at + gone + i].text);
            lines[at + i].marks = old;
            lines[at + gone + i].marks = new;
        }
        at += (gone + came).max(1);
    }
}

pub(super) fn run(lines: &[Line], from: usize, kind: Kind) -> usize {
    lines[from..].iter().take_while(|l| l.kind == kind).count()
}

/// Nothing at all where the two lines share too little for the marks to say anything.
pub(super) fn changed(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (a, b) = (words(old), words(new));
    let text = |line: &str, r: &Range<usize>| line[r.clone()].to_owned();
    let same = |i: usize, j: usize| old[a[i].clone()] == new[b[j].clone()];
    let head = (0..a.len().min(b.len())).take_while(|&i| same(i, i)).count();
    let tail = (0..a.len().min(b.len()) - head)
        .take_while(|&i| same(a.len() - 1 - i, b.len() - 1 - i))
        .count();
    let (am, bm) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut kept = (vec![false; am.len()], vec![false; bm.len()]);
    if am.len() <= WORDS && bm.len() <= WORDS {
        let am: Vec<String> = am.iter().map(|r| text(old, r)).collect();
        let bm: Vec<String> = bm.iter().map(|r| text(new, r)).collect();
        common(&am, &bm, &mut kept);
    }
    let (old_marks, new_marks) = (gaps(old, am, &kept.0), gaps(new, bm, &kept.1));
    let shared = |line: &str, marks: &[Range<usize>]| {
        let lost: usize = marks.iter().map(|m| line[m.clone()].trim().len()).sum();
        let all = line.trim().len();
        all > 0 && (all - lost.min(all)) * 3 >= all
    };
    match shared(old, &old_marks) || shared(new, &new_marks) {
        true => (old_marks, new_marks),
        false => (Vec::new(), Vec::new()),
    }
}

fn common(a: &[String], b: &[String], kept: &mut (Vec<bool>, Vec<bool>)) {
    let mut best = vec![vec![0u16; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            best[i][j] = match a[i] == b[j] {
                true => best[i + 1][j + 1] + 1,
                false => best[i + 1][j].max(best[i][j + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            kept.0[i] = true;
            kept.1[j] = true;
            i += 1;
            j += 1;
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
}

/// The words not kept, joined where only blanks stand between them.
fn gaps(line: &str, words: &[Range<usize>], kept: &[bool]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (word, _) in words.iter().zip(kept).filter(|(_, kept)| !**kept) {
        match out.last_mut() {
            Some(last) if line[last.end..word.start].trim().is_empty() => last.end = word.end,
            _ => out.push(word.clone()),
        }
    }
    out
}

fn words(line: &str) -> Vec<Range<usize>> {
    let class = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut last = None;
    for (at, c) in line.char_indices() {
        let now = class(c);
        match out.last_mut() {
            Some(word) if last == Some(now) && now != 2 => word.end = at + c.len_utf8(),
            _ => out.push(at..at + c.len_utf8()),
        }
        last = Some(now);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_within_a_line_is_marked() {
        let table: &[(&str, &str, &[&str], &[&str])] = &[
            ("let a = 1;", "let a = 2;", &["1"], &["2"]),
            ("foo(a, b)", "foo(a, c, b)", &[], &["c, "]),
            ("return x", "return x + y", &[], &[" + y"]),
            ("completely different", "nothing(shared)", &[], &[]),
            ("", "new", &[], &[]),
            ("    a", "a", &["    "], &[]),
            ("été = 1", "été = 2", &["1"], &["2"]),
        ];
        for (old, new, was, is) in table {
            let (a, b) = changed(old, new);
            let said = |line: &str, marks: &[Range<usize>]| -> Vec<String> {
                marks.iter().map(|m| line[m.clone()].to_owned()).collect()
            };
            assert_eq!(said(old, &a), *was, "{old:?} -> {new:?}");
            assert_eq!(
                said(new, &b).concat().replace(' ', ""),
                is.concat().replace(' ', ""),
                "{old:?} -> {new:?}"
            );
        }
    }
}
