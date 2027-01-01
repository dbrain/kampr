//! End-to-end against a real Herdr.
//!
//! Every test here runs in a throwaway named session created and destroyed by the test itself.
//! `default` is never touched. When `herdr` is not on PATH, or is on it and never opens a socket,
//! the suite **fails** — see `kampr-testkit` for why a skip was the wrong answer and why those two
//! are not the same failure.

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use kampr_auth::Role;
use kampr_node::{Config, Node, http};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite};

pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

mod muffit;
mod native;

static SESSIONS_STARTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

struct Session {
    name: String,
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
        // The tag does not make this unique — two tests already pass `identity` — and two tests in
        // this binary run at once. Sharing a name is sharing one herdr server, and the first of
        // them to finish stops it in `Drop`, out from under whichever is still using it.
        let seq = SESSIONS_STARTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("kampr-it-{tag}-{}-{seq}", std::process::id());
        assert_ne!(name, "default");
        let socket = herdr_home().join("sessions").join(&name).join("herdr.sock");
        // A suite run from inside a pi inherits its PI_* environment, and a herdr started with
        // it stamps that session onto every pane it spawns — a pane that was never on that session
        // then names it in its own environment. The server starts clean, the way the operator's
        // does.
        let mut command = std::process::Command::new("herdr");
        command.args(["server", "--session", &name]);
        for key in [
            "PI_SESSION_ID",
            "PI_SESSION_FILE",
            "PI_SUBAGENT_PARENT_SESSION",
            "PI_PROVIDER",
            "PI_MODEL",
            "PI_REASONING_LEVEL",
            "PI_CODING_AGENT",
        ] {
            command.env_remove(key);
        }
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("spawning `{} server --session {name}`: {e}", herdr.display()));
        for _ in 0..100 {
            if socket.exists() {
                tokio::time::sleep(Duration::from_millis(300)).await;
                return Self { name, socket };
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        kampr_testkit::herdr_never_listened(&name, &socket, LISTENS_WITHIN)
    }

    fn herdr(&self) -> kampr_herdr::Herdr {
        kampr_herdr::Herdr::new(&self.socket)
    }

    /// Stops the server without deleting the session, so it can be started again on the same
    /// socket — a herdr outage rather than a herd that went away.
    async fn stop(&self) {
        let _ = self.herdr().call::<Value>("server.stop", json!({})).await;
        for _ in 0..50 {
            if !self.socket.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The rung a reboot lands on. A `server.stop` unlinks the socket; a **SIGKILL** does not, so
    /// the file is left on disk with nothing listening on it and herdr goes on reporting
    /// `running: false` because it decides that by connecting rather than by `stat` (#427).
    ///
    /// The pid is looked up rather than kept: `herdr server` daemonises, so the process this
    /// harness spawned exits immediately and the one holding the socket is a fork further on.
    async fn kill(&self) {
        let pid = server_pid(&self.name).expect("the herdr server's own pid");
        let killed = std::process::Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status();
        assert!(killed.is_ok_and(|s| s.success()), "could not SIGKILL herdr {pid}");
        for _ in 0..100 {
            if server_pid(&self.name).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(server_pid(&self.name).is_none(), "herdr {pid} outlived a SIGKILL");
        assert!(
            self.herdr().snapshot().await.is_err(),
            "something is still answering on the socket"
        );
        // **The one assertion that keeps this from being a second copy of the clean-stop test.**
        // A `server.stop` unlinks the socket *before* the process goes, so waiting for the process
        // and then finding the file is the whole of the difference between the two outages — and
        // asserting it the other way round, on the socket the moment herdr stops answering, holds
        // nothing: a clean stop passes that too, because the unlink has not landed yet.
        assert!(
            self.socket.exists(),
            "the socket went with the server, so this was a clean stop after all"
        );
    }

    // The server is stopped over its own socket in `Drop`, not by reaping a child: it outlives
    // this handle by design, exactly as the one `start` spawns does.
    #[allow(clippy::zombie_processes)]
    async fn respawn(&self) {
        std::process::Command::new("herdr")
            .args(["server", "--session", &self.name])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("herdr server");
        for _ in 0..100 {
            if self.socket.exists() {
                tokio::time::sleep(Duration::from_millis(300)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("herdr never came back on {}", self.socket.display());
    }

    async fn call(&self, method: &str, params: Value) -> Value {
        self.herdr()
            .call::<Value>(method, params)
            .await
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(dir) = self.socket.parent() {
            forget_session(dir);
        }
    }
}

/// A session a test made, removed whether that test passes, fails or panics. Teardown at the end
/// of a body is skipped by both a panic and an abort, and an aborted run once left thirty-seven
/// of these — which is not tidiness but correctness, because a node serves every session it can
/// find (#97), so one left behind is in the next test's herd.
struct CreatedSession {
    dir: PathBuf,
}

impl CreatedSession {
    fn named(name: &str) -> Self {
        Self {
            dir: herdr_home().join("sessions").join(name),
        }
    }

    fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for CreatedSession {
    fn drop(&mut self) {
        forget_session(&self.dir);
        assert!(
            std::thread::panicking() || !self.dir.exists(),
            "left {:?} behind",
            self.dir
        );
    }
}

/// Never leave a herdr behind. `server.stop` over the session's own socket first — a test that
/// panicked before its `session.stop` still has one running, and removing the directory under it
/// leaves the herdr — then the socket, then the directory. A stopped session keeps its directory
/// until something removes it (#242), and a herdr asked to stop still owns that directory for a
/// moment: one removal races it, which is what leaves a throwaway session listed forever. So wait
/// for the socket to go, then keep removing until the directory stays gone.
pub(crate) fn forget_session(dir: &Path) {
    if !dir.exists() {
        return;
    }
    let socket = dir.join("herdr.sock");
    if socket.exists() {
        // `block_on` panics inside a runtime, and every caller of this is inside one.
        std::thread::spawn({
            let socket = socket.clone();
            move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("teardown runtime");
                runtime.block_on(async {
                    let _ = kampr_herdr::Herdr::new(&socket)
                        .call::<Value>("server.stop", json!({}))
                        .await;
                });
            }
        })
        .join()
        .ok();
    }
    for _ in 0..100 {
        if !socket.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for _ in 0..25 {
        let _ = std::fs::remove_dir_all(dir);
        std::thread::sleep(Duration::from_millis(200));
        if !dir.exists() {
            break;
        }
    }
}

/// The pid of the `herdr server` on `name`, read out of `/proc` because the process that holds
/// the socket is not the one this harness spawned.
fn server_pid(name: &str) -> Option<u32> {
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(raw) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let argv: Vec<&str> = std::str::from_utf8(&raw)
            .unwrap_or_default()
            .split('\0')
            .filter(|a| !a.is_empty())
            .collect();
        if argv.contains(&"server") && argv.contains(&name) {
            return Some(pid);
        }
    }
    None
}

/// Leaves the session holding **only** the workspace this harness asked for.
///
/// herdr's headless server creates a startup workspace of its own (#452) — one login shell in `$HOME`,
/// logged as `created startup workspace cwd=<home>`, before it accepts a single call — so a
/// throwaway session is two panes and not one. That second pane is nobody's: its working
/// directory is the operator's home rather than the `/tmp` this harness names, and its workspace
/// carries herdr's own `~` label rather than `kampr`. Every test that asks the harness for "the
/// pane" means the one it created, and `pane_id` takes the first the herd offers, so the startup
/// pane silently answers for it — a conversation looked for under `~/.claude/projects/-tmp` in a
/// pane whose cwd is `$HOME`, and a name reported as `~ · bash` where the workspace label is the
/// assertion.
///
/// Waited out rather than assumed: `workspace.close` is answered `ok` from the API thread and the
/// snapshot catches up after it, and the node builds its first herd off whatever the snapshot
/// says at the moment it starts.
async fn the_only_workspace(session: &Session, keep: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut standing = Vec::new();
    // Two clear readings, not one. herdr creates its startup workspace ~50 ms *after* it starts
    // listening, so on a loaded box it can appear after the first look — and a single clear
    // reading would then be of a session that is about to gain a pane nobody asked for.
    let mut clear = 0;
    while tokio::time::Instant::now() < deadline {
        // Never `Session::call` here, which panics on a socket that answered slowly. This runs
        // while every harness in the suite is starting at once, and a herdr that took longer than
        // its timeout to answer must cost a retry rather than the test.
        let Ok(snapshot) = session.herdr().call::<Value>("session.snapshot", json!({})).await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        standing = snapshot["snapshot"]["workspaces"]
            .as_array()
            .map(|ws| {
                ws.iter()
                    .filter_map(|w| w["workspace_id"].as_str())
                    .filter(|id| *id != keep)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if standing.is_empty() {
            clear += 1;
            if clear == 2 {
                return;
            }
        } else {
            clear = 0;
            for id in &standing {
                let _ = session
                    .herdr()
                    .call::<Value>("workspace.close", json!({ "workspace_id": id }))
                    .await;
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("herdr would not give up {standing:?}, the workspaces this harness did not create");
}

/// Waits for the harness's pane to be a shell at a prompt and nothing else.
///
/// **A pane is not a fixture until its `.bashrc` has finished.** For the first second and a half
/// of one, the foreground process group carries whatever the operator's profile spawns beside the
/// shell — `node`, `dirname`, `tail`, `head`, `atuin` on this machine (probe #342) — and ble.sh is
/// still to re-render the line it accepted, which lands *after* whatever a test drew and wipes it
/// ([#446](#)). Both are why a test that types into this pane in its first seconds is measuring
/// the profile: a name read then is `kampr · node` and stays it, and a screen painted then can be
/// gone by the time the node reads it.
///
/// The condition is herdr's own: one foreground process, and it is the shell itself. Nothing here
/// depends on what that shell is called, which `/bin/sh` being a different binary on half these
/// machines has cost this suite before.
///
/// A give-up threshold on the environment rather than an assertion: every test that cares has its
/// own budget, and a machine so loaded that a shell has not reached its prompt in a minute will
/// say so in the test that needed it.
async fn a_pane_at_its_shell(session: &Session, pane: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < deadline {
        let Ok(info) = session
            .herdr()
            .call::<Value>("pane.process_info", json!({ "pane_id": pane }))
            .await
        else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let shell = info["process_info"]["shell_pid"].as_u64();
        let foreground = info["process_info"]["foreground_processes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if shell.is_some() && foreground.len() == 1 && foreground[0]["pid"].as_u64() == shell {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn herdr_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").expect("HOME")).join(".config"))
        .join("herdr")
}

pub(crate) struct Harness {
    _session: Session,
    _state: tempfile::TempDir,
    pub(crate) node: Arc<Node>,
    origin: String,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Harness {
    pub(crate) async fn start_with(tag: &str, tweak: impl FnOnce(&mut Config)) -> Self {
        let session = Session::start(tag).await;
        let created = session
            .call("workspace.create", json!({ "label": "kampr", "cwd": "/tmp" }))
            .await;
        the_only_workspace(
            &session,
            created["workspace"]["workspace_id"]
                .as_str()
                .expect("herdr named the workspace it just created"),
        )
        .await;
        a_pane_at_its_shell(
            &session,
            created["root_pane"]["pane_id"]
                .as_str()
                .expect("herdr named the root pane it just created"),
        )
        .await;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback port");
        let port = listener.local_addr().expect("the bound port").port();
        let state = tempfile::tempdir().expect("a temporary state directory");
        let config_dir = state.path().join("config");

        let mut config = Config::bootstrap("testnode");

        config.muffit.enabled = Some(false);
        // Nothing in this suite reaches the internet: the release check is the one thing in a
        // node that would, and a test that phoned GitHub would be one with a rate limit.
        config.update.check = false;
        config.server.bind = format!("127.0.0.1:{port}");
        config.server.origin = format!("http://127.0.0.1:{port}");
        config.herdr.socket = session.socket.display().to_string();
        config.native.root = "/nowhere/native".into();
        // **The same binary that started the server, verbatim.** The node resolves `herdr` through
        // `kampr_herdr::locate`, which reads `HERDR_BIN_PATH` *before* `PATH` — and herdr injects
        // that variable into every pane it runs, so a suite run from inside a herd points the node
        // at the operator's installed herdr while `Session::start` spawned whichever one is first
        // on `PATH`. When those differ, `terminal session observe` is version-locked and refuses
        // (#516): the node answers every socket question correctly and streams nothing, which is
        // #233 with no diagnosis anywhere. Pinning them together is the whole fix.
        config.herdr.binary = kampr_testkit::herdr_on_path().display().to_string();
        // Serve only this test's own session. The node discovers every herdr running on the
        // machine by default, and another test's throwaway herd is not this test's herd.
        config.herdr.sessions = Some(Vec::new());
        config.auth.audit = true;
        config.limits.client_queue = 32;
        tweak(&mut config);
        config.save(&config_dir).expect("writing the test node's config");

        let origin = config.origin();
        let node = Node::start(config, state.path())
            .await
            .expect("starting the test node");
        let server = tokio::spawn({
            let app = http::router(node.clone());
            async move {
                let _ = http::serve_on(listener, app).await;
            }
        });
        // The first herd model is built by a background task; a watch with no panes is not ready.
        for _ in 0..50 {
            if node.herd().panes.iter().any(|p| p.node_id == node.node_id()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Self {
            _session: session,
            _state: state,
            node,
            origin,
            server,
        }
    }

    pub(crate) async fn token(&self, role: Role) -> String {
        let pairing = self
            .node
            .auth
            .create_pairing(role, kampr_auth::Delivery::Console)
            .await
            .unwrap();
        if !pairing.armed {
            assert!(self.node.auth.arm_pairing(&pairing.code).await.unwrap());
        }
        let body = json!({ "code": pairing.code, "device_name": "integration" });
        let response = post(&format!("{}/auth/pair", self.origin), &body).await;
        response["token"].as_str().expect("a token").to_string()
    }

    pub(crate) async fn connect(&self, token: &str) -> Socket {
        let url = self.origin.replacen("http", "ws", 1) + "/ws";
        let mut request = tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            format!("kampr.token.{token}").parse().unwrap(),
        );
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("websocket upgrade");
        socket
    }

    /// Whether the herd says this pane has a transcript, once the sweep has had time to say so.
    async fn claims_a_conversation(&self, pane: &str) -> bool {
        let mut claimed = false;
        for _ in 0..24 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(entry) = self.node.herd().pane(pane) {
                claimed |= serde_json::to_value(entry).unwrap()["has_conversation"] == true;
            }
        }
        claimed
    }

    /// Whether it still says so once what it said of an agent that has just quit is out of the way.
    async fn goes_on_claiming_a_conversation(&self, pane: &str) -> bool {
        tokio::time::sleep(Duration::from_secs(4)).await;
        self.claims_a_conversation(pane).await
    }

    /// The pane of this harness's session rooted at `cwd`, once herdr has reported it.
    async fn pane_with_cwd(&self, cwd: &str) -> Option<String> {
        for _ in 0..300 {
            let found = self
                .node
                .herd()
                .panes
                .iter()
                .find(|p| p.node_id == self.node.node_id() && p.cwd.as_deref() == Some(cwd))
                .map(|p| p.id.clone());
            if found.is_some() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // Only ever missed on a loaded CI runner, never here; what the herd held instead is the
        // evidence the next miss has to carry.
        let seen: Vec<_> = self
            .node
            .herd()
            .panes
            .iter()
            .filter(|p| p.node_id == self.node.node_id())
            .map(|p| (p.id.clone(), p.cwd.clone()))
            .collect();
        eprintln!("no pane at {cwd} after 30 s; this node's panes: {seen:?}");
        None
    }

    /// A pane of *this harness's own* session. The node discovers every named herdr session on
    /// the machine, so the herd carries other tests' panes — and another test's throwaway session
    /// is not what a test means by "the pane".
    fn pane_id(&self) -> String {
        self.node
            .herd()
            .panes
            .iter()
            .find(|p| p.node_id == self.node.node_id())
            .expect("a pane on this harness's own session")
            .id
            .clone()
    }

    /// Whether the node has noticed that its own herdr is gone. A test that stops herdr and acts
    /// immediately is racing the poll loop, and proves whatever the race decided.
    async fn offline(&self, seconds: u64) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        while tokio::time::Instant::now() < deadline {
            let herd = self.node.herd();
            if herd
                .nodes
                .iter()
                .any(|n| n.id == self.node.node_id() && !n.online)
            {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        false
    }
}

async fn post(url: &str, body: &Value) -> Value {
    post_as(url, body, None).await.1
}

/// `host` and `origin` are what a DNS-rebinding attacker controls: a domain they own, pointed at
/// this node's address, so the browser sends both as their own.
async fn post_from(url: &str, body: &Value, host: &str, origin: Option<&str>) -> String {
    let (real_host, port, path) = split(url);
    let payload = body.to_string();
    let origin = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         {origin}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    raw_with_status(&real_host, port, &request).await.0
}

async fn head_of(url: &str, body: &Value) -> String {
    let (host, port, path) = split(url);
    let payload = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect((host.as_str(), port)).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    let text = String::from_utf8_lossy(&response).to_string();
    text.split_once("\r\n\r\n")
        .map_or(text.clone(), |(h, _)| h.to_string())
}

async fn with_cookie(method: &str, url: &str, token: &str, origin: Option<&str>) -> String {
    let (host, port, path) = split(url);
    let origin = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nCookie: kampr_session={token}\r\n\
         {origin}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    raw_with_status(&host, port, &request).await.0
}

async fn post_as(url: &str, body: &Value, forwarded_for: Option<&str>) -> (String, Value) {
    let (host, port, path) = split(url);
    let payload = body.to_string();
    let forwarded = forwarded_for.map_or(String::new(), |f| format!("X-Forwarded-For: {f}\r\n"));
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\n\
         {forwarded}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let (status, body) = raw_with_status(&host, port, &request).await;
    (status, Value::from(body))
}

async fn get(url: &str, token: Option<&str>) -> (String, Value) {
    let (host, port, path) = split(url);
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\n{auth}Connection: close\r\n\r\n");
    let (status, body) = raw_with_status(&host, port, &request).await;
    (status, Value::from(body))
}

/// The whole response head, for the one question a JSON body cannot answer: what a browser is
/// told to do with a file it already has.
async fn response_head(url: &str, extra: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (host, port, path) = split(url);
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\n{extra}Connection: close\r\n\r\n");
    let mut stream = TcpStream::connect((host.as_str(), port)).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    let text = String::from_utf8_lossy(&response).to_string();
    text.split_once("\r\n\r\n")
        .map(|(head, _)| head.to_string())
        .unwrap_or(text)
}

fn split(url: &str) -> (String, u16, String) {
    let rest = url.trim_start_matches("http://");
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = authority.split_once(':').unwrap_or((authority, "80"));
    (host.to_string(), port.parse().unwrap(), format!("/{path}"))
}

async fn raw_with_status(host: &str, port: u16, request: &str) -> (String, Json) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect((host, port)).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    let text = String::from_utf8_lossy(&response).to_string();
    let status = text.lines().next().unwrap_or_default().to_string();
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or_default();
    (status, Json(body.trim().to_string()))
}

struct Json(String);

impl From<Json> for Value {
    fn from(json: Json) -> Self {
        serde_json::from_str(&json.0).unwrap_or(Value::Null)
    }
}

/// Drains until the peer closes. `true` means the node hung up inside the window.
async fn closed(socket: &mut Socket, seconds: u64) -> bool {
    tokio::time::timeout(Duration::from_secs(seconds), async {
        while let Some(Ok(message)) = socket.next().await {
            if matches!(message, tungstenite::Message::Close(_)) {
                return;
            }
        }
    })
    .await
    .is_ok()
}

async fn recv(socket: &mut Socket, timeout: Duration) -> Option<Value> {
    let message = tokio::time::timeout(timeout, socket.next()).await.ok()??.ok()?;
    match message {
        tungstenite::Message::Text(text) => serde_json::from_str(&text).ok(),
        _ => None,
    }
}

async fn until(socket: &mut Socket, tag: &str, seconds: u64) -> Value {
    until_seen(socket, tag, seconds).await.0
}

/// [`until`], plus every `t` that arrived before it — for the claims that are about what the node
/// did *not* send.
async fn until_seen(socket: &mut Socket, tag: &str, seconds: u64) -> (Value, Vec<String>) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == tag {
            return (message, seen);
        }
        seen.push(message["t"].as_str().unwrap_or("?").to_string());
    }
    panic!("never saw {tag}; saw {seen:?}");
}

/// Like [`until`], but for a message about one pane: the node serves every herdr session on the
/// machine, so another test's session going away arrives here as an unrelated `error`.
async fn until_pane(socket: &mut Socket, tag: &str, pane: &str, seconds: u64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == tag && message["pane"] == pane {
            return message;
        }
        seen.push(message["t"].as_str().unwrap_or("?").to_string());
    }
    panic!("never saw {tag} for {pane}; saw {seen:?}");
}

/// A rebuild the caller did not cause reaches the client as a `herd.patch` too — a title
/// settling, a cwd arriving — and that patch carries no `added`. Waiting for the tag alone takes
/// whichever came first and reads `added.panes` off a patch that never had one.
/// The next `convo.facets` for `pane` that satisfies `want`, or nothing inside the deadline.
async fn until_facets(
    socket: &mut Socket,
    pane: &str,
    seconds: u64,
    want: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "convo.facets" && message["pane"] == pane && want(&message["facets"]) {
            return Some(message);
        }
    }
    None
}

async fn until_panes_added(socket: &mut Socket, seconds: u64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "herd.patch"
            && message["added"]["panes"]
                .as_array()
                .is_some_and(|panes| !panes.is_empty())
        {
            return message;
        }
        seen.push(message["t"].as_str().unwrap_or("?").to_string());
    }
    panic!("no herd.patch added a pane; saw {seen:?}");
}

/// The pane's `agent_status` as the herd puts it on the wire, waited for rather than sampled: the
/// full herd arrives once and everything after it is a patch, so both carry panes, and a rebuild
/// the node has not run yet is not a status it refused.
async fn until_status(socket: &mut Socket, pane: &str, want: &str, seconds: u64) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut saw = String::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        let found = ["panes"]
            .iter()
            .map(|key| &message[key])
            .chain([&message["changed"]["panes"], &message["added"]["panes"]])
            .filter_map(|panes| panes.as_array())
            .flat_map(|panes| panes.iter())
            .find(|p| p["id"] == pane)
            .and_then(|entry| entry["agent_status"].as_str())
            .map(str::to_string);
        let Some(entry) = found else {
            continue;
        };
        saw = entry;
        if saw == want {
            return;
        }
    }
    panic!("{pane} never reached {want} on the wire; it settled at {saw:?}");
}

async fn send(socket: &mut Socket, value: Value) {
    socket
        .send(tungstenite::Message::text(value.to_string()))
        .await
        .expect("send");
}

macro_rules! harness {
    ($tag:expr) => {
        harness!($tag, |_| {})
    };
    ($tag:expr, $tweak:expr) => {
        Harness::start_with($tag, $tweak).await
    };
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_drives_a_pane_end_to_end() {
    let h = harness!("drive");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;

    let hello = until(&mut socket, "hello", 10).await;
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["role"], "full");
    assert_eq!(hello["caps"]["manage"], true);
    assert_eq!(hello["node_name"], "testnode");
    assert_eq!(hello["security"]["tier"], 0, "a loopback IP origin is Tier 0");
    assert_eq!(hello["security"]["passkeys"], false);

    let herd = until(&mut socket, "herd", 10).await;
    let pane = herd["panes"][0]["id"].as_str().expect("a pane").to_string();
    assert!(pane.starts_with(hello["node_id"].as_str().unwrap()));
    assert!(herd["panes"][0]["rows"].as_u64().unwrap() > 0);
    // `cols` is absent until a wrap has proved the PTY width. The layout rect is not it: headless,
    // a pane whose rect reads 47 is really 93 wide (probe #68).
    assert!(herd["panes"][0]["cols"].as_u64().is_none_or(|cols| cols > 0));
    // A brand-new workspace's pane really is nearly empty (probe #212), and empty is not a fault:
    // `detail` is absent for every pane a node can actually stream.
    assert!(
        herd["panes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["detail"].is_null()),
        "a healthy node marked a pane unstreamable: {herd}"
    );

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    let reset = until(&mut socket, "grid.reset", 15).await;
    assert_eq!(reset["pane"], pane.as_str());
    assert_eq!(
        reset["rows_data"].as_array().unwrap().len(),
        reset["rows"].as_u64().unwrap() as usize
    );

    let marker = "kampr-echo-marker";
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": format!("echo {marker}\n") }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut echoed = false;
    while tokio::time::Instant::now() < deadline && !echoed {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if !matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset")) {
            continue;
        }
        let text = message.to_string();
        echoed = text.contains(marker);
    }
    assert!(echoed, "the pane never echoed {marker} back over the wire");

    send(&mut socket, json!({ "t": "ping", "n": 7 })).await;
    assert_eq!(until(&mut socket, "pong", 10).await["n"], 7);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_readonly_device_is_refused_writes_and_still_sees_the_pane() {
    let h = harness!("ro");
    let token = h.token(Role::Readonly).await;
    let mut socket = h.connect(&token).await;

    let hello = until(&mut socket, "hello", 10).await;
    assert_eq!(hello["role"], "readonly");
    let pane = h.pane_id();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    let reset = until(&mut socket, "grid.reset", 15).await;
    assert_eq!(
        reset["pane"],
        pane.as_str(),
        "readonly still receives every frame"
    );

    for write in [
        json!({ "t": "input", "pane": pane, "text": "whoami\n" }),
        json!({ "t": "answer", "pane": pane, "key": "1" }),
        json!({ "t": "manage", "op": "workspace.create", "label": "nope" }),
    ] {
        send(&mut socket, write).await;
        let error = until(&mut socket, "error", 10).await;
        assert_eq!(error["code"], "not_writer");
    }

    // And the stream is still live afterwards.
    send(&mut socket, json!({ "t": "ping", "n": 3 })).await;
    assert_eq!(until(&mut socket, "pong", 10).await["n"], 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn manage_ops_reshape_the_herd_and_come_back_as_a_patch() {
    let h = harness!("manage");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let herd = until(&mut socket, "herd", 10).await;
    let before = herd["panes"].as_array().unwrap().len();
    let pane = herd["panes"][0]["id"].as_str().unwrap().to_string();

    send(
        &mut socket,
        json!({ "t": "manage", "op": "pane.split", "at": pane, "direction": "right", "ratio": 0.5 }),
    )
    .await;
    let ack = until(&mut socket, "managed", 15).await;
    assert_eq!(ack["ok"], true, "{ack}");
    assert!(ack["id"].as_str().unwrap().contains(":p"), "{ack}");

    until_panes_added(&mut socket, 20).await;
    assert!(h.node.herd().panes.len() > before);

    send(
        &mut socket,
        json!({ "t": "manage", "op": "rename", "at": pane, "label": "build" }),
    )
    .await;
    assert_eq!(until(&mut socket, "managed", 15).await["ok"], true);

    send(&mut socket, json!({ "t": "manage", "op": "nonsense.op" })).await;
    let refusal = until(&mut socket, "error", 10).await;
    assert_eq!(refusal["code"], "unsupported");
}

#[tokio::test(flavor = "multi_thread")]
async fn capability_discovery_comes_from_the_host_not_a_list() {
    let h = harness!("caps");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    send(&mut socket, json!({ "t": "caps" })).await;
    let caps = until(&mut socket, "caps", 15).await;
    let kinds: Vec<&str> = caps["agent_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|k| k.as_str())
        .collect();
    assert!(kinds.contains(&"claude"), "{kinds:?}");
    assert!(kinds.len() > 3, "the host reported {} kinds", kinds.len());

    let sessions: Vec<&str> = caps["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert!(sessions.contains(&h._session.name.as_str()), "{sessions:?}");

    // A session this node does not serve must not be advertised as one a client can open a pane
    // on — that promise is what made the capability a lie.
    let served: Vec<&str> = caps["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["served"] == true)
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert_eq!(
        served,
        [h._session.name.as_str()],
        "this node serves only its own session: {caps}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_message_is_ignored_and_a_bad_one_is_refused() {
    let h = harness!("unknown");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    // Unknown `t` and unknown fields are how a v1 client survives a v1.1 node.
    send(&mut socket, json!({ "t": "telepathy", "wish": "coffee" })).await;
    send(&mut socket, json!({ "t": "ping", "n": 1, "unknown_field": true })).await;
    assert_eq!(until(&mut socket, "pong", 10).await["n"], 1);

    send(&mut socket, json!({ "t": "input", "pane": h.pane_id() })).await;
    assert_eq!(until(&mut socket, "error", 10).await["code"], "bad_request");

    send(
        &mut socket,
        json!({ "t": "input", "pane": h.pane_id(), "b64": "//8=" }),
    )
    .await;
    let refusal = until(&mut socket, "error", 10).await;
    assert_eq!(refusal["code"], "bad_request");
    assert!(refusal["message"].as_str().unwrap().contains("UTF-8"));

    send(&mut socket, json!({ "t": "watch", "pane": "01JNOTOURS/w9:p9" })).await;
    assert_eq!(until(&mut socket, "error", 10).await["code"], "unknown_pane");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_http_surface_refuses_what_it_should() {
    let h = harness!("http");
    let (status, body) = get(&format!("{}/api/node", h.origin), None).await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(body["security"]["tier"], 0);
    assert_eq!(body["security"]["passkeys"], false);
    assert_eq!(body["security"]["unlocks"][0], "passkeys");

    let (status, _) = get(&format!("{}/api/devices", h.origin), None).await;
    assert!(status.contains("401"), "{status}");

    let (status, _) = get(&format!("{}/api/devices", h.origin), Some("kmp_bogus")).await;
    assert!(status.contains("401"), "{status}");

    let token = h.token(Role::Full).await;
    let (status, body) = get(&format!("{}/api/devices", h.origin), Some(&token)).await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(body["devices"].as_array().unwrap().len(), 1);

    // A passkey ceremony on an IP origin is refused with a reason, not a broken ceremony.
    let refusal = post(
        &format!("{}/auth/webauthn/authenticate/start", h.origin),
        &json!({}),
    )
    .await;
    assert!(
        refusal["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("registrable domain"),
        "{refusal}"
    );
}

/// The same-origin gate used to build its allowlist from the request's own `Host`, so a
/// rebinding attacker satisfied it with two headers they wrote themselves.
#[tokio::test(flavor = "multi_thread")]
async fn an_origin_the_attacker_chose_never_satisfies_the_same_origin_gate() {
    let h = harness!("origin");
    let pairing = h
        .node
        .auth
        .create_pairing(Role::Full, kampr_auth::Delivery::Authenticated)
        .await
        .unwrap();
    let body = json!({ "code": pairing.code, "device_name": "rebound" });

    let status = post_from(
        &format!("{}/auth/pair", h.origin),
        &body,
        "kampr.rebind.example",
        Some("http://kampr.rebind.example"),
    )
    .await;
    assert!(
        status.contains("403"),
        "Origin == Host is the attacker's own claim, not a same-origin proof: {status}"
    );

    // And the ordinary path still works, so the gate is a gate rather than a wall.
    let good = post(&format!("{}/auth/pair", h.origin), &body).await;
    assert!(good["token"].is_string(), "{good}");
}

/// A cookie is the one credential a browser attaches by itself, and the origin gate exempts every
/// `GET` outside `/ws` — so as long as a cookie authenticates anything, `GET /api/devices` is one
/// deployment decision away from being a cross-origin read of the whole inventory. Nothing sets
/// this cookie and no client sends one, so the honest fix is that it is not a credential at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_cookie_is_not_a_credential() {
    let h = harness!("cookie");
    let token = h.token(Role::Full).await;
    h.token(Role::Readonly).await;
    let victim_id = h
        .node
        .auth
        .devices()
        .await
        .unwrap()
        .into_iter()
        .find(|d| d.role == Role::Readonly)
        .unwrap()
        .id;

    let revoke = format!("{}/api/devices/{victim_id}/revoke", h.origin);
    assert!(
        with_cookie("POST", &revoke, &token, None).await.contains("401"),
        "an ambient credential must not be a credential"
    );
    assert!(
        with_cookie("POST", &revoke, &token, Some(&h.origin))
            .await
            .contains("401"),
        "a same-origin cookie is still a cookie"
    );

    // The un-gated GET is the one that mattered: the device inventory, read from another origin.
    let devices = format!("{}/api/devices", h.origin);
    assert!(
        with_cookie("GET", &devices, &token, Some("https://evil.example"))
            .await
            .contains("401"),
        "a cross-origin page must not be able to read the device inventory"
    );

    // And the header the shipped client actually sends still works.
    assert!(
        get(&devices, Some(&token)).await.0.contains("200"),
        "the bearer path is the one the client uses and must be untouched"
    );
}

/// Reconnection only. That a *live* socket dies is a different claim, and it has its own test —
/// this one used to be named as though it covered both.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_token_cannot_reconnect_and_a_wrong_code_never_gets_one() {
    let h = harness!("revoke");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let device = h.node.auth.devices().await.unwrap().pop().unwrap();
    h.node.auth.revoke(&device.id, &device).await.unwrap();

    let url = h.origin.replacen("http", "ws", 1) + "/ws";
    let mut request = tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        format!("kampr.token.{token}").parse().unwrap(),
    );
    assert!(
        tokio_tungstenite::connect_async(request).await.is_err(),
        "a revoked token must not reconnect"
    );

    let refused = post(
        &format!("{}/auth/pair", h.origin),
        &json!({ "code": "ZZZZ-ZZZZ", "device_name": "attacker" }),
    )
    .await;
    assert!(refused["token"].is_null(), "{refused}");

    // The audit log records the write actions, at 0600.
    let audit = Config::audit_path(h._state.path());
    let text = std::fs::read_to_string(&audit).unwrap();
    assert!(text.lines().any(|l| l.contains("\"pairing.redeemed\"")), "{text}");
    assert!(text.lines().any(|l| l.contains("\"device.revoked\"")), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&audit).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

/// The kill switch has to reach the socket that is already open. Revoking a device and then
/// checking that a *second* connection is refused proves nothing about the one holding the pane.
#[tokio::test(flavor = "multi_thread")]
async fn revoking_a_device_hangs_up_the_socket_it_is_already_using() {
    let h = harness!("revoke-live");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let device = h.node.auth.devices().await.unwrap().pop().unwrap();
    h.node.auth.revoke(&device.id, &device).await.unwrap();

    assert!(
        closed(&mut socket, 15).await,
        "a revoked device kept its live socket"
    );
}

/// Same defect from the other two directions: the handshake snapshot of the role, and the
/// handshake snapshot of the expiry. Both have to be re-read on the live socket.
#[tokio::test(flavor = "multi_thread")]
async fn a_demotion_and_an_expiry_both_land_on_the_open_socket() {
    let h = harness!("demote-live");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    let device = h.node.auth.devices().await.unwrap().pop().unwrap();
    h.node
        .auth
        .set_role(&device.id, Role::Readonly, &device)
        .await
        .unwrap();
    send(&mut socket, json!({ "t": "input", "pane": pane, "text": "x" })).await;
    assert_eq!(
        until(&mut socket, "error", 10).await["code"],
        "not_writer",
        "a demoted device kept writing against its handshake role"
    );

    // Straight to the database, so nothing in-process is notified — this is the path a Tier 0
    // token passing its expiry mid-session takes.
    h.node
        .auth
        .store()
        .extend_device(
            &device.id,
            Some(kampr_auth::now() - 1),
            Some(kampr_auth::now() - 1),
        )
        .await
        .unwrap();
    assert!(
        closed(&mut socket, 15).await,
        "an expired device kept its live socket"
    );
}

/// Enforcement without an announcement is half a fix: a demoted device keeps every write
/// affordance drawn and finds out by being refused. The change has to reach the client on the
/// socket it is already holding — in both directions, because a promotion is the same problem in
/// reverse — and `hello` has to stay the *first* message on a connection rather than quietly
/// becoming one a node re-sends.
#[tokio::test(flavor = "multi_thread")]
async fn a_demotion_and_a_promotion_are_both_announced_on_the_open_socket() {
    let h = harness!("role-frame");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    assert_eq!(until(&mut socket, "hello", 10).await["role"], "full");

    let device = h.node.auth.devices().await.unwrap().pop().unwrap();
    h.node
        .auth
        .set_role(&device.id, Role::Readonly, &device)
        .await
        .unwrap();
    let (demoted, before) = until_seen(&mut socket, "role", 10).await;
    assert_eq!(demoted["role"], "readonly", "{demoted}");
    assert!(
        !before.contains(&"hello".to_string()),
        "a role change re-sent `hello`, which the protocol defines as the first message on a \
         connection: {before:?}"
    );

    h.node
        .auth
        .set_role(&device.id, Role::Full, &device)
        .await
        .unwrap();
    let (promoted, between) = until_seen(&mut socket, "role", 10).await;
    assert_eq!(promoted["role"], "full", "{promoted}");
    assert!(!between.contains(&"hello".to_string()), "{between:?}");

    // And the promotion is real, not just announced.
    send(
        &mut socket,
        json!({ "t": "input", "pane": h.pane_id(), "text": "" }),
    )
    .await;
    send(&mut socket, json!({ "t": "ping", "n": 1 })).await;
    let (_, seen) = until_seen(&mut socket, "pong", 10).await;
    assert!(
        !seen.contains(&"error".to_string()),
        "a promoted device was still refused: {seen:?}"
    );
}

/// Probe #125. A read-only device probing what it can reach is precisely the thing an audit log
/// exists to notice, and it left no trace at all — not on the socket, and not over HTTP. A buggy
/// client retrying in a loop must not be able to write the log full with the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_write_is_audited_and_a_retry_loop_does_not_flood_the_log() {
    let h = harness!("refused");
    let pane = h.pane_id();
    let viewer = h.token(Role::Readonly).await;
    let mut socket = h.connect(&viewer).await;
    until(&mut socket, "hello", 10).await;

    send(&mut socket, json!({ "t": "input", "pane": pane, "text": "x" })).await;
    assert_eq!(until(&mut socket, "error", 10).await["code"], "not_writer");
    send(&mut socket, json!({ "t": "answer", "pane": pane, "key": "1" })).await;
    assert_eq!(until(&mut socket, "error", 10).await["code"], "not_writer");
    send(
        &mut socket,
        json!({ "t": "manage", "op": "pane.close", "at": pane, "rid": "r1" }),
    )
    .await;
    assert_eq!(until(&mut socket, "managed", 10).await["ok"], false);

    // The same gate, the same silence, on the other surface: the device inventory is one a
    // half-trusted device is refused, and that refusal was unlogged too.
    assert!(
        get(&format!("{}/api/devices", h.origin), Some(&viewer))
            .await
            .0
            .contains("403")
    );

    for _ in 0..40 {
        send(&mut socket, json!({ "t": "input", "pane": pane, "text": "x" })).await;
    }
    send(&mut socket, json!({ "t": "ping", "n": 7 })).await;
    until(&mut socket, "pong", 15).await;

    let text = std::fs::read_to_string(Config::audit_path(h._state.path())).unwrap();
    let refusals: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| e["action"] == "refused")
        .collect();
    let verb =
        |name: &str| -> Vec<&Value> { refusals.iter().filter(|e| e["detail"]["verb"] == name).collect() };
    for name in ["input", "answer", "manage", "api.devices"] {
        assert!(
            !verb(name).is_empty(),
            "a refused {name} left no audit line at all; the log holds {text}"
        );
    }
    let first = verb("input")[0];
    assert_eq!(first["role"], "readonly", "{first}");
    assert_eq!(
        first["pane"],
        pane.as_str(),
        "a refusal that does not say on what: {first}"
    );
    assert_eq!(first["detail"]["code"], "not_writer", "{first}");
    assert!(
        first["device"].is_string() && first["device_name"] == "integration",
        "{first}"
    );
    assert_eq!(verb("manage")[0]["detail"]["op"], "pane.close");

    // 41 refused inputs. Every one of them on its own line is a log a loop can fill; one line for
    // all of them is a count nobody can read off the log.
    let lines = verb("input").len();
    assert!(
        (2..=8).contains(&lines),
        "41 refusals of one verb wrote {lines} lines"
    );
    let highest = verb("input")
        .iter()
        .filter_map(|e| e["detail"]["attempt"].as_u64())
        .max()
        .unwrap_or(0);
    assert!(
        highest >= 16,
        "the suppressed refusals were never counted; highest attempt was {highest}"
    );
}

/// `X-Forwarded-For` grows left to right: the client's own value sits at the head and each proxy
/// appends what it actually saw. Reading the head hands a rotating header a fresh rate-limit
/// bucket per request — which is exactly what the limiter exists to stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_forwarded_for_buys_no_fresh_rate_limit_bucket() {
    let h = harness!("xff", |c: &mut Config| c.server.trust_proxy =
        vec!["127.0.0.1".parse().unwrap()]);
    let mut refused = 0;
    for n in 0..12u8 {
        let (status, _) = post_as(
            &format!("{}/auth/pair", h.origin),
            &json!({ "code": "ZZZZ-ZZZZ", "device_name": "attacker" }),
            Some(&format!("10.0.0.{n}, 203.0.113.9")),
        )
        .await;
        if status.contains("429") {
            refused += 1;
        }
    }
    assert!(
        refused > 0,
        "the limiter must key on what the trusted proxy saw, not on what the client claimed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_http_surface_leaks_neither_paths_nor_the_device_inventory() {
    let h = harness!("leaks");
    let full = h.token(Role::Full).await;
    let readonly = h.token(Role::Readonly).await;

    let (status, body) = get(&format!("{}/api/devices", h.origin), Some(&readonly)).await;
    assert!(
        status.contains("403"),
        "a read-only device must not read the device inventory: {status} {body}"
    );
    assert!(
        get(&format!("{}/api/devices", h.origin), Some(&full))
            .await
            .0
            .contains("200")
    );

    // A token in a response body must never be cached by anything between here and the phone.
    let pairing = h
        .node
        .auth
        .create_pairing(Role::Full, kampr_auth::Delivery::Authenticated)
        .await
        .unwrap();
    let headers = head_of(
        &format!("{}/auth/pair", h.origin),
        &json!({ "code": pairing.code, "device_name": "cached" }),
    )
    .await;
    assert!(
        headers.to_lowercase().contains("cache-control: no-store"),
        "{headers}"
    );
    assert!(
        !headers.contains("connect-src 'self' ws:"),
        "a bare ws: scheme matches any host and is a clean exfiltration channel: {headers}"
    );
    for directive in ["font-src", "connect-src"] {
        let allowed = headers
            .split(';')
            .find(|d| d.contains(directive))
            .unwrap_or_else(|| panic!("no {directive}: {headers}"));
        assert!(
            allowed.contains("https://fonts.gstatic.com"),
            "the web client cannot fetch the Noto faces for glyphs its own fonts lack: {allowed}"
        );
    }
}

/// A read-only device receives every frame of every pane and is refused every write — but `prefs`
/// and `caps` were not writes as far as the dispatcher was concerned. One wrote unbounded rows
/// keyed on an arbitrary pane id; the other shelled out to `herdr session list` per message.
#[tokio::test(flavor = "multi_thread")]
async fn prefs_and_caps_are_bounded_rather_than_an_amplifier() {
    let h = harness!("bounds");
    let token = h.token(Role::Readonly).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    // The greeting now carries this device's stored preferences, so the answer to a *write* is
    // the second `prefs` frame on the socket rather than the first.
    until(&mut socket, "prefs", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "prefs", "pane": pane, "prefs": { "zoom": 1.6 } }),
    )
    .await;
    let stored = until(&mut socket, "prefs", 10).await;
    assert_eq!(stored["panes"][&pane]["zoom"], 1.6, "a viewer keeps its own zoom");

    send(
        &mut socket,
        json!({ "t": "prefs", "pane": "01JNOTAPANE/w9:p9", "prefs": { "zoom": 2.0 } }),
    )
    .await;
    let refusal = until(&mut socket, "error", 10).await;
    assert_eq!(
        refusal["code"], "unknown_pane",
        "an arbitrary pane id is a row nobody asked for: {refusal}"
    );

    send(
        &mut socket,
        json!({ "t": "prefs", "pane": pane, "prefs": { "junk": "x".repeat(64 * 1024) } }),
    )
    .await;
    let refusal = until(&mut socket, "error", 10).await;
    assert_eq!(refusal["code"], "bad_request", "{refusal}");

    // Repeated `caps` must not be one `herdr session list` process per message.
    let before = h.node.caps_spawns();
    for _ in 0..8 {
        send(&mut socket, json!({ "t": "caps" })).await;
        until(&mut socket, "caps", 10).await;
    }
    assert!(
        h.node.caps_spawns() - before <= 1,
        "caps shelled out {} times for 8 messages",
        h.node.caps_spawns() - before
    );
}

/// A read-only device that watches every pane exfiltrates every terminal on the host, and used to
/// leave one `session.opened` line behind. And a `manage` entry that omits `cwd`, `args`, `path`
/// and `branch` records that something ran, not what.
#[tokio::test(flavor = "multi_thread")]
async fn the_audit_records_what_was_read_and_what_actually_ran() {
    let h = harness!("audit");
    let pane = h.pane_id();

    let viewer = h.token(Role::Readonly).await;
    let mut watching = h.connect(&viewer).await;
    until(&mut watching, "hello", 10).await;
    send(
        &mut watching,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut watching, "grid.reset", 15).await;
    send(&mut watching, json!({ "t": "unwatch", "pane": pane })).await;

    let writer = h.token(Role::Full).await;
    let mut driving = h.connect(&writer).await;
    until(&mut driving, "hello", 10).await;
    send(
        &mut driving,
        json!({ "t": "manage", "op": "pane.split", "at": pane, "direction": "right", "cwd": "/tmp" }),
    )
    .await;
    until(&mut driving, "managed", 15).await;

    // The `keys` form of `input` is herdr's key grammar, and probe #7 says that grammar includes
    // single characters — so a client that types a password one key at a time types it, and the
    // log is what an operator hands to somebody else during an investigation.
    send(
        &mut driving,
        json!({ "t": "input", "pane": pane, "keys": ["h", "u", "n", "t", "e", "r", "2"] }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let text = std::fs::read_to_string(Config::audit_path(h._state.path())).unwrap();
    let entries: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let of = |action: &str| -> Value {
        entries
            .iter()
            .find(|e| e["action"] == action)
            .unwrap_or_else(|| panic!("no {action} entry in {text}"))
            .clone()
    };

    let watch = of("watch");
    assert_eq!(watch["pane"], pane.as_str());
    assert_eq!(watch["role"], "readonly");
    assert_eq!(
        watch["detail"]["scrollback"], true,
        "history is the whole terminal"
    );
    assert_eq!(of("unwatch")["pane"], pane.as_str());

    let managed = of("manage");
    assert_eq!(managed["detail"]["op"], "pane.split");
    assert_eq!(managed["detail"]["cwd"], "/tmp", "{managed}");
    assert_eq!(managed["detail"]["direction"], "right", "{managed}");

    let typed = of("input");
    assert_eq!(typed["pane"], pane.as_str());
    assert_eq!(
        typed["detail"],
        json!({ "keys": 7 }),
        "the log records how much was typed, never what: {typed}",
    );
    assert!(
        !text.contains("hunter2"),
        "typed text reached the audit log in the clear",
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_pane_delivers_its_history_as_absolute_rows() {
    let h = harness!("history");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut socket, "grid.reset", 15).await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "seq 1 400\n" }),
    )
    .await;

    let history = until(&mut socket, "scrollback", 25).await;
    assert_eq!(history["pane"], pane.as_str());
    let rows = history["rows"].as_array().unwrap();
    assert!(!rows.is_empty(), "{history}");
    // Absolute ring indices, ascending — `row` is a u32 here rather than a viewport row.
    let indices: Vec<u64> = rows.iter().map(|r| r["row"].as_u64().unwrap()).collect();
    assert!(
        indices.windows(2).all(|w| w[0] < w[1]),
        "history rows are ordered"
    );
    assert_eq!(indices[0], history["from_top"].as_u64().unwrap());
    assert!(history["total_rows"].as_u64().unwrap() >= rows.len() as u64);
    assert!(history["complete"].is_boolean() && history["capped"].is_boolean());

    let text: String = rows
        .iter()
        .flat_map(|r| r["runs"].as_array().cloned().unwrap_or_default())
        .filter_map(|run| run["x"].as_str().map(str::to_string))
        .collect();
    assert!(text.contains("100"), "history did not carry the pane's output");
}

/// The columns a row's runs actually cover, `None` where a column is the right half of the
/// double-width glyph before it. This is the client's own reading of `w` (probe #210) and the
/// only honest way to ask whether a frame puts a wide glyph where a terminal does.
fn columns(runs: &Value) -> Vec<Option<char>> {
    let mut out = Vec::new();
    for run in runs.as_array().cloned().unwrap_or_default() {
        let w = run["w"].as_u64().unwrap_or(1);
        for ch in run["x"].as_str().unwrap_or("").chars() {
            out.push(Some(ch));
            for _ in 1..w {
                out.push(None);
            }
        }
    }
    out
}

/// The row as the client would build it: one entry per column, `None` where the column is the
/// right half of a wide cell, and each cell's `m` entry glued back onto its base.
fn clusters(runs: &Value) -> Vec<Option<String>> {
    let mut out = Vec::new();
    for run in runs.as_array().cloned().unwrap_or_default() {
        let w = run["w"].as_u64().unwrap_or(1);
        let marks = run["m"].as_array().cloned().unwrap_or_default();
        for (i, ch) in run["x"].as_str().unwrap_or("").chars().enumerate() {
            let mut cell = ch.to_string();
            cell.push_str(marks.get(i).and_then(Value::as_str).unwrap_or(""));
            out.push(Some(cell));
            for _ in 1..w {
                out.push(None);
            }
        }
    }
    out
}

fn cluster_text(cols: &[Option<String>]) -> String {
    cols.iter()
        .flatten()
        .cloned()
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn text_of(cols: &[Option<char>]) -> String {
    cols.iter().flatten().collect::<String>().trim_end().to_string()
}

/// **The seam between the live grid and the history under it, measured while a command is still
/// producing output.**
///
/// The operator, on a phone: *"scrolling panes seem to miss lines, ill do stuff like a git pull
/// script for a few dirs and docker compose up -d and it will scroll through but the history will
/// skip lines and then update. so there will be gaps in the data that will get filled."*
///
/// The client draws the two halves as one document with the grid pinned directly under the last
/// history row it holds — `SurfaceRows`: *"history runs [0, historyRows), the live viewport
/// follows it and is pinned to the bottom"*. That join is only true if the node's ring has every
/// row that has left the grid. It does not: the ring is filled by a poll whose cadence is sized
/// against herdr's thousand-row read cap rather than against what a reader can see, and the socket
/// then sits on a floor of its own before sending. For the span of both, the rows that scrolled off
/// the top of the grid are in neither half — missing from the surface entirely rather than blank —
/// and they arrive later in one batch, which is the gap that fills.
///
/// It is invisible on a desk, where the pane is matched to the view and the viewport is the grid.
/// On a phone it is the top of the screen: probe [#526](#) measured that pane's viewport holding 52
/// rows against a live grid of 30, so 22 rows of every frame are ring.
///
/// Every row is numbered, so the gap is counted rather than inferred: the last row the client has
/// been sent as history, against the first row of the grid it is being shown beside it.
#[tokio::test(flavor = "multi_thread")]
async fn the_history_a_reader_is_shown_under_the_grid_joins_onto_it() {
    let h = harness!("seam");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;

    // Roughly forty rows a second for ten seconds, which is the shape of a `git pull` over a few
    // directories rather than a burst: fast enough that the ring is always behind, slow enough
    // that it is never the thousand-row cap doing it.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane,
                "text": "for i in $(seq 1 400); do echo \"ROW $i\"; sleep 0.025; done\n" }),
    )
    .await;

    let number = |text: &str| -> Option<u64> { text.trim().strip_prefix("ROW ")?.trim().parse::<u64>().ok() };

    let mut grid: std::collections::BTreeMap<u64, String> = std::collections::BTreeMap::new();
    let mut history: std::collections::BTreeMap<u64, String> = std::collections::BTreeMap::new();
    let mut seams: Vec<i64> = Vec::new();

    let deadline = std::time::Instant::now() + Duration::from_secs(40);
    while std::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane.as_str() {
            continue;
        }
        match message["t"].as_str() {
            Some("grid.reset") => {
                grid.clear();
                for row in message["rows_data"].as_array().cloned().unwrap_or_default() {
                    grid.insert(row["row"].as_u64().unwrap_or(0), text_of(&columns(&row["runs"])));
                }
            }
            Some("grid.patch") => {
                for row in message["rows"].as_array().cloned().unwrap_or_default() {
                    grid.insert(row["row"].as_u64().unwrap_or(0), text_of(&columns(&row["runs"])));
                }
            }
            Some("scrollback") => {
                for row in message["rows"].as_array().cloned().unwrap_or_default() {
                    history.insert(row["row"].as_u64().unwrap_or(0), text_of(&columns(&row["runs"])));
                }
            }
            _ => continue,
        }

        // The last numbered row the client holds as history, and the first numbered row of the
        // grid it is being shown directly beneath it.
        let Some(below) = history.values().filter_map(|t| number(t)).max() else {
            continue;
        };
        let Some(above) = grid.values().filter_map(|t| number(t)).min() else {
            continue;
        };
        // Only while the command is still running: once it stops, the poll catches up and the
        // seam closes, which is the "gets filled" half of the report and not the defect.
        if above < 40 || below >= 395 {
            continue;
        }
        seams.push(above as i64 - below as i64 - 1);
    }

    assert!(!seams.is_empty(), "the command never produced a measurable seam");
    seams.sort_unstable();
    let samples = seams.len();
    let usual = seams[samples * 9 / 10];
    let worst = seams[samples - 1];
    eprintln!("KAMPRSEAM samples={samples} p90={usual} worst_gap={worst}");
    // The seam nine samples in ten, not the worst one. The worst is one late poll, and under a
    // loaded full suite one poll is late by a scheduler stall that has nothing to do with the
    // cadence: it reached 27 there while the p90 stayed at 9-15. Reinstating either half of the
    // defect moves the p90 itself: 68-70 with the two-second ring poll, 106-107 with the
    // three-second socket floor, against 158 rows on a real pane (probe #529).
    assert!(
        usual <= 24,
        "the client was shown {usual} rows of output joined onto history that does not continue \
         it in one sample in ten, over {samples} samples (worst {worst})",
    );
}

/// **A commit presses Enter, and Enter into a shell runs whatever line is sitting in it.**
///
/// `answer` reads the pane at the moment of the press for exactly this reason — *"a dialog that has
/// gone in the meantime answers nothing rather than pressing Enter into whatever replaced it"* —
/// and `answer.submit`, which is the half that actually commits, took no read at all. Its only gate
/// was which harness the pane is running, so a commit arriving after the dialog had gone wrote
/// right-arrow and Enter (#421) into whatever had the pane by then.
///
/// It arrives late by ordinary means rather than by a race: a client queues it across a dropped
/// socket and sends it on reconnect, measured at twenty seconds. The operator sees a command they
/// never submitted run, with nothing on screen connecting it to anything they did.
///
/// The mutation that must fail: commit on the harness name alone, and the pane runs the line.
#[tokio::test(flavor = "multi_thread")]
async fn a_commit_for_a_question_that_has_gone_presses_nothing_into_what_replaced_it() {
    let h = harness!("commit");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;

    // A pane the node will find commit keys for, with no dialog anywhere on it.
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    // A line sitting at the prompt, unsubmitted. Split so the screen shows the command and only
    // running it can put the bare word on a line of its own.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "echo KAMPR\"\"RAN" }),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    send(&mut socket, json!({ "t": "answer.submit", "pane": pane })).await;

    let refused = until_pane(&mut socket, "error", &pane, 20).await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap_or_default()
            .contains("no longer on the screen"),
        "a commit was accepted for a pane with no question on it: {refused}",
    );

    tokio::time::sleep(Duration::from_secs(2)).await;
    let read = h
        ._session
        .call(
            "pane.read",
            json!({ "pane_id": local, "source": "visible", "format": "text", "strip_ansi": true }),
        )
        .await;
    let screen = read["read"]["text"].as_str().unwrap_or_default().to_string();
    assert!(
        !screen.lines().any(|line| line.trim() == "KAMPRRAN"),
        "the commit ran the line the operator had not submitted:\n{screen}",
    );
}

/// Probe #210, end to end against a real herdr rather than against an idea of one: herdr spends
/// two columns on a double-width glyph and addresses the next glyph at col+2, so a frame that
/// spends one leaves a blank behind every wide character for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_wide_glyph_reaches_the_client_in_the_two_columns_herdr_gave_it() {
    let h = harness!("wide");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "printf '%s\\n' 'AB\u{65e5}\u{672c}\u{8a9e}CD' 'XY\u{1f680}ZW'\n" }),
    )
    .await;

    let mut grid: std::collections::HashMap<u64, Vec<Option<char>>> = std::collections::HashMap::new();
    let mut cjk = None;
    let mut emoji = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(25);
    while std::time::Instant::now() < deadline && (cjk.is_none() || emoji.is_none()) {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        let rows = match message["t"].as_str() {
            Some("grid.reset") => {
                grid.clear();
                message["rows_data"].clone()
            }
            Some("grid.patch") => message["rows"].clone(),
            _ => continue,
        };
        for row in rows.as_array().cloned().unwrap_or_default() {
            let cols = columns(&row["runs"]);
            grid.insert(row["row"].as_u64().unwrap_or(0), cols);
        }
        cjk = grid
            .values()
            .find(|c| text_of(c) == "AB\u{65e5}\u{672c}\u{8a9e}CD")
            .cloned();
        emoji = grid.values().find(|c| text_of(c) == "XY\u{1f680}ZW").cloned();
    }

    let cjk = cjk.expect("no row came back reading AB\u{65e5}\u{672c}\u{8a9e}CD");
    assert_eq!(cjk[2], Some('\u{65e5}'));
    assert_eq!(
        cjk[3], None,
        "column 3 is the other half of \u{65e5}, not a blank"
    );
    assert_eq!(cjk[4], Some('\u{672c}'), "herdr addresses this glyph at column 5");
    assert_eq!(cjk[6], Some('\u{8a9e}'), "and this one at column 7");
    assert_eq!(cjk[8], Some('C'), "and the text after them at column 9");

    let emoji = emoji.expect("no row came back reading XY\u{1f680}ZW");
    assert_eq!(
        emoji[2],
        Some('\u{1f680}'),
        "one astral glyph, not two surrogate halves"
    );
    assert_eq!(emoji[3], None);
    assert_eq!(emoji[4], Some('Z'));
}

/// Probe #223, end to end against a real herdr rather than against an idea of one: herdr's cell is
/// a grapheme, it keeps the marks on the base and addresses the next glyph at base + the cluster's
/// width — so an emulator that drops the mark loses it for good, because herdr never repaints a
/// cell it believes already matches.
#[tokio::test(flavor = "multi_thread")]
async fn a_combining_mark_reaches_the_client_riding_on_its_base() {
    let h = harness!("marks");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;
    let script = "printf '%b\\n' 'e\\u0301f'                   'ZZ\\U0001F468\\u200d\\U0001F469\\u200d\\U0001F467XY'                   'QQ\\U0001F1EC\\U0001F1E7XY'\n";
    send(&mut socket, json!({ "t": "input", "pane": pane, "text": script })).await;

    let accent = "e\u{301}";
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let flag = "\u{1F1EC}\u{1F1E7}";
    let mut grid: std::collections::HashMap<u64, Vec<Option<String>>> = std::collections::HashMap::new();
    let (mut marked, mut joined, mut flagged) = (None, None, None);
    let deadline = std::time::Instant::now() + Duration::from_secs(25);
    while std::time::Instant::now() < deadline && (marked.is_none() || joined.is_none() || flagged.is_none())
    {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        let rows = match message["t"].as_str() {
            Some("grid.reset") => {
                grid.clear();
                message["rows_data"].clone()
            }
            Some("grid.patch") => message["rows"].clone(),
            _ => continue,
        };
        for row in rows.as_array().cloned().unwrap_or_default() {
            grid.insert(row["row"].as_u64().unwrap_or(0), clusters(&row["runs"]));
        }
        let want = |t: &str| grid.values().find(|c| cluster_text(c) == t).cloned();
        marked = want(&format!("{accent}f"));
        joined = want(&format!("ZZ{family}XY"));
        flagged = want(&format!("QQ{flag}XY"));
    }

    let marked = marked.expect("no row came back reading e\u{301}f");
    assert_eq!(
        marked[0].as_deref(),
        Some(accent),
        "the accent rode in on its base"
    );
    assert_eq!(marked[1].as_deref(), Some("f"), "and f is still in column 1");

    let joined = joined.expect("no row came back reading ZZ<family>XY");
    assert_eq!(joined[2].as_deref(), Some(family), "one cell, not three emoji");
    assert_eq!(joined[3], None, "column 3 is the family's other half");
    assert_eq!(joined[4].as_deref(), Some("X"), "herdr addresses X at column 5");

    let flagged = flagged.expect("no row came back reading QQ<flag>XY");
    assert_eq!(
        flagged[2].as_deref(),
        Some(flag),
        "a flag is one cell of two columns"
    );
    assert_eq!(flagged[3], None);
    assert_eq!(flagged[4].as_deref(), Some("X"));
}

#[tokio::test(flavor = "multi_thread")]
async fn resync_repaints_every_watched_pane_and_unwatch_stops_one() {
    let h = harness!("resync");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;

    send(&mut socket, json!({ "t": "resync" })).await;
    until(&mut socket, "herd", 10).await;
    let repaint = until(&mut socket, "grid.reset", 15).await;
    assert_eq!(repaint["pane"], pane.as_str());

    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    // A frame the node had already sent when it read the `unwatch` is late, not a leak — dispatch
    // is sequential, so a pong sent after it is the client's proof that the unwatch has happened
    // and that anything arriving from here on was chosen after the pane was dropped. Without this
    // barrier the resync's own repaint, published a moment before, is counted as the leak.
    send(&mut socket, json!({ "t": "ping", "n": 8 })).await;
    until(&mut socket, "pong", 10).await;

    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "echo after-unwatch\n" }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    send(&mut socket, json!({ "t": "ping", "n": 9 })).await;

    let mut grids = 0;
    loop {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            break;
        };
        match message["t"].as_str() {
            Some("pong") => break,
            Some("grid.patch" | "grid.reset") => grids += 1,
            _ => {}
        }
    }
    assert_eq!(grids, 0, "an unwatched pane must stop streaming");
}

#[tokio::test(flavor = "multi_thread")]
async fn pane_preferences_are_stored_per_device() {
    let h = harness!("prefs");
    let mut first = h.connect(&h.token(Role::Full).await).await;
    let mut second = h.connect(&h.token(Role::Full).await).await;
    until(&mut first, "hello", 10).await;
    until(&mut second, "hello", 10).await;
    for socket in [&mut first, &mut second] {
        assert_eq!(
            until(socket, "prefs", 10).await["panes"],
            json!({}),
            "the greeting's prefs, before either device has stored any"
        );
    }
    let pane = h.pane_id();

    send(
        &mut first,
        json!({ "t": "prefs", "pane": pane, "prefs": { "zoom": 1.75, "follow": true } }),
    )
    .await;
    let saved = until(&mut first, "prefs", 10).await;
    assert_eq!(saved["panes"][&pane]["zoom"], 1.75);

    send(&mut second, json!({ "t": "prefs" })).await;
    let other = until(&mut second, "prefs", 10).await;
    assert_eq!(
        other["panes"],
        json!({}),
        "a second device does not inherit the first device's zoom"
    );
}

/// The `pending` path end to end.
///
/// The question itself is read off the screen and `source` says `"screen"` — the transcript
/// carries the call on the current Claude (#539) but nothing here reads its input back, and no
/// other harness has been measured writing one down at all (#42). This drives that with herdr's own
/// `pane.report_agent`: a real pane, a real blocked agent status, a real prompt on the screen.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_agent_pane_publishes_the_question_from_the_screen() {
    let h = harness!("pending");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;

    // Put a permission prompt on the screen, the way a harness would — **including the blank line
    // above the question**, which every real dialog has (#407) and which is what makes this test
    // independent of the machine it runs on. Without it the row above the question is the shell's
    // echo of this very command, and whether `question_above` joins that echo onto the question
    // turns on how wide the ambient `PS1` is (#406): at CI's 27 columns the echo does not wrap, so
    // it is one row, it is joined, and the assertion below reads back the whole command line; at
    // this desk's 35 it wraps to a two-character stub that `prose` happens to reject. Three of the
    // four prompt widths measured are red, and the one that passes does so by one character.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane,
                "text": "printf '\\nDo you want to make this edit?\\n\\n 1. Yes\\n 2. No\\n'\n" }),
    )
    .await;
    // **On the screen, not on the clock, and on both the screens the node reads.** A pane reported
    // blocked before its dialog has finished painting is a pane the node reads with no question on
    // it, and it retries a bounded twelve times over six seconds before it stops asking (#421's
    // `PENDING_ATTEMPTS`) — after which nothing re-arms it, because the status does not move
    // again. 1.2 s covered the paint on an idle box and not under sixteen spinners.
    assert!(
        drawn(&h, &local, "2. No", 60).await,
        "the dialog never reached the screen",
    );

    report(&h._session, &local, "blocked").await;
    until_herd(&h, &pane, "blocked").await;

    let pending = until_pane(&mut socket, "pending", &pane, 25).await;
    assert_eq!(pending["pane"], pane.as_str());
    assert_eq!(
        pending["source"], "screen",
        "the question is read off the screen, whatever the transcript carries (#42, #539)"
    );
    assert_eq!(pending["question"], "Do you want to make this edit?");
    let options = pending["options"].as_array().unwrap();
    assert_eq!(options.len(), 2);
    assert_eq!(options[0]["key"], "1");
    assert_eq!(options[0]["label"], "Yes");

    // And the press lands. Nothing covered the happy path of `answer` at all — only the two
    // refusals — while the report that found it was a chip that pressed and delivered nothing
    // (#414). The key goes on the end of a line the shell is already holding, so what arrives is
    // unambiguous: a bare `1` is a character the dialog above it already put on the screen.
    // `claude` takes no submit key (#413), so the line stays unexecuted where it can be read.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "echo kampr-answer-" }),
    )
    .await;
    // The line has to be on the pane before the key goes on the end of it, or what comes back is
    // the two in the other order and the assertion below reads a screen that never held the word.
    assert!(
        drawn(&h, &local, "echo kampr-answer-", 60).await,
        "the line the answer key lands on never reached the pane",
    );
    send(&mut socket, json!({ "t": "answer", "pane": pane, "key": "1" })).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut landed = false;
    while tokio::time::Instant::now() < deadline && !landed {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if !matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset")) {
            continue;
        }
        landed = message.to_string().contains("kampr-answer-1");
    }
    assert!(landed, "the key an answer carries never reached the pane's pty");

    // Leaving the blocked state clears the strip — the only way a client can know to drop it. A
    // blocked pane is read again on each frame, so the line typed above may republish the question
    // before the clear arrives.
    report(&h._session, &local, "idle").await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let cleared = loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !left.is_zero(),
            "leaving the blocked state never cleared the strip"
        );
        let pending = until_pane(&mut socket, "pending", &pane, left.as_secs().max(1)).await;
        if pending["question"].is_null() {
            break pending;
        }
    };
    assert!(cleared["options"].as_array().unwrap().is_empty());
}

/// The desk half of W9, against a real herdr: the name Kampr computes reaches herdr's own
/// metadata table and comes back on `pane.get` as `title` (probe #294).
///
/// **The read-back is the assertion, not the ack.** `pane.report_metadata` answers `ok` to a
/// report it silently dropped (probe #295), so a test that watched the call succeed would go green
/// against a reporter that never landed a single name.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_told_to_report_names_puts_one_on_the_pane_at_the_desk() {
    let h = harness!("naming-on", |config: &mut Config| {
        config.naming.report_to_herdr = true;
    });
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    // The workspace this harness creates is labelled `kampr`, and the harness leaves its pane at a
    // shell with no job in it — so the command section drops and the name is what is left. That
    // the name *follows* a job rather than latching on the first one read is
    // `kampr-core`'s `a_panes_command_is_re_read_on_every_sweep_because_a_job_starting_has_no_cue`,
    // which can move a process under the provider on demand where this cannot.
    let mut title = Value::Null;
    let mut saw: Vec<String> = Vec::new();
    // Longer than the provider's 30 s sweep: a prompt tool caught by the first read holds the name
    // until the next one.
    for _ in 0..180 {
        title = h._session.call("pane.get", json!({ "pane_id": local })).await["pane"]["title"].clone();
        if title == "kampr · bash" {
            break;
        }
        if let Some(said) = title.as_str()
            && saw.last().map(String::as_str) != Some(said)
        {
            saw.push(said.to_string());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(
        title, "kampr · bash",
        "pane.get said {title}; the names before it were {saw:?}"
    );

    // The same name goes in as a *token*, which is the only field herdr will sort its agents
    // sidebar on: the sortable builtins are `agent` and `status`, and `title` is not one of them.
    let pane = h._session.call("pane.get", json!({ "pane_id": local })).await;
    assert_eq!(
        pane["pane"]["tokens"][kampr_core::reporter::TOKEN],
        "kampr · bash",
        "pane.get said {pane}"
    );
}

/// The node half of the sidebar sort, end to end and through the config that gates it: two
/// settings on, a real herdr, and the desk put back on the way out.
///
/// **The clear is the half nothing can assert here**, because herdr will not say what view it is
/// holding — there is no `agent.view.get` and `agent.list` is untouched by the view (probe #296).
/// What this proves is that the whole path reaches a real herdr without being refused; that the
/// clear is *sent*, and sent exactly once and never by a node that set nothing, is
/// `kampr-core`'s `reporting.rs`.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_told_to_sort_a_desk_sorts_it_and_puts_it_back_on_the_way_out() {
    let h = harness!("desk-sort", |config: &mut Config| {
        config.naming.report_to_herdr = true;
        config.naming.sort_desk_agents = true;
    });
    assert!(
        h.node.config.naming.desk_agents().is_some(),
        "both settings on is the only combination that sorts anything"
    );
    // Long enough for the sweep that sets the view; a refusal would be a `warn!` and nothing else,
    // so the assertion that matters is the clear below going through on a herdr that took the set.
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.node.restore_desks().await;

    let again = h
        ._session
        .herdr()
        .clear_agent_view()
        .await
        .expect("herdr answers a clear");
    assert!(!again.active);
}

/// The same node with the setting left alone. Looking at somebody's herd writes nothing into it,
/// which is ADR 0002's invariant and the whole reason the other test needs a flag.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_nobody_asked_leaves_the_desk_exactly_as_it_found_it() {
    let h = harness!("naming-off");
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    // Long enough for several sweeps of a node that was going to report.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let got = h._session.call("pane.get", json!({ "pane_id": local })).await;
    assert!(got["pane"]["title"].is_null(), "{got}");
}

/// A forged `X-Forwarded-For` must not hand an attacker a fresh rate-limit bucket per guess. The
/// header is believed only from an address `trust_proxy` lists, and none is ever inferred.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_forwarded_header_does_not_buy_a_fresh_rate_limit_bucket() {
    let h = harness!("proxy");
    assert!(h.node.config.server.trust_proxy.is_empty(), "never inferred");

    let mut limited = false;
    for n in 0..24 {
        let (status, _) = post_as(
            &format!("{}/auth/pair", h.origin),
            &json!({ "code": "ZZZZ-ZZZZ", "device_name": "attacker" }),
            Some(&format!("10.0.0.{n}")),
        )
        .await;
        if status.contains("429") {
            limited = true;
            break;
        }
    }
    assert!(
        limited,
        "rotating X-Forwarded-For escaped the limiter, so the header was trusted"
    );
}

/// Own-TLS is the alternative to a reverse proxy: the node terminates it itself. It is only half
/// of what moves a node off Tier 0 — a certificate for a *hostname* is the other half — so this
/// proves the transport works and that HTTPS alone still buys no passkeys.
#[tokio::test(flavor = "multi_thread")]
async fn the_node_can_terminate_tls_itself() {
    let session = Session::start("tls").await;
    session
        .call("workspace.create", json!({ "label": "tls", "cwd": "/tmp" }))
        .await;

    let state = tempfile::tempdir().unwrap();
    let certified = rcgen::generate_simple_self_signed(vec!["kampr.test".into()]).unwrap();
    let cert = state.path().join("cert.pem");
    let key = state.path().join("key.pem");
    std::fs::write(&cert, certified.cert.pem()).unwrap();
    std::fs::write(&key, certified.signing_key.serialize_pem()).unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let mut config = Config::bootstrap("tlsnode");

    config.muffit.enabled = Some(false);
    // Nothing in this suite reaches the internet: the release check is the one thing in a
    // node that would, and a test that phoned GitHub would be one with a rate limit.
    config.update.check = false;
    config.server.bind = format!("127.0.0.1:{port}");
    config.server.origin = format!("https://kampr.test:{port}");
    config.server.tls.enabled = true;
    config.server.tls.cert = cert.display().to_string();
    config.server.tls.key = key.display().to_string();
    config.herdr.socket = session.socket.display().to_string();
    config.native.root = "/nowhere/native".into();
    config.save(&state.path().join("config")).unwrap();

    let node = Node::start(config, state.path()).await.unwrap();
    // A hostname *with* a certificate is Tier 1 — this is the rung Tier 0 cannot reach.
    assert_eq!(node.auth.tier().tier, 1);
    assert!(node.auth.tier().passkeys);
    assert_eq!(node.auth.tier().rp_id.as_deref(), Some("kampr.test"));

    let server = tokio::spawn(http::serve(node.clone()));
    tokio::time::sleep(Duration::from_millis(600)).await;

    let body = tls_get(port, "kampr.test", "/api/node").await;
    assert!(
        body.to_lowercase().contains("strict-transport-security"),
        "a node that has TLS should say so: {body}"
    );
    assert!(body.contains("\"tier\":1"), "{body}");
    assert!(body.contains("\"passkeys\":true"), "{body}");
    assert!(body.contains("tlsnode"), "{body}");
    server.abort();
}

/// A minimal HTTPS GET that pins the node's own self-signed certificate.
async fn tls_get(port: u16, host: &str, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _ = rustls::crypto::ring::default_provider().install_default();

    #[derive(Debug)]
    struct TrustTheNode;
    impl rustls::client::danger::ServerCertVerifier for TrustTheNode {
        fn verify_server_cert(
            &self,
            _e: &rustls::pki_types::CertificateDer<'_>,
            _i: &[rustls::pki_types::CertificateDer<'_>],
            _n: &rustls::pki_types::ServerName<'_>,
            _o: &[u8],
            _t: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _m: &[u8],
            _c: &rustls::pki_types::CertificateDer<'_>,
            _d: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _m: &[u8],
            _c: &rustls::pki_types::CertificateDer<'_>,
            _d: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            rustls::crypto::ring::default_provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(TrustTheNode))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string()).unwrap();
    let mut tls = connector
        .connect(server_name, stream)
        .await
        .expect("tls handshake");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
    tls.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let _ = tls.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).to_string()
}

// ---------------------------------------------------------------------------
// Binding before herdr, and making an outage visible.
// ---------------------------------------------------------------------------

/// Serves on a listener the caller already owns and hands back the origin.
async fn serve_config(
    config: Config,
    state: &tempfile::TempDir,
) -> (Arc<Node>, String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut config = config;
    config.server.bind = format!("127.0.0.1:{port}");
    config.server.origin = format!("http://127.0.0.1:{port}");
    config.save(&state.path().join("config")).unwrap();
    let origin = config.origin();
    let node = Node::start(config, state.path())
        .await
        .expect("the node must start");
    let server = tokio::spawn({
        let app = http::router(node.clone());
        async move {
            let _ = http::serve_on(listener, app).await;
        }
    });
    (node, origin, server)
}

async fn pair(node: &Arc<Node>, origin: &str) -> String {
    let pairing = node
        .auth
        .create_pairing(Role::Full, kampr_auth::Delivery::Console)
        .await
        .unwrap();
    if !pairing.armed {
        assert!(node.auth.arm_pairing(&pairing.code).await.unwrap());
    }
    let body = json!({ "code": pairing.code, "device_name": "integration" });
    post(&format!("{origin}/auth/pair"), &body).await["token"]
        .as_str()
        .expect("a token")
        .to_string()
}

async fn open(origin: &str, token: &str) -> Socket {
    let url = origin.replacen("http", "ws", 1) + "/ws";
    let mut request = tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        format!("kampr.token.{token}").parse().unwrap(),
    );
    tokio_tungstenite::connect_async(request)
        .await
        .expect("upgrade")
        .0
}

/// The whole point of task 1: with no herdr at all the node still binds, still serves, and still
/// says *why* the herd is empty. It used to spend 30 s refusing connections and then exit.
#[tokio::test(flavor = "multi_thread")]
async fn the_port_is_bound_before_herdr_is_needed() {
    let state = tempfile::tempdir().unwrap();
    let mut config = Config::bootstrap("lonely");
    config.muffit.enabled = Some(false);
    // Nothing in this suite reaches the internet: the release check is the one thing in a
    // node that would, and a test that phoned GitHub would be one with a rate limit.
    config.update.check = false;
    config.herdr.socket = state.path().join("nothing-here.sock").display().to_string();
    config.native.root = state.path().join("native").display().to_string();
    // Only the configured session, which does not exist. Otherwise this node discovers every
    // other test's throwaway herd and the herd is not empty for reasons that are not the point.
    config.herdr.sessions = Some(Vec::new());

    let started = tokio::time::Instant::now();
    let (node, origin, server) = serve_config(config, &state).await;
    // 15 s, not 5: the budget must clear a full-suite run (measured 5.8 s on one) while staying
    // far below the 30 s the herdr-wait this test exists to refuse used to spend.
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "Node::start must not wait on herdr, took {:?}",
        started.elapsed()
    );

    let (status, body) = get(&format!("{origin}/api/node"), None).await;
    assert!(status.contains("200"), "{status}");
    assert_eq!(body["node_name"], "lonely");

    let token = pair(&node, &origin).await;
    let mut socket = open(&origin, &token).await;
    until(&mut socket, "hello", 10).await;
    let herd = until(&mut socket, "herd", 10).await;
    assert_eq!(herd["panes"].as_array().unwrap().len(), 0, "an empty herd");
    assert_eq!(herd["nodes"][0]["online"], false, "and it says it is offline");
    assert!(
        herd["nodes"][0]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("nothing-here.sock")),
        "the node must say why: {}",
        herd["nodes"][0]
    );
    assert!(
        herd["nodes"][0]["herdr_version"].is_null(),
        "no version was ever learned"
    );
    server.abort();
}

/// Probe #70: stopping herdr under a live watcher produced no error and left `online` true. Both
/// documented codes now fire, and the herd comes back on its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_herdr_outage_reaches_the_client_and_recovers() {
    let h = harness!("outage");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;

    h._session.stop().await;

    let mut saw_unavailable = false;
    let mut saw_node_offline = false;
    let mut saw_offline_node = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline && !(saw_unavailable && saw_node_offline && saw_offline_node)
    {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        match message["t"].as_str() {
            // **Both name the node they are about.** Without that a client has nothing to decide
            // with and shows every outage as a modal strip over whatever screen is open — so a
            // node the operator is not looking at interrupts a pane on a different one, on a
            // phone. The node cannot know which pane is on screen; naming itself is what lets the
            // client know whether this is the thing in the operator's hands or the herd.
            Some("error") => match message["code"].as_str() {
                Some("herdr_unavailable") => {
                    saw_unavailable = true;
                    assert!(
                        message["node"].as_str().is_some_and(|n| !n.is_empty()),
                        "herdr_unavailable named no node: {message}"
                    );
                }
                Some("node_offline") => {
                    saw_node_offline = true;
                    assert!(
                        message["node"].as_str().is_some_and(|n| !n.is_empty()),
                        "node_offline named no node: {message}"
                    );
                }
                _ => {}
            },
            Some("herd.patch") => {
                saw_offline_node |= message["changed"]["nodes"]
                    .as_array()
                    .is_some_and(|nodes| nodes.iter().any(|n| n["online"] == false));
            }
            _ => {}
        }
    }
    assert!(saw_unavailable, "an outage must produce herdr_unavailable");
    assert!(saw_node_offline, "and node_offline");
    assert!(saw_offline_node, "and flip herd.nodes[].online");

    h._session.respawn().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut back = false;
    while tokio::time::Instant::now() < deadline && !back {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        back = match message["t"].as_str() {
            Some("herd") => message["nodes"][0]["online"] == true,
            Some("herd.patch") => message["changed"]["nodes"]
                .as_array()
                .is_some_and(|nodes| nodes.iter().any(|n| n["online"] == true)),
            _ => false,
        };
    }
    assert!(back, "the node must come back online on its own");
}

/// How the herdr went away, which is the whole difference between the two tests below.
enum Outage {
    /// `server.stop`, which unlinks the socket on its way out.
    Clean,
    /// SIGKILL, which leaves the socket file on disk with nothing listening on it (#427).
    Killed,
}

/// The node is up, herdr is not, and the operator taps New. Probe #324 says one spawn spelling
/// starts either kind of server and #325 says racing it is harmless, so the op starts the herdr it
/// needs rather than refusing — and waits for an answered call, which per #326 is the only thing
/// that means the herdr it just started can serve the op.
async fn a_manage_op_wakes_the_herdr(h: &Harness, outage: Outage, label: &str) {
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let node = h.node.node_id().to_string();

    match outage {
        Outage::Clean => h._session.stop().await,
        Outage::Killed => h._session.kill().await,
    }
    assert!(
        h.offline(20).await,
        "the node never noticed its herdr had gone, so this proves nothing"
    );

    let created = ok(
        &mut socket,
        json!({ "t": "manage", "op": "workspace.create", "node": node,
                "label": label, "cwd": "/tmp" }),
        30,
    )
    .await;

    // The ack is not the claim. Herdr is answering again, and it is holding the workspace the op
    // said it made — a `managed{ok}` for a workspace nothing has is exactly the shape of #233.
    let snapshot = h._session.herdr().snapshot().await.expect("herdr answers again");
    assert!(
        snapshot
            .workspaces
            .iter()
            .any(|w| w.label.as_deref() == Some(label)),
        "the woken herdr does not have the workspace the op acked: {created}"
    );
}

/// The rarely-visited host, stopped the way a person stops one.
#[tokio::test(flavor = "multi_thread")]
async fn a_manage_op_on_a_node_whose_herdr_is_stopped_starts_it_rather_than_refusing() {
    let h = harness!("wake");
    a_manage_op_wakes_the_herdr(&h, Outage::Clean, "woken").await;
}

/// **The rung an actual reboot lands on**, and the one the test above cannot reach: its `stop()`
/// waits for the socket to disappear, so it only ever exercises the clean path. A machine that
/// went down hard comes back with `herdr.sock` still on disk and nothing behind it — probe #427
/// measured that `herdr session list --json` still reports `running: false` there, because herdr
/// decides that **by connecting, not by `stat`**, and that a detached server takes the stale path
/// over in 54 ms. So a stale socket is not a herdr, and `wake()` must not read it as one.
#[tokio::test(flavor = "multi_thread")]
async fn a_manage_op_over_a_stale_herdr_socket_starts_it_rather_than_refusing() {
    let h = harness!("stale");
    a_manage_op_wakes_the_herdr(&h, Outage::Killed, "revived").await;
}

/// Kampr must not start a herdr nobody asked it to. Watching, polling and reconnecting are not
/// requests; only a manage op is.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_left_alone_never_starts_the_herdr_it_is_missing() {
    let h = harness!("no-wake");
    h._session.stop().await;
    assert!(h.offline(20).await, "the node never noticed the outage");

    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(
        !h._session.socket.exists(),
        "the node started herdr on its own, with nobody asking for anything"
    );
}

// ---------------------------------------------------------------------------
// Every session on the host.
// ---------------------------------------------------------------------------

/// A named session is a separate herdr server, so it is a separate node — not an invisible one.
#[tokio::test(flavor = "multi_thread")]
async fn every_herdr_session_on_the_host_is_its_own_node() {
    let first = Session::start("multi-a").await;
    let second = Session::start("multi-b").await;
    first
        .call("workspace.create", json!({ "label": "one", "cwd": "/tmp" }))
        .await;
    second
        .call("workspace.create", json!({ "label": "two", "cwd": "/tmp" }))
        .await;

    let state = tempfile::tempdir().unwrap();
    let mut config = Config::bootstrap("multinode");
    config.muffit.enabled = Some(false);
    // Nothing in this suite reaches the internet: the release check is the one thing in a
    // node that would, and a test that phoned GitHub would be one with a rate limit.
    config.update.check = false;
    config.herdr.socket = first.socket.display().to_string();
    config.native.root = "/nowhere/native".into();
    config.herdr.sessions = Some(vec![second.name.clone()]);
    let (node, origin, server) = serve_config(config, &state).await;

    let base = node.config.node_id.clone();
    let extra = format!("{base}.{}", second.name);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < deadline {
        let herd = node.herd();
        if herd.nodes.len() == 2
            && herd.panes.iter().any(|p| p.node_id == extra)
            && herd.panes.iter().any(|p| p.node_id == base)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let token = pair(&node, &origin).await;
    let mut socket = open(&origin, &token).await;
    until(&mut socket, "hello", 10).await;
    let mut herd = until(&mut socket, "herd", 10).await;
    let both = |herd: &Value| {
        [base.as_str(), extra.as_str()].iter().all(|id| {
            herd["nodes"]
                .as_array()
                .is_some_and(|n| n.iter().any(|n| n["id"] == *id))
                && herd["panes"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|p| p["node_id"] == *id))
        })
    };
    for _ in 0..60 {
        if both(&herd) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(&mut socket, json!({ "t": "resync" })).await;
        herd = until(&mut socket, "herd", 10).await;
    }

    let ids: Vec<String> = herd["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert!(
        ids.contains(&base),
        "the configured session keeps the bare node id: {ids:?}"
    );
    assert!(
        ids.contains(&extra),
        "the second session is its own node: {ids:?}"
    );

    let panes: Vec<String> = herd["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_string())
        .collect();
    assert!(
        panes.iter().any(|p| p.starts_with(&format!("{base}/"))),
        "the first session's panes: {panes:?}"
    );
    assert!(
        panes.iter().any(|p| p.starts_with(&format!("{extra}/"))),
        "the second session's panes: {panes:?}"
    );

    // Ids from two sessions must be distinguishable, and a pane must be driven on its own herdr.
    let target = panes
        .iter()
        .find(|p| p.starts_with(&format!("{extra}/")))
        .unwrap()
        .clone();
    send(&mut socket, json!({ "t": "watch", "pane": target })).await;
    let reset = until(&mut socket, "grid.reset", 20).await;
    assert_eq!(reset["pane"], target.as_str());

    // Dropping a session takes its node down without taking the herd with it. Its socket going is
    // seen at once, so the node usually leaves the herd as a stopped session does (#465) before
    // its provider has had a chance to call it offline; either is the node down.
    second.stop().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut fell_over = false;
    while tokio::time::Instant::now() < deadline && !fell_over {
        fell_over = node.herd().nodes.iter().all(|n| n.id != extra || !n.online);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(fell_over, "the second session going away is one node down");
    assert!(
        node.herd().nodes.iter().any(|n| n.id == base && n.online),
        "and never the first"
    );
    server.abort();
}

// ---------------------------------------------------------------------------
// Observing at the PTY's real width.
// ---------------------------------------------------------------------------

/// Probe #68/#84. In a headless session the PTY does not follow the layout rect, so observing at
/// the rect crops every row. The width is derived from what `pane.read visible` renders instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_split_pane_is_observed_at_the_pty_width_not_the_rect() {
    let h = harness!("ptywidth");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    // A line far wider than either rect, so the PTY's own wrap width is on the screen.
    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": "clear; printf '%.0s#' $(seq 1 400); echo\n" }),
        )
        .await;
    let pty = filled_width(&h._session, &local).await;

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    await_grid_at(&mut socket, &pane, pty).await;

    let rect_before = rect_width(&h._session, &local).await;
    h._session
        .call(
            "pane.split",
            json!({ "target_pane_id": local, "direction": "right" }),
        )
        .await;
    let rect_after = a_halved_rect(&h._session, &local, rect_before).await;
    assert!(
        rect_after < rect_before,
        "the split must have halved the rect: {rect_before} -> {rect_after}"
    );
    assert_eq!(
        widest_rendered_row(&h._session, &local).await,
        pty,
        "probe #68: the PTY did not follow the rect"
    );

    // The node must follow the PTY, not the rect it was just handed.
    await_grid_at(&mut socket, &pane, pty).await;
}

/// The rect after a split, waited for. A split is a request to herdr and the layout it produces
/// arrives on herdr's own clock; three seconds covered that on an idle box, and the assertion
/// that follows is about what the *PTY* did once the rect moved, which is nothing at all until it
/// has. The give-up returns the last rect it saw so the assertion still names the failure.
async fn a_halved_rect(session: &Session, pane: &str, was: u16) -> u16 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut rect = was;
    while tokio::time::Instant::now() < deadline {
        rect = rect_width(session, pane).await;
        if rect < was {
            return rect;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    rect
}

/// Probe #211. The width prober can prove a width nothing ever wrapped at, and the proof used to
/// be sticky. A screen of double-width glyphs is the sharpest case: every row is the PTY's width
/// in columns and half of it in characters, so counting characters called the pane half as wide
/// as it is, and the stream was restarted at that width and stayed there.
///
/// What is asserted is the contract rather than a number — the node must never stream narrower
/// than the PTY. A wrap made by a wide glyph cannot say whether the last column was used or was
/// too narrow to hold one, so a screen with nothing but wide glyphs on it is allowed to read one
/// column wide; it is never allowed to read narrow.
#[tokio::test(flavor = "multi_thread")]
async fn a_screen_of_wide_glyphs_is_not_streamed_at_half_the_pty_width() {
    let h = harness!("cjkwidth");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": "clear; printf '%.0s#' $(seq 1 400); echo\n" }),
        )
        .await;
    let pty = filled_width(&h._session, &local).await;

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    await_grid_at(&mut socket, &pane, pty).await;

    // The phases #211 was driven through, ending on the one that has no ASCII wrap left on it.
    for phase in [
        "clear; for i in $(seq 1 60); do printf '\\r'; printf '=%.0s' $(seq 1 $i); done; echo\n",
        "clear; seq 1 3000\n",
        "clear; printf '%.0s\u{65e5}' $(seq 1 200); echo\n",
    ] {
        h._session
            .call("pane.send_text", json!({ "pane_id": local, "text": phase }))
            .await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    // Four width polls with nothing but wide glyphs on the screen, and then a fresh watch, which
    // repaints from the pane as it is now (probe #209) and so carries the width the node has
    // settled on rather than the one it started at.
    let narrow = drain_resets(&mut socket, &pane, Duration::from_secs(12)).await;
    assert!(
        narrow.iter().all(|&cols| cols >= pty),
        "the node streamed a {pty}-column pane at {narrow:?}"
    );

    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    let after = until_pane(&mut socket, "grid.reset", &pane, 30).await["cols"]
        .as_u64()
        .unwrap() as u16;
    assert_eq!(
        after, pty,
        "a pane of wide glyphs came back at {after} columns against a PTY of {pty}"
    );
}

/// The residual of [#218](#), measured out (probe #220): a screen of nothing but wide glyphs
/// reads *identically* on a grid of `2n` and one of `2n + 1` — the same rows and the same logical
/// line, byte for byte at 92 columns and at 93 — because half a glyph will not sit in the last
/// column. So the break cannot settle its own width, and an even-width pane was streamed a column
/// wide for as long as the CJK stayed on it. It does not have to settle it: the ASCII this pane
/// wrapped a moment earlier did, and a break the standing proof agrees with confirms that width
/// rather than widening it.
#[tokio::test(flavor = "multi_thread")]
async fn an_even_width_pane_of_wide_glyphs_keeps_the_width_its_wrap_proved() {
    let h = harness!("cjkeven");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    control_cols(&h._session, &local, 92).await;

    // A prompt short enough to leave the bottom of the screen alone. An interactive prompt comes
    // back from `recent_unwrapped` glued to the blanks around it as one logical line no set of
    // rows rebuilds, and the walk stops at the bottom-most line it cannot rebuild — so the whole
    // reading measures nothing and neither rule is exercised.
    for line in ["exec /bin/sh\n", "PS1='$ '\n", "clear\n"] {
        typed(&h._session, &local, line).await;
    }
    for _ in 0..4 {
        typed(&h._session, &local, "printf '%.0s#' $(seq 1 400); echo\n").await;
    }
    let pty = filled_width(&h._session, &local).await;
    assert_eq!(pty, 92, "the controller left the PTY at an even width");

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    await_grid_at(&mut socket, &pane, pty).await;

    // Enough wide-glyph lines to push every ASCII row out of the read window: one unambiguous
    // break left in it settles the width on its own and proves nothing about the ambiguous ones.
    typed(&h._session, &local, "clear\n").await;
    for _ in 0..8 {
        typed(&h._session, &local, "printf '%.0s\u{65e5}' $(seq 1 200); echo\n").await;
    }
    tokio::time::sleep(Duration::from_secs(6)).await;

    let widths = drain_resets(&mut socket, &pane, Duration::from_secs(12)).await;
    assert!(
        widths.iter().all(|&cols| cols == pty),
        "the node moved a {pty}-column pane to {widths:?}"
    );

    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    let after = until_pane(&mut socket, "grid.reset", &pane, 30).await["cols"]
        .as_u64()
        .unwrap() as u16;
    assert_eq!(
        after, pty,
        "a pane of wide glyphs came back at {after} columns against a PTY of {pty}"
    );
}

/// The one op that reshapes a pane knows the width it asked for, and until it said so the node
/// went on streaming the pane at the width it had *inferred* — a measurement only a wrap can
/// repeat (probe #84). A full-screen agent draws no wrap, so nothing re-proved the new width and
/// every client went on laying out the old one until the agent printed a message long enough to
/// wrap. That is the report: "match this view works, but it doesn't horizontally update until a
/// message goes through, so typing a prompt ends up typing off the visible cols."
///
/// **The screen is cleared before the resize on purpose.** Herdr reflows what is already on the
/// pane when the PTY moves, so a pane with a wrapped line still on it re-proves its own width on
/// the very next poll and would pass this test with the defect restored. A cleared prompt is what
/// the width walk sees on an agent's screen: nothing to measure, and a stale proof standing.
#[tokio::test(flavor = "multi_thread")]
async fn a_resized_pane_is_streamed_at_the_width_it_was_given_before_anything_wraps_again() {
    let h = harness!("sizedcols");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    // **No shell on the pane at all.** The probe line used to be typed at the operator's own login
    // prompt, and that shell loads ble.sh, which re-renders the accepted command line on its own
    // schedule — under load it repaints over whatever was drawn, and a `PS1` set in one burst with
    // the `exec` in front of it is one multi-line buffer the editor is still holding rather than
    // two commands it ran. A painter draws the probe and takes it away again with nothing else
    // ever touching the screen, which is also a *closer* reading of the case this test is about:
    // an agent's pane with nothing on it to measure.
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut socket, &pane, &local).await;

    // 400 `#` cannot fit on one row of any plausible pane, so what reaches the screen is a wrap.
    paint_screen(&mut socket, &pane, &"#".repeat(400)).await;
    let before = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, before).await;

    // Now take the wrap away, and wait for it to be gone rather than allowing a fixed moment for
    // it: herdr reflows what is on the pane when the PTY moves, so a wrap still standing when the
    // resize lands re-proves the new width on the next poll and this test passes with the defect
    // restored. What is left is a prompt no set of rows rebuilds and no line that spans two of
    // them, which is exactly the reading that measures nothing.
    paint_screen(&mut socket, &pane, "").await;
    a_screen_with_no_wrap_on_it(&h._session, &local).await;

    let wider = before + 24;
    let taller = viewport_rows(&h._session, &local).await + 1;

    send(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": wider, "rows": taller }),
    )
    .await;

    // The ack and the grid are collected in one pass: the width the node adopts is pushed the
    // moment the resize lands, so it can arrive either side of the ack.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut ack = None;
    let mut widths = Vec::new();
    while tokio::time::Instant::now() < deadline && (ack.is_none() || !widths.contains(&wider)) {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "managed" && message["op"] == "pane.size" {
            ack = Some(message);
            continue;
        }
        if message["t"] == "grid.reset" && message["pane"] == pane {
            widths.push(message["cols"].as_u64().unwrap_or(0) as u16);
        }
    }
    let ack = ack.expect("no managed ack for pane.size");
    assert_eq!(ack["ok"], json!(true), "{ack}");

    // **The environment half, and it is asked separately so a failure names the right half.**
    // Columns are reported by nothing anywhere (#221) and rows are the half herdr answers
    // honestly (#84), so the rows landing is the only evidence the claim took at all — it is what
    // `size_pane` itself decides `kept` by, and the wire does not carry that. Without this, a
    // resize herdr never applied read as the node refusing to stream a width it was never given.
    let landed = viewport_rows(&h._session, &local).await;
    assert_eq!(
        landed, taller,
        "herdr never took the resize: the pane is {landed} rows, not {taller}, so there is no \
         width for the node to have adopted"
    );

    // The clause the whole test turns on: nothing on this pane has wrapped since the resize, so
    // the only thing that could have carried the new width is the resize itself.
    let widest = widest_rendered_row(&h._session, &local).await;
    assert!(
        widest < before,
        "the pane printed a {widest}-column row, which re-proves its own width and makes this \
         test worthless"
    );
    assert!(
        widths.contains(&wider),
        "a pane resized to {wider} columns was still streamed at {widths:?}"
    );
}

/// Waits until the node has settled on `cols` for this pane, read off the herd it publishes.
///
/// **Not a `grid.reset`.** A reset is what a stream re-opening produces, so waiting for one is
/// waiting for the node to have *guessed wrong first*: the first observe is sized from the layout
/// rect and a proof that disagrees restarts it. A pane whose rect already equals its PTY — which
/// is every pane herdr spawns at its layout width rather than at the headless 120 and then
/// reflows (#452) — is guessed right, streams one reset before anything is painted on it, and never
/// produces another. The claim this stands in for is the baseline the resize below moves off:
/// the width the node is streaming at, which the herd carries.
/// **The release nobody sent.**
///
/// A matched hold is claimed by a terminal view and let go when that view closes — but a closed
/// laptop, a crashed tab and a dropped link never send the closing half. So the hold is owned by
/// the websocket rather than by anything the client remembers to do, and this drops the socket
/// without a word to prove it: no `release`, no close frame, just a client that stops being there.
///
/// The wrap is not decoration. A width is proved by a wrap and by nothing else (#84, #221), so a
/// pane that has never wrapped has no geometry honest enough to put back and the node deliberately
/// records none — this is what makes the restore possible at all. See
/// [ADR 0013](../../../../docs/adr/0013-a-standing-intent-to-match-the-view.md).
#[tokio::test(flavor = "multi_thread")]
async fn a_matched_pane_is_put_back_when_the_socket_holding_it_stops_answering() {
    let h = harness!("matchdrop");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut socket, &pane, &local).await;
    paint_screen(&mut socket, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;

    let wider = found_cols + 24;
    let taller = (found_rows + 3).max(30);
    let ack = ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": wider, "rows": taller, "mode": "match" }),
        30,
    )
    .await;
    assert_eq!(ack["held"], json!(true), "{ack}");
    assert_eq!(ack["matched"], json!(true), "{ack}");
    // The ack says what it will put back, or says nothing — never a rect, which is fiction (#68).
    assert_eq!(
        (&ack["found_cols"], &ack["found_rows"]),
        (&json!(found_cols), &json!(found_rows)),
        "the ack does not say what the release will put back: {ack}",
    );
    assert!(
        rows_settle_at(&h._session, &local, taller, 20).await,
        "the match never landed, so there is nothing for the release to undo; the pane is {} rows",
        viewport_rows(&h._session, &local).await,
    );

    // No goodbye. The socket simply stops.
    drop(socket);

    assert!(
        rows_settle_at(&h._session, &local, found_rows, 45).await,
        "a pane held at the size of a window nobody is looking at any more was left there; it is \
         {} rows and it was found at {found_rows}",
        viewport_rows(&h._session, &local).await,
    );
}

/// **A pane switch is an `unwatch`, and it must not be a release.**
///
/// The operator, on the wasm desktop: *"sometimes switching to a pane does not resize, so i end up
/// with an itty bitty view of something that was previously large"*. The two halves of the lease
/// were written a day apart with opposite ideas of how long it lives. The node let it go the
/// moment the pane stopped being watched — and a pane switch unwatches the pane being left
/// ([`AppState.go`]) — while the client goes on holding the pane in `MatchHolds` for
/// `MATCH_LINGER_MS`, which is exactly what stops a switch away and back writing two geometries
/// onto two panes and bouncing them. So coming back inside the linger found a pane the node had
/// already put back, and a client that knew it was still held and therefore asked for nothing.
///
/// ADR 0013 point 1 is unambiguous about which side is wrong: the lease is owned by the socket,
/// and *"a closed laptop is a socket that stops answering — that is what ends the hold rather
/// than anything the client remembered to send"*. A watch is not a socket. The client's release
/// is what ends a matched hold, the socket dropping is its ceiling, and
/// [`a_matched_pane_is_put_back_when_the_socket_holding_it_stops_answering`] is that ceiling
/// proved.
///
/// The client sends no second claim here on purpose. That is the whole defect: `MatchHolds.claim`
/// short-circuits a pane already held at exactly this grid, because a re-claim supersedes the
/// controller and herdr shows the desk's own geometry in the gap.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_the_operator_switched_away_from_and_came_back_to_is_still_held_at_their_view() {
    let h = harness!("matchswitch");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut socket, &pane, &local).await;
    paint_screen(&mut socket, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;

    let matched_rows = (found_rows + 3).max(30);
    let ack = ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": found_cols + 24, "rows": matched_rows, "mode": "match" }),
        30,
    )
    .await;
    assert_eq!(ack["matched"], json!(true), "{ack}");
    assert!(
        rows_settle_at(&h._session, &local, matched_rows, 20).await,
        "the match never landed, so there is nothing for the switch to lose; the pane is {} rows",
        viewport_rows(&h._session, &local).await,
    );

    // The operator goes to look at another pane, then comes back. On the same socket, because it
    // is the same operator at the same window: this is a screen change, not a disconnection.
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;

    assert!(
        rows_stay_at(&h._session, &local, matched_rows, 20).await,
        "a pane switch let the operator's matched hold go, so they came back to a pane at its own \
         geometry with a client that believed it was still held and asked for nothing; the pane is \
         {} rows and the view is {matched_rows}",
        viewport_rows(&h._session, &local).await,
    );
}

/// The other half of the rule, and the half that answers #298: a release puts the pane back
/// **only** if the pane is still the shape this hold made it. Something else deliberately moving
/// it — the operator through the panel, another client, herdr — is the last word, and a viewer
/// closing a window it had open must not undo that behind them.
#[tokio::test(flavor = "multi_thread")]
async fn a_matched_pane_something_else_resized_is_left_where_that_resize_left_it() {
    let h = harness!("matchkeep");
    let token = h.token(Role::Full).await;
    let mut viewer = h.connect(&token).await;
    until(&mut viewer, "hello", 10).await;
    until(&mut viewer, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut viewer, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut viewer, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut viewer, &pane, &local).await;
    paint_screen(&mut viewer, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;

    let matched_rows = (found_rows + 3).max(30);
    ok(
        &mut viewer,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": found_cols + 24, "rows": matched_rows, "mode": "match" }),
        30,
    )
    .await;

    // The panel, from somewhere else, asking for a size by name. It supersedes the hold, and the
    // geometry it left is the one the pane keeps.
    let mut panel = h.connect(&token).await;
    until(&mut panel, "hello", 10).await;
    let deliberate = matched_rows + 7;
    let sized = ok(
        &mut panel,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": found_cols + 8, "rows": deliberate }),
        30,
    )
    .await;
    assert_eq!(
        sized["kept"],
        json!(true),
        "the panel's resize did not land: {sized}"
    );

    drop(viewer);

    assert!(
        rows_stay_at(&h._session, &local, deliberate, 20).await,
        "a viewer closing a window undid a resize somebody asked for by name; the pane is {} rows",
        viewport_rows(&h._session, &local).await,
    );
}

/// **Newest holder wins, and the earlier one does not fight back or take the later one with it.**
///
/// *"you might have something open on your phone but also on your desktop, if you switch between
/// the two and both are set to 'match view' that's kind of expected."* So the second viewer's claim
/// displaces the first's, the first's release lands on nothing when it eventually happens, and the
/// geometry the *pane* was found at — not the first viewer's — is what the last one out puts back.
#[tokio::test(flavor = "multi_thread")]
async fn the_newest_viewer_wins_the_pane_and_the_last_one_out_puts_the_pane_itself_back() {
    let h = harness!("matchtwo");
    let token = h.token(Role::Full).await;
    let mut desk = h.connect(&token).await;
    until(&mut desk, "hello", 10).await;
    until(&mut desk, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut desk, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut desk, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut desk, &pane, &local).await;
    paint_screen(&mut desk, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;

    let desk_rows = (found_rows + 3).max(30);
    ok(
        &mut desk,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": found_cols + 24, "rows": desk_rows, "mode": "match" }),
        30,
    )
    .await;
    assert!(
        rows_settle_at(&h._session, &local, desk_rows, 20).await,
        "the first match never landed"
    );

    // A second window on the same pane, and it is the one being looked at now.
    let mut second = h.connect(&token).await;
    until(&mut second, "hello", 10).await;
    let second_rows = desk_rows + 6;
    let took = ok(
        &mut second,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": found_cols + 40, "rows": second_rows, "mode": "match" }),
        30,
    )
    .await;
    // It carries the *pane's* own geometry forward rather than re-reading one the first viewer set.
    assert_eq!(
        (&took["found_cols"], &took["found_rows"]),
        (&json!(found_cols), &json!(found_rows)),
        "the handover took the first viewer's size for the pane's own: {took}",
    );
    assert!(
        rows_settle_at(&h._session, &local, second_rows, 20).await,
        "the handover never landed"
    );

    // The first window goes. Its hold was displaced, so it has nothing to let go of — and letting
    // go of the hold that replaced it would take the pane out from under the window in front.
    drop(desk);
    assert!(
        rows_stay_at(&h._session, &local, second_rows, 15).await,
        "a displaced viewer closing took the newer viewer's hold with it; the pane is {} rows",
        viewport_rows(&h._session, &local).await,
    );

    // And the last one out puts back what the pane was, not what either viewer made it.
    drop(second);
    assert!(
        rows_settle_at(&h._session, &local, found_rows, 45).await,
        "the pane was left at a viewer's size; it is {} rows and it was found at {found_rows}",
        viewport_rows(&h._session, &local).await,
    );
}

/// **A release that names a lease answers for that lease and no other.**
///
/// The operator, on 0.1.80, on the wasm desktop through the hub: *"panes sometimes don't resize to
/// fill the wasm desktop cols/rows. in chrome it had some popup in the content area making a banner
/// at the top. i closed it the pane redrew and made claude some tiny little box ... didn't seem to
/// recover until i manually set the size"*.
///
/// A banner closing is a view three rows taller, which is a *re-claim* of a pane this session is
/// already holding. ADR 0013 point 2 says the displaced hold's release "lands on nothing rather
/// than taking the newer viewer's hold down with it", and a hub relaying for a browser sends
/// exactly that: replacing its lease for a pane drops the old one, and dropping one sends a
/// release naming it by token. The token was being thrown away on arrival and replaced with
/// whatever this session held *now* — so the release meant for the hold that had just been
/// superseded let go of the hold that had just replaced it, thirty milliseconds after it was
/// taken. The pane went back to the geometry it was found at, the client went on believing it
/// held the pane at the view's size and therefore never asked again, and nothing recovered it but
/// the panel.
#[tokio::test(flavor = "multi_thread")]
async fn a_release_naming_a_superseded_lease_leaves_the_hold_that_replaced_it_standing() {
    let h = harness!("matchagain");
    let token = h.token(Role::Full).await;
    let mut viewer = h.connect(&token).await;
    until(&mut viewer, "hello", 10).await;
    until(&mut viewer, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut viewer, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut viewer, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut viewer, &pane, &local).await;
    paint_screen(&mut viewer, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;

    let with_banner = (found_rows + 3).max(30);
    let first = ok(
        &mut viewer,
        json!({ "t": "manage", "op": "pane.size", "at": pane, "rid": "match-1",
                "cols": found_cols + 24, "rows": with_banner, "mode": "match" }),
        30,
    )
    .await;
    // The token the ack is answered with, and the only thing tying an answer to the ask that
    // earned it: an ack names what an op *created* and a resize creates nothing, so a client
    // holding a claim in flight has this or it has a guess. `MatchHolds` is the client half.
    assert_eq!(
        first["rid"],
        json!("match-1"),
        "a claim was acked with no token: {first}"
    );
    let displaced = first["lease"]
        .as_u64()
        .expect("the first claim named no lease: {first}");
    assert!(
        rows_settle_at(&h._session, &local, with_banner, 20).await,
        "the first match never landed"
    );

    // The banner goes away: the same view, three rows taller, claiming the same pane again.
    let banner_gone = with_banner + 3;
    let second = ok(
        &mut viewer,
        json!({ "t": "manage", "op": "pane.size", "at": pane, "rid": "match-2",
                "cols": found_cols + 24, "rows": banner_gone, "mode": "match" }),
        30,
    )
    .await;
    assert_eq!(second["rid"], json!("match-2"), "{second}");
    assert_ne!(
        second["lease"].as_u64(),
        Some(displaced),
        "a re-claim answered with the lease it superseded: {second}",
    );
    assert!(
        rows_settle_at(&h._session, &local, banner_gone, 20).await,
        "the re-claim never landed"
    );

    // And now the release for the hold that re-claim displaced, which is what a hub sends the
    // moment it replaces its own lease for a pane.
    let stale = ok(
        &mut viewer,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "mode": "release", "lease": displaced }),
        30,
    )
    .await;
    assert_eq!(
        stale["was_held"],
        json!(false),
        "a release naming a superseded lease reported letting go of a live hold: {stale}",
    );
    assert!(
        rows_stay_at(&h._session, &local, banner_gone, 20).await,
        "a release for the hold a re-claim displaced took the new hold down with it; the pane is \
         {} rows and the view is {banner_gone}",
        viewport_rows(&h._session, &local).await,
    );

    // And a refusal is answered by token too. A client that only reads the acks it can attribute
    // treats one it cannot as a claim that landed, which is the belief this whole test is about.
    send(
        &mut viewer,
        json!({ "t": "manage", "op": "pane.size", "at": "01JNOSUCHNODE000000000000/w9:p9", "rid": "match-3",
                "cols": 100, "rows": 40, "mode": "match" }),
    )
    .await;
    let refused = managed(&mut viewer, "pane.size", 30).await;
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert_eq!(
        refused["rid"],
        json!("match-3"),
        "a refusal was acked with no token: {refused}"
    );
}

/// A viewer whose matched hold another viewer took is told which lease it lost, so its client
/// stops believing it holds the pane and asks again the next time it is looked at.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_whose_pane_another_viewer_matched_is_told_it_lost_the_hold() {
    let h = harness!("matchtaken");
    let token = h.token(Role::Full).await;
    let mut desk = h.connect(&token).await;
    until(&mut desk, "hello", 10).await;
    let mut phone = h.connect(&token).await;
    until(&mut phone, "hello", 10).await;
    let pane = h.pane_id();

    let claim = |rid: &str, cols: u16, rows: u16| {
        json!({ "t": "manage", "op": "pane.size", "at": pane, "rid": rid,
                "cols": cols, "rows": rows, "mode": "match" })
    };
    let held = ok(&mut desk, claim("desk", 120, 40), 30).await;
    ok(&mut phone, claim("phone", 100, 30), 30).await;
    let lost = until(&mut desk, "hold.lost", 15).await;
    assert_eq!(lost["pane"], json!(pane), "{lost}");
    assert_eq!(lost["lease"], held["lease"], "{lost}");
}

/// **A phone enlarges the dimension the pane is short of, and nothing else.**
///
/// The operator, on a phone: a Claude pane *"counts the terminal as half the size of the screen,
/// so scrolling up scrolls just a portion of the screen"*. Their decision: *"only if current size is
/// smaller … don't shrink anything, only enlarge the dimension that is smaller."* A phone is 45
/// columns and that is under the floor, which must not matter — the columns stay the pane's own.
/// The rest is ADR 0013's hold unchanged: owned by the socket, put back when the socket goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_grows_only_the_rows_the_pane_is_short_of_and_the_pane_goes_back_when_it_leaves() {
    let h = harness!("growrows");
    let token = h.token(Role::Full).await;
    let mut phone = h.connect(&token).await;
    let hello = until(&mut phone, "hello", 10).await;
    assert_eq!(
        hello["caps"]["pane.grow"],
        json!(true),
        "a phone sends `grow` only to a node that says it takes one: {hello}"
    );
    until(&mut phone, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut phone, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut phone, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut phone, &pane, &local).await;
    paint_screen(&mut phone, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;
    let grow = |rows: u16| json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": 45, "rows": rows, "mode": "grow" });

    let enough = ok(&mut phone, grow(found_rows), 30).await;
    assert_eq!(
        enough["held"],
        json!(false),
        "a pane the view already fits was claimed: {enough}"
    );
    assert!(enough["lease"].is_null(), "{enough}");

    let taller = found_rows + 10;
    let ack = ok(&mut phone, grow(taller), 30).await;
    assert_eq!(
        (&ack["held"], &ack["matched"], &ack["cols"], &ack["rows"]),
        (&json!(true), &json!(true), &json!(found_cols), &json!(taller)),
        "a {found_cols}x{found_rows} pane under a 45x{taller} view: {ack}",
    );
    assert_eq!(
        (&ack["found_cols"], &ack["found_rows"]),
        (&json!(found_cols), &json!(found_rows)),
        "{ack}"
    );
    assert!(
        rows_settle_at(&h._session, &local, taller, 20).await,
        "the rows never grew; the pane is {} rows",
        viewport_rows(&h._session, &local).await,
    );
    paint_screen(&mut phone, &pane, &"#".repeat(400)).await;
    assert_eq!(
        filled_width(&h._session, &local).await,
        found_cols,
        "a view narrower than the pane moved its columns",
    );

    // The keyboard opening: this socket's own view no longer needs more than the pane has on its
    // own, so the hold is let go and the pane is put back rather than kept at the taller size.
    let back = ok(&mut phone, grow(found_rows - 1), 30).await;
    assert_eq!(
        (&back["held"], &back["was_held"]),
        (&json!(false), &json!(true)),
        "{back}"
    );
    assert!(
        rows_settle_at(&h._session, &local, found_rows, 30).await,
        "the view shrank back under the pane and the pane stayed grown; it is {} rows",
        viewport_rows(&h._session, &local).await,
    );

    ok(&mut phone, grow(taller), 30).await;
    assert!(rows_settle_at(&h._session, &local, taller, 20).await);
    drop(phone);
    assert!(
        rows_settle_at(&h._session, &local, found_rows, 45).await,
        "a grown pane was left grown after the phone went; it is {} rows and was found at {found_rows}",
        viewport_rows(&h._session, &local).await,
    );
}

/// **"Don't shrink anything" is about the pane as anybody left it**, a desk's hold included: a
/// phone opening a pane a desk is holding larger than the phone can show asks for nothing, and one
/// that is taller than the desk's hold grows the rows and leaves the desk's columns alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_never_shrinks_a_pane_a_desk_is_holding() {
    let h = harness!("growdesk");
    let token = h.token(Role::Full).await;
    let mut desk = h.connect(&token).await;
    until(&mut desk, "hello", 10).await;
    until(&mut desk, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut desk, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut desk, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut desk, &pane, &local).await;
    paint_screen(&mut desk, &pane, &"#".repeat(400)).await;
    let found_cols = filled_width(&h._session, &local).await;
    a_pane_the_node_streams_at(&h, &pane, found_cols).await;
    let found_rows = viewport_rows(&h._session, &local).await;

    let desk_cols = found_cols + 24;
    let desk_rows = (found_rows + 3).max(30);
    ok(
        &mut desk,
        json!({ "t": "manage", "op": "pane.size", "at": pane,
                "cols": desk_cols, "rows": desk_rows, "mode": "match" }),
        30,
    )
    .await;
    assert!(rows_settle_at(&h._session, &local, desk_rows, 20).await);

    let mut phone = h.connect(&token).await;
    until(&mut phone, "hello", 10).await;
    let grow = |rows: u16| json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": 45, "rows": rows, "mode": "grow" });
    let under = ok(&mut phone, grow(desk_rows - 2), 30).await;
    assert_eq!(under["held"], json!(false), "{under}");
    assert!(
        rows_stay_at(&h._session, &local, desk_rows, 5).await,
        "a phone shorter than the desk's hold shrank it; the pane is {} rows",
        viewport_rows(&h._session, &local).await,
    );

    let over = ok(&mut phone, grow(desk_rows + 4), 30).await;
    assert_eq!(
        (&over["cols"], &over["rows"]),
        (&json!(desk_cols), &json!(desk_rows + 4)),
        "the phone grew the rows and took the desk's columns away: {over}",
    );
    assert_eq!(
        (&over["found_cols"], &over["found_rows"]),
        (&json!(found_cols), &json!(found_rows)),
        "the pane's own geometry was not carried across the handover: {over}",
    );
    assert!(rows_settle_at(&h._session, &local, desk_rows + 4, 20).await);
}

/// Waits for a pane to arrive at `want` rows. The release is a controller exiting and then a
/// second claim-and-release putting the size back, so it is seconds rather than instant.
async fn rows_settle_at(session: &Session, pane: &str, want: u16, seconds: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if viewport_rows(session, pane).await == want {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    false
}

/// The opposite question, and it has to be asked over time rather than once: a restore that fires
/// late would pass a single reading taken before it.
async fn rows_stay_at(session: &Session, pane: &str, want: u16, seconds: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if viewport_rows(session, pane).await != want {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    true
}

async fn a_pane_the_node_streams_at(h: &Harness, pane: &str, cols: u16) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    let mut seen = None;
    while tokio::time::Instant::now() < deadline {
        seen = h.node.herd().pane(pane).and_then(|entry| entry.cols);
        if seen == Some(cols) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the node never settled on {cols} columns for this pane; it is streaming {seen:?}");
}

/// No `#` left anywhere on the screen, which is this pane's only wrapped line gone.
async fn a_screen_with_no_wrap_on_it(session: &Session, pane: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut rows = Vec::new();
    while tokio::time::Instant::now() < deadline {
        rows = hash_rows(session, pane).await;
        if rows.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the probe line is still on the screen at {rows:?}, so the wrap was never taken away");
}

async fn typed(session: &Session, pane: &str, text: &str) {
    session
        .call("pane.send_text", json!({ "pane_id": pane, "text": text }))
        .await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
}

/// Resizes a pane's PTY to an even width by claiming it with a controller and letting the
/// controller go: the PTY stays where the controller left it and the layout rect never moves
/// (probe #219), which is the only way to reach a width nothing else in this suite produces.
async fn control_cols(session: &Session, pane: &str, cols: u16) {
    let rows = session.call("session.snapshot", json!({})).await["snapshot"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pane_id"] == pane)
        .and_then(|p| p["scroll"]["viewport_rows"].as_u64())
        .unwrap_or(40);
    let mut controller = std::process::Command::new("herdr")
        .args(["--session", &session.name, "terminal", "session", "control", pane])
        .args(["--cols", &cols.to_string(), "--rows", &rows.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("herdr terminal session control");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let _ = controller.kill();
    let _ = controller.wait();
    tokio::time::sleep(Duration::from_secs(1)).await;
}

/// Every width a `grid.reset` carried for this pane over `window`.
/// Every `grid.reset` this pane sent over `window`, as the size it carried.
async fn drain_reset_sizes(socket: &mut Socket, pane: &str, window: Duration) -> Vec<(u16, u16)> {
    let deadline = tokio::time::Instant::now() + window;
    let mut sizes = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "grid.reset" && message["pane"] == pane {
            sizes.push((
                message["cols"].as_u64().unwrap_or(0) as u16,
                message["rows"].as_u64().unwrap_or(0) as u16,
            ));
        }
    }
    sizes
}

/// The operator, on a pane they had just navigated back to: *"when i switch back to it it bounces
/// around"*. Every claim and release of the standing hold is a resize, and a resize restarts the
/// observe stream — which is a full repaint at a new size on every client watching.
///
/// **One resize used to cost two of them.** The width a respawn runs at is measured over the
/// socket, so it is always current; the rows came from the cached snapshot, which a sweep updates
/// on its own cadence. The width probe notices a resize first, so the stream came back at the new
/// width paired with the row count the resize had already replaced — and the sweep then moved the
/// rows under a stream that had only just started. Measured on a real pane with a real client
/// watching: `94x30`, then `99x30`, then `99x50`, three seconds apart (probe #506).
#[tokio::test(flavor = "multi_thread")]
async fn one_resize_never_brings_the_stream_back_at_a_row_count_it_has_already_left() {
    let h = harness!("onereset");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    a_pane_at_its_shell(&h._session, &local).await;

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false }),
    )
    .await;
    let first = until(&mut socket, "grid.reset", 20).await;
    let was = first["rows"].as_u64().expect("the reset's rows") as u16;
    // Let the width inference settle, so what follows is the resize's restart and not the probe
    // arriving at the pane's real width for the first time.
    drain_reset_sizes(&mut socket, &pane, Duration::from_secs(8)).await;

    // **Through `pane.size`, because that is what the operator's resizes are** and it is the
    // ordering that produces the defect: the op bumps the width prober awake at once (nothing in
    // herdr announces a PTY move, probe #68), so the width is re-measured long before the sweep
    // refreshes the snapshot the rows used to come from. A raw controller does not bump it, the
    // sweep gets there first, and the stale pairing never happens — which is a harness that is not
    // the app.
    let wanted = was + 12;
    send(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": 100, "rows": wanted }),
    )
    .await;
    let sizes = drain_reset_sizes(&mut socket, &pane, Duration::from_secs(20)).await;

    assert!(
        !sizes.is_empty(),
        "the resize never reached this client at all, so nothing here is tested"
    );
    assert!(
        sizes.iter().all(|(_, rows)| *rows != was),
        "the stream came back at {was} rows, which the resize to {wanted} had already replaced — \
         every client repaints twice for one resize. The resets were {sizes:?}"
    );
    assert!(
        sizes.iter().any(|(_, rows)| *rows == wanted),
        "the stream never reached {wanted} rows; the resets were {sizes:?}"
    );
}

/// The operator: *"there's various levels of delay before the resize happens"*. A phone's keyboard
/// going down grows only the rows, and nothing in herdr announces a PTY move (#68): the width
/// probe is woken by `pane.size` but finds the width it already has, so the stream went on at the
/// old rows until the watched sweep — anywhere up to three seconds later — noticed the new ones.
///
/// Three resizes, because one could land just before a sweep by luck and pass with the defect
/// restored; three in a row under the bound cannot.
#[tokio::test(flavor = "multi_thread")]
async fn a_resize_that_only_moves_the_rows_reaches_the_stream_without_waiting_for_the_sweep() {
    const PROMPTLY: Duration = Duration::from_millis(1000);
    let h = harness!("rowsonly");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    a_pane_at_its_shell(&h._session, &local).await;

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false }),
    )
    .await;
    let first = until(&mut socket, "grid.reset", 20).await;
    let settled = drain_reset_sizes(&mut socket, &pane, Duration::from_secs(8)).await;
    let (cols, was) = settled.last().copied().unwrap_or((
        first["cols"].as_u64().expect("the reset's cols") as u16,
        first["rows"].as_u64().expect("the reset's rows") as u16,
    ));

    for wanted in [was + 6, was + 2, was + 9] {
        send(
            &mut socket,
            json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": cols, "rows": wanted, "mode": "match" }),
        )
        .await;
        let asked = tokio::time::Instant::now();
        let mut seen = Vec::new();
        let landed = loop {
            let left =
                (asked + Duration::from_secs(10)).saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break None;
            }
            let Some(message) = recv(&mut socket, left).await else {
                continue;
            };
            if message["t"] == "grid.reset" && message["pane"] == pane {
                let rows = message["rows"].as_u64().unwrap_or(0) as u16;
                seen.push(rows);
                if rows == wanted {
                    break Some(asked.elapsed());
                }
            }
        };
        let landed =
            landed.unwrap_or_else(|| panic!("the stream never reached {wanted} rows; resets {seen:?}"));
        assert!(
            landed < PROMPTLY,
            "a resize to {cols}x{wanted} reached the stream {landed:?} after it was asked for — \
             the rows waited for the sweep rather than following the resize"
        );
    }
}

async fn drain_resets(socket: &mut Socket, pane: &str, window: Duration) -> Vec<u16> {
    let deadline = tokio::time::Instant::now() + window;
    let mut widths = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "grid.reset" && message["pane"] == pane {
            widths.push(message["cols"].as_u64().unwrap_or(0) as u16);
        }
    }
    widths
}

/// Waits for a `grid.reset` on this pane whose grid is `pty` wide **and** whose probe line is
/// uncropped. The first reading can miss — a probe that loses its socket call falls back to the
/// rect and the next poll corrects it — so what is asserted is that the node *arrives* at the
/// PTY's width, not that it never guesses.
///
/// **Both, in the wait.** Every caller used to assert the width on whatever frame came back
/// uncropped, and a rect-width guess carrying a row the pane had already wrapped satisfies the
/// second half without the first: a 93-column pane streamed at 94 for one poll took the test down
/// with `left: 94, right: 93`. Waiting for the frame that has both is the claim the docstring
/// already made.
async fn await_grid_at(socket: &mut Socket, pane: &str, pty: u16) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(3)).await else {
            continue;
        };
        if message["t"] != "grid.reset" || message["pane"] != pane {
            continue;
        }
        seen.push(message["cols"].as_u64().unwrap_or(0));
        if longest_hash_run(&message) == pty && message["cols"].as_u64() == Some(pty as u64) {
            return message;
        }
    }
    panic!("the grid never came back at {pty} columns uncropped; saw widths {seen:?}");
}

/// The width the `#` probe line wrapped at — **proved by the wrap**, and not by a widest row that
/// stopped growing.
///
/// A half-painted first row is also the widest row on the screen, and "the same width twice in a
/// row" is exactly what a shell stalled mid-write produces. Under sixteen spinners two reads
/// 500 ms apart caught the same half-drawn row and a 93-column pane was measured at **75**; every
/// assertion after that was against a width nothing on the machine had, and the test failed
/// saying the grid never came back at 75 columns — a number it had invented.
///
/// 400 `#` wrapped at `w` leave *at least two* rows of exactly `w`, the last row being the
/// remainder, and no partial paint can produce a second full row at a width the PTY did not wrap
/// at. So the condition is the evidence rather than a guess about how long a write takes.
async fn filled_width(session: &Session, pane: &str) -> u16 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut rows = Vec::new();
    while tokio::time::Instant::now() < deadline {
        rows = hash_rows(session, pane).await;
        let widest = rows.iter().copied().max().unwrap_or(0);
        if widest > 60 && rows.iter().filter(|&&run| run == widest).count() >= 2 {
            return widest;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the probe line never wrapped; its rows of `#` were {rows:?}");
}

/// How many `#` are on each row of the visible screen, blank rows left out. The probe line is the
/// only thing these panes draw one with, so a row's run is its share of the wrap.
async fn hash_rows(session: &Session, pane: &str) -> Vec<u16> {
    visible(session, pane)
        .await
        .lines()
        .map(|row| row.chars().filter(|c| *c == '#').count() as u16)
        .filter(|run| *run > 0)
        .collect()
}

async fn widest_rendered_row(session: &Session, pane: &str) -> u16 {
    visible(session, pane)
        .await
        .lines()
        .map(|l| l.chars().count() as u16)
        .max()
        .unwrap_or(0)
}

async fn visible(session: &Session, pane: &str) -> String {
    session
        .call(
            "pane.read",
            json!({ "pane_id": pane, "source": "visible", "format": "text" }),
        )
        .await["read"]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

async fn rect_width(session: &Session, pane: &str) -> u16 {
    let layout = session.call("pane.layout", json!({ "pane_id": pane })).await;
    layout["layout"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pane_id"] == pane)
        .and_then(|p| p["rect"]["width"].as_u64())
        .unwrap() as u16
}

/// The longest unbroken run of `#` in a grid message — the probe line, as the client would see it.
fn longest_hash_run(message: &Value) -> u16 {
    let rows = message["rows_data"]
        .as_array()
        .or_else(|| message["rows"].as_array());
    rows.map(|rows| {
        rows.iter()
            .map(|row| {
                row["runs"]
                    .as_array()
                    .map(|runs| {
                        runs.iter()
                            .filter_map(|r| r["x"].as_str())
                            .collect::<String>()
                            .matches('#')
                            .count() as u16
                    })
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

/// A Claude-shaped transcript, written the way the harness writes one: JSON Lines, a `tool_use`
/// whose result lands in a later record.
///
/// **Stamped from the clock, not from a date somebody typed.** A transcript belongs to the
/// harness process running in the pane, and a node will not serve one whose last word was written
/// before that process existed — so a fixture frozen at a past date describes a conversation no
/// live pane could have had, and would pass only for as long as nobody looked.
fn claude_transcript(cwd: &str, filler: usize) -> (String, String) {
    let opened = time::OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let at = |seconds: i64| {
        (opened + time::Duration::seconds(seconds))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap()
    };
    let mut lines = Vec::new();
    for n in 0..filler {
        lines.push(json!({
            "type": "user", "uuid": format!("u{n}"), "cwd": cwd,
            "timestamp": at(n as i64),
            "message": { "content": format!("filler {n}") }
        }));
    }
    lines.push(json!({
        "type": "assistant", "uuid": "a-md", "cwd": cwd,
        "timestamp": at(filler as i64 + 1),
        "message": { "content": [
            { "type": "text",
              "text": "Six, and they are…\n\n| Key | Accepted |\n|---|---|\n| `Up` | yes |\n" }
        ] }
    }));
    lines.push(json!({
        "type": "assistant", "uuid": "a-tool", "cwd": cwd,
        "timestamp": at(filler as i64 + 2),
        "message": { "content": [
            { "type": "tool_use", "id": "tu1", "name": "Bash",
              "input": { "command": "herdr pane list --json", "description": "probe key grammar" } }
        ] }
    }));
    let settle = json!({
        "type": "user", "uuid": "u-result", "cwd": cwd,
        "timestamp": at(filler as i64 + 3),
        "message": { "content": [
            { "type": "tool_result", "tool_use_id": "tu1", "content": "one\ntwo\nthree\n" }
        ] }
    });
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    (body, format!("{settle}\n"))
}

/// Makes the pane's own shell the harness: a copy of `bash` under the harness's name, `exec`ed
/// in place, so that herdr's `pane.process_info` reports a foreground process named after the
/// agent the pane claims to be running. A node serves no conversation to a pane with no harness
/// in it — herdr detects one by scraping the screen and can be wrong — and `pane.report_agent`
/// alone is exactly that wrongness. A shell rather than a `sleep`, because these tests go on to
/// paint the harness's screen through it. Answers with its pid.
async fn become_harness(session: &Session, local: &str, dir: &Path, agent: &str) -> u32 {
    let binary = dir.join(agent);
    if !binary.exists() {
        std::fs::copy(kampr_testkit::on_path("bash").expect("bash on PATH"), &binary).unwrap();
    }
    session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": format!("exec {}\n", binary.display()) }),
        )
        .await;
    foreground_named(session, local, agent).await
}

/// [`become_harness`]'s painter: the same trick under the harness's name, reading one line per
/// paint and writing it to the screen.
///
/// **A shell prompt on the pane is the defect's own shape.** The lift walks up from the row that
/// opens the composer, and this machine's login prompt is `❯` — the glyph Claude uses for its own
/// composer — so a block painted under a real shell sits *below* the row the reader takes for the
/// composer and is never reached. It is the trap the painter exists for elsewhere in this suite:
/// a shell re-renders what it was given, on its own schedule, over whatever was drawn.
async fn become_painter(session: &Session, local: &str, dir: &Path, agent: &str) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    let binary = dir.join(agent);
    std::fs::write(
        &binary,
        "#!/bin/sh\nstty -echo\nwhile IFS= read -r row; do printf \"%b\" \"$row\"; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": format!("exec {}\n", binary.display()) }),
        )
        .await;
    foreground_named(session, local, agent).await
}

/// A painter line: the block's rows joined by the escape `printf %b` turns back into newlines.
fn painted(lines: &[&str]) -> String {
    lines.join("\\n")
}

/// The pid of the process called `name` that herdr reports in the pane's foreground. Given up on
/// at the same minute as [`a_pane_at_its_shell`] and for the same reason: this is setup, and
/// under the whole live suite a shell has taken over ten seconds to run what it was sent.
async fn foreground_named(session: &impl Calls, local: &str, name: &str) -> u32 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < deadline {
        let info = session
            .call("pane.process_info", json!({ "pane_id": local }))
            .await;
        let found = info["process_info"]["foreground_processes"]
            .as_array()
            .and_then(|ps| ps.iter().find(|p| p["name"] == name))
            .and_then(|p| p["pid"].as_u64());
        if let Some(pid) = found {
            return pid as u32;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("herdr never reported a {name} process in the pane");
}

/// The `timestamp` a record carries, read back out of the transcript that was written. The claim
/// is that the wire passes the harness's own stamp through, so the transcript has to be what the
/// expectation is taken from — a literal repeated in the test only ever agrees with itself.
fn stamp_of(body: &str, uuid: &str) -> String {
    body.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["uuid"] == uuid)
        .expect("the record")["timestamp"]
        .as_str()
        .unwrap()
        .to_string()
}

/// herdr keeps a pane's `OSC 52` for its own client (#730), so Claude's `/copy` is read out of the
/// file it names in its transcript (#731).
#[tokio::test(flavor = "multi_thread")]
async fn claudes_copy_in_a_herdr_pane_reaches_the_device_looking_at_it() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("9f1c0b2e-0000-4000-8000-000000000052.jsonl");
    let home_path = home.path().display().to_string();
    let h = harness!("copy", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    become_harness(&h._session, &local, home.path(), "claude").await;
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let (body, _) = claude_transcript("/tmp", 2);
    std::fs::write(&transcript, &body).unwrap();
    assert!(
        h.claims_a_conversation(&pane).await,
        "the pane never claimed a conversation"
    );
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false }),
    )
    .await;

    let left = home.path().join("response.md");
    std::fs::write(&left, "the whole answer\n").unwrap();
    let said = [
        "<command-name>/copy</command-name>".to_string(),
        format!(
            "<local-command-stdout>Sent to your terminal's clipboard (17 characters, 1 lines)\nIf paste fails, use {}</local-command-stdout>",
            left.display()
        ),
    ];
    // Until the node follows the transcript, a copy is one made before anybody looked.
    for _ in 0..15 {
        let mut log = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        for content in &said {
            let record = json!({ "type": "user", "message": { "role": "user", "content": content } });
            std::io::Write::write_all(&mut log, format!("{record}\n").as_bytes()).unwrap();
        }
        let wait = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Some(left) = wait.checked_duration_since(tokio::time::Instant::now()) {
            let Some(frame) = recv(&mut socket, left).await else {
                break;
            };
            if frame["t"] == "clipboard" {
                assert_eq!(
                    frame,
                    json!({ "t": "clipboard", "pane": pane, "text": "the whole answer\n", "bytes": 17 })
                );
                return;
            }
        }
    }
    panic!("the copy never arrived");
}

/// The conversation path end to end: a real node, a real WebSocket, and the bytes checked against
/// what `client/shared/.../Codec.kt` reads — `pane` / `cursor` / `more` / `turns`, each turn
/// `id` / `role` / `at` / `blocks`, each block tagged `b`.
///
/// Herdr 0.8.2 never populates `pane.agent_session` — it detects a harness by scraping the screen
/// — so the transcript is found from the pane's own working directory, which is the path that runs
/// against a real `claude`.
#[tokio::test(flavor = "multi_thread")]
async fn a_watched_agent_pane_streams_its_conversation() {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/tmp";
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("9f1c0b2e-0000-4000-8000-000000000042.jsonl");

    let home_path = home.path().display().to_string();
    let h = harness!("convo", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;

    let hello = until(&mut socket, "hello", 10).await;
    assert_eq!(
        hello["caps"]["conversation"], true,
        "a node with a claude adapter serves conversations: {hello}"
    );
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    // Herdr's own agent report is what makes this an agent pane, exactly as detection would —
    // and a real process named after the harness is what makes the report true. The transcript is
    // written after both, because a harness cannot have written one before it started.
    become_harness(&h._session, &local, home.path(), "claude").await;
    // Nothing is reported into a pane herdr has not published about yet: a report inside the
    // post-label `unknown` hold is overtaken by herdr's own first screen publish (#405), and every
    // status this test then reports would be racing it.
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let (body, settle) = claude_transcript(cwd, 45);
    std::fs::write(&transcript, &body).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;

    let convo = until(&mut socket, "convo", 25).await;
    assert_eq!(convo["pane"], pane.as_str());
    assert_eq!(convo["more"], true, "45 filler turns are more than one page");
    let cursor = convo["cursor"].as_str().expect("an opaque cursor").to_string();
    let turns = convo["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 40, "a page is bounded: {}", turns.len());
    assert_eq!(
        turns.first().unwrap()["id"],
        cursor,
        "the cursor is the oldest turn in the page"
    );

    let markdown = turns
        .iter()
        .find(|t| t["id"] == "a-md")
        .expect("the assistant turn is in the newest page");
    assert_eq!(markdown["role"], "assistant");
    assert_eq!(markdown["at"], stamp_of(&body, "a-md"));
    let block = &markdown["blocks"][0];
    assert_eq!(block["b"], "md");
    assert!(
        block["text"].as_str().unwrap().contains("| Key | Accepted |"),
        "markdown is passed through verbatim so a table stays a table: {block}"
    );

    let running = turns.iter().find(|t| t["id"] == "a-tool").unwrap();
    assert_eq!(running["blocks"][0]["b"], "tool");
    assert_eq!(running["blocks"][0]["name"], "Bash");
    assert_eq!(running["blocks"][0]["summary"], "probe key grammar");
    assert_eq!(running["blocks"][0]["state"], "running");
    assert_eq!(running["blocks"][1]["b"], "code");
    assert_eq!(running["blocks"][1]["lang"], "bash");

    // The tool settles. It must come back under the same id, replacing the turn rather than
    // arriving as a second one — appending renders every tool twice.
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    std::io::Write::write_all(&mut file, settle.as_bytes()).unwrap();
    drop(file);

    let revision = until(&mut socket, "convo.turn", 20).await;
    assert_eq!(revision["pane"], pane.as_str());
    let revised = revision["turns"].as_array().unwrap();
    assert_eq!(revised.len(), 1, "only what changed: {revision}");
    assert_eq!(revised[0]["id"], "a-tool", "matched by id, not appended");
    assert_eq!(revised[0]["blocks"][0]["state"], "done");
    assert_eq!(revised[0]["blocks"][0]["lines"], 3);

    // And the client can page backwards through the opaque cursor it was given.
    send(
        &mut socket,
        json!({ "t": "convo.load", "pane": pane, "before": cursor }),
    )
    .await;
    let older = until(&mut socket, "convo", 15).await;
    let older_turns = older["turns"].as_array().unwrap();
    assert_eq!(older_turns.len(), 7, "the remainder of the transcript: {older}");
    assert_eq!(older["more"], false);
    assert_eq!(older_turns.first().unwrap()["id"], "u0");
}

/// The reported defect, end to end: a prompt sent from a phone while the agent is working is in
/// the transcript the moment the harness queues it and on the pane's screen the whole time, and
/// the conversation showed nothing until the agent got round to taking it — because `convo.facets`
/// was collected once, when the transcript was opened, and never again.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_queued_while_the_agent_is_working_reaches_the_client_before_the_agent_takes_it() {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/tmp";
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("9f1c0b2e-0000-4000-8000-000000000043.jsonl");

    let home_path = home.path().display().to_string();
    let h = harness!("facets", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    become_harness(&h._session, &local, home.path(), "claude").await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "working" }),
        )
        .await;
    let (body, _) = claude_transcript(cwd, 2);
    std::fs::write(&transcript, &body).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    until_pane(&mut socket, "convo", &pane, 25).await;
    let opening = until_pane(&mut socket, "convo.facets", &pane, 20).await;
    assert_eq!(
        opening["facets"],
        json!({}),
        "nothing is queued yet, and a harness with nothing to say says nothing: {opening}"
    );

    // The operator sends a prompt from a phone mid-turn. The harness records the enqueue and will
    // not touch it again until it takes it.
    let queued = json!({
        "type": "queue-operation", "operation": "enqueue",
        "timestamp": "2026-08-28T02:10:59.658Z", "content": "and copy the config across"
    });
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    std::io::Write::write_all(&mut file, format!("{queued}\n").as_bytes()).unwrap();
    drop(file);

    let moved = until_pane(&mut socket, "convo.facets", &pane, 20).await;
    assert_eq!(
        moved["facets"]["queued"][0]["text"], "and copy the config across",
        "the prompt is waiting on the pane and the client was never told: {moved}"
    );
    assert_eq!(moved["facets"]["queued"][0]["at"], "2026-08-28T02:10:59.658Z");

    // And the harness takes it. `dequeue` carries a null `content` (#320), so the fold has to take
    // the head by position — a client left holding the prompt would draw one nobody is waiting on.
    let taken = json!({ "type": "queue-operation", "operation": "dequeue", "content": null });
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    std::io::Write::write_all(&mut file, format!("{taken}\n").as_bytes()).unwrap();
    drop(file);

    let emptied = until_pane(&mut socket, "convo.facets", &pane, 20).await;
    assert_eq!(
        emptied["facets"],
        json!({}),
        "the queue emptying is a change like any other: {emptied}"
    );

    // A prompt the running turn absorbs leaves the queue by `remove` and is recorded as an
    // `attachment` straight after (#462). The client draws the queue and the record both, so a
    // record that arrives first stands beside its own queued card until the facets catch up.
    let absorbed = "and run the tests";
    append_record(
        &transcript,
        json!({
            "type": "queue-operation", "operation": "enqueue",
            "timestamp": "2026-08-28T02:11:30.000Z", "content": absorbed
        }),
    );
    until_facets(&mut socket, &pane, 20, |f| f["queued"][0]["text"] == absorbed)
        .await
        .expect("the second prompt never showed as queued");
    append_record(
        &transcript,
        json!({
            "type": "queue-operation", "operation": "remove",
            "timestamp": "2026-08-28T02:11:31.700Z", "content": absorbed
        }),
    );
    append_record(
        &transcript,
        json!({
            "type": "attachment", "uuid": "absorbed-1", "cwd": cwd,
            "timestamp": "2026-08-28T02:11:30.000Z",
            "attachment": {
                "type": "queued_command", "prompt": absorbed, "commandMode": "prompt",
                "origin": { "kind": "human" }
            }
        }),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut order = Vec::new();
    while order.len() < 2 && tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane.as_str() {
            continue;
        }
        if message["t"] == "convo.facets" && message["facets"]["queued"].is_null() {
            order.push("queue emptied");
        }
        if message["t"] == "convo.turn" && message["turns"].to_string().contains(absorbed) {
            order.push("record");
        }
    }
    assert_eq!(
        order,
        ["queue emptied", "record"],
        "the record of an absorbed prompt reached the client while its queued card still stood"
    );
}

/// The operator, on 0.1.49: *"sometimes claude leaves shells open forever and 'working' can mean
/// nothing but 'a shell was left running'"*. End to end, on the shape measured in #418: a
/// background command whose `tool_result` arrives **at launch** and is therefore not an ending, and
/// the `<task-notification>` that is.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_left_running_in_the_background_is_named_on_the_wire_until_it_reports_back() {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/tmp";
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("9f1c0b2e-0000-4000-8000-000000000047.jsonl");

    let home_path = home.path().display().to_string();
    let h = harness!("running", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    become_harness(&h._session, &local, home.path(), "claude").await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "working" }),
        )
        .await;
    let (body, _) = claude_transcript(cwd, 2);
    std::fs::write(&transcript, &body).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    until_pane(&mut socket, "convo", &pane, 25).await;
    let opening = until_pane(&mut socket, "convo.facets", &pane, 20).await;
    assert_eq!(
        opening["facets"],
        json!({}),
        "nothing has been launched yet: {opening}"
    );

    let append = |records: &[serde_json::Value]| {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        let lines: String = records.iter().map(|record| format!("{record}\n")).collect();
        std::io::Write::write_all(&mut file, lines.as_bytes()).unwrap();
    };

    append(&[
        json!({
            "type": "assistant", "uuid": "cccccccc-0000-4000-8000-000000000001",
            "timestamp": "2026-09-01T23:46:16.370Z",
            "message": { "role": "assistant", "content": [{
                "type": "tool_use", "id": "toolu_bg", "name": "Bash",
                "input": { "command": "cargo build --release", "description": "the release build",
                           "run_in_background": true }
            }]}
        }),
        // Measured at 300-400 ms after the call, and carrying nothing but the task id: this is the
        // harness saying "started". Treating it as an ending is the defect.
        json!({
            "type": "user", "uuid": "cccccccc-0000-4000-8000-000000000002",
            "timestamp": "2026-09-01T23:46:16.720Z",
            "toolUseResult": { "stdout": "", "stderr": "", "backgroundTaskId": "brelease" },
            "message": { "role": "user", "content": [{
                "type": "tool_result", "tool_use_id": "toolu_bg", "content": "ok"
            }]}
        }),
    ]);

    let launched = until_pane(&mut socket, "convo.facets", &pane, 20).await;
    let running = &launched["facets"]["running"];
    assert_eq!(
        running[0]["kind"], "shell",
        "the launch acknowledgement ended it: {launched}"
    );
    assert_eq!(running[0]["title"], "the release build");
    assert_eq!(running[0]["name"], "Bash");
    assert_eq!(
        running[0]["since"], "2026-09-01T23:46:16.370Z",
        "the stopwatch runs from the call, not from whenever a client asked",
    );
    assert!(running[1].is_null(), "one launch, one entry: {launched}");

    append(&[json!({
        "type": "queue-operation", "operation": "enqueue",
        "timestamp": "2026-09-01T23:50:16.000Z",
        "content": "<task-notification>\n<task-id>brelease</task-id>\n                    <tool-use-id>toolu_bg</tool-use-id>\n<status>completed</status>\n                    <summary>Background command \"the release build\" completed (exit code 0)</summary>\n                    </task-notification>"
    })]);

    let over = until_pane(&mut socket, "convo.facets", &pane, 20).await;
    assert_eq!(
        over["facets"],
        json!({}),
        "the notification is the one thing that ends a background run: {over}"
    );
}

/// `convo.load` used to answer `unsupported`. It is implemented now, so a pane with no transcript
/// is `not_found` — and a shell pane is never watched with a conversation in the first place.
#[tokio::test(flavor = "multi_thread")]
async fn a_shell_pane_has_no_conversation_to_page() {
    let h = harness!("convo-none");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    send(&mut socket, json!({ "t": "convo.load", "pane": pane })).await;
    let refusal = until_pane(&mut socket, "error", &pane, 15).await;
    assert_eq!(refusal["code"], "not_found", "{refusal}");

    // The transcript search owes an answer, so it says the same thing rather than nothing: silence
    // is the one reply a client cannot tell from a search still in flight.
    send(
        &mut socket,
        json!({ "t": "convo.find", "pane": pane, "query": "anything" }),
    )
    .await;
    let refused = until_pane(&mut socket, "error", &pane, 15).await;
    assert_eq!(refused["code"], "not_found", "{refused}");
}

/// One `managed` ack, matched by op: the node serves every session on the machine, so an ack for
/// somebody else's op is not this op's answer.
async fn managed(socket: &mut Socket, op: &str, seconds: u64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "managed" && message["op"] == op {
            return message;
        }
        seen.push(format!("{}/{}", message["t"], message["op"]));
    }
    panic!("never saw managed for {op}; saw {seen:?}");
}

async fn ok(socket: &mut Socket, request: Value, seconds: u64) -> Value {
    let op = request["op"].as_str().expect("an op").to_string();
    send(socket, request).await;
    let ack = managed(socket, &op, seconds).await;
    assert_eq!(ack["ok"], true, "{op}: {ack}");
    ack
}

/// Waits for a `herd.patch` that adds a pane under `workspace`, which is what proves the node —
/// not the client — put it on screen.
async fn patch_adding(socket: &mut Socket, workspace: &str, seconds: u64) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] != "herd.patch" {
            continue;
        }
        for pane in message["added"]["panes"].as_array().unwrap_or(&Vec::new()) {
            if pane["workspace_id"] == workspace {
                return pane["id"].as_str().expect("a pane id").to_string();
            }
        }
    }
    panic!("no herd.patch added a pane under {workspace}");
}

/// Every op the Kotlin client can build, in the JSON it builds, against a real herd. The shapes
/// come from `tests/fixtures/manage-ops.json`, which `client/shared`'s `ManageWireTest` asserts
/// the client emits byte for byte — so neither side gets to agree with itself.
#[tokio::test(flavor = "multi_thread")]
async fn every_client_op_lands_on_a_real_herd() {
    let h = harness!("clientops");
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let herd = until(&mut socket, "herd", 10).await;

    // The ids a client addresses its containers by have to be on the wire in the first place.
    let seed = herd["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["node_id"] == node.as_str())
        .expect("a pane of this harness's session")
        .clone();
    assert!(seed["workspace_id"].as_str().is_some(), "{seed}");
    assert!(seed["tab_id"].as_str().is_some(), "{seed}");

    let repo = tempfile::tempdir().expect("a repo");
    let repo_path = repo.path().display().to_string();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "root",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(&args)
                .current_dir(repo.path())
                .status()
                .expect("git")
                .success()
        );
    }

    // workspace.create, with the env map the client's old `Map<String, String?>` could not send.
    let created = ok(
        &mut socket,
        json!({ "t": "manage", "op": "workspace.create", "node": node, "label": "kampr-probe",
                "cwd": repo_path, "env": { "KAMPR_PROBE": "1" } }),
        20,
    )
    .await;
    let workspace = created["id"].as_str().expect("a workspace id").to_string();
    let first_pane = patch_adding(&mut socket, &workspace, 25).await;

    // tab.create takes a workspace, and the node derives one from a pane id too.
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "tab.create", "at": workspace, "label": "tests", "cwd": repo_path }),
        20,
    )
    .await;
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "tab.create", "at": first_pane, "label": "derived" }),
        20,
    )
    .await;

    // pane.split, with the float the old type could not send either.
    let split = ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.split", "at": first_pane, "direction": "right", "ratio": 0.35 }),
        20,
    )
    .await;
    let second_pane = split["id"].as_str().expect("a pane id").to_string();
    assert_ne!(second_pane, first_pane);

    ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.zoom", "at": first_pane, "mode": "on" }),
        15,
    )
    .await;
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.zoom", "at": first_pane, "mode": "off" }),
        15,
    )
    .await;

    // The one op that reshapes a pane, driven for real: claimed, resized, released. This session
    // is headless, so #219 says the size stays — and the reply says what it *measured* rather than
    // echoing what was asked for, because on an attached pane the desk takes it straight back
    // (#19) and a reply that assumed otherwise would be a plausible-looking success.
    let sized = ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": first_pane, "cols": 100, "rows": 30 }),
        30,
    )
    .await;
    assert_eq!(sized["ok"], json!(true), "{sized}");
    // **`ok` is not the answer.** The op ran; whether the pane is now 30 rows is a separate
    // question, and `size_pane` measures it — so the ack carries the measurement or it is telling
    // this client `true` about a resize that did not happen (#233's shape on the one op ADR 0012
    // permits). This session is headless, so #219 says the size stays and `kept` is `true`; on an
    // attached pane the same field is how a client learns the desk took it back inside a second.
    assert_eq!(
        sized["kept"],
        json!(true),
        "the ack does not say whether the resize stuck: {sized}"
    );
    assert_eq!(
        sized["measured_rows"],
        json!(30),
        "the ack does not say what the pane actually measured: {sized}"
    );

    // The floor, against a real node: a size no shell is usable at is refused rather than made
    // permanent. This is the guard the whole feature is shaped around.
    send(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": first_pane, "cols": 40, "rows": 12 }),
    )
    .await;
    let refused = managed(&mut socket, "pane.size", 15).await;
    assert_eq!(refused["ok"], json!(false), "40x12 was allowed: {refused}");
    assert_eq!(refused["code"], json!("bad_request"), "{refused}");

    // Holding and letting go. The hold is what makes a size survive on a pane a desk is attached
    // to; the release is the ordinary end of one, and the node's own deadline is the backstop.
    let held = ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": first_pane,
                "cols": 100, "rows": 30, "mode": "hold" }),
        30,
    )
    .await;
    assert_eq!(
        held["held"],
        json!(true),
        "a hold that does not say it is holding: {held}"
    );
    let released = ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.size", "at": first_pane, "mode": "release" }),
        15,
    )
    .await;
    // A release that let go of nothing and one that let go of a live controller are different
    // answers, and only this field tells them apart.
    assert_eq!(
        released["was_held"],
        json!(true),
        "the release does not say there was a hold to let go of: {released}"
    );
    assert_eq!(released["held"], json!(false), "{released}");

    // herdr has nowhere to keep a tag, so the node keeps it beside the pane (docs/30 §4).
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.tags", "at": first_pane, "tags": ["live-probe"] }),
        15,
    )
    .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut tagged = false;
    while tokio::time::Instant::now() < deadline && !tagged {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        let panes = match message["t"].as_str() {
            Some("herd") => message["panes"].clone(),
            Some("herd.patch") => message["changed"]["panes"].clone(),
            _ => continue,
        };
        tagged = panes.as_array().is_some_and(|panes| {
            panes
                .iter()
                .any(|p| p["id"] == json!(first_pane) && p["tags"] == json!(["live-probe"]))
        });
    }
    assert!(tagged, "a herdr pane's tags never reached the herd");

    // Only a pane's label is nullable, and null is what clears it.
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "rename", "at": first_pane, "label": "build" }),
        15,
    )
    .await;
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "rename", "at": first_pane, "label": null }),
        15,
    )
    .await;
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "rename", "at": workspace, "label": "kampr-probe-2" }),
        15,
    )
    .await;
    send(
        &mut socket,
        json!({ "t": "manage", "op": "rename", "at": workspace, "label": null }),
    )
    .await;
    let refused = managed(&mut socket, "rename", 15).await;
    assert_eq!(
        refused["ok"], false,
        "a workspace has no label to clear: {refused}"
    );
    assert_eq!(refused["code"], "bad_request");

    for at in [&first_pane, &workspace] {
        ok(&mut socket, json!({ "t": "manage", "op": "focus", "at": at }), 15).await;
    }

    // agent.start, with the array of args the old type could not send.
    let kinds = {
        send(&mut socket, json!({ "t": "caps" })).await;
        let caps = until(&mut socket, "caps", 20).await;
        caps["agent_kinds"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect::<Vec<_>>()
    };
    assert!(kinds.contains(&"claude".to_string()), "{kinds:?}");
    // The only assertion in this suite that needs a *second* binary on the host. A runner without
    // `claude` cannot exercise herdr's agent detection at all, and pretending otherwise would be a
    // green tick for something never run.
    let has_claude = std::process::Command::new("claude")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !has_claude {
        eprintln!(
            "!!!! agent.start unexercised: no `claude` on PATH, so herdr's agent detection and the \
             herd's `agent` field are untested on this host !!!!"
        );
    }
    // A pane herdr has only just created is not yet "an available shell", so this is the one op
    // that has to wait for the thing it acts on rather than for its own answer.
    let mut started = json!(null);
    if has_claude {
        for _ in 0..20 {
            send(
                &mut socket,
                json!({ "t": "manage", "op": "agent.start", "at": second_pane, "kind": "claude",
                    "name": "probe", "args": [] }),
            )
            .await;
            started = managed(&mut socket, "agent.start", 30).await;
            if started["ok"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert_eq!(started["ok"], true, "{started}");
        // The agent is real: the node sees the harness on the pane and says so in the herd.
        //
        // **Two waits, because two unrelated things are being waited for**, and folding them into
        // one 20 s budget is what made this test load-sensitive. The first is the host booting a
        // real `claude` and herdr noticing the process: 0.42–0.65 s on an idle machine here, and
        // 9.5–10.2 s with these cores twelve times oversubscribed, because a Node.js binary
        // starting under contention is neither fast nor bounded and nothing in this repository
        // makes it faster. The second — the only half this test is about — is the node carrying
        // herdr's answer into its own herd, and that one is *flat* under the same load: 0.92–1.06 s
        // loaded against well under a second idle, because `pane.agent_detected` is a subscribed
        // topology event and a missed one costs the 500 ms resubscribe floor rather than the 30 s
        // sweep. The old failure said the herd never saw the agent when what had happened was that
        // `claude` had not finished starting.
        //
        // The first wait's four minutes are a give-up threshold and not a measurement, which is
        // what makes them honest: nothing is being timed there, and when they run out the message
        // says the host never started the agent rather than blaming the node. Four rather than two
        // because two was not enough once in five full-suite runs under sixteen spinners.
        let local = second_pane.rsplit('/').next().unwrap().to_string();
        herdr_pane(&h._session, &local, 240, "labelled an agent on", |p| {
            p["agent"] == "claude"
        })
        .await;
        let mut agent = None;
        for _ in 0..120 {
            agent = h
                .node
                .herd()
                .panes
                .iter()
                .find(|p| p.id == second_pane)
                .and_then(|p| p.agent.clone());
            if agent.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(125)).await;
        }
        assert_eq!(
            agent.as_deref(),
            Some("claude"),
            "herdr had labelled the pane and the node's herd never carried it",
        );
        // The hooks ride in `--settings`, one argv entry, as herdr hands args over (#642).
        match h.node.hooks.launch_settings() {
            Some(settings) => {
                let launched = std::fs::read_dir("/proc").unwrap().flatten().any(|entry| {
                    entry
                        .file_name()
                        .to_str()
                        .and_then(|p| p.parse::<u32>().ok())
                        .is_some_and(|pid| kampr_node::hooks::launch::started_with(pid, &settings))
                });
                assert!(
                    launched,
                    "no claude on this host was started with the node's hooks"
                );
            }
            None => eprintln!("!!!! no private runtime directory, so no hooks to launch claude with !!!!"),
        }
    }

    // worktree.create / worktree.open — Herdr's own git support, straight through.
    let worktree = ok(
        &mut socket,
        json!({ "t": "manage", "op": "worktree.create", "node": node, "cwd": repo_path,
                "branch": "kampr/probe", "base": "main", "label": "probe-tree" }),
        30,
    )
    .await;
    assert!(worktree["ok"] == true, "{worktree}");
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "worktree.open", "node": node, "path": repo_path,
                "label": "probe-open" }),
        30,
    )
    .await;

    // A pane can be closed on its own, before the layout round-trip renumbers the tab.
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "close", "at": second_pane }),
        20,
    )
    .await;

    // layout.export round-trips into layout.apply unchanged.
    let tab = h
        .node
        .herd()
        .panes
        .iter()
        .find(|p| p.id == first_pane)
        .and_then(|p| p.tab_id.clone())
        .expect("the pane's tab id");
    let exported = ok(
        &mut socket,
        json!({ "t": "manage", "op": "layout.export", "at": tab }),
        20,
    )
    .await;
    assert!(exported["layout"]["root"]["type"].is_string(), "{exported}");
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "layout.apply", "at": tab, "layout": exported["layout"] }),
        20,
    )
    .await;

    // A named session is a whole separate herdr server. Created here, stopped here, gone here.
    let session = format!("kampr-probe-{}", std::process::id());
    let created = CreatedSession::named(&session);
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.create", "node": node, "name": &session }),
        20,
    )
    .await;
    for _ in 0..100 {
        if created.dir().join("herdr.sock").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        created.dir().join("herdr.sock").exists(),
        "no socket at {:?}",
        created.dir()
    );
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.stop", "node": node, "name": &session }),
        20,
    )
    .await;

    std::fs::write(repo.path().join("found.txt"), "a needle in herdr's own pane\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "found.txt"])
            .current_dir(repo.path())
            .status()
            .expect("git")
            .success()
    );
    let found = ok(
        &mut socket,
        json!({ "t": "manage", "op": "search.files", "node": node,
                "query": "a needle in herdr's own pane" }),
        20,
    )
    .await;
    assert!(
        found["hits"][0]["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("found.txt")),
        "{found}"
    );

    // Closing the workspace takes its panes with it, and the client hears about it as a patch.
    let doomed: Vec<String> = h
        .node
        .herd()
        .panes
        .iter()
        .filter(|p| p.workspace_id.as_deref() == Some(workspace.as_str()))
        .map(|p| p.id.clone())
        .collect();
    assert!(!doomed.is_empty(), "the probe workspace had no panes to lose");
    // `group`, because this sweep made a worktree out of this workspace a few ops ago and herdr
    // will not break the group up (#514). The bare close and its refusal are asserted on their own
    // in `closing_a_workspace_that_owns_worktrees_asks_first_and_then_takes_the_group`; here the
    // op just has to land.
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "close", "at": workspace, "group": true }),
        20,
    )
    .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let mut gone = false;
    while tokio::time::Instant::now() < deadline && !gone {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "herd.patch" {
            gone = message["removed_ids"]
                .as_array()
                .is_some_and(|ids| doomed.iter().any(|d| ids.iter().any(|id| id == &json!(d))));
        }
    }
    assert!(gone, "closing the workspace never arrived as a herd.patch");

    // The two book ops, on a node that has a real herd attached. They reach herdr for nothing —
    // the book is this node's own database — and driving them here is what proves that: they are
    // answered on a socket whose every other op went to a herdr server, and they are the only two
    // this test never routes.
    let kept = ok(
        &mut socket,
        json!({ "t": "manage", "op": "fleet.save", "args": ["kampr", "update"],
                "label": "update everything" }),
        15,
    )
    .await;
    let entry = kept["id"].as_str().expect("the entry it kept").to_string();
    let book = until(&mut socket, "fleet.book", 15).await;
    assert_eq!(book["saved"][0]["args"], json!(["kampr", "update"]));
    assert_eq!(book["saved"][0]["label"], "update everything");
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "fleet.drop", "entry": entry }),
        15,
    )
    .await;
    assert_eq!(until(&mut socket, "fleet.book", 15).await["saved"], json!([]));

    // If the client learns a new op, this test has to have driven it against a real herd before
    // it counts as working.
    let fixture: Value = serde_json::from_str(include_str!("../fixtures/manage-ops.json")).unwrap();
    let expected: std::collections::BTreeSet<&str> = fixture
        .as_object()
        .unwrap()
        .values()
        .filter_map(|v| v["op"].as_str())
        .collect();
    let exercised: std::collections::BTreeSet<&str> = [
        "workspace.create",
        "tab.create",
        "pane.split",
        "pane.zoom",
        "pane.size",
        "rename",
        "close",
        "focus",
        "agent.start",
        "worktree.create",
        "worktree.open",
        "layout.export",
        "layout.apply",
        "session.create",
        "session.stop",
        "fleet.save",
        "fleet.drop",
        // The hub's own, driven in `mesh::order`.
        "herd.order",
        "herd.tags",
        // Driven through a hub in `autos`.
        "auto.set",
        // Driven in tests of their own here and in `native::{worktrees,clear,arrange}`.
        "worktree.list",
        "worktree.remove",
        "pane.clear",
        "native.move",
        "native.swap",
        // Driven against a real herd in `live::native`, which needs a native root this harness
        // turns off.
        "native.create",
        "native.desk",
        "native.close",
        "native.forget",
        // Driven against the machine's own docker daemon in `native::docker` and `native::adopt`.
        "docker.detail",
        "docker.shell",
        "docker.start",
        "docker.stop",
        "docker.restart",
        "docker.kill",
        "docker.remove",
        "docker.adopt",
        "docker.release",
        "pane.tags",
        // Read the node's own history, never herdr's; driven in `native::archive`.
        "history.list",
        "history.search",
        "search.files",
        // Read the node's own index; driven in `native::searched`.
        "search.convos",
        // Driven against a native Claude in `native::hooks`.
        "claude.hooks.install",
        "claude.hooks.decline",
    ]
    .into_iter()
    .collect();
    assert!(
        expected.difference(&exercised).next().is_none(),
        "no live coverage for {:?}",
        expected.difference(&exercised).collect::<Vec<_>>(),
    );
}

/// A read-only device is refused every one of them by the same gate, which is why the client
/// hides the affordances rather than offering a tap into a refusal.
#[tokio::test(flavor = "multi_thread")]
async fn a_readonly_device_is_refused_every_manage_op() {
    let h = harness!("nomanage");
    let token = h.token(Role::Readonly).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    for op in [
        json!({ "t": "manage", "op": "workspace.create", "node": h.node.node_id() }),
        json!({ "t": "manage", "op": "pane.split", "at": pane, "direction": "right", "ratio": 0.5 }),
        json!({ "t": "manage", "op": "rename", "at": pane, "label": null }),
        json!({ "t": "manage", "op": "close", "at": pane }),
        // The one that reshapes a pane for everybody, and so the one it matters most to refuse.
        // Both forms: the resize itself, and the hold that would keep a desk's screen wrong.
        json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": 200, "rows": 50 }),
        json!({ "t": "manage", "op": "pane.size", "at": pane, "cols": 200, "rows": 50, "mode": "hold" }),
    ] {
        send(&mut socket, op).await;
        assert_eq!(until(&mut socket, "error", 10).await["code"], "not_writer");
    }
}

/// The New sheet builds a `workspace.create` with **no `env` key at all** whenever the operator
/// typed no environment variables, which is almost always. Herdr 0.8.2 refuses `"env": null`
/// with `invalid type: null, expected a map`, so a node that serialises `Option::None` into the
/// params fails every one of those — the button has never worked.
#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_with_no_environment_is_created() {
    let h = harness!("bareenv");
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;

    // The three shapes a client can produce: no key (the New sheet's own), an empty map, and a
    // populated one. Only the last was ever exercised.
    for (case, request) in [
        (
            "no env key",
            json!({ "t": "manage", "op": "workspace.create", "node": node, "label": "bare" }),
        ),
        (
            "an empty env map",
            json!({ "t": "manage", "op": "workspace.create", "node": node, "label": "empty",
                    "env": {} }),
        ),
        (
            "a populated env map",
            json!({ "t": "manage", "op": "workspace.create", "node": node, "label": "full",
                    "env": { "KAMPR_LIVE": "1" } }),
        ),
    ] {
        send(&mut socket, request).await;
        let ack = managed(&mut socket, "workspace.create", 25).await;
        assert_eq!(ack["ok"], true, "{case}: {ack}");
        let workspace = ack["id"].as_str().expect("a workspace id").to_string();
        patch_adding(&mut socket, &workspace, 25).await;
        ok(
            &mut socket,
            json!({ "t": "manage", "op": "close", "at": workspace }),
            20,
        )
        .await;
    }
}

/// `docs/04-wire-protocol.md`, first rule: unknown `t` values are ignored, not errors. A node
/// that answers `bad_request` breaks every v1 client the moment a v1.1 client shares a build.
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_tag_draws_no_answer_at_all() {
    let h = harness!("futuret");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    send(&mut socket, json!({ "t": "future.thing", "whatever": 1 })).await;
    send(&mut socket, json!({ "t": "ping", "n": 11 })).await;
    // The pong is the fence: anything the node had to say about `future.thing` is ahead of it.
    let mut answers = Vec::new();
    loop {
        let message = recv(&mut socket, Duration::from_secs(5))
            .await
            .expect("the node answered the ping");
        if message["t"] == "pong" {
            assert_eq!(message["n"], 11);
            break;
        }
        if message["t"] == "error" {
            answers.push(message);
        }
    }
    assert!(
        answers.is_empty(),
        "an unknown `t` must be ignored, not refused: {answers:?}"
    );

    // Ignoring the unknown must not cost the refusal of a *known* verb sent wrong.
    send(&mut socket, json!({ "t": "watch" })).await;
    assert_eq!(until(&mut socket, "error", 10).await["code"], "bad_request");
}

/// Per-device preferences are the mechanism behind remembered zoom, and neither half worked: a
/// fresh socket was never told what it had stored, and a one-key write replaced the blob.
#[tokio::test(flavor = "multi_thread")]
async fn prefs_are_restored_at_hello_and_merged_on_a_partial_write() {
    let h = harness!("prefsmerge");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let empty = until(&mut socket, "prefs", 10).await;
    assert_eq!(empty["panes"], json!({}), "a device with nothing stored: {empty}");
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "prefs", "pane": pane, "prefs": { "view": "conversation" } }),
    )
    .await;
    until(&mut socket, "prefs", 10).await;
    send(
        &mut socket,
        json!({ "t": "prefs", "pane": pane, "prefs": { "zoom": "2" } }),
    )
    .await;
    let merged = until(&mut socket, "prefs", 10).await;
    assert_eq!(
        merged["panes"][&pane],
        json!({ "view": "conversation", "zoom": "2" }),
        "a one-key write must merge, not replace: {merged}"
    );

    // A null clears one key and leaves the rest, which is the only way a client can ever undo a
    // preference once writes merge.
    send(
        &mut socket,
        json!({ "t": "prefs", "pane": pane, "prefs": { "view": null } }),
    )
    .await;
    let cleared = until(&mut socket, "prefs", 10).await;
    assert_eq!(cleared["panes"][&pane], json!({ "zoom": "2" }), "{cleared}");

    // And a new socket is told, unasked. Nothing restores otherwise: the client has no other
    // source for the zoom it left the pane at.
    let mut second = h.connect(&token).await;
    let restored = until(&mut second, "prefs", 10).await;
    assert_eq!(restored["panes"][&pane], json!({ "zoom": "2" }), "{restored}");
}

/// The protocol says a refused op is acknowledged too, and the client's New sheet clears its
/// in-flight state on the ack alone — so a `manage` that draws only an `error` leaves the sheet
/// spinning forever. `rid` has to survive both refusal paths as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_manage_is_still_acknowledged() {
    let h = harness!("refusedack");
    let readonly = h.token(Role::Readonly).await;
    let mut socket = h.connect(&readonly).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "manage", "op": "close", "at": pane, "rid": "r1" }),
    )
    .await;
    let ack = managed(&mut socket, "close", 10).await;
    assert_eq!(ack["ok"], false, "{ack}");
    assert_eq!(ack["code"], "not_writer", "{ack}");
    assert_eq!(ack["rid"], "r1", "the ack echoes the caller's token: {ack}");
    assert_eq!(until(&mut socket, "error", 10).await["code"], "not_writer");

    // The peer-routing refusal is the other path that built an ack by hand and dropped the `rid`.
    let full = h.token(Role::Full).await;
    let mut writer = h.connect(&full).await;
    until(&mut writer, "hello", 10).await;
    send(
        &mut writer,
        json!({ "t": "manage", "op": "layout.export", "at": "01JNOTANODE/w9:t1", "rid": "r2" }),
    )
    .await;
    let refused = managed(&mut writer, "layout.export", 10).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["code"], "unknown_pane", "{refused}");
    assert_eq!(refused["rid"], "r2", "{refused}");
}

/// Field 5 of `/proc/<pid>/stat`, read past the comm field so a process named `a) b` cannot
/// shift the count.
#[cfg(target_os = "linux")]
fn process_group(pid: u32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(") ")?.1;
    after_comm.split_whitespace().nth(2)?.parse().ok()
}

#[cfg(target_os = "linux")]
fn herdr_pid_for(session: &str) -> Option<u32> {
    let wanted = format!("--session\0{session}\0");
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
        let cmdline = std::fs::read_to_string(entry.path().join("cmdline")).ok()?;
        cmdline.contains(&wanted).then_some(pid)
    })
}

/// A herdr session the node created has to outlive the node. It does not while it is a member of
/// the node's process group: `systemctl restart` and a Ctrl-C on a foreground `kampr serve` both
/// signal the group, and take every agent in every node-created session with them.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_created_session_leaves_the_nodes_process_group() {
    let h = harness!("detach");
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let session = format!("kampr-detach-{}", std::process::id());
    let created = CreatedSession::named(&session);
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.create", "node": node, "name": &session }),
        20,
    )
    .await;
    for _ in 0..100 {
        if created.dir().join("herdr.sock").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let spawned = herdr_pid_for(&session).expect("the created herdr is running");
    let ours = process_group(std::process::id()).expect("our own process group");
    let theirs = process_group(spawned).expect("the created herdr's process group");

    let stopped = ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.stop", "node": node, "name": &session }),
        20,
    )
    .await;
    // N5: a session op answers with a session, so its `id` must not be dressed up as a pane id a
    // client would then try to watch.
    assert_eq!(stopped["id"], session.as_str(), "{stopped}");

    assert_ne!(
        theirs, ours,
        "a created session shares the node's process group, so one signal kills both"
    );
    assert_eq!(theirs, spawned as i32, "a detached session leads its own group");
}

/// Reported from a phone, twice: "creating a new session — session doesn't open when done" and
/// "closing a session — session doesn't close when done". Both ops did exactly what they said.
/// What was wrong was the answer to the question the client asks next: the New sheet's session
/// list is `caps.sessions`, and `caps` was cached for ten seconds *and* acked before the host
/// agreed with it — `server.stop` answers in under a millisecond while `session list` goes on
/// reporting `running: true` for up to 300 ms (#241). So the one refresh that could have shown
/// the operator anything was handed the session set from before the op, by two mechanisms at once.
#[tokio::test(flavor = "multi_thread")]
async fn caps_answers_a_session_op_with_the_session_set_that_op_produced() {
    let h = harness!("capsfresh");
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let session = format!("kampr-capsfresh-{}", std::process::id());
    let _created = CreatedSession::named(&session);

    // Warmed the way a client warms it — on `hello`, long before the operator types a name — so
    // what follows is the answer they would really have been given.
    send(&mut socket, json!({ "t": "caps" })).await;
    let before = until(&mut socket, "caps", 10).await;
    assert_eq!(session_state(&before, &session), None, "{before}");

    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.create", "node": node, "name": &session }),
        20,
    )
    .await;
    send(&mut socket, json!({ "t": "caps" })).await;
    let created = until(&mut socket, "caps", 10).await;
    assert_eq!(
        session_state(&created, &session),
        Some(true),
        "the session the operator just made is missing from the refresh their client sends on its ack: {created}"
    );

    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.stop", "node": node, "name": &session }),
        20,
    )
    .await;
    send(&mut socket, json!({ "t": "caps" })).await;
    let stopped = until(&mut socket, "caps", 10).await;
    assert_eq!(
        session_state(&stopped, &session),
        Some(false),
        "the session is still advertised as running after its own stop was acknowledged: {stopped}"
    );
}

/// The settle that makes a session op's ack honest is a wait of up to five seconds, and it used
/// to run on the dispatch loop. Dispatch is sequential, so a `server.stop` that goes on being
/// listed as running for another 300 ms (#241) was 300 ms in which this socket answered nothing
/// at all — no input to any other pane, no watch, no caps — because somebody stopped a session.
#[tokio::test(flavor = "multi_thread")]
async fn a_settling_session_op_does_not_stop_the_socket_answering_anything_else() {
    let h = harness!("settling");
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let session = format!("kampr-settling-{}", std::process::id());
    let _created = CreatedSession::named(&session);
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.create", "node": node, "name": &session }),
        20,
    )
    .await;

    send(
        &mut socket,
        json!({ "t": "manage", "op": "session.stop", "node": node, "name": &session }),
    )
    .await;
    send(&mut socket, json!({ "t": "ping", "n": 41 })).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut answered = false;
    let ack = loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "never saw the stop acknowledged"
        );
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "pong" && message["n"] == 41 {
            answered = true;
        }
        if message["t"] == "managed" && message["op"] == "session.stop" {
            break message;
        }
    };
    assert!(
        answered,
        "the socket answered nothing until the stop had settled: {ack}"
    );
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["id"], session.as_str(), "{ack}");
}

/// `session.create` used to answer on the spawn alone, which made it a `managed{ok}` for a
/// session that may not exist — the shape of #233, a failure wearing a plausible success. Driven
/// with a herdr that starts, says nothing and leaves: the operator has to be told.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_named_session_that_never_starts_is_refused_rather_than_acknowledged() {
    let bin = tempfile::tempdir().expect("a bin dir");
    let shim = bin.path().join("herdr");
    std::fs::write(&shim, "#!/bin/sh\nexit 0\n").expect("a shim");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let h = harness!("nosession", |c: &mut Config| {
        c.herdr.binary = shim.display().to_string();
    });
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    send(
        &mut socket,
        json!({ "t": "manage", "op": "session.create", "node": node, "name": "kampr-never" }),
    )
    .await;
    let ack = managed(&mut socket, "session.create", 30).await;
    assert_eq!(ack["ok"], false, "{ack}");
    assert_eq!(ack["code"], "herdr_unavailable", "{ack}");
    let said = ack["message"].as_str().unwrap_or_default();
    assert!(said.contains("kampr-never"), "the refusal has to name it: {said}");
}

/// `Some(running)` when `caps` lists the session at all — a stopped one stays listed for ever
/// as `running: false` and is only forgotten when its directory goes (#242), so "gone" and
/// "stopped" are two different answers and the sheet draws them differently.
fn session_state(caps: &Value, name: &str) -> Option<bool> {
    caps["sessions"].as_array()?.iter().find(|s| s["name"] == name)?["running"].as_bool()
}

/// **The two halves of the question, and why a pane needs both.**
///
/// `has_conversation` promised a transcript and delivered `not_found`: it was derived from the
/// pane's *harness*, so a `claude` started a minute ago advertised a conversation nothing could
/// load. Deriving it from the file on disk fixed that and cost the other half — for the whole gap
/// between a session opening and its first prompt landing, a client had no way to *offer* the
/// conversation at all, so a fresh agent could only be talked to through its grid.
///
/// So the entry carries both. `converses` is the adapter half — this node could serve a
/// conversation for this harness — and it is what a client offers the view on. `has_conversation`
/// stays the transcript half, and it is what says whether `convo.load` will answer with anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_freshly_started_agent_offers_its_conversation_before_a_transcript_exists() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
    let home_path = home.path().display().to_string();
    let h = harness!("nojournal", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let hello = until(&mut socket, "hello", 10).await;
    assert_eq!(hello["caps"]["conversation"], true, "{hello}");

    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    become_harness(&h._session, &local, home.path(), "claude").await;
    // Nothing is reported into a pane herdr has not published about yet: a report inside the
    // post-label `unknown` hold is overtaken by herdr's own first screen publish (#405), and every
    // status this test then reports would be racing it.
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    // Give the herd every chance to make the claim before it is disproved.
    let mut claimed = false;
    let mut offered = false;
    for _ in 0..24 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Some(entry) = h.node.herd().pane(&pane) {
            let entry = serde_json::to_value(entry).unwrap();
            claimed |= entry["has_conversation"] == true;
            offered |= entry["converses"] == true;
        }
    }
    assert!(
        !claimed,
        "the pane advertised a conversation that convo.load answers not_found for"
    );
    assert!(
        offered,
        "a claude with an adapter and no transcript yet is still a pane a client may open the \
         conversation on — this is the whole gap between a session starting and its first prompt"
    );

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    send(&mut socket, json!({ "t": "convo.load", "pane": pane })).await;
    assert_eq!(
        until_pane(&mut socket, "error", &pane, 15).await["code"],
        "not_found"
    );

    // And it flips once the transcript is on disk, which is what makes it a derivation rather
    // than a refusal.
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let (body, _) = claude_transcript("/tmp", 2);
    std::fs::write(project.join("9f1c0b2e-0000-4000-8000-000000000043.jsonl"), body).unwrap();
    let mut announced = false;
    for _ in 0..60 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "a transcript on disk never reached the herd");
}

/// In a headless session the PTY does not follow the layout rect — a pane whose rect says 47 is
/// really 93 wide — so reporting the rect as `cols` is reporting a number no row was ever
/// wrapped at. The client prints it to the operator in three places.
#[tokio::test(flavor = "multi_thread")]
async fn an_unmeasured_pane_reports_no_width_rather_than_its_rect() {
    let h = harness!("colslie");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    let rect_before = h._session.call("session.snapshot", json!({})).await["snapshot"]["layouts"][0]["panes"]
        [0]["rect"]["width"]
        .as_u64()
        .expect("a layout rect");
    h._session
        .call(
            "pane.split",
            json!({ "target_pane_id": local, "direction": "right", "focus": false }),
        )
        .await;

    let mut narrowed = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let snapshot = h._session.call("session.snapshot", json!({})).await;
        let rect = snapshot["snapshot"]["layouts"][0]["panes"][0]["rect"]["width"]
            .as_u64()
            .unwrap_or(rect_before);
        if rect < rect_before {
            narrowed = Some(rect);
            break;
        }
    }
    let rect = narrowed.expect("the split never narrowed the rect");

    let mut entry = json!(null);
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Some(pane) = h.node.herd().pane(&pane) {
            entry = serde_json::to_value(pane).unwrap();
            if entry["rows"].as_u64().is_some() {
                break;
            }
        }
    }
    assert_ne!(
        entry["cols"].as_u64(),
        Some(rect),
        "the herd reported the layout rect as a measured width: {entry}"
    );
    assert!(
        entry["cols"].is_null(),
        "an unmeasured pane has no width to report: {entry}"
    );
    // Rows are knowable without measuring — herdr reports the PTY's own viewport — so they stay.
    let viewport = h._session.call("session.snapshot", json!({})).await["snapshot"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pane_id"] == local.as_str())
        .and_then(|p| p["scroll"]["viewport_rows"].as_u64())
        .expect("herdr reports the viewport rows");
    assert_eq!(entry["rows"].as_u64(), Some(viewport), "{entry}");
}

/// Probe #112. The pane's measured width moves once — the layout rect is not the PTY width until
/// something wraps and proves it (probes #68/#69) — and the ring restarts on it. What must not
/// happen is the restart repeating: a quiet pane whose width has settled has nothing new to say,
/// and a ring that threw itself away on every read would re-send its whole history for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_settled_pane_stops_restarting_its_ring() {
    let h = harness!("rewrap");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut socket, "grid.reset", 15).await;
    // Short rows first, so the ring is keyed on the layout rect. Only then a line longer than the
    // pane, which is the one thing that proves the PTY's real width — and the rect is a column
    // wider than the PTY even unsplit (probe #69), so proving it *moves* the ring's width.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "seq 1 200\n" }),
    )
    .await;
    // **How long a node takes to notice its own ring is a fact about the machine.** Twenty-five
    // seconds is the whole of this wait on the laptop this was written on and less than it on a
    // loaded runner, where it failed with `saw ["grid.patch", "herd.patch"]` — a flake about the
    // poll's cadence, on a test about the ring restarting. The budget is a bound on going wrong,
    // not a measurement of going right, so it is generous.
    until_pane(&mut socket, "scrollback", &pane, 60).await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "printf '#%.0s' $(seq 1 400); echo\n" }),
    )
    .await;
    let first = until_pane(&mut socket, "scrollback", &pane, 60).await;

    // Let the pane drain and the width prober settle before measuring.
    let mut settled = first["from_top"].as_u64().expect("from_top");
    let mut era = first["era"].as_u64().unwrap_or_default();
    let settle = tokio::time::Instant::now() + Duration::from_secs(8);
    while tokio::time::Instant::now() < settle {
        if let Some(m) = recv(&mut socket, Duration::from_secs(1)).await
            && m["t"] == "scrollback"
            && m["pane"] == pane.as_str()
            && let Some(from_top) = m["from_top"].as_u64()
        {
            settled = from_top;
            era = m["era"].as_u64().unwrap_or_default();
        }
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while tokio::time::Instant::now() < deadline {
        let Some(m) = recv(&mut socket, Duration::from_secs(1)).await else {
            continue;
        };
        if m["t"] != "scrollback" || m["pane"] != pane.as_str() {
            continue;
        }
        assert_eq!(
            m["from_top"].as_u64(),
            Some(settled),
            "the pane is idle, so its ring must not have restarted; it holds {} rows",
            m["total_rows"]
        );
        // The same claim in the field a client actually restarts on. A new era makes every
        // consumer downstream throw away what it holds and take the whole ring again, so an era
        // that moved on a pane doing nothing would re-send the history for ever.
        assert_eq!(
            m["era"].as_u64().unwrap_or_default(),
            era,
            "the pane is idle, so nothing may put its ring into a new era"
        );
    }
}

/// The count the herd reports for one pane, from a `herd` or a `herd.patch`. `Some(None)` is the
/// field being absent, which is what one viewer looks like on the wire.
fn watchers_in(message: &Value, pane: &str) -> Option<Option<u64>> {
    let lists = [
        &message["panes"],
        &message["changed"]["panes"],
        &message["added"]["panes"],
    ];
    lists
        .iter()
        .filter_map(|l| l.as_array())
        .flatten()
        .find(|p| p["id"] == pane)
        .map(|p| p["watchers"].as_u64())
}

async fn until_watchers(socket: &mut Socket, pane: &str, want: Option<u64>, seconds: u64) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(1)).await else {
            continue;
        };
        if let Some(found) = watchers_in(&message, pane) {
            if found == want {
                return;
            }
            seen.push(found);
        }
    }
    panic!("never saw watchers={want:?} for {pane}; saw {seen:?}");
}

/// Two people can type into one pane and neither could tell. The herd says so now — and it says
/// nothing at all while a pane has one viewer, so the field is a signal rather than noise.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_viewer_is_announced_on_the_pane_they_share() {
    let h = harness!("watchers");
    let token = h.token(Role::Full).await;
    let mut first = h.connect(&token).await;
    until(&mut first, "hello", 10).await;
    let pane = h.pane_id();

    let herd = until(&mut first, "herd", 10).await;
    assert_eq!(
        watchers_in(&herd, &pane),
        Some(None),
        "an unwatched pane says nothing about viewers"
    );

    send(&mut first, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut first, "grid.reset", &pane, 15).await;

    let mut second = h.connect(&token).await;
    until(&mut second, "hello", 10).await;
    send(&mut second, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut second, "grid.reset", &pane, 15).await;
    until_watchers(&mut first, &pane, Some(2), 10).await;

    send(&mut second, json!({ "t": "unwatch", "pane": pane })).await;
    until_watchers(&mut first, &pane, None, 10).await;
}

/// The subscription list, offered to a real herdr.
///
/// All-or-nothing twice over (probes #54, #76): one name herdr will not accept refuses the whole
/// list, and the node then has no events at all and falls back on a sweep measured in tens of
/// seconds with nothing in the log to say why. `pane.output_changed` is exactly such a name —
/// herdr emits it and refuses to subscribe you to it — so no schema check can stand in for this.
#[tokio::test(flavor = "multi_thread")]
async fn herdr_accepts_every_event_the_node_subscribes_to() {
    let session = Session::start("subs").await;
    session
        .call("workspace.create", json!({ "label": "kampr", "cwd": "/tmp" }))
        .await;
    let snapshot = session.call("session.snapshot", json!({})).await;
    let pane = snapshot["snapshot"]["panes"][0]["pane_id"]
        .as_str()
        .expect("a pane")
        .to_string();

    for agents in [vec![], vec![pane]] {
        let subs = kampr_core::herdr_provider::subscriptions(&agents);
        session
            .herdr()
            .subscribe(&subs)
            .await
            .unwrap_or_else(|e| panic!("herdr refused the {}-entry list: {e}", subs.len()));
    }
}

/// Change-to-client latency, which is the price the slow sweep is not allowed to charge.
///
/// The reconciliation sweep is tens of seconds now, so nothing but the event subscription can
/// carry this: a workspace opened at the desk has to be on the phone in a fraction of a second, or
/// the herd is only as current as its slowest timer.
#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_opened_at_the_desk_reaches_a_client_at_once() {
    let h = harness!("evtlatency");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let before: Vec<String> = h.node.herd().panes.iter().map(|p| p.id.clone()).collect();

    let at = tokio::time::Instant::now();
    h._session
        .call("workspace.create", json!({ "label": "second", "cwd": "/tmp" }))
        .await;

    while at.elapsed() < Duration::from_secs(2) {
        let Some(message) = recv(&mut socket, Duration::from_millis(250)).await else {
            continue;
        };
        let fresh = [&message["panes"], &message["added"]["panes"]]
            .iter()
            .filter_map(|l| l.as_array())
            .flatten()
            .filter_map(|p| p["id"].as_str())
            .any(|id| !before.iter().any(|seen| seen == id));
        if fresh {
            eprintln!("a new pane reached the client in {:?}", at.elapsed());
            return;
        }
    }
    panic!("a new workspace took longer than two seconds to reach a connected client");
}

/// A pane whose herdr says `claude`, whose working directory a transcript claims, and whose screen
/// is painted the way Claude 2.1.239 paints one.
///
/// Nothing here is a stub: a real herdr runs the pane, the node's own emulator holds the grid, the
/// journal follows a file on disk, and the frames are read off a websocket.
struct LiveTurn {
    home: tempfile::TempDir,
    work: tempfile::TempDir,
    transcript: PathBuf,
}

impl LiveTurn {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("home");
        let work = tempfile::tempdir().expect("work");
        let cwd = work.path().canonicalize().expect("cwd");
        let slug = cwd.display().to_string().replace('/', "-");
        let project = home.path().join(".claude/projects").join(slug);
        std::fs::create_dir_all(&project).expect("project dir");
        let transcript = project.join("11111111-2222-3333-4444-555555555555.jsonl");
        std::fs::write(&transcript, String::new()).expect("transcript");
        Self {
            home,
            work,
            transcript,
        }
    }

    /// The first record, written **after** the pane exists.
    ///
    /// A harness cannot have written a transcript before the terminal it runs in was opened, and
    /// a node will not serve one that claims to have: the transcripts in a working directory
    /// outnumber the sessions a pane has had, and the ones that predate its harness belong to
    /// somebody else. So the fixture has to happen in the order the real thing happens in.
    fn open(&self) {
        self.append(&json!({
            "type": "user",
            "uuid": "u-1",
            "cwd": self.cwd(),
            "message": { "content": "explain the parser" },
        }));
    }

    fn append(&self, record: &Value) {
        let mut line = record.to_string();
        line.push('\n');
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&self.transcript)
            .expect("open transcript");
        use std::io::Write;
        file.write_all(line.as_bytes()).expect("append");
    }

    fn cwd(&self) -> String {
        self.work.path().canonicalize().unwrap().display().to_string()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_in_progress_streams_off_the_screen_and_yields_to_the_record() {
    let fixture = LiveTurn::new();
    let home = fixture.home.path().to_path_buf();
    let h = harness!("liveturn", |config: &mut Config| {
        config.journals.home = home.display().to_string();
    });
    // A second workspace, because the harness's own is rooted at /tmp and a transcript is found
    // through the pane's working directory.
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd() }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd()).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();
    fixture.open();

    // Herdr detects a harness by scraping the screen, so a test that wants a `claude` pane at
    // `working` says so through the same API a plugin would — over a pane that really is running
    // a process by that name, because a node serves no conversation to one that is not.
    become_painter(&h._session, &local, fixture.home.path(), "claude").await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "source": "kampr-test", "agent": "claude", "state": "working" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 20).await;
    assert_eq!(
        opening["turns"].as_array().map(Vec::len),
        Some(1),
        "the transcript opens with the operator's own turn and nothing else"
    );

    // The message arrives in two paints, because a block earns its preview by growing.
    paint_screen(
        &mut socket,
        &pane,
        &painted(&[
            "● The parser is a state machine over the byte stream, and every escape",
            "  sequence is one walk through it.",
        ]),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    paint_screen(
        &mut socket,
        &pane,
        &painted(&[
            "● The parser is a state machine over the byte stream, and every escape",
            "  sequence is one walk through it.",
            "  Printable text takes the short path and lands in a cell; a control byte",
            "  takes the long one.",
        ]),
    )
    .await;

    let live = until_live(&mut socket, &pane, 20).await.expect("a live turn");
    let text = live["blocks"][0]["text"].as_str().expect("md").to_string();
    assert_eq!(live["id"], "live");
    assert_eq!(live["role"], "assistant");
    assert!(
        text.starts_with("The parser is a state machine over the byte stream"),
        "the marker is layout and the wrap indent is stripped: {text:?}"
    );
    assert!(
        !text.contains('●') && !text.contains("printf"),
        "neither the harness's glyph nor the shell that painted it: {text:?}"
    );

    // The record lands, unwrapped and in markdown, exactly as Claude writes one.
    fixture.append(&json!({
        "type": "assistant",
        "uuid": "a-1",
        "message": { "content": [ { "type": "text", "text":
            "The **parser** is a state machine over the byte stream, and every escape sequence is one walk through it.\n\nPrintable text takes the short path and lands in a cell; a control byte takes the long one." } ] },
    }));

    // What a client is drawing after each frame, applied the way `PaneState.applyConvoTurn` does:
    // a live turn with blocks stands, one without is gone, and a frame that names neither leaves
    // it where it was. **The record and the withdrawal share a frame.** In two frames the client
    // spends the gap between them drawing the message twice — the preview, and the record filed
    // under it — and then jumps as the preview goes (the operator's *"rewrites over existing
    // text"*).
    let mut standing = true;
    let mut authoritative = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline && !authoritative {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] != "convo.turn" || message["pane"] != pane.as_str() {
            continue;
        }
        let turns = message["turns"].as_array().cloned().unwrap_or_default();
        authoritative = turns.iter().any(|turn| turn["id"] == "a-1");
        if let Some(live) = turns.iter().rev().find(|turn| turn["id"] == "live") {
            standing = !live["blocks"].as_array().is_none_or(Vec::is_empty);
        }
        assert!(
            !(authoritative && standing),
            "the record arrived with the preview still standing, so the client drew the message \
             twice: {message}"
        );
    }
    assert!(authoritative, "the transcript record never arrived");

    // And nothing is streamed for a client that did not ask for the conversation.
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 20).await;
    paint_screen(
        &mut socket,
        &pane,
        &painted(&["● A second message nobody asked to see, growing"]),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    paint_screen(
        &mut socket,
        &pane,
        &painted(&[
            "● A second message nobody asked to see, growing",
            "  across two paints so it would qualify.",
        ]),
    )
    .await;
    assert!(
        until_live(&mut socket, &pane, 6).await.is_none(),
        "a pane watched without `conversation` runs no pump and reads no screen"
    );
}

/// The next `convo.turn` carrying the reserved live id, or `None` if none arrives in time.
async fn until_live(socket: &mut Socket, pane: &str, seconds: u64) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] != "convo.turn" || message["pane"] != pane {
            continue;
        }
        for turn in message["turns"].as_array().unwrap_or(&Vec::new()) {
            if turn["id"] == "live" && !turn["blocks"].as_array().is_none_or(Vec::is_empty) {
                return Some(turn.clone());
            }
        }
    }
    None
}

async fn report(session: &Session, pane: &str, state: &str) {
    session
        .call(
            "pane.report_agent",
            json!({ "pane_id": pane, "agent": "claude", "source": "kampr-test", "state": state }),
        )
        .await;
}

/// Herdr's own answer for the pane, waited for — and the point of waiting is that it is the state
/// every assertion below is *against*. A wire that says `done` proves nothing if herdr never
/// synthesised one, and `done` is synthesised only on the `working`→`idle` edge (#357), so a
/// second report that overtakes the first arms nothing at all.
async fn herdr_says(session: &Session, pane: &str, want: &str) {
    let mut saw = String::new();
    for _ in 0..100 {
        saw = session.call("pane.get", json!({ "pane_id": pane })).await["pane"]["agent_status"]
            .as_str()
            .expect("an agent_status")
            .to_string();
        if saw == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("herdr never said {want} about {pane}; it says {saw:?}");
}

/// Herdr's *own* first answer about the pane, waited for before anything is reported into it —
/// which is what makes `done` armable at all.
///
/// A label attaches ~0.2 s after the process appears and herdr then holds `unknown` for 3.33 s
/// before its idle fallback publishes (#360). A `working` report inside that window publishes
/// `working` — the report outranks the fallback (#358), and `pane.get` reads `working` for as long
/// as you care to poll — but it arms `done` for only ~0.4 s: the first screen publish lands *after*
/// the report and takes the pane's transition history with it, so the `idle` report that follows is
/// no longer the `working`→`idle` edge `done` is synthesised from, and no later report re-arms it.
/// Past that first publish the arming is durable, measured out to 10 s (#405). Locally the two
/// reports are 2 ms apart and land inside the window; a loaded runner is where the 0.4 s is spent.
///
/// This is a read, so it moves nothing (#357), and it waits on `agent` too: a status that settled
/// before herdr saw the process is the fallback for a pane with no agent, not this pane's.
async fn herdr_has_scraped(session: &Session, pane: &str) {
    // Generous on purpose. herdr publishes its own detection about four seconds after the process
    // appears (#405) and on its own clock, and a loaded full-suite run is where the extra minutes
    // are spent: this failed once with `agent_status: unknown` and passed alone. A deadline is not
    // the assertion here — the scrape still has to happen — and the sibling caller above waits the
    // same four minutes for the same event, so the two stay in step.
    herdr_pane(session, pane, 240, "scraped an agent out of", |p| {
        p["agent"] == "claude" && p["agent_status"] == "idle"
    })
    .await;
}

/// Herdr's own answer about a pane, polled until it is the one asked for.
///
/// Every caller is waiting on something herdr does on its own clock rather than on anything this
/// suite drives, so the failure message carries what herdr last said — a pane that never got a
/// label and a pane whose label is the wrong one are different faults and used to read alike.
async fn herdr_pane(
    session: &Session,
    pane: &str,
    seconds: u64,
    what: &str,
    ready: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut saw = Value::Null;
    while tokio::time::Instant::now() < deadline {
        saw = session.call("pane.get", json!({ "pane_id": pane })).await["pane"].clone();
        if ready(&saw) {
            return saw;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("herdr never {what} {pane}; it says {saw}");
}

/// The pane's status as the herd holds it *now*, rather than as some frame once carried it.
///
/// The socket is the honest level for "the client is told", and its sibling above uses it. It is
/// the wrong level for a claim about which of two sources won, because a patch built before the
/// state was armed says `working` for reasons that have nothing to do with `done`. The model is
/// the newest answer there is, and it is the value the encoder serialises.
async fn until_herd(h: &Harness, pane: &str, want: &str) {
    let mut saw = String::new();
    for _ in 0..150 {
        saw = h
            .node
            .herd()
            .pane(pane)
            .map(|entry| serde_json::to_value(entry).unwrap()["agent_status"].to_string())
            .unwrap_or_default();
        if saw.trim_matches('"') == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the herd never called {pane} {want}; it says {saw}");
}

/// A rebuild, asked for by a read.
///
/// A marker changing on disk signals nothing — no herdr event, no provider revision — and the
/// sweep behind it is `HERD_RECONCILE`, thirty seconds. The watcher count is the one thing a
/// client can move that rebuilds the model on demand, and watching leaves herdr's own answer
/// exactly where it was: every read does (#357).
async fn pump(socket: &mut Socket, pane: &str) {
    send(socket, json!({ "t": "watch", "pane": pane })).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(socket, json!({ "t": "unwatch", "pane": pane })).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
}

/// One `claude`-shaped harness in a pane, and the session file it would have written.
///
/// The process is real: a copy of `sleep` under the name the pane's harness has, run in the pane
/// so that herdr's own `pane.process_info` reports it and the node reads its pid from there. What
/// is written by hand is only the *contents* of `~/.claude/sessions/<pid>.json`, whose shape is
/// checked against a verbatim capture of `claude` 2.1.239 in
/// `kampr-journal/tests/fixtures/identity`.
/// A herdr session the [`Harnessed`] fixture can drive, whichever suite started it.
pub(crate) trait Calls {
    fn call(&self, method: &str, params: Value) -> impl std::future::Future<Output = Value>;
}

impl Calls for Session {
    fn call(&self, method: &str, params: Value) -> impl std::future::Future<Output = Value> {
        Session::call(self, method, params)
    }
}

pub(crate) struct Harnessed {
    home: PathBuf,
    project: PathBuf,
    pub(crate) cwd: String,
    binary: PathBuf,
}

impl Harnessed {
    pub(crate) fn new(home: &Path, work: &Path) -> Self {
        let cwd = work.canonicalize().unwrap().display().to_string();
        let project = home.join(".claude/projects").join(cwd.replace('/', "-"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(home.join(".claude/sessions")).unwrap();
        let binary = home.join("claude");
        kampr_testkit::named_sleeper(&binary);
        Self {
            home: home.to_path_buf(),
            project,
            cwd,
            binary,
        }
    }

    /// Runs the harness in the pane and waits for herdr to report it, answering with its pid.
    pub(crate) async fn start(&self, session: &impl Calls, local: &str) -> u32 {
        session
            .call(
                "pane.send_text",
                json!({ "pane_id": local, "text": format!("{} 600\n", self.binary.display()) }),
            )
            .await;
        foreground_named(session, local, "claude").await
    }

    pub(crate) async fn stop(&self, session: &impl Calls, local: &str, pid: u32) {
        let _ = std::fs::remove_file(self.session_file(pid));
        session
            .call("pane.send_keys", json!({ "pane_id": local, "keys": ["ctrl+c"] }))
            .await;
        for _ in 0..100 {
            if !Path::new(&format!("/proc/{pid}")).exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn session_file(&self, pid: u32) -> PathBuf {
        self.home.join(".claude/sessions").join(format!("{pid}.json"))
    }

    /// What the harness publishes about itself, with the pid and `procStart` of the process that
    /// is really running — so a node that checks them against `/proc` is checking real values.
    pub(crate) fn announce(&self, pid: u32, id: &str) {
        self.announce_status(pid, id, "idle");
    }

    fn announce_status(&self, pid: u32, id: &str, status: &str) {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("/proc stat");
        let start = stat[stat.rfind(") ").unwrap() + 2..]
            .split_whitespace()
            .nth(19)
            .expect("field 22")
            .to_string();
        let record = json!({
            "pid": pid, "sessionId": id, "cwd": self.cwd, "procStart": start,
            "version": "2.1.239", "kind": "interactive", "entrypoint": "cli", "status": status,
        });
        std::fs::write(self.session_file(pid), record.to_string()).unwrap();
    }

    /// A transcript whose session launched a background shell and was never told it finished —
    /// which is the ordinary shape, not a broken one: the `tool_result` arrives at launch carrying
    /// only a `backgroundTaskId`, and the ending is a `queue-operation` that may never come
    /// ([#418](#)).
    fn launched(&self, id: &str, title: &str) {
        let at = |offset: i64| {
            (time::OffsetDateTime::now_utc() + time::Duration::seconds(offset))
                .replace_nanosecond(0)
                .unwrap()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap()
        };
        let launch = json!({
            "type": "assistant", "uuid": format!("{id}-1"), "cwd": self.cwd, "timestamp": at(0),
            "message": { "content": [
                { "type": "tool_use", "id": "bg1", "name": "Bash",
                  "input": { "run_in_background": true, "description": title } }
            ] },
        });
        let ack = json!({
            "type": "user", "uuid": format!("{id}-2"), "cwd": self.cwd, "timestamp": at(0),
            "toolUseResult": { "stdout": "", "backgroundTaskId": "b1" },
            "message": { "content": [
                { "type": "tool_result", "tool_use_id": "bg1" }
            ] },
        });
        std::fs::write(
            self.project.join(format!("{id}.jsonl")),
            format!("{launch}\n{ack}\n"),
        )
        .unwrap();
    }

    /// A further turn on a transcript that is already open, which is what the follow tick sends
    /// as a `convo.turn` rather than as a page.
    fn append(&self, id: &str, uuid: &str, text: &str) {
        let at = time::OffsetDateTime::now_utc()
            .replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let record = json!({
            "type": "assistant", "uuid": uuid, "cwd": self.cwd, "timestamp": at,
            "message": { "content": [ { "type": "text", "text": text } ] },
        });
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.project.join(format!("{id}.jsonl")))
            .unwrap();
        std::io::Write::write_all(&mut file, format!("{record}\n").as_bytes()).unwrap();
    }

    /// A one-turn transcript for a session, stamped `offset` seconds from now — so a test can put
    /// another run's transcript *ahead* of the one the pane is really on.
    pub(crate) fn transcript(&self, id: &str, text: &str, offset: i64) {
        let at = (time::OffsetDateTime::now_utc() + time::Duration::seconds(offset))
            .replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let record = json!({
            "type": "assistant", "uuid": format!("{id}-1"), "cwd": self.cwd, "timestamp": at,
            "message": { "content": [ { "type": "text", "text": text } ] },
        });
        std::fs::write(self.project.join(format!("{id}.jsonl")), format!("{record}\n")).unwrap();
    }
}

/// **A harness herdr has no rules for, end to end.** herdr labels a pane with its foreground
/// process's name and nothing else (#75) — a copy of `sleep` named `omp` is served as an `omp`
/// pane — and it carries no `omp` detection manifest at all: `agent explain` returns
/// `evaluated_rules: []` and `default_known_agent_idle_fallback`, so the pane reports **`idle`
/// through a whole working turn and through an approval dialog**, measured against the real
/// harness. What omp does publish is its own terminal title, whose separator is the run state:
/// `>` the operator's turn, a braille spinner frame while it works, `!` blocked on a person.
///
/// So this drives the two states herdr cannot reach past its own answer, with herdr's `idle`
/// asserted underneath each one — a test that passed with the title unread would be a test of
/// nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_herdr_has_no_rules_for_is_read_off_the_title_its_harness_writes() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let binary = home.path().join("omp");
    kampr_testkit::named_sleeper(&binary);
    let cwd = work.path().canonicalize().unwrap().display().to_string();
    let home_path = home.path().display().to_string();
    let h = harness!("omp-title", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call("workspace.create", json!({ "label": "omp", "cwd": cwd }))
        .await;
    let pane = h.pane_with_cwd(&cwd).await.expect("the omp pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    for (separator, want) in [('⠹', "working"), ('!', "blocked"), ('>', "idle")] {
        // The title is written before the harness takes the pane, which is the order omp itself
        // writes it in: the shell is what runs `printf`, and the state stands for as long as the
        // process the title belongs to does.
        h._session
            .call(
                "pane.send_text",
                json!({ "pane_id": local, "text": format!(
                    "printf '\\033]0;\u{3c0} {separator} probe\\a'; {} 600\n",
                    binary.display()
                ) }),
            )
            .await;
        // Same herdr clock, same reason as `herdr_has_scraped` — long enough for a loaded runner.
        herdr_pane(&h._session, &local, 180, "labelled an omp in", |p| {
            p["agent"] == "omp"
                && p["terminal_title"]
                    .as_str()
                    .is_some_and(|t| t.contains(separator))
        })
        .await;
        // herdr holds `unknown` for 3.33 s after a label attaches with nothing matching, and then
        // publishes its idle fallback (#360) — which is the answer it will now keep, whatever the
        // pane is doing.
        herdr_says(&h._session, &local, "idle").await;
        until_herd(&h, &pane, want).await;
        let seen = h._session.call("pane.get", json!({ "pane_id": local })).await;
        assert_eq!(
            seen["pane"]["agent_status"], "idle",
            "and herdr never moved off it: {seen}"
        );
        h._session
            .call("pane.send_keys", json!({ "pane_id": local, "keys": ["ctrl+c"] }))
            .await;
        a_pane_at_its_shell(&h._session, &local).await;
    }
}

/// The operator's two reports, end to end: *"i opened claude on a terminal … that had never
/// opened claude and its showing me the most recent session"*, and *"closed claude -> opened
/// again fresh session -> conversation panel showing old and not updating to new at all"*.
///
/// Both are one defect — a transcript resolved from the pane's *directory* — and both are driven
/// here against a real herdr, with a real process in the pane and the pid read out of herdr's own
/// `pane.process_info`. The decoy transcript is deliberately the newest thing in the directory,
/// which is what every previous rule went by.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_shows_the_session_its_own_process_is_on_and_moves_when_it_restarts() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("identity", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let first = fixture.start(&h._session, &local).await;
    fixture.announce(first, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    // Somebody else working in the same directory while this pane sat idle, and the newest
    // transcript in it by half a minute — which is what every rule before this one went by.
    fixture.transcript("99999999-9999-4999-8999-999999999999", "SOMEBODY ELSE", -30);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;

    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let turns = opening["turns"].as_array().expect("turns").clone();
    assert_eq!(
        turns.len(),
        1,
        "the pane's own session, not the directory's newest: {opening}"
    );
    assert_eq!(turns[0]["blocks"][0]["text"], "FIRST SESSION");
    let stale: Vec<String> = turns
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    // Quit the agent and start a fresh one in the same pane, in the same directory. Nothing about
    // the pane changes except the process — herdr goes on reporting `claude` throughout, because
    // its detection is a screen scrape and this test is what a stale one looks like.
    fixture.stop(&h._session, &local, first).await;
    // And somebody else works in the directory in the gap — after the pane's *shell* started, so
    // only the harness's own start time excludes it, and there is no harness.
    fixture.transcript("99999999-9999-4999-8999-999999999998", "SOMEBODY ELSE AGAIN", 0);
    assert!(
        !h.goes_on_claiming_a_conversation(&pane).await,
        "a pane with nothing running in it advertised the directory's newest transcript"
    );
    let second = fixture.start(&h._session, &local).await;
    assert_ne!(second, first);
    fixture.announce(second, "22222222-2222-4222-8222-222222222222");
    fixture.transcript("22222222-2222-4222-8222-222222222222", "SECOND SESSION", 0);

    // The new conversation arrives, and the old one is taken off the client first — a page merges
    // by id, so without the withdrawal the new turns land *above* the old ones and the panel
    // reads as though it never updated.
    let stale = moved_to(&mut socket, &pane, &stale, "SECOND SESSION").await;

    // `/clear` is the same move without a new process: claude rewrites `sessionId` in place in
    // `~/.claude/sessions/<pid>.json` and opens a new transcript under the same pid, so nothing
    // about the pane changes at all (#259). `/compact` does neither and never moves a pane.
    fixture.announce(second, "33333333-3333-4333-8333-333333333333");
    fixture.transcript("33333333-3333-4333-8333-333333333333", "AFTER CLEAR", 0);
    moved_to(&mut socket, &pane, &stale, "AFTER CLEAR").await;
}

/// The operator: *"if there are multiple questions answering the first doesn't update to show the
/// second question"*.
///
/// **One `AskUserQuestion` call can carry several questions, and answering one does not unblock
/// the pane** — the harness draws the next one in its place and goes on waiting. Nothing about the
/// pane changes: no status edge, no provider revision, and no new *turn* — the second question
/// is drawn inside a call the transcript already carries (#539), where once it carried nothing at
/// all ([#42](#)). So the only thing that could notice
/// was a re-read of the screen, and a single-answer dialog stopped being re-read the moment it was
/// first published. The strip on the phone stayed on question one for as long as the operator
/// cared to look at it, and the presses it offered answered whatever was actually on screen.
///
/// Measured as [#492](#). The second question is painted here rather than answered, because what
/// is under test is the node noticing that the screen moved — not Claude's own dialog, which [#413](#) and [#421](#)
/// measured and which is what the shape below is copied from.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_question_in_place_of_the_first_reaches_the_client() {
    let h = harness!("nextquestion");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut socket, &pane, &local).await;

    let dialog = |question: &str, first: &str, second: &str| {
        format!(
            " \\u{{2610}} Indentation\\n\\n{question}\\n\\n             1. {first}\\n             2. {second}"
        )
    };
    paint_screen(
        &mut socket,
        &pane,
        &dialog("Which indentation do you prefer?", "Tabs", "Spaces"),
    )
    .await;
    assert!(
        drawn(&h, &local, "Which indentation do you prefer?", 60).await,
        "the first dialog never reached the screen",
    );
    report(&h._session, &local, "blocked").await;
    until_herd(&h, &pane, "blocked").await;

    let first = until_pane(&mut socket, "pending", &pane, 20).await;
    assert_eq!(first["question"], "Which indentation do you prefer?", "{first}");

    // The operator answers, at the desk or from the phone. The harness replaces the dialog with
    // its next question and stays blocked — which is the whole of what used to be invisible.
    paint_screen(
        &mut socket,
        &pane,
        &dialog("Which line width do you prefer?", "80 columns", "100 columns"),
    )
    .await;
    assert!(
        drawn(&h, &local, "Which line width do you prefer?", 60).await,
        "the second dialog never reached the screen",
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut moved = Value::Null;
    while tokio::time::Instant::now() < deadline {
        let Some(frame) = recv(&mut socket, Duration::from_secs(1)).await else {
            continue;
        };
        if frame["t"] == "pending" && frame["pane"] == pane && frame["question"] != first["question"] {
            moved = frame;
            break;
        }
    }
    assert_ne!(
        moved,
        Value::Null,
        "the strip stayed on the question that had already been answered"
    );
    assert_eq!(moved["question"], "Which line width do you prefer?", "{moved}");
    assert_eq!(moved["options"][0]["label"], "80 columns", "{moved}");
}

/// The operator, on 0.1.57: *"closed Claude, opened again in the same terminal and the
/// conversation pane is showing me 2 terminals still running"*.
///
/// **The node's own audit log is what caught this**, on the operator's machine: `conversation
/// opened … handle="cwd"` naming the transcript of the session that had just been quit, four
/// seconds before the replacement `claude` forked. The window is real and it was measured — Claude
/// removes `~/.claude/sessions/<pid>.json` **50 ms** into `/exit` and the process outlives it by
/// **1.05 s** (probe #476) — so for that second the pane has a live harness that names no session,
/// the exact handle is gone, and the working directory answers with the conversation that is
/// closing. Everything in it is republished, including its running launches.
///
/// The second half is the one that made it stand for 2 min 22 s rather than a second: **nothing
/// takes facets off a client**. `moved()` needs a session on both sides, so `something → nothing`
/// retires no turns; `refold` only runs while a transcript is open; and the client's `facets` only
/// ever changes when a `convo.facets` arrives. So the last strip published before the agent was
/// quit stands over whatever comes next — and if the operator never restarts, it stands for good.
///
/// A launch is only ever closed by a record ([#418](#)), and a harness that has gone writes none,
/// which is why this cannot be answered inside the transcript.
#[tokio::test(flavor = "multi_thread")]
async fn quitting_the_agent_takes_what_it_had_running_off_the_client() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("quit-running", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.launched("11111111-1111-4111-8111-111111111111", "the client gate");
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;

    let opening = until_pane(&mut socket, "convo.facets", &pane, 25).await;
    assert_eq!(
        opening["facets"]["running"][0]["title"], "the client gate",
        "the launch has to be on the strip to begin with, or nothing is tested: {opening}"
    );

    // The operator quits. The marker goes first and the process follows, which is the order
    // measured — and neither writes a completion for the shell it left running.
    fixture.stop(&h._session, &local, pid).await;

    let cleared = until_facets(&mut socket, &pane, 40, |facets| {
        facets["running"].as_array().is_none_or(|r| r.is_empty())
    })
    .await;
    assert!(
        cleared.is_some(),
        "the strip from the session that was quit stood on the client with nothing to end it"
    );
}

/// The same defect one screen away: the transcript moves while nobody is watching the pane.
///
/// **The withdrawal lives with the pump and the conversation lives with the client, and the two
/// have different lifetimes.** A pump is created by `watch` and aborted by `unwatch` — which is
/// what leaving a pane's screen does — while the client's turns are kept for the life of the app.
/// So a `/clear` between leaving a pane and coming back is served by a pump that has never shown
/// this client anything, withdraws nothing, and sends a page whose ids match none of what is on
/// the screen: the new conversation lands *above* the old one and the panel reads as though it
/// never updated.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_moved_while_the_pane_was_unwatched_is_still_taken_off_the_client() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("unwatched", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let turns = opening["turns"].as_array().expect("turns").clone();
    assert_eq!(turns[0]["blocks"][0]["text"], "FIRST SESSION", "{opening}");
    let mut stale: Vec<String> = turns
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    // The conversation goes on after its first page, and a turn that arrived as a revision is on
    // the client exactly as firmly as one that arrived in the page.
    fixture.append(
        "11111111-1111-4111-8111-111111111111",
        "first-session-2",
        "STILL THE FIRST SESSION",
    );
    let grown = until_pane(&mut socket, "convo.turn", &pane, 25).await;
    assert_eq!(grown["turns"][0]["id"], "first-session-2", "{grown}");
    stale.push("first-session-2".to_string());

    // The operator leaves the pane's screen. `AppState` unwatches, and the client keeps every
    // turn it was ever sent — `paneStates` is never pruned.
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    // And `/clear`s in the terminal while the phone is on some other screen.
    fixture.announce(pid, "22222222-2222-4222-8222-222222222222");
    fixture.transcript("22222222-2222-4222-8222-222222222222", "AFTER CLEAR", 0);

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    moved_to(&mut socket, &pane, &stale, "AFTER CLEAR").await;
}

/// Herdr decides a pane's agent status by scraping its screen (#75), and a pane blocked on a
/// prompt looks exactly like a pane that has finished — so `blocked` is a state the scrape
/// structurally cannot reach, and it answers `idle` for both.
///
/// The harness writes down what it is actually doing, in a file this node already opens once per
/// pane per rebuild for the title. Asserted against herdr saying something *else*, on purpose: a
/// test that only checked the status arrived would pass with the override removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_says_it_is_waiting_outranks_the_screen_that_says_it_is_working() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("waiting", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce_status(pid, "33333333-3333-4333-8333-333333333333", "waiting");
    report(&h._session, &local, "working").await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until_status(&mut socket, &pane, "blocked", 30).await;
}

/// The operator's report: *"when an agent is done done — wasm desktop at least doesn't show
/// anything, just goes grey."*
///
/// Herdr's `done` is a pane that finished `working`→`idle` while **unfocused** (#357) — the
/// operator's unread flag — and a finished Claude session writes `status: "idle"` into its own
/// marker at that same moment. Both are true; `done` is the one that also says nobody has looked.
/// The harness outranking the screen turned that into a demotion, and `Idle` renders grey with no
/// status mark at all, which is the "doesn't show anything".
///
/// The mutation that must fail: take the `done` arm off `settled_status` in `state.rs` and this
/// hangs on `idle` for the full thirty seconds.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_that_finished_unwatched_stays_done_when_its_harness_says_idle() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("done", |c: &mut Config| c.journals.home = home_path);
    // `workspace.create` does not take the focus, so the harness's own `kampr` workspace keeps it
    // and this pane is the unfocused one `done` needs. Nothing here focuses anything: `pane`,
    // `tab` and `workspace` focus all destroy the marker under test.
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce_status(pid, "44444444-4444-4444-8444-444444444444", "idle");
    herdr_has_scraped(&h._session, &local).await;
    report(&h._session, &local, "working").await;
    herdr_says(&h._session, &local, "working").await;
    report(&h._session, &local, "idle").await;
    herdr_says(&h._session, &local, "done").await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until_status(&mut socket, &pane, "done", 30).await;
}

/// The operator's report: *"sessions that haven't been touched at all get flagged as done and move
/// up the top of the list with a 'now' edit time. this consistently happens after restarts."*
///
/// A client marks a `done` read against the pane's `updated_at`, because herdr's own marker only
/// clears on a focus (#357) and a read here must not press one. So `updated_at` moving is the
/// client's cue that the pane finished *again* — and a node that stamps every pane it has never
/// seen with the time it first looked re-arms every read `done` on the herd each time it starts.
///
/// The time the conversation last moved is the transcript's own, and it is the same for every
/// node that reads it: this one, the one that replaces it, and a hub relaying either.
///
/// The mutation that must fail: stamp a pane on first sight with `now` again and the first
/// assertion finds this morning's transcript called a minute old.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_node_calls_a_quiet_conversation_as_old_as_its_transcript() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("quiet", {
        let home_path = home_path.clone();
        move |c: &mut Config| c.journals.home = home_path
    });
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();
    let id = "66666666-6666-4666-8666-666666666666";
    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, id);
    fixture.transcript(id, "A TURN FROM THIS MORNING", -3 * 3600);
    let written = std::time::SystemTime::now() - Duration::from_secs(3 * 3600);
    std::fs::File::options()
        .append(true)
        .open(fixture.project.join(format!("{id}.jsonl")))
        .unwrap()
        .set_modified(written)
        .unwrap();
    let expected = time::OffsetDateTime::from(written)
        .replace_nanosecond(0)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();

    let first = conversation_stamp(&h.node, &local).await;
    assert_eq!(
        first, expected,
        "a pane whose conversation last moved three hours ago was stamped {first}"
    );

    let state = tempfile::tempdir().unwrap();
    let mut config = Config::bootstrap("restarted");
    config.muffit.enabled = Some(false);
    config.update.check = false;
    config.herdr.socket = h._session.socket.display().to_string();
    config.native.root = "/nowhere/native".into();
    config.herdr.binary = kampr_testkit::herdr_on_path().display().to_string();
    config.herdr.sessions = Some(Vec::new());
    config.journals.home = home_path;
    let (restarted, _, server) = serve_config(config, &state).await;
    let again = conversation_stamp(&restarted, &local).await;
    server.abort();
    assert_eq!(
        again, first,
        "the node that replaced it called the same pane touched at {again}"
    );
}

/// The operator's report: *"when i leave a claude instance open kampr marks it as modified
/// randomly"*. An idle Claude keeps appending to its transcript with nothing said — a
/// `bridge-session` each time Remote Control reconnects, a `cost-state`, a `last-prompt`, an
/// `atis-latch` — measured on this machine at 36 `bridge-session` records on a session whose last
/// turn was four days earlier, and an mtime from that morning. Stamped by mtime, every one of them
/// moved `updated_at`, and every move re-raised a `done` the operator had already read.
///
/// The mutation that must fail: stamp off the file's mtime again and the pane is called touched
/// the moment the bookkeeping lands.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_claude_writing_bookkeeping_into_its_transcript_has_not_moved_the_conversation() {
    use std::io::Write as _;
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("bookkeeping", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();
    let id = "77777777-7777-4777-8777-777777777777";
    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, id);
    fixture.transcript(id, "THE LAST THING ANYBODY SAID", -3 * 3600);
    let said = (time::OffsetDateTime::now_utc() - time::Duration::seconds(3 * 3600))
        .replace_nanosecond(0)
        .unwrap();
    let mut file = std::fs::File::options()
        .append(true)
        .open(fixture.project.join(format!("{id}.jsonl")))
        .unwrap();
    for record in [
        json!({ "type": "bridge-session", "sessionId": id, "bridgeSessionId": "cse_0", "lastSequenceNum": 213 }),
        json!({ "type": "cost-state", "sessionId": id, "totalCostUSD": 9.65 }),
        json!({ "type": "last-prompt", "lastPrompt": "yes please", "sessionId": id }),
        json!({ "type": "atis-latch", "sessionId": id }),
    ] {
        writeln!(file, "{record}").unwrap();
    }
    drop(file);

    let stamp = conversation_stamp(&h.node, &local).await;
    let at = time::OffsetDateTime::parse(&stamp, &time::format_description::well_known::Rfc3339).unwrap();
    assert!(
        (at - said).abs() <= time::Duration::seconds(2),
        "a conversation nobody has spoken in for three hours was stamped {stamp}"
    );
}

async fn conversation_stamp(node: &Arc<Node>, local: &str) -> String {
    let suffix = format!("/{local}");
    let mut saw = None;
    for _ in 0..150 {
        let herd = node.herd();
        let entry = herd
            .panes
            .iter()
            .find(|p| p.id.ends_with(&suffix) && p.has_conversation);
        if let Some(entry) = entry {
            saw = entry.updated_at.clone();
            if let Some(at) = &saw {
                return at.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the herd never served {local} with a conversation and a stamp; last saw {saw:?}");
}

/// The three the harness still outranks, on one pane in sequence: `done` is the exception it may
/// not correct, not the end of the override.
///
/// Every step moves the herd off the answer the step before it left, and every step's herdr state
/// is confirmed with herdr *before* the assertion — a wire that says `working` proves nothing
/// about `done` if herdr never synthesised one. The mutation that must fail: delete the override
/// from `build_model` and the pane never leaves what herdr scraped — `done` at the second step
/// and the third, `working` at the fourth.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_still_outranks_the_screen_for_every_word_that_is_not_done() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("outranks", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();
    let pid = fixture.start(&h._session, &local).await;
    let session = "55555555-5555-4555-8555-555555555555";

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    // Nothing written down yet, so the herd carries herdr's own answer and nothing else — and
    // herdr's own answer is what the step after this one needs to have landed before it reports.
    herdr_has_scraped(&h._session, &local).await;
    until_herd(&h, &pane, "idle").await;

    report(&h._session, &local, "working").await;
    herdr_says(&h._session, &local, "working").await;
    report(&h._session, &local, "idle").await;
    herdr_says(&h._session, &local, "done").await;
    until_herd(&h, &pane, "done").await;

    // A pane that has started again is not one waiting to be read, whatever herdr synthesised.
    fixture.announce_status(pid, session, "busy");
    pump(&mut socket, &pane).await;
    until_herd(&h, &pane, "working").await;

    // And `waiting` is the word the scrape structurally cannot reach (#360), over `done` as over
    // anything else herdr can publish.
    fixture.announce_status(pid, session, "waiting");
    pump(&mut socket, &pane).await;
    until_herd(&h, &pane, "blocked").await;

    // The half of the override that has nothing to do with `done`: a screen herdr reads as
    // working, against a harness that says it has stopped.
    report(&h._session, &local, "working").await;
    herdr_says(&h._session, &local, "working").await;
    fixture.announce_status(pid, session, "idle");
    pump(&mut socket, &pane).await;
    until_herd(&h, &pane, "idle").await;
}

/// The same move, with the operator *looking at* the pane.
///
/// A `/clear` or a restart points the marker at a session whose transcript does not exist
/// until a first message is sent — 0.1 s after a `/clear` and 2 min 42 s from launch,
/// measured ([#259](docs/03-probe-log.md), #311). For that whole window this node has no
/// conversation to send, and it used to send nothing at all: the previous session's turns
/// stayed on the screen and took no new ones, which is the panel "showing old and not
/// updating to new at all" seen from the node's end.
///
/// The mutation that must fail: take the retirement off the move and this hangs, holding a
/// conversation the pane has already left.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_has_written_nothing_takes_the_previous_conversation_off_the_client() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("unwritten", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let turns = opening["turns"].as_array().expect("turns").clone();
    assert_eq!(turns[0]["blocks"][0]["text"], "FIRST SESSION", "{opening}");
    let stale: Vec<String> = turns
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    // The agent opens a session of its own and has not said anything on it yet. Nothing
    // else about the pane moves — same pid, same `procStart`, same directory (#259).
    fixture.announce(pid, "22222222-2222-4222-8222-222222222222");

    retired(&mut socket, &pane, &stale).await;
}

/// The same window reached the way an operator actually reaches it: **quit the agent and run it
/// again in the same terminal**, rather than `/clear`ing it in place.
///
/// The two look identical on the wire and are not. A `/clear` moves the announcement straight
/// from one session to the next under one pid, so the node sees two names that disagree. A
/// restart goes through a third state — the process is gone, nothing announces, and the pane
/// names no session at all — and the rule that withdrew a conversation only when the *previous
/// tick* named a different one saw `A -> none` and then `none -> B`, disagreed with neither, and
/// left the first session's turns on the screen. The reader then had the panel from the run
/// before, and the ask for older turns that a stale cursor still offered was answered
/// `not_found`, which is the reported "no conversation open for this pane".
///
/// No transcript is written for the second session on purpose: that is the whole gap (#311), and
/// a test that writes one is passed by [`deliver`]'s withdrawal instead of by the rule under test.
///
/// The mutation that must fail: compare the announcement against the previous handle rather than
/// against the last session the pane was seen on, and this hangs.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_quit_and_run_again_takes_the_previous_conversation_off_the_client() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("rerun", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let first = fixture.start(&h._session, &local).await;
    fixture.announce(first, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let turns = opening["turns"].as_array().expect("turns").clone();
    assert_eq!(turns[0]["blocks"][0]["text"], "FIRST SESSION", "{opening}");
    let stale: Vec<String> = turns
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    // Ctrl-C, then `claude` again at the same prompt. Herdr goes on calling the pane `claude`
    // across both, because its detection is a screen scrape.
    fixture.stop(&h._session, &local, first).await;
    let second = fixture.start(&h._session, &local).await;
    assert_ne!(second, first);
    fixture.announce(second, "22222222-2222-4222-8222-222222222222");

    retired(&mut socket, &pane, &stale).await;
}

/// The same restart reached by a socket that was never sent the first session: a phone that
/// reconnected, or a hub relaying for one. The client still holds the turns of the run before, and
/// the node has no record of them to withdraw by name — so a pump that finds the new session has
/// written nothing yet and therefore says nothing leaves the old conversation on the screen until
/// something re-watches after the first prompt (the operator's audit log, 2026-11-21: the new
/// transcript was served only on a re-watch four minutes after the restart).
///
/// The mutation that must fail: drop the empty page sent for a named session with no transcript,
/// and this hangs.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_agent_with_nothing_written_empties_a_socket_that_never_saw_the_first() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("rerun-new-socket", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let first = fixture.start(&h._session, &local).await;
    fixture.announce(first, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    fixture.stop(&h._session, &local, first).await;
    let second = fixture.start(&h._session, &local).await;
    fixture.announce(second, "22222222-2222-4222-8222-222222222222");

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let page = until_pane(&mut socket, "convo", &pane, 25).await;
    assert_eq!(page["fresh"], true, "{page}");
    assert_eq!(page["turns"], json!([]), "{page}");
}

/// A harness that never names its session is resolved by directory, bounded by when its process
/// started — so a fresh one has nothing until its first prompt, and a socket that never saw the run
/// before is holding it all the same. Claude itself is one: a Claude started from inside another
/// writes no marker (#393). Codex, omp and agy announce nothing either.
///
/// The mutation that must fail: send the empty page only for a named session, and this hangs.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_agent_that_names_no_session_empties_a_socket_that_never_saw_the_first() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("rerun-unnamed", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let first = fixture.start(&h._session, &local).await;
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", 1);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let token = h.token(Role::Full).await;
    let mut first_socket = h.connect(&token).await;
    until(&mut first_socket, "hello", 10).await;
    let watch = json!({ "t": "watch", "pane": pane, "conversation": true });
    send(&mut first_socket, watch.clone()).await;
    let opening = until_pane(&mut first_socket, "convo", &pane, 25).await;
    assert_eq!(
        opening["turns"][0]["blocks"][0]["text"], "FIRST SESSION",
        "{opening}"
    );
    drop(first_socket);

    tokio::time::sleep(Duration::from_millis(2100)).await;
    fixture.stop(&h._session, &local, first).await;
    fixture.start(&h._session, &local).await;

    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(&mut socket, watch).await;
    let page = until_pane(&mut socket, "convo", &pane, 25).await;
    assert_eq!(page["fresh"], true, "{page}");
    assert_eq!(page["turns"], json!([]), "{page}");
}

/// **Claude removes its marker 0.27 s into `/exit` and lives on without it** (#476), and a running
/// Claude's marker is never otherwise missing (#664). The directory fallback filled that window
/// with whatever was newest there — on the operator's node an unrelated older session, paged to
/// the phone as the pane's conversation. A harness that named a session and now names none is
/// closing, and its conversation goes with it.
///
/// The mutation that must fail: let a closing harness resolve by directory, and the decoy is paged.
#[tokio::test(flavor = "multi_thread")]
async fn a_closing_agent_is_not_given_the_directorys_newest_conversation() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("closing", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "CLOSING SESSION", 0);
    fixture.transcript("99999999-9999-4999-8999-999999999999", "SOMEBODY ELSE", 5);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    assert_eq!(
        opening["turns"][0]["blocks"][0]["text"], "CLOSING SESSION",
        "{opening}"
    );
    let stale: Vec<String> = opening["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    std::fs::remove_file(fixture.session_file(pid)).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let mut withdrawn = false;
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_millis(500)).await else {
            continue;
        };
        if message["pane"] != pane {
            continue;
        }
        let turns = message["turns"].as_array().cloned().unwrap_or_default();
        let drawn = |t: &&Value| t["blocks"].as_array().is_some_and(|b| !b.is_empty());
        assert!(
            !(message["t"] == "convo" || message["t"] == "convo.turn") || !turns.iter().any(|t| drawn(&t)),
            "a closing agent was handed another conversation: {message}"
        );
        withdrawn |= message["t"] == "convo.turn"
            && stale
                .iter()
                .all(|id| turns.iter().any(|t| t["id"] == id.as_str() && !drawn(&t)));
        withdrawn |= message["t"] == "convo" && message["fresh"] == true && turns.is_empty();
    }
    assert!(
        withdrawn,
        "the closing session's conversation stayed on the client"
    );
}

/// **A conversation found by working directory has no session name to disagree with.**
///
/// The operator's report: a fresh `claude` in a pane that had run one before, in the same
/// directory, and the conversation screen showed the run before. The node's own log had the
/// earlier transcript opened on the `cwd` handle — the pane named no session at that moment — and
/// nothing opened for the new one until its first message was written. The withdrawal waits for
/// two names that disagree, and a pane last seen under *no* name met a pane naming one and saw no
/// disagreement at all, so the conversation of the run before stayed on the screen.
///
/// Reached both ways: the marker appearing under the same process, and the reader leaving the pane
/// across a quit and a fresh run, which is how the report was reached — the warm handle the
/// re-watch inherits is the `cwd` one.
///
/// The mutation that must fail: drop the unnamed case from the withdrawal and both hang.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_found_by_directory_is_taken_off_when_the_pane_names_a_new_session() {
    for rewatch in [false, true] {
        a_directory_conversation_is_retired_by_a_named_session(rewatch).await;
    }
}

async fn a_directory_conversation_is_retired_by_a_named_session(rewatch: bool) {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("unnamed", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let first = fixture.start(&h._session, &local).await;
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", 2);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let watch = json!({ "t": "watch", "pane": pane, "conversation": true });
    send(&mut socket, watch.clone()).await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let turns = opening["turns"].as_array().expect("turns").clone();
    assert_eq!(turns[0]["blocks"][0]["text"], "FIRST SESSION", "{opening}");
    let stale: Vec<String> = turns
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    if rewatch {
        send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
        fixture.stop(&h._session, &local, first).await;
        let second = fixture.start(&h._session, &local).await;
        fixture.announce(second, "22222222-2222-4222-8222-222222222222");
        send(&mut socket, watch).await;
    } else {
        fixture.announce(first, "22222222-2222-4222-8222-222222222222");
    }

    retired(&mut socket, &pane, &stale).await;
}

/// Writes a transcript of `n` turns, so there is something above a cursor to page back to.
fn a_conversation_of(fixture: &Harnessed, id: &str, label: &str, n: usize) {
    let mut out = String::new();
    for i in 1..=n {
        let at = (time::OffsetDateTime::now_utc() + time::Duration::seconds(-600 + i as i64))
            .replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let record = json!({
            "type": "assistant", "uuid": format!("{id}-{i}"), "cwd": fixture.cwd, "timestamp": at,
            "message": { "content": [ { "type": "text", "text": format!("{label} {i}") } ] },
        });
        out.push_str(&format!("{record}\n"));
    }
    std::fs::write(fixture.project.join(format!("{id}.jsonl")), out).unwrap();
}

/// **A page of the conversation the pane has already left, answered as though it were this one's.**
///
/// The warm conversation is the whole of what an open cost, kept for the next reader of the same
/// pane (#409) — and [`Warm`] says in as many words what makes it servable: *"`opened` and `handle`
/// are what say the transcript below is still the right transcript, and without them a warm pump
/// would page the conversation of a session the pane has since left."*
///
/// The pump checks them on its first tick. `convo.load` checked neither. It pages straight out of
/// the handle's journal, which on a re-watch is the previous pump's parse — so a load that arrives
/// before that first tick is answered, **successfully**, with the turns of the session that ran in
/// this terminal before the one the operator is looking at. That is not a read that failed; it is
/// one that failed and looked like it worked, which is the shape [#233](#) taught this project to
/// fear.
///
/// The client asks the moment the conversation screen opens, off a cursor it kept from the session
/// before, so the window is reached by opening a pane rather than by any race an operator could
/// avoid.
///
/// The mutation that must fail: serve the journal without asking whether the pump has confirmed it,
/// and the first session's turns come back under the second session's pane.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_does_not_page_the_conversation_of_the_session_before_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("leak", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    // Deep enough that the opening page is a page and there is history above its cursor.
    let first = fixture.start(&h._session, &local).await;
    fixture.announce(first, "11111111-1111-4111-8111-111111111111");
    a_conversation_of(
        &fixture,
        "11111111-1111-4111-8111-111111111111",
        "FIRST SESSION",
        60,
    );

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let cursor = opening["cursor"]
        .as_str()
        .expect("a cursor to page back from")
        .to_string();
    assert_eq!(opening["more"], json!(true), "{opening}");

    // The operator goes to look at something else, quits the agent, and starts another one.
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    fixture.stop(&h._session, &local, first).await;
    let second = fixture.start(&h._session, &local).await;
    fixture.announce(second, "22222222-2222-4222-8222-222222222222");
    a_conversation_of(
        &fixture,
        "22222222-2222-4222-8222-222222222222",
        "SECOND SESSION",
        3,
    );

    // Back to the pane. Wait until this node has settled on the second session, so what follows
    // is not a race but the ordinary state an operator returns to.
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let settled = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut reopened = None;
    while tokio::time::Instant::now() < settled && reopened.is_none() {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane.as_str() || message["t"] != "convo" {
            continue;
        }
        if serde_json::to_string(&message["turns"])
            .unwrap_or_default()
            .contains("SECOND SESSION 3")
        {
            reopened = Some(message);
        }
    }
    let reopened = reopened.expect("the pane never settled on the second session");
    assert_eq!(
        reopened["more"],
        json!(false),
        "the second session is three turns deep; there is nothing above them: {reopened}",
    );

    // The conversation screen asks for older turns off the cursor it kept from the session before.
    // The transcript now open has never heard of that turn.
    send(
        &mut socket,
        json!({ "t": "convo.load", "pane": pane, "before": cursor }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane.as_str() {
            continue;
        }
        if message["t"] == "error" {
            return;
        }
        if message["t"] != "convo" {
            continue;
        }
        let turns: Vec<String> = message["turns"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|t| t["blocks"][0]["text"].as_str())
            .map(str::to_string)
            .collect();
        assert!(
            turns.is_empty(),
            "a cursor this transcript has never heard of was answered with a page of it anyway, \
             which the client files above the conversation as older turns: {turns:?}",
        );
        return;
    }
    panic!("the ask for older turns was never answered at all");
}

/// The other half of the same gap, and the one that actually happens: the transcript **does not
/// move** while the pane is unwatched, it just grows.
///
/// A page merges by id, and the merge an installed phone performs files what it does not recognise
/// at the *top* — a rule written for `convo.load`, which pages backwards. Re-opening the
/// transcript the client is already holding pages forwards, so the turns it is missing are the
/// newest ones and every one of them lands above a conversation from hours earlier, on a view
/// pinned to the bottom. That is a message that was never dropped and never seen, and never
/// revisited either, because the node then records it as delivered.
///
/// Phones on older releases cannot be fixed from the client side, so the node does not send them a
/// page it knows they will misfile. Asserted through the *old* merge on purpose: a test that only
/// checks the turn arrived passes with the defect restored.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_written_while_the_pane_was_unwatched_lands_below_the_conversation_not_above_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("regrown", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "WHICH KEYS?", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let mut screen: Vec<String> = opening["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();
    assert!(!screen.is_empty(), "{opening}");

    // The operator leaves the pane's screen. `AppState` unwatches; the client keeps every turn it
    // was ever sent, because `paneStates` is never pruned.
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;

    // The agent answers while nobody is on that screen. Same transcript, same session, one turn
    // longer — this is the ordinary case, not `/clear`.
    fixture.append(
        "11111111-1111-4111-8111-111111111111",
        "the-answer",
        "HERE IS THE ANSWER",
    );

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane {
            continue;
        }
        let tag = message["t"].as_str().unwrap_or("");
        if tag != "convo" && tag != "convo.turn" {
            continue;
        }
        merge_as_an_older_client_would(&mut screen, &message);
        if screen.iter().any(|id| id == "the-answer") {
            assert_eq!(
                screen.last().map(String::as_str),
                Some("the-answer"),
                "the answer was filed above the conversation instead of below it: {screen:?} from {message}",
            );
            return;
        }
    }
    panic!("the answer never reached the client at all");
}

/// The merge performed by every client already installed on a phone, from
/// `docs/04-wire-protocol.md`: a page replaces known ids in place and **prepends** the rest unless
/// it says `fresh`, and a `convo.turn` replaces known ids in place and appends the rest.
fn merge_as_an_older_client_would(screen: &mut Vec<String>, message: &Value) {
    let turns = message["turns"].as_array().cloned().unwrap_or_default();
    let ids: Vec<String> = turns
        .iter()
        .filter_map(|t| t["id"].as_str())
        .map(str::to_string)
        .collect();
    if message["t"] == "convo" && message["fresh"] == json!(true) {
        screen.clear();
    }
    let unknown: Vec<String> = ids.iter().filter(|id| !screen.contains(id)).cloned().collect();
    if message["t"] == "convo" {
        screen.splice(0..0, unknown);
    } else {
        screen.extend(unknown);
    }
}

/// A client that **freezes rather than closes** is reaped, and one that is merely quiet is not.
///
/// Every path where the node learns the client is gone already tears down cleanly — `unwatch`, a
/// clean close, an abrupt RST, the pane closing (#284). The hole is the peer whose kernel is alive
/// and ACKing while the application never reads again: a phone frozen in the background, a
/// suspended laptop, a NAT that dropped the flow. Its socket sits in TCP zero-window persist,
/// which resets the probe counter on every probe, so nothing below ever errors, the writer never
/// breaks, and `outbox.close()` never happens. Measured: the watch was still held after 25
/// minutes, costing herdr exactly what a watched pane costs and holding one of 64 socket permits
/// for ever.
///
/// The mesh had **half** of this guard: a hub asks each peer that dialled in, and a peer that
/// dialled *out* asked nobody, because `serve_hub` handed this function a transport with nowhere
/// to record an answer. That half cost an operator's laptop three hours offline (#500), and
/// `a_hub_link_the_network_dropped_without_closing_is_noticed_and_dialled_again` is the same
/// property from the other end of the link.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_answering_is_dropped_and_a_quiet_one_is_not() {
    let h = harness!("keepalive", |c: &mut Config| c.limits.client_keepalive_secs = 1);
    let deadline = Duration::from_secs(3);
    let token = h.token(Role::Full).await;

    // The control, and it has to come first: a client that answers is *quiet* on this wire too —
    // it sends nothing at all once it has greeted — so a reaper keyed on inbound traffic rather
    // than on the pong would take every idle phone with it, and this test would be the only thing
    // between that and a release. Polling the socket is the whole of what an awake client does:
    // `tungstenite` answers the node's pings from inside `next`, and never touching it is what
    // "frozen" means below.
    let mut awake = h.connect(&token).await;
    until(&mut awake, "hello", 10).await;
    assert!(
        !closed_within(&mut awake, deadline * 3).await,
        "an idle client that still answers its pings was dropped"
    );
    send(&mut awake, json!({ "t": "resync" })).await;
    until(&mut awake, "herd", 10).await;

    // And now one that goes away without saying so. Nothing is read from this socket at all, so
    // every ping the node sends goes unanswered.
    let mut frozen = h.connect(&token).await;
    until(&mut frozen, "hello", 10).await;
    tokio::time::sleep(deadline * 3).await;
    assert!(
        closed_within(&mut frozen, Duration::from_secs(20)).await,
        "a client that stopped answering was still being served past its deadline"
    );
}

/// The expensive case end to end: a frozen client **holding a watch on a producing pane**, which
/// is the one that costs herdr what a live watcher costs (#284) — a frozen client on a quiet pane
/// costs nothing but a socket permit.
///
/// **What this does not prove.** The intended guard here is the deadline on `out.send`: once the
/// socket's buffers fill, the send pends inside the `select!` and the keepalive arm is never polled
/// again, so the ping cannot fire at all. Disabling the ping shows this test still failing, so the
/// send never stalls for a whole deadline at this volume — `pump_pane` purges a congested pane's
/// frames rather than queueing them, which keeps the writer from feeding the socket fast enough to
/// fill it. The state is real regardless: #284 captured `Send-Q 2636553 notsent rwnd_limited:100%`
/// on a socket in exactly this condition. So the send deadline stands on that measurement and on a
/// reading of the `select!`, and **not** on this test, which the ping is what passes.
#[tokio::test(flavor = "multi_thread")]
async fn a_frozen_client_watching_a_producing_pane_is_dropped() {
    let h = harness!("keepalive-write", |c: &mut Config| c
        .limits
        .client_keepalive_secs = 1);
    let token = h.token(Role::Full).await;
    let pane = h.pane_id();

    let mut frozen = h.connect(&token).await;
    until(&mut frozen, "hello", 10).await;
    send(
        &mut frozen,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until_pane(&mut frozen, "grid.reset", &pane, 25).await;

    // From here the socket is never read again, and the pane is told to fill it. The wait has to
    // be a bare sleep: `closed_within` *reads*, and a read is `tungstenite` answering the node's
    // pings from inside `next` — which is the client waking up, not the client being frozen.
    send(
        &mut frozen,
        json!({ "t": "input", "pane": pane, "text": "seq 1 200000\n" }),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(15)).await;

    assert!(
        closed_within(&mut frozen, Duration::from_secs(30)).await,
        "a client that stopped reading was written to for ever instead of being dropped"
    );
}

/// Whether the node closed this socket, as distinct from it having nothing to say. [`recv`] folds
/// a timeout, a close and an undecodable frame into the same `None`, and the difference is the
/// whole claim here.
async fn closed_within(socket: &mut Socket, within: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), socket.next()).await {
            Err(_) => continue,
            Ok(None) | Ok(Some(Err(_))) => return true,
            Ok(Some(Ok(tungstenite::Message::Close(_)))) => return true,
            Ok(Some(Ok(_))) => continue,
        }
    }
    false
}

/// The half a withdrawal cannot reach: a client that comes back on a **different socket**.
///
/// The node's record of what a client is holding lives with that client's session, and a
/// reconnecting phone gets a new one — `KamprConnection` re-watches every pane it holds and
/// `paneStates` survives the drop, so the turns are still on the screen and the node has no way to
/// name them. Server-side memory cannot close this either: the node itself restarts, and a client
/// that reconnects to a restarted node is in exactly the same position. So the page says so, and
/// the client drops what it holds for the pane before applying it. Additive: a build that ignores
/// the field behaves as it does today.
///
/// The negative is the other half of the claim. `convo.load` answers with older slices of the
/// *same* transcript and those must merge, or paging backwards would throw away the page above.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_a_reconnecting_client_could_not_have_been_told_about_replaces_what_it_holds() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("reconnect", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    assert_eq!(opening["turns"][0]["blocks"][0]["text"], "FIRST SESSION");
    assert_eq!(
        opening["fresh"], true,
        "a first page is a conversation starting, and the node cannot know what this socket \
         arrived holding: {opening}"
    );

    let cursor = opening["cursor"].as_str().expect("a cursor").to_string();
    send(
        &mut socket,
        json!({ "t": "convo.load", "pane": pane, "before": cursor }),
    )
    .await;
    let older = until_pane(&mut socket, "convo", &pane, 15).await;
    assert!(
        older["fresh"].is_null(),
        "paging backwards through one transcript must merge, or the page above it goes: {older}"
    );

    // The phone goes to sleep, `/clear` happens in the terminal, and the phone comes back on a
    // socket this node has never seen.
    drop(socket);
    fixture.announce(pid, "22222222-2222-4222-8222-222222222222");
    fixture.transcript("22222222-2222-4222-8222-222222222222", "AFTER CLEAR", 0);

    let mut back = h.connect(&token).await;
    until(&mut back, "hello", 10).await;
    send(
        &mut back,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let after = until_pane(&mut back, "convo", &pane, 25).await;
    assert_eq!(after["turns"][0]["blocks"][0]["text"], "AFTER CLEAR", "{after}");
    assert_eq!(
        after["fresh"], true,
        "the old conversation is still on this client and nothing has told it to let go: {after}"
    );
}

/// Waits for the client to be told to let go of every turn it holds. Unlike [`moved_to`]
/// there is no conversation to move *to*: the session the pane is on has written nothing,
/// and an empty screen is the honest answer for as long as that lasts.
async fn retired(socket: &mut Socket, pane: &str, stale: &[String]) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane || message["t"] != "convo.turn" {
            continue;
        }
        let gone: Vec<String> = message["turns"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter(|t| t["blocks"].as_array().is_none_or(Vec::is_empty))
            .filter_map(|t| t["id"].as_str())
            .map(str::to_string)
            .collect();
        if stale.iter().all(|id| gone.contains(id)) {
            return;
        }
    }
    panic!("the previous conversation was never taken off the client");
}

/// Waits for the pane to move to the conversation whose only turn reads `text`, and answers with
/// the ids the client is left holding. Fails unless the previous conversation was withdrawn on
/// the way, because a page that merges leaves the old one underneath the new.
async fn moved_to(socket: &mut Socket, pane: &str, stale: &[String], text: &str) -> Vec<String> {
    let mut withdrawn = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane {
            continue;
        }
        let turns = message["turns"].as_array().cloned().unwrap_or_default();
        if message["t"] == "convo.turn" {
            let retired: Vec<&str> = turns
                .iter()
                .filter(|t| t["blocks"].as_array().is_none_or(Vec::is_empty))
                .filter_map(|t| t["id"].as_str())
                .collect();
            withdrawn |= stale.iter().all(|id| retired.contains(&id.as_str()));
        }
        if message["t"] == "convo" && message["fresh"] == true && turns.is_empty() {
            withdrawn = true;
            continue;
        }
        if message["t"] == "convo" {
            let texts: Vec<&str> = turns
                .iter()
                .filter_map(|t| t["blocks"][0]["text"].as_str())
                .collect();
            assert_eq!(texts, [text], "{message}");
            assert!(
                withdrawn,
                "the previous conversation was never taken off the client"
            );
            return turns
                .iter()
                .map(|t| t["id"].as_str().unwrap().to_string())
                .collect();
        }
    }
    panic!("the pane never moved to the conversation reading {text:?}");
}

/// A node with nothing to do rebuilds its herd because something changed, not because it can.
///
/// Release discovery is declined by dropping the sender, and a `watch` whose sender is gone
/// answers `changed()` immediately and for ever — so the rebuild loop selected on a channel that
/// was always ready and went round as fast as it could, pinging every herdr it serves on every
/// pass. Nothing in the model moved, so nothing on the wire ever showed it; what it cost was a
/// core, and everything else on the runtime being starved of one.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_with_release_discovery_off_rebuilds_its_herd_only_when_something_changes() {
    let h = harness!("quiet");
    let mut herd = h.node.subscribe_herd();
    herd.borrow_and_update();
    // Nothing is watched, nothing is connected and nothing moves in this window, and the
    // reconcile sweep behind it is thirty seconds — so the honest number of rebuilds is none.
    let mut rebuilds = 0u32;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::timeout_at(deadline, herd.changed()).await.is_ok() {
        rebuilds += 1;
    }
    assert!(
        rebuilds <= 8,
        "the herd was rebuilt {rebuilds} times in two seconds with nothing to rebuild it for"
    );
}

/// Reported from a phone: a workspace made from the New sheet comes up with nothing on it, typing
/// into it puts nothing on the screen, and there is no shell anywhere in sight.
///
/// Everything `a_paired_device_drives_a_pane_end_to_end` proves, against a pane that did not exist
/// when the herd was first sent — which is the only difference, and the whole report.
#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_created_from_the_client_is_a_pane_you_can_type_into() {
    let h = harness!("newws");
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;

    send(
        &mut socket,
        json!({ "t": "manage", "op": "workspace.create", "node": node,
                "label": "typed", "cwd": "/tmp" }),
    )
    .await;
    let ack = managed(&mut socket, "workspace.create", 25).await;
    assert_eq!(ack["ok"], true, "{ack}");
    let workspace = ack["id"].as_str().expect("a workspace id").to_string();
    let pane = patch_adding(&mut socket, &workspace, 30).await;

    // A shell slow to start has drawn nothing yet, which is a true screen and says nothing about
    // which rows are served; a second watch repaints from the live emulator (#209).
    let last_drawn = |reset: &Value| {
        reset["rows_data"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["runs"].as_array().is_some_and(|runs| !runs.is_empty()))
            .filter_map(|r| r["row"].as_u64())
            .max()
    };
    let mut tries = 0;
    let (reset, drawn) = loop {
        send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
        let reset = until_pane(&mut socket, "grid.reset", &pane, 25).await;
        assert!(
            reset["rows"].as_u64().unwrap_or(0) > 0,
            "the new pane arrived with no grid at all: {reset}"
        );
        tries += 1;
        match last_drawn(&reset) {
            Some(drawn) => break (reset, Some(drawn)),
            None if tries < 50 => tokio::time::sleep(Duration::from_millis(200)).await,
            None => panic!("the shell drew nothing in 10 s: {reset}"),
        }
    };
    // A shell that has printed its prompt and nothing else puts every non-blank row at the very
    // top of a 40-row grid, with the caret on the prompt's last line — the shape the phone
    // reported as blank. The prompt is the machine's own, so how many lines it takes is not fixed.
    assert!(drawn.is_some_and(|last| last < 4), "{reset}");
    assert_eq!(reset["cursor"]["row"].as_u64(), drawn, "{reset}");

    let marker = "kampr-new-workspace-marker";
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": format!("echo {marker}\n") }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let mut echoed = false;
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline && !echoed {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if message["t"] == "error" {
            seen.push(message.to_string());
        }
        if !matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset")) {
            continue;
        }
        echoed = message["pane"] == pane.as_str() && message.to_string().contains(marker);
    }
    assert!(
        echoed,
        "a workspace the client made never echoed what was typed into it; errors: {seen:?}"
    );
}

/// Reported from a phone: a pane that produced a burst of output showed a few lines from the top
/// of the screen and never the bottom, and reopening it showed the same truncated screen.
///
/// The layout rect's height is not the PTY's — probe #205: a `down` split halves the rect and
/// leaves the PTY at its old size — and `observe --rows` *crops* to the rows it is handed rather
/// than scrolling to the bottom (probe #206). Sizing the stream from the rect therefore serves
/// every client the top of the pane and nothing else, permanently: there is no later frame that
/// repairs it, because the bottom of the pane was never in the stream to begin with.
#[tokio::test(flavor = "multi_thread")]
async fn a_split_pane_is_observed_at_the_pty_height_not_the_rect() {
    let h = harness!("ptyheight");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    h._session
        .call(
            "pane.split",
            json!({ "target_pane_id": local, "direction": "down" }),
        )
        .await;

    let pty = viewport_rows(&h._session, &local).await;
    let rect = a_halved_rect_height(&h._session, &local, pty).await;
    assert!(
        rect < pty,
        "the split must have halved the rect: rect {rect}, PTY {pty}"
    );

    // Content past the rect, so the bottom of the pane is only reachable at the PTY's height —
    // and drawn by a painter rather than typed at the operator's prompt. ble.sh re-renders the
    // command line it accepted *after* the command's own output and can wipe it outright
    // ([#446](#)); a screenful of filler ending in a marker on the last row is exactly the shape
    // that redraw scrolls away, and the marker never comes back.
    let marker = "kampr-bottom-marker";
    a_painter_on_the_pane(&h, &mut socket, &pane, &local).await;
    let filler: String = (1..=pty - 5).map(|i| format!("filler-{i}\\n")).collect();
    paint_screen(&mut socket, &pane, &format!("{filler}{marker}")).await;
    // Waited for rather than slept over: the claim below is that the *repaint* carries the bottom
    // of the pane, and a repaint of a screen the filler has not finished reaching carries it
    // honestly and says nothing. Two seconds covered that on an idle box and lost three of ten
    // full-suite runs under sixteen spinners. Herdr's screen and not the node's, because nothing
    // is watching this pane yet — the node has no emulator for it until the `watch` below, and it
    // starts that one from whatever herdr is holding.
    assert!(
        drawn_on_herdr(&h._session, &local, marker, 60).await,
        "the pane never printed {marker}"
    );

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    let mut heights = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if message["t"] != "grid.reset" || message["pane"] != pane.as_str() {
            continue;
        }
        heights.push(message["rows"].as_u64().unwrap_or(0));
        if message["rows"].as_u64() == Some(pty as u64) && message.to_string().contains(marker) {
            return;
        }
    }
    panic!(
        "the pane was never streamed at its PTY's {pty} rows with the bottom of the screen on it; \
         the grid came back at {heights:?} rows, and the rect claims {rect}"
    );
}

/// The rect once the split has halved it, waited for on herdr's own clock. Its floor is the PTY's
/// height, which the rect is only below once the layout has actually moved.
async fn a_halved_rect_height(session: &Session, pane: &str, pty: u16) -> u16 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut rect = pty;
    while tokio::time::Instant::now() < deadline {
        rect = rect_height(session, pane).await;
        if rect < pty {
            return rect;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    rect
}

async fn rect_height(session: &Session, pane: &str) -> u16 {
    let layout = session.call("pane.layout", json!({ "pane_id": pane })).await;
    layout["layout"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pane_id"] == pane)
        .and_then(|p| p["rect"]["height"].as_u64())
        .unwrap() as u16
}

/// Herdr's own `scroll.viewport_rows` — the PTY's height, which is what the program in the pane
/// is actually writing to, and the half of a pane's geometry herdr answers honestly (#84). It is
/// therefore the only evidence available that a `pane.size` landed at all, columns being reported
/// by nothing anywhere (#221).
async fn viewport_rows(session: &Session, pane: &str) -> u16 {
    let snapshot = session.call("session.snapshot", json!({})).await;
    snapshot["snapshot"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pane_id"] == pane)
        .and_then(|p| p["scroll"]["viewport_rows"].as_u64())
        .unwrap() as u16
}

/// The operator's own suggested repair — "on opening a session we could ask for the freshest
/// data". A second `watch` must repaint from the pane's *current* screen rather than attaching
/// silently to a stream already in flight, or a pane that moved while nobody was looking stays
/// wrong until it happens to move again.
///
/// A second viewer holds the pane open throughout, so the registry entry survives the `unwatch`
/// and the reopening client is answered from the emulator every viewer shares — the case where
/// there is no fresh `observe` to repaint it by accident.
#[tokio::test(flavor = "multi_thread")]
async fn reopening_a_pane_repaints_it_from_the_screen_as_it_is_now() {
    let h = harness!("reopen");
    let mut held = h.connect(&h.token(Role::Full).await).await;
    let mut socket = h.connect(&h.token(Role::Full).await).await;
    for s in [&mut held, &mut socket] {
        until(s, "hello", 10).await;
        until(s, "herd", 10).await;
    }
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut held, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut held, "grid.reset", &pane, 20).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 20).await;
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;

    // Everything from here happens while this client is not looking — and it has to have actually
    // happened before the client comes back, or the repaint it gets is honest about a screen the
    // marker had not reached yet and every frame that carries it afterwards is a `grid.patch`
    // this test is not looking for. A fixed two seconds covered that on an idle box and not on a
    // contended one, where it went red on a run with nothing else on the machine. Waited for on
    // both the screens the node reads: a reopening client is repainted from the node's own
    // emulator, so the marker has to have reached that one too.
    let marker = "kampr-while-away-marker";
    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": format!("echo {marker}\n") }),
        )
        .await;
    assert!(
        drawn(&h, &local, marker, 60).await,
        "the pane never printed {marker} while the client was away"
    );

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut resets = 0;
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if message["t"] != "grid.reset" || message["pane"] != pane.as_str() {
            continue;
        }
        resets += 1;
        if message.to_string().contains(marker) {
            return;
        }
    }
    panic!(
        "reopening the pane never repainted it as it is now: {resets} grid.reset frames, none of \
         them carrying what the pane printed while this client was away"
    );
}

/// Herdr's cell boundary is UAX #29's and its column count is not `unicode-width`'s: a conjoining
/// jamo block is **one** cell of two columns however many lead jamo it stacks, and an unpaired
/// regional indicator gets the two columns a whole flag gets. Both are only visible through
/// scrollback — `pane.read` hands the node the raw code points and the node lays the row out
/// itself, where the live grid gets herdr's own cursor addressing to lean on.
#[tokio::test(flavor = "multi_thread")]
async fn a_jamo_block_and_a_lone_flag_half_arrive_in_the_columns_herdr_spends() {
    let h = harness!("jamo");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut socket, "grid.reset", 15).await;
    // Only scrollback shows the node laying a row out on its own, and a pane has no scrollback
    // until it has scrolled — so the three lines are pushed off the screen on purpose.
    let script =
        "printf '%b\\n' 'AB\\u1100\\u1100CD' 'AB\\U0001F1EBCD' 'AB\\u1100\\u1161\\u11a8CD'; seq 1 200\n";
    send(&mut socket, json!({ "t": "input", "pane": pane, "text": script })).await;

    let wanted = [
        ("two lead jamo", "\u{1100}\u{1100}"),
        ("an unpaired regional indicator", "\u{1F1EB}"),
        ("a jamo syllable block", "\u{1100}\u{1161}\u{11A8}"),
    ];
    let mut found: Vec<Option<Vec<Option<String>>>> = vec![None; wanted.len()];
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while std::time::Instant::now() < deadline && found.iter().any(Option::is_none) {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if message["t"] != "scrollback" {
            continue;
        }
        for row in message["rows"].as_array().cloned().unwrap_or_default() {
            let cols = clusters(&row["runs"]);
            let text = cluster_text(&cols);
            for (i, (_, cluster)) in wanted.iter().enumerate() {
                if text == format!("AB{cluster}CD") {
                    found[i] = Some(cols.clone());
                }
            }
        }
    }

    for (i, (name, cluster)) in wanted.iter().enumerate() {
        let cols = found[i]
            .clone()
            .unwrap_or_else(|| panic!("no row came back reading AB{cluster}CD ({name})"));
        assert_eq!(cols[1].as_deref(), Some("B"), "{name}: the base row is intact");
        assert_eq!(
            cols[2].as_deref(),
            Some(*cluster),
            "{name} is one cell carrying every code point herdr kept"
        );
        assert_eq!(cols[3], None, "{name}: column 3 is the cluster's other half");
        assert_eq!(
            cols[4].as_deref(),
            Some("C"),
            "{name}: C is in column 4, two columns past the cluster"
        );
    }
}

/// Probe #231. The interlock used to refuse history to any pane with a detected agent, on an
/// inherited hazard that was never measured: that reading above the viewport there harvests
/// through the agent's own mouse-scroll interface and moves the operator's screen. It does not —
/// a live `codex` and a live `claude`, both herdr-detected and both holding a ring, answer
/// `lines: 5000` in 1 ms with the whole ring and the viewport where it was. So the pane that is
/// the entire point of the product gets its history like any other.
#[tokio::test(flavor = "multi_thread")]
async fn a_detected_agent_pane_delivers_its_history_too() {
    let h = harness!("agenthistory");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut socket, "grid.reset", 15).await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "seq 1 400\n" }),
    )
    .await;

    let history = until(&mut socket, "scrollback", 25).await;
    let text: String = history["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .flat_map(|r| r["runs"].as_array().cloned().unwrap_or_default())
        .filter_map(|run| run["x"].as_str().map(str::to_string))
        .collect();
    assert!(text.contains("100"), "an agent pane's ring is a ring: {history}");
}

/// The reported defect, and the half of it that made it survive for months: a node whose PATH has
/// no herdr serves a correct herd, accepts input and answers every health check, while every pane
/// shows a blank grid and a flashing cursor for ever. The grid was a promise the node made before
/// it knew it could keep it, and the failure to keep it went to a journal that nobody holding a
/// phone can read.
///
/// This is the same machine `transfer.rs` builds, minus the part that hid it: that harness points
/// the socket at nothing too, so its supervisor parks waiting for geometry and never reaches the
/// spawn at all. A node has two ways to reach herdr and can have exactly one of them working.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_cannot_run_herdr_says_so_instead_of_promising_a_grid() {
    let nowhere = std::env::temp_dir().join(format!("kampr-no-herdr-{}", std::process::id()));
    let h = harness!("noobserve", |c: &mut Config| {
        c.herdr.binary = nowhere.display().to_string();
    });
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let herd = until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    assert_eq!(
        herd["nodes"][0]["online"], true,
        "the socket is fine and the herd is right — that is what made this invisible: {herd}"
    );

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut refusal: Option<Value> = None;
    let mut detail: Option<String> = None;
    let mut promised = false;
    while tokio::time::Instant::now() < deadline && (refusal.is_none() || detail.is_none()) {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        match message["t"].as_str() {
            Some("grid.reset") if message["pane"] == pane.as_str() => promised = true,
            Some("error") if message["pane"] == pane.as_str() => refusal = Some(message),
            Some("herd") | Some("herd.patch") => detail = detail.or(pane_detail(&message, &pane)),
            _ => {}
        }
    }

    let refusal = refusal.expect("a node that cannot stream a pane has to say so to the client");
    assert_eq!(refusal["code"], "stream_unavailable", "{refusal}");
    let said = refusal["message"].as_str().unwrap_or_default();
    eprintln!("what the operator reads on the phone:\n{said}");
    assert!(
        said.contains("herdr"),
        "the message has to name what is wrong: {said}"
    );
    assert!(
        said.contains("PATH") || said.contains("herdr.binary"),
        "the operator is holding a phone and cannot read a journal, so it has to name the fix: {said}"
    );
    assert!(
        !promised,
        "the node sent a grid it had no stream for; the geometry is a promise it cannot keep"
    );
    let detail = detail.expect("the herd has to carry the state, not just announce the event");
    assert!(detail.contains("herdr"), "{detail}");
}

/// Retrying for ever is right; saying nothing while retrying for ever is not — and neither is
/// leaving the notice up once the pane can paint again. A binary appearing is the recovery this
/// supervisor already retries for, so the whole story has to clear itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_recovers_on_its_own_once_herdr_can_be_run() {
    let real = kampr_testkit::herdr_on_path();
    let bin = tempfile::tempdir().expect("a bin dir");
    let shim = bin.path().join("herdr");
    let h = harness!("recover", |c: &mut Config| {
        c.herdr.binary = shim.display().to_string();
    });
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    let refusal = until_pane(&mut socket, "error", &pane, 30).await;
    assert_eq!(refusal["code"], "stream_unavailable", "{refusal}");

    std::fs::write(&shim, format!("#!/bin/sh\nexec {} \"$@\"\n", real.display())).expect("a shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    // Both halves in one pass: the herd clears at the spawn and the grid arrives at the first
    // frame after it, so waiting for one and then the other misses whichever came first.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut painted = false;
    let mut cleared = false;
    while tokio::time::Instant::now() < deadline && !(painted && cleared) {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        match message["t"].as_str() {
            Some("grid.reset") if message["pane"] == pane.as_str() => {
                assert!(message["rows"].as_u64().unwrap_or(0) > 0, "{message}");
                painted = true;
            }
            Some("herd") | Some("herd.patch") if names(&message, &pane) => {
                cleared = pane_detail(&message, &pane).is_none();
            }
            _ => {}
        }
    }
    assert!(painted, "the pane never painted once herdr could be run");
    assert!(cleared, "the notice outlived the fault it was about");
}

/// Whether a herd message says anything about this pane at all, so "no detail" is read off an
/// entry that is present rather than off one that simply is not in the patch.
fn names(message: &Value, pane: &str) -> bool {
    pane_entries(message).any(|p| p["id"] == pane)
}

fn pane_detail(message: &Value, pane: &str) -> Option<String> {
    pane_entries(message)
        .find(|p| p["id"] == pane)
        .and_then(|p| p["detail"].as_str().map(str::to_string))
}

fn pane_entries(message: &Value) -> impl Iterator<Item = &Value> {
    ["panes", "added", "changed"]
        .into_iter()
        .flat_map(move |key| match message[key].as_array() {
            Some(panes) => panes.iter().collect::<Vec<_>>(),
            None => message[key]["panes"]
                .as_array()
                .map_or_else(Vec::new, |p| p.iter().collect()),
        })
}

/// A named session joins the herd as its own node, and it did so only on the next discovery poll
/// — up to fifteen seconds after the operator watched their own create succeed, with the herd
/// screen showing nothing in between (#240). The op is the one thing that *knows* the session set
/// changed, so it reconciles rather than leaving the loop to find out for itself.
///
/// Four seconds is not an arbitrary bound. `discover` polls on a `tokio::time::interval`, whose
/// first tick fires the moment the node starts, so its ticks land at node start + 0, +15, +30.
/// Both ops here land two to four seconds in, which is the middle of that window — without the
/// reconcile there is no tick anywhere near this deadline, and with it the herd moves in
/// milliseconds.
#[tokio::test(flavor = "multi_thread")]
async fn a_created_session_is_in_the_herd_by_the_time_its_ack_arrives() {
    let session = format!("kampr-herdjoin-{}", std::process::id());
    // The harness serves only its own session, for the reason its comment gives. This one has to
    // serve the session it is about to make as well — and nothing else, so a throwaway herd
    // belonging to another test running beside it is still not this test's herd (#97).
    let allowed = session.clone();
    let h = harness!("herdjoin", |c: &mut Config| {
        c.herdr.sessions = Some(vec![allowed.clone()]);
    });
    let node = h.node.node_id().to_string();
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let joined = format!("{node}.{session}");
    let _created = CreatedSession::named(&session);
    // Reports what it actually saw when it gives up. A bare `false` here made a real intermittent
    // unattributable: the herd and herdr's own list can disagree, and which of them is wrong is
    // the whole question.
    let serving = async |want: bool| -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        loop {
            if h.node.herd().nodes.iter().any(|n| n.id == joined) == want {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                let herd: Vec<String> = h.node.herd().nodes.iter().map(|n| n.id.clone()).collect();
                let listed = match kampr_node::caps::sessions(&h.node.config.herdr.binary).await {
                    Ok(found) => found
                        .iter()
                        .map(|s| format!("{}={}", s.name, s.running))
                        .collect::<Vec<_>>()
                        .join(" "),
                    Err(e) => format!("<the list could not be read: {e}>"),
                };
                return Err(format!(
                    "wanted {joined} present={want}; herd has [{}]; herdr lists [{listed}]",
                    herd.join(" ")
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    if let Err(saw) = serving(false).await {
        panic!("the session is in the herd before it was made — {saw}");
    }

    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.create", "node": node, "name": &session }),
        20,
    )
    .await;
    if let Err(saw) = serving(true).await {
        panic!("the session was acknowledged and the herd waited for the poll to hear about it — {saw}");
    }

    ok(
        &mut socket,
        json!({ "t": "manage", "op": "session.stop", "node": node, "name": &session }),
        20,
    )
    .await;
    if let Err(saw) = serving(false).await {
        panic!("the session was stopped and is still an online node — {saw}");
    }
}

/// Probe #272: keypress-to-glyph, socket in to socket out, against a real herdr.
///
/// The hop this measures is everything the node owns — websocket read, `pane.send_text` over the
/// herdr socket, the PTY, herdr's own render and its `observe` frame, the `vte` emulator, the diff
/// and the wire encode — but not the browser's frame-drained input queue and not the LAN. It is
/// the number that did not exist: #22 measured herdr alone through `session control`, and #257
/// measured a frame's round trip under an attachment's load, but nothing measured a keystroke
/// going all the way through a node and coming back as a glyph.
///
/// One character at a time and no newline: a shell that runs a command answers on its own
/// schedule, and this is asking what the echo costs.
///
/// **It is `bash`'s echo, and on a machine with `ble.sh` that is nearly all of the number.** The
/// same keystrokes into a pane running `cat` come back in **1.2 ms** and into `bash --norc` in
/// 1.2 ms, against 26.5 ms into an interactive `bash` with the operator's rc (#273) — so what this
/// records is a ceiling on the whole path, not a reading of the node's share, and the node's share
/// is the part that is genuinely below the instrument.
///
/// **So it is measured twice, and only the second one is asserted on.** #273's split is the whole
/// reason: one budget over both halves is a budget over the operator's `.bashrc`, and that is what
/// went red five times out of five under sixteen spinners while the node was doing nothing wrong.
/// Measured here, p50 / max:
///
/// | | idle | 16 spinners | whole suite + 16 spinners |
/// |---|---|---|---|
/// | the pane's own shell on the path | 8.5 ms / 109 ms | 39 ms / 284 ms | **73 ms / 1800 ms** |
/// | no shell on the path | 2.4 ms / 141 ms | 9.0 ms / 156 ms | **16.9 ms / 162 ms** |
///
/// The shell's half is unbounded — a second and three quarters at its worst — and it is not this
/// suite's to bound. The node's half moves by seven over the same range and its tail stays inside
/// 162 ms, which is what a budget can be derived from. The first arm keeps its liveness: every one
/// of its keystrokes still has to come back inside ten seconds or the test says which one did not.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_comes_back_as_a_glyph_and_the_round_trip_is_recorded() {
    let h = harness!("latency");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;

    // A prompt that has not finished painting keeps sending frames of its own, and they would be
    // counted as the answer to the first keystroke.
    drain(&mut socket, Duration::from_millis(600)).await;

    // The whole path, with whatever shell the operator's machine puts in a pane. Recorded, and
    // guarded only by the ten-second deadline inside every round: this is #272's number and there
    // is nothing here that can make a `.bashrc` faster.
    let shell = keypress_to_glyph(&mut socket, &pane, 48).await;
    eprintln!(
        "keypress-to-glyph, the pane's own shell on the path: {}",
        quantiles(&shell)
    );

    // The same path with the shell taken off it, which is the half this node owns.
    //
    // `stty sane` first, and it is not tidiness: ble.sh leaves an idle pane's tty with ECHO
    // already off (#333) and `exec` keeps the termios, so `cat` inherits a tty that echoes
    // nothing and the first keystroke never comes back at all. Waited for on herdr's own answer
    // about the pane's foreground process rather than slept over.
    let local = pane.rsplit('/').next().unwrap().to_string();
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "stty sane; exec cat\n" }),
    )
    .await;
    let mut bare_pane = false;
    for _ in 0..600 {
        let info = h
            ._session
            .call("pane.process_info", json!({ "pane_id": local }))
            .await;
        bare_pane = info["process_info"]["foreground_processes"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["name"] == "cat"));
        if bare_pane {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        bare_pane,
        "the pane never got a shell-free process on it to measure"
    );
    drain(&mut socket, Duration::from_millis(600)).await;
    let bare = keypress_to_glyph(&mut socket, &pane, 48).await;
    eprintln!("keypress-to-glyph, no shell on the path: {}", quantiles(&bare));

    // **The floor, not the median, and from the second arm only.**
    //
    // A median is the statistic contention moves: it went 4.6 ms to 63.4 ms between two runs of
    // this suite with nothing else on the box, because a share of the readings park on a ~110 ms
    // plateau that is the *test's own* wakeup latency under a parallel suite and not anything the
    // node did. The floor cannot be moved that way — a busy machine can only ever add — while a
    // regression that puts constant latency in the path shifts every reading including the
    // fastest. Both directions are measured: the floor of this arm is 1.7–2.4 ms idle, 6.0–6.8 ms
    // under sixteen spinners and 6.6–8.0 ms with the whole suite as well, and with a deliberate
    // 150 ms parked in the node's own `input` it is 152.6 ms. A hundred is twelve times the worst
    // floor and a third of the mutation.
    //
    // What the floor cannot see is a regression that is slow only sometimes; the whole
    // distribution is printed above for exactly that, and #272 is where it is read.
    assert!(
        bare[0] < 100.0,
        "the fastest of {} keystrokes still took {:.1} ms to come back as a glyph with no shell \
         in the way, so the node's own share of the path has grown",
        bare.len(),
        bare[0]
    );
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    sorted[((sorted.len() as f64 - 1.0) * q).round() as usize]
}

fn quantiles(sorted: &[f64]) -> String {
    format!(
        "over {} readings: min {:.1} ms  p50 {:.1} ms  p90 {:.1} ms  max {:.1} ms",
        sorted.len(),
        sorted[0],
        percentile(sorted, 0.50),
        percentile(sorted, 0.90),
        sorted[sorted.len() - 1],
    )
}

/// Keypress-to-glyph readings for one pane, sorted, in milliseconds.
async fn keypress_to_glyph(socket: &mut Socket, pane: &str, rounds: u32) -> Vec<f64> {
    let mut readings = Vec::new();
    for round in 0..rounds {
        // Every keystroke is a character the screen does not already hold, so the frame that
        // carries it cannot be a repaint of something older.
        let ch = char::from(b'a' + (round % 26) as u8);
        let at = std::time::Instant::now();
        send(
            socket,
            json!({ "t": "input", "pane": pane, "text": ch.to_string() }),
        )
        .await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut took = None;
        while tokio::time::Instant::now() < deadline && took.is_none() {
            let Some(message) = recv(socket, Duration::from_secs(2)).await else {
                continue;
            };
            if message["pane"] != pane {
                continue;
            }
            if !matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset")) {
                continue;
            }
            if message.to_string().contains(ch) {
                took = Some(at.elapsed());
            }
        }
        let took = took.unwrap_or_else(|| panic!("round {round}: {ch} never came back as a glyph"));
        readings.push(took.as_secs_f64() * 1000.0);

        // Take the line back so the next keystroke is landing on a clean prompt, and wait an
        // uneven amount before the next one. A fixed cadence puts every keystroke at the same
        // phase of whatever else in the path is periodic and the readings all land together: the
        // first run of this used a flat 120 ms and measured a p50 of 98 ms, against 31 ms with the
        // jitter (#272). That was read as a ~100 ms tick in herdr and it is not one — herdr's only
        // periodicity is a 16 ms floor between frames and it delivers a write in ~1 ms (#274) —
        // so the aliasing is in the pane's own shell. The jitter stays because the number moves
        // by a factor of three without it.
        //
        // **The last sentence is the one this suite has since contradicted, and it has not been
        // reprobed.** The plateau is at ~110 ms rather than ~100 ms, and it shows up on the arm
        // with *no shell on the pane at all* — p90 104–117 ms in every loaded run of the suite,
        // against a p50 of 13–17 ms and a floor of 7 ms. Whatever it is, a shell is not required
        // to produce it, and it tracks how oversubscribed the box is rather than what the pane is
        // running: it is most likely this test's own wakeup latency and not the node's. That is a
        // guess and it is why nothing here asserts on a quantile it can reach.
        // **`Backspace`, because `BSpace` is not a key herdr has.** herdr 0.8.2 answers it
        // `invalid_key: unsupported key BSpace` and delivers no byte, so for as long as this said
        // `BSpace` the line was never taken back and every reading after the first landed on a
        // prompt one character longer than the last. Probe #7's grammar has `Backspace` and `BS`;
        // both send `0x7f` and both erase. It also cost a refused herdr call per round, and a
        // refused call is still a call — worst case a whole 100 ms poll (#445).
        send(
            socket,
            json!({ "t": "input", "pane": pane, "keys": ["Backspace"] }),
        )
        .await;
        let jitter = 50 + (round as u64 * 37) % 190;
        drain(socket, Duration::from_millis(jitter)).await;
    }
    readings.sort_by(|a, b| a.partial_cmp(b).unwrap());
    readings
}

async fn drain(socket: &mut Socket, quiet: Duration) {
    while recv(socket, quiet).await.is_some() {}
}

/// Every parameter in `agent.view.set` is a guess unless a real herdr accepts it, and this is the
/// one call in the naming path with **no read-back at all** — there is no `agent.view.get`, and
/// `agent.list` is untouched by the view (probe #296), so a schema that drifted would go on
/// answering an error nothing looks at. The reply is the whole of what herdr will say back:
/// `active`, the `source`, and the `label` that replaced the sort-mode word in its header.
#[tokio::test(flavor = "multi_thread")]
async fn herdr_accepts_the_agents_view_the_node_sets_and_gives_the_desk_back_on_clear() {
    let session = Session::start("agentview").await;
    let view = kampr_core::agent_view::View::by_name();
    let set = session
        .herdr()
        .set_agent_view(&view.source, &view.token, view.order, &view.label)
        .await
        .unwrap_or_else(|e| panic!("herdr refused the view the node sets: {e}"));
    assert_eq!(
        set,
        kampr_herdr::AgentView {
            active: true,
            source: Some(view.source.clone()),
            label: Some(view.label.clone()),
        }
    );

    let cleared = session
        .herdr()
        .clear_agent_view()
        .await
        .expect("herdr clears the view");
    assert!(!cleared.active, "the desk has its own order back");
}

/// **A paste is bytes that become a path.** An agent reached over ssh reads a local file
/// perfectly well and chokes on a terminal's image-paste protocol, so nothing here speaks one:
/// the node writes what it is given beside its own state and types in where it put it.
///
/// The pane is a real herdr pane and the text really is typed, because the half that could
/// silently not happen is the typing — a file written into a directory nobody looks at is exactly
/// the shape of a feature that reports success and does nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_lands_on_the_node_and_its_path_is_typed_into_the_pane() {
    let h = harness!("paste");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;

    // A PNG's magic bytes, so the extension is decided by the body and can be seen to have been.
    let body = b"\x89PNG\r\n\x1a\n\x00kampr-paste-body";
    send(
        &mut socket,
        json!({
            "t": "paste",
            "pane": pane,
            "b64": base64::engine::general_purpose::STANDARD.encode(body),
            "name": "shot",
        }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut grid: std::collections::BTreeMap<u64, String> = std::collections::BTreeMap::new();
    let mut typed: Option<String> = None;
    while tokio::time::Instant::now() < deadline && typed.is_none() {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        let kind = match message["t"].as_str() {
            Some("grid.reset") => "rows_data",
            Some("grid.patch") => "rows",
            _ => continue,
        };
        if message["pane"] != pane.as_str() {
            continue;
        }
        // A path is typed in paced pieces, so the patch that first shows its head is not the one
        // that shows its extension. Read the screen the client draws, patch by patch.
        if kind == "rows_data" {
            grid.clear();
        }
        for row in message[kind].as_array().cloned().unwrap_or_default() {
            grid.insert(row["row"].as_u64().unwrap_or(0), text_of(&columns(&row["runs"])));
        }
        let screen = grid.values().cloned().collect::<Vec<_>>().join("\n");
        if let Some(at) = screen.find("shot-") {
            let tail: String = screen[at..].chars().take(64).collect();
            if tail.contains(".png") {
                typed = Some(tail);
            }
        }
    }

    let typed = match typed {
        Some(typed) => typed,
        None => {
            let screen = grid.values().cloned().collect::<Vec<_>>().join("\n");
            screen
                .find("shot-")
                .map(|at| screen[at..].chars().take(64).collect())
                .expect("the path was never typed into the pane")
        }
    };
    assert!(
        typed.contains(".png"),
        "the extension came from somewhere other than the bytes: {typed}"
    );

    let dir = h.node.state_dir.join("pastes");
    let written: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("no paste directory at {dir:?}: {e}"))
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(written.len(), 1, "expected one pasted file in {dir:?}");
    assert_eq!(
        std::fs::read(&written[0]).expect("the pasted file"),
        body,
        "the bytes on disk are not the bytes that were sent"
    );
}

/// **The conversation's composer holds a paste as a chip, so the node must not type it.** A path
/// typed into the pane lands on the harness's input line, and that line is read straight back as
/// the desk line and the composer's mirror (the reported "awkward path" that moved about). The
/// pane is watched across the whole wait, so a path that was typed would be painted into a frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_paste_lands_on_the_node_answers_with_its_path_and_types_nothing() {
    let h = harness!("paste-quiet");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;

    let body = b"\x89PNG\r\n\x1a\n\x00kampr-quiet-body";
    send(
        &mut socket,
        json!({
            "t": "paste",
            "pane": pane,
            "b64": base64::engine::general_purpose::STANDARD.encode(body),
            "name": "quietshot",
            "typed": false,
            "id": "c1",
        }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut answer: Option<Value> = None;
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_millis(500)).await else {
            continue;
        };
        assert!(
            !message.to_string().contains("quietshot-") || message["t"] == "pasted",
            "the path of a quiet paste reached the pane: {message}"
        );
        if message["t"] == "pasted" {
            answer = Some(message);
        }
    }

    let answer = answer.expect("the node never said where the paste landed");
    assert_eq!(answer["pane"], pane, "{answer}");
    assert_eq!(answer["id"], "c1", "{answer}");
    let path = std::path::PathBuf::from(answer["path"].as_str().expect("a path"));
    assert_eq!(path.parent(), Some(h.node.state_dir.join("pastes").as_path()));
    assert_eq!(answer["text"], format!("{} ", path.display()), "{answer}");
    assert_eq!(std::fs::read(&path).expect("the pasted file"), body);
}

/// **A herdr pane is framed by its line discipline** (#667): herdr says nothing of 2004, so a pane
/// whose terminal is assembling lines itself — `read -s`, a password prompt — gets the text bare
/// (shown in hex, since a terminal draws nothing for the frame it swallows),
/// and one whose program reads raw, as every line editor that turns 2004 on does, gets the frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_into_a_herdr_pane_is_bracketed_only_for_a_program_reading_raw() {
    let h = harness!("paste-2004");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    for (stty, ready, paste, enter, want) in [
        ("-echo", "RE\"\"ADY1", "s3cr3t", true, "GOT[733363723374]"),
        (
            "-echo raw",
            "RE\"\"ADY2",
            "a\nb",
            false,
            "GOT[1b5b3230307e610a621b5b3230317e]",
        ),
    ] {
        let read = match enter {
            true => "IFS= read -r r; r=$(printf %s \"$r\" | od -An -tx1 | tr -d ' \\n')",
            false => "r=$(dd bs=1 count=15 2>/dev/null | od -An -tx1 | tr -d ' \\n')",
        };
        let mode = if enter { "" } else { "\\033[?2004h" };
        h._session
            .call(
                "pane.send_text",
                json!({ "pane_id": local, "text": format!(
                    "clear; stty {stty}; printf '{mode}%s\\r\\n' {ready}; {read}; stty sane; printf 'GOT[%s]\\n' \"$r\"\n"
                ) }),
            )
            .await;
        let shown = ready.replace("\"\"", "");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut running = false;
        while tokio::time::Instant::now() < deadline && !running {
            if let Some(message) = recv(&mut socket, Duration::from_secs(3)).await {
                running = matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset"))
                    && message.to_string().contains(&shown);
            }
        }
        assert!(running, "the program never started reading");
        send(
            &mut socket,
            json!({
                "t": "input", "pane": pane, "paste": true, "typed": true,
                "text": format!("\u{1b}[200~{paste}\u{1b}[201~"),
            }),
        )
        .await;
        if enter {
            send(
                &mut socket,
                json!({ "t": "input", "pane": pane, "text": "\r", "typed": true }),
            )
            .await;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        let mut got = None;
        while tokio::time::Instant::now() < deadline && got.is_none() {
            let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
                continue;
            };
            if !matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset")) {
                continue;
            }
            got = message
                .to_string()
                .split("GOT[")
                .nth(1)
                .and_then(|rest| rest.split(']').next())
                .map(|got| format!("GOT[{got}]"));
        }
        assert_eq!(got.as_deref(), Some(want), "stty {stty}");
    }
}

/// **Claude and Codex take a picture from a bracketed paste of its path** (#620): what they draw is
/// one `[Image #n]` at the caret, and what they send is the picture. Typed bare, the path stays
/// prose and the agent has to go and read the file. A paste the client numbered is still answered,
/// so its chip can go once the path is in the pane.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_into_claude_is_bracketed_so_it_becomes_the_picture() {
    let home = tempfile::tempdir().unwrap();
    // A node knows Claude only where Claude has a home: a runner that has never run it has none.
    std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
    let home_path = home.path().display().to_string();
    let h = harness!("paste-claude", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    become_harness(&h._session, &local, home.path(), "claude").await;
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": "printf '\\e[?2004h'; echo RE\"\"ADY; IFS= read -r line; case \"$line\" in $'\\e[200~'/*$'\\e[201~') v=BRACKETED;; *) v=PLAIN;; esac; echo VERDICT=$v; printf 'READ=%q.\\n' \"$line\"\n" }),
        )
        .await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    // Bash discards unread input as readline hands the terminal back, so the paste waits for the
    // command to be running: `READY` is printed by it, and spelled apart in the line typed.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut running = false;
    while tokio::time::Instant::now() < deadline && !running {
        if let Some(message) = recv(&mut socket, Duration::from_secs(3)).await {
            running = matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset"))
                && message.to_string().contains("READY");
        }
    }
    assert!(running, "the shell never started the read");
    // What the paste is typed as is the node's call from its own herd, which hears herdr's
    // report of the agent on herdr's clock.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while h
        .node
        .herd()
        .pane(&pane)
        .and_then(|entry| entry.agent.clone())
        .as_deref()
        != Some("claude")
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the node never saw the pane as Claude's"
        );
        recv(&mut socket, Duration::from_millis(200)).await;
    }

    send(
        &mut socket,
        json!({
            "t": "paste",
            "pane": pane,
            "b64": base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n\x00kampr-claude"),
            "name": "clshot",
            "id": "c2",
        }),
    )
    .await;
    // A harness with no transcript yet is one the node holds input for (#535), so the newline
    // that ends the shell's `read` waits until the path is on its line. The node types before it
    // answers, so the pane's echo and the answer come in either order.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut landed = false;
    let mut answer = None;
    while tokio::time::Instant::now() < deadline && !(landed && answer.is_some()) {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        match message["t"].as_str() {
            Some("pasted") => answer = Some(message),
            Some("grid.patch" | "grid.reset") => landed |= message.to_string().contains("clshot-"),
            _ => {}
        }
    }
    let answer = answer.expect("the paste was never answered");
    assert_eq!(answer["id"], "c2", "{answer}");
    let path = answer["path"].as_str().expect("a path").to_string();
    assert!(landed, "the path never reached the pane's line");
    h._session
        .call("pane.send_text", json!({ "pane_id": local, "text": "\n" }))
        .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut got: Option<String> = None;
    while tokio::time::Instant::now() < deadline && got.is_none() {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        let painted = message.to_string();
        for verdict in ["VERDICT=BRACKETED", "VERDICT=PLAIN"] {
            if painted.contains(verdict) {
                got = Some(verdict.to_string());
            }
        }
    }
    let got = got.expect("the shell never printed what it read");
    let screen = h
        ._session
        .call(
            "pane.read",
            json!({ "pane_id": local, "source": "visible", "lines": 40 }),
        )
        .await;
    let read = screen.to_string();
    let read = read
        .rsplit("READ=")
        .next()
        .and_then(|rest| rest.split(".\\n").next())
        .unwrap_or("nothing");
    assert_eq!(
        got, "VERDICT=BRACKETED",
        "the path did not arrive as one bracketed paste; the shell read {read}"
    );
    assert!(std::path::Path::new(&path).is_file(), "{path}");

    // A file held for the reply is answered with the same form, so the reply carries a picture.
    send(
        &mut socket,
        json!({
            "t": "paste",
            "pane": pane,
            "b64": base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n\x00kampr-held"),
            "name": "held",
            "typed": false,
            "id": "c3",
        }),
    )
    .await;
    let held = loop {
        let answer = until(&mut socket, "pasted", 10).await;
        if answer["id"] == "c3" {
            break answer;
        }
    };
    let text = held["text"].as_str().expect("what the reply says for it");
    assert!(
        text.starts_with("\u{1b}[200~") && text.ends_with("\u{1b}[201~"),
        "{held}"
    );
}

/// **A screenshot is not a few kilobytes, and the socket has to be able to carry one.**
///
/// Every other client message is small — a `prefs` blob is capped at 2 KiB — so the socket's
/// message ceiling was set at 1 MiB to keep a stranger from handing the JSON parser something
/// enormous. `paste` is the one message that is legitimately large: the client refuses at 8 MiB
/// and says so on screen, and everything between the two ceilings was accepted by the client,
/// encoded, sent, and then killed the connection. The client had already said "sent", because
/// there is no acknowledgement for a paste — so an attachment simply never arrived and nothing
/// anywhere said why.
///
/// 2 MiB is a phone photograph, and above the old ceiling by enough that no rounding reaches it.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_the_size_of_a_photograph_crosses_the_socket_rather_than_closing_it() {
    let h = harness!("paste-big");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 15).await;

    let mut body = b"\x89PNG\r\n\x1a\n".to_vec();
    body.resize(2 * 1024 * 1024, b'k');
    send(
        &mut socket,
        json!({
            "t": "paste",
            "pane": pane,
            "b64": base64::engine::general_purpose::STANDARD.encode(&body),
            "name": "photo",
        }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut typed: Option<String> = None;
    while tokio::time::Instant::now() < deadline && typed.is_none() {
        let Some(message) = recv(&mut socket, Duration::from_secs(3)).await else {
            continue;
        };
        if !matches!(message["t"].as_str(), Some("grid.patch" | "grid.reset")) {
            continue;
        }
        let painted = message.to_string();
        if let Some(at) = painted.find("photo-") {
            typed = Some(painted[at..].chars().take(64).collect());
        }
    }
    typed.expect("a 2 MiB paste never reached the pane");

    let dir = h.node.state_dir.join("pastes");
    let written: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("no paste directory at {dir:?}: {e}"))
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(written.len(), 1, "expected one pasted file in {dir:?}");
    assert_eq!(
        std::fs::read(&written[0]).expect("the pasted file").len(),
        body.len(),
        "the bytes on disk are not the bytes that were sent"
    );
}

/// **A conversation must not be torn down because the agent went from busy to idle.**
///
/// The pump decides a conversation has moved by comparing what identifies the pane's session, and
/// answers a difference by taking the open transcript off the client and paging a fresh one. So
/// anything that merely *describes* a session and changes while it runs — the harness's own
/// `status`, flipping every turn — must stay out of that comparison, or every turn ends by
/// replacing the reader's conversation with its newest page. That is #314's defect wearing a
/// different hat, and it was briefly reintroduced by carrying the session marker in the wrong
/// struct.
///
/// **What this does and does not prove.** The pane here runs a shell, so the marker resolves to
/// nothing and a status field could not move even if one were back in [`Identity`] — this pins the
/// invariant and would catch a field that churns on *any* pane, but only a real agent pane could
/// catch one that churns solely on an agent's. The comment on `Identity` is what carries the rest.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_pump_compares_holds_still_while_the_agent_works() {
    let h = harness!("identity");
    let pane = h.pane_id();
    let (_, local) = h.node.resolve(&pane).expect("a local pane");
    let (session, _) = h.node.resolve(&pane).expect("a local pane");
    let journals = h.node.journals();

    let first = kampr_node::convo::identity(&journals, &session, &local);
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(
            kampr_node::convo::identity(&journals, &session, &local),
            first,
            "what the pump compares moved on its own, which re-pages the conversation"
        );
    }
}

/// The reported surprise, end to end: `input` is herdr's `pane.send_text` and it **appends** to
/// whatever is already on the pane's line, so a sentence begun at the desk and a reply sent from a
/// phone submit as one run-on line — and nothing on the phone ever showed the first half. The desk
/// line is that first half, lifted off the same grid the client is already streaming.
///
/// The pane runs a shell rather than a real Claude, and paints Claude's own composer into it with
/// a `printf` that leaves no newline: the caret then rests past the marker exactly as it does in
/// the captures under `kampr-journal/tests/fixtures/composer`, which is the thing being read.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_operator_left_in_the_panes_own_composer_reaches_the_phone_before_it_is_added_to() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("9f1c0b2e-0000-4000-8000-000000000044.jsonl");

    let home_path = home.path().display().to_string();
    let h = harness!("desk", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    become_harness(&h._session, &local, home.path(), "claude").await;
    // Nothing is reported into a pane herdr has not published about yet: a report inside the
    // post-label `unknown` hold is overtaken by herdr's own first screen publish (#405), and every
    // status this test then reports would be racing it.
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let (body, _) = claude_transcript("/tmp", 2);
    std::fs::write(&transcript, &body).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    until_pane(&mut socket, "convo", &pane, 25).await;

    // U+276F, then the non-breaking space Claude 2.1.250 separates its composer with, then the
    // half-sentence — written as raw bytes because `pane.send_text` carries them intact (#9), and
    // with no newline after them so the caret rests past the marker the way a person's would. The
    // `sleep` is what keeps it there: a shell that returns paints its own prompt onto the same
    // row, and the row would then no longer be the one the operator left.
    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local,
                "text": "clear; printf '\u{276f}\u{a0}push the branch when'; sleep 60\n" }),
        )
        .await;

    let mut seen = until_pane(&mut socket, "convo.composer", &pane, 25).await;
    if seen["text"].is_null() {
        seen = until_pane(&mut socket, "convo.composer", &pane, 25).await;
    }
    assert_eq!(
        seen["text"], "push the branch when",
        "the half-sentence at the desk did not reach the phone: {seen}",
    );
    assert_eq!(
        seen["clear"], "\u{3}",
        "the keystroke measured to clear Claude's composer did not ride with it: {seen}",
    );

    // And it comes down again when the desk empties the box, or nothing on the phone would ever
    // stop claiming a line that is no longer there.
    h._session
        .call("pane.send_text", json!({ "pane_id": local, "text": "\u{3}" }))
        .await;
    h._session
        .call("pane.send_text", json!({ "pane_id": local, "text": "clear\n" }))
        .await;
    let mut gone = until_pane(&mut socket, "convo.composer", &pane, 25).await;
    // The tty echoes the `^C` onto the row before the screen clears, and a loaded machine shows
    // that frame to the reader.
    if gone["text"] == "push the branch when^C" {
        gone = until_pane(&mut socket, "convo.composer", &pane, 25).await;
    }
    assert!(
        gone["text"].is_null(),
        "an emptied composer left the strip standing: {gone}",
    );
}

impl Harnessed {
    /// The marker as the harness really writes it: `~/.claude/sessions/<pid>.json` carries the
    /// name it derived at session open, `kampr-44`, with `nameSource: "derived"` (#311).
    fn announce_named(&self, pid: u32, id: &str, name: &str, source: &str) {
        self.announce(pid, id);
        let path = self.session_file(pid);
        let mut record: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        record["name"] = json!(name);
        record["nameSource"] = json!(source);
        std::fs::write(path, record.to_string()).unwrap();
    }

    /// A record kind the transcript carries and the marker never does. Claude rewrites `ai-title`
    /// as the session goes, so a later one replaces an earlier one.
    fn titled(&self, id: &str, title: &str) {
        let record = json!({ "type": "ai-title", "aiTitle": title, "sessionId": id });
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.project.join(format!("{id}.jsonl")))
            .unwrap();
        std::io::Write::write_all(&mut file, format!("{record}\n").as_bytes()).unwrap();
    }
}

/// The operator's report: two Claude panes in one workspace render identically, because the only
/// name the herd path had was one the harness made up for itself — the cwd basename and two hex
/// characters — and that one is dropped (#311) rather than shown.
///
/// The good name is in the transcript and always was. This drives the whole path: a real herdr, a
/// real process in the pane, the marker the harness writes by pid, and an `ai-title` record on the
/// transcript the pane's own process is on.
///
/// The mutation that must fail: take the transcript out of the title and this pane comes back
/// with no title at all, because `kampr-44` is refused and nothing else is in hand.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_is_called_what_the_transcript_calls_it_rather_than_what_the_harness_made_up() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("titled", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let id = "44444444-4444-4444-8444-444444444444";
    let pid = fixture.start(&h._session, &local).await;
    fixture.announce_named(pid, id, "kampr-44", "derived");
    fixture.transcript(id, "A TURN", -60);
    fixture.titled(id, "the width inference rewrite");
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    assert_eq!(
        pane_title(&mut socket, &pane).await.as_deref(),
        Some("the width inference rewrite"),
        "the harness derived `kampr-44` for itself and the transcript holds the real name"
    );
}

/// The precedence the conversation surface publishes, end to end on the herd path: a title the
/// operator typed beside the session outranks the one the harness generated, and neither is
/// displaced by the name it derived.
#[tokio::test(flavor = "multi_thread")]
async fn a_title_the_operator_typed_outranks_the_one_the_harness_generated() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("typed", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let id = "55555555-5555-4555-8555-555555555555";
    let pid = fixture.start(&h._session, &local).await;
    fixture.announce_named(pid, id, "kampr-55", "derived");
    fixture.transcript(id, "A TURN", -60);
    fixture.titled(id, "Inferring a pane's width");
    let tree = fixture.project.join(id);
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(
        tree.join("custom-title.json"),
        json!({ "customTitle": "the release" }).to_string(),
    )
    .unwrap();
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    assert_eq!(
        pane_title(&mut socket, &pane).await.as_deref(),
        Some("the release")
    );
}

/// The full herd arrives once and everything after it is a patch, so a pane's title can land in
/// any of the three.
async fn pane_title(socket: &mut Socket, pane: &str) -> Option<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut saw = None;
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        let found = [
            &message["panes"],
            &message["changed"]["panes"],
            &message["added"]["panes"],
        ]
        .into_iter()
        .filter_map(|panes| panes.as_array())
        .flat_map(|panes| panes.iter())
        .find(|p| p["id"] == pane);
        let Some(entry) = found else {
            continue;
        };
        saw = entry["title"].as_str().map(str::to_string);
        if saw.is_some() {
            return saw;
        }
    }
    saw
}

/// Every transcript a node opened, and the pane it opened it for.
///
/// `pump_convo` records this because a pane served the *wrong* conversation used to leave no trace
/// at all; it is also the only honest answer to "was the transcript found and parsed again", which
/// a stopwatch can only approximate. Installed once for the whole binary and read by one test —
/// every other test emits into it and never asks.
static OPENED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Every `WARN` the herdr provider raised about a socket, and which socket. Read by one test for
/// the alarms it must *not* find.
static ALARMS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn alarms_about(socket: &Path) -> Vec<String> {
    let needle = socket.display().to_string();
    ALARMS
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.contains(&needle))
        .cloned()
        .collect()
}

fn opens(pane: &str) -> usize {
    OPENED.lock().unwrap().iter().filter(|p| *p == pane).count()
}

fn recording_opens() {
    use tracing_subscriber::layer::SubscriberExt;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Opened));
    });
}

struct Opened;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Opened {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let target = event.metadata().target();
        if target != "kampr_node::convo" && target != "kampr_core::herdr_provider" {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        if target == "kampr_core::herdr_provider" {
            if *event.metadata().level() == tracing::Level::WARN
                && let Some(socket) = fields.socket
            {
                ALARMS
                    .lock()
                    .unwrap()
                    .push(format!("{socket} {}", fields.message.unwrap_or_default()));
            }
            return;
        }
        if fields.message.as_deref() == Some("conversation opened")
            && let Some(pane) = fields.pane
        {
            OPENED.lock().unwrap().push(pane);
        }
    }
}

#[derive(Default)]
struct Fields {
    message: Option<String>,
    pane: Option<String>,
    socket: Option<String>,
}

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let slot = match field.name() {
            "message" => &mut self.message,
            "pane" => &mut self.pane,
            "socket" => &mut self.socket,
            _ => return,
        };
        *slot = Some(format!("{value:?}"));
    }
}

/// Reopening a pane's conversation must not cost what opening it cost.
///
/// The grid beside it is warm — the registry holds a pane's stream across a re-watch by design
/// (#252) — and the conversation was not: `watch` built a journal, `resolve` found the file,
/// the first `poll` parsed the whole of it and the fold read it again, every single time. Measured
/// on a 30.7 MB transcript, four rounds against one pane: **1.99 s to the first conversation
/// message and 0.86 s more for the facets, and every re-watch cost the same 1.9 s** (#409). That
/// is what a reader saw as a conversation that had gone out of date and would not come back.
///
/// **The count of opens rather than a stopwatch.** A ratio was the first instrument here and it
/// was a proxy: the cold side is a parse and shrinks with the machine, the warm side is a socket
/// round trip and a scheduler and does not, so the two do not scale together. This machine
/// measures 16x unloaded and 43x with its cores taken away; a GitHub runner measured 3.80x against
/// a bar of 4x, having *worked* — 507 ms where the parse cost 1.93 s. What the test claims is that
/// the transcript was not opened again, and the node says so itself.
#[tokio::test(flavor = "multi_thread")]
async fn reopening_a_conversation_serves_the_one_it_already_had_rather_than_parsing_it_again() {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/tmp";
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let session = "9f1c0b2e-0000-4000-8000-0000000003f4";
    let transcript = project.join(format!("{session}.jsonl"));

    recording_opens();
    let home_path = home.path().display().to_string();
    let h = harness!("warm", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let _ = until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    let pid = become_harness(&h._session, &local, home.path(), "claude").await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    // The marker a real Claude writes, so this measures the rung a real pane is resolved on: the
    // pid names the session exactly, and the handle alone answers whether the transcript moved.
    // Without it the pane falls back to the working directory, where every re-open has to re-derive
    // the transcript and the figures below are a different claim (#412).
    write_session_marker(home.path(), pid, session);
    // Big enough that finding and parsing it is the whole cost, which is the case the report came
    // from: a session that had been running for days.
    let (body, _) = claude_transcript(cwd, 90_000);
    // A prompt waiting on the harness, so the fold has something to say. Without it both rounds
    // publish `{}` and the claim about what a warm fold hands a reader who has just arrived is
    // untested — a fold answers the *difference*, and a warm one has usually not moved.
    let queued = json!({
        "type": "queue-operation", "operation": "enqueue",
        "timestamp": "2026-08-28T02:10:59.658Z", "content": "and copy the config across"
    });
    std::fs::write(&transcript, format!("{body}{queued}\n")).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");

    let cold = watch_a_conversation(&mut socket, &pane).await;
    assert_eq!(
        opens(&pane),
        1,
        "opening it is what the reopen is measured against"
    );
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let warm = watch_a_conversation(&mut socket, &pane).await;

    assert!(
        warm.turns > 0,
        "the re-watch served no conversation at all, which is worse than serving it slowly",
    );
    assert_eq!(
        opens(&pane),
        1,
        "the transcript was found and parsed again for the reader who came back",
    );
    // A fold answers the *difference* since the last read, and a fold kept warm has usually not
    // moved — so a client that has just arrived would be sent `{}` and draw nothing, which is the
    // shape of the panel that showed a queued prompt to whoever asked first and to nobody after.
    assert_eq!(
        warm.facets, cold.facets,
        "the reader who came back was sent different facets from the one who opened it",
    );

    // And the socket itself going away is the other half of it: a phone in a pocket drops the
    // connection, and the session that held the pane goes with it. Warmth is the node's, not the
    // session's, so what the phone reconnects onto is still the conversation it left.
    drop(socket);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let mut second = h.connect(&token).await;
    let _ = until(&mut second, "hello", 10).await;
    let reconnected = watch_a_conversation(&mut second, &pane).await;
    assert!(
        reconnected.turns > 0,
        "the reconnecting reader was served nothing"
    );
    assert_eq!(
        opens(&pane),
        1,
        "a dropped socket threw the transcript away and the phone paid for it again",
    );
}

struct Served {
    turns: usize,
    facets: Value,
}

/// Watches a pane's conversation and answers what was served: the turns, and the facets that go
/// with them. Both are read off the transcript, and a client has neither until both have arrived.
/// `convo` or `convo.turn`, because a client already holding this transcript is sent the revision
/// rather than a page that would merge above what is on its screen.
async fn watch_a_conversation(socket: &mut Socket, pane: &str) -> Served {
    send(
        socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    let mut turns = 0;
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        let tag = message["t"].as_str().unwrap_or("?").to_string();
        if message["pane"] != pane {
            continue;
        }
        if tag == "convo" || tag == "convo.turn" {
            turns = message["turns"].as_array().map(Vec::len).unwrap_or(0);
        }
        if tag == "convo.facets" && turns > 0 {
            return Served {
                turns,
                facets: message["facets"].clone(),
            };
        }
        seen.push(tag);
    }
    panic!("the node never served the conversation; saw {seen:?}");
}

/// A pane whose transcript moved while nobody was watching must not be handed the one it had.
///
/// Keeping the parse and the fold across a re-watch (#409) is what makes coming back to a pane
/// instant, and it is also a way to be confidently wrong: the pump that inherits them has not
/// asked which transcript this pane is on *now*. Every case a harness announces is caught by the
/// handle — `/clear` mints a new session id and rewrites the pane's marker in place before the
/// next prompt is submitted (#393) — but a harness that announces nothing is resolved by working
/// directory, and there the handle is identical either side of a new transcript. That is the
/// conversation showing one session while the terminal beside it shows another, which is the one
/// thing worse than showing it slowly.
#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_that_moved_while_nobody_watched_is_not_the_one_the_reader_comes_back_to() {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/tmp";
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();

    let home_path = home.path().display().to_string();
    let h = harness!("moved", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let _ = until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    become_harness(&h._session, &local, home.path(), "claude").await;
    // Nothing is reported into a pane herdr has not published about yet: a report inside the
    // post-label `unknown` hold is overtaken by herdr's own first screen publish (#405), and every
    // status this test then reports would be racing it.
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let before = project.join("9f1c0b2e-0000-4000-8000-00000000ab01.jsonl");
    std::fs::write(&before, one_turn(cwd, "before", "the session the reader left")).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    assert_eq!(
        opening["turns"][0]["id"], "before",
        "the reader never saw the session they are about to leave: {opening}"
    );

    // Away, and the pane starts a new session under the same working directory and the same
    // harness — which is what `/clear` leaves behind on a harness that publishes no marker.
    send(&mut socket, json!({ "t": "unwatch", "pane": pane })).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let after = project.join("9f1c0b2e-0000-4000-8000-00000000ab02.jsonl");
    std::fs::write(&after, one_turn(cwd, "after", "the session the pane is on now")).unwrap();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    let (drawn, retired) = until_conversation_ids(&mut socket, &pane, 25).await;
    assert!(
        drawn.contains(&"after".to_string()),
        "the reader came back to the conversation the pane had left: drew {drawn:?}",
    );
    assert!(
        !drawn.contains(&"before".to_string()),
        "both sessions were drawn at once: {drawn:?}",
    );
    // A page merges by id, and the ids of another session's transcript match nothing — so the one
    // on the screen has to be taken off before the new one lands, or they stack.
    assert!(
        retired.contains(&"before".to_string()),
        "the session the pane had left was never taken off the client: retired {retired:?}",
    );
}

/// **Stamped to the millisecond, because that is what claude writes** (#285). A record rounded
/// down to its second is one the node reads as written *before* the pane's harness whenever the
/// two fall in the same second — the directory bound compares it against a process start read at
/// nanoseconds — and the transcript is then refused for the life of that process. A fixture that
/// drops the fraction is not the harness's output, and this one was failing about one run in three
/// on the clock alone.
fn one_turn(cwd: &str, uuid: &str, text: &str) -> String {
    let now = time::OffsetDateTime::now_utc();
    let at = now
        .replace_nanosecond(now.millisecond() as u32 * 1_000_000)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    format!(
        "{}\n",
        json!({
            "type": "user", "uuid": uuid, "cwd": cwd, "timestamp": at,
            "message": { "content": text }
        })
    )
}

/// What the node draws on this pane and what it takes back off it, told apart the way a client
/// tells them apart: a turn carrying no blocks is a retirement and is drawn as nothing.
async fn until_conversation_ids(socket: &mut Socket, pane: &str, seconds: u64) -> (Vec<String>, Vec<String>) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let (mut drawn, mut retired) = (Vec::new(), Vec::new());
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["pane"] != pane || (message["t"] != "convo" && message["t"] != "convo.turn") {
            continue;
        }
        for turn in message["turns"].as_array().into_iter().flatten() {
            let Some(id) = turn["id"].as_str().map(str::to_string) else {
                continue;
            };
            match turn["blocks"].as_array().is_some_and(|b| !b.is_empty()) {
                true => drawn.push(id),
                false => retired.push(id),
            }
        }
        if !drawn.is_empty() {
            return (drawn, retired);
        }
    }
    (drawn, retired)
}

/// **A pane that is asking the operator something must not blank the message it is asking about.**
///
/// A harness that writes nothing down until the request is answered (#42) leaves the screen as
/// the only source there is while a pane is blocked. The Claude installed here no longer waits
/// (#539); the rule below does not turn on which of the two it is.
/// The pump withdrew the live preview the moment the pane stopped `working` — so an agent that
/// wrote a message and then asked about it made that message *disappear* from the conversation,
/// while the terminal beside it went on showing both. The operator is then being asked to approve
/// something the conversation has stopped describing (#410).
///
/// `blocked` is not `idle`. A turn the operator interrupts really does leave half-written text on
/// the screen for ever and is right to be withdrawn; a turn waiting on an answer is the harness
/// having stopped on purpose, with the message still on the screen under it.
#[tokio::test(flavor = "multi_thread")]
async fn the_message_a_pane_is_asking_about_stays_on_the_conversation_while_it_asks() {
    let (h, mut socket, pane, local, _home) = an_agent_pane_with_a_transcript("asking").await;

    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "working" }),
        )
        .await;
    // The agent writes, a paint at a time. A preview is a block the node has watched *move*, so a
    // message that arrives all at once is not one.
    for said in [
        "I am about to remove",
        "I am about to remove the old migration file,",
        "I am about to remove the old migration file, which cannot be undone.",
    ] {
        repaint_harness_screen(
            &h,
            &mut socket,
            &pane,
            &format!("\u{25cf} {said}\\n\\n\u{276f} \\n"),
            said,
        )
        .await;
    }
    let (writing, _) = live_preview(
        &mut socket,
        &pane,
        60,
        Some("I am about to remove the old migration file, which cannot be undone."),
    )
    .await;
    assert_eq!(
        writing.as_deref(),
        Some("I am about to remove the old migration file, which cannot be undone."),
        "the conversation never showed the message the pane was writing, so this proves nothing",
    );

    // And then it asks. The message is still on the screen, above the dialog.
    repaint_harness_screen(
        &h,
        &mut socket,
        &pane,
        "\u{25cf} I am about to remove the old migration file, which cannot be undone.\\n\\n\
         Do you want to make this edit?\\n\\n 1. Yes\\n 2. No\\n\\n\u{276f} \\n",
        "Do you want to make this edit?",
    )
    .await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "blocked" }),
        )
        .await;
    // **The window is opened on the edge, not on the report.** Withdrawing is what the pump does
    // when a pane stops being live, so a watch that expires before the herd has even carried
    // `blocked` to the pump proves nothing and passes — which is the worse of the two failures a
    // load-sensitive negative assertion can have. Three seconds past the edge is fifteen turns of
    // the 200 ms live poll, and the withdrawal this guards against is published on the first.
    until_herd(&h, &pane, "blocked").await;
    let (_, retired) = live_preview(&mut socket, &pane, 3, None).await;
    assert!(
        !retired,
        "the pane asked a question and the conversation took away the message it was asking about",
    );
}

/// The same gap reached from the other side, which is the one a phone reaches it from: a push says
/// an agent is blocked, and the pane is opened *already* asking. Nothing has been watched moving,
/// the transcript is frozen, and the conversation opens on a question with no message above it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_opened_while_it_is_already_asking_still_says_what_it_is_asking_about() {
    let (h, mut socket, pane, local, _home) = an_agent_pane_with_a_transcript("asked").await;

    repaint_harness_screen(
        &h,
        &mut socket,
        &pane,
        "\u{25cf} I am about to remove the old migration file, which cannot be undone.\\n\\n\
         Do you want to make this edit?\\n\\n 1. Yes\\n 2. No\\n\\n\u{276f} \\n",
        "Do you want to make this edit?",
    )
    .await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "blocked" }),
        )
        .await;

    let (shown, _) = live_preview(
        &mut socket,
        &pane,
        60,
        Some("I am about to remove the old migration file, which cannot be undone."),
    )
    .await;
    assert_eq!(
        shown.as_deref(),
        Some("I am about to remove the old migration file, which cannot be undone."),
        "the conversation opened on a question with no message above it",
    );
}

/// **The message a pane is asking about is in the transcript now, and the conversation has to
/// carry it from there.**
///
/// [#42](#) and [#421](#) both measured a frozen transcript — nothing about an unanswered request
/// on disk — and the two tests above exist because of it. [#539](#) measures the other thing on
/// Claude 2.1.269: a message's text block is written as it finishes, in the same record stream as
/// the `tool_use` that raises the dialog and a second and a half before the answer. So the
/// account of what the operator is being asked about is now the *record*, arriving on the
/// ordinary follow tick — and a pane that has gone `blocked` must not stop it. The operator:
/// *"when Claude asks me a question the conversation pane seems to miss all of the prose/chatter
/// leading up to it"*.
///
/// The record is appended **after** the pane is already blocked, which is the order that tells
/// the two apart: a pump that drains only while its pane works would still pass on a record that
/// landed first.
#[tokio::test(flavor = "multi_thread")]
async fn the_prose_a_question_is_asked_about_reaches_the_conversation_off_the_transcript() {
    let (h, mut socket, pane, local, home) = an_agent_pane_with_a_transcript("prosq").await;

    repaint_harness_screen(
        &h,
        &mut socket,
        &pane,
        "\u{25cf} The width inference lands on seventy-four columns.\n\n         \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\n \u{2610} Indentation\n\n         Which indentation do you prefer?\n\n\u{276f} 1. Tabs\n  2. Two spaces\n",
        "Which indentation do you prefer?",
    )
    .await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "blocked" }),
        )
        .await;
    until_herd(&h, &pane, "blocked").await;

    let said = "The width inference lands on seventy-four columns, and the pane's own rect is \
                where it comes from.";
    append_record(
        &only_transcript(home.path()),
        json!({
            "type": "assistant", "uuid": "a-asked-about", "cwd": "/tmp",
            "timestamp": time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339).unwrap(),
            "message": { "content": [{ "type": "text", "text": said }] }
        }),
    );

    assert!(
        recorded_turn(&mut socket, &pane, 30, said).await,
        "the pane asked a question and the conversation never took the message it was asking about",
    );
}

/// The one transcript `an_agent_pane_with_a_transcript` left under the temporary home.
fn only_transcript(home: &Path) -> PathBuf {
    let project = home.join(".claude/projects/-tmp");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&project)
        .expect("project directory")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one transcript under {}",
        project.display()
    );
    found.pop().unwrap()
}

fn append_record(transcript: &Path, record: serde_json::Value) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().append(true).open(transcript).unwrap();
    writeln!(file, "{record}").unwrap();
}

/// Whether a turn carrying `wanted` ever reached this socket, by either route the conversation
/// travels: the page a watch opens with, and the tail that follows it.
async fn recorded_turn(socket: &mut Socket, pane: &str, seconds: u64, wanted: &str) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(1)).await else {
            continue;
        };
        if message["pane"] != pane || !matches!(message["t"].as_str(), Some("convo" | "convo.turn")) {
            continue;
        }
        for turn in message["turns"].as_array().into_iter().flatten() {
            for block in turn["blocks"].as_array().into_iter().flatten() {
                if block["text"].as_str().is_some_and(|t| t.contains(wanted)) {
                    return true;
                }
            }
        }
    }
    false
}

/// A watched agent pane with a transcript open on it, which is where both of the above start.
async fn an_agent_pane_with_a_transcript(
    tag: &'static str,
) -> (Harness, Socket, String, String, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let cwd = "/tmp";
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join(format!("9f1c0b2e-0000-4000-8000-0000000{:05x}.jsonl", tag.len()));

    let home_path = home.path().display().to_string();
    let h = Harness::start_with(tag, |c: &mut Config| c.journals.home = home_path).await;
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let _ = until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    become_harness(&h._session, &local, home.path(), "claude").await;
    // Nothing is reported into a pane herdr has not published about yet: a report inside the
    // post-label `unknown` hold is overtaken by herdr's own first screen publish (#405), and every
    // status this test then reports would be racing it.
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let (body, _) = claude_transcript(cwd, 3);
    std::fs::write(&transcript, &body).unwrap();

    let mut announced = false;
    for _ in 0..40 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            announced = serde_json::to_value(entry).unwrap()["has_conversation"] == true;
        }
        if announced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(announced, "the pane never claimed a conversation");
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": false, "conversation": true }),
    )
    .await;
    let _ = until_pane(&mut socket, "convo", &pane, 25).await;
    (h, socket, pane, local, home)
}

/// The defect this was written for: `pending` is published on a blocked *edge* and latches on its
/// first successful read, so a dialog whose **checkboxes move under the operator** was drawn from
/// its first reading for as long as it stood. Every press on a multiple-answer question is a tick
/// (#421), and nothing else on the wire ever says which are ticked.
///
/// **Nothing interactive is left on the pane, and that is the whole of why this used to flake.**
/// The dialog was painted with `clear; printf` through the operator's own login shell, which
/// loads ble.sh. ble.sh re-renders the accepted command line on its own schedule, and under load
/// that re-render lands *after* the `printf`: the screen was left carrying the echoed command and
/// a fresh prompt, with the dialog gone and never coming back. Measured under sixteen spinners,
/// four of six full-suite runs died here, and the failing screen read back as
/// `clear; printf '%b' ' ☐ Test suites\n\n…'` over three wrapped rows and a prompt — no dialog
/// at all. So `drawn` saw the dialog, the report went in, and by the time the node read the pane
/// there was nothing on it to publish; it spent its twelve retries (`PENDING_ATTEMPTS`, six
/// seconds) on a wiped screen and correctly stopped asking. The node was right and the fixture was
/// fighting a line editor — [#442](#)'s lesson one layer up.
///
/// A painter with no echo, no prompt and no line editor is also the *truer* fixture: a real dialog
/// has the harness's own chrome above it and never a shell echo ([#407](#)), which is the entire
/// subject of [#406](#).
#[tokio::test(flavor = "multi_thread")]
async fn the_ticks_on_a_question_that_takes_several_answers_move_as_they_are_pressed() {
    let h = harness!("multipending");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;
    a_painter_on_the_pane(&h, &mut socket, &pane, &local).await;

    // The blank row above the question is what makes the reading independent of the machine
    // (#406, #407); with the shell gone there is nothing above the header at all.
    let dialog = |unit: &str, browser: &str| {
        let box_glyph = '\u{2610}';
        format!(
            " {box_glyph} Test suites\\n\\nWhich test suites should I run?\\n\\n             1. [{unit}] unit\\n  Run the unit test suite.\\n             2. [ ] integration\\n  Run the integration test suite.\\n             3. [{browser}] browser\\n  Run the browser test suite."
        )
    };

    // **Waited for on the screen, not on the clock**, and on *both* the screens the node reads.
    // This is the environment half: one write down a pty and back out of herdr, which is 5 ms
    // here and ten seconds at forty-eight spinners.
    paint_screen(&mut socket, &pane, &dialog(" ", " ")).await;
    assert!(
        drawn(&h, &local, "Run the browser test suite.", 60).await,
        "the dialog never reached the screen",
    );
    report(&h._session, &local, "blocked").await;
    // And the second environment half: herdr taking the report and the node's herd carrying it.
    // The product only has an edge to publish on once this has happened, so a budget that spans
    // it is a budget on herdr's detection and on the node's poll (#440).
    until_herd(&h, &pane, "blocked").await;

    let asked = until_pane(&mut socket, "pending", &pane, 20).await;
    assert_eq!(
        asked["multi"], true,
        "the checkboxes say what kind of question this is: {asked}"
    );
    assert_eq!(asked["header"], "Test suites");
    assert_eq!(asked["question"], "Which test suites should I run?");
    assert_eq!(
        asked["options"][0]["label"], "unit",
        "the checkbox is stripped out of the label"
    );
    assert_eq!(
        asked["options"][0]["detail"], "Run the unit test suite.",
        "the description is the whole point of this: {asked}",
    );
    assert_eq!(
        asked["options"][0]["chosen"],
        Value::Null,
        "nothing is ticked yet"
    );

    // The operator presses 1 and 3 — at the desk, or from a phone. Either way a press is a *tick*
    // (#421), the screen moves, and nothing but a re-read can say so.
    paint_screen(&mut socket, &pane, &dialog("\u{2714}", "\u{2714}")).await;
    assert!(
        drawn(&h, &local, "[\u{2714}] browser", 60).await,
        "the ticks never reached the screen"
    );

    // Not merely "the next `pending`": the erase and the redraw are one write, but the node polls
    // herdr on its own clock and may still read the screen between them. What has to arrive is the
    // frame carrying the ticks.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut moved = Value::Null;
    while tokio::time::Instant::now() < deadline {
        let Some(frame) = recv(&mut socket, Duration::from_secs(1)).await else {
            continue;
        };
        if frame["t"] != "pending" || frame["pane"] != pane {
            continue;
        }
        if frame["options"][0]["chosen"] == true {
            moved = frame;
            break;
        }
    }
    assert_ne!(
        moved,
        Value::Null,
        "the ticks froze at the first reading and never moved"
    );
    assert_eq!(moved["multi"], true, "{moved}");
    assert_eq!(moved["options"][2]["chosen"], true, "{moved}");
    assert_eq!(
        moved["options"][1]["chosen"],
        Value::Null,
        "an untouched option was reported as ticked: {moved}",
    );

    // **And a dialog nobody is touching costs nothing.** Re-reading for as long as one stands is
    // only affordable because the frame is sent when the *reading* moved, not when the tick fired
    // — without that this is two frames a second, per watched blocked pane, for as long as the
    // operator is thinking about the question.
    tokio::time::sleep(Duration::from_secs(2)).await;
    while recv(&mut socket, Duration::from_millis(200)).await.is_some() {}
    let quiet = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < quiet {
        if let Some(message) = recv(&mut socket, Duration::from_millis(500)).await {
            assert_ne!(
                message["t"], "pending",
                "the screen has not moved and the node published anyway: {message}",
            );
        }
    }
}

/// Takes the operator's shell off the pane and leaves a painter on it: one `read`, one `printf`,
/// no echo, no prompt and no line editor. Everything the pane shows from here is what a test put
/// there.
///
/// **Waited for on what the painter can do rather than on what it is called.** `/bin/sh` is a
/// symlink to a different binary on half the machines this runs on, so a process name is not the
/// condition; decoding `\145` into an `e` is, and only `printf %b` does it. A shell still holding
/// the pane echoes the probe verbatim and tries to run it, which draws neither the erase nor the
/// word.
///
/// The 60 s is a give-up threshold on the environment, not a budget on anything the node does.
async fn a_painter_on_the_pane(h: &Harness, socket: &mut Socket, pane: &str, local: &str) {
    send(
        socket,
        json!({ "t": "input", "pane": pane,
                "text": "stty -echo; exec /bin/sh -c 'while IFS= read -r row; do printf \"%b\" \"$row\"; done'\n" }),
    )
    .await;
    for _ in 0..30 {
        paint_screen(socket, pane, "paint\\145r-ready").await;
        // herdr's screen alone, because a pane nobody is watching has no other one: the node
        // opens an emulator for a pane when a client watches it, and two of the three callers
        // here are setting a pane up *before* anything does.
        if drawn_on_herdr(&h._session, local, "painter-ready", 2).await {
            return;
        }
    }
    panic!("the pane never got a painter on it");
}

/// One line to the painter: erase, then the body, in **one** write.
///
/// The erase is part of the same `printf` on purpose. Two writes leave the screen genuinely blank
/// between them, and a node that reads it there reads a pane with no dialog on it — which is a
/// truthful reading of a screen no harness ever draws, and it costs the read that mattered.
async fn paint_screen(socket: &mut Socket, pane: &str, body: &str) {
    let erase = "\\033[H\\033[2J\\033[3J";
    send(
        socket,
        json!({ "t": "input", "pane": pane, "text": format!("{erase}{body}\n") }),
    )
    .await;
}

/// Whether a screen a test painted has landed on **herdr's** screen, which is the only one there
/// is until something watches the pane.
async fn drawn_on_herdr(session: &Session, pane: &str, want: &str, seconds: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if visible(session, pane).await.contains(want) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// Whether a screen a test painted has landed — on **both** of the screens the node reads.
///
/// A sleep is not enough: herdr reports `processing input...` while a long line is still arriving,
/// and a node asked to read one mid-paste reads whatever is there. Nor is it enough on a contended
/// machine, where the shell running the `printf` competes for the same cores as the test — a fixed
/// 900 ms covered none of three paints on a box with twelve times more runnable work than cores.
///
/// Both, because the node has two screens and its two surfaces read different ones: `pending`
/// re-reads herdr over the socket, and the conversation's live preview reads the node's own
/// emulator, fed by a stream that arrives on its own schedule. Waiting for one and asserting on
/// the other is the same fixed-duration bet with extra steps.
async fn drawn(h: &Harness, local: &str, want: &str, seconds: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        let seen: Value = h
            ._session
            .call(
                "pane.read",
                json!({ "pane_id": local, "source": "visible", "format": "text", "strip_ansi": true }),
            )
            .await;
        let on_herdr = seen["read"]["text"]
            .as_str()
            .is_some_and(|text| text.contains(want));
        let on_node = h
            .node
            .primary()
            .registry
            .screen(local)
            .is_some_and(|screen| screen.rows.join("\n").contains(want));
        if on_herdr && on_node {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// The same screen for a test watching the *conversation*, painted two ways the one above is not.
///
/// **The erase is inside the `printf`.** Two commands leave the screen genuinely blank between
/// them, and the node's live preview polls every 200 ms: on a contended machine it reads that
/// blank, `Watch::stop`s on it, and the preview it was following is withdrawn and cannot come
/// back — the block it would have resumed from is the one `stop` just forgot. That withdrawal is
/// the pump behaving correctly about a screen no real harness ever draws, and it was the fixture
/// drawing it. One `printf` is one write.
///
/// **And it is waited for rather than slept over.** The fixed sleep above covered none of three
/// paints on a box with twelve times more runnable work than cores, and a preview of a message
/// nothing was ever seen writing is no preview at all.
///
/// Neither change is portable back to the sibling, which is why there are two: a `pending` test's
/// command line is part of *its* fixture — the shell echoes it, it is long enough to wrap into the
/// rows the dialog detector reads, and how it wraps turns on the ambient prompt width (#406, #407).
/// Lengthening that echo with escapes cost `the_ticks_on_a_question…` its `header`/`question`
/// split in four loaded runs out of six where `clear` cost it none.
async fn repaint_harness_screen(h: &Harness, socket: &mut Socket, pane: &str, body: &str, drawn_when: &str) {
    let erase = "\\033[H\\033[2J\\033[3J";
    send(
        socket,
        json!({ "t": "input", "pane": pane, "text": format!("printf '%b' '{erase}{body}'\n") }),
    )
    .await;
    let local = pane.rsplit('/').next().unwrap();
    assert!(
        drawn(h, local, drawn_when, 60).await,
        "the pane never painted {drawn_when:?}",
    );
}

/// What the live preview is showing on this pane, and whether it was ever taken away.
///
/// `wanted` is what turns this from a sample into a wait. A claim that the conversation *shows*
/// something is proved the instant it arrives, so watching a fixed window past that only makes the
/// test slower — and, on a loaded machine, watching a window too short for the paints to have
/// landed at all made it report that nothing was ever shown. A claim that nothing was *withdrawn*
/// has no such moment and still watches the whole window; its callers earn the window by waiting
/// for the edge the withdrawal would happen on before they open it.
async fn live_preview(
    socket: &mut Socket,
    pane: &str,
    seconds: u64,
    wanted: Option<&str>,
) -> (Option<String>, bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let (mut shown, mut retired) = (None, false);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_secs(1)).await else {
            continue;
        };
        if message["pane"] != pane || message["t"] != "convo.turn" {
            continue;
        }
        for turn in message["turns"].as_array().into_iter().flatten() {
            if turn["id"] != "live" {
                continue;
            }
            match turn["blocks"].as_array().is_some_and(|b| !b.is_empty()) {
                true => shown = Some(turn["blocks"][0]["text"].as_str().unwrap_or("?").to_string()),
                // Sticky. A preview withdrawn and re-published a poll later is a message that
                // blinked out of the conversation, and a reader watching it happen learns not to
                // trust the surface — which is the whole complaint.
                false => retired = true,
            }
        }
        if wanted.is_some() && shown.as_deref() == wanted {
            return (shown, retired);
        }
    }
    (shown, retired)
}

/// `~/.claude/sessions/<pid>.json`, the map a harness publishes from its own process to its own
/// session. `procStart` is left out on purpose: a marker that records none is owned by whatever
/// pid it is named after, which is what a test wants and what `PaneProcess::owns` already says.
fn write_session_marker(home: &Path, pid: u32, session: &str) {
    let sessions = home.join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(
        sessions.join(format!("{pid}.json")),
        json!({ "sessionId": session, "cwd": "/tmp", "status": "idle" }).to_string(),
    )
    .unwrap();
}

/// **The bundle is re-checked on every load and re-sent only when it changed.** #157 fixed the
/// other end of this — a stable name served `immutable` pinned a returning browser to a build the
/// node no longer had — and the fix was `no-store`, which is *never keep this at all*. The four
/// terminal faces are 1.01 MB each since the emoji were cut in (#417), so that was +2.7 MB on
/// every visit rather than on the first, on the surface the operator reads from a phone.
#[tokio::test(flavor = "multi_thread")]
async fn a_browser_that_already_has_the_bundle_is_not_sent_it_again() {
    // **Asked of the bundle, not of the shell.** A build with no bundle staged into it — which is
    // every CI job but `single-binary` — answers `index.html` with the *placeholder*, and that is a
    // page the node generates rather than a file it holds: it has no content to hash and it is
    // `no-store` for the same reason the shell is not, because it stops being the right answer the
    // moment a bundle appears. Skipping on a 404 was checking for a reply this path never gives.
    if !kampr_node::assets::has_bundle() {
        eprintln!("skipping: no client bundle staged into this build");
        return;
    }
    let h = harness!("assets");
    let head = response_head(&format!("{}/index.html", h.origin), "").await;
    assert!(head.contains("200"), "{head}");
    assert!(
        head.to_lowercase().contains("cache-control: no-cache"),
        "a stable name must be revalidated, never kept without asking: {head}",
    );
    let tag = head
        .lines()
        .find_map(|line| {
            line.strip_prefix("etag: ")
                .or_else(|| line.strip_prefix("ETag: "))
        })
        .expect("an entity tag")
        .trim()
        .to_string();

    let again = response_head(
        &format!("{}/index.html", h.origin),
        &format!("If-None-Match: {tag}\r\n"),
    )
    .await;
    assert!(
        again.contains("304"),
        "a browser holding the current file was sent the whole thing again: {again}",
    );

    let stale = response_head(
        &format!("{}/index.html", h.origin),
        "If-None-Match: \"0123456789abcdef\"\r\n",
    )
    .await;
    assert!(
        stale.contains("200"),
        "a browser holding an old file was told it was still current: {stale}",
    );
}

/// A hub, as a peer's node sees one: the same client protocol over an in-process link, opened
/// under [`kampr_node::session::Caller::Hub`] exactly as `mesh.rs` opens a real one.
struct AsAHub {
    out: kampr_mesh::transport::Sender,
    incoming: kampr_mesh::transport::Receiver,
    _task: tokio::task::JoinHandle<()>,
}

impl AsAHub {
    async fn attach(node: &Arc<Node>) -> Self {
        let key = "b".repeat(64);
        let device = node
            .auth
            .store()
            .mesh()
            .hub_device(&key, "front", kampr_auth::now())
            .await
            .expect("a hub device");
        let (near, far) = kampr_mesh::transport::pair();
        let task = tokio::spawn(kampr_node::session::run_on(
            far.out,
            far.incoming,
            node.clone(),
            device,
            "mesh:test".to_string(),
            kampr_node::session::Caller::Hub,
        ));
        Self {
            out: near.out,
            incoming: near.incoming,
            _task: task,
        }
    }

    async fn say(&mut self, value: Value) {
        use kampr_mesh::transport::Outgoing;
        assert!(self.out.send(value.to_string()).await, "the peer hung up");
    }

    /// The next message for this pane with one of these tags, and the tags that came first.
    async fn until(&mut self, pane: &str, tags: &[&str], seconds: u64) -> Value {
        use kampr_mesh::transport::Incoming;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        let mut seen = Vec::new();
        while tokio::time::Instant::now() < deadline {
            let Ok(Some(text)) = tokio::time::timeout(Duration::from_secs(2), self.incoming.recv()).await
            else {
                continue;
            };
            let Ok(message) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let tag = message["t"].as_str().unwrap_or_default().to_string();
            if message["pane"] == pane && tags.contains(&tag.as_str()) {
                return message;
            }
            seen.push(tag);
        }
        panic!("none of {tags:?} for {pane} in {seconds}s; saw {seen:?}");
    }
}

/// **A hub is a relay, not a viewer, and its peer was answering it as though it were one.**
///
/// A pane's pump downgrades its delivery from a page to a revision whenever the socket it is
/// writing to already holds this transcript (#411). That is right for a phone, whose record is its
/// own screen, and wrong for a hub, whose record is a fan-out cache nobody is looking at: a
/// revision carries no `cursor` and no `more`, so every client behind that hub is handed the
/// newest turns with no way to reach anything older, and the window covers less of the
/// conversation the longer the transcript grows.
///
/// Measured on the operator's own herd before it was fixed. A fresh client of the node that owns
/// the pane: `convo`, 129 turns, `more: true`, a cursor. A fresh client of the hub one hop away,
/// on the same pane in the same second: `convo.turn`, 132 turns, no cursor, no `more` (#464).
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_is_paged_every_time_because_the_turns_it_holds_are_on_nobodys_screen() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("hubpage", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let pid = fixture.start(&h._session, &local).await;
    fixture.announce(pid, "11111111-1111-4111-8111-111111111111");
    fixture.transcript("11111111-1111-4111-8111-111111111111", "FIRST SESSION", -60);
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;

    let mut hub = AsAHub::attach(&h.node).await;
    hub.say(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    let opening = hub.until(&pane, &["convo", "convo.turn"], 25).await;
    assert_eq!(
        opening["t"], "convo",
        "the first delivery was not a page: {opening}"
    );

    // A second phone opens the same pane on the hub. The hub already holds the transcript, so it
    // re-asks the peer for it on that phone's behalf — which is a `watch` for a pane this link is
    // already watching, exactly as `Peers::watch` sends one.
    hub.say(json!({ "t": "unwatch", "pane": pane })).await;
    hub.say(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;

    let again = hub.until(&pane, &["convo", "convo.turn"], 25).await;
    assert_eq!(
        again["t"], "convo",
        "the hub was handed a revision for a phone that holds nothing: {again}"
    );
    assert!(
        again.get("cursor").is_some_and(|c| !c.is_null()) || again["more"] == json!(false),
        "a page with no cursor and more turns behind it can never be paged back: {again}"
    );
    assert_eq!(again["turns"][0]["blocks"][0]["text"], "FIRST SESSION", "{again}");
}

/// **A named session closing is that session ending, not this machine's herdr going down.**
///
/// A named herdr session is a whole separate server (#49) and a whole separate node in the herd,
/// and an operator closes one the way they close a terminal. The node noticed the socket go quiet
/// and raised its one alarm about the *machine* — `herdr is not reachable … Is the Herdr server
/// running?` — for something that had just been shut down on purpose, on a host whose own herdr was
/// answering throughout. Forty-odd of them in twenty minutes on the operator's own node, all from
/// sessions that had already left the herd (#465), which is exactly what makes the line worthless
/// on the day it is true.
#[tokio::test(flavor = "multi_thread")]
async fn a_named_session_closing_does_not_raise_the_alarm_for_the_machines_own_herdr() {
    recording_opens();
    let (mine, theirs) = (Session::start("ownherdr").await, Session::start("closes").await);
    theirs
        .call("workspace.create", json!({ "label": "theirs", "cwd": "/tmp" }))
        .await;

    let state = tempfile::tempdir().unwrap();
    let mut config = Config::bootstrap("closingnode");
    config.muffit.enabled = Some(false);
    config.update.check = false;
    config.herdr.socket = mine.socket.display().to_string();
    config.native.root = "/nowhere/native".into();
    config.herdr.sessions = Some(vec![theirs.name.clone()]);
    let (node, _origin, server) = serve_config(config, &state).await;

    let extra = format!("{}.{}", node.config.node_id, theirs.name);
    herd_has(&node, 60, |herd| herd.nodes.iter().any(|n| n.id == extra)).await;

    // The operator closes it. `server.stop` is the ordinary shutdown — the socket is unlinked and
    // herdr goes on listing the session, `running: false`, which is what the sweep reads.
    theirs.stop().await;
    herd_has(&node, 60, |herd| !herd.nodes.iter().any(|n| n.id == extra)).await;

    assert_eq!(
        alarms_about(&theirs.socket),
        Vec::<String>::new(),
        "a session the operator closed was reported as this machine's herdr being unreachable",
    );
    assert_eq!(
        alarms_about(&mine.socket),
        Vec::<String>::new(),
        "the node's own herdr answered throughout and was still complained about",
    );
    server.abort();
}

async fn herd_has(node: &Arc<Node>, seconds: u64, ready: impl Fn(&kampr_node::herd::HerdModel) -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if ready(&node.herd()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("the herd never reached the state this test is about");
}

/// The operator, on a phone, on 0.1.64: *"I quit Claude, see the terminal, it moves to the text
/// entry line, then terminal jumps back up to a previous `top` commands output and I need to
/// manually scroll up a little then down again to get to the terminal entry line"*.
///
/// **A harness takes herdr's ring away and gives the same rows back** (#244, #438), and the node
/// drops them while it holds the screen because the era before a harness is not the harness's
/// history. What that leaves is a ring whose `base` has advanced past everything it dropped — so
/// the refill lands *exactly* on the client's own end, which is where a tail lands, and every
/// consumer downstream counted the whole shell era as rows the pane had just produced. On the
/// phone that is `carryHistory`: one ring of rows per delivery, up the pane, into the era itself.
/// Probe #498 measured 162 rows on the way in and 164 on the way out of one alt-screen cycle.
///
/// The indices cannot say it and no heuristic over them can: growth and a refill are the same
/// shape. `ScrollbackDoc::era` is what says it, and this is the level it has to be proved at —
/// the ring, the poll, the supersede and one socket's `sent_rows`, all four of which have to agree
/// before a client sees anything at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_giving_the_screen_back_is_not_the_pane_producing_its_shell_era_again() {
    let home = tempfile::tempdir().unwrap();
    let h = harness!("ringback");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "scrollback": true }),
    )
    .await;
    until(&mut socket, "grid.reset", 15).await;
    // A marker on the first row of the ring, so a delivery of the shell era can be recognised
    // however the node has renumbered it. Everything under it is there to make the ring deep
    // enough that a carry of it would be unmistakable.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "echo SHELL-ERA-MARKER; seq 1 200\n" }),
    )
    .await;
    let settling = until_the_era_lands(&mut socket, &pane, 60, 4).await;
    assert!(
        settling.iter().any(|d| d.marked),
        "the shell era never reached this socket: {settling:?}"
    );

    // The harness. A copy of bash under the agent's name is what makes herdr label the pane, and
    // the alternate screen is what makes it a harness owning the screen — `?1049h` with no `3J`
    // is exactly what Claude Code sends (#438), and herdr keeps no ring behind it (#30, #293).
    become_harness(&h._session, &local, home.path(), "claude").await;
    herdr_has_scraped(&h._session, &local).await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "printf '\\033[?1049h'; printf 'THE HARNESS SCREEN\\n'\n" }),
    )
    .await;
    let taken = deliveries(&mut socket, &pane, 12).await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "printf '\\033[?1049l'\n" }),
    )
    .await;
    // The one the test turns on, so it is waited for on the same terms as the first: the node's
    // history poll decides when it lands, and its cadence is a function of the machine.
    let given_back = until_the_era_lands(&mut socket, &pane, 60, 4).await;

    // Read the way a client reads it, which is the only way that matters: a frame carrying the era
    // of the frame before it is one this socket appends to what that frame left it holding.
    let stream: Vec<&Delivery> = settling
        .iter()
        .chain(taken.iter())
        .chain(given_back.iter())
        .collect();
    let again = stream.iter().skip(1).enumerate().filter(|(_, d)| d.marked);
    let mut served_again = 0;
    for (before, delivery) in again {
        served_again += 1;
        assert_ne!(
            delivery.era, stream[before].era,
            "the shell era was served again in the era this socket was already holding: {} rows \
             at from_top {} in era {}. A client appends that, and counts one whole ring as rows \
             the pane had just produced. The stream was {stream:?}",
            delivery.total_rows, delivery.from_top, delivery.era,
        );
    }
    assert!(
        served_again > 0,
        "the shell era was never served a second time, so this test never reached what it is \
         about; the stream was {stream:?}"
    );
}

/// What the wheel is aimed by on a herdr pane (docs/26): a pager is a named job over a ring herdr
/// hides while it holds the alternate screen, and the rows come back with the prompt.
#[tokio::test(flavor = "multi_thread")]
async fn a_pager_hides_the_rows_behind_it_and_names_itself_and_gives_both_back() {
    let h = harness!("pager");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "line\n".repeat(400)).unwrap();

    type Want = fn(&Value) -> bool;
    let line = format!("less {}\n", file.path().display());
    let steps: [(&str, u64, &str, Want); 3] = [
        ("seq 1 300\n", 40, "the shell built no ring", |p| {
            p["scrollback_rows"].as_u64() > Some(100)
        }),
        (&line, 20, "less is not told from a build", |p| {
            p["cmd"] == "less" && p["scrollback_rows"] == 0 && p["modes"].is_null()
        }),
        // Not that nothing is named: a sweep can catch the prompt's own command drawing it.
        ("q", 20, "the shell never got its rows back", |p| {
            p["cmd"] != "less" && p["scrollback_rows"].as_u64() > Some(100)
        }),
    ];
    // Nothing watches the pane, so a sweep alone would be 30 s behind each.
    for (text, seconds, what, want) in steps {
        send(&mut socket, json!({ "t": "input", "pane": pane, "text": text })).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        let mut seen = Value::Null;
        while !want(&seen) {
            assert!(tokio::time::Instant::now() < deadline, "{what}: {seen}");
            tokio::time::sleep(Duration::from_millis(200)).await;
            send(&mut socket, json!({ "t": "resync" })).await;
            let herd = until(&mut socket, "herd", 10).await;
            let panes = herd["panes"].as_array().cloned().unwrap_or_default();
            seen = panes
                .into_iter()
                .find(|p| p["id"] == pane.as_str())
                .unwrap_or_default();
        }
    }
}

/// One `scrollback` frame as this socket received it, with `marked` saying whether the shell era
/// is in it.
#[derive(Debug)]
struct Delivery {
    from_top: u64,
    total_rows: u64,
    era: u64,
    marked: bool,
}

/// Every `scrollback` frame that reaches this socket, until the shell era has been delivered or
/// the budget runs out.
///
/// **Waited for rather than timed.** A window measured in seconds is a bet on how long a node
/// takes to run a command, notice its ring and poll it, and the bet is different on a loaded CI
/// runner than on the machine it was written on — which is a flake, not a property. The frames
/// after the one being waited for still matter, so the collection carries on to the end of the
/// budget once it has what it came for, up to `settle` more.
async fn until_the_era_lands(socket: &mut Socket, pane: &str, seconds: u64, settle: u64) -> Vec<Delivery> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut out = Vec::new();
    while tokio::time::Instant::now() < deadline {
        out.extend(deliveries(socket, pane, 1).await);
        if out.iter().any(|d| d.marked) {
            out.extend(deliveries(socket, pane, settle).await);
            return out;
        }
    }
    out
}

async fn deliveries(socket: &mut Socket, pane: &str, seconds: u64) -> Vec<Delivery> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut out = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(m) = recv(socket, Duration::from_millis(500)).await else {
            continue;
        };
        if m["t"] != "scrollback" || m["pane"] != pane {
            continue;
        }
        let rows = m["rows"].as_array().cloned().unwrap_or_default();
        out.push(Delivery {
            from_top: m["from_top"].as_u64().unwrap_or_default(),
            total_rows: m["total_rows"].as_u64().unwrap_or_default(),
            era: m["era"].as_u64().unwrap_or_default(),
            marked: rows.iter().any(|r| row_text(r).contains("SHELL-ERA-MARKER")),
        });
    }
    out
}

fn row_text(row: &Value) -> String {
    row["runs"]
        .as_array()
        .map(|runs| runs.iter().filter_map(|r| r["x"].as_str()).collect())
        .unwrap_or_default()
}

fn throwaway_repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().expect("a repo");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "root",
        ][..],
    ] {
        let ran = std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .status();
        assert!(ran.expect("git").success());
    }
    repo
}

/// herdr's worktrees (#718): what is open on each is herdr's to say, what has changed in it is git's,
/// and a removal takes the workspace open on it. One nothing is open on goes too.
#[tokio::test(flavor = "multi_thread")]
async fn herdrs_worktrees_are_listed_and_removed_and_a_dirty_one_is_asked_about() {
    let h = harness!("wt-remove");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let _ = until(&mut socket, "hello", 10).await;
    let node = h.node.node_id().to_string();
    let repo = throwaway_repo();
    let cwd = repo.path().canonicalize().unwrap();
    let spare = cwd
        .parent()
        .unwrap()
        .join(format!("{}-spare", cwd.file_name().unwrap().to_string_lossy()));
    let opened = cwd
        .parent()
        .unwrap()
        .join(format!("{}-opened", cwd.file_name().unwrap().to_string_lossy()));
    for (branch, path) in [("spare", &spare), ("opened", &opened)] {
        let made = std::process::Command::new("git")
            .args(["worktree", "add", "-q", "-b", branch])
            .arg(path)
            .current_dir(&cwd)
            .status();
        assert!(made.expect("git").success());
    }
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "worktree.open", "node": &node, "path": &opened,
                "cwd": &cwd, "provider": "herdr" }),
        30,
    )
    .await;

    let list =
        json!({ "t": "manage", "op": "worktree.list", "node": &node, "cwd": &cwd, "provider": "herdr" });
    let listed = ok(&mut socket, list.clone(), 20).await;
    let tree = |ack: &Value, path: &std::path::Path| {
        ack["worktrees"]
            .as_array()
            .expect("worktrees")
            .iter()
            .find(|t| t["path"].as_str().map(std::path::Path::new) == Some(path))
            .cloned()
            .unwrap_or_else(|| panic!("{path:?} is not in {ack}"))
    };
    assert_eq!(tree(&listed, &cwd)["main"], true, "{listed}");
    assert!(
        tree(&listed, &opened)["open"]
            .as_str()
            .is_some_and(|p| p.starts_with(&format!("{node}/w"))),
        "{listed}"
    );
    assert!(tree(&listed, &spare)["open"].is_null(), "{listed}");

    std::fs::write(opened.join("new.txt"), "x").unwrap();
    let remove = |path: &std::path::Path, force: bool| {
        json!({ "t": "manage", "op": "worktree.remove", "node": &node, "path": path,
                "provider": "herdr", "force": force })
    };
    for (path, code) in [(&opened, "worktree_dirty"), (&cwd, "bad_request")] {
        send(&mut socket, remove(path, false)).await;
        let refused = until(&mut socket, "managed", 20).await;
        assert_eq!(refused["code"], code, "{refused}");
        assert!(path.exists());
    }
    for path in [&opened, &spare] {
        ok(&mut socket, remove(path, true), 30).await;
        assert!(!path.exists(), "{path:?}");
    }
    let left = ok(&mut socket, list, 20).await;
    assert_eq!(left["worktrees"].as_array().unwrap().len(), 1, "{left}");
}

/// herdr keeps the cursor's line and types nothing (#717). A read that comes back with no history
/// says nothing about what the node holds of it, so what the node holds is dropped as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_herdr_pane_is_cleared_and_so_is_what_the_node_holds_of_it() {
    let h = harness!("clear");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let _ = until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    send(
        &mut socket,
        json!({ "t": "watch", "pane": &pane, "scrollback": true }),
    )
    .await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": &pane, "text": "seq 1 300\r" }),
    )
    .await;
    let mut held = 0;
    for _ in 0..40 {
        let doc = until(&mut socket, "scrollback", 20).await;
        held = doc["total_rows"].as_u64().unwrap_or(0);
        if held > 200 {
            break;
        }
    }
    assert!(held > 200, "no history: {held}");
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "pane.clear", "at": &pane }),
        20,
    )
    .await;
    for _ in 0..40 {
        if held == 0 {
            break;
        }
        held = until(&mut socket, "scrollback", 20).await["total_rows"]
            .as_u64()
            .unwrap_or(0);
    }
    assert_eq!(held, 0);
}

/// **A worktree's parent workspace does not close on the first ask, and the refusal has to say so.**
///
/// herdr 0.9 refuses `workspace.close` on a workspace that has linked worktree workspaces open,
/// with `workspace_group_close_required` (probe #514) — closing it takes the whole group or
/// nothing. Kampr sent neither the flag nor a handler, so the op simply failed with herdr's own
/// sentence and a client had nowhere to go from there.
///
/// What this asserts is the shape of the two-step: the first `close` is refused with a code a
/// client can branch on and a message that counts what would go, and the same op with
/// `group: true` — which is the operator having read that count and said yes — closes the group
/// and takes the linked workspaces with it.
#[tokio::test(flavor = "multi_thread")]
async fn closing_a_workspace_that_owns_worktrees_asks_first_and_then_takes_the_group() {
    let h = harness!("wt-group");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let _ = until(&mut socket, "hello", 10).await;
    let node = h.node.node_id().to_string();

    let repo = tempfile::tempdir().expect("a repo");
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "root",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(&args)
                .current_dir(repo.path())
                .status()
                .expect("git")
                .success()
        );
    }
    let repo_path = repo.path().display().to_string();

    let created = ok(
        &mut socket,
        json!({ "t": "manage", "op": "workspace.create", "node": &node,
                "label": "kampr-wt", "cwd": &repo_path }),
        20,
    )
    .await;
    let parent = created["id"].as_str().expect("a workspace id").to_string();
    ok(
        &mut socket,
        json!({ "t": "manage", "op": "worktree.create", "node": &node, "cwd": &repo_path,
                "branch": "kampr/group", "base": "main", "label": "wt-child" }),
        30,
    )
    .await;

    send(
        &mut socket,
        json!({ "t": "manage", "op": "close", "at": &parent }),
    )
    .await;
    let refusal = until(&mut socket, "error", 15).await;
    assert_eq!(
        refusal["code"], "workspace_group_close_required",
        "a client cannot offer the group close it has no code for: {refusal}"
    );
    let said = refusal["message"].as_str().expect("a message");
    assert!(
        said.contains('2'),
        "the refusal has to count what would close, the way every other destructive one does: {said}"
    );

    ok(
        &mut socket,
        json!({ "t": "manage", "op": "close", "at": &parent, "group": true }),
        20,
    )
    .await;

    let left = h._session.call("session.snapshot", json!({})).await["snapshot"]["workspaces"]
        .as_array()
        .expect("workspaces")
        .len();
    assert_eq!(
        left, 1,
        "the group close left something behind; only this harness's own workspace should remain"
    );
}

/// **Find searches the pane, not the window the node happens to hold.**
///
/// `pane.read recent` caps at 1000 rows with no offset ([#51](#)/#510), so every search Kampr could
/// have offered before was a search of a window — which is why `/ ? n N` were bound in the TUI to
/// no handler at all. `pane.copy_search` covers herdr's whole retained scrollback (#511), and the
/// positions come back as rows from the live row, the one coordinate herdr's history and a client's
/// ring share.
///
/// The marker is printed **twice, far apart**, so the assertion is about depth rather than about
/// finding anything: a search of the last 1000 rows finds the near one and cannot find the far one.
#[tokio::test(flavor = "multi_thread")]
async fn find_reaches_the_whole_scrollback_and_not_just_the_rows_the_node_holds() {
    let h = harness!("find");
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    let marker = format!("kamprfind{}", std::process::id());

    // Deep, then 2500 rows of noise on top of it, then shallow. herdr's read cap is 1000.
    for text in [
        format!("clear; echo '{marker} deep'\n"),
        "seq 1 2500\n".to_string(),
        format!("echo '{marker} shallow'\n"),
    ] {
        h._session
            .call("pane.send_text", json!({ "pane_id": local, "text": text }))
            .await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    // The width has to have been read once before a hit's text can be read back at it.
    tokio::time::sleep(Duration::from_secs(4)).await;

    send(&mut socket, json!({ "t": "find", "pane": pane, "query": marker })).await;
    let found = until(&mut socket, "find", 30).await;
    assert_eq!(found["pane"], pane.as_str(), "{found}");

    let hits = found["matches"].as_array().expect("matches").clone();
    let depths: Vec<u64> = hits.iter().filter_map(|m| m["from_bottom"].as_u64()).collect();
    // Two `echo`s and two prompt lines that carry the command as typed; what matters is that one
    // of them is far deeper than the read cap and the search still reached it.
    assert!(
        depths.iter().any(|&d| d > 1000),
        "the search never reached past herdr's 1000-row read cap: {depths:?}"
    );
    assert!(
        depths.iter().any(|&d| d < 100),
        "and it has to still find the shallow one: {depths:?}"
    );
    assert!(
        found["total"].as_u64().unwrap_or(0) >= depths.len() as u64,
        "total counts the whole scrollback, not the listed rows: {found}"
    );
    assert!(
        hits.iter()
            .any(|m| m["text"].as_str().is_some_and(|t| t.contains(&marker))),
        "a hit carries the row it matched, so a client too shallow to scroll there can still \
         show it: {hits:?}"
    );
}

/// **The two facts a gap repair rests on, measured against herdr rather than against the poller.**
///
/// A read has to know where it starts in herdr's own history, and the missing rows have to come
/// back as *physical* rows. Both are herdr's arithmetic, and both are what would silently break if
/// herdr changed: the ring logic on top of them is covered without a herdr at all, in
/// `kampr-core`'s own `scrollback` tests.
///
/// **Deliberately not driven through the poller.** A version of this that burst a pane and waited
/// for the ring to deepen passed alone and failed under a full-suite load — because under load the
/// repair *correctly* declines: herdr's history moves between the read and the fetch, the anchor
/// stops matching, and the honest discard takes over (#520, #523). That is the design working, so a
/// test asserting it never happens is asserting something untrue.
///
/// - `first_row` is `L - K + 1`, and `L` is the last **content** row rather than the grid bottom —
///   they differ by 208 on a pane with a blank tail (#518, #519).
/// - `pane.selection.read` unwraps soft wraps and, after a reflow, joins rows that never wrapped;
///   re-splitting at the grid width in display **cells** reconstructs the physical rows, where
///   splitting by character count mismatches 61 of 63 on CJK (#521).
#[tokio::test(flavor = "multi_thread")]
async fn a_read_says_where_it_starts_and_the_rows_it_left_out_come_back_one_per_physical_row() {
    use kampr_core::provider::Provider;

    let h = harness!("gaprows");
    let pane = h.pane_id();
    let (session, local) = h.node.resolve(&pane).expect("a local pane");

    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": "clear; seq 1 400\n" }),
        )
        .await;

    // Waited for rather than slept past: `read_scrollback` answers from the provider's *cached*
    // snapshot, so a ring that exists in herdr is `None` here until the sweep has been round. After
    // it arrives nothing else writes to this pane, so the assertions below race nothing.
    let raw = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            if let Ok(Some(raw)) = session.provider.read_scrollback(&local).await
                && raw.first_row.is_some()
            {
                break raw;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the pane never reported a ring, so there was nothing to position"
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    let start = raw.first_row.expect("the read says where it starts");
    let rows: Vec<&str> = raw.text.trim_end_matches('\n').split('\n').collect();

    // The same span, fetched by absolute position. If `first_row` is wrong by even one, these two
    // are different rows — which is the whole reason a splice needs a position and not a guess.
    let end = start + rows.len() as u32 - 1;
    let fetched = session
        .provider
        .read_rows(&local, start, end)
        .await
        .expect("a fetch")
        .expect("rows");
    assert_eq!(
        fetched.len(),
        rows.len(),
        "the fetch has to come back one entry per physical row, or a splice would be off by \
         however many lines herdr chose to join (#521)",
    );
    let plain = |s: &str| {
        let mut out = String::new();
        let mut cs = s.chars();
        while let Some(c) = cs.next() {
            if c != '\u{1b}' {
                out.push(c);
                continue;
            }
            for c in cs.by_ref() {
                if c.is_ascii_alphabetic() || c == '\u{7}' || c == '\u{5c}' {
                    break;
                }
            }
        }
        out.trim_end().to_string()
    };
    let read: Vec<String> = rows.iter().map(|r| plain(r)).collect();
    let back: Vec<String> = fetched.iter().map(|r| plain(r)).collect();
    assert_eq!(
        read, back,
        "the rows fetched by position are not the rows the read returned, so `first_row` is wrong"
    );

    // A blank tail is where `bottom` and the last content row part company by the whole viewport,
    // and where `bottom - K + 1` gives an answer that is out by hundreds (#518).
    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": "printf '\\033[2J\\033[H'\n" }),
        )
        .await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let blank = session
        .provider
        .read_scrollback(&local)
        .await
        .expect("a read")
        .expect("a ring");
    if let Some(start) = blank.first_row {
        let n = blank.text.trim_end_matches('\n').split('\n').count() as u32;
        let back = session
            .provider
            .read_rows(&local, start, start + n - 1)
            .await
            .expect("a fetch")
            .expect("rows");
        assert_eq!(
            back.len() as u32,
            n,
            "with a blank tail the position still has to name the rows the read returned"
        );
    }
}

/// The report: *"when I enter initial text in the conversation pane (new Claude instance) and
/// press send sometimes it just adds a line break and doesn't actually submit"*.
///
/// Measured on Claude 2.1.268: a reply written before its composer is drawn does not submit, and
/// one written after does, every time (#535). The stand-in is a `claude` that takes the terminal
/// raw at once, the way Claude does inside 100 ms, and reads nothing until it is told to; then it
/// notes whether any input was already waiting for it, draws a composer with the caret in it, and
/// records what it is given.
///
/// The mutation that must fail: write the input the moment it arrives, and it is waiting for the
/// harness before the harness has drawn anywhere to put it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_reply_to_a_harness_still_starting_waits_for_its_composer_and_then_submits() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
    let home_path = home.path().display().to_string();
    let h = harness!("booting", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;

    let dir = tempfile::tempdir().unwrap();
    let idle = dir.path().join("idle");
    let go = dir.path().join("go");
    let keys = dir.path().join("keys");
    let script = dir.path().join("boot.sh");
    let binary = dir.path().join("claude");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&idle)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(&script, BOOTING_HARNESS).unwrap();
    std::fs::copy(kampr_testkit::on_path("bash").expect("bash on PATH"), &binary).unwrap();

    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let launch = [&binary, &script, &idle, &go, &keys]
        .map(|p| p.display().to_string())
        .join(" ");
    h._session
        .call(
            "pane.send_text",
            json!({ "pane_id": local, "text": format!("{launch}\n") }),
        )
        .await;

    let mut seen = (None, None);
    for _ in 0..100 {
        if let Some(entry) = h.node.herd().pane(&pane) {
            seen = (entry.agent.clone(), entry.cmd.clone());
        }
        if seen.0.as_deref() == Some("claude") && seen.1.as_deref() == Some("claude") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        (seen.0.as_deref(), seen.1.as_deref()),
        (Some("claude"), Some("claude")),
        "the stand-in was never on the herd as a running claude (agent, cmd)"
    );

    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "run the tests" }),
    )
    .await;
    send(&mut socket, json!({ "t": "input", "pane": pane, "text": "\r" })).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    std::fs::write(&go, "").unwrap();

    let mut given = Vec::new();
    for _ in 0..100 {
        given = std::fs::read(&keys).unwrap_or_default();
        if given.ends_with(b"\r") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        String::from_utf8_lossy(&given),
        "run the tests\r",
        "the reply was waiting for the harness before it had drawn its composer"
    );
}

/// Takes the terminal raw and reads nothing until `$2` exists, waiting on the fifo `$1` with a
/// builtin so that nothing but the stand-in is ever the pane's foreground job. Then it writes
/// `early:` to `$3` if input was already waiting, draws Claude's composer with the caret in it,
/// and appends everything it is given.
const BOOTING_HARNESS: &str = r#"stty raw -echo
exec 3<>"$1"
until [ -e "$2" ]; do read -t 0.1 -u 3; done
if read -t 0; then printf 'early:' > "$3"; fi
printf '\033[2J\033[H\342\224\200\342\224\200\342\224\200\r\n\342\235\257\302\240\r\n\342\224\200\342\224\200\342\224\200\033[2;3H'
exec cat >> "$3"
"#;

/// **The transcript search reaches the whole session, not the page the client opened on.**
///
/// The sibling of `find_reaches_the_whole_scrollback_and_not_just_the_rows_the_node_holds`, one
/// model up. A conversation opens on a page of forty and pages backwards only as the reader reaches
/// the top, so a client searching what it holds is searching the newest page — its count is short
/// by however much of the session nobody has asked for yet, and it has no way to know by how much.
///
/// So the marker is written **twice, far apart**: once inside the opening page and once sixty turns
/// above it. The assertion is about depth rather than about matching anything — a search of what
/// the client was handed finds the near one and cannot see the far one at all.
///
/// The mutation that must fail: search the page instead of the store, and `from_end` never exceeds
/// the page size.
#[tokio::test(flavor = "multi_thread")]
async fn a_transcript_search_reaches_turns_the_client_was_never_handed() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fixture = Harnessed::new(home.path(), work.path());
    let home_path = home.path().display().to_string();
    let h = harness!("convofind", |c: &mut Config| c.journals.home = home_path);
    h._session
        .call(
            "workspace.create",
            json!({ "label": "convo", "cwd": fixture.cwd }),
        )
        .await;
    let pane = h.pane_with_cwd(&fixture.cwd).await.expect("the convo pane");
    let local = pane.rsplit('/').next().unwrap().to_string();

    let running = fixture.start(&h._session, &local).await;
    let session = "33333333-3333-4333-8333-333333333333";
    fixture.announce(running, session);
    // Deep enough that the opening page cannot hold the older marker: `convo::PAGE` is forty.
    let marker = format!("kamprconvofind{}", std::process::id());
    let mut out = String::new();
    for i in 1..=100 {
        let at = (time::OffsetDateTime::now_utc() + time::Duration::seconds(-600 + i as i64))
            .replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let said = match i {
            5 => format!("the deep one: {marker} was said here"),
            98 => format!("the shallow one: {marker} again"),
            _ => format!("ordinary turn {i}"),
        };
        let record = json!({
            "type": "assistant", "uuid": format!("{session}-{i}"), "cwd": fixture.cwd, "timestamp": at,
            "message": { "content": [ { "type": "text", "text": said } ] },
        });
        out.push_str(&format!("{record}\n"));
    }
    std::fs::write(fixture.project.join(format!("{session}.jsonl")), out).unwrap();

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    let hello = until(&mut socket, "hello", 10).await;
    assert_eq!(
        hello["caps"]["convo.find"],
        json!(true),
        "a search that owes an answer has to be promised in the greeting: {hello}",
    );
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let opening = until_pane(&mut socket, "convo", &pane, 25).await;
    let held: Vec<String> = opening["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .filter_map(|t| t["id"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        opening["more"],
        json!(true),
        "there is history above the page: {opening}"
    );
    assert!(
        !held.iter().any(|id| id.ends_with("-5")),
        "the opening page already holds the deep turn, so this proves nothing: {held:?}",
    );

    send(
        &mut socket,
        json!({ "t": "convo.find", "pane": pane, "query": marker }),
    )
    .await;
    let found = until_pane(&mut socket, "convo.find", &pane, 25).await;
    assert_eq!(
        found["total"],
        json!(2),
        "both markers are in the transcript: {found}"
    );
    let matches = found["matches"].as_array().expect("matches").clone();
    let depths: Vec<u64> = matches.iter().filter_map(|m| m["from_end"].as_u64()).collect();
    assert!(
        depths.iter().any(|&d| d > held.len() as u64),
        "the search never reached past the page the client holds: {depths:?} over {} turns held",
        held.len(),
    );
    // Newest first, which is the end the reader stands at and the direction `convo.load` pages in.
    assert_eq!(
        matches.first().and_then(|m| m["turn"].as_str()),
        Some(format!("{session}-98").as_str()),
        "{matches:?}",
    );
    let deep = matches
        .iter()
        .find(|m| m["turn"].as_str() == Some(format!("{session}-5").as_str()))
        .expect("the deep turn is one of the matches");
    assert_eq!(deep["from_end"], json!(95), "{deep}");
    assert_eq!(
        deep["text"].as_str(),
        Some(format!("the deep one: {marker} was said here").as_str()),
        "a hit carries the line it matched, so it can be read where it cannot be scrolled to: {deep}",
    );
    assert_eq!(deep["role"], json!("assistant"), "{deep}");
}
/// A pi pane serves the session its processes name in their environment, not the most recent
/// session in the pane's directory — the latch the operator reported, and the reason the marker
/// walks the pipeline's environments before it touches the disk.
///
/// The pane's `pi` is a fake: a `sleep` renamed to `pi`, carrying `PI_SESSION_FILE` in its
/// environment the way every command a real pi runs does. The session file is real, and the decoy
/// beside it is *newer* — so a resolution by directory alone lands on the decoy, and only the
/// environment walk names the pane's own session.
#[tokio::test(flavor = "multi_thread")]
async fn a_pi_pane_serves_the_session_its_environment_names() {
    let home = tempfile::tempdir().expect("an isolated journal home");
    // The pi adapter registers only where its root exists, and the node reads it once on start —
    // so the directory must be there before the harness brings the node up.
    std::fs::create_dir_all(home.path().join(".pi/agent/sessions")).unwrap();
    let home_path = home.path().display().to_string();
    let h = harness!("pi-env", move |config| {
        config.journals.home = home_path;
    });
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    until_pane(&mut socket, "grid.reset", &pane, 15).await;

    // The pane's directory, which is where a resolution by directory alone would look.
    let bucket = home.path().join(".pi/agent/sessions/--tmp--");
    std::fs::create_dir_all(&bucket).unwrap();
    // The session the pane is on, and a decoy in the same bucket that is newer — the one a
    // directory walk would pick.
    let write_session = |id: &str, stamp: &str, word: &str| {
        let path = bucket.join(format!("{stamp}_{id}.jsonl"));
        let header = json!({
            "type": "session", "version": 3, "id": id, "timestamp": format!("{stamp}Z"), "cwd": "/tmp",
        });
        let message = json!({
            "type": "message", "id": "m", "parentId": null, "timestamp": format!("{stamp}Z"),
            "message": { "role": "user", "content": [{ "type": "text", "text": word }] },
        });
        std::fs::write(&path, format!("{header}\n{message}\n")).unwrap();
        path
    };
    let own = write_session("pane-session", "2020-01-01T00-00-00-000Z", "pane-codeword-qzx");
    let _decoy = write_session("decoy-session", "2026-01-01T00-00-00-000Z", "decoy-codeword-vwp");

    // The fake pi, named `pi` so herdr reports it by that name.
    let fake_pi = home.path().join("pi");
    kampr_testkit::named_sleeper(&fake_pi);
    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!("PI_SESSION_FILE={} {} 600\n", own.display(), fake_pi.display()),
            }),
        )
        .await;
    // Wait for herdr to report the pi process, so the sweep has something to walk.
    let mut info = Value::Null;
    for _ in 0..100 {
        info = h
            ._session
            .call("pane.process_info", json!({ "pane_id": local }))
            .await;
        if info["process_info"]["foreground_processes"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["name"] == "pi"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        info["process_info"]["foreground_processes"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["name"] == "pi")),
        "herdr never reported the fake pi process: {info}"
    );

    // The conversation is the pane's own session: it carries the pane's codeword, not the decoy's.
    let mut saw_own = false;
    let mut saw_decoy = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while tokio::time::Instant::now() < deadline && !saw_own {
        let Some(message) = recv(&mut socket, Duration::from_secs(2)).await else {
            continue;
        };
        if message["t"] == "convo" {
            let text = serde_json::to_string(&message).expect("a json message");
            saw_own |= text.contains("pane-codeword-qzx");
            saw_decoy |= text.contains("decoy-codeword-vwp");
        }
    }
    assert!(saw_own, "the conversation never carried the pane's own session");
    assert!(
        !saw_decoy,
        "the conversation carried the decoy: the pane was resolved by directory, not by environment"
    );
}

// ---------------------------------------------------------------------------
// Input into a pane whose harness is still booting.
// ---------------------------------------------------------------------------

/// A `claude` compiled for the tests: a boot screen until the ready file appears, then the
/// composer the node's listening reader recognises, and every byte it is sent appended to the
/// log file — the ground truth a test asserts arrival and order against.
pub(crate) fn fake_claude(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let src = dir.join("fake_claude.rs");
    std::fs::write(&src, include_str!("fake_claude.rs")).expect("the fake claude source");
    let bin = dir.join("claude");
    let built = std::process::Command::new("rustc")
        .args(["--edition", "2021", "-o"])
        .arg(&bin)
        .arg(&src)
        .status()
        .expect("rustc");
    assert!(built.success(), "the fake claude did not compile");
    (bin, dir.join("ready"), dir.join("input.log"))
}

/// Until the herd classifies the pane as booting: the harness in the foreground, no transcript.
async fn until_booting(h: &Harness, pane: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while tokio::time::Instant::now() < deadline {
        let herd = h.node.herd();
        let Some(entry) = herd.pane(pane) else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if entry.agent.as_deref() == Some("claude")
            && entry.cmd.as_deref() == Some("claude")
            && !entry.has_conversation
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let model = serde_json::to_value(h.node.herd().pane(pane)).unwrap_or(Value::Null);
    panic!("the pane never classified as booting: {model}");
}

async fn until_file_contains(path: &Path, needle: &str, seconds: u64) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if std::fs::read_to_string(path).is_ok_and(|t| t.contains(needle)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let got = std::fs::read_to_string(path).unwrap_or_default();
    panic!("the pane never received {needle:?}; it received {got:?}");
}

/// The stall the operator reported: a keystroke into a pane whose harness is still booting used
/// to hold the session's loop for eight seconds (#535's protection, held inline), and the socket
/// was read by nothing for the whole of it — the hub's keepalives went unanswered, the node
/// dropped out of the herd mid-sentence, and the typing behind the hold never caught up. The
/// protection stays: nothing is written before the composer is drawn. What changes is that the
/// wait no longer owns the session — the socket keeps being read while the input waits.
#[tokio::test(flavor = "multi_thread")]
async fn a_booting_pane_keeps_the_session_answering_while_input_waits() {
    let dir = tempfile::tempdir().expect("a directory for the fake claude");
    let (bin, ready, log) = fake_claude(dir.path());
    // The journal root the node reads for the claude adapter: the test's own home, and the
    // directory it registers on.
    std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
    let h = harness!("bootpong", |c| {
        c.journals.home = dir.path().join("journals").display().to_string();
    });
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "FAKE_CLAUDE_READY={} FAKE_CLAUDE_LOG={} {} \n",
                    ready.display(),
                    log.display(),
                    bin.display()
                ),
            }),
        )
        .await;
    until_booting(&h, &pane).await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 10).await;

    // The keystroke in the boot, and a ping while it is held: the session must answer the ping.
    // The old code answered when the hold ended — eight seconds after the keystroke.
    // A newline: the pane's line discipline delivers input line by line.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "hello\n" }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(&mut socket, json!({ "t": "ping", "n": 1 })).await;
    tokio::time::timeout(Duration::from_secs(4), async {
        until(&mut socket, "pong", 5).await
    })
    .await
    .expect("the session stopped answering while one keystroke was held");

    // The composer appears, and the held input is owed to the pane.
    std::fs::write(&ready, "").expect("the ready file");
    until_file_contains(&log, "hello", 10).await;
}

/// The never-catches-up half of the same stall: a burst of keystrokes into a pane whose composer
/// never appears — a trust dialog, not a boot. Each keystroke used to buy its own eight seconds,
/// held one behind the other, so thirty keystrokes were four minutes of silence. The burst now
/// flushes in one hold, in order.
#[tokio::test(flavor = "multi_thread")]
async fn a_burst_into_a_pane_that_never_draws_its_composer_catches_up() {
    let dir = tempfile::tempdir().expect("a directory for the fake claude");
    let (bin, _ready, log) = fake_claude(dir.path());
    std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
    let h = harness!("bootburst", |c| {
        c.journals.home = dir.path().join("journals").display().to_string();
    });
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "FAKE_CLAUDE_READY={} FAKE_CLAUDE_LOG={} {} \n",
                    dir.path().join("never").display(),
                    log.display(),
                    bin.display()
                ),
            }),
        )
        .await;
    until_booting(&h, &pane).await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 10).await;

    for i in 0..30u32 {
        send(
            &mut socket,
            json!({ "t": "input", "pane": pane, "text": format!("{}\n", i % 10) }),
        )
        .await;
    }
    // Every one of them, in order, within one hold — not thirty.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let got = std::fs::read_to_string(&log).unwrap_or_default();
        if got.lines().map(str::trim).collect::<String>() == "012345678901234567890123456789" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the burst never caught up; the pane received {got:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The order the old inline hold defended: the text and the carriage return that follows it as
/// its own message cannot pass each other. The park path keeps that for the life of the episode
/// — a keystroke that arrives after the pane has stopped being booted (the harness quit, the
/// shell is the foreground now) still parks behind what the episode is holding, so the first
/// line it echoes lands above the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_after_the_harness_quits_still_keeps_its_order() {
    let dir = tempfile::tempdir().expect("a directory for the fake claude");
    let (bin, ready, _log) = fake_claude(dir.path());
    std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
    let h = harness!("bootorder", |c| {
        c.journals.home = dir.path().join("journals").display().to_string();
    });
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "FAKE_CLAUDE_READY={} FAKE_CLAUDE_LOG={} FAKE_CLAUDE_QUIT_ON_READY=1 {} \n",
                    ready.display(),
                    dir.path().join("input.log").display(),
                    bin.display()
                ),
            }),
        )
        .await;
    until_booting(&h, &pane).await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 10).await;

    // The first line, typed in the boot: parked.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "echo FIRST\n" }),
    )
    .await;
    // The harness quits without drawing its composer; the shell takes the foreground.
    std::fs::write(&ready, "").expect("the ready file");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline {
        let herd = h.node.herd();
        let Some(entry) = herd.pane(&pane) else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if entry.cmd.as_deref() != Some("claude") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The second line, typed after the pane stopped being booted: it must not pass the first.
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "echo SECOND\n" }),
    )
    .await;

    // Both lines on the screen, the first above the second.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let (mut first, mut second) = (None, None);
    while tokio::time::Instant::now() < deadline {
        let Some((session, local)) = h.node.resolve(&pane) else {
            panic!("the pane resolved to nothing");
        };
        if let Some(screen) = session.registry.screen(&local) {
            first = screen.rows.iter().position(|r| r.trim() == "FIRST");
            second = screen.rows.iter().position(|r| r.trim() == "SECOND");
            if first.is_some() && second.is_some() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        first.is_some() && second.is_some(),
        "the shell never ran both echoes; FIRST at {first:?}, SECOND at {second:?}"
    );
    assert!(
        first.unwrap() < second.unwrap(),
        "the keystroke after the quit passed the one before it: FIRST at {first:?}, SECOND at {second:?}"
    );
}

/// The trust prompt, captured verbatim from a real `claude` 2.1.237 through `pane.read visible
/// strip_ansi` — the same capture `pending.rs` keeps as a fixture, and the screen that makes an
/// operator say the keyboard is broken. Leading spaces are the capture's: `pane.read` keeps the
/// pane's own left padding, and the option rows are read with it.
const TRUST_PROMPT: &str = concat!(
    " Accessing workspace:\n",
    "\n",
    " /home/dbrain\n",
    "\n",
    " Quick safety check: Is this a project you created or one you trust? (Like your own code, a\n",
    " well-known open source project, or work from your team). If not, take a moment to review\n",
    " what's in this folder first.\n",
    "\n",
    " Claude Code'll be able to read, edit, and execute files here.\n",
    "\n",
    " Security guide\n",
    "\n",
    " \u{276f} 1. Yes, I trust this folder\n",
    "   2. No, exit\n",
    "\n",
    " Enter to confirm \u{b7} Esc to cancel\n",
);

/// Claude 2.1.282's trust prompt, which draws no numbers and puts `No, exit` under the cursor
/// (#550) — the same capture `pending.rs` reads.
const TRUST_PROMPT_CURSOR: &str = include_str!("../fixtures/dialogs/claude-trust.txt");

const TRUST_PROMPT_LOWERCASE: &str = include_str!("../fixtures/dialogs/claude-trust-lowercase.txt");

/// Every shape Claude has asked for trust in, each a dialog the operator's phone is offered.
const TRUST_PROMPTS: [(&str, &str, &str); 3] = [
    ("2.1.237", TRUST_PROMPT, SAFETY_CHECK),
    ("2.1.282", TRUST_PROMPT_CURSOR, SAFETY_CHECK),
    ("2.1.354", TRUST_PROMPT_LOWERCASE, "Trust this folder?"),
];

const SAFETY_CHECK: &str = "Quick safety check: Is this a project you created or one you trust?";

/// A `claude` already sitting at the trust prompt: it draws the capture and never draws anything
/// else, which is the state a boot hold has no answer for — the harness is reading its keys, it is
/// just not reading a composer.
async fn until_booted_at_trust_prompt(
    h: &Harness,
    dir: &Path,
    pane: &str,
    prompt: &str,
) -> (PathBuf, PathBuf) {
    let (bin, _ready, log) = fake_claude(dir);
    let screen = dir.join("trust.txt");
    std::fs::write(&screen, prompt).expect("the trust prompt");
    let local = pane.split_once('/').unwrap().1;
    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "FAKE_CLAUDE_SCREEN={} FAKE_CLAUDE_READY={} FAKE_CLAUDE_LOG={} {} \n",
                    screen.display(),
                    dir.join("never").display(),
                    log.display(),
                    bin.display()
                ),
            }),
        )
        .await;
    until_booting(h, pane).await;
    (bin, log)
}

/// `seconds` is a measurement rather than a tolerance: the hold this test rules out is eight full
/// seconds, and the same keystroke on a pane whose dialog the node cannot see costs ~20 ms.
async fn keystroke_arrives_within(
    socket: &mut Socket,
    pane: &str,
    text: &str,
    log: &Path,
    seconds: u64,
) -> Duration {
    let before = std::fs::read_to_string(log).unwrap_or_default();
    let at = tokio::time::Instant::now();
    send(socket, json!({ "t": "input", "pane": pane, "text": text })).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < deadline {
        if std::fs::read_to_string(log).unwrap_or_default().len() > before.len() {
            return at.elapsed();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let got = std::fs::read_to_string(log).unwrap_or_default();
    panic!("the keystroke never reached the pane inside {seconds}s; it holds {got:?}");
}

/// **A dialog is a harness reading its keys.** The boot hold (#535) waits for a composer because a
/// reply written before one is drawn does not submit. A pane sitting at a dialog is the opposite
/// case, and the node knows it is: `pending` publishes the question and its options, read off the
/// very screen the hold is polling. Holding the answer to that question for the whole ceiling is
/// what an operator reports as a keyboard that dies the moment Claude asks anything — and it is
/// once per client socket, so a tab return or a second phone re-arms it while the dialog is up.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_into_a_dialog_the_node_has_already_read_is_not_held() {
    for (version, prompt, question) in TRUST_PROMPTS {
        let dir = tempfile::tempdir().expect("a directory for the fake claude");
        std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
        let h = harness!("dialogkey", |c| {
            c.journals.home = dir.path().join("journals").display().to_string();
        });
        let pane = h.pane_id();
        let (_bin, log) = until_booted_at_trust_prompt(&h, dir.path(), &pane, prompt).await;

        let token = h.token(Role::Full).await;
        let mut socket = h.connect(&token).await;
        until(&mut socket, "hello", 10).await;
        until(&mut socket, "herd", 10).await;
        send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
        until(&mut socket, "grid.reset", 10).await;

        // The node has published the question, so the hold's own predicate is in evidence on the
        // wire before anything is typed: there is a dialog, and the client is offering to answer it.
        let pending = until(&mut socket, "pending", 20).await;
        assert_eq!(
            pending["question"].as_str().unwrap_or(""),
            question,
            "{version}: {pending}"
        );

        let took = keystroke_arrives_within(&mut socket, &pane, "1\r", &log, 3).await;
        assert!(
            took < Duration::from_secs(3),
            "{version}: a keystroke into an open dialog was held for {took:?}"
        );
    }
}

/// The operator: typed in a Claude pane, switched to Conversation, and was shown *"some kind of
/// question select answer box"* instead of the line they had typed. Esc twice on an empty box is
/// Claude's Rewind menu, and Claude's marker calls it `waiting` (#563), so the pane is blocked
/// and its screen is read for a question — which offered the operator's own sent messages as
/// answers, and an answer as the arrows and Enter that rewind the conversation to before one.
/// Every door onto the same read: the socket's card, the press, and the warm resume a push opens.
#[tokio::test(flavor = "multi_thread")]
async fn claudes_rewind_menu_is_never_offered_as_a_question_to_answer() {
    let dir = tempfile::tempdir().expect("a directory for the fake claude");
    std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
    let h = harness!("rewind", |c| {
        c.journals.home = dir.path().join("journals").display().to_string();
    });
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    let rewind = include_str!("../fixtures/dialogs/claude-rewind.txt");
    let (_bin, log) = until_booted_at_trust_prompt(&h, dir.path(), &pane, rewind).await;
    assert!(
        drawn_on_herdr(&h._session, &local, "(current)", 60).await,
        "the menu never reached the screen"
    );
    report(&h._session, &local, "blocked").await;
    until_herd(&h, &pane, "blocked").await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 10).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(&mut socket, Duration::from_millis(500)).await else {
            continue;
        };
        assert!(
            message["t"] != "pending" || message["question"].is_null(),
            "the Rewind menu was offered as a question: {message}"
        );
    }

    let (_, warm) = get(&format!("{}/api/warm?pane={pane}", h.origin), Some(&token)).await;
    assert!(warm["pending"].is_null(), "the warm resume offered it: {warm}");

    // A screen with no dialog on it still takes the bare digit Claude has always been sent; what
    // must not reach it is a move and an Enter, which is a rewind.
    send(&mut socket, json!({ "t": "answer", "pane": pane, "key": "2" })).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let pressed = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !pressed.contains(['\r', '\u{1b}']),
        "an answer moved and committed the Rewind menu: {pressed:?}"
    );
}

/// The same dialog with nobody streaming its grid — the phone answering from the conversation view,
/// the view the notification opens. There is no local screen to poll here, so the hold has to ask
/// herdr rather than assume that a pane with no viewer is a pane with no composer.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_into_a_dialog_reaches_a_pane_nobody_is_streaming() {
    for (version, prompt, _) in TRUST_PROMPTS {
        let dir = tempfile::tempdir().expect("a directory for the fake claude");
        std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
        let h = harness!("dialogunwatched", |c| {
            c.journals.home = dir.path().join("journals").display().to_string();
        });
        let pane = h.pane_id();
        let (_bin, log) = until_booted_at_trust_prompt(&h, dir.path(), &pane, prompt).await;

        let token = h.token(Role::Full).await;
        let mut socket = h.connect(&token).await;
        until(&mut socket, "hello", 10).await;
        until(&mut socket, "herd", 10).await;
        // Deliberately no `watch`: this is the socket that never asked for a grid.
        let took = keystroke_arrives_within(&mut socket, &pane, "1\r", &log, 3).await;
        assert!(
            took < Duration::from_secs(3),
            "{version}: a keystroke into an open dialog on an unwatched pane was held for {took:?}"
        );
    }
}

/// **An answer is the keys that answer the dialog on the screen**, and Claude now asks in both
/// shapes: the numbered one takes the digit, and the 2.1.282 trust prompt ignores a digit and takes
/// `↓` then Enter (#550). The digit alone would leave the operator's phone pressing an answer that
/// never lands, on a dialog whose default is `No, exit`.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_claude_is_the_keys_its_dialog_takes() {
    for (version, prompt, keys) in [
        ("2.1.237", TRUST_PROMPT, "2"),
        ("2.1.282", TRUST_PROMPT_CURSOR, "\u{1b}[B\r"),
        ("2.1.354", TRUST_PROMPT_LOWERCASE, "\u{1b}[B\r"),
    ] {
        let dir = tempfile::tempdir().expect("a directory for the fake claude");
        std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
        let h = harness!("dialoganswer", |c| {
            c.journals.home = dir.path().join("journals").display().to_string();
        });
        let pane = h.pane_id();
        let (_bin, log) = until_booted_at_trust_prompt(&h, dir.path(), &pane, prompt).await;

        let token = h.token(Role::Full).await;
        let mut socket = h.connect(&token).await;
        until(&mut socket, "hello", 10).await;
        until(&mut socket, "herd", 10).await;
        send(&mut socket, json!({ "t": "answer", "pane": pane, "key": "2" })).await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut got = String::new();
        while tokio::time::Instant::now() < deadline {
            got = std::fs::read_to_string(&log).unwrap_or_default();
            if got.len() >= keys.len() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(got, keys, "{version}: the answer typed the wrong keys");
    }
}

/// **The hold is for a reply, not for typing.** #535 measured a reply sent before Claude's
/// composer is drawn failing to submit, and the conversation view is where a reply is sent blind.
/// A keystroke into the terminal is typed at a screen the operator is looking at, and holding it
/// for the ceiling is what they report as a keyboard that dies whenever the node misreads a screen
/// — #549 and #550 were each one such screen. So a client marks what it typed at the grid, and the
/// node holds only what is not marked, which is also everything an installed client sends.
///
/// Marked input still queues *behind* a hold already standing, or it would overtake the reply the
/// hold is carrying and land in the middle of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_typed_at_the_grid_is_never_held_and_a_reply_still_is() {
    let dir = tempfile::tempdir().expect("a directory for the fake claude");
    let (bin, _ready, log) = fake_claude(dir.path());
    std::fs::create_dir_all(dir.path().join("journals").join(".claude")).expect("the journal root");
    let h = harness!("bootrawtyped", |c| {
        c.journals.home = dir.path().join("journals").display().to_string();
    });
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "FAKE_CLAUDE_READY={} FAKE_CLAUDE_LOG={} {} \n",
                    dir.path().join("never").display(),
                    log.display(),
                    bin.display()
                ),
            }),
        )
        .await;
    until_booting(&h, &pane).await;

    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    until(&mut socket, "herd", 10).await;
    send(&mut socket, json!({ "t": "watch", "pane": pane })).await;
    until(&mut socket, "grid.reset", 10).await;

    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "typed\n", "typed": true }),
    )
    .await;
    until_file_contains(&log, "typed", 3).await;

    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "reply\n" }),
    )
    .await;
    send(
        &mut socket,
        json!({ "t": "input", "pane": pane, "text": "after\n", "typed": true }),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let held = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !held.contains("reply") && !held.contains("after"),
        "a reply into a harness that never drew its composer went straight through, or a \
         keystroke overtook it: {held:?}"
    );

    until_file_contains(&log, "after", 12).await;
    let got = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(
        got.lines().map(str::trim).collect::<Vec<_>>(),
        ["typed", "reply", "after"],
        "the hold released out of order"
    );
}

/// Draws a Claude 2.1.285 composer the way it was captured (#558, #564): rules above and
/// below, `❯` + U+00A0, continuation rows indented two, and the caret where it is put.
async fn draw_claude_box(session: &Session, local: &str, rows: &[&str], caret: (usize, usize)) {
    let rule = "─".repeat(40);
    let body = rows
        .iter()
        .enumerate()
        .map(|(at, row)| match at {
            0 => format!("❯\\302\\240{row}"),
            _ => format!("  {row}"),
        })
        .collect::<Vec<_>>()
        .join("\\r\\n");
    session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "printf '\\033[2J\\033[1;1H{rule}\\r\\n{body}\\r\\n{rule}\\033[{};{}H'; read -r _\n",
                    caret.0 + 2,
                    caret.1 + 1
                ),
            }),
        )
        .await;
}

/// **One input, not two.** The reply box takes up what the desk typed as it is typed, so the line
/// has to arrive whole: a word Claude wrapped comes back with its space, a line the operator broke
/// comes back broken (#564), and the caret comes with it. It is owed before anything has
/// been written to a transcript — a fresh session's first message is typed into a box the
/// conversation has no turns for yet — and it says which keys edit the box, which is what lets a
/// client type into it at all. A box showing Claude's own faint hint is an empty box that can be
/// typed into; a real line with the caret moved to its front is a line.
#[tokio::test(flavor = "multi_thread")]
async fn claudes_box_reaches_the_reply_box_whole_with_its_caret_and_its_keys() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude/projects/-tmp")).unwrap();
    let home_path = home.path().display().to_string();
    let h = harness!("mirror", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    become_harness(&h._session, &local, home.path(), "claude").await;
    herdr_has_scraped(&h._session, &local).await;
    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    let reset = until_pane(&mut socket, "grid.reset", &pane, 15).await;
    let cols = reset["cols"].as_u64().expect("the grid's width") as usize;

    let filled = "a".repeat(cols - 6);
    draw_claude_box(&h._session, &local, &[&filled, "branch", "now"], (2, 5)).await;
    let composer = until_composer(&mut socket, &pane, |c| c["text"].is_string()).await;
    let want = format!("{filled} branch\nnow");
    assert_eq!(composer["text"], want.as_str(), "{composer}");
    assert_eq!(composer["caret"], want.chars().count(), "{composer}");
    assert_eq!(
        composer["keys"],
        json!({ "back": "\u{7f}", "left": "\u{1b}[D", "right": "\u{1b}[C", "newline": "\n", "images": true, "paced": true }),
        "{composer}"
    );

    h._session
        .call("pane.send_text", json!({ "pane_id": local, "text": "\n" }))
        .await;
    draw_claude_box(
        &h._session,
        &local,
        &["\\033[2mTry \\\"fix lint errors\\\"\\033[0m"],
        (0, 2),
    )
    .await;
    let empty = until_composer(&mut socket, &pane, |c| {
        c["text"].is_null() && c["keys"].is_object()
    })
    .await;
    assert_eq!(empty["caret"], 0, "{empty}");

    h._session
        .call("pane.send_text", json!({ "pane_id": local, "text": "\n" }))
        .await;
    draw_claude_box(&h._session, &local, &["push the branch"], (0, 2)).await;
    let fronted = until_composer(&mut socket, &pane, |c| c["text"].is_string()).await;
    assert_eq!(fronted["text"], "push the branch", "{fronted}");
    assert_eq!(fronted["caret"], 0, "{fronted}");

    h._session
        .call("pane.send_text", json!({ "pane_id": local, "text": "\n" }))
        .await;
    draw_claude_box(&h._session, &local, &["push "], (0, 7)).await;
    let spaced = until_composer(&mut socket, &pane, |c| c["caret"] == 5).await;
    assert_eq!(
        spaced["text"], "push ",
        "a space typed before the caret is typed: {spaced}"
    );
}

async fn until_composer(socket: &mut Socket, pane: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        let Some(message) = recv(socket, Duration::from_millis(500)).await else {
            continue;
        };
        if message["t"] == "convo.composer" && message["pane"] == pane {
            if wanted(&message) {
                return message;
            }
            seen.push(message);
        }
    }
    panic!("no convo.composer of the shape wanted arrived; saw {seen:?}");
}

/// The operator, in split view: *"the half typed thing doesn't seem to really work at the moment -
/// it used to but i haven't seen it work for a while"*. A real node, a real herdr, a pane that is
/// `claude` by its process, drawing Claude 2.1.285's composer exactly as it was captured with a
/// line half-typed into it and the caret at the end of the words.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_half_typed_into_claudes_own_box_reaches_the_conversation() {
    claudes_box_reaches_the_conversation(
        &["\\302\\240push the branch when"],
        (2, 23),
        "push the branch when",
    )
    .await;
}

/// The operator: *"i pasted a message and sent now my conversation log has the message i sent as
/// "you" and another copy as "sending""*. Claude 2.1.311 draws a blank line in its box as an empty
/// row (#622), and a read that stopped there lost the caret under it: the box went out as gone, the
/// reply box lost step with the pane, and the record came back holding the message twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_of_two_paragraphs_in_claudes_own_box_reaches_the_conversation() {
    claudes_box_reaches_the_conversation(
        &["\\302\\240push the branch when", "", "  then tag it"],
        (4, 14),
        "push the branch when\n\nthen tag it",
    )
    .await;
}

async fn claudes_box_reaches_the_conversation(rows: &[&str], caret: (u16, u16), text: &str) {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join(".claude/projects/-tmp");
    std::fs::create_dir_all(&project).unwrap();
    let home_path = home.path().display().to_string();
    let h = harness!("desk", |c: &mut Config| c.journals.home = home_path);
    let token = h.token(Role::Full).await;
    let mut socket = h.connect(&token).await;
    until(&mut socket, "hello", 10).await;
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();

    become_harness(&h._session, &local, home.path(), "claude").await;
    herdr_has_scraped(&h._session, &local).await;
    h._session
        .call(
            "pane.report_agent",
            json!({ "pane_id": local, "agent": "claude", "source": "kampr-test", "state": "idle" }),
        )
        .await;
    let (body, _) = claude_transcript("/tmp", 2);
    std::fs::write(project.join("9f1c0b2e-0000-4000-8000-000000000044.jsonl"), body).unwrap();

    send(
        &mut socket,
        json!({ "t": "watch", "pane": pane, "conversation": true }),
    )
    .await;
    until_pane(&mut socket, "convo", &pane, 25).await;

    let rule = "─".repeat(60);
    let boxed = rows.join("\\r\\n");
    let (row, col) = caret;
    h._session
        .call(
            "pane.send_text",
            json!({
                "pane_id": local,
                "text": format!(
                    "printf '\\033[2J\\033[1;1H{rule}\\r\\n❯{boxed}\\r\\n{rule}\\r\\n  \
                     ⏵⏵ auto mode on (shift+tab to cycle)\\033[{row};{col}H'; read -r _\n"
                ),
            }),
        )
        .await;

    let composer = until_composer(&mut socket, &pane, |m| m["text"].is_string()).await;
    assert_eq!(composer["text"], text, "{composer}");
    assert_eq!(composer["clear"], "\u{3}", "{composer}");
}

/// A tab's tree reaches the wire as each pane's path through it (#616), and a divider dragged at
/// the desk moves it — the one geometry change herdr does announce.
#[tokio::test(flavor = "multi_thread")]
async fn each_pane_carries_its_place_in_its_tabs_split_tree() {
    let h = harness!("tiles");
    let pane = h.pane_id();
    let local = pane.split_once('/').unwrap().1.to_string();
    h._session
        .call(
            "pane.split",
            json!({ "target_pane_id": local, "direction": "right", "ratio": 0.6, "focus": false }),
        )
        .await;
    let paths = |root: u16| {
        let herd = h.node.herd();
        let tiles: Vec<_> = herd
            .panes
            .iter()
            .filter(|p| p.tab_id == herd.pane(&pane).and_then(|p| p.tab_id.clone()))
            .filter_map(|p| p.tile.clone())
            .collect();
        tiles.len() == 2
            && tiles.iter().all(|t| {
                Some(t.group.as_str()) == herd.pane(&pane).and_then(|p| p.tab_id.as_deref())
                    && t.path.len() == 1
                    && t.path[0].ratio == root
                    && t.path[0].split == kampr_core::tile::Split::Right
            })
            && tiles.iter().filter(|t| t.path[0].second).count() == 1
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !paths(600) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:#?}",
            h.node.herd().panes
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h._session
        .call(
            "pane.resize",
            json!({ "pane_id": local, "direction": "right", "amount": 0.1 }),
        )
        .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !paths(700) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:#?}",
            h.node.herd().panes
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
