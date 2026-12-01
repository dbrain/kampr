//! `native.move` and `native.swap`: where a Kampr session stands among the others. Each rewrites
//! the node's own layout and the session's spec, and no PTY is touched.

use crate::manage::{ManageError, ManageOp, Manager};
use kampr_core::tile::{Split, ratio};
use kampr_native::{NativeProvider, PREFIX, WORKSPACE_PREFIX};
use serde_json::{Value, json};

fn failed(e: anyhow::Error) -> ManageError {
    ManageError::BadRequest(format!("{e:#}"))
}

impl Manager<'_> {
    pub(crate) fn move_native(
        &self,
        op: &ManageOp,
        pane: &str,
        native: &NativeProvider,
    ) -> Result<Value, ManageError> {
        match (&op.beside, &op.workspace) {
            (Some(_), Some(_)) => {
                return Err(ManageError::BadRequest(
                    "native.move takes `beside` or `workspace`, not both: beside a session is its workspace"
                        .into(),
                ));
            }
            (Some(beside), None) => {
                let beside = self.neighbour(op, beside, pane, native)?;
                let split = match op.direction.as_deref() {
                    None => Split::Right,
                    Some(d) => Split::parse(d).ok_or_else(|| {
                        ManageError::BadRequest(format!("direction must be right or down, not {d:?}"))
                    })?,
                };
                native
                    .move_beside(pane, &beside, split, ratio(op.ratio.unwrap_or(0.5)))
                    .map_err(failed)?;
            }
            (None, Some(wanted)) => {
                let workspace = match wanted {
                    Some(wanted) => Some(self.workspace_named(native, wanted)?),
                    None => None,
                };
                if native.workspace_of(pane) != workspace {
                    native.stand_alone(pane, workspace).map_err(failed)?;
                }
            }
            (None, None) => {
                if !native.split_up(pane) {
                    return Err(ManageError::BadRequest(format!("{pane} is not in a split")));
                }
                native
                    .stand_alone(pane, native.workspace_of(pane))
                    .map_err(failed)?;
            }
        }
        Ok(json!({ "ok": true }))
    }

    pub(crate) fn swap_native(
        &self,
        op: &ManageOp,
        pane: &str,
        native: &NativeProvider,
    ) -> Result<Value, ManageError> {
        let with = op.with.as_deref().ok_or_else(|| {
            ManageError::BadRequest("native.swap needs `with`, the session to trade places with".into())
        })?;
        let with = self.neighbour(op, with, pane, native)?;
        if !native.split_up(pane) && !native.split_up(&with) {
            return Err(ManageError::BadRequest("neither session is in a split".into()));
        }
        native.swap(pane, &with).map_err(failed)?;
        Ok(json!({ "ok": true }))
    }

    /// Another session of this machine's, by its global id.
    fn neighbour(
        &self,
        op: &ManageOp,
        id: &str,
        pane: &str,
        native: &NativeProvider,
    ) -> Result<String, ManageError> {
        let local = id
            .strip_prefix(self.node_id)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|local| local.starts_with(PREFIX) && native.session(local).is_some())
            .ok_or_else(|| ManageError::BadRequest(format!("{id} is not a Kampr session on this machine")))?;
        match local == pane {
            true => Err(ManageError::BadRequest(format!(
                "{} needs a session other than itself",
                op.op
            ))),
            false => Ok(local.to_string()),
        }
    }

    /// A workspace by its id on the wire, its own id or its name; a new name makes one.
    pub(crate) fn workspace_named(
        &self,
        native: &NativeProvider,
        wanted: &str,
    ) -> Result<String, ManageError> {
        let local = wanted
            .strip_prefix(self.node_id)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|rest| rest.starts_with(WORKSPACE_PREFIX))
            .unwrap_or(wanted);
        native.resolve_workspace(local).map_err(failed)
    }
}
