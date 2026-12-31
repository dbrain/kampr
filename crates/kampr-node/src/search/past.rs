//! A conversation no pane is on, opened from its transcript: read, searched and paged like any
//! other, and never written to. Its pane id names the transcript, so a hub routes it to the machine
//! that has it.

use kampr_core::conversation::{
    Abilities, Command, Conversation, Emit, Ending, NewSession, Refusal, Source, Stored, Update,
};
use kampr_journal::carried::piece;
use kampr_journal::{Journal, Registry, SubRef};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

pub const PREFIX: &str = "past:";

const PAGE: usize = 40;
const SUB_PAGE: usize = 200;
/// A transcript found by search may still be being written, by a harness in no pane.
const FOLLOW: Duration = Duration::from_secs(2);

/// The pane id this node serves `transcript` under.
pub(super) fn local_id(journals: &Registry, agent: &str, transcript: &Path) -> Option<String> {
    let root = journals.get(agent)?.root();
    Some(format!(
        "{PREFIX}{}",
        SubRef::new(agent, root, transcript).encode()
    ))
}

/// The transcript a pane id names, when it is one of the conversations this node lists.
fn transcript(journals: &Registry, local: &str) -> Option<(String, PathBuf)> {
    let named = SubRef::decode(local.strip_prefix(PREFIX)?).ok()?;
    let adapter = journals.get(&named.agent)?;
    let path = adapter.root().contain(&named.path).ok()?;
    adapter
        .transcripts()
        .contains(&path)
        .then_some((named.agent, path))
}

pub(crate) fn is_past(local: &str) -> bool {
    local.starts_with(PREFIX)
}

pub(crate) struct PastSource {
    pub journals: Arc<Registry>,
}

#[async_trait::async_trait]
impl Source for PastSource {
    fn kind(&self) -> &'static str {
        "past"
    }

    async fn open(&self, pane: &str) -> Result<Box<dyn Conversation>, Refusal> {
        let (agent, path) = transcript(&self.journals, pane)
            .ok_or_else(|| Refusal::new("this conversation is no longer on this machine"))?;
        Ok(Box::new(Past {
            journals: self.journals.clone(),
            agent,
            path,
        }))
    }

    async fn create(&self, _new: NewSession) -> Result<String, Refusal> {
        Err(read_only())
    }

    async fn resumable(&self, _cwd: Option<&Path>) -> Vec<Stored> {
        Vec::new()
    }

    async fn end(&self, _pane: &str, _how: Ending) -> Result<(), Refusal> {
        Err(read_only())
    }
}

fn read_only() -> Refusal {
    Refusal::new("a past conversation is only read")
}

struct Past {
    journals: Arc<Registry>,
    agent: String,
    path: PathBuf,
}

type Open = Arc<Mutex<Box<dyn Journal>>>;

#[async_trait::async_trait]
impl Conversation for Past {
    async fn run(self: Box<Self>, mut commands: mpsc::Receiver<Command>, mut emit: Emit) {
        let Some(adapter) = self.journals.get(&self.agent) else {
            return;
        };
        let journal: Open = Arc::new(Mutex::new(adapter.open_path(self.path.clone())));
        if let Err(e) = polled(&journal).await {
            emit(Update::Failed(format!("the conversation could not be read: {e}")));
            return;
        }
        let first = journal.lock().unwrap().page_before(None, PAGE);
        let (journals, agent, path) = (self.journals.clone(), self.agent.clone(), self.path.clone());
        let facets = tokio::task::spawn_blocking(move || journals.folder(Some(&agent)).facets(&path, None))
            .await
            .unwrap_or_default();
        let opened = emit(Update::Abilities(Abilities::default()))
            && emit(Update::Page(first))
            && emit(Update::Facets(facets))
            && emit(Update::Standing);
        if !opened {
            return;
        }
        let mut look = tokio::time::interval(FOLLOW);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let going = tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.answer(&journal, command, &mut emit),
                    None => return,
                },
                _ = look.tick() => match polled(&journal).await {
                    Ok(turns) if !turns.is_empty() => emit(Update::Turns(turns)),
                    _ => true,
                },
            };
            if !going {
                return;
            }
        }
    }
}

impl Past {
    fn answer(&self, journal: &Open, command: Command, emit: &mut Emit) -> bool {
        match command {
            Command::Older { before } => {
                let page = journal.lock().unwrap().page_before(before.as_deref(), PAGE);
                emit(Update::Older(page))
            }
            Command::Find { query, cap } => {
                let found = journal.lock().unwrap().search(&query, cap);
                emit(Update::Found { query, found })
            }
            Command::Sub { id, before } => match self.sub(&id, before.as_deref()) {
                Some(page) => emit(Update::SubPage { id, page }),
                None => emit(Update::Missing("that conversation is not here".into())),
            },
            Command::Whole(slot) => {
                let turn = match &slot.sub {
                    None => journal.lock().unwrap().turn(&slot.turn),
                    Some(sub) => self.open_sub(sub).and_then(|sub| sub.turn(&slot.turn)),
                };
                let part = turn.and_then(|turn| piece(&turn, slot.block, slot.at));
                emit(Update::Whole(slot, part))
            }
            Command::Unfollow { .. } | Command::Refresh(_) => true,
            _ => emit(Update::Missing(read_only().message)),
        }
    }

    fn sub(&self, id: &str, before: Option<&str>) -> Option<kampr_journal::Page> {
        Some(self.open_sub(id)?.page_before(before, SUB_PAGE))
    }

    fn open_sub(&self, id: &str) -> Option<Box<dyn Journal>> {
        let mut sub = self.journals.open_sub(id, &self.path).ok()?;
        sub.poll().ok()?;
        Some(sub)
    }
}

async fn polled(journal: &Open) -> Result<Vec<kampr_journal::Turn>, String> {
    let journal = journal.clone();
    tokio::task::spawn_blocking(move || journal.lock().unwrap().poll().map_err(|e| e.to_string()))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}
