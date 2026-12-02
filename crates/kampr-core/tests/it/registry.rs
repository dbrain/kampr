use anyhow::Result;
use async_trait::async_trait;
use kampr_core::provider::{Input, PaneEvent, PaneInfo, PaneStream, Provider, RawScrollback};
use kampr_core::push::{PaneChanges, Pulse};
use kampr_core::registry::{
    HistoryPolicy, PaneRegistry, PaneUpdate, RegistryConfig, RowRate, SUBMIT_GAP, Source, Watcher, Written,
};
use kampr_core::wire::Cursor;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, mpsc, watch};

struct Scripted {
    feeds: Mutex<HashMap<String, mpsc::Sender<PaneEvent>>>,
    opens: AtomicUsize,
    writes: Mutex<Vec<(String, Input)>>,
    topology: watch::Sender<u64>,
    reads: Mutex<std::collections::VecDeque<RawScrollback>>,
    last_read: Mutex<Option<RawScrollback>>,
    reads_done: AtomicUsize,
    stall_when_empty: std::sync::atomic::AtomicBool,
    reads_fail: std::sync::atomic::AtomicBool,
    no_ring: std::sync::atomic::AtomicBool,
    harness: std::sync::atomic::AtomicBool,
    announce: std::sync::Mutex<Option<(u16, u16)>>,
    history: Option<Pulse>,
}

impl Default for Scripted {
    fn default() -> Self {
        Self {
            feeds: Mutex::default(),
            opens: AtomicUsize::default(),
            writes: Mutex::default(),
            topology: watch::channel(0).0,
            reads: Mutex::default(),
            last_read: Mutex::default(),
            reads_done: AtomicUsize::default(),
            stall_when_empty: std::sync::atomic::AtomicBool::new(false),
            reads_fail: std::sync::atomic::AtomicBool::new(false),
            no_ring: std::sync::atomic::AtomicBool::new(false),
            harness: std::sync::atomic::AtomicBool::new(false),
            announce: std::sync::Mutex::default(),
            history: None,
        }
    }
}

impl Scripted {
    async fn feed(&self, pane_id: &str) -> mpsc::Sender<PaneEvent> {
        self.feeds
            .lock()
            .await
            .get(pane_id)
            .cloned()
            .expect("pane was never opened")
    }
}

#[async_trait]
impl Provider for Scripted {
    async fn list_panes(&self) -> Result<Vec<PaneInfo>> {
        Ok(vec![PaneInfo {
            pane_id: "p".into(),
            cols: Some(20),
            rows: 3,
            ..PaneInfo::default()
        }])
    }

    async fn watch_pane(&self, pane_id: &str) -> Result<PaneStream> {
        let (tx, rx) = mpsc::channel(32);
        // With `announce`, every open reports the pane's geometry before any frame — which is
        // what the real provider does, and the window in which a reopened pane is blank.
        if let Some((cols, rows)) = *self.announce.lock().unwrap() {
            tx.try_send(PaneEvent::Reset { cols, rows }).unwrap();
        }
        self.feeds.lock().await.insert(pane_id.to_string(), tx);
        self.opens.fetch_add(1, Ordering::SeqCst);
        Ok(PaneStream::new(rx))
    }

    async fn write_pane(&self, pane_id: &str, input: Input) -> Result<()> {
        self.writes.lock().await.push((pane_id.to_string(), input));
        Ok(())
    }

    async fn read_scrollback(&self, _pane_id: &str) -> Result<Option<RawScrollback>> {
        self.reads_done.fetch_add(1, Ordering::SeqCst);
        if self.reads_fail.load(Ordering::SeqCst) {
            anyhow::bail!("pane.read is not answering");
        }
        if self.no_ring.load(Ordering::SeqCst) {
            return Ok(None);
        }
        if let Some(next) = self.reads.lock().await.pop_front() {
            *self.last_read.lock().await = Some(next.clone());
            return Ok(Some(next));
        }
        if self.stall_when_empty.load(Ordering::SeqCst) {
            // Freezes the poller after the script runs out, so a test can read the cadence it
            // settled on rather than the one after it.
            std::future::pending::<()>().await;
        }
        Ok(self.last_read.lock().await.clone())
    }

    fn topology(&self) -> watch::Receiver<u64> {
        self.topology.subscribe()
    }

    fn harness_owns_the_screen(&self, _pane_id: &str) -> bool {
        self.harness.load(Ordering::SeqCst)
    }

    fn pane_changes(&self, _pane_id: &str) -> PaneChanges {
        PaneChanges {
            history: self.history.as_ref().map(Pulse::subscribe),
            ..PaneChanges::default()
        }
    }
}

fn text_of(u: &PaneUpdate) -> Vec<String> {
    u.rows()
        .iter()
        .map(|r| {
            r.cells
                .iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

async fn next(w: &mut Watcher) -> PaneUpdate {
    tokio::time::timeout(Duration::from_secs(2), w.recv())
        .await
        .expect("watcher timed out")
        .expect("watcher closed")
}

async fn setup() -> (Arc<Scripted>, Arc<PaneRegistry>) {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::new(p.clone());
    (p, reg)
}

#[tokio::test]
async fn two_watchers_share_a_single_emulator() {
    let (p, reg) = setup().await;
    let mut a = reg.watch("p").await.unwrap();
    let mut b = reg.watch("p").await.unwrap();
    assert_eq!(
        p.opens.load(Ordering::SeqCst),
        1,
        "one observer per pane, not per viewer"
    );
    assert_eq!(reg.watcher_count("p"), 2);

    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hhello".to_vec(),
    })
    .await
    .unwrap();

    for w in [&mut a, &mut b] {
        let u = next(w).await;
        assert!(matches!(u, PaneUpdate::Reset { .. }));
        assert_eq!(text_of(&u)[0], "hello");
    }
}

#[tokio::test]
async fn a_late_watcher_gets_the_current_grid_without_disturbing_the_others() {
    let (p, reg) = setup().await;
    let mut a = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hhello".to_vec(),
    })
    .await
    .unwrap();
    assert_eq!(text_of(&next(&mut a).await)[0], "hello");

    let mut b = reg.watch("p").await.unwrap();
    let init = b.initial();
    assert!(matches!(init, PaneUpdate::Reset { .. }));
    assert_eq!(
        text_of(init)[0],
        "hello",
        "a joiner is caught up from the shared emulator"
    );
    assert_eq!(
        p.opens.load(Ordering::SeqCst),
        1,
        "joining must not restart the observer"
    );

    feed.send(PaneEvent::Bytes {
        full: false,
        bytes: b"\x1b[2;1Hworld".to_vec(),
    })
    .await
    .unwrap();
    for w in [&mut a, &mut b] {
        let u = next(w).await;
        assert!(
            matches!(u, PaneUpdate::Patch { .. }),
            "an incremental frame is a patch"
        );
        assert_eq!(text_of(&u), ["world"], "only the dirty row travels");
    }
}

