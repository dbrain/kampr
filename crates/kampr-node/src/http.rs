use crate::assetlinks;
use crate::assets;
use crate::attach;
use crate::forwarded;
use crate::serving::{self, Serving};
use crate::session;
use crate::state::{BUILD, Node};
use anyhow::{Context, Result};
use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderMap, HeaderName,
    IF_NONE_MATCH, ORIGIN, REFERRER_POLICY, SEC_WEBSOCKET_PROTOCOL, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use kampr_auth::{AuthError, Delivery, Device, Role};
use kampr_core::local_node::Cleartext;
use kampr_core::wire::ErrorCode;
use kampr_mesh::ws::{IncomingUpgrade, ServerSocket};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, Predicate};
use tower_http::set_header::SetResponseHeaderLayer;

/// `'wasm-unsafe-eval'` is what a Compose Multiplatform wasm bundle needs and is strictly weaker
/// than `'unsafe-eval'`: it permits WebAssembly compilation and nothing else.
///
/// The `style-src` hash covers the single `<style>` CMP injects into its shadow root: the
/// `:host` rule that stops the OS long-press callout and anchors the offscreen input, and since
/// 1.12 that input's own rules, which keep its caret and text invisible and place it where the IME
/// expects. A hash rather than `'unsafe-inline'` because pane output is the most
/// attacker-influenced surface here — and note a browser ignores `'unsafe-inline'` entirely once
/// any hash is present, so the two cannot be combined as a belt-and-braces.
/// `scripts/wasm-csp-check.py` fails the gate when a CMP upgrade changes the stylesheet.
///
/// `connect-src 'self'` and Google Fonts' file host, nothing else. A bare `ws:` / `wss:` matches
/// *any* host, which hands anything that gets a script onto this page a clean channel out; CSP3
/// resolves `'self'` to the same-origin WebSocket, so the schemes bought nothing. Compose 1.12
/// fetches a Noto face from `fonts.gstatic.com` for a glyph the bundled fonts lack, which needs
/// both the fetch (`connect-src`) and the face (`font-src`); refused, it retries for as long as
/// the page is open and the glyph stays tofu.
const CSP: &str = "default-src 'self'; \
     script-src 'self' 'wasm-unsafe-eval'; \
     style-src 'self' 'sha256-Hm/tualSbYtFIS/krGDX1T6/lqsNMaVM5uCgDTlC8o4='; \
     img-src 'self' data: blob:; \
     media-src 'self'; \
     font-src 'self' data: https://fonts.gstatic.com; \
     connect-src 'self' https://fonts.gstatic.com; \
     worker-src 'self' blob:; \
     frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'none'";

const TOKEN_PROTOCOL: &str = "kampr.token.";

/// The largest client message the node will read.
///
/// Every message but one is small — a `prefs` blob is capped at 2 KiB by the store — and a
/// library's default, tungstenite's was 64 MiB, is a `serde_json::Value` a stranger can ask this
/// node to build. The exception is `paste`, which carries a file the operator chose, and it is
/// the reason this may not simply be a round number: the client refuses at
/// [`kampr_journal::attach::MAX_BYTES`] and *says so on screen*, so everything under that must
/// fit through here. A 1 MiB ceiling meant
/// every attachment between the two was encoded, sent, and killed the socket mid-write — with the
/// composer already reading "sent", because a paste has no acknowledgement to withdraw.
///
/// Base64 is four bytes for every three, and the envelope around it is a pane id and a filename.
const MAX_MESSAGE_BYTES: usize = (kampr_journal::attach::MAX_BYTES as usize).div_ceil(3) * 4 + 64 * 1024;

/// The same bound for `/mesh`, which cannot be the same number.
///
/// A mesh link is the client protocol backwards, so the hub *reads* a peer's **server** frames —
/// including a scrollback document, sized at roughly 4 MB for a pane deep enough to fill the ring
/// (`kampr_core::scrollback::DEFAULT_MAX_ROWS`). 16 MiB is what tungstenite already enforced per
/// *frame*, so it is the real ceiling on anything a peer can send today; applying it as the
/// message ceiling too cuts that from 64 MiB and changes nothing that works. What bounds the
/// anonymous half of this endpoint is the handshake semaphore, not this.
const MAX_MESH_MESSAGE_BYTES: usize = kampr_mesh::MAX_MESSAGE_BYTES;

pub fn router(node: Arc<Node>) -> Router {
    let secured = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::overriding(name, HeaderValue::from_static(value))
    };
    // Built here rather than per request: the one endpoint that has to answer a stranger is the
    // one that must not do work for one.
    let asset_links = assetlinks::document(&node.config.android);
    let hsts = node
        .config
        .server
        .tls
        .enabled
        .then(|| secured(STRICT_TRANSPORT_SECURITY, "max-age=31536000; includeSubDomains"));
    Router::new()
        .route("/ws", get(websocket))
        // Unauthenticated by necessity: Android reads this to decide whether the app asking for a
        // passkey is the app this node delegates to, which is a question that arises before any
        // credential exists.
        .route(
            "/.well-known/assetlinks.json",
            get(move || std::future::ready(asset_links_response(asset_links.clone()))),
        )
        .route("/mesh", get(mesh_socket))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/node", get(node_info))
        .route("/api/devices", get(devices))
        .route("/api/devices/{id}/revoke", post(revoke_device))
        .route("/api/devices/{id}/role", post(set_role))
        .route("/api/devices/{id}/renew", post(renew_device))
        .route("/api/pair", post(create_pairing))
        .route("/api/grants", get(crate::grants_api::list))
        .route("/api/grants/{id}/mode", put(crate::grants_api::set_mode))
        .route(
            "/api/grants/{id}/rules/{rule}",
            delete(crate::grants_api::remove_rule),
        )
        .route("/api/audit", get(crate::grants_api::audit))
        .route("/api/mesh", get(mesh_state))
        .route("/api/mesh/invite", post(create_mesh_invite))
        .route("/api/mesh/{id}/revoke", post(revoke_mesh_node))
        .route("/api/warm", get(warm))
        .route("/api/forward", post(crate::forward::mint))
        .route("/api/attachment/{*locator}", get(attachment).post(mint_stream))
        .route("/api/stream/{ticket}", get(stream))
        // A raw `Body` is never held to axum's 2 MB `DefaultBodyLimit` — that limit lives in the
        // buffering extractors — so an upload streams to disk at whatever size it is.
        .route("/api/upload/{*locator}", post(crate::upload_route::upload))
        .route(
            "/api/copy/{ticket}",
            get(crate::copy::give).post(crate::copy::take),
        )
        .route("/api/answer", post(crate::answer_api::answer))
        .route("/api/approve", post(crate::answer_api::approve))
        .route("/api/act", post(crate::answer_api::act))
        .route("/api/push", get(push_state))
        .route("/api/push/subscribe", post(push_subscribe))
        .route("/api/push/unsubscribe", post(push_unsubscribe))
        .route("/api/push/rules", post(push_rule))
        .route("/auth/pair", post(redeem_pairing))
        .route("/auth/logout", post(sign_out))
        .route("/auth/webauthn/register/start", post(register_start))
        .route("/auth/webauthn/register/finish", post(register_finish))
        .route("/auth/webauthn/authenticate/start", post(authenticate_start))
        .route("/auth/webauthn/authenticate/finish", post(authenticate_finish))
        .fallback(get(static_asset))
        // The wasm bundle is ~12 MB of the ~13 MB first load, it is content-hashed so every
        // release is a fresh URL, and `application/wasm` is in no reverse proxy's default
        // `gzip_types` — so nothing downstream compresses it if this does not. Brotli and gzip
        // only: `zstd` buys a few per cent over brotli on a bundle no browser asks for it on.
        // The layer is outside the WebSocket routes' concern by construction — a 101 has no body.
        .layer(
            CompressionLayer::new()
                .br(true)
                .gzip(true)
                .compress_when(DefaultPredicate::new().and(not_a_download)),
        )
        .layer(secured(CONTENT_SECURITY_POLICY, CSP))
        .layer(secured(X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(secured(X_FRAME_OPTIONS, "DENY"))
        .layer(secured(REFERRER_POLICY, "no-referrer"))
        .layer(tower::util::option_layer(hsts))
        .layer(axum::middleware::from_fn_with_state(
            node.clone(),
            crate::forward::route,
        ))
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(forwarded::Seen::new(&node.state_dir)),
            forwarded::record,
        ))
        .with_state(node)
}

