use crate::archive::Archive;
use crate::layout::{Layouts, tab_of};
use crate::live::{self, Live, Told};
use crate::procs;
use crate::reflow::{self, Views};
use crate::resume::{self, CLOSED, Harnesses, Markers, Resumable, Resume, Taken};
use crate::saver::{self, Kept, Saver};
use crate::screen::Screen;
use crate::watcher::{self, Change};
use crate::workspaces::{WORKSPACE_PREFIX, Workspaces};
use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use kampr_core::clipboard::Clip;
use kampr_core::desk::{Desk, DeskReport, Hosting};
use kampr_core::program::ProgramStatus;
use kampr_core::provider::{
    AgentStatus, Found, Input, NativeExit, NativePane, PaneEvent, PaneInfo, PaneStream, Provider,
    RawScrollback, Reflow, split_view,
};
use kampr_core::tile::Split;
use kampr_journal::process::{Harness, PaneProcess};
use kampr_keep::{Ending, Launch, Mode, SessionDir, Spec};
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{broadcast, watch};

pub const PREFIX: &str = "n:";

/// herdr's own `pane.read recent` cap (#51), so a ring stitches native reads exactly as it does
/// herdr's.
const READ_CAP: u32 = 1000;
const LOST_DEPTH: usize = 64;
const COPIED_DEPTH: usize = 16;
/// The herdr provider's cap on listed hits, for the same reason: `total` still counts them all.
const LISTED: usize = 32;
const ORPHANED: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);
const REPLAYED: std::time::Duration = std::time::Duration::from_secs(5);

/// The node's screen-reading dialog detector, handed in because it lives above this crate.
pub type Blocked = Arc<dyn Fn(Option<&str>, &str) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct NativeConfig {
    pub root: PathBuf,
    pub keeper: PathBuf,
    /// The binary whose `attach` a herdr pane runs to show a session on the desk.
    pub attach: PathBuf,
    /// `None` is [`Launch::auto`], decided at the first create so a node that never makes a
    /// session never asks systemd anything.
    pub launch: Option<Launch>,
    pub blocked: Option<Blocked>,
    /// `[naming] send_argv`: a command line can carry a password, so it is not on the wire unless
    /// the operator says so, here as on a herdr pane.
    pub send_argv: bool,
    /// Whether a session closed on purpose or ended with status 0 is forgotten by itself. A fleet
    /// run is kept over the same keepers and its board needs every end it had.
    pub forget_ended: bool,
    /// The environment every session is given on top of its own: the node's `KAMPR_BIN` and
    /// `KAMPR_HOOK_SOCKET`, which the hook Claude runs reads instead of a path, so a `~/.claude`
    /// shared between nodes holds one command for all of them.
    pub hook_env: Vec<(String, String)>,
    /// `None` is the same as `Mode::Off`: no session gets a token and nothing is stored.
    pub resume: Option<Resume>,
    /// Where a session goes when it would otherwise be deleted (docs/30); `None` deletes it.
    pub archive: Option<Arc<Archive>>,
    /// Serves sessions that have ended and lists none: the archive's own view of itself.
    pub read_only: bool,
    /// Without them no Claude is recorded for resuming by id.
    pub markers: Option<Markers>,
    /// Where each session's pictures go, a directory per session (docs/32); `None` keeps them in
    /// the session's own directory, which is RAM wherever the root is a tmpfs.
    pub pictures: Option<PathBuf>,
}

