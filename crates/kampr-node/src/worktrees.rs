//! `worktree.list` and `worktree.remove`, on Kampr's side and on herdr's.

use crate::git_worktrees::{self, Held, Tree};
use crate::manage::{ManageError, ManageOp, Manager};
use kampr_native::PREFIX;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::sync::Semaphore;

/// `git status` runs at once, whoever asked: each reads a whole checkout.
static STATUSES: Semaphore = Semaphore::const_new(8);

fn failed(e: anyhow::Error) -> ManageError {
    ManageError::BadRequest(format!("{e:#}"))
}

pub(crate) async fn off_loop<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ManageError> + Send + 'static,
) -> Result<T, ManageError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ManageError::BadRequest(e.to_string()))?
}

fn path_of(op: &ManageOp) -> Result<PathBuf, ManageError> {
    op.path
        .as_deref()
        .filter(|p| Path::new(p).is_absolute())
        .map(PathBuf::from)
        .ok_or_else(|| ManageError::BadRequest("worktree.remove needs the `path` of a worktree".into()))
}

/// Refused unless it is a linked worktree git lists, and clean or `force`d.
fn removable(path: &Path, repo: Option<&str>, force: bool) -> Result<(PathBuf, Tree), ManageError> {
    let (main, tree) = git_worktrees::linked(path, repo.map(Path::new)).map_err(failed)?;
    if !force {
        let held = git_worktrees::held(&main, &tree).map_err(failed)?;
        if held.at_stake() {
            return Err(ManageError::WorktreeDirty(held.refusal()));
        }
    }
    Ok((main, tree))
}

impl Manager<'_> {
    pub(crate) async fn worktree_list(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let cwd = op
            .cwd
            .clone()
            .or_else(|| {
                let pane = self.native_target(op).filter(|l| l.starts_with(PREFIX))?;
                self.native?.cwd_of(&pane)
            })
            .ok_or_else(|| {
                ManageError::BadRequest("worktree.list needs a `cwd` in a git repository".into())
            })?;
        let mut trees = described(cwd).await?;
        for tree in &mut trees {
            let open = self
                .native
                .map(|n| n.running_in(Path::new(tree["path"].as_str().unwrap_or_default())))
                .unwrap_or_default();
            if let Some(pane) = open.into_iter().find_map(|(pane, _)| pane) {
                tree["open"] = json!(pane);
            }
        }
        Ok(json!({ "worktrees": trees }))
    }

    pub(crate) async fn worktree_remove(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let path = path_of(op)?;
        let force = op.force == Some(true);
        self.nobody_in(&path, None).await?;
        let repo = op.cwd.clone();
        off_loop(move || {
            let (main, tree) = removable(&path, repo.as_deref(), force)?;
            git_worktrees::remove(&main, &tree, force).map_err(failed)
        })
        .await?;
        Ok(json!({ "ok": true }))
    }

    /// herdr's list names the workspace open on each, and nothing of what has changed in it (#718).
    pub(crate) async fn herdr_worktree_list(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let snapshot = self
            .herdr
            .snapshot()
            .await
            .map_err(|e| ManageError::Herdr(e.to_string()))?;
        let cwd = match (&op.cwd, op.at.as_deref()) {
            (Some(cwd), _) => cwd.clone(),
            (None, Some(at)) => {
                let local = at.rsplit_once('/').map_or(at, |(_, local)| local);
                snapshot
                    .panes
                    .iter()
                    .find(|p| p.pane_id == local)
                    .and_then(|p| p.cwd.clone())
                    .ok_or_else(|| ManageError::UnknownTarget(at.to_string()))?
            }
            (None, None) => {
                return Err(ManageError::BadRequest(
                    "worktree.list needs a `cwd` in a git repository".into(),
                ));
            }
        };
        let reply = self.call("worktree.list", json!({ "cwd": cwd })).await?;
        let mut trees = described(cwd).await?;
        for tree in &mut trees {
            let open = open_in(&reply, &tree["path"]).and_then(|id| {
                snapshot
                    .panes
                    .iter()
                    .find(|p| p.workspace_id == id)
                    .map(|p| p.pane_id.clone())
            });
            if let Some(pane) = open {
                tree["open"] = json!(pane);
            }
        }
        Ok(json!({ "worktrees": trees }))
    }

    /// herdr removes a worktree by the workspace open on it, which closes with it, and has no way to
    /// remove one nothing is open on (#718); git does that one.
    pub(crate) async fn herdr_worktree_remove(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let path = path_of(op)?;
        let force = op.force == Some(true);
        let (main, tree) = off_loop({
            let (path, repo) = (path.clone(), op.cwd.clone());
            move || removable(&path, repo.as_deref(), force)
        })
        .await?;
        let reply = self.call("worktree.list", json!({ "cwd": main })).await?;
        let open = open_in(&reply, &json!(tree.path));
        self.nobody_in(&path, open).await?;
        match open.filter(|_| !tree.gone()) {
            Some(workspace) => {
                self.call(
                    "worktree.remove",
                    json!({ "workspace_id": workspace, "force": force }),
                )
                .await?;
            }
            None => off_loop(move || git_worktrees::remove(&main, &tree, force).map_err(failed)).await?,
        }
        Ok(json!({ "ok": true }))
    }

    /// `closing` is the herdr workspace that goes with the worktree, whose panes do not stand in the
    /// way of it. A herdr that is not running has no pane anywhere, so none is woken to ask; one that
    /// is and does not answer may have a pane in it.
    async fn nobody_in(&self, path: &Path, closing: Option<&str>) -> Result<(), ManageError> {
        let mut inside: Vec<String> = self
            .native
            .map(|n| n.running_in(path))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        let snapshot = match self.provider.enabled() {
            true => match self.herdr.snapshot().await {
                Ok(snapshot) => Some(snapshot),
                Err(e) if kampr_herdr::not_running(&e) => None,
                Err(e) => {
                    return Err(ManageError::Herdr(format!(
                        "herdr could not say what is running in this worktree: {e}"
                    )));
                }
            },
            false => None,
        };
        if let Some(snapshot) = snapshot
            && let Ok(dir) = path.canonicalize()
        {
            inside.extend(
                snapshot
                    .panes
                    .iter()
                    .filter(|p| closing != Some(p.workspace_id.as_str()))
                    .filter(|p| {
                        p.cwd
                            .as_deref()
                            .and_then(|c| Path::new(c).canonicalize().ok())
                            .is_some_and(|c| c.starts_with(&dir))
                    })
                    .map(|p| p.label.clone().unwrap_or_else(|| p.pane_id.clone())),
            );
        }
        match inside.as_slice() {
            [] => Ok(()),
            names => Err(ManageError::BadRequest(format!(
                "{} {} still running in this worktree; close {} first",
                names.join(", "),
                if names.len() == 1 { "is" } else { "are" },
                if names.len() == 1 { "it" } else { "them" },
            ))),
        }
    }
}

