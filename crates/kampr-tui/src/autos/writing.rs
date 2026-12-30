//! A line typed for a rule: a value, a command or what to tell an agent.

use super::Chose;
use crate::field::Field;
use crate::popup;
use crate::resume::folded;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;

pub(super) struct Writing {
    title: String,
    hint: String,
    text: Field,
    /// Nothing typed is an answer.
    optional: bool,
}

impl Writing {
    pub fn new(title: &str, hint: String, text: &str) -> Self {
        Self {
            title: title.into(),
            hint,
            text: Field::from(text),
            optional: false,
        }
    }

    pub fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }

    pub fn text(&self) -> &str {
        self.text.text()
    }

    pub fn key(&mut self, key: KeyEvent) -> Chose<String> {
        match key.code {
            KeyCode::Esc => return Chose::Back,
            KeyCode::Enter => {
                let text = self.text.text().trim();
                if !text.is_empty() || self.optional {
                    return Chose::Took(text.into());
                }
            }
            _ => {
                self.text.key(key);
            }
        }
        Chose::Stay
    }

    pub fn paste(&mut self, text: &str) {
        self.text.insert_str(text);
    }

    /// `under` is what is made of the text so far.
    pub fn render(&self, under: &[String], area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        let room = popup::inside(area).0.saturating_sub(2);
        let mut lines = Vec::new();
        let mut caret = 0;
        for line in self
            .text
            .marked('▏')
            .split('\n')
            .flat_map(|line| folded(line, room))
        {
            if line.contains('▏') {
                caret = lines.len();
            }
            lines.push(Line::styled(format!(" {line}"), Style::default().fg(t.text)));
        }
        let mut say = |text: &str, tone| {
            let rows = crate::manage::wrap(text, room).into_iter();
            lines.extend(rows.map(|row| Line::styled(format!(" {row}"), Style::default().fg(tone))));
        };
        under.iter().for_each(|text| say(text, t.accent));
        say(&self.hint, t.mute);
        let (rect, _) = popup::draw(&self.title, " ↵ done · esc ", lines, caret, area, buf, t);
        (rect, Vec::new())
    }
}
