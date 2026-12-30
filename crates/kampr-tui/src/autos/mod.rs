//! docs/38 at this desk: the rules, what waits to be let go ahead, and what they did.

mod chooser;
mod doing;
mod draw;
mod editor;
mod sheet;
mod when;
mod words;
mod writing;

use crate::asking::Asking;
use crate::pulls::Pulls;
use crossterm::event::{KeyCode, KeyEvent};
use editor::{Edited, Editor};
use kampr_client::{AutoAbout, AutoDone, AutoList, AutoRule, AutoWould, autos};
use serde_json::Value;
use sheet::Sheet;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const AGAIN: Duration = Duration::from_secs(20);

type Seed = BTreeMap<String, String>;

enum Chose<T> {
    Stay,
    Back,
    Took(T),
}

pub struct Place {
    pub id: String,
    pub name: String,
    pub note: String,
}

/// What the page is drawn and answered among.
pub struct Around {
    pub connected: bool,
    /// The node connected to keeps automations.
    pub offered: bool,
    /// This device may change them.
    pub full: bool,
    pub note: Option<String>,
    pub machines: Vec<Place>,
    pub agents: Vec<Place>,
    pub now: i64,
}

impl Around {
    fn machine(&self, id: &str) -> String {
        let known = self.machines.iter().find(|m| m.id == id);
        known.map_or(id, |m| &m.name).into()
    }

    fn pane(&self, id: &str) -> String {
        let known = self.agents.iter().find(|p| p.id == id);
        known.map_or("an agent that has gone", |p| &p.name).into()
    }
}

/// What an ack is of, for the box that waits on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Saved(Instant),
    Tried(Instant),
    Quick(Instant),
    /// And what to say once it is done.
    Did(&'static str),
}

pub enum Took {
    Stay,
    Back,
    Refresh,
    /// What a line of the log led to.
    Go {
        pane: Option<String>,
        url: Option<String>,
    },
    Send(Value, Sent),
}

/// What the cursor is on, by what it is and not by where.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    Waiting(String),
    Rule(String),
    /// `nth` of the ones that read the same.
    Done {
        at: i64,
        rule: String,
        title: String,
        nth: usize,
    },
}

#[derive(Default)]
pub struct Autos {
    list: Option<AutoList>,
    pub ask: Asking,
    at: usize,
    picked: Option<Stop>,
    /// The rule `x` was pressed on once.
    sure: Option<String>,
    editor: Option<Editor>,
    sheet: Option<Sheet>,
    /// The page "Automate" was pressed on.
    pub over: Option<Box<Pulls>>,
}

impl Autos {
    pub fn about(key: &str, title: &str, over: Option<Box<Pulls>>) -> Self {
        Self {
            sheet: Some(Sheet::new(key, title)),
            over,
            ..Self::default()
        }
    }

    pub fn due(&self, now: Instant) -> bool {
        self.ask.due(now, AGAIN)
    }

    /// What to ask about, once for each opening and each change.
    pub fn about_due(&mut self, now: Instant) -> Option<String> {
        let sheet = self
            .sheet
            .as_mut()
            .filter(|sheet| sheet.ask.due(now, Duration::MAX))?;
        sheet.ask.ask(now);
        Some(sheet.key.clone())
    }

    pub fn lost(&mut self) {
        self.ask.lost();
        if let Some(sheet) = self.sheet.as_mut() {
            sheet.ask.lost();
        }
    }

    pub fn told(&mut self, list: AutoList) {
        self.ask.told();
        self.at = self.cursor(&self.stops());
        self.list = Some(list);
    }

    pub fn about_told(&mut self, at: Instant, about: Result<AutoAbout, String>) {
        let Some(sheet) = self.sheet.as_mut().filter(|sheet| sheet.ask.answers(at)) else {
            return;
        };
        match about {
            Ok(about) => {
                sheet.ask.told();
                sheet.about = Some(about);
            }
            Err(why) => sheet.ask.refused(why),
        }
    }

    pub fn only_reads(&mut self) {
        self.editor = None;
        self.sheet = None;
    }

    pub fn tried(&mut self, at: Instant, would: Result<Vec<AutoWould>, String>) {
        if let Some(editor) = self.editor.as_mut() {
            editor.tried(at, would);
        }
    }

    /// Whether this was still waited on, which a refusal is then said by.
    pub fn saved(&mut self, at: Instant, why: Option<&str>) -> bool {
        let Some(editor) = self.editor.as_mut().filter(|e| e.saving == Some(at)) else {
            return false;
        };
        match why {
            Some(why) => editor.unsaved(why),
            None => self.editor = None,
        }
        true
    }

    pub fn quick_sent(&mut self, at: Instant, ok: bool) {
        let Some(sheet) = self.sheet.as_mut() else { return };
        if let Some(quick) = sheet.quick.as_mut().filter(|quick| quick.sent == Some(at)) {
            quick.sent = None;
            if ok {
                sheet.quick = None;
            }
        }
    }