#[tokio::test]
async fn the_last_watcher_leaving_tears_the_pane_down() {
    let (p, reg) = setup().await;
    let a = reg.watch("p").await.unwrap();
    let b = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;

    drop(a);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(reg.watcher_count("p"), 1);
    assert!(!feed.is_closed(), "one viewer left, so the emulator stays up");

    drop(b);
    for _ in 0..100 {
        if feed.is_closed() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        feed.is_closed(),
        "the provider stream is dropped with the last watcher"
    );
    assert_eq!(reg.watcher_count("p"), 0);

    let _c = reg.watch("p").await.unwrap();
    assert_eq!(
        p.opens.load(Ordering::SeqCst),
        2,
        "watching again re-opens the stream"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_that_had_a_grid_is_never_republished_a_blank_one_on_a_re_watch() {
    let (p, reg) = setup().await;
    *p.announce.lock().unwrap() = Some((20, 3));
    let mut first = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hhello".to_vec(),
    })
    .await
    .unwrap();
    assert_eq!(text_of(&next(&mut first).await)[0], "hello");

    // A pump owns its watcher, and `stop` aborts the task that holds it. Dropping it here is
    // that abort at its worst: landed already, before the new watch is asked for.
    let hold = reg.hold_while("p", || drop(first));

    let second = reg.watch("p").await.unwrap();
    assert_eq!(
        p.opens.load(Ordering::SeqCst),
        1,
        "a re-watch re-attaches to the pane; it does not re-open it"
    );
    assert!(second.is_ready());
    assert_eq!(
        text_of(second.initial())[0],
        "hello",
        "the client was already looking at this grid"
    );
    assert_eq!(reg.watcher_count("p"), 1, "a hold is not a viewer");
    drop(hold);
}

/// The other half of the same rule: a pane nobody was watching has nothing to hand over, and a
/// genuinely new watch still owes the client the geometry it is about to lay out.
#[tokio::test]
async fn a_pane_nobody_was_watching_still_publishes_its_geometry_before_the_first_frame() {
    let (p, reg) = setup().await;
    *p.announce.lock().unwrap() = Some((94, 40));
    let hold = reg.hold_while("p", || {});
    assert!(hold.is_none(), "there was no pane to hold open");

    let first = reg.watch("p").await.unwrap();
    assert!(first.is_ready(), "the flush is what a silent new pane has to say");
    assert_eq!(first.initial().geometry(), Some((94, 40)));
    assert_eq!(text_of(first.initial())[0], "");
}

#[tokio::test]
async fn an_observer_restart_at_a_new_geometry_emits_a_fresh_reset() {
    let (p, reg) = setup().await;
    let mut a = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hsmall".to_vec(),
    })
    .await
    .unwrap();
    let u = next(&mut a).await;
    assert_eq!(u.geometry(), Some((20, 3)));

    feed.send(PaneEvent::Reset { cols: 40, rows: 5 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hwide".to_vec(),
    })
    .await
    .unwrap();
    let u = next(&mut a).await;
    assert!(
        matches!(u, PaneUpdate::Reset { .. }),
        "a geometry change is never a patch"
    );
    assert_eq!(u.geometry(), Some((40, 5)));
    assert_eq!(u.rows().len(), 5, "a reset carries every row");
    assert_eq!(text_of(&u)[0], "wide");
}

#[tokio::test]
async fn a_pane_with_no_output_still_resets_so_a_restart_is_visible() {
    let (p, reg) = setup().await;
    let mut a = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 8, rows: 2 }).await.unwrap();
    let u = next(&mut a).await;
    assert!(matches!(u, PaneUpdate::Reset { .. }));
    assert_eq!(u.geometry(), Some((8, 2)));
}

#[tokio::test]
async fn input_reaches_the_provider() {
    let (p, reg) = setup().await;
    let _a = reg.watch("p").await.unwrap();
    reg.write("p", Input::Bytes(b"\x1b[5~".to_vec()), Source::Terminal)
        .await
        .unwrap();
    reg.write("p", Input::Keys(vec!["ctrl+c".into()]), Source::Terminal)
        .await
        .unwrap();
    let w = p.writes.lock().await;
    assert_eq!(w.len(), 2);
    assert!(matches!(&w[0].1, Input::Bytes(b) if b == b"\x1b[5~"));
    assert!(matches!(&w[1].1, Input::Keys(k) if k == &["ctrl+c".to_string()]));
}

/// **An Enter close behind what it submits is taken for part of it** (#619, #621): Claude kept a
/// carriage return written within milliseconds of a retyped line, or of a pasted picture, as a
/// newline, and submitted every one written 300 ms later. So a lone submit waits that long behind
/// the pane's last write, wherever it came from, and nothing else waits at all.
#[tokio::test(start_paused = true)]
async fn an_enter_close_behind_a_write_waits_until_the_write_has_been_read() {
    let (p, reg) = setup().await;
    let start = tokio::time::Instant::now();
    reg.write("p", Input::Bytes(b"look at this".to_vec()), Source::Terminal)
        .await
        .unwrap();
    reg.write("p", Input::Bytes(b"\r".to_vec()), Source::Terminal)
        .await
        .unwrap();
    assert_eq!(
        start.elapsed(),
        SUBMIT_GAP,
        "the Enter went on the heels of the words"
    );

    tokio::time::advance(Duration::from_secs(5)).await;
    let alone = tokio::time::Instant::now();
    reg.write("p", Input::Bytes(b"\r".to_vec()), Source::Terminal)
        .await
        .unwrap();
    reg.write("q", Input::Bytes(b"words".to_vec()), Source::Terminal)
        .await
        .unwrap();
    reg.write("p", Input::Bytes(b"\r".to_vec()), Source::Terminal)
        .await
        .unwrap();
    assert_eq!(
        alone.elapsed(),
        Duration::ZERO,
        "an Enter waited behind another Enter or another pane"
    );

    let typed = tokio::time::Instant::now();
    reg.write("p", Input::Bytes(b"a".to_vec()), Source::Terminal)
        .await
        .unwrap();
    reg.write("p", Input::Bytes(b"b".to_vec()), Source::Terminal)
        .await
        .unwrap();
    assert_eq!(typed.elapsed(), Duration::ZERO, "a keystroke waited");
    assert_eq!(p.writes.lock().await.len(), 7);
}

/// **A reply's words arrive no faster than a harness reads them as typing** (#666): Claude and
/// Codex took writes of 400 characters back to back, or even 50 ms apart on Codex, for a paste and
/// drew a placeholder, and took every one written at 2,000 characters a second as typing. So the
/// next write to the pane waits for the last piece of a reply to have been read, and a keystroke
/// at the terminal holds nothing up behind it.
#[tokio::test(start_paused = true)]
async fn a_replys_words_hold_the_next_write_back_by_their_length() {
    let (p, reg) = setup().await;
    let piece = vec![b'w'; 400];
    let start = tokio::time::Instant::now();
    reg.write("p", Input::Bytes(piece.clone()), Source::Reply)
        .await
        .unwrap();
    assert_eq!(start.elapsed(), Duration::ZERO, "the first piece waited");
    reg.write("p", Input::Bytes(piece.clone()), Source::Reply)
        .await
        .unwrap();
    assert_eq!(
        start.elapsed(),
        Duration::from_millis(200),
        "the second piece went on the heels of the first"
    );
    reg.write("q", Input::Bytes(piece.clone()), Source::Reply)
        .await
        .unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(200), "another pane waited");
    reg.write("p", Input::Bytes(piece.clone()), Source::Terminal)
        .await
        .unwrap();
    let keys = tokio::time::Instant::now();
    reg.write("p", Input::Bytes(b"x".to_vec()), Source::Terminal)
        .await
        .unwrap();
    assert_eq!(keys.elapsed(), Duration::ZERO, "the terminal's keys were paced");
    assert_eq!(start.elapsed(), Duration::from_millis(400));
    assert_eq!(p.writes.lock().await.len(), 5);
}