/// A file that answers ranges, a zip, a copy and media go out as the bytes they are. Compressing any of
/// them would make a `Content-Range` count bytes of a body the client never sees, drop the
/// `Content-Length` a download's progress and a player's duration and seeking are drawn from, and
/// spend the node's CPU deflating what is usually already compressed.
fn not_a_download(
    _: StatusCode,
    _: axum::http::Version,
    headers: &HeaderMap,
    _: &axum::http::Extensions,
) -> bool {
    !headers.contains_key(axum::http::header::ACCEPT_RANGES)
        && !headers.contains_key(axum::http::header::CONTENT_RANGE)
        && headers.get(CONTENT_TYPE).is_none_or(|t| {
            t != crate::zipped::ZIP
                && t != crate::zipped::TAR
                && !t.as_bytes().starts_with(b"audio/")
                && !t.as_bytes().starts_with(b"video/")
        })
}

pub async fn serve(node: Arc<Node>) -> Result<()> {
    let served = std::pin::pin!(listen(node.clone()));
    let outcome = tokio::select! {
        outcome = served => outcome,
        signal = interrupted() => {
            tracing::info!(%signal, "shutting down");
            Ok(())
        }
    };
    node.restore_desks().await;
    outcome
}

async fn listen(node: Arc<Node>) -> Result<()> {
    let addr = node.config.bind_addr().context("server.bind")?;
    match node.config.server.cleartext() {
        Cleartext::Refuse(why) => anyhow::bail!(why),
        Cleartext::Warn(why) => tracing::warn!("{why}"),
        Cleartext::Fine => {}
    }
    serving::raise_open_files();
    let app = router(node.clone());
    let tls = &node.config.server.tls;
    if tls.enabled {
        let acceptor = serving::tls_acceptor(tls.cert.as_ref(), tls.key.as_ref())?;
        let listener = bind(addr).with_context(|| format!("binding {addr}"))?;
        return serving::serve_tls(listener, app, Serving::default(), acceptor)
            .await
            .context("serving https");
    }
    let listener = bind(addr).with_context(|| format!("binding {addr}"))?;
    serve_on(listener, app).await
}

/// tokio's own bind listens with a backlog of 128, and a burst of connections bigger than that
/// arriving faster than the accept loop takes them is dropped by the kernel: every client caught
/// in it, a phone among a stranger's flood of pairing attempts, waits out a SYN retransmit, a
/// second at least. Linux clamps this to `net.core.somaxconn`.
const BACKLOG: u32 = 4096;

pub fn bind(addr: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let socket = match addr {
        SocketAddr::V4(_) => tokio::net::TcpSocket::new_v4()?,
        SocketAddr::V6(_) => tokio::net::TcpSocket::new_v6()?,
    };
    socket.set_reuseaddr(true)?;
    socket.bind(addr)?;
    socket.listen(BACKLOG)
}

/// **Nothing is drained.** The signal is caught for the one thing that has to happen off this
/// process — putting back an agents view this node set at somebody's desk, which nothing else
/// knows about — and then the node goes, exactly as fast as it did when the signal killed it.
async fn interrupted() -> &'static str {
    #[cfg(unix)]
    {
        let mut term = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(term) => term,
            Err(_) => return std::future::pending().await,
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => "SIGINT",
            _ = term.recv() => "SIGTERM",
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        "SIGINT"
    }
}

pub async fn serve_on(listener: tokio::net::TcpListener, app: Router) -> Result<()> {
    serving::serve(listener, app, Serving::default())
        .await
        .context("serving http")
}

pub struct Authenticated {
    pub device: Device,
    pub peer: String,
}

/// The address a rate limit is keyed on, resolved once and the same way for every endpoint.
pub struct Peer(pub String);

impl FromRequestParts<Arc<Node>> for Peer {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, node: &Arc<Node>) -> Result<Self, Self::Rejection> {
        Ok(Self(peer_of(
            node,
            &parts.headers,
            parts.extensions.get::<ConnectInfo<SocketAddr>>(),
        )))
    }
}

impl FromRequestParts<Arc<Node>> for Authenticated {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, node: &Arc<Node>) -> Result<Self, Response> {
        let peer = peer_of(
            node,
            &parts.headers,
            parts.extensions.get::<ConnectInfo<SocketAddr>>(),
        );
        if !same_origin(node, &parts.headers, &parts.method, &parts.uri) {
            return Err(refuse(StatusCode::FORBIDDEN, "cross-origin request refused"));
        }
        let token =
            bearer(&parts.headers).ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "no device token"))?;
        node.auth
            .authenticate(&token, &peer)
            .await
            .map(|device| Self { device, peer })
            .map_err(auth_rejection)
    }
}

