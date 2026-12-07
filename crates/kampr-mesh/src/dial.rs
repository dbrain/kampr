use crate::handshake::{HandshakeError, HubIdentity, Presence, greet};
use crate::ws::{self, ClientSocket, HttpRequestBuilder};
use kampr_auth::NodeIdentity;
use kampr_core::Backoff;
use std::future::Future;
use std::time::Duration;
use tokio::net::TcpStream;
use tracing::{info, warn};

pub type WsOut = ws::WsOut<yawc::MaybeTlsStream<TcpStream>>;
pub type WsIn = ws::WsIn<yawc::MaybeTlsStream<TcpStream>>;

/// A hub this node dials out to.
#[derive(Debug, Clone, Default)]
pub struct Hub {
    pub url: String,
    pub name: String,
    /// The hub's public key pinned at join, or the fingerprint the operator gave the join itself;
    /// either is checked before this node signs anything. `None` only on a first connection
    /// taken on trust, when the operator is looking at the fingerprint.
    pub key: Option<String>,
    pub join: Option<String>,
    /// Sent as [`GATE_HEADER`] on the upgrade, for a hub behind a proxy that refuses anything
    /// without it.
    pub gate: Option<String>,
    /// The operator asked for cleartext to an address [`cleartext_allowed`] refuses.
    pub insecure: bool,
}

pub const GATE_HEADER: &str = "X-Kampr-Gate";

/// The secret out of an unlock link (`https://<host>/_gate/<secret>`), or the secret itself.
pub fn gate_secret(input: &str) -> String {
    let input = input.trim();
    input
        .split_once("/_gate/")
        .map_or(input, |(_, secret)| secret)
        .trim_end_matches('/')
        .to_string()
}

/// Whether `ws://` to this mesh URL stays on a network the operator owns. A mesh link has no
/// integrity of its own past the handshake, so anybody on the path of a cleartext one can write
/// `input` into this node's terminals.
pub fn cleartext_allowed(url: &str) -> bool {
    use std::net::IpAddr;
    let private = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64)
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    };
    match url::Url::parse(url).ok().as_ref().and_then(url::Url::host) {
        Some(url::Host::Ipv4(v4)) => private(IpAddr::V4(v4)),
        Some(url::Host::Ipv6(v6)) => private(v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4)),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local")
        }
        None => false,
    }
}

#[derive(Debug, Clone)]
pub struct DialPolicy {
    pub backoff: Backoff,
    pub connect_timeout: Duration,
    /// How long a link must stand before it counts as a success worth resetting the backoff for.
    pub settled_after: Duration,
}

