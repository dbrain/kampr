//! What this desk does to a repository on another machine: staging, commits, branches and the remote.

use super::form::{About, Form, Keyed};
use super::load::Which;
use super::picker::{Choice, Of as Picking, Picked, Picker};
use super::pull::Pulling;
use super::repo::Section;
use super::{Ask, Files, Place, Say, Seen};
use crate::diff::{Holds, Target, lossy};
use crate::review::{Of, Reviews};
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::frames::Managed;
use kampr_client::git::{Op, Reading, Refusal, Repo, To};
use kampr_client::{Client, ManageError};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The steps `e` opens a diff by, the last of them the whole file.
const CONTEXT: [Option<u32>; 3] = [None, Some(25), Some(100_000)];
const SHORT: usize = 9;

pub(super) struct Done {
    op: Op,
    root: String,
    how: Result<Managed, ManageError>,
}

/// Something that cannot be taken back, until it is said twice.
pub(super) struct Sure {
    op: Op,
    pub question: String,
}

/// What git or a hook said, where that is more than a line.
pub(super) struct Report {
    pub title: String,
    pub text: String,
    pub top: usize,
}

pub(super) struct Git {
    pub client: Arc<Client>,
    out: UnboundedSender<Done>,
    done: UnboundedReceiver<Done>,
    pub writing: Option<&'static str>,
    pub sure: Option<Sure>,
    pub form: Option<Form>,
    pub picker: Option<Picker>,
    pub report: Option<Report>,
    pub reviews: Reviews,
    pub pulling: Pulling,
    pub repos: HashMap<String, Repo>,
    /// The pane a review here goes to, once somebody has said.
    pub agent: Option<String>,
    /// A message closed before it was sent, by the repository it was for.
    kept: Vec<(String, Form)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Stage,
    Unstage,
    Discard,
}

impl Git {
    pub fn new(client: &Arc<Client>, config: Option<PathBuf>) -> Self {
        let (out, done) = unbounded_channel();
        Self {
            client: client.clone(),
            out,
            done,
            writing: None,
            sure: None,
            form: None,
            picker: None,
            report: None,
            reviews: Reviews::open(config),
            pulling: Pulling::new(),
            repos: HashMap::new(),
            agent: None,
            kept: Vec::new(),
        }
    }

    /// Whether something is up that has the keys before the page under it does.
    pub fn over(&self) -> bool {
        self.sure.is_some() || self.form.is_some() || self.picker.is_some() || self.report.is_some()
    }
}

fn doing(op: &Op) -> &'static str {
    match op {
        Op::Stage(_) => "staging",
        Op::Unstage(_) => "unstaging",
        Op::Discard(_) => "discarding",
        Op::Apply { to: To::Worktree, .. } => "discarding",
        Op::Apply { reverse: true, .. } => "unstaging",
        Op::Apply { .. } => "staging",
        Op::Commit { .. } => "committing",
        Op::Switch { .. } => "switching",
        Op::Fetch => "fetching",
        Op::Pull => "pulling",
        Op::Push => "pushing",
        Op::Pr { .. } => "opening a pull request",
    }
}

fn did(op: &Op, answer: &Managed) -> String {
    let files = |word: &str, paths: &[String]| match paths {
        [one] => format!("{word} {one}"),
        many => format!("{word} {} files", many.len()),
    };
    match op {
        Op::Stage(paths) => files("staged", paths),
        Op::Unstage(paths) => files("unstaged", paths),
        Op::Discard(paths) => files("discarded", paths),
        Op::Apply { to: To::Worktree, .. } => "discarded".into(),
        Op::Apply { reverse: true, .. } => "unstaged".into(),
        Op::Apply { .. } => "staged".into(),
        Op::Commit { amend, .. } => {
            let sha: String = answer
                .sha
                .iter()
                .flat_map(|sha| sha.chars())
                .take(SHORT)
                .collect();
            let word = if *amend { "amended as" } else { "committed" };
            format!("{word} {sha}")
        }
        Op::Switch { branch, .. } => format!("on {branch}"),
        Op::Fetch => "fetched".into(),
        Op::Pull => "pulled".into(),
        Op::Push => "pushed".into(),
        Op::Pr { .. } => "pull request opened".into(),
    }
}