impl Authenticated {
    /// `Some` is the refusal to return; `None` means the device may write.
    ///
    /// Recorded, because this is the same gap the socket had (probe #125): the device inventory
    /// and the pairing surface are exactly what a half-trusted device probes, and a 403 that
    /// leaves no line behind is a probe nobody can see. `verb` names the surface, and it is what
    /// the loop rule counts.
    pub(crate) fn refused(&self, node: &Node, verb: &str) -> Option<Response> {
        if self.device.role.writes() {
            return None;
        }
        self.refusal(node, verb, "this device is read-only")
    }

    /// The device inventory, pairing and the mesh: what an agent's grant must not reach, or it
    /// could mint itself a device that outlives the grant.
    pub(crate) fn refused_unless_admin(&self, node: &Node, verb: &str) -> Option<Response> {
        match self.device.role {
            Role::Full => None,
            Role::Agent => self.refusal(node, verb, "an agent's grant cannot manage devices"),
            Role::Readonly => self.refusal(node, verb, "this device is read-only"),
        }
    }

    /// A file on a machine. An agent's grant is judged for one, and these routes judge nothing.
    pub(crate) fn refused_files(&self, node: &Node, verb: &str) -> Option<Response> {
        match self.device.role {
            Role::Agent => self.refusal(node, verb, "an agent's grant reaches files with kampr_copy"),
            _ => self.refused(node, verb),
        }
    }

    fn refusal(&self, node: &Node, verb: &str, message: &str) -> Option<Response> {
        node.auth.record_refusal(
            &self.device,
            &self.peer,
            verb,
            None,
            json!({ "code": ErrorCode::NotWriter }),
        );
        Some(refuse(StatusCode::FORBIDDEN, message))
    }
}

fn auth_rejection(error: AuthError) -> Response {
    match error {
        AuthError::RateLimited => refuse(StatusCode::TOO_MANY_REQUESTS, "too many attempts"),
        _ => refuse(StatusCode::UNAUTHORIZED, "this device is not authorised"),
    }
}

/// Anything carrying a token or a device list. `no-store` because a shared cache between the
/// phone and the node must not keep either.
pub(crate) fn private_json(value: Value) -> Response {
    (StatusCode::OK, [(CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

/// A `StoreError` names the database path. The operator gets it in the log; the client gets the
/// status code.
pub(crate) fn store_failure(context: &str, error: &dyn std::fmt::Display) -> Response {
    tracing::error!(%context, error = %error, "device store call failed");
    refuse(
        StatusCode::INTERNAL_SERVER_ERROR,
        "the device store is unavailable",
    )
}

pub fn refuse(status: StatusCode, message: &str) -> Response {
    (
        status,
        [(CACHE_CONTROL, "no-store")],
        Json(json!({ "error": message })),
    )
        .into_response()
}

fn peer_of(node: &Node, headers: &HeaderMap, connect: Option<&ConnectInfo<SocketAddr>>) -> String {
    forwarded::peer(&node.config.server.trust_proxy, headers, connect.map(|c| c.0))
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok())
        && let Some(token) = value.strip_prefix("Bearer ")
    {
        return Some(token.trim().to_string());
    }
    subprotocol_token(headers)
}

/// A browser cannot set headers on a WebSocket handshake, so the token rides in the subprotocol —
/// and the node has to echo the exact value back or the handshake fails.
fn subprotocol_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())?
        .split(',')
        .map(str::trim)
        .find_map(|p| p.strip_prefix(TOKEN_PROTOCOL))
        .map(str::to_string)
}

/// A browser sends `Origin` on every WebSocket upgrade and every cross-origin write, so requiring
/// it to match a list the *node* owns is what stops a page on another origin from driving it.
///
/// The list comes from the bind address and `extra_origins`, never from the request's own `Host`:
/// a DNS-rebinding attacker who points a domain at this node's address controls both headers, so
/// reflecting `Host` lets them satisfy the gate with their own claim.
///
/// `GET` outside `/ws` is deliberately exempt, and that is only safe because **no credential this
/// node accepts is ambient**: a bearer header and a WebSocket subprotocol both have to be set by
/// the caller, and a cross-origin page cannot set either. A stream ticket rides in a `GET`'s path,
/// but a browser never attaches it by itself and it is minted only by a gated `POST`. Reintroducing a cookie credential would
/// turn every un-gated `GET` into a CSRF read, so it would have to gate them too.
fn same_origin(node: &Node, headers: &HeaderMap, method: &Method, uri: &Uri) -> bool {
    let guarded = uri.path() == "/ws" || !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if !guarded {
        return true;
    }
    match headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(origin) => node.allowed_origins.iter().any(|a| a == origin),
        // No `Origin` is a non-browser client, which cannot be tricked into making the request.
        None => true,
    }
}

#[derive(serde::Deserialize)]
struct SocketQuery {
    session: Option<String>,
}

/// Longer than any directory a person reads on one line, and short enough that a label cannot
/// grow a notification without bound.
const LABEL_MOST: usize = 120;

fn label(said: Option<String>) -> Option<String> {
    let label: String = said?
        .chars()
        .filter(|c| !c.is_control())
        .take(LABEL_MOST)
        .collect();
    let label = label.trim();
    (!label.is_empty()).then(|| label.to_string())
}

async fn websocket(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<SocketQuery>,
    upgrade: IncomingUpgrade,
) -> Response {
    let Authenticated { device, peer } = auth;
    let label = label(query.session);
    // One token opens as many sockets as its holder likes and each is a session with its own
    // queue and its own pane pumps, so the bound is on live sessions rather than on the rate.
    let Ok(permit) = node.sockets.clone().try_acquire_owned() else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "this node is serving all the sessions it will",
        );
    };
    let protocol = headers
        .get(SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(',')
                .map(str::trim)
                .find(|p| p.starts_with(TOKEN_PROTOCOL))
        })
        .and_then(|p| HeaderValue::from_str(p).ok());
    upgraded(upgrade, MAX_MESSAGE_BYTES, protocol, move |socket| async move {
        let _permit = permit;
        session::run(socket, node, device, peer, label).await;
    })
}

