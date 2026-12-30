//! Doing what a rule says (docs/38 §2).

use super::fact::Fact;
use super::herd::pane_title;
use super::rule::{Act, Rule, filled};
use crate::herd::HerdModel;
use crate::manage::ManageOp;
use crate::state::Node;
use kampr_core::wire::ErrorCode;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// A run's cohort says which rule it is, so what comes of it can be told from what a person started.
const COHORT: &str = "auto-";
const TAG: &str = "automation";
/// Longer than an op is given across the mesh, so its own answer is what says how it went.
const ANSWERS_IN: Duration = Duration::from_secs(150);

pub enum Stopped {
    /// Its machine is not there, and nothing was done.
    Offline(String),
    /// It did not happen, so it may be tried again.
    Failed(String),
    /// Nobody can say whether it happened.
    Unknown(String),
}

pub fn cohort(rule: &str) -> String {
    format!("{COHORT}{rule}-{}", ulid::Ulid::generate())
}

/// The rule a run's cohort names.
pub fn rule_of(cohort: &str) -> Option<&str> {
    Some(cohort.strip_prefix(COHORT)?.rsplit_once('-')?.0)
}

fn machine(herd: &HerdModel, id: &str) -> String {
    herd.node(id)
        .map_or_else(|| id.to_string(), |node| node.name.clone())
}

fn session(herd: &HerdModel, id: &str) -> String {
    herd.pane(id)
        .map_or_else(|| "an agent that has gone".into(), pane_title)
}

fn shown(text: &str, fact: &Fact) -> String {
    filled(text, fact).unwrap_or_else(|_| text.to_string())
}

pub fn said(rule: &Rule, fact: &Fact, herd: &HerdModel) -> String {
    let each = rule.acts.iter().filter_map(|act| match act {
        Act::Notify => None,
        Act::Run { node, args, .. } => {
            let words: Vec<String> = args.iter().map(|arg| shown(arg, fact)).collect();
            Some(format!("Run {} on {}", words.join(" "), machine(herd, node)))
        }
        Act::Prompt { pane, text } => Some(format!("Tell {}: {}", session(herd, pane), shown(text, fact))),
    });
    let each: Vec<String> = each.collect();
    match each.is_empty() {
        true => "Notify you".into(),
        false => each.join(", then "),
    }
}

/// The machines a rule's actions are for.
pub fn targets(rule: &Rule) -> impl Iterator<Item = &str> {
    rule.acts.iter().filter_map(|act| match act {
        Act::Notify => None,
        Act::Run { node, .. } => Some(node.as_str()),
        Act::Prompt { pane, .. } => pane.split('/').next(),
    })
}

/// The op an action is, or why it cannot be one.
fn op(rule: &Rule, act: &Act, fact: &Fact) -> Result<Option<Value>, String> {
    Ok(match act {
        Act::Notify => None,
        Act::Run { node, args, cwd } => {
            let args = args
                .iter()
                .map(|arg| filled(arg, fact))
                .collect::<Result<Vec<_>, _>>()?;
            let cwd = cwd.as_deref().map(|cwd| filled(cwd, fact)).transpose()?;
            Some(json!({
                "t": "manage", "op": "fleet.run", "node": node, "args": args, "cwd": cwd,
                "cohort": cohort(&rule.id), "tags": [TAG],
            }))
        }
        Act::Prompt { pane, text } => Some(json!({
            "t": "manage", "op": crate::say::OP, "at": pane, "text": filled(text, fact)?,
            "id": ulid::Ulid::generate().to_string(),
        })),
    })
}

/// Each action in turn, stopping at the first that does not go. The session that came of it, if any.
pub async fn done(node: &Arc<Node>, rule: &Rule, fact: &Fact) -> Result<Option<String>, Stopped> {
    let (mut pane, mut began) = (None, false);
    for act in &rule.acts {
        let Some(raw) = op(rule, act, fact).map_err(Stopped::Failed)? else {
            continue;
        };
        let op: ManageOp = serde_json::from_value(raw.clone())
            .map_err(|_| Stopped::Failed("that could not be asked for".into()))?;
        audit(node, rule, fact, &raw);
        let asked = async {
            match act {
                Act::Prompt { .. } => crate::say::served(node, &op, raw).await,
                _ => crate::session::managing::served(node, &rule.name, &op, raw).await,
            }
        };
        let answered = tokio::time::timeout(ANSWERS_IN, asked)
            .await
            .unwrap_or_else(|_| Err((ErrorCode::NodeOffline, silent())));
        let ack = match answered {
            Ok(ack) if ack["ok"] == true => ack,
            Ok(ack) => {
                let why = ack["message"].as_str().unwrap_or("it did not say why");
                return Err(Stopped::Failed(why.into()));
            }
            Err((_, why)) if why == silent() => return Err(Stopped::Unknown(why)),
            Err((ErrorCode::NodeOffline, why)) if !began => return Err(Stopped::Offline(why)),
            Err((_, why)) => return Err(Stopped::Failed(why)),
        };
        began = true;
        if ack["state"] == "unconfirmed" {
            return Err(Stopped::Unknown(
                "nothing on its screen says it took the prompt".into(),
            ));
        }
        pane = match act {
            Act::Prompt { pane, .. } => Some(pane.clone()),
            _ => ack["id"].as_str().map(str::to_string),
        };
    }
    Ok(pane)
}

fn silent() -> String {
    kampr_mesh::RelayError::NoAnswer.to_string()
}

fn audit(node: &Node, rule: &Rule, fact: &Fact, raw: &Value) {
    let mut entry = kampr_auth::Entry::new("automation").detail(json!({
        "rule": rule.name, "id": rule.id, "on": fact.on, "about": fact.about, "op": raw["op"],
        "node": raw["node"], "args": raw["args"], "cwd": raw["cwd"], "text": raw["text"],
    }));
    if let Some(pane) = raw["at"].as_str() {
        entry = entry.pane(pane);
    }
    node.auth.audit().record(&entry);
}
