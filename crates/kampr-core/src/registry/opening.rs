use super::*;
use std::sync::OnceLock;
use tokio::sync::{mpsc, watch};

#[derive(Default)]
struct Drawn {
    registry: OnceLock<Weak<PaneRegistry>>,
    feed: OnceLock<mpsc::Sender<PaneEvent>>,
    opened: OnceLock<std::sync::mpsc::Sender<()>>,
    topology: watch::Sender<u64>,
}

#[async_trait::async_trait]
impl Provider for Drawn {
    async fn list_panes(&self) -> Result<Vec<PaneInfo>> {
        Ok(Vec::new())
    }

    async fn watch_pane(&self, _pane_id: &str) -> Result<PaneStream> {
        let (tx, rx) = mpsc::channel(8);
        tx.try_send(PaneEvent::Reset { cols: 10, rows: 1 })?;
        tx.try_send(PaneEvent::Bytes {
            full: true,
            bytes: Vec::new(),
        })?;
        let _ = self.feed.set(tx);
        let registry = self.registry.get().and_then(Weak::upgrade).expect("a registry");
        let (held, holding) = std::sync::mpsc::channel();
        let opened = self.opened.get().expect("an opening").clone();
        std::thread::spawn(move || {
            let panes = registry.panes.lock().unwrap();
            held.send(()).unwrap();
            // The pane cannot be listed, and so not joined, until its first grid is out.
            std::thread::sleep(Duration::from_millis(300));
            drop(panes);
            opened.send(()).unwrap();
        });
        holding.recv()?;
        Ok(PaneStream::new(rx))
    }

    async fn write_pane(&self, _pane_id: &str, _input: Input) -> Result<()> {
        Ok(())
    }

    async fn read_scrollback(&self, _pane_id: &str) -> Result<Option<crate::provider::RawScrollback>> {
        Ok(None)
    }

    fn topology(&self) -> watch::Receiver<u64> {
        self.topology.subscribe()
    }
}

/// A pane's first watcher may join after its first grid, and the wait for that grid then took the
/// first change to it instead and dropped it: a native session made and watched at once stayed
/// blank until it next printed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_right_behind_the_first_grid_is_not_spent_on_waiting_for_it() {
    let provider = Arc::new(Drawn::default());
    let registry = PaneRegistry::new(provider.clone());
    let _ = provider.registry.set(Arc::downgrade(&registry));
    let (opened, joined) = std::sync::mpsc::channel();
    let _ = provider.opened.set(opened);

    let watching = tokio::spawn({
        let registry = registry.clone();
        async move { registry.watch("p").await }
    });
    joined.recv().expect("the pane to be opened");
    while registry.watcher_count("p") == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    provider
        .feed
        .get()
        .expect("a feed")
        .send(PaneEvent::Bytes {
            full: false,
            bytes: b"READY".to_vec(),
        })
        .await
        .expect("the pump");
    let mut watcher = watching.await.unwrap().expect("a watcher");
    assert!(watcher.is_ready());
    let change = tokio::time::timeout(Duration::from_secs(5), watcher.recv())
        .await
        .expect("the change was lost")
        .expect("a live pane");
    let text: String = change.rows()[0].cells.iter().map(|c| c.ch).collect();
    assert_eq!(text.trim_end(), "READY");
}