impl Default for DialPolicy {
    fn default() -> Self {
        Self {
            backoff: Backoff {
                initial: Duration::from_secs(1),
                max: Duration::from_secs(30),
            },
            connect_timeout: Duration::from_secs(15),
            settled_after: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DialError {
    #[error("connecting to {0}: {1}")]
    Connect(String, String),
    #[error(transparent)]
    Handshake(#[from] HandshakeError),
    #[error(
        "refusing cleartext to {0}: it is not a private address, and anybody on the path could type \
         into this node's terminals. Use https, or pass --insecure to join over ws:// anyway"
    )]
    Cleartext(String),
}

/// `wss://host/mesh` from whatever the operator typed. An `https://` origin is the same host with
/// a different scheme name, and a bare host is the common case; both are accepted so a join
/// command can be copied straight out of `kampr status`.
pub fn mesh_url(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    let (scheme, rest) = match trimmed.split_once("://") {
        Some(("https", rest)) | Some(("wss", rest)) => ("wss", rest),
        Some(("http", rest)) | Some(("ws", rest)) => ("ws", rest),
        Some((_, rest)) => ("wss", rest),
        None => ("wss", trimmed),
    };
    match rest.ends_with("/mesh") {
        true => format!("{scheme}://{rest}"),
        false => format!("{scheme}://{rest}/mesh"),
    }
}

/// Dials a hub and completes the mutual handshake. Everything after this point is the ordinary
/// client protocol, with the hub as the client.
pub async fn dial(
    hub: &Hub,
    identity: &NodeIdentity,
    me: &Presence,
    timeout: Duration,
) -> Result<(HubIdentity, WsOut, WsIn), DialError> {
    let url = mesh_url(&hub.url);
    if url.starts_with("ws://") && !hub.insecure && !cleartext_allowed(&url) {
        return Err(DialError::Cleartext(url));
    }
    let (mut link, _) = ws::split(open(&url, hub.gate.as_deref(), timeout).await?);
    let hub_identity = greet(&mut link, identity, me, hub.join.as_deref(), hub.key.as_deref()).await?;
    let (out, incoming) = link.split();
    Ok((hub_identity, out, incoming))
}

async fn open(url: &str, gate: Option<&str>, timeout: Duration) -> Result<ClientSocket, DialError> {
    let request = match gate {
        Some(secret) => HttpRequestBuilder::new().header(GATE_HEADER, secret),
        None => HttpRequestBuilder::new(),
    };
    ws::connect(url, request, crate::MAX_MESSAGE_BYTES, timeout)
        .await
        .map_err(|e| DialError::Connect(url.to_string(), e.to_string()))
}

/// Keeps one outbound link up for as long as the process lives.
///
/// A hub that is down, or that refuses this node, costs one task and a growing sleep — never the
/// rest of the herd, and never this node's own clients. Reconnecting is unattended by design:
/// the credential is a key on disk, so there is nothing for anybody to re-type.
pub async fn supervise<F, Fut>(hub: Hub, identity: NodeIdentity, me: Presence, policy: DialPolicy, serve: F)
where
    F: Fn(HubIdentity, WsOut, WsIn) -> Fut,
    Fut: Future<Output = ()>,
{
    let mut backoff = policy.backoff.start();
    loop {
        match dial(&hub, &identity, &me, policy.connect_timeout).await {
            Ok((hub_identity, out, incoming)) => {
                info!(
                    hub = %hub.name,
                    url = %hub.url,
                    fingerprint = %hub_identity.fingerprint(),
                    "joined a hub"
                );
                let at = std::time::Instant::now();
                serve(hub_identity, out, incoming).await;
                // A link that closed as soon as it opened is a refusal wearing a connection's
                // clothes — a revoked hub device, say — so the backoff keeps growing rather than
                // resetting into a tight reconnect loop.
                if at.elapsed() >= policy.settled_after {
                    backoff.reset();
                }
                warn!(hub = %hub.name, "the hub link ended; reconnecting");
            }
            Err(e) => warn!(hub = %hub.name, url = %hub.url, error = %e, "could not reach the hub"),
        }
        backoff.sleep().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_link_to_a_hub_offers_compression() {
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let hub = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut offered = None;
            #[allow(clippy::result_large_err)]
            let read = |request: &Request, response: Response| {
                offered = request
                    .headers()
                    .get("sec-websocket-extensions")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                Ok(response)
            };
            let socket = tokio_tungstenite::accept_hdr_async(tcp, read)
                .await
                .expect("upgrade");
            (offered, socket)
        });
        let _socket = open(&format!("ws://{addr}/mesh"), None, Duration::from_secs(5))
            .await
            .expect("a hub that declines still links");
        let (offered, _) = hub.await.expect("the hub");
        let offered = offered.unwrap_or_default();
        assert!(offered.starts_with("permessage-deflate"), "offered {offered:?}");
    }

    async fn upgrade_headers(hub: Hub) -> (Result<(HubIdentity, WsOut, WsIn), DialError>, Option<String>) {
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let fake = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut gate = None;
            #[allow(clippy::result_large_err)]
            let read = |request: &Request, response: Response| {
                gate = request
                    .headers()
                    .get(GATE_HEADER)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                Ok(response)
            };
            let socket = tokio_tungstenite::accept_hdr_async(tcp, read)
                .await
                .expect("upgrade");
            drop(socket);
            gate
        });
        let dir = tempfile::tempdir().expect("a dir");
        let identity = NodeIdentity::load_or_create(&dir.path().join("node.key")).expect("a key");
        let me = Presence {
            node_id: "01JPEER".into(),
            node_name: "peer".into(),
            build: "0.1.0".into(),
        };
        let hub = Hub {
            url: format!("http://{addr}"),
            ..hub
        };
        let dialled = dial(&hub, &identity, &me, Duration::from_secs(5)).await;
        (dialled, fake.await.expect("the fake hub"))
    }

    #[tokio::test]
    async fn a_gated_hub_is_sent_its_secret_on_the_upgrade() {
        let gated = Hub {
            gate: Some(gate_secret("https://kampr.example.com/_gate/s3cret")),
            ..Hub::default()
        };
        assert_eq!(upgrade_headers(gated).await.1.as_deref(), Some("s3cret"));
        assert_eq!(upgrade_headers(Hub::default()).await.1, None);
    }

    #[test]
    fn a_gate_is_given_as_its_secret_or_its_unlock_link() {
        for input in [
            "s3cret",
            " s3cret\n",
            "https://kampr.example.com/_gate/s3cret",
            "https://kampr.example.com/_gate/s3cret/",
        ] {
            assert_eq!(gate_secret(input), "s3cret", "{input:?}");
        }
    }

    #[test]
    fn cleartext_stays_on_networks_the_operator_owns() {
        for (url, allowed) in [
            ("ws://127.0.0.1:8790/mesh", true),
            ("ws://localhost:8790/mesh", true),
            ("ws://10.1.2.3/mesh", true),
            ("ws://172.16.0.1/mesh", true),
            ("ws://192.168.1.6:8790/mesh", true),
            ("ws://100.64.0.1/mesh", true),
            ("ws://100.127.255.254/mesh", true),
            ("ws://169.254.1.1/mesh", true),
            ("ws://[::1]:8790/mesh", true),
            ("ws://[fd12:3456::1]/mesh", true),
            ("ws://[fe80::1]/mesh", true),
            ("ws://[::ffff:192.168.1.6]/mesh", true),
            ("ws://pleader.local/mesh", true),
            ("ws://8.8.8.8/mesh", false),
            ("ws://100.128.0.1/mesh", false),
            ("ws://172.32.0.1/mesh", false),
            ("ws://[2001:db8::1]/mesh", false),
            ("ws://[::ffff:8.8.8.8]/mesh", false),
            ("ws://kampr.example.com/mesh", false),
            ("ws://local/mesh", false),
            ("ws://evil.local.example.com/mesh", false),
        ] {
            assert_eq!(cleartext_allowed(url), allowed, "{url}");
        }
    }

    #[tokio::test]
    async fn cleartext_to_a_public_address_is_refused_unless_the_operator_asked_for_it() {
        let dir = tempfile::tempdir().expect("a dir");
        let identity = NodeIdentity::load_or_create(&dir.path().join("node.key")).expect("a key");
        let me = Presence {
            node_id: "01JPEER".into(),
            node_name: "peer".into(),
            build: "0.1.0".into(),
        };
        let public = Hub {
            url: "http://192.0.2.1:9".into(),
            ..Hub::default()
        };
        let refused = dial(&public, &identity, &me, Duration::from_millis(200)).await;
        assert!(
            matches!(refused, Err(DialError::Cleartext(_))),
            "{:?}",
            refused.err()
        );
        let insecure = Hub {
            insecure: true,
            ..public
        };
        let tried = dial(&insecure, &identity, &me, Duration::from_millis(200)).await;
        assert!(matches!(tried, Err(DialError::Connect(..))), "{:?}", tried.err());
    }

    #[test]
    fn every_spelling_of_a_hub_address_becomes_one_mesh_url() {
        for input in [
            "https://kampr.example.com",
            "https://kampr.example.com/",
            "wss://kampr.example.com/mesh",
            "kampr.example.com",
        ] {
            assert_eq!(mesh_url(input), "wss://kampr.example.com/mesh", "{input}");
        }
        assert_eq!(
            mesh_url("http://127.0.0.1:8790"),
            "ws://127.0.0.1:8790/mesh",
            "a Tier 0 hub on the LAN is still a hub"
        );
    }
}
