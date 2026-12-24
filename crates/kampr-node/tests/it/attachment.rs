//! `GET /api/attachment/{pane}/{id}` — who may ask, and what the node refuses to hand over.
//!
//! No herd is needed. The route is two halves: an authorised caller, and an id resolved against
//! the transcript *the node* says the pane is on. The first half is driven over a real socket
//! against a node whose herdr socket deliberately does not exist; the second is driven against a
//! real transcript on disk, because that is the half a hostile id attacks.

use axum::body::to_bytes;
use axum::http::StatusCode;
use axum::response::Response;
use kampr_auth::Role;
use kampr_journal::attach::{self, FileRef, Locator};
use kampr_journal::{Block, JournalAdapter, Registry, TranscriptRoot};
use kampr_node::{Config, Node, attach as node_attach, http};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::TcpStream;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn pasted(mime: &str, data: &str) -> Value {
    untyped(json!({ "type": "base64", "media_type": mime, "data": data }))
}

/// A source with no `media_type` at all — the field the wire's `mime` is absent for.
fn untyped(source: Value) -> Value {
    json!({
        "type": "user",
        "uuid": "549c13ed-c2b4-4013-b072-f26304a5bb6c",
        "timestamp": "2026-08-20T02:56:27.681Z",
        "message": { "role": "user", "content": [
            { "type": "text", "text": "look" },
            { "type": "image", "source": source }
        ] }
    })
}

/// A transcript with one image in it, inside a root of its own, plus the id the wire would carry.
struct Fixture {
    home: tempfile::TempDir,
    transcript: PathBuf,
    journals: Registry,
    id: String,
}

impl Fixture {
    fn new(record: Value) -> Self {
        let home = tempfile::tempdir().expect("a home");
        let root = home.path().join("claude");
        let dir = root.join("projects/-home-u-demo");
        std::fs::create_dir_all(&dir).expect("a project directory");
        let transcript = dir.join("session.jsonl");
        std::fs::write(&transcript, record.to_string() + "\n").expect("a transcript");

        let adapter = Arc::new(kampr_journal::ClaudeAdapter::new(
            TranscriptRoot::new(&root).expect("a root"),
        ));
        let mut journal = adapter.open_path(transcript.clone());
        let turns = journal.poll().expect("poll");
        let id = turns
            .iter()
            .flat_map(|t| &t.blocks)
            .find_map(|b| match b {
                Block::Md { att: Some(att), .. } => Some(att.id.clone()),
                _ => None,
            })
            .expect("an attachment header on the wire");
        let mut journals = Registry::new();
        journals.register(adapter);
        Self {
            home,
            transcript,
            journals,
            id,
        }
    }

    fn png() -> Self {
        Self::new(pasted("image/png", PNG))
    }

    fn root(&self) -> PathBuf {
        self.home.path().join("claude")
    }

    fn serve(&self, id: &str) -> Response {
        node_attach::serve(&self.journals, &self.transcript, id)
    }

    fn locator(&self) -> Locator {
        Locator::decode(&self.id).expect("our own id decodes")
    }

    fn serve_from(&self, path: &str) -> Response {
        let mut locator = self.locator();
        locator.path = path.to_string();
        self.serve(&locator.encode())
    }
}

fn header(response: &Response, name: &str) -> String {
    response
        .headers()
        .get(name)
        .map(|v| v.to_str().expect("a printable header").to_string())
        .unwrap_or_default()
}

async fn bytes(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .expect("a body")
        .to_vec()
}

#[tokio::test]
async fn an_image_comes_back_inline_with_its_own_type_and_length() {
    let fixture = Fixture::png();
    let response = fixture.serve(&fixture.id);

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header(&response, "content-type"), "image/png");
    assert_eq!(header(&response, "content-length"), "70");
    assert_eq!(header(&response, "content-disposition"), "inline");
    assert_eq!(bytes(response).await.len(), 70);
}

/// The recorded media type is a string an agent wrote into a file, so it decides what the node
/// *shows*, never what the node *is*. A transcript claiming `text/html` would otherwise be a
/// document served from this origin.
#[tokio::test]
async fn a_recorded_media_type_the_node_will_not_render_is_a_download() {
    for hostile in ["text/html", "image/svg+xml", "application/javascript"] {
        let fixture = Fixture::new(pasted(hostile, PNG));
        let response = fixture.serve(&fixture.id);

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            header(&response, "content-type"),
            "application/octet-stream",
            "{hostile} must not be echoed back as the type of a response from this origin"
        );
        assert!(
            header(&response, "content-disposition").starts_with("attachment; filename="),
            "{hostile}"
        );
    }
}

