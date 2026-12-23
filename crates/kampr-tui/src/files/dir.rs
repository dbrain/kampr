use super::Ways;
use super::wire::{Entry, Listing, Match, Names, join, size};
use crate::field::Field;
use crate::sidebar::{ago, elide};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::time::{Duration, Instant};

/// How long the filter stands still before the node is asked what is below.
const SETTLED: Duration = Duration::from_millis(250);
/// Fewer letters than this match most of a disk.
const NAMED: usize = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Name,
    Size,
    Time,
}

impl Sort {
    pub fn next(self) -> Self {
        match self {
            Self::Name => Self::Size,
            Self::Size => Self::Time,
            Self::Time => Self::Name,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Name => "by name",
            Self::Size => "largest first",
            Self::Time => "newest first",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Dir(String),
    File(String),
}

impl Pick {
    pub fn path(&self) -> &str {
        match self {
            Self::Dir(path) | Self::File(path) => path,
        }
    }
}

enum Row<'a> {
    Up(&'a str),
    Entry(&'a Entry),
    Below(&'a str),
    /// A name below, and how it reads from here.
    Match(&'a Match, &'a str),
}

pub struct DirView {
    pub listing: Listing,
    pub filter: Field,
    pub typing: bool,
    at: usize,
    top: usize,
    /// The query the names below were asked for, and what came of it.
    below: Option<(String, Option<Result<Names, String>>)>,
    touched: Option<Instant>,
}

impl DirView {
    pub fn new(listing: Listing, on: Option<&str>, ways: &Ways) -> Self {
        let mut view = Self {
            listing,
            filter: Field::default(),
            typing: false,
            at: 0,
            top: 0,
            below: None,
            touched: None,
        };
        let named = |row: &Row<'_>| matches!(row, Row::Entry(e) if Some(e.name.as_str()) == on);
        view.at = view.rows(ways).iter().position(named).unwrap_or(0);
        view
    }

    /// A filter that begins with a dot is looking for what is hidden.
    fn shown(&self, ways: &Ways) -> Vec<&Entry> {
        let filter = self.filter.text().trim().to_lowercase();
        let hidden = ways.hidden || filter.starts_with('.');
        let entries = self.listing.entries.iter();
        let mut out: Vec<&Entry> = entries
            .filter(|e| hidden || !e.name.starts_with('.'))
            .filter(|e| filter.is_empty() || e.name.to_lowercase().contains(&filter))
            .collect();
        match ways.sort {
            Sort::Name => {}
            Sort::Size => out.sort_by_key(|e| (!e.is_dir(), Reverse(e.bytes))),
            Sort::Time => out.sort_by_key(|e| (!e.is_dir(), Reverse(e.mtime))),
        }
        out
    }

    fn rows(&self, ways: &Ways) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        if let Some(up) = self.listing.parent.as_deref().filter(|_| self.filter.is_empty()) {
            rows.push(Row::Up(up));
        }
        rows.extend(self.shown(ways).into_iter().map(Row::Entry));
        match self.below.as_ref().filter(|_| !self.filter.is_empty()) {
            None => {}
            Some((_, None)) => rows.push(Row::Below("looking below…")),
            Some((_, Some(Err(why)))) => rows.push(Row::Below(why)),
            Some((_, Some(Ok(names)))) => {
                // What is directly in this folder is already listed above.
                let deeper: Vec<&Match> = names
                    .matches
                    .iter()
                    .filter(|m| self.below_here(&m.path).contains('/'))
                    .collect();
                rows.push(Row::Below(match (deeper.is_empty(), names.truncated) {
                    (true, _) => "nothing else below is called that",
                    (false, true) => "below this folder · the closest of many",
                    (false, false) => "below this folder",
                }));
                rows.extend(
                    deeper
                        .into_iter()
                        .map(|m| Row::Match(m, self.below_here(&m.path))),
                );
            }
        }
        rows
    }

    fn below_here<'a>(&self, path: &'a str) -> &'a str {
        path.strip_prefix(self.listing.path.trim_end_matches('/'))
            .map_or(path, |rest| rest.trim_start_matches('/'))
    }

    pub fn step(&mut self, by: isize, ways: &Ways) {
        let rows = self.rows(ways);
        let last = rows.len().saturating_sub(1);
        let mut at = self.cursor(&rows).saturating_add_signed(by).min(last);
        if matches!(rows.get(at), Some(Row::Below(_))) {
            at = match by < 0 {
                true => at.saturating_sub(1),
                false => (at + 1).min(last),
            };
        }
        self.at = at;
    }

    /// The row the cursor is on, or the next where that is only a heading.
    fn cursor(&self, rows: &[Row<'_>]) -> usize {
        let heading = matches!(rows.get(self.at), Some(Row::Below(_))) && self.at + 1 < rows.len();
        self.at + usize::from(heading)
    }

    pub fn picked(&self, ways: &Ways) -> Option<Pick> {
        let here = |name: &str| join(&self.listing.path, name);
        let rows = self.rows(ways);
        match rows.get(self.cursor(&rows))? {
            Row::Up(path) => Some(Pick::Dir((*path).to_owned())),
            Row::Entry(e) if e.is_dir() => Some(Pick::Dir(here(&e.name))),
            Row::Entry(e) => Some(Pick::File(here(&e.name))),
            Row::Match(m, _) if m.dir => Some(Pick::Dir(here(&m.path))),
            Row::Match(m, _) => Some(Pick::File(here(&m.path))),
            Row::Below(_) => None,
        }
    }

    pub fn pick_at(&mut self, row: u16, ways: &Ways) -> Option<Pick> {
        let at = self.top + usize::from(row);
        if at >= self.rows(ways).len() {
            return None;
        }
        self.at = at;
        self.picked(ways)
    }

    pub fn filtered(&mut self) {
        self.at = 0;
        self.top = 0;
        self.touched = Some(Instant::now());
    }

    pub fn clear(&mut self) {
        self.filter.clear();
        self.typing = false;
        self.below = None;
        self.touched = None;
        self.at = 0;
    }

    /// The query to ask the node about, once the typing has stopped.
    pub fn due(&mut self) -> Option<String> {
        self.touched.filter(|at| at.elapsed() >= SETTLED)?;
        self.touched = None;
        let query = self.filter.text().trim().to_owned();
        if query.chars().count() < NAMED {
            self.below = None;
            return None;
        }
        self.below = Some((query.clone(), None));
        Some(query)
    }

    pub fn named(&mut self, query: &str, names: Result<Names, String>) {
        if let Some((asked, answer)) = self.below.as_mut()
            && asked == query
        {
            *answer = Some(names);
        }
    }

    pub fn said(&self, ways: &Ways) -> String {
        let shown = self.shown(ways).len();
        let hidden = self
            .listing
            .entries
            .iter()
            .filter(|e| e.name.starts_with('.'))
            .count();
        let mut said = match shown {
            1 => "1 item".to_owned(),
            n => format!("{n} items"),
        };
        if !ways.hidden && hidden > 0 && self.filter.is_empty() {
            said.push_str(&format!(" · {hidden} hidden"));
        }
        if ways.sort != Sort::Name {
            said.push_str(&format!(" · {}", ways.sort.word()));
        }
        if self.listing.truncated {
            said.push_str(&format!(
                " · only the first {} are here",
                self.listing.entries.len()
            ));
        }
        said
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, ways: &Ways, now: i64, t: &Theme) {
        let room = usize::from(area.height);
        let rows = self.rows(ways);
        let (count, at) = (rows.len(), self.cursor(&rows));
        self.at = at.min(count.saturating_sub(1));
        self.top = crate::popup::shown(self.top.min(count.saturating_sub(room)), self.at, room.max(1)).start;
        let rows = self.rows(ways);
        if rows.iter().all(|row| matches!(row, Row::Up(_))) {
            let y = area.y + rows.len() as u16;
            let said = match self.filter.is_empty() {
                true => "   nothing here",
                false => "   nothing here is called that",
            };
            if y < area.bottom() {
                buf.set_line(
                    area.x,
                    y,
                    &Line::styled(said, Style::default().fg(t.mute)),
                    area.width,
                );
            }
        }
        for (i, y) in (self.top..rows.len()).zip(area.y..area.bottom()) {
            let on = i == self.at;
            let ground = Style::default().bg(if on { t.raise } else { t.bg });
            let line = draw_row(&rows[i], on, usize::from(area.width), now, ground, t);
            buf.set_style(Rect { y, height: 1, ..area }, ground);
            buf.set_line(area.x, y, &line, area.width);
        }
    }
}

pub fn git_hue(letter: &str, t: &Theme) -> ratatui::style::Color {
    match letter {
        "A" | "?" => t.done,
        "D" | "U" => t.blocked,
        _ => t.accent,
    }
}

fn draw_row(row: &Row<'_>, on: bool, width: usize, now: i64, ground: Style, t: &Theme) -> Line<'static> {
    let caret = Span::styled(if on { "▌" } else { " " }, ground.fg(t.accent));
    let dir = |name: String| Span::styled(name, ground.fg(t.accent_hi).add_modifier(Modifier::BOLD));
    match row {
        Row::Up(_) => Line::from(vec![caret, Span::raw("  "), dir("../".into())]),
        Row::Below(said) => Line::styled(format!(" ── {said}"), Style::default().fg(t.mute)),
        Row::Match(m, name) => {
            let name = elide(name, width.saturating_sub(5));
            let name = match m.dir {
                true => dir(format!("{name}/")),
                false => Span::styled(name, ground.fg(t.text)),
            };
            Line::from(vec![caret, Span::raw("  "), name])
        }
        Row::Entry(e) => {
            // Narrow, the name matters more than when.
            let times = width >= 60;
            let tail = format!(
                "{:>9}{}",
                e.bytes.filter(|_| !e.is_dir()).map(size).unwrap_or_default(),
                match times {
                    true => format!("  {:>9}", e.mtime.map(|at| ago(at, now)).unwrap_or_default()),
                    false => String::new(),
                }
            );
            let room = width.saturating_sub(tail.len() + 6);
            let mut name = elide(&e.name, room);
            if e.is_dir() {
                name.push('/');
            }
            let link = if e.kind == "link" { " ↗" } else { "" };
            let used = Span::raw(name.as_str()).width() + Span::raw(link).width();
            let letter = e.git.clone().unwrap_or_default();
            Line::from(vec![
                caret,
                Span::styled(format!("{letter:<2}"), ground.fg(git_hue(&letter, t))),
                match e.is_dir() {
                    true => dir(name),
                    false => Span::styled(name, ground.fg(t.text)),
                },
                Span::styled(link, ground.fg(t.mute)),
                Span::styled(" ".repeat(width.saturating_sub(used + tail.len() + 4)), ground),
                Span::styled(tail, ground.fg(t.dim)),
            ])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: &str, bytes: u64, mtime: i64) -> Entry {
        Entry {
            name: name.into(),
            kind: kind.into(),
            bytes: Some(bytes),
            mtime: Some(mtime),
            ..Entry::default()
        }
    }

    fn view() -> DirView {
        let listing = Listing {
            path: "/w".into(),
            parent: Some("/".into()),
            entries: vec![
                entry("src", "dir", 0, 5),
                entry(".env", "file", 3, 1),
                entry("a.rs", "file", 10, 9),
                entry("B.rs", "file", 90, 2),
            ],
            ..Listing::default()
        };
        DirView::new(listing, None, &Ways::default())
    }

    #[test]
    fn what_is_listed_follows_the_filter_the_hidden_toggle_and_the_order() {
        let table: &[(&str, bool, Sort, &[&str])] = &[
            ("", false, Sort::Name, &["src", "a.rs", "B.rs"]),
            ("", true, Sort::Name, &["src", ".env", "a.rs", "B.rs"]),
            ("", false, Sort::Size, &["src", "B.rs", "a.rs"]),
            ("", false, Sort::Time, &["src", "a.rs", "B.rs"]),
            ("b", false, Sort::Name, &["B.rs"]),
            (".e", false, Sort::Name, &[".env"]),
            ("env", false, Sort::Name, &[]),
        ];
        for (filter, hidden, sort, names) in table {
            let mut view = view();
            view.filter.insert_str(filter);
            let ways = Ways {
                hidden: *hidden,
                sort: *sort,
                ..Ways::default()
            };
            let got: Vec<&str> = view.shown(&ways).iter().map(|e| e.name.as_str()).collect();
            assert_eq!(got, *names, "{filter:?} {hidden} {sort:?}");
        }
    }

    #[test]
    fn names_below_follow_what_is_here_and_the_cursor_steps_over_their_heading() {
        let ways = Ways::default();
        let mut view = view();
        view.filter.insert_str("a.rs");
        view.touched = Some(Instant::now() - SETTLED);
        assert_eq!(view.due().as_deref(), Some("a.rs"));
        assert_eq!(view.due(), None);
        let names = |paths: &[&str]| Names {
            matches: paths
                .iter()
                .map(|p| Match {
                    path: (*p).into(),
                    dir: false,
                })
                .collect(),
            truncated: false,
        };
        view.named("a.r", Ok(names(&["late/a.rs"])));
        view.named("a.rs", Ok(names(&["/w/a.rs", "/w/src/a.rs"])));
        assert_eq!(view.picked(&ways), Some(Pick::File("/w/a.rs".into())));
        view.step(1, &ways);
        assert_eq!(view.picked(&ways), Some(Pick::File("/w/src/a.rs".into())));
        view.step(-1, &ways);
        assert_eq!(view.picked(&ways), Some(Pick::File("/w/a.rs".into())));
    }
}