fn upgraded<F, Fut>(upgrade: IncomingUpgrade, max: usize, protocol: Option<HeaderValue>, serve: F) -> Response
where
    F: FnOnce(ServerSocket) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (response, socket) = match upgrade.upgrade(kampr_mesh::ws::options(max)) {
        Ok(upgraded) => upgraded,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    tokio::spawn(async move {
        match socket.await {
            Ok(socket) => serve(socket).await,
            Err(e) => tracing::debug!(error = %e, "a websocket upgrade did not complete"),
        }
    });
    let mut response = response.map(axum::body::Body::new);
    if let Some(protocol) = protocol {
        response.headers_mut().insert(SEC_WEBSOCKET_PROTOCOL, protocol);
    }
    response
}

/// A peer node dialling in. **No device token and no `Origin` check**, deliberately: mesh
/// authentication is a mutual ed25519 handshake carried inside the socket, and it is a different
/// credential space from anything a browser holds. A page that opens this socket gets as far as
/// being asked to sign a challenge with a key it does not have.
async fn mesh_socket(State(node): State<Arc<Node>>, Peer(peer): Peer, upgrade: IncomingUpgrade) -> Response {
    if !node.config.mesh.accept {
        return refuse(StatusCode::NOT_FOUND, "this node does not accept mesh links");
    }
    // Before the upgrade, because past it an anonymous caller may buy an argon2id pass at 19 MiB.
    // This bounds the memory when addresses rotate; the per-address limiter runs inside the
    // handshake, once the key is known, so it is never charged to a node already enrolled here.
    let Ok(permit) = node.handshakes.clone().try_acquire_owned() else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "this node is busy; try again shortly",
        );
    };
    upgraded(upgrade, MAX_MESH_MESSAGE_BYTES, None, move |socket| {
        crate::mesh::accept(socket, node, peer, permit)
    })
}

/// The herd's own membership list: who may join, who is joined, and how far away they are.
async fn mesh_state(State(node): State<Arc<Node>>, auth: Authenticated) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.mesh") {
        return response;
    }
    let mesh = node.auth.store().mesh();
    let (peers, hubs) = match (
        mesh.nodes(kampr_auth::MeshRole::Peer).await,
        mesh.nodes(kampr_auth::MeshRole::Hub).await,
    ) {
        (Ok(peers), Ok(hubs)) => (peers, hubs),
        (Err(e), _) | (_, Err(e)) => return store_failure("mesh", &e),
    };
    let live = node.peers.links();
    let described = |node_row: &kampr_auth::MeshNode| {
        let link = live.iter().find(|l| l.pubkey == node_row.pubkey);
        json!({
            "node_id": node_row.node_id,
            "name": node_row.name,
            "fingerprint": node_row.fingerprint(),
            "url": node_row.url,
            "created_at": node_row.created_at,
            "last_seen_at": node_row.last_seen_at,
            "revoked_at": node_row.revoked_at,
            "online": link.is_some(),
            "rtt_ms": link.and_then(|l| l.rtt_ms()),
            "build": link.map(|l| l.build.clone()),
        })
    };
    let identity = node.identity().ok();
    private_json(json!({
        "node_id": node.config.node_id,
        "fingerprint": identity.map(|i| i.fingerprint()),
        "accepts": node.config.mesh.accept,
        "peers": peers.iter().map(described).collect::<Vec<_>>(),
        "hubs": hubs.iter().map(described).collect::<Vec<_>>(),
    }))
}

/// A single-use join code. Separate from a device pairing code on purpose: one enrols a browser,
/// the other enrols a node, and neither is redeemable for the other.
async fn create_mesh_invite(State(node): State<Arc<Node>>, auth: Authenticated) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.mesh.invite") {
        return response;
    }
    if !node.config.mesh.accept {
        return refuse(
            StatusCode::CONFLICT,
            "this node is not a hub: set `accept = true` under `[mesh]` in config.toml and restart it",
        );
    }
    let now = kampr_auth::now();
    let ttl = node.auth.policy().pairing_ttl.as_secs() as i64;
    let mesh = node.auth.store().mesh();
    let _ = mesh.expire_invites(now).await;
    let identity = match node.identity() {
        Ok(identity) => identity,
        Err(e) => return store_failure("mesh identity", &e),
    };
    match mesh.invite(now, now + ttl).await {
        Ok(code) => private_json(json!({
            "code": code,
            "expires_in": ttl,
            "fingerprint": identity.fingerprint(),
            "url": node.origin,
        })),
        Err(e) => store_failure("mesh invite", &e),
    }
}

/// Revocation has to bite on the connection that is already open, not at the next handshake.
async fn revoke_mesh_node(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(id): Path<String>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.mesh.revoke") {
        return response;
    }
    match node.auth.store().mesh().revoke(&id, kampr_auth::now()).await {
        Ok(Some(revoked)) => {
            node.peers.disconnect(&revoked.pubkey);
            node.peers.disconnect(&revoked.node_id);
            node.auth.audit().record(
                &kampr_auth::Entry::new("mesh.revoked")
                    .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
                    .peer(&auth.peer)
                    .detail(json!({ "node": revoked.node_id, "fingerprint": revoked.fingerprint() })),
            );
            private_json(json!({ "revoked": revoked.node_id }))
        }
        Ok(None) => refuse(StatusCode::NOT_FOUND, "no such node in this herd"),
        Err(e) => store_failure("mesh revoke", &e),
    }
}

/// What a client needs before it has a token: the node's name, and what this origin can and
/// cannot do. Deliberately says nothing about who is enrolled.
async fn node_info(State(node): State<Arc<Node>>) -> Response {
    let tier = node.auth.tier();
    // Whether the node is claimed is the one thing on this page a first run branches on, and an
    // unreadable store cannot answer it. Saying "nobody is enrolled" would invite a stranger to
    // claim a node that is already somebody's.
    let enrolled = match node.auth.devices().await {
        Ok(devices) => devices.iter().any(|d| d.active(kampr_auth::now())),
        Err(e) => return store_failure("node_info", &e),
    };
    Json(json!({
        "node_id": node.config.node_id,
        "node_name": node.config.node_name,
        "build": BUILD,
        "protocol": kampr_core::wire::PROTOCOL,
        "bundle": assets::has_bundle(),
        "security": {
            "tier": tier.tier,
            "origin": tier.origin,
            "encrypted": tier.secure_context,
            "passkeys": tier.passkeys,
            "push": tier.push,
            "installable": tier.installable,
            "unlocks": tier.locked(),
        },
        "enrolled": enrolled,
    }))
    .into_response()
}

