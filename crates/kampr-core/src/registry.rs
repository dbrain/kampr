use crate::provider::{Input, PaneEvent, PaneInfo, PaneStream, Provider};
use crate::push::{Pulse, PulseRx};
use crate::scrollback::{Ingest, ScrollbackDoc, ScrollbackRing};
use crate::wire::Cursor;
use anyhow::Result;
use kampr_journal::{Caret, Frame};
use kampr_term::{Emulator, RowDiff};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub enum PaneUpdate {
    Reset {
        cols: u16,
        rows: u16,
        rows_data: Arc<Vec<RowDiff>>,
        cursor: Cursor,
        links: Arc<Vec<String>>,
    },
    Patch {
        rows: Arc<Vec<RowDiff>>,
        cursor: Cursor,
        new_links: Arc<Vec<String>>,
    },
}

impl PaneUpdate {
    pub fn rows(&self) -> &[RowDiff] {
        match self {
            Self::Reset { rows_data, .. } => rows_data,
            Self::Patch { rows, .. } => rows,
        }
    }

    pub fn geometry(&self) -> Option<(u16, u16)> {
        match self {
            Self::Reset { cols, rows, .. } => Some((*cols, *rows)),
            Self::Patch { .. } => None,
        }
    }

    pub fn is_reset(&self) -> bool {
        matches!(self, Self::Reset { .. })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error("the pane is no longer being watched")]
    Closed,
}

#[derive(Debug, Clone, Copy)]
pub struct RegistryConfig {
    /// Per-pane fan-out depth. Overflowing it costs a watcher one `grid.reset`, never a stall.
    pub broadcast_capacity: usize,
    /// How long a pending reset waits for its first frame before publishing anyway, so a pane
    /// that produces no output still reports its geometry.
    pub reset_flush_after: Duration,
    /// How long the very first watcher waits for real geometry, so no client is ever handed the
    /// placeholder grid that exists before the provider's first `Reset`.
    pub first_grid_wait: Duration,
    pub history: HistoryPolicy,
    pub scrollback_max_rows: usize,
}

/// How often a watched pane's history is re-read.
///
/// Successive reads must overlap or the ring cannot be stitched, and they stop overlapping the
/// moment more than herdr's 1000-row read cap accumulates between them (probe #51). The gap
/// threshold is therefore `1000 / rows-per-second`, and the cadence is derived from a *measured*
/// row rate rather than a guess: the growth of the ring between two reads is exactly the quantity
/// that matters. Frame content cannot supply it — herdr coalesces a burst to end state, so
/// `seq 1 20000` arrives as three frames (probe #23/#25) and counting newlines in them would
/// under-count by three orders of magnitude.
#[derive(Debug, Clone, Copy)]
pub struct HistoryPolicy {
    /// Rows allowed to accumulate between reads — which is also **how far behind the pane a
    /// reader's history is allowed to be**, and that is the tighter of the two demands.
    ///
    /// It was 400, sized only as a margin under herdr's 1000-row cap, and at that budget a pane
    /// producing forty rows a second was read twice a second: the rows that had left the live grid
    /// sat in neither half of what the client draws for seconds at a time, and the surface joined
    /// the grid straight onto history that did not continue it. Measured on a real pane at that
    /// rate, the worst seam was **158 rows** (probe #529).
    ///
    /// So the budget is now the display bound, and the cap margin is a consequence of it rather
    /// than its purpose. The lay-out this pays for is incremental
    /// ([`ScrollbackRing::render_since`]), so a read costs its own rows instead of the ring's
    /// whole depth, which is what makes a cadence this fast affordable at all.
    ///
    /// **What it costs herdr was counted rather than argued**: +1.4 calls a second on a producing
    /// watched pane, the scrollback read itself going 0.2 → 0.9/s, against a seam of 79 rows
    /// becoming 10 (probe #533). The interval is derived from a *smoothed* rate and the ring is
    /// only re-read once it has moved, so the fivefold the formula suggests does not arrive.
    pub row_budget: u32,
    pub fastest: Duration,
    /// Ceiling while the pane is producing frames at all.
    pub quiet: Duration,
    /// A pane producing nothing is not polled on this timer at all — it waits here to be woken
    /// by a frame, and this is only the backstop.
    pub idle: Duration,
}

impl Default for HistoryPolicy {
    fn default() -> Self {
        Self {
            row_budget: 8,
            fastest: Duration::from_millis(100),
            quiet: Duration::from_secs(2),
            idle: Duration::from_secs(30),
        }
    }
}

impl HistoryPolicy {
    /// `row_budget` rows' worth of time at the estimated rate, bounded at both ends.
    ///
    /// Below the `fastest` clamp the pane is producing faster than any cadence can follow and a
    /// gap is unavoidable; above it, the returned interval admits `row_budget` rows, which is the
    /// margin against herdr's 1000-row cap.
    pub fn interval_for_rate(&self, rows_per_sec: f64) -> Duration {
        if rows_per_sec <= 0.0 {
            return self.quiet;
        }
        Duration::try_from_secs_f64(self.row_budget as f64 / rows_per_sec)
            .unwrap_or(self.quiet)
            .clamp(self.fastest, self.quiet)
    }
}

