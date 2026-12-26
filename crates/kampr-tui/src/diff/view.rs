use super::pick::Cursor;
use super::{FileDiff, Look, Mark, Mode, Row, by_file, header, lay, message, parse};
use crate::review::Comment;
use crate::syntax::{Fold, flow, over};
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::collections::HashSet;

/// Past this many files a patch opens as a list of them.
const OPEN_FILES: usize = 6;
/// Past this many lines one file opens folded, unless it is the only one.
const OPEN_LINES: usize = 1500;
const NUDGE: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum Did {
    /// Not a key of a diff's.
    Nothing,
    Moved,
    /// Unified or split was chosen, which the caller remembers.
    Mode(Mode),
    /// A file was asked for, by its path and the line the view was on.
    Open(String, Option<u32>),
    /// A comment on the lines chosen, or on one already written, by index into those it was given.
    Comment(super::Span),
    Edit(usize),
    /// A file was marked as read, or as not.
    Read(usize, bool),
}

pub(super) struct Placed {
    pub row: Row,
    pub file: Option<usize>,
    pub head: bool,
    /// The comment this row is of.
    pub note: Option<usize>,
}

/// Several files' changes in one scroll, each under its own heading.
pub struct DiffView {
    message: String,
    pub(super) files: Vec<FileDiff>,
    /// Each file's own patch, or none at all where they could not be told apart.
    pub(super) patches: Vec<String>,
    folded: HashSet<usize>,
    pub(super) read: HashSet<usize>,
    pub(super) notes: Vec<Comment>,
    pub(super) cursor: Option<Cursor>,
    mode: Mode,
    wrap: bool,
    skip: usize,
    pub(super) top: usize,
    /// The row last jumped to, which near the end of the page is not at its top.
    pub(super) mark: Option<usize>,
    find: String,
    pub(super) laid: Vec<Placed>,
    /// What `laid` was laid for, and whether it has to be laid for that again.
    laid_for: Option<(usize, Theme)>,
    stale: bool,
    pub(super) room: usize,
}

impl DiffView {
    pub fn new(patch: &str, mode: Mode) -> Self {
        let files = parse(patch);
        let mut patches: Vec<String> = by_file(patch).into_iter().map(str::to_owned).collect();
        if patches.len() != files.len() {
            patches.clear();
        }
        let lines = |f: &FileDiff| f.hunks.iter().map(|h| h.lines.len()).sum::<usize>();
        let folded = (0..files.len())
            .filter(|&i| files.len() > OPEN_FILES || files.len() > 1 && lines(&files[i]) > OPEN_LINES)
            .collect();
        Self {
            message: message(patch).trim_end().to_owned(),
            files,
            patches,
            folded,
            read: HashSet::new(),
            notes: Vec::new(),
            cursor: None,
            mode,
            wrap: true,
            skip: 0,
            top: 0,
            mark: None,
            find: String::new(),
            laid: Vec::new(),
            laid_for: None,
            stale: false,
            room: 1,
        }
    }

    /// The same place read again: the folds, the choices and where the page was are kept.
    pub fn again(&mut self, patch: &str) {
        let mut new = Self::new(patch, self.mode);
        let was_folded = |file: &FileDiff| {
            let was = self.files.iter().position(|f| f.path == file.path);
            was.map(|i| self.folded.contains(&i))
        };
        for (i, file) in new.files.iter().enumerate() {
            match was_folded(file) {
                Some(true) => new.folded.insert(i),
                Some(false) => new.folded.remove(&i),
                None => false,
            };
        }
        (new.wrap, new.skip, new.room) = (self.wrap, self.skip, self.room);
        new.find = std::mem::take(&mut self.find);
        let at = self.place();
        if let Some((width, theme)) = self.laid_for {
            new.lay(width, &theme);
            new.return_to(at);
        }
        *self = new;
    }

    /// What was read before, and what has been said of it.
    pub fn told(&mut self, read: HashSet<usize>, notes: Vec<Comment>) {
        for &file in read.difference(&self.read) {
            self.folded.insert(file);
        }
        (self.read, self.notes) = (read, notes);
        self.stale = true;
    }

    pub fn patch_of(&self, file: usize) -> Option<&str> {
        self.patches.get(file).map(String::as_str)
    }