impl Files {
    pub(super) fn takes(&self, op: &str) -> bool {
        let state = self.git.client.state();
        let node = state.herd.node(&self.node);
        node.is_some_and(|node| node.ops.iter().any(|name| name == op))
    }

    pub(super) fn root(&self) -> Option<String> {
        let place = self.here()?;
        let root = match (&place.ask, &place.seen) {
            (_, Seen::Repo(view)) => &view.repo.root,
            (Ask::Changes { root, .. } | Ask::Made { root, .. } | Ask::Review(root) | Ask::Pull(root), _) => {
                root
            }
            _ => return None,
        };
        (!root.is_empty()).then(|| root.clone())
    }

    pub(super) fn known(&self) -> Option<&Repo> {
        self.git.repos.get(&self.root()?)
    }

    pub(super) fn of(&self) -> Option<Of> {
        let repo = self.known()?;
        let head = || repo.head.as_ref().map(|head| head.chars().take(SHORT).collect());
        Some(Of {
            node: self.node.clone(),
            root: repo.root.clone(),
            branch: repo.branch.clone().or_else(head).unwrap_or_default(),
        })
    }

    /// One at a time, and each sees what the one before it left.
    fn write(&mut self, op: Op) {
        if let Some(word) = self.git.writing {
            return self.note(format!("still {word}"));
        }
        let Some(root) = self.root() else { return };
        if !self.takes(op.name()) {
            return self.note(format!("{} takes no {}: update it", self.machine, op.name()));
        }
        self.git.writing = Some(doing(&op));
        let (client, out) = (self.git.client.clone(), self.git.out.clone());
        let sent = op.at(&self.node, &root);
        tokio::spawn(async move {
            let how = client.manage(sent).await;
            let _ = out.send(Done { op, root, how });
        });
    }

    pub(super) fn tick_git(&mut self) {
        while let Ok(done) = self.git.done.try_recv() {
            self.git.writing = None;
            self.wrote(done);
        }
    }

    fn wrote(&mut self, done: Done) {
        let Done { op, root, how } = done;
        let own_form = matches!(op, Op::Commit { .. } | Op::Pr { .. });
        match how {
            Ok(answer) => {
                self.note(did(&op, &answer));
                if matches!(op, Op::Push | Op::Pr { .. }) {
                    self.ask_pull_fresh();
                }
                if own_form {
                    self.git.form = None;
                }
                if let Some(url) = answer.url {
                    self.says.push(Say::Offer(url));
                }
            }
            Err(why) => {
                if let Some(form) = self.git.form.as_mut().filter(|_| own_form) {
                    form.sending = false;
                }
                self.refused(&op, why);
            }
        }
        self.stale(&root);
    }

    fn refused(&mut self, op: &Op, why: ManageError) {
        let ManageError::Refused { code, message, .. } = why else {
            return self.note(format!("{}: {why}", doing(op)));
        };
        let machine = self.machine.clone();
        let advice = match Refusal::of(&code) {
            Refusal::NothingStaged => return self.note("nothing is staged to commit"),
            Refusal::Conflict => {
                return self.note("that has changed since it was read, so it was read again");
            }
            Refusal::Identity => format!(
                "Git on {machine} has no name to commit as. There:\n\ngit config --global user.name \"…\"\ngit config --global user.email \"…\""
            ),
            Refusal::Auth => format!("The remote wants a login only a terminal on {machine} can give."),
            Refusal::Rejected => "The remote has moved on. p pulls what is there first.".into(),
            Refusal::Hook => "A hook refused it.".into(),
            Refusal::Other => String::new(),
        };
        let message = message.trim();
        if advice.is_empty() && message.lines().count() <= 1 {
            return self.note(message);
        }
        let parts = [advice.as_str(), message];
        let text: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        self.git.report = Some(Report {
            title: format!("{} went wrong", doing(op)),
            text: text.join("\n\n"),
            top: 0,
        });
    }

    /// Every place that shows this repository is read again: this one now, the others once gone back to.
    fn stale(&mut self, root: &str) {
        for place in &mut self.places {
            place.stale = !matches!(
                place.ask,
                Ask::File { .. } | Ask::Made { sha: Some(_), .. } | Ask::Look { .. }
            );
        }
        if self.root().as_deref() == Some(root) {
            self.refresh();
        }
        self.loader.known(root.to_owned());
    }

