//! `search.convos` and `search.files` (docs/30 §5): what was said in this machine's conversations,
//! live and past, and what is in the files of the repositories its panes are in.

mod convos;
mod files;
mod index;
pub(crate) mod past;
mod rank;

use crate::manage::{ManageError, ManageOp};
use crate::session::managing::relayed;
use crate::state::Node;
use index::Index;
use kampr_core::wire::ErrorCode;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const CONVOS: &str = "search.convos";
pub const FILES: &str = "search.files";

/// Hits from one conversation, or one file, before the next one's are more use.
const PER_PLACE: usize = 3;

pub fn is_search_op(op: &str) -> bool {
    matches!(op, CONVOS | FILES)
}

/// Whether a search is still wanted: `Some` is why it is not.
#[derive(Clone)]
pub(crate) struct Stop {
    replaced: Arc<AtomicBool>,
    deadline: Instant,
}

impl Stop {
    pub fn why(&self) -> Option<&'static str> {
        if self.replaced.load(Ordering::Relaxed) {
            return Some("replaced");
        }
        (Instant::now() >= self.deadline).then_some("timeout")
    }

    pub fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Hit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<kampr_journal::Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The line of `path`, from 1. Absent where the file's name is what matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<u64>,
    /// Unix seconds: when it was said, or the file last written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    pub line: String,
    pub title: String,
    pub ended: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Found {
    pub hits: Vec<Hit>,
    pub total: u64,
    pub stopped: Option<&'static str>,
    /// Conversations not read yet, or changed since they were.
    pub unread: usize,
}

pub(crate) struct Searches {
    index: Arc<Index>,
    asks: Mutex<HashMap<(String, String), Arc<AtomicBool>>>,
}

impl Searches {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            index: Arc::new(Index::new(state_dir.join("search"))),
            asks: Mutex::default(),
        }
    }

    /// The search `op` begins, which stops the one still running for the same `ask`.
    pub fn begin(&self, op: &ManageOp, within: Duration) -> Asked<'_> {
        let stop = Stop {
            replaced: Arc::default(),
            deadline: Instant::now() + within,
        };
        let key = op.ask.clone().map(|ask| (op.op.clone(), ask));
        if let Some(key) = &key
            && let Some(before) = self
                .asks
                .lock()
                .unwrap()
                .insert(key.clone(), stop.replaced.clone())
        {
            before.store(true, Ordering::Relaxed);
        }
        Asked {
            searches: self,
            key,
            stop,
        }
    }
}

pub(crate) struct Asked<'a> {
    searches: &'a Searches,
    key: Option<(String, String)>,
    pub stop: Stop,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        let Some(key) = &self.key else { return };
        let mut asks = self.searches.asks.lock().unwrap();
        if asks
            .get(key)
            .is_some_and(|now| Arc::ptr_eq(now, &self.stop.replaced))
        {
            asks.remove(key);
        }
        // A caller that hung up is not waiting for the scan its blocking thread is still in.
        self.stop.replaced.store(true, Ordering::Relaxed);
    }
}

/// The `managed` ack, from here or from the peer the op names.
pub(crate) async fn served(
    node: &Arc<Node>,
    op: &ManageOp,
    raw: Value,
) -> Result<Value, (ErrorCode, String)> {
    if let Some(target) = op.node.as_deref().filter(|t| node.route(t).is_none()) {
        return relayed(node, target, raw).await;
    }
    let mut ack = run(node, op).await.map_err(|e| (e.code(), e.to_string()))?;
    for (key, value) in [("t", json!("managed")), ("op", json!(op.op)), ("ok", json!(true))] {
        ack[key] = value;
    }
    Ok(ack)
}

