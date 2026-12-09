//! Ended Kampr sessions kept on disk (docs/30 §1): a copy of what replaying one needs, beside a
//! `record.json` that says what it was, under the id its pane had while it was live.

use kampr_keep::{Exit, SessionDir, Spec};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const RECORD: &str = "record.json";
pub const FLEET_PREFIX: &str = "fleet:";
/// Live state of the session it was copied from, which means nothing once it has ended: a keeper's
/// pid could be anybody's by the time the copy is read.
const LEFT_BEHIND: &[&str] = &[
    kampr_keep::KEEPER,
    kampr_keep::HOSTS,
    kampr_keep::CTL,
    "hosts.lock",
];

/// The tags a pane carried, by its local id, as the node keeps them.
pub type TagsOf = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordExit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub session: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cohort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<String>,
    /// The session label of the agent socket that started a fleet run (docs/28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    /// The Docker container a shell into one was in (docs/19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub started_unix: u64,
    pub ended_unix: u64,
    #[serde(default)]
    pub exit: RecordExit,
    #[serde(default)]
    pub bytes: u64,
}

impl Record {
    fn of(session: &SessionDir, spec: &Spec, exit: Option<&Exit>, tags: Vec<String>) -> Self {
        let id = local_id(session.id(), spec);
        Self {
            kind: if spec.cohort.is_some() { "fleet" } else { "native" }.into(),
            id,
            session: session.id().to_string(),
            label: spec.label.clone().filter(|_| spec.cohort.is_none()),
            command: command_of(spec),
            cwd: spec.cwd.clone(),
            cohort: spec.cohort.clone(),
            grant: spec.grant.clone(),
            agent_label: spec.agent_label.clone(),
            container: spec.container.clone(),
            tags,
            started_unix: spec.created_unix,
            ended_unix: exit.map_or_else(now_unix, |e| e.at_unix),
            exit: RecordExit {
                code: exit.and_then(|e| e.code),
                signal: exit.and_then(|e| e.signal),
            },
            bytes: session.log_end().unwrap_or(0),
        }
    }

    pub fn is_fleet(&self) -> bool {
        self.cohort.is_some()
    }
}

/// The pane id the session had: a fleet run's is the upper-case ULID it has on the wire.
pub fn local_id(session: &str, spec: &Spec) -> String {
    match spec.cohort {
        Some(_) => format!("{FLEET_PREFIX}{}", session.to_ascii_uppercase()),
        None => format!("{}{session}", crate::PREFIX),
    }
}

/// What a person would call it: the line a shell was handed, or the argv.
fn command_of(spec: &Spec) -> String {
    if spec.cohort.is_some()
        && let Some(label) = &spec.label
    {
        return label.clone();
    }
    match spec.argv.as_slice() {
        [_, flag, line, ..] if flag == "-lc" || flag == "-c" => line.clone(),
        argv => argv.join(" "),
    }
}

pub struct Archive {
    dir: PathBuf,
    max_bytes: u64,
    max_age: Duration,
    tags: Option<TagsOf>,
    sessions: Mutex<HashSet<String>>,
    /// A session's end is seen by the watcher and by the sweep at start, and both copy it.
    copying: Mutex<()>,
}

impl Archive {
    /// Pruned as it opens, which is every node start.
    pub fn open(
        dir: PathBuf,
        max_bytes: u64,
        max_age: Duration,
        tags: Option<TagsOf>,
    ) -> io::Result<Arc<Self>> {
        kampr_keep::make_private_dir(&dir)?;
        for entry in fs::read_dir(&dir)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let archive = Arc::new(Self {
            sessions: Mutex::new(listed(&dir).into_iter().map(|(_, r)| r.session).collect()),
            dir,
            max_bytes,
            max_age,
            tags,
            copying: Mutex::new(()),
        });
        archive.prune();
        Ok(archive)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A copy and not a rename: the session root is tmpfs and the archive is on disk. Copied under
    /// a dot name and renamed into place, so nothing reads one half-written.
    pub fn keep(&self, session: &SessionDir) -> io::Result<()> {
        let _copying = self.copying.lock().unwrap();
        let spec = session.spec()?;
        let exit = session.exit();
        let tags = self
            .tags
            .as_ref()
            .map(|tags| tags(&local_id(session.id(), &spec)))
            .unwrap_or_default();
        let record = Record::of(session, &spec, exit.as_ref(), tags);
        let staged = self.dir.join(format!(".{}", session.id()));
        let _ = fs::remove_dir_all(&staged);
        copy_tree(session.path(), &staged)?;
        let exit = exit.unwrap_or(Exit {
            code: None,
            signal: None,
            status_lost: true,
            at_unix: record.ended_unix,
            error: None,
        });
        fs::write(staged.join(kampr_keep::EXIT), serde_json::to_vec(&exit)?)?;
        fs::write(staged.join(RECORD), serde_json::to_vec(&record)?)?;
        let target = self.dir.join(session.id());
        let _ = fs::remove_dir_all(&target);
        fs::rename(&staged, &target)?;
        self.sessions.lock().unwrap().insert(session.id().to_string());
        self.prune();
        Ok(())
    }

    pub fn has(&self, session: &str) -> bool {
        self.sessions.lock().unwrap().contains(session)
    }

    /// Newest first.
    pub fn records(&self) -> Vec<Record> {
        listed(&self.dir).into_iter().map(|(_, r)| r).collect()
    }

    pub fn retag(&self, session: &str, tags: &[String]) -> io::Result<()> {
        let path = self.dir.join(session).join(RECORD);
        let mut record: Record = serde_json::from_slice(&fs::read(&path)?)?;
        record.tags = tags.to_vec();
        let staged = path.with_extension("json.tmp");
        fs::write(&staged, serde_json::to_vec(&record)?)?;
        fs::rename(staged, path)
    }

    /// Oldest first, until what is left is under the size and nothing is past the age.
    pub fn prune(&self) {
        let mut kept = listed(&self.dir);
        kept.reverse();
        let mut sizes: Vec<u64> = kept.iter().map(|(path, _)| size_of(path)).collect();
        let mut total: u64 = sizes.iter().sum();
        let oldest = now_unix().saturating_sub(self.max_age.as_secs());
        while let Some((path, record)) = kept.first() {
            if total <= self.max_bytes && record.ended_unix >= oldest {
                break;
            }
            if let Err(e) = fs::remove_dir_all(path) {
                tracing::warn!(path = %path.display(), error = %e, "cannot prune the session history");
            }
            self.sessions.lock().unwrap().remove(&record.session);
            total -= sizes.remove(0);
            kept.remove(0);
        }
    }
}

fn listed(dir: &Path) -> Vec<(PathBuf, Record)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, Record)> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let record = serde_json::from_slice(&fs::read(e.path().join(RECORD)).ok()?).ok()?;
            Some((e.path(), record))
        })
        .collect();
    found.sort_by(|(_, a), (_, b)| (b.ended_unix, &b.session).cmp(&(a.ended_unix, &a.session)));
    found
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)?.flatten() {
        let name = entry.file_name();
        if LEFT_BEHIND.iter().any(|left| name == *left) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let target = to.join(&name);
        let copied = if kind.is_dir() {
            copy_tree(&entry.path(), &target)
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map(drop)
        } else {
            Ok(())
        };
        match copied {
            // The follower can still be replacing a checkpoint as the session is copied.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            other => other?,
        }
    }
    Ok(())
}

fn size_of(path: &Path) -> u64 {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => size_of(&e.path()),
            _ => e.metadata().map_or(0, |m| m.len()),
        })
        .sum()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
