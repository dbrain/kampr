//! docs/28 phase 2: an agent device's writes, judged by its grant's mode and rules before they go
//! anywhere. Judged on the node the agent dialled, which in a mesh is the hub, because a peer is
//! told only that the hub wrote (ADR 0007).

use super::Session;
use crate::approvals::{Standing, Write};
use crate::manage::ManageOp;
use crate::state::Node;
use kampr_auth::Role;
use kampr_auth::grants::{Action, Asked, Mode, Rule, Verdict};
use kampr_core::wire::{Approval, ClientMsg, Decision, ErrorCode, ServerMsg};
use serde_json::{Value, json};
use tracing::warn;

pub(super) enum AgentWrite {
    /// A run this grant started, which is the agent's to do with as it likes.
    Own,
    Judged {
        asked: Asked,
        pane: Option<String>,
        summary: String,
    },
}

pub(super) struct Refusal {
    code: ErrorCode,
    message: String,
    approval: Option<String>,
}

impl Refusal {
    fn no(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::NotWriter,
            message: message.into(),
            approval: None,
        }
    }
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
            "fleet.run" => Some(AgentWrite::Judged {
                asked: Asked {
                    action: Action::Start,
                    node: op.node.clone().unwrap_or_else(here),
                    cwd: op.cwd.clone(),
                },
                pane: None,
                summary: crate::manage::fleet_job(op)
                    .map(|job| job.words().join(" "))
                    .unwrap_or_default(),
            }),
            name if crate::git::is_git_op(name) => Some(AgentWrite::Judged {
                asked: Asked {
                    action: Action::Manage,
                    node: op.node.clone().unwrap_or_else(here),
                    cwd: op.root.clone(),
                },
                pane: None,
                summary: crate::git::said(op),
            }),
            name => Some(match op.at.as_deref() {
                Some(at) => self.on_pane(at, Action::Manage, name),
                None => AgentWrite::Judged {
                    asked: Asked {
                        action: Action::Manage,
                        node: op.node.clone().unwrap_or_else(here),
                        cwd: op.cwd.clone(),
                    },
                    pane: None,
                    summary: name.to_string(),
                },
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
        AgentWrite::Judged {
            asked: Asked {
                action,
                node: entry.map_or_else(|| self.node.node_id().to_string(), |p| p.node_id.clone()),
                cwd: None,
            },
            pane: Some(key.to_string()),
            summary: format!("{said} · in {place}"),
        }
    }

    /// The policy is read for every write rather than once per socket, so a mode changed from the
    /// phone holds from the agent's next request.
    pub(super) async fn judge_agent(&self, write: AgentWrite) -> Result<(), Refusal> {
        let now = kampr_auth::now();
        let policy = self
            .node
            .auth
            .store()
            .grant_policy(&self.device.id)
            .await
            .map_err(|e| Refusal::no(format!("this grant's policy could not be read: {e}")))?;
        let read_only = || Refusal::no("this grant is read-only: it may look, and change nothing (docs/28)");
        if policy.mode == Mode::ReadOnly {
            return Err(read_only());
        }
        let AgentWrite::Judged { asked, pane, summary } = write else {
            return Ok(());
        };
        // Only a person may type a password, whatever the mode; `may_write` says so, and an
        // approval asked for here would be a question whose yes changes nothing.
        if pane.as_deref().is_some_and(|p| self.asks_for_a_secret(p)) {
            return Ok(());
        }
        match policy.judge(&asked, now) {
            Verdict::Allow => Ok(()),
            Verdict::Refuse => Err(read_only()),
            Verdict::Ask => {
                let write = Write {
                    device: &self.device.id,
                    grant: &self.device.name,
                    session: self.label.as_deref(),
                    asked: &asked,
                    pane: pane.as_deref(),
                    summary: &summary,
                };
                match self.node.approvals.stand(&write, now) {
                    Standing::Permitted => Ok(()),
                    Standing::Denied => Err(Refusal::no("the operator said no to this")),
                    Standing::Waiting { id, .. } => Err(Refusal {
                        code: ErrorCode::ApprovalRequired,
                        message: format!("waiting for the operator to allow this (approval {id})"),
                        approval: Some(id),
                    }),
                }
            }
        }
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

    /// The ack as well as the `error`, as every refused op has (see `refuse_on`).
    pub(super) fn refused_op(&self, op: &ManageOp, rid: Option<&Value>, refusal: Refusal) {
        let at = op.at.as_deref();
        self.audit_refused(
            "manage",
            at,
            refusal.code,
            json!({ "op": op.op, "approval": refusal.approval, "session": self.label }),
        );
        let mut ack = json!({ "t": "managed", "op": op.op, "ok": false,
                              "code": refusal.code, "message": refusal.message });
        if let Some(id) = &refusal.approval {
            ack["approval"] = json!(id);
        }
        if let Some(rid) = rid {
            ack["rid"] = rid.clone();
        }
        self.wire.send_json(&ack);
        self.wire.send(&ServerMsg::Error {
            code: refusal.code,
            message: refusal.message,
            pane: at.map(str::to_string),
            node: None,
            approval: refusal.approval,
        });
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
            let rule = rule_for(&approval, now);
            match store.add_grant_rule(&device, &rule).await {
                Ok(()) => remembered = Some(rule.id),
                Err(e) => warn!(error = %e, "could not remember an allowed approval"),
            }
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

/// A start is remembered for its directory on its node; typing and other changes for the node,
/// because the panes they name do not outlive the run that made them.
fn rule_for(approval: &Approval, now: i64) -> Rule {
    let action = Action::parse(&approval.action).unwrap_or(Action::Manage);
    Rule {
        id: ulid::Ulid::generate().to_string(),
        action,
        node: Some(approval.node.clone()),
        cwd: (action == Action::Start).then(|| approval.cwd.clone().unwrap_or_else(|| "~".into())),
        expires_at: None,
        created_at: now,
    }
}

fn typed(text: Option<&str>, keys: Option<&[String]>, bytes: bool) -> String {
    match (text, keys) {
        (Some(text), _) => format!("type {text:?}"),
        (None, Some(keys)) => format!("press {}", keys.join(" ")),
        (None, None) if bytes => "send raw bytes".into(),
        (None, None) => "type nothing".into(),
    }
}