/// What this device may do about notifications, and what it has already asked for.
///
/// **`available` is the only thing a client should branch on.** It is false whenever the origin is
/// not a secure context, whenever the operator turned push off, and whenever no VAPID key could be
/// loaded — three different reasons a subscribe button must be absent rather than present and
/// failing at the last step.
async fn push_state(State(node): State<Arc<Node>>, auth: Authenticated) -> Response {
    let tier = node.auth.tier();
    let subscriptions = node
        .auth
        .store()
        .push_subscriptions_for(&auth.device.id)
        .await
        .unwrap_or_default();
    let rules = node
        .auth
        .store()
        .push_rules(&auth.device.id)
        .await
        .unwrap_or_default();
    private_json(json!({
        "available": node.push.available(),
        "key": node.push.public_key(),
        "secure_context": tier.secure_context,
        "unlocks": tier.locked(),
        "subscribed": !subscriptions.is_empty(),
        "endpoints": subscriptions.iter().map(|s| json!({
            "kind": s.kind, "endpoint": s.endpoint, "v": s.payload_version
        })).collect::<Vec<_>>(),
        "rules": rules,
    }))
}

/// `GET /api/attachment/{pane}/{id}` — the bytes an `att` header stands for.
///
/// **The websocket never carries them.** It is also carrying live terminal frames, and the
/// biggest attachment measured is 2.22 MB in one record (probe #247): pushing that down the same
/// socket head-of-lines every pane on the connection for as long as a phone link takes to drain
/// it. So the header goes on the wire, the operator decides, and the bytes come over HTTP once.
///
/// A pane id is `<node_id>/<local>` and the client sends that slash literally, so the path is
/// **three** segments and not two. Exactly three: anything else is refused rather than guessed at,
/// because a wrong guess about which part is the pane is a check anchored on the wrong pane.
///
/// **A read-only device may fetch a record's attachment.** Looking at a screenshot somebody pasted
/// into an agent session is reading, and it is the whole point of a device you half-trust with a
/// screen.
///
/// **A file id is a different question and carries a different gate.** It names any path on this
/// machine and nothing minted it, so it is answered only for a device that may send input — that
/// device can already `cat` the file through the terminal it is typing into, and a read-only one
/// cannot. The refusal is the ordinary read-only `403` with an audit line, decided from the id's
/// own shape before anything on disk is looked at, so it says nothing about the path.
async fn attachment(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(locator): Path<String>,
    headers: HeaderMap,
) -> Response {
    serve_attachment(node, auth, &locator, &headers).await
}

/// `POST /api/attachment/{pane}/{id}` — a stream ticket for what the `GET` would serve.
///
/// A media element cannot send an `Authorization` header, so it is handed a URL that stands for
/// this device's token and this one locator. The gates the `GET` decides from the locator's shape
/// are decided here too, so a read-only device is not handed a ticket for a path it would be
/// refused; nothing on disk is looked at until the ticket is used.
async fn mint_stream(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(locator): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(parsed) = parse_locator(&locator) else {
        return no_such_attachment();
    };
    if parsed.source.as_ref().is_some_and(|s| s.is_path_form())
        && let Some(response) = auth.refused_files(&node, "api.attachment.path")
    {
        return response;
    }
    let Some(token) = bearer(&headers) else {
        return refuse(StatusCode::UNAUTHORIZED, "no device token");
    };
    match node.stream_tickets.mint(&token, &locator) {
        Ok(ticket) => private_json(json!({ "ticket": ticket })),
        Err(e) => {
            tracing::error!(error = %e, "minting a stream ticket");
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "no ticket could be minted")
        }
    }
}

/// `GET /api/stream/{ticket}` — what `GET /api/attachment/{locator}` serves, with the ticket in
/// place of the header. The token behind it is authenticated again on every request, so revoking
/// or expiring the device stops a player between two ranges.
async fn stream(
    State(node): State<Arc<Node>>,
    Peer(peer): Peer,
    Path(ticket): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(grant) = node.stream_tickets.redeem(&ticket) else {
        return no_such_attachment();
    };
    let device = match node.auth.authenticate(&grant.token, &peer).await {
        Ok(device) => device,
        Err(e) => return auth_rejection(e),
    };
    serve_attachment(node, Authenticated { device, peer }, &grant.locator, &headers).await
}

fn no_such_attachment() -> Response {
    refuse(StatusCode::NOT_FOUND, "no such attachment")
}

struct ParsedLocator<'a> {
    node_id: &'a str,
    pane: String,
    id: &'a str,
    source: Option<kampr_journal::Source>,
}

