use async_trait::async_trait;
use kampr_core::provider::{Input, PaneEvent, PaneInfo, PaneStream, Provider, RawScrollback};
use kampr_core::registry::RegistryConfig;
use kampr_core::{PaneRegistry, wire::Encoder};
use kampr_node::herd::HerdModel;
use kampr_node::outbox::Outbox;
use kampr_node::session::{PaneStreamCtx, pump_pane};
use kampr_node::wire::Wire;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// A pane that emits exactly what a test tells it to, so the backpressure rule can be proved
/// without a terminal, a socket or a phone.
struct Scripted {
    events: std::sync::Mutex<Option<mpsc::Receiver<PaneEvent>>>,
    topology: watch::Sender<u64>,
}

#[async_trait]
impl Provider for Scripted {
    async fn list_panes(&self) -> anyhow::Result<Vec<PaneInfo>> {
        Ok(vec![PaneInfo {
            pane_id: "w1:p1".into(),
            cols: Some(20),
            rows: 4,
            ..PaneInfo::default()
        }])
    }

    async fn watch_pane(&self, _pane_id: &str) -> anyhow::Result<PaneStream> {
        let rx = self
            .events
            .lock()
            .unwrap()
            .take()
            .expect("the scripted pane is watched once");
        Ok(PaneStream::new(rx))
    }

    async fn write_pane(&self, _pane_id: &str, _input: Input) -> anyhow::Result<()> {
        Ok(())
    }

    async fn read_scrollback(&self, _pane_id: &str) -> anyhow::Result<Option<RawScrollback>> {
        Ok(None)
    }

    fn topology(&self) -> watch::Receiver<u64> {
        self.topology.subscribe()
    }
}

fn setup(queue: usize) -> (Arc<PaneRegistry>, mpsc::Sender<PaneEvent>, Arc<Outbox>, Arc<Wire>) {
    let (tx, rx) = mpsc::channel(256);
    let (topology, _) = watch::channel(0);
    let provider = Arc::new(Scripted {
        events: std::sync::Mutex::new(Some(rx)),
        topology,
    });
    let registry = PaneRegistry::with_config(
        provider,
        RegistryConfig {
            broadcast_capacity: 8,
            first_grid_wait: Duration::from_millis(500),
            ..RegistryConfig::default()
        },
    );
    let outbox = Arc::new(Outbox::new(queue));
    let wire = Arc::new(Wire::new(outbox.clone()));
    (registry, tx, outbox, wire)
}

fn unserved_hooks() -> Arc<kampr_node::hooks::Hooks> {
    let mut config = kampr_node::Config::bootstrap("backpressure");
    config.muffit.enabled = Some(false);
    config.docker.enabled = Some(false);
    config.herdr.socket = "/nonexistent/kampr-test.sock".into();
    config.herdr.binary = "/nonexistent/kampr-test-herdr".into();
    config.native.root = "/nonexistent/native".into();
    let state = std::path::Path::new("/nonexistent/state");
    let sessions = kampr_node::sessions::Sessions::open(&config, state);
    let herd = watch::channel(Arc::new(HerdModel::default())).1;
    kampr_node::hooks::Hooks::new(&config, state, sessions, herd, Default::default())
}

fn spawn_pump(
    registry: Arc<PaneRegistry>,
    wire: Arc<Wire>,
) -> (tokio::task::JoinHandle<()>, watch::Sender<Arc<HerdModel>>) {
    let (herd_tx, herd_rx) = watch::channel(Arc::new(HerdModel::default()));
    let handle = tokio::spawn(pump_pane(PaneStreamCtx {
        registry,
        // Nothing in this test reaches herdr; a socket that does not exist proves it.
        screen: kampr_node::pending::Screen {
            drawn: kampr_node::pending::Drawn::Herdr(kampr_herdr::Herdr::new("/nonexistent/kampr-test.sock")),
            home: Default::default(),
        },
        herd: herd_rx,
        wire,
        global: "01J/w1:p1".into(),
        local: "w1:p1".into(),
        scrollback: false,
        reflow: None,
        changes: Default::default(),
        hooks: unserved_hooks(),
    }));
    (handle, herd_tx)
}

async fn drain(outbox: &Outbox) -> Vec<Value> {
    let mut frames = Vec::new();
    while let Ok(Some(frame)) = tokio::time::timeout(Duration::from_millis(50), outbox.next()).await {
        frames.push(serde_json::from_str(&frame.json).unwrap());
    }
    frames
}

fn ansi(text: &str) -> PaneEvent {
    PaneEvent::Bytes {
        full: false,
        bytes: text.as_bytes().to_vec(),
    }
}

