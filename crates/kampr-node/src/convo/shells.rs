//! The output of the shells a Claude in a terminal runs, read off its own task files.

use crate::hooks::Facts;
use kampr_core::conversation::{TaskEnd, Update};
use rustix::fs::OFlags;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The most of one file that is sent at once: its tail.
const TAIL: u64 = 256 * 1024;

/// Shells one reader may have open at a time, the oldest let go first.
const OPEN: usize = 8;

const GONE: &str = "its output is gone";

/// Where Claude writes them: `<tmp>/claude-<uid>/<cwd-slug>/<session>/tasks`, never beside the
/// transcript (#649, #310), whose parent names the `<cwd-slug>` and whose stem is the `<session>`.
pub(super) fn dir(transcript: &Path) -> PathBuf {
    std::env::temp_dir()
        .join(format!("claude-{}", rustix::process::getuid().as_raw()))
        .join(transcript.parent().and_then(Path::file_name).unwrap_or_default())
        .join(transcript.file_stem().unwrap_or_default())
        .join("tasks")
}

#[derive(Default)]
pub(super) struct Shells {
    /// A foreground command's file, by its stem: streamed unasked under the call it runs for.
    bound: HashMap<String, Bound>,
    opened: Vec<Opened>,
}

struct Bound {
    tool: String,
    end: u64,
}

struct Opened {
    id: String,
    end: Option<u64>,
}

impl Shells {
    /// The transcript moved, and the files with it.
    pub fn moved(&mut self) {
        self.bound.clear();
        self.opened.iter_mut().for_each(|o| o.end = None);
    }

    pub fn open(&mut self, id: String) {
        self.close(&id);
        if self.opened.len() == OPEN {
            self.opened.remove(0);
        }
        self.opened.push(Opened { id, end: None });
    }

    pub fn close(&mut self, id: &str) {
        self.opened.retain(|o| o.id != id);
    }

    pub fn reading(&self) -> bool {
        !self.opened.is_empty()
    }

    /// What the shells a reader opened have grown by, and the end of those that have one.
    pub async fn read(&mut self, dir: Option<PathBuf>, facts: Facts) -> Vec<Update> {
        self.off(move |shells| {
            let Shells { bound, opened } = shells;
            let mut said = Vec::new();
            opened.retain_mut(|one| {
                let running = bound
                    .get(&one.id)
                    .is_some_and(|b| facts.tools.contains_key(&b.tool))
                    || facts.bg.iter().any(|bg| bg.id == one.id && bg.over.is_none());
                let (update, over) = one.read(dir.as_deref(), running, &facts);
                said.extend(update);
                !over
            });
            said
        })
        .await
    }

    /// The foreground commands' files. One is taken up for the one tool in flight it was written
    /// after (#649), and let go when that tool comes back.
    pub async fn tick(&mut self, dir: PathBuf, facts: Facts) -> Vec<Update> {
        self.off(move |shells| shells.look(&dir, &facts)).await
    }

    async fn off(&mut self, read: impl FnOnce(&mut Self) -> Vec<Update> + Send + 'static) -> Vec<Update> {
        let mut shells = std::mem::take(self);
        let Ok((shells, said)) = tokio::task::spawn_blocking(move || {
            let said = read(&mut shells);
            (shells, said)
        })
        .await
        else {
            return Vec::new();
        };
        *self = shells;
        said
    }

