//! The turns a pane's agent took, from wherever its harness keeps them.

use super::shelf::{AGE, Entry, Mark, Reader, Shelf};
use crate::convo;
use crate::sessions::{MuffitLink, SessionNode};
use crate::state::Node;
use kampr_core::wire::PaneEntry;
use kampr_journal::claude::ClaudeParser;
use kampr_journal::digest::{Digest, Trace, digest};
use kampr_journal::{FileJournal, Journal, Registry as Journals, Turn};
use kampr_muffit::mapper::{self, Workers};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PAGE: u32 = 200;
/// Pages of a muffit transcript read back for one digest.
const PAGES: usize = 20;

/// Where what an agent said and did is kept.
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

    /// `working` keeps the transcript open, so that the next look reads only what was added.
    pub async fn told(self, shelf: &Arc<Shelf>, dir: &Path, since: i64, working: bool) -> Told {
        if let Self::Muffit(link) = &self {
            let kept = match working || since < kampr_auth::now() - AGE {
                true => None,
                false => muffit_entry(link, shelf, dir).await,
            };
            let digest = match kept {
                Some(entry) => entry.trace.since(since),
                None => digest(&muffit(link, Some(since)).await, since),
            };
            return Told {
                digest,
                trouble: None,
            };
        }
        let (shelf, dir) = (shelf.clone(), dir.to_path_buf());
        let read = move || {
            let path = self.path()?;
            if Mark::of(&path)?.seconds() < since {
                return None;
            }
            let entry = self.entry(&shelf, &dir, &path, working)?;
            if entry.trace.covers(since) {
                return Some(Told {
                    digest: entry.trace.since(since),
                    trouble: entry.trouble.clone(),
                });
            }
            let mut reader = self.open()?;
            Some(Told {
                digest: digest(&reader.turns()?, since),
                trouble: entry.trouble.clone(),
            })
        };
        let told = tokio::task::spawn_blocking(read).await;
        told.ok().flatten().unwrap_or_default()
    }

    /// Ahead of anybody asking.
    pub async fn prepare(self, shelf: &Arc<Shelf>, dir: &Path, working: bool) {
        if let Self::Muffit(link) = &self {
            if !working {
                muffit_entry(link, shelf, dir).await;
            }
            return;
        }
        let (shelf, dir) = (shelf.clone(), dir.to_path_buf());
        let read = move || {
            let path = self.path()?;
            self.entry(&shelf, &dir, &path, working)
        };
        let _ = tokio::task::spawn_blocking(read).await;
    }

    fn entry(&self, shelf: &Shelf, dir: &Path, path: &Path, working: bool) -> Option<Arc<Entry>> {
        let slot = shelf.slot(path);
        let mut slot = slot.lock().unwrap();
        // Taken before the read, so a line that lands during it makes the next look read again.
        let mark = Mark::of(path)?;
        if let Some(entry) = slot.standing(dir, path, mark)
            && (!working || slot.reader.is_some())
        {
            if !working {
                slot.rest(dir, path);
            }
            return Some(entry);
        }
        let mut reader = match slot.reader.take() {
            Some(reader) => reader,
            None => self.open()?,
        };
        let entry = Entry {
            mark,
            trace: Trace::of(&reader.turns()?),
            trouble: reader.trouble.as_ref().map(|t| t.text.clone()),
        };
        let entry = slot.keep(entry);
        match working {
            true => slot.reader = Some(reader),
            false => slot.rest(dir, path),
        }
        Some(entry)
    }

    pub async fn turns(self) -> Vec<Turn> {
        if let Self::Muffit(link) = &self {
            return muffit(link, None).await;
        }
        let read = tokio::task::spawn_blocking(move || self.open()?.turns()).await;
        read.ok().flatten().unwrap_or_default()
    }

    fn path(&self) -> Option<PathBuf> {
        match self {
            Self::Terminal { journals, handle, .. } => convo::located(journals, handle),
            Self::Claude(path) => Some(path.clone()),
            Self::Muffit(_) => None,
        }
    }

    fn open(&self) -> Option<Reader> {
        let journal: Box<dyn Journal> = match self {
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
        Some(Reader {
            journal,
            trouble: None,
        })
    }
}

impl Reader {
    fn turns(&mut self) -> Option<Vec<Turn>> {
        self.journal.poll().ok()?;
        convo::apply_news(&mut self.trouble, self.journal.take_trouble());
        Some(self.journal.page_before(None, usize::MAX).turns)
    }
}

/// A session at rest by its newest entry, which is one short request where its pages are many.
async fn muffit_entry(link: &MuffitLink, shelf: &Shelf, dir: &Path) -> Option<Arc<Entry>> {
    let client = link.provider.client();
    let page = client.transcript(&link.session, None, None, 1).await.ok()?;
    let mark = Mark {
        length: page.transcript.last()?.seq,
        written: 0,
    };
    let source = Path::new("muffit").join(&link.session);
    let slot = shelf.slot(&source);
    if let Some(entry) = slot.lock().unwrap().standing(dir, &source, mark) {
        return Some(entry);
    }
    let turns = muffit(link, Some(kampr_auth::now() - AGE)).await;
    let entry = Entry {
        mark,
        trace: Trace::of(&turns),
        trouble: None,
    };
    let mut slot = slot.lock().unwrap();
    let entry = slot.keep(entry);
    slot.rest(dir, &source);
    Some(entry)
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