fn parse_locator(locator: &str) -> Option<ParsedLocator<'_>> {
    let mut parts = locator.split('/');
    let (Some(node_id), Some(local), Some(id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if node_id.is_empty() || local.is_empty() || id.is_empty() {
        return None;
    }
    let source = kampr_journal::Source::decode(id).ok();
    if matches!(source, Some(kampr_journal::Source::Copy(_))) {
        return None;
    }
    Some(ParsedLocator {
        node_id,
        pane: format!("{node_id}/{local}"),
        id,
        source,
    })
}

async fn serve_attachment(
    node: Arc<Node>,
    auth: Authenticated,
    locator: &str,
    headers: &HeaderMap,
) -> Response {
    let Some(ParsedLocator {
        node_id,
        pane,
        id,
        source,
    }) = parse_locator(locator)
    else {
        return no_such_attachment();
    };
    let id = id.to_string();
    // Every path form reads a file this node can see, so every one is gated as typing is, and
    // decided here rather than after the mesh hop — a hub must refuse them on its own device row.
    if let Some(source) = source.as_ref().filter(|s| s.is_path_form()) {
        if let Some(response) = auth.refused_files(&node, "api.attachment.path") {
            return response;
        }
        // Routed by node id alone: a path names a machine, not a pane, so a client with no pane
        // on that node anchors the request on `<node>/_`.
        let span = headers
            .get(axum::http::header::RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(crate::served::parse_range);
        if node.route(node_id).is_none() {
            return attach::relay(&node.peers, &pane, &id, span).await;
        }
        return attach::serve_path(node.sessions.git(), source, &node.config.journal_home(), span).await;
    }
    if let Some(kampr_journal::Source::Graphic(image) | kampr_journal::Source::Original(image)) = source {
        if node.resolve(&pane).is_none() {
            return attach::relay(&node.peers, &pane, &id, None).await;
        }
        let original = matches!(source, Some(kampr_journal::Source::Original(_)));
        return attach::serve_graphic(node, pane, image, original).await;
    }
    // **Deliberately not a path form.** A `paste` id names a file inside this node's own pastes
    // directory or it names nothing at all, and `serve_paste` proves that before it reads a byte —
    // so it carries the *record* gate rather than the typing one, and the device that may only
    // look can look at the screenshot somebody pasted.
    let pasted = match source {
        Some(kampr_journal::Source::Paste(file)) => Some(file),
        _ => None,
    };
    // A pane this node does not own is served by the node that does, over the mesh link that node
    // dialled — it has no inbound path for this hub to fetch from (ADR 0007), so the bytes come
    // back the way the frames do.
    if node.resolve(&pane).is_none() {
        return attach::relay(&node.peers, &pane, &id, None).await;
    }
    // Both halves are file IO and the *first* is the expensive one: a miss walks every project
    // directory and reads both ends of up to 64 transcripts. Leaving it on the executor put tens
    // of megabytes of synchronous reads on a tokio worker for a request any device may make.
    let served = tokio::task::spawn_blocking(move || {
        if let Some(file) = pasted {
            let dir = node.state_dir.join("pastes");
            return Some(attach::serve_paste(&file, &dir));
        }
        let transcript = transcript_of(&node, &pane)?;
        Some(attach::serve(&node.journals(), &transcript, &id))
    })
    .await;
    match served {
        Ok(Some(response)) => response,
        Ok(None) => no_such_attachment(),
        Err(_) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the attachment could not be read",
        ),
    }
}

/// The transcript this pane is on *now*, derived by the node from the same three handles
/// `convo` uses. **The request has no say in it**, which is what makes it usable as the proof
/// that an id belongs to the pane it was asked for.
pub(crate) fn transcript_of(node: &Node, pane: &str) -> Option<std::path::PathBuf> {
    let (session, local) = node.resolve(pane)?;
    let herd = node.herd();
    let entry = herd.pane(pane)?;
    let journals = node.journals();
    let identity = crate::convo::identity(&journals, &session, &local);
    journals
        .locate(
            pane,
            entry.agent.as_deref(),
            identity.announced.as_ref(),
            entry.cwd.as_deref().map(std::path::Path::new),
            &identity.harness,
        )
        .ok()
        .flatten()
}

#[derive(Debug, Deserialize)]
struct WarmQuery {
    #[serde(default)]
    pane: Option<String>,
}

/// Warm resume, in one request.
///
/// The service worker fetches this while a push notification is still being read, so the tap that
/// follows opens onto data rather than onto a load (findings §3.11). It is the herd plus, when a
/// pane is named, that pane's outstanding question — a few kilobytes, and the same shapes the
/// socket sends, so a client seeds its store from it with no second code path.
///
/// It is **not** the grid. A full grid is ~4 KB but reproducing the wire's style interning outside
/// a live connection would be a second encoder, and the socket delivers the real one within a
/// second of the tap. What this removes is the empty herd and the unanswered question.
async fn warm(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    axum::extract::Query(query): axum::extract::Query<WarmQuery>,
) -> Response {
    let herd = node.herd();
    let mut body = json!({
        "t": "herd",
        "nodes": herd.nodes,
        "panes": herd.panes,
        "role": auth.device.role,
    });
    // **Only a pane the herd calls blocked.** A dialog is read off the screen (probe #42) and a
    // screen holds whatever the agent last printed, so a pane that is not waiting on anybody can
    // still carry something shaped like a question — a numbered list in build output, a cursor
    // beside two aligned lines. The socket path has always gated on `blocked`; this one did not,
    // and it is the same read.
    let blocked = |pane: &str| {
        herd.pane(pane).map(|p| p.agent_status) == Some(kampr_core::provider::AgentStatus::Blocked)
    };
    if let Some(pane) = query.pane.as_deref()
        && let Some(asked) = node.hooks.question(pane)
    {
        body["pending"] = serde_json::to_value(crate::hooks::pending(pane, Some(asked))).unwrap_or_default();
    } else if let Some(pane) = query.pane.as_deref()
        && blocked(pane)
        && let Some((session, local)) = node.resolve(pane)
        && let Some(link) = session.muffit_link(&local)
    {
        let asks = crate::muffit::standing(&link);
        if !asks.is_empty() {
            body["pending"] =
                serde_json::to_value(crate::conversations::pending(pane, &asks)).unwrap_or_default();
        }
    } else if let Some(pane) = query.pane.as_deref()
        && blocked(pane)
        && let Some((session, local)) = node.resolve(pane)
        && let Some(found) = crate::pending::read(
            &crate::pending::Screen::of(&session, &local),
            &local,
            herd.pane(pane).and_then(|p| p.agent.as_deref()),
        )
        .await
    {
        body["pending"] = serde_json::to_value(crate::pending::frame(
            pane,
            Some(found),
            kampr_core::wire::PendingSource::Screen,
        ))
        .unwrap_or_default();
    }
    // `no-store` from the node; the service worker keeps its own copy deliberately and knows how
    // stale it is. A shared cache between the phone and the node must not.
    private_json(body)
}

#[derive(Debug, Deserialize)]
struct PushSubscribe {
    endpoint: String,
    /// `webpush` from a browser, `unifiedpush` from a distributor. A label for the device list,
    /// never a branch: UnifiedPush 3.0 is RFC 8291, so both are delivered to identically.
    #[serde(default)]
    kind: Option<String>,
    /// The highest payload version this client can read, so the node never sends it a
    /// notification kind it would render as a different one. Absent means a client written before
    /// there was more than one kind, which is assumed rather than guessed upwards
    /// (`kampr_auth::ASSUMED_PAYLOAD_VERSION`).
    #[serde(default)]
    v: Option<i64>,
    keys: PushKeys,
}

#[derive(Debug, Deserialize)]
struct PushKeys {
    p256dh: String,
    auth: String,
}

/// A read-only device may subscribe. Being told an agent is blocked is *reading*, and it is the
/// whole point of a device you half-trust with a screen.
async fn push_subscribe(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<PushSubscribe>,
) -> Response {
    if !node.push.available() {
        return refuse(StatusCode::CONFLICT, "this node cannot send notifications");
    }
    if !body.endpoint.starts_with("https://") {
        return refuse(StatusCode::BAD_REQUEST, "a push endpoint must be https");
    }
    if body.endpoint.len() > 2048 || body.keys.p256dh.len() > 256 || body.keys.auth.len() > 64 {
        return refuse(StatusCode::BAD_REQUEST, "push subscription is too large");
    }
    let kind = match body.kind.as_deref() {
        Some("unifiedpush") => "unifiedpush",
        _ => "webpush",
    };
    // Clamped rather than trusted: this is a number a device declares about itself, and the
    // only thing it may do is *withhold* a kind from a client too old for it.
    let payload_version = body.v.unwrap_or(kampr_auth::ASSUMED_PAYLOAD_VERSION).clamp(
        kampr_auth::ASSUMED_PAYLOAD_VERSION,
        kampr_push::note::VERSION as i64,
    );
    match node
        .auth
        .store()
        .save_push_subscription(
            &auth.device.id,
            &kampr_auth::NewPushSubscription {
                kind,
                endpoint: &body.endpoint,
                p256dh: &body.keys.p256dh,
                auth: &body.keys.auth,
                payload_version,
            },
            kampr_auth::now(),
        )
        .await
    {
        Ok(_) => {
            node.auth.audit().record(
                &kampr_auth::Entry::new("push.subscribed")
                    .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
                    .peer(&auth.peer)
                    .detail(json!({ "kind": kind, "v": payload_version })),
            );
            private_json(json!({ "subscribed": true }))
        }
        Err(e) => store_failure("push_subscribe", &e),
    }
}

#[derive(Debug, Deserialize)]
struct PushUnsubscribe {
    endpoint: String,
}

async fn push_unsubscribe(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<PushUnsubscribe>,
) -> Response {
    match node
        .auth
        .store()
        .delete_push_subscription(&auth.device.id, &body.endpoint)
        .await
    {
        Ok(removed) => {
            if removed {
                node.auth.audit().record(
                    &kampr_auth::Entry::new("push.unsubscribed")
                        .device(&auth.device.id, &auth.device.name, auth.device.role.as_str())
                        .peer(&auth.peer),
                );
            }
            private_json(json!({ "subscribed": false, "removed": removed }))
        }
        Err(e) => store_failure("push_unsubscribe", &e),
    }
}

/// Snooze and mute, per agent and per device. `pane: "*"` covers every agent on this device.
async fn push_rule(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(rule): Json<kampr_auth::PushRule>,
) -> Response {
    if rule.pane_id != kampr_auth::ALL_PANES && node.herd().pane(&rule.pane_id).is_none() {
        return refuse(StatusCode::NOT_FOUND, "no such pane on this node");
    }
    match node
        .auth
        .store()
        .set_push_rule(&auth.device.id, &rule, kampr_auth::now())
        .await
    {
        Ok(()) => match node.auth.store().push_rules(&auth.device.id).await {
            Ok(rules) => private_json(json!({ "rules": rules })),
            Err(e) => store_failure("push_rules", &e),
        },
        Err(e) => store_failure("push_rule", &e),
    }
}

#[derive(Debug, Deserialize)]
struct PairRequest {
    code: String,
    #[serde(default)]
    device_name: Option<String>,
}

async fn redeem_pairing(
    State(node): State<Arc<Node>>,
    Peer(peer): Peer,
    headers: HeaderMap,
    Json(body): Json<PairRequest>,
) -> Response {
    if !same_origin(&node, &headers, &Method::POST, &Uri::from_static("/auth/pair")) {
        return refuse(StatusCode::FORBIDDEN, "cross-origin request refused");
    }
    let name = body.device_name.unwrap_or_default();
    let agent = headers.get("user-agent").and_then(|v| v.to_str().ok());
    match node.auth.redeem_pairing(&body.code, &name, agent, &peer).await {
        Ok(e) => {
            // Probe #50 in the useful direction: the operator watching the console sees that a
            // device just paired, on the same screen the code was printed on. A pairing that
            // nobody expected is the one worth noticing, and this is the only channel that
            // reaches somebody who is not holding the phone.
            let name = e.device.name.clone();
            let role = e.device.role.as_str().to_string();
            let node = node.clone();
            tokio::spawn(async move {
                let session = node.primary();
                node.toaster
                    .show(
                        &session.herdr,
                        "pairing",
                        &format!("{name} paired"),
                        Some(&format!("{role} access · revoke it with kampr setup")),
                    )
                    .await;
            });
            private_json(json!({ "token": e.token, "device": e.device }))
        }
        Err(AuthError::RateLimited) => refuse(StatusCode::TOO_MANY_REQUESTS, "too many attempts"),
        // The same answer `/mesh` gives when its handshake semaphore is full, for the same
        // reason: the argon2id pass behind this route is bounded, and a caller told to come back
        // is not a caller told the code was wrong.
        Err(AuthError::Busy) => refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "this node is busy; try again shortly",
        ),
        Err(_) => refuse(StatusCode::UNAUTHORIZED, "that pairing code is not valid"),
    }
}

