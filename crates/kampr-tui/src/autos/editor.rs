//! A rule being written: when, only if, do, and how it starts.

use super::chooser::{Choice, Chooser};
use super::doing::Doing;
use super::when::When;
use super::words;
use super::{Around, Chose, Seed};
use crate::field::Field;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{AutoAct, AutoList, AutoRule, AutoStarter, AutoWhen, AutoWould};
use std::time::Instant;

const HOUR: i64 = 3600;
/// The most a rule waits is a day.
const WAITS: [u64; 11] = [
    10,
    30,
    60,
    2 * 60,
    5 * 60,
    10 * 60,
    30 * 60,
    3600,
    3 * 3600,
    12 * 3600,
    24 * 3600,
];
const AT_ONCE: [u32; 6] = [1, 2, 3, 5, 10, 0];
const UNTIL: [(&str, i64); 5] = [
    ("in an hour", HOUR),
    ("tomorrow", 24 * HOUR),
    ("in a week", 7 * 24 * HOUR),
    ("in 30 days", 30 * 24 * HOUR),
    ("in 90 days", 90 * 24 * HOUR),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Name,
    On(usize),
    AddOn,
    When(usize),
    AddWhen,
    Do(usize),
    AddDo,
    Start,
    Wait,
    AtOnce,
    Most,
    Once,
    Until,
    Try,
    Save,
}

pub(super) enum Edited {
    Stay,
    Back,
    Save(Box<AutoRule>),
    Try(Box<AutoRule>),
}

pub(super) enum Open {
    On(Option<usize>, Chooser<String>),
    When(Option<usize>, When),
    Act(Chooser<String>),
    Do(Option<usize>, Doing),
    Wait(Chooser<Option<u64>>),
    AtOnce(Chooser<Option<u32>>),
    Until(Chooser<Option<i64>>),
    Would(Vec<AutoWould>),
}

#[derive(Default)]
pub(super) struct Editor {
    pub rule: AutoRule,
    was: AutoRule,
    pub name: Field,
    pub most: Field,
    /// What the thing it is about has for each field, and what sort of thing that is.
    seed: Seed,
    source: String,
    chose_start: bool,
    pub at: usize,
    pub open: Option<Open>,
    pub said: Option<String>,
    leaving: bool,
    pub saving: Option<Instant>,
    pub trying: Option<Instant>,
}

fn put<T>(all: &mut Vec<T>, at: Option<usize>, one: T) {
    match at.and_then(|at| all.get_mut(at)) {
        Some(held) => *held = one,
        None => all.push(one),
    }
}

impl Editor {
    pub fn of(rule: &AutoRule) -> Self {
        let mut editor = Self {
            name: Field::from(rule.name.as_str()),
            most: Field::from(rule.most.map(|n| n.to_string()).unwrap_or_default().as_str()),
            rule: rule.clone(),
            chose_start: true,
            ..Self::default()
        };
        editor.was = editor.typed();
        editor
    }

    /// A new one out of one ready made, at whatever is left to say of it.
    pub fn from(starter: &AutoStarter) -> Self {
        let mut rule = starter.rule.clone();
        rule.id.clear();
        rule.builtin = false;
        if rule.name.is_empty() {
            rule.name.clone_from(&starter.label);
        }
        let mut editor = Self::of(&rule);
        if let Some((slot, why)) = editor.lacks() {
            editor.stand(slot);
            editor.said = Some(why.into());
        }
        editor
    }

    /// A new one, narrowed to one thing where it is about something.
    pub fn new(list: &AutoList, about: Option<(&str, &str, Seed)>) -> Self {
        let mut editor = Self::default();
        if let Some((key, source, seed)) = about {
            // By conditions alone: `about` would hold off a trigger of any other sort of thing.
            editor.rule.when = pinned(key, source, &seed);
            editor.source = source.into();
            editor.seed = seed;
        }
        editor.was = editor.typed();
        editor.at = 1;
        editor.open = Some(Open::On(None, editor.triggers(list, "")));
        editor
    }

    pub fn slots(&self) -> Vec<Slot> {
        use Slot::*;
        let rule = &self.rule;
        let mut slots = Vec::new();
        let own = !rule.builtin;
        slots.extend(own.then_some(Name));
        slots.extend((0..rule.on.len()).map(On));
        slots.extend(own.then_some(AddOn));
        slots.extend((0..rule.when.len()).map(When));
        slots.push(AddWhen);
        slots.extend((0..rule.acts.len()).map(Do));
        if own {
            slots.extend([AddDo, Start, Wait, AtOnce, Most, Once, Until]);
        }
        slots.extend([Try, Save]);
        slots
    }

    /// Whether the cursor stops there: what starts a built-in rule and what it does are its own.
    pub fn changes(&self, slot: Slot) -> bool {
        !(self.rule.builtin && matches!(slot, Slot::On(_) | Slot::Do(_)))
    }