/// The herdr workspace open on a worktree, in herdr's own list.
fn open_in<'a>(listed: &'a Value, path: &Value) -> Option<&'a str> {
    let trees = listed["worktrees"].as_array()?;
    let tree = trees.iter().find(|t| &t["path"] == path)?;
    tree["open_workspace_id"].as_str()
}

async fn described(cwd: String) -> Result<Vec<Value>, ManageError> {
    let trees = off_loop(move || git_worktrees::list(Path::new(&cwd)).map_err(failed)).await?;
    let Some(main) = trees.first().map(|t| t.path.clone()) else {
        return Ok(Vec::new());
    };
    let reading: Vec<_> = trees
        .iter()
        .cloned()
        .map(|tree| {
            let main = main.clone();
            tokio::spawn(async move {
                let _turn = STATUSES.acquire().await.expect("never closed");
                off_loop(move || git_worktrees::held(&main, &tree).map_err(failed)).await
            })
        })
        .collect();
    let mut out = Vec::new();
    for (tree, held) in trees.iter().zip(reading) {
        let held = held.await.ok().and_then(Result::ok).unwrap_or_default();
        out.push(entry(tree, &held));
    }
    Ok(out)
}

fn entry(tree: &Tree, held: &Held) -> Value {
    let mut entry = json!({
        "path": tree.path,
        "branch": tree.branch,
        "main": tree.main,
        "dirty": held.files > 0,
    });
    if tree.gone() {
        entry["gone"] = json!(true);
    }
    if held.commits > 0 {
        entry["commits"] = json!(held.commits);
    }
    if let Some(ignored) = held.ignored_list().filter(|_| !tree.main) {
        entry["ignored"] = json!(ignored);
    }
    entry
}