    pub fn files(&self) -> &[FileDiff] {
        &self.files
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.relay();
    }

    pub fn counts(&self) -> (usize, usize) {
        let files = self.files.iter();
        files.fold((0, 0), |(a, r), f| (a + f.added, r + f.removed))
    }

    pub fn scroll(&mut self, by: isize) {
        self.mark = None;
        self.to(self.top.saturating_add_signed(by));
    }

    pub(super) fn to(&mut self, row: usize) {
        self.top = row.min(self.laid.len().saturating_sub(self.room.max(1)));
    }

    fn relay(&mut self) {
        self.stale = true;
        self.mark = None;
    }

    pub(super) fn at(&self) -> usize {
        self.cursor_row().or(self.mark).unwrap_or(self.top)
    }

    pub(super) fn jump_to(&mut self, row: usize) {
        self.to(row);
        self.mark = Some(row.min(self.laid.len().saturating_sub(1)));
    }

    /// The file jumped to, or the one the top of the screen is in.
    pub fn current(&self) -> Option<usize> {
        let last = self.laid.len().min(self.at() + 1);
        self.laid[..last]
            .iter()
            .rev()
            .find_map(|p| p.file)
            .or_else(|| (!self.files.is_empty()).then_some(0))
    }

    /// Whichever folds are open, this opens them all, or closes them where none is closed.
    fn fold_all(&mut self) {
        let at = self.current();
        self.cursor = None;
        self.folded = match self.folded.is_empty() {
            true => (0..self.files.len()).collect(),
            false => HashSet::new(),
        };
        self.reveal(at);
    }

    fn fold(&mut self, file: usize) {
        if !self.folded.remove(&file) {
            self.folded.insert(file);
        }
        self.cursor = None;
        self.reveal(Some(file));
    }

    pub(super) fn unfold(&mut self, file: usize) {
        self.folded.remove(&file);
        self.stale = true;
    }

    /// Marks the file here as read and folds it, going on to the next, or takes the mark off.
    fn read(&mut self) -> Did {
        let Some(file) = self.current() else {
            return Did::Nothing;
        };
        self.cursor = None;
        let read = self.read.insert(file);
        match read {
            true => self.folded.insert(file),
            false => self.read.remove(&file) && self.folded.remove(&file),
        };
        let next = (file + 1..self.files.len()).find(|i| read && !self.read.contains(i));
        self.reveal(next.or(Some(file)));
        Did::Read(file, read)
    }

    /// Lays the page again and leaves `file`'s heading on it.
    fn reveal(&mut self, file: Option<usize>) {
        let Some((width, theme)) = self.laid_for else {
            return;
        };
        self.stale = true;
        self.lay(width, &theme);
        if let Some(at) = self.laid.iter().position(|p| p.head && p.file == file) {
            self.jump_to(at);
        }
    }

    fn jump(&mut self, forward: bool, wanted: impl Fn(&Placed) -> bool) {
        let from_cursor = self.cursor.is_some();
        let found = match forward {
            true => (self.at() + 1..self.laid.len()).find(|&i| wanted(&self.laid[i])),
            false => (0..self.at()).rev().find(|&i| wanted(&self.laid[i])),
        };
        if let Some(at) = found {
            self.cursor = None;
            self.jump_to(at);
            if from_cursor {
                self.point();
            }
        }
    }

    /// Finds `text` from the top of the page on, opening every fold, and says how many rows have it.
    pub fn find(&mut self, text: &str) -> usize {
        self.find = text.to_lowercase();
        if self.find.is_empty() {
            return 0;
        }
        if !self.folded.is_empty() {
            self.fold_all();
        }
        let find = self.find.clone();
        let has = |p: &Placed| p.row.line.to_string().to_lowercase().contains(&find);
        let count = self.laid.iter().filter(|p| has(p)).count();
        if self.laid.get(self.at()).is_some_and(|p| !has(p)) {
            self.jump(true, has);
        }
        count
    }

