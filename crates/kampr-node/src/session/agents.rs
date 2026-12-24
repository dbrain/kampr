//! docs/28 phase 2: an agent device's writes, judged by its grant's mode and rules before they go
//! anywhere. Judged on the node the agent dialled, which in a mesh is the hub, because a peer is
//! told only that the hub wrote (ADR 0007).

use super::Session;
use crate::approvals::{Standing, Write};
use crate::manage::ManageOp;
use crate::state::Node;
use crate::wire::Wire;
use kampr_auth::grants::{Action, Asked, Mode, Policy, Rule, Verdict};
use kampr_auth::store::Store;
use kampr_auth::{Device, Role};
use kampr_core::wire::{Approval, ClientMsg, Decision, ErrorCode, ServerMsg};
use serde_json::{Value, json};
use tracing::warn;

pub(super) enum AgentWrite {
    /// A run this grant started, which is the agent's to do with as it likes.
    Own,
    Judged(Judged),
}

pub(crate) struct Judged {
    pub asked: Asked,
    pub also: Option<Asked>,
    pub pane: Option<String>,
    pub summary: String,
    /// What makes a retry the same write, when that is not the summary.
    pub key: Option<String>,
}

impl AgentWrite {
    fn judged(asked: Asked, pane: Option<String>, summary: String) -> Self {
        Self::Judged(Judged {
            asked,
            also: None,
            pane,
            summary,
            key: None,
        })
    }
}

pub(crate) struct Refusal {
    code: ErrorCode,
    message: String,
    approval: Option<String>,
}

impl Refusal {
    pub fn of(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            approval: None,
        }
    }

    fn no(message: impl Into<String>) -> Self {
        Self::of(ErrorCode::NotWriter, message)
    }
}

/// Who is asking, for a write judged off the loop that reads its socket.
#[derive(Clone)]
pub(crate) struct Asker {
    pub device: Device,
    /// Which of the grant's agents it is.
    pub session: Option<String>,
    pub peer: String,
}

/// The verb and pane of a frame that writes to a pane, and what it writes.
pub(super) struct FrameWrite {
    pub verb: &'static str,
    pub pane: String,
    pub write: AgentWrite,
}

impl Session {
    pub(super) fn agent_frame_write(&self, msg: &ClientMsg) -> Option<FrameWrite> {
        let (verb, pane, said) = match msg {
            ClientMsg::Input {
                pane,
                text,
                keys,
                b64,
                ..
            } => (
                "input",
                pane,
                typed(text.as_deref(), keys.as_deref(), b64.is_some()),
            ),
            ClientMsg::InputUnqueue { pane, .. } => {
                ("input.unqueue", pane, "take back a queued message".into())
            }
            ClientMsg::Paste { pane, name, .. } | ClientMsg::PasteOpen { pane, name, .. } => (
                "paste",
                pane,
                format!("paste {}", name.as_deref().unwrap_or("a file")),
            ),
            ClientMsg::Answer { pane, key, text, .. } => (
                "answer",
                pane,
                match text {
                    Some(text) => format!("answer {key}: {text}"),
                    None => format!("answer {key}"),
                },
            ),
            ClientMsg::AnswerSubmit { pane, .. } => ("answer.submit", pane, "submit an answer".into()),
            ClientMsg::ConvoSay { pane, text, .. } => ("convo.say", pane, text.clone()),
            ClientMsg::ConvoSteer { pane, steer, text } => (
                "convo.steer",
                pane,
                format!("{steer:?} {}", text.as_deref().unwrap_or_default())
                    .trim()
                    .to_string(),
            ),
            ClientMsg::ConvoSet { pane, control, value } => {
                ("convo.set", pane, format!("set {control} to {value}"))
            }
            ClientMsg::ConvoAct { pane, action, .. } => ("convo.act", pane, format!("run {action}")),
            _ => return None,
        };
        Some(FrameWrite {
            verb,
            pane: pane.clone(),
            write: self.on_pane(pane, Action::Input, &said),
        })
    }

    /// `None` for an op that changes nothing.
    pub(super) fn agent_op_write(&self, op: &ManageOp) -> Option<AgentWrite> {
        let here = || self.node.node_id().to_string();
        match op.op.as_str() {
            name if name == "docker.detail"
                || name == crate::search::CONVOS
                || crate::history::reads(name) =>
            {
                None
            }
            "fleet.run" => Some(AgentWrite::judged(
                Asked {
                    action: Action::Start,
                    node: op.node.clone().unwrap_or_else(here),
                    cwd: op.cwd.clone(),
                },
                None,
                crate::manage::fleet_job(op)
                    .map(|job| job.words().join(" "))
                    .unwrap_or_default(),
            )),
            name if crate::git::is_git_op(name) => Some(AgentWrite::judged(
                Asked {
                    action: Action::Manage,
                    node: op.node.clone().unwrap_or_else(here),
                    cwd: op.root.clone(),
                },
                None,
                crate::git::said(op),
            )),
            name => Some(match op.at.as_deref() {
                Some(at) => self.on_pane(at, Action::Manage, name),
                None => AgentWrite::judged(
                    Asked {
                        action: Action::Manage,
                        node: op.node.clone().unwrap_or_else(here),
                        cwd: op.cwd.clone(),
                    },
                    None,
                    name.to_string(),
                ),
            }),
        }
    }