/// Smoothed rows-per-second.
///
/// Terminal output is bursty — a shell loop emits three hundred rows in ten milliseconds and then
/// waits — so a single sample is worthless. An unsmoothed estimate reads zero the moment a poll
/// lands between bursts and drops the cadence back to `quiet` mid-stream, which is exactly how a
/// gap happens. The average decays instead.
#[derive(Debug, Clone, Copy, Default)]
pub struct RowRate {
    average: f64,
}

impl RowRate {
    const ALPHA: f64 = 0.4;
    /// Samples shorter than this measure scheduling noise, not the pane.
    const FLOOR: f64 = 0.001;

    pub fn observe(&mut self, rows: usize, elapsed: Duration) -> f64 {
        let seconds = elapsed.as_secs_f64();
        if seconds < Self::FLOOR {
            return self.average;
        }
        let sample = rows as f64 / seconds;
        self.average = if self.average == 0.0 {
            sample
        } else {
            Self::ALPHA * sample + (1.0 - Self::ALPHA) * self.average
        };
        self.average
    }

    pub fn get(&self) -> f64 {
        self.average
    }
}

/// What the adaptive poller is currently doing. Diagnostics only; nothing on the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistoryStatus {
    pub poll: Duration,
    pub rows_per_sec: f64,
}

impl Default for RegistryConfig {
    fn default() -> Self {
        Self {
            broadcast_capacity: 256,
            reset_flush_after: Duration::from_millis(300),
            first_grid_wait: Duration::from_secs(2),
            history: HistoryPolicy::default(),
            scrollback_max_rows: crate::scrollback::DEFAULT_MAX_ROWS,
        }
    }
}

struct PaneState {
    term: Emulator,
    links_sent: usize,
    pending_reset: bool,
    ready: bool,
    cursor_sent: Cursor,
}

/// Output seen on the pane's frame stream. The poller waits on this rather than on a timer, so a
/// quiet pane costs one parked task and no socket traffic at all.
#[derive(Default)]
struct Activity {
    frames: AtomicU64,
    woken: Notify,
    drawn: Pulse,
}

impl Activity {
    fn saw_frame(&self) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.woken.notify_one();
    }

    fn count(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
}

struct PaneEntry {
    pane_id: String,
    watchers: AtomicU64,
    state: Arc<Mutex<PaneState>>,
    history: Arc<Mutex<ScrollbackRing>>,
    /// Bumped by [`accumulate_history`] whenever the ring's *document* moved — a row added, the
    /// base advanced, or `capped` turning true. It is what a watcher waits on instead of polling,
    /// and it is deliberately not "an ingest happened": an ingest that stitched a read it already
    /// held changes nothing a client could see, and waking every socket for it would put the poll
    /// back with extra steps.
    history_rev: Arc<tokio::sync::watch::Sender<u64>>,
    drawn: Pulse,
    status: Arc<Mutex<HistoryStatus>>,
    tx: broadcast::Sender<PaneUpdate>,
    /// Whether [`pump`] is still running. The entry owns a `Sender` of its own so the broadcast
    /// channel can outlive its feeder, which is what made a dead pump indistinguishable from a
    /// pane nobody is typing in: `recv` simply parked, for ever, while the socket carrying it
    /// stayed up and answered every other question correctly (#268, and #233's shape one layer
    /// in). The pump holds the other half of this and nothing else does, so it goes when the task
    /// does — including when the task panics or is aborted, which no explicit flag would catch.
    alive: tokio::sync::watch::Receiver<()>,
    tasks: [JoinHandle<()>; 2],
}

impl PaneEntry {
    fn feeding(&self) -> bool {
        self.alive.has_changed().is_ok()
    }
}

impl Drop for PaneEntry {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// How long a lone Enter waits behind the pane's last other write (#619, #621). Claude took a
/// carriage return written within milliseconds of a retyped line, or of a pasted picture, for part
/// of it and kept it as a newline; one written 300 ms later submitted every time.
pub const SUBMIT_GAP: Duration = Duration::from_millis(300);

/// How fast a reply's words go into a pane (#666): Claude and Codex drew a paste placeholder for
/// 400-character writes back to back, Codex for them 50 ms apart, and neither for any written at
/// this rate. Each write a reply makes holds the pane's next write back by its own length.
pub const REPLY_BYTES_PER_SEC: u64 = 2_000;

/// Who a write is from: keys pressed at the terminal go at once, and a reply's words are paced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Terminal,
    Reply,
}

#[derive(Default)]
struct Turn {
    wrote: Option<tokio::time::Instant>,
    free: Option<tokio::time::Instant>,
}

impl Turn {
    fn due(&self, submit: bool) -> Option<tokio::time::Instant> {
        let gap = self.wrote.filter(|_| submit).map(|at| at + SUBMIT_GAP);
        gap.max(self.free)
            .filter(|due| *due > tokio::time::Instant::now())
    }

    fn took(&mut self, input: &Input, submit: bool, source: Source) {
        if submit {
            return;
        }
        let now = tokio::time::Instant::now();
        self.wrote = Some(now);
        self.free = match (source, input) {
            (Source::Reply, Input::Bytes(bytes)) => Some(now + paced(bytes.len())),
            (Source::Reply, Input::Paste(text)) => Some(now + paced(text.len())),
            _ => None,
        };
    }
}

