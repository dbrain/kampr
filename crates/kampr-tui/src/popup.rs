//! The box a host's menu and its New forms are drawn in.

use crate::field::Field;
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Widget};
use std::ops::Range;

const WIDTH: u16 = 72;

pub fn field(label: &str, text: &Field, on: bool, t: &Theme) -> Line<'static> {
    labelled(
        label,
        match on {
            true => text.marked('▏'),
            false => text.text().to_string(),
        },
        t,
    )
}

pub fn labelled(label: &str, text: String, t: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<13} "), Style::default().fg(t.accent)),
        Span::styled(text, Style::default().fg(t.text)),
    ])
}

/// The cells there are for lines in a box drawn over `area`.
pub fn inside(area: Rect) -> (usize, usize) {
    (
        area.width.min(WIDTH).saturating_sub(2).into(),
        area.height.saturating_sub(2).into(),
    )
}

/// The cells there are across a [`page`] filling `area`.
pub fn across(area: Rect) -> usize {
    area.width.saturating_sub(2).into()
}

/// The lines a list `room` tall shows when it last began at `top` and has to show `at`. A key whose
/// line is not one of them only brings it there: a row nobody can see is never run.
pub fn shown(top: usize, at: usize, room: usize) -> Range<usize> {
    let top = top.min(at).max((at + 1).saturating_sub(room));
    top..top.saturating_add(room)
}

/// The rows the first `count` lines of a box [`draw`] drew are on, empty for one scrolled out of it.
pub fn rects(popup: Rect, top: usize, count: usize) -> Vec<Rect> {
    let room = popup.height.saturating_sub(2) as usize;
    (0..count)
        .map(|i| match i.checked_sub(top).filter(|row| *row < room) {
            Some(row) => Rect {
                x: popup.x + 1,
                y: popup.y + 1 + row as u16,
                width: popup.width.saturating_sub(2),
                height: 1,
            },
            None => Rect::default(),
        })
        .collect()
}

/// Where each run of lines of a box [`draw`] drew is, as much of it as is on screen.
pub fn blocks(popup: Rect, top: usize, runs: Vec<Range<usize>>) -> Vec<Rect> {
    let rows = rects(
        popup,
        top,
        runs.iter().map(|run| run.end).max().unwrap_or_default(),
    );
    let block = |run: Range<usize>| {
        let shown = rows[run].iter().filter(|r| r.height > 0);
        shown.copied().reduce(|a, b| a.union(b)).unwrap_or_default()
    };
    runs.into_iter().map(block).collect()
}

/// Scrolled to show line `at`, the one being written or chosen. Answers the box and the line it
/// begins at.
pub fn draw(
    title: &str,
    keys: &str,
    mut lines: Vec<Line<'static>>,
    at: usize,
    area: Rect,
    buf: &mut Buffer,
    t: &Theme,
) -> (Rect, usize) {
    let width = area.width.min(WIDTH);
    let height = (lines.len() as u16 + 2).min(area.height);
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + area.height.saturating_sub(height) / 3,
        width,
        height,
    };
    let top = shown(0, at, height.saturating_sub(2).into()).start;
    Clear.render(rect, buf);
    Paragraph::new(lines.split_off(top.min(lines.len())))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(t.accent))
                .title(Span::styled(
                    format!(" {title} "),
                    Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                ))
                .title_bottom(Span::styled(keys.to_string(), Style::default().fg(t.mute))),
        )
        .style(Style::default().bg(t.surface))
        .render(rect, buf);
    (rect, top)
}

/// All of `area`, headed as a pane is. Its rows are where a box's are, so [`rects`] finds them too.
pub fn page(
    title: &str,
    keys: &str,
    mut lines: Vec<Line<'static>>,
    at: usize,
    area: Rect,
    buf: &mut Buffer,
    t: &Theme,
) -> (Rect, usize) {
    let top = shown(0, at, area.height.saturating_sub(2).into()).start;
    Clear.render(area, buf);
    Paragraph::new(lines.split_off(top.min(lines.len())))
        .block(
            Block::default()
                .borders(Borders::TOP | Borders::BOTTOM)
                .padding(Padding::horizontal(1))
                .border_style(Style::default().fg(t.line))
                .title(Span::styled(
                    format!(" {title} "),
                    Style::default().fg(t.text).add_modifier(Modifier::BOLD),
                ))
                .title_bottom(Span::styled(keys.to_string(), Style::default().fg(t.mute))),
        )
        .style(Style::default().bg(t.bg))
        .render(area, buf);
    (area, top)
}
