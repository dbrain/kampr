//! docs/35's ops: `away.digest`, what each agent on this node did since a moment, and
//! `away.summary`, one of them told by a cheap model because somebody asked.

mod brief;
mod read;
mod shelf;

use crate::git::Since;
use crate::manage::{ManageError, ManageOp};
use crate::sessions::SessionNode;
use crate::state::Node;
use kampr_claude::Summary;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::PaneEntry;
use kampr_journal::digest::Digest;
use read::{Kept, Told};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::Instant;

pub const SUMMARY: &str = "away.summary";
const DIGEST: &str = "away.digest";

/// Transcripts parsed side by side.
const AT_ONCE: usize = 4;
/// Saying nothing for this long with no command running is an agent that is not getting anywhere.
const SILENT: i64 = 20 * 60;
const KEPT: usize = 128;
/// How long after an agent stops its transcript is looked at once more: the status can change
/// before its last line is written.
const SETTLE: Duration = Duration::from_secs(5);

/// Changes nothing, so a read-only device and any agent's grant may send it.
pub fn reads(op: &str) -> bool {
    op == DIGEST
}

pub fn is_away_op(op: &str) -> bool {
    reads(op) || op == SUMMARY
}

/// What this node has already worked out, so a screen opened twice costs once.
#[derive(Default)]
pub(crate) struct Memory {
    shelf: Arc<shelf::Shelf>,
    summaries: Mutex<HashMap<Window, Summary>>,
}

/// One pane's stretch of work: more of it is another window, and another summary.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Window {
    pane: String,
    since: i64,
    ended: i64,
}

impl Memory {
    fn summary(&self, window: &Window) -> Option<Summary> {
        self.summaries.lock().unwrap().get(window).cloned()
    }

    fn keep(&self, window: Window, summary: &Summary) {
        let mut kept = self.summaries.lock().unwrap();
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(window, summary.clone());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Asking,
    Stuck,
    Working,
    Stopped,
    Finished,
}

#[derive(Debug, Serialize)]
struct Agent {
    pane: String,
    agent: String,
    state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trouble: Option<String>,
    /// Seconds a working agent has said nothing for.
    #[serde(skip_serializing_if = "Option::is_none")]
    quiet: Option<i64>,
    #[serde(flatten)]
    digest: Option<Digest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repo: Option<Since>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<Summary>,
}

pub(crate) async fn run(node: &Node, session: &SessionNode, op: &ManageOp) -> Result<Value, ManageError> {
    let since = op
        .since
        .as_deref()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ManageError::BadRequest(format!("{} needs `since`, in unix seconds", op.op)))?;
    match reads(&op.op) {
        true => Ok(json!({ "agents": digests(node, session, since).await })),
        false => {
            let at = op.at.as_deref().unwrap_or_default();
            summarise(node, session, at, since)
                .await
                .map(|summary| json!({ "summary": summary }))
        }
    }
}

fn dir(node: &Node) -> PathBuf {
    node.state_dir.join("away")
}

/// One waiting on an answer is still in the middle of its turn.
fn works(pane: &PaneEntry) -> bool {
    matches!(pane.agent_status, AgentStatus::Working | AgentStatus::Blocked)
}