fn paced(bytes: usize) -> Duration {
    Duration::from_micros(bytes as u64 * 1_000_000 / REPLY_BYTES_PER_SEC)
}

/// A pane's turn, and how many writes have been made in it.
#[derive(Clone, Default)]
struct Lane {
    turn: Arc<tokio::sync::Mutex<Turn>>,
    writes: Arc<AtomicU64>,
}

fn is_enter(input: &Input) -> bool {
    match input {
        Input::Bytes(bytes) => bytes == b"\r",
        Input::Keys(keys) => keys.len() == 1 && keys[0] == "Enter",
        Input::Paste(_) => false,
    }
}

/// How a write left [`PaneRegistry::send`]: written, or waiting on its own while it keeps the
/// pane's turn, an Enter out [`SUBMIT_GAP`] or a reply's words behind its last ones.
pub enum Written {
    Done(Result<()>),
    Held(tokio::task::JoinHandle<Result<()>>),
}

/// One emulator per pane, shared by every viewer and refcounted by [`Watcher`]s. The provider
/// stream is opened on the first watcher and dropped with the last.
pub struct PaneRegistry {
    provider: Arc<dyn Provider>,
    config: RegistryConfig,
    panes: Mutex<HashMap<String, Weak<PaneEntry>>>,
    /// Each pane's turn to be written to, taken in the order writes arrive from every socket, and
    /// when the pane last took something other than an Enter and may take more.
    turns: Mutex<HashMap<String, Lane>>,
    opening: tokio::sync::Mutex<()>,
    /// A revision, not a count: it only ever goes up, and a reader wants the edge.
    watcher_changes: Arc<tokio::sync::watch::Sender<u64>>,
}

impl PaneRegistry {
    pub fn new(provider: Arc<dyn Provider>) -> Arc<Self> {
        Self::with_config(provider, RegistryConfig::default())
    }

    pub fn with_config(provider: Arc<dyn Provider>, config: RegistryConfig) -> Arc<Self> {
        Arc::new(Self {
            provider,
            config,
            panes: Mutex::new(HashMap::new()),
            turns: Mutex::new(HashMap::new()),
            opening: tokio::sync::Mutex::new(()),
            watcher_changes: Arc::new(tokio::sync::watch::channel(0).0),
        })
    }

    pub async fn list_panes(&self) -> Result<Vec<PaneInfo>> {
        self.provider.list_panes().await
    }

    /// Bumps when the pane list or its geometry may have changed — the cue to re-read
    /// [`Self::list_panes`] and send a herd patch.
    pub fn topology(&self) -> tokio::sync::watch::Receiver<u64> {
        self.provider.topology()
    }

    pub async fn write(self: &Arc<Self>, pane_id: &str, input: Input, source: Source) -> Result<()> {
        match self.send(pane_id, input, source).await {
            Written::Done(written) => written,
            Written::Held(enter) => enter.await?,
        }
    }

    /// Writes in the order writes arrive, but returns once the write has its turn: a write that
    /// has to wait goes on waiting by itself, so the caller is free for other panes, and the
    /// next write to this pane queues behind it.
    pub async fn send(self: &Arc<Self>, pane_id: &str, input: Input, source: Source) -> Written {
        self.send_when(pane_id, input, source, |_| true).await
    }

    /// [`Self::send`], for a write that has to be right when its turn comes: `go` is asked then,
    /// with how many writes the pane has had, and one it refuses is not made.
    pub async fn send_when(
        self: &Arc<Self>,
        pane_id: &str,
        input: Input,
        source: Source,
        go: impl FnOnce(u64) -> bool + Send + 'static,
    ) -> Written {
        let lane = self.lane(pane_id);
        let mut turn = lane.turn.clone().lock_owned().await;
        let registry = self.clone();
        let pane = pane_id.to_string();
        let submit = is_enter(&input);
        let due = turn.due(submit);
        let write = async move {
            if let Some(due) = due {
                tokio::time::sleep_until(due).await;
            }
            if !go(lane.writes.load(Ordering::Relaxed)) {
                return Ok(());
            }
            turn.took(&input, submit, source);
            lane.writes.fetch_add(1, Ordering::Relaxed);
            registry.provider.write_pane(&pane, input).await
        };
        match due {
            Some(_) => Written::Held(tokio::spawn(write)),
            None => Written::Done(write.await),
        }
    }

    /// How many writes the pane has had, which says whether anything followed one of them.
    pub fn writes(&self, pane_id: &str) -> u64 {
        self.lane(pane_id).writes.load(Ordering::Relaxed)
    }

    fn lane(&self, pane_id: &str) -> Lane {
        self.turns
            .lock()
            .unwrap()
            .entry(pane_id.to_string())
            .or_default()
            .clone()
    }