    /// A key while something is up over the page.
    pub(super) fn over_key(&mut self, key: KeyEvent) {
        if let Some(report) = self.git.report.as_mut() {
            match key.code {
                KeyCode::Down | KeyCode::Char('j') => report.top += 1,
                KeyCode::Up | KeyCode::Char('k') => report.top = report.top.saturating_sub(1),
                _ => self.git.report = None,
            }
            return;
        }
        if let Some(sure) = self.git.sure.take() {
            if key.code == KeyCode::Char('y') {
                self.write(sure.op);
            }
            return;
        }
        if let Some(form) = self.git.form.as_mut() {
            let keyed = form.key(key);
            return self.keyed(keyed);
        }
        if let Some(picker) = self.git.picker.as_mut() {
            let (of, picked) = (picker.of, picker.key(key));
            self.picked(of, picked);
        }
    }

    pub(super) fn picked(&mut self, of: Picking, picked: Picked) {
        if picked != Picked::Nothing {
            self.git.picker = None;
        }
        match (of, picked) {
            (_, Picked::Nothing | Picked::Shut) => {}
            (Picking::Branch, Picked::One(branch)) => self.write(Op::Switch {
                branch,
                create: false,
            }),
            (Picking::Branch, Picked::New(branch)) => self.write(Op::Switch { branch, create: true }),
            (Picking::Agent, Picked::One(pane)) => self.git.agent = Some(pane),
            (Picking::Agent, Picked::New(_)) => {}
        }
    }

    fn keyed(&mut self, keyed: Keyed) {
        match keyed {
            Keyed::Written => {}
            Keyed::Amend => {
                self.name_commit();
                let empty = self.git.form.as_ref().is_some_and(|form| form.text(0).is_empty());
                let last = self
                    .known()
                    .and_then(|repo| Some((repo.root.clone(), repo.head.clone()?)));
                if let Some((root, sha)) = last.filter(|_| empty) {
                    self.loader.message_of(root, sha);
                }
            }
            Keyed::Shut => {
                let Some((form, root)) = self.git.form.take().zip(self.root()) else {
                    return;
                };
                if matches!(form.about, About::Commit { .. } | About::Pr { .. }) && !form.sending {
                    self.git.kept.push((root, form));
                }
            }
            Keyed::Done => self.send_form(),
        }
    }

    fn send_form(&mut self) {
        let Some(form) = &self.git.form else { return };
        let op = match &form.about {
            About::Commit { amend } => Op::Commit {
                message: form.text(0),
                amend: *amend,
            },
            About::Pr { draft } => Op::Pr {
                title: form.text(0),
                body: form.text(1),
                draft: *draft,
                base: None,
            },
            _ => return self.keep_comment(),
        };
        if form.text(0).is_empty() {
            return self.note("it has no message yet");
        }
        if self.git.writing.is_none()
            && let Some(form) = self.git.form.as_mut()
        {
            form.sending = true;
        }
        self.write(op);
    }

    /// The last commit's words, for an amend nobody has written anything for.
    pub(super) fn last_message(&mut self, said: &str) {
        if let Some(form) = self.git.form.as_mut()
            && form.about == (About::Commit { amend: true })
            && form.text(0).is_empty()
        {
            form.fill(0, said);
        }
    }

    fn unfinished(&mut self, wanted: fn(&About) -> bool) -> Option<Form> {
        let root = self.root()?;
        let kept = self.git.kept.iter();
        let at = kept
            .enumerate()
            .find(|(_, (of, form))| *of == root && wanted(&form.about))?
            .0;
        Some(self.git.kept.remove(at).1)
    }

    fn commit(&mut self) {
        if self.known().is_none() {
            return self.note("still reading the repository");
        }
        let kept = self.unfinished(|about| matches!(about, About::Commit { .. }));
        let blank = || Form::new(About::Commit { amend: false }, "", vec![("", String::new())]);
        self.git.form = Some(kept.unwrap_or_else(blank));
        self.name_commit();
    }

    /// Says over the box what a commit would take, which may change while it is written.
    pub(super) fn name_commit(&mut self) {
        let Some(repo) = self.known() else { return };
        let branch = repo.branch.clone().unwrap_or_else(|| "no branch".into());
        let staged = super::repo::staged(repo);
        let title = match staged {
            0 => format!("commit to {branch} · nothing is staged"),
            1 => format!("commit 1 file to {branch}"),
            n => format!("commit {n} files to {branch}"),
        };
        if let Some(form) = self.git.form.as_mut()
            && matches!(form.about, About::Commit { .. })
        {
            form.title = match form.about {
                About::Commit { amend: true } => format!("amend the last commit on {branch}"),
                _ => title,
            };
        }
    }

