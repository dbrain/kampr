//! docs/37's ops: the pull requests every `gh` in the herd can see, as one list. A machine answers
//! `prs.logins` and `prs.read` for itself; the node a client is on asks them all for `prs.list`.
//! `prs.look` and `prs.one` are the same two halves for one branch's.

mod checkouts;
mod choose;
mod facts;
mod happened;
mod hub;
mod look;
mod one;
mod read;
mod rules;
mod store;
mod watch;

use crate::git::{self, Tools};
use crate::manage::{ManageError, ManageOp};
use crate::state::Node;
pub(crate) use hub::Board;
use serde_json::{Value, json};
use std::sync::Arc;
use store::Level;
pub(crate) use watch::watch;

pub const LOGINS: &str = "prs.logins";
pub const READ: &str = "prs.read";
pub const NEWS: &str = "prs.news";
pub const LIST: &str = "prs.list";
pub const LOOK: &str = "prs.look";
pub const ONE: &str = "prs.one";
pub const WATCH: &str = "prs.watch";
const NOTIFY: &str = "prs.notify";
const SEEN: &str = "prs.seen";

/// Tokens on one machine, which nobody has many of.
const MOST: usize = 32;

/// Changes nothing, so a read-only device and any agent's grant may send it.
pub fn reads(op: &str) -> bool {
    matches!(op, LOGINS | READ | NEWS | LIST | LOOK | ONE | git::WHERE)
}

pub fn is_op(op: &str) -> bool {
    reads(op) || matches!(op, NOTIFY | SEEN)
}

/// What this machine's own `gh` says, or its `git`.
async fn here(tools: Arc<Tools>, op: Value) -> Result<Value, String> {
    let work = move || {
        let ids: Vec<String> = serde_json::from_value(op["args"].clone()).unwrap_or_default();
        match op["op"].as_str() {
            Some(LOGINS) => read::logins(&tools).map(|logins| json!({ "logins": logins })),
            Some(LOOK) => look::look(&tools, &ids).map(|pull| json!({ "pull": pull })),
            Some(git::WHERE) => git::places(&ids).map(|places| json!({ "where": places })),
            _ if ids.is_empty() || ids.len() > MOST => Err("that needs `args`, ids prs.logins gave".into()),
            Some(NEWS) => read::news(&tools, &ids).map(|news| json!({ "news": news })),
            _ => read::read(&tools, &ids).map(|reads| json!({ "reads": reads })),
        }
    };
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err("reading GitHub broke off".into()))
}

pub(crate) async fn run(node: &Node, op: &ManageOp) -> Result<Value, ManageError> {
    let store = &node.prs.store;
    let fresh = op.mode.as_deref() == Some("fresh");
    let changed = match op.op.as_str() {
        LIST => {
            let list = async {
                if fresh {
                    node.prs.tokens(node, true).await;
                }
                node.prs.list(node, fresh).await
            };
            let (pulls, checkouts) = tokio::join!(list, node.prs.checkouts.now(node));
            return Ok(json!({ "pulls": pulls.on(&checkouts) }));
        }
        ONE => {
            let repo = op.name.as_deref().unwrap_or_default();
            let branch = op.args.iter().flatten().next().map_or("", String::as_str);
            let pull = one::one(node, repo, branch, fresh).await;
            return pull
                .map(|pull| json!({ "pull": pull }))
                .map_err(ManageError::BadRequest);
        }
        NOTIFY => {
            let level = match op.mode.as_deref() {
                None => Ok(None),
                Some("named") => Ok(Some(Level::Named)),
                Some("list") => Ok(Some(Level::List)),
                Some("muted") => Ok(Some(Level::Muted)),
                Some(other) => Err(format!("{other:?} is not named, list or muted")),
            };
            level.and_then(|level| store.set(op.name.as_deref().unwrap_or_default(), level))
        }
        SEEN => {
            let urls = op.args.as_deref().unwrap_or_default();
            let kept = store.look(urls, kampr_auth::now());
            node.auto.looked(node, urls);
            kept
        }
        name => {
            let asked = json!({ "op": name, "args": op.args });
            return here(node.sessions.git().clone(), asked)
                .await
                .map_err(ManageError::BadRequest);
        }
    };
    changed.map_err(ManageError::BadRequest)?;
    node.prs.stir();
    Ok(json!({}))
}
