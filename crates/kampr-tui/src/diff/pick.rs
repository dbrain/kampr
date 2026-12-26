//! Choosing lines of a patch, and what has been said of them.

use super::view::Placed;
use super::{Cells, Did, DiffView, FileDiff, Holds, Kind, Part, Row, partial, within};
use crate::review::{Comment, Side};
use crate::syntax::{Fold, flow, mix};
use crate::theme::Theme;
use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line as Drawn, Span as Run};
use std::collections::BTreeSet;
use std::ops::Range;

/// Which half of a page side by side is chosen. Unified, a row is one line and there is only the one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Half {
    Both,
    Only(Side),
}

/// A line by where it is in the patch, so folding, wrapping and changing the mode leave it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    file: usize,
    hunk: usize,
    line: usize,
    half: Half,
    /// The line a range was begun at.
    from: Option<usize>,
}

/// What a key that stages, unstages or discards is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    File(usize),
    Hunk(usize, usize),
    Lines(usize, usize, BTreeSet<usize>),
}

impl Target {
    pub fn file(&self) -> usize {
        match self {
            Self::File(file) | Self::Hunk(file, _) | Self::Lines(file, ..) => *file,
        }
    }

    pub fn word(&self) -> &'static str {
        match self {
            Self::File(_) => "file",
            Self::Hunk(..) => "hunk",
            Self::Lines(_, _, lines) if lines.len() == 1 => "line",
            Self::Lines(..) => "lines",
        }
    }
}

/// Where a page was, for the same page read again.
pub(super) struct Was {
    path: Option<String>,
    line: Option<u32>,
    /// How far down the screen that was.
    down: usize,
    pointed: bool,
    marked: bool,
    /// At the heading of the file, which is about all of it.
    headed: bool,
}

pub(super) fn is_of(file: &FileDiff, comment: &Comment) -> bool {
    comment.path == file.path || comment.side == Side::Old && file.from.as_ref() == Some(&comment.path)
}

impl DiffView {
    pub(super) fn cursor_row(&self) -> Option<usize> {
        let cursor = self.cursor?;
        self.row_of(&cursor, cursor.line)
    }

    fn row_of(&self, cursor: &Cursor, line: usize) -> Option<usize> {
        self.laid.iter().position(|p| {
            p.file == Some(cursor.file)
                && p.row
                    .cells
                    .is_some_and(|c| c.hunk == cursor.hunk && (c.old == Some(line) || c.new == Some(line)))
        })
    }

    fn cells_at(&self, row: usize) -> Option<(usize, Cells)> {
        let placed = self.laid.get(row)?;
        placed.file.zip(placed.row.cells)
    }

    /// Puts the cursor on the row the page is at, or the first line below it.
    pub(super) fn point(&mut self) {
        let from = self.at();
        let below = (from..self.laid.len()).find(|&row| self.cells_at(row).is_some());
        let above = || (0..from).rev().find(|&row| self.cells_at(row).is_some());
        if let Some(row) = below.or_else(above) {
            self.point_at(row);
        }
    }

    /// A range never leaves the hunk it was begun in.
    pub(super) fn point_at(&mut self, row: usize) {
        let Some((file, cells)) = self.cells_at(row) else {
            return;
        };
        let was = self.cursor;
        let half = was.map_or(Half::Both, |c| c.half);
        let line = match half {
            Half::Only(Side::Old) => cells.old.or(cells.new),
            _ => cells.new.or(cells.old),
        };
        let Some(line) = line else { return };
        let from = was.and_then(|c| c.from);
        if from.is_some() && was.is_some_and(|c| (c.file, c.hunk) != (file, cells.hunk)) {
            return;
        }
        self.cursor = Some(Cursor {
            file,
            hunk: cells.hunk,
            line,
            half,
            from,
        });
        let top = self.top;
        if row < top {
            self.to(row);
        } else if row >= top + self.room {
            self.to(row + 1 - self.room);
        }
    }

