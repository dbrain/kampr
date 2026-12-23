//! Mosaics kept by name on this desk, and the box they are opened from.

use crate::field::Field;
use crate::mosaic::{Arrange, Size};
use crate::popup;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub panes: Vec<String>,
    /// What each pane was called, for one that is not there to ask.
    pub names: Vec<String>,
    /// The panes of one tab, which its keeper lays out, rather than ones put side by side here.
    pub tab: bool,
    pub arrange: Arrange,
    pub sizes: Vec<Size>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
}

impl Layout {
    pub fn called(&self, pane: &str) -> Option<&str> {
        let at = self.panes.iter().position(|p| p == pane)?;
        self.names.get(at).map(String::as_str)
    }
}

pub struct Sheet {
    at: usize,
    step: Step,
}

enum Step {
    List,
    /// Writing a name: for what is on screen, or for the layout at an index.
    Name(Field, Option<usize>),
    /// `x` was pressed, and the same again deletes it.
    Sure,
}

pub enum Took {
    Stay,
    Close,
    Open(usize),
    Save(String),
    Rename(usize, String),
    Delete(usize),
}

/// A kept layout as the list shows it: its name, and what there is of it now.
pub struct Row {
    pub name: String,
    pub about: String,
}

const SAVE: &str = "Save what is on screen as…";

impl Sheet {
    pub fn new(kept: usize) -> Self {
        Self {
            at: usize::from(kept > 0),
            step: Step::List,
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Step::Name(field, _) = &mut self.step {
            field.insert_str(text);
        }
    }

    pub fn key(&mut self, key: KeyEvent, rows: &[Row]) -> Took {
        self.at = self.at.min(rows.len());
        if let Step::Name(field, renaming) = &mut self.step {
            let name = field.text().trim().to_string();
            match key.code {
                KeyCode::Esc => self.step = Step::List,
                KeyCode::Enter if name.is_empty() => {}
                KeyCode::Enter => {
                    let renaming = *renaming;
                    self.step = Step::List;
                    return match renaming {
                        Some(i) => Took::Rename(i, name),
                        None => Took::Save(name),
                    };
                }
                _ => {
                    field.key(key);
                }
            }
            return Took::Stay;
        }
        let sure = matches!(self.step, Step::Sure);
        self.step = Step::List;
        let kept = self.at.checked_sub(1);
        match (key.code, kept) {
            (KeyCode::Esc, _) if sure => {}
            (KeyCode::Esc | KeyCode::Char('q'), _) => return Took::Close,
            (KeyCode::Up | KeyCode::Char('k'), _) => self.at = self.at.checked_sub(1).unwrap_or(rows.len()),
            (KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab, _) => {
                self.at = (self.at + 1) % (rows.len() + 1)
            }
            (KeyCode::Enter, Some(i)) => return Took::Open(i),
            (KeyCode::Enter, None) => self.name("", None),
            (KeyCode::Char('s'), _) => self.name(kept.map_or("", |i| &rows[i].name), None),
            (KeyCode::Char('r'), Some(i)) => self.name(&rows[i].name, Some(i)),
            (KeyCode::Char('x'), Some(i)) if sure => {
                self.at = i;
                return Took::Delete(i);
            }
            (KeyCode::Char('x'), Some(_)) => self.step = Step::Sure,
            _ => {}
        }
        Took::Stay
    }

    pub fn choose(&mut self, i: usize) -> Took {
        self.at = i;
        match i.checked_sub(1) {
            Some(i) => Took::Open(i),
            None => {
                self.name("", None);
                Took::Stay
            }
        }
    }

    fn name(&mut self, from: &str, renaming: Option<usize>) {
        let mut field = Field::default();
        field.insert_str(from);
        self.step = Step::Name(field, renaming);
    }

    pub fn render(&self, rows: &[Row], area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        if let Step::Name(field, renaming) = &self.step {
            let taken = rows
                .iter()
                .enumerate()
                .any(|(i, row)| row.name == field.text().trim() && Some(i) != *renaming);
            let keys = match (renaming, taken) {
                (Some(_), true) => " another layout has that name · esc ",
                (Some(_), false) => " ↵ rename · esc ",
                (None, true) => " ↵ replaces the one of that name · esc ",
                (None, false) => " ↵ save · esc ",
            };
            let title = match renaming {
                Some(_) => "rename a layout",
                None => "save a layout",
            };
            let (popup, _) = popup::draw(
                title,
                keys,
                vec![popup::field("name", field, true, t)],
                0,
                area,
                buf,
                t,
            );
            return (popup, Vec::new());
        }
        let at = self.at.min(rows.len());
        let room = popup::inside(area).0;
        let mut lines = vec![line(SAVE, "", at == 0, room, t)];
        lines.extend(
            rows.iter()
                .enumerate()
                .map(|(i, row)| line(&row.name, &row.about, at == i + 1, room, t)),
        );
        let keys = match (&self.step, at) {
            (Step::Sure, _) => " x again deletes it · esc ",
            (_, 0) => " ↵ save · esc ",
            _ => " ↵ open · s save over · r rename · x delete · esc ",
        };
        let (popup, top) = popup::draw("layouts", keys, lines, at, area, buf, t);
        (popup, popup::rects(popup, top, rows.len() + 1))
    }
}

fn line(name: &str, about: &str, on: bool, room: usize, t: &Theme) -> Line<'static> {
    let mark = if on { " ▸ " } else { "   " };
    let left = room.saturating_sub(about.chars().count() + 5);
    let name: String = name.chars().take(left).collect();
    let style = match on {
        true => Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
        false => Style::default().fg(t.text),
    };
    let pad = left - name.chars().count();
    let line = Line::from(vec![
        Span::styled(format!("{mark}{name}"), style),
        Span::raw(" ".repeat(pad + 1)),
        Span::styled(format!("{about} "), Style::default().fg(t.mute)),
    ]);
    match on {
        true => line.style(Style::default().bg(t.accent_soft)),
        false => line,
    }
}
