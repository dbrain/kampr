//! A list to choose one from by typing part of its name: a branch, or the agent a review goes to.

use crate::field::Field;
use crate::popup;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Branch,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Picked {
    Nothing,
    Shut,
    One(String),
    /// A name none of them has.
    New(String),
}

pub struct Picker {
    pub of: Of,
    title: String,
    choices: Vec<Choice>,
    filter: Field,
    at: usize,
    rects: Vec<Rect>,
    popup: Rect,
}

impl Picker {
    pub fn new(of: Of, title: impl Into<String>, choices: Vec<Choice>) -> Self {
        Self {
            of,
            title: title.into(),
            choices,
            filter: Field::default(),
            at: 0,
            rects: Vec::new(),
            popup: Rect::default(),
        }
    }

    fn found(&self) -> Vec<&Choice> {
        let wanted = self.filter.text().trim().to_lowercase();
        self.choices
            .iter()
            .filter(|c| {
                format!("{} {}", c.label, c.detail)
                    .to_lowercase()
                    .contains(&wanted)
            })
            .collect()
    }

    /// Only a branch can be made here, and only under a name that is not one already.
    fn new_name(&self) -> Option<String> {
        let name = self.filter.text().trim();
        let fresh = self.of == Of::Branch && !name.is_empty() && self.choices.iter().all(|c| c.id != name);
        fresh.then(|| name.to_owned())
    }

    fn count(&self) -> usize {
        self.found().len() + usize::from(self.new_name().is_some())
    }

    fn pick(&self, at: usize) -> Picked {
        match (self.found().get(at), self.new_name()) {
            (Some(choice), _) => Picked::One(choice.id.clone()),
            (None, Some(name)) if at == self.found().len() => Picked::New(name),
            _ => Picked::Nothing,
        }
    }

    pub fn paste(&mut self, line: &str) {
        self.filter.insert_str(line);
        self.at = 0;
    }

    pub fn key(&mut self, key: KeyEvent) -> Picked {
        match key.code {
            KeyCode::Esc => return Picked::Shut,
            KeyCode::Enter => return self.pick(self.at),
            KeyCode::Up => self.at = self.at.saturating_sub(1),
            KeyCode::Down => self.at = (self.at + 1).min(self.count().saturating_sub(1)),
            _ => {
                let was = self.filter.text().to_owned();
                self.filter.key(key);
                if self.filter.text() != was {
                    self.at = 0;
                }
            }
        }
        Picked::Nothing
    }

    pub fn wheel(&mut self, up: bool) {
        self.key(if up { KeyCode::Up } else { KeyCode::Down }.into());
    }

    pub fn click(&self, at: ratatui::layout::Position) -> Picked {
        match self.rects.iter().position(|rect| rect.contains(at)) {
            Some(row) => self.pick(row),
            None if self.popup.contains(at) => Picked::Nothing,
            None => Picked::Shut,
        }
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let mut lines = vec![popup::field("find", &self.filter, true, t)];
        let row = |i: usize, label: String, detail: String| {
            let on = i == self.at;
            let ground = Style::default().bg(if on { t.raise } else { t.surface });
            Line::from(vec![
                Span::styled(if on { "▌ " } else { "  " }, ground.fg(t.accent)),
                Span::styled(label, ground.fg(t.text)),
                Span::styled(format!("  {detail}"), ground.fg(t.mute)),
            ])
        };
        let found = self.found();
        for (i, choice) in found.iter().enumerate() {
            lines.push(row(i, choice.label.clone(), choice.detail.clone()));
        }
        if let Some(name) = self.new_name() {
            lines.push(row(found.len(), format!("make {name}"), "from here".into()));
        }
        if lines.len() == 1 {
            lines.push(Line::styled("  none is called that", Style::default().fg(t.mute)));
        }
        let count = lines.len();
        let (popup, top) = popup::draw(&self.title, "", lines, self.at + 1, area, buf, t);
        self.rects = popup::rects(popup, top, count).split_off(1);
        self.popup = popup;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(of: Of) -> Picker {
        let choice = |id: &str| Choice {
            id: id.into(),
            label: id.into(),
            detail: String::new(),
        };
        Picker::new(
            of,
            "t",
            vec![choice("main"), choice("fix/it"), choice("fix/that")],
        )
    }

    #[test]
    fn a_name_is_found_by_part_of_it_and_a_branch_nobody_has_can_be_made() {
        let one = |id: &str| Picked::One(id.into());
        for (of, typed, downs, want) in [
            (Of::Branch, "", 0, one("main")),
            (Of::Branch, "FIX", 1, one("fix/that")),
            (Of::Branch, "fix/it", 9, one("fix/it")),
            (Of::Branch, "fix", 2, Picked::New("fix".into())),
            (Of::Branch, "new", 0, Picked::New("new".into())),
            (Of::Agent, "new", 0, Picked::Nothing),
        ] {
            let mut picker = picker(of);
            picker.paste(typed);
            (0..downs).for_each(|_| picker.wheel(false));
            assert_eq!(picker.key(KeyCode::Enter.into()), want, "{typed}");
        }
    }
}