    /// The ring as it stands, rendered.
    ///
    /// **No read of its own for a pane that is being watched.** [`accumulate_history`] already
    /// keeps that ring current, at a cadence derived from the pane's own row rate and chosen so
    /// two reads always overlap — and this used to poll the *same* `read_scrollback` beside it on
    /// a three-second timer **per watching socket**, measured at 22 calls a minute against 2 with
    /// scrollback off (#448). Three phones on one pane were three duplicated streams of it, and
    /// none of them made the ring any more current than the accumulator already had.
    ///
    /// An **unwatched** pane has no accumulator, so there the read is the only source there is
    /// and it gets a ring of its own. The `superseded` answer — the harness that took the
    /// screen, and whose ring holds the shell session that ran before it — belongs to
    /// [`accumulate_history`], which is the only place a ring exists to be superseded.
    /// Search this pane's whole history through the provider. See [`Provider::find`] — the ring
    /// held here is not what is searched, because it is a window on what herdr holds and the
    /// operator asked about the pane.
    pub async fn find(
        &self,
        pane_id: &str,
        query: &str,
        backward: bool,
        from: Option<u32>,
    ) -> Result<Option<crate::provider::Found>> {
        self.provider.find(pane_id, query, backward, from).await
    }

    pub async fn scrollback(&self, pane_id: &str) -> Result<Option<ScrollbackDoc>> {
        if let Some(entry) = self.lookup(pane_id) {
            return Ok(Some(entry.history.lock().unwrap().render()));
        }
        let Some(raw) = self.provider.read_scrollback(pane_id).await? else {
            return Ok(None);
        };
        let mut ring = ScrollbackRing::new(self.config.scrollback_max_rows);
        ring.ingest(&raw);
        Ok(Some(ring.render()))
    }

    /// The rows of a watched pane's history a reader has not been sent yet.
    ///
    /// The whole ring when `sent_era` says what they hold belongs to a run of rows this one did not
    /// grow from — the indices cannot say it on their own (see [`ScrollbackDoc::era`]).
    pub async fn scrollback_since(
        &self,
        pane_id: &str,
        sent_rows: u32,
        sent_era: u32,
    ) -> Result<Option<ScrollbackDoc>> {
        if let Some(entry) = self.lookup(pane_id) {
            return Ok(Some(
                entry.history.lock().unwrap().render_since(sent_rows, sent_era),
            ));
        }
        self.scrollback(pane_id).await
    }

    /// Drops what is held of `pane_id`, at every width it is viewed at: a read that comes back with
    /// no history says nothing about the rows held (#244), so a clear has to be told.
    pub fn clear_history(&self, pane_id: &str) {
        let open: Vec<_> = self
            .panes
            .lock()
            .unwrap()
            .values()
            .filter_map(std::sync::Weak::upgrade)
            .filter(|entry| crate::provider::split_view(&entry.pane_id).0 == pane_id)
            .collect();
        for entry in open {
            entry.history.lock().unwrap().cleared();
            entry.history_rev.send_modify(|r| *r += 1);
        }
    }

    /// Bumps when a watched pane's history document moves, so a client can be sent it when there
    /// is something to send rather than on a timer of its own. `None` for a pane nobody is
    /// watching: there is no accumulator behind one and so nothing to be told about.
    pub fn scrollback_changes(&self, pane_id: &str) -> Option<tokio::sync::watch::Receiver<u64>> {
        Some(self.lookup(pane_id)?.history_rev.subscribe())
    }

    /// Bumps once each frame of a watched pane has reached the grid [`Self::screen`] reads, so a
    /// reader of the screen can wait for it to move rather than poll it. `None` for an unwatched
    /// pane, which has no grid.
    pub fn frames(&self, pane_id: &str) -> Option<PulseRx> {
        Some(self.lookup(pane_id)?.drawn.subscribe())
    }

    /// The pane's visible grid as plain text, one string per row with trailing blanks trimmed,
    /// and the caret that goes with it.
    ///
    /// The emulator only exists while somebody is streaming the pane, so this is `None` for an
    /// unwatched pane and never opens anything to answer. It is the same grid the client is
    /// looking at — no `pane.read`, no socket call, no second emulation.
    ///
    /// The caret comes back **under the same lock as the rows**, because the two are only worth
    /// anything together: it is what tells an empty composer from one the harness has painted its
    /// own hint into, and a caret read a moment after the grid describes a screen that has moved.
    pub fn screen(&self, pane_id: &str) -> Option<Screen> {
        let entry = self.lookup(pane_id)?;
        let state = entry.state.lock().unwrap();
        if !state.ready {
            return None;
        }
        Some(Screen::of(&state.term))
    }

    pub fn history_status(&self, pane_id: &str) -> Option<HistoryStatus> {
        self.lookup(pane_id).map(|e| *e.status.lock().unwrap())
    }

    /// Counted rather than read off the refcount, because a [`PaneHold`] is a strong reference
    /// that nobody is looking through: the herd carries this number.
    pub fn watcher_count(&self, pane_id: &str) -> usize {
        let panes = self.panes.lock().unwrap();
        panes
            .iter()
            .filter(|(key, _)| crate::provider::split_view(key).0 == pane_id)
            .filter_map(|(_, entry)| entry.upgrade())
            .filter(|entry| entry.feeding())
            .map(|e| e.watchers.load(Ordering::Relaxed) as usize)
            .sum()
    }

    pub fn reflow(&self, pane_id: &str) -> crate::provider::Reflow {
        self.provider.reflow(pane_id)
    }

    /// Bumps whenever a viewer joins or leaves any pane.
    ///
    /// The herd carries `watchers`, and nothing else moves when a second phone opens a pane that
    /// is already streaming — no herdr event, no change to any snapshot. Without this the count
    /// would sit stale until the next reconciliation sweep, which is measured in tens of seconds.
    pub fn watchers_changed(&self) -> tokio::sync::watch::Receiver<u64> {
        self.watcher_changes.subscribe()
    }