    fn stops(&self) -> Vec<Stop> {
        let Some(list) = &self.list else {
            return Vec::new();
        };
        let waiting = list.waiting.iter().map(|w| Stop::Waiting(w.id.clone()));
        let rules = list.rules.iter().map(|r| Stop::Rule(r.id.clone()));
        let same = |l: &AutoDone, o: &&AutoDone| l.at == o.at && l.rule == o.rule && l.title == o.title;
        let log = list.log.iter().enumerate().map(|(i, l)| Stop::Done {
            at: l.at,
            rule: l.rule.clone(),
            title: l.title.clone(),
            nth: list.log[..i].iter().filter(|o| same(l, o)).count(),
        });
        waiting.chain(rules).chain(log).collect()
    }

    /// Where what was picked is now, or what took its place.
    fn cursor(&self, stops: &[Stop]) -> usize {
        let found = stops.iter().position(|stop| Some(stop) == self.picked.as_ref());
        found.unwrap_or(self.at.min(stops.len().saturating_sub(1)))
    }

    pub fn key(&mut self, key: KeyEvent, around: &Around) -> Took {
        let list = self.list.take().unwrap_or_default();
        let took = match (&mut self.editor, &mut self.sheet) {
            (Some(editor), _) => {
                let edited = editor.key(key, &list, around);
                self.edited(edited)
            }
            (None, Some(_)) => self.sheet_key(key, &list, around),
            (None, None) => {
                self.list = Some(list);
                return self.page_key(key, around);
            }
        };
        self.list = Some(list);
        took
    }

    pub fn choose(&mut self, i: usize, around: &Around) -> Took {
        let list = self.list.take().unwrap_or_default();
        let took = match (&mut self.editor, &mut self.sheet) {
            (Some(editor), _) => {
                let edited = editor.choose(i, &list, around);
                self.edited(edited)
            }
            (None, Some(sheet)) if sheet.quick.is_some() => {
                let rule = sheet.quick_choose(i, &list);
                self.quick(rule)
            }
            (None, Some(sheet)) => match std::mem::replace(&mut sheet.at, i) == i {
                true => self.sheet_enter(&list, around),
                false => Took::Stay,
            },
            (None, None) => {
                self.list = Some(list);
                let stops = self.stops();
                let again = self.cursor(&stops) == i;
                self.pick(i, stops);
                return match again {
                    true => self.page_key(KeyCode::Enter.into(), around),
                    false => Took::Stay,
                };
            }
        };
        self.list = Some(list);
        took
    }

    pub fn paste(&mut self, text: &str) {
        let quick = self.sheet.as_mut().and_then(|sheet| sheet.quick.as_mut());
        match (&mut self.editor, quick) {
            (Some(editor), _) => editor.paste(text),
            (None, Some(quick)) => quick.doing.paste(text),
            (None, None) => {}
        }
    }

    fn pick(&mut self, at: usize, stops: Vec<Stop>) {
        self.at = at;
        self.picked = stops.into_iter().nth(at);
    }

    fn page_key(&mut self, key: KeyEvent, around: &Around) -> Took {
        let stops = self.stops();
        let at = self.cursor(&stops);
        let last = stops.len().saturating_sub(1);
        let sure = self.sure.take();
        // What was picked has gone from under the cursor, and a key meant for it is not for the next.
        let gone = self.picked.as_ref().is_some_and(|picked| !stops.contains(picked));
        let to = match key.code {
            KeyCode::Up | KeyCode::Char('k') => at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => (at + 1).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Esc | KeyCode::Char('q') => return Took::Back,
            KeyCode::Char('r') => return Took::Refresh,
            _ if gone => at,
            KeyCode::Enter => return self.enter(stops.into_iter().nth(at), around),
            _ if !around.full => return Took::Stay,
            KeyCode::Char('n') => {
                self.editor = self.list.as_ref().map(|list| Editor::new(list, None));
                return Took::Stay;
            }
            KeyCode::Char('p') => {
                let on = !self.list.as_ref().is_some_and(|list| list.paused);
                let said = match on {
                    true => "paused",
                    false => "going again",
                };
                return Took::Send(autos::pause(on), Sent::Did(said));
            }
            KeyCode::Char(' ') => {
                let Some(mut rule) = self.rule(stops.get(at)).cloned() else {
                    return Took::Stay;
                };
                rule.enabled = !rule.enabled;
                let said = match rule.enabled {
                    true => "switched on",
                    false => "switched off",
                };
                return Took::Send(autos::set(&rule), Sent::Did(said));
            }
            KeyCode::Char('x') => return self.away(stops.get(at), sure),
            _ => return Took::Stay,
        };
        self.pick(to, stops);
        Took::Stay
    }

    fn rule(&self, stop: Option<&Stop>) -> Option<&AutoRule> {
        let Some(Stop::Rule(id)) = stop else { return None };
        self.list.as_ref()?.rules.iter().find(|r| r.id == *id)
    }