/// A held Enter waits on its own: a socket that sent it goes on to other panes at once, while the
/// next write to the same pane, from any socket, still lands after it.
#[tokio::test(start_paused = true)]
async fn a_held_enter_holds_up_only_its_own_pane() {
    let (p, reg) = setup().await;
    let start = tokio::time::Instant::now();
    reg.write("p", Input::Bytes(b"look at this".to_vec()), Source::Terminal)
        .await
        .unwrap();
    let Written::Held(enter) = reg
        .send("p", Input::Bytes(b"\r".to_vec()), Source::Terminal)
        .await
    else {
        panic!("an Enter on the heels of the words did not wait");
    };
    reg.write("q", Input::Bytes(b"elsewhere".to_vec()), Source::Terminal)
        .await
        .unwrap();
    assert_eq!(
        start.elapsed(),
        Duration::ZERO,
        "another pane waited behind the Enter"
    );

    reg.write("p", Input::Bytes(b"next".to_vec()), Source::Terminal)
        .await
        .unwrap();
    assert_eq!(
        start.elapsed(),
        SUBMIT_GAP,
        "the next words did not wait for the Enter"
    );
    enter.await.unwrap().unwrap();
    let order: Vec<_> = p
        .writes
        .lock()
        .await
        .iter()
        .filter(|(pane, _)| pane == "p")
        .map(|(_, input)| input.clone())
        .collect();
    assert_eq!(
        order,
        [b"look at this".as_slice(), b"\r", b"next"].map(|b| Input::Bytes(b.to_vec())),
    );
}

#[tokio::test]
async fn the_first_watcher_waits_for_real_geometry_instead_of_a_placeholder() {
    let (p, reg) = setup().await;
    let opened = tokio::spawn({
        let reg = reg.clone();
        async move { reg.watch("p").await.unwrap() }
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 67, rows: 55 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hup".to_vec(),
    })
    .await
    .unwrap();

    let w = opened.await.unwrap();
    assert!(w.is_ready());
    assert_eq!(
        w.initial().geometry(),
        Some((67, 55)),
        "never hand a client a 1x1 grid"
    );
    assert_eq!(text_of(w.initial())[0], "up");
}

#[tokio::test]
async fn a_restart_at_the_same_geometry_never_blanks_the_grid() {
    let (p, reg) = setup().await;
    let mut a = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hkeep me".to_vec(),
    })
    .await
    .unwrap();
    assert_eq!(text_of(&next(&mut a).await)[0], "keep me");

    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    let quiet = tokio::time::timeout(Duration::from_millis(600), a.recv()).await;
    assert!(
        quiet.is_err(),
        "a same-size restart must not push anything at a valid grid"
    );
    assert_eq!(text_of(reg.watch("p").await.unwrap().initial())[0], "keep me");

    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hback".to_vec(),
    })
    .await
    .unwrap();
    let u = next(&mut a).await;
    assert!(
        matches!(u, PaneUpdate::Reset { .. }),
        "the repaint is a reset, exactly one of them"
    );
    assert_eq!(text_of(&u)[0], "back");
}

#[tokio::test]
async fn the_registry_forwards_the_providers_topology_signal() {
    let (p, reg) = setup().await;
    let mut topo = reg.topology();
    p.topology.send_modify(|r| *r += 1);
    tokio::time::timeout(Duration::from_secs(1), topo.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*topo.borrow(), 1);
    assert_eq!(reg.list_panes().await.unwrap()[0].pane_id, "p");
}

fn brisk() -> HistoryPolicy {
    HistoryPolicy {
        row_budget: 4,
        fastest: Duration::from_millis(20),
        quiet: Duration::from_millis(40),
        idle: Duration::from_millis(400),
    }
}

fn read(lines: &[String], viewport_rows: u16) -> RawScrollback {
    read_at(lines, viewport_rows, 16)
}

fn read_at(lines: &[String], viewport_rows: u16, cols: u16) -> RawScrollback {
    RawScrollback {
        text: lines.iter().map(|l| format!("{l}\n")).collect(),
        cols: Some(cols),
        viewport_rows,
        truncated: true,
        first_row: None,
    }
}

/// The cadence the poller advertises is the cadence it uses.
///
/// `interval_for_rate` exists so a pane trickling output is read at the rate its output justifies
/// rather than at the floor. It was computed correctly and then thrown away: the wait is a
/// `select!` against `activity.woken`, and `saw_frame` notifies on **every** frame while `Notify`
/// stores a permit — so any frame arriving during the wait ended it, and only `fastest` was ever
/// served. Measured against a real herdr at 10 lines/s: the policy chose 2 s on 397 of 413 polls
/// and the interval that actually followed had a median of 102 ms (#282).
///
/// The wake is for output *starting*, which is the one thing the estimate cannot know in advance —
/// so it belongs to the idle wait and to nothing else, which is what the comment above it always
/// said.
#[tokio::test]
async fn a_pane_trickling_output_is_polled_at_the_cadence_its_rate_earns() {
    let p = Arc::new(Scripted::default());
    let policy = brisk();
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: policy,
            ..RegistryConfig::default()
        },
    );
    {
        let mut q = p.reads.lock().await;
        // One row per read, so the measured rate stays low and the policy keeps choosing `quiet`.
        for i in 1..=200 {
            q.push_back(read(&[format!("line-{i}")], 1));
        }
    }

    let _w = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    let settle = Duration::from_millis(200);
    tokio::time::sleep(settle).await;

    // A frame every `fastest`, which is the shape that defeated the cadence: often enough that a
    // wake always lands inside the wait, slow enough that the rate never justifies the floor.
    let before = p.reads_done.load(Ordering::SeqCst);
    let window = Duration::from_millis(600);
    let until = tokio::time::Instant::now() + window;
    while tokio::time::Instant::now() < until {
        let _ = feed
            .send(PaneEvent::Bytes {
                bytes: b"x".to_vec(),
                full: false,
            })
            .await;
        tokio::time::sleep(policy.fastest).await;
    }
    let reads = p.reads_done.load(Ordering::SeqCst) - before;

    // `quiet` is 40ms and the window is 600ms, so the cadence admits ~15 reads; the floor is 20ms
    // and admits ~30. The bound is generous on purpose — the claim is that the poller is on the
    // cadence rather than on the floor, not that it hits a particular count.
    let earned = window.as_millis() / policy.quiet.as_millis();
    assert!(
        (reads as u128) <= earned + earned / 2,
        "the poller ran at its floor rather than the {}ms cadence its rate earned: {reads} reads in {}ms",
        policy.quiet.as_millis(),
        window.as_millis(),
    );
}

