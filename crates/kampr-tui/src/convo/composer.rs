//! The reply box the conversation view never had.
//!
//! Without one, every key typed at a conversation fell straight through to the pane's PTY: it
//! worked, and there was no box, no echo and no send affordance to say so — and a single character
//! that happened to match a pending prompt's option key answered the prompt instead of being typed.
//! The Compose client has had `Composer.kt` since W8; this is the same contract for a keyboard.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use std::collections::HashMap;

use super::Worker;
use super::draft::laid;
use super::form::{Filled, Form};
use super::pictures::Pictures;
use crate::field::Field;
use crate::theme::Theme;

/// Tall enough for a paragraph, short enough that the transcript above it is still a transcript.
const MOST_ROWS: u16 = 6;

const HEAD_COLUMNS: usize = 32;

/// The drafts of a launched conversation's box, apart from its pane's: neither id holds a newline.
pub fn box_of(pane: &str, worker: Option<&str>) -> String {
    match worker {
        Some(id) => format!("{pane}\n{id}"),
        None => pane.to_string(),
    }
}

fn hint(worker: &Worker) -> String {
    let head = super::clip(&worker.head, HEAD_COLUMNS);
    match worker.running {
        true => format!(" {head} · type a message for it · enter sends · esc back to the pane"),
        false => format!(" {head} has finished and takes no messages · esc back to the pane"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// Not the composer's key. The caller decides what else may have it.
    Ignored,
    Changed,
    /// The draft, and the carriage return that follows it as its own message.
    Send(String),
    Answer(Answering, String),
    /// A form's last field taken: its values by name.
    Filled(Answering, serde_json::Value),
    /// Words that do not fit the field the box is collecting, and why. They stay in the box.
    Refused(String),
}

/// A question's option that is answered with words, which the box is collecting instead of a
/// reply to the pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answering {
    pub key: String,
    pub label: String,
    pub id: Option<String>,
    pub multi: bool,
    pub form: Option<Form>,
}

#[derive(Debug, Default)]
pub struct Composer {
    drafts: HashMap<String, Field>,
    answering: HashMap<String, Answering>,
    pub pictures: Pictures,
}

impl Composer {
    pub fn text(&self, pane: &str) -> &str {
        self.drafts.get(pane).map(Field::text).unwrap_or_default()
    }

    /// **Whether a bare keystroke still belongs to a pending prompt.** An empty box means the
    /// operator has not started writing, so `1` is the answer to the question on screen; once
    /// there is a draft, `1` is a character in it. This is the whole of the fix for a composer
    /// that used to swallow prompt keys and a prompt that used to swallow typed ones. A box
    /// collecting an answer's words is never idle, even before the first one.
    pub fn idle(&self, pane: &str) -> bool {
        self.text(pane).is_empty() && !self.answering.contains_key(pane)
    }

    pub fn answering(&self, pane: &str) -> Option<&Answering> {
        self.answering.get(pane)
    }

    /// Only ever opened on an empty box: an option's key reaches here only while the box is idle.
    pub fn answer_with(&mut self, pane: &str, answering: Answering) {
        self.answering.insert(pane.to_string(), answering);
    }

    /// Drops every answer whose question is no longer the one on screen, words and all.
    pub fn settle(&mut self, still: impl Fn(&str, &Answering) -> bool) {
        let gone: Vec<String> = self
            .answering
            .iter()
            .filter(|(pane, answering)| !still(pane, answering))
            .map(|(pane, _)| pane.clone())
            .collect();
        for pane in gone {
            self.answering.remove(&pane);
            self.drafts.remove(&pane);
        }
    }

    /// Words moved here from somewhere else, in front of whatever is already being written: they
    /// were typed first, and `input` would have appended this draft to them anyway.
    pub fn take(&mut self, pane: &str, text: &str) {
        let draft = self.drafts.entry(pane.to_string()).or_default();
        *draft = match draft.is_empty() {
            true => Field::from(text),
            false => Field::from(format!("{text} {}", draft.text()).as_str()),
        };
    }

    pub fn replace(&mut self, pane: &str, text: &str) {
        self.drafts.remove(pane);
        if !text.is_empty() {
            self.take(pane, text);
        }
    }

    pub fn insert(&mut self, pane: &str, text: &str) {
        let draft = self.drafts.entry(pane.to_string()).or_default();
        draft.insert_str(text);
    }

    /// A picture's label, at the caret and apart from the words either side of it.
    pub fn attach(&mut self, pane: &str, id: &str, name: &str) {
        let label = self.pictures.add(pane, id, name);
        let draft = self.drafts.entry(pane.to_string()).or_default();
        let apart = draft.before().ends_with(|c: char| !c.is_whitespace());
        let lead = if apart { " " } else { "" };
        self.insert(pane, &format!("{lead}{label} "));
    }

    pub fn detach(&mut self, pane: &str, label: &str) {
        if let Some(draft) = self.drafts.get_mut(pane)
            && let Some(at) = draft.text().find(label)
        {
            let end = at + label.len();
            let end = end + usize::from(draft.text()[end..].starts_with(' '));
            draft.cut(at, end);
        }
    }

    pub fn key(&mut self, pane: &str, key: KeyEvent) -> Typed {
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let labels = self.pictures.labels(pane);
        let draft = self.drafts.entry(pane.to_string()).or_default();
        match key.code {
            // Return sends and a modifier with it writes the second line, which is what every
            // agent CLI this targets does at its own prompt.
            KeyCode::Enter if alt || shift => {
                super::lists::new_line(draft);
                Typed::Changed
            }
            KeyCode::Enter => {
                let text = draft.text().trim_end().to_string();
                if let Some(form) = self.answering.get_mut(pane).and_then(|a| a.form.as_mut()) {
                    return match form.take(&text) {
                        Ok(Filled::Next) => {
                            self.drafts.remove(pane);
                            Typed::Changed
                        }
                        Ok(Filled::Done(values)) => {
                            self.drafts.remove(pane);
                            let answering = self.answering.remove(pane).expect("a form is answering");
                            Typed::Filled(answering, values)
                        }
                        Err(why) => Typed::Refused(why),
                    };
                }
                if text.is_empty() && self.answering.contains_key(pane) {
                    return Typed::Changed;
                }
                if text.is_empty() {
                    // Never synthesise a submit into an empty box: a bare Enter at a conversation
                    // is a keystroke the pane's own prompt may be waiting for, and #43 is that the
                    // node decides whether one follows.
                    return Typed::Ignored;
                }
                self.drafts.remove(pane);
                match self.answering.remove(pane) {
                    Some(answering) => Typed::Answer(answering, text),
                    None => Typed::Send(text),
                }
            }
            KeyCode::Char(c) if !ctrl => {
                draft.insert(c);
                Typed::Changed
            }
            KeyCode::Backspace => {
                draft.backspace(&labels);
                Typed::Changed
            }
            KeyCode::Delete => {
                draft.delete(&labels);
                Typed::Changed
            }
            KeyCode::Left => {
                draft.step(false, &labels);
                Typed::Changed
            }
            KeyCode::Right => {
                draft.step(true, &labels);
                Typed::Changed
            }
            KeyCode::Home => {
                draft.home();
                Typed::Changed
            }
            KeyCode::End => {
                draft.end();
                Typed::Changed
            }
            // An empty box has nothing to give up, so esc is the router's — it is how a mode is
            // left, and a composer that swallowed it would strand the operator in one.
            KeyCode::Esc if !draft.is_empty() || self.answering.contains_key(pane) => {
                self.drafts.remove(pane);
                self.answering.remove(pane);
                Typed::Changed
            }
            _ => Typed::Ignored,
        }
    }

    /// How many rows the box wants, given the width it will be drawn at.
    ///
    /// **None at all on a device that cannot write.** There is nothing to compose, and the row it
    /// would take is the one the chrome borrows to say `readonly` — two answers to the same
    /// question, one of them painted over the other.
    pub fn height(&self, pane: &str, width: u16, writes: bool, worker: Option<&Worker>) -> u16 {
        if !writes {
            return 0;
        }
        let Some(draft) = self.drafts.get(pane).filter(|draft| !draft.is_empty()) else {
            return 1;
        };
        let lead = Span::raw(self.lead(pane, width, worker)).width();
        let rows = laid(draft, true, lead, width as usize).rows.len();
        rows.min(MOST_ROWS as usize) as u16
    }

    /// Whose words these are, in front of the first row of them.
    fn lead(&self, pane: &str, width: u16, worker: Option<&Worker>) -> String {
        let whose = match (self.answering.get(pane), worker) {
            (Some(Answering { form: Some(form), .. }), _) => format!("{} · esc cancels ", form.hint()),
            (Some(a), _) => format!("{} · esc cancels ", a.label),
            (None, Some(worker)) => {
                let head = super::clip(&worker.head, HEAD_COLUMNS);
                match worker.running {
                    true => format!("{head} "),
                    false => format!("{head} has finished "),
                }
            }
            (None, None) => String::new(),
        };
        format!(" {}\u{203a} ", super::clip(&whose, width as usize / 2))
    }

    /// `caret` is whether the keys come here: one of several panes has them.
    pub fn render(
        &self,
        buf: &mut Buffer,
        area: Rect,
        pane: &str,
        theme: &Theme,
        caret: bool,
        worker: Option<&Worker>,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let answering = self.answering.get(pane);
        let bar = Style::default().bg(theme.bar);
        let Some(draft) = self.drafts.get(pane).filter(|draft| !draft.is_empty()) else {
            let hint = match answering {
                None if let Some(worker) = worker => hint(worker),
                Some(Answering { form: Some(form), .. }) => {
                    format!(" {} · enter takes it · esc cancels", form.hint())
                }
                Some(a) if a.multi => format!(
                    " {} · type the answer · enter sends it with the ticked ones · esc cancels",
                    a.label
                ),
                Some(a) => format!(" {} · type the answer · enter sends · esc cancels", a.label),
                None => " type a reply · enter sends · alt+enter for a new line".to_string(),
            };
            Paragraph::new(Line::from(Span::styled(hint, bar.fg(theme.mute))))
                .wrap(Wrap { trim: false })
                .style(bar)
                .render(area, buf);
            return;
        };
        let lead = self.lead(pane, area.width, worker);
        let laid = laid(draft, caret, Span::raw(&lead).width(), area.width as usize);
        let top = (laid.caret + 1).saturating_sub(area.height as usize);
        let rows = laid.rows.into_iter().enumerate().skip(top);
        let lines = rows.map(|(i, row)| {
            let words = Span::styled(row, bar.fg(theme.text));
            match i {
                0 => Line::from(vec![
                    Span::styled(lead.clone(), bar.fg(theme.accent).add_modifier(Modifier::BOLD)),
                    words,
                ]),
                _ => Line::from(words),
            }
        });
        Paragraph::new(lines.take(area.height as usize).collect::<Vec<_>>())
            .style(bar)
            .render(area, buf);
    }
}