    pub fn watched_panes(&self) -> Vec<String> {
        let mut panes = self.panes.lock().unwrap();
        panes.retain(|_, w| w.strong_count() > 0);
        panes.keys().cloned().collect()
    }

    pub async fn watch(&self, pane_id: &str) -> Result<Watcher> {
        if let Some(entry) = self.lookup(pane_id) {
            return Ok(self.attach(entry));
        }
        let _opening = self.opening.lock().await;
        if let Some(entry) = self.lookup(pane_id) {
            return Ok(self.attach(entry));
        }

        let stream = self.provider.watch_pane(pane_id).await?;
        let state = Arc::new(Mutex::new(PaneState {
            term: Emulator::new(1, 1),
            links_sent: 0,
            pending_reset: false,
            ready: false,
            cursor_sent: Cursor::default(),
        }));
        let (tx, _) = broadcast::channel(self.config.broadcast_capacity);
        let history = Arc::new(Mutex::new(ScrollbackRing::new(self.config.scrollback_max_rows)));
        let history_rev = Arc::new(tokio::sync::watch::channel(0u64).0);
        let activity = Arc::new(Activity::default());
        let drawn = activity.drawn.clone();
        let status = Arc::new(Mutex::new(HistoryStatus {
            poll: self.config.history.fastest,
            rows_per_sec: 0.0,
        }));
        let (alive_tx, alive) = tokio::sync::watch::channel(());
        let tasks = [
            tokio::spawn(pump(
                stream,
                state.clone(),
                tx.clone(),
                self.config.reset_flush_after,
                activity.clone(),
                alive_tx,
            )),
            tokio::spawn(accumulate_history(
                self.provider.clone(),
                pane_id.to_string(),
                history.clone(),
                history_rev.clone(),
                status.clone(),
                activity,
                self.config.history,
            )),
        ];
        let entry = Arc::new(PaneEntry {
            pane_id: pane_id.to_string(),
            watchers: AtomicU64::new(0),
            state,
            history,
            history_rev,
            drawn,
            status,
            tx,
            alive,
            tasks,
        });
        self.panes
            .lock()
            .unwrap()
            .insert(pane_id.to_string(), Arc::downgrade(&entry));
        // The lock is a create-once guard and nothing more, and the entry is in the map: a
        // concurrent `watch` for this pane now takes the fast path above. Held any longer it
        // serialises the first-frame wait across *every* pane — four silent panes opening at 2 s,
        // 4 s, 6 s and 8 s, on the reconnect where a client re-watches all of them at once.
        drop(_opening);
        let mut watcher = self.attach(entry);
        // The pump may have published the first grid before this joined. What comes next is then a
        // change to it, which is the caller's to read.
        if !watcher.ready
            && let Ok(Ok(first)) = tokio::time::timeout(self.config.first_grid_wait, watcher.recv()).await
            && first.is_reset()
        {
            watcher.initial = first;
            watcher.ready = true;
        }
        Ok(watcher)
    }

    /// Re-watching a pane must not close it in between.
    ///
    /// The registry holds only a `Weak` to a pane, so the last [`Watcher`] dropping takes the
    /// entry with it — the emulator, the stitched ring, and the spawned `observe` behind them. A
    /// caller that stops its old watch before starting the new one *is* that last watcher, so
    /// what it opens next is a fresh pane: a 1x1 emulator, a newly spawned observer, and
    /// `reset_flush_after` publishing a blank grid at the pane's real geometry over content the
    /// viewer was already looking at, until the new observer's first frame repaints it. Held
    /// across the swap, a re-watch is a re-attach: nothing is re-opened, nothing is republished,
    /// and the ring keeps the history it has stitched.
    pub fn hold_while(&self, pane_id: &str, stop: impl FnOnce()) -> Option<PaneHold> {
        let hold = self.lookup(pane_id).map(|entry| PaneHold { _entry: entry });
        stop();
        hold
    }

    /// **An entry whose pump has stopped is not a pane.** It still holds the last grid, so
    /// re-attaching to it hands a joiner a screen that looks right and then never moves again —
    /// and `hold_while` pins it across a re-watch by design (#252), so the stall would outlive
    /// every close and reopen an operator could perform. Refusing it here is what makes reopening
    /// the pane the recovery it looks like.
    fn lookup(&self, pane_id: &str) -> Option<Arc<PaneEntry>> {
        self.panes
            .lock()
            .unwrap()
            .get(pane_id)
            .and_then(Weak::upgrade)
            .filter(|entry| entry.feeding())
    }

    /// Subscribes before releasing the state lock, so the grid handed to a joiner and the stream
    /// of patches that follows it cannot interleave.
    fn attach(&self, entry: Arc<PaneEntry>) -> Watcher {
        let state = entry.state.lock().unwrap();
        let ready = state.ready;
        let rx = entry.tx.subscribe();
        let initial = full_update(&state);
        drop(state);
        entry.watchers.fetch_add(1, Ordering::Relaxed);
        self.watcher_changes.send_modify(|n| *n += 1);
        Watcher {
            alive: entry.alive.clone(),
            entry,
            rx,
            initial,
            ready,
            watcher_changes: self.watcher_changes.clone(),
        }
    }
}

