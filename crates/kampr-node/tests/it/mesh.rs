//! Two nodes, two herdr sessions, one hub — on one machine.
//!
//! This is the mesh gate run honestly at the only scale a single host allows: two real nodes, each
//! against its own throwaway herdr session, one of them dialling the other. It exercises the
//! handshake, enrolment, the relay, input, the herd merge and recovery. The one thing it cannot
//! exercise is real network latency, because both ends are on loopback.
//!
//! Every session here is created and destroyed by the test. `default` is never touched.

use futures_util::{SinkExt, StreamExt};
use kampr_auth::{MeshRole, NodeIdentity, Role};
use kampr_mesh::dial::Hub;
use kampr_mesh::{Incoming, Outgoing, Presence, mesh_url};
use kampr_node::{BUILD, Config, Node, http};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite};

mod order;
mod reflow;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

static SESSIONS_STARTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

struct Session {
    socket: PathBuf,
}

/// How long a spawned herdr is given to open its socket before the wait is called a defect.
const LISTENS_WITHIN: Duration = Duration::from_secs(10);

impl Session {
    // `herdr server` *is* the server: it runs until the socket is told to stop, which is what
    // `Drop` does. Waiting on it here would block for the life of the session.
    #[allow(clippy::zombie_processes)]
    async fn start(tag: &str) -> Self {
        let herdr = kampr_testkit::herdr_on_path();
        // The tag does not make this unique: `sessions!` serves more than one test, and two tests
        // in this binary run at once. Sharing a name is sharing one herdr server — the second
        // `herdr server` finds the socket already there and returns it — and then the first test
        // to finish stops it in `Drop`, out from under whichever is still asserting on its panes.
        let seq = SESSIONS_STARTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("kampr-mesh-{tag}-{}-{seq}", std::process::id());
        assert_ne!(name, "default");
        let socket = herdr_home().join("sessions").join(&name).join("herdr.sock");
        std::process::Command::new("herdr")
            .args(["server", "--session", &name])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("spawning `{} server --session {name}`: {e}", herdr.display()));
        for _ in 0..100 {
            if socket.exists() {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let session = Self {
                    socket: socket.clone(),
                };
                session
                    .call("workspace.create", json!({ "label": tag, "cwd": "/tmp" }))
                    .await;
                return session;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        kampr_testkit::herdr_never_listened(&name, &socket, LISTENS_WITHIN)
    }

    async fn call(&self, method: &str, params: Value) -> Value {
        kampr_herdr::Herdr::new(&self.socket)
            .call::<Value>(method, params)
            .await
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }
}

/// One removal after a fixed 300 ms races the herdr that is still letting go of its own directory
/// (#242), and the loser is a throwaway session listed forever: three of six loaded runs left a
/// `kampr-mesh-hub-*` and a `kampr-mesh-peer-*` behind, and a node serves every session it can
/// find (#97). `live`'s teardown already waits for the socket to go and keeps removing until the
/// directory stays gone, so there is one of these rather than two.
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(dir) = self.socket.parent() {
            crate::live::forget_session(dir);
        }
    }
}

fn herdr_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").expect("HOME")).join(".config"))
        .join("herdr")
}

/// One node's directories, kept across a restart so its identity and its enrolments survive one.
struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("a home"),
        }
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config")
    }

    fn state(&self) -> PathBuf {
        self.dir.path().join("state")
    }

    fn identity(&self) -> NodeIdentity {
        std::fs::create_dir_all(self.config()).expect("config dir");
        NodeIdentity::load_or_create(&Config::node_key_path(&self.config())).expect("an identity")
    }

    /// The node id this home will always start with. A restart that changed its id would be a
    /// different node to the hub, which is not what "it came back" means.
    fn settle(&self, name: &str) -> String {
        let config = self.config_for(name);
        config.save(&self.config()).expect("a config");
        std::fs::create_dir_all(self.state()).expect("state dir");
        config.node_id
    }

    fn config_for(&self, name: &str) -> Config {
        let mut config = Config::load(&self.config()).unwrap_or_else(|_| Config::bootstrap(name));
        config.muffit.enabled = Some(false);
        // Nothing in this suite reaches the internet: the release check is the one thing in a
        // node that would, and a test that phoned GitHub would be one with a rate limit.
        config.update.check = false;
        config.config_dir = self.config().display().to_string();
        config.state_dir = self.state().display().to_string();
        config
    }
}

struct Running {
    node: Arc<Node>,
    origin: String,
    server: tokio::task::JoinHandle<()>,
}

impl Running {
    async fn start(home: &Home, session: &Session, name: &str) -> Self {
        Self::spawn(home, name, session.socket.clone(), true).await
    }

    /// A hub with no herdr behind it at all. Nothing in a node waits on herdr — it binds its port
    /// and serves `/mesh` either way — and the properties below are about links rather than about
    /// panes, so they run on a machine with no herdr installed and leave no session to tear down.
    /// The socket named here is inside the test's own home, so the one node this finds is none.
    async fn hub(home: &Home, name: &str) -> Self {
        Self::spawn(home, name, home.dir.path().join("no-herdr.sock"), false).await
    }

    /// A peer with no herdr at all and native sessions kept under `root`.
    async fn native(home: &Home, name: &str, root: &std::path::Path) -> Self {
        let socket = home.dir.path().join("no-herdr.sock");
        Self::spawn_with(home, name, socket, false, |config| {
            config.native.root = root.display().to_string();
            config.native.keeper = kampr_testkit::keeper().display().to_string();
            config.native.launch = "detached".into();
        })
        .await
    }

    async fn spawn(home: &Home, name: &str, socket: PathBuf, panes: bool) -> Self {
        Self::spawn_with(home, name, socket, panes, |_| {}).await
    }

    async fn spawn_with(
        home: &Home,
        name: &str,
        socket: PathBuf,
        panes: bool,
        tweak: impl FnOnce(&mut Config),
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let mut config = home.config_for(name);
        config.server.bind = format!("127.0.0.1:{port}");
        config.server.origin = format!("http://127.0.0.1:{port}");
        config.config_dir = home.config().display().to_string();
        config.state_dir = home.state().display().to_string();
        config.herdr.socket = socket.display().to_string();
        config.native.root = "/nowhere/native".into();
        // The same binary `Session::start` spawned the server with. `kampr_herdr::locate` reads
        // `HERDR_BIN_PATH` before `PATH`, herdr injects it into every pane it runs, and
        // `terminal session observe` is version-locked (#516) — so a suite run from inside a herd
        // otherwise streams nothing while every socket answer stays correct.
        config.herdr.binary = kampr_testkit::herdr_on_path().display().to_string();
        // One machine is hosting both nodes, so left to itself each would discover the other's
        // herdr session and serve it locally — correct behaviour, and useless here. An empty list
        // is "only the configured session", which is what two real hosts look like.
        config.herdr.sessions = Some(Vec::new());
        // Every node here is either a hub or about to be dialled by one. The door is shut by
        // default, so a mesh test has to open it as an operator would.
        config.mesh.accept = true;
        config.limits.client_queue = 64;
        tweak(&mut config);
        config.save(&home.config()).expect("a config");

        let origin = config.origin();
        let node = Node::start(config, &home.state()).await.expect("a node");
        let server = tokio::spawn({
            let app = http::router(node.clone());
            async move {
                let _ = http::serve_on(listener, app).await;
            }
        });
        if panes {
            for _ in 0..60 {
                if !node.herd().panes.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Self { node, origin, server }
    }

    /// Everything a `kill -9` would do to this process, minus the process.
    fn stop(self) {
        self.node.shutdown();
        self.server.abort();
        drop(self.node);
    }

    async fn token(&self) -> String {
        self.token_for(Role::Full).await
    }

    async fn token_for(&self, role: Role) -> String {
        let pairing = self
            .node
            .auth
            .create_pairing(role, kampr_auth::Delivery::Console)
            .await
            .expect("a pairing");
        if !pairing.armed {
            assert!(self.node.auth.arm_pairing(&pairing.code).await.expect("armed"));
        }
        let body = json!({ "code": pairing.code, "device_name": "mesh-test" });
        post(&format!("{}/auth/pair", self.origin), &body).await["token"]
            .as_str()
            .expect("a token")
            .to_string()
    }

    async fn connect(&self) -> Socket {
        let token = self.token().await;
        self.socket_for(&token).await
    }

    async fn client(&self) -> crate::native::Client {
        let token = self.token().await;
        crate::native::Client::over(self.socket_for(&token).await, token)
    }

    async fn socket_for(&self, token: &str) -> Socket {
        let url = self.origin.replacen("http", "ws", 1) + "/ws";
        let mut request = tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            format!("kampr.token.{token}").parse().unwrap(),
        );
        tokio_tungstenite::connect_async(request)
            .await
            .expect("a websocket")
            .0
    }

    fn local_pane(&self) -> String {
        self.node
            .herd()
            .panes
            .iter()
            .find(|p| p.node_id == self.node.node_id())
            .expect("a local pane")
            .id
            .clone()
    }
}

async fn post(url: &str, body: &Value) -> Value {
    post_as(url, body, None).await
}

async fn post_as(url: &str, body: &Value, token: Option<&str>) -> Value {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.trim_start_matches("http://");
    let (authority, path) = rest.split_once('/').expect("a path");
    let (host, port) = authority.split_once(':').expect("a port");
    let payload = body.to_string();
    let bearer = token.map_or_else(String::new, |t| format!("Authorization: Bearer {t}\r\n"));
    let request = format!(
        "POST /{path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\n\
         {bearer}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect((host, port.parse::<u16>().unwrap()))
        .await
        .expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    let text = String::from_utf8_lossy(&response).to_string();
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or_default();
    serde_json::from_str(body.trim()).unwrap_or(Value::Null)
}

async fn send(socket: &mut Socket, message: Value) {
    socket
        .send(tungstenite::Message::text(message.to_string()))
        .await
        .expect("send");
}

async fn recv(socket: &mut Socket, timeout: Duration) -> Option<Value> {
    let message = tokio::time::timeout(timeout, socket.next()).await.ok()??.ok()?;
    match message {
        tungstenite::Message::Text(text) => serde_json::from_str(&text).ok(),
        _ => None,
    }
}

async fn until(socket: &mut Socket, tag: &str, seconds: u64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == tag {
            return message;
        }
        seen.push(message["t"].as_str().unwrap_or("?").to_string());
    }
    panic!("never saw {tag}; saw {seen:?}");
}

/// Waits for a herd message — full or patch — that satisfies `want`, applied to the hub's own
/// model rather than to the wire, so the test is not fooled by a patch arriving in two parts.
async fn herd_becomes(node: &Arc<Node>, seconds: u64, want: impl Fn(&kampr_node::herd::HerdModel) -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut herd = node.subscribe_herd();
    while tokio::time::Instant::now() < deadline {
        if want(&node.herd()) {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_millis(500), herd.changed()).await;
    }
    let model = node.herd();
    panic!(
        "the herd never got there;\n  nodes {:?}\n  panes {:?}\n  links {:?}",
        model
            .nodes
            .iter()
            .map(|n| (n.id.clone(), n.kind.clone(), n.online))
            .collect::<Vec<_>>(),
        model.panes.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        node.peers
            .links()
            .iter()
            .map(|l| (l.node_id.clone(), l.rtt_ms()))
            .collect::<Vec<_>>()
    );
}

/// The join an operator runs on the peer: dial once with the code, confirm the fingerprint, and
/// write the row `kampr serve` dials from afterwards.
async fn join(peer_home: &Home, peer_name: &str, node_id: &str, hub_origin: &str, code: &str) -> String {
    let identity = peer_home.identity();
    let store = kampr_auth::Store::open(&Config::state_db(&peer_home.state()))
        .await
        .expect("the peer store");
    let hub = Hub {
        url: hub_origin.to_string(),
        name: "hub".into(),
        key: None,
        join: Some(code.to_string()),
        ..Hub::default()
    };
    let presence = Presence {
        node_id: node_id.to_string(),
        node_name: peer_name.to_string(),
        build: BUILD.to_string(),
    };
    let (hub_identity, _out, _incoming) =
        kampr_mesh::dial(&hub, &identity, &presence, Duration::from_secs(10))
            .await
            .expect("the join dial");
    store
        .mesh()
        .enrol(
            &hub_identity.key,
            &hub_identity.node_id,
            "hub",
            MeshRole::Hub,
            Some(&mesh_url(hub_origin)),
            kampr_auth::now(),
        )
        .await
        .expect("the hub row");
    hub_identity.key
}

macro_rules! sessions {
    ($hub:ident, $peer:ident) => {
        let ($hub, $peer) = (Session::start("hub").await, Session::start("peer").await);
    };
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peers_panes_are_driven_through_the_hub_and_survive_it_dying() {
    sessions!(hub_session, peer_session);
    let hub_home = Home::new();
    let peer_home = Home::new();

    let hub = Running::start(&hub_home, &hub_session, "front").await;
    let hub_pane = hub.local_pane();

    // Enrolment: a single-use join code, minted on the hub and spent by the peer.
    let now = kampr_auth::now();
    let code = hub
        .node
        .auth
        .store()
        .mesh()
        .invite(now, now + 600)
        .await
        .expect("a join code");

    // The peer's identity and node id have to exist before it joins, because both are what the
    // hub enrols.
    let peer_node_id = peer_home.settle("laptop");
    let hub_key = join(&peer_home, "laptop", &peer_node_id, &hub.origin, &code).await;
    assert_eq!(
        hub_key,
        hub.node.identity().expect("hub identity").public_hex(),
        "the peer pinned the key the hub actually holds"
    );

    let mut peer = Running::start(&peer_home, &peer_session, "laptop").await;
    assert_eq!(
        peer.node.node_id(),
        peer_node_id,
        "the node it joined as is the node it runs as"
    );

    // The link measures its own round trip over the socket the frames use. This is the number a
    // client renders to say how far away a node is, and on loopback it is a fraction of a
    // millisecond — which is exactly what one machine cannot make interesting.
    let measured = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(rtt) = hub.node.peers.links().first().and_then(|link| link.rtt_ms()) {
                return rtt;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the mesh link never measured a round trip");
    assert!(measured >= 0.0);

    // One herd, two hosts.
    let owned_by_peer = |id: &str| id == peer_node_id || id.starts_with(&format!("{peer_node_id}."));
    herd_becomes(&hub.node, 45, |herd| {
        herd.nodes
            .iter()
            .any(|n| n.id == peer_node_id && n.kind == "peer" && n.online && n.rtt_ms.is_some())
            && herd.panes.iter().any(|p| owned_by_peer(&p.node_id))
    })
    .await;
    let peer_pane = hub
        .node
        .herd()
        .panes
        .iter()
        .find(|p| owned_by_peer(&p.node_id))
        .expect("a pane on the peer, listed by the hub")
        .id
        .clone();
    let merged = hub.node.herd();
    let peer_entry = merged.nodes.iter().find(|n| n.id == peer_node_id).unwrap();
    assert_eq!(
        peer_entry.build.as_deref(),
        Some(BUILD),
        "each node names its own build, which is the whole of version skew"
    );
    assert!(
        merged
            .nodes
            .iter()
            .any(|n| n.id == hub.node.node_id() && n.kind == "local"),
        "the hub's own sessions are still local"
    );

    let mut client = hub.connect().await;
    let hello = until(&mut client, "hello", 10).await;
    assert_eq!(hello["caps"]["mesh"], true);
    until(&mut client, "herd", 10).await;

    // A pane on the peer renders through the hub.
    send(
        &mut client,
        json!({ "t": "watch", "pane": peer_pane, "scrollback": true }),
    )
    .await;
    let reset = until(&mut client, "grid.reset", 20).await;
    assert_eq!(reset["pane"], peer_pane.as_str());
    assert!(reset["cols"].as_u64().unwrap_or_default() > 0);

    // And input reaches it: this marker crosses client → hub → peer → herdr → PTY and all the way
    // back as a frame.
    let marker = format!("kampr-mesh-{}", std::process::id());
    send(
        &mut client,
        json!({ "t": "input", "pane": peer_pane, "text": format!("echo {marker}\n") }),
    )
    .await;
    assert!(
        saw(&mut client, &marker, 25).await,
        "the peer's pane never echoed {marker} back through the hub"
    );

    // Making something *on* the peer, addressed by node id rather than by a pane that already
    // lives there. Until the New sheet could be aimed at a machine, the only reachable path to
    // this was `at` on a peer's pane — so the relay carried every verb except the one that
    // creates the first thing on a node.
    send(
        &mut client,
        json!({ "t": "manage", "op": "workspace.create", "node": peer_node_id,
                "label": "mesh-made", "cwd": "/tmp" }),
    )
    .await;
    let ack = until(&mut client, "managed", 25).await;
    assert_eq!(ack["op"], "workspace.create");
    assert_eq!(ack["ok"], true, "a manage op aimed at a peer: {ack}");
    let made = ack["id"].as_str().expect("a workspace id").to_string();
    assert!(
        owned_by_peer(made.split('/').next().unwrap_or_default()),
        "the workspace was made on {made}, not on the peer it was addressed to"
    );
    herd_becomes(&hub.node, 30, |herd| {
        herd.panes.iter().any(|p| p.id.starts_with(&format!("{made}:")))
    })
    .await;

    // The hub's own pane is a different node in the same herd, driven over the same socket.
    send(
        &mut client,
        json!({ "t": "watch", "pane": hub_pane, "scrollback": true }),
    )
    .await;
    let local_reset = until(&mut client, "grid.reset", 20).await;
    assert_eq!(local_reset["pane"], hub_pane.as_str());

    // The peer dies.
    peer.stop();
    herd_becomes(&hub.node, 30, |herd| {
        herd.nodes.iter().any(|n| n.id == peer_node_id && !n.online)
    })
    .await;
    let offline = hub.node.herd();
    let entry = offline.nodes.iter().find(|n| n.id == peer_node_id).unwrap();
    assert!(entry.detail.is_some(), "an offline node says why");
    assert!(
        offline.panes.iter().any(|p| p.id == peer_pane),
        "its panes stay listed rather than vanishing out from under the client"
    );

    // Its panes are refused with an honest reason…
    send(&mut client, json!({ "t": "watch", "pane": peer_pane })).await;
    let error = refusal(&mut client, &peer_pane, "node_offline", 15).await;
    assert!(!error["message"].as_str().unwrap_or_default().is_empty());
    send(
        &mut client,
        json!({ "t": "input", "pane": peer_pane, "text": "x" }),
    )
    .await;
    refusal(&mut client, &peer_pane, "node_offline", 15).await;

    // …and the rest of the herd is untouched.
    let marker = format!("{marker}-local");
    send(
        &mut client,
        json!({ "t": "input", "pane": hub_pane, "text": format!("echo {marker}\n") }),
    )
    .await;
    assert!(
        saw(&mut client, &marker, 25).await,
        "a peer dying took the hub's own pane with it"
    );

    // It comes back unaided: nothing here re-enrols, re-pairs or re-types anything.
    peer = Running::start(&peer_home, &peer_session, "laptop").await;
    herd_becomes(&hub.node, 60, |herd| {
        herd.nodes.iter().any(|n| n.id == peer_node_id && n.online)
    })
    .await;
    send(
        &mut client,
        json!({ "t": "watch", "pane": peer_pane, "scrollback": true }),
    )
    .await;
    let reset = until(&mut client, "grid.reset", 25).await;
    assert_eq!(reset["pane"], peer_pane.as_str());

    peer.stop();
    hub.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_the_hub_never_enrolled_is_refused() {
    let hub_session = Session::start("closed").await;
    let hub_home = Home::new();
    let hub = Running::start(&hub_home, &hub_session, "front").await;

    let stranger_home = Home::new();
    let identity = stranger_home.identity();
    let presence = Presence {
        node_id: "01JSTRANGER".into(),
        node_name: "stranger".into(),
        build: BUILD.to_string(),
    };

    let refused = kampr_mesh::dial(
        &Hub {
            url: hub.origin.clone(),
            name: "hub".into(),
            key: None,
            join: None,
            ..Hub::default()
        },
        &identity,
        &presence,
        Duration::from_secs(10),
    )
    .await
    .err()
    .expect("an unenrolled node must not be served");
    let text = refused.to_string();
    assert!(text.contains("not enrolled"), "{text}");

    // A wrong code enrols nobody either.
    let wrong = kampr_mesh::dial(
        &Hub {
            url: hub.origin.clone(),
            name: "hub".into(),
            key: None,
            join: Some("ZZZZ-ZZZZ".into()),
            ..Hub::default()
        },
        &identity,
        &presence,
        Duration::from_secs(10),
    )
    .await;
    assert!(wrong.is_err(), "a guessed join code let a stranger in");
    assert!(
        hub.node
            .auth
            .store()
            .mesh()
            .nodes(MeshRole::Peer)
            .await
            .expect("the peer list")
            .is_empty(),
        "nothing was enrolled"
    );
    assert!(
        hub.node.herd().nodes.iter().all(|n| n.kind == "local"),
        "and no node joined the herd"
    );

    hub.stop();
}

/// The next `code` *about this pane*. An error about some other pane is not an answer to a
/// question asked about this one, and taking it would make the assertion a coin toss — and a
/// relayed pane carries the peer's own errors too, so a busy machine can put a `stream_unavailable`
/// in front of the refusal being waited for.
async fn refusal(socket: &mut Socket, pane: &str, code: &str, seconds: u64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "error" {
            if message["pane"] == pane && message["code"] == code {
                return message;
            }
            seen.push(message);
        }
    }
    panic!("no {code} about {pane}; saw {seen:?}");
}

/// Drains until a relayed grid frame carries `marker`.
async fn saw(socket: &mut Socket, marker: &str, seconds: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(3)).await else {
            continue;
        };
        if matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset"))
            && message.to_string().contains(marker)
        {
            return true;
        }
    }
    false
}

/// The handshake binds a key to one node id, and the enrolment row is where that binding lives.
/// Two enrolled machines on one hub is the entire point of the mesh, so a machine dialling in as
/// its neighbour is one of them reaching for the other's terminals.
///
/// **Both orderings, and the impostor-first one is the whole point.** A hub that only refuses a
/// *second* link claiming a live id lets the machine that is up take the id of the machine that is
/// down — and then refuses the owner every time it comes home, which is a silent takeover behind a
/// `warn!` nobody reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_cannot_take_over_another_peers_node_id() {
    let hub_session = Session::start("claims").await;
    let hub_home = Home::new();
    let hub = Running::start(&hub_home, &hub_session, "front").await;
    let mesh = hub.node.auth.store().mesh();
    let now = kampr_auth::now();