#[tokio::test]
async fn a_watched_pane_stitches_its_history_across_reads() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let numbered =
        |from: usize, to: usize| -> Vec<String> { (from..=to).map(|i| format!("line-{i}")).collect() };
    {
        let mut q = p.reads.lock().await;
        q.push_back(read(&numbered(1, 5), 1));
        q.push_back(read(&numbered(3, 9), 1));
    }

    let _w = reg.watch("p").await.unwrap();
    tokio::time::sleep(Duration::from_millis(220)).await;

    let doc = reg.scrollback("p").await.unwrap().expect("history");
    let lines: Vec<String> = doc
        .rows
        .iter()
        .map(|r| {
            r.cells
                .iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    assert_eq!(lines, numbered(1, 8), "two overlapping reads become one ring");
    assert!(doc.capped, "the reads were against herdr's cap");
    assert_eq!(doc.total_rows, 8);
}

#[tokio::test]
async fn history_is_torn_down_with_the_last_watcher() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    p.reads
        .lock()
        .await
        .push_back(read(&["a".into(), "b".into(), "v".into()], 1));

    let w = reg.watch("p").await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(reg.scrollback("p").await.unwrap().unwrap().rows.len(), 2);

    drop(w);
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(reg.watcher_count("p"), 0);
    let fresh = reg.scrollback("p").await.unwrap().unwrap();
    assert_eq!(
        fresh.from_top, 0,
        "an unwatched pane starts a ring from the one read it can do"
    );
}

#[tokio::test]
async fn new_hyperlinks_ride_a_patch_as_a_delta_in_arrival_order() {
    let (p, reg) = setup().await;
    let mut a = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 40, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1H\x1b]8;;https://one\x1b\\ONE\x1b]8;;\x1b\\".to_vec(),
    })
    .await
    .unwrap();
    let u = next(&mut a).await;
    match &u {
        PaneUpdate::Reset { links, .. } => assert_eq!(links.as_slice(), ["https://one"]),
        other => panic!("{other:?}"),
    }

    feed.send(PaneEvent::Bytes {
        full: false,
        bytes: b"\x1b[2;1H\x1b]8;;https://two\x1b\\TWO\x1b]8;;\x1b\\".to_vec(),
    })
    .await
    .unwrap();
    let u = next(&mut a).await;
    match &u {
        PaneUpdate::Patch { new_links, .. } => {
            assert_eq!(
                new_links.as_slice(),
                ["https://two"],
                "only what the client lacks"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(u.rows()[0].cells[0].link, Some(1), "ids index the appended table");

    let mut enc = kampr_core::wire::Encoder::new();
    let v = serde_json::to_value(enc.encode("n/p", &u).last().unwrap()).unwrap();
    assert_eq!(v["links"], serde_json::json!(["https://two"]));
    assert_eq!(v["rows"][0]["runs"][0]["l"], 1);
}

/// The table a client holds: replaced by a reset, appended to by a patch.
fn take_links(table: &mut Vec<String>, update: &PaneUpdate) {
    match update {
        PaneUpdate::Reset { links, .. } => table.clone_from(links),
        PaneUpdate::Patch { new_links, .. } => table.extend(new_links.iter().cloned()),
    }
}

async fn linked(feed: &mpsc::Sender<PaneEvent>, n: usize, text: &str) {
    feed.send(PaneEvent::Bytes {
        full: n == 0,
        bytes: format!("\x1b[1;1H\x1b]8;;https://{n}\x1b\\{text}\x1b]8;;\x1b\\").into_bytes(),
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_watcher_that_fell_behind_is_given_each_hyperlink_once() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            broadcast_capacity: 4,
            ..RegistryConfig::default()
        },
    );
    let mut behind = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 40, rows: 3 }).await.unwrap();
    for n in 0..20 {
        linked(&feed, n, &format!("link-{n}")).await;
    }
    while reg.screen("p").is_none_or(|s| s.rows[0] != "link-19") {
        tokio::task::yield_now().await;
    }
    let (mut table, mut on_top) = (Vec::new(), None);
    while let Ok(update) = tokio::time::timeout(Duration::from_millis(100), behind.recv()).await {
        let update = update.unwrap();
        take_links(&mut table, &update);
        on_top = update.rows().iter().find(|r| r.row == 0).map(|r| r.cells[0].link);
    }
    let want: Vec<String> = (0..20).map(|n| format!("https://{n}")).collect();
    assert_eq!(table, want);
    assert_eq!(on_top, Some(Some(19)));
}

#[tokio::test]
async fn a_watcher_that_joins_between_a_hyperlink_and_its_text_is_given_it_once() {
    let (p, reg) = setup().await;
    let mut first = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 40, rows: 3 }).await.unwrap();
    linked(&feed, 0, "zero").await;
    let (mut firsts, mut seconds) = (Vec::new(), Vec::new());
    take_links(&mut firsts, &next(&mut first).await);
    let mut frames = reg.frames("p").unwrap();
    frames.seen();
    feed.send(PaneEvent::Bytes {
        full: false,
        bytes: b"\x1b]8;;https://1\x1b\\".to_vec(),
    })
    .await
    .unwrap();
    frames.changed().await;
    let mut second = reg.watch("p").await.unwrap();
    take_links(&mut seconds, second.initial());
    linked(&feed, 2, "two").await;
    for (watcher, table) in [(&mut first, &mut firsts), (&mut second, &mut seconds)] {
        while let Ok(update) = tokio::time::timeout(Duration::from_millis(100), watcher.recv()).await {
            take_links(table, &update.unwrap());
        }
        assert_eq!(*table, ["https://0", "https://1", "https://2"]);
    }
}

#[test]
fn the_cadence_is_derived_from_the_measured_row_rate() {
    let policy = HistoryPolicy::default();
    // The budget is how far behind the grid a reader's history may be, so the interval is that
    // many rows' worth of time at the measured rate (probe #529).
    assert_eq!(policy.interval_for_rate(40.0), Duration::from_millis(200));
    assert_eq!(policy.interval_for_rate(16.0), Duration::from_millis(500));
    assert_eq!(
        policy.interval_for_rate(100_000.0),
        policy.fastest,
        "past the floor no cadence can follow the pane"
    );
    assert_eq!(
        policy.interval_for_rate(1.0),
        policy.quiet,
        "a trickle is not worth chasing"
    );
    assert_eq!(policy.interval_for_rate(0.0), policy.quiet);
}

#[test]
fn the_cadence_keeps_every_followable_rate_under_herdrs_thousand_row_cap() {
    let policy = HistoryPolicy::default();
    for rate in [10.0f64, 100.0, 400.0, 900.0, 1000.0, 2500.0, 4000.0] {
        let interval = policy.interval_for_rate(rate);
        if interval == policy.fastest {
            continue;
        }
        let rows_between_reads = rate * interval.as_secs_f64();
        assert!(
            rows_between_reads < 1000.0,
            "{rate} rows/s would put {rows_between_reads} rows between reads"
        );
    }
}