/// A pane kept open while one watcher is handed over to the next. See [`PaneRegistry::hold_while`].
pub struct PaneHold {
    _entry: Arc<PaneEntry>,
}

pub struct Watcher {
    entry: Arc<PaneEntry>,
    rx: broadcast::Receiver<PaneUpdate>,
    alive: tokio::sync::watch::Receiver<()>,
    initial: PaneUpdate,
    ready: bool,
    watcher_changes: Arc<tokio::sync::watch::Sender<u64>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.entry.watchers.fetch_sub(1, Ordering::Relaxed);
        self.watcher_changes.send_modify(|n| *n += 1);
    }
}

impl Watcher {
    pub fn pane_id(&self) -> &str {
        &self.entry.pane_id
    }

    /// False when the provider has not yet produced a frame, so [`Self::initial`] is a placeholder
    /// rather than the pane's real grid.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// The full grid as of the moment this watcher joined — always a `Reset`.
    pub fn initial(&self) -> &PaneUpdate {
        &self.initial
    }

    /// A watcher that falls behind is caught up with one full grid rather than a queue of
    /// patches it can never drain; a watcher whose feeder has stopped is told so.
    ///
    /// `biased`, because the two are not equal claims: whatever is already in the broadcast was
    /// produced before the pump died and is still the truth about the pane, so it is drained
    /// first and the death is reported only once there is nothing left to say.
    pub async fn recv(&mut self) -> Result<PaneUpdate, WatchError> {
        let received = tokio::select! {
            biased;
            r = self.rx.recv() => r,
            _ = self.alive.changed() => return Err(WatchError::Closed),
        };
        match received {
            Ok(u) => Ok(u),
            // Nothing queued survives the grid that already holds it: a patch's links are
            // appended by whoever is sent them, so one sent twice renumbers every link after it.
            Err(RecvError::Lagged(_)) => {
                let state = self.entry.state.lock().unwrap();
                self.rx = self.rx.resubscribe();
                Ok(full_update(&state))
            }
            Err(RecvError::Closed) => Err(WatchError::Closed),
        }
    }
}

pub fn frame(grid: &kampr_term::Grid, caret: Caret) -> Frame {
    let faint_after_caret = caret.row < grid.rows()
        && grid
            .row(caret.row)
            .iter()
            .skip(caret.col as usize)
            .filter(|c| !c.ch.is_whitespace() && !c.is_tail())
            .all(|c| c.attrs.dim);
    Frame {
        cols: grid.cols(),
        faint_after_caret,
    }
}

/// One look at a pane's screen: the grid and the caret on it, taken together.
pub struct Screen {
    pub rows: Vec<String>,
    pub caret: Caret,
    pub frame: Frame,
}

impl Screen {
    pub fn of(term: &Emulator) -> Self {
        let (col, row, _) = term.cursor();
        let grid = term.grid();
        let caret = Caret { col, row };
        Self {
            rows: (0..grid.rows()).map(|r| grid.row_text(r)).collect(),
            caret,
            frame: frame(grid, caret),
        }
    }
}

fn cursor_of(state: &PaneState) -> Cursor {
    let (col, row, visible) = state.term.cursor();
    Cursor { col, row, visible }
}

fn full_update(state: &PaneState) -> PaneUpdate {
    let grid = state.term.grid();
    let rows_data = (0..grid.rows())
        .map(|r| RowDiff {
            row: r as u32,
            cells: grid.row(r).to_vec(),
        })
        .collect();
    PaneUpdate::Reset {
        cols: grid.cols(),
        rows: grid.rows(),
        rows_data: Arc::new(rows_data),
        cursor: cursor_of(state),
        links: Arc::new(grid.links.clone()),
    }
}

fn publish_reset(state: &Arc<Mutex<PaneState>>, tx: &broadcast::Sender<PaneUpdate>) {
    let mut st = state.lock().unwrap();
    if !st.pending_reset {
        return;
    }
    st.pending_reset = false;
    st.ready = true;
    st.links_sent = st.term.grid().links.len();
    st.cursor_sent = cursor_of(&st);
    let _ = tx.send(full_update(&st));
}

