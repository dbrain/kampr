//! The address a request is keyed on, and what a proxy in front may say about it.

use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const FORWARDED_FOR: &str = "x-forwarded-for";

/// The rate-limit key for a request.
///
/// `X-Forwarded-For` is believed only from a connecting address `trusted` lists: anyone else who
/// reaches the node directly can forge it, and a forged one hands an attacker a fresh rate-limit
/// bucket per guess.
pub fn peer(trusted: &[IpAddr], headers: &HeaderMap, connect: Option<SocketAddr>) -> String {
    let Some(connect) = connect.map(|c| c.ip().to_canonical()) else {
        return "unknown".to_string();
    };
    let listed = |ip: IpAddr| trusted.iter().any(|t| t.to_canonical() == ip.to_canonical());
    if !listed(connect) {
        return key(connect);
    }
    let Some(forwarded) = headers.get(FORWARDED_FOR).and_then(|v| v.to_str().ok()) else {
        return key(connect);
    };
    // The list grows left to right, each proxy appending the address it was reached from, so it is
    // read from the right and believed only while a listed proxy wrote it. Everything left of the
    // first address no listed proxy vouches for is whatever the client chose to send; reading the
    // head gives a rotating header a fresh bucket per request.
    let mut client = connect;
    for entry in forwarded.rsplit(',') {
        let Ok(ip) = entry.trim().parse::<IpAddr>() else {
            break;
        };
        client = ip;
        if !listed(ip) {
            break;
        }
    }
    key(client)
}

/// One IPv6 host is handed a /64 and picks addresses from it at will, so a key per address is a
/// bucket per guess.
fn key(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

/// Which address the last request bearing `X-Forwarded-For` connected from — the proxy's, as this
/// node sees it, which is what `trust_proxy` has to list and what `kampr doctor` prints.
pub struct Seen {
    path: PathBuf,
    last: Mutex<Option<IpAddr>>,
}

impl Seen {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            path: crate::Config::proxied_from(state_dir),
            last: Mutex::new(None),
        }
    }
}

pub async fn record(State(seen): State<Arc<Seen>>, request: Request, next: Next) -> Response {
    if request.headers().contains_key(FORWARDED_FOR)
        && let Some(ConnectInfo(addr)) = request.extensions().get::<ConnectInfo<SocketAddr>>()
    {
        let ip = addr.ip().to_canonical();
        let changed = seen
            .last
            .lock()
            .map(|mut last| last.replace(ip) != Some(ip))
            .unwrap_or(false);
        if changed {
            let path = seen.path.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(e) = std::fs::write(&path, format!("{ip}\n")) {
                    tracing::warn!(error = %e, path = %path.display(), "could not record the proxy's address");
                }
            });
        }
    }
    next.run(request).await
}
