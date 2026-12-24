//! What every conversation on this machine said, kept so a search reads megabytes and not the
//! gigabytes of tool output around them. Built the first time somebody searches, kept in the state
//! directory, and dropped from memory once nobody has searched for a while.

use kampr_journal::{JournalAdapter, Registry, Said, said};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Bumped when what is kept of a transcript changes, which reads every one again.
const VERSION: u32 = 1;
/// A transcript being written is not read again sooner than this after the last time.
const AGAIN: Duration = Duration::from_secs(10);
/// How long a search waits for what it found out of date before answering without it.
const PATIENCE: Duration = Duration::from_millis(600);
/// The same where every conversation has been read once: all it could miss is the last few turns of
/// one being written, and on a busy machine there is always one.
const MOVED: Duration = Duration::from_millis(200);
pub(super) const IDLE: Duration = Duration::from_secs(600);
const TITLE: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    nanos: i64,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            mtime: meta.mtime(),
            nanos: meta.mtime_nsec(),
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Talk {
    version: u32,
    pub path: PathBuf,
    pub agent: String,
    stamp: Stamp,
    pub title: String,
    pub cwd: Option<String>,
    pub said: Vec<Said>,
    #[serde(skip)]
    read: Option<Instant>,
}

impl Talk {
    /// When the transcript was last written.
    pub fn written(&self) -> u64 {
        self.stamp.mtime.max(0) as u64
    }

    fn read(
        adapter: &dyn JournalAdapter,
        folder: impl FnOnce() -> Option<String>,
        path: &Path,
    ) -> Option<Self> {
        let stamp = Stamp::of(path)?;
        let turns = adapter.open_path(path.to_path_buf()).poll().ok()?;
        let said: Vec<Said> = turns.iter().filter_map(said).collect();
        let title = folder().or_else(|| {
            said.iter()
                .find(|s| s.role == kampr_journal::Role::User && !s.text.is_empty())
                .and_then(|s| s.text.lines().find(|l| !l.trim().is_empty()))
                .map(|line| line.trim().chars().take(TITLE).collect())
        });
        Some(Self {
            version: VERSION,
            path: path.to_path_buf(),
            agent: adapter.agent().to_string(),
            stamp,
            title: title.unwrap_or_default(),
            cwd: adapter.declared_cwd(path),
            said,
            read: Some(Instant::now()),
        })
    }
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    talks: HashMap<PathBuf, Arc<Talk>>,
    queue: VecDeque<(String, PathBuf)>,
    reading: HashSet<PathBuf>,
    workers: usize,
    used: Option<Instant>,
    dozing: bool,
}

pub(super) struct Index {
    dir: PathBuf,
    inner: Mutex<Inner>,
    moved: Condvar,
}