    /// Moves the cursor over rows that are lines, a wrapped one being a single step.
    fn walk(&mut self, by: isize) {
        let Some(mut row) = self.cursor_row() else {
            return;
        };
        for _ in 0..by.unsigned_abs().min(self.laid.len()) {
            let here = self.cells_at(row);
            let other = |r: &usize| self.cells_at(*r).is_some_and(|c| Some(c) != here);
            let next = match by < 0 {
                true => (0..row).rev().find(other),
                false => (row + 1..self.laid.len()).find(other),
            };
            let Some(next) = next else { break };
            row = next;
        }
        self.point_at(row);
    }

    /// A press held and moved: the line it began on is one end of the range.
    pub fn drag(&mut self, row: i32) {
        let Some(cursor) = self.cursor.as_mut() else {
            return;
        };
        cursor.from.get_or_insert(cursor.line);
        if row < 0 {
            self.scroll_by(-1);
        } else if row as usize >= self.room {
            self.scroll_by(1);
        }
        let row = row.clamp(0, self.room.saturating_sub(1) as i32) as usize;
        self.point_at(self.top + row);
    }

    fn scroll_by(&mut self, by: isize) {
        self.to(self.top.saturating_add_signed(by));
    }

    /// Drops the range, then the cursor. Answers whether there was either.
    pub fn step_out(&mut self) -> bool {
        match self.cursor.as_mut() {
            Some(cursor) if cursor.from.is_some() => cursor.from = None,
            Some(_) => {
                let at = self.at();
                self.cursor = None;
                let top = self.top;
                self.jump_to(at);
                self.to(top);
            }
            None => return false,
        }
        true
    }

    pub fn pointing(&self) -> bool {
        self.cursor.is_some()
    }

