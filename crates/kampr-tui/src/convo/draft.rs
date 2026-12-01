//! The reply box's words as rows of the screen.

use crate::field::Field;
use ratatui::text::Span;

const CARET: char = '▏';
const TAB: &str = "    ";
/// Where every row after the first starts, under the words that follow `›`.
const INDENT: usize = 3;

pub(super) struct Draft {
    pub rows: Vec<String>,
    pub caret: usize,
}

/// One row per line written, wrapped at words where there are any. `lead` is the columns taken on
/// the first row before its words.
pub(super) fn laid(field: &Field, caret: bool, lead: usize, width: usize) -> Draft {
    let text = match caret {
        true => field.marked(CARET),
        false => field.text().to_string(),
    };
    let marked = field.before().len();
    let mut out = Draft {
        rows: Vec::new(),
        caret: 0,
    };
    let mut row = String::new();
    let mut at = None;
    for (i, c) in text.char_indices() {
        if i == marked {
            at = Some(row.len());
        }
        if c == '\n' {
            out.end(std::mem::take(&mut row), &mut at);
            continue;
        }
        let room = width
            .saturating_sub(if out.rows.is_empty() { lead } else { INDENT })
            .max(2);
        let held = row.len();
        match c {
            '\t' => row.push_str(TAB),
            c => row.push(c),
        }
        // Spaces hang off the edge, so a row never begins with the gap that ended the last.
        if c.is_whitespace() || held == 0 || cols(&row) <= room {
            continue;
        }
        let cut = match row[..held].rfind(' ') {
            Some(space) => space + 1,
            None => held,
        };
        let rest = row.split_off(cut);
        let carried = at.take_if(|at| *at >= cut).map(|at| at - cut);
        out.end(std::mem::replace(&mut row, rest), &mut at);
        at = carried;
    }
    if marked == text.len() {
        at = Some(row.len());
    }
    out.end(row, &mut at);
    for row in out.rows.iter_mut().skip(1) {
        row.insert_str(0, &" ".repeat(INDENT));
    }
    out
}

impl Draft {
    fn end(&mut self, row: String, at: &mut Option<usize>) {
        if at.take().is_some() {
            self.caret = self.rows.len();
        }
        self.rows.push(row);
    }
}

fn cols(text: &str) -> usize {
    Span::raw(text).width()
}
