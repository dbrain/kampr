use crate::render::fit::Pan;
use kampr_core::placeholder::{BASE, Slot, read, rgb_id};
use kampr_term::{Cell, Color};
use ratatui::layout::{Position, Rect};

/// A placeholder cell on screen and where it sits in its picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub slot: Slot,
    pub at: Position,
}

/// Every placeholder cell `rows` puts in `area` at `pan`. Each row is read from its first cell,
/// because a cell without a column mark continues the one to its left, which a pan can hide.
pub fn scan(rows: &[Vec<Cell>], pan: Pan, area: Rect) -> Vec<Seen> {
    let mut found = Vec::new();
    for y in 0..area.height {
        let Some(row) = rows.get(usize::from(pan.row) + usize::from(y)) else {
            continue;
        };
        if !row.iter().any(|c| c.ch == BASE) {
            continue;
        }
        let mut left = None;
        for (src, cell) in row.iter().enumerate() {
            left = image(cell).and_then(|fg| {
                read(
                    cell.ch,
                    cell.marks.as_deref().map_or("", String::as_str),
                    fg,
                    left,
                )
            });
            let Some(slot) = left else { continue };
            let Some(x) = src
                .checked_sub(usize::from(pan.col))
                .filter(|x| *x < usize::from(area.width))
            else {
                continue;
            };
            found.push(Seen {
                slot,
                at: Position::new(area.x + x as u16, area.y + y),
            });
        }
    }
    found
}

fn image(cell: &Cell) -> Option<u32> {
    match cell.fg {
        Color::Rgb(r, g, b) => Some(rgb_id(r, g, b)),
        Color::Indexed(n) => Some(u32::from(n)),
        Color::Default => None,
    }
}