    fn enter(&mut self, stop: Option<Stop>, around: &Around) -> Took {
        self.picked = stop.clone();
        match &stop {
            Some(Stop::Waiting(id)) if around.full => Took::Send(autos::run(id), Sent::Did("going ahead")),
            Some(Stop::Rule(_)) if around.full => {
                self.editor = self.rule(stop.as_ref()).map(Editor::of);
                Took::Stay
            }
            Some(Stop::Done { at, rule, title, nth }) => {
                let log = self.list.iter().flat_map(|list| &list.log);
                let mut same = log.filter(|l| l.at == *at && l.rule == *rule && l.title == *title);
                let done = same.nth(*nth);
                done.map_or(Took::Stay, |done| Took::Go {
                    pane: done.pane.clone(),
                    url: done.url.clone(),
                })
            }
            _ => Took::Stay,
        }
    }

    /// Something waiting is let go of at once, and a rule of one's own is deleted on a second press.
    fn away(&mut self, stop: Option<&Stop>, sure: Option<String>) -> Took {
        self.picked = stop.cloned();
        if let Some(Stop::Waiting(id)) = stop {
            // The next one takes its place, and may be let go of the same way.
            self.at = self.cursor(&self.stops());
            self.picked = None;
            return Took::Send(autos::dismiss(id), Sent::Did("not now, then"));
        }
        let Some(id) = self.rule(stop).filter(|r| !r.builtin).map(|r| r.id.clone()) else {
            return Took::Stay;
        };
        if sure.as_ref() == Some(&id) {
            return Took::Send(autos::remove(&id), Sent::Did("deleted"));
        }
        self.sure = Some(id);
        Took::Stay
    }

    fn edited(&mut self, edited: Edited) -> Took {
        let Some(editor) = self.editor.as_mut() else {
            return Took::Stay;
        };
        let at = Instant::now();
        match edited {
            Edited::Stay => Took::Stay,
            Edited::Back => {
                self.editor = None;
                Took::Stay
            }
            Edited::Save(rule) => {
                editor.saving = Some(at);
                Took::Send(autos::set(&rule), Sent::Saved(at))
            }
            Edited::Try(rule) => {
                editor.trying = Some(at);
                Took::Send(autos::would(&rule), Sent::Tried(at))
            }
        }
    }

    fn sheet_key(&mut self, key: KeyEvent, list: &AutoList, around: &Around) -> Took {
        let Some(sheet) = self.sheet.as_mut() else {
            return Took::Stay;
        };
        if sheet.quick.is_some() {
            let rule = sheet.quick_key(key, list);
            return self.quick(rule);
        }
        let stops = sheet.stops(list);
        let last = stops.len().saturating_sub(1);
        sheet.at = sheet.at.min(last);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => sheet.at = sheet.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => sheet.at = (sheet.at + 1).min(last),
            KeyCode::Enter => return self.sheet_enter(list, around),
            KeyCode::Char('g') => {
                if let Some(sheet::Stop::Rule(id)) = stops.get(sheet.at) {
                    return Took::Send(autos::now(id, &sheet.key), Sent::Did("done now"));
                }
            }
            KeyCode::Char('r') => {
                sheet.ask.lost();
                return Took::Refresh;
            }
            KeyCode::Esc | KeyCode::Char('q') => return Took::Back,
            _ => {}
        }
        Took::Stay
    }

    fn sheet_enter(&mut self, list: &AutoList, around: &Around) -> Took {
        let Some(sheet) = self.sheet.as_mut() else {
            return Took::Stay;
        };
        match sheet.stops(list).into_iter().nth(sheet.at) {
            Some(sheet::Stop::Rule(id)) => {
                self.editor = list.rules.iter().find(|r| r.id == id).map(Editor::of);
            }
            Some(sheet::Stop::New) => {
                let about = sheet.about.as_ref();
                let about = about.map(|about| (sheet.key.as_str(), about.source.as_str(), about.values()));
                self.editor = Some(Editor::new(list, about));
            }
            Some(sheet::Stop::Prompt { later }) => sheet.prompt(later, list, around),
            None => {}
        }
        Took::Stay
    }

    fn quick(&mut self, rule: Option<(bool, AutoRule)>) -> Took {
        let Some((sheet, (later, rule))) = self.sheet.as_mut().zip(rule) else {
            return Took::Stay;
        };
        let at = Instant::now();
        if let Some(quick) = sheet.quick.as_mut() {
            quick.sent = Some(at);
        }
        let op = match later {
            true => autos::set(&rule),
            false => autos::now_with(&rule, &sheet.key),
        };
        Took::Send(op, Sent::Quick(at))
    }

    /// Something was changed, so what the sheet was told may no longer be so.
    pub fn changed(&mut self) {
        if let Some(sheet) = self.sheet.as_mut() {
            sheet.ask.lost();
        }
    }
}