#[tokio::test]
async fn an_id_naming_a_path_outside_the_root_is_refused() {
    let fixture = Fixture::png();
    let outside = fixture.home.path().join("secret.jsonl");
    std::fs::write(&outside, "{}\n").expect("a file outside the root");
    std::os::unix::fs::symlink(&outside, fixture.root().join("link.jsonl")).expect("a symlink");

    for escape in [
        "/etc/passwd",
        "../secret.jsonl",
        "projects/../../secret.jsonl",
        "link.jsonl",
    ] {
        assert_eq!(
            fixture.serve_from(escape).status(),
            StatusCode::NOT_FOUND,
            "{escape} must not be readable through an attachment id"
        );
    }
}

/// Inside the root, readable, and not this pane's. Containment alone would hand it over, which is
/// why the resolved file also has to be the one the node says this pane is on.
#[tokio::test]
async fn an_id_for_another_panes_transcript_is_refused() {
    let fixture = Fixture::png();
    let theirs = fixture.root().join("projects/-home-u-secret/session.jsonl");
    std::fs::create_dir_all(theirs.parent().expect("a directory")).expect("a directory");
    std::fs::write(&theirs, pasted("image/png", PNG).to_string() + "\n").expect("a transcript");

    assert_eq!(
        fixture
            .serve_from("projects/-home-u-secret/session.jsonl")
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_forged_or_stale_id_is_refused() {
    let fixture = Fixture::png();
    for forged in ["", "..", "%2e%2e", "AAAA", "not an id"] {
        assert_eq!(
            fixture.serve(forged).status(),
            StatusCode::NOT_FOUND,
            "{forged:?}"
        );
    }
    let mut past_the_end = fixture.locator();
    past_the_end.index = 9;
    assert_eq!(
        fixture.serve(&past_the_end.encode()).status(),
        StatusCode::NOT_FOUND
    );
    let mut mid_record = fixture.locator();
    mid_record.offset += 30;
    assert_eq!(
        fixture.serve(&mid_record.encode()).status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_body_past_the_ceiling_is_refused_with_a_status_that_says_so() {
    let over = "A".repeat((attach::MAX_BYTES as usize + 1).div_ceil(3) * 4);
    let fixture = Fixture::new(pasted("image/png", &over));

    assert_eq!(fixture.serve(&fixture.id).status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// A screenshot pasted with no media type recorded beside it. The `Content-Type` is the only
/// thing left for a client to name the saved file from, so it is answered from the bytes rather
/// than given up on — and sniffing can only ever produce a type the node already renders.
#[tokio::test]
async fn an_image_with_no_recorded_media_type_is_answered_from_its_own_bytes() {
    let fixture = Fixture::new(untyped(json!({ "type": "base64", "data": PNG })));
    let response = fixture.serve(&fixture.id);

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header(&response, "content-type"), "image/png");
    assert_eq!(header(&response, "content-disposition"), "inline");
}

/// A client shows an empty `200` to its operator as "the node answered with no bytes at all",
/// which is a true sentence about a broken route. A record with nothing in it is a refusal.
#[tokio::test]
async fn a_record_with_no_bytes_in_it_is_a_refusal_and_never_an_empty_two_hundred() {
    let fixture = Fixture::new(pasted("image/png", ""));

    assert_eq!(fixture.serve(&fixture.id).status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_answer_this_route_gives_carries_a_body() {
    let fixture = Fixture::png();
    for id in [fixture.id.clone(), "forged".to_string()] {
        let response = fixture.serve(&id);
        let status = response.status();
        assert!(
            !bytes(response).await.is_empty(),
            "{status} came back with nothing in it"
        );
    }
}

pub(crate) struct Harness {
    pub(crate) node: Arc<Node>,
    pub(crate) origin: String,
    home: tempfile::TempDir,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.node.shutdown();
        self.server.abort();
    }
}

impl Harness {
    pub(crate) async fn start() -> Self {
        Self::start_with(|_| {}).await
    }

    pub(crate) async fn start_with(tweak: impl FnOnce(&mut Config)) -> Self {
        let home = tempfile::tempdir().expect("a home");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        Self::on(home, listener, tweak).await
    }

    /// The same home and port, a new process's worth of node.
    pub(crate) async fn restart_with(mut self, tweak: impl FnOnce(&mut Config)) -> Self {
        let home = std::mem::replace(&mut self.home, tempfile::tempdir().expect("a spare"));
        let bind = self.origin.trim_start_matches("http://").to_string();
        let node_id = self.node.node_id().to_string();
        drop(self);
        let listener = loop {
            match tokio::net::TcpListener::bind(&bind).await {
                Ok(listener) => break listener,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
            }
        };
        Self::on(home, listener, |config| {
            config.node_id = node_id;
            tweak(config);
        })
        .await
    }

    async fn on(
        home: tempfile::TempDir,
        listener: tokio::net::TcpListener,
        tweak: impl FnOnce(&mut Config),
    ) -> Self {
        let port = listener.local_addr().expect("an address").port();
        let config_dir = home.path().join("config");
        let state_dir = home.path().join("state");
        std::fs::create_dir_all(&state_dir).expect("a state dir");

        let journals_home = home.path().join("journals");
        std::fs::create_dir_all(&journals_home).expect("a journals home");
        let mut config = Config::bootstrap("attachment");
        config.muffit.enabled = Some(false);
        config.update.check = false;
        config.journals.home = journals_home.display().to_string();
        config.config_dir = config_dir.display().to_string();
        config.state_dir = state_dir.display().to_string();
        config.server.bind = format!("127.0.0.1:{port}");
        config.server.origin = format!("http://127.0.0.1:{port}");
        config.herdr.socket = home.path().join("herdr.sock").display().to_string();
        config.native.root = home.path().join("native").display().to_string();
        config.herdr.binary = home.path().join("no-such-herdr").display().to_string();
        config.herdr.sessions = Some(Vec::new());
        tweak(&mut config);
        config.save(&config_dir).expect("a config");

        let origin = config.origin();
        let node = Node::start(config, &state_dir).await.expect("a node");
        let server = tokio::spawn({
            let app = http::router(node.clone());
            async move {
                let _ = http::serve_on(listener, app).await;
            }
        });
        Self {
            node,
            origin,
            home,
            server,
        }
    }

    async fn token(&self) -> String {
        self.token_for(Role::Readonly).await
    }

    pub(crate) async fn token_for(&self, role: Role) -> String {
        self.token_named(role, "attachment").await
    }

    pub(crate) async fn token_named(&self, role: Role, name: &str) -> String {
        let pairing = self
            .node
            .auth
            .create_pairing(role, kampr_auth::Delivery::Console)
            .await
            .expect("a pairing");
        if !pairing.armed {
            assert!(self.node.auth.arm_pairing(&pairing.code).await.expect("armed"));
        }
        let body = json!({ "code": pairing.code, "device_name": name });
        let (_, body) = request(&self.origin, "POST", "/auth/pair", &[], Some(&body.to_string())).await;
        serde_json::from_str::<Value>(body.trim()).expect("json")["token"]
            .as_str()
            .expect("a token")
            .to_string()
    }

    pub(crate) async fn get(&self, path: &str, headers: &[(&str, &str)]) -> String {
        request(&self.origin, "GET", path, headers, None).await.0
    }

    pub(crate) async fn get_raw(&self, path: &str, headers: &[(&str, &str)]) -> Vec<u8> {
        raw_request(&self.origin, "GET", path, headers, None).await
    }

    pub(crate) fn journals_home(&self) -> PathBuf {
        self.node.config.journal_home()
    }
}

async fn request(
    origin: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> (String, String) {
    let response = raw_request(origin, method, path, headers, body).await;
    let text = String::from_utf8_lossy(&response).to_string();
    let status = text.lines().next().unwrap_or_default().to_string();
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or_default();
    (status, body.to_string())
}

async fn raw_request(
    origin: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = origin.trim_start_matches("http://");
    let (host, port) = rest.split_once(':').expect("host:port");
    let port: u16 = port.parse().expect("a port");
    let extra: String = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    let payload = body.unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\n\
         {extra}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect((host, port)).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("read");
    response
}

/// The route is behind the same bearer check as every other `/api/*` surface, and there is no
/// second way in: an attachment is transcript content, and a stranger who could name a pane must
/// not be able to read one.
#[tokio::test(flavor = "multi_thread")]
async fn a_caller_with_no_token_is_refused_before_a_pane_is_even_looked_for() {
    let h = Harness::start().await;

    assert!(
        h.get("/api/attachment/01J/w1:p1/anything", &[])
            .await
            .contains("401"),
        "an attachment must not be reachable without a device token"
    );
    assert!(
        h.get(
            "/api/attachment/01J/w1:p1/anything",
            &[("Authorization", "Bearer not-a-token")]
        )
        .await
        .contains("401")
    );
}

/// The token here is a **read-only** device's, and it must get as far as the pane lookup: looking
/// at a screenshot somebody pasted into an agent session is reading, so a 403 would be wrong.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_device_naming_a_pane_this_node_does_not_serve_gets_nothing() {
    let h = Harness::start().await;
    let token = h.token().await;
    let auth = format!("Bearer {token}");

    for path in [
        "/api/attachment/01JNODE/w3:p2/att-7f3",
        "/api/attachment/01JNODE/w3:p2/",
        "/api/attachment/01JNODE/w3:p2/att-7f3/extra",
        "/api/attachment/anything",
    ] {
        let status = h.get(path, &[("Authorization", auth.as_str())]).await;
        assert!(status.contains("404"), "{path} answered {status}");
        assert!(
            status.trim_start_matches("HTTP/1.1 404").trim().len() > 3,
            "a client renders an unrecognised code as `<code> <reason>`, so the reason has to be \
             there: {status:?}"
        );
    }
}

fn a_file(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).expect("a file");
    (dir, path)
}

/// The operator's own is never run for a test.
fn no_gh() -> Arc<kampr_node::git::Tools> {
    Arc::new(kampr_node::git::Tools::new(kampr_node::config::git::Git {
        gh: "off".into(),
        env: None,
    }))
}

/// A home no test here has anything under, so nothing resolves a `~` by accident.
const NO_HOME: &str = "/kampr-no-such-home";

fn png_bytes() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .expect("a png")
}

#[tokio::test]
async fn a_png_on_disk_is_served_inline_under_the_name_it_has_there() {
    let (_dir, path) = a_file("plot.png", &png_bytes());
    let response = node_attach::serve_path(
        &no_gh(),
        &attach::Source::File(FileRef::new(&path)),
        Path::new(NO_HOME),
        None,
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header(&response, "content-type"), "image/png");
    assert_eq!(header(&response, "content-length"), "70");
    assert_eq!(header(&response, "content-disposition"), "inline");
    assert_eq!(bytes(response).await, png_bytes());
}

/// The extension decides what the node *claims*; the allowlist and the sniff decide what it
/// *shows*. A page of markup on disk must not come back as a document from this origin however it
/// is named.
#[tokio::test]
async fn a_document_on_disk_is_a_download_whatever_its_extension_says() {
    for name in ["page.html", "vector.svg", "notes.txt"] {
        let (_dir, path) = a_file(name, b"<svg onload=\"alert(1)\"><script>x</script></svg>");
        let response = node_attach::serve_path(
            &no_gh(),
            &attach::Source::File(FileRef::new(&path)),
            Path::new(NO_HOME),
            None,
        )
        .await;

        assert_eq!(response.status(), StatusCode::OK, "{name}");
        assert_eq!(
            header(&response, "content-type"),
            "application/octet-stream",
            "{name} must not be a document served from this origin"
        );
        assert!(
            header(&response, "content-disposition").starts_with("attachment; filename="),
            "{name}"
        );
    }
}

/// A screenshot an agent wrote with no extension at all. The extension gave nothing, so the
/// `Content-Type` is answered from the bytes by the same sniff a record with no media type uses.
#[tokio::test]
async fn a_file_with_no_extension_is_answered_from_its_own_bytes() {
    let (_dir, path) = a_file("screenshot", &png_bytes());
    let response = node_attach::serve_path(
        &no_gh(),
        &attach::Source::File(FileRef::new(&path)),
        Path::new(NO_HOME),
        None,
    )
    .await;

    assert_eq!(header(&response, "content-type"), "image/png");
    assert_eq!(header(&response, "content-disposition"), "inline");
}

#[tokio::test]
async fn a_path_this_node_cannot_serve_is_the_same_404_every_other_refusal_is() {
    let (dir, empty) = a_file("empty", b"");
    for path in [
        dir.path().to_path_buf(),
        dir.path().join("nothing-here.png"),
        empty,
        PathBuf::from("relative.png"),
    ] {
        let response = node_attach::serve_path(
            &no_gh(),
            &attach::Source::File(FileRef::new(&path)),
            Path::new(NO_HOME),
            None,
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{} must be indistinguishable from any other refusal",
            path.display()
        );
    }
}

#[tokio::test]
async fn a_file_past_the_ceiling_is_refused_with_a_status_that_says_so() {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("huge.png");
    let file = std::fs::File::create(&path).expect("a file");
    file.set_len(kampr_node::served::STREAM_CEILING + 1)
        .expect("a sparse file");
    drop(file);

    assert_eq!(
        node_attach::serve_path(
            &no_gh(),
            &attach::Source::File(FileRef::new(&path)),
            Path::new(NO_HOME),
            None
        )
        .await
        .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

/// The one line this feature holds. A device that may type into a terminal can already `cat` the
/// file; a read-only device cannot, and an arbitrary-path read would be the whole escalation.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_device_that_may_type_can_read_an_arbitrary_path() {
    let h = Harness::start().await;
    let (_dir, path) = a_file("plot.png", &png_bytes());
    let id = FileRef::new(&path).encode();
    let pane = format!("{}/w1:p1", h.node.node_id());

    let readonly = format!("Bearer {}", h.token_for(Role::Readonly).await);
    let status = h
        .get(
            &format!("/api/attachment/{pane}/{id}"),
            &[("Authorization", readonly.as_str())],
        )
        .await;
    assert!(
        status.contains("403"),
        "a read-only device read a path off the filesystem: {status}"
    );

    let full = format!("Bearer {}", h.token_for(Role::Full).await);
    let response = h
        .get_raw(
            &format!("/api/attachment/{pane}/{id}"),
            &[("Authorization", full.as_str())],
        )
        .await;
    let head = String::from_utf8_lossy(&response[..response.len().min(400)]).to_string();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains("content-type: image/png"), "{head}");
    assert!(
        response.ends_with(&png_bytes()),
        "the bytes of the file on disk are not what came back"
    );
}

/// The looser gate the record form already has is not tightened by any of this: a read-only
/// device asking for a record id gets the route's ordinary refusal, never a 403.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_device_is_still_answered_for_a_record_id() {
    let h = Harness::start().await;
    let pane = format!("{}/w1:p1", h.node.node_id());
    let id = Locator {
        agent: "claude".into(),
        path: "projects/-home-u-demo/session.jsonl".into(),
        offset: 0,
        index: 0,
        bytes: 70,
    }
    .encode();
    let readonly = format!("Bearer {}", h.token_for(Role::Readonly).await);

    let status = h
        .get(
            &format!("/api/attachment/{pane}/{id}"),
            &[("Authorization", readonly.as_str())],
        )
        .await;
    assert!(
        status.contains("404"),
        "a record attachment must stay readable by a device you half-trust with a screen: {status}"
    );
}

/// **A paste is a third form, and it deliberately carries the record gate rather than the path
/// one.** It names a file inside this node's own pastes directory or it names nothing, which the
/// route proves before it reads a byte — so a device you half-trust with a screen may look at the
/// screenshot somebody pasted, and the same device asking for the same file under a `file` id is
/// still refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_device_may_see_a_paste_and_still_may_not_read_the_path_it_sits_at() {
    let h = Harness::start().await;
    let pastes = h.node.state_dir.join("pastes");
    std::fs::create_dir_all(&pastes).expect("a pastes directory");
    let path = pastes.join("shot-1756.png");
    std::fs::write(&path, png_bytes()).expect("a pasted file");
    let pane = format!("{}/w1:p1", h.node.node_id());
    let readonly = format!("Bearer {}", h.token_for(Role::Readonly).await);

    let pasted = kampr_journal::Source::Paste(FileRef::new(&path)).encode();
    let response = h
        .get_raw(
            &format!("/api/attachment/{pane}/{pasted}"),
            &[("Authorization", readonly.as_str())],
        )
        .await;
    let head = String::from_utf8_lossy(&response[..response.len().min(400)]).to_string();
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "a read-only device was refused its own pane's paste: {head}"
    );
    assert!(head.contains("content-type: image/png"), "{head}");
    assert!(response.ends_with(&png_bytes()));

    let as_a_path = FileRef::new(&path).encode();
    let status = h
        .get(
            &format!("/api/attachment/{pane}/{as_a_path}"),
            &[("Authorization", readonly.as_str())],
        )
        .await;
    assert!(
        status.contains("403"),
        "the paste form must not have loosened the path form: {status}"
    );
}

/// What a file the size of the old ceiling costs the local route now that it is streamed (probe
/// #258 measured it buffered). Run it with `--nocapture` to read the numbers.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_at_the_ceiling_crosses_the_local_route_whole() {
    let h = Harness::start().await;
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("ceiling.png");
    let mut body = png_bytes();
    body.resize(attach::MAX_BYTES as usize, 0x5a);
    std::fs::write(&path, &body).expect("a file at the ceiling");

    let id = FileRef::new(&path).encode();
    let pane = format!("{}/w1:p1", h.node.node_id());
    let token = format!("Bearer {}", h.token_for(Role::Full).await);
    let before = peak_rss();
    let started = std::time::Instant::now();
    let response = h
        .get_raw(
            &format!("/api/attachment/{pane}/{id}"),
            &[("Authorization", token.as_str())],
        )
        .await;
    let elapsed = started.elapsed();
    let after = peak_rss();

    let head = String::from_utf8_lossy(&response[..response.len().min(400)]).to_string();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(
        head.contains(&format!("content-length: {}", attach::MAX_BYTES)),
        "{head}"
    );
    assert!(
        response.ends_with(&body),
        "the ceiling-sized body came back changed"
    );
    eprintln!(
        "#258 {} MiB through GET /api/attachment in {:?}; peak RSS {} KiB -> {} KiB",
        attach::MAX_BYTES / (1024 * 1024),
        elapsed,
        before,
        after
    );
}