#[tokio::test]
async fn a_watched_pane_opens_with_a_reset_and_then_patches() {
    let (registry, events, outbox, wire) = setup(64);
    events.send(PaneEvent::Reset { cols: 20, rows: 4 }).await.unwrap();
    events
        .send(PaneEvent::Bytes {
            full: true,
            bytes: b"hello".to_vec(),
        })
        .await
        .unwrap();
    let (pump, _herd) = spawn_pump(registry, wire);

    tokio::time::sleep(Duration::from_millis(120)).await;
    events.send(ansi("\r\nworld")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;

    let frames = drain(&outbox).await;
    let kinds: Vec<&str> = frames.iter().map(|f| f["t"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"grid.reset"), "{kinds:?}");
    assert!(kinds.contains(&"grid.patch"), "{kinds:?}");
    assert_eq!(frames[0]["cols"], 20);
    assert_eq!(frames[0]["rows"], 4);
    pump.abort();
}

/// A phone that stops reading must not be able to grow the node's memory. The queue is bounded,
/// the pane's patches are dropped, and what the client eventually reads is one `grid.reset` —
/// not a backlog it can never drain.
#[tokio::test]
async fn a_client_that_stops_reading_is_reset_rather_than_buffered() {
    const QUEUE: usize = 8;
    let (registry, events, outbox, wire) = setup(QUEUE);
    events.send(PaneEvent::Reset { cols: 20, rows: 4 }).await.unwrap();
    events
        .send(PaneEvent::Bytes {
            full: true,
            bytes: b"start".to_vec(),
        })
        .await
        .unwrap();
    let (pump, _herd) = spawn_pump(registry, wire);
    tokio::time::sleep(Duration::from_millis(120)).await;

    // Nobody drains the outbox from here on.
    for n in 0..400 {
        if events.send(ansi(&format!("\r\nline {n}"))).await.is_err() {
            break;
        }
        if n % 32 == 0 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert!(
        outbox.depth() <= QUEUE * 4,
        "the queue grew to {} against a cap of {QUEUE}",
        outbox.depth()
    );
    let (purges, dropped) = outbox.stats();
    assert!(purges > 0, "nothing was ever purged, so nothing was bounded");
    assert!(dropped > 0);

    // The client comes back. What it finds is a full grid, not a patch against state it lost.
    let frames = drain(&outbox).await;
    let last_grid = frames
        .iter()
        .rev()
        .find(|f| f["t"].as_str().is_some_and(|t| t.starts_with("grid.")))
        .expect("some grid frame survived");
    assert_eq!(
        last_grid["t"], "grid.reset",
        "a slow client is reset, never patched"
    );
    pump.abort();
}

/// The reset a purged client receives has to be a *complete* grid — the whole point is that it can
/// be applied with no history at all.
#[tokio::test]
async fn the_reset_after_a_purge_carries_the_whole_grid() {
    let (registry, events, outbox, wire) = setup(4);
    events.send(PaneEvent::Reset { cols: 20, rows: 4 }).await.unwrap();
    events
        .send(PaneEvent::Bytes {
            full: true,
            bytes: b"one".to_vec(),
        })
        .await
        .unwrap();
    let (pump, _herd) = spawn_pump(registry, wire);
    tokio::time::sleep(Duration::from_millis(120)).await;

    for n in 0..200 {
        let _ = events.send(ansi(&format!("\r\nrow {n}"))).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;

    let frames = drain(&outbox).await;
    let reset = frames
        .iter()
        .rev()
        .find(|f| f["t"] == "grid.reset")
        .expect("a reset was sent");
    let rows = reset["rows_data"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "every row of the pane, not a diff");
    let text: String = rows
        .iter()
        .flat_map(|r| r["runs"].as_array().cloned().unwrap_or_default())
        .filter_map(|run| run["x"].as_str().map(str::to_string))
        .collect();
    assert!(
        text.contains("row 199"),
        "the reset is the pane's end state: {text:?}"
    );
    pump.abort();
}

/// Style ids are only promised to be stable for the life of one connection, so two connections
/// interning the same pens must not be assumed to agree — and each must be told about its own.
#[tokio::test]
async fn each_connection_interns_its_own_styles() {
    let mut first = Encoder::new();
    let mut second = Encoder::new();
    let red = kampr_term::Cell {
        ch: 'x',
        fg: kampr_term::Color::Indexed(1),
        ..kampr_term::Cell::default()
    };
    let update = kampr_core::registry::PaneUpdate::Patch {
        rows: Arc::new(vec![kampr_term::RowDiff {
            row: 0,
            cells: vec![red],
        }]),
        cursor: kampr_core::wire::Cursor {
            col: 0,
            row: 0,
            visible: true,
        },
        new_links: Arc::new(vec![]),
    };
    for encoder in [&mut first, &mut second] {
        let messages = encoder.encode("p", &update);
        let styles = serde_json::to_value(&messages[0]).unwrap();
        assert_eq!(styles["t"], "styles", "a new pen is announced before it is used");
        assert_eq!(
            styles["from"], 1,
            "each connection starts its own table after the default pen"
        );
    }
}

/// Unwatching a pane aborts its pump and empties its queue, and neither is enough on its own:
/// `JoinHandle::abort` lands at the task's next await, and a pump that has already taken an update
/// off its watcher reaches the outbox without one. The frame it pushes is not in the queue when
/// the queue is emptied, so it survives — one frame, on a pane the client has said it is done
/// with. The stop has to be recorded where a push and a stop are serialised against each other.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_stopped_while_its_pump_is_mid_frame_pushes_nothing_more() {
    const PANE: &str = "01J/w1:p1";
    for attempt in 0..15 {
        let (registry, events, outbox, wire) = setup(1024);
        events.send(PaneEvent::Reset { cols: 20, rows: 4 }).await.unwrap();
        events
            .send(PaneEvent::Bytes {
                full: true,
                bytes: b"start".to_vec(),
            })
            .await
            .unwrap();
        let (pump, _herd) = spawn_pump(registry, wire);
        tokio::time::sleep(Duration::from_millis(60)).await;

        let feeding = Arc::new(AtomicBool::new(true));
        let feeder = {
            let feeding = feeding.clone();
            tokio::spawn(async move {
                let mut n = 0u32;
                while feeding.load(Ordering::Relaxed) {
                    if events.send(ansi(&format!("\r\nline {n}"))).await.is_err() {
                        return;
                    }
                    n += 1;
                    tokio::task::yield_now().await;
                }
            })
        };

        // Only to keep the queue moving while the pump streams; what it takes off is not evidence
        // either way, so it reads and discards.
        let draining = Arc::new(AtomicBool::new(true));
        let reader = {
            let (outbox, draining) = (outbox.clone(), draining.clone());
            tokio::spawn(async move {
                while draining.load(Ordering::Relaxed) {
                    if let Ok(None) = tokio::time::timeout(Duration::from_millis(20), outbox.next()).await {
                        break;
                    }
                }
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;

        // The reader is retired *before* the stop. A frame it has already taken off the queue is
        // in its hand when the stop lands, so a flag it reads after the dequeue calls that frame
        // a stray — the test failing rather than the pane leaking.
        draining.store(false, Ordering::Relaxed);
        let _ = reader.await;

        // Exactly what unwatching this pane does.
        pump.abort();
        outbox.stop_pane(PANE);

        tokio::time::sleep(Duration::from_millis(60)).await;
        feeding.store(false, Ordering::Relaxed);
        let _ = feeder.await;
        outbox.close();

        // `stop_pane` emptied the queue of this pane under the same lock `push` takes, so anything
        // for it still to come out was pushed after the stop.
        let mut strays = Vec::new();
        while let Some(frame) = outbox.next().await {
            if frame.pane.as_deref() == Some(PANE) {
                strays.push(frame.json);
            }
        }
        assert!(
            strays.is_empty(),
            "attempt {attempt}: {} frame(s) escaped the stop: {:#?}",
            strays.len(),
            strays
        );
    }
}

/// A congestion purge and a stop empty the same frames, but only the stop is a decision about the
/// pane: the pump goes on streaming through a purge, and must not through a stop.
#[tokio::test]
async fn a_stopped_pane_is_refused_until_it_is_watched_again() {
    let (_registry, _events, outbox, wire) = setup(64);
    let update = kampr_core::registry::PaneUpdate::Patch {
        rows: Arc::new(vec![kampr_term::RowDiff {
            row: 0,
            cells: vec![kampr_term::Cell::default()],
        }]),
        cursor: kampr_core::wire::Cursor {
            col: 0,
            row: 0,
            visible: true,
        },
        new_links: Arc::new(vec![]),
    };
    assert!(wire.send_update("p1", &update), "a watched pane streams");

    outbox.purge_pane("p1");
    assert!(
        wire.send_update("p1", &update),
        "a purge is backpressure, not a decision about the pane"
    );

    outbox.stop_pane("p1");
    assert!(!wire.send_update("p1", &update), "a stopped pane does not");
    assert!(
        !drain(&outbox)
            .await
            .iter()
            .any(|f| f["t"].as_str().is_some_and(|t| t.starts_with("grid."))),
        "the stop took the queued frame with it and refused the one after"
    );

    outbox.resume_pane("p1");
    assert!(wire.send_update("p1", &update), "watching it again reopens it");
}
