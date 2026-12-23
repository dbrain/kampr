use super::{Change, FileDiff, Hunk, Kind, Line, Mode};
use crate::syntax::{self, Fold, Scanner, Token};
use crate::theme::Theme;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line as Drawn, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub mode: Mode,
    pub fold: Fold,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub line: Drawn<'static>,
    /// The hunk this row is the heading of.
    pub hunk: Option<usize>,
    /// The line of the file as it now is, for a caller that opens it there.
    pub at: Option<u32>,
}

struct Ink {
    ground: Color,
    strong: Color,
    sign: Color,
}

fn grounds(kind: Kind, t: &Theme) -> Ink {
    let tint = |hue: Color| Ink {
        ground: syntax::mix(t.bg, hue, 14),
        strong: syntax::mix(t.bg, hue, 38),
        sign: hue,
    };
    match kind {
        Kind::Added => tint(t.done),
        Kind::Removed => tint(t.blocked),
        Kind::Context | Kind::Note => Ink {
            ground: t.bg,
            strong: t.bg,
            sign: t.mute,
        },
    }
}

/// A file's name, what happened to it and its counts, in one row `width` wide.
pub fn header(file: &FileDiff, folded: bool, on: bool, width: usize, t: &Theme) -> Drawn<'static> {
    let ground = Style::default().bg(if on { t.raise } else { t.surface });
    let (word, hue) = match file.change {
        Change::Modified => ("", t.dim),
        Change::Added => ("new ", t.done),
        Change::Deleted => ("deleted ", t.blocked),
        Change::Renamed => ("renamed ", t.accent),
    };
    let counts = [(file.added, '+', t.done), (file.removed, '-', t.blocked)];
    let tail: Vec<Span<'static>> = counts
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, sign, hue)| Span::styled(format!(" {sign}{n}"), ground.fg(hue)))
        .chain(file.binary.then(|| Span::styled(" binary", ground.fg(t.mute))))
        .chain([Span::styled(" ", ground)])
        .collect();
    let room = width.saturating_sub(tail.iter().map(Span::width).sum::<usize>() + word.len() + 3);
    let name = match (&file.from, file.path.is_empty()) {
        (Some(from), _) => format!("{from} → {}", file.path),
        (None, true) => "patch".into(),
        (None, false) => file.path.clone(),
    };
    let name = tail_of(&name, room);
    let pad = room.saturating_sub(Span::raw(name.as_str()).width());
    let mark = if folded { " ▸ " } else { " ▾ " };
    let mut spans = vec![
        Span::styled(mark, ground.fg(if on { t.accent } else { t.mute })),
        Span::styled(word, ground.fg(hue)),
        Span::styled(name, ground.fg(t.text).add_modifier(Modifier::BOLD)),
        Span::styled(" ".repeat(pad), ground),
    ];
    spans.extend(tail);
    Drawn::from(spans)
}

/// The end of a path says more than its beginning.
fn tail_of(name: &str, room: usize) -> String {
    let count = name.chars().count();
    match count > room {
        true => format!(
            "…{}",
            name.chars()
                .skip(count - room.saturating_sub(1))
                .collect::<String>()
        ),
        false => name.to_owned(),
    }
}

pub fn lay(file: &FileDiff, look: Look, width: usize, t: &Theme) -> Vec<Row> {
    let most = |side: fn(&Line) -> Option<u32>| {
        let lines = file.hunks.iter().flat_map(|h| &h.lines);
        lines.filter_map(side).max().map_or(0, |n| n.to_string().len())
    };
    let digits = most(|l| l.old).max(most(|l| l.new));
    let mut rows = Vec::new();
    for (i, hunk) in file.hunks.iter().enumerate() {
        if !hunk.range.is_empty() || !hunk.context.is_empty() || i > 0 {
            rows.push(Row {
                line: heading(hunk, width, t),
                hunk: Some(i),
                at: None,
            });
        }
        let page = Page {
            inked: inked(file, hunk, t),
            lines: &hunk.lines,
            digits,
            fold: look.fold,
            t,
        };
        match look.mode {
            Mode::Unified => page.unified(width, &mut rows),
            Mode::Split => page.split(width, &mut rows),
        }
    }
    if file.hunks.is_empty() {
        let said = match (file.binary, file.change) {
            (true, _) => "binary, with nothing to show as text",
            (false, Change::Renamed) => "renamed, with nothing in it changed",
            (false, Change::Added) => "empty",
            _ => "only its mode or name changed",
        };
        rows.push(Row {
            line: Drawn::styled(format!("   {said}"), Style::default().fg(t.mute)),
            hunk: None,
            at: None,
        });
    }
    rows
}