    fn pull_request(&mut self) {
        let told = self.pulls_here().then(|| self.git.pulling.on.open()).flatten();
        if let Some(url) = told.map(|pull| pull.url.clone()) {
            return self.open_on_github(&url);
        }
        let Some(repo) = self.known() else { return };
        if let Some(pr) = repo.pr.as_ref().filter(|pr| pr.state == "open") {
            let url = pr.url.clone();
            return self.says.push(Say::Open(url));
        }
        let title = repo.log.first().map(|c| c.subject.clone()).unwrap_or_default();
        let from = repo.branch.clone().unwrap_or_default();
        let kept = self.unfinished(|about| matches!(about, About::Pr { .. }));
        self.git.form = Some(kept.unwrap_or_else(|| {
            let fields = vec![("title", title), ("body", String::new())];
            Form::new(
                About::Pr { draft: false },
                format!("pull request from {from}"),
                fields,
            )
        }));
    }

    fn branches(&mut self) {
        let Some(repo) = self.known() else { return };
        let choices = repo.branches.iter().map(|branch| Choice {
            id: branch.name.clone(),
            label: branch.name.clone(),
            detail: match (branch.current, &branch.upstream) {
                (true, _) => "here".into(),
                (false, Some(upstream)) => upstream.clone(),
                (false, None) => String::new(),
            },
        });
        let picker = Picker::new(Picking::Branch, "switch to, or name a new one", choices.collect());
        self.git.picker = Some(picker);
    }

    /// Whether `key` was one of git's here.
    pub(super) fn git_key(&mut self, key: KeyEvent) -> bool {
        let git = self.takes("git.stage");
        let KeyCode::Char(c) = key.code else { return false };
        let here = self.here().map(|place| &place.seen);
        let (repo, patch) = (
            matches!(here, Some(Seen::Repo(_))),
            matches!(here, Some(Seen::Patch(_))),
        );
        match c {
            'M' if repo || patch => {
                self.open_review();
                return true;
            }
            'R' if repo => {
                self.open_pull();
                return true;
            }
            'O' if repo && self.pulls_here() && self.git.pulling.on.open().is_some() => {
                self.pull_request();
                return true;
            }
            'B' if repo => {
                self.since_base();
                return true;
            }
            _ => {}
        }
        if !git || !(repo || patch) {
            return false;
        }
        let remote = self.known().is_some_and(|repo| repo.remote);
        match (c, repo) {
            ('s' | 'S', true) => self.move_files(Move::Stage),
            ('u' | 'U', true) => self.move_files(Move::Unstage),
            ('x' | 'X', true) => self.move_files(Move::Discard),
            ('b', true) => self.branches(),
            ('F' | 'p' | 'P' | 'O', true) if !remote => self.note("this repository has no remote"),
            ('F', true) => self.write(Op::Fetch),
            ('p', true) => self.write(Op::Pull),
            ('P', true) => self.write(Op::Push),
            ('O', true) => self.pull_request(),
            ('c', _) => self.commit(),
            ('S', _) => self.move_part(Move::Stage),
            ('U', _) => self.move_part(Move::Unstage),
            ('X', _) => self.move_part(Move::Discard),
            ('e', false) => self.reread(|reading| {
                let at = CONTEXT.iter().position(|step| *step == reading.context);
                reading.context = CONTEXT[(at.unwrap_or(0) + 1) % CONTEXT.len()];
            }),
            ('W', false) => self.reread(|reading| reading.ignore_whitespace ^= true),
            _ => return false,
        }
        true
    }

    /// Everything this branch has committed, which is what its pull request would be.
    pub(super) fn since_base(&mut self) {
        let base = self
            .known()
            .is_some_and(|repo| super::repo::since(repo).is_some());
        match self.root().filter(|_| base) {
            Some(root) => self.go(Ask::Made {
                root,
                sha: None,
                reading: Reading::default(),
            }),
            None => self.note("this branch has nothing of its own yet"),
        }
    }

