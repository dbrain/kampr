//! The box a commit, a pull request or a comment is written in.

use crate::field::Field;
use crate::review::Comment;
use crate::syntax::{Fold, flow};
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    Commit {
        amend: bool,
    },
    Pr {
        draft: bool,
    },
    Comment(Comment),
    Edit(usize),
    Note,
    /// What follows what is picked of a pull request.
    PullNote,
}

pub struct Form {
    pub about: About,
    pub title: String,
    fields: Vec<(&'static str, Field)>,
    at: usize,
    /// Handed to the node, and waiting to hear.
    pub sending: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Keyed {
    Written,
    Shut,
    Done,
    Amend,
}

impl Form {
    pub fn new(about: About, title: impl Into<String>, fields: Vec<(&'static str, String)>) -> Self {
        let fields = fields
            .into_iter()
            .map(|(label, text)| (label, Field::from(text.as_str())))
            .collect();
        Self {
            about,
            title: title.into(),
            fields,
            at: 0,
            sending: false,
        }
    }

    pub fn text(&self, field: usize) -> String {
        self.fields[field].1.text().trim().to_owned()
    }

    pub fn fill(&mut self, field: usize, text: &str) {
        self.fields[field].1 = Field::from(text);
    }

    /// Only the last field is more than one line.
    fn long(&self) -> bool {
        self.at + 1 == self.fields.len()
    }

    pub fn paste(&mut self, data: &str) {
        let text = data.replace("\r\n", "\n").replace('\r', "\n");
        let text = match self.long() {
            true => text,
            false => text.split_whitespace().collect::<Vec<_>>().join(" "),
        };
        self.fields[self.at].1.insert_str(&text);
    }

    pub fn key(&mut self, key: KeyEvent) -> Keyed {
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let long = self.long();
        match (key.code, &mut self.about) {
            (KeyCode::Esc, _) => return Keyed::Shut,
            _ if self.sending => {}
            (KeyCode::Enter, _) if alt || shift => {
                if long {
                    self.fields[self.at].1.insert('\n');
                }
            }
            (KeyCode::Char('j'), _) if ctrl && long => self.fields[self.at].1.insert('\n'),
            (KeyCode::Enter, _) => return Keyed::Done,
            (KeyCode::Char('a'), About::Commit { amend }) if alt => {
                *amend = !*amend;
                return Keyed::Amend;
            }
            (KeyCode::Char('d'), About::Pr { draft }) if alt => *draft = !*draft,
            (KeyCode::Tab, _) => self.at = (self.at + 1) % self.fields.len(),
            (KeyCode::BackTab, _) => self.at = (self.at + self.fields.len() - 1) % self.fields.len(),
            (KeyCode::Up, _) if !self.fields[self.at].1.vertical(false) => {
                self.at = self.at.saturating_sub(1);
            }
            (KeyCode::Down, _) if !self.fields[self.at].1.vertical(true) => {
                self.at = (self.at + 1).min(self.fields.len() - 1);
            }
            (KeyCode::Up | KeyCode::Down, _) => {}
            _ => {
                self.fields[self.at].1.key(key);
            }
        }
        Keyed::Written
    }

    pub fn hints(&self) -> Vec<(&'static str, &'static str, KeyEvent)> {
        let alt = |code| KeyEvent::new(code, KeyModifiers::ALT);
        let done = match self.about {
            About::Commit { amend: false } => "commit",
            About::Commit { amend: true } => "amend",
            About::Pr { .. } => "open it",
            _ => "keep",
        };
        let mut hints = vec![
            ("enter", done, KeyCode::Enter.into()),
            ("alt+enter", "new line", alt(KeyCode::Enter)),
        ];
        match self.about {
            About::Commit { .. } => hints.push(("alt+a", "amend the last", alt(KeyCode::Char('a')))),
            About::Pr { .. } => hints.extend([
                ("tab", "title or body", KeyCode::Tab.into()),
                ("alt+d", "draft", alt(KeyCode::Char('d'))),
            ]),
            _ => {}
        }
        hints.push(("esc", "close", KeyCode::Esc.into()));
        hints
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let (width, _) = crate::popup::inside(area);
        let mut lines = Vec::new();
        let mut caret = 0;
        if let About::Comment(comment) = &self.about {
            let quoted = comment.text.lines().take(QUOTED).map(|line| {
                let run = Span::styled(format!(" {line}"), Style::default().fg(t.dim));
                Line::from(flow(&[run], width, Fold::From(0)).remove(0))
            });
            lines.extend(quoted);
            if comment.text.lines().count() > QUOTED {
                lines.push(Line::styled(" …", Style::default().fg(t.mute)));
            }
            lines.push(Line::default());
        }
        for (i, (label, field)) in self.fields.iter().enumerate() {
            let on = i == self.at;
            if !label.is_empty() {
                let hue = if on { t.accent } else { t.mute };
                lines.push(Line::styled(format!(" {label}"), Style::default().fg(hue)));
            }
            let text = match on {
                true => field.marked('▏'),
                false => field.text().to_owned(),
            };
            for line in text.split('\n') {
                let run = Span::styled(line.to_owned(), Style::default().fg(t.text));
                for row in flow(&[run], width.saturating_sub(2), Fold::Words) {
                    let row = Line::from([vec![Span::raw(" ")], row].concat());
                    if on && row.to_string().contains('▏') {
                        caret = lines.len();
                    }
                    lines.push(row);
                }
            }
            lines.push(Line::default());
        }
        let on = |set: bool, word: &str| match set {
            true => Line::styled(format!(" ☑ {word}"), Style::default().fg(t.accent)),
            false => Line::styled(format!(" ☐ {word}"), Style::default().fg(t.mute)),
        };
        match self.about {
            About::Commit { amend } => lines.push(on(amend, "amend the last commit")),
            About::Pr { draft } => lines.push(on(draft, "a draft")),
            _ => {
                lines.pop();
            }
        }
        let title = match self.sending {
            true => format!("{} · on its way…", self.title),
            false => self.title.clone(),
        };
        crate::popup::draw(&title, "", lines, caret, area, buf, t);
    }
}

/// How many of the lines a comment is about are shown over it.
const QUOTED: usize = 6;

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(form: &mut Form, text: &str) {
        for c in text.chars() {
            form.key(KeyCode::Char(c).into());
        }
    }

    #[test]
    fn enter_is_done_and_a_modified_one_is_a_new_line_in_the_body_only() {
        let about = About::Pr { draft: false };
        let mut form = Form::new(
            about,
            "t",
            vec![("title", String::new()), ("body", String::new())],
        );
        let newline = KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT);
        typed(&mut form, "one");
        form.key(newline);
        form.key(KeyCode::Tab.into());
        typed(&mut form, "a");
        form.key(newline);
        typed(&mut form, "b");
        form.key(KeyCode::Up.into());
        typed(&mut form, "x");
        form.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT));
        assert_eq!((form.text(0).as_str(), form.text(1).as_str()), ("one", "ax\nb"));
        assert_eq!(form.about, About::Pr { draft: true });
        form.key(KeyCode::Up.into());
        typed(&mut form, "!");
        assert_eq!(form.text(0), "one!");
        assert_eq!(form.key(KeyCode::Enter.into()), Keyed::Done);
    }

    #[test]
    fn nothing_is_written_while_it_is_on_its_way() {
        let mut form = Form::new(About::Commit { amend: false }, "t", vec![("", "m".into())]);
        form.sending = true;
        typed(&mut form, "x");
        assert_eq!(form.key(KeyCode::Enter.into()), Keyed::Written);
        assert_eq!(form.text(0), "m");
        assert_eq!(form.key(KeyCode::Esc.into()), Keyed::Shut);
    }
}
