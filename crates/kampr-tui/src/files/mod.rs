//! The files of a machine in the herd: its folders, what is in a file, and what git says of both.

mod dir;
mod draw;
mod encoding;
mod form;
mod git;
mod load;
mod picker;
mod pull;
mod pull_message;
mod pull_page;
mod readings;
mod repo;
mod review;
mod text;
mod transfer;
pub(crate) mod wire;
mod zip;

use crate::diff::{self, Did, DiffView, Mode};
use crate::field::Field;
use crate::image::{Attachment, Images, image_mime};
use crate::review::Comment;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use dir::{DirView, Sort};
use git::Git;
use kampr_client::git::{Change, Reading, Repo};
use kampr_client::{Api, Client};
use load::{Got, Landed, Loader, route};
use pull::PullView;
use ratatui::layout::Rect;
use repo::RepoView;
use review::ReviewView;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use text::TextView;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use transfer::{Ended, Transfer};
use wire::{base, id, join, parent, stands};

pub use load::{Ask, Which};

const QUICK: Duration = Duration::from_secs(30);
/// A request's timeout covers its whole body, and a big file takes as long as the link does.
const LONG: Duration = Duration::from_secs(6 * 60 * 60);
const WHEEL: isize = 3;
/// How many files' changes are read at once.
const MANY: usize = 200;

/// How this desk likes its files shown, kept between launches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ways {
    pub diff: Mode,
    pub hidden: bool,
    pub sort: Sort,
}

/// What the browser has to tell the app that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Say {
    Note(String),
    Copy {
        text: String,
        what: String,
    },
    Ways(Ways),
    /// An address to open now, and one to offer.
    Open(String),
    Offer(String),
    /// A review, for the agent in this pane.
    Review {
        pane: String,
        text: String,
    },
    /// Pixels that were drawn are not wanted any more.
    Wipe,
}

enum Seen {
    Waiting,
    Failed(String),
    Dir(DirView),
    Text(TextView),
    Picture(String),
    Binary(u64),
    Repo(RepoView),
    Patch(DiffView),
    Review(ReviewView),
    Pull(PullView),
}

struct Place {
    ticket: u64,
    ask: Ask,
    seen: Seen,
    /// The repository was written to since this was read.
    stale: bool,
    /// It is being read again, so what is on screen may not be what is there.
    reading: bool,
    /// The comment this was opened to read, until it is found.
    goal: Option<Comment>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Typing {
    Goto,
    Find,
    Upload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Spot {
    Key(KeyEvent),
    Dir(String),
}

pub struct Files {
    pub node: String,
    machine: String,
    loader: Loader,
    long: Api,
    landed: UnboundedReceiver<Landed>,
    ended: UnboundedReceiver<Ended>,
    end: UnboundedSender<Ended>,
    transfers: Vec<Transfer>,
    git: Git,
    saves: PathBuf,
    ways: Ways,
    home: Option<String>,
    places: Vec<Place>,
    tickets: u64,
    prompt: Option<(Typing, Field)>,
    says: Vec<Say>,
    theme: Theme,
    body: Rect,
    spots: Vec<(Rect, Spot)>,
}

impl Files {
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one thing the app knows and this does not"
    )]
    pub fn open(
        client: &Arc<Client>,
        node: &str,
        machine: &str,
        ask: Ask,
        ways: Ways,
        saves: PathBuf,
        config: Option<PathBuf>,
        theme: Theme,
    ) -> Option<Self> {
        let session = client.session();
        let (out, landed) = unbounded_channel();
        let (end, ended) = unbounded_channel();
        let mut files = Self {
            node: node.into(),
            machine: machine.into(),
            loader: Loader {
                api: Api::new(session, QUICK).ok()?,
                node: node.into(),
                out,
            },
            long: Api::new(session, LONG).ok()?,
            landed,
            ended,
            end,
            transfers: Vec::new(),
            git: Git::new(client, config),
            saves,
            ways,
            home: None,
            places: Vec::new(),
            tickets: 0,
            prompt: None,
            says: Vec::new(),
            theme,
            body: Rect::default(),
            spots: Vec::new(),
        };
        files.go(ask);
        Some(files)
    }