    fn on_pane(&self, pane: &str, action: Action, said: &str) -> AgentWrite {
        let herd = self.node.herd();
        let key = kampr_core::split_view(pane).0;
        let entry = herd.pane(key);
        if entry.and_then(|p| p.fleet.as_ref()?.grant.as_deref()) == Some(self.device.name.as_str()) {
            return AgentWrite::Own;
        }
        let place = entry
            .and_then(|p| p.label.clone().or_else(|| p.cwd.clone()))
            .unwrap_or_else(|| key.to_string());
        AgentWrite::judged(
            Asked {
                action,
                node: entry.map_or_else(|| self.node.node_id().to_string(), |p| p.node_id.clone()),
                cwd: None,
            },
            Some(key.to_string()),
            format!("{said} · in {place}"),
        )
    }

    pub(super) fn asker(&self) -> Asker {
        Asker {
            device: self.device.clone(),
            session: self.label.clone(),
            peer: self.peer.clone(),
        }
    }

    pub(super) async fn judge_agent(&self, write: AgentWrite) -> Result<(), Refusal> {
        let policy = changing(&self.node, &self.device).await?;
        let AgentWrite::Judged(judged) = write else {
            return Ok(());
        };
        // Only a person may type a password, whatever the mode; `may_write` says so, and an
        // approval asked for here would be a question whose yes changes nothing.
        if judged.pane.as_deref().is_some_and(|p| self.asks_for_a_secret(p)) {
            return Ok(());
        }
        stands(&self.node, &self.asker(), &policy, &judged)
    }

    pub(super) fn refused_frame(&self, verb: &str, pane: &str, refusal: Refusal) {
        self.audit_refused(
            verb,
            Some(pane),
            refusal.code,
            json!({ "approval": refusal.approval, "session": self.label }),
        );
        self.wire.send(&ServerMsg::Error {
            code: refusal.code,
            message: refusal.message,
            pane: Some(pane.to_string()),
            node: None,
            approval: refusal.approval,
        });
    }

    pub(super) fn refused_op(&self, op: &ManageOp, rid: Option<&Value>, refusal: Refusal) {
        refuse_op(&self.node, &self.asker(), &self.wire, op, rid, refusal);
    }

    pub(super) async fn approve(&self, id: &str, decision: Decision) {
        if self.device.role != Role::Full {
            self.audit_refused("approve", None, ErrorCode::NotWriter, json!({ "approval": id }));
            self.wire.error(
                ErrorCode::NotWriter,
                "only a person's own device may answer an agent",
                None,
            );
            return;
        }
        match decide(&self.node, id, decision).await {
            Ok((approval, detail)) => self.audit("grant.answered", approval.pane.as_deref(), Some(detail)),
            Err(why) => {
                self.wire.error(ErrorCode::NotFound, why, None);
            }
        }
    }

    pub(super) fn publish_approvals(&self) {
        let own = (self.device.role == Role::Agent).then_some(self.device.id.as_str());
        self.wire.send(&ServerMsg::Approvals {
            items: self.node.approvals.listed(own, kampr_auth::now()),
        });
    }
}

/// The policy an agent's change is held against, read for every one of them rather than once per
/// socket, so a mode changed from the phone holds from its next request.
pub(crate) async fn changing(node: &Node, device: &Device) -> Result<Policy, Refusal> {
    let policy = node
        .auth
        .store()
        .grant_policy(&device.id)
        .await
        .map_err(|e| Refusal::no(format!("this grant's policy could not be read: {e}")))?;
    match policy.mode {
        Mode::ReadOnly => Err(read_only()),
        _ => Ok(policy),
    }
}

fn read_only() -> Refusal {
    Refusal::no("this grant is read-only: it may look, and change nothing (docs/28)")
}

