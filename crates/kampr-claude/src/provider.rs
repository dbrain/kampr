use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use async_trait::async_trait;
use kampr_core::provider::{AgentStatus, Input, PaneInfo, PaneStream, Provider, RawScrollback};
use kampr_keep::{Mode, SessionDir};
use tokio::sync::watch;

use crate::conversation::activity::Asked;
use crate::follow;

pub const PREFIX: &str = "c:";
pub const AGENT: &str = "claude";

pub fn pane_id(session: &str) -> String {
    format!("{PREFIX}{session}")
}

pub fn session_of(local: &str) -> Option<&str> {
    local.strip_prefix(PREFIX).filter(|s| !s.is_empty())
}

/// What a headless Claude pane is: a keeper session with no terminal. The source and the provider
/// share it, so a create the source makes is a pane the herd lists, and the topology bump is what
/// tells the herd to look again.
pub struct Herd {
    root: PathBuf,
    shared: Arc<Shared>,
}

pub(crate) struct Shared {
    topology: watch::Sender<u64>,
    sessions: Mutex<HashMap<String, Doing>>,
}

/// What a session is in the middle of, as its log last said.
#[derive(Default, Clone, PartialEq)]
pub(crate) struct Doing {
    pub status: AgentStatus,
    pub asked: Option<Asked>,
}

impl Shared {
    /// False once the session is no longer one of the herd's.
    pub fn doing(&self, id: &str, doing: Doing) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(held) = sessions.get_mut(id) else {
            return false;
        };
        if *held != doing {
            *held = doing;
            drop(sessions);
            self.topology.send_modify(|n| *n += 1);
        }
        true
    }
}

impl Herd {
    /// The herd of a node that starts with sessions already running: every live pipe-mode keeper
    /// session under `root` is a headless Claude, since nothing else is started in pipe mode.
    /// The keeper outlives the node, so the panes must too.
    pub fn at(root: &Path) -> (Self, watch::Receiver<u64>) {
        let (topology, rx) = watch::channel(0);
        let running: Vec<String> = kampr_keep::list(root)
            .unwrap_or_default()
            .into_iter()
            .filter(SessionDir::alive)
            .filter(|s| s.spec().is_ok_and(|spec| spec.mode == Mode::Pipe))
            .map(|s| s.id().to_string())
            .collect();
        let herd = Self {
            root: root.to_path_buf(),
            shared: Arc::new(Shared {
                topology,
                sessions: Mutex::default(),
            }),
        };
        for id in &running {
            herd.follow(id);
        }
        (herd, rx)
    }

    fn follow(&self, id: &str) {
        self.shared
            .sessions
            .lock()
            .unwrap()
            .insert(id.to_string(), Doing::default());
        follow::spawn(&self.shared, self.root.join(id), id);
    }

    pub fn add(&self, id: &str) {
        self.follow(id);
        self.shared.topology.send_modify(|n| *n += 1);
    }

    pub fn remove(&self, id: &str) {
        self.shared.sessions.lock().unwrap().remove(id);
        self.shared.topology.send_modify(|n| *n += 1);
    }

    pub(crate) fn changed(&self) {
        self.shared.topology.send_modify(|n| *n += 1);
    }

    pub fn sessions(&self) -> Vec<String> {
        self.shared.sessions.lock().unwrap().keys().cloned().collect()
    }

    fn doings(&self) -> HashMap<String, Doing> {
        self.shared.sessions.lock().unwrap().clone()
    }

    /// The question a session is waiting on, whether or not anybody has it open.
    pub fn asked(&self, id: &str) -> Option<Asked> {
        self.shared.sessions.lock().unwrap().get(id)?.asked.clone()
    }
}

/// The headless Claude keeper sessions as panes of this node's herd. They have no terminal:
/// nothing streams them, and the node serves their conversation itself.
pub struct ClaudeProvider {
    herd: Arc<Herd>,
    root: PathBuf,
}

impl ClaudeProvider {
    pub fn new(herd: Arc<Herd>, root: PathBuf) -> Self {
        Self { herd, root }
    }

    fn spec_of(&self, id: &str) -> Option<kampr_keep::Spec> {
        serde_json::from_str(&std::fs::read_to_string(self.root.join(id).join("spec.json")).ok()?).ok()
    }
}

#[async_trait]
impl Provider for ClaudeProvider {
    async fn list_panes(&self) -> Result<Vec<PaneInfo>> {
        Ok(self
            .herd
            .doings()
            .into_iter()
            .map(|(id, doing)| {
                let spec = self.spec_of(&id);
                PaneInfo {
                    pane_id: pane_id(&id),
                    created_unix: spec.as_ref().map(|s| s.created_unix as i64),
                    cwd: spec.and_then(|s| s.cwd),
                    label: None,
                    agent: Some(AGENT.into()),
                    agent_status: doing.status,
                    cols: None,
                    rows: 0,
                    ..PaneInfo::default()
                }
            })
            .collect())
    }

    async fn watch_pane(&self, pane_id: &str) -> Result<PaneStream> {
        bail!("{pane_id} is a headless Claude session and has no terminal to stream")
    }

    async fn write_pane(&self, _pane_id: &str, _input: Input) -> Result<()> {
        bail!("a headless Claude pane is served by its conversation, not a terminal")
    }

    async fn read_scrollback(&self, _pane_id: &str) -> Result<Option<RawScrollback>> {
        Ok(None)
    }

    fn topology(&self) -> watch::Receiver<u64> {
        self.herd.shared.topology.subscribe()
    }

    fn owns(&self, pane_id: &str) -> bool {
        pane_id.starts_with(PREFIX)
    }
}
