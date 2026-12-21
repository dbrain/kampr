use super::Placement;
use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::vte::ansi::{Color, Handler, Rgb};
use kampr_core::placeholder;

/// A direct placement written as the placeholder cells a `U=1` one would have printed, at the
/// cursor, so every client draws both kinds from the one cell model. The cursor ends after the
/// picture on its last row, or where it was with `C=1`, as kitty leaves it.
pub(crate) fn place<T: EventListener>(term: &mut Term<T>, p: Placement) {
    let ((r, g, b), _) = placeholder::ink(p.image);
    let start = term.grid().cursor.point.column.0;
    let width = usize::from(p.cells.0).min(term.columns() - start);
    let rows = usize::from(p.cells.1);
    let template = std::mem::take(&mut term.grid_mut().cursor.template);
    term.grid_mut().cursor.template.fg = Color::Spec(Rgb { r, g, b });
    for row in 0..rows {
        if row > 0 {
            term.linefeed();
        }
        term.goto_col(start);
        for col in 0..width {
            let Some(marks) = placeholder::marks(p.image, row as u16, col as u16) else {
                break;
            };
            term.input(placeholder::BASE);
            for mark in marks.chars() {
                term.input(mark);
            }
        }
    }
    term.grid_mut().cursor.template = template;
    if p.stay {
        term.move_up(rows.saturating_sub(1));
        term.goto_col(start);
    } else {
        term.goto_col((start + width).min(term.columns() - 1));
    }
}

/// Deleted direct placements leave the screen as kitty leaves it, the cells under them blank; rows
/// already in the history keep them, as the history is sent once.
pub(crate) fn erase<T: EventListener>(term: &mut Term<T>, images: &[u32]) {
    if images.is_empty() {
        return;
    }
    let inks: Vec<_> = images.iter().map(|&image| placeholder::ink(image)).collect();
    let (rows, cols) = (term.screen_lines(), term.columns());
    let grid = term.grid_mut();
    for line in 0..rows {
        for col in 0..cols {
            let cell = &mut grid[Line(line as i32)][Column(col)];
            if cell.c != placeholder::BASE {
                continue;
            }
            let top = cell.zerowidth().and_then(|marks| marks.get(2)).copied();
            let drawn = |&((r, g, b), high): &((u8, u8, u8), Option<char>)| {
                cell.fg == Color::Spec(Rgb { r, g, b }) && high == top
            };
            if inks.iter().any(drawn) {
                *cell = Cell::default();
            }
        }
    }
}
