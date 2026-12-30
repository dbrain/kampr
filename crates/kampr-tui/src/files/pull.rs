//! The pull request of the branch checked out here: asking the hub for it, and what of it is picked to
//! go to an agent (docs/37 §8).

use super::form::{About, Form};
use super::pull_message::{Thing, cleaned, message};
use super::wire::join;
use super::{Ask, Files, Say, Seen};
use crate::asking::Asking;
use crate::pulls::opens;
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::branch_pull::{self, BranchPull, PullSaid};
use kampr_client::frames::Managed;
use kampr_client::{Client, ManageError};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const AGAIN: Duration = Duration::from_secs(60);

type Answer = (Instant, Result<Managed, ManageError>);

/// What is known of one branch's, and what somebody has made of it.
#[derive(Default)]
pub struct Standing {
    /// The repository on GitHub, and the branch.
    pub of: (String, String),
    pub ask: Asking,
    pub pull: Option<BranchPull>,
    /// What was picked or let go of by hand.
    turned: HashMap<String, bool>,
    pub note: String,
}

pub struct Pulling {
    pub on: Standing,
    out: UnboundedSender<Answer>,
    answers: UnboundedReceiver<Answer>,
}

impl Pulling {
    pub fn new() -> Self {
        let (out, answers) = unbounded_channel();
        Self {
            on: Standing::default(),
            out,
            answers,
        }
    }

    fn ask(&mut self, client: &Arc<Client>, fresh: bool) {
        let at = Instant::now();
        self.on.ask.ask(at);
        let (repo, branch) = &self.on.of;
        let mut op = branch_pull::ask(repo, branch, fresh);
        op["node"] = json!(client.state().hello.as_ref().map(|hello| &hello.node_id));
        let (client, out) = (client.clone(), self.out.clone());
        tokio::spawn(async move {
            let _ = out.send((at, client.manage(op).await));
        });
    }
}

/// A row of the page the cursor stops on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Check(usize),
    Thread(usize),
    Review(usize),
    Resolved,
    Note,
    Agent,
}

/// A message being read before it goes.
pub struct Reading {
    pub text: String,
    pub top: usize,
}

#[derive(Default)]
pub struct PullView {
    pub at: usize,
    pub top: usize,
    /// The item each row on screen is of.
    pub rows: Vec<Option<usize>>,
    /// What is resolved is shown.
    pub resolved: bool,
    pub reading: Option<Reading>,
}

fn by_a_bot(said: &[PullSaid]) -> bool {
    said.first().is_some_and(|said| said.bot)
}

impl Standing {
    pub fn items(&self, resolved: bool) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(pull) = &self.pull {
            let threads = |settled: bool| {
                let all = pull.threads.iter().enumerate();
                all.filter(move |(_, t)| t.resolved == settled)
                    .map(|(i, _)| Item::Thread(i))
            };
            items.extend((0..pull.failing.len()).map(Item::Check));
            items.extend(threads(false));
            items.extend((0..pull.said.len()).map(Item::Review));
            if threads(true).next().is_some() {
                items.push(Item::Resolved);
                items.extend(threads(true).filter(|_| resolved));
            }
        }
        items.extend([Item::Note, Item::Agent]);
        items
    }

    /// What it is by, whatever is read next, and whether it is picked until somebody says.
    fn mark(&self, item: Item) -> Option<(String, bool)> {
        let pull = self.pull.as_ref()?;
        Some(match item {
            Item::Check(i) => {
                let check = &pull.failing[i];
                let url = check.url.as_deref().unwrap_or_default();
                (format!("check {} {url}", check.name), true)
            }
            Item::Thread(i) => {
                let thread = &pull.threads[i];
                let open = !thread.resolved && !by_a_bot(&thread.said);
                (format!("thread {}", thread.id), open)
            }
            Item::Review(i) => {
                let review = &pull.said[i];
                (format!("review {} {}", review.said.who, review.said.when), false)
            }
            Item::Resolved | Item::Note | Item::Agent => return None,
        })
    }

    /// Nothing for what cannot be.
    pub fn picked(&self, item: Item) -> Option<bool> {
        let (id, picked) = self.mark(item)?;
        Some(self.turned.get(&id).copied().unwrap_or(picked))
    }

    fn turn(&mut self, item: Item, to: bool) {
        if let Some((id, _)) = self.mark(item) {
            self.turned.insert(id, to);
        }
    }

    fn chosen(&self) -> Vec<Item> {
        let items = self.items(true).into_iter();
        items.filter(|item| self.picked(*item) == Some(true)).collect()
    }

    /// What people said first, and then what failed, in the order every client writes them.
    fn message(&self) -> Option<String> {
        let pull = self.pull.as_ref()?;
        let chosen = self.chosen();
        let of = |wanted: fn(Item) -> bool| chosen.iter().copied().filter(move |item| wanted(*item));
        let things: Vec<Thing> = of(|item| matches!(item, Item::Thread(_)))
            .chain(of(|item| matches!(item, Item::Review(_))))
            .chain(of(|item| matches!(item, Item::Check(_))))
            .filter_map(|item| match item {
                Item::Thread(i) => Some(Thing::Thread(&pull.threads[i])),
                Item::Review(i) => Some(Thing::Review(&pull.said[i])),
                Item::Check(i) => Some(Thing::Check(&pull.failing[i])),
                _ => None,
            })
            .collect();
        (!things.is_empty()).then(|| message(pull, &things, &self.note))
    }

    /// Whether what it says is of a pull request somebody could still push to.
    pub fn open(&self) -> Option<&BranchPull> {
        let open = |pull: &&BranchPull| matches!(pull.state.as_str(), "open" | "draft");
        self.pull.as_ref().filter(open)
    }
}

