//! A Claude with no terminal (docs/21 "Starting a conversation without a terminal"): a directory,
//! then a first prompt to start one or a stored conversation from that directory to resume.

use crate::field::Field;
use crate::popup::field;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Stored {
    pub id: String,
    pub cwd: Option<String>,
    pub title: Option<String>,
}

pub enum Went {
    Stay,
    Close,
    /// An op whose ack this modal is waiting on.
    Ask(Value),
    /// An op that ends the modal.
    Send(Value),
}

pub struct NewClaude {
    pub node: String,
    cwd: Field,
    prompt: Field,
    asked: bool,
    found: Option<Result<Vec<Stored>, String>>,
    at: Option<usize>,
}

impl NewClaude {
    pub fn new(node: &str) -> Self {
        Self {
            node: node.to_string(),
            cwd: Field::default(),
            prompt: Field::default(),
            asked: false,
            found: None,
            at: None,
        }
    }

    fn with_cwd(&self, mut op: Value) -> Value {
        let cwd = self.cwd.text().trim();
        if !cwd.is_empty() {
            op["cwd"] = json!(cwd);
        }
        op
    }

    pub fn found(&mut self, found: Result<Vec<Stored>, String>) {
        self.found = Some(found);
    }

    fn stored(&self) -> &[Stored] {
        match &self.found {
            Some(Ok(list)) => list,
            _ => &[],
        }
    }

    pub fn paste(&mut self, line: &str) {
        match (self.asked, self.at) {
            (false, _) => self.cwd.insert_str(line),
            (true, None) => self.prompt.insert_str(line),
            (true, Some(_)) => {}
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Went {
        if key.code == KeyCode::Esc {
            return Went::Close;
        }
        if !self.asked {
            match key.code {
                KeyCode::Enter => {
                    self.asked = true;
                    return Went::Ask(self.with_cwd(json!({ "op": "claude.resumable", "node": self.node })));
                }
                _ => {
                    self.cwd.key(key);
                }
            }
            return Went::Stay;
        }
        let count = self.stored().len();
        match (self.at, key.code) {
            (None, KeyCode::Down) if count > 0 => self.at = Some(0),
            (Some(i), KeyCode::Down) => self.at = Some((i + 1).min(count - 1)),
            (Some(0), KeyCode::Up) => self.at = None,
            (Some(i), KeyCode::Up) => self.at = Some(i - 1),
            (Some(i), KeyCode::Enter) => {
                return Went::Send(
                    json!({ "op": "claude.resume", "node": self.node, "id": self.stored()[i].id }),
                );
            }
            (None, KeyCode::Enter) => {
                let mut op = self.with_cwd(json!({ "op": "claude.create", "node": self.node }));
                let prompt = self.prompt.text().trim();
                if !prompt.is_empty() {
                    op["prompt"] = json!(prompt);
                }
                return Went::Send(op);
            }
            (None, _) => {
                self.prompt.key(key);
            }
            _ => {}
        }
        Went::Stay
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let dim = Style::default().fg(t.dim);
        let mut lines = vec![field("directory", &self.cwd, !self.asked, t)];
        let mut chosen = 0;
        if self.asked {
            chosen = 1;
            lines.push(field("first prompt", &self.prompt, self.at.is_none(), t));
            lines.push(Line::default());
            match &self.found {
                None => lines.push(Line::from(Span::styled(
                    " looking for conversations to resume…",
                    dim,
                ))),
                Some(Err(why)) => lines.push(Line::from(Span::styled(format!(" {why}"), dim))),
                Some(Ok(list)) if list.is_empty() => {
                    lines.push(Line::from(Span::styled(" no conversation here to resume", dim)))
                }
                Some(Ok(list)) => {
                    lines.push(Line::from(Span::styled(" or resume", dim)));
                    for (i, s) in list.iter().enumerate() {
                        let on = self.at == Some(i);
                        if on {
                            chosen = lines.len();
                        }
                        let style = match on {
                            true => Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                            false => Style::default().fg(t.text),
                        };
                        lines.push(Line::from(Span::styled(
                            format!(
                                " {} {}",
                                if on { "▸" } else { " " },
                                s.title.as_deref().unwrap_or(&s.id)
                            ),
                            style,
                        )));
                    }
                }
            }
        }
        let keys = match self.asked {
            false => " enter next · esc cancel ",
            true => " enter start · ↓ resume one · esc cancel ",
        };
        crate::popup::draw("Claude without a terminal", keys, lines, chosen, area, buf, t);
    }
}