    /// Whether the last place was left, which is how the browser is closed.
    pub fn closed(&self) -> bool {
        self.places.is_empty()
    }

    pub fn busy(&self) -> bool {
        !self.transfers.is_empty() || self.git.writing.is_some()
    }

    pub fn says(&mut self) -> Vec<Say> {
        std::mem::take(&mut self.says)
    }

    fn note(&mut self, said: impl Into<String>) {
        self.says.push(Say::Note(said.into()));
    }

    /// Goes to a place, or back to it where it is the one just left.
    pub fn go(&mut self, ask: Ask) {
        self.says.push(Say::Wipe);
        self.prompt = None;
        let before = self.places.len().checked_sub(2).map(|at| &self.places[at].ask);
        if before == Some(&ask) {
            return self.back();
        }
        self.tickets += 1;
        let ticket = self.tickets;
        let seen = self.load(ticket, &ask);
        self.places.push(Place {
            ticket,
            ask,
            seen,
            stale: false,
            reading: false,
            goal: None,
        });
    }

    fn load(&self, ticket: u64, ask: &Ask) -> Seen {
        if let Ask::File { path, .. } = ask
            && image_mime(path).is_some()
        {
            return Seen::Picture(path.clone());
        }
        if let Ask::Review(root) = ask {
            self.loader.known(root.clone());
            return Seen::Review(ReviewView::default());
        }
        if let Ask::Pull(root) = ask {
            self.loader.known(root.clone());
            return Seen::Pull(PullView::default());
        }
        self.loader.ask(ticket, ask.clone());
        Seen::Waiting
    }

    fn back(&mut self) {
        self.places.pop();
        self.says.push(Say::Wipe);
        if self.here().is_some_and(|place| place.stale) {
            self.refresh();
        }
    }

    fn here(&self) -> Option<&Place> {
        self.places.last()
    }

    fn view(&mut self) -> Option<&mut Seen> {
        self.places.last_mut().map(|place| &mut place.seen)
    }

    fn refresh(&mut self) {
        let Some(place) = self.places.last() else { return };
        let (mut ticket, ask) = (place.ticket, place.ask.clone());
        // An answer to what this place asked before would be taken for the answer to what it asks now. A
        // folder asks for other things under the same ticket, and its listing is the same either way.
        if !matches!(ask, Ask::Dir(_)) {
            self.tickets += 1;
            ticket = self.tickets;
        }
        let seen = self.load(ticket, &ask);
        if let Some(place) = self.places.last_mut() {
            place.ticket = ticket;
            place.reading = matches!(seen, Seen::Waiting);
        }
        // What is on screen stays, with the place held in it, until the new one is here.
        if let Some(place) = self.places.last_mut()
            && !matches!(
                place.seen,
                Seen::Dir(_) | Seen::Repo(_) | Seen::Patch(_) | Seen::Review(_) | Seen::Pull(_)
            )
        {
            place.seen = seen;
        }
        self.says.push(Say::Wipe);
    }

