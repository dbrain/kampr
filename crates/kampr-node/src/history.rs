//! docs/30's ops on a node: `history.list` and `history.search` over the Kampr sessions it keeps,
//! live and archived, and `pane.tags`.

mod search;

use crate::manage::{ManageError, ManageOp};
use crate::sessions::SessionNode;
use crate::state::Node;
use kampr_keep::{Mode, SessionDir, Spec};
use kampr_native::{Archive, Record};
use search::{Limits, Source};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LISTED: usize = 100;
const MOST_LISTED: usize = 1000;

/// Ops that change nothing, which a read-only device and any agent's grant may send.
pub fn reads(op: &str) -> bool {
    matches!(op, "history.list" | "history.search")
        || crate::away::reads(op)
        || crate::prs::reads(op)
        || crate::auto::reads(op)
}

pub fn is_history_op(op: &str) -> bool {
    matches!(op, "history.list" | "history.search" | "pane.tags")
}

pub(crate) async fn run(node: &Node, session: &SessionNode, op: &ManageOp) -> Result<Value, ManageError> {
    match op.op.as_str() {
        "history.list" => Ok(list(session, op, node.config.naming.send_argv)),
        "history.search" => self::find(node, session, op).await,
        _ => tag(node, session, op),
    }
}

/// A native session's command line stays off the wire unless `[naming] send_argv` says, as it
/// does on the pane it was: it can carry a password.
fn shown(record: &Record, send_argv: bool) -> Option<&str> {
    (send_argv || record.is_fleet()).then_some(record.command.as_str())
}

fn list(session: &SessionNode, op: &ManageOp, send_argv: bool) -> Value {
    let records = session
        .archive
        .as_deref()
        .map(Archive::records)
        .unwrap_or_default();
    let words: Vec<String> = op
        .query
        .as_deref()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let limit = op.limit.unwrap_or(LISTED).clamp(1, MOST_LISTED);
    let mut wanted = records.into_iter().filter(|record| {
        let global = session.global_pane(&record.id);
        let named = op.ids.as_ref().is_none_or(|ids| {
            ids.iter()
                .any(|id| *id == global || *id == record.id || *id == record.session)
        });
        let haystack = [
            record.label.as_deref().unwrap_or_default(),
            shown(record, send_argv).unwrap_or_default(),
            record.cwd.as_deref().unwrap_or_default(),
            &record.tags.join(" "),
        ]
        .join(" ")
        .to_lowercase();
        named
            && op
                .grant
                .as_ref()
                .is_none_or(|grant| record.grant.as_ref() == Some(grant))
            && op.before.is_none_or(|before| record.ended_unix < before)
            && words.iter().all(|w| haystack.contains(w.as_str()))
    });
    let history: Vec<Value> = wanted
        .by_ref()
        .take(limit)
        .map(|record| {
            let mut entry = serde_json::to_value(&record).unwrap_or_default();
            entry["id"] = json!(session.global_pane(&record.id));
            entry["node_id"] = json!(session.node_id);
            if shown(&record, send_argv).is_none()
                && let Some(entry) = entry.as_object_mut()
            {
                entry.remove("command");
            }
            entry
        })
        .collect();
    json!({ "history": history, "more": wanted.next().is_some() })
}

async fn find(node: &Node, session: &SessionNode, op: &ManageOp) -> Result<Value, ManageError> {
    let config = &node.config.search;
    if !config.output {
        return Err(ManageError::BadRequest(
            "this node does not search what its sessions printed ([search] output = false)".into(),
        ));
    }
    let query = op
        .query
        .clone()
        .filter(|q| !q.trim().is_empty())
        .ok_or_else(|| ManageError::BadRequest("history.search needs a `query`".into()))?;
    let include_ended = config.include_ended && op.include_ended.unwrap_or(true);
    let limits = Limits {
        max_bytes: config.max_scan_mb.saturating_mul(1 << 20),
        deadline: Instant::now() + Duration::from_millis(config.timeout_ms),
        max_hits: op.limit.unwrap_or(config.max_hits).min(config.max_hits),
    };
    let roots: Vec<PathBuf> = session
        .native
        .as_ref()
        .map(|n| n.root().to_path_buf())
        .into_iter()
        .chain(session.fleet.root().map(PathBuf::from))
        .collect();
    let archive = session.archive.clone().filter(|_| include_ended);
    let naming = Naming {
        node_id: session.node_id.clone(),
        send_argv: node.config.naming.send_argv,
    };
    let found = tokio::task::spawn_blocking(move || {
        let sources = sources(&roots, archive.as_deref(), &naming);
        search::scan(&sources, &query, &limits)
    })
    .await
    .map_err(|e| ManageError::BadRequest(format!("the search broke off: {e}")))?;
    let mut reply = json!({
        "hits": found.hits,
        "total": found.total,
        "scanned_bytes": found.scanned_bytes,
    });
    if let Some(stopped) = found.stopped {
        reply["stopped"] = json!(stopped);
    }
    Ok(reply)
}