    fn reread(&mut self, with: impl FnOnce(&mut Reading)) {
        match self.places.last_mut().map(|place| &mut place.ask) {
            Some(Ask::Changes { reading, .. } | Ask::Made { reading, .. }) => with(reading),
            _ => return,
        }
        self.refresh();
    }

    fn move_files(&mut self, how: Move) {
        let Some(Place {
            seen: Seen::Repo(view),
            ..
        }) = self.here()
        else {
            return;
        };
        let Some((section, changes)) = view.chosen() else {
            return self.note("that is for a file, or a heading over some");
        };
        let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        match (how, section) {
            (Move::Stage, Section::Staged) => self.note("staged already"),
            (Move::Stage, _) => self.write(Op::Stage(paths)),
            (Move::Unstage, Section::Staged) => self.write(Op::Unstage(paths)),
            (Move::Unstage, _) => self.note("not staged"),
            (Move::Discard, Section::Staged) => self.note("staged: u unstages it first"),
            (Move::Discard, Section::Conflict) => {
                self.note("in conflict: settle it in the file, then s stages it")
            }
            (Move::Discard, Section::Unstaged) => self.sure(Op::Discard(paths), "discard the changes in"),
            (Move::Discard, Section::Untracked) => self.sure(Op::Discard(paths), "delete"),
        }
    }

    fn sure(&mut self, op: Op, asks: &str) {
        let what = match &op {
            Op::Discard(paths) => match paths.as_slice() {
                [one] => one.clone(),
                many => format!("{} files", many.len()),
            },
            _ => String::new(),
        };
        let what = if what.is_empty() { what } else { format!(" {what}") };
        let question = format!("{asks}{what}? There is no way back.");
        self.git.sure = Some(Sure { op, question });
    }

    /// Stages, unstages or discards what the diff has chosen: a file, a hunk or some lines.
    fn move_part(&mut self, how: Move) {
        let Some(Place {
            ask: Ask::Changes { which, reading, .. },
            seen: Seen::Patch(view),
            ..
        }) = self.here()
        else {
            return self.note("that is committed, and this is for what is not");
        };
        if self.here().is_some_and(|place| place.reading) {
            return self.note("still being read again");
        }
        let Some(target) = view.target() else { return };
        let which = *which;
        match (how, which) {
            (Move::Stage, Which::Staged) => return self.note("staged already"),
            (Move::Unstage, Which::Unstaged) => return self.note("not staged"),
            (Move::Discard, Which::Staged) => return self.note("staged: U unstages it first"),
            (Move::Discard, Which::All) => {
                return self.note("a goes to what is not staged, and that can be discarded");
            }
            (Move::Unstage, Which::All) if !matches!(target, Target::File(_)) => {
                return self.note("a goes to what is staged, and that can be unstaged");
            }
            _ => {}
        }
        let file = &view.files()[target.file()];
        // A file with no lines to choose from goes whole.
        if matches!(target, Target::File(_)) || !file.changes_lines() {
            let paths = vec![file.path.clone()];
            return match how {
                Move::Stage => self.write(Op::Stage(paths)),
                Move::Unstage => self.write(Op::Unstage(paths)),
                Move::Discard => self.sure(Op::Discard(paths), "discard the changes in"),
            };
        }
        if reading.ignore_whitespace {
            return self.note("read with W off: git takes no part of a diff that leaves whitespace out");
        }
        if view.patch_of(target.file()).is_none_or(lossy) {
            return self.note("not all of this file is text, so it can only go whole");
        }
        let holds = match how {
            Move::Stage => Holds::Old,
            Move::Unstage | Move::Discard => Holds::New,
        };
        let Some(patch) = view.part(&target, holds) else {
            return self.note("nothing is changed in those lines");
        };
        let word = target.word();
        let op = Op::Apply {
            patch,
            to: match how {
                Move::Discard => To::Worktree,
                _ => To::Index,
            },
            reverse: how != Move::Stage,
        };
        match how {
            Move::Discard => self.sure(
                op,
                &format!("discard this {word}").replace("this lines", "these lines"),
            ),
            _ => self.write(op),
        }
    }

    /// What a part or the whole of the diff on screen would be called, for the footer.
    pub(super) fn target_word(&self) -> &'static str {
        match self.here().map(|place| &place.seen) {
            Some(Seen::Patch(view)) => view.target().map_or("", |target| target.word()),
            _ => "",
        }
    }
}
