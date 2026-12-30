//! docs/37 at this desk: the pull requests that concern whoever is at it, by why they do.

mod draw;
mod entries;
mod held;
mod settings;
mod words;

pub use draw::Around;
pub(crate) use draw::{heading, said};
pub use held::Held;
pub use words::opens;
pub(crate) use words::{clean, clean_lines, cut};

use crate::asking::Asking;
use crate::autos::{Choice, Chooser, Chose as Picked};
use crossterm::event::{KeyCode, KeyEvent};
use entries::{Stop, entries};
use kampr_client::PullList;
use settings::{Chose, Settings};
use std::collections::HashSet;
use std::time::{Duration, Instant};

const AGAIN: Duration = Duration::from_secs(120);

pub enum Took {
    Stay,
    Back,
    Refresh,
    Open(String),
    /// To the session with its branch checked out.
    Go(String),
    Automate {
        url: String,
        title: String,
    },
    Set {
        name: String,
        mode: Option<&'static str>,
    },
}

#[derive(Default)]
pub struct Pulls {
    list: Option<PullList>,
    pub ask: Asking,
    open: HashSet<String>,
    at: usize,
    picked: Option<Stop>,
    settings: Option<Settings>,
    /// Which of its sessions to go to, being chosen.
    going: Option<Chooser<String>>,
}

impl Pulls {
    pub fn new(list: Option<PullList>) -> Self {
        Self {
            list,
            ..Self::default()
        }
    }

    pub fn due(&self, now: Instant) -> bool {
        self.ask.due(now, AGAIN)
    }

    pub fn told(&mut self, list: PullList) {
        self.ask.told();
        self.show(Some(list));
    }

    pub fn show(&mut self, list: Option<PullList>) {
        self.at = self.cursor(&self.stops(true));
        self.list = list;
    }

    pub fn only_reads(&mut self) {
        self.settings = None;
    }

    fn stops(&self, writes: bool) -> Vec<Stop> {
        let entries = self.list.iter().flat_map(|l| entries(l, &self.open, writes));
        entries.filter_map(|entry| entry.stop()).collect()
    }

    /// Where what was picked is now, or what took its place.
    fn cursor(&self, stops: &[Stop]) -> usize {
        let found = stops.iter().position(|stop| Some(stop) == self.picked.as_ref());
        found.unwrap_or(self.at.min(stops.len().saturating_sub(1)))
    }

    pub fn key(&mut self, key: KeyEvent, around: &Around) -> Took {
        let (writes, automates) = (around.writes, around.automates);
        if let Some(going) = self.going.as_mut() {
            let picked = going.key(key);
            return self.gone(picked);
        }
        if let Some(settings) = self.settings.as_mut() {
            let chose = settings.key(key);
            return self.chose(chose);
        }
        let stops = self.stops(writes);
        let at = self.cursor(&stops);
        let last = stops.len().saturating_sub(1);
        let to = match key.code {
            KeyCode::Up | KeyCode::Char('k') => at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => (at + 1).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Enter => return self.enter(stops.into_iter().nth(at)),
            KeyCode::Char('s') if writes => {
                self.settle(stops.get(at));
                return Took::Stay;
            }
            KeyCode::Char('g') => return self.go(stops.get(at), around),
            KeyCode::Char('a') if automates => return self.automate(stops.get(at)),
            KeyCode::Char('r') => return Took::Refresh,
            KeyCode::Esc | KeyCode::Char('q') => return Took::Back,
            _ => return Took::Stay,
        };
        self.pick(to, stops);
        Took::Stay
    }

    /// A click picks a row, and one on the row picked opens it. A heading folds at once.
    pub fn choose(&mut self, i: usize, writes: bool) -> Took {
        if let Some(going) = self.going.as_ref() {
            let picked = going.choose(i);
            return self.gone(picked);
        }
        if let Some(settings) = self.settings.as_mut() {
            let chose = settings.choose(i);
            return self.chose(chose);
        }
        let stops = self.stops(writes);
        let again = self.cursor(&stops) == i;
        let stop = stops.get(i).cloned();
        self.pick(i, stops);
        match again || matches!(stop, Some(Stop::Head(_))) {
            true => self.enter(stop),
            false => Took::Stay,
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(going) = self.going.as_mut() {
            going.paste(text);
        }
    }

    fn gone(&mut self, picked: Picked<String>) -> Took {
        match picked {
            Picked::Stay => return Took::Stay,
            Picked::Back => self.going = None,
            Picked::Took(pane) => return Took::Go(pane),
        }
        Took::Stay
    }

    fn go(&mut self, stop: Option<&Stop>, around: &Around) -> Took {
        let pull = stop.and_then(|stop| self.pull(stop));
        let open = pull.map(|pull| around.open(pull)).unwrap_or_default();
        if let [(pane, _)] = open[..] {
            return Took::Go(pane.clone());
        }
        if !open.is_empty() {
            let rows = open
                .into_iter()
                .map(|(pane, name)| Choice::new(name, "", pane.clone()));
            self.going = Some(Chooser::new("Which session", "", rows.collect()));
        }
        Took::Stay
    }

    fn pick(&mut self, at: usize, stops: Vec<Stop>) {
        self.at = at;
        self.picked = stops.into_iter().nth(at);
    }

    fn enter(&mut self, stop: Option<Stop>) -> Took {
        match stop {
            Some(Stop::Head(group)) => {
                if !self.open.remove(&group) {
                    self.open.insert(group.clone());
                }
                self.picked = Some(Stop::Head(group));
            }
            Some(Stop::Pull { url, .. }) => return Took::Open(url),
            Some(set) => self.settle(Some(&set)),
            None => {}
        }
        Took::Stay
    }

    fn automate(&self, stop: Option<&Stop>) -> Took {
        let Some(pull) = stop.and_then(|stop| self.pull(stop)) else {
            return Took::Stay;
        };
        Took::Automate {
            url: pull.url.clone(),
            title: format!("{}  {}", words::name(pull), pull.title),
        }
    }

    fn pull(&self, stop: &Stop) -> Option<&kampr_client::Pull> {
        let Stop::Pull { url, login } = stop else {
            return None;
        };
        let mut pulls = self.list.iter().flat_map(|list| &list.prs);
        pulls.find(|p| p.url == *url && p.login == *login)
    }

    fn settle(&mut self, stop: Option<&Stop>) {
        let Some(list) = &self.list else { return };
        let name = match stop {
            Some(Stop::Set(name)) => Some(name),
            Some(stop) => self.pull(stop).map(|p| &p.repo),
            None => None,
        };
        self.settings = name.map(|name| Settings::new(name, &list.notify));
    }

    fn chose(&mut self, chose: Chose) -> Took {
        match chose {
            Chose::Stay => return Took::Stay,
            Chose::Back => self.settings = None,
            Chose::Set { name, mode } => {
                self.settings = None;
                return Took::Set { name, mode };
            }
        }
        Took::Stay
    }
}
