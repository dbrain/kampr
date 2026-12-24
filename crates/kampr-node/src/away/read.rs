//! The turns a pane's agent took, from wherever its harness keeps them.

use crate::convo;
use crate::sessions::{MuffitLink, SessionNode};
use crate::state::Node;
use kampr_core::wire::PaneEntry;
use kampr_journal::claude::ClaudeParser;
use kampr_journal::digest::{Digest, digest};
use kampr_journal::{FileJournal, Journal, Registry as Journals, Turn};
use kampr_muffit::mapper::{self, Workers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const PAGE: u32 = 200;
/// Pages of a muffit transcript read back for one digest.
const PAGES: usize = 20;
const REMEMBERED: usize = 128;

pub(super) enum Kept {
    Terminal {
        journals: Arc<Journals>,
        state_dir: PathBuf,
        handle: convo::Handle,
    },
    Claude(PathBuf),
    Muffit(MuffitLink),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Told {
    pub digest: Option<Digest>,
    /// What the transcript last said went wrong and has not said is over.
    pub trouble: Option<String>,
}

/// By transcript: a large one takes seconds to parse, and most have not grown since the last look.
#[derive(Clone, Default)]
pub(super) struct Remembered(Arc<Mutex<HashMap<PathBuf, Look>>>);

struct Look {
    length: u64,
    since: i64,
    told: Told,
}

impl Remembered {
    fn get(&self, path: &Path, length: u64, since: i64) -> Option<Told> {
        let kept = self.0.lock().unwrap();
        let look = kept.get(path)?;
        ((look.length, look.since) == (length, since)).then(|| look.told.clone())
    }

    fn keep(&self, path: PathBuf, length: u64, since: i64, told: &Told) {
        let mut kept = self.0.lock().unwrap();
        if kept.len() >= REMEMBERED {
            kept.clear();
        }
        let told = told.clone();
        kept.insert(path, Look { length, since, told });
    }
}

impl Kept {
    pub fn of(node: &Node, session: &SessionNode, pane: &PaneEntry, local: &str) -> Option<Self> {
        if let Some(claude) = &session.claude
            && kampr_claude::provider::session_of(local).is_some()
        {
            return claude.transcript(local).map(Self::Claude);
        }
        if let Some(link) = session.muffit_link(local) {
            return Some(Self::Muffit(link));
        }
        let journals = node.journals();
        let handle = convo::Handle::of(pane, convo::identity(&journals, session, local));
        Some(Self::Terminal {
            journals,
            state_dir: node.state_dir.clone(),
            handle,
        })
    }

    pub async fn told(self, remembered: &Remembered, since: i64) -> Told {
        if let Self::Muffit(link) = &self {
            return Told {
                digest: digest(&muffit(link, Some(since)).await, since),
                trouble: None,
            };
        }
        let remembered = remembered.clone();
        let read = move || {
            let path = self.path()?;
            let meta = path.metadata().ok()?;
            let written = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            if (written.as_secs() as i64) < since {
                return None;
            }
            if let Some(told) = remembered.get(&path, meta.len(), since) {
                return Some(told);
            }
            let (turns, trouble) = self.parsed()?;
            let told = Told {
                digest: digest(&turns, since),
                trouble,
            };
            remembered.keep(path, meta.len(), since, &told);
            Some(told)
        };
        let told = tokio::task::spawn_blocking(read).await;
        told.ok().flatten().unwrap_or_default()
    }

    pub async fn turns(self) -> Vec<Turn> {
        if let Self::Muffit(link) = &self {
            return muffit(link, None).await;
        }
        let read = tokio::task::spawn_blocking(move || self.parsed()).await;
        read.ok().flatten().unwrap_or_default().0
    }

    fn path(&self) -> Option<PathBuf> {
        match self {
            Self::Terminal { journals, handle, .. } => convo::located(journals, handle),
            Self::Claude(path) => Some(path.clone()),
            Self::Muffit(_) => None,
        }
    }

    fn parsed(&self) -> Option<(Vec<Turn>, Option<String>)> {
        let mut journal: Box<dyn Journal> = match self {
            Self::Terminal {
                journals,
                state_dir,
                handle,
            } => convo::resolve(journals, state_dir, handle)?,
            Self::Claude(path) => Box::new(FileJournal::new(
                path.clone(),
                Box::new(ClaudeParser::default()),
                None,
            )),
            Self::Muffit(_) => return None,
        };
        journal.poll().ok()?;
        let mut trouble = None;
        convo::apply_news(&mut trouble, journal.take_trouble());
        Some((
            journal.page_before(None, usize::MAX).turns,
            trouble.map(|t| t.text),
        ))
    }
}

/// Back to the first page that opens before `since`, or as far as `PAGES` go.
async fn muffit(link: &MuffitLink, since: Option<i64>) -> Vec<Turn> {
    let mut entries = Vec::new();
    let mut before = None;
    for _ in 0..PAGES {
        let page = link.provider.client();
        let Ok(page) = page.transcript(&link.session, before, None, PAGE).await else {
            break;
        };
        before = page.transcript.first().map(|e| e.seq);
        let opened = page.transcript.iter().find_map(|e| e.time_unix_ms);
        entries.splice(0..0, page.transcript);
        let covered = since
            .zip(opened)
            .is_some_and(|(since, opened)| (opened / 1000) as i64 <= since);
        if covered || !page.has_older || before.is_none() {
            break;
        }
    }
    mapper::turns(&entries, &Workers::default())
}