#[derive(Debug, Deserialize)]
struct RoleRequest {
    role: Role,
}

async fn create_pairing(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    body: Option<Json<RoleRequest>>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.pairing.create") {
        return response;
    }
    let role = body.map_or(Role::Full, |b| b.0.role);
    match node.auth.create_pairing(role, Delivery::Authenticated).await {
        Ok(pairing) => private_json(json!({
            "code": pairing.code,
            "role": role,
            "expires_in": node.auth.policy().pairing_ttl.as_secs(),
        })),
        Err(e) => store_failure("create_pairing", &e),
    }
}

/// The inventory names every enrolled device, when it was last seen and what it may do. A
/// read-only device is one you half-trust; that is not the list to hand it.
async fn devices(State(node): State<Arc<Node>>, auth: Authenticated) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.devices") {
        return response;
    }
    match node.auth.devices().await {
        Ok(devices) => {
            let now = kampr_auth::now();
            // Additive, and the node's judgement rather than the client's: currently paired is
            // `revoked_at` *and* `expires_at`, and a client reading only the first showed a
            // device whose token ran out weeks ago as still connected. An older client ignores
            // the field and keeps its old reading.
            let devices: Vec<Value> = devices
                .iter()
                .map(|device| {
                    let mut row = json!(device);
                    row["active"] = json!(device.active(now));
                    row
                })
                .collect();
            private_json(json!({ "devices": devices }))
        }
        Err(e) => store_failure("devices", &e),
    }
}

async fn sign_out(State(node): State<Arc<Node>>, auth: Authenticated, headers: HeaderMap) -> Response {
    let Some(token) = bearer(&headers) else {
        return refuse(StatusCode::UNAUTHORIZED, "no device token");
    };
    match node.auth.sign_out(&token, &auth.device, &auth.peer).await {
        Ok(true) => (StatusCode::NO_CONTENT, [(CACHE_CONTROL, "no-store")]).into_response(),
        Ok(false) => refuse(StatusCode::UNAUTHORIZED, "this device is not authorised"),
        Err(e) => store_failure("sign_out", &e),
    }
}

