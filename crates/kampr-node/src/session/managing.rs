//! What becomes of a manage op once it has been allowed: run on this node, or handed to the peer that
//! has what it is about.

use crate::manage::{self, ManageError, ManageOp, Managed, Manager, Settle};
use crate::sessions::SessionNode;
use crate::state::Node;
use kampr_core::wire::ErrorCode;
use serde_json::{Value, json};

pub(super) struct Ran {
    pub reply: Value,
    pub settle: Option<Settle>,
    pub ack: Value,
}

/// `op` run here, for a device called `device`.
pub(super) async fn run(
    node: &Node,
    session: &SessionNode,
    device: &str,
    op: &ManageOp,
) -> Result<Ran, ManageError> {
    if op.op == crate::asking::OP {
        let press = crate::asking::Press {
            pane: op.at.as_deref().unwrap_or_default(),
            id: op.id.as_deref().unwrap_or_default(),
            key: op.key.as_deref().unwrap_or_default(),
            text: op.text.as_deref(),
        };
        crate::asking::answer(node, &press)
            .await
            .map_err(|(_, why)| ManageError::BadRequest(why))?;
        return Ok(Ran {
            reply: Value::Null,
            settle: None,
            ack: json!({ "t": "managed", "op": op.op, "ok": true }),
        });
    }
    let primary = node.primary();
    let claude_settings = node.hooks.launch_settings();
    let journals = node.journals();
    let manager = Manager {
        herdr: &session.herdr,
        node_id: &session.node_id,
        binary: &node.config.herdr.binary,
        holds: &node.holds,
        fleet: &session.fleet,
        provider: &session.provider,
        // A native session is the machine's, so one shown beside a pane of a named herdr
        // session is still created by the primary's provider and named under its id.
        native: primary.native.as_ref(),
        muffit: primary.muffit.as_ref(),
        claude: primary.claude.as_ref(),
        journals: &journals,
        muffit_tui: node.config.muffit.tui_command(),
        docker: primary.docker.as_ref(),
        holder: &kampr_keep::view_holder(device),
        config: &node.config,
        claude_settings: claude_settings.as_deref(),
        tags: node.sessions.tags(),
    };
    let beside_herdr = |reply| Managed { reply, settle: None };
    let Managed { reply, settle } = match op.op.as_str() {
        name if crate::history::is_history_op(name) => {
            beside_herdr(crate::history::run(node, session, op).await?)
        }
        name if crate::git::is_git_op(name) => {
            beside_herdr(crate::git::write(node.sessions.git().clone(), op).await?)
        }
        name if crate::away::is_away_op(name) => beside_herdr(crate::away::run(node, session, op).await?),
        name if crate::prs::is_op(name) => beside_herdr(crate::prs::run(node, op).await?),
        _ => manager.run(op).await?,
    };
    // A session is named rather than addressed, so its name is the id; everything
    // else herdr creates is a container this node qualifies with its own id. A Kampr
    // session is the machine's, so it is named under the primary whatever was asked.
    let id = match reply["session"].as_str() {
        Some(name) => Some(name.to_string()),
        None => manage::created_id(&op.op, &reply).map(|id| {
            let owner = match op.op.as_str() {
                "native.create" | "muffit.create" => &primary,
                _ if id.starts_with(kampr_native::PREFIX) => &primary,
                _ => session,
            };
            owner.global_pane(&id)
        }),
    };
    let mut ack = json!({ "t": "managed", "op": op.op, "ok": true });
    if let Some(id) = id {
        ack["id"] = json!(id);
    }
    if op.op == "layout.export" {
        ack["layout"] = reply["layout"].clone();
    }
    // What the op measured, which is not the same thing as whether it ran. `pane.size`
    // claims the PTY, resizes, releases and then *checks* — and an ack that carried
    // only `ok` said `true` about a resize herdr had already taken back (#19).
    for (field, value) in manage::measured(&op.op, &reply) {
        ack[field] = value;
    }
    let trees = ack.get_mut("worktrees").and_then(Value::as_array_mut);
    for tree in trees.into_iter().flatten() {
        if let Some(open) = tree["open"].as_str() {
            let owner = if open.starts_with(kampr_native::PREFIX) {
                &primary
            } else {
                session
            };
            tree["open"] = json!(owner.global_pane(open));
        }
    }
    Ok(Ran { reply, settle, ack })
}

/// The ack of an op answered off the loop, run here or on the peer it names.
pub(crate) async fn served(
    node: &Node,
    device: &str,
    op: &ManageOp,
    raw: Value,
) -> Result<Value, (ErrorCode, String)> {
    let target = op.at.as_deref().or(op.node.as_deref());
    let session = match target.map(|t| (t, node.route(t))) {
        Some((_, Some(session))) => session,
        Some((target, None)) => return relayed(node, target, raw).await,
        None => node.primary(),
    };
    match run(node, &session, device, op).await {
        Ok(ran) => Ok(ran.ack),
        Err(e) => Err((e.code(), e.to_string())),
    }
}

/// A peer's `managed`, under the hub's own `rid` for it.
pub(crate) async fn relayed(node: &Node, target: &str, mut raw: Value) -> Result<Value, (ErrorCode, String)> {
    if let Some(object) = raw.as_object_mut() {
        object.remove("rid");
    }
    node.peers.manage(target, raw).await.map_err(|e| match e {
        kampr_mesh::RelayError::Unknown(_) => (
            ErrorCode::UnknownPane,
            format!("{target} is not on a node this herd serves"),
        ),
        e => (e.code(), e.to_string()),
    })
}