impl Files {
    /// The branch here as the hub would be asked about it.
    fn branch_here(&self) -> Option<(String, String)> {
        let repo = self.known()?;
        let state = self.git.client.state();
        let caps = state.caps();
        let asked = (repo.repo.clone()?, repo.branch.clone()?);
        (caps.prs_one && caps.manage && !asked.0.is_empty()).then_some(asked)
    }

    /// Whether there is anything to say of one on the page that is up.
    pub(super) fn pulls_here(&self) -> bool {
        self.branch_here().is_some_and(|of| of == self.git.pulling.on.of)
    }

    pub(super) fn tick_pull(&mut self) {
        while let Ok((at, how)) = self.git.pulling.answers.try_recv() {
            self.pull_told(at, how);
        }
        if !matches!(
            self.here().map(|place| &place.seen),
            Some(Seen::Repo(_) | Seen::Pull(_))
        ) {
            return;
        }
        let of = self.branch_here();
        let known = self.known().is_some();
        let pulling = &mut self.git.pulling;
        match of {
            Some(of) => {
                if pulling.on.of != of {
                    pulling.on = Standing {
                        of,
                        ..Standing::default()
                    };
                }
                if self.git.client.connected() && pulling.on.ask.due(Instant::now(), AGAIN) {
                    pulling.ask(&self.git.client, false);
                }
            }
            // Its summary may only not have come yet.
            None if known => pulling.on = Standing::default(),
            None => return,
        }
        let line = self.pulls_here().then(|| self.git.pulling.on.line()).flatten();
        if let Some(Seen::Repo(view)) = self.view() {
            view.github(line);
        }
    }

    /// Past what the hub has held for half a minute.
    pub(super) fn ask_pull_fresh(&mut self) {
        if self.pulls_here() && self.git.client.connected() {
            self.git.pulling.ask(&self.git.client, true);
        }
    }

    fn pull_told(&mut self, at: Instant, how: Result<Managed, ManageError>) {
        let on = &mut self.git.pulling.on;
        if !on.ask.answers(at) {
            return;
        }
        match how {
            Ok(answer) => {
                on.ask.told();
                on.pull = answer.pull.map(cleaned);
            }
            // The socket went with it, and a new one is asked at once.
            Err(ManageError::Offline) => on.ask.lost(),
            Err(ManageError::Refused { message, .. }) => on.ask.refused(crate::pulls::clean(&message)),
            Err(why) => on.ask.refused(why.to_string()),
        }
    }

    pub(super) fn open_pull(&mut self) {
        if !self.pulls_here() {
            return self.note("nothing here is known to be on GitHub");
        }
        if self.git.pulling.on.pull.is_none() {
            let on = &self.git.pulling.on;
            let why = match (on.ask.trouble(), on.ask.waiting()) {
                (Some(why), _) => format!("GitHub · {why}"),
                (None, true) => "still asking GitHub".into(),
                (None, false) => "this branch has no pull request".into(),
            };
            return self.note(why);
        }
        if let Some(root) = self.root() {
            self.go(Ask::Pull(root));
        }
    }

    pub(super) fn open_on_github(&mut self, url: &str) {
        match opens(url) {
            true => self.says.push(Say::Open(url.into())),
            false => self.note("that has no https address, so it is not opened"),
        }
    }

    fn pull_item(&self) -> Option<Item> {
        let Some(Seen::Pull(view)) = self.here().map(|place| &place.seen) else {
            return None;
        };
        let items = self.git.pulling.on.items(view.resolved);
        items.get(view.at.min(items.len() - 1)).copied()
    }

    pub(super) fn pull_step(&mut self, by: isize) {
        let on = &self.git.pulling.on;
        if let Some(Seen::Pull(view)) = self.places.last_mut().map(|place| &mut place.seen) {
            if let Some(reading) = view.reading.as_mut() {
                reading.top = reading.top.saturating_add_signed(by);
                return;
            }
            let last = on.items(view.resolved).len() - 1;
            view.at = view.at.min(last).saturating_add_signed(by).min(last);
        }
    }

