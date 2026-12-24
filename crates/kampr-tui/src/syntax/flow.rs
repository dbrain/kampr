use ratatui::style::Style;
use ratatui::text::Span;
use std::ops::Range;

const TAB: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// Every row is as wide as there is room for, and a long line takes several.
    Wrap,
    /// The same, broken between words where there is a gap to break at.
    Words,
    /// One row, beginning this many columns in.
    From(usize),
}

/// Runs of code as rows `width` columns wide, tabs opened out and control characters dropped.
pub fn flow(runs: &[Span<'_>], width: usize, fold: Fold) -> Vec<Vec<Span<'static>>> {
    let width = width.max(1);
    let (skip, wrap) = match fold {
        Fold::Wrap | Fold::Words => (0, true),
        Fold::From(at) => (at, false),
    };
    let mut rows = vec![Vec::new()];
    let mut used = 0;
    let mut column = 0;
    for run in runs {
        for c in run.content.chars() {
            let tab = c == '\t';
            let size = if tab { TAB - column % TAB } else { width_of(c) };
            if size == 0 && !joins(c) {
                continue;
            }
            column += size;
            if column <= skip {
                continue;
            }
            if used + size > width {
                if !wrap {
                    return rows;
                }
                let begun = match fold {
                    // A gap at the end of a row is what the break stands for.
                    Fold::Words if c == ' ' => {
                        rows.push(Vec::new());
                        used = 0;
                        continue;
                    }
                    Fold::Words => rows.last_mut().map(last_word).unwrap_or_default(),
                    _ => Vec::new(),
                };
                used = begun.iter().map(Span::width).sum();
                rows.push(begun);
            }
            used += size;
            let row = rows.last_mut().expect("there is always a row");
            match tab {
                true => put(row, &" ".repeat(size.min(width)), run.style),
                false => put(row, c.encode_utf8(&mut [0; 4]), run.style),
            }
        }
    }
    rows
}

/// Takes what follows the last gap off a row that is full.
fn last_word(row: &mut Vec<Span<'static>>) -> Vec<Span<'static>> {
    let gap = row
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, s)| Some((i, s.content.rfind(' ')?)));
    let Some((i, at)) = gap else { return Vec::new() };
    let mut rest = row.split_off(i);
    let whole = rest.remove(0);
    let (kept, word) = whole.content.split_at(at + 1);
    row.push(Span::styled(kept.to_owned(), whole.style));
    rest.insert(0, Span::styled(word.to_owned(), whole.style));
    rest
}

/// `runs` with `style` laid over the bytes in `ranges`, which are in order and do not overlap.
pub fn over<'a>(runs: Vec<Span<'a>>, ranges: &[Range<usize>], style: Style) -> Vec<Span<'a>> {
    if ranges.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + ranges.len() * 2);
    let mut start = 0;
    for run in runs {
        let end = start + run.content.len();
        let mut at = start;
        for range in ranges.iter().filter(|r| r.start < end && r.end > start) {
            let (from, to) = (range.start.max(start), range.end.min(end));
            if from > at {
                out.push(Span::styled(
                    run.content[at - start..from - start].to_string(),
                    run.style,
                ));
            }
            out.push(Span::styled(
                run.content[from - start..to - start].to_string(),
                run.style.patch(style),
            ));
            at = to;
        }
        if at == start {
            out.push(run);
        } else if at < end {
            out.push(Span::styled(run.content[at - start..].to_string(), run.style));
        }
        start = end;
    }
    out
}

/// Where `find`, already in lower case, stands in `line`.
pub fn found(line: &str, find: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    if find.is_empty() {
        return out;
    }
    let mut next = 0;
    for (at, _) in line.char_indices() {
        if at < next {
            continue;
        }
        let mut wanted = find.chars().peekable();
        let mut end = at;
        for c in line[at..].chars() {
            if wanted.peek().is_none() || !c.to_lowercase().all(|c| wanted.next() == Some(c)) {
                break;
            }
            end += c.len_utf8();
            if wanted.peek().is_none() {
                out.push(at..end);
                next = end;
            }
        }
    }
    out
}

fn put(row: &mut Vec<Span<'static>>, text: &str, style: Style) {
    match row.last_mut() {
        Some(last) if last.style == style => last.content.to_mut().push_str(text),
        _ => row.push(Span::styled(text.to_string(), style)),
    }
}

fn width_of(c: char) -> usize {
    match c.is_control() {
        true => 0,
        false => Span::raw(c.encode_utf8(&mut [0; 4]) as &str).width(),
    }
}

/// A mark or joiner takes no column and belongs to the character before it.
fn joins(c: char) -> bool {
    !c.is_control()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    fn text(rows: &[Vec<Span<'_>>]) -> Vec<String> {
        rows.iter()
            .map(|row| row.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn a_line_fits_the_columns_there_are() {
        let table: &[(&str, usize, Fold, &[&str])] = &[
            ("", 4, Fold::Wrap, &[""]),
            ("abcdef", 4, Fold::Wrap, &["abcd", "ef"]),
            ("abcdef", 4, Fold::From(0), &["abcd"]),
            ("abcdef", 4, Fold::From(3), &["def"]),
            ("a\tb", 8, Fold::Wrap, &["a   b"]),
            ("日本語", 4, Fold::Wrap, &["日本", "語"]),
            ("one two three", 8, Fold::Words, &["one two ", "three"]),
            ("one twos three", 7, Fold::Words, &["one ", "twos ", "three"]),
            ("abcdefgh ij", 4, Fold::Words, &["abcd", "efgh", "ij"]),
            ("a\u{1b}[31mb\r", 9, Fold::Wrap, &["a[31mb"]),
            ("e\u{301}x", 1, Fold::Wrap, &["e\u{301}", "x"]),
        ];
        for (line, width, fold, rows) in table {
            assert_eq!(text(&flow(&[Span::raw(*line)], *width, *fold)), *rows, "{line:?}");
        }
    }

    #[test]
    fn a_word_is_found_whatever_its_case() {
        assert_eq!(found("Été, été", "été"), [0..5, 7..12]);
        assert_eq!(found("aaaa", "aa"), [0..2, 2..4]);
        assert_eq!(found("abc", "x"), []);
        assert_eq!(found("ab", "abc"), []);
    }

    #[test]
    fn a_range_is_laid_over_whatever_runs_it_crosses() {
        let mark = Style::default().bg(Color::Red);
        let runs = vec![Span::raw("let "), Span::raw("name"), Span::raw(" = 1")];
        let got = over(runs, &[2..6, 9..10], mark);
        let marked: Vec<&str> = got
            .iter()
            .filter(|s| s.style == mark)
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(marked, ["t ", "na", "="]);
        assert_eq!(text(&[got]), ["let name = 1"]);
    }
}