    pub(super) fn pick_key(&mut self, code: KeyCode, page: isize) -> Option<Did> {
        if let (KeyCode::Char('v' | 'm'), None) = (code, self.cursor) {
            self.point();
            return Some(Did::Moved);
        }
        let cursor = self.cursor.as_mut()?;
        match code {
            KeyCode::Char('v') => {
                cursor.from = match cursor.from {
                    Some(_) => None,
                    None => Some(cursor.line),
                }
            }
            KeyCode::Char('m') => return Some(self.span().map_or(Did::Nothing, Did::Comment)),
            KeyCode::Left | KeyCode::Char('h') => {
                cursor.half = match cursor.half {
                    Half::Only(Side::New) => Half::Both,
                    _ => Half::Only(Side::Old),
                }
            }
            KeyCode::Right | KeyCode::Char('l') => {
                cursor.half = match cursor.half {
                    Half::Only(Side::Old) => Half::Both,
                    _ => Half::Only(Side::New),
                }
            }
            KeyCode::Down | KeyCode::Char('j') => self.walk(1),
            KeyCode::Up | KeyCode::Char('k') => self.walk(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.walk(page),
            KeyCode::PageUp => self.walk(-page),
            KeyCode::Home | KeyCode::Char('g') => self.walk(isize::MIN + 1),
            KeyCode::End | KeyCode::Char('G') => self.walk(isize::MAX),
            _ => return None,
        }
        Some(Did::Moved)
    }

    pub(super) fn chosen_rows(&self) -> Range<usize> {
        let Some(cursor) = self.cursor else { return 0..0 };
        let ends = [cursor.line, cursor.from.unwrap_or(cursor.line)].map(|line| self.row_of(&cursor, line));
        let [Some(a), Some(b)] = ends else { return 0..0 };
        let last = a.max(b);
        // A long line is several rows, and all of it is chosen.
        let same = self.cells_at(last);
        let more = (last + 1..self.laid.len()).take_while(|&row| self.cells_at(row) == same);
        a.min(b)..last + 1 + more.count()
    }

    fn chosen(&self) -> Option<(Cursor, BTreeSet<usize>)> {
        let cursor = self.cursor?;
        let lines = self.chosen_rows().filter_map(|row| self.cells_at(row));
        let lines = lines.flat_map(|(_, cells)| {
            let old = cells.old.filter(|_| cursor.half != Half::Only(Side::New));
            let new = cells.new.filter(|_| cursor.half != Half::Only(Side::Old));
            [old, new].into_iter().flatten()
        });
        Some((cursor, lines.collect()))
    }

    fn span(&self) -> Option<within::Span> {
        let (cursor, lines) = self.chosen()?;
        let side = match cursor.half {
            Half::Only(side) => side,
            Half::Both => Side::New,
        };
        let lines: Vec<usize> = lines.into_iter().collect();
        within::lines(self.files.get(cursor.file)?, cursor.hunk, &lines, side)
    }

    /// The hunk the page is in, where it is in one.
    pub(super) fn hunk_here(&self) -> Option<(usize, usize)> {
        if let Some(cursor) = self.cursor {
            return Some((cursor.file, cursor.hunk));
        }
        let rows = self.laid.get(..=self.at())?;
        let found = rows.iter().rev().find(|p| p.head || p.row.hunk.is_some())?;
        found.file.zip(found.row.hunk)
    }

    /// The lines chosen, else the hunk the page is in, else the file whose heading it is at.
    pub fn target(&self) -> Option<Target> {
        if let Some((cursor, lines)) = self.chosen() {
            return Some(Target::Lines(cursor.file, cursor.hunk, lines));
        }
        match self.hunk_here() {
            Some((file, hunk)) => Some(Target::Hunk(file, hunk)),
            None => self.current().map(Target::File),
        }
    }

    /// The part of the patch `target` is, or nothing where it changes nothing.
    pub fn part(&self, target: &Target, holds: Holds) -> Option<String> {
        let (hunk, lines) = match target {
            Target::File(_) => return None,
            Target::Hunk(file, hunk) => {
                let lines = &self.files.get(*file)?.hunks.get(*hunk)?.lines;
                (*hunk, (0..lines.len()).collect())
            }
            Target::Lines(_, hunk, lines) => (*hunk, lines.clone()),
        };
        partial(self.patch_of(target.file())?, &[Part { hunk, lines }], holds)
    }

    /// Goes to what a comment is about, with the cursor on it, on a page as big as `area`.
    pub fn go(&mut self, comment: &Comment, area: Rect, t: &Theme) {
        let Some(file) = self.files.iter().position(|file| is_of(file, comment)) else {
            return;
        };
        let line = within::found(&self.files[file], comment).map_or(comment.last, |(line, _)| line);
        self.unfold(file);
        self.room = usize::from(area.height).max(1);
        self.lay(area.width.into(), t);
        let found = self.laid.iter().position(|p| self.is_line(p, comment, line));
        if let Some(row) = found {
            self.cursor = None;
            self.point_at(row);
            self.to(row.saturating_sub(self.room / 3));
        }
    }

    fn is_line(&self, placed: &Placed, comment: &Comment, line: u32) -> bool {
        let of = placed.file.zip(placed.row.cells);
        of.is_some_and(|(file, cells)| {
            is_of(&self.files[file], comment)
                && numbered(&self.files[file], cells, comment.side) == Some(line)
        })
    }

    pub(super) fn place(&self) -> Was {
        let at = self.at();
        let rows = self.laid.iter().enumerate().skip(at);
        let line = rows.take_while(|(_, p)| p.file == self.current());
        let line = line.filter_map(|(row, p)| Some((row, p.row.at?))).next();
        Was {
            path: self.current().map(|i| self.files[i].path.clone()),
            down: line.map_or(at, |(row, _)| row).saturating_sub(self.top),
            line: line.map(|(_, line)| line),
            pointed: self.cursor.is_some(),
            marked: self.mark.is_some(),
            headed: self.laid.get(at).is_some_and(|p| p.head),
        }
    }

    pub(super) fn return_to(&mut self, was: Was) {
        let Some(path) = was.path else { return };
        let of = |p: &Placed| p.file.is_some_and(|i| self.files[i].path == path);
        let near = |p: &Placed| {
            p.row
                .at
                .filter(|_| of(p))
                .zip(was.line)
                .map(|(a, b)| a.abs_diff(b))
        };
        let rows = self.laid.iter().enumerate();
        let line = rows
            .filter_map(|(row, p)| Some((near(p)?, row)))
            .min()
            .map(|(_, row)| row);
        let Some(row) = line.or_else(|| self.laid.iter().position(of)) else {
            return;
        };
        self.to(row.saturating_sub(was.down));
        if was.pointed {
            self.point_at(row);
        } else if was.marked {
            let head = self.laid[..row].iter().rposition(|p| p.head);
            self.mark = Some(head.filter(|_| was.headed).unwrap_or(row));
        }
    }

    pub(super) fn shade(&self, row: Rect, buf: &mut Buffer, t: &Theme) {
        let split = self.mode().at(row.width.into()) == super::Mode::Split;
        let left = row.width.saturating_sub(1) / 2;
        let half = match self.cursor.map(|c| c.half) {
            Some(Half::Only(Side::Old)) if split => Rect { width: left, ..row },
            Some(Half::Only(Side::New)) if split => Rect {
                x: row.x + left + 1,
                width: row.width - left - 1,
                ..row
            },
            _ => row,
        };
        for x in half.x..half.right() {
            let cell = &mut buf[(x, row.y)];
            cell.set_bg(mix(cell.bg, t.accent, 34));
        }
    }
}

fn numbered(file: &FileDiff, cells: Cells, side: Side) -> Option<u32> {
    let lines = &file.hunks.get(cells.hunk)?.lines;
    match side {
        Side::Old => lines[cells.old?].old,
        Side::New => lines[cells.new?].new,
    }
}

/// A file's rows with each comment below the last line it is about, and one whose lines are not in the
/// patch any more above them all.
pub(super) fn beside(
    file: &FileDiff,
    rows: Vec<Row>,
    notes: &[Comment],
    width: usize,
    t: &Theme,
) -> Vec<(Row, Option<usize>)> {
    let of = || notes.iter().enumerate().filter(|(_, c)| is_of(file, c));
    let standing: Vec<(usize, Option<(u32, bool)>)> =
        of().map(|(i, c)| (i, within::found(file, c))).collect();
    let mut out = Vec::new();
    for (i, _) in standing.iter().filter(|(_, at)| at.is_none()) {
        let said = " · moved: its lines are not in this diff";
        out.extend(written(&notes[*i], said, width, t).map(|row| (row, Some(*i))));
    }
    let mut rows = rows.into_iter().peekable();
    while let Some(row) = rows.next() {
        let cells = row.cells;
        let ends = rows.peek().is_none_or(|next| next.cells != cells);
        out.push((row, None));
        let Some(cells) = cells.filter(|_| ends) else {
            continue;
        };
        for (i, at) in &standing {
            let Some((line, moved)) = *at else { continue };
            if numbered(file, cells, notes[*i].side) == Some(line) {
                let said = if moved { " · moved" } else { "" };
                out.extend(written(&notes[*i], said, width, t).map(|row| (row, Some(*i))));
            }
        }
    }
    out
}

fn written(comment: &Comment, standing: &str, width: usize, t: &Theme) -> impl Iterator<Item = Row> + use<> {
    let ground = Style::default().bg(mix(t.bg, t.accent, 16));
    let lines = match comment.first == comment.last {
        true => format!("line {}", comment.first),
        false => format!("lines {}-{}", comment.first, comment.last),
    };
    let head = Run::styled(format!("{lines}{standing}"), ground.fg(t.accent_hi));
    let said = comment
        .said
        .lines()
        .map(|line| Run::styled(line.to_owned(), ground.fg(t.text)));
    let runs: Vec<Run<'static>> = std::iter::once(head).chain(said).collect();
    let room = width.saturating_sub(4).max(1);
    let rows: Vec<Row> = runs
        .into_iter()
        .flat_map(|run| flow(&[run], room, Fold::Words))
        .map(|text| {
            let mut spans = vec![Run::styled("  ▌ ", ground.fg(t.accent))];
            spans.extend(text);
            let used: usize = spans.iter().map(Run::width).sum();
            spans.push(Run::styled(" ".repeat(width.saturating_sub(used)), ground));
            Row {
                line: Drawn::from(spans),
                hunk: None,
                at: None,
                cells: None,
            }
        })
        .collect();
    rows.into_iter()
}

/// Whether a file's patch lost bytes on the way here, so no part of it can be sent back.
pub fn lossy(patch: &str) -> bool {
    patch.contains('\u{fffd}')
}

impl FileDiff {
    pub fn changes_lines(&self) -> bool {
        let mut lines = self.hunks.iter().flat_map(|h| &h.lines);
        lines.any(|l| matches!(l.kind, Kind::Added | Kind::Removed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Mode;
    use crate::theme::PHOSPHOR;
    use std::collections::HashSet;

    const PATCH: &str = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,4 @@\n a\n-b\n+B\n+a line that is far too long for half of the page it is on\n c\n@@ -20 +21 @@\n-d\n+D\n";

    fn view(patch: &str, mode: Mode) -> DiffView {
        let mut view = DiffView::new(patch, mode);
        draw(&mut view);
        view
    }

    fn draw(view: &mut DiffView) {
        let area = Rect::new(0, 0, 90, 12);
        view.render(area, &mut Buffer::empty(area), &PHOSPHOR);
    }

    fn press(view: &mut DiffView, keys: &str) {
        for c in keys.chars() {
            view.key(KeyCode::Char(c).into());
            draw(view);
        }
    }

    #[test]
    fn a_key_is_for_the_file_the_hunk_or_the_lines_picked() {
        let lines = |hunk, lines: &[usize]| Target::Lines(0, hunk, lines.iter().copied().collect());
        for (mode, keys, want) in [
            (Mode::Unified, "", Target::File(0)),
            (Mode::Unified, "n", Target::Hunk(0, 0)),
            (Mode::Unified, "nn", Target::Hunk(0, 1)),
            (Mode::Unified, "nv", lines(0, &[0])),
            (Mode::Unified, "nvjvjj", lines(0, &[1, 2, 3])),
            (Mode::Unified, "nvjjvk", lines(0, &[1, 2])),
            // A range stops at the end of its hunk.
            (Mode::Unified, "nvjjjvjjjj", lines(0, &[3, 4])),
            (Mode::Split, "nvj", lines(0, &[1, 2])),
            (Mode::Split, "nvjh", lines(0, &[1])),
            (Mode::Split, "nvjl", lines(0, &[2])),
            (Mode::Split, "nvjlh", lines(0, &[1, 2])),
            (Mode::Split, "nvjvjl", lines(0, &[2, 3])),
            (Mode::Split, "nvn", lines(1, &[0, 1])),
        ] {
            let mut view = view(PATCH, mode);
            press(&mut view, keys);
            assert_eq!(view.target(), Some(want), "{mode:?} {keys}");
        }
    }

    #[test]
    fn a_page_read_again_is_where_it_was() {
        let mut view = view(PATCH, Mode::Unified);
        press(&mut view, "nn");
        view.again(PATCH);
        draw(&mut view);
        assert_eq!(view.target(), Some(Target::Hunk(0, 1)));
        press(&mut view, "[");
        view.again(PATCH);
        assert_eq!(view.target(), Some(Target::File(0)));
        press(&mut view, "nnv");
        let more = PATCH
            .replace(" a\n-b", " z\n a\n-b")
            .replace("-1,3 +1,4", "-1,4 +1,5");
        view.again(&more.replace("-20 +21", "-21 +22"));
        draw(&mut view);
        assert!(view.pointing());
        assert_eq!(view.hunk_here(), Some((0, 1)));
        assert!(view.step_out() && !view.pointing());
    }

    /// Both can land between two draws.
    #[test]
    fn a_page_told_of_its_comments_and_read_again_at_once_is_where_it_was() {
        for keys in ["nn", "nnv"] {
            let [alone, told] = [false, true].map(|told| {
                let mut view = view(PATCH, Mode::Unified);
                press(&mut view, keys);
                if told {
                    view.told(HashSet::new(), Vec::new());
                }
                view.again(PATCH);
                draw(&mut view);
                (view.target(), view.pointing())
            });
            assert_eq!(told, alone, "{keys}");
            assert_eq!(told.1, keys.ends_with('v'), "{keys}");
        }
    }

    #[test]
    fn a_wrapped_line_is_chosen_whole() {
        let mut view = view(PATCH, Mode::Split);
        press(&mut view, "nvjj");
        assert_eq!(view.chosen_rows().len(), 2);
    }
}
