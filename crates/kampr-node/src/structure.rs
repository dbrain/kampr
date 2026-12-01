//! herdr's structure ops on Kampr sessions: workspaces, tabs, agents, worktrees and layouts kept by
//! the node, so herdr is the optional extra rather than the only way to have any (docs/17).

use crate::git_worktrees::git;
use crate::hooks::launch;
use crate::manage::{ManageError, ManageOp, Manager, native_argv, native_geometry};
use crate::worktrees::off_loop;
use kampr_core::tile::{Split, WHOLE, ratio};
use kampr_native::{LayoutNode, NativeProvider, NewSession, PREFIX, TAB_PREFIX, WORKSPACE_PREFIX};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const OPS: &[&str] = &[
    "workspace.create",
    "tab.create",
    "agent.start",
    "worktree.create",
    "worktree.open",
    "worktree.list",
    "worktree.remove",
    "layout.export",
    "layout.apply",
];

/// The harnesses Kampr reads the conversations of, by the binary each is started as.
const AGENTS: &[&str] = &[
    kampr_journal::claude::AGENT,
    kampr_journal::codex::AGENT,
    kampr_journal::omp::AGENT,
    kampr_journal::agy::AGENT,
];

/// The agents `agent.start` can run here, by where each resolves on the node's PATH.
pub fn native_agents(config: &crate::Config) -> Vec<(String, PathBuf)> {
    let configured = Some(config.fleet.path.clone()).filter(|p| !p.is_empty());
    let Some(path) = kampr_fleet::fleet_path(configured) else {
        return Vec::new();
    };
    AGENTS
        .iter()
        .filter_map(|kind| Some((kind.to_string(), resolve(&path.value, kind)?)))
        .collect()
}