/// Has what each agent did ready before anybody asks: as its work stops, and once for each the
/// node finds. One that starts has its transcript opened then, so that asking meanwhile reads only
/// what it added.
pub(crate) async fn prepare(node: Weak<Node>) {
    let Some(mut herd) = node.upgrade().map(|node| {
        shelf::sweep(&dir(&node));
        node.subscribe_herd()
    }) else {
        return;
    };
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut settling: HashMap<String, Instant> = HashMap::new();
    loop {
        let panes = herd.borrow_and_update().panes.clone();
        let mut due = Vec::new();
        let now = Instant::now();
        seen.retain(|id, _| panes.iter().any(|p| p.id == *id));
        settling.retain(|id, _| panes.iter().any(|p| p.id == *id && p.agent.is_some()));
        for pane in panes.into_iter().filter(|p| p.agent.is_some()) {
            let working = works(&pane);
            let was = seen.insert(pane.id.clone(), working);
            let turned = was != Some(working);
            let stopped = turned && was.is_some() && !working;
            if stopped {
                settling.insert(pane.id.clone(), now + SETTLE);
            }
            let settled = settling.get(&pane.id).is_some_and(|at| *at <= now);
            if settled || working {
                settling.remove(&pane.id);
            }
            if turned || settled {
                // Kept open through the settling, which then reads only the last lines.
                due.push((pane, working || stopped));
            }
        }
        if !due.is_empty() {
            let Some(node) = node.upgrade() else { return };
            ready(&node, due).await;
        }
        let next = settling.values().min().copied();
        let settle = async {
            match next {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = herd.changed() => if changed.is_err() { return },
            () = settle => {}
        }
    }
}

async fn ready(node: &Arc<Node>, due: Vec<(PaneEntry, bool)>) {
    let room = Arc::new(Semaphore::new(AT_ONCE));
    let mut reading = JoinSet::new();
    for (pane, open) in due {
        let Some((session, local)) = node.resolve(&pane.id) else {
            continue;
        };
        let Some(kept) = Kept::of(node, &session, &pane, &local) else {
            continue;
        };
        let (room, shelf, dir) = (room.clone(), node.away.shelf.clone(), dir(node));
        reading.spawn(async move {
            let _turn = room.acquire().await;
            kept.prepare(&shelf, &dir, open).await;
        });
    }
    while reading.join_next().await.is_some() {}
}

async fn digests(node: &Node, session: &SessionNode, since: i64) -> Vec<Agent> {
    let herd = node.herd();
    let room = Arc::new(Semaphore::new(AT_ONCE));
    let mut reading = JoinSet::new();
    for pane in &herd.panes {
        let Some(local) = session.local_pane(&pane.id).filter(|_| pane.agent.is_some()) else {
            continue;
        };
        let asked = question(node, session, pane, &local);
        let (pane, kept) = (pane.clone(), Kept::of(node, session, pane, &local));
        let (room, memory, dir) = (room.clone(), node.away.clone(), dir(node));
        reading.spawn(async move {
            let _turn = room.acquire().await;
            let working = works(&pane);
            let told = match kept {
                Some(kept) => kept.told(&memory.shelf, &dir, since, working).await,
                None => Told::default(),
            };
            (pane, asked, told)
        });
    }
    let mut agents = Vec::new();
    let mut places = Vec::new();
    while let Some(done) = reading.join_next().await {
        let Ok((pane, asked, told)) = done else { continue };
        let Some(mut agent) = agent(&pane, asked, told, kampr_auth::now()) else {
            continue;
        };
        if let Some(digest) = &mut agent.digest {
            agent.summary = node.away.summary(&Window {
                pane: pane.id.clone(),
                since,
                ended: digest.ended,
            });
            places.push(place(pane.cwd.as_deref(), digest));
        } else {
            places.push(None);
        }
        agents.push(agent);
    }
    let repos = repos(&places, since).await;
    for (agent, place) in agents.iter_mut().zip(places) {
        agent.repo = place.and_then(|dir| repos.get(&dir).cloned());
        let root = agent.repo.as_ref().map(|repo| repo.root.as_str());
        if let Some(digest) = &mut agent.digest {
            for file in &mut digest.files {
                file.path = shown(&file.path, root, &session.home);
            }
        }
    }
    agents.sort_by_key(|a| std::cmp::Reverse(a.digest.as_ref().map(|d| d.ended)));
    agents
}

/// `None` for an agent that did nothing in the window and wants nothing now.
fn agent(pane: &PaneEntry, question: Option<String>, told: Told, now: i64) -> Option<Agent> {
    let Told { digest, trouble } = told;
    let working = pane.agent_status == AgentStatus::Working;
    let quiet = digest.as_ref().filter(|_| working).map(|d| now - d.ended);
    let state = match &digest {
        _ if question.is_some() || pane.agent_status == AgentStatus::Blocked => State::Asking,
        None => return None,
        Some(_) if trouble.is_some() => State::Stuck,
        Some(d) if working && !d.running && quiet > Some(SILENT) => State::Stuck,
        Some(_) if working => State::Working,
        Some(d) if d.interrupted || !d.answered => State::Stopped,
        Some(_) => State::Finished,
    };
    Some(Agent {
        pane: pane.id.clone(),
        agent: pane.agent.clone().unwrap_or_default(),
        state,
        question,
        trouble,
        quiet,
        digest,
        repo: None,
        summary: None,
    })
}

/// Only what the harness itself says it asked: a dialog read off a screen can be the wrong words.
fn question(node: &Node, session: &SessionNode, pane: &PaneEntry, local: &str) -> Option<String> {
    let (header, question) = match node.hooks.question(&pane.id) {
        Some(asked) => (asked.header, asked.question),
        None => {
            let link = session.muffit_link(local)?;
            let asked = crate::muffit::standing(&link).into_iter().next()?;
            (asked.header, asked.question)
        }
    };
    Some(match header.filter(|h| !question.contains(h.as_str())) {
        Some(header) => format!("{header}: {question}"),
        None => question,
    })
}

/// Where its work is: its own directory, unless every file it changed is somewhere else.
fn place(cwd: Option<&str>, digest: &Digest) -> Option<PathBuf> {
    let cwd = cwd.map(PathBuf::from);
    let elsewhere = digest.files.first().filter(|_| {
        !cwd.as_ref()
            .is_some_and(|cwd| digest.files.iter().any(|f| Path::new(&f.path).starts_with(cwd)))
    });
    elsewhere
        .and_then(|f| Path::new(&f.path).parent())
        .filter(|dir| dir.is_dir())
        .map(Path::to_path_buf)
        .or(cwd)
}

async fn repos(places: &[Option<PathBuf>], since: i64) -> HashMap<PathBuf, Since> {
    let mut dirs: Vec<PathBuf> = places.iter().flatten().cloned().collect();
    dirs.sort();
    dirs.dedup();
    let read = move || {
        dirs.into_iter()
            .filter_map(|dir| Some((dir.clone(), crate::git::since(&dir, since).ok()?)))
            .collect()
    };
    tokio::task::spawn_blocking(read).await.unwrap_or_default()
}

fn shown(path: &str, root: Option<&str>, home: &Path) -> String {
    let path = Path::new(path);
    if let Some(inside) = root.and_then(|root| path.strip_prefix(root).ok()) {
        return inside.display().to_string();
    }
    match path.strip_prefix(home) {
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => path.display().to_string(),
    }
}

async fn summarise(node: &Node, session: &SessionNode, at: &str, since: i64) -> Result<Summary, ManageError> {
    let refused = |why: &str| ManageError::BadRequest(why.to_string());
    let claude = node
        .primary()
        .claude
        .clone()
        .ok_or_else(|| refused("this node has no Claude to ask"))?;
    let herd = node.herd();
    let (pane, local) = herd
        .pane(at)
        .zip(session.local_pane(at))
        .ok_or_else(|| refused("away.summary needs `at`, a pane with an agent"))?;
    let turns = match Kept::of(node, session, pane, &local) {
        Some(kept) => kept.turns().await,
        None => Vec::new(),
    };
    let digest = kampr_journal::digest::digest(&turns, since)
        .ok_or_else(|| refused("nothing has happened in that pane since then"))?;
    let window = Window {
        pane: at.to_string(),
        since,
        ended: digest.ended,
    };
    if let Some(summary) = node.away.summary(&window) {
        return Ok(summary);
    }
    let brief = brief::of(&turns, &digest, since, question(node, session, pane, &local));
    let summary = claude
        .summarise(brief::SYSTEM, &brief)
        .await
        .map_err(|refusal| ManageError::BadRequest(refusal.message))?;
    node.away.keep(window, &summary);
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(status: AgentStatus) -> PaneEntry {
        serde_json::from_value(json!({
            "id": "n/w1:p1", "node_id": "n", "rows": 24, "cols": 80,
            "agent": "claude", "agent_status": status,
        }))
        .unwrap()
    }

    fn digest(change: impl FnOnce(&mut Digest)) -> Option<Digest> {
        let mut digest = Digest {
            ended: 1_000,
            answered: true,
            ..Digest::default()
        };
        change(&mut digest);
        Some(digest)
    }

    #[test]
    fn an_agent_is_in_one_state_and_one_with_nothing_to_say_is_left_out() {
        use AgentStatus::{Blocked, Done, Idle, Working};
        let soon = 1_060;
        let later = 1_000 + SILENT + 1;
        let trouble = Some("rate limited".to_string());
        for (status, digest, trouble, now, wanted) in [
            (Idle, digest(|_| ()), None, soon, Some(State::Finished)),
            (Done, digest(|_| ()), None, later, Some(State::Finished)),
            (Working, digest(|_| ()), None, soon, Some(State::Working)),
            (Working, digest(|_| ()), None, later, Some(State::Stuck)),
            (
                Working,
                digest(|d| d.running = true),
                None,
                later,
                Some(State::Working),
            ),
            (Idle, digest(|_| ()), trouble, soon, Some(State::Stuck)),
            (
                Idle,
                digest(|d| d.interrupted = true),
                None,
                soon,
                Some(State::Stopped),
            ),
            (
                Idle,
                digest(|d| d.answered = false),
                None,
                soon,
                Some(State::Stopped),
            ),
            (Blocked, digest(|_| ()), None, soon, Some(State::Asking)),
            (Blocked, None, None, soon, Some(State::Asking)),
            (Idle, None, None, soon, None),
            (Working, None, None, soon, None),
        ] {
            let told = Told { digest, trouble };
            let got = agent(&pane(status), None, told, now).map(|a| a.state);
            assert_eq!(got, wanted, "{status:?} at {now}");
        }
    }

    #[test]
    fn a_file_is_named_from_its_repository_then_from_home() {
        let home = Path::new("/home/o");
        for (path, wanted) in [
            ("/home/o/dev/tide/src/a.rs", "src/a.rs"),
            ("/home/o/notes.md", "~/notes.md"),
            ("/etc/hosts", "/etc/hosts"),
        ] {
            assert_eq!(shown(path, Some("/home/o/dev/tide"), home), wanted);
        }
    }
}
