//! One of many, found by typing part of it.

use super::Chose;
use crate::field::Field;
use crate::popup;
use crate::pulls::{clean, cut};
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

pub(crate) struct Choice<T> {
    pub label: String,
    pub note: String,
    pub to: T,
}

impl<T> Choice<T> {
    pub fn new(label: &str, note: &str, to: T) -> Self {
        Self {
            label: clean(label),
            note: clean(note),
            to,
        }
    }
}

pub(crate) struct Chooser<T> {
    title: String,
    rows: Vec<Choice<T>>,
    /// Said where there is nothing to choose.
    none: &'static str,
    find: Field,
    at: usize,
}

impl<T: Clone + PartialEq> Chooser<T> {
    pub fn new(title: &str, none: &'static str, rows: Vec<Choice<T>>) -> Self {
        Self {
            title: title.into(),
            rows,
            none,
            find: Field::default(),
            at: 0,
        }
    }

    pub fn on(self, now: &T) -> Self {
        let at = self.rows.iter().position(|row| row.to == *now);
        Self {
            at: at.unwrap_or_default(),
            ..self
        }
    }

    fn found(&self) -> Vec<&Choice<T>> {
        let wanted = self.find.text().to_lowercase();
        let has = |row: &&Choice<T>| {
            let said = format!("{} {}", row.label, row.note).to_lowercase();
            wanted.split_whitespace().all(|word| said.contains(word))
        };
        self.rows.iter().filter(has).collect()
    }

    pub fn key(&mut self, key: KeyEvent) -> Chose<T> {
        let last = self.found().len().saturating_sub(1);
        match key.code {
            KeyCode::Esc => return Chose::Back,
            KeyCode::Enter => return self.choose(self.at),
            KeyCode::Up => self.at = self.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => self.at = (self.at + 1).min(last),
            _ => {
                let before = self.find.text().to_string();
                self.find.key(key);
                if self.find.text() != before {
                    self.at = 0;
                }
            }
        }
        Chose::Stay
    }

    pub fn choose(&self, i: usize) -> Chose<T> {
        self.found()
            .get(i)
            .map_or(Chose::Stay, |row| Chose::Took(row.to.clone()))
    }

    pub fn paste(&mut self, text: &str) {
        self.find.insert_str(text);
        self.at = 0;
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        let room = popup::inside(area).0.saturating_sub(4);
        let mut lines = vec![popup::field("Find", &self.find, true, t), Line::default()];
        let first = lines.len();
        let found = self.found();
        for (i, row) in found.iter().enumerate() {
            let on = i == self.at;
            let ground = Style::default().bg(if on { t.accent_soft } else { t.surface });
            let label = cut(&row.label, room);
            let left = room.saturating_sub(Span::raw(label.as_str()).width() + 2);
            lines.push(Line::from(vec![
                Span::styled(if on { " ▸ " } else { "   " }, ground.fg(t.accent_hi)),
                Span::styled(label, ground.fg(t.text)),
                Span::styled(format!("  {}", cut(&row.note, left)), ground.fg(t.mute)),
            ]));
        }
        if found.is_empty() {
            let said = match self.rows.is_empty() {
                true => self.none,
                false => "nothing like that",
            };
            lines.push(Line::styled(format!(" {said}"), Style::default().fg(t.mute)));
        }
        let count = found.len();
        let (rect, top) = popup::draw(
            &self.title,
            " ↵ choose · esc ",
            lines,
            first + self.at,
            area,
            buf,
            t,
        );
        let rows = (first..first + count).map(|line| line..line + 1).collect();
        (rect, popup::blocks(rect, top, rows))
    }
}
