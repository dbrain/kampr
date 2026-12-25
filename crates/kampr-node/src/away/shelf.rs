//! What each agent did, kept cut down as it stops working and over a restart, so that being asked
//! opens no transcript (docs/35 §2).

use kampr_journal::digest::Trace;
use kampr_journal::{Journal, Trouble};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::warn;

/// How far back a window may open and still be told from here.
pub(super) const AGE: i64 = 30 * 24 * 3600;
/// Steps kept of one transcript: a second in which something was said or done is one.
const STEPS: usize = 20_000;
const FILES: usize = 256;
const HELD: usize = 128;
/// A transcript read by another build may have been read differently.
const BUILD: &str = env!("CARGO_PKG_VERSION");

/// How a source stood when it was read: a transcript's length and time, or a muffit session's newest entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Mark {
    pub length: u64,
    pub written: u64,
}

impl Mark {
    pub fn of(path: &Path) -> Option<Self> {
        let meta = path.metadata().ok()?;
        let written = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            length: meta.len(),
            written: written.as_nanos() as u64,
        })
    }

    pub fn seconds(&self) -> i64 {
        (self.written / 1_000_000_000) as i64
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Entry {
    pub mark: Mark,
    pub trace: Trace,
    /// What the transcript last said went wrong and has not said is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    build: String,
    source: PathBuf,
    #[serde(flatten)]
    kept: Entry,
}

/// A transcript held open while its agent works, so that what it adds is all that is read.
pub(super) struct Reader {
    pub journal: Box<dyn Journal>,
    pub trouble: Option<Trouble>,
}

#[derive(Default)]
pub(super) struct Slot {
    looked: bool,
    kept: Option<Arc<Entry>>,
    stored: bool,
    /// Held while the agent works.
    pub reader: Option<Reader>,
}

/// By transcript. A slot is locked for as long as it is being read, so whoever asks meanwhile waits
/// for that reading and does not make another.
#[derive(Default)]
pub(super) struct Shelf {
    slots: Mutex<HashMap<PathBuf, Arc<Mutex<Slot>>>>,
}

impl Shelf {
    pub fn slot(&self, source: &Path) -> Arc<Mutex<Slot>> {
        let mut slots = self.slots.lock().unwrap();
        if slots.len() >= HELD && !slots.contains_key(source) {
            slots.retain(|_, slot| Arc::strong_count(slot) > 1);
        }
        slots.entry(source.to_path_buf()).or_default().clone()
    }
}

impl Slot {
    /// What is kept of `source`, where it still stands as it was read.
    pub fn standing(&mut self, dir: &Path, source: &Path, mark: Mark) -> Option<Arc<Entry>> {
        if !std::mem::replace(&mut self.looked, true) {
            self.kept = load(dir, source).map(Arc::new);
            self.stored = true;
        }
        self.kept.clone().filter(|kept| kept.mark == mark)
    }

    pub fn keep(&mut self, mut entry: Entry) -> Arc<Entry> {
        entry.trace.prune(kampr_auth::now() - AGE, STEPS);
        let entry = Arc::new(entry);
        (self.looked, self.stored) = (true, false);
        self.kept = Some(entry.clone());
        entry
    }

    /// Its agent has stopped: lets go of the transcript and writes down what it came to.
    pub fn rest(&mut self, dir: &Path, source: &Path) {
        self.reader = None;
        let Some(entry) = self.kept.as_ref().filter(|_| !self.stored) else {
            return;
        };
        if let Err(error) = save(dir, source, entry) {
            warn!(%error, dir = %dir.display(), "could not keep what an agent did");
        }
        self.stored = true;
    }
}

fn file(dir: &Path, source: &Path) -> PathBuf {
    let name = Sha256::digest(source.as_os_str().as_encoded_bytes());
    let name: String = name[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    dir.join(name).with_extension("json")
}

fn load(dir: &Path, source: &Path) -> Option<Entry> {
    let stored: Stored = serde_json::from_slice(&std::fs::read(file(dir, source)).ok()?).ok()?;
    (stored.build == BUILD && stored.source == source).then_some(stored.kept)
}

/// It says what somebody asked for, so it is this user's to read, as the transcript is.
fn save(dir: &Path, source: &Path, kept: &Entry) -> std::io::Result<()> {
    #[derive(Serialize)]
    struct Storing<'a> {
        build: &'a str,
        source: &'a Path,
        #[serde(flatten)]
        kept: &'a Entry,
    }
    let bytes = serde_json::to_vec(&Storing {
        build: BUILD,
        source,
        kept,
    })?;
    std::fs::create_dir_all(dir)?;
    let path = file(dir, source);
    let tmp = path.with_extension("tmp");
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?
        .write_all(&bytes)?;
    std::fs::rename(&tmp, &path)
}

/// Leaves the newest `FILES` that are not older than a window may be.
pub(super) fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    kept.sort_by_key(|(written, _)| std::cmp::Reverse(*written));
    let oldest = SystemTime::now() - Duration::from_secs(AGE as u64);
    for (index, (written, path)) in kept.iter().enumerate() {
        if index >= FILES || *written < oldest {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(length: u64) -> Entry {
        Entry {
            mark: Mark { length, written: 0 },
            trace: Trace::default(),
            trouble: Some("Rate limited".into()),
        }
    }

    #[test]
    fn what_was_kept_is_read_back_and_only_for_the_source_as_it_stood() {
        let dir = tempfile::tempdir().unwrap();
        let source = Path::new("/w/a.jsonl");
        let mut slot = Slot::default();
        slot.keep(entry(7));
        slot.rest(dir.path(), source);
        let read = |source: &Path, length| {
            let mark = Mark { length, written: 0 };
            Slot::default().standing(dir.path(), source, mark)
        };
        assert_eq!(read(source, 7).unwrap().trouble.as_deref(), Some("Rate limited"));
        assert!(read(source, 8).is_none());
        assert!(read(Path::new("/w/b.jsonl"), 7).is_none());
        let other = std::fs::read_to_string(file(dir.path(), source)).unwrap();
        std::fs::write(file(dir.path(), source), other.replace(BUILD, "0.0.0")).unwrap();
        assert!(read(source, 7).is_none(), "another build's");
    }

    #[test]
    fn a_sweep_leaves_the_newest_and_nothing_too_old_to_be_asked_about() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..FILES + 3 {
            let path = dir.path().join(format!("{index}.json"));
            std::fs::write(&path, "{}").unwrap();
            let age = match index {
                0 => AGE as u64 + 60,
                _ => index as u64,
            };
            let written = SystemTime::now() - Duration::from_secs(age);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(written).unwrap();
        }
        sweep(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), FILES);
        assert!(!dir.path().join("0.json").exists());
        assert!(dir.path().join("1.json").exists());
    }
}
