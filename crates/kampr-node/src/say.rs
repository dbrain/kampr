//! A prompt put to an agent that is already open, from no client's socket (docs/38 §4). It is typed
//! only where it can be the whole of what is sent, and answered with what became of it.

use crate::conversations::ConversationRef;
use crate::manage::ManageOp;
use crate::sessions::SessionNode;
use crate::state::Node;
use crate::submit::Submit;
use kampr_core::conversation::{Command, InputState, Update, When};
use kampr_core::provider::{AgentStatus, Input};
use kampr_core::registry::Source;
use kampr_core::wire::ErrorCode;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub const OP: &str = "pane.say";
const LONGEST: usize = 16_000;
const ANSWERS_IN: Duration = Duration::from_secs(20);

fn once(
    tell: oneshot::Sender<(InputState, Option<String>)>,
) -> impl Fn(InputState, Option<String>) + Send + Sync {
    let tell = Mutex::new(Some(tell));
    move |state, why| {
        if let Some(tell) = tell.lock().unwrap().take() {
            let _ = tell.send((state, why));
        }
    }
}

async fn stands(told: oneshot::Receiver<(InputState, Option<String>)>) -> Result<InputState, String> {
    match tokio::time::timeout(ANSWERS_IN, told).await {
        Ok(Ok((InputState::Refused, why))) => Err(why.unwrap_or_else(|| "it was not taken".into())),
        Ok(Ok((state, _))) => Ok(state),
        _ => Ok(InputState::Unconfirmed),
    }
}

/// To what a pane's conversation is kept by, which takes a message whole.
async fn sent(convo: ConversationRef, text: String, id: String) -> Result<InputState, String> {
    let conversation = convo.source.open(&convo.pane).await.map_err(|no| no.message)?;
    let (commands, received) = mpsc::channel(4);
    let (tell, told) = oneshot::channel();
    let (tell, wanted) = (once(tell), id.clone());
    let running = tokio::spawn(conversation.run(
        received,
        Box::new(move |update| {
            if let Update::Input { msg_id, state, text } = update
                && msg_id == wanted
            {
                tell(state, text);
            }
            true
        }),
    ));
    let _running = crate::mesh::AbortOnDrop(running.abort_handle());
    let input = Command::Input {
        text,
        msg_id: id,
        images: Vec::new(),
        files: Vec::new(),
        when: When::Idle,
    };
    commands
        .send(input)
        .await
        .map_err(|_| "that conversation has closed")?;
    stands(told).await
}

/// herdr's panes have no screen here to read an answer from, so what can be known first is.
async fn typed_blind(
    session: &Arc<SessionNode>,
    local: &str,
    agent: &str,
    status: AgentStatus,
    text: Input,
) -> Result<InputState, String> {
    if !matches!(status, AgentStatus::Idle | AgentStatus::Done) {
        return Err("it is busy".into());
    }
    let screen = crate::pending::Screen::of(session, local);
    if crate::pending::read(&screen, local, Some(agent)).await.is_some() {
        return Err("a question is up".into());
    }
    for input in [text, Input::Bytes(b"\r".to_vec())] {
        let written = session.registry.write(local, input, Source::Reply).await;
        written.map_err(|e| e.to_string())?;
    }
    Ok(InputState::Unconfirmed)
}

async fn say(node: &Arc<Node>, pane: &str, text: &str, id: &str) -> Result<InputState, String> {
    let text = text.trim();
    if text.is_empty() || text.len() > LONGEST {
        return Err(format!("a prompt is between one and {LONGEST} bytes"));
    }
    let (session, local) = node.resolve(pane).ok_or("that session is gone")?;
    if let Some(convo) = session.conversation(&local) {
        return sent(convo, text.into(), id.into()).await;
    }
    let herd = node.herd();
    let entry = herd.pane(pane).ok_or("that session is gone")?;
    let agent = entry.agent.clone().ok_or("no agent is in that session")?;
    let input = match text.contains('\n') {
        true => Input::Paste(text.into()),
        false => Input::Bytes(text.into()),
    };
    let (tell, told) = oneshot::channel();
    let Some(submit) = Submit::of(node, &session, pane, &local, Box::new(once(tell))) else {
        return typed_blind(&session, &local, &agent, entry.agent_status, input).await;
    };
    if !submit.typed(input).await.map_err(|e| e.to_string())? {
        return Err(
            "its box is not free: something is half written there, or it is asking a question".into(),
        );
    }
    drop(submit.send().await);
    stands(told).await
}

pub(crate) async fn served(
    node: &Arc<Node>,
    op: &ManageOp,
    raw: Value,
) -> Result<Value, (ErrorCode, String)> {
    let bad = |why: String| (ErrorCode::BadRequest, why);
    let at = op
        .at
        .as_deref()
        .ok_or_else(|| bad("pane.say needs `at`".into()))?;
    if node.route(at).is_none() {
        let herd = node.herd();
        let machine = at.split('/').next().and_then(|id| herd.node(id));
        if machine.is_some_and(|m| m.is_reachable() && !m.ops.iter().any(|op| op == OP)) {
            return Err((
                ErrorCode::Unsupported,
                "that machine needs a newer kampr before it can be told anything".into(),
            ));
        }
        return crate::session::managing::relayed(node, at, raw).await;
    }
    let id = op
        .id
        .clone()
        .unwrap_or_else(|| ulid::Ulid::generate().to_string());
    let state = say(node, at, op.text.as_deref().unwrap_or_default(), &id)
        .await
        .map_err(bad)?;
    Ok(json!({ "t": "managed", "op": OP, "ok": true, "id": at, "state": state }))
}