/// Whether `judged` may go ahead under `policy`, or what it has to wait for. Both ends of a copy are
/// one question, about whichever of them no rule covers.
pub(crate) fn stands(node: &Node, asker: &Asker, policy: &Policy, judged: &Judged) -> Result<(), Refusal> {
    let now = kampr_auth::now();
    let mut asking = Vec::new();
    for asked in std::iter::once(&judged.asked).chain(&judged.also) {
        match policy.judge(asked, now) {
            Verdict::Allow => {}
            Verdict::Refuse => return Err(read_only()),
            Verdict::Ask => asking.push(asked),
        }
    }
    let Some(asked) = asking.first() else {
        return Ok(());
    };
    let write = Write {
        device: &asker.device.id,
        grant: &asker.device.name,
        session: asker.session.as_deref(),
        asked,
        also: asking.get(1).copied(),
        pane: judged.pane.as_deref(),
        summary: &judged.summary,
        key: judged.key.as_deref(),
    };
    match node.approvals.stand(&write, now) {
        Standing::Permitted => Ok(()),
        Standing::Denied => Err(Refusal::no("the operator said no to this")),
        Standing::Waiting { id, .. } => Err(Refusal {
            code: ErrorCode::ApprovalRequired,
            message: format!("waiting for the operator to allow this (approval {id})"),
            approval: Some(id),
        }),
    }
}

/// The ack as well as the `error`, as every refused op has (see `refuse_on`).
pub(super) fn refuse_op(
    node: &Node,
    asker: &Asker,
    wire: &Wire,
    op: &ManageOp,
    rid: Option<&Value>,
    refusal: Refusal,
) {
    let at = op.at.as_deref();
    super::audit_refused(
        node,
        &asker.device,
        &asker.peer,
        "manage",
        at,
        refusal.code,
        json!({ "op": op.op, "approval": refusal.approval, "session": asker.session }),
    );
    let mut ack = json!({ "t": "managed", "op": op.op, "ok": false,
                          "code": refusal.code, "message": refusal.message });
    if let Some(id) = &refusal.approval {
        ack["approval"] = json!(id);
    }
    if let Some(rid) = rid {
        ack["rid"] = rid.clone();
    }
    wire.send_json(&ack);
    wire.send(&ServerMsg::Error {
        code: refusal.code,
        message: refusal.message,
        pane: at.map(str::to_string),
        node: None,
        approval: refusal.approval,
    });
}

/// The operator's answer to an agent, and what the audit log says of it. The caller has checked that
/// the device is a person's own.
pub(crate) async fn decide(
    node: &Node,
    id: &str,
    decision: Decision,
) -> Result<(Approval, serde_json::Value), &'static str> {
    let now = kampr_auth::now();
    let allowed = decision != Decision::Deny;
    let Some((approval, device)) = node.approvals.pending_one(id, now) else {
        return Err("nothing is waiting on that approval: it was answered, or it lapsed");
    };
    // The rule is written before the answer is published, so the agent's retry, which the
    // answer releases, is judged against it.
    let mut remembered = None;
    if allowed {
        let store = node.auth.store();
        let mode = store
            .grant_policy(&device)
            .await
            .map(|p| p.mode)
            .unwrap_or_default();
        if decision == Decision::Always || mode == Mode::AskNew {
            remembered = remember(store, &device, &approval, now).await;
        }
    }
    if node
        .approvals
        .decide(id, allowed, remembered.is_some(), now)
        .is_none()
    {
        return Err("that approval lapsed as it was answered");
    }
    let detail = json!({
        "approval": id,
        "grant": approval.grant,
        "session": approval.session,
        "decision": decision,
        "rule": remembered,
        "summary": approval.summary,
    });
    Ok((approval, detail))
}

/// The ids of the rules an allowed approval became, or `None` if not all of them could be written,
/// when the allow is worth one write and no more.
async fn remember(store: &Store, device: &str, approval: &Approval, now: i64) -> Option<String> {
    let mut ids = Vec::new();
    for rule in rules_for(approval, now) {
        if let Err(e) = store.add_grant_rule(device, &rule).await {
            warn!(error = %e, "could not remember an allowed approval");
            return None;
        }
        ids.push(rule.id);
    }
    Some(ids.join(" "))
}

/// A start is remembered for its directory on its node, a copy for its path and a git op for its
/// repository; what names a pane, for the node, because a pane does not outlive the run that made it.
fn rules_for(approval: &Approval, now: i64) -> Vec<Rule> {
    let rule = |action: &str, node: &str, cwd: Option<&str>| {
        let action = Action::parse(action).unwrap_or(Action::Manage);
        Rule {
            id: ulid::Ulid::generate().to_string(),
            action,
            node: Some(node.to_string()),
            cwd: cwd.or(action.in_a_place().then_some("~")).map(str::to_string),
            expires_at: None,
            created_at: now,
        }
    };
    let also = approval.also.as_ref();
    std::iter::once(rule(&approval.action, &approval.node, approval.cwd.as_deref()))
        .chain(also.map(|also| rule(&also.action, &also.node, also.cwd.as_deref())))
        .collect()
}

fn typed(text: Option<&str>, keys: Option<&[String]>, bytes: bool) -> String {
    match (text, keys) {
        (Some(text), _) => format!("type {text:?}"),
        (None, Some(keys)) => format!("press {}", keys.join(" ")),
        (None, None) if bytes => "send raw bytes".into(),
        (None, None) => "type nothing".into(),
    }
}