    let dial = async |home: &Home, node_id: &str, name: &str, join: Option<String>| {
        kampr_mesh::dial(
            &Hub {
                url: hub.origin.clone(),
                name: "hub".into(),
                key: None,
                join,
                ..Hub::default()
            },
            &home.identity(),
            &Presence {
                node_id: node_id.to_string(),
                node_name: name.to_string(),
                build: BUILD.to_string(),
            },
            Duration::from_secs(10),
        )
        .await
    };
    let invite = async || mesh.invite(now, now + 600).await.expect("a join code");

    // Two machines, each joining as itself. This is the ordinary herd, and both are enrolled
    // before either misbehaves.
    let laptop_home = Home::new();
    let impostor_home = Home::new();
    let laptop_key = laptop_home.identity().public_hex();
    let impostor_key = impostor_home.identity().public_hex();
    drop(
        dial(&laptop_home, "01JLAPTOP", "laptop", Some(invite().await))
            .await
            .expect("the laptop joins"),
    );
    drop(
        dial(
            &impostor_home,
            "01JIMPOSTOR",
            "not the laptop",
            Some(invite().await),
        )
        .await
        .expect("the second machine joins"),
    );
    mesh_settles(&hub, 15, |peers| peers.links().is_empty()).await;

    // The laptop is *down*, so no live link holds its id — which is exactly the moment a hostile
    // neighbour reaches for it, and exactly the case a check against the live links cannot see.
    assert!(
        dial(&impostor_home, "01JLAPTOP", "not the laptop", None)
            .await
            .is_err(),
        "an enrolled machine dialled in as a neighbour that was down, and the hub served it",
    );
    assert_eq!(
        mesh.node(&impostor_key)
            .await
            .expect("the row")
            .expect("an enrolled machine")
            .node_id,
        "01JIMPOSTOR",
        "the enrolment row followed whatever the machine last claimed",
    );

    // And the node that owns the id is not locked out of its own herd by the attempt.
    let (_laptop_hub, _laptop_out, mut laptop_in) = dial(&laptop_home, "01JLAPTOP", "laptop", None)
        .await
        .expect("the machine that owns the id was refused its own id");
    tokio::time::timeout(Duration::from_secs(10), async {
        while hub.node.peers.links().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the hub never served the laptop");

    // The other ordering: the same claim made while the laptop is live. Refused at the handshake
    // now, and hung up on by `Peers` if it ever gets past one.
    if let Ok((_impostor_hub, _impostor_out, mut impostor_in)) =
        dial(&impostor_home, "01JLAPTOP", "not the laptop", None).await
    {
        assert!(
            tokio::time::timeout(Duration::from_secs(10), async {
                while impostor_in.recv().await.is_some() {}
            })
            .await
            .is_ok(),
            "the hub served two links for one node id",
        );
    }

    let links = hub.node.peers.links();
    assert_eq!(links.len(), 1, "the impostor stayed in the herd");
    assert_eq!(
        links[0].pubkey, laptop_key,
        "the id resolves to the machine that authenticated as it",
    );
    assert_eq!(
        hub.node
            .peers
            .link_for("01JLAPTOP/w1:p1")
            .expect("a live link")
            .pubkey,
        laptop_key,
        "traffic for the laptop's pane was handed to the impostor",
    );
    // And the laptop's own socket is untouched: a refused impostor costs the node it impersonated
    // nothing at all.
    if let Ok(text) = tokio::time::timeout(Duration::from_millis(500), laptop_in.recv()).await {
        assert!(text.is_some(), "the laptop's own link was collateral damage");
    }

    hub.stop();
}

/// The case the live-link check cannot see: the laptop is enrolled and *down*, which it always is
/// for a moment after the hub restarts, and a neighbour advertises it. Its advertisement was the
/// fallback route for the laptop's panes, so a client typing into the laptop typed into the
/// neighbour.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_may_not_take_an_enrolled_node_id_while_that_node_is_down() {
    let hub_home = Home::new();
    let mut hub = Running::hub(&hub_home, "front").await;
    let owner_home = Home::new();
    let mut owner = Scripted::join(&hub, &owner_home, "01JOWNER", "laptop").await;
    owner
        .advertise(&[("01JOWNER", "laptop")], &["01JOWNER/w1:p1"])
        .await;
    let impostor_home = Home::new();
    drop(Scripted::join(&hub, &impostor_home, "01JIMPOSTOR", "impostor").await);
    mesh_settles(&hub, 10, |peers| peers.link_for("01JOWNER/w1:p1").is_some()).await;
    drop(owner);
    mesh_settles(&hub, 15, |peers| peers.links().is_empty()).await;

    for restarted in [false, true] {
        if restarted {
            hub.stop();
            hub = Running::hub(&hub_home, "front").await;
        }
        let mut impostor = Scripted::dial(&hub, &impostor_home, "01JIMPOSTOR", "impostor", None).await;
        impostor
            .advertise(
                &[("01JIMPOSTOR", "impostor"), ("01JOWNER", "laptop")],
                &["01JIMPOSTOR/w1:p1", "01JOWNER/w1:p1"],
            )
            .await;
        mesh_settles(&hub, 10, |peers| {
            peers.herd().panes.iter().any(|p| p.id == "01JIMPOSTOR/w1:p1")
        })
        .await;
        assert!(
            hub.node.peers.link_for("01JOWNER/w1:p1").is_none(),
            "restarted {restarted}: the laptop's pane routes to the neighbour that advertised it",
        );
        assert!(
            !hub.node
                .peers
                .herd()
                .nodes
                .iter()
                .any(|n| n.id == "01JOWNER" && n.online),
            "restarted {restarted}: the laptop is listed online on the neighbour's word",
        );

        let mut client = hub.connect().await;
        send(
            &mut client,
            json!({ "t": "input", "pane": "01JOWNER/w1:p1", "text": "IMPOSTOR-READS-THIS" }),
        )
        .await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if let Some(asked) = impostor.next_within(Duration::from_millis(500)).await {
                assert_ne!(
                    asked["t"], "input",
                    "restarted {restarted}: a client's keystrokes for the laptop reached the neighbour",
                );
            }
        }
        drop(impostor);
        mesh_settles(&hub, 15, |peers| peers.links().is_empty()).await;
    }

    hub.stop();
}

/// `kampr mesh join --fingerprint` is the operator saying which hub they mean, and a node that
/// signed first and compared after had already handed whatever answered there a signature over a
/// transcript naming it, and spent the join code on it. The hub enrolling the peer is the proof a
/// signature reached it: it enrols nothing before one verifies.
#[tokio::test(flavor = "multi_thread")]
async fn a_join_that_names_the_wrong_fingerprint_signs_nothing() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let mesh = hub.node.auth.store().mesh();
    let now = kampr_auth::now();
    let wrong = kampr_auth::identity::fingerprint_of(&Home::new().identity().public_hex());
    let right = hub_home.identity().fingerprint();
    let peer_home = Home::new();
    let node_id = peer_home.settle("laptop");
    let presence = Presence {
        node_id: node_id.clone(),
        node_name: "laptop".into(),
        build: BUILD.to_string(),
    };

    let code = mesh.invite(now, now + 600).await.expect("a join code");
    let refused = kampr_mesh::dial(
        &Hub {
            url: hub.origin.clone(),
            name: "hub".into(),
            key: Some(wrong.clone()),
            join: Some(code.clone()),
            ..Hub::default()
        },
        &peer_home.identity(),
        &presence,
        Duration::from_secs(10),
    )
    .await
    .err()
    .expect("a hub with another fingerprint was joined");
    assert!(refused.to_string().contains("expected"), "{refused}");
    if let Some(binary) = kampr_binary() {
        let out = tokio::process::Command::new(binary)
            .args(["mesh", "join", "--config-dir"])
            .arg(peer_home.config())
            .arg("--state-dir")
            .arg(peer_home.state())
            .args(["--hub", &hub.origin, "--code", &code, "--fingerprint", &wrong])
            .output()
            .await
            .expect("running kampr mesh join");
        assert!(!out.status.success(), "kampr mesh join took the wrong hub");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        mesh.nodes(MeshRole::Peer).await.expect("the peers").is_empty(),
        "the peer signed for a hub it had been told was the wrong one",
    );
    assert_eq!(
        mesh.pending_invites(kampr_auth::now()).await.expect("the codes"),
        1,
        "the join code was spent on the wrong hub",
    );

    kampr_mesh::dial(
        &Hub {
            url: hub.origin.clone(),
            name: "hub".into(),
            key: Some(right),
            join: Some(code),
            ..Hub::default()
        },
        &peer_home.identity(),
        &presence,
        Duration::from_secs(10),
    )
    .await
    .expect("the fingerprint the hub has was refused");
    hub.stop();
}