fn heading(hunk: &Hunk, width: usize, t: &Theme) -> Drawn<'static> {
    let ground = Style::default().bg(syntax::mix(t.surface, t.accent, 8));
    let range = match hunk.range.is_empty() {
        true => "⋯".to_owned(),
        false => hunk.range.clone(),
    };
    let runs = [
        Span::styled(format!(" {range} "), ground.fg(t.accent)),
        Span::styled(hunk.context.clone(), ground.fg(t.dim)),
    ];
    let mut row = syntax::flow(&runs, width, Fold::From(0)).remove(0);
    fill(&mut row, width, ground);
    Drawn::from(row)
}

/// Each side is read as code on its own, so a string one of them leaves open is not open in the other.
fn inked(file: &FileDiff, hunk: &Hunk, t: &Theme) -> Vec<Vec<Span<'static>>> {
    let lang = |path: &str| syntax::of_name(path).map(Scanner::new);
    let mut old = lang(file.from.as_deref().unwrap_or(&file.path));
    let mut new = lang(&file.path);
    hunk.lines
        .iter()
        .map(|line| {
            let ink = grounds(line.kind, t);
            let base = Style::default().bg(ink.ground);
            if line.kind == Kind::Note {
                return vec![Span::styled(line.text.clone(), base.fg(t.mute))];
            }
            let mut spans = Vec::new();
            if line.kind != Kind::Added {
                spans = old.as_mut().map(|s| s.line(&line.text)).unwrap_or_default();
            }
            if line.kind != Kind::Removed {
                spans = new.as_mut().map(|s| s.line(&line.text)).unwrap_or_default();
            }
            // A comment's grey is unreadable on a tinted ground.
            if line.kind != Kind::Context {
                spans.retain(|s| s.token != Token::Comment);
            }
            let runs = syntax::paint(&line.text, &spans, base, t);
            syntax::over(runs, &line.marks, Style::default().bg(ink.strong))
                .into_iter()
                .map(|s| Span::styled(s.content.into_owned(), s.style))
                .collect()
        })
        .collect()
}

struct Page<'a> {
    lines: &'a [Line],
    inked: Vec<Vec<Span<'static>>>,
    digits: usize,
    fold: Fold,
    t: &'a Theme,
}

impl Page<'_> {
    fn unified(&self, width: usize, rows: &mut Vec<Row>) {
        for (i, line) in self.lines.iter().enumerate() {
            for cells in self.cell(i, &[line.old, line.new], width) {
                rows.push(Row {
                    line: Drawn::from(cells),
                    hunk: None,
                    at: line.new,
                });
            }
        }
    }

    fn split(&self, width: usize, rows: &mut Vec<Row>) {
        let left = width.saturating_sub(1) / 2;
        let right = width.saturating_sub(1) - left;
        for (old, new) in self.pairs() {
            let mut a = old
                .map(|i| self.cell(i, &[self.lines[i].old], left))
                .unwrap_or_default();
            let mut b = new
                .map(|i| self.cell(i, &[self.lines[i].new], right))
                .unwrap_or_default();
            let tall = a.len().max(b.len());
            let blank = |missing: bool, i: Option<usize>, width: usize| {
                let ground = match (missing, i) {
                    (false, Some(i)) => grounds(self.lines[i].kind, self.t).ground,
                    _ => self.t.surface,
                };
                vec![Span::styled(" ".repeat(width), Style::default().bg(ground))]
            };
            a.resize_with(tall, || blank(old.is_none(), old, left));
            b.resize_with(tall, || blank(new.is_none(), new, right));
            for (mut a, b) in a.into_iter().zip(b) {
                a.push(Span::styled("│", Style::default().fg(self.t.line)));
                a.extend(b);
                rows.push(Row {
                    line: Drawn::from(a),
                    hunk: None,
                    at: new.and_then(|i| self.lines[i].new),
                });
            }
        }
    }

    /// Removed lines across from the added ones that took their place.
    fn pairs(&self) -> Vec<(Option<usize>, Option<usize>)> {
        let mut out = Vec::new();
        let mut at = 0;
        let run = |from: usize, kind: Kind| {
            let rest = &self.lines[from..];
            rest.iter().take_while(|l| l.kind == kind).count()
        };
        while at < self.lines.len() {
            let gone = run(at, Kind::Removed);
            let came = run(at + gone, Kind::Added);
            if gone + came == 0 {
                out.push((Some(at), Some(at)));
                at += 1;
                continue;
            }
            for i in 0..gone.max(came) {
                out.push(((i < gone).then_some(at + i), (i < came).then_some(at + gone + i)));
            }
            at += gone + came;
        }
        out
    }

    fn cell(&self, i: usize, numbers: &[Option<u32>], width: usize) -> Vec<Vec<Span<'static>>> {
        let line = &self.lines[i];
        let ink = grounds(line.kind, self.t);
        let base = Style::default().bg(ink.ground);
        let digits = self.digits;
        let gutter = |first: bool| {
            let mut said = String::new();
            for n in numbers.iter().filter(|_| digits > 0) {
                match n.filter(|_| first) {
                    Some(n) => said.push_str(&format!("{n:>digits$} ")),
                    None => said.push_str(&" ".repeat(digits + 1)),
                }
            }
            said
        };
        let lead = gutter(true).len() + 2;
        let sign = match line.kind {
            Kind::Added => "+ ",
            Kind::Removed => "- ",
            _ => "  ",
        };
        let room = width.saturating_sub(lead).max(1);
        syntax::flow(&self.inked[i], room, self.fold)
            .into_iter()
            .enumerate()
            .map(|(n, text)| {
                let numbers = match line.kind {
                    Kind::Added | Kind::Removed => base.fg(syntax::mix(self.t.mute, ink.sign, 40)),
                    _ => base.fg(self.t.mute),
                };
                let mut row = vec![
                    Span::styled(gutter(n == 0), numbers),
                    Span::styled(if n == 0 { sign } else { "  " }, base.fg(ink.sign)),
                ];
                row.extend(text);
                fill(&mut row, width, base);
                row
            })
            .collect()
    }
}

