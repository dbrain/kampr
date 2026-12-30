//! Forwarded ports (docs/31): a dev server on a machine's loopback, served by the hub at
//! `<port>-<machine>.<domain>`.

mod dial;
pub mod label;
mod landing;
mod passes;
pub mod peer;
mod proxy;
pub mod seal;
mod tls;
pub mod web;

use crate::http::{Authenticated, refuse};
use crate::state::Node;
use axum::Json;
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use passes::{Pass, Passes};
use seal::{Claims, Seal};
use serde::Deserialize;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

pub struct Forwards {
    domain: Option<String>,
    passes: Passes,
    seal: Seal,
    schemes: tls::Schemes,
}

impl Forwards {
    pub fn new(configured: Option<&str>, origin: &str, state_dir: &Path) -> Self {
        let domain = configured
            .map(|d| d.trim().trim_matches('.').to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .or_else(|| hostname(origin));
        Self {
            domain,
            passes: Passes::default(),
            seal: Seal::load(Some(&state_dir.join("forward-keys.json"))),
            schemes: tls::Schemes::default(),
        }
    }

    pub fn domain(&self) -> Option<&str> {
        self.domain.as_deref()
    }
}

fn hostname(origin: &str) -> Option<String> {
    let host = url::Url::parse(origin).ok()?.host_str()?.to_ascii_lowercase();
    let named = host.contains('.') && host.parse::<std::net::IpAddr>().is_err() && !host.starts_with('[');
    named.then_some(host)
}

fn host_of(request: &Request) -> Option<String> {
    let host = request
        .headers()
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().host().map(str::to_string))?;
    let bare = host
        .rsplit_once(':')
        .map_or(host.as_str(), |(h, port)| match port.parse::<u16>() {
            Ok(_) => h,
            Err(_) => host.as_str(),
        });
    Some(bare.to_ascii_lowercase())
}

/// Runs before anything else in the router: a forward host never reaches Kampr's own routes or
/// headers, and every other host never reaches this.
pub async fn route(State(node): State<Arc<Node>>, request: Request, next: Next) -> Response {
    let Some(domain) = node.forwards.domain() else {
        return next.run(request).await;
    };
    let Some(host) = host_of(&request) else {
        return next.run(request).await;
    };
    let forward = host
        .strip_suffix(domain)
        .and_then(|rest| rest.strip_suffix('.'))
        .filter(|label| !label.is_empty() && !label.contains('.'))
        .is_some();
    match forward {
        true => serve(&node, &host, request).await,
        false => next.run(request).await,
    }
}

fn locked() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [
            (CACHE_CONTROL, "no-store"),
            (CONTENT_TYPE, "text/plain; charset=utf-8"),
        ],
        "Open this port from Kampr: tap it on the machine or the pane that runs it.\n",
    )
        .into_response()
}

fn session_cookie(request: &Request) -> Option<String> {
    request
        .headers()
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(name, _)| *name == proxy::SESSION_COOKIE)
        .map(|(_, value)| value.to_string())
}

/// Read-only on purpose: every request of a page load would otherwise write the device's
/// last-seen row.
async fn still_allowed(node: &Node, token_digest: &str) -> bool {
    matches!(
        node.auth.store().device_for_token_digest(token_digest, kampr_auth::now()).await,
        Ok(Some(device)) if device.role.writes()
    )
}

fn set_session(sealed: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{}={sealed}; Path=/; Max-Age={}; Secure; HttpOnly; SameSite=Lax",
        proxy::SESSION_COOKIE,
        seal::LIFETIME
    ))
    .expect("a sealed cookie is base64url and dots")
}