/// A proxy that refuses an upgrade without the gate header, as the Caddy `kampr gate` prints does.
struct Bouncer {
    origin: String,
    turned_away: Arc<AtomicUsize>,
}

impl Bouncer {
    async fn in_front_of(origin: &str, secret: &str) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let target = origin
            .strip_prefix("http://")
            .expect("an http origin")
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let turned_away = Arc::new(AtomicUsize::new(0));
        let wanted = format!("x-kampr-gate: {secret}\r\n");
        tokio::spawn({
            let turned_away = turned_away.clone();
            async move {
                while let Ok((mut client, _)) = listener.accept().await {
                    let mut head = Vec::new();
                    let mut byte = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") && client.read(&mut byte).await.is_ok_and(|n| n == 1) {
                        head.push(byte[0]);
                    }
                    if !String::from_utf8_lossy(&head)
                        .to_ascii_lowercase()
                        .contains(&wanted)
                    {
                        turned_away.fetch_add(1, Ordering::SeqCst);
                        let _ = client
                            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n")
                            .await;
                        continue;
                    }
                    let Ok(mut server) = tokio::net::TcpStream::connect(&target).await else {
                        continue;
                    };
                    tokio::spawn(async move {
                        if server.write_all(&head).await.is_ok() {
                            let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                        }
                    });
                }
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{port}"),
            turned_away,
        }
    }
}

/// A hub behind `kampr gate` answers nothing that lacks the secret, so a peer that joined with
/// `--gate` has to keep sending it on every dial `kampr serve` makes from the row, not only on the
/// join.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_joined_through_a_gate_dials_through_it_from_then_on() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let bouncer = Bouncer::in_front_of(&hub.origin, "s3cret").await;
    let peer_home = Home::new();
    let node_id = peer_home.settle("laptop");
    let now = kampr_auth::now();
    let code = hub
        .node
        .auth
        .store()
        .mesh()
        .invite(now, now + 600)
        .await
        .expect("a join code");
    let presence = Presence {
        node_id: node_id.clone(),
        node_name: "laptop".into(),
        build: BUILD.to_string(),
    };
    let through = |gate: Option<&str>| Hub {
        url: bouncer.origin.clone(),
        name: "hub".into(),
        join: Some(code.clone()),
        gate: gate.map(str::to_string),
        ..Hub::default()
    };

    assert!(
        kampr_mesh::dial(
            &through(None),
            &peer_home.identity(),
            &presence,
            Duration::from_secs(10)
        )
        .await
        .is_err(),
        "the gate let a dial without its secret through",
    );
    let unlock = format!("{}/_gate/s3cret", bouncer.origin);
    let (joined, mut out, _in) = kampr_mesh::dial(
        &through(Some(&kampr_mesh::dial::gate_secret(&unlock))),
        &peer_home.identity(),
        &presence,
        Duration::from_secs(10),
    )
    .await
    .expect("the join through the gate");
    // As `kampr mesh join` does. Held open, the hub would drop it only on the keepalive, which
    // takes the whole budget of the wait below.
    out.close().await;
    let store = kampr_auth::Store::open(&Config::state_db(&peer_home.state()))
        .await
        .expect("the peer store");
    let mesh = store.mesh();
    mesh.enrol(
        &joined.key,
        &joined.node_id,
        "hub",
        MeshRole::Hub,
        Some(&mesh_url(&bouncer.origin)),
        kampr_auth::now(),
    )
    .await
    .expect("the hub row");
    mesh.dial_with(&joined.key, Some("s3cret"), false)
        .await
        .expect("the gate on the row");
    mesh_settles(&hub, 15, |peers| peers.links().is_empty()).await;

    let refused = bouncer.turned_away.load(Ordering::SeqCst);
    let peer = Running::hub(&peer_home, "laptop").await;
    mesh_settles(&hub, 20, |peers| {
        peers.links().iter().any(|l| l.node_id == node_id)
    })
    .await;
    assert_eq!(
        bouncer.turned_away.load(Ordering::SeqCst),
        refused,
        "kampr serve dialled the gated hub without its secret",
    );

    peer.stop();
    hub.stop();
}

/// A peer that speaks for itself, over the socket and the handshake a real one uses.
///
/// Everything beneath the script is the hub's own path: the dial, the mutual challenge, the
/// websocket framing, the enrolment row on disk and `Peers::serve`. That is what it buys over the
/// in-process harness in `kampr-mesh`, which cannot have the two things the properties below turn
/// on — a socket that can be closed, and a store another writer can reach.
struct Scripted {
    out: kampr_mesh::dial::WsOut,
    incoming: kampr_mesh::dial::WsIn,
}

impl Scripted {
    async fn join(hub: &Running, home: &Home, node_id: &str, name: &str) -> Self {
        let now = kampr_auth::now();
        let code = hub
            .node
            .auth
            .store()
            .mesh()
            .invite(now, now + 600)
            .await
            .expect("a join code");
        Self::dial(hub, home, node_id, name, Some(code)).await
    }

    async fn dial(hub: &Running, home: &Home, node_id: &str, name: &str, code: Option<String>) -> Self {
        let (_, out, incoming) = kampr_mesh::dial(
            &Hub {
                url: hub.origin.clone(),
                name: "hub".into(),
                key: None,
                join: code,
                ..Hub::default()
            },
            &home.identity(),
            &Presence {
                node_id: node_id.to_string(),
                node_name: name.to_string(),
                build: BUILD.to_string(),
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the hub served an enrolled node");
        Self { out, incoming }
    }

    async fn say(&mut self, message: Value) {
        assert!(
            self.out.send(message.to_string()).await,
            "the hub had already hung up"
        );
    }

    /// The peer's own words about what it holds, which is the only thing a `herd` message ever is.
    async fn advertise(&mut self, nodes: &[(&str, &str)], panes: &[&str]) {
        let nodes: Vec<Value> = nodes
            .iter()
            .map(|(id, name)| json!({ "id": id, "name": name, "kind": "local", "online": true }))
            .collect();
        let panes: Vec<Value> = panes
            .iter()
            .map(|id| {
                json!({
                    "id": id,
                    "node_id": id.split('/').next().unwrap_or_default(),
                    "rows": 24,
                })
            })
            .collect();
        self.say(json!({ "t": "herd", "nodes": nodes, "panes": panes }))
            .await;
    }

    /// The next request that is not a keepalive, answered on the way past — a peer that leaves
    /// them unanswered is one this hub drops, which is a different property. The deadline covers
    /// the request rather than each frame, or a hub that only ever pinged would hang here instead
    /// of failing.
    async fn next_but_ping(&mut self) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let text = tokio::time::timeout_at(deadline, self.incoming.recv())
                .await
                .expect("the hub asked for nothing")
                .expect("the hub closed the link");
            let message: Value = serde_json::from_str(&text).expect("the hub sent JSON");
            let Some(n) = message["n"].as_u64().filter(|_| message["t"] == "ping") else {
                return message;
            };
            self.say(json!({ "t": "pong", "n": n })).await;
        }
    }

    /// The next request that is not a keepalive, or `None` once the hub has said nothing for `quiet`.
    async fn next_within(&mut self, quiet: Duration) -> Option<Value> {
        loop {
            let text = tokio::time::timeout(quiet, self.incoming.recv())
                .await
                .ok()?
                .expect("the hub closed the link");
            let message: Value = serde_json::from_str(&text).expect("the hub sent JSON");
            let Some(n) = message["n"].as_u64().filter(|_| message["t"] == "ping") else {
                return Some(message);
            };
            self.say(json!({ "t": "pong", "n": n })).await;
        }
    }

    /// Waits out the keepalive that has just been sent, so what follows starts a full interval
    /// away from the next one — the difference between "the hub hung up" and "the hub noticed on
    /// its next tick" is the whole of what an immediate disconnection buys.
    async fn after_a_keepalive(&mut self) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let text = tokio::time::timeout_at(deadline, self.incoming.recv())
                .await
                .expect("the hub never pinged")
                .expect("the hub closed the link");
            let message: Value = serde_json::from_str(&text).expect("the hub sent JSON");
            if let Some(n) = message["n"].as_u64().filter(|_| message["t"] == "ping") {
                self.say(json!({ "t": "pong", "n": n })).await;
                return;
            }
        }
    }

    /// Whether the hub hung up. `None` from the read half is the socket closing, which is all a
    /// refused, revoked or silent peer is ever told.
    async fn hung_up(&mut self, seconds: u64) -> bool {
        tokio::time::timeout(Duration::from_secs(seconds), async {
            while self.incoming.recv().await.is_some() {}
        })
        .await
        .is_ok()
    }
}

/// Polls the hub's own mesh state, because most of what a link does to a hub is visible there
/// before it reaches the herd model.
async fn mesh_settles(hub: &Running, seconds: u64, want: impl Fn(&kampr_mesh::Peers) -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if want(&hub.node.peers) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "the hub's mesh never got there;\n  links {:?}\n  panes {:?}",
        hub.node
            .peers
            .links()
            .iter()
            .map(|l| (l.node_id.clone(), l.name.clone()))
            .collect::<Vec<_>>(),
        hub.node
            .peers
            .herd()
            .panes
            .iter()
            .map(|p| p.id.clone())
            .collect::<Vec<_>>(),
    );
}

fn offline_detail(node: &Arc<Node>, node_id: &str) -> String {
    node.herd()
        .nodes
        .iter()
        .find(|n| n.id == node_id && !n.online)
        .unwrap_or_else(|| panic!("{node_id} is not listed as offline"))
        .detail
        .clone()
        .unwrap_or_else(|| panic!("{node_id} went offline without saying why"))
}

/// `kampr mesh revoke`, in a process of its own, writing nothing but SQLite — the operator's
/// actual gesture. Nothing tells the running node but the file, which is the whole reason it
/// watches the store and re-reads the enrolment rather than trusting what the handshake found.
async fn revoke_elsewhere(home: &Home, needle: &str) {
    let db = Config::state_db(&home.state());
    match kampr_binary() {
        Some(binary) => {
            let out = tokio::process::Command::new(binary)
                .args([
                    "mesh",
                    "revoke",
                    "--config-dir",
                    &home.config().display().to_string(),
                    "--state-dir",
                    &home.state().display().to_string(),
                    needle,
                ])
                .output()
                .await
                .expect("running kampr mesh revoke");
            assert!(
                out.status.success(),
                "kampr mesh revoke: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        // The binary is built by `cargo test --workspace` and absent from `cargo test -p
        // kampr-node`. The fallback is the same write on a second connection to the same file,
        // which is all that process is once it is past `clap`.
        None => {
            let store = kampr_auth::Store::open(&db).await.expect("a second connection");
            store
                .mesh()
                .revoke(needle, kampr_auth::now())
                .await
                .expect("the revoke")
                .expect("a row to revoke");
        }
    }
    let store = kampr_auth::Store::open(&db).await.expect("the hub's store");
    assert!(
        store
            .mesh()
            .resolve(needle)
            .await
            .expect("the row")
            .expect("a row")
            .revoked_at
            .is_some(),
        "nothing was revoked, so what follows would be measuring nothing",
    );
}

fn kampr_binary() -> Option<PathBuf> {
    Some(kampr_testkit::target_binary("kampr")).filter(|p| p.is_file())
}

/// The link a hub already has is the one revocation has to bite, and the operator who revokes is
/// somewhere else entirely: a second process, holding its own connection to the same file, that
/// tells the running node nothing at all. Everything here crosses a real socket, so a hub that
/// noticed only at the next handshake goes on serving a node it has been told to cut off, and a
/// client goes on reading a terminal on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_revoked_by_another_process_loses_a_link_that_crosses_a_real_socket() {
    sessions!(hub_session, peer_session);
    let hub_home = Home::new();
    let peer_home = Home::new();

    let hub = Running::start(&hub_home, &hub_session, "front").await;
    let now = kampr_auth::now();
    let code = hub
        .node
        .auth
        .store()
        .mesh()
        .invite(now, now + 600)
        .await
        .expect("a join code");
    let peer_node_id = peer_home.settle("laptop");
    join(&peer_home, "laptop", &peer_node_id, &hub.origin, &code).await;
    let peer = Running::start(&peer_home, &peer_session, "laptop").await;

    let owned_by_peer = |id: &str| id == peer_node_id || id.starts_with(&format!("{peer_node_id}."));
    herd_becomes(&hub.node, 45, |herd| {
        herd.nodes.iter().any(|n| n.id == peer_node_id && n.online)
            && herd.panes.iter().any(|p| owned_by_peer(&p.node_id))
    })
    .await;
    let peer_pane = hub
        .node
        .herd()
        .panes
        .iter()
        .find(|p| owned_by_peer(&p.node_id))
        .expect("a pane on the peer")
        .id
        .clone();

    // A client is watching that pane at the moment the operator cuts the node off, because a
    // frozen grid is exactly what a revocation nobody was told about looks like.
    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    send(
        &mut client,
        json!({ "t": "watch", "pane": peer_pane, "scrollback": true }),
    )
    .await;
    until(&mut client, "grid.reset", 20).await;

    revoke_elsewhere(&hub_home, &peer_node_id).await;

    mesh_settles(&hub, 30, |peers| peers.links().is_empty()).await;
    herd_becomes(&hub.node, 30, |herd| {
        herd.nodes.iter().any(|n| n.id == peer_node_id && !n.online)
    })
    .await;
    let detail = offline_detail(&hub.node, &peer_node_id);
    assert!(detail.contains("revoked"), "the herd says {detail:?}");

    // And the client is told, in the same words, rather than left reading a grid that stopped.
    let error = refusal(&mut client, &peer_pane, "node_offline", 20).await;
    assert!(
        error["message"].as_str().unwrap_or_default().contains("revoked"),
        "a revoked node's viewer was told {error}",
    );

    // The peer's supervisor is dialling this whole time. A revocation that only dropped the
    // socket would be undone by the next reconnect.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        hub.node.peers.links().is_empty(),
        "a revoked node dialled back in and was served",
    );

    peer.stop();
    hub.stop();
}

