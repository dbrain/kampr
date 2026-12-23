//! A markdown table, its cells wrapped in their columns and their styles and links kept.

use super::ink::{Ink, Row, cols, wrap};
use super::{Laying, Piece};
use pulldown_cmark::Alignment;
use ratatui::style::{Modifier, Style};

const MIN_COLUMN: usize = 3;

pub(super) struct Grid {
    aligns: Vec<Alignment>,
    rows: Vec<Vec<Vec<Ink>>>,
    row: Vec<Vec<Ink>>,
    pub cell: Vec<Ink>,
    head: usize,
}

impl Grid {
    pub fn new(aligns: Vec<Alignment>) -> Self {
        Self {
            aligns,
            rows: Vec::new(),
            row: Vec::new(),
            cell: Vec::new(),
            head: 0,
        }
    }

    pub fn end_cell(&mut self) {
        self.row.push(std::mem::take(&mut self.cell));
    }

    pub fn end_row(&mut self, head: bool) {
        self.rows.push(std::mem::take(&mut self.row));
        if head {
            self.head = self.rows.len();
        }
    }
}

pub(super) fn table(mut grid: Grid, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let columns = grid.rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let title = Style::default()
        .fg(at.theme.accent_hi)
        .add_modifier(Modifier::BOLD);
    for ink in grid.rows.iter_mut().take(grid.head).flatten().flatten() {
        ink.style = title;
    }
    let room = (at.width as usize).saturating_sub(2);
    if 3 * columns + 1 + MIN_COLUMN * columns > room {
        records(&grid, at, out);
        return;
    }
    let mut widths: Vec<usize> = (0..columns)
        .map(|column| {
            let cells = grid.rows.iter().filter_map(|row| row.get(column));
            cells
                .map(|cell| cell.iter().map(|ink| cols(&ink.text)).sum())
                .max()
                .unwrap_or(1)
                .max(1)
        })
        .collect();
    while widths.iter().sum::<usize>() + 3 * columns + 1 > room {
        let widest = widths.iter_mut().max().expect("a table has columns");
        *widest -= 1;
    }
    let line = Style::default().fg(at.theme.line);
    let rule = |left: &str, mid: &str, right: &str| {
        let bars: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        Piece::row(Row::starting(&format!("  {left}{}{right}", bars.join(mid)), line))
    };
    out.push(rule("┌", "┬", "┐"));
    let mut tall = false;
    for (index, row) in grid.rows.iter().enumerate() {
        let cells: Vec<Vec<Row>> = widths
            .iter()
            .enumerate()
            .map(|(column, width)| wrap(row.get(column).map(Vec::as_slice).unwrap_or_default(), *width))
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        // Rows of one line need no rule between them; once one has two, a rule says whose they are.
        let split = index > grid.head && (tall || height > 1);
        if (index == grid.head && index > 0) || split {
            out.push(rule("├", "┼", "┤"));
        }
        tall = height > 1;
        for n in 0..height {
            let mut laid = Row::starting("  │", line);
            for (column, width) in widths.iter().enumerate() {
                let cell = cells[column].get(n).cloned().unwrap_or_default();
                let slack = width - cell.width.min(*width);
                let left = match grid.aligns.get(column) {
                    Some(Alignment::Right) => slack,
                    Some(Alignment::Center) => slack / 2,
                    _ => 0,
                };
                let blank = Style::default();
                laid.push(&" ".repeat(left + 1), blank, None);
                laid.append(cell);
                laid.push(&" ".repeat(slack - left + 1), blank, None);
                laid.push("│", line, None);
            }
            out.push(Piece::row(laid));
        }
    }
    out.push(rule("└", "┴", "┘"));
}

/// A table with more columns than the pane has room for, read down instead of across.
fn records(grid: &Grid, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let room = (at.width as usize).saturating_sub(4).max(4);
    for (index, row) in grid.rows.iter().enumerate().skip(grid.head) {
        if index > grid.head {
            out.push(Piece::blank());
        }
        for (column, cell) in row.iter().enumerate() {
            let mut inks: Vec<Ink> = grid.rows[..grid.head]
                .last()
                .and_then(|head| head.get(column))
                .cloned()
                .unwrap_or_default();
            if !inks.is_empty() {
                inks.push(Ink::new(" ", Style::default()));
            }
            inks.extend(cell.iter().cloned());
            for (i, part) in wrap(&inks, room).into_iter().enumerate() {
                let mut laid = Row::starting(if i == 0 { "  " } else { "    " }, Style::default());
                laid.append(part);
                out.push(Piece::row(laid));
            }
        }
    }
}
