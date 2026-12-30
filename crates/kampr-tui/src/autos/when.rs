//! A condition being written: what of it, how it compares, and to what.

use super::chooser::{Choice, Chooser};
use super::words::{self, WAYS};
use super::writing::Writing;
use super::{Chose, Seed};
use crate::theme::Theme;
use crossterm::event::KeyEvent;
use kampr_client::{AutoList, AutoWhen};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

enum Step {
    Field(Chooser<String>),
    Way(Chooser<String>),
    One(Chooser<String>),
    Value(Writing),
}

pub(super) struct When {
    when: AutoWhen,
    step: Step,
}

impl When {
    pub fn new(when: AutoWhen, list: &AutoList, on: &[String]) -> Self {
        let fields = words::fields(list, on).into_iter().map(|(field, without)| {
            let note = match without.is_empty() {
                true => String::new(),
                false => format!("not known for: {}", without.join(", ")),
            };
            let label = if field.label.is_empty() {
                &field.name
            } else {
                &field.label
            };
            Choice::new(label, &note, field.name.clone())
        });
        let step = Chooser::new("Only if", "nothing here can be narrowed", fields.collect()).on(&when.field);
        Self {
            when,
            step: Step::Field(step),
        }
    }

    pub fn key(&mut self, key: KeyEvent, list: &AutoList, on: &[String], seed: &Seed) -> Chose<AutoWhen> {
        let chose = match &mut self.step {
            Step::Field(chooser) | Step::Way(chooser) | Step::One(chooser) => chooser.key(key),
            Step::Value(writing) => writing.key(key),
        };
        self.chose(chose, list, on, seed)
    }

    pub fn choose(&mut self, i: usize, list: &AutoList, on: &[String], seed: &Seed) -> Chose<AutoWhen> {
        let chose = match &self.step {
            Step::Field(chooser) | Step::Way(chooser) | Step::One(chooser) => chooser.choose(i),
            Step::Value(_) => Chose::Stay,
        };
        self.chose(chose, list, on, seed)
    }

    fn chose(
        &mut self,
        chose: Chose<String>,
        list: &AutoList,
        on: &[String],
        seed: &Seed,
    ) -> Chose<AutoWhen> {
        let text = match chose {
            Chose::Took(text) => text,
            Chose::Stay => return Chose::Stay,
            Chose::Back => return Chose::Back,
        };
        let known = |name: &str| {
            let field = words::field(list, on, name);
            field.map(|f| f.values.clone()).unwrap_or_default()
        };
        match self.step {
            Step::Field(_) => {
                if self.when.field != text {
                    self.when.value = seed.get(&text).cloned().unwrap_or_default();
                    self.when.field = text;
                }
                self.step = Step::Way(self.ways(!known(&self.when.field).is_empty()));
            }
            Step::Way(_) => {
                self.when.is = text;
                let values = known(&self.when.field);
                self.step = match values.is_empty() {
                    true => Step::Value(self.value()),
                    false => {
                        let rows = values.iter().map(|v| Choice::new(v, "", v.clone())).collect();
                        Step::One(Chooser::new("Which", "", rows).on(&self.when.value))
                    }
                };
            }
            Step::One(_) | Step::Value(_) => {
                self.when.value = text;
                return Chose::Took(self.when.clone());
            }
        }
        Chose::Stay
    }

    fn ways(&self, closed: bool) -> Chooser<String> {
        let ways = WAYS.iter().take(if closed { 2 } else { WAYS.len() });
        let mut rows: Vec<Choice<String>> = ways
            .map(|(way, said)| {
                let note = if *way == "like" {
                    "* stands for anything"
                } else {
                    ""
                };
                Choice::new(said, note, way.to_string())
            })
            .collect();
        let now = &self.when.is;
        if !now.is_empty() && rows.iter().all(|row| row.to != *now) {
            let said = WAYS
                .iter()
                .find(|(way, _)| way == now)
                .map_or(now.as_str(), |w| w.1);
            rows.push(Choice::new(said, "", now.clone()));
        }
        Chooser::new("How", "", rows).on(now)
    }

    fn value(&self) -> Writing {
        let hint = "with commas between them, any one of several";
        Writing::new("What", hint.into(), &self.when.value)
    }

    pub fn paste(&mut self, text: &str) {
        match &mut self.step {
            Step::Field(chooser) | Step::Way(chooser) | Step::One(chooser) => chooser.paste(text),
            Step::Value(writing) => writing.paste(text),
        }
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        match &self.step {
            Step::Field(chooser) | Step::Way(chooser) | Step::One(chooser) => chooser.render(area, buf, t),
            Step::Value(writing) => writing.render(&[], area, buf, t),
        }
    }
}