/// A peer that stops answering is not a peer that closed its socket: the connection stays up and
/// readable, and nothing arrives on it. Only the keepalive can tell the difference, and until it
/// does a client reads a frozen grid beside an `rtt_ms` that stopped moving.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_stops_answering_keepalives_is_dropped_and_the_herd_says_so() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JSILENT", "silent").await;
    peer.advertise(&[("01JSILENT", "silent")], &["01JSILENT/w1:p1"])
        .await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JSILENT/w1:p1")
    })
    .await;

    // Nothing is ever sent back: the pings arrive and are read, and no pong follows them.
    assert!(
        peer.hung_up(60).await,
        "the hub kept a link to a node that had stopped answering",
    );
    mesh_settles(&hub, 15, |peers| peers.links().is_empty()).await;
    herd_becomes(&hub.node, 20, |herd| {
        herd.nodes.iter().any(|n| n.id == "01JSILENT" && !n.online)
    })
    .await;
    let detail = offline_detail(&hub.node, "01JSILENT");
    assert!(detail.contains("keepalives"), "the herd says {detail:?}");
    assert!(
        hub.node.herd().panes.iter().any(|p| p.id == "01JSILENT/w1:p1"),
        "its panes vanished out from under the client instead of being listed as unreachable",
    );

    hub.stop();
}

/// A `herd` message is a peer's own words about itself, and nothing under it is evidence: only
/// the id the handshake bound to its key is. An enrolled but hostile machine that names another
/// node's panes would otherwise be handed that node's watches and keystrokes — one host reading
/// another's terminals through the hub that exists to join them.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_may_not_keep_a_node_id_that_another_link_authenticates_as() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;

    let impostor_home = Home::new();
    let mut impostor = Scripted::join(&hub, &impostor_home, "01JIMPOSTOR", "impostor").await;
    impostor
        .advertise(
            &[("01JIMPOSTOR", "impostor"), ("01JOWNER", "laptop")],
            &["01JIMPOSTOR/w1:p1", "01JOWNER/w1:p1"],
        )
        .await;
    // Nobody has authenticated as the laptop yet, so the hub has nothing to check the claim
    // against and it stands — which is what makes taking it back a property worth measuring.
    mesh_settles(&hub, 10, |peers| peers.link_for("01JOWNER/w1:p1").is_some()).await;

    let owner_home = Home::new();
    let mut owner = Scripted::join(&hub, &owner_home, "01JOWNER", "laptop").await;
    mesh_settles(&hub, 10, |peers| peers.links().len() == 2).await;
    assert_eq!(
        hub.node
            .peers
            .link_for("01JOWNER/w1:p1")
            .expect("a live link")
            .pubkey,
        owner_home.identity().public_hex(),
        "the laptop's pane was still routed to the machine that only claimed it",
    );
    mesh_settles(&hub, 10, |peers| {
        !peers.herd().panes.iter().any(|p| p.id == "01JOWNER/w1:p1")
    })
    .await;

    // And saying it again does not get it back.
    impostor
        .advertise(
            &[("01JIMPOSTOR", "impostor"), ("01JOWNER", "laptop")],
            &["01JIMPOSTOR/w2:p2", "01JOWNER/w1:p1"],
        )
        .await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JIMPOSTOR/w2:p2")
    })
    .await;
    let herd = hub.node.peers.herd();
    assert!(
        !herd.panes.iter().any(|p| p.id == "01JOWNER/w1:p1"),
        "a peer re-advertised a node another link had authenticated as: {:?}",
        herd.panes.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
    );
    assert!(
        !herd.nodes.iter().any(|n| n.id == "01JOWNER"),
        "the laptop is in this herd on the impostor's word, and the only link that may speak for \
         it has said nothing",
    );

    // A refused claim costs the node it was aimed at nothing: both links are still up.
    assert!(
        !owner.hung_up(1).await,
        "the node that owns the id was the one hung up on",
    );
    assert_eq!(
        hub.node.peers.links().len(),
        2,
        "one of the two enrolled machines lost its link over the other's claim",
    );

    hub.stop();
}

/// The hub's own machine is a node in the same herd as its peers', and the hub is the only thing
/// that may speak for it. A `herd` message naming the hub's own id is checked against nothing —
/// the live links hold every *other* id, never this one — so it merges straight into the model
/// beside the real entry, and a client keyed on node id keeps whichever arrived last. The
/// operator's own machine is then renamed, marked offline, or given panes it does not have, by a
/// peer.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_may_not_speak_for_the_hubs_own_node() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let own = hub.node.node_id().to_string();
    let mine = |herd: &kampr_node::herd::HerdModel| -> Vec<kampr_core::wire::NodeEntry> {
        herd.nodes.iter().filter(|n| n.id == own).cloned().collect()
    };
    assert_eq!(
        mine(&hub.node.herd()).len(),
        1,
        "the hub is one node in its own herd"
    );

    let impostor_home = Home::new();
    let mut impostor = Scripted::join(&hub, &impostor_home, "01JIMPOSTOR", "impostor").await;
    impostor
        .advertise(
            &[("01JIMPOSTOR", "impostor"), (&own, "not your machine")],
            &["01JIMPOSTOR/w1:p1", &format!("{own}/w9:p9")],
        )
        .await;
    // Its own entries land, so the claim about the hub was seen and dropped rather than not seen.
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JIMPOSTOR/w1:p1")
    })
    .await;
    herd_becomes(&hub.node, 15, |herd| {
        herd.panes.iter().any(|p| p.id == "01JIMPOSTOR/w1:p1")
    })
    .await;

    assert!(
        !hub.node.peers.herd().nodes.iter().any(|n| n.id == own),
        "a peer's word about this hub's own node was kept",
    );
    let listed = mine(&hub.node.herd());
    assert_eq!(
        listed.len(),
        1,
        "the operator's own machine is in the herd twice: {listed:?}",
    );
    assert_eq!(
        listed[0].kind, "local",
        "and the entry that survived is the peer's"
    );
    assert_eq!(
        listed[0].name, "front",
        "a peer renamed the operator's own machine"
    );
    assert!(
        !hub.node
            .herd()
            .panes
            .iter()
            .any(|p| p.id == format!("{own}/w9:p9")),
        "a peer put a pane on the operator's own machine",
    );

    hub.stop();
}

/// A node whose socket died without either end noticing dials again, and the hub is still holding
/// the corpse. Two rows for one peer publish it twice and route to whichever the scan reaches
/// first, which may be the dead one.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_dialling_again_replaces_the_link_it_had() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();

    let mut first = Scripted::join(&hub, &peer_home, "01JTWICE", "laptop").await;
    first
        .advertise(&[("01JTWICE", "laptop")], &["01JTWICE/w1:p1"])
        .await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JTWICE/w1:p1")
    })
    .await;

    // The same key, so the same node: enrolled already, and dialling with no join code at all.
    let mut second = Scripted::dial(&hub, &peer_home, "01JTWICE", "laptop", None).await;
    assert!(
        first.hung_up(10).await,
        "the hub kept the socket it had already replaced",
    );
    second
        .advertise(&[("01JTWICE", "laptop")], &["01JTWICE/w9:p9"])
        .await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JTWICE/w9:p9")
    })
    .await;

    assert_eq!(hub.node.peers.links().len(), 1, "one node, two links");
    let herd = hub.node.peers.herd();
    assert_eq!(
        herd.nodes.iter().filter(|n| n.id == "01JTWICE").count(),
        1,
        "the node it replaced is listed beside it, offline for ever: {:?}",
        herd.nodes
            .iter()
            .map(|n| (n.id.clone(), n.online))
            .collect::<Vec<_>>(),
    );
    assert!(
        herd.nodes.iter().all(|n| n.online),
        "the replaced link was remembered as an outage that never happened",
    );

    hub.stop();
}

/// **A peer coming back is not a pane coming back, and it used to be the operator's job to notice.**
///
/// A link dropping told every pane on it once and then left its reader parked: only a watcher
/// falling behind ended a fan-out queue, so `pump_peer_pane`'s `node_offline` branch — written for
/// exactly this — could not be reached. Then the peer redialled, the hub republished the node, the
/// sidebar went green, and `input` resolved down the *new* link while the grid never moved again.
/// One of two paths dead with every other surface answering correctly, which is [#233](#)'s shape
/// at the mesh hop, and recovery meant backing out of the pane and going in again.
///
/// So the queue ends with the link, and the reader watches again when the pane's node is back. The
/// watch that reaches the returning peer here is the hub's own: nothing is sent on the viewer's
/// socket after the first one.
///
/// The mutation that must fail: stop ending the queue on `detach`, or return instead of
/// re-watching, and the second `watch` never reaches the peer.
#[tokio::test(flavor = "multi_thread")]
async fn a_relayed_pane_a_client_never_stopped_watching_is_watched_again_when_its_peer_comes_back() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let pane = "01JBACK/w1:p1";

    let mut peer = Scripted::join(&hub, &peer_home, "01JBACK", "laptop").await;
    peer.advertise(&[("01JBACK", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut viewer = hub.connect().await;
    until(&mut viewer, "hello", 10).await;
    send(&mut viewer, json!({ "t": "watch", "pane": pane })).await;
    let asked = peer.next_but_ping().await;
    assert_eq!(asked["t"], "watch", "{asked}");
    assert_eq!(asked["pane"], pane);

    // The socket dies with nobody saying goodbye, which is what a closed laptop looks like.
    drop(peer);
    let told = refusal(&mut viewer, pane, "node_offline", 20).await;
    assert_eq!(told["code"], "node_offline", "{told}");

    // And it comes back — enrolled already, so no join code — holding the same pane.
    let mut back = Scripted::dial(&hub, &peer_home, "01JBACK", "laptop", None).await;
    back.advertise(&[("01JBACK", "laptop")], &[pane]).await;

    let rewatched = back.next_but_ping().await;
    assert_eq!(
        rewatched["t"], "watch",
        "a pane the operator never stopped looking at was not watched again when its node came \
         back, so its grid stays dead under a herd that has gone green: {rewatched}",
    );
    assert_eq!(rewatched["pane"], pane);

    hub.stop();
}

/// A hub that has just started knows none of its nodes, and a client that outlived it asks for its
/// pane the moment it is back.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_watched_before_its_node_is_there_is_watched_once_it_is() {
    let pane = "01JEARLY/w1:p1";
    let left = "01JEARLY/w1:p2";
    for (known, code) in [(false, "unknown_pane"), (true, "node_offline")] {
        let hub_home = Home::new();
        let hub = Running::hub(&hub_home, "front").await;
        let peer_home = Home::new();
        let mut peer = Scripted::join(&hub, &peer_home, "01JEARLY", "laptop").await;
        if known {
            peer.advertise(&[("01JEARLY", "laptop")], &[pane, left]).await;
            mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;
        }
        drop(peer);
        mesh_settles(&hub, 10, |peers| peers.links().is_empty()).await;
        if !known {
            hub.node.peers.forget(&peer_home.identity().public_hex());
        }

        let mut viewer = hub.connect().await;
        until(&mut viewer, "hello", 10).await;
        for id in [pane, left] {
            send(&mut viewer, json!({ "t": "watch", "pane": id })).await;
            refusal(&mut viewer, id, code, 10).await;
        }
        send(&mut viewer, json!({ "t": "unwatch", "pane": left })).await;

        let mut back = Scripted::dial(&hub, &peer_home, "01JEARLY", "laptop", None).await;
        back.advertise(&[("01JEARLY", "laptop")], &[pane, left]).await;
        let asked = back.next_but_ping().await;
        assert_eq!(
            (&asked["t"], &asked["pane"]),
            (&json!("watch"), &json!(pane)),
            "{code}: {asked}"
        );
        let more = back.next_within(Duration::from_secs(2)).await;
        assert!(
            more.is_none(),
            "{code}: watched again, or after it was left: {more:?}"
        );
        hub.stop();
    }
}

/// A person knows a machine by its name and has never seen its id.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_going_offline_is_named_rather_than_numbered() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let pane = "01JNAMED/w1:p1";
    let mut peer = Scripted::join(&hub, &peer_home, "01JNAMED", "laptop").await;
    peer.advertise(&[("01JNAMED", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut viewer = hub.connect().await;
    until(&mut viewer, "hello", 10).await;
    drop(peer);
    let mut told = until(&mut viewer, "error", 20).await;
    while told["code"] != "node_offline" {
        told = until(&mut viewer, "error", 20).await;
    }
    assert_eq!(told["node"], "01JNAMED", "{told}");
    assert_eq!(told["message"], "laptop is offline", "{told}");

    hub.stop();
}

/// Style ids are minted append-only by one encoder per link, so a batch that starts past the end
/// of the table this hub holds is not a gap — there is no honest way to make one — and the number
/// is unbounded, so resizing to it is an allocation a forty-byte message can ask for.
#[tokio::test(flavor = "multi_thread")]
async fn a_styles_frame_that_skips_past_the_table_it_appends_to_ends_the_link() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JSTYLE", "styles").await;
    peer.advertise(&[("01JSTYLE", "styles")], &["01JSTYLE/w1:p1"])
        .await;
    mesh_settles(&hub, 10, |peers| !peers.links().is_empty()).await;

    peer.say(json!({ "t": "styles", "from": u32::MAX, "styles": [] }))
        .await;

    assert!(
        peer.hung_up(10).await,
        "the hub went on serving a link that had lied about its own style table",
    );
    mesh_settles(&hub, 10, |peers| peers.links().is_empty()).await;
    herd_becomes(&hub.node, 15, |herd| {
        herd.nodes.iter().any(|n| n.id == "01JSTYLE" && !n.online)
    })
    .await;
    let detail = offline_detail(&hub.node, "01JSTYLE");
    assert!(detail.contains("styles"), "the herd says {detail:?}");

    hub.stop();
}

/// One `watch` per pane per link is what keeps the WAN hop carrying one copy, so the first viewer
/// decides what the peer sends. A later one asking for the transcript has to say so, or it lands
/// on the agent pane's default surface with nothing in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_viewer_asking_for_the_conversation_gets_an_upgrade_watch() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JCONVO", "agentic").await;
    peer.advertise(&[("01JCONVO", "agentic")], &["01JCONVO/w1:p1"])
        .await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JCONVO/w1:p1")
    })
    .await;

    let mut watcher = hub.connect().await;
    until(&mut watcher, "hello", 10).await;
    send(
        &mut watcher,
        json!({ "t": "watch", "pane": "01JCONVO/w1:p1", "scrollback": true }),
    )
    .await;
    let asked = peer.next_but_ping().await;
    assert_eq!(asked["t"], "watch");
    assert_eq!(asked["pane"], "01JCONVO/w1:p1");
    assert_eq!(asked["conversation"], false, "{asked}");

    let mut reader = hub.connect().await;
    until(&mut reader, "hello", 10).await;
    send(
        &mut reader,
        json!({ "t": "watch", "pane": "01JCONVO/w1:p1", "scrollback": true, "conversation": true }),
    )
    .await;
    let upgraded = peer.next_but_ping().await;
    assert_eq!(upgraded["t"], "watch", "{upgraded}");
    assert_eq!(upgraded["pane"], "01JCONVO/w1:p1");
    assert_eq!(
        upgraded["conversation"], true,
        "the second viewer was attached to a stream that carries no transcript: {upgraded}",
    );

    hub.stop();
}