#[test]
fn one_quiet_sample_between_bursts_does_not_throw_away_the_estimate() {
    // The failure this exists to prevent: a 100 ms poll lands between two bursts, measures zero,
    // and relaxes to the quiet cadence — at which point the next burst gaps.
    let policy = HistoryPolicy::default();
    let mut rate = RowRate::default();
    let burst = Duration::from_millis(40);
    let lull = Duration::from_millis(100);

    rate.observe(300, burst);
    assert_eq!(policy.interval_for_rate(rate.get()), policy.fastest);
    let after_lull = rate.observe(0, lull);
    assert!(
        after_lull > 0.0,
        "one empty sample must decay the estimate, not erase it"
    );
    assert_eq!(
        policy.interval_for_rate(after_lull),
        policy.fastest,
        "still mid-stream, so still fast"
    );
}

#[test]
fn the_estimate_decays_to_quiet_once_the_pane_really_stops() {
    let policy = HistoryPolicy::default();
    let mut rate = RowRate::default();
    rate.observe(4000, Duration::from_millis(100));
    let mut last = policy.fastest;
    for _ in 0..20 {
        last = policy.interval_for_rate(rate.observe(0, Duration::from_millis(100)));
    }
    assert_eq!(
        last, policy.quiet,
        "a stopped pane must not be polled fast forever"
    );
}

#[test]
fn a_sample_too_short_to_mean_anything_is_ignored() {
    let mut rate = RowRate::default();
    rate.observe(500, Duration::from_millis(100));
    let steady = rate.get();
    assert_eq!(rate.observe(0, Duration::from_micros(50)), steady);
}

fn patient() -> HistoryPolicy {
    HistoryPolicy {
        row_budget: 4,
        fastest: Duration::from_millis(20),
        quiet: Duration::from_millis(40),
        idle: Duration::from_secs(600),
    }
}

async fn watched(p: Arc<Scripted>, policy: HistoryPolicy) -> (Arc<PaneRegistry>, Watcher) {
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: policy,
            ..RegistryConfig::default()
        },
    );
    let w = reg.watch("p").await.unwrap();
    (reg, w)
}

#[tokio::test(start_paused = true)]
async fn an_idle_pane_is_not_polled_at_all() {
    let p = Arc::new(Scripted::default());
    p.reads.lock().await.push_back(read(&["a".into(), "v".into()], 1));
    let (_reg, _w) = watched(p.clone(), patient()).await;

    tokio::time::sleep(Duration::from_millis(500)).await;
    let settled = p.reads_done.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(
        p.reads_done.load(Ordering::SeqCst),
        settled,
        "a pane producing nothing must cost no socket traffic"
    );
}