    pub fn stops(&self) -> Vec<Slot> {
        self.slots()
            .into_iter()
            .filter(|slot| self.changes(*slot))
            .collect()
    }

    pub fn slot(&self) -> Slot {
        let stops = self.stops();
        stops[self.at.min(stops.len() - 1)]
    }

    fn stand(&mut self, slot: Slot) {
        if let Some(at) = self.stops().iter().position(|s| *s == slot) {
            self.at = at;
        }
    }

    fn typed(&self) -> AutoRule {
        let mut rule = self.rule.clone();
        rule.name = self.name.text().trim().into();
        rule.most = self.most.text().trim().parse().ok();
        rule
    }

    /// What it does with no machine or agent chosen to do it.
    fn lacks(&self) -> Option<(Slot, &'static str)> {
        self.rule.acts.iter().enumerate().find_map(|(i, act)| {
            let why = match act.act.as_str() {
                "run" if act.text("node").is_empty() => "choose where it runs",
                "prompt" if act.text("pane").is_empty() => "choose which agent",
                _ => return None,
            };
            Some((Slot::Do(i), why))
        })
    }

    /// The rule as it stands, or what it still lacks.
    fn built(&self, list: &AutoList) -> Result<Box<AutoRule>, (Slot, &'static str)> {
        let mut rule = self.typed();
        if rule.on.is_empty() {
            return Err((Slot::AddOn, "say when it starts"));
        }
        if rule.acts.is_empty() {
            return Err((Slot::AddDo, "say what it does"));
        }
        if let Some(lacks) = self.lacks() {
            return Err(lacks);
        }
        let most = self.most.text().trim();
        if !most.is_empty() && rule.most.is_none_or(|most| most == 0) {
            return Err((Slot::Most, "how many a day is a number, one or more"));
        }
        if rule.name.is_empty() {
            rule.name = words::trigger(list, &rule.on[0]);
        }
        Ok(Box::new(rule))
    }

