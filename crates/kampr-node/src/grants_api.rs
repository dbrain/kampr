//! The operator's view of agent grants (docs/28 phase 3): each grant's mode and the rules it has
//! earned, and what it has been doing. Full devices only, like the device list it extends.

use crate::http::{Authenticated, private_json, refuse, store_failure};
use crate::state::Node;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use kampr_auth::Role;
use kampr_auth::grants::Mode;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

const AUDIT_LIMIT: usize = 100;
const AUDIT_MOST: usize = 500;

pub(crate) async fn list(State(node): State<Arc<Node>>, auth: Authenticated) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.grants") {
        return response;
    }
    let store = node.auth.store();
    let devices = match store.devices().await {
        Ok(devices) => devices,
        Err(e) => return store_failure("grants", &e),
    };
    let now = kampr_auth::now();
    let mut grants = Vec::new();
    for device in devices.iter().filter(|d| d.role == Role::Agent && d.active(now)) {
        match store.grant_policy(&device.id).await {
            Ok(policy) => grants.push(json!({
                "device": device,
                "mode": policy.mode,
                "rules": policy.rules,
            })),
            Err(e) => return store_failure("grant_policy", &e),
        }
    }
    private_json(json!({ "grants": grants }))
}

#[derive(Deserialize)]
pub(crate) struct ModeRequest {
    mode: String,
}

pub(crate) async fn set_mode(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(id): Path<String>,
    Json(body): Json<ModeRequest>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.grant.mode") {
        return response;
    }
    let Some(mode) = Mode::parse(&body.mode) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "mode is one of yolo, ask_new, ask_each, read_only",
        );
    };
    if let Some(response) = unknown_grant(&node, &id).await {
        return response;
    }
    match node
        .auth
        .store()
        .set_grant_mode(&id, mode, kampr_auth::now())
        .await
    {
        Ok(()) => {
            node.auth.audit().record(
                &kampr_auth::Entry::new("grant.mode")
                    .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
                    .peer(&auth.peer)
                    .detail(json!({ "grant": id, "mode": mode })),
            );
            private_json(json!({ "device": id, "mode": mode }))
        }
        Err(e) => store_failure("set_grant_mode", &e),
    }
}

pub(crate) async fn remove_rule(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path((id, rule)): Path<(String, String)>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.grant.rule") {
        return response;
    }
    match node.auth.store().remove_grant_rule(&id, &rule).await {
        Ok(true) => {
            node.auth.audit().record(
                &kampr_auth::Entry::new("grant.rule.removed")
                    .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
                    .peer(&auth.peer)
                    .detail(json!({ "grant": id, "rule": rule })),
            );
            private_json(json!({ "device": id, "removed": rule }))
        }
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no such rule"),
        Err(e) => store_failure("remove_grant_rule", &e),
    }
}

#[derive(Deserialize)]
pub(crate) struct AuditQuery {
    device: Option<String>,
    limit: Option<usize>,
}

/// Newest first. The log echoes what was typed, which is why only a full device may read it.
pub(crate) async fn audit(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Query(q): Query<AuditQuery>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.audit") {
        return response;
    }
    let limit = q.limit.unwrap_or(AUDIT_LIMIT).min(AUDIT_MOST);
    let auth_state = node.auth.clone();
    let read =
        tokio::task::spawn_blocking(move || auth_state.audit().recent(q.device.as_deref(), limit)).await;
    match read {
        Ok(entries) => private_json(json!({ "entries": entries })),
        Err(e) => store_failure("audit", &e),
    }
}

async fn unknown_grant(node: &Node, id: &str) -> Option<Response> {
    match node.auth.store().device(id).await {
        Ok(Some(device)) if device.role == Role::Agent => None,
        Ok(_) => Some(refuse(StatusCode::NOT_FOUND, "no agent grant has that id")),
        Err(e) => Some(store_failure("device", &e)),
    }
}