    /// Whether a message is up, which has every key until it has gone or been put away.
    pub(super) fn reads_message(&self) -> bool {
        matches!(self.here().map(|place| &place.seen), Some(Seen::Pull(view)) if view.reading.is_some())
    }

    pub(super) fn message_key(&mut self, key: KeyEvent) {
        let page = isize::from(self.body.height as i16).saturating_sub(2).max(1);
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.pull_step(1),
            KeyCode::Up | KeyCode::Char('k') => self.pull_step(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.pull_step(page),
            KeyCode::PageUp => self.pull_step(-page),
            KeyCode::Enter => self.send_message(),
            KeyCode::Esc | KeyCode::Char('q') => {
                if let Some(Seen::Pull(view)) = self.view() {
                    view.reading = None;
                }
            }
            _ => {}
        }
    }

    pub(super) fn pull_key(&mut self, code: KeyCode) {
        let item = self.pull_item();
        match (code, item) {
            (KeyCode::Char(' ' | 'x'), Some(item)) => self.pull_turn(item),
            (KeyCode::Enter, Some(item)) => self.pull_enter(item),
            (KeyCode::Char('m'), _) => {
                let note = self.git.pulling.on.note.clone();
                self.git.form = Some(Form::new(About::PullNote, "said after it", vec![("", note)]));
            }
            (KeyCode::Char('a'), _) => self.pick_agent(),
            (KeyCode::Char('s'), _) => self.read_message(),
            (KeyCode::Char('O'), _) => {
                if let Some(url) = self.git.pulling.on.pull.as_ref().map(|pull| pull.url.clone()) {
                    self.open_on_github(&url);
                }
            }
            _ => {}
        }
    }

    pub(super) fn keep_pull_note(&mut self, note: String) {
        let on = &mut self.git.pulling.on;
        on.note = note;
        if let Some(Seen::Pull(view)) = self.places.last_mut().map(|place| &mut place.seen) {
            let items = on.items(view.resolved);
            view.at = items
                .iter()
                .position(|item| *item == Item::Note)
                .unwrap_or_default();
        }
    }

    fn pull_turn(&mut self, item: Item) {
        let on = &mut self.git.pulling.on;
        if let Some(picked) = on.picked(item) {
            on.turn(item, !picked);
        }
    }

    fn pull_enter(&mut self, item: Item) {
        let Some(pull) = &self.git.pulling.on.pull else {
            return;
        };
        match item {
            Item::Thread(i) => {
                let thread = &pull.threads[i];
                let line = thread.line.filter(|_| thread.side != "old");
                if let Some(root) = self.root() {
                    let path = join(&root, &thread.path);
                    self.go(Ask::File { path, line });
                }
            }
            Item::Review(i) => {
                let url = pull.said[i].url.clone();
                self.open_on_github(&url);
            }
            Item::Check(i) => {
                let url = pull.failing[i].url.clone().unwrap_or_default();
                self.open_on_github(&url);
            }
            Item::Resolved => {
                if let Some(Seen::Pull(view)) = self.view() {
                    view.resolved = !view.resolved;
                    // Onto the first of them, which may be out of sight.
                    view.at += usize::from(view.resolved);
                }
            }
            Item::Note => self.pull_key(KeyCode::Char('m')),
            Item::Agent => self.pick_agent(),
        }
    }

    pub(super) fn pull_click(&mut self, row: u16) {
        let Some(Seen::Pull(view)) = self.view() else {
            return;
        };
        let found = view.rows.get(usize::from(row)).copied().flatten();
        let (Some(at), None) = (found, &view.reading) else {
            return;
        };
        view.at = at;
        match self.pull_item() {
            Some(item) if self.git.pulling.on.picked(item).is_some() => self.pull_turn(item),
            Some(item) => self.pull_enter(item),
            None => {}
        }
    }

    fn read_message(&mut self) {
        let Some(text) = self.git.pulling.on.message() else {
            return self.note("nothing is picked: space picks what the cursor is on");
        };
        if self.addressee().is_some()
            && let Some(Seen::Pull(view)) = self.view()
        {
            view.reading = Some(Reading { text, top: 0 });
        }
    }

    fn send_message(&mut self) {
        let Some(Seen::Pull(view)) = self.here().map(|place| &place.seen) else {
            return;
        };
        let Some(text) = view.reading.as_ref().map(|reading| reading.text.clone()) else {
            return;
        };
        if let Some(pane) = self.addressee() {
            self.says.push(Say::Review { pane, text });
        }
    }

    /// The agent has it, so none of it is picked any more.
    pub(super) fn message_sent(&mut self) {
        let on = &mut self.git.pulling.on;
        for item in on.chosen() {
            on.turn(item, false);
        }
        on.note.clear();
        if let Some(Seen::Pull(view)) = self.view() {
            view.reading = None;
        }
    }
}