/// `_alive` is held and never used: dropping it is the signal, and it drops however this task
/// ends — a stream that closed, a panic, an abort at teardown.
async fn pump(
    mut stream: PaneStream,
    state: Arc<Mutex<PaneState>>,
    tx: broadcast::Sender<PaneUpdate>,
    flush_after: Duration,
    activity: Arc<Activity>,
    _alive: tokio::sync::watch::Sender<()>,
) {
    loop {
        let pending = state.lock().unwrap().pending_reset;
        let event = if pending {
            match tokio::time::timeout(flush_after, stream.recv()).await {
                Ok(e) => e,
                Err(_) => {
                    publish_reset(&state, &tx);
                    continue;
                }
            }
        } else {
            stream.recv().await
        };
        let Some(event) = event else { return };

        let mut st = state.lock().unwrap();
        match event {
            PaneEvent::Reset { cols, rows } => {
                let same_size = (st.term.grid().cols(), st.term.grid().rows()) == (cols, rows);
                if !same_size {
                    st.term = Emulator::new(cols, rows);
                    st.links_sent = 0;
                }
                // A restart at the same size leaves every client's grid valid, so nothing is
                // published until the next full frame repaints it — no blank flash, no
                // redundant reset.
                st.pending_reset |= !same_size || !st.ready;
            }
            PaneEvent::Bytes { full, bytes } => {
                activity.saw_frame();
                if full {
                    st.term.reset();
                    st.links_sent = 0;
                    st.pending_reset = true;
                }
                st.term.feed(&bytes);
                let dirty = st.term.take_dirty();
                let cursor = cursor_of(&st);
                // Probe #12: every frame ends with an absolute cursor address and carries
                // `ESC[?25h/l`, so a frame that moves the caret and nothing else is the ordinary
                // shape of ←/→/Home at a prompt and of a program hiding it. The client paints the
                // caret from the last `grid.*` message and from nothing else, so a patch is owed
                // for a cursor that moved even when no cell did.
                if st.pending_reset {
                    st.pending_reset = false;
                    st.ready = true;
                    st.links_sent = st.term.grid().links.len();
                    st.cursor_sent = cursor;
                    let _ = tx.send(full_update(&st));
                } else if !dirty.is_empty()
                    || cursor != st.cursor_sent
                    // A joiner's grid carries every link held, so none may be held unsent.
                    || st.term.grid().links.len() != st.links_sent
                {
                    let links = &st.term.grid().links;
                    let new_links = links[st.links_sent.min(links.len())..].to_vec();
                    st.links_sent = links.len();
                    st.cursor_sent = cursor;
                    let _ = tx.send(PaneUpdate::Patch {
                        rows: Arc::new(dirty),
                        cursor,
                        new_links: Arc::new(new_links),
                    });
                }
                activity.drawn.bump();
            }
        }
    }
}