fn fill(row: &mut Vec<Span<'static>>, width: usize, style: Style) {
    let used: usize = row.iter().map(Span::width).sum();
    if used < width {
        row.push(Span::styled(" ".repeat(width - used), style));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse;
    use crate::theme::PHOSPHOR;

    const PATCH: &str = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -9,3 +9,4 @@ fn go()\n let a;\n-let b = 1;\n+let b = 2;\n+let c;\n end\n";

    fn drawn(mode: Mode, width: usize, fold: Fold) -> Vec<String> {
        let files = parse(PATCH);
        lay(&files[0], Look { mode, fold }, width, &PHOSPHOR)
            .iter()
            .map(|row| {
                assert!(row.line.width() <= width, "{:?}", row.line);
                row.line.to_string().trim_end().to_owned()
            })
            .collect()
    }

    #[test]
    fn unified_has_both_gutters() {
        assert_eq!(
            drawn(Mode::Unified, 40, Fold::Wrap),
            [
                " @@ -9,3 +9,4 @@ fn go()",
                " 9  9   let a;",
                "10    - let b = 1;",
                "   10 + let b = 2;",
                "   11 + let c;",
                "11 12   end",
            ]
        );
    }

    #[test]
    fn split_sets_what_was_removed_across_from_what_replaced_it() {
        assert_eq!(
            drawn(Mode::Split, 41, Fold::Wrap),
            [
                " @@ -9,3 +9,4 @@ fn go()",
                " 9   let a;         │ 9   let a;",
                "10 - let b = 1;     │10 + let b = 2;",
                "                    │11 + let c;",
                "11   end            │12   end",
            ]
        );
    }

    #[test]
    fn a_long_line_wraps_under_itself_or_is_cut_and_scrolled() {
        assert_eq!(
            drawn(Mode::Unified, 14, Fold::Wrap)[2..4],
            ["10    - let b", "        = 1;"]
        );
        assert_eq!(
            drawn(Mode::Unified, 14, Fold::From(4))[2],
            "10    - b = 1;".to_string()
        );
    }

    #[test]
    fn only_the_changed_word_has_the_strong_ground() {
        let files = parse(PATCH);
        let look = Look {
            mode: Mode::Unified,
            fold: Fold::Wrap,
        };
        let rows = lay(&files[0], look, 40, &PHOSPHOR);
        let strong = grounds(Kind::Added, &PHOSPHOR).strong;
        let marked: String = rows[3]
            .line
            .spans
            .iter()
            .filter(|s| s.style.bg == Some(strong))
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(marked, "2");
    }

    #[test]
    fn a_heading_keeps_the_end_of_a_long_path_and_the_counts() {
        let file = FileDiff {
            path: "a/very/long/way/down/file.rs".into(),
            added: 3,
            removed: 12,
            ..Default::default()
        };
        let said = header(&file, true, false, 30, &PHOSPHOR);
        assert_eq!(said.width(), 30);
        assert!(said.to_string().ends_with("file.rs +3 -12 "), "{said}");
    }
}