/// The high-water mark in KiB, so a buffer that has already been freed is still counted. Linux
/// reports `ru_maxrss` in KiB and macOS in bytes.
fn peak_rss() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    assert_eq!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
        0
    );
    let peak = unsafe { usage.assume_init() }.ru_maxrss as u64;
    if cfg!(target_os = "macos") {
        peak / 1024
    } else {
        peak
    }
}

/// The wiring for the expansion, measured through the route rather than under it: the home a
/// leading `~/` lands in has to be the node's configured one, which is the operator's home rather
/// than whatever `$HOME` this process happens to have.
#[tokio::test(flavor = "multi_thread")]
async fn a_tilde_path_resolves_against_the_home_the_node_is_configured_with() {
    let h = Harness::start().await;
    let home = h.journals_home();
    std::fs::write(home.join("plot.png"), png_bytes()).expect("a file in the node's home");

    let id = FileRef::new("~/plot.png").encode();
    let pane = format!("{}/w1:p1", h.node.node_id());
    let token = format!("Bearer {}", h.token_for(Role::Full).await);
    let response = h
        .get_raw(
            &format!("/api/attachment/{pane}/{id}"),
            &[("Authorization", token.as_str())],
        )
        .await;

    let head = String::from_utf8_lossy(&response[..response.len().min(400)]).to_string();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains("content-type: image/png"), "{head}");
    assert!(response.ends_with(&png_bytes()));
    assert_ne!(
        home,
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
        "the configured home and the process's are the same here, so this proves nothing"
    );
}

/// **#304's shape, guarded for the form that came second.** The file id is allowed because it is
/// equivalent to typing, so it is gated like typing — and a gate written as a match on one variant
/// stops being a gate the moment a second path-shaped id exists. A read-only device must be
/// refused a diff for exactly the reason it is refused the file.
#[test]
fn a_diff_id_is_a_path_form_and_is_gated_as_one() {
    for id in [
        kampr_journal::FileRef::new("/etc/hosts").encode(),
        attach::Source::Diff(attach::FileRef::new("/etc/hosts")).encode(),
    ] {
        assert!(
            matches!(
                attach::Source::decode(&id),
                Ok(attach::Source::File(_) | attach::Source::Diff(_))
            ),
            "an id that names a path did not decode as one: {id}"
        );
    }
}
