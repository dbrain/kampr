use crate::manage::ManageOp;
use crate::state::Node;
use kampr_copy::{Fault, Source, Target, Wanted};
use kampr_core::wire::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// One end of a copy, as the node that has it resolved it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Seen<T> {
    pub found: T,
    /// Its path as a person reads it, and as a rule about it is kept: from `~` where it is in the
    /// node's home.
    pub shown: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Look {
    From {
        path: String,
    },
    To {
        path: String,
        name: String,
        dir: bool,
        overwrite: bool,
    },
}

pub(super) async fn source(node: &Node, at: &str, path: &str) -> Result<Seen<Source>, Fault> {
    look(node, at, Look::From { path: path.into() }).await
}

pub(super) async fn target(node: &Node, at: &str, wanted: &Wanted<'_>) -> Result<Seen<Target>, Fault> {
    let to = Look::To {
        path: wanted.path.into(),
        name: wanted.name.unwrap_or_default().into(),
        dir: wanted.dir.unwrap_or_default(),
        overwrite: wanted.overwrite,
    };
    look(node, at, to).await
}

async fn look<T: serde::de::DeserializeOwned>(node: &Node, at: &str, look: Look) -> Result<Seen<T>, Fault> {
    let seen = match node.route(at) {
        Some(_) => here(node, look).await?,
        None => {
            let op = json!({ "t": "manage", "op": super::LOOK, "node": at, "copy": look });
            let mut ack = crate::session::managing::relayed(node, at, op)
                .await
                .map_err(|(_, why)| Fault::new(why))?;
            if ack["ok"] != true {
                return Err(Fault::new(ack["message"].as_str().unwrap_or("it would not say")));
            }
            ack["copy"].take()
        }
    };
    serde_json::from_value(seen).map_err(|_| Fault::new("it answered with nothing this hub can read"))
}

/// The answer to a hub's question about a path on this node, or on one further down.
pub(crate) async fn served(node: &Node, op: &ManageOp, raw: Value) -> Result<Value, (ErrorCode, String)> {
    let at = op.node.as_deref().unwrap_or_else(|| node.node_id());
    if node.route(at).is_none() {
        return crate::session::managing::relayed(node, at, raw).await;
    }
    let bad = |why: String| (ErrorCode::BadRequest, why);
    let look = op
        .copy
        .clone()
        .and_then(|copy| serde_json::from_value(copy).ok())
        .ok_or_else(|| bad("file.stat names one end of a copy".into()))?;
    let seen = here(node, look).await.map_err(|fault| bad(fault.0))?;
    Ok(json!({ "t": "managed", "op": op.op, "ok": true, "copy": seen }))
}

/// Off the executor: a directory is walked whole to be measured.
async fn here(node: &Node, look: Look) -> Result<Value, Fault> {
    let home = node.config.journal_home();
    let looked = tokio::task::spawn_blocking(move || {
        let base = Path::new(&home);
        match look {
            Look::From { path } => {
                let found = kampr_copy::source(&path, &home, base)?;
                let shown = shown(&found.path, &home);
                Ok(json!(Seen { found, shown }))
            }
            Look::To {
                path,
                name,
                dir,
                overwrite,
            } => {
                let wanted = Wanted {
                    path: &path,
                    name: Some(&name),
                    dir: Some(dir),
                    overwrite,
                };
                let found = kampr_copy::target(&wanted, &home, base)?;
                let shown = shown(&found.path, &home);
                Ok(json!(Seen { found, shown }))
            }
        }
    });
    looked
        .await
        .unwrap_or_else(|_| Err(Fault::new("it broke off while it looked")))
}

fn shown(path: &Path, home: &Path) -> String {
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    match path.strip_prefix(&home) {
        Ok(below) if below.as_os_str().is_empty() => "~".into(),
        Ok(below) => format!("~/{}", below.display()),
        Err(_) => path.display().to_string(),
    }
}