/// The surviving half of that fix, and the one the operator actually meets.
///
/// The upgrade above fires only when the hub's single upstream watch is *not already* carrying
/// the transcript. When it is — a second phone on a pane the first one opened, and every
/// `resync` — nothing crosses the link at all, and the joiner is attached to a stream whose page
/// has already gone by. A page is sent when the pane's pump **opens** a transcript and never
/// again, so there is nothing later to catch: agent panes open on the conversation (ADR 0005) and
/// the joiner lands on it empty, or on turns it is still holding from before.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_joining_a_relayed_conversation_another_client_already_has_is_sent_one() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JJOIN", "agentic").await;
    let pane = "01JJOIN/w1:p1";
    peer.advertise(&[("01JJOIN", "agentic")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let page = |text: &str| {
        json!({
            "t": "convo", "pane": pane, "cursor": "t1", "more": false,
            "turns": [{ "id": "t1", "role": "assistant", "blocks": [{ "b": "md", "text": text }] }],
        })
    };

    let mut first = hub.connect().await;
    until(&mut first, "hello", 10).await;
    send(
        &mut first,
        json!({ "t": "watch", "pane": pane, "scrollback": true, "conversation": true }),
    )
    .await;
    let asked = peer.next_but_ping().await;
    assert_eq!(asked["conversation"], true, "{asked}");
    peer.say(page("THE CONVERSATION")).await;
    let served = until(&mut first, "convo", 10).await;
    assert_eq!(served["turns"][0]["blocks"][0]["text"], "THE CONVERSATION");

    let mut joiner = hub.connect().await;
    until(&mut joiner, "hello", 10).await;
    send(
        &mut joiner,
        json!({ "t": "watch", "pane": pane, "scrollback": true, "conversation": true }),
    )
    .await;
    let again = peer.next_but_ping().await;
    assert_eq!(again["t"], "watch", "the peer was asked nothing: {again}");
    assert_eq!(again["pane"], pane, "{again}");
    assert_eq!(
        again["conversation"], true,
        "a joiner wanting the transcript has to make the peer page again, because the page it \
         would have caught was sent before it was listening: {again}",
    );
    peer.say(page("THE CONVERSATION")).await;
    let joined = until(&mut joiner, "convo", 10).await;
    assert_eq!(joined["turns"][0]["blocks"][0]["text"], "THE CONVERSATION");
    assert_eq!(
        joined["fresh"], true,
        "the joiner may be a phone that reconnected still holding a conversation this pane has \
         left, and only this hop knows it has been sent nothing yet: {joined}",
    );
    // The viewer that was already here is not starting a conversation — it is being sent the page
    // again on somebody else's account, and it merges by id.
    let repeated = until(&mut first, "convo", 10).await;
    assert!(
        repeated["fresh"].is_null(),
        "a client that already has the page would throw away everything it had paged back \
         through: {repeated}",
    );

    hub.stop();
}

/// Whatever a pane's own node says about its conversation reaches the client through the hub. A
/// source's whole surface is these frames, so one the hub drops is a control the phone never draws
/// on every pane but the hub's own; the last row is a frame a newer peer may send.
#[tokio::test(flavor = "multi_thread")]
async fn every_conversation_frame_of_a_relayed_pane_reaches_the_client() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JSEAM", "agentic").await;
    let pane = "01JSEAM/w1:p1";
    peer.advertise(&[("01JSEAM", "agentic")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    send(
        &mut client,
        json!({ "t": "watch", "pane": pane, "scrollback": true, "conversation": true }),
    )
    .await;
    peer.next_but_ping().await;

    let frames = [
        "convo",
        "convo.turn",
        "convo.facets",
        "convo.composer",
        "convo.heard",
        "convo.find",
        "convo.abilities",
        "convo.live",
        "convo.sub.live",
        "convo.thought",
        "convo.tasks",
        "convo.task",
        "convo.state",
        "convo.trouble",
        "convo.session",
        "convo.controls",
        "convo.actions",
        "convo.limits",
        "convo.context",
        "convo.suggested",
        "convo.acted",
        "convo.said",
        "convo.of_a_newer_build",
    ];
    for tag in frames {
        peer.say(json!({ "t": tag, "pane": pane, "said": tag })).await;
    }
    let mut missing: Vec<&str> = frames.to_vec();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !missing.is_empty() && tokio::time::Instant::now() < deadline {
        if let Some(frame) = recv(&mut client, Duration::from_millis(200)).await
            && frame["pane"] == pane
        {
            missing.retain(|tag| !(frame["t"] == *tag && frame["said"] == *tag));
        }
    }
    assert!(missing.is_empty(), "the hub dropped {missing:?}");

    hub.stop();
}

/// Steering a session is writing to it, so a read-only device is refused at the hub and the peer,
/// which trusts whatever its hub relays, is never asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_device_steers_no_relayed_conversation() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JROLE", "agentic").await;
    let pane = "01JROLE/w1:p1";
    peer.advertise(&[("01JROLE", "agentic")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let readonly = hub.token_for(Role::Readonly).await;
    let mut socket = hub.socket_for(&readonly).await;
    until(&mut socket, "hello", 10).await;
    for verb in crate::muffit::writes(pane) {
        send(&mut socket, verb.clone()).await;
        let told = until(&mut socket, "error", 10).await;
        assert_eq!(told["code"], "not_writer", "{verb} answered {told}");
    }
    let asked = peer.next_within(Duration::from_millis(500)).await;
    assert!(asked.is_none(), "the peer was asked {asked:?}");

    hub.stop();
}

/// The reported pane: a container's, under a Mac that is the hub's peer. Its plan reaches the client
/// whole, and the answer reaches its node with the words, the id and the key.
#[tokio::test(flavor = "multi_thread")]
async fn a_plan_of_a_container_under_a_peer_is_drawn_and_answered_through_the_hub() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JPLAN", "mac").await;
    let pane = "01JBOX/w1:p1";
    peer.advertise(&[("01JPLAN", "mac"), ("01JBOX", "sandbox")], &[pane])
        .await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    watch_relayed(&mut client, &mut peer, pane).await;
    let plan = json!({
        "t": "pending", "pane": pane, "question": "Claude has written up a plan", "header": "Plan",
        "multi": false, "context": format!("# Plan\n\n{}", "a step\n".repeat(2000)),
        "id": "screen-plan-1", "kind": "plan", "source": "screen",
        "options": [
            { "key": "1", "label": "Yes, and BYPASS PERMISSIONS" },
            { "key": "3", "label": "Tell Claude what to change", "text": true },
        ],
    });
    peer.say(plan.clone()).await;
    let drawn = until(&mut client, "pending", 10).await;
    for field in ["question", "context", "id", "kind", "source", "options", "header"] {
        assert_eq!(drawn[field], plan[field], "{field}");
    }

    for sent in [
        json!({ "t": "answer", "pane": pane, "key": "3", "id": "screen-plan-1", "text": "use tabs" }),
        json!({ "t": "convo.set", "pane": pane, "control": "mode", "value": "plan" }),
    ] {
        send(&mut client, sent.clone()).await;
        let asked = peer.next_but_ping().await;
        for (field, want) in sent.as_object().unwrap() {
            assert_eq!(&asked[field], want, "{asked}");
        }
    }

    hub.stop();
}

/// A message to a worker of a relayed pane reaches the pane's own node whole, under the id the
/// client knows it by.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_worker_is_relayed_to_the_panes_own_node() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JWORK", "agentic").await;
    let pane = "01JWORK/w1:p1";
    peer.advertise(&[("01JWORK", "agentic")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    let say = json!({ "t": "convo.say", "pane": pane, "sub": "s1.s1", "text": "use tabs", "id": "w1" });
    send(&mut client, say.clone()).await;
    assert_eq!(peer.next_but_ping().await, say);

    hub.stop();
}

/// The same revocation from the other end of the herd: an operator with a phone rather than a
/// shell, spending a device token on the hub's own API. This one must not wait for a keepalive at
/// all — the handler ends the link itself — so the test is armed just after a tick, where a hub
/// that only marked the row would have four more seconds of serving a node it was told to cut off.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_revoked_by_a_client_of_the_hub_is_cut_off_without_waiting_for_a_keepalive() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JCUTOFF", "laptop").await;
    peer.advertise(&[("01JCUTOFF", "laptop")], &["01JCUTOFF/w1:p1"])
        .await;
    mesh_settles(&hub, 10, |peers| !peers.links().is_empty()).await;

    let token = hub.token().await;
    peer.after_a_keepalive().await;
    let answer = post_as(
        &format!("{}/api/mesh/01JCUTOFF/revoke", hub.origin),
        &json!({}),
        Some(&token),
    )
    .await;
    assert_eq!(answer["revoked"], "01JCUTOFF", "{answer}");
    assert!(
        peer.hung_up(2).await,
        "the row was marked and the socket left open, which is a revoked node still typing",
    );

    mesh_settles(&hub, 10, |peers| peers.links().is_empty()).await;
    herd_becomes(&hub.node, 15, |herd| {
        herd.nodes.iter().any(|n| n.id == "01JCUTOFF" && !n.online)
    })
    .await;
    let detail = offline_detail(&hub.node, "01JCUTOFF");
    assert!(detail.contains("revoked"), "the herd says {detail:?}");

    hub.stop();
}

/// `kampr mesh revoke` from a shell writes SQLite in its own process and tells the hub nothing. The
/// store's watch is what cuts the link, so it goes within a second or two rather than waiting out
/// a re-read: armed just after a keepalive, the next one is five seconds away.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_revoked_from_a_shell_is_cut_off_as_soon_as_the_store_is_written() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JSHELL", "laptop").await;
    peer.advertise(&[("01JSHELL", "laptop")], &["01JSHELL/w1:p1"])
        .await;
    mesh_settles(&hub, 10, |peers| !peers.links().is_empty()).await;

    peer.after_a_keepalive().await;
    revoke_elsewhere(&hub_home, "01JSHELL").await;
    assert!(
        peer.hung_up(2).await,
        "a revocation written by another process waited for the hub to come round to it",
    );
    mesh_settles(&hub, 10, |peers| peers.links().is_empty()).await;
    herd_becomes(&hub.node, 15, |herd| {
        herd.nodes.iter().any(|n| n.id == "01JSHELL" && !n.online)
    })
    .await;
    let detail = offline_detail(&hub.node, "01JSHELL");
    assert!(detail.contains("revoked"), "the herd says {detail:?}");

    hub.stop();
}

/// Watches one relayed pane and waits until the hub has served its first grid, so what follows is
/// measured against a pane the hub actually holds a shadow of.
async fn watch_relayed(client: &mut Socket, peer: &mut Scripted, pane: &str) {
    send(client, json!({ "t": "watch", "pane": pane, "scrollback": true })).await;
    let asked = peer.next_but_ping().await;
    assert_eq!(asked["t"], "watch", "{asked}");
    assert_eq!(asked["pane"], pane, "{asked}");
    peer.say(json!({
        "t": "grid.reset", "pane": pane, "cols": 8, "rows": 2,
        "rows_data": [{ "row": 0, "runs": [{ "s": 0, "x": "hello" }] }],
        "cursor": { "col": 0, "row": 0, "visible": true }, "links": [],
    }))
    .await;
    until(client, "grid.reset", 10).await;
}

/// **A hub lets go of the lease it replaced, and names it.**
///
/// Every re-claim of a pane a browser is already holding — a window dragged, a banner closing —
/// replaces the hub's lease for that pane, and dropping one sends a release down the link. ADR 0013
/// point 2 says that release "lands on nothing rather than taking the newer viewer's hold down with
/// it", and the only thing that can make that true is the token: a release that named nothing, or
/// named the lease that *replaced* the one it is about, lets go of the hold the re-claim has just
/// taken. That is what the operator saw on 0.1.80 — the pane back at its own geometry thirty
/// milliseconds after being claimed, and a client that went on believing it held it.
///
/// The peer's half of the same rule is
/// `a_release_naming_a_superseded_lease_leaves_the_hold_that_replaced_it_standing`.
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_that_reclaims_a_pane_releases_the_lease_it_displaced_and_not_the_new_one() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JLEASE", "laptop").await;
    let pane = "01JLEASE/w1:p1";
    peer.advertise(&[("01JLEASE", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;

    let first = claim_through(&mut client, &mut peer, pane, 120, 40, 7).await;
    assert_eq!(
        first["lease"],
        json!(7),
        "the hub kept the peer's lease off the ack: {first}"
    );

    // The banner closes: the same view, four rows taller, on the pane it is already holding.
    let second = claim_through(&mut client, &mut peer, pane, 120, 44, 8).await;
    assert_eq!(second["lease"], json!(8), "{second}");

    let released = peer.next_but_ping().await;
    assert_eq!(released["t"], "manage", "{released}");
    assert_eq!(released["mode"], "release", "{released}");
    assert_eq!(
        released["lease"],
        json!(7),
        "a hub let go of the lease that replaced the one it was dropping, which is the hold the \
         operator is looking through: {released}",
    );

    hub.stop();
}

/// A peer says when a hold it gave one of this hub's viewers was taken, naming the lease. The hub
/// tells the viewer whose lease it was and only for that lease, and that viewer's release on the
/// way out reaches the peer only as a release of the lost lease: without one it would let go of
/// whatever hold stands, which is the one that took the pane.
#[tokio::test(flavor = "multi_thread")]
async fn a_hold_a_peer_took_from_a_viewer_reaches_that_viewer_and_its_release_names_the_lost_lease() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JLOST", "laptop").await;
    let pane = "01JLOST/w1:p1";
    peer.advertise(&[("01JLOST", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    watch_relayed(&mut client, &mut peer, pane).await;
    claim_through(&mut client, &mut peer, pane, 120, 40, 7).await;

    peer.say(json!({ "t": "hold.lost", "pane": pane, "lease": 6 }))
        .await;
    peer.say(json!({ "t": "hold.lost", "pane": pane, "lease": 7 }))
        .await;
    let lost = until(&mut client, "hold.lost", 10).await;
    assert_eq!(
        (&lost["pane"], &lost["lease"]),
        (&json!(pane), &json!(7)),
        "{lost}"
    );

    send(
        &mut client,
        json!({ "t": "manage", "op": "pane.size", "at": pane, "mode": "release" }),
    )
    .await;
    let released = until(&mut client, "managed", 10).await;
    assert_eq!(released["ok"], json!(true), "{released}");
    send(&mut client, json!({ "t": "input", "pane": pane, "text": "x" })).await;
    loop {
        let next = peer.next_but_ping().await;
        if next["t"] == "input" {
            break;
        }
        assert_eq!(
            next["lease"],
            json!(7),
            "a release reached the peer naming no lease, which lets go of the hold that took the \
             pane: {next}",
        );
    }

    hub.stop();
}

/// One `match` claim through the hub, answered by the scripted peer with `lease`, and the ack the
/// client is handed back.
async fn claim_through(
    client: &mut Socket,
    peer: &mut Scripted,
    pane: &str,
    cols: u16,
    rows: u16,
    lease: u64,
) -> Value {
    send(
        client,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": cols, "rows": rows, "mode": "match" }),
    )
    .await;
    let asked = peer.next_but_ping().await;
    assert_eq!(asked["op"], "pane.size", "{asked}");
    assert_eq!(asked["mode"], "match", "{asked}");
    peer.say(json!({
        "t": "managed", "rid": asked["rid"], "op": "pane.size", "ok": true,
        "pane_id": pane.split_once('/').unwrap().1, "cols": cols, "rows": rows,
        "held": true, "matched": true, "lease": lease,
    }))
    .await;
    until(client, "managed", 10).await
}

/// The mesh twin of #252, and a *scheduler race* rather than a certainty: `JoinHandle::abort` is
/// not synchronous, so the aborted pump still holds the pane when its replacement watches — and
/// tokio's LIFO slot normally polls that replacement first. One pane therefore survives a resync.
/// Two or more do not: `resync` spawns a pump per pane, so the second spawn evicts the first from
/// that slot, the aborted pump is reaped first, and the pane it was the last watcher of goes with
/// it — the hub's shadow, the stitched history, and one `unwatch`+`watch` across the WAN each.
#[tokio::test(flavor = "multi_thread")]
async fn resyncing_several_peer_panes_asks_the_peer_for_none_of_them_again() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JHOLD", "laptop").await;
    let panes = ["01JHOLD/w1:p1", "01JHOLD/w1:p2", "01JHOLD/w1:p3"];
    peer.advertise(&[("01JHOLD", "laptop")], &panes).await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JHOLD/w1:p3")
    })
    .await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    for pane in panes {
        watch_relayed(&mut client, &mut peer, pane).await;
    }

    send(&mut client, json!({ "t": "resync" })).await;
    // `input` is a fence: it is the next request the hub has any reason to make, so a re-watch
    // that the resync sent would arrive ahead of it.
    send(
        &mut client,
        json!({ "t": "input", "pane": panes[0], "text": "ls\r" }),
    )
    .await;
    let asked = peer.next_but_ping().await;
    assert_eq!(
        asked["t"], "input",
        "a resync re-crossed the WAN for a relayed pane the hub already held: {asked}",
    );

    // And the client was re-served out of the hub's shadow, with no round trip at all.
    for _ in panes {
        until(&mut client, "grid.reset", 10).await;
    }

    hub.stop();
}

/// The other half of holding a relayed pane across a handover: a hold that never releases is a hub
/// that keeps a shadow and a stitched history for every pane it has ever shown, and a peer that
/// keeps streaming panes nobody is looking at. A pane whose viewers have genuinely gone must still
/// be unwatched upstream — including one that has been through a handover.
#[tokio::test(flavor = "multi_thread")]
async fn relayed_panes_the_last_client_unwatches_are_still_unwatched_upstream() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JFREE", "laptop").await;
    let panes = ["01JFREE/w1:p1", "01JFREE/w1:p2"];
    peer.advertise(&[("01JFREE", "laptop")], &panes).await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == "01JFREE/w1:p2")
    })
    .await;

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    for pane in panes {
        watch_relayed(&mut client, &mut peer, pane).await;
    }
    send(&mut client, json!({ "t": "resync" })).await;
    for _ in panes {
        until(&mut client, "grid.reset", 10).await;
    }

    for pane in panes {
        send(&mut client, json!({ "t": "unwatch", "pane": pane })).await;
    }

    let mut released = Vec::new();
    while released.len() < panes.len() {
        let asked = peer.next_but_ping().await;
        if asked["t"] == "unwatch" {
            released.push(asked["pane"].as_str().unwrap_or_default().to_string());
        }
    }
    released.sort();
    assert_eq!(
        released, panes,
        "a relayed pane nobody is watching was left streaming across the WAN",
    );

    hub.stop();
}