#[tokio::test(start_paused = true)]
async fn a_frame_wakes_the_parked_poller() {
    let p = Arc::new(Scripted::default());
    p.reads.lock().await.push_back(read(&["a".into(), "v".into()], 1));
    let (_reg, _w) = watched(p.clone(), patient()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let parked = p.reads_done.load(Ordering::SeqCst);

    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 2 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"out".to_vec(),
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;

    assert!(
        p.reads_done.load(Ordering::SeqCst) > parked,
        "output is the wake-up, not a timer"
    );
}

#[tokio::test(start_paused = true)]
async fn a_gap_drops_the_poller_to_its_fastest_cadence() {
    let p = Arc::new(Scripted::default());
    p.stall_when_empty.store(true, Ordering::SeqCst);
    let numbered =
        |from: usize, to: usize| -> Vec<String> { (from..=to).map(|i| format!("line-{i}")).collect() };
    {
        let mut q = p.reads.lock().await;
        q.push_back(read(&numbered(1, 5), 1));
        q.push_back(read(&numbered(900, 906), 1));
    }
    let (reg, _w) = watched(p.clone(), patient()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let status = reg.history_status("p").expect("watched");
    assert_eq!(
        status.poll,
        patient().fastest,
        "a gap means read flat out until it stops"
    );
    assert!(status.rows_per_sec > 0.0);
}

#[tokio::test(start_paused = true)]
async fn a_fast_pane_is_polled_faster_than_a_slow_one() {
    let numbered =
        |from: usize, to: usize| -> Vec<String> { (from..=to).map(|i| format!("line-{i}")).collect() };
    let policy = HistoryPolicy {
        row_budget: 20,
        fastest: Duration::from_millis(5),
        quiet: Duration::from_millis(400),
        idle: Duration::from_secs(600),
    };

    let slow = Arc::new(Scripted::default());
    slow.stall_when_empty.store(true, Ordering::SeqCst);
    {
        let mut q = slow.reads.lock().await;
        q.push_back(read(&numbered(1, 3), 1));
        q.push_back(read(&numbered(1, 5), 1));
    }
    let (slow_reg, _sw) = watched(slow.clone(), policy).await;

    let fast = Arc::new(Scripted::default());
    fast.stall_when_empty.store(true, Ordering::SeqCst);
    {
        let mut q = fast.reads.lock().await;
        q.push_back(read(&numbered(1, 3), 1));
        q.push_back(read(&numbered(1, 600), 1));
    }
    let (fast_reg, _fw) = watched(fast.clone(), policy).await;

    tokio::time::sleep(Duration::from_millis(300)).await;
    let slow_rate = slow_reg.history_status("p").unwrap().rows_per_sec;
    let fast_rate = fast_reg.history_status("p").unwrap().rows_per_sec;
    assert!(
        fast_rate > slow_rate * 10.0,
        "measured rates should separate: slow {slow_rate}, fast {fast_rate}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_pane_with_no_ring_yet_is_still_read_once_it_starts_producing() {
    let p = Arc::new(Scripted::default());
    // Nothing queued: the provider reports no history at all, the way herdr does for a pane that
    // has not scrolled yet. Treating that like an alt-screen pane and parking would miss the
    // whole first burst — which is exactly when a ring appears.
    let (_reg, _w) = watched(p.clone(), patient()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let parked = p.reads_done.load(Ordering::SeqCst);

    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 2 }).await.unwrap();
    for _ in 0..6 {
        feed.send(PaneEvent::Bytes {
            full: false,
            bytes: b"x\r\n".to_vec(),
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let after = p.reads_done.load(Ordering::SeqCst);
    assert!(
        after >= parked + 3,
        "output must keep the poller looking for a ring, saw {} reads",
        after - parked
    );
}

/// herdr's read is gated on a cached snapshot, refreshed on a sweep of its own, so a pane can
/// finish its first burst while the snapshot still says it has never scrolled. Every read during
/// the burst answers "no ring", the poller parks on its idle backstop because nothing more is
/// coming, and the snapshot that would have let it read arrives to nobody: the ring stayed empty
/// for the whole idle wait (the CI failures of
/// `live::a_shell_pane_delivers_its_history_as_absolute_rows`).
#[tokio::test(start_paused = true)]
async fn a_ring_the_provider_learns_of_after_the_output_stopped_is_still_read() {
    let p = Arc::new(Scripted::default());
    p.no_ring.store(true, Ordering::SeqCst);
    let (reg, _w) = watched(p.clone(), patient()).await;
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 2 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"1\r\n2\r\n3\r\n".to_vec(),
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let parked = p.reads_done.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        p.reads_done.load(Ordering::SeqCst),
        parked,
        "the poller has parked"
    );

    p.reads
        .lock()
        .await
        .push_back(read(&["1".into(), "2".into(), "3".into(), "v".into()], 1));
    p.no_ring.store(false, Ordering::SeqCst);
    p.topology.send_modify(|r| *r += 1);

    let doc = held(&reg, "p", |doc| !doc.rows.is_empty()).await;
    assert_eq!(lines_of(&doc), ["1", "2", "3"]);
}

/// A provider that announces its history is read when it says so and not on the rate's timer:
/// the estimate exists for herdr, which announces nothing, and on a pane that announces it only
/// ever delays the rows (up to `quiet`) or reads a pane that has not moved.
#[tokio::test(start_paused = true)]
async fn a_provider_that_announces_history_is_read_on_the_announcement_alone() {
    let pulse = Pulse::new();
    let p = Arc::new(Scripted {
        history: Some(pulse.clone()),
        ..Scripted::default()
    });
    let numbered = |to: usize| -> Vec<String> { (1..=to).map(|i| format!("line-{i}")).collect() };
    p.reads.lock().await.push_back(read(&numbered(3), 1));
    let slow = HistoryPolicy {
        row_budget: 4,
        fastest: Duration::from_millis(20),
        quiet: Duration::from_secs(10),
        idle: Duration::from_secs(600),
    };
    let (reg, _w) = watched(p.clone(), slow).await;
    held(&reg, "p", |doc| doc.total_rows == 2).await;

    for to in [5, 9] {
        p.reads.lock().await.push_back(read(&numbered(to), 1));
        let asked = tokio::time::Instant::now();
        pulse.bump();
        held(&reg, "p", |doc| doc.total_rows == to as u32 - 1).await;
        assert!(
            asked.elapsed() < Duration::from_millis(200),
            "read {:?} after the announcement",
            asked.elapsed()
        );
    }

    let settled = p.reads_done.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(
        p.reads_done.load(Ordering::SeqCst),
        settled,
        "nothing announced, nothing read"
    );
}

/// Probe #112: a watched pane logged `pane re-wrapped; ring restarted` over and over while its
/// `from_top` climbed by the ring's whole depth each time. A pane whose measured width moves once
/// owes one restart, not one per read — and every read after it must go back to stitching.
#[tokio::test]
async fn a_single_width_change_costs_a_single_restart() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let numbered =
        |from: usize, to: usize| -> Vec<String> { (from..=to).map(|i| format!("line-{i}")).collect() };
    {
        let mut q = p.reads.lock().await;
        q.push_back(read(&numbered(1, 5), 1));
        q.push_back(read_at(&numbered(3, 9), 1, 40));
    }

    let _w = reg.watch("p").await.unwrap();
    tokio::time::sleep(Duration::from_millis(220)).await;

    let restarted = reg.scrollback("p").await.unwrap().expect("history");
    let again = reg.scrollback("p").await.unwrap().expect("history");
    assert_eq!(
        (again.from_top, again.total_rows),
        (restarted.from_top, restarted.total_rows),
        "re-reading the same history at the same width must not restart the ring"
    );
    assert_eq!(again.total_rows, 6, "the rows the restart kept are still there");
}

/// A full-screen program has the pane, so herdr answers `pane.read recent` with the live viewport
/// and nothing above it (#244, #246). The node used to read that silence as history disagreeing with the
/// ring: it discarded every row and rebased, and a rebase is indistinguishable from growth on the
/// wire, so the client threw its own copy away and was handed the same rows back at a new base a
/// moment later. On a phone that is pressing ↑ for shell history and landing in scrollback.
#[tokio::test]
async fn a_read_that_is_only_the_viewport_does_not_cost_the_ring_its_history() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let numbered =
        |from: usize, to: usize| -> Vec<String> { (from..=to).map(|i| format!("line-{i}")).collect() };
    {
        let mut q = p.reads.lock().await;
        q.push_back(read(&numbered(1, 5), 1));
        // Every read from here on is this one: the program keeps the screen.
        q.push_back(read(&["only-the-viewport".into()], 1));
    }

    let _w = reg.watch("p").await.unwrap();
    tokio::time::sleep(Duration::from_millis(220)).await;

    let doc = reg.scrollback("p").await.unwrap().expect("history");
    let lines: Vec<String> = doc
        .rows
        .iter()
        .map(|r| {
            r.cells
                .iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    assert_eq!(lines, numbered(1, 4), "the operator's history is still there");
    assert_eq!(doc.total_rows, 4);
    assert_eq!(
        doc.from_top, 0,
        "nothing was discarded, so nothing may be rebased past what the client holds"
    );
}

fn lines_of(doc: &kampr_core::scrollback::ScrollbackDoc) -> Vec<String> {
    doc.rows
        .iter()
        .map(|r| {
            r.cells
                .iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

/// The operator's report: one screen above a live Claude conversation was `git` output from
/// before the harness started.
///
/// Claude Code takes the alternate screen, so herdr holds no ring for the pane and hands the node
/// nothing for the harness's whole life (probe #244's mechanism, measured against a real
/// `claude`). The node kept the shell session it had already accumulated and went on serving it as
/// this pane's complete history — the ring's `Ingest` sequence over a real session is
/// `Fresh { rows: 363 }` and then fourteen polls that read nothing at all.
#[tokio::test]
async fn a_pane_a_harness_took_stops_serving_the_shell_session_that_came_before_it() {
    let p = Arc::new(Scripted::default());
    p.reads
        .lock()
        .await
        .push_back(read(&["git-log-1".into(), "git-log-2".into(), "v".into()], 1));
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let _w = reg.watch("p").await.unwrap();
    let doc = held(&reg, "p", |doc| doc.total_rows == 2).await;
    assert_eq!(lines_of(&doc), ["git-log-1", "git-log-2"]);
    assert!(doc.complete);

    p.no_ring.store(true, Ordering::SeqCst);
    p.harness.store(true, Ordering::SeqCst);

    let doc = held(&reg, "p", |doc| doc.rows.is_empty()).await;
    assert_eq!(doc.from_top, 2);
    assert!(doc.capped, "could not read it, not there is none (#233)");
    assert!(!doc.complete);
}

/// The document a watched pane answers with, polled until a condition holds.
///
/// The **poller** is what ingests now: asking for a document no longer reads herdr on the way
/// past, because that read was the accumulator's read done a second time, once per watching
/// socket (#448). So a test that changes what the provider will say waits for the ring to have
/// heard it rather than triggering it by asking.
async fn held(
    reg: &PaneRegistry,
    pane_id: &str,
    until: impl Fn(&kampr_core::scrollback::ScrollbackDoc) -> bool,
) -> kampr_core::scrollback::ScrollbackDoc {
    for _ in 0..400 {
        if let Ok(Some(doc)) = reg.scrollback(pane_id).await
            && until(&doc)
        {
            return doc;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{pane_id}'s ring never reached the state this test is about");
}

/// **Asking a watched pane for its history costs no read at all.**
///
/// [`accumulate_history`] already keeps that ring current, at a cadence derived from the pane's
/// own row rate — and this used to poll the *same* `read_scrollback` on the way past, once per
/// asking, which on the node is once every three seconds **per watching socket**: 22 calls a
/// minute against 2 with scrollback off, and three phones on one pane were three duplicated
/// streams of it (#448). None of them made the ring any more current than the poller already had.
///
/// Counted rather than timed, because a timing assertion here is green on every quiet run.
#[tokio::test]
async fn asking_a_watched_pane_for_its_history_does_not_read_it_again() {
    let p = Arc::new(Scripted::default());
    p.reads
        .lock()
        .await
        .push_back(read(&["one".into(), "two".into(), "v".into()], 1));
    // `patient` parks the poller on its idle backstop the moment the pane goes quiet, so every
    // read counted below is one an *ask* caused.
    let (reg, _w) = watched(p.clone(), patient()).await;
    let doc = held(&reg, "p", |doc| doc.total_rows == 2).await;
    assert_eq!(lines_of(&doc), ["one", "two"]);

    // Long enough that the poller has settled onto its idle wait rather than being between two
    // polls, so the count below is stable for a reason and not by luck.
    let mut settled = p.reads_done.load(Ordering::SeqCst);
    loop {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let now = p.reads_done.load(Ordering::SeqCst);
        if now == settled {
            break;
        }
        settled = now;
    }

    for _ in 0..25 {
        let doc = reg.scrollback("p").await.unwrap().expect("history");
        assert_eq!(lines_of(&doc), ["one", "two"]);
    }
    assert_eq!(
        p.reads_done.load(Ordering::SeqCst),
        settled,
        "twenty-five clients asking for the history read the pane twenty-five more times"
    );
}

/// And the pane nobody is watching, which is the case that keeps the read: there is no poller
/// behind one, so the ask is the only thing that could ever have looked.
#[tokio::test]
async fn asking_an_unwatched_pane_for_its_history_is_the_one_read_left() {
    let p = Arc::new(Scripted::default());
    p.reads
        .lock()
        .await
        .push_back(read(&["one".into(), "two".into(), "v".into()], 1));
    let reg = PaneRegistry::new(p.clone());

    let doc = reg.scrollback("p").await.unwrap().expect("history");
    assert_eq!(lines_of(&doc), ["one", "two"]);
    assert_eq!(p.reads_done.load(Ordering::SeqCst), 1);
}

/// The poller has to do it too, and without waiting to be asked for a document: it is the only
/// thing running while nobody has the pane open, and a client that joins later is handed whatever
/// the ring holds at that moment.
#[tokio::test]
async fn the_history_poller_drops_the_pre_harness_era_on_its_own() {
    let p = Arc::new(Scripted::default());
    p.reads
        .lock()
        .await
        .push_back(read(&["shell-1".into(), "shell-2".into(), "v".into()], 1));
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let _w = reg.watch("p").await.unwrap();
    assert_eq!(held(&reg, "p", |doc| doc.total_rows == 2).await.from_top, 0);

    p.no_ring.store(true, Ordering::SeqCst);
    p.harness.store(true, Ordering::SeqCst);
    let polls = p.reads_done.load(Ordering::SeqCst);
    while p.reads_done.load(Ordering::SeqCst) < polls + 2 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Asked for through a read that is not itself a supersede, so it is the poller being measured
    // and not the same op reached a second way. The harness has gone and its rows are back; a ring
    // the poller left holding them stitches at row zero, and one it emptied starts again past them.
    p.reads.lock().await.push_back(read(
        &["shell-1".into(), "shell-2".into(), "after-1".into(), "v".into()],
        1,
    ));
    p.harness.store(false, Ordering::SeqCst);
    p.no_ring.store(false, Ordering::SeqCst);

    let doc = held(&reg, "p", |doc| !doc.rows.is_empty()).await;
    assert_eq!(lines_of(&doc), ["shell-1", "shell-2", "after-1"]);
    assert_eq!(
        doc.from_top, 2,
        "the poller had already cut the pre-harness era off the ring"
    );
    assert!(doc.capped);
}

/// The other side of probe #244, and the reason this turns on *whose* screen it is rather than on
/// there being no ring: a pager takes the screen for a moment and gives it back, and the ring
/// outlives it. Nothing about that pane is a harness, so nothing supersedes.
#[tokio::test]
async fn a_pager_that_takes_the_screen_for_a_moment_does_not_cost_the_ring_its_history() {
    let p = Arc::new(Scripted::default());
    p.reads
        .lock()
        .await
        .push_back(read(&["shell-1".into(), "shell-2".into(), "v".into()], 1));
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let _w = reg.watch("p").await.unwrap();
    assert_eq!(held(&reg, "p", |doc| doc.total_rows == 2).await.from_top, 0);

    // Several reads that answer nothing at all, with the pane's own screen taken and given back
    // under them. Silence about history is not news about it: the ring keeps every row and keeps
    // saying so, and it never turns `capped` for a read that said nothing.
    p.no_ring.store(true, Ordering::SeqCst);
    let polls = p.reads_done.load(Ordering::SeqCst);
    while p.reads_done.load(Ordering::SeqCst) < polls + 3 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let quiet = reg.scrollback("p").await.unwrap().expect("history");
    assert_eq!(lines_of(&quiet), ["shell-1", "shell-2"]);
    assert_eq!(quiet.from_top, 0);
    assert!(quiet.complete, "a pager holding the screen capped nothing");

    p.no_ring.store(false, Ordering::SeqCst);
    let doc = held(&reg, "p", |doc| !doc.rows.is_empty()).await;
    assert_eq!(lines_of(&doc), ["shell-1", "shell-2"]);
    assert_eq!(
        doc.from_top, 0,
        "nothing was discarded, so nothing may be rebased"
    );
}

/// `watch` took one process-global lock and held it across the two-second first-frame wait, so
/// four panes on a silent provider opened at 2 s, 4 s, 6 s and 8 s — and the worst case is the
/// worst failure, because a spawn that fails sends no `Reset` at all and every pane waits the lot.
/// The client fans out exactly this way: it re-sends `watch` for every watched pane on reconnect.
#[tokio::test(flavor = "multi_thread")]
async fn opening_one_pane_does_not_wait_out_another_panes_first_frame() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            first_grid_wait: Duration::from_millis(400),
            ..RegistryConfig::default()
        },
    );
    let started = std::time::Instant::now();
    let (a, b) = tokio::join!(reg.watch("a"), reg.watch("b"));
    let elapsed = started.elapsed();
    a.expect("a");
    b.expect("b");
    assert!(
        elapsed < Duration::from_millis(700),
        "two silent panes opened serially: {elapsed:?}"
    );
}

/// Probe #12: every herdr frame ends with an absolute cursor address and carries `ESC[?25h/l`, so
/// a frame that moves nothing but the cursor is the *normal* shape for ←/→/Home at a prompt and
/// for a program hiding the caret. The client paints the caret from the last `grid.*` message and
/// nothing else, so a caret with no cell change behind it sat at the wrong column until some
/// unrelated cell moved and dragged the right cursor along with it.
#[tokio::test]
async fn a_frame_that_moves_only_the_cursor_is_still_published() {
    let (p, reg) = setup().await;
    let mut w = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hprompt> ".to_vec(),
    })
    .await
    .unwrap();
    let first = next(&mut w).await;
    assert!(first.is_reset());

    feed.send(PaneEvent::Bytes {
        full: false,
        bytes: b"\x1b[1;3H".to_vec(),
    })
    .await
    .unwrap();
    match next(&mut w).await {
        PaneUpdate::Patch { rows, cursor, .. } => {
            assert!(rows.is_empty(), "no cell changed, so no row should travel");
            assert_eq!(
                cursor,
                Cursor {
                    col: 2,
                    row: 0,
                    visible: true
                }
            );
        }
        other => panic!("a cursor-only frame published {other:?}"),
    }

    feed.send(PaneEvent::Bytes {
        full: false,
        bytes: b"\x1b[?25l".to_vec(),
    })
    .await
    .unwrap();
    match next(&mut w).await {
        PaneUpdate::Patch { cursor, .. } => assert!(!cursor.visible),
        other => panic!("a hidden caret published {other:?}"),
    }
}

/// Nothing asserted a cursor on a *patch* — the only cursor assertions in the suite were on a
/// hand-built `GridPatch` and on a `grid.reset` — so replacing it with `Cursor::default()` in
/// `pump` passed the whole suite.
#[tokio::test]
async fn a_patch_carries_the_cursor_the_frame_left_behind() {
    let (p, reg) = setup().await;
    let mut w = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Ha".to_vec(),
    })
    .await
    .unwrap();
    assert!(next(&mut w).await.is_reset());

    feed.send(PaneEvent::Bytes {
        full: false,
        bytes: b"\x1b[2;1Hbcd".to_vec(),
    })
    .await
    .unwrap();
    match next(&mut w).await {
        PaneUpdate::Patch { rows, cursor, .. } => {
            assert_eq!(rows.len(), 1);
            assert_eq!(
                cursor,
                Cursor {
                    col: 3,
                    row: 1,
                    visible: true
                }
            );
        }
        other => panic!("expected a patch, got {other:?}"),
    }
}

/// A pane whose `pane.read` keeps failing looked exactly like a pane with nothing to say: the
/// pacer relaxed to the idle backstop, history stopped growing and only a `debug!` knew. Quiet is
/// a fact about the pane; a failing read is a fact about the node, and the two must not settle
/// into the same cadence.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_whose_reads_keep_failing_is_not_treated_as_a_quiet_one() {
    let p = Arc::new(Scripted::default());
    p.reads_fail.store(true, Ordering::SeqCst);
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            first_grid_wait: Duration::from_millis(10),
            history: brisk(),
            ..RegistryConfig::default()
        },
    );
    let _w = reg.watch("p").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let reads = p.reads_done.load(Ordering::SeqCst);
    assert!(
        reads >= 4,
        "300ms at a 40ms quiet cadence is several reads, saw {reads} — the poller parked on the \
         idle backstop as though the pane had simply gone quiet"
    );
}