fn resolve(path: &str, name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    path.split(':')
        .filter(|entry| !entry.is_empty())
        .map(|entry| Path::new(entry).join(name))
        .find(|candidate| {
            std::fs::metadata(candidate).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

fn failed(e: anyhow::Error) -> ManageError {
    ManageError::BadRequest(format!("{e:#}"))
}

impl Manager<'_> {
    /// Kampr first: an op naming nothing of herdr's is Kampr's even where herdr is on, and a
    /// client reaches herdr by saying so.
    pub(crate) fn kampr_structure(&self, op: &ManageOp) -> bool {
        if self.native.is_none() || !OPS.contains(&op.op.as_str()) {
            return false;
        }
        match op.provider.as_deref() {
            Some("herdr") => false,
            Some("native") => true,
            _ => op.at.is_none() || self.native_target(op).is_some(),
        }
    }

    pub(crate) async fn structure_op(&self, op: &ManageOp) -> Result<Value, ManageError> {
        let native = self
            .native
            .ok_or_else(|| ManageError::BadRequest("this node does not keep native sessions".into()))?;
        match op.op.as_str() {
            "workspace.create" => {
                let name = op
                    .label
                    .clone()
                    .filter(|l| !l.trim().is_empty())
                    .or_else(|| op.cwd.as_deref().and_then(base_name))
                    .unwrap_or_else(|| "workspace".to_string());
                let workspace = native.new_workspace(&name).map_err(failed)?;
                let pane = self
                    .start(
                        native,
                        op,
                        native_argv(op, self.claude_settings),
                        op.cwd.clone(),
                        Some(&workspace),
                    )
                    .await?;
                Ok(
                    json!({ "pane": { "pane_id": pane }, "workspace_id": format!("{WORKSPACE_PREFIX}{workspace}") }),
                )
            }
            "tab.create" => {
                let workspace = self
                    .workspace_at(native, op)?
                    .ok_or_else(|| ManageError::BadRequest("tab.create needs a workspace".into()))?;
                let pane = self
                    .start(
                        native,
                        op,
                        native_argv(op, self.claude_settings),
                        op.cwd.clone(),
                        Some(&workspace),
                    )
                    .await?;
                Ok(json!({ "pane": { "pane_id": pane }, "tab_id": kampr_native::tab_of(&pane) }))
            }
            "agent.start" => self.agent(native, op).await,
            "worktree.create" => self.worktree_create(native, op).await,
            "worktree.list" => self.worktree_list(op).await,
            "worktree.remove" => self.worktree_remove(op).await,
            "worktree.open" => {
                let path = op
                    .path
                    .as_deref()
                    .filter(|p| Path::new(p).is_dir())
                    .ok_or_else(|| {
                        ManageError::BadRequest("worktree.open needs the `path` of a worktree".into())
                    })?;
                let branch = off_loop({
                    let path = PathBuf::from(path);
                    move || git(&path, &["branch", "--show-current"]).map_err(failed)
                })
                .await
                .ok();
                let name = branch
                    .filter(|b| !b.is_empty())
                    .or_else(|| base_name(path))
                    .unwrap_or_else(|| "worktree".to_string());
                let workspace = self.workspace_asked(native, op)?;
                self.start_in(native, op, &name, path, workspace).await
            }
            "layout.export" => {
                let tab = self.tab_at(native, op)?;
                let tree = native
                    .tab(&tab)
                    .ok_or_else(|| ManageError::UnknownTarget(op.at.clone().unwrap_or_default()))?;
                Ok(json!({ "layout": { "root": exported(native, &tree) } }))
            }
            "layout.apply" => self.apply(native, op).await,
            other => Err(ManageError::Unsupported(other.to_string())),
        }
    }

    /// `rename` and `close` on a workspace or a tab of Kampr sessions.
    pub(crate) fn container_op(
        &self,
        native: &NativeProvider,
        op: &ManageOp,
        local: &str,
    ) -> Result<Value, ManageError> {
        let members = match local.strip_prefix(WORKSPACE_PREFIX) {
            Some(id) => {
                if op.op == "rename" {
                    let label = op
                        .label
                        .as_deref()
                        .filter(|l| !l.trim().is_empty())
                        .ok_or_else(|| ManageError::BadRequest("a workspace needs a name".into()))?;
                    if !native.rename_workspace(id, label).map_err(failed)? {
                        return Err(ManageError::UnknownTarget(local.to_string()));
                    }
                    return Ok(json!({ "ok": true }));
                }
                native.workspace_members(id)
            }
            None => native.tab_members(local),
        };
        if op.op != "close" {
            return Err(ManageError::BadRequest(format!(
                "{} does not apply to {local}",
                op.op
            )));
        }
        if members.is_empty() {
            return Err(ManageError::UnknownTarget(local.to_string()));
        }
        for pane in members {
            native.close(&pane).map_err(failed)?;
        }
        Ok(json!({ "ok": true }))
    }

    async fn start(
        &self,
        native: &NativeProvider,
        op: &ManageOp,
        argv: Vec<String>,
        cwd: Option<String>,
        workspace: Option<&str>,
    ) -> Result<String, ManageError> {
        let (cols, rows) = native_geometry(op)?;
        native
            .create(NewSession {
                argv,
                cwd,
                cols,
                rows,
                workspace: workspace.map(str::to_string),
                ..NewSession::default()
            })
            .await
            .map_err(failed)
    }

    fn local_at(&self, op: &ManageOp) -> Option<String> {
        self.native_target(op)
    }

    /// The workspace an op names outright: `at` being one, or `workspace`.
    fn workspace_asked(&self, native: &NativeProvider, op: &ManageOp) -> Result<Option<String>, ManageError> {
        let at = self.local_at(op).filter(|l| l.starts_with(WORKSPACE_PREFIX));
        match at.as_deref().or(op.named_workspace()) {
            Some(wanted) => self.workspace_named(native, wanted).map(Some),
            None => Ok(None),
        }
    }

    /// The workspace an op is aimed at: one it names, or that of the tab or session `at` is.
    fn workspace_at(&self, native: &NativeProvider, op: &ManageOp) -> Result<Option<String>, ManageError> {
        if let Some(asked) = self.workspace_asked(native, op)? {
            return Ok(Some(asked));
        }
        Ok(self.local_at(op).and_then(|local| {
            let pane = match local.starts_with(TAB_PREFIX) {
                true => native.tab_members(&local).into_iter().next()?,
                false => local,
            };
            native.workspace_of(&pane)
        }))
    }

    fn tab_at(&self, native: &NativeProvider, op: &ManageOp) -> Result<String, ManageError> {
        let local = self
            .local_at(op)
            .ok_or_else(|| ManageError::BadRequest(format!("{} needs a tab", op.op)))?;
        Ok(match local.starts_with(PREFIX) {
            true => native.tab_of_pane(&local),
            false => local,
        })
    }

    async fn agent(&self, native: &NativeProvider, op: &ManageOp) -> Result<Value, ManageError> {
        let kind = op
            .kind
            .as_deref()
            .ok_or_else(|| ManageError::BadRequest("agent.start needs a kind".into()))?;
        let binary = native_agents(self.config)
            .into_iter()
            .find_map(|(k, path)| (k == kind).then_some(path))
            .ok_or_else(|| ManageError::BadRequest(format!("{kind} is not installed on this node")))?;
        let mut argv = vec![binary.display().to_string()];
        argv.extend(launch::args(
            kind,
            op.args.clone().unwrap_or_default(),
            self.claude_settings,
        ));
        let at = self.local_at(op).filter(|l| l.starts_with(PREFIX));
        let split = match op.direction.as_deref() {
            None => None,
            Some(d) => Some(Split::parse(d).ok_or_else(|| {
                ManageError::BadRequest(format!("direction must be right or down, not {d:?}"))
            })?),
        };
        let beside = match (split, &at) {
            (Some(split), Some(at)) => Some((at.clone(), split)),
            (Some(_), None) => {
                return Err(ManageError::BadRequest(
                    "a direction needs `at`, the session to start beside".into(),
                ));
            }
            (None, _) => None,
        };
        let cwd = op.cwd.clone().or_else(|| native.cwd_of(at.as_deref()?));
        let workspace = self.workspace_at(native, op)?;
        let pane = self.start(native, op, argv, cwd, workspace.as_deref()).await?;
        if let Some((at, split)) = beside {
            native.split(&at, &pane, split, WHOLE / 2).map_err(failed)?;
        }
        Ok(json!({ "pane": { "pane_id": pane } }))
    }

    async fn worktree_create(&self, native: &NativeProvider, op: &ManageOp) -> Result<Value, ManageError> {
        let branch = op
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .ok_or_else(|| ManageError::BadRequest("worktree.create needs a branch".into()))?;
        let cwd = op
            .cwd
            .clone()
            .or_else(|| {
                let pane = self.local_at(op).filter(|l| l.starts_with(PREFIX))?;
                native.cwd_of(&pane)
            })
            .ok_or_else(|| {
                ManageError::BadRequest("worktree.create needs a `cwd` in a git repository".into())
            })?;
        let workspace = self.workspace_asked(native, op)?;
        let at = off_loop({
            let (under, branch, base) = (
                self.config.native.worktrees_dir(),
                branch.to_string(),
                op.base.clone(),
            );
            move || check_out(Path::new(&cwd), &under, &branch, base.as_deref()).map_err(failed)
        })
        .await?;
        self.start_in(native, op, branch, &at, workspace).await
    }

    /// A session in a worktree, labelled for it: loose unless the op named a workspace.
    async fn start_in(
        &self,
        native: &NativeProvider,
        op: &ManageOp,
        name: &str,
        path: &str,
        workspace: Option<String>,
    ) -> Result<Value, ManageError> {
        let (cols, rows) = native_geometry(op)?;
        let label = op.label.clone().filter(|l| !l.trim().is_empty());
        let pane = native
            .create(NewSession {
                argv: native_argv(op, self.claude_settings),
                cwd: Some(path.to_string()),
                label: Some(label.unwrap_or_else(|| name.to_string())),
                cols,
                rows,
                workspace,
                ..NewSession::default()
            })
            .await
            .map_err(failed)?;
        Ok(json!({ "pane": { "pane_id": pane }, "path": path }))
    }

    async fn apply(&self, native: &NativeProvider, op: &ManageOp) -> Result<Value, ManageError> {
        let layout = op
            .layout
            .as_ref()
            .ok_or_else(|| ManageError::BadRequest("layout.apply needs a layout".into()))?;
        let root = layout.get("root").unwrap_or(layout);
        let workspace = self.workspace_at(native, op)?;
        let mut made = Vec::new();
        let tree = Box::pin(self.build(native, op, root, workspace.as_deref(), &mut made)).await;
        let tree = match tree {
            Ok(tree) => tree,
            Err(e) => {
                for pane in &made {
                    let _ = native.close(pane);
                }
                return Err(e);
            }
        };
        let tab = native.place(tree).map_err(failed)?;
        Ok(json!({ "pane": { "pane_id": made[0] }, "tab_id": tab, "panes": made }))
    }

    async fn build(
        &self,
        native: &NativeProvider,
        op: &ManageOp,
        node: &Value,
        workspace: Option<&str>,
        made: &mut Vec<String>,
    ) -> Result<LayoutNode, ManageError> {
        match node["type"].as_str() {
            Some("pane") => {
                let argv = match node["command"].as_str().filter(|c| !c.trim().is_empty()) {
                    Some(line) => vec![kampr_core::login::shell(), "-lc".into(), line.to_string()],
                    None => vec![kampr_core::login::shell(), "-l".into()],
                };
                let cwd = node["cwd"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| op.cwd.clone());
                let pane = self.start(native, op, argv, cwd, workspace).await?;
                made.push(pane.clone());
                Ok(LayoutNode::Pane { pane })
            }
            Some("split") => {
                let split = node["direction"]
                    .as_str()
                    .and_then(Split::parse)
                    .ok_or_else(|| ManageError::BadRequest(format!("a split needs right or down: {node}")))?;
                let first = Box::pin(self.build(native, op, &node["first"], workspace, made)).await?;
                let second = Box::pin(self.build(native, op, &node["second"], workspace, made)).await?;
                Ok(LayoutNode::Split {
                    split,
                    ratio: ratio(node["ratio"].as_f64().unwrap_or(0.5)),
                    first: Box::new(first),
                    second: Box::new(second),
                })
            }
            _ => Err(ManageError::BadRequest(format!(
                "a layout node needs a type: {node}"
            ))),
        }
    }
}

/// A worktree for `branch`, made if it has to be, at `<under>/<repo>/<branch>`.
fn check_out(cwd: &Path, under: &Path, branch: &str, base: Option<&str>) -> anyhow::Result<String> {
    let repo = PathBuf::from(git(cwd, &["rev-parse", "--show-toplevel"])?);
    let path = under
        .join(base_name(&repo.display().to_string()).unwrap_or_else(|| "repo".into()))
        .join(branch.replace('/', "-"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let at = path.display().to_string();
    let exists = git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok();
    let mut args = vec!["worktree", "add"];
    match exists {
        true => args.extend([at.as_str(), branch]),
        false => {
            args.extend(["-b", branch, at.as_str()]);
            args.extend(base);
        }
    }
    git(&repo, &args)?;
    Ok(at)
}

/// herdr's `layout.export` shape (#47), with each leaf's directory and command so an apply can
/// start the same thing again.
fn exported(native: &NativeProvider, node: &LayoutNode) -> Value {
    match node {
        LayoutNode::Pane { pane } => {
            let spec = native.session(pane).and_then(|s| s.spec().ok());
            let mut leaf = json!({ "type": "pane", "pane_id": pane });
            if let Some(spec) = spec {
                leaf["cwd"] = json!(spec.cwd);
                leaf["command"] = json!(command_of(&spec.argv));
            }
            leaf
        }
        LayoutNode::Split {
            split,
            ratio,
            first,
            second,
        } => json!({
            "type": "split",
            "direction": split,
            "ratio": f64::from(*ratio) / f64::from(WHOLE),
            "first": exported(native, first),
            "second": exported(native, second),
        }),
    }
}

/// What a session was started with, as the line an apply hands a login shell; `None` for the
/// login shell itself.
fn command_of(argv: &[String]) -> Option<String> {
    match argv {
        [_, flag, line] if flag == "-lc" => Some(line.clone()),
        [_, flag] if flag == "-l" => None,
        argv => Some(argv.join(" ")),
    }
}

fn base_name(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
}
