//! A screen as text: the last rows of it and of what scrolled off, with their styles and nothing
//! that moves, asks or sets anything.

use super::Screen;
use crate::frame::term_width;
use crate::history::Row;
use unicode_segmentation::UnicodeSegmentation as _;

const ROWS: usize = 500;
const BYTES: usize = 256 * 1024;

impl Screen {
    /// Under a full-screen program, the primary screen it covered and then what it drew.
    pub(crate) fn still(&mut self) -> String {
        if !self.alternate_screen() {
            return text(&self.tail());
        }
        let drawn = trimmed(self.screen_rows());
        let under = self
            .checkpoint()
            .and_then(|bytes| Screen::from_checkpoint(&bytes, ROWS));
        let mut rows = match under {
            Some(mut under) => {
                under.feed(b"\x1b[?1049l");
                under.tail()
            }
            None => self.scrolled_off(),
        };
        rows.extend(drawn);
        text(&rows)
    }

    fn scrolled_off(&self) -> Vec<Row> {
        let history = self.history();
        let from = history.end().saturating_sub(ROWS as u64);
        history.iter_from(from).cloned().collect()
    }

    fn tail(&self) -> Vec<Row> {
        let mut rows = self.scrolled_off();
        rows.extend(trimmed(self.screen_rows()));
        rows
    }
}

fn trimmed(mut rows: Vec<Row>) -> Vec<Row> {
    let end = rows
        .iter()
        .rposition(|r| !r.styled.is_empty())
        .map_or(0, |i| i + 1);
    rows.truncate(end);
    rows
}

/// A row that wrapped runs on into the next, so a screen of another width wraps it for itself.
fn text(rows: &[Row]) -> String {
    let mut lines = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let end = match row.wrapped && i + 1 < rows.len() {
            true => {
                let width: usize = row
                    .plain
                    .graphemes(true)
                    .map(|g| usize::from(term_width(g)))
                    .sum();
                " ".repeat(usize::from(row.cols).saturating_sub(width))
            }
            false => "\r\n".to_string(),
        };
        lines.push(row.styled.clone() + &end);
    }
    let mut held = 0;
    let first = lines
        .iter()
        .rposition(|line| {
            held += line.len();
            held > BYTES
        })
        .map_or(0, |i| i + 1);
    lines[first..].concat()
}
