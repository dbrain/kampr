//! What a rule does being written, one question at a time.

use super::chooser::{Choice, Chooser};
use super::writing::Writing;
use super::{Around, Chose, Place};
use crate::theme::Theme;
use crossterm::event::KeyEvent;
use kampr_client::{AutoAct, argv};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::json;

enum Step {
    Machine(Chooser<String>),
    Command(Writing),
    Folder(Writing),
    Pane(Chooser<String>),
    Say(Writing),
}

pub(super) struct Doing {
    act: AutoAct,
    step: Step,
    /// The fields it can be filled in with.
    filled: String,
}

fn places(title: &str, none: &'static str, all: &[Place], now: &str) -> Chooser<String> {
    let rows = all.iter().map(|p| Choice::new(&p.name, &p.note, p.id.clone()));
    Chooser::new(title, none, rows.collect()).on(&now.to_string())
}

impl Doing {
    /// `None` where there is nothing to ask about it.
    pub fn new(act: AutoAct, around: &Around, filled: String) -> Option<Self> {
        let step = match act.act.as_str() {
            "run" => Step::Machine(places(
                "On which machine",
                "no machine is in this herd",
                &around.machines,
                act.text("node"),
            )),
            "prompt" => Step::Pane(places(
                "Which agent",
                "no agent is open",
                &around.agents,
                act.text("pane"),
            )),
            _ => return None,
        };
        Some(Self { act, step, filled })
    }

    pub fn key(&mut self, key: KeyEvent) -> Chose<AutoAct> {
        let chose = match &mut self.step {
            Step::Machine(chooser) | Step::Pane(chooser) => chooser.key(key),
            Step::Command(writing) | Step::Folder(writing) | Step::Say(writing) => writing.key(key),
        };
        self.chose(chose)
    }

    pub fn choose(&mut self, i: usize) -> Chose<AutoAct> {
        let chose = match &self.step {
            Step::Machine(chooser) | Step::Pane(chooser) => chooser.choose(i),
            _ => Chose::Stay,
        };
        self.chose(chose)
    }

    fn chose(&mut self, chose: Chose<String>) -> Chose<AutoAct> {
        let text = match chose {
            Chose::Took(text) => text,
            Chose::Stay => return Chose::Stay,
            Chose::Back => return Chose::Back,
        };
        match self.step {
            Step::Machine(_) => {
                self.act.set("node", text);
                let hint = format!("no shell reads it: quotes keep words together. {}", self.filled);
                let line = argv::join(&self.act.args());
                self.step = Step::Command(Writing::new("Run which command", hint, &line));
            }
            Step::Command(_) => {
                self.act.set("args", json!(argv::split(&text)));
                let hint = "nothing typed is the home directory".to_string();
                let folder = Writing::new("In which folder", hint, self.act.text("cwd"));
                self.step = Step::Folder(folder.optional());
            }
            Step::Folder(_) => {
                match text.is_empty() {
                    true => drop(self.act.with.remove("cwd")),
                    false => self.act.set("cwd", text),
                }
                return Chose::Took(self.act.clone());
            }
            Step::Pane(_) => {
                self.act.set("pane", text);
                self.step = Step::Say(Writing::new(
                    "Tell it what",
                    self.filled.clone(),
                    self.act.text("text"),
                ));
            }
            Step::Say(_) => {
                self.act.set("text", text);
                return Chose::Took(self.act.clone());
            }
        }
        Chose::Stay
    }

    pub fn paste(&mut self, text: &str) {
        match &mut self.step {
            Step::Machine(chooser) | Step::Pane(chooser) => chooser.paste(text),
            Step::Command(writing) | Step::Folder(writing) | Step::Say(writing) => writing.paste(text),
        }
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        match &self.step {
            Step::Machine(chooser) | Step::Pane(chooser) => chooser.render(area, buf, t),
            Step::Command(writing) => {
                let words = argv::split(writing.text());
                let said = (words.len() > 1).then(|| format!("{} words: {}", words.len(), words.join(" · ")));
                writing.render(said.as_slice(), area, buf, t)
            }
            Step::Folder(writing) | Step::Say(writing) => writing.render(&[], area, buf, t),
        }
    }
}