async fn serve(node: &Node, host: &str, request: Request) -> Response {
    if request.uri().path() == "/_kampr/open" {
        let ticket = request
            .uri()
            .query()
            .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("t=")))
            .unwrap_or_default();
        let Some(pass) = node.forwards.passes.redeem(ticket, host) else {
            return locked();
        };
        let Ok(landing) = HeaderValue::from_str(&pass.landing) else {
            return refuse(StatusCode::BAD_REQUEST, "no such path");
        };
        let now = kampr_auth::now();
        let claims = Claims {
            token_digest: kampr_auth::secret::digest(&pass.token),
            host: pass.host,
            machine: pass.machine,
            port: pass.port,
            issued: now,
            opened: now,
        };
        if !still_allowed(node, &claims.token_digest).await {
            return locked();
        }
        let Some(sealed) = node.forwards.seal.sign(&claims) else {
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, "no randomness for a key");
        };
        return (
            StatusCode::SEE_OTHER,
            [
                (LOCATION, landing),
                (SET_COOKIE, set_session(&sealed)),
                (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
        )
            .into_response();
    }
    let Some(cookie) = session_cookie(&request) else {
        return locked();
    };
    let Some((claims, renewed)) = node.forwards.seal.admit(&cookie, host, kampr_auth::now()) else {
        return locked();
    };
    if !still_allowed(node, &claims.token_digest).await {
        return locked();
    }
    let mut response = proxy::proxy(node, &claims.machine, claims.port, host, request)
        .await
        .into_response();
    if let Some(sealed) = renewed {
        response.headers_mut().append(SET_COOKIE, set_session(&sealed));
    }
    response
}

#[derive(Deserialize)]
pub struct Mint {
    node: String,
    port: u16,
    #[serde(default = "front_page")]
    path: String,
}

fn front_page() -> String {
    "/".into()
}

fn gate(node: &Node) -> Option<String> {
    let dir = std::path::Path::new(&node.config.config_dir);
    let text = std::fs::read_to_string(dir.join("gate")).ok()?;
    let secret = text.trim();
    (secret.len() == 64 && secret.chars().all(|c| c.is_ascii_hexdigit())).then(|| secret.to_string())
}

pub async fn mint(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    headers: HeaderMap,
    Json(asked): Json<Mint>,
) -> Response {
    if let Some(refusal) = auth.refused(&node, "forward") {
        return refusal;
    }
    let Some(domain) = node.forwards.domain() else {
        return refuse(
            StatusCode::CONFLICT,
            "this node serves no forwards: set [forward] domain",
        );
    };
    if asked.port == 0 {
        return refuse(StatusCode::BAD_REQUEST, "no such port");
    }
    let Some(landing) = landing::landing(&asked.path) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "a path starts with / and holds no control characters",
        );
    };
    let herd = node.herd();
    let machine = label::machine_in(&herd.nodes, &asked.node);
    let labels = label::labels(&herd.nodes);
    let Some((name, _)) = labels.iter().find(|(_, id)| id == machine) else {
        return refuse(StatusCode::NOT_FOUND, "no such machine in the herd");
    };
    let Some(token) = crate::http::bearer(&headers) else {
        return refuse(StatusCode::UNAUTHORIZED, "no device token");
    };
    let host = format!("{}-{name}.{domain}", asked.port);
    let pass = Pass {
        token,
        host: host.clone(),
        machine: machine.to_string(),
        port: asked.port,
        landing,
    };
    let Ok(ticket) = node.forwards.passes.ticket(pass) else {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, "no randomness for a ticket");
    };
    let origin = url::Url::parse(&node.origin).ok();
    let scheme = origin.as_ref().map_or("https", |o| o.scheme()).to_string();
    let port = origin
        .as_ref()
        .and_then(|o| o.port())
        .map(|p| format!(":{p}"))
        .unwrap_or_default();
    let unlock = gate(&node)
        .map(|secret| format!("/_gate/{secret}"))
        .unwrap_or_default();
    node.auth.audit().record(
        &kampr_auth::Entry::new("forward.open")
            .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
            .peer(&auth.peer)
            .detail(json!({ "node": machine, "port": asked.port, "host": host })),
    );
    crate::http::private_json(json!({
        "url": format!("{scheme}://{host}{port}{unlock}/_kampr/open?t={ticket}"),
        "host": host,
    }))
}
