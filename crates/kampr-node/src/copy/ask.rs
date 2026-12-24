use super::look::{self, Seen};
use super::tickets::{End, Plan};
use crate::manage::ManageOp;
use crate::session::agents::{Asker, Judged, Refusal, changing, stands};
use crate::state::Node;
use kampr_auth::Role;
use kampr_auth::grants::{Action, Asked};
use kampr_copy::{Fault, Source, Target, Wanted, size};
use kampr_core::wire::{ErrorCode, NodeEntry};
use serde::Deserialize;
use serde_json::{Value, json};

const AGENTS_OWN: &str = "the agent's machine";

#[derive(Deserialize)]
struct Ask {
    from: Place<Source>,
    to: Place<()>,
    #[serde(default)]
    overwrite: bool,
}

/// `node` absent is the machine the agent runs on, which has measured its own end.
#[derive(Deserialize)]
struct Place<T> {
    #[serde(default)]
    node: Option<String>,
    path: String,
    #[serde(default = "nothing")]
    found: Option<T>,
}

fn nothing<T>() -> Option<T> {
    None
}

/// The ack of a `file.copy`: a ticket for a copy that may go ahead, or what it waits for.
///
/// Both ends are looked at before the operator is asked, so that they are asked about the real path
/// and its size and are never asked about a copy that could not be made. A grant that may only look
/// is refused before either is.
pub(crate) async fn ask(node: &Node, asker: &Asker, op: &ManageOp) -> Result<Value, Refusal> {
    let bad = |why: String| Refusal::of(ErrorCode::BadRequest, why);
    let policy = match asker.device.role {
        Role::Agent => Some(changing(node, &asker.device).await?),
        _ => None,
    };
    let ask: Ask = op
        .copy
        .clone()
        .and_then(|copy| serde_json::from_value(copy).ok())
        .ok_or_else(|| bad("file.copy names the two ends of a copy".into()))?;
    let from_node = machine(node, ask.from.node.as_deref())?;
    let to_node = machine(node, ask.to.node.as_deref())?;
    if from_node.is_none() && to_node.is_none() {
        return Err(bad("neither end of that copy is a machine in the herd".into()));
    }
    let from = match &from_node {
        Some(at) => look::source(node, &at.id, &ask.from.path)
            .await
            .map_err(|e| bad(on(&at.name, &e)))?,
        None => Seen {
            found: ask
                .from
                .found
                .ok_or_else(|| bad("the agent's end of the copy was not measured".into()))?,
            shown: ask.from.path,
        },
    };
    let source = from.found;
    let to = match &to_node {
        Some(at) => {
            let wanted = Wanted {
                path: &ask.to.path,
                name: Some(&source.name),
                dir: Some(source.dir),
                overwrite: ask.overwrite,
            };
            let to = look::target(node, &at.id, &wanted)
                .await
                .map_err(|e| bad(on(&at.name, &e)))?;
            if source.bytes > to.found.free {
                return Err(bad(format!(
                    "no space on {}: the copy is {} and {} is free",
                    at.name,
                    size(source.bytes),
                    size(to.found.free)
                )));
            }
            to
        }
        None => Seen {
            found: Target::default(),
            shown: ask.to.path,
        },
    };
    let same_machine = matches!((&from_node, &to_node), (Some(a), Some(b)) if a.id == b.id);
    if same_machine && source.path == to.found.path {
        return Err(bad(format!("{} is both ends of that copy", from.shown)));
    }
    let end = |at: &Option<NodeEntry>, shown: &str| match at {
        Some(at) => (at.name.clone(), plain(shown)),
        None => (AGENTS_OWN.to_string(), plain(shown)),
    };
    let ((from_name, from_shown), (to_name, to_shown)) =
        (end(&from_node, &from.shown), end(&to_node, &to.shown));
    if let Some(policy) = &policy {
        let reads = from_node.as_ref().map(|at| asked(Action::Read, at, &from.shown));
        let writes = to_node.as_ref().map(|at| asked(Action::Write, at, &to.shown));
        let (first, also) = match (writes, reads) {
            (Some(writes), reads) => (writes, reads),
            (None, Some(reads)) => (reads, None),
            (None, None) => return Err(bad("that copy has no ends".into())),
        };
        let files = match source.dir {
            true => format!(", {} files", source.files),
            false => String::new(),
        };
        let over = match to.found.exists {
            true => ", replacing what is there",
            false => "",
        };
        let judged = Judged {
            asked: first,
            also,
            pane: None,
            summary: format!(
                "copy {from_shown} ({}{files}) from {from_name} to {to_shown} on {to_name}{over}",
                size(source.bytes)
            ),
            // Without the size: a log that grew while the operator read the card is the same copy.
            key: Some(
                json!([
                    ask.from.node,
                    from.shown,
                    ask.to.node,
                    to.shown,
                    ask.overwrite,
                    source.dir
                ])
                .to_string(),
            ),
        };
        stands(node, asker, policy, &judged)?;
    }
    let said = json!({
        "from": format!("{from_name}:{from_shown}"),
        "to": format!("{to_name}:{to_shown}"),
        "size": source.bytes,
        "session": asker.session,
    });
    let ticket = node
        .copies
        .allow(Plan {
            device: asker.device.id.clone(),
            from: placed(from_node, source.clone()),
            to: placed(to_node, to.found),
            said,
        })
        .map_err(|e| bad(format!("no ticket could be minted: {e}")))?;
    Ok(json!({ "t": "managed", "op": op.op, "ok": true, "copy": { "ticket": ticket, "source": source } }))
}

fn placed<T>(at: Option<NodeEntry>, found: T) -> End<T> {
    match at {
        Some(at) => End::Node {
            id: at.id,
            name: at.name,
            at: found,
        },
        None => End::Agent,
    }
}

fn asked(action: Action, at: &NodeEntry, shown: &str) -> Asked {
    Asked {
        action,
        node: at.id.clone(),
        cwd: Some(shown.to_string()),
    }
}

fn on(name: &str, fault: &Fault) -> String {
    format!("on {name}: {fault}")
}

/// The agent's own path is its word, and the card it is shown on is a line of text.
fn plain(path: &str) -> String {
    path.replace(char::is_control, "?")
}

/// The machine a copy names, if it can be an end of one.
fn machine(node: &Node, named: Option<&str>) -> Result<Option<NodeEntry>, Refusal> {
    let Some(id) = named else { return Ok(None) };
    let herd = node.herd();
    let Some(at) = herd.node(id) else {
        return Err(Refusal::of(
            ErrorCode::NotFound,
            format!("no machine in the herd is {id}"),
        ));
    };
    if !at.is_reachable() {
        return Err(Refusal::of(
            ErrorCode::NodeOffline,
            format!("{} is offline", at.name),
        ));
    }
    if !at.ops.iter().any(|op| op == super::OP) {
        return Err(Refusal::of(
            ErrorCode::Unsupported,
            format!(
                "{} runs Kampr {}, which is too old to copy files: update it first",
                at.name,
                at.build.as_deref().unwrap_or("of an unknown version")
            ),
        ));
    }
    Ok(Some(at.clone()))
}