async fn run(node: &Arc<Node>, op: &ManageOp) -> Result<Value, ManageError> {
    let config = &node.config.search;
    let (on, key) = match op.op.as_str() {
        CONVOS => (config.conversations, "conversations"),
        _ => (config.files, "files"),
    };
    if !on {
        return Err(ManageError::BadRequest(format!(
            "this node does not search its {key} ([search] {key} = false)"
        )));
    }
    let within = match op.op.as_str() {
        CONVOS => config.timeout_ms,
        _ => config.files_timeout_ms,
    };
    let asked = node.searches.begin(op, Duration::from_millis(within));
    // An empty query is a box that was cleared: it only stops the search before it.
    let found = match rank::Query::new(op.query.as_deref().unwrap_or_default()) {
        None => Found::default(),
        Some(query) => {
            let limit = op.limit.unwrap_or(config.max_hits).min(config.max_hits);
            let stop = asked.stop.clone();
            match op.op.as_str() {
                CONVOS => convos::find(node, query, limit, stop).await,
                _ => files::find(node, op.cwd.as_deref(), query, limit, stop).await,
            }
            .map_err(|e| ManageError::BadRequest(format!("the search broke off: {e}")))?
        }
    };
    let mut reply = json!({ "hits": found.hits, "total": found.total });
    if let Some(stopped) = found.stopped {
        reply["stopped"] = json!(stopped);
    }
    if found.unread > 0 {
        reply["unread"] = json!(found.unread);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(op: &str, ask: Option<&str>) -> ManageOp {
        ManageOp {
            op: op.into(),
            ask: ask.map(str::to_string),
            ..ManageOp::default()
        }
    }

    #[test]
    fn a_search_stops_the_one_before_it_from_the_same_box_and_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let searches = Searches::new(dir.path());
        let minute = Duration::from_secs(60);
        let begin = |name, ask| searches.begin(&op(name, ask), minute);
        let first = begin(CONVOS, Some("a"));
        let others = [
            begin(FILES, Some("a")),
            begin(CONVOS, Some("b")),
            begin(CONVOS, None),
        ];
        assert_eq!(first.stop.why(), None);
        let second = begin(CONVOS, Some("a"));
        assert_eq!(first.stop.why(), Some("replaced"));
        drop(first);
        let third = begin(CONVOS, Some("a"));
        assert_eq!(
            second.stop.why(),
            Some("replaced"),
            "the one that went did not take its place"
        );
        assert!(others.iter().all(|o| o.stop.why().is_none()));
        assert_eq!(third.stop.why(), None);
        assert_eq!(
            searches.begin(&op(CONVOS, None), Duration::ZERO).stop.why(),
            Some("timeout")
        );
    }

    /// What a search costs over a real home, read only:
    /// `KAMPR_PROBE_HOME=~ KAMPR_PROBE_REPOS=~/dev/a:~/dev/b cargo test --release -p kampr-node --lib probe_search -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the transcripts and repositories the environment names"]
    fn probe_search() {
        let home = std::path::PathBuf::from(std::env::var("KAMPR_PROBE_HOME").expect("KAMPR_PROBE_HOME"));
        let queries =
            std::env::var("KAMPR_PROBE_QUERIES").unwrap_or("relay,gate pairing,the,no-such-words".into());
        let stop = |ms| Stop {
            replaced: Arc::default(),
            deadline: Instant::now() + Duration::from_millis(ms),
        };
        let kept = tempfile::tempdir().unwrap();
        let journals = Arc::new(kampr_journal::registry_from_home(
            &home,
            kampr_journal::Ledger::ephemeral(),
        ));
        let index = Arc::new(Index::new(kept.path().into()));
        let began = Instant::now();
        let (some, mut unread) = index.talks(&journals, &stop(1500));
        println!(
            "first answer {:?}: {} read, {unread} to go",
            began.elapsed(),
            some.len()
        );
        while unread > 0 {
            unread = index.talks(&journals, &stop(1500)).1;
        }
        println!("all read in {:?}", began.elapsed());
        let sizes = std::fs::read_dir(kept.path()).unwrap();
        let bytes: u64 = sizes.map(|e| e.unwrap().metadata().unwrap().len()).sum();
        println!("kept {} KiB", bytes >> 10);

        let again = Arc::new(Index::new(kept.path().into()));
        let began = Instant::now();
        let unread = again.talks(&journals, &stop(1500)).1;
        println!("from disk {:?}, {unread} unread", began.elapsed());
        let repos: Vec<_> = std::env::var("KAMPR_PROBE_REPOS")
            .unwrap_or_default()
            .split(':')
            .filter(|p| !p.is_empty())
            .map(Into::into)
            .collect();
        for text in queries.split(',') {
            let query = rank::Query::new(text).unwrap();
            let began = Instant::now();
            let (talks, _) = again.talks(&journals, &stop(1500));
            let listed = began.elapsed();
            let (found, _) = convos::scan_all(&talks, &query, 50, &stop(1500));
            println!(
                "{text:?} convos {:?} (listing {listed:?}): {} of {} {:?}",
                began.elapsed(),
                found.hits.len(),
                found.total,
                found.stopped
            );
            for hit in found.hits.iter().take(6) {
                println!("    {:?} {:.50} | {:.110}", hit.role, hit.title, hit.line);
            }
            let began = Instant::now();
            let found = files::search(&repos, &query, 50, &stop(3000));
            println!(
                "{text:?} files in {} repos {:?}: {} of {} {:?}",
                repos.len(),
                began.elapsed(),
                found.hits.len(),
                found.total,
                found.stopped
            );
        }
    }
}
