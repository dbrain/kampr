//! A block of code or a patch as rows, coloured by [`syntax`] and drawn by [`diff`].

use super::ink::cols;
use super::whole::Cut;
use super::{Laying, Piece};
use crate::diff::{self, Look, Mode};
use crate::syntax::{self, Fold, Scanner};
use crate::theme::Theme;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

const TAB: &str = "    ";
const FURTHER: &str = "↳ ";

pub(super) fn code(lang: Option<&str>, text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let mut scanner = lang.and_then(syntax::of_tag).map(Scanner::new);
    text.lines()
        .map(|line| {
            let line = plain(line);
            let spans = scanner.as_mut().map(|s| s.line(&line)).unwrap_or_default();
            let runs = syntax::paint(&line, &spans, Style::default(), theme);
            Line::from_iter(
                runs.into_iter()
                    .map(|s| Span::styled(s.content.into_owned(), s.style)),
            )
        })
        .collect()
}

/// Always unified: a transcript is read down, and a half of one is rarely wide enough for a side.
pub(super) fn patch(path: Option<&str>, text: &str, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let width = (at.width as usize).saturating_sub(2).max(4);
    let look = Look {
        mode: Mode::Unified,
        fold: at.wide.map_or(Fold::Wrap, |pan| Fold::From(pan.into())),
    };
    let mut files = diff::parse(text);
    if let ([file], Some(path)) = (files.as_mut_slice(), path)
        && file.path.is_empty()
    {
        file.path = path.to_string();
    }
    files.iter_mut().for_each(diff::focus);
    let many = files.len() > 1;
    for file in &files {
        let head = many.then(|| diff::header(file, diff::Mark::default(), width, at.theme));
        let rows = diff::lay(file, look, width, at.theme)
            .into_iter()
            .map(|row| row.line);
        for mut line in head.into_iter().chain(rows) {
            line.spans.insert(0, Span::raw("  "));
            out.push(Piece::Line(line));
        }
    }
}

/// Lines added and removed.
pub(super) fn tally(text: &str, cut: Option<&Cut>) -> (usize, usize) {
    if let Some(tally) = cut.and_then(Cut::tally) {
        return tally;
    }
    diff::parse(text)
        .iter()
        .fold((0, 0), |(a, r), file| (a + file.added, r + file.removed))
}

/// A tab is as wide as it is drawn, and a control character draws nothing.
fn plain(line: &str) -> String {
    line.replace('\t', TAB)
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

/// The rows on their own ground: wrapped, or one each and moved sideways by `pan`.
pub(super) fn lay(rows: Vec<Line<'static>>, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let ground = Style::default().bg(at.theme.surface);
    let room = (at.width as usize).saturating_sub(2).max(4);
    let mute = ground.fg(at.theme.mute);
    for row in rows {
        let base = row.style;
        let cells: Vec<(char, Style)> = row
            .spans
            .iter()
            .flat_map(|s| {
                let style = ground.patch(base).patch(s.style);
                s.content.chars().map(move |c| (c, style)).collect::<Vec<_>>()
            })
            .collect();
        let mut parts: Vec<Vec<(char, Style)>> = Vec::new();
        match at.wide {
            None => {
                let mut left = cells.as_slice();
                loop {
                    let lead = if parts.is_empty() { 0 } else { cols(FURTHER) };
                    let cut = fits(left, room - lead);
                    parts.push(left[..cut].to_vec());
                    left = &left[cut..];
                    if left.is_empty() {
                        break;
                    }
                }
            }
            Some(pan) => {
                let left = &cells[fits(&cells, pan as usize)..];
                let cut = fits(left, room);
                let mut part = left[..cut].to_vec();
                if cut < left.len() {
                    part.pop();
                    part.push(('…', mute));
                }
                parts.push(part);
            }
        }
        for (i, part) in parts.into_iter().enumerate() {
            let mut spans = vec![Span::raw("  ")];
            if i > 0 {
                spans.push(Span::styled(FURTHER, mute));
            }
            let mut run = String::new();
            let mut style = ground;
            for (c, ink) in part {
                if ink != style && !run.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut run), style));
                }
                style = ink;
                run.push(c);
            }
            spans.push(Span::styled(run, style));
            let used: usize = spans.iter().map(Span::width).sum();
            spans.push(Span::styled(" ".repeat((room + 2).saturating_sub(used)), ground));
            out.push(Piece::Line(Line::from(spans)));
        }
    }
}

/// How many of these characters fit in `room` columns, and at least one.
fn fits(cells: &[(char, Style)], room: usize) -> usize {
    let mut used = 0;
    let mut buf = [0u8; 4];
    let cut = cells
        .iter()
        .position(|(c, _)| {
            used += cols(c.encode_utf8(&mut buf));
            used > room
        })
        .unwrap_or(cells.len());
    match room {
        0 => 0,
        _ => cut.max(1).min(cells.len()),
    }
}
