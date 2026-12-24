//! What a program in a pane copied, and which device takes it (docs/34).
//!
//! Every client looking at a pane sees the program copy, and only the one last used on it takes the
//! text: a phone in a pocket must not have its clipboard replaced by what a desk copied. A pane
//! nobody looks at copies to nobody.

mod claude;

use crate::state::Node;
use kampr_core::clipboard::Clip;
use kampr_core::split_view;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast::{self, error::RecvError};

const DEPTH: usize = 16;

/// A pane by its global id, and what was copied in it.
pub type Copied = (String, Arc<Clip>);

pub struct Clipboards {
    panes: Mutex<HashMap<String, Looked>>,
    clock: AtomicU64,
    copied: broadcast::Sender<Copied>,
}

#[derive(Default)]
struct Looked {
    lookers: Vec<Looker>,
    /// Reads what herdr keeps from this node, for as long as somebody looks.
    follower: Option<crate::mesh::AbortOnDrop>,
}

struct Looker {
    id: u64,
    session: String,
    used: u64,
}

impl Default for Clipboards {
    fn default() -> Self {
        Self {
            panes: Mutex::default(),
            clock: AtomicU64::new(1),
            copied: broadcast::channel(DEPTH).0,
        }
    }
}

impl Clipboards {
    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed)
    }

    /// The session just did something in the pane, whichever view of it named it.
    pub fn used(&self, pane: &str, session: &str) {
        let now = self.tick();
        if let Some(looked) = self.panes.lock().unwrap().get_mut(split_view(pane).0) {
            for looker in looked.lookers.iter_mut().filter(|l| l.session == session) {
                looker.used = now;
            }
        }
    }

    /// Whether a copy in the pane is this session's to take.
    pub fn takes(&self, pane: &str, session: &str) -> bool {
        self.panes
            .lock()
            .unwrap()
            .get(split_view(pane).0)
            .and_then(|looked| looked.lookers.iter().max_by_key(|l| l.used))
            .is_some_and(|last| last.session == session)
    }

    fn publish(&self, pane: String, clip: Clip) {
        let _ = self.copied.send((pane, Arc::new(clip)));
    }
}

/// One session looking at one pane, until it is dropped.
pub struct Looking {
    node: Arc<Node>,
    pane: String,
    id: u64,
}

impl Looking {
    pub fn at(node: &Arc<Node>, pane: &str, session: &str) -> Self {
        let pane = split_view(pane).0.to_string();
        let clipboards = &node.clipboards;
        let id = clipboards.tick();
        let mut panes = clipboards.panes.lock().unwrap();
        let looked = panes.entry(pane.clone()).or_default();
        looked.lookers.push(Looker {
            id,
            session: session.to_string(),
            used: id,
        });
        if looked.follower.is_none() && node.resolve(&pane).is_some() {
            let following = tokio::spawn(claude::follow(Arc::downgrade(node), pane.clone()));
            looked.follower = Some(crate::mesh::AbortOnDrop(following.abort_handle()));
        }
        drop(panes);
        Self {
            node: node.clone(),
            pane,
            id,
        }
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        let mut panes = self.node.clipboards.panes.lock().unwrap();
        if let Some(looked) = panes.get_mut(&self.pane) {
            looked.lookers.retain(|l| l.id != self.id);
            if looked.lookers.is_empty() {
                panes.remove(&self.pane);
            }
        }
    }
}

/// Copies in this node's own panes. Those in a peer's arrive on the pane's relay.
pub struct CopiedFeed {
    node: Arc<Node>,
    native: Option<broadcast::Receiver<Copied>>,
    followed: broadcast::Receiver<Copied>,
}

impl CopiedFeed {
    pub fn subscribe(node: &Arc<Node>) -> Self {
        Self {
            native: node.primary().native.as_ref().map(|n| n.subscribe_copied()),
            followed: node.clipboards.copied.subscribe(),
            node: node.clone(),
        }
    }

    pub async fn recv(&mut self) -> Copied {
        loop {
            let native = async {
                match &mut self.native {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                got = native => match got {
                    Ok((local, clip)) => return (self.node.global_pane(&local), clip),
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => self.native = None,
                },
                got = self.followed.recv() => match got {
                    Ok(copied) => return copied,
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => std::future::pending().await,
                },
            }
        }
    }
}