async fn revoke_device(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(id): Path<String>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.device.revoke") {
        return response;
    }
    match node.auth.revoke(&id, &auth.device).await {
        Ok(true) => private_json(json!({ "revoked": id })),
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no such device"),
        Err(e) => store_failure("revoke", &e),
    }
}

async fn set_role(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(id): Path<String>,
    Json(body): Json<RoleRequest>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.device.role") {
        return response;
    }
    match node.auth.set_role(&id, body.role, &auth.device).await {
        Ok(true) => private_json(json!({ "device": id, "role": body.role })),
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no such device"),
        Err(e) => store_failure("set_role", &e),
    }
}

async fn renew_device(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(id): Path<String>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.device.renew") {
        return response;
    }
    match node.auth.renew(&id, &auth.device).await {
        Ok(true) => private_json(json!({ "renewed": id })),
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no such device"),
        Err(e) => store_failure("renew", &e),
    }
}

#[derive(Debug, Deserialize)]
struct RegisterStart {
    #[serde(default)]
    device_name: Option<String>,
    /// Which authenticator API is going to run this ceremony. Only ever chooses between two
    /// option sets the node states; it grants nothing and is verified no differently.
    #[serde(default)]
    platform: Option<String>,
}

async fn register_start(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<RegisterStart>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.passkey.register.start") {
        return response;
    }
    let name = body.device_name.unwrap_or_else(|| auth.device.name.clone());
    let client = kampr_auth::Client::from_platform(body.platform.as_deref());
    match node.auth.start_passkey_registration(&name, client).await {
        Ok((challenge_id, options)) => {
            Json(json!({ "challenge_id": challenge_id, "options": options })).into_response()
        }
        Err(e) => passkey_rejection(e),
    }
}

/// `device_name` and `role` were fields here and are gone: the passkey binds to the device that
/// asked for it, which already has both. An older client still sends them and is still served —
/// unknown fields are ignored, which is the rule the wire is additive under.
#[derive(Debug, Deserialize)]
struct RegisterFinish {
    challenge_id: String,
    credential: Value,
}

async fn register_finish(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Json(body): Json<RegisterFinish>,
) -> Response {
    if let Some(response) = auth.refused_unless_admin(&node, "api.passkey.register.finish") {
        return response;
    }
    let Ok(credential) = serde_json::from_value(body.credential) else {
        return refuse(StatusCode::BAD_REQUEST, "unreadable credential");
    };
    match node
        .auth
        .finish_passkey_registration(&body.challenge_id, &credential, &auth.device)
        .await
    {
        Ok(e) => private_json(json!({ "token": e.token, "device": e.device })),
        Err(e) => passkey_rejection(e),
    }
}

async fn authenticate_start(State(node): State<Arc<Node>>, Peer(peer): Peer) -> Response {
    match node.auth.start_passkey_authentication(&peer).await {
        Ok((challenge_id, options)) => {
            Json(json!({ "challenge_id": challenge_id, "options": options })).into_response()
        }
        Err(e) => passkey_rejection(e),
    }
}

#[derive(Debug, Deserialize)]
struct AuthenticateFinish {
    challenge_id: String,
    credential: Value,
}

async fn authenticate_finish(
    State(node): State<Arc<Node>>,
    Peer(peer): Peer,
    headers: HeaderMap,
    Json(body): Json<AuthenticateFinish>,
) -> Response {
    if !same_origin(
        &node,
        &headers,
        &Method::POST,
        &Uri::from_static("/auth/webauthn/authenticate/finish"),
    ) {
        return refuse(StatusCode::FORBIDDEN, "cross-origin request refused");
    }
    let Ok(credential) = serde_json::from_value(body.credential) else {
        return refuse(StatusCode::BAD_REQUEST, "unreadable credential");
    };
    match node
        .auth
        .finish_passkey_authentication(&body.challenge_id, &credential, &peer)
        .await
    {
        Ok(e) => private_json(json!({ "token": e.token, "device": e.device })),
        Err(e) => passkey_rejection(e),
    }
}

/// A node that cannot do passkeys says so plainly rather than failing somewhere inside the
/// ceremony — the client is expected to have hidden the control already, and this is the backstop.
fn passkey_rejection(error: AuthError) -> Response {
    match error {
        AuthError::Passkey(kampr_auth::PasskeyError::Unavailable) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "this origin cannot do passkeys",
                "reason": "a WebAuthn RP ID must be a registrable domain; an IP address is not one",
            })),
        )
            .into_response(),
        AuthError::RateLimited => refuse(StatusCode::TOO_MANY_REQUESTS, "too many attempts"),
        AuthError::UnknownCredential => refuse(StatusCode::NOT_FOUND, "no passkey is enrolled"),
        AuthError::Busy | AuthError::Passkey(kampr_auth::PasskeyError::Busy) => refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "this node is busy; try again shortly",
        ),
        AuthError::Store(e) => store_failure("passkey", &e),
        other => {
            tracing::warn!(error = %other, "a passkey ceremony was refused");
            refuse(StatusCode::UNAUTHORIZED, "the passkey was not accepted")
        }
    }
}

fn asset_links_response(document: Option<String>) -> Response {
    match document {
        Some(body) => (
            [
                (CONTENT_TYPE, "application/json"),
                (CACHE_CONTROL, "public, max-age=300"),
            ],
            body,
        )
            .into_response(),
        None => refuse(StatusCode::NOT_FOUND, "this node delegates to no Android app"),
    }
}

async fn static_asset(uri: Uri, headers: HeaderMap) -> Response {
    let held = headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    assets::serve(uri.path(), held)
}

#[cfg(test)]
mod tests {
    /// The store's error names the database path, and these routes answer anybody.
    #[tokio::test]
    async fn a_failed_passkey_ceremony_hands_a_stranger_no_error_text() {
        for (error, status) in [
            (
                kampr_auth::AuthError::Store(kampr_auth::StoreError::Io(std::io::Error::other(
                    "/home/op/.local/state/kampr/kampr.db: disk I/O error",
                ))),
                500,
            ),
            (
                kampr_auth::AuthError::Passkey(kampr_auth::PasskeyError::UnknownChallenge),
                401,
            ),
        ] {
            let response = super::passkey_rejection(error);
            assert_eq!(response.status().as_u16(), status);
            let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
            let body = String::from_utf8_lossy(&body);
            assert!(
                !body.contains("kampr.db") && !body.contains("challenge"),
                "{body}"
            );
        }
    }
}
