//! Answering from a notification (docs/16), which has the device's token and no socket.

use crate::asking::{self, Press};
use crate::http::{Authenticated, private_json, refuse};
use crate::session::agents::decide;
use crate::state::Node;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use kampr_auth::Entry;
use kampr_core::wire::Decision;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
pub(crate) struct Answer {
    pane: String,
    /// Required, so an answer to a question that has gone is refused rather than given to the next.
    id: String,
    key: String,
    #[serde(default)]
    text: Option<String>,
}

pub(crate) async fn answer(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<Answer>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.answer") {
        return response;
    }
    let press = Press {
        pane: &body.pane,
        id: &body.id,
        key: &body.key,
        text: body.text.as_deref(),
    };
    let answered = asking::answer(&node, &press).await;
    let mut detail = json!({ "key": body.key, "id": body.id, "text": body.text, "notification": true });
    if let Err((_, why)) = &answered {
        detail["refused"] = json!(why);
    }
    record(&node, &auth, "answer", Some(&body.pane), detail);
    match answered {
        Ok(()) => private_json(json!({ "answered": true })),
        Err((_, why)) => refuse(StatusCode::CONFLICT, &why),
    }
}

#[derive(Deserialize)]
pub(crate) struct Approve {
    id: String,
    decision: Decision,
}

pub(crate) async fn approve(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<Approve>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.approve") {
        return response;
    }
    match decide(&node, &body.id, body.decision).await {
        Ok((approval, detail)) => {
            record(&node, &auth, "grant.answered", approval.pane.as_deref(), detail);
            private_json(json!({ "answered": true }))
        }
        Err(why) => refuse(StatusCode::CONFLICT, why),
    }
}

#[derive(Deserialize)]
pub(crate) struct Pressed {
    id: String,
    key: String,
}

/// A button on what an automation said (docs/38).
pub(crate) async fn act(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<Pressed>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.act") {
        return response;
    }
    record(
        &node,
        &auth,
        "act",
        None,
        json!({ "id": body.id, "key": body.key, "notification": true }),
    );
    // On its own, so a phone that hangs up does not leave it half done.
    let pressed = tokio::spawn(async move { node.auto.press(&node, &body.id, &body.key).await });
    match pressed.await.unwrap_or_else(|_| Err("it broke off".into())) {
        Ok(went) => {
            let mut said = went.said();
            said["acted"] = json!(true);
            private_json(said)
        }
        Err(why) => refuse(StatusCode::CONFLICT, &why),
    }
}

fn record(node: &Node, auth: &Authenticated, verb: &str, pane: Option<&str>, detail: Value) {
    let mut entry = Entry::new(verb)
        .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
        .peer(&auth.peer)
        .detail(detail);
    if let Some(pane) = pane {
        entry = entry.pane(pane);
    }
    node.auth.audit().record(&entry);
}
