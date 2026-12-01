//! A muffit session (docs/18): a directory and a first message, with or without muffit's own TUI in
//! front of it.

use crate::field::Field;
use crate::popup::{field, labelled};
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::{Value, json};

pub enum Went {
    Stay,
    Close,
    Send(Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Directory,
    Message,
    Terminal,
}

pub struct NewMuffit {
    node: String,
    cwd: Field,
    prompt: Field,
    terminal: bool,
    at: At,
}

impl NewMuffit {
    pub fn new(node: &str) -> Self {
        Self {
            node: node.to_string(),
            cwd: Field::default(),
            prompt: Field::default(),
            terminal: false,
            at: At::Directory,
        }
    }

    /// A TUI opens on nothing; a session in the background is only its first message.
    fn op(&self) -> Option<Value> {
        let prompt = self.prompt.text().trim();
        if prompt.is_empty() && !self.terminal {
            return None;
        }
        let mut op = json!({ "op": "muffit.create", "node": self.node });
        let cwd = self.cwd.text().trim();
        if !cwd.is_empty() {
            op["cwd"] = json!(cwd);
        }
        if !prompt.is_empty() {
            op["prompt"] = json!(prompt);
        }
        if self.terminal {
            op["terminal"] = json!(true);
        }
        Some(op)
    }

    fn step(&mut self, forward: bool) {
        self.at = match (self.at, forward) {
            (At::Directory, true) | (At::Terminal, false) => At::Message,
            (At::Message, true) | (At::Directory, false) => At::Terminal,
            (At::Terminal, true) | (At::Message, false) => At::Directory,
        };
    }

    pub fn key(&mut self, key: KeyEvent) -> Went {
        let words = match self.at {
            At::Directory => Some(&mut self.cwd),
            At::Message => Some(&mut self.prompt),
            At::Terminal => None,
        };
        match (key.code, words) {
            (KeyCode::Esc, _) => return Went::Close,
            (KeyCode::Tab | KeyCode::Down, _) => self.step(true),
            (KeyCode::BackTab | KeyCode::Up, _) => self.step(false),
            (KeyCode::Enter, _) if self.at == At::Directory => self.step(true),
            (KeyCode::Enter, _) => {
                if let Some(op) = self.op() {
                    return Went::Send(op);
                }
            }
            (KeyCode::Char(' '), None) => self.terminal = !self.terminal,
            (_, Some(words)) => {
                words.key(key);
            }
            _ => {}
        }
        Went::Stay
    }

    pub fn paste(&mut self, line: &str) {
        match self.at {
            At::Directory => self.cwd.insert_str(line),
            At::Message => self.prompt.insert_str(line),
            At::Terminal => {}
        }
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let terminal = match self.terminal {
            true => "[x] in a terminal running muffit",
            false => "[ ] in a terminal running muffit",
        };
        let caret = match self.at {
            At::Terminal => "▏",
            _ => "",
        };
        let lines = vec![
            field("directory", &self.cwd, self.at == At::Directory, t),
            field("first message", &self.prompt, self.at == At::Message, t),
            labelled("", format!("{terminal}{caret}"), t),
        ];
        let keys = match (self.at, self.op().is_some()) {
            (At::Terminal, true) => " space switch · enter start · esc cancel ",
            (At::Terminal, false) => " space switch · needs a message without it · esc cancel ",
            (_, true) => " tab next · enter start · esc cancel ",
            (_, false) => " tab next · needs a message or a terminal · esc cancel ",
        };
        let at = match self.at {
            At::Directory => 0,
            At::Message => 1,
            At::Terminal => 2,
        };
        crate::popup::draw("muffit session", keys, lines, at, area, buf, t);
    }
}
