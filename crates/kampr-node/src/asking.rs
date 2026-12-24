//! The question a pane is waiting on, where its harness said what it was, and the one press that
//! answers it from outside the app (docs/16).

use crate::hooks::Hooks;
use crate::pending::Pending;
use crate::session::managing::relayed;
use crate::sessions::{SessionNode, Sessions};
use crate::state::Node;
use kampr_claude::Asked;
use kampr_core::conversation::Ask;
use kampr_core::wire::{AskChoice, ErrorCode, PaneAsk, PendingKind, PendingOption};
use std::sync::Arc;

pub const OP: &str = "pane.answer";
const GONE: &str = "that question has already been answered";

/// A notification's body has to hold it, with the rest of the payload, in 4096 bytes.
const TEXT_BYTES: usize = 900;
const LABEL_CHARS: usize = 60;
const CHOICES: usize = 6;

/// What stands for a pane of this node, or of none it serves when a hook spoke for it.
pub fn standing(sessions: &Sessions, hooks: &Hooks, global: &str) -> Option<PaneAsk> {
    let session = sessions.route(global);
    let local = session.as_ref().and_then(|s| s.local_pane(global));
    match (&session, &local) {
        (Some(session), Some(local)) => of_pane(session, hooks, local, global),
        _ => of_pending(&hooks.question(global)?, true),
    }
}

pub fn of_pane(session: &SessionNode, hooks: &Hooks, local: &str, global: &str) -> Option<PaneAsk> {
    if let Some(claude) = session
        .claude
        .as_ref()
        .filter(|_| kampr_claude::provider::session_of(local).is_some())
    {
        let Asked { ask, alone } = claude.asked(local)?;
        return of_pending(&pending(ask), alone);
    }
    if let Some(link) = session.muffit_link(local) {
        let ask = crate::muffit::standing(&link).into_iter().next()?;
        return of_pending(&pending(ask), true);
    }
    of_pending(&hooks.question(global)?, true)
}

fn pending(ask: Ask) -> Pending {
    Pending {
        question: ask.question,
        header: match (ask.header, ask.by) {
            (Some(header), Some(by)) if header != by => Some(format!("{header} · {by}")),
            (header, by) => header.or(by),
        },
        multi: ask.multi,
        context: ask.context,
        id: ask.id,
        kind: Some(PendingKind::of(ask.kind)),
        options: ask
            .options
            .into_iter()
            .map(|o| PendingOption {
                key: o.key,
                label: o.label,
                detail: o.detail,
                chosen: o.chosen,
                text: o.text,
            })
            .collect(),
        ..Pending::default()
    }
}

/// `alone` is whether one press is the whole answer.
fn of_pending(asked: &Pending, alone: bool) -> Option<PaneAsk> {
    let kind = asked.kind?;
    let (text, whole) = fitted(&text(asked, kind));
    let options = match whole && alone && !asked.multi {
        true => choices(asked, kind),
        false => Vec::new(),
    };
    Some(PaneAsk {
        id: asked.id.clone()?,
        kind,
        text,
        options,
    })
}

/// What the notification says. A permission leads with what would be done: the words beside it are
/// the model's own account of that, and may not match it.
fn text(asked: &Pending, kind: PendingKind) -> String {
    let question = asked.question.trim();
    let header = asked.header.as_deref().map(str::trim).filter(|h| !h.is_empty());
    let context = asked.context.as_deref().map(str::trim).filter(|c| !c.is_empty());
    match (kind, header, context) {
        (PendingKind::Permission, Some(header), Some(context)) => {
            let said = format!("{header}: {context}");
            match question.starts_with("Allow ") {
                true => said,
                false => format!("{said}\n{question}"),
            }
        }
        (PendingKind::Permission, Some(header), None) if question.starts_with("Allow ") => {
            match question.contains(header) {
                true => question.to_string(),
                false => format!("{question} ({header})"),
            }
        }
        (PendingKind::Plan, _, Some(plan)) => format!("{question}\n{plan}"),
        (PendingKind::Plan, ..) => question.to_string(),
        (_, Some(header), _) => format!("{header}: {question}"),
        (_, None, _) => question.to_string(),
    }
}