impl NativeConfig {
    pub fn new(root: Option<PathBuf>, keeper: Option<PathBuf>) -> Result<Self> {
        let root = match root {
            Some(root) => root,
            None => kampr_keep::root().context("the native session root")?,
        };
        let keeper = match keeper {
            Some(keeper) => keeper,
            None => kampr_keep::own_exe().context("finding this binary")?,
        };
        Ok(Self {
            root,
            attach: keeper.clone(),
            keeper,
            launch: None,
            blocked: None,
            send_argv: false,
            forget_ended: false,
            hook_env: Vec::new(),
            resume: None,
            archive: None,
            read_only: false,
            markers: None,
            pictures: None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewSession {
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    pub label: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub env: Vec<(String, String)>,
    pub cohort: Option<String>,
    pub grant: Option<String>,
    pub agent_label: Option<String>,
    /// A workspace id, as `resolve_workspace` or `new_workspace` answered it.
    pub workspace: Option<String>,
    pub container: Option<String>,
}

pub struct NativeProvider {
    pub(crate) inner: Arc<Inner>,
    watch: Mutex<Option<watcher::Watcher>>,
    saver: Mutex<Option<Saver>>,
}

pub(crate) struct Inner {
    pub(crate) config: NativeConfig,
    pub(crate) lives: Mutex<HashMap<String, Arc<Live>>>,
    pub(crate) kept: Mutex<Kept>,
    pub(crate) harnesses: Option<Harnesses>,
    /// Each token this node issued, by session id, from before its keeper starts: the directory
    /// watcher can adopt a session before `resume.token` can be written into it.
    tokens: Mutex<HashMap<String, kampr_core::resume::Token>>,
    holds: Mutex<HashMap<String, Hold>>,
    lease: AtomicU64,
    lost: broadcast::Sender<(String, u64)>,
    copied: broadcast::Sender<(String, Arc<Clip>)>,
    pub(crate) topology: watch::Sender<u64>,
    views: Views,
    pub(crate) layouts: Mutex<Layouts>,
    pub(crate) workspaces: Mutex<Workspaces>,
    /// Set by `shutdown`, after which nothing is adopted and no intake edits the resume store: a
    /// keeper killed after its node let go must not read as a program that ended by itself.
    closing: Arc<AtomicBool>,
    streams: Mutex<Vec<tokio::task::AbortHandle>>,
}

struct Hold {
    token: u64,
    found: (u16, u16),
    holder: String,
}

impl NativeProvider {
    pub fn new(config: NativeConfig) -> Result<Self> {
        kampr_keep::make_private_dir(&config.root)
            .with_context(|| format!("creating {}", config.root.display()))?;
        let closing = Arc::new(AtomicBool::new(false));
        let inner = Arc::new(Inner {
            lives: Mutex::new(HashMap::new()),
            kept: Mutex::new(HashMap::new()),
            harnesses: Harnesses::new(config.resume.as_ref(), config.markers.clone(), &closing),
            tokens: Mutex::new(HashMap::new()),
            holds: Mutex::new(HashMap::new()),
            lease: AtomicU64::new(1),
            lost: broadcast::channel(LOST_DEPTH).0,
            copied: broadcast::channel(COPIED_DEPTH).0,
            topology: watch::channel(0).0,
            views: Views::default(),
            layouts: Mutex::new(Layouts::load(&config.root)),
            workspaces: Mutex::new(Workspaces::load(&config.root)),
            closing,
            streams: Mutex::new(Vec::new()),
            config,
        });
        if inner.config.read_only {
            return Ok(Self {
                inner,
                watch: Mutex::new(None),
                saver: Mutex::new(None),
            });
        }
        inner.adopt_running();
        if inner.config.forget_ended {
            // An archive is a copy off tmpfs, which a node start is not held up by.
            let sweeping = inner.clone();
            std::thread::Builder::new()
                .name("kampr-native-sweep".into())
                .spawn(move || sweeping.sweep_all())
                .context("a sweep thread")?;
        }
        let weak: Weak<Inner> = Arc::downgrade(&inner);
        let watch = watcher::spawn(inner.config.root.clone(), move |changes: BTreeSet<Change>| {
            if let Some(inner) = weak.upgrade() {
                inner.changed(changes);
            }
        });
        if let Some(resume) = &inner.config.resume {
            resume.settle();
        }
        let saver = saver::spawn(&inner);
        Ok(Self {
            inner,
            watch: Mutex::new(watch),
            saver: Mutex::new(saver),
        })
    }

    pub fn root(&self) -> &Path {
        &self.inner.config.root
    }

    /// `env` first because herdr refuses a `resume_argv` that starts with a path, and does not
    /// give a restored pane the `env` it was split with (#583), so the root rides in the argv.
    /// `--restored` is what lets herdr's re-run of it after a boot end in a shell (#694).
    pub fn resume_argv(&self, session_id: &str) -> Vec<String> {
        vec![
            "env".to_string(),
            format!("KAMPR_KEEP_ROOT={}", self.inner.config.root.display()),
            self.inner.config.attach.display().to_string(),
            "attach".to_string(),
            "--restored".to_string(),
            session_id.to_string(),
        ]
    }

    /// The leading space and the `unset` keep the line out of the shell's history (#575).
    pub fn attach_line(&self, session_id: &str) -> String {
        format!(
            " unset HISTFILE; exec {}\r",
            shell_line(&self.resume_argv(session_id))
        )
    }

    pub fn shutdown(&self) {
        if self.inner.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        // Joined outside the lives lock: a rescan the watcher is part way through takes it, and so
        // does a save.
        drop(self.watch.lock().unwrap().take());
        drop(self.saver.lock().unwrap().take());
        self.inner.keep(true);
        for stream in self.inner.streams.lock().unwrap().drain(..) {
            stream.abort();
        }
        for live in self.inner.lives.lock().unwrap().drain().map(|(_, l)| l) {
            live.stop();
            live.checkpoint(true);
        }
    }

    pub async fn create(&self, new: NewSession) -> Result<String> {
        self.create_after(new, Vec::new()).await
    }

    async fn create_after(&self, new: NewSession, before: Vec<u8>) -> Result<String> {
        if new.argv.is_empty() {
            bail!("a native session needs a command");
        }
        let mut spec = Spec::new(new.argv);
        spec.cwd = new.cwd.or_else(|| std::env::var("HOME").ok());
        spec.label = new.label.filter(|l| !l.trim().is_empty());
        spec.cols = new.cols;
        spec.rows = new.rows;
        for (key, value) in new.env {
            spec.env.retain(|(have, _)| *have != key);
            spec.env.push((key, value));
        }
        for (key, value) in &self.inner.config.hook_env {
            spec.env.retain(|(have, _)| *have != *key);
            spec.env.push((key.clone(), value.clone()));
        }
        spec.cohort = new.cohort;
        spec.grant = new.grant;
        spec.agent_label = new.agent_label;
        spec.workspace = new.workspace;
        spec.container = new.container;
        let token = resume::issue(self.inner.config.resume.as_ref(), &mut spec);
        if let Some(token) = &token {
            self.inner
                .tokens
                .lock()
                .unwrap()
                .insert(spec.id.clone(), token.clone());
        }
        let config = self.inner.config.clone();
        let session = tokio::task::spawn_blocking(move || {
            let launch = config.launch.unwrap_or_else(Launch::auto);
            kampr_keep::spawn_after(&config.root, spec, launch, &config.keeper, &before)
        })
        .await??;
        if let Some(token) = token
            && let Err(e) = resume::write_token(session.path(), &token)
        {
            tracing::warn!(session = session.id(), error = %e, "keeping a session's resume token");
        }
        let pane = format!("{PREFIX}{}", session.id());
        self.inner.adopt(session);
        self.inner.bump();
        Ok(pane)
    }

    /// `new` beside `at`, in the tree their clients lay them out by. A session split from one in
    /// no tree starts one.
    pub fn split(&self, at: &str, new: &str, split: Split, ratio: u16) -> Result<()> {
        self.inner.layouts.lock().unwrap().split(at, new, split, ratio)?;
        self.inner.bump();
        Ok(())
    }

    pub fn close(&self, pane: &str) -> Result<()> {
        let session = self.require(pane)?;
        std::fs::write(session.path().join(CLOSED), b"").with_context(|| format!("marking {pane} closed"))?;
        self.inner.unresume(session.id());
        kampr_keep::close(&session).with_context(|| format!("hanging up {pane}"))?;
        self.inner.sweep(&session);
        Ok(())
    }

    /// What a boot or a crash left behind that a person can bring back (docs/25): every stored
    /// command, and every shell, whose session no longer stands.
    pub fn resumable(&self) -> Vec<Resumable> {
        self.inner.keep(false);
        match &self.inner.config.resume {
            Some(resume) => resume::listed(resume, &self.standing()),
            None => Vec::new(),
        }
    }

    /// Starts what `id` (from [`Self::resumable`]) names as a new session; a program reports
    /// again from there. A program's record is spent once taken, whatever becomes of the run.
    pub async fn resume(&self, id: &str) -> Result<String> {
        let resume = self.inner.config.resume.as_ref().context("resume is off")?;
        let taken =
            resume::take(resume, &self.standing(), id).with_context(|| resume.refused(id, "resumed"))?;
        let (cols, rows) = taken.size();
        let new = NewSession {
            argv: taken.argv(),
            cwd: taken.cwd(),
            label: taken.label(),
            cols,
            rows,
            workspace: self.inner.workspace_again(&taken),
            ..NewSession::default()
        };
        let pane = match self.create_after(new, taken.before()).await {
            Ok(pane) => pane,
            Err(e) => {
                resume::give_back(resume, id, &taken);
                return Err(e);
            }
        };
        let session = id.split('/').next().unwrap_or_default();
        self.inner.replaces(resume, session, taken, &pane);
        let (inner, session) = (self.inner.clone(), session.to_string());
        tokio::task::spawn_blocking(move || inner.spent(&session)).await?;
        Ok(pane)
    }

    /// Spends what `id` names without running it, the way a resume that failed is spent.
    pub fn dismiss(&self, id: &str) -> Result<()> {
        let resume = self.inner.config.resume.as_ref().context("resume is off")?;
        resume::take(resume, &self.standing(), id).with_context(|| resume.refused(id, "dismissed"))?;
        self.inner.spent(id.split('/').next().unwrap_or_default());
        Ok(())
    }

    /// Changes whenever what [`Self::resumable`] lists does, and `None` while it lists nothing.
    pub fn offers_mark(&self) -> Option<u32> {
        let resume = self.inner.config.resume.as_ref()?;
        let listed = resume::listed(resume, &self.standing());
        let mut hasher = std::hash::DefaultHasher::new();
        for record in &listed {
            record.id.hash(&mut hasher);
        }
        (!listed.is_empty()).then(|| hasher.finish() as u32)
    }

    /// `[native] resume = "auto"`: what `resumable` lists and was taken by a boot or a crash,
    /// started now. What a signal killed is only offered: running it again may be what it died of.
    pub async fn resume_all(&self) {
        for record in self.resumable() {
            let session = record.id.split('/').next().unwrap_or_default();
            // An archived session ended with a status, which is not a machine taking it away.
            if !resume::gone(&self.inner.config.root, session) || self.inner.archived(session) {
                continue;
            }
            if let Err(e) = self.resume(&record.id).await {
                tracing::warn!(record = %record.id, error = %format!("{e:#}"), "resuming after a restart");
            }
        }
    }

    fn standing(&self) -> std::collections::HashSet<String> {
        resume::standing(&self.inner.config.root)
    }

    /// Refuses a live session, as `fleet.forget` does: forgetting one would leave a program
    /// running with nothing able to reach it.
    pub fn forget(&self, pane: &str) -> Result<()> {
        let session = self.require(pane)?;
        if session.alive() {
            bail!("{pane} is still running; close it first");
        }
        self.inner.forget(&session)
    }

    pub async fn resize(&self, pane: &str, cols: u16, rows: u16, holder: &str) -> Result<()> {
        let live = self.live(pane)?;
        let holder = holder.to_string();
        let claimed = live.clone();
        tokio::task::spawn_blocking(move || claimed.claim(cols, rows, &holder))
            .await?
            .with_context(|| format!("resizing {pane}"))?;
        self.inner.bump();
        Ok(())
    }

    /// A claim that remembers the size it found, which is what a `grow` under it measures against
    /// (ADR 0013). A hold that displaces another carries the first one's found size forward.
    pub async fn hold(&self, pane: &str, cols: u16, rows: u16, holder: &str) -> Result<(u64, (u16, u16))> {
        let session = self.require(pane)?;
        let carried = self.inner.holds.lock().unwrap().remove(pane);
        if let Some(hold) = &carried {
            self.taken(pane, hold.token);
        }
        let (found, found_holder) = match carried {
            Some(hold) => (hold.found, hold.holder),
            None => (
                self.size(pane).unwrap_or((cols, rows)),
                session.size().map_or_else(|| "spawn".to_string(), |s| s.holder),
            ),
        };
        self.resize(pane, cols, rows, holder).await?;
        let token = self.inner.lease.fetch_add(1, Ordering::Relaxed);
        self.inner.holds.lock().unwrap().insert(
            pane.to_string(),
            Hold {
                token,
                found,
                holder: found_holder,
            },
        );
        Ok((token, found))
    }

    /// A plain claim supersedes a standing match without putting anything back: the operator
    /// asked for this size by name.
    pub fn unhold(&self, pane: &str) {
        let removed = self.inner.holds.lock().unwrap().remove(pane);
        if let Some(hold) = removed {
            self.taken(pane, hold.token);
        }
    }

    /// Every hold ended by somebody other than its holder, as the pane and the token it ended.
    pub fn subscribe_lost(&self) -> broadcast::Receiver<(String, u64)> {
        self.inner.lost.subscribe()
    }

    /// What programs copied, by pane. A replayed log copies nothing: only what is written from now on.
    pub fn subscribe_copied(&self) -> broadcast::Receiver<(String, Arc<Clip>)> {
        self.inner.copied.subscribe()
    }

    fn taken(&self, pane: &str, token: u64) {
        let _ = self.inner.lost.send((pane.to_string(), token));
    }

    pub fn found_under(&self, pane: &str, token: u64) -> Option<(u16, u16)> {
        let holds = self.inner.holds.lock().unwrap();
        holds.get(pane).filter(|h| h.token == token).map(|h| h.found)
    }

    /// `None` lets go of whatever hold stands; a token lets go only of its own, so a viewer
    /// displaced by a newer one cannot take the newer one's hold down with it.
    pub async fn let_go(&self, pane: &str, token: Option<u64>) -> Result<bool> {
        let hold = {
            let mut holds = self.inner.holds.lock().unwrap();
            match holds.get(pane) {
                Some(h) if token.is_none_or(|t| t == h.token) => holds.remove(pane),
                _ => None,
            }
        };
        let Some(hold) = hold else {
            return Ok(false);
        };
        if token.is_none() {
            self.taken(pane, hold.token);
        }
        let session = self.require(pane)?;
        if session.alive() {
            // An attach that started under the hold left the size alone (attach.rs), so a live
            // attach's terminal is showing the session at the wrong size and is owed its own.
            // With none, the size stays: putting the found one back made every pane switch on a
            // desk browser two resizes, and the next viewer or attach sizes it anyway.
            let mut desks = session.hosts();
            let found_by = desks
                .iter()
                .position(|h| kampr_keep::attach_holder(h.pid) == hold.holder);
            let desk = match found_by {
                Some(at) => Some(desks.swap_remove(at)),
                None => desks.pop(),
            };
            if let Some(desk) = desk {
                self.resize(pane, desk.cols, desk.rows, &kampr_keep::attach_holder(desk.pid))
                    .await?;
            }
        }
        Ok(true)
    }

    pub fn rename(&self, pane: &str, label: Option<&str>) -> Result<()> {
        self.edit_spec(pane, |spec| {
            spec.label = label.map(str::to_string).filter(|l| !l.trim().is_empty());
        })
    }

    /// Where the session's foreground job is now, or where it was started.
    pub fn cwd_of(&self, pane: &str) -> Option<String> {
        self.running_child(pane)
            .and_then(procs::foreground)
            .and_then(|fg| procs::cwd(fg.pid))
            .or_else(|| self.session(pane)?.spec().ok()?.cwd)
    }

    /// Every running session in `dir` or below it, as its pane and what to call it. A headless
    /// Claude is one, whose pane another provider lists.
    pub fn running_in(&self, dir: &Path) -> Vec<(Option<String>, String)> {
        let Ok(dir) = dir.canonicalize() else {
            return Vec::new();
        };
        let sessions = kampr_keep::list(&self.inner.config.root).unwrap_or_default();
        sessions
            .iter()
            .filter(|s| s.exit().is_none() && s.alive())
            .filter_map(|session| {
                let spec = session.spec().ok()?;
                let pane = format!("{PREFIX}{}", session.id());
                let cwd = PathBuf::from(self.cwd_of(&pane)?).canonicalize().ok()?;
                let name = spec.label.unwrap_or_else(|| match spec.mode {
                    Mode::Pipe => "a Claude with no terminal".to_string(),
                    _ => pane.clone(),
                });
                cwd.starts_with(&dir)
                    .then(|| ((spec.mode != Mode::Pipe).then_some(pane), name))
            })
            .collect()
    }

    /// The screen and the scrollback emptied but for the line the cursor is on, for every watcher
    /// and every replay. Nothing is typed and no size is claimed.
    pub async fn clear(&self, pane: &str) -> Result<()> {
        let live = self.live(pane)?;
        tokio::task::spawn_blocking(move || live.clear()).await??;
        self.inner.bump();
        Ok(())
    }

    pub(crate) fn edit_spec(&self, pane: &str, edit: impl FnOnce(&mut Spec)) -> Result<()> {
        let session = self.require(pane)?;
        let mut spec = session.spec()?;
        edit(&mut spec);
        let path = session.path().join("spec.json");
        let tmp = session.path().join("spec.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&spec)?)?;
        std::fs::rename(&tmp, &path)?;
        self.inner.bump();
        Ok(())
    }

    pub fn size(&self, pane: &str) -> Option<(u16, u16)> {
        match self.live(pane) {
            Ok(live) => Some(live.with_screen(|s| s.size())),
            Err(_) => self.session(pane).map(|s| live::size_of(&s)),
        }
    }

    pub fn program(&self, pane: &str) -> Option<ProgramStatus> {
        self.live(pane).ok()?.program()?.fold()
    }

    pub fn visible(&self, pane: &str) -> Option<String> {
        Some(self.live(pane).ok()?.with_screen(visible))
    }

    /// The grid, caret and all, of a pane nobody need be watching.
    pub fn screen(&self, pane: &str) -> Option<kampr_core::Screen> {
        let (size, frame) = self.live(pane).ok()?.with_screen(|s| (s.size(), s.frame_full()));
        let mut term = kampr_term::Emulator::new(size.0, size.1);
        term.feed(&frame);
        Some(kampr_core::Screen::of(&term))
    }

    pub fn session(&self, pane: &str) -> Option<SessionDir> {
        let id = pane.strip_prefix(PREFIX)?;
        if id.is_empty() || id.contains('/') || id.starts_with('.') {
            return None;
        }
        let session = SessionDir::at(self.inner.config.root.join(id));
        session.path().join("spec.json").is_file().then_some(session)
    }

    /// A picture a program in this session drew, and its box in cells (docs/32).
    pub fn graphic(&self, pane: &str, image: u32) -> Option<(Vec<u8>, (u16, u16))> {
        let session = self.session(pane)?;
        crate::graphics::store::read(&self.inner.pictures(session.id()), image)
    }

    /// Test-visible: how many times this session's process tree has been walked.
    pub fn walks(&self, pane: &str) -> u64 {
        self.followed(pane)
            .map_or(0, |live| live.walks.load(Ordering::Relaxed))
    }

    fn followed(&self, pane: &str) -> Option<Arc<Live>> {
        let id = pane.strip_prefix(PREFIX)?;
        self.inner.lives.lock().unwrap().get(id).cloned()
    }

    /// The keeper's child and everything below it, because a harness started from a shell is a
    /// grandchild and the marker is keyed on its pid, not the shell's.
    pub fn pane_processes(&self, pane: &str) -> Vec<PaneProcess> {
        if let Some(live) = self.followed(pane) {
            live.walks.fetch_add(1, Ordering::Relaxed);
        }
        self.running_child(pane)
            .map(|child| {
                procs::descendants(&kampr_proc::here(), child)
                    .into_iter()
                    .map(PaneProcess::look_up)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn agent_harness(&self, pane: &str) -> Harness {
        match self
            .running_child(pane)
            .and_then(procs::foreground)
            .as_ref()
            .and_then(procs::harness)
        {
            Some((_, process)) => Harness::Running(process),
            None => Harness::Absent,
        }
    }

    fn running_child(&self, pane: &str) -> Option<u32> {
        let session = self.session(pane).filter(SessionDir::alive)?;
        session.keeper().map(|k| k.child)
    }

    /// A key [`kampr_core::provider::view_key`] made: this session's screen re-laid at a width.
    fn view(&self, key: &str) -> Result<Option<(Arc<Live>, reflow::Shared)>> {
        let (pane, Some(cols)) = split_view(key) else {
            return Ok(None);
        };
        let live = self.live(pane)?;
        let view = self
            .inner
            .views
            .get(live.dir.id(), cols, live.pictures().to_path_buf());
        Ok(Some((live, view)))
    }

    fn require(&self, pane: &str) -> Result<SessionDir> {
        self.session(pane)
            .ok_or_else(|| anyhow!("{pane} is not a native session"))
    }

    fn live(&self, pane: &str) -> Result<Arc<Live>> {
        let session = self.require(pane)?;
        if let Some(live) = self.inner.lives.lock().unwrap().get(session.id()) {
            return Ok(live.clone());
        }
        self.inner
            .adopt(session)
            .ok_or_else(|| anyhow!("{pane}: the native provider has shut down"))
    }
}

impl Drop for NativeProvider {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Inner {
    fn present(&self) -> Result<BTreeSet<String>> {
        let sessions = kampr_keep::list(&self.config.root)?;
        Ok(sessions.iter().map(|s| format!("{PREFIX}{}", s.id())).collect())
    }

    pub(crate) fn bump(&self) {
        self.topology.send_modify(|n| *n += 1);
    }

    fn adopt(&self, session: SessionDir) -> Option<Arc<Live>> {
        let mut lives = self.lives.lock().unwrap();
        if self.closing.load(Ordering::SeqCst) {
            return None;
        }
        let live = lives.entry(session.id().to_string()).or_insert_with(|| {
            let token = self.tokens.lock().unwrap().remove(session.id());
            let pictures = self.pictures(session.id());
            Live::start(
                session,
                pictures,
                Told {
                    topology: self.topology.clone(),
                    copied: self.copied.clone(),
                },
                self.config.resume.clone(),
                token,
                self.closing.clone(),
            )
        });
        Some(live.clone())
    }

    /// Ended by `shutdown` as well as by its stream being dropped.
    fn supervised(
        &self,
        rx: tokio::sync::mpsc::Receiver<PaneEvent>,
        task: tokio::task::JoinHandle<()>,
    ) -> PaneStream {
        let mut streams = self.streams.lock().unwrap();
        streams.retain(|s| !s.is_finished());
        if self.closing.load(Ordering::SeqCst) {
            task.abort();
        } else {
            streams.push(task.abort_handle());
        }
        PaneStream::supervised(rx, task)
    }

    fn workspace_again(&self, taken: &Taken) -> Option<String> {
        let Taken::Shell(shell) = taken else {
            return None;
        };
        let (id, name) = shell.workspace.as_ref()?;
        self.workspaces.lock().unwrap().again(id, name).ok()
    }

    /// `pane` is what became of `session`: it takes its place in its tab, and the lost session goes.
    /// A shell starts with the lost screen and Claude draws its conversation again; any other
    /// program starts with nothing, so the session it died in stays to be read.
    fn replaces(&self, resume: &Resume, session: &str, taken: Taken, pane: &str) {
        let was = format!("{PREFIX}{session}");
        let tab = match taken {
            Taken::Shell(shell) => {
                let Some(shells) = resume.kept_shells() else {
                    return;
                };
                shells.renamed(&was, pane);
                shell.tab
            }
            Taken::Program(_, owner) if owner.kampr => self.layouts.lock().unwrap().around(&was),
            Taken::Program(..) => return,
        };
        if let Some(tab) = tab {
            let alive = resume::standing(&self.config.root)
                .iter()
                .map(|id| format!("{PREFIX}{id}"))
                .collect();
            let put = self
                .layouts
                .lock()
                .unwrap()
                .put_back(tab.renamed(&was, pane), &alive);
            if let Err(e) = put {
                tracing::warn!(pane, error = %format!("{e:#}"), "putting a session back in its tab");
            }
        }
        let left = SessionDir::at(self.config.root.join(session));
        if left.path().exists()
            && let Err(e) = self.remove(&left)
        {
            tracing::warn!(session, error = %format!("{e:#}"), "cannot forget a lost session");
        }
        self.bump();
    }

    /// Closing a session on purpose is the person saying it needs no resuming.
    fn unresume(&self, session: &str) {
        if let Some(resume) = &self.config.resume {
            resume::forget(resume, session);
        }
    }

    /// The directory first: a save that finds it gone keeps nothing, and one before that is removed.
    fn forget(&self, session: &SessionDir) -> Result<()> {
        let removed = self.leave(session);
        self.unresume(session.id());
        removed
    }

    /// Archived on its way out, unlike a lost session a resume replaces, which the new one starts
    /// with the screen of.
    fn leave(&self, session: &SessionDir) -> Result<()> {
        if let Some(archive) = &self.config.archive
            && let Err(e) = archive.keep(session)
        {
            tracing::warn!(session = session.id(), error = %e, "cannot keep an ended session in the history");
        }
        self.remove(session)
    }

    /// A lost session goes to the history with the last of its offers.
    fn spent(&self, session: &str) {
        self.sweep(&SessionDir::at(self.config.root.join(session)));
        self.bump();
    }

    fn offers(&self, session: &str) -> bool {
        self.config.resume.as_ref().is_some_and(|resume| {
            resume::listed(resume, &resume::standing(&self.config.root))
                .iter()
                .any(|r| r.id.split_once('/').is_some_and(|(id, _)| id == session))
        })
    }

    fn archived(&self, session: &str) -> bool {
        self.config.archive.as_ref().is_some_and(|a| a.has(session))
    }

    fn remove(&self, session: &SessionDir) -> Result<()> {
        if let Some(live) = self.lives.lock().unwrap().remove(session.id()) {
            live.stop();
        }
        self.holds
            .lock()
            .unwrap()
            .remove(&format!("{PREFIX}{}", session.id()));
        remove_settled(session.path()).with_context(|| format!("removing {}", session.path().display()))?;
        if self.config.pictures.is_some() {
            let _ = std::fs::remove_dir_all(self.pictures(session.id()));
        }
        self.bump();
        Ok(())
    }

    fn pictures(&self, session: &str) -> PathBuf {
        match &self.config.pictures {
            Some(dir) => dir.join(session),
            None => self.config.root.join(session).join(crate::graphics::store::DIR),
        }
    }

    /// An ended session leaves the herd at once, as a herdr pane is gone when its shell exits,
    /// whatever its status: a shell's is its last command's (docs/30). Its status is the history's
    /// to show. One a signal took keeps its resume record, which is only ever offered. A lost one
    /// stays only while a resume is offered for it: a container's restart loses every shell in it,
    /// and nothing keeps a container's shell to resume.
    fn sweep(&self, session: &SessionDir) {
        if !self.config.forget_ended {
            return;
        }
        let left = match session.exit() {
            None if session.ending() == Some(Ending::Lost) && !self.offers(session.id()) => {
                self.leave(session)
            }
            None => return,
            Some(_) => match resume::standing_of(session) {
                resume::Standing::Lost(_) => self.leave(session),
                _ => self.forget(session),
            },
        };
        if let Err(e) = left {
            tracing::warn!(session = session.id(), error = %format!("{e:#}"), "cannot forget an ended session");
        }
    }

    fn sweep_all(&self) {
        for session in kampr_keep::list(&self.config.root).unwrap_or_default() {
            self.sweep(&session);
        }
        self.sweep_orphans();
        self.bump();
    }

    fn sweep_orphans(&self) {
        for session in kampr_keep::orphans(&self.config.root, ORPHANED).unwrap_or_default() {
            if let Err(e) = remove_settled(session.path()) {
                tracing::warn!(session = session.id(), error = %e, "cannot remove what is left of a session");
            }
        }
        let Some(pictures) = &self.config.pictures else {
            return;
        };
        for entry in std::fs::read_dir(pictures).into_iter().flatten().flatten() {
            if !self.config.root.join(entry.file_name()).exists() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    fn rescan(&self) {
        if self.config.forget_ended {
            self.sweep_all();
        }
        self.adopt_running();
    }

    fn adopt_running(&self) {
        let Ok(found) = kampr_keep::list(&self.config.root) else {
            return;
        };
        let ids: BTreeSet<String> = found.iter().map(|s| s.id().to_string()).collect();
        // An ended session is replayed when somebody looks at it, not at every node start.
        for session in found.into_iter().filter(|s| s.exit().is_none()) {
            self.adopt(session);
        }
        self.lives.lock().unwrap().retain(|id, live| {
            let keep = ids.contains(id);
            if !keep {
                live.stop();
            }
            keep
        });
    }

    fn changed(&self, changes: BTreeSet<Change>) {
        if changes.is_empty() || self.closing.load(Ordering::SeqCst) {
            return;
        }
        for change in &changes {
            match change {
                Change::Sessions => self.rescan(),
                Change::Session(id) => self.sweep(&SessionDir::at(self.config.root.join(id))),
            }
        }
        self.bump();
    }

    fn pane_info(&self, session: &SessionDir, live: Option<&Live>) -> Option<PaneInfo> {
        let spec = session.spec().ok()?;
        // A pipe-mode session is a headless Claude, listed by kampr-claude as a `c:` pane.
        if spec.mode == Mode::Pipe {
            return None;
        }
        let keeper = session.keeper();
        let ending = session.ending();
        let lost = ending == Some(Ending::Lost);
        let exit = match ending {
            Some(Ending::Exited(exit)) => Some(exit),
            _ => None,
        };
        let fg = match (&exit, &keeper) {
            (None, Some(k)) if !lost => procs::foreground(k.child),
            _ => None,
        };
        let job = fg.as_ref().map(|fg| (fg.pid, procs::job(fg)));
        if let Some(live) = live {
            live.published_job(job.clone());
        }
        let harness = fg.as_ref().and_then(procs::harness);
        let agent = harness.as_ref().map(|(name, _)| name.to_string());
        let hosts = session.hosts();
        let (cols, rows, scrollback_rows, title, screen, size_holder) = match live {
            Some(live) => live.with_held_screen(|s, holder| {
                let (cols, rows) = s.size();
                let history = if s.alternate_screen() { 0 } else { s.history_rows() };
                (
                    cols,
                    rows,
                    history,
                    s.title().to_string(),
                    visible(s),
                    Some(holder.to_string()),
                )
            }),
            None => {
                let (cols, rows) = live::size_of(session);
                (
                    cols,
                    rows,
                    0,
                    String::new(),
                    String::new(),
                    session.size().map(|s| s.holder),
                )
            }
        };
        // A program that died with mouse tracking on leaves it on, and nothing at the prompt it left
        // behind has asked for a report, so the modes are only the program's while one is running.
        let modes = live
            .filter(|_| exit.is_none() && matches!(&job, Some((_, Some(_)))))
            .map(|live| live.with_screen(Screen::modes));
        let program = live.and_then(Live::program).filter(|_| exit.is_none());
        let mut status = live.map_or(AgentStatus::Idle, Live::status);
        if agent.is_some()
            && program.is_none()
            && status != AgentStatus::Working
            && self
                .config
                .blocked
                .as_ref()
                .is_some_and(|blocked| blocked(agent.as_deref(), &screen))
        {
            status = AgentStatus::Blocked;
        }
        let argv_line = spec.argv.join(" ");
        Some(PaneInfo {
            pane_id: format!("{PREFIX}{}", session.id()),
            cwd: fg
                .as_ref()
                .and_then(|f| procs::cwd(f.pid))
                .or_else(|| spec.cwd.clone()),
            label: spec
                .label
                .clone()
                .or_else(|| self.config.send_argv.then(|| argv_line.clone())),
            terminal_title: agent.as_ref().map(|_| title).filter(|t| !t.is_empty()),
            agent,
            agent_harness: match harness {
                Some((_, process)) => Harness::Running(process),
                None => Harness::Absent,
            },
            agent_status: status,
            cols: Some(cols),
            rows,
            scrollback_rows,
            cmd: match job {
                Some((_, job)) => job,
                None => Some(
                    spec.argv
                        .first()
                        .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
                        .unwrap_or_default(),
                ),
            },
            argv: self.config.send_argv.then(|| match &fg {
                Some(fg) if !fg.argv.is_empty() => fg.argv.join(" "),
                _ => argv_line.clone(),
            }),
            workspace_id: spec.workspace.as_ref().map(|w| format!("{WORKSPACE_PREFIX}{w}")),
            workspace: spec
                .workspace
                .as_deref()
                .map(|w| self.workspaces.lock().unwrap().name(w).unwrap_or(w).to_string()),
            native: Some(NativePane {
                session_id: session.id().to_string(),
                on_desk: hosts.iter().find_map(|h| h.herdr_pane.clone()),
                detached: hosts.is_empty(),
                size_holder,
                exited: match exit {
                    Some(exit) => Some(NativeExit {
                        code: exit.code,
                        signal: exit.signal,
                    }),
                    None if lost => Some(NativeExit {
                        code: None,
                        signal: None,
                    }),
                    None => None,
                },
                program,
                unread: live.is_some_and(Live::unread),
                container: spec.container.clone(),
            }),
            modes,
            created_unix: Some(spec.created_unix as i64),
            ..PaneInfo::default()
        })
    }
}

/// A workspace's tabs numbered as herdr numbers its own, oldest first: a tab is named for the
/// session it began with, and session ids are ULIDs.
fn number_tabs(panes: &mut [PaneInfo]) {
    let mut tabs: HashMap<String, BTreeSet<String>> = HashMap::new();
    for pane in panes.iter() {
        if let (Some(workspace), Some(tab)) = (&pane.workspace_id, &pane.tab_id) {
            tabs.entry(workspace.clone()).or_default().insert(tab.clone());
        }
    }
    for pane in panes.iter_mut() {
        if let (Some(workspace), Some(tab)) = (&pane.workspace_id, &pane.tab_id) {
            let at = tabs[workspace].iter().position(|t| t == tab).unwrap_or_default();
            pane.tab = Some((at + 1).to_string());
        }
    }
}

#[async_trait]
impl Provider for NativeProvider {
    async fn list_panes(&self) -> Result<Vec<PaneInfo>> {
        let inner = self.inner.clone();
        Ok(tokio::task::spawn_blocking(move || {
            if inner.config.read_only {
                return Vec::new();
            }
            let sessions = kampr_keep::list(&inner.config.root).unwrap_or_default();
            let lives = inner.lives.lock().unwrap().clone();
            let mut panes: Vec<PaneInfo> = sessions
                .iter()
                // Ended is gone from the herd, however long the copy into the history takes. Lost is an
                // offer to resume, which a dead terminal beside it would pass for the answer to.
                .filter(|session| !inner.config.forget_ended || session.ending().is_none())
                .filter_map(|session| inner.pane_info(session, lives.get(session.id()).map(Arc::as_ref)))
                .collect();
            let mut layouts = inner.layouts.lock().unwrap();
            if let Err(e) = layouts.keep(|| inner.present()) {
                tracing::warn!(error = %format!("{e:#}"), "cannot keep the native layouts");
            }
            let mut tiles = layouts.tiles();
            for pane in &mut panes {
                pane.tile = tiles.remove(&pane.pane_id);
                pane.tab_id = Some(match &pane.tile {
                    Some(tile) => tile.group.clone(),
                    None => tab_of(&pane.pane_id),
                });
            }
            number_tabs(&mut panes);
            panes
        })
        .await?)
    }

    async fn watch_pane(&self, pane_id: &str) -> Result<PaneStream> {
        if let Some((live, view)) = self.view(pane_id)? {
            let (rx, task) = reflow::stream(live, view);
            return Ok(self.inner.supervised(rx, task));
        }
        let live = self.live(pane_id)?;
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let task = tokio::spawn(async move {
            loop {
                let joined = live.join();
                let mut events = joined.events;
                if tx.send(joined.reset).await.is_err() || tx.send(joined.full).await.is_err() {
                    return;
                }
                loop {
                    match events.recv().await {
                        Ok(event) => {
                            if tx.send(event).await.is_err() {
                                return;
                            }
                        }
                        // A watcher that fell behind rejoins from a full grid rather than a hole.
                        Err(broadcast::error::RecvError::Lagged(_)) => break,
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
            }
        });
        Ok(self.inner.supervised(rx, task))
    }

    async fn write_pane(&self, pane_id: &str, input: Input) -> Result<()> {
        if self.inner.config.read_only {
            bail!("{pane_id} has ended");
        }
        let live = self.live(pane_id)?;
        // A master borrowed before the end still takes writes, so they would vanish unrefused.
        if let Some(exit) = live.dir.exit() {
            bail!("{pane_id} has ended ({})", crate::exit_status(&exit));
        }
        let bytes = match input {
            Input::Bytes(bytes) => bytes,
            Input::Paste(text) => kampr_core::paste::framed(&text, live.with_screen(Screen::bracketed_paste)),
            Input::Keys(keys) => {
                let kitty = live.with_screen(Screen::keyboard_flags);
                keys.iter()
                    .map(|k| {
                        kampr_core::keys::encode_for(k, kitty).ok_or_else(|| anyhow!("unknown key {k:?}"))
                    })
                    .collect::<Result<Vec<_>>>()?
                    .concat()
            }
        };
        tokio::task::spawn_blocking(move || live.write(&bytes))
            .await?
            .with_context(|| format!("the keeper of {pane_id} is not answering"))?;
        Ok(())
    }

    /// `None` while the alternate screen is up, as herdr answers (#244): the rows a full-screen
    /// program draws are not history, and the primary screen's are not what is on show.
    async fn read_scrollback(&self, pane_id: &str) -> Result<Option<RawScrollback>> {
        if let Some((live, view)) = self.view(pane_id)? {
            return Ok(live.with_screen(|s| {
                (!s.alternate_screen()).then(|| view.lock().unwrap().scrollback(s, READ_CAP as usize))
            }));
        }
        let live = self.live(pane_id)?;
        Ok(live.with_screen(|s| {
            if s.alternate_screen() {
                return None;
            }
            let end = s.first_row() + s.history_rows();
            Some(s.scrollback(Some(end.saturating_sub(READ_CAP).max(s.first_row()))))
        }))
    }

    async fn read_rows(&self, pane_id: &str, from: u32, to: u32) -> Result<Option<Vec<String>>> {
        if let Some((live, view)) = self.view(pane_id)? {
            return Ok(live.with_screen(|s| view.lock().unwrap().read_rows(s, from, to)));
        }
        let live = self.live(pane_id)?;
        Ok(live.with_screen(|s| s.read_rows(from, to)))
    }

    async fn find(
        &self,
        pane_id: &str,
        query: &str,
        backward: bool,
        from: Option<u32>,
    ) -> Result<Option<Found>> {
        if query.is_empty() {
            return Ok(None);
        }
        replayed(self.live(split_view(pane_id).0)?).await;
        let mut found = match self.view(pane_id)? {
            Some((live, view)) => live.with_screen(|s| view.lock().unwrap().find(s, query, backward, from)),
            None => self.live(pane_id)?.with_screen(|s| s.find(query, backward, from)),
        };
        found.hits.truncate(LISTED);
        Ok(Some(found))
    }

    fn topology(&self) -> watch::Receiver<u64> {
        self.inner.topology.subscribe()
    }

    fn pane_changes(&self, pane_id: &str) -> kampr_core::push::PaneChanges {
        self.live(split_view(pane_id).0)
            .map(|live| live.changes())
            .unwrap_or_default()
    }

    /// Whatever the program is called: the node sees the alternate screen itself, and a terminal
    /// shows nothing else while it is up. A pager that gives it back gets the era back as a new one
    /// (`ScrollbackRing::ingest`, #244).
    fn harness_owns_the_screen(&self, pane_id: &str) -> bool {
        self.live(split_view(pane_id).0)
            .is_ok_and(|live| live.with_screen(|s| s.alternate_screen()))
    }

    fn reflow(&self, pane_id: &str) -> Reflow {
        match self.live(split_view(pane_id).0) {
            Ok(live) => self.inner.views.mode(&live),
            Err(_) => Reflow::Unsupported,
        }
    }

    fn owns(&self, pane_id: &str) -> bool {
        pane_id.starts_with(PREFIX)
    }
}

impl Desk for NativeProvider {
    fn hosting(&self) -> Vec<Hosting> {
        kampr_keep::list(&self.inner.config.root)
            .unwrap_or_default()
            .iter()
            .filter(|s| s.exit().is_none())
            .flat_map(|session| {
                session.hosts().into_iter().filter_map(|host| {
                    Some(Hosting {
                        socket: PathBuf::from(host.herdr_socket?),
                        herdr_pane: host.herdr_pane?,
                        host_pid: host.pid,
                        native_pane: format!("{PREFIX}{}", session.id()),
                    })
                })
            })
            .collect()
    }

    fn report(&self, native_pane: &str) -> Option<DeskReport> {
        let session = self.session(native_pane)?;
        let live = self.inner.lives.lock().unwrap().get(session.id()).cloned();
        let info = self.inner.pane_info(&session, live.as_deref())?;
        Some(DeskReport {
            agent: info.agent.clone().unwrap_or_else(|| "kampr".to_string()),
            status: info.agent_status,
            title: info
                .label
                .clone()
                .or_else(|| info.cmd.clone())
                .unwrap_or_else(|| session.id().to_string()),
            resume_argv: self.resume_argv(session.id()),
        })
    }

    fn changes(&self) -> watch::Receiver<u64> {
        self.inner.topology.subscribe()
    }
}

/// `argv` as a line a person could paste into a shell.
pub fn shell_line(argv: &[String]) -> String {
    argv.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ")
}

fn quoted(arg: &str) -> String {
    match arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c))
    {
        true => arg.to_string(),
        false => format!("'{}'", arg.replace('\'', r"'\''")),
    }
}

/// The first look at a session that has ended replays its log, and a search of the half-read
/// screen finds nothing that is there.
async fn replayed(live: Arc<Live>) {
    let deadline = tokio::time::Instant::now() + REPLAYED;
    while live.reading().is_none() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

fn visible(s: &Screen) -> String {
    let end = s.first_row() + s.history_rows();
    let rows = u32::from(s.size().1);
    s.read_rows(end, end + rows - 1).unwrap_or_default().join("\n")
}

/// A session that has just ended is still being written to as it goes: the keeper takes its socket
/// down and the follower lays its last checkpoint, and a removal racing either fails part way and
/// leaves a directory nothing lists or forgets again.
///
/// Moved out of the root's listing first, in one step: deleted where it stood, it was read part way
/// through as a session with its spec and without its exit, which is one not started yet.
fn remove_settled(path: &Path) -> std::io::Result<()> {
    let path = &match (path.parent(), path.file_name()) {
        (Some(root), Some(name)) => {
            let gone = root.join(format!(".gone-{}", name.to_string_lossy()));
            match std::fs::rename(path, &gone) {
                Ok(()) => gone,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(_) => path.to_path_buf(),
            }
        }
        _ => path.to_path_buf(),
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match std::fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.exists() => return Ok(()),
            Err(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::remove_settled;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_directory_still_being_written_to_is_removed_once_its_writers_stop() {
        let root = tempfile::tempdir().expect("a root");
        let dir = root.path().join("01ja");
        std::fs::create_dir(&dir).expect("a session");
        for n in 0..200 {
            std::fs::write(dir.join(format!("seg-{n}")), b"x").expect("a file");
        }
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (dir, stop) = (dir.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut n = 0;
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::fs::write(dir.join(format!("late-{n}")), b"x");
                    n += 1;
                }
            })
        };
        let stopper = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                stop.store(true, Ordering::Relaxed);
            })
        };
        remove_settled(&dir).expect("removed");
        stopper.join().unwrap();
        writer.join().unwrap();
        assert!(!dir.exists());
    }

    // Deleted a file at a time, a session that had ended was listed with its exit.json gone and its
    // spec still there, which reads as one whose keeper has not started yet: standing again, so a
    // dismissal of its offer in that moment was refused.
    #[test]
    fn a_session_being_removed_is_never_listed_without_its_ending() {
        let root = tempfile::tempdir().expect("a root");
        kampr_keep::make_private_dir(root.path()).expect("a private root");
        for round in 0..20 {
            let dir = root.path().join(format!("01ja{round}"));
            std::fs::create_dir(&dir).expect("a session");
            for n in 0..500 {
                std::fs::write(dir.join(format!("log.{n:020}")), b"x").expect("a segment");
            }
            for name in [kampr_keep::EXIT, kampr_keep::KEEPER, "spec.json"] {
                std::fs::write(dir.join(name), b"{}").expect("a file");
            }
            let done = Arc::new(AtomicBool::new(false));
            let lister = {
                let (root, done) = (root.path().to_path_buf(), done.clone());
                std::thread::spawn(move || {
                    let mut torn = 0;
                    while !done.load(Ordering::Relaxed) {
                        torn += kampr_keep::list(&root)
                            .unwrap_or_default()
                            .iter()
                            .filter(|s| !s.path().join(kampr_keep::EXIT).exists() && s.path().exists())
                            .count();
                    }
                    torn
                })
            };
            remove_settled(&dir).expect("removed");
            done.store(true, Ordering::Relaxed);
            assert_eq!(lister.join().unwrap(), 0, "round {round}: listed half removed");
        }
    }
}
