//! `search.files`: `git grep` in the repositories this machine's panes are in, and the names of the
//! files in them. Git is what reads them, so its ignore rules, its index and its threads are the
//! search's.

use super::rank::{Query, age, now};
use super::{Found, Hit, PER_PLACE, Stop};
use crate::state::Node;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

/// Matches read before a repository is said to have too many to rank.
const MOST: usize = 2000;
const REPOS: usize = 24;
const AT_ONCE: usize = 4;
/// Longer than this is minified, and its text is no use to read.
const LONGEST: u64 = 64 * 1024;

struct Line {
    path: PathBuf,
    shown: String,
    /// `None` for a match on the name.
    row: Option<u64>,
    text: String,
    quality: u8,
}

#[derive(Default)]
struct Read1 {
    lines: Vec<Line>,
    total: usize,
    stopped: Option<&'static str>,
}

impl Read1 {
    fn add(&mut self, other: Self) {
        self.lines.extend(other.lines);
        self.total += other.total;
        self.stopped = self.stopped.or(other.stopped);
    }
}

pub(super) async fn find(
    node: &Node,
    near: Option<&str>,
    query: Query,
    limit: usize,
    stop: Stop,
) -> Result<Found, tokio::task::JoinError> {
    let places = places(node, near);
    tokio::task::spawn_blocking(move || search(&places, &query, limit, &stop)).await
}

/// Where this machine's panes are, the one asked about first and then the last used.
fn places(node: &Node, near: Option<&str>) -> Vec<PathBuf> {
    let herd = node.herd();
    let mut panes: Vec<_> = herd
        .panes
        .iter()
        .filter(|pane| node.resolve(&pane.id).is_some())
        .filter_map(|pane| Some((pane.cwd.as_deref()?, pane.updated_at.as_deref())))
        .collect();
    panes.sort_by_key(|(cwd, at)| (Some(*cwd) != near, Reverse(*at)));
    let mut seen = HashSet::new();
    panes
        .into_iter()
        .filter(|(cwd, _)| seen.insert(*cwd))
        .map(|(cwd, _)| PathBuf::from(cwd))
        .collect()
}

pub(super) fn search(places: &[PathBuf], query: &Query, limit: usize, stop: &Stop) -> Found {
    let (repos, many) = repositories(places, stop);
    let next = AtomicUsize::new(0);
    let read: Mutex<Vec<(usize, Read1)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(repos.len()) {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(repo) = repos.get(at) else { return };
                    // Beside each other: a repository whose names are slow to list, because none
                    // of it is in the page cache, still gives up the lines it got to.
                    let one = std::thread::scope(|scope| {
                        let named = scope.spawn(|| names(repo, query, stop));
                        let mut one = contents(repo, query, stop);
                        one.add(named.join().unwrap_or_default());
                        one
                    });
                    read.lock().unwrap().push((at, one));
                }
            });
        }
    });
    let mut read = read.into_inner().unwrap();
    read.sort_by_key(|(at, _)| *at);

    let mut found = Found {
        stopped: many.then_some("repos"),
        ..Found::default()
    };
    // Worktrees of one repository hold the same lines, and the nearest one's is enough.
    let mut seen: HashSet<(String, Option<u64>, String)> = HashSet::new();
    let mut lines: Vec<(u64, usize, Line)> = Vec::new();
    let mut written: HashMap<PathBuf, u64> = HashMap::new();
    for (at, one) in read {
        found.total += one.total as u64;
        found.stopped = found.stopped.or(one.stopped);
        for line in one.lines {
            if !seen.insert((line.shown.clone(), line.row, line.text.clone())) {
                found.total = found.total.saturating_sub(1);
                continue;
            }
            let mtime = *written
                .entry(line.path.clone())
                .or_insert_with_key(|path| modified(path));
            lines.push((mtime, at, line));
        }
    }
    let now = now();
    lines.sort_by_key(|(at, repo, line)| {
        let named = line.row.is_none();
        (!named, age(*at, now), Reverse(line.quality), *repo, Reverse(*at))
    });
    let mut from: HashMap<PathBuf, usize> = HashMap::new();
    for (at, _, line) in lines {
        if found.hits.len() == limit {
            break;
        }
        let mine = from.entry(line.path.clone()).or_default();
        if *mine == PER_PLACE {
            continue;
        }
        *mine += 1;
        found.hits.push(Hit {
            path: Some(line.path.display().to_string()),
            row: line.row,
            at: Some(at),
            line: line.text,
            title: line.shown,
            ..Hit::default()
        });
    }
    found
}