/// Grows a pane's ring while it is watched: when the provider announces that its history moved
/// ([`crate::push::PaneChanges::history`]), and otherwise at a cadence set by the pane itself.
///
/// **The fast path exists to keep [`Ingest::Gap`] rare, and is not an optimisation target.** Two
/// reads can only be stitched while they overlap, and they stop overlapping once more than
/// herdr's 1000-row cap accumulates between them. Flattening this back to a fixed interval trades
/// a few idle socket calls for silently unreachable history on every busy pane — the interval is
/// derived from the measured row rate precisely so that trade is not made by accident.
async fn accumulate_history(
    provider: Arc<dyn Provider>,
    pane_id: String,
    ring: Arc<Mutex<ScrollbackRing>>,
    revision: Arc<tokio::sync::watch::Sender<u64>>,
    status: Arc<Mutex<HistoryStatus>>,
    activity: Arc<Activity>,
    policy: HistoryPolicy,
) {
    /// The whole of what a rendered document is. Compared either side of a read rather than
    /// inferred from the [`Ingest`] answer, because `capped` can move on a pass that added no
    /// rows at all — a trim, a read herdr truncated — and a watcher that never heard about that
    /// is a client claiming a complete history it does not have.
    fn document(ring: &ScrollbackRing) -> (u32, usize, bool) {
        (ring.base(), ring.len(), ring.capped())
    }

    let mut previous = Instant::now();
    let mut seen_frames = activity.count();
    let mut rate = RowRate::default();
    let mut failures = 0usize;
    let mut topology = PulseRx::from(provider.topology());
    let mut announced = provider.pane_changes(&pane_id).history;
    loop {
        topology.seen();
        if let Some(history) = &mut announced {
            history.seen();
        }
        let clears = ring.lock().unwrap().clears();
        let outcome = match provider.read_scrollback(&pane_id).await {
            Ok(Some(_)) if ring.lock().unwrap().clears() != clears => continue,
            read => read,
        };
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(previous);
        previous = now;

        let frames = activity.count();
        let producing = frames != seen_frames;
        seen_frames = frames;

        let mut gapped = false;
        let mut failed = false;
        let before = document(&ring.lock().unwrap());
        // **Fill the hole before the ring is told about it.** A read that starts past everything
        // held is a gap, and the ring's answer to a gap is to throw the operator's history away
        // (ADR 0004) — which was the only honest answer while there was no way to address history
        // by position. There is one now (#510), so the rows are fetched and offered first, and the
        // splice happens only if they demonstrably continue what is held. A refusal falls straight
        // through to the discard, which is what happened before any of this existed.
        let repaired = match &outcome {
            Ok(Some(raw)) => ring.lock().unwrap().gap_before(raw),
            _ => None,
        };
        if let (Some(gap), Ok(Some(raw))) = (repaired, &outcome) {
            let (from, to) = gap.fetch;
            let rows = provider.read_rows(&pane_id, from, to).await;
            let filled = match rows {
                Ok(Some(rows)) => ring.lock().unwrap().splice(rows, raw),
                Ok(None) => false,
                Err(e) => {
                    debug!(pane = %pane_id, error = %e, "could not fetch the rows a gap left out");
                    false
                }
            };
            match filled {
                true => info!(
                    pane = %pane_id, rows = gap.hole.1 - gap.hole.0 + 1,
                    "history outran the poll; the gap was refetched",
                ),
                false => warn!(
                    pane = %pane_id, from = gap.hole.0, to = gap.hole.1,
                    "history outran the poll and the gap could not be refetched; the ring restarts",
                ),
            }
        }
        let no_ring = matches!(outcome, Ok(None));
        let added = match outcome {
            Ok(Some(raw)) => match ring.lock().unwrap().ingest(&raw) {
                Ingest::Fresh { rows } => rows,
                Ingest::Stitched { added } => added,
                Ingest::Gap { dropped } => {
                    warn!(pane = %pane_id, dropped, "history outran the poll; ring capped here");
                    gapped = true;
                    // The overlap failed, so at least a full read cap went past unseen. That is a
                    // lower bound on the rate, not a measurement of it.
                    HERDR_READ_CAP
                }
                Ingest::Rewrapped { dropped } => {
                    warn!(pane = %pane_id, dropped, "pane re-wrapped; ring restarted");
                    0
                }
            },
            // No ring to read: a full-screen program has the pane, or it has simply not scrolled
            // yet. The provider answers this from cached state without touching the socket, so it
            // costs nothing to keep asking at the quiet cadence — and a pane with no ring *yet* is
            // one frame away from having one.
            //
            // A harness is the case that is not silence. It holds the alternate screen for its
            // whole life, so the rows already accumulated are the shell session from before it
            // started, and the poller is the only thing running while nobody has the pane open.
            Ok(None) => {
                if provider.harness_owns_the_screen(&pane_id) {
                    let dropped = ring.lock().unwrap().superseded();
                    if dropped > 0 {
                        warn!(
                            pane = %pane_id,
                            dropped,
                            "a harness took the pane's screen; the era before it is not its history"
                        );
                    }
                }
                0
            }
            // **Not the same state as a quiet pane, and it must not settle into the same
            // cadence.** `Ok(None)` is the pane having no ring to offer; an error is this node
            // failing to ask, and a poller that parks on the idle backstop for it stops growing
            // history while every surface goes on looking healthy.
            Err(e) => {
                failed = true;
                if failures == 0 {
                    warn!(pane = %pane_id, error = %e, "scrollback read failed; history has stopped growing");
                }
                failures += 1;
                0
            }
        };
        if !failed && failures > 0 {
            info!(pane = %pane_id, failures, "scrollback reads are answering again");
            failures = 0;
        }
        // Told once, to whoever is watching, at the moment there is something to tell. Every
        // socket used to find this out for itself with a read of its own on a timer of its own.
        if document(&ring.lock().unwrap()) != before {
            revision.send_modify(|r| *r += 1);
        }

        let rows_per_sec = rate.observe(added, elapsed);
        let next = if gapped || (announced.is_some() && !failed) {
            policy.fastest
        } else {
            policy.interval_for_rate(rows_per_sec)
        };
        *status.lock().unwrap() = HistoryStatus {
            poll: next,
            rows_per_sec,
        };

        debug!(
            pane = %pane_id,
            added,
            producing,
            elapsed_ms = elapsed.as_millis(),
            next_ms = next.as_millis(),
            "history poll"
        );
        // A provider that announces its history needs no estimate: it is read when it says so, no
        // oftener than `fastest`, so a flood is still read at most that often and a gap left by it
        // is refetched. `idle` stays as the backstop for an announcement that never comes.
        if let Some(history) = announced.as_mut().filter(|_| !failed) {
            tokio::time::sleep_until(now + policy.fastest).await;
            tokio::select! {
                _ = history.changed_before(now + policy.idle) => {}
                _ = topology.changed(), if no_ring => {}
            }
            continue;
        }
        // A pane that has gone quiet waits on its own output rather than on a timer, which is
        // what makes an idle pane free: a frame cuts that wait short, because output *starting* is
        // the one moment the estimate cannot know about yet.
        //
        // Only that wait. `saw_frame` notifies on every frame and `Notify` holds a permit, so
        // racing the wake against a *computed* interval means any frame at all ends it and the
        // cadence collapses to `fastest` — measured at 20x, with the policy choosing 2s on 96% of
        // polls and the poller serving 102ms (#282). The estimate has nothing to learn from a
        // frame on a pane it already knows is producing; the interval is what that knowledge is
        // for. A permit left over from the producing stretch resolves the first idle wait
        // immediately, which is correct rather than spurious: it says a frame landed after the
        // reading that made this pane look quiet.
        let quiet = added == 0 && !producing && !gapped && !failed;
        let wait = if quiet { policy.idle } else { next };
        tokio::time::sleep(policy.fastest.min(wait)).await;
        if let Some(remainder) = wait.checked_sub(policy.fastest).filter(|r| !r.is_zero()) {
            match quiet {
                true => {
                    tokio::select! {
                        _ = tokio::time::sleep(remainder) => {}
                        _ = activity.woken.notified() => {}
                        // The provider decides "no ring" from a snapshot it refreshes on a sweep
                        // of its own, which can land after the pane's last frame: then this is the
                        // only news that the ring exists, and the frames that would have woken the
                        // poller have all been spent on reads that were told there was none.
                        _ = topology.changed(), if no_ring => {}
                    }
                }
                false => tokio::time::sleep(remainder).await,
            }
        }
    }
}

/// Herdr returns at most this many rows per `pane.read recent`, with no offset (probe #51).
const HERDR_READ_CAP: usize = 1000;

#[cfg(test)]
mod opening;
