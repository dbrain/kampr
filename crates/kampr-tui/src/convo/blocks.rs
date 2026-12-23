//! A block of code or a patch as rows. [`code`] and [`patch`] are the only two places either gets its
//! colours, so a highlighter or a diff renderer goes behind them and nowhere else.

use super::ink::cols;
use super::{Laying, Piece};
use crate::theme::Theme;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

const TAB: &str = "    ";
const FURTHER: &str = "↳ ";

pub(super) fn code(_lang: Option<&str>, text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let ink = Style::default().fg(theme.text);
    text.lines().map(|line| Line::styled(plain(line), ink)).collect()
}

/// Claude rebuilds a unified diff from `structuredPatch`; Codex sends its `*** Begin Patch`
/// envelope verbatim; `agy` sends hunk headers and no `---`/`+++` at all. All three share the
/// `+`/`-` line prefixes, so the prefixes are the classifier and a header is never assumed.
pub(super) fn patch(_path: Option<&str>, text: &str, theme: &Theme) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| {
            let ink = match () {
                _ if line.starts_with("***") || line.starts_with("+++") || line.starts_with("---") => {
                    theme.mute
                }
                _ if line.starts_with("@@") => theme.accent,
                _ if line.starts_with('+') => theme.done,
                _ if line.starts_with('-') => theme.blocked,
                _ => theme.dim,
            };
            Line::styled(plain(line), Style::default().fg(ink))
        })
        .collect()
}

/// Lines added and removed.
pub(super) fn tally(text: &str) -> (usize, usize) {
    let of = |sign: char, header: &str| {
        text.lines()
            .filter(|l| l.starts_with(sign) && !l.starts_with(header))
            .count()
    };
    (of('+', "+++"), of('-', "---"))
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
