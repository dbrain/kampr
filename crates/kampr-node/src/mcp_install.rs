//! Installing `kampr mcp` into Claude on a node, from a client (docs/28 phase 3): what a person
//! would type at that machine, run there as the node's user.

use crate::manage::ManageOp;
use crate::session::managing::relayed;
use crate::state::Node;
use kampr_core::wire::ErrorCode;
use serde_json::{Value, json};
use std::sync::Arc;

pub const OP: &str = "mcp.install";

/// Claude says this, on stderr with a non-zero exit, when the server is already in its config.
const ALREADY: &str = "already exists";

pub async fn served(node: &Arc<Node>, op: &ManageOp, raw: Value) -> Result<Value, (ErrorCode, String)> {
    if let Some(target) = op.node.as_deref().filter(|t| node.route(t).is_none()) {
        return relayed(node, target, raw).await;
    }
    let binary = node.config.claude.binary().to_string();
    let installed = tokio::task::spawn_blocking(move || install(&binary))
        .await
        .map_err(|e| (ErrorCode::BadRequest, e.to_string()))?
        .map_err(|why| (ErrorCode::BadRequest, why))?;
    Ok(json!({ "t": "managed", "op": OP, "ok": true, "installed": installed }))
}

/// `true` when it was added now, `false` when Claude already had it.
fn install(binary: &str) -> Result<bool, String> {
    // Claude installs itself under the login shell's PATH, which a service manager's lacks.
    let login = kampr_core::login::capture(&kampr_core::login::shell()).unwrap_or_default();
    let claude = kampr_claude::binary::resolve(binary, &login).map_err(|r| r.message)?;
    let kampr = kampr_keep::own_exe().map_err(|e| format!("this node cannot name its own binary: {e}"))?;
    let out = std::process::Command::new(&claude)
        .args(["mcp", "add", "--scope", "user", "kampr", "--"])
        .arg(&kampr)
        .arg("mcp")
        .envs(login)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not run {claude}: {e}"))?;
    if out.status.success() {
        return Ok(true);
    }
    let said = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    match said.contains(ALREADY) {
        true => Ok(false),
        false => Err(format!("claude mcp add failed: {}", said.trim())),
    }
}
