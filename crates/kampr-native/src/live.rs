use crate::alarm::Alarm;
use crate::procs;
use crate::provider::PREFIX;
use crate::replay::{self, Origin};
use crate::resume::{Intake, Resume};
use crate::screen::{Feed, Screen};
use kampr_core::clipboard::Clip;
use kampr_core::program::{ProgramRecords, ProgramState};
use kampr_core::provider::{AgentStatus, PaneEvent};
use kampr_core::push::{PaneChanges, Pulse};
use kampr_keep::{Replay, SessionDir, SizedReader};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};

mod keeper;
#[cfg(test)]
mod tests;

use keeper::KeeperWatch;

const SCROLLBACK_ROWS: usize = 10_000;
const LIVE_DEPTH: usize = 512;
const CHUNK: usize = 64 * 1024;
const RETRY: Duration = Duration::from_millis(250);
/// `Live::stop` cannot reach into the keeper's log wait, so a stopped session whose directory stays
/// (a dropped provider, a node shutting down) ends its tail by this.
const SAFETY_NET: Duration = Duration::from_secs(60);
/// A shell forks the job after it echoes the line that names it, so the look waits this long.
const LOOK: Duration = Duration::from_millis(50);
/// Output that never stops asks for a look each time; what ends or is typed is looked at regardless.
const LOOK_FLOOR: Duration = Duration::from_millis(250);
/// A job's leader is a zombie, and still the terminal's foreground, until the shell reaps it and
/// takes the terminal back.
const CHASE_STEP: Duration = Duration::from_millis(10);
const CHASE_FOR: Duration = Duration::from_secs(1);
const CLAIMED: Duration = Duration::from_secs(2);
/// Claude's and codex's spinners repaint several times a second, so a working harness never goes
/// this long without output; a prompt that is only blinking its cursor writes nothing at all.
pub(crate) const WORKING: Duration = Duration::from_millis(1500);
const READ: &str = "read";
/// Output this soon after a keystroke is the terminal echoing it, and this soon after a resize is
/// the program redrawing for the new size; neither is the program working.
const ECHO: Duration = Duration::from_millis(300);

/// What every session of a provider tells it: that the herd moved, and what a program copied.
#[derive(Clone)]
pub(crate) struct Told {
    pub topology: watch::Sender<u64>,
    pub copied: broadcast::Sender<(String, Arc<Clip>)>,
}

pub(crate) struct Live {
    pub dir: SessionDir,
    /// Where this session's pictures are kept (docs/32), outside the RAM its directory may be.
    pictures: PathBuf,
    state: Mutex<State>,
    resized: Condvar,
    events: broadcast::Sender<PaneEvent>,
    master: Mutex<Option<OwnedFd>>,
    activity: Mutex<Activity>,
    told: Told,
    pulses: Pulses,
    alarm: Alarm,
    jobs: AtomicU64,
    pub walks: AtomicU64,
    #[cfg(test)]
    looks: AtomicU64,
    stop: AtomicBool,
    /// Taken when the node starts following, not when its tail thread first reads: the program
    /// can write in between, and what it writes then is asked of this node.
    replay_end: Option<u64>,
    resume: Option<Resume>,
    closing: Arc<AtomicBool>,
    intake: Mutex<Option<Arc<Intake>>>,
    keepers: KeeperWatch,
}

#[derive(Default)]
struct Pulses {
    history: Pulse,
    screen: Pulse,
    status: Pulse,
}

struct State {
    screen: Screen,
    /// The log offset the screen has been fed to, and the one last checkpointed.
    offset: u64,
    saved: Option<u64>,
    replayed: bool,
    title: String,
    alternate: bool,
    history: History,
    clears: u64,
    /// Taken from the journal record that sized `screen`, not from `size.json`: the keeper
    /// renames that into place after the record, and a listing read between the two (a kqueue
    /// watch wakes on its `.tmp`) would pair the new size with the old holder.
    holder: String,
}

/// What `read_scrollback` answers depends on; when it moves, [`Pulses::history`] is bumped.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct History {
    first: u32,
    rows: u32,
    alternate: bool,
    size: (u16, u16),
}