fn choices(asked: &Pending, kind: PendingKind) -> Vec<AskChoice> {
    let options: Vec<AskChoice> = match kind {
        PendingKind::Permission => {
            // Allowing something for good is not decided off a lock screen, so its row is left out.
            let keys: Vec<&str> = asked
                .options
                .iter()
                .map(|o| o.key.as_str())
                .filter(|key| *key != "2")
                .collect();
            if keys != ["1", "3"] {
                return Vec::new();
            }
            [("1", "Allow"), ("3", "Deny")]
                .map(|(key, label)| AskChoice {
                    key: key.into(),
                    label: label.into(),
                    text: false,
                })
                .into()
        }
        PendingKind::Question => asked
            .options
            .iter()
            .map(|o| AskChoice {
                key: o.key.clone(),
                label: o.label.clone(),
                text: o.text,
            })
            .collect(),
        PendingKind::Plan | PendingKind::Form => return Vec::new(),
    };
    let fit = options.len() <= CHOICES && options.iter().all(|o| o.label.chars().count() <= LABEL_CHARS);
    match fit {
        true => options,
        false => Vec::new(),
    }
}

/// The text as a notification can carry it, and whether that is all of it.
pub fn fitted(text: &str) -> (String, bool) {
    if text.len() <= TEXT_BYTES {
        return (text.to_string(), true);
    }
    let end = (0..=TEXT_BYTES)
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0);
    (format!("{}…", text[..end].trim_end()), false)
}

pub struct Press<'a> {
    pub pane: &'a str,
    pub id: &'a str,
    pub key: &'a str,
    pub text: Option<&'a str>,
}

impl Press<'_> {
    /// The op a peer that has the pane is sent.
    fn op(&self) -> serde_json::Value {
        serde_json::json!({
            "t": "manage", "op": OP, "at": self.pane, "id": self.id, "key": self.key, "text": self.text,
        })
    }
}

/// Answers the question `press` names on whichever node has the pane, or says why nothing was.
pub async fn answer(node: &Node, press: &Press<'_>) -> Result<(), (ErrorCode, String)> {
    let Some((session, local)) = node.resolve(press.pane) else {
        let reply = relayed(node, press.pane, press.op()).await?;
        return match reply["ok"] == true {
            true => Ok(()),
            false => Err((
                ErrorCode::BadRequest,
                reply["message"].as_str().unwrap_or(GONE).to_string(),
            )),
        };
    };
    here(node, &session, &local, press)
        .await
        .map_err(|why| (ErrorCode::BadRequest, why))
}

async fn here(node: &Node, session: &Arc<SessionNode>, local: &str, press: &Press<'_>) -> Result<(), String> {
    let asked = of_pane(session, &node.hooks, local, press.pane)
        .filter(|ask| ask.id == press.id)
        .ok_or(GONE)?;
    let words = press.text.map(str::trim).filter(|t| !t.is_empty());
    let offered = asked
        .options
        .iter()
        .find(|o| o.key == press.key)
        .ok_or("that is not one of this question's answers")?;
    if offered.text != words.is_some() {
        return Err(match offered.text {
            true => "that answer needs words".into(),
            false => "that answer takes no words".into(),
        });
    }
    if let Some(claude) = session
        .claude
        .as_ref()
        .filter(|_| kampr_claude::provider::session_of(local).is_some())
    {
        return claude
            .answer(local, press.id, press.key, words)
            .map_err(|refusal| refusal.message);
    }
    if let Some(link) = session.muffit_link(local) {
        return crate::muffit::press(&link, press.id, press.key, words).await;
    }
    node.hooks
        .answer(press.pane, press.key, Some(press.id), words)
        .unwrap_or_else(|| Err(GONE.into()))
}

#[cfg(test)]
mod tests;