/// Probe #268. The defect the browser report was made of: one pane's grid frozen at an old screen
/// while that same pane's conversation kept answering on the same healthy socket.
///
/// `PaneEntry` owns a `broadcast::Sender` of its own, so the channel never closes when the pump
/// that feeds it goes — and `Watcher::recv` therefore cannot tell a dead feeder from a pane nobody
/// is typing in. It simply parks. Every surface stays honest-looking: the socket is up, the herd
/// model is fresh, `watcher_count` still counts this viewer, and the pane is dead for good.
///
/// This is probe #233's shape one layer in, and the rule it breaks is the one this project names
/// above all others — a failure that wears a plausible-looking success.
#[tokio::test]
async fn a_watcher_whose_feeder_died_is_told_rather_than_left_parked() {
    let (p, reg) = setup().await;
    let mut w = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"\x1b[1;1Hhello".to_vec(),
    })
    .await
    .unwrap();
    assert_eq!(text_of(&next(&mut w).await)[0], "hello");

    // Exactly what `supervise` returning does: the provider's end of the stream goes, and nothing
    // anywhere is told about it.
    drop(feed);
    p.feeds.lock().await.remove("p");

    let ended = tokio::time::timeout(Duration::from_secs(2), w.recv()).await;
    assert!(
        ended.is_ok(),
        "a watcher whose feeder died parked for ever instead of reporting it",
    );
    assert!(
        matches!(ended.unwrap(), Err(kampr_core::registry::WatchError::Closed)),
        "the pane went quiet without saying it had stopped",
    );
}