/// A whole `GET`: the status, the headers as they came, and the bytes underneath them. A relayed
/// attachment is served with a `Content-Type` this hub decided and a body it never held at once,
/// so all three are the answer rather than only the first.
struct Got {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

async fn get(url: &str, token: &str) -> Got {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.trim_start_matches("http://");
    let (authority, path) = rest.split_once('/').expect("a path");
    let (host, port) = authority.split_once(':').expect("a port");
    let request = format!(
        "GET /{path} HTTP/1.1\r\nHost: {authority}\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    );
    let mut stream = TcpStream::connect((host, port.parse::<u16>().unwrap()))
        .await
        .expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a header block");
    let headers = String::from_utf8_lossy(&response[..split]).to_string();
    let status = headers
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("a status line");
    Got {
        status,
        body: response[split + 4..].to_vec(),
        headers,
    }
}

async fn get_status(url: &str, token: &str) -> u16 {
    get(url, token).await.status
}

/// A hub serves a relayed attachment by asking the peer for it, so the promise it relays is only
/// as good as the peer at the other end of that ask. **This peer never said it answers
/// `att.fetch`** — the shape of every build from before that verb existed — so the id has nothing
/// behind it here and comes back as the one 404 every refusal wears, which would reach the
/// operator as "the node no longer has this attachment" on a picture that is perfectly intact one
/// hop away. A client handed an `att` renders a button for it, so relaying one here is offering a
/// control that cannot work. Both halves are measured: the 404 first, so the promise is known to
/// be unkeepable, then the absence of the promise.
#[tokio::test(flavor = "multi_thread")]
async fn a_relayed_pane_promises_no_attachment_this_hub_could_not_serve() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JATTACH", "laptop").await;
    let pane = "01JATTACH/w1:p1";
    peer.advertise(&[("01JATTACH", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

    let id = kampr_journal::attach::Locator {
        agent: "claude".into(),
        path: "projects/-home-u-demo/session.jsonl".into(),
        offset: 0,
        index: 0,
        bytes: 68,
    }
    .encode();

    let token = hub.token().await;
    assert_eq!(
        get_status(&format!("{}/api/attachment/{pane}/{id}", hub.origin), &token).await,
        404,
        "this hub can serve a peer's attachment after all, and the promise below is keepable",
    );
    assert!(
        !hub.node.peers.can_serve_attachments(pane),
        "a peer that has never claimed the verb was taken at a word it did not give",
    );

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    send(
        &mut client,
        json!({ "t": "watch", "pane": pane, "scrollback": true, "conversation": true }),
    )
    .await;
    let asked = peer.next_but_ping().await;
    assert_eq!(asked["t"], "watch", "{asked}");

    peer.say(json!({
        "t": "convo.turn", "pane": pane, "turns": [{
            "id": "549c13ed-c2b4-4013-b072-f26304a5bb6c",
            "role": "user",
            "blocks": [
                { "b": "md", "text": "look" },
                { "b": "md", "text": "[image · png]",
                  "att": { "id": id, "kind": "image", "mime": "image/png", "bytes": 68 } }
            ]
        }]
    }))
    .await;

    let relayed = until(&mut client, "convo.turn", 10).await;
    let blocks = relayed["turns"][0]["blocks"].as_array().expect("blocks");
    assert_eq!(blocks[1]["text"], "[image · png]", "{relayed}");
    assert!(
        blocks[1].get("att").is_none(),
        "the hub relayed a button for bytes it answers 404 for: {relayed}",
    );

    // The paged answer is a different `t` off the same relay, and it is the one an operator
    // scrolling back through yesterday's screenshots lands on.
    peer.say(json!({
        "t": "convo", "pane": pane, "more": false, "turns": [{
            "id": "6f1b0f77-3c21-4a5e-9d0c-3b6b1f7c2ea1",
            "role": "user",
            "blocks": [
                { "b": "md", "text": "[image · png]",
                  "att": { "id": id, "kind": "image", "mime": "image/png", "bytes": 68 } }
            ]
        }]
    }))
    .await;
    let paged = until(&mut client, "convo", 10).await;
    assert!(
        paged["turns"][0]["blocks"][0].get("att").is_none(),
        "a relayed page carried the promise the live turn did not: {paged}",
    );

    hub.stop();
}

/// The other half of the promise: a peer that **does** answer `att.fetch` keeps its `att`, and the
/// hub serves the bytes behind it.
///
/// The hub has no inbound path to the peer (ADR 0007), so it cannot fetch over HTTP: it asks on
/// the link the peer dialled and streams what comes back, a chunk at a time. What is measured here
/// is the whole hop — the promise surviving the relay, the ask crossing the link, and a body that
/// is byte for byte what the peer sent under a `Content-Type` **this hub** decided.
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_serves_the_attachment_its_peer_promised_it_could() {
    use base64::Engine;

    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JSERVE", "laptop").await;
    let pane = "01JSERVE/w1:p1";
    peer.say(json!({ "t": "hello", "node_id": "01JSERVE", "caps": { "attachments": true } }))
        .await;
    peer.advertise(&[("01JSERVE", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == pane) && peers.can_serve_attachments(pane)
    })
    .await;

    let id = kampr_journal::attach::Locator {
        agent: "claude".into(),
        path: "projects/-home-u-demo/session.jsonl".into(),
        offset: 0,
        index: 0,
        bytes: 68,
    }
    .encode();

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    send(
        &mut client,
        json!({ "t": "watch", "pane": pane, "scrollback": true, "conversation": true }),
    )
    .await;
    assert_eq!(peer.next_but_ping().await["t"], "watch");
    peer.say(json!({
        "t": "convo.turn", "pane": pane, "turns": [{
            "id": "549c13ed-c2b4-4013-b072-f26304a5bb6c",
            "role": "user",
            "blocks": [
                { "b": "md", "text": "[image · png]",
                  "att": { "id": id, "kind": "image", "mime": "image/png", "bytes": 68 } }
            ]
        }]
    }))
    .await;
    let relayed = until(&mut client, "convo.turn", 10).await;
    assert_eq!(
        relayed["turns"][0]["blocks"][0]["att"]["id"], id,
        "the hub dropped a promise it can keep: {relayed}",
    );

    // A PNG the peer will hand over in one chunk, and the sniffing path's only honest input.
    let png = b"\x89PNG\r\n\x1a\n and then some bytes".to_vec();
    let token = hub.token().await;
    let asked = {
        let url = format!("{}/api/attachment/{pane}/{id}", hub.origin);
        tokio::spawn(async move { get(&url, &token).await })
    };

    let fetch = peer.next_but_ping().await;
    assert_eq!(fetch["t"], "att.fetch", "{fetch}");
    assert_eq!(fetch["pane"], pane);
    assert_eq!(fetch["id"], id);
    let rid = fetch["rid"].as_u64().expect("an rid");
    peer.say(json!({
        "t": "att.open", "rid": rid, "bytes": png.len(), "kind": "image", "mime": "image/png"
    }))
    .await;
    peer.say(json!({
        "t": "att.chunk", "rid": rid, "seq": 0,
        "b64": base64::engine::general_purpose::STANDARD.encode(&png)
    }))
    .await;
    peer.say(json!({ "t": "att.end", "rid": rid })).await;

    let got = asked.await.expect("the request task");
    assert_eq!(got.status, 200, "{}", got.headers);
    assert_eq!(got.body, png, "the hub served different bytes: {}", got.headers);
    assert!(
        got.headers
            .to_ascii_lowercase()
            .contains("content-type: image/png"),
        "{}",
        got.headers,
    );
    hub.stop();
}

/// A peer that refuses is the same 404 a stale id gets from this hub's own transcripts. It has to
/// be: the peer already answers every refusal but the ceiling identically, and a hub that turned
/// one of them into a different status would put back the distinction that was removed there.
#[tokio::test(flavor = "multi_thread")]
async fn an_attachment_a_peer_refuses_is_the_hubs_own_one_refusal() {
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JREFUSE", "laptop").await;
    let pane = "01JREFUSE/w1:p1";
    peer.say(json!({ "t": "hello", "node_id": "01JREFUSE", "caps": { "attachments": true } }))
        .await;
    peer.advertise(&[("01JREFUSE", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.can_serve_attachments(pane)).await;

    let token = hub.token().await;
    let refused = {
        let url = format!("{}/api/attachment/{pane}/an-id", hub.origin);
        let token = token.clone();
        tokio::spawn(async move { get(&url, &token).await })
    };
    let rid = peer.next_but_ping().await["rid"].as_u64().expect("an rid");
    peer.say(json!({ "t": "att.error", "rid": rid, "code": "not_found" }))
        .await;
    let refused = refused.await.expect("the request task");

    // The hub's own answer for an id that resolves to nothing here, asked of its own node id.
    let local = format!("{}/w1:p1", hub.node.node_id());
    let locally = get(&format!("{}/api/attachment/{local}/an-id", hub.origin), &token).await;
    assert_eq!(refused.status, 404);
    assert_eq!(
        refused.body, locally.body,
        "a relayed refusal is distinguishable from a local one",
    );
    hub.stop();
}

/// The operator, on a reply that sent eight screenshots: *"The node no longer has this attachment"*
/// on a different one of them every time they came back to the pane. The peer chunks at most
/// [`kampr_mesh::ATT_TRANSFERS`] towards a hub at once and refuses the next as `busy`, and a
/// client opening a gallery asks for all eight together — so the hub has to queue them rather
/// than pass the refusal on as the 404 a deleted file gets.
#[tokio::test(flavor = "multi_thread")]
async fn a_gallery_fetched_all_at_once_through_a_hub_arrives_whole() {
    use base64::Engine;

    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JGALLERY", "laptop").await;
    let pane = "01JGALLERY/w1:p1";
    peer.say(json!({ "t": "hello", "node_id": "01JGALLERY", "caps": { "attachments": true } }))
        .await;
    peer.advertise(&[("01JGALLERY", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.can_serve_attachments(pane)).await;

    let token = hub.token().await;
    let asked: Vec<_> = (0..8)
        .map(|n| {
            let url = format!("{}/api/attachment/{pane}/shot-{n}", hub.origin);
            let token = token.clone();
            tokio::spawn(async move { get(&url, &token).await })
        })
        .collect();

    // The real peer's rule: a transfer is outstanding until it has been sent, and one past the
    // limit is refused. Sending waits until the hub has gone quiet, so every ask that was going to
    // arrive together has.
    let png = b"\x89PNG\r\n\x1a\n a screenshot".to_vec();
    let mut outstanding = Vec::new();
    let mut served = 0;
    while served < 8 {
        match peer.next_within(Duration::from_millis(300)).await {
            Some(fetch) if fetch["t"] == "att.fetch" => {
                let rid = fetch["rid"].as_u64().expect("an rid");
                if outstanding.len() >= kampr_mesh::ATT_TRANSFERS {
                    peer.say(json!({ "t": "att.error", "rid": rid, "code": "busy" }))
                        .await;
                    served += 1;
                } else {
                    outstanding.push(rid);
                }
            }
            Some(_) => {}
            None if outstanding.is_empty() => break,
            None => {
                for rid in outstanding.drain(..) {
                    peer.say(json!({
                        "t": "att.open", "rid": rid, "bytes": png.len(), "kind": "image", "mime": "image/png"
                    }))
                    .await;
                    peer.say(json!({
                        "t": "att.chunk", "rid": rid, "seq": 0,
                        "b64": base64::engine::general_purpose::STANDARD.encode(&png)
                    }))
                    .await;
                    peer.say(json!({ "t": "att.end", "rid": rid })).await;
                    served += 1;
                }
            }
        }
    }

    let mut statuses = Vec::new();
    for request in asked {
        statuses.push(request.await.expect("the request task").status);
    }
    assert_eq!(
        statuses,
        vec![200; 8],
        "the hub passed the peer's busy on as a missing file"
    );
    hub.stop();
}

/// The hub asks for a chunk only once it has handed the last one downstream, so what it holds is
/// the window and never the record. A peer that runs past the window is one this hub stops reading
/// from — which is the thing that makes "the hub does not buffer an attachment" true rather than
/// merely intended.
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_pulls_a_peers_attachment_a_chunk_at_a_time() {
    use base64::Engine;

    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JCHUNK", "laptop").await;
    let pane = "01JCHUNK/w1:p1";
    peer.say(json!({ "t": "hello", "node_id": "01JCHUNK", "caps": { "attachments": true } }))
        .await;
    peer.advertise(&[("01JCHUNK", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.can_serve_attachments(pane)).await;

    let chunks: Vec<Vec<u8>> = (0..6u8).map(|n| vec![n; 4096]).collect();
    let total: usize = chunks.iter().map(Vec::len).sum();
    let token = hub.token().await;
    let asked = {
        let url = format!("{}/api/attachment/{pane}/an-id", hub.origin);
        tokio::spawn(async move { get(&url, &token).await })
    };

    let rid = peer.next_but_ping().await["rid"].as_u64().expect("an rid");
    peer.say(json!({ "t": "att.open", "rid": rid, "bytes": total, "kind": "image", "mime": "image/png" }))
        .await;
    for (seq, chunk) in chunks.iter().enumerate() {
        peer.say(json!({
            "t": "att.chunk", "rid": rid, "seq": seq,
            "b64": base64::engine::general_purpose::STANDARD.encode(chunk)
        }))
        .await;
        let granted = peer.next_but_ping().await;
        assert_eq!(
            granted,
            json!({ "t": "att.more", "rid": rid, "n": 1 }),
            "chunk {seq} was taken without one being granted back, so the window only shrinks",
        );
    }
    peer.say(json!({ "t": "att.end", "rid": rid })).await;

    let got = asked.await.expect("the request task");
    assert_eq!(got.status, 200, "{}", got.headers);
    assert_eq!(got.body, chunks.concat());
    hub.stop();
}

/// A peer's recorded media type is a string an agent wrote into a file on *another machine*, and
/// the hub serves the answer from its own origin. Echoing it would put a document out of the
/// origin the bundle's CSP is written for — the same trap the local route's allowlist exists for,
/// one hop further away, and the allowlist has to be applied at the hop that serves the bytes.
#[tokio::test(flavor = "multi_thread")]
async fn a_peers_media_type_is_run_through_this_hubs_own_allowlist() {
    use base64::Engine;

    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JMIME", "laptop").await;
    let pane = "01JMIME/w1:p1";
    peer.say(json!({ "t": "hello", "node_id": "01JMIME", "caps": { "attachments": true } }))
        .await;
    peer.advertise(&[("01JMIME", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| peers.can_serve_attachments(pane)).await;

    let token = hub.token().await;
    let asked = {
        let url = format!("{}/api/attachment/{pane}/an-id", hub.origin);
        tokio::spawn(async move { get(&url, &token).await })
    };
    let rid = peer.next_but_ping().await["rid"].as_u64().expect("an rid");
    let page = b"<script>alert(1)</script>".to_vec();
    peer.say(json!({
        "t": "att.open", "rid": rid, "bytes": page.len(),
        "kind": "image", "mime": "text/html", "name": "../../evil.html"
    }))
    .await;
    peer.say(json!({
        "t": "att.chunk", "rid": rid, "seq": 0,
        "b64": base64::engine::general_purpose::STANDARD.encode(&page)
    }))
    .await;
    peer.say(json!({ "t": "att.end", "rid": rid })).await;

    let got = asked.await.expect("the request task");
    let headers = got.headers.to_ascii_lowercase();
    assert_eq!(got.status, 200, "{}", got.headers);
    assert!(
        headers.contains("content-type: application/octet-stream"),
        "the hub served a peer's `text/html` from its own origin: {}",
        got.headers,
    );
    assert!(
        headers.contains(r#"content-disposition: attachment; filename="evil.html""#),
        "a peer's filename reached a header with its separators intact: {}",
        got.headers,
    );
    hub.stop();
}

/// The proxy hop with a **file** id on it. Everything downstream of the id form is supposed to be
/// unchanged, and this is that claim measured rather than assumed: the hub forwards the id it was
/// given, over the same link, and serves back what the peer answers with.
///
/// The gate is the hub's, because it is the hub that authenticated the browser. A read-only device
/// must not reach the link at all — a `403` and no `att.fetch` on the wire.
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_carries_a_file_id_to_its_peer_only_for_a_device_that_may_type() {
    use base64::Engine;

    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JPATH", "laptop").await;
    let pane = "01JPATH/w1:p1";
    peer.say(json!({ "t": "hello", "node_id": "01JPATH", "caps": { "attachments": true } }))
        .await;
    peer.advertise(&[("01JPATH", "laptop")], &[pane]).await;
    mesh_settles(&hub, 10, |peers| {
        peers.herd().panes.iter().any(|p| p.id == pane) && peers.can_serve_attachments(pane)
    })
    .await;

    let id = kampr_journal::FileRef::new("/var/lib/kampr/plot.png").encode();

    let readonly = hub.token_for(Role::Readonly).await;
    let refused = get(&format!("{}/api/attachment/{pane}/{id}", hub.origin), &readonly).await;
    assert_eq!(
        refused.status, 403,
        "a read-only device reached the link: {}",
        refused.headers
    );

    let png = b"\x89PNG\r\n\x1a\n and then some bytes".to_vec();
    let token = hub.token().await;
    let asked = {
        let url = format!("{}/api/attachment/{pane}/{id}", hub.origin);
        tokio::spawn(async move { get(&url, &token).await })
    };

    let fetch = peer.next_but_ping().await;
    assert_eq!(fetch["t"], "att.fetch", "{fetch}");
    assert_eq!(
        fetch["id"], id,
        "the hub rewrote the id on the way across: {fetch}"
    );
    let rid = fetch["rid"].as_u64().expect("an rid");
    peer.say(json!({
        "t": "att.open", "rid": rid, "bytes": png.len(), "kind": "image", "mime": "image/png",
        "name": "plot.png"
    }))
    .await;
    peer.say(json!({
        "t": "att.chunk", "rid": rid, "seq": 0,
        "b64": base64::engine::general_purpose::STANDARD.encode(&png)
    }))
    .await;
    peer.say(json!({ "t": "att.end", "rid": rid })).await;

    let got = asked.await.expect("the request task");
    assert_eq!(got.status, 200, "{}", got.headers);
    assert_eq!(got.body, png, "the hub served different bytes");
    assert!(
        got.headers
            .to_ascii_lowercase()
            .contains("content-type: image/png"),
        "{}",
        got.headers,
    );
    hub.stop();
}

/// A paste is written by the peer that owns the pane, and its answer is the only thing that tells
/// the composer the path, or that a file it put in the pane landed, so the hub has to carry both
/// the ask and the answer, quiet or typed. This peer takes only the single frame, which is what a
/// paste that reached the hub in chunks leaves it as.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_crosses_to_the_peer_and_its_answer_comes_back() {
    for (typed, chunked) in [(false, false), (true, false), (false, true), (true, true)] {
        let hub_home = Home::new();
        let hub = Running::hub(&hub_home, "front").await;
        let peer_home = Home::new();
        let mut peer = Scripted::join(&hub, &peer_home, "01JPASTE", "laptop").await;
        let pane = "01JPASTE/w1:p1";
        peer.advertise(&[("01JPASTE", "laptop")], &[pane]).await;
        mesh_settles(&hub, 10, |peers| peers.herd().panes.iter().any(|p| p.id == pane)).await;

        let mut client = hub.connect().await;
        until(&mut client, "hello", 10).await;
        watch_relayed(&mut client, &mut peer, pane).await;
        match chunked {
            false => {
                send(
                    &mut client,
                    json!({ "t": "paste", "pane": pane, "b64": "dA==", "name": "a", "typed": typed, "id": "c1" }),
                )
                .await;
            }
            true => {
                send(
                    &mut client,
                    json!({
                        "t": "paste.open", "rid": 1, "pane": pane, "size": 4, "name": "a", "typed": typed,
                        "id": "c1",
                    }),
                )
                .await;
                until(&mut client, "paste.more", 10).await;
                send(
                    &mut client,
                    json!({ "t": "input", "pane": pane, "text": "after", "typed": true }),
                )
                .await;
                send(
                    &mut client,
                    json!({ "t": "paste.chunk", "rid": 1, "b64": "dA==" }),
                )
                .await;
                if !typed {
                    assert_eq!(peer.next_but_ping().await["t"], "input");
                }
            }
        }

        let asked = peer.next_but_ping().await;
        assert_eq!(asked["t"], "paste", "{asked}");
        assert_eq!(
            asked.get("typed").cloned().unwrap_or(json!(true)),
            json!(typed),
            "the hub changed whether to type: {asked}"
        );
        assert_eq!(asked["id"], "c1", "{asked}");
        if typed && chunked {
            let after = peer.next_but_ping().await;
            assert_eq!(
                after["text"], "after",
                "what was typed after it went first: {after}"
            );
        }
        peer.say(json!({
            "t": "pasted", "pane": pane, "id": "c1", "path": "/peer/pastes/a-1.txt",
            "text": "/peer/pastes/a-1.txt ",
        }))
        .await;

        let answer = until(&mut client, "pasted", 10).await;
        assert_eq!(answer["pane"], pane, "{answer}");
        assert_eq!(answer["id"], "c1", "{answer}");
        assert_eq!(answer["text"], "/peer/pastes/a-1.txt ", "{answer}");
        hub.stop();
    }
}

/// The network, as a thing that can be taken away without telling anybody.
///
/// A cut here is not a close: both kernels keep an open socket, nothing is delivered in either
/// direction, and no `FIN` or `RST` ever arrives — which is the state a laptop's link is in after
/// its network is disabled and re-enabled, and the one nothing above the transport can see.
/// Connections made after the cut are forwarded normally, so what the peer does about it shows up
/// as a second dial.
struct Gate {
    origin: String,
    dials: Arc<AtomicUsize>,
    cut_before: Arc<AtomicUsize>,
}

impl Gate {
    async fn in_front_of(origin: &str) -> Self {
        let target = origin
            .strip_prefix("http://")
            .expect("an http origin")
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let dials = Arc::new(AtomicUsize::new(0));
        let cut_before = Arc::new(AtomicUsize::new(0));
        tokio::spawn({
            let (dials, cut_before) = (dials.clone(), cut_before.clone());
            async move {
                loop {
                    let Ok((client, _)) = listener.accept().await else {
                        return;
                    };
                    let n = dials.fetch_add(1, Ordering::SeqCst);
                    let Ok(server) = tokio::net::TcpStream::connect(&target).await else {
                        continue;
                    };
                    let (client_read, client_write) = client.into_split();
                    let (server_read, server_write) = server.into_split();
                    tokio::spawn(relay(client_read, server_write, n, cut_before.clone()));
                    tokio::spawn(relay(server_read, client_write, n, cut_before.clone()));
                }
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{port}"),
            dials,
            cut_before,
        }
    }

    /// Every connection made so far stops delivering, in both directions, for ever.
    fn cut(&self) {
        self.cut_before
            .store(self.dials.load(Ordering::SeqCst), Ordering::SeqCst);
    }

    fn dials(&self) -> usize {
        self.dials.load(Ordering::SeqCst)
    }
}

async fn relay(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    n: usize,
    cut_before: Arc<AtomicUsize>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        if n < cut_before.load(Ordering::SeqCst) {
            // Parking rather than returning is the whole point: both halves stay owned here, so
            // the socket stays open and neither end is ever told anything.
            std::future::pending::<()>().await;
        }
        let read = tokio::select! {
            read = from.read(&mut buf) => read,
            () = cut(n, &cut_before) => continue,
        };
        match read {
            Ok(0) | Err(_) => return,
            Ok(k) => {
                if to.write_all(&buf[..k]).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn cut(n: usize, cut_before: &Arc<AtomicUsize>) {
    while n >= cut_before.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The operator, on 0.1.65: *"this laptop is currently reporting as offline in kampr because it
/// was temporarily network disabled and never recovered"*, and, on what finally ended it: *"it
/// came back after I pinged the Claude conversation via remote control"*.
///
/// **A node that dials out had no liveness of its own.** Every other leg of this product has one:
/// the hub pings each peer and drops it after three unanswered (`keepalive`), the node pings every
/// client socket and drops it the same way (#284), and the phone pings the node and re-dials on
/// silence. The link a node *dials* was the one that did not — `serve_hub` handed the session
/// layer a transport with nowhere to record an answer, so the ping arm never ran at all and a hub
/// that had stopped delivering was indistinguishable from a hub with nothing to say. The hub
/// dropped the laptop fifteen seconds in and told every phone it was offline; the laptop went on
/// believing it was serving a hub for three hours, until a write finally failed on traffic the
/// operator caused by hand.
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_link_the_network_dropped_without_closing_is_noticed_and_dialled_again() {
    let hub_home = Home::new();
    let peer_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let gate = Gate::in_front_of(&hub.origin).await;

    let now = kampr_auth::now();
    let code = hub
        .node
        .auth
        .store()
        .mesh()
        .invite(now, now + 600)
        .await
        .expect("a join code");
    let peer_node_id = peer_home.settle("laptop");
    // Enrolled *through the gate*, so the URL the peer stores and re-dials is the one that can be
    // taken away.
    join(&peer_home, "laptop", &peer_node_id, &gate.origin, &code).await;
    let mut config = peer_home.config_for("laptop");
    // The interval this test's patience is a multiple of. A node ships with fifteen seconds and
    // three misses, which is the same property at a scale no test should wait for.
    config.limits.client_keepalive_secs = 1;
    config.save(&peer_home.config()).expect("the peer's config");

    let peer = Running::hub(&peer_home, "laptop").await;
    mesh_settles(&hub, 30, |peers| peers.links().len() == 1).await;
    let joined = gate.dials();

    gate.cut();

    // **The property, and nobody typed anything.** The link the peer is holding will never deliver
    // another byte and will never close either, so the only thing that can end it is the peer
    // asking whether it is still there.
    let noticed = tokio::time::timeout(Duration::from_secs(45), async {
        while gate.dials() <= joined {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        noticed.is_ok(),
        "the peer dialled {} times, the same as while the network was still delivering: it is \
         still serving a socket the hub cannot reach, and nothing but a write will ever tell it",
        gate.dials(),
    );

    // And it is one herd again on the other side, over the link it dialled rather than the dead
    // one: the hub is holding a link for this node and measuring a round trip over it, which it
    // can only do by asking and being answered. (`online` says nothing here — these two nodes
    // have no herdr behind them, and that is what it is about.)
    mesh_settles(&hub, 45, |peers| {
        peers
            .links()
            .first()
            .is_some_and(|link| link.node_id == peer_node_id && link.rtt_ms().is_some())
    })
    .await;

    peer.stop();
    hub.stop();
}

/// The operator, on a pane on another machine: *"i started claude on my phone on a new pane, opened
/// on wasm desktop - tried scrolling but it's scrolling back in bash history instead of claude
/// history"*.
///
/// A harness on the alternate screen takes herdr's ring with it, so the node drops the shell era
/// that ran before it (#244, and the era it stamps is what says so). A client watching at that
/// moment is told; a client that arrives **after** it is told nothing at all, because the hub
/// pushes a relayed pane's history only when it has rows to push — and a superseded ring has none.
/// What that leaves on a second screen is whatever it already held: the shell era, under a live
/// conversation, with `TerminalView` keeping the wheel for it because `historyRows` is not zero.
///
/// The mutation that must fail: push the initial document only when the hub holds rows, and the
/// joiner hears nothing about the era it is looking at.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_joining_a_relayed_pane_is_told_which_era_it_is_looking_at() {
    sessions!(hub_session, peer_session);
    let hub_home = Home::new();
    let peer_home = Home::new();
    let hub = Running::start(&hub_home, &hub_session, "front").await;

    let now = kampr_auth::now();
    let code = hub
        .node
        .auth
        .store()
        .mesh()
        .invite(now, now + 600)
        .await
        .expect("a join code");
    let peer_node_id = peer_home.settle("laptop");
    join(&peer_home, "laptop", &peer_node_id, &hub.origin, &code).await;
    let peer = Running::start(&peer_home, &peer_session, "laptop").await;

    let owned_by_peer = |id: &str| id == peer_node_id || id.starts_with(&format!("{peer_node_id}."));
    herd_becomes(&hub.node, 45, |herd| {
        herd.panes.iter().any(|p| owned_by_peer(&p.node_id))
    })
    .await;
    let pane = hub
        .node
        .herd()
        .panes
        .iter()
        .find(|p| owned_by_peer(&p.node_id))
        .expect("a pane on the peer")
        .id
        .clone();
    let local = pane.split_once('/').expect("a global id").1.to_string();

    // The first screen: a client watching while the pane is still a shell, which is what puts the
    // shell era into the hub's relayed history and onto that client.
    let mut first = hub.connect().await;
    until(&mut first, "hello", 10).await;
    send(
        &mut first,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut first, "grid.reset", 20).await;
    send(
        &mut first,
        json!({ "t": "input", "pane": pane, "text": "echo SHELL-ERA-MARKER; seq 1 200\n" }),
    )
    .await;
    let era_before = era_of(&mut first, &pane, 60, |d| d.marked)
        .await
        .expect("the shell era never landed");

    // The harness, as #244 measured one: a copy of bash under the agent's name, so herdr labels
    // the pane, and the alternate screen with no `3J`, so herdr keeps no ring behind it.
    let dir = tempfile::tempdir().expect("a dir");
    let binary = dir.path().join("claude");
    std::fs::copy(kampr_testkit::on_path("bash").expect("bash on PATH"), &binary).expect("a copy");
    peer_session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": format!("exec {}\n", binary.display()) }),
        )
        .await;
    // **The label is herdr's own and it is on herdr's clock** (#360, #405): the node drops the era
    // before a harness only for a pane herdr calls an agent, so the alternate screen has to wait
    // for the name — sent before it, the pane is a shell taking a screen and the ring stands.
    labelled(&peer_session, &local, 180).await;
    send(
        &mut first,
        json!({ "t": "input", "pane": pane, "text": "printf '\\033[?1049h'; printf 'THE HARNESS SCREEN\\n'\n" }),
    )
    .await;
    let superseded = era_of(&mut first, &pane, 90, |d| d.era != era_before)
        .await
        .expect("the peer never superseded the shell era");

    // The second screen, arriving after all of that — the phone started it, the desktop opened it.
    let mut second = hub.connect().await;
    until(&mut second, "hello", 10).await;
    send(
        &mut second,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut second, "grid.reset", 20).await;
    let told = era_of(&mut second, &pane, 20, |_| true).await;

    peer.stop();
    assert_eq!(
        told,
        Some(superseded),
        "a client joining a pane whose ring was superseded was never told which era it is looking \
         at, so anything it still holds stays on the surface and keeps the wheel",
    );
}

/// Waits until herdr itself calls this pane a `claude`, which is what makes its screen a harness's
/// rather than a shell's.
async fn labelled(session: &Session, pane: &str, seconds: u64) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut saw = Value::Null;
    while tokio::time::Instant::now() < deadline {
        saw = session.call("pane.get", json!({ "pane_id": pane })).await["pane"].clone();
        if saw["agent"] == "claude" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("herdr never labelled {pane} a claude; it last said {saw}");
}

/// The era of the first `scrollback` frame for `pane` that `want` accepts, or `None` if none
/// arrives in time.
async fn era_of(
    socket: &mut Socket,
    pane: &str,
    seconds: u64,
    want: impl Fn(&RelayedRing) -> bool,
) -> Option<u64> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let Some(m) = recv(socket, Duration::from_millis(500)).await else {
            continue;
        };
        if m["t"] != "scrollback" || m["pane"] != pane {
            continue;
        }
        let rows = m["rows"].as_array().cloned().unwrap_or_default();
        let ring = RelayedRing {
            era: m["era"].as_u64().unwrap_or_default(),
            marked: rows.iter().any(|r| {
                r["runs"]
                    .as_array()
                    .map(|runs| runs.iter().filter_map(|x| x["x"].as_str()).collect::<String>())
                    .unwrap_or_default()
                    .contains("SHELL-ERA-MARKER")
            }),
        };
        if want(&ring) {
            return Some(ring.era);
        }
    }
    None
}

struct RelayedRing {
    era: u64,
    marked: bool,
}

/// A hub with no herdr and a peer with no herdr but a native root, joined and serving.
struct NativeMesh {
    hub: Running,
    peer: Running,
    peer_node_id: String,
    _keepers: kampr_testkit::Keepers,
    _homes: (Home, Home, tempfile::TempDir),
}

impl NativeMesh {
    async fn start() -> Self {
        let hub_home = Home::new();
        let peer_home = Home::new();
        let root = tempfile::Builder::new()
            .prefix("kmn")
            .tempdir_in("/tmp")
            .expect("a native root");
        let keepers = kampr_testkit::Keepers::under(root.path());
        let hub = Running::hub(&hub_home, "front").await;
        let now = kampr_auth::now();
        let code = hub
            .node
            .auth
            .store()
            .mesh()
            .invite(now, now + 600)
            .await
            .expect("a join code");
        let peer_node_id = peer_home.settle("laptop");
        join(&peer_home, "laptop", &peer_node_id, &hub.origin, &code).await;
        let peer = Running::native(&peer_home, "laptop", root.path()).await;
        herd_becomes(&hub.node, 45, |herd| {
            herd.nodes.iter().any(|n| n.id == peer_node_id && n.is_serving())
        })
        .await;
        Self {
            hub,
            peer,
            peer_node_id,
            _keepers: keepers,
            _homes: (hub_home, peer_home, root),
        }
    }

    fn stop(self) {
        let Self { hub, peer, .. } = self;
        peer.stop();
        hub.stop();
    }
}

/// **A machine with no herdr is still a machine in the herd.** Its native sessions are made, watched,
/// typed into, sized and hung up through a hub that has no herdr either, and nothing on the way
/// calls the peer offline.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_with_no_herdr_serves_its_native_sessions_through_the_hub() {
    let mesh = NativeMesh::start().await;
    let (hub, peer_node_id) = (&mesh.hub, mesh.peer_node_id.clone());
    let entry = hub.node.herd().node(&peer_node_id).cloned().expect("the peer");
    assert_eq!(
        (entry.online, entry.reachable, entry.native),
        (false, Some(true), Some(true)),
        "{entry:?}"
    );

    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    until(&mut client, "herd", 10).await;
    send(
        &mut client,
        json!({ "t": "manage", "op": "native.create", "node": peer_node_id, "args": ["cat"] }),
    )
    .await;
    let ack = until(&mut client, "managed", 25).await;
    assert_eq!(ack["ok"], true, "{ack}");
    let pane = ack["id"].as_str().expect("a pane id").to_string();
    assert!(pane.starts_with(&format!("{peer_node_id}/n:")), "{pane}");
    herd_becomes(&hub.node, 30, |herd| {
        herd.pane(&pane)
            .is_some_and(|p| p.provider.as_deref() == Some("native"))
    })
    .await;

    send(&mut client, json!({ "t": "watch", "pane": pane })).await;
    let reset = until(&mut client, "grid.reset", 20).await;
    assert_eq!(reset["pane"], pane.as_str());
    let marker = format!("kampr-native-{}", std::process::id());
    send(
        &mut client,
        json!({ "t": "input", "pane": pane, "text": format!("{marker}\r") }),
    )
    .await;
    assert!(
        saw(&mut client, &marker, 25).await,
        "the peer's native session never echoed {marker} back through the hub"
    );

    send(
        &mut client,
        json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": 100, "rows": 30 }),
    )
    .await;
    let sized = until(&mut client, "managed", 25).await;
    assert_eq!(sized["ok"], true, "{sized}");
    herd_becomes(&hub.node, 30, |herd| {
        herd.pane(&pane)
            .is_some_and(|p| p.cols == Some(100) && p.rows == 30)
    })
    .await;

    assert!(
        hub.node
            .herd()
            .node(&peer_node_id)
            .is_some_and(|n| n.ops.iter().any(|op| op == "native.move")),
        "the hub does not say what its peer takes"
    );
    send(
        &mut client,
        json!({ "t": "manage", "op": "pane.split", "at": pane, "direction": "right" }),
    )
    .await;
    let beside = until(&mut client, "managed", 25).await["id"]
        .as_str()
        .expect("a split")
        .to_string();
    herd_becomes(&hub.node, 30, |herd| {
        herd.pane(&beside).is_some_and(|p| p.tile.is_some())
    })
    .await;
    for op in [
        json!({ "t": "manage", "op": "native.swap", "at": pane, "with": beside }),
        json!({ "t": "manage", "op": "native.move", "at": pane }),
        json!({ "t": "manage", "op": "pane.clear", "at": pane }),
        json!({ "t": "manage", "op": "native.close", "at": beside }),
    ] {
        send(&mut client, op.clone()).await;
        let ack = until(&mut client, "managed", 25).await;
        assert_eq!(ack["ok"], true, "{op}: {ack}");
    }
    herd_becomes(&hub.node, 30, |herd| {
        herd.pane(&pane).is_some_and(|p| p.tile.is_none())
    })
    .await;
    send(
        &mut client,
        json!({ "t": "manage", "op": "worktree.list", "node": peer_node_id,
                "cwd": env!("CARGO_MANIFEST_DIR") }),
    )
    .await;
    let trees = until(&mut client, "managed", 25).await;
    assert!(
        trees["worktrees"].as_array().is_some_and(|t| !t.is_empty()),
        "{trees}"
    );

    send(
        &mut client,
        json!({ "t": "manage", "op": "native.close", "at": pane }),
    )
    .await;
    let closed = until(&mut client, "managed", 25).await;
    assert_eq!(closed["ok"], true, "{closed}");
    herd_becomes(&hub.node, 30, |herd| herd.pane(&pane).is_none()).await;

    mesh.stop();
}

impl crate::live::Calls for Session {
    fn call(&self, method: &str, params: Value) -> impl std::future::Future<Output = Value> {
        Session::call(self, method, params)
    }
}

/// The operator's report, on the path it was reported from: a phone reaching the pane through the
/// hub. The agent is quit and run again with nothing written yet, and the client that comes back to
/// the pane is still holding the run before — so what reaches it through the hub has to say the
/// conversation is now empty, not leave it to the first prompt.
///
/// The mutation that must fail: drop the empty page the peer sends for a session with no
/// transcript, and this hangs.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_on_the_hub_is_told_a_restarted_agent_has_said_nothing_yet() {
    let peer_session = Session::start("rerun-peer").await;
    let hub_home = Home::new();
    let hub = Running::hub(&hub_home, "front").await;
    let now = kampr_auth::now();
    let code = hub
        .node
        .auth
        .store()
        .mesh()
        .invite(now, now + 600)
        .await
        .expect("a join code");

    let claude_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = crate::live::Harnessed::new(claude_home.path(), work.path());
    peer_session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;

    let peer_home = Home::new();
    let peer_node_id = peer_home.settle("laptop");
    join(&peer_home, "laptop", &peer_node_id, &hub.origin, &code).await;
    let journals = claude_home.path().display().to_string();
    let peer = Running::spawn_with(&peer_home, "laptop", peer_session.socket.clone(), true, |c| {
        c.journals.home = journals
    })
    .await;

    let cwd = fixture.cwd.clone();
    herd_becomes(&hub.node, 45, |herd| {
        herd.panes
            .iter()
            .any(|p| p.node_id.starts_with(&peer_node_id) && p.cwd.as_deref() == Some(&cwd))
    })
    .await;
    let pane = hub
        .node
        .herd()
        .panes
        .iter()
        .find(|p| p.node_id.starts_with(&peer_node_id) && p.cwd.as_deref() == Some(&cwd))
        .expect("the convo pane, listed by the hub")
        .id
        .clone();
    let local = pane.rsplit('/').next().unwrap().to_string();

    let first = fixture.start(&peer_session, &local).await;
    fixture.announce(first, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    peer_session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let watch = json!({ "t": "watch", "pane": pane, "scrollback": true, "conversation": true });
    let mut client = hub.connect().await;
    until(&mut client, "hello", 10).await;
    send(&mut client, watch.clone()).await;
    let opening = until(&mut client, "convo", 30).await;
    assert_eq!(
        opening["turns"][0]["blocks"][0]["text"], "FIRST SESSION",
        "{opening}"
    );
    send(&mut client, json!({ "t": "unwatch", "pane": pane })).await;

    fixture.stop(&peer_session, &local, first).await;
    let second = fixture.start(&peer_session, &local).await;
    fixture.announce(second, "22222222-2222-4222-8222-222222222222");

    send(&mut client, watch).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut client, Duration::from_secs(1)).await else {
            continue;
        };
        if message["t"] != "convo" || message["pane"] != pane.as_str() {
            continue;
        }
        let turns = message["turns"].as_array().cloned().unwrap_or_default();
        assert!(
            turns.iter().all(|t| t["blocks"][0]["text"] != "FIRST SESSION"),
            "the hub served the run before: {message}"
        );
        if message["fresh"] == true && turns.is_empty() {
            peer.stop();
            hub.stop();
            return;
        }
    }
    panic!("nothing through the hub told the client the conversation was empty");
}