impl History {
    fn of(screen: &Screen) -> Self {
        Self {
            first: screen.first_row(),
            rows: screen.history_rows(),
            alternate: screen.alternate_screen(),
            size: screen.size(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reading {
    offset: u64,
    clears: u64,
    size: (u16, u16),
}

#[derive(Default)]
struct Activity {
    input: Option<Instant>,
    resized: Option<Instant>,
    output: Option<Instant>,
    working: bool,
    done: bool,
    /// The status word and the report count it was published at: a report changes which source the
    /// herd reads the status from even when its word is the one output had already earned.
    published: Option<(AgentStatus, u64)>,
    typed_at_report: Option<u64>,
    job: Option<(u32, Option<String>)>,
    look: Option<Instant>,
    looked: Option<Instant>,
    chase: Option<(u32, Instant)>,
    /// The keeper that died, and when to look whether it has a successor.
    orphan: Option<(u32, Instant)>,
    /// When a screen change no published status has followed yet is published anyway: whoever
    /// reads more than the status word off the screen (a dialog, #42) is told of it only then.
    settle: Option<Instant>,
}

pub(crate) struct Joined {
    pub reset: PaneEvent,
    pub full: PaneEvent,
    pub events: broadcast::Receiver<PaneEvent>,
}

impl Live {
    pub fn start(
        dir: SessionDir,
        pictures: PathBuf,
        told: Told,
        resume: Option<Resume>,
        token: Option<kampr_core::resume::Token>,
        closing: Arc<AtomicBool>,
    ) -> Arc<Self> {
        Self::start_watching(
            dir,
            pictures,
            told,
            resume,
            token,
            closing,
            KeeperWatch::default(),
        )
    }

    fn start_watching(
        dir: SessionDir,
        pictures: PathBuf,
        told: Told,
        resume: Option<Resume>,
        token: Option<kampr_core::resume::Token>,
        closing: Arc<AtomicBool>,
        keepers: KeeperWatch,
    ) -> Arc<Self> {
        let (cols, rows) = size_of(&dir);
        let holder = dir.size().map_or_else(|| "spawn".to_string(), |s| s.holder);
        let typed_at_report = read_at(&dir);
        let replay_end = dir.log_end().ok();
        let intake = Intake::open(resume.as_ref(), &dir, token, &closing);
        let live = Arc::new(Self {
            dir,
            pictures,
            state: Mutex::new(State {
                screen: Screen::new(cols, rows, SCROLLBACK_ROWS),
                offset: 0,
                saved: None,
                replayed: false,
                title: String::new(),
                alternate: false,
                history: History::default(),
                clears: 0,
                holder,
            }),
            resized: Condvar::new(),
            events: broadcast::channel(LIVE_DEPTH).0,
            master: Mutex::new(None),
            activity: Mutex::new(Activity {
                typed_at_report,
                ..Activity::default()
            }),
            told,
            pulses: Pulses::default(),
            alarm: Alarm::new().expect("an alarm"),
            jobs: AtomicU64::new(0),
            walks: AtomicU64::new(0),
            #[cfg(test)]
            looks: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            replay_end,
            intake: Mutex::new(intake),
            resume,
            closing,
            keepers,
        });
        let tail = live.clone();
        std::thread::Builder::new()
            .name(format!("kampr-native-{}", live.dir.id()))
            .spawn(move || tail.tail())
            .expect("a tail thread");
        let clock = live.clone();
        std::thread::Builder::new()
            .name(format!("kampr-native-{}", live.dir.id()))
            .spawn(move || clock.clock())
            .expect("a clock thread");
        live
    }

    pub fn stop(&self) {
        if let Some(intake) = self.intake.lock().unwrap().as_ref() {
            intake.stop();
        }
        self.stop.store(true, Ordering::Relaxed);
        self.alarm.ring();
    }

    pub fn join(&self) -> Joined {
        let mut state = self.state.lock().unwrap();
        if let Some(diff) = state.screen.frame_diff() {
            let _ = self.events.send(PaneEvent::Bytes {
                full: false,
                bytes: diff,
            });
        }
        let events = self.events.subscribe();
        let (cols, rows) = state.screen.size();
        Joined {
            reset: PaneEvent::Reset { cols, rows },
            full: PaneEvent::Bytes {
                full: true,
                bytes: state.screen.frame_full(),
            },
            events,
        }
    }

    pub fn with_screen<T>(&self, f: impl FnOnce(&Screen) -> T) -> T {
        f(&self.state.lock().unwrap().screen)
    }

    /// Tells one screen of this session from a later one; `None` before the log has been read.
    pub fn reading(&self) -> Option<Reading> {
        let state = self.state.lock().unwrap();
        state.replayed.then(|| Reading {
            offset: state.offset,
            clears: state.clears,
            size: state.screen.size(),
        })
    }

    pub fn still(&self) -> String {
        self.state.lock().unwrap().screen.still()
    }

    pub fn with_held_screen<T>(&self, f: impl FnOnce(&Screen, &str) -> T) -> T {
        let state = self.state.lock().unwrap();
        f(&state.screen, &state.holder)
    }

    fn resize(&self, cols: u16, rows: u16, holder: &str) {
        let mut state = self.state.lock().unwrap();
        let rehold = state.holder != holder;
        if rehold {
            state.holder = holder.to_string();
        }
        if state.screen.size() == (cols, rows) {
            drop(state);
            if rehold {
                self.resized.notify_all();
            }
            return;
        }
        state.screen.resize(cols, rows);
        // A resized screen's next diff is drawn against a blank grid of the new size, which is
        // what a consumer holds after a `Reset`.
        let _ = self.events.send(PaneEvent::Reset { cols, rows });
        if let Some(bytes) = state.screen.frame_diff() {
            let _ = self.events.send(PaneEvent::Bytes { full: true, bytes });
        }
        self.history_moved(&mut state);
        drop(state);
        self.resized.notify_all();
        self.activity.lock().unwrap().resized = Some(Instant::now());
    }

    /// Kept past a restart by a checkpoint at the offset it was made at, which is where a replay
    /// starts; the checkpoints of what it erased go with it. Waited for, since half a sequence
    /// cannot be carried in one.
    pub fn clear(&self) -> anyhow::Result<()> {
        let deadline = Instant::now() + CLAIMED;
        loop {
            let mut state = self.state.lock().unwrap();
            if state.screen.alternate_screen() {
                anyhow::bail!("a full-screen program is drawing this session; it has no scrollback to clear");
            }
            let sized = kampr_keep::size_at(self.dir.path(), state.offset)
                .is_ok_and(|s| (s.cols, s.rows) == state.screen.size());
            if state.replayed && sized && state.screen.checkpoint().is_some() {
                return self.cleared(&mut state);
            }
            drop(state);
            if Instant::now() >= deadline {
                anyhow::bail!("the program is part way through writing to its screen; try again");
            }
            std::thread::sleep(CHASE_STEP);
        }
    }

    fn cleared(&self, state: &mut State) -> anyhow::Result<()> {
        state.screen.clear();
        state.clears += 1;
        let bytes = state
            .screen
            .checkpoint()
            .ok_or_else(|| anyhow::anyhow!("the cleared screen cannot be kept"))?;
        replay::write_cleared(self.dir.path(), state.offset, &bytes)?;
        state.saved = Some(state.offset);
        let (cols, rows) = state.screen.size();
        let _ = self.events.send(PaneEvent::Reset { cols, rows });
        if let Some(bytes) = state.screen.frame_diff() {
            let _ = self.events.send(PaneEvent::Bytes { full: true, bytes });
        }
        self.history_moved(state);
        self.pulses.screen.bump();
        Ok(())
    }

    fn history_moved(&self, state: &mut State) {
        let now = History::of(&state.screen);
        if state.history != now {
            state.history = now;
            self.pulses.history.bump();
        }
    }

    pub fn changes(&self) -> PaneChanges {
        PaneChanges {
            history: Some(self.pulses.history.subscribe()),
            screen: Some(self.pulses.screen.subscribe()),
            status: Some(self.pulses.status.subscribe()),
        }
    }

    pub fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        // The tail can feed the echo before write_master returns, and an echo fed with no
        // keystroke on record is read as the program working.
        self.activity.lock().unwrap().input = Some(Instant::now());
        // Counted before the write: a report it sets off can be read before it returns, and is news.
        let reports = self.state.lock().unwrap().screen.program_reports();
        self.write_master(bytes)?;
        let mut activity = self.activity.lock().unwrap();
        activity.done = false;
        if activity.typed_at_report != Some(reports) {
            activity.typed_at_report = Some(reports);
            mark_read(&self.dir, reports);
        }
        drop(activity);
        self.tick();
        self.look_by(Instant::now() + LOOK);
        Ok(())
    }

    /// Returns once the tail has met the resize in the journal, so the screen is at the size
    /// asked for when the caller next looks.
    pub fn claim(&self, cols: u16, rows: u16, holder: &str) -> std::io::Result<()> {
        kampr_keep::claim_size(&self.dir, cols, rows, holder)?;
        let state = self.state.lock().unwrap();
        let _ = self
            .resized
            .wait_timeout_while(state, CLAIMED, |s| {
                s.screen.size() != (cols, rows) || s.holder != holder
            })
            .unwrap();
        Ok(())
    }

    /// The keeper writes `exit.json` after the child's last byte reached the log, and nothing wakes
    /// the tail for it, so whoever reads the program settles it: what ran or waited on the child
    /// is over once the screen has read to the log's end.
    fn settle_exit(&self) {
        if self.dir.exit().is_none() {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if self.dir.log_end().is_ok_and(|end| end <= state.offset) {
            state.screen.process_ended();
        }
    }

    pub fn program(&self) -> Option<ProgramRecords> {
        self.settle_exit();
        let state = self.state.lock().unwrap();
        let records = state.screen.program();
        (!records.is_empty()).then(|| records.clone())
    }

    /// Nobody has typed since the latest report.
    pub fn unread(&self) -> bool {
        let reports = self.state.lock().unwrap().screen.program_reports();
        self.activity.lock().unwrap().typed_at_report != Some(reports)
    }

    /// The harness's own report when it makes them (#600), the output window otherwise. Its `done`
    /// is read, as the window's is, once somebody types; it has no error word, so an error is idle.
    pub fn status(&self) -> AgentStatus {
        self.settle_exit();
        let exited = self.dir.exit().is_some();
        let (program, reports) = {
            let state = self.state.lock().unwrap();
            (
                state.screen.program().fold().map(|p| p.state),
                state.screen.program_reports(),
            )
        };
        let mut activity = self.activity.lock().unwrap();
        if let Some(state) = program.filter(|_| !exited) {
            return match state {
                ProgramState::Working => AgentStatus::Working,
                ProgramState::Blocked => AgentStatus::Blocked,
                ProgramState::Done if activity.typed_at_report != Some(reports) => AgentStatus::Done,
                ProgramState::Done | ProgramState::Idle | ProgramState::Error => AgentStatus::Idle,
            };
        }
        let working = !exited && activity.output.is_some_and(|at| at.elapsed() < WORKING);
        if activity.working && !working {
            activity.done = true;
        }
        activity.working = working;
        match (working, activity.done) {
            (true, _) => AgentStatus::Working,
            (false, true) => AgentStatus::Done,
            (false, false) => AgentStatus::Idle,
        }
    }

    fn tick(&self) {
        let status = self.status();
        let reports = self.state.lock().unwrap().screen.program_reports();
        let mut activity = self.activity.lock().unwrap();
        if activity.published != Some((status, reports)) {
            activity.published = Some((status, reports));
            activity.settle = None;
            drop(activity);
            self.publish();
        }
    }

    fn publish(&self) {
        self.pulses.status.bump();
        self.bump();
    }

    fn bump(&self) {
        self.told.topology.send_modify(|n| *n += 1);
    }

    /// What the herd was last told the job is, so that [`Live::follow_job`] corrects the herd
    /// rather than its own last look: a job that lives between two of its looks, as `cat` ended at
    /// once by ctrl-d does, is otherwise published and never taken back.
    pub(crate) fn published_job(&self, job: Option<(u32, Option<String>)>) {
        let mut activity = self.activity.lock().unwrap();
        if activity.job != job {
            activity.job = job;
            drop(activity);
            self.jobs.fetch_add(1, Ordering::Release);
            self.alarm.ring();
        }
    }

    /// Moves whenever the foreground job does, and before `screen` is bumped for it, so an answer
    /// cached against it is stale by the time a woken reader asks.
    pub fn job_revision(&self) -> u64 {
        self.jobs.load(Ordering::Acquire)
    }

    fn look_by(&self, at: Instant) {
        {
            let mut activity = self.activity.lock().unwrap();
            if activity.look.is_some_and(|look| look <= at) {
                return;
            }
            activity.look = Some(at);
        }
        self.alarm.ring_by(at);
    }

    /// A job that starts or ends may print nothing the status sees, as a `cat` ended by ctrl-d
    /// does when the shell's prompt lands inside the echo window, and the herd would go on naming
    /// it. Looked for after output or input, and when the job's leader ends.
    fn follow_job(&self) {
        #[cfg(test)]
        self.looks.fetch_add(1, Ordering::Relaxed);
        let job = self
            .dir
            .keeper()
            .and_then(|k| procs::foreground(k.child))
            .map(|fg| (fg.pid, procs::job(&fg)));
        let now = Instant::now();
        let mut activity = self.activity.lock().unwrap();
        activity.looked = Some(now);
        activity.chase = activity
            .chase
            .filter(|(pid, until)| now < *until && job.as_ref().is_some_and(|(at, _)| at == pid));
        if activity.chase.is_some() {
            activity.look = Some(now + CHASE_STEP);
        }
        if activity.job != job {
            activity.job = job;
            drop(activity);
            self.jobs.fetch_add(1, Ordering::Release);
            self.pulses.screen.bump();
            self.bump();
        }
    }

    /// The window's end, the job's next look and the job leader's end are all this thread waits
    /// for, so a session nobody types into and that prints nothing never wakes it.
    fn clock(self: Arc<Self>) {
        let mut watched = None;
        let mut exit = None;
        let mut keeper = None;
        while !self.stop.load(Ordering::Relaxed) {
            if keeper.is_none() {
                keeper = self.watch_keeper();
            }
            let (until, job) = self.schedule();
            if job != watched {
                watched = job;
                exit = job.and_then(|pid| kampr_watch::Exit::open(pid).ok().flatten());
            }
            match self
                .alarm
                .wait(until, [exit.as_ref(), keeper.as_ref().map(|(_, exit)| exit)])
            {
                Ok([job, kept]) => {
                    let now = Instant::now();
                    if job {
                        exit = None;
                        let mut activity = self.activity.lock().unwrap();
                        activity.chase = watched.map(|pid| (pid, now + CHASE_FOR));
                        activity.look = Some(now);
                    }
                    if kept && let Some((pid, _)) = keeper.take() {
                        self.activity.lock().unwrap().orphan = Some((pid, now + self.keepers.retaken));
                    }
                }
                Err(e) => {
                    tracing::debug!(session = %self.dir.id(), error = %e, "waiting on a native session's clock");
                    std::thread::sleep(RETRY);
                }
            }
            let look = {
                let mut activity = self.activity.lock().unwrap();
                let due = activity.look.is_some_and(|at| at <= Instant::now());
                if due {
                    activity.look = None;
                }
                due
            };
            if look {
                self.follow_job();
            }
            self.let_go_of_an_orphan();
            self.tick();
            let settled = {
                let mut activity = self.activity.lock().unwrap();
                let due = activity.settle.is_some_and(|at| at <= Instant::now());
                if due {
                    activity.settle = None;
                }
                due
            };
            if settled {
                self.publish();
            }
        }
    }

    /// One that died before it was watched has nobody to say so, nor has one that is still listed and
    /// cannot be watched any more.
    fn watch_keeper(&self) -> Option<(u32, kampr_watch::Exit)> {
        let pid = self.dir.keeper()?.keeper;
        if self.dead_already(pid) {
            return None;
        }
        let kept = (self.keepers.kept)(&self.dir);
        if kept && let Some(exit) = (self.keepers.open)(pid) {
            return Some((pid, exit));
        }
        if kept || (self.master.lock().unwrap().is_some() && self.dir.alive()) {
            let mut activity = self.activity.lock().unwrap();
            activity
                .orphan
                .get_or_insert((pid, Instant::now() + self.keepers.retaken));
        }
        None
    }

    /// Its end has been announced, and would be again at once by one a Mac still lists.
    fn dead_already(&self, pid: u32) -> bool {
        let activity = self.activity.lock().unwrap();
        activity.orphan.is_some_and(|(dead, _)| dead == pid)
    }

    /// With its keeper gone for good nothing reads what the program writes, and the master this
    /// node typed through is all that keeps its terminal from hanging up.
    fn let_go_of_an_orphan(&self) {
        let dead = {
            let mut activity = self.activity.lock().unwrap();
            let Some((dead, _)) = activity.orphan.filter(|(_, at)| *at <= Instant::now()) else {
                return;
            };
            activity.orphan = None;
            dead
        };
        // It is either a successor, which the clock's next turn watches, or the one that died, which
        // a Mac lists as running for as long as its exit takes. That one is given longer here and not
        // by the next turn: unlisted in between, it would be looked for by nobody.
        if (self.keepers.kept)(&self.dir) {
            self.activity.lock().unwrap().orphan = Some((dead, Instant::now() + self.keepers.retaken));
            return;
        }
        *self.master.lock().unwrap() = None;
        let deadline = Instant::now() + CHASE_FOR;
        while self.dir.alive() && Instant::now() < deadline && !self.stop.load(Ordering::Relaxed) {
            std::thread::sleep(CHASE_STEP);
        }
        self.publish();
    }

    fn schedule(&self) -> (Option<Instant>, Option<u32>) {
        let now = Instant::now();
        let activity = self.activity.lock().unwrap();
        let window = activity
            .output
            .map(|at| at + WORKING)
            .filter(|end| activity.working && *end > now);
        let until = window
            .into_iter()
            .chain(activity.look)
            .chain(activity.settle)
            .chain(activity.orphan.map(|(_, at)| at))
            .min();
        let job = activity
            .job
            .as_ref()
            .filter(|(_, name)| name.is_some())
            .map(|(pid, _)| *pid);
        (until, job)
    }

    fn master(&self) -> std::io::Result<OwnedFd> {
        let mut master = self.master.lock().unwrap();
        if let Some(fd) = master.as_ref() {
            return fd.try_clone();
        }
        let fd = kampr_keep::borrow(&self.dir)?;
        let out = fd.try_clone()?;
        *master = Some(fd);
        Ok(out)
    }

    fn write_master(&self, mut bytes: &[u8]) -> std::io::Result<()> {
        let fd = self.master()?;
        while !bytes.is_empty() {
            match rustix::io::write(&fd, bytes) {
                Ok(n) => bytes = &bytes[n..],
                Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => {}
                Err(e) => {
                    *self.master.lock().unwrap() = None;
                    return Err(e.into());
                }
            }
        }
        Ok(())
    }

    fn tail(self: Arc<Self>) {
        self.follow_log();
        self.stop();
    }

    fn follow_log(&self) {
        let Some(mut reader) = self.resume() else {
            return;
        };
        let mut replay_end = self.replay_end.unwrap_or_else(|| reader.end().unwrap_or(0));
        let mut buf = vec![0u8; CHUNK];
        while !self.stop.load(Ordering::Relaxed) {
            let from = reader.offset();
            match reader.read(&mut buf) {
                Ok(Replay::Data(n)) => {
                    let split = replay_end.saturating_sub(from).min(n as u64) as usize;
                    if split > 0 {
                        let mut state = self.state.lock().unwrap();
                        let fed = state.screen.feed(&buf[..split]);
                        self.keep(&fed);
                        state.offset = from + split as u64;
                        drop(state);
                        self.resumed(from, &fed, true);
                    }
                    if split < n {
                        self.feed_live(from + split as u64, &buf[split..n]);
                    }
                }
                Ok(Replay::Resize(to)) => {
                    self.resize(to.cols, to.rows, &to.holder);
                }
                Ok(Replay::Truncated { .. }) => {
                    let Some(resumed) = self.resume() else {
                        return;
                    };
                    reader = resumed;
                    replay_end = replay_end.max(reader.end().unwrap_or(0));
                }
                Ok(Replay::CaughtUp) => {
                    let replayed = self.caught_up();
                    let finished =
                        self.dir.exit().is_some() && reader.end().is_ok_and(|end| end <= reader.offset());
                    self.settle_exit();
                    self.tick();
                    if replayed {
                        self.publish();
                    }
                    self.checkpoint(false);
                    if finished {
                        self.checkpoint(true);
                        return;
                    }
                    if reader.wait(SAFETY_NET).is_err() {
                        std::thread::sleep(RETRY);
                    }
                }
                Err(e) => {
                    if !self.dir.path().exists() {
                        return;
                    }
                    tracing::debug!(session = %self.dir.id(), error = %e, "reading a native session's log");
                    std::thread::sleep(RETRY);
                }
            }
        }
        self.checkpoint(true);
    }

    /// The screen from the newest retained checkpoint, or the log's oldest byte. A consumer
    /// already following gets a `Reset`, since what it holds is of the screen this replaces.
    fn resume(&self) -> Option<SizedReader> {
        loop {
            match replay::resume(self.dir.path(), SCROLLBACK_ROWS) {
                Ok(resumed) => {
                    let mut state = self.state.lock().unwrap();
                    let (cols, rows) = resumed.screen.size();
                    state.screen = resumed.screen;
                    state.holder = resumed.reader.size().holder.clone();
                    state.offset = resumed.reader.offset();
                    state.saved = match resumed.origin {
                        Origin::Checkpoint(at) => Some(at),
                        Origin::Start | Origin::MidStream(_) => None,
                    };
                    let _ = self.events.send(PaneEvent::Reset { cols, rows });
                    self.history_moved(&mut state);
                    drop(state);
                    self.resized.notify_all();
                    return Some(resumed.reader);
                }
                Err(e) => {
                    if self.stop.load(Ordering::Relaxed) || !self.dir.path().exists() {
                        return None;
                    }
                    tracing::warn!(session = %self.dir.id(), error = %e, "cannot read a native session's log");
                    std::thread::sleep(RETRY);
                }
            }
        }
    }

    /// `finishing` writes one whatever the distance from the last, for a node going away. A
    /// resize journalled at the offset but not yet applied would make the state wrong for the
    /// offset, so a screen whose size the journal disagrees with is not saved.
    pub fn checkpoint(&self, finishing: bool) {
        let (offset, bytes) = {
            let mut state = self.state.lock().unwrap();
            let due = match state.saved {
                Some(saved) if saved == state.offset => false,
                Some(saved) => finishing || state.offset >= saved + replay::EVERY,
                None => finishing || state.offset >= replay::EVERY,
            };
            if !due || state.offset == 0 {
                return;
            }
            let journal = kampr_keep::size_at(self.dir.path(), state.offset)
                .ok()
                .map(|s| (s.cols, s.rows));
            if journal != Some(state.screen.size()) {
                return;
            }
            let Some(bytes) = state.screen.checkpoint() else {
                return;
            };
            state.saved = Some(state.offset);
            (state.offset, bytes)
        };
        if let Err(e) = replay::write(self.dir.path(), offset, &bytes) {
            tracing::debug!(session = %self.dir.id(), error = %e, "writing a checkpoint");
        }
    }

    /// True the first time, when the screen has just become the replayed one: anything published
    /// before it, as a herd's look waking the clock can, was of the screen before the replay.
    fn caught_up(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        let first = !state.replayed;
        if first {
            state.replayed = true;
            state.title = state.screen.title().to_string();
            state.alternate = state.screen.alternate_screen();
            if let Some(bytes) = state.screen.frame_diff() {
                let _ = self.events.send(PaneEvent::Bytes { full: false, bytes });
            }
            drop(state);
            self.look_by(Instant::now());
            state = self.state.lock().unwrap();
        }
        self.history_moved(&mut state);
        first
    }

    /// Only bytes the program writes from now on are answered: a query in the replayed log was
    /// asked of whoever was there when it was written, and answering it again types the answer
    /// into whatever is reading the terminal today.
    /// A session another process made (`kampr new`, a node before a restart) has its token only in
    /// `resume.token`, which may land after this node first looked; each report looks again.
    fn resumed(&self, from: u64, fed: &Feed, replayed: bool) {
        if fed.resume.is_empty() {
            return;
        }
        let intake = {
            let mut held = self.intake.lock().unwrap();
            if held.is_none() {
                *held = Intake::open(self.resume.as_ref(), &self.dir, None, &self.closing);
            }
            held.clone()
        };
        if let Some(intake) = intake {
            for resumed in &fed.resume {
                intake.report(&resumed.body, from + resumed.end as u64, replayed);
            }
        }
    }

    fn feed_live(&self, at: u64, bytes: &[u8]) {
        let (fed, moved) = {
            let mut state = self.state.lock().unwrap();
            let fed = state.screen.feed(bytes);
            self.keep(&fed);
            state.offset = at + bytes.len() as u64;
            // A diff costs the whole screen, a parse only the bytes. Nobody following loses
            // nothing: `join` takes the diff that catches `sent` up before it subscribes.
            if self.events.receiver_count() > 0
                && let Some(diff) = state.screen.frame_diff()
            {
                let _ = self.events.send(PaneEvent::Bytes {
                    full: false,
                    bytes: diff,
                });
            }
            let title = state.screen.title() != state.title;
            let alternate = state.screen.alternate_screen() != state.alternate;
            if title || alternate {
                state.title = state.screen.title().to_string();
                state.alternate = state.screen.alternate_screen();
            }
            if alternate {
                self.pulses.screen.bump();
            }
            self.history_moved(&mut state);
            (fed, title || alternate)
        };
        {
            let mut activity = self.activity.lock().unwrap();
            let now = Instant::now();
            if [activity.input, activity.resized]
                .into_iter()
                .flatten()
                .all(|at| now.saturating_duration_since(at) > ECHO)
            {
                activity.output = Some(now);
            }
            activity.settle = Some(now + WORKING);
        }
        self.resumed(at, &fed, false);
        for clip in &fed.copied {
            let _ = self
                .told
                .copied
                .send((format!("{PREFIX}{}", self.dir.id()), Arc::new(clip.clone())));
        }
        self.spend(at, &fed);
        let replies = self.ours(at, &fed);
        if !replies.is_empty()
            && let Err(e) = self.write_master(&replies)
        {
            tracing::debug!(session = %self.dir.id(), error = %e, "answering a terminal query");
        }
        if moved {
            self.bump();
        }
        self.tick();
        // The clock this wakes also takes up the output window's new end.
        let soon = Instant::now() + LOOK;
        let looked = self.activity.lock().unwrap().looked;
        self.look_by(looked.map_or(soon, |at| soon.max(at + LOOK_FLOOR)));
    }

    /// Before any frame that shows the cells, so a client that fetches the picture they name finds it.
    pub(crate) fn pictures(&self) -> &std::path::Path {
        &self.pictures
    }

    fn keep(&self, fed: &Feed) {
        if !fed.graphics.is_empty()
            && let Err(e) = crate::graphics::store::apply(&self.pictures, &fed.graphics)
        {
            tracing::debug!(session = %self.dir.id(), error = %e, "keeping a picture");
        }
    }

    /// kitty has the terminal delete what it read, and a hosting terminal reads it too: deleting
    /// it here would leave that one nothing. A replay never deletes; the file was the program's
    /// then.
    fn spend(&self, at: u64, fed: &Feed) {
        if fed.spent.is_empty() {
            return;
        }
        let hosts = self.dir.hosts_settled().unwrap_or_else(|_| self.dir.hosts());
        for (end, path) in &fed.spent {
            if !hosts.iter().any(|h| h.covers(at + *end as u64)) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// A hosting terminal answers for itself, `OSC 7501` through `kampr attach`, every query that
    /// ends past the offset it registered at; answering one of those as well would hand the
    /// program two replies to one question. The rest are the node's (docs/17 §4).
    fn ours(&self, at: u64, fed: &Feed) -> Vec<u8> {
        if fed.asked.is_empty() {
            return Vec::new();
        }
        let hosts = self.dir.hosts_settled().unwrap_or_else(|_| self.dir.hosts());
        fed.asked
            .iter()
            .filter(|ask| !hosts.iter().any(|h| h.covers(at + ask.end as u64)))
            .flat_map(|ask| fed.replies[ask.reply.clone()].iter().copied())
            .collect()
    }
}

pub(crate) fn size_of(dir: &SessionDir) -> (u16, u16) {
    match dir.size() {
        Some(size) => (size.cols, size.rows),
        None => dir.spec().map_or((80, 24), |spec| (spec.cols, spec.rows)),
    }
}

// The harness's `done` stays until somebody types, and a node restart must not bring back one that
// was read already.
fn read_at(dir: &SessionDir) -> Option<u64> {
    std::fs::read_to_string(dir.path().join(READ))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn mark_read(dir: &SessionDir, reports: u64) {
    let path = dir.path().join(READ);
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, reports.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}