    fn look(&mut self, dir: &Path, facts: &Facts) -> Vec<Update> {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut entries: Vec<(String, SystemTime)> = rd
            .flatten()
            .filter_map(|entry| {
                // An agent's is a link to its transcript.
                let meta = entry.metadata().ok().filter(|m| m.is_file())?;
                let name = entry.file_name().to_string_lossy().into_owned();
                Some((name.strip_suffix(".output")?.to_string(), meta.modified().ok()?))
            })
            .collect();
        entries.sort();
        // The file a shell writes can land before its `PreToolUse` reaches the node, so a file
        // that does not postdate the one tool in flight is taken up where it is the newest one
        // not already followed: one foreground command at a time, the newest file is the answer
        // (#649).
        let newest = entries
            .iter()
            .filter(|(stem, _)| !self.bound.contains_key(stem))
            .max_by_key(|(_, mtime)| *mtime)
            .map(|(stem, _)| stem.clone());
        let mut said = Vec::new();
        for (stem, mtime) in entries {
            if !self.bound.contains_key(&stem)
                && let Some(tool) = bind(&stem, mtime, newest.as_deref(), facts)
            {
                self.bound.insert(stem.clone(), Bound { tool, end: 0 });
            }
            let Some(bound) = self.bound.get_mut(&stem) else {
                continue;
            };
            // A shell Claude's own `Stop` still names as running keeps going after its tool call
            // came back: it was backgrounded, not finished.
            let ended = (!facts.tools.contains_key(&bound.tool) && !facts.bg.iter().any(|b| b.id == stem))
                .then(|| facts.tools_done.get(&bound.tool).copied())
                .flatten();
            let from = bound.end;
            let piece = match ended {
                Some(_) => None,
                None => Piece::read(&dir.join(format!("{stem}.output")), from).ok(),
            }
            .filter(|piece| !piece.text.is_empty());
            if let Some(piece) = &piece {
                bound.end = piece.end;
            }
            if piece.is_some() || ended.is_some() {
                let (at, text) = piece.map_or((from, String::new()), |p| (p.at, p.text));
                said.push(Update::TaskOutput {
                    id: bound.tool.clone(),
                    at,
                    start: !text.is_empty() && (from == 0 || at != from),
                    text,
                    ended: ended.map(|ok| TaskEnd { ok, summary: None }),
                });
            }
            if ended.is_some() {
                self.bound.remove(&stem);
            }
        }
        said
    }
}

impl Opened {
    fn read(&mut self, dir: Option<&Path>, running: bool, facts: &Facts) -> (Option<Update>, bool) {
        let path = dir
            .filter(|_| plain(&self.id))
            .map(|dir| dir.join(format!("{}.output", self.id)));
        let piece = match path {
            Some(path) => Piece::read(&path, self.end.unwrap_or(0)),
            None => Err(ErrorKind::InvalidInput.into()),
        };
        let piece = match piece {
            Ok(piece) => piece,
            // Not written yet.
            Err(e) if running && e.kind() == ErrorKind::NotFound => return (None, false),
            Err(_) => return (Some(self.gone()), true),
        };
        let start = self.end != Some(piece.at);
        self.end = Some(piece.end);
        if running && piece.text.is_empty() && !start {
            return (None, false);
        }
        let ended = (!running).then(|| TaskEnd {
            ok: facts
                .bg
                .iter()
                .find(|bg| bg.id == self.id)
                .and_then(|bg| bg.over)
                .unwrap_or(true),
            summary: None,
        });
        let update = Update::TaskOutput {
            id: self.id.clone(),
            at: piece.at,
            text: piece.text,
            start,
            ended,
        };
        (Some(update), !running)
    }

    fn gone(&self) -> Update {
        Update::TaskOutput {
            id: self.id.clone(),
            at: 0,
            text: String::new(),
            start: true,
            ended: Some(TaskEnd {
                ok: true,
                summary: Some(GONE.into()),
            }),
        }
    }
}

/// The id is a client's word and names a file.
fn plain(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A file not taken up, bound to the tool it was written for: the one tool in flight, where the
/// file postdates it — or, where it does not, where it is the newest file not already followed
/// (#649). A shell Claude's own `Stop` names by id is never bound: it has no tool call, and
/// binding it would end the shell under the tool's id.
fn bind(stem: &str, mtime: SystemTime, newest: Option<&str>, facts: &Facts) -> Option<String> {
    if facts.bg.iter().any(|b| b.id == stem) || facts.tools.len() != 1 {
        return None;
    }
    let (tool, started) = facts.tools.iter().next()?;
    (mtime >= *started || Some(stem) == newest).then(|| tool.clone())
}

struct Piece {
    at: u64,
    end: u64,
    text: String,
}

impl Piece {
    /// What a file holds after `from`: all of it where it has been written over, and its tail from
    /// the start of a line where there is too much. A character still being written is left.
    fn read(path: &Path, from: u64) -> std::io::Result<Self> {
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags.bits() as i32)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(ErrorKind::InvalidInput.into());
        }
        let len = meta.len();
        let from = if len < from { 0 } else { from };
        let mut at = from.max(len.saturating_sub(TAIL));
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(at))?;
        file.take(len - at).read_to_end(&mut bytes)?;
        if at > from {
            let line = bytes.iter().position(|b| *b == b'\n').map_or(0, |nl| nl + 1);
            bytes.drain(..line);
            at += line as u64;
        }
        if let Err(e) = std::str::from_utf8(&bytes)
            && e.error_len().is_none()
        {
            bytes.truncate(e.valid_up_to());
        }
        Ok(Self {
            at,
            end: at + bytes.len() as u64,
            text: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}