impl Index {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            inner: Mutex::default(),
            moved: Condvar::new(),
        }
    }

    /// Every conversation as last read, newest first, and how many are not up to date. What is out
    /// of date is read on threads of its own, which outlive the search that started them.
    pub fn talks(self: &Arc<Self>, journals: &Arc<Registry>, stop: &super::Stop) -> (Vec<Arc<Talk>>, usize) {
        let mut found: Vec<(Stamp, String, PathBuf)> = journals
            .adapters()
            .flat_map(|adapter| {
                let agent = adapter.agent().to_string();
                adapter
                    .transcripts()
                    .into_iter()
                    .filter_map(move |path| Some((Stamp::of(&path)?, agent.clone(), path)))
            })
            .collect();
        found.sort_by_key(|(stamp, ..)| std::cmp::Reverse((stamp.mtime, stamp.nanos)));

        let mut inner = self.inner.lock().unwrap();
        inner.used = Some(Instant::now());
        if !inner.loaded {
            inner.talks = self.load();
            inner.loaded = true;
        }
        let there: HashSet<&PathBuf> = found.iter().map(|(.., path)| path).collect();
        inner.talks.retain(|path, _| {
            let kept = there.contains(path);
            if !kept {
                let _ = std::fs::remove_file(self.file(path));
            }
            kept
        });
        inner.queue = found
            .iter()
            .filter(|(stamp, _, path)| {
                !inner.reading.contains(path)
                    && inner.talks.get(path).is_none_or(|talk| {
                        talk.stamp != *stamp && talk.read.is_none_or(|read| read.elapsed() >= AGAIN)
                    })
            })
            .map(|(_, agent, path)| (agent.clone(), path.clone()))
            .collect();
        self.staff(&mut inner, journals);

        let new = found.iter().any(|(.., path)| !inner.talks.contains_key(path));
        let patience = Instant::now() + if new { PATIENCE } else { MOVED }.min(stop.left() / 2);
        while !(inner.queue.is_empty() && inner.reading.is_empty()) && stop.why().is_none() {
            let left = patience.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            inner = self.moved.wait_timeout(inner, left).unwrap().0;
        }
        let unread = inner.queue.len() + inner.reading.len();
        let talks = found
            .iter()
            .filter_map(|(.., path)| inner.talks.get(path).cloned())
            .collect();
        (talks, unread)
    }

    /// A quarter of the machine at most, so a first search does not take it from the agents on it.
    fn staff(self: &Arc<Self>, inner: &mut MutexGuard<'_, Inner>, journals: &Arc<Registry>) {
        let most = std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).clamp(1, 4));
        while inner.workers < most.min(inner.queue.len() + inner.reading.len()) {
            inner.workers += 1;
            let (index, journals) = (self.clone(), journals.clone());
            std::thread::spawn(move || index.work(&journals));
        }
    }

    fn work(&self, journals: &Registry) {
        loop {
            let (agent, path) = {
                let mut inner = self.inner.lock().unwrap();
                match inner.queue.pop_front() {
                    Some(job) => {
                        inner.reading.insert(job.1.clone());
                        job
                    }
                    None => {
                        inner.workers -= 1;
                        self.moved.notify_all();
                        return;
                    }
                }
            };
            // A transcript a parser cannot take is one conversation not found, not a worker gone.
            let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let adapter = journals.get(&agent)?;
                let title = || {
                    let titles = journals.folder(Some(&agent)).titles(&path, None);
                    titles.resolve().map(|title| title.text)
                };
                Talk::read(adapter.as_ref(), title, &path)
            }));
            let talk = read.ok().flatten().map(Arc::new);
            if let Some(talk) = &talk
                && let Err(e) = self.save(talk)
            {
                tracing::debug!(error = %e, "what a conversation said is not kept on disk");
            }
            let mut inner = self.inner.lock().unwrap();
            inner.reading.remove(&path);
            if let Some(talk) = talk {
                inner.talks.insert(path, talk);
            }
            self.moved.notify_all();
        }
    }

    /// Lets go of the text once nobody has searched for [`IDLE`]; the next search reads it back.
    pub fn doze(self: &Arc<Self>) {
        if std::mem::replace(&mut self.inner.lock().unwrap().dozing, true) {
            return;
        }
        let index = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE).await;
                let Some(index) = index.upgrade() else { return };
                let mut inner = index.inner.lock().unwrap();
                if inner.workers == 0 && inner.used.is_none_or(|used| used.elapsed() >= IDLE) {
                    *inner = Inner::default();
                    return;
                }
            }
        });
    }

    fn file(&self, transcript: &Path) -> PathBuf {
        let digest = Sha256::digest(transcript.as_os_str().as_encoded_bytes());
        let name: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(name + ".json")
    }

    fn save(&self, talk: &Talk) -> std::io::Result<()> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let (file, partial) = (
            self.file(&talk.path),
            self.file(&talk.path).with_extension("part"),
        );
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&partial)?;
        out.write_all(&serde_json::to_vec(talk)?)?;
        std::fs::rename(partial, file)
    }

    fn load(&self) -> HashMap<PathBuf, Arc<Talk>> {
        std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let talk: Option<Talk> = std::fs::read(entry.path())
                    .ok()
                    .and_then(|raw| serde_json::from_slice(&raw).ok())
                    .filter(|talk: &Talk| talk.version == VERSION);
                if talk.is_none() {
                    let _ = std::fs::remove_file(entry.path());
                }
                talk.map(|talk| (talk.path.clone(), Arc::new(talk)))
            })
            .collect()
    }
}