/// And the recovery that makes it survivable: a dead entry is not a pane. Re-opening the pane —
/// the one thing an operator would try — must re-open the provider rather than re-attach to the
/// corpse. `hold_while` pins the entry across a re-watch by design (#252), so without this the
/// stall outlives every close and reopen the operator can perform.
#[tokio::test]
async fn reopening_a_pane_whose_feeder_died_opens_a_live_one() {
    let (p, reg) = setup().await;
    let w = reg.watch("p").await.unwrap();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    assert_eq!(p.opens.load(Ordering::SeqCst), 1);

    drop(feed);
    p.feeds.lock().await.remove("p");
    // The dead pump has to actually finish before the entry can be seen to be dead.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let _second = reg.watch("p").await.unwrap();
    assert_eq!(
        p.opens.load(Ordering::SeqCst),
        2,
        "a re-watch re-attached to a pane with nothing feeding it",
    );
    drop(w);
}

#[tokio::test]
async fn a_frame_reaching_the_grid_bumps_the_panes_frame_pulse() {
    let p = Arc::new(Scripted::default());
    let reg = PaneRegistry::with_config(
        p.clone(),
        RegistryConfig {
            first_grid_wait: Duration::from_millis(10),
            ..RegistryConfig::default()
        },
    );
    assert!(reg.frames("p").is_none(), "an unwatched pane has no grid to move");
    let _w = reg.watch("p").await.unwrap();
    let mut frames = reg.frames("p").expect("a watched pane's frames");
    frames.seen();
    let feed = p.feed("p").await;
    feed.send(PaneEvent::Reset { cols: 20, rows: 3 }).await.unwrap();
    feed.send(PaneEvent::Bytes {
        full: true,
        bytes: b"typed".to_vec(),
    })
    .await
    .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    assert!(
        frames.changed_before(deadline).await,
        "a frame never bumped the pulse"
    );
    assert!(
        reg.screen("p").expect("a screen").rows[0].contains("typed"),
        "the pulse came before the grid it announces"
    );
}