    pub fn find_next(&mut self, forward: bool) {
        let find = self.find.clone();
        if !find.is_empty() {
            self.jump(forward, |p| p.row.line.to_string().to_lowercase().contains(&find));
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Did {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Did::Nothing;
        }
        let page = self.room.saturating_sub(2).max(1) as isize;
        if let Some(did) = self.pick_key(key.code, page) {
            return did;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.scroll(1),
            KeyCode::Up | KeyCode::Char('k') => self.scroll(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll(page),
            KeyCode::PageUp => self.scroll(-page),
            KeyCode::Home | KeyCode::Char('g') => self.scroll(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.scroll(isize::MAX),
            KeyCode::Char('n') => self.jump(true, |p| p.row.hunk.is_some()),
            KeyCode::Char('p') => self.jump(false, |p| p.row.hunk.is_some()),
            KeyCode::Char(']') => self.jump(true, |p| p.head),
            KeyCode::Char('[') => self.jump(false, |p| p.head),
            KeyCode::Char('w') => {
                self.wrap = !self.wrap;
                self.skip = 0;
                self.relay();
            }
            KeyCode::Right | KeyCode::Char('l') if !self.wrap => {
                self.skip += NUDGE;
                self.relay();
            }
            KeyCode::Left | KeyCode::Char('h') if !self.wrap && self.skip > 0 => {
                self.skip -= NUDGE;
                self.relay();
            }
            KeyCode::Char('z') | KeyCode::Tab => {
                if let Some(at) = self.current() {
                    self.fold(at);
                }
            }
            KeyCode::Char('Z') => self.fold_all(),
            KeyCode::Char('t') => return self.read(),
            KeyCode::Char('s') => {
                self.set_mode(self.mode.flip());
                return Did::Mode(self.mode);
            }
            KeyCode::Enter | KeyCode::Char('o') => return self.open(),
            _ => return Did::Nothing,
        }
        Did::Moved
    }

    fn open(&self) -> Did {
        let Some(file) = self.current().and_then(|i| self.files.get(i)) else {
            return Did::Nothing;
        };
        let line = self.laid.iter().skip(self.at()).find_map(|p| p.row.at);
        Did::Open(file.path.clone(), line)
    }

    /// A press on a heading folds or opens the file under it.
    pub fn click(&mut self, row: u16) -> Did {
        let at = self.top + usize::from(row);
        match self.laid.get(at) {
            Some(Placed {
                head: true,
                file: Some(file),
                ..
            }) => {
                let file = *file;
                self.fold(file);
                Did::Moved
            }
            Some(Placed { note: Some(note), .. }) => Did::Edit(*note),
            Some(Placed { row, .. }) if row.cells.is_some() => {
                self.cursor = None;
                self.point_at(at);
                Did::Moved
            }
            _ => Did::Nothing,
        }
    }

    pub(super) fn lay(&mut self, width: usize, t: &Theme) {
        let now = (width, *t);
        if !self.stale && self.laid_for.as_ref() == Some(&now) {
            return;
        }
        let look = Look {
            mode: self.mode.at(width),
            fold: if self.wrap {
                Fold::Wrap
            } else {
                Fold::From(self.skip)
            },
        };
        let plain = |line: Line<'static>| Placed {
            row: Row {
                line,
                hunk: None,
                at: None,
                cells: None,
            },
            file: None,
            head: false,
            note: None,
        };
        self.laid.clear();
        for (i, line) in self.message.lines().enumerate() {
            let hue = if i == 0 { t.accent } else { t.dim };
            let runs = [Span::styled(line.to_owned(), Style::default().fg(hue))];
            let rows = flow(&runs, width, Fold::Wrap);
            self.laid
                .extend(rows.into_iter().map(|row| plain(Line::from(row))));
        }
        if !self.message.is_empty() {
            self.laid.push(plain(Line::default()));
        }
        for (i, file) in self.files.iter().enumerate() {
            let folded = self.folded.contains(&i);
            let mut head = plain(header(file, self.marked(i, false), width, t));
            head.file = Some(i);
            head.head = true;
            self.laid.push(head);
            if folded {
                continue;
            }
            let rows = lay(file, look, width, t);
            let rows = super::pick::beside(file, rows, &self.notes, width, t);
            self.laid.extend(rows.into_iter().map(|(row, note)| Placed {
                row,
                file: Some(i),
                head: false,
                note,
            }));
        }
        (self.laid_for, self.stale) = (Some(now), false);
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        self.room = area.height.into();
        self.lay(area.width.into(), t);
        self.to(self.top);
        let on = self.current();
        let hunk = self.hunk_here();
        let chosen = self.chosen_rows();
        let hit = Style::default().bg(t.accent).fg(t.on_accent);
        for ((y, placed), at) in (area.y..area.bottom())
            .zip(&self.laid[self.top..])
            .zip(self.top..)
        {
            let mut line = match (placed.head, placed.file) {
                (true, Some(i)) if on == Some(i) => {
                    header(&self.files[i], self.marked(i, true), area.width.into(), t)
                }
                _ => placed.row.line.clone(),
            };
            if !self.find.is_empty() {
                let said = line.to_string();
                let ranges = crate::syntax::found(&said, &self.find);
                line = Line::from(over(line.spans, &ranges, hit));
            }
            buf.set_line(area.x, y, &line, area.width);
            if placed.row.hunk.is_some() && hunk == placed.file.zip(placed.row.hunk) {
                let row = Rect { y, height: 1, ..area };
                buf.set_style(row, Style::default().fg(t.on_accent).bg(t.accent));
            }
            if chosen.contains(&at) {
                self.shade(Rect { y, height: 1, ..area }, buf, t);
            }
        }
    }

    fn marked(&self, file: usize, on: bool) -> Mark {
        let path = &self.files[file];
        Mark {
            folded: self.folded.contains(&file),
            on,
            read: self.read.contains(&file),
            comments: self.notes.iter().filter(|c| super::pick::is_of(path, c)).count(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::PHOSPHOR;

    fn patch(files: usize) -> String {
        (0..files)
            .map(|i| format!("diff --git a/f{i}.rs b/f{i}.rs\n--- a/f{i}.rs\n+++ b/f{i}.rs\n@@ -1,2 +1,2 @@\n one\n-two\n+three\n@@ -9 +9 @@\n-x\n+y\n"))
            .collect()
    }

    fn view(files: usize) -> DiffView {
        let mut view = DiffView::new(&patch(files), Mode::Split);
        draw(&mut view);
        view
    }

    fn draw(view: &mut DiffView) -> Vec<String> {
        let area = Rect::new(0, 0, 60, 4);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf, &PHOSPHOR);
        (0..4)
            .map(|y| {
                (0..60)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    fn press(view: &mut DiffView, keys: &str) -> Vec<String> {
        for c in keys.chars() {
            view.key(KeyEvent::from(KeyCode::Char(c)));
            draw(view);
        }
        draw(view)
    }

    #[test]
    fn keys_go_from_hunk_to_hunk_and_file_to_file() {
        let table = [
            ("n", "@@ -1,2 +1,2 @@"),
            ("nn", "@@ -9 +9 @@"),
            ("nnp", "@@ -1,2 +1,2 @@"),
            ("]", "f1.rs"),
            ("]]", "f2.rs"),
            ("]][", "f1.rs"),
        ];
        for (keys, top) in table {
            let rows = press(&mut view(4), keys);
            assert!(rows[0].contains(top), "{keys}: {rows:#?}");
        }
    }

    #[test]
    fn many_files_open_as_a_list_and_each_one_folds() {
        let mut many = view(8);
        assert!(draw(&mut many).iter().all(|row| row.starts_with(" ▸ f")));
        assert_eq!(many.click(1), Did::Moved);
        let rows = draw(&mut many);
        assert!(
            rows[0].starts_with(" ▾ f1.rs") && rows[1].contains("@@"),
            "{rows:#?}"
        );
        assert!(press(&mut many, "z")[1].starts_with(" ▸ f2.rs"));
    }

    #[test]
    fn a_match_is_brought_to_the_top_even_out_of_a_fold() {
        let mut many = view(8);
        assert_eq!(many.find("THREE"), 8);
        assert!(draw(&mut many)[0].ends_with("+ three"));
    }

    #[test]
    fn enter_opens_the_file_on_screen_at_its_line() {
        let mut view = view(3);
        press(&mut view, "]nn");
        assert_eq!(
            view.key(KeyEvent::from(KeyCode::Enter)),
            Did::Open("f1.rs".into(), Some(9))
        );
        assert_eq!(
            view.key(KeyEvent::from(KeyCode::Char('s'))),
            Did::Mode(Mode::Unified)
        );
    }
}