    pub fn key(&mut self, key: KeyEvent, list: &AutoList, around: &Around) -> Edited {
        let leaving = std::mem::take(&mut self.leaving);
        if let Some(open) = self.open.take() {
            self.opened(open, Input::Key(key), list, around);
            return Edited::Stay;
        }
        if key.code == KeyCode::Esc {
            if leaving || self.typed() == self.was {
                return Edited::Back;
            }
            self.leaving = true;
            self.said = Some("this is not saved · esc again leaves it".into());
            return Edited::Stay;
        }
        self.said = None;
        if self.saving.is_some() {
            return Edited::Stay;
        }
        let slot = self.slot();
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('s') => return self.enter(Slot::Save, list, around),
                KeyCode::Char('t') => return self.enter(Slot::Try, list, around),
                _ => {}
            }
        }
        let last = self.stops().len() - 1;
        match key.code {
            KeyCode::Up | KeyCode::BackTab => self.at = self.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => self.at = (self.at + 1).min(last),
            KeyCode::Enter => return self.enter(slot, list, around),
            _ => match slot {
                Slot::Name => drop(self.name.key(key)),
                Slot::Most => drop(self.most.key(key)),
                _ => match key.code {
                    KeyCode::Char(' ') => return self.enter(slot, list, around),
                    KeyCode::Char('k') => self.at = self.at.saturating_sub(1),
                    KeyCode::Char('j') => self.at = (self.at + 1).min(last),
                    KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => self.remove(slot),
                    _ => {}
                },
            },
        }
        Edited::Stay
    }

    pub fn choose(&mut self, i: usize, list: &AutoList, around: &Around) -> Edited {
        self.leaving = false;
        if let Some(open) = self.open.take() {
            self.opened(open, Input::Row(i), list, around);
            return Edited::Stay;
        }
        let Some(slot) = self.stops().get(i).copied() else {
            return Edited::Stay;
        };
        self.at = i;
        self.said = None;
        match slot {
            Slot::Name | Slot::Most => Edited::Stay,
            _ if self.saving.is_some() => Edited::Stay,
            _ => self.enter(slot, list, around),
        }
    }

    pub fn paste(&mut self, text: &str) {
        match &mut self.open {
            Some(Open::On(_, chooser) | Open::Act(chooser)) => chooser.paste(text),
            Some(Open::When(_, when)) => when.paste(text),
            Some(Open::Do(_, doing)) => doing.paste(text),
            Some(Open::Wait(_) | Open::AtOnce(_) | Open::Until(_) | Open::Would(_)) => {}
            None if self.saving.is_some() => {}
            None => match self.slot() {
                Slot::Name => self.name.insert_str(text),
                Slot::Most => self.most.insert_str(text),
                _ => {}
            },
        }
    }

    fn enter(&mut self, slot: Slot, list: &AutoList, around: &Around) -> Edited {
        let on = &self.rule.on;
        match slot {
            Slot::Name | Slot::Most => self.at += 1,
            Slot::On(i) => self.open = Some(Open::On(Some(i), self.triggers(list, &on[i]))),
            Slot::AddOn => self.open = Some(Open::On(None, self.triggers(list, ""))),
            Slot::When(i) => {
                let when = When::new(self.rule.when[i].clone(), list, on);
                self.open = Some(Open::When(Some(i), when));
            }
            Slot::AddWhen => self.open = Some(Open::When(None, When::new(AutoWhen::default(), list, on))),
            Slot::Do(i) => {
                let act = self.rule.acts[i].clone();
                let doing = Doing::new(act, around, words::filled(list, on));
                self.open = doing.map(|doing| Open::Do(Some(i), doing));
            }
            Slot::AddDo => {
                let kinds = list.actions.iter();
                let rows = kinds.map(|a| Choice::new(&words::kind(list, &a.name), "", a.name.clone()));
                let chooser = Chooser::new("Do what", "nothing can be done here", rows.collect());
                self.open = Some(Open::Act(chooser));
            }
            Slot::Start => {
                self.chose_start = true;
                self.rule.start = if self.rule.by_itself() { "tap" } else { "auto" }.into();
            }
            Slot::Wait => self.open = Some(Open::Wait(self.waits())),
            Slot::AtOnce => self.open = Some(Open::AtOnce(self.at_onces())),
            Slot::Once => self.rule.once = !self.rule.once,
            Slot::Until => self.open = Some(Open::Until(self.untils(around.now))),
            Slot::Try | Slot::Save => match self.built(list) {
                Ok(rule) if slot == Slot::Try => return Edited::Try(rule),
                Ok(rule) => return Edited::Save(rule),
                Err((at, why)) => {
                    self.stand(at);
                    self.said = Some(why.into());
                }
            },
        }
        Edited::Stay
    }

    fn remove(&mut self, slot: Slot) {
        match slot {
            Slot::On(i) => drop(self.rule.on.remove(i)),
            Slot::When(i) => drop(self.rule.when.remove(i)),
            Slot::Do(i) => {
                self.rule.acts.remove(i);
                self.start();
            }
            Slot::Wait => self.rule.wait = None,
            Slot::AtOnce => self.rule.at_once = None,
            Slot::Until => self.rule.until = None,
            _ => {}
        }
    }

    /// Until somebody says otherwise, only a notification goes by itself.
    fn start(&mut self) {
        if !self.chose_start {
            let quiet = self.rule.acts.iter().all(|act| act.act == "notify");
            self.rule.start = if quiet { "auto" } else { "tap" }.into();
        }
    }

    /// Those about the same sort of thing first.
    fn triggers(&self, list: &AutoList, now: &str) -> Chooser<String> {
        let free = |name: &str| name == now || !self.rule.on.iter().any(|on| on == name);
        let (own, others): (Vec<_>, Vec<_>) = list
            .triggers
            .iter()
            .filter(|t| free(&t.name))
            .partition(|t| t.source == self.source);
        let rows = own.into_iter().chain(others);
        let rows = rows.map(|t| Choice::new(&words::trigger(list, &t.name), "", t.name.clone()));
        Chooser::new("When", "nothing more can start it", rows.collect()).on(&now.to_string())
    }

    fn untils(&self, now: i64) -> Chooser<Option<i64>> {
        let mut rows = vec![Choice::new("never", "", None)];
        if let Some(at) = self.rule.until {
            rows.push(Choice::new(&crate::convo::stamps::day(at), "as it is", Some(at)));
        }
        rows.extend(UNTIL.map(|(said, from)| Choice::new(said, "", Some(now + from))));
        Chooser::new("Stops", "", rows).on(&self.rule.until)
    }

    fn waits(&self) -> Chooser<Option<u64>> {
        let now = self.rule.wait.filter(|wait| *wait > 0);
        let mut waits: Vec<u64> = WAITS.into_iter().chain(now).collect();
        waits.sort_unstable();
        waits.dedup();
        let rows = waits
            .into_iter()
            .map(|wait| Choice::new(&words::span(wait), "", Some(wait)));
        let none = Choice::new("straight away", "", None);
        let rows = std::iter::once(none).chain(rows).collect();
        Chooser::new("Wait until nothing has changed for", "", rows).on(&now)
    }

    fn at_onces(&self) -> Chooser<Option<u32>> {
        let now = self.rule.at_once.unwrap_or(1);
        let strange = Some(now).filter(|now| !AT_ONCE.contains(now));
        let rows = AT_ONCE.into_iter().chain(strange);
        let rows = rows.map(|n| Choice::new(&words::at_once(n), "", Some(n)));
        Chooser::new("How many of them at once", "", rows.collect()).on(&Some(now))
    }

    /// What is open takes this, and is open still unless that ended it.
    fn opened(&mut self, open: Open, input: Input, list: &AutoList, around: &Around) {
        self.said = None;
        match open {
            Open::On(at, mut chooser) => match input.choose(&mut chooser) {
                Chose::Stay => self.open = Some(Open::On(at, chooser)),
                Chose::Back => {}
                Chose::Took(name) => {
                    put(&mut self.rule.on, at, name);
                    self.stand(at.map_or(Slot::AddOn, Slot::On));
                }
            },
            Open::When(at, mut when) => {
                let took = match input {
                    Input::Key(key) => when.key(key, list, &self.rule.on, &self.seed),
                    Input::Row(i) => when.choose(i, list, &self.rule.on, &self.seed),
                };
                match took {
                    Chose::Stay => self.open = Some(Open::When(at, when)),
                    Chose::Back => {}
                    Chose::Took(when) => {
                        put(&mut self.rule.when, at, when);
                        self.stand(at.map_or(Slot::AddWhen, Slot::When));
                    }
                }
            }
            Open::Act(mut chooser) => match input.choose(&mut chooser) {
                Chose::Stay => self.open = Some(Open::Act(chooser)),
                Chose::Back => {}
                Chose::Took(name) => {
                    let act = AutoAct::new(&name);
                    match Doing::new(act.clone(), around, words::filled(list, &self.rule.on)) {
                        Some(doing) => self.open = Some(Open::Do(None, doing)),
                        None => self.does(None, act),
                    }
                }
            },
            Open::Do(at, mut doing) => {
                let took = match input {
                    Input::Key(key) => doing.key(key),
                    Input::Row(i) => doing.choose(i),
                };
                match took {
                    Chose::Stay => self.open = Some(Open::Do(at, doing)),
                    Chose::Back => {}
                    Chose::Took(act) => self.does(at, act),
                }
            }
            Open::Wait(mut chooser) => match input.choose(&mut chooser) {
                Chose::Stay => self.open = Some(Open::Wait(chooser)),
                Chose::Back => {}
                Chose::Took(wait) => self.rule.wait = wait,
            },
            Open::AtOnce(mut chooser) => match input.choose(&mut chooser) {
                Chose::Stay => self.open = Some(Open::AtOnce(chooser)),
                Chose::Back => {}
                Chose::Took(at_once) => self.rule.at_once = at_once,
            },
            Open::Until(mut chooser) => match input.choose(&mut chooser) {
                Chose::Stay => self.open = Some(Open::Until(chooser)),
                Chose::Back => {}
                Chose::Took(until) => self.rule.until = until,
            },
            Open::Would(_) => {}
        }
    }

    fn does(&mut self, at: Option<usize>, act: AutoAct) {
        put(&mut self.rule.acts, at, act);
        self.start();
        self.stand(at.map_or(Slot::AddDo, Slot::Do));
    }

    pub fn tried(&mut self, at: Instant, would: Result<Vec<AutoWould>, String>) {
        if self.trying != Some(at) {
            return;
        }
        self.trying = None;
        match would {
            Ok(would) if self.open.is_none() => self.open = Some(Open::Would(would)),
            Ok(_) => {}
            Err(why) => self.said = Some(format!("not tried · {why}")),
        }
    }

    pub fn unsaved(&mut self, why: &str) {
        self.saving = None;
        self.said = Some(format!("not saved · {why}"));
    }
}

/// What a popup is given: a key, or a click on one of its rows.
enum Input {
    Key(KeyEvent),
    Row(usize),
}

impl Input {
    fn choose<T: Clone + PartialEq>(&self, chooser: &mut Chooser<T>) -> Chose<T> {
        match self {
            Self::Key(key) => chooser.key(*key),
            Self::Row(i) => chooser.choose(*i),
        }
    }
}

/// The conditions that hold for one thing alone.
fn pinned(key: &str, source: &str, seed: &Seed) -> Vec<AutoWhen> {
    let by: &[&str] = match source {
        "pr" => &["url"],
        "agent" => &["pane"],
        "machine" => &["machine"],
        "container" => &["machine", "container"],
        _ => &[],
    };
    let held = by
        .iter()
        .filter_map(|name| Some((*name, seed.get(*name)?.as_str())));
    let held: Vec<_> = held.collect();
    let found = seed.iter().filter(|(_, value)| *value == key);
    let held = match held.is_empty() {
        true => found
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .take(1)
            .collect(),
        false => held,
    };
    held.into_iter()
        .map(|(name, value)| AutoWhen::new(name, "is", value))
        .collect()
}