    /// Takes in what has come, and asks for whatever the view now needs.
    pub fn tick(&mut self) {
        while let Ok(landed) = self.landed.try_recv() {
            self.land(landed);
        }
        while let Ok(ended) = self.ended.try_recv() {
            self.finish(ended);
        }
        self.tick_git();
        self.tick_pull();
        let loader = self.loader.clone();
        let Some(place) = self.places.last_mut() else {
            return;
        };
        let ticket = place.ticket;
        match &mut place.seen {
            Seen::Dir(view) => {
                if let Some(query) = view.due() {
                    loader.names(ticket, view.listing.path.clone(), query);
                }
            }
            Seen::Text(view) => {
                if let Some(from) = view.wants() {
                    loader.slice(ticket, view.path.clone(), from);
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, ended: Ended) {
        if let Some(at) = self
            .transfers
            .iter()
            .position(|t| t.name == ended.name && t.up == ended.up)
        {
            self.transfers.remove(at);
        }
        match ended.how {
            Ok(said) => {
                self.note(said);
                if ended.up
                    && matches!(
                        self.here(),
                        Some(Place {
                            seen: Seen::Dir(_),
                            ..
                        })
                    )
                {
                    self.refresh();
                }
            }
            Err(why) => self.note(format!("{} · {why}", ended.name)),
        }
    }

    fn land(&mut self, landed: Landed) {
        match landed.got {
            Got::Known(repo) => {
                self.git.repos.insert(repo.root.clone(), repo);
                self.name_commit();
                return self.tell_patches();
            }
            Got::LastMessage(said) => return self.last_message(&said),
            _ => {}
        }
        let Some(at) = self.places.iter().position(|p| p.ticket == landed.ticket) else {
            return;
        };
        if let Got::Instead(ask) = landed.got {
            let seen = self.load(landed.ticket, &ask);
            self.places[at].ask = ask;
            self.places[at].seen = seen;
            return;
        }
        if let Got::Dir(listing) = &landed.got
            && listing.home.is_some()
        {
            self.home.clone_from(&listing.home);
        }
        let from = at.checked_sub(1).and_then(|at| match &self.places[at].ask {
            Ask::Dir(path) => Some(base(path).to_owned()),
            _ => None,
        });
        let ways = self.ways;
        let place = &mut self.places[at];
        // Once the last of a file's changes has been staged from here there is nothing left to read.
        let emptied = matches!(&landed.got, Got::Patch(patch) if patch.is_empty())
            || matches!(landed.got, Got::Failed(_));
        if emptied && place.stale && matches!(place.seen, Seen::Patch(_)) {
            if at + 1 == self.places.len() {
                self.back();
            } else {
                self.places.remove(at);
            }
            return;
        }
        (place.stale, place.reading) = (false, false);
        let seen = std::mem::replace(&mut place.seen, Seen::Waiting);
        place.seen = match (landed.got, seen) {
            (Got::Dir(listing), Seen::Dir(mut view)) => {
                view.listing = listing;
                Seen::Dir(view)
            }
            (Got::Dir(listing), _) => {
                // Named as the node names it, so going up from `~` is a place like any other.
                place.ask = Ask::Dir(listing.path.clone());
                Seen::Dir(DirView::new(listing, from.as_deref(), &ways))
            }
            (Got::Names { query, names }, mut seen) => {
                if let Seen::Dir(view) = &mut seen {
                    view.named(&query, names);
                }
                seen
            }
            (Got::Slice { start, bytes, total }, Seen::Text(mut view)) => {
                view.append(start, &bytes, total);
                Seen::Text(view)
            }
            (Got::Slice { bytes, total, .. }, _) => {
                let (path, line) = match &place.ask {
                    Ask::File { path, line } => (path.clone(), *line),
                    _ => return,
                };
                match TextView::new(&path, bytes, total, line) {
                    Some(view) => Seen::Text(view),
                    None => Seen::Binary(total),
                }
            }
            (Got::Archive { held, total }, _) => match &place.ask {
                Ask::File { path, .. } => Seen::Text(TextView::archive(path, &held, total)),
                _ => return,
            },
            (Got::Repo(repo), seen) => {
                self.git.repos.insert(repo.root.clone(), repo.clone());
                match seen {
                    Seen::Repo(mut view) => {
                        view.again(repo);
                        Seen::Repo(view)
                    }
                    _ => Seen::Repo(RepoView::new(repo)),
                }
            }
            (Got::Patch(patch), Seen::Patch(mut view)) => {
                view.again(&patch);
                Seen::Patch(view)
            }
            (Got::Patch(patch), _) => Seen::Patch(DiffView::new(&patch, ways.diff)),
            // What is already here is still worth reading.
            (Got::Failed(_), Seen::Text(mut view)) => {
                view.failed();
                Seen::Text(view)
            }
            (Got::Failed(why), seen @ (Seen::Dir(_) | Seen::Repo(_))) => {
                self.says.push(Say::Note(why));
                seen
            }
            (Got::Failed(why), _) => Seen::Failed(why),
            (Got::Instead(_) | Got::Known(_) | Got::LastMessage(_), seen) => seen,
        };
        if matches!(place.seen, Seen::Patch(_) | Seen::Repo(_)) {
            self.tell_patches();
            self.name_commit();
            if self.of().is_none()
                && let Some(root) = self.root()
            {
                self.loader.known(root);
            }
        }
        let (body, theme) = (self.body, self.theme);
        if let Some(place) = self.places.get_mut(at)
            && let Seen::Patch(view) = &mut place.seen
            && let Some(comment) = place.goal.take()
        {
            view.go(&comment, body, &theme);
        }
    }

    /// The file or folder this place is about.
    fn path(&self) -> Option<String> {
        Some(match &self.here()?.ask {
            Ask::Dir(path) | Ask::Repo(path) | Ask::File { path, .. } | Ask::Look { path, .. } => {
                path.clone()
            }
            Ask::Changes { root, paths, .. } => match paths.as_slice() {
                [path] => path.clone(),
                _ => root.clone(),
            },
            Ask::Made { root, .. } | Ask::Review(root) | Ask::Pull(root) => root.clone(),
        })
    }

    pub fn key(&mut self, key: KeyEvent) {
        if self.git.over() {
            return self.over_key(key);
        }
        if self.prompt.is_some() {
            return self.prompt_key(key);
        }
        if let Some(Seen::Dir(view)) = self.view()
            && view.typing
        {
            return self.filter_key(key);
        }
        if self.reads_message() {
            return self.message_key(key);
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return;
        }
        if self.git_key(key) {
            return;
        }
        match key.code {
            KeyCode::Char('q') => {
                self.places.clear();
                self.says.push(Say::Wipe);
            }
            KeyCode::Esc => match self.view() {
                Some(Seen::Dir(view)) if !view.filter.is_empty() => view.clear(),
                Some(Seen::Patch(view)) => {
                    if !view.step_out() {
                        self.back();
                    }
                }
                _ => self.back(),
            },
            KeyCode::Char('r') => {
                self.refresh();
                self.ask_pull_fresh();
            }
            KeyCode::Char(':') => self.prompt = Some((Typing::Goto, Field::default())),
            KeyCode::Char('~') => self.go(Ask::Dir("~".into())),
            KeyCode::Char('y') => self.copy_path(),
            KeyCode::Char('Y') => self.copy_all(),
            KeyCode::Char('d') => self.save(),
            KeyCode::Char('c') => self.changes(),
            KeyCode::Char('f') => self.folder(),
            KeyCode::Char('/') => match self.view() {
                Some(Seen::Dir(view)) => view.typing = true,
                Some(Seen::Text(_) | Seen::Patch(_)) => self.prompt = Some((Typing::Find, Field::default())),
                _ => {}
            },
            _ => self.view_key(key),
        }
    }

    fn view_key(&mut self, key: KeyEvent) {
        let theme = self.theme;
        let page = isize::from(self.body.height as i16).saturating_sub(2).max(1);
        let step = match key.code {
            KeyCode::Down | KeyCode::Char('j') => Some(1),
            KeyCode::Up | KeyCode::Char('k') => Some(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => Some(page),
            KeyCode::PageUp => Some(-page),
            KeyCode::Home | KeyCode::Char('g') => Some(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => Some(isize::MAX / 2),
            _ => None,
        };
        let ways = self.ways;
        match self.view() {
            Some(Seen::Dir(view)) => match (step, key.code) {
                (Some(by), _) => view.step(by, &ways),
                (_, KeyCode::Enter | KeyCode::Right | KeyCode::Char('l')) => {
                    let pick = view.picked(&ways);
                    self.enter(pick);
                }
                (_, KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h')) => {
                    if let Some(up) = view.listing.parent.clone() {
                        self.go(Ask::Dir(up));
                    }
                }
                (_, KeyCode::Char('.')) => self.like(Ways {
                    hidden: !ways.hidden,
                    ..ways
                }),
                (_, KeyCode::Char('s')) => self.like(Ways {
                    sort: ways.sort.next(),
                    ..ways
                }),
                (_, KeyCode::Char('u')) => self.prompt = Some((Typing::Upload, Field::default())),
                _ => {}
            },
            Some(Seen::Repo(view)) => match (step, key.code) {
                (Some(by), _) => view.step(by),
                (_, KeyCode::Enter | KeyCode::Right | KeyCode::Char('l')) => {
                    let pick = view.picked();
                    self.enter_repo(pick);
                }
                (_, KeyCode::Char('a')) => self.every(Which::All),
                (_, KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h')) => self.back(),
                _ => {}
            },
            Some(Seen::Text(view)) => {
                if !view.key(key, &theme) && key.code == KeyCode::Backspace {
                    self.back();
                }
            }
            Some(Seen::Patch(view)) => match key.code {
                KeyCode::Char('a') => self.other_changes(),
                KeyCode::Char('.') => view.find_next(true),
                KeyCode::Char(',') => view.find_next(false),
                KeyCode::Backspace => self.back(),
                _ => {
                    let did = view.key(key);
                    self.did(did);
                }
            },
            Some(Seen::Pull(_)) if key.code == KeyCode::Char(' ') => self.pull_key(key.code),
            _ if key.code == KeyCode::Backspace => self.back(),
            Some(Seen::Failed(_)) if key.code == KeyCode::Char('a') => self.other_changes(),
            Some(Seen::Review(_)) => match step {
                Some(by) => self.review_step(by),
                None => self.review_key(key.code),
            },
            Some(Seen::Pull(_)) => match step {
                Some(by) => self.pull_step(by),
                None => self.pull_key(key.code),
            },
            _ => {}
        }
    }

    fn like(&mut self, ways: Ways) {
        self.ways = ways;
        self.says.push(Say::Ways(ways));
    }

    fn did(&mut self, did: Did) {
        match did {
            Did::Nothing | Did::Moved => {}
            Did::Comment(lines) => self.comment_on(lines),
            Did::Edit(at) => self.edit_comment(at),
            Did::Read(file, read) => self.tick_read(file, read),
            Did::Mode(diff) => {
                self.like(Ways { diff, ..self.ways });
                if diff != diff.at(self.body.width.into()) {
                    let need = diff::SPLIT_MIN;
                    self.note(format!("side by side once there are {need} columns"));
                }
            }
            Did::Open(path, line) => {
                let path = match self.here().map(|place| &place.ask) {
                    Some(Ask::Changes { root, .. } | Ask::Made { root, .. }) => join(root, &path),
                    _ => return,
                };
                self.go(Ask::File { path, line });
            }
        }
    }

    fn enter(&mut self, pick: Option<dir::Pick>) {
        match pick {
            Some(dir::Pick::Dir(path)) => self.go(Ask::Dir(path)),
            Some(dir::Pick::File(path)) => self.go(Ask::File { path, line: None }),
            None => {}
        }
    }

    fn enter_repo(&mut self, pick: Option<repo::Pick>) {
        let Some(root) = self.repo().map(|repo| repo.root.clone()) else {
            return;
        };
        match pick {
            Some(repo::Pick::Change(path, which)) => self.go(Ask::Changes {
                root,
                paths: vec![path],
                which,
                reading: Reading::default(),
            }),
            Some(repo::Pick::File(path)) => self.go(Ask::File { path, line: None }),
            Some(repo::Pick::Commit(sha)) => self.go(Ask::Made {
                root,
                sha: Some(sha),
                reading: Reading::default(),
            }),
            Some(repo::Pick::Github) => self.open_pull(),
            Some(repo::Pick::Branch) => self.since_base(),
            Some(repo::Pick::Every(which)) => self.every(which),
            None => {}
        }
    }

    fn repo(&self) -> Option<&Repo> {
        match &self.here()?.seen {
            Seen::Repo(view) => Some(&view.repo),
            _ => None,
        }
    }

    /// The whole tree's changes, a request for each file: the node has no diff of a folder.
    fn every(&mut self, which: Which) {
        let Some(repo) = self.repo() else { return };
        let wanted = |c: &&Change| match which {
            Which::All => c.staged != "?",
            Which::Staged => stands(&c.staged),
            Which::Unstaged => stands(&c.unstaged),
        };
        let root = repo.root.clone();
        let mut paths: Vec<String> = repo
            .changes
            .iter()
            .filter(wanted)
            .map(|c| c.abs.clone())
            .collect();
        if paths.len() > MANY {
            self.note(format!("the first {MANY} of {} files", paths.len()));
            paths.truncate(MANY);
        }
        match paths.is_empty() {
            true => self.note("git has nothing to compare here"),
            false => self.go(Ask::Changes {
                root,
                paths,
                which,
                reading: Reading::default(),
            }),
        }
    }

    fn other_changes(&mut self) {
        match self.places.last_mut().map(|place| &mut place.ask) {
            Some(Ask::Changes { which, .. }) => *which = which.next(),
            _ => return,
        }
        self.refresh();
    }

    /// From a folder to what git says of it, and from a file to what has changed in it.
    fn changes(&mut self) {
        let Some(place) = self.here() else { return };
        match &place.ask {
            Ask::Dir(path) => self.go(Ask::Repo(path.clone())),
            Ask::File { path, .. } => self.go(Ask::Changes {
                root: String::new(),
                paths: vec![path.clone()],
                which: Which::All,
                reading: Reading::default(),
            }),
            Ask::Repo(_) => self.every(Which::All),
            _ => {}
        }
    }

    fn folder(&mut self) {
        if let Some(path) = self.path() {
            let dir = match self.here().map(|place| &place.ask) {
                Some(Ask::Repo(_) | Ask::Made { .. } | Ask::Review(_) | Ask::Pull(_)) => path,
                _ => parent(&path).to_owned(),
            };
            self.go(Ask::Dir(dir));
        }
    }

    /// The row the cursor is on in a folder, and otherwise the place itself.
    fn chosen(&self) -> Option<dir::Pick> {
        match self.here()? {
            Place {
                seen: Seen::Dir(view),
                ..
            } => view.picked(&self.ways),
            Place {
                ask: Ask::File { path, .. },
                ..
            } => Some(dir::Pick::File(path.clone())),
            _ => self.path().map(dir::Pick::Dir),
        }
    }

    fn copy_path(&mut self) {
        if let Some(text) = self.chosen().map(|pick| pick.path().to_owned()) {
            let what = text.clone();
            self.says.push(Say::Copy { text, what });
        }
    }

    fn copy_all(&mut self) {
        if let Some(Place {
            seen: Seen::Text(view),
            ..
        }) = self.here()
        {
            let text = view.text().to_owned();
            let what = format!("{} lines", text.lines().count());
            self.says.push(Say::Copy { text, what });
        }
    }

    fn save(&mut self) {
        let (fields, name) = match self.chosen() {
            Some(dir::Pick::File(path)) => (["file", &path].map(str::to_owned), base(&path).to_owned()),
            Some(dir::Pick::Dir(path)) => (["zip", &path].map(str::to_owned), format!("{}.zip", base(&path))),
            None => return,
        };
        let route = route(&self.node, &fields.each_ref().map(String::as_str));
        self.note(format!("saving {name}"));
        let transfer = transfer::save(
            self.long.clone(),
            route,
            self.saves.clone(),
            name,
            self.end.clone(),
        );
        self.transfers.push(transfer);
    }

    fn upload(&mut self, said: &str) {
        let Some(Place {
            ask: Ask::Dir(dir), ..
        }) = self.here()
        else {
            return;
        };
        let dir = dir.clone();
        for path in crate::picture::paths(said) {
            let from = local(&path);
            if !from.is_file() {
                self.note(format!("{} is no file on this machine", from.display()));
                continue;
            }
            let transfer = transfer::send(self.long.clone(), &self.node, dir.clone(), from, self.end.clone());
            self.note(transfer.said());
            self.transfers.push(transfer);
        }
    }

    fn filter_key(&mut self, key: KeyEvent) {
        let ways = self.ways;
        let Some(Seen::Dir(view)) = self.view() else {
            return;
        };
        match key.code {
            KeyCode::Esc => view.clear(),
            KeyCode::Tab => view.typing = false,
            KeyCode::Up => view.step(-1, &ways),
            KeyCode::Down => view.step(1, &ways),
            KeyCode::Enter => {
                view.typing = false;
                let pick = view.picked(&ways);
                self.enter(pick);
            }
            _ => {
                let before = view.filter.text().to_owned();
                view.filter.key(key);
                if view.filter.text() != before {
                    view.filtered();
                }
            }
        }
    }

    fn prompt_key(&mut self, key: KeyEvent) {
        let Some((typing, field)) = self.prompt.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.prompt = None,
            KeyCode::Enter => {
                let (typing, said) = (*typing, field.text().trim().to_owned());
                self.prompt = None;
                self.typed(typing, &said);
            }
            _ => {
                field.key(key);
            }
        }
    }

    fn typed(&mut self, typing: Typing, said: &str) {
        match typing {
            Typing::Find => {
                let found = match self.view() {
                    Some(Seen::Text(view)) => view.find(said),
                    Some(Seen::Patch(view)) => view.find(said),
                    _ => return,
                };
                match (said.is_empty(), found) {
                    (true, _) => {}
                    (_, 0) => self.note(format!("nothing here says {said}")),
                    (_, 1) => self.note("on 1 line"),
                    (_, n) => self.note(format!("on {n} lines")),
                }
            }
            Typing::Upload => self.upload(said),
            Typing::Goto => {
                if said.is_empty() {
                    return;
                }
                if let (Ok(line), Some(Seen::Text(view))) = (said.parse(), self.view()) {
                    view.go(line);
                    return;
                }
                let near = match self.here().map(|place| &place.ask) {
                    Some(Ask::Dir(path) | Ask::Repo(path)) => path.clone(),
                    _ => self
                        .path()
                        .map(|path| parent(&path).to_owned())
                        .unwrap_or_default(),
                };
                let (path, line) = place_in(said);
                self.go(Ask::Look { path, near, line });
            }
        }
    }

    pub fn paste(&mut self, data: &str) {
        if let Some(form) = self.git.form.as_mut() {
            return form.paste(data);
        }
        let line = data.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(picker) = self.git.picker.as_mut() {
            return picker.paste(&line);
        }
        if let Some((_, field)) = self.prompt.as_mut() {
            field.insert_str(&line);
            return;
        }
        match self.view() {
            Some(Seen::Dir(view)) if view.typing => {
                view.filter.insert_str(&line);
                view.filtered();
            }
            // What a terminal pastes for a file dropped on it, sent once enter says so.
            Some(Seen::Dir(_)) if crate::picture::paths(&line).iter().any(|p| local(p).is_file()) => {
                self.prompt = Some((Typing::Upload, Field::from(line.as_str())));
            }
            _ => {}
        }
    }

    pub fn wheel(&mut self, up: bool) {
        let by = if up { -WHEEL } else { WHEEL };
        let (ways, theme) = (self.ways, self.theme);
        if let Some(picker) = self.git.picker.as_mut() {
            return picker.wheel(up);
        }
        if self.git.over() {
            let code = if up { KeyCode::Up } else { KeyCode::Down };
            if self.git.report.is_some() {
                self.over_key(code.into());
            }
            return;
        }
        match self.view() {
            Some(Seen::Pull(view)) if view.reading.is_some() => self.pull_step(by),
            Some(Seen::Pull(_)) => self.pull_step(by.signum()),
            Some(Seen::Review(_)) => self.review_step(by.signum()),
            Some(Seen::Dir(view)) => view.step(by, &ways),
            Some(Seen::Repo(view)) => view.step(by),
            Some(Seen::Text(view)) => view.scroll(by, &theme),
            Some(Seen::Patch(view)) => view.scroll(by),
            _ => {}
        }
    }

    pub fn click(&mut self, col: u16, row: u16) {
        let at = ratatui::layout::Position::new(col, row);
        let spot = self.spots.iter().find(|(rect, _)| rect.contains(at));
        match spot.map(|(_, spot)| spot.clone()) {
            Some(Spot::Key(key)) => return self.key(key),
            Some(Spot::Dir(path)) => return self.go(Ask::Dir(path)),
            None => {}
        }
        if let Some(picker) = self.git.picker.as_ref() {
            let (of, picked) = (picker.of, picker.click(at));
            return self.picked(of, picked);
        }
        if self.git.over() || !self.body.contains(at) {
            return;
        }
        let row = row - self.body.y;
        let ways = self.ways;
        match self.view() {
            Some(Seen::Dir(view)) => {
                let pick = view.pick_at(row, &ways);
                self.enter(pick);
            }
            Some(Seen::Repo(view)) => {
                let pick = view.pick_at(row);
                self.enter_repo(pick);
            }
            Some(Seen::Patch(view)) => {
                let did = view.click(row);
                self.did(did);
            }
            Some(Seen::Review(_)) => self.review_click(row),
            Some(Seen::Pull(_)) => self.pull_click(row),
            _ => {}
        }
    }

    /// The button is still down, and has moved to another row.
    pub fn drag(&mut self, row: u16) {
        let row = i32::from(row) - i32::from(self.body.y);
        if self.git.over() {
            return;
        }
        if let Some(Seen::Patch(view)) = self.view() {
            view.drag(row);
        }
    }

    fn anchor(&self) -> String {
        format!("{}/_", self.node)
    }

    fn picture(&self, images: &mut Images, path: &str) -> String {
        let id = id(&["file", path]);
        images.request(
            &self.anchor(),
            &Attachment {
                id: id.clone(),
                kind: "image".into(),
                mime: image_mime(path).map(str::to_owned),
                bytes: None,
                name: Some(base(path).to_owned()),
            },
        );
        id
    }
}

/// `~` is this machine's here, not the other's.
fn local(path: &str) -> PathBuf {
    let path = path.strip_prefix("file://").unwrap_or(path);
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// A path as a compiler or an agent writes it, with the line after a colon.
pub fn place_in(said: &str) -> (String, Option<u32>) {
    let mut path = said;
    let mut line = None;
    // `path:line:column`, so the last number found is the line.
    for _ in 0..2 {
        let Some((rest, number)) = path.rsplit_once(':') else {
            break;
        };
        let Ok(number) = number.parse() else { break };
        (path, line) = (rest, Some(number));
    }
    (path.to_owned(), line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_read_off_the_end_of_a_path() {
        for (said, path, line) in [
            ("src/a.rs", "src/a.rs", None),
            ("src/a.rs:12", "src/a.rs", Some(12)),
            ("src/a.rs:12:4", "src/a.rs", Some(12)),
            ("odd:name", "odd:name", None),
        ] {
            assert_eq!(place_in(said), (path.to_owned(), line));
        }
    }
}