struct Naming {
    node_id: String,
    send_argv: bool,
}

impl Naming {
    fn pane(&self, local: &str) -> String {
        format!("{}/{local}", self.node_id)
    }

    fn title(&self, label: Option<&str>, command: Option<&str>, argv: &[String]) -> String {
        label
            .or(command)
            .map(str::to_string)
            .or_else(|| {
                argv.first()
                    .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
            })
            .unwrap_or_default()
    }
}

/// Live sessions newest first, then the archive newest first; a session copied as it ended is
/// read once.
fn sources(roots: &[PathBuf], archive: Option<&Archive>, naming: &Naming) -> Vec<Source> {
    let mut live: Vec<(SessionDir, Spec)> = roots
        .iter()
        .flat_map(|root| kampr_keep::list(root).unwrap_or_default())
        .filter_map(|dir| Some((dir.spec().ok()?, dir)))
        .filter(|(spec, _)| spec.mode != Mode::Pipe)
        .map(|(spec, dir)| (dir, spec))
        .collect();
    live.sort_by(|(a, _), (b, _)| b.id().cmp(a.id()));
    let seen: HashSet<String> = live.iter().map(|(dir, _)| dir.id().to_string()).collect();
    let mut sources: Vec<Source> = live
        .into_iter()
        .map(|(dir, spec)| {
            let fleet = spec.cohort.is_some();
            let label = spec.label.as_deref().filter(|_| !fleet);
            let command = (fleet || naming.send_argv).then(|| spec.argv.join(" "));
            Source {
                pane: naming.pane(&kampr_native::local_id(dir.id(), &spec)),
                title: match fleet {
                    true => spec.label.clone().unwrap_or_default(),
                    false => naming.title(label, command.as_deref(), &spec.argv),
                },
                dir: dir.path().to_path_buf(),
                ended: false,
            }
        })
        .collect();
    if let Some(archive) = archive {
        sources.extend(
            archive
                .records()
                .into_iter()
                .filter(|record| !seen.contains(&record.session))
                .map(|record| Source {
                    pane: naming.pane(&record.id),
                    title: naming.title(record.label.as_deref(), shown(&record, naming.send_argv), &[]),
                    dir: archive.dir().join(&record.session),
                    ended: true,
                }),
        );
    }
    sources
}

fn tag(node: &Node, session: &SessionNode, op: &ManageOp) -> Result<Value, ManageError> {
    let at = op
        .at
        .as_deref()
        .ok_or_else(|| ManageError::BadRequest("pane.tags needs `at`".into()))?;
    let local = session
        .local_pane(at)
        .ok_or_else(|| ManageError::UnknownTarget(at.to_string()))?;
    let tags =
        crate::tags::checked(op.tags.as_deref().unwrap_or_default()).map_err(ManageError::BadRequest)?;
    node.sessions
        .tags()
        .set(at, tags.clone())
        .map_err(|e| ManageError::BadRequest(format!("cannot keep the tags: {e}")))?;
    let archived = local
        .strip_prefix(kampr_native::PREFIX)
        .map(str::to_string)
        .or_else(|| {
            local
                .strip_prefix(kampr_native::FLEET_PREFIX)
                .map(str::to_ascii_lowercase)
        });
    if let (Some(archive), Some(id)) = (&session.archive, archived)
        && archive.has(&id)
        && let Err(e) = archive.retag(&id, &tags)
    {
        tracing::warn!(pane = at, error = %e, "cannot retag an archived session");
    }
    Ok(json!({ "ok": true }))
}

/// The archive a session node's ended sessions go to: the primary's at `[history] dir`, a named
/// herdr session's fleet runs beside it. `None` with `keep = false`.
pub(crate) fn archive(
    config: &crate::Config,
    state_dir: &std::path::Path,
    session: Option<&str>,
    node_id: &str,
    tags: &Arc<crate::tags::Tags>,
) -> Option<Arc<Archive>> {
    if !config.history.keep {
        return None;
    }
    let mut dir = config.history.dir_in(state_dir);
    if let Some(name) = session {
        dir = dir.join("sessions").join(crate::sessions::dir_name(name));
    }
    let (tags, node_id) = (tags.clone(), node_id.to_string());
    let tags_of: kampr_native::TagsOf = Arc::new(move |local: &str| tags.of(&format!("{node_id}/{local}")));
    match Archive::open(
        dir,
        config.history.max_bytes(),
        config.history.max_age(),
        Some(tags_of),
    ) {
        Ok(archive) => Some(archive),
        Err(e) => {
            tracing::warn!(error = %e, "ended sessions are not kept on this node");
            None
        }
    }
}