fn modified(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |at| at.as_secs())
}

/// The repositories `places` are in, and whether there were more than are searched.
fn repositories(places: &[PathBuf], stop: &Stop) -> (Vec<PathBuf>, bool) {
    let mut repos: Vec<PathBuf> = Vec::new();
    for place in places {
        if stop.why().is_some() {
            break;
        }
        if let Ok(top) = crate::git::toplevel(place, &|| stop.why().is_none())
            && !repos.contains(&top)
        {
            if repos.len() == REPOS {
                return (repos, true);
            }
            repos.push(top);
        }
    }
    (repos, false)
}

fn names(repo: &Path, query: &Query, stop: &Stop) -> Read1 {
    let mut one = Read1::default();
    for file in crate::git::files_below_while(repo, &|| stop.why().is_none()).unwrap_or_default() {
        let name = file.rsplit('/').next().unwrap_or(&file);
        let quality = match (query.quality(name), query.quality(&file)) {
            (Some((quality, _)), _) => 10 + quality,
            (None, Some((quality, _))) => quality,
            (None, None) => continue,
        };
        one.total += 1;
        if one.lines.len() < MOST {
            one.lines.push(Line {
                path: repo.join(&file),
                shown: file,
                row: None,
                text: String::new(),
                quality,
            });
        }
    }
    one.stopped = stop.why();
    one
}

fn contents(repo: &Path, query: &Query, stop: &Stop) -> Read1 {
    let mut one = Read1::default();
    let mut asked: Vec<&OsStr> = Vec::new();
    for (at, word) in query.words().enumerate() {
        if at > 0 {
            asked.push("--and".as_ref());
        }
        asked.extend::<[&OsStr; 2]>(["-e".as_ref(), word.as_ref()]);
    }
    let spawned = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["--no-optional-locks", "grep", "-I", "-i", "-n", "-z", "-F"])
        .args(["--no-color", "--untracked", "--exclude-standard"])
        .args(asked)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .spawn();
    let Ok(mut child) = spawned else { return one };
    let Some(out) = child.stdout.take() else {
        return one;
    };
    let (child, done) = (Mutex::new(child), Arc::new(AtomicBool::new(false)));
    std::thread::scope(|scope| {
        scope.spawn(|| watch(&child, stop, &done));
        lines(repo, query, BufReader::new(out), &mut one);
        done.store(true, Ordering::Relaxed);
    });
    let mut child = child.into_inner().unwrap();
    let _ = child.kill();
    let _ = child.wait();
    one.stopped = one.stopped.or(stop.why());
    one
}

/// Ends a grep nobody is waiting for, which also ends the read of it.
fn watch(child: &Mutex<Child>, stop: &Stop, done: &AtomicBool) {
    while !done.load(Ordering::Relaxed) {
        if stop.why().is_some() {
            let _ = child.lock().unwrap().kill();
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `path NUL row NUL text LF`, one a match.
fn lines(repo: &Path, query: &Query, mut out: impl BufRead, one: &mut Read1) {
    let mut read = 0;
    loop {
        let (mut path, mut row, mut text) = (Vec::new(), Vec::new(), Vec::new());
        if out.read_until(0, &mut path).unwrap_or(0) == 0 || out.read_until(0, &mut row).unwrap_or(0) == 0 {
            return;
        }
        let _ = out.by_ref().take(LONGEST).read_until(b'\n', &mut text);
        if text.last() != Some(&b'\n') {
            let _ = out.skip_until(b'\n');
        }
        one.total += 1;
        read += 1;
        let shown = String::from_utf8_lossy(&path[..path.len().saturating_sub(1)]).into_owned();
        let row = std::str::from_utf8(&row[..row.len().saturating_sub(1)])
            .ok()
            .and_then(|row| row.parse().ok());
        let text = String::from_utf8_lossy(&text);
        if let Some((quality, from)) = query.quality(&text) {
            one.lines.push(Line {
                path: repo.join(&shown),
                shown,
                row,
                text: kampr_journal::excerpt(&text, from),
                quality,
            });
        }
        if read == MOST {
            one.stopped = Some("matches");
            return;
        }
    }
}
