//! A file pasted at a pane on a peer, over a link slow enough that the file takes seconds to cross.

use crate::mesh_files::Herd;
use crate::native::Client;
use kampr_auth::Role;
use kampr_mesh::Outgoing;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite;

const SLOW: usize = 1024 * 1024;

/// A link that takes as long to write a frame as one of `bytes_per_second` would.
struct Throttled<O> {
    out: O,
    bytes_per_second: usize,
}

impl<O: Outgoing> Outgoing for Throttled<O> {
    async fn send(&mut self, text: String) -> bool {
        let micros = text.len() as u64 * 1_000_000 / self.bytes_per_second as u64;
        if micros > 1000 {
            tokio::time::sleep(Duration::from_micros(micros)).await;
        }
        self.out.send(text).await
    }

    async fn close(&mut self) {
        self.out.close().await;
    }
}

pub(crate) struct Fixture {
    pub(crate) client: Client,
    pub(crate) herd: Herd,
    _keepers: kampr_testkit::Keepers,
    _root: tempfile::TempDir,
}

impl Fixture {
    pub(crate) async fn start() -> Self {
        Self::start_with(Role::Full, SLOW, 60).await
    }

    pub(crate) async fn start_tweaked(tweak: impl FnOnce(&mut kampr_node::Config)) -> Self {
        Self::start_over(Role::Full, SLOW, 60, tweak).await
    }

    async fn start_with(role: Role, bytes_per_second: usize, idle_secs: u64) -> Self {
        Self::start_over(role, bytes_per_second, idle_secs, |_| {}).await
    }

    pub(crate) async fn start_over(
        role: Role,
        bytes_per_second: usize,
        idle_secs: u64,
        tweak: impl FnOnce(&mut kampr_node::Config),
    ) -> Self {
        let root = tempfile::Builder::new()
            .prefix("kp")
            .tempdir_in("/tmp")
            .expect("a root");
        let native = root.path().join("native");
        let keepers = kampr_testkit::Keepers::under(native.clone());
        let herd = Herd::start_over(
            role,
            |config| {
                config.limits.upload_idle_secs = idle_secs;
                config.docker.enabled = Some(false);
                config.fleet.path = "/usr/bin:/bin".into();
                config.native.root = native.display().to_string();
                config.native.worktrees = native.with_file_name("worktrees").display().to_string();
                config.native.keeper = kampr_testkit::keeper().display().to_string();
                config.native.launch = "detached".into();
                tweak(config);
            },
            |out| Throttled {
                out,
                bytes_per_second,
            },
        )
        .await;
        let client = connect(&herd, Role::Full).await;
        Self {
            client,
            herd,
            _keepers: keepers,
            _root: root,
        }
    }

    /// A pane on the peer that echoes what it is sent, watched by the client.
    pub(crate) async fn pane(&mut self) -> String {
        self.client
            .send(json!({
                "t": "manage", "op": "native.create", "node": self.herd.peer_id(),
                "args": ["sh", "-c", "stty -echo; echo READY; exec cat"],
            }))
            .await;
        let ack = self.client.reply("managed").await;
        assert_eq!(ack["ok"], true, "{ack}");
        let id = ack["id"].as_str().expect("an id").to_string();
        self.client.pane(&id, |_| true).await;
        self.client
            .send(json!({ "t": "watch", "pane": id, "scrollback": false }))
            .await;
        self.client.shows(&id, "READY").await;
        id
    }

    fn answered(&self) -> bool {
        self.client.others.iter().any(|v| v["t"] == "pasted")
    }

    /// What the peer wrote, as the base64 it was sent as.
    fn written(&self, answer: &Value) -> String {
        use base64::Engine;
        let path = answer["path"].as_str().unwrap_or_else(|| panic!("{answer}"));
        base64::engine::general_purpose::STANDARD.encode(std::fs::read(path).expect("the pasted file"))
    }

    /// How many lines the hub's audit log and the peer's have for `action`.
    fn audited(&self, action: &str) -> (usize, usize) {
        let lines = |node: &kampr_node::Node| {
            let log = std::fs::read_to_string(node.state_dir.join("audit.jsonl")).unwrap_or_default();
            let wanted = format!("\"action\":\"{action}\"");
            log.lines().filter(|line| line.contains(&wanted)).count()
        };
        (lines(&self.herd.c.h.node), lines(&self.herd.peer))
    }

    async fn types(&mut self, pane: &str, text: &str) {
        self.client
            .send(json!({ "t": "input", "pane": pane, "text": text, "typed": true }))
            .await;
    }
}

pub(crate) async fn connect(herd: &Herd, role: Role) -> Client {
    let token = herd.c.h.token_for(role).await;
    connect_at(herd, token, "/ws").await
}

pub(crate) async fn connect_at(herd: &Herd, token: String, path: &str) -> Client {
    let url = herd.c.h.origin.replacen("http", "ws", 1) + path;
    let mut request = tungstenite::client::IntoClientRequest::into_client_request(url).unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        format!("kampr.token.{token}").parse().unwrap(),
    );
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("a websocket");
    Client::over(socket, token)
}

fn b64(len: usize) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(crate::streaming::pattern(len))
}

/// A paste going up in chunks, sent only against the credit the node grants.
pub(crate) struct Upload {
    rid: u64,
    rest: String,
    credit: u64,
}

impl Upload {
    pub(crate) async fn open(client: &mut Client, rid: u64, pane: &str, body: &str, extra: Value) -> Self {
        let mut open =
            json!({ "t": "paste.open", "rid": rid, "pane": pane, "size": body.len(), "name": "big" });
        for (key, value) in extra.as_object().into_iter().flatten() {
            open[key] = value.clone();
        }
        client.send(open).await;
        Self {
            rid,
            rest: body.to_string(),
            credit: 0,
        }
    }

    /// One chunk, once there is credit for it.
    pub(crate) async fn chunk(&mut self, client: &mut Client) {
        while self.credit == 0 {
            let more = client
                .until("room for a chunk", |c| {
                    let at = c
                        .others
                        .iter()
                        .position(|v| v["t"] == "paste.more" && v["rid"] == self.rid)?;
                    Some(c.others.remove(at))
                })
                .await;
            self.credit += more["n"].as_u64().expect("a count");
        }
        self.credit -= 1;
        let at = self.rest.len().min(kampr_core::paste::CHUNK_CHARS);
        let after = self.rest.split_off(at);
        client
            .send(json!({ "t": "paste.chunk", "rid": self.rid, "b64": self.rest }))
            .await;
        self.rest = after;
    }

    pub(crate) async fn finish(mut self, client: &mut Client) {
        while !self.rest.is_empty() {
            self.chunk(client).await;
        }
    }
}

/// **Typing and the keepalive do not wait behind a file.** Both share the link with it, and one
/// frame of it held them for as long as the whole of it took to cross: 5.2 s at 1 MiB/s for 4 MiB,
/// and at 300 KB/s the hub dropped the peer over 8 MiB as one that had stopped answering.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_for_another_pane_crosses_while_a_paste_does() {
    for chunked in [false, true] {
        let mut f = Fixture::start().await;
        let (a, b) = (f.pane().await, f.pane().await);
        let body = b64(2 << 20);
        let quiet = json!({ "typed": false, "id": "c1" });
        let mut up = None;
        if chunked {
            let mut opened = Upload::open(&mut f.client, 7, &a, &body, quiet).await;
            for _ in 0..8 {
                opened.chunk(&mut f.client).await;
            }
            up = Some(opened);
        } else {
            f.client
                .send(json!({ "t": "paste", "pane": a, "b64": body, "name": "big", "typed": false, "id": "c1" }))
                .await;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let sent = Instant::now();
        f.types(&b, "KEYSTROKE\n").await;
        f.client.shows(&b, "KEYSTROKE").await;
        let waited = sent.elapsed();
        assert!(
            waited < Duration::from_secs(1),
            "chunked {chunked}: waited {waited:?}"
        );
        assert!(
            !f.answered(),
            "chunked {chunked}: the paste was over before the key was typed"
        );
        if let Some(up) = up {
            up.finish(&mut f.client).await;
        }
        let answer = f.client.reply("pasted").await;
        assert_eq!(answer["id"], "c1", "{answer}");
        assert_eq!(f.written(&answer), body, "chunked {chunked}");
        assert_eq!(f.audited("paste"), (1, 1), "chunked {chunked}");
    }
}

/// Even a link that takes a second and a half over the chunks it has been asked for has a key wait
/// behind only the one it is writing.
#[tokio::test(flavor = "multi_thread")]
async fn a_keystroke_goes_ahead_of_the_chunks_queued_for_the_link() {
    let mut f = Fixture::start_with(Role::Full, SLOW / 16, 60).await;
    let (a, b) = (f.pane().await, f.pane().await);
    f.client
        .send(json!({ "t": "paste", "pane": a, "b64": b64(512 << 10), "name": "big", "typed": false, "id": "c1" }))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let sent = Instant::now();
    f.types(&b, "KEYSTROKE\n").await;
    f.client.shows(&b, "KEYSTROKE").await;
    let waited = sent.elapsed();
    assert!(waited < Duration::from_millis(900), "the key waited {waited:?}");
}

/// What is typed after a typed paste lands after the path it types: overtaking it would leave the
/// path in the middle of the line. Nothing waits for a file that types nothing.
#[tokio::test(flavor = "multi_thread")]
async fn text_for_the_pane_a_paste_types_into_lands_after_the_path() {
    for (chunked, typed) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut f = Fixture::start().await;
        let pane = f.pane().await;
        let body = b64(1 << 20);
        let how = json!({ "typed": typed, "id": "c1" });
        let up = match chunked {
            true => Some(Upload::open(&mut f.client, 1, &pane, &body, how).await),
            false => {
                f.client
                    .send(json!({ "t": "paste", "pane": pane, "b64": body, "name": "big", "typed": typed, "id": "c1" }))
                    .await;
                None
            }
        };
        f.types(&pane, "AFTER\n").await;
        if !typed {
            f.client.shows(&pane, "AFTER").await;
            assert!(
                !f.answered(),
                "chunked {chunked}: text waited for a file that types nothing"
            );
        }
        if let Some(up) = up {
            up.finish(&mut f.client).await;
        }
        let answer = f.client.reply("pasted").await;
        assert!(answer["path"].is_string(), "{answer}");
        if typed {
            let screen = f.client.shows(&pane, "AFTER").await.concat();
            let path = answer["path"].as_str().unwrap();
            assert!(
                screen.contains(&format!("{path} AFTER")),
                "chunked {chunked}: {screen}"
            );
        }
    }
}

/// A sender that goes quiet costs the pane the idle limit and no more: the file is refused under
/// its id, the sender is told to stop, and what was typed behind it goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_that_stops_moving_is_refused_and_lets_go_of_what_waits_behind_it() {
    let mut f = Fixture::start_with(Role::Full, SLOW, 1).await;
    let pane = f.pane().await;
    let mut up = Upload::open(&mut f.client, 3, &pane, &b64(1 << 20), json!({ "id": "c1" })).await;
    up.chunk(&mut f.client).await;
    f.types(&pane, "AFTER\n").await;
    let answer = f.client.reply("pasted").await;
    assert_eq!(answer["id"], "c1", "{answer}");
    assert_eq!(
        answer["refused"], "the rest of the file never arrived",
        "{answer}"
    );
    assert_eq!(f.client.reply("paste.stop").await["rid"], 3);
    f.client.shows(&pane, "AFTER").await;
    assert_eq!(f.audited("paste"), (1, 0));
}

/// A client that leaves, or gives up, half way leaves nothing on the peer that holds its pane's
/// typing.
#[tokio::test(flavor = "multi_thread")]
async fn a_paste_its_client_abandons_is_forgotten_on_the_peer() {
    for leaves in [false, true] {
        let mut f = Fixture::start().await;
        let pane = f.pane().await;
        let mut other = connect(&f.herd, Role::Full).await;
        other
            .send(json!({ "t": "watch", "pane": pane, "scrollback": false }))
            .await;
        other.shows(&pane, "READY").await;
        let mut up = Upload::open(&mut f.client, 3, &pane, &b64(1 << 20), json!({ "id": "c1" })).await;
        up.chunk(&mut f.client).await;
        f.types(&pane, "AFTER\n").await;
        f.client.pump(Duration::from_millis(300)).await;
        match leaves {
            true => drop(std::mem::replace(&mut f.client, other)),
            false => {
                f.client.send(json!({ "t": "paste.stop", "rid": 3 })).await;
                f.client = other;
            }
        }
        f.client.shows(&pane, "AFTER").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_lost_half_way_through_a_paste_is_said_and_the_sender_told_to_stop() {
    let mut f = Fixture::start().await;
    let pane = f.pane().await;
    let mut up = Upload::open(&mut f.client, 3, &pane, &b64(1 << 20), json!({ "id": "c1" })).await;
    up.chunk(&mut f.client).await;
    f.herd.cut();
    let stop = f.client.reply("paste.stop").await;
    assert_eq!(stop["rid"], 3, "{stop}");
    // The node and the watched pane are each said to be offline too, in whichever order they land.
    let said = json!({
        "t": "error", "code": "node_offline", "message": "peer is not connected", "pane": pane,
    });
    let errors: Vec<_> = f.client.others.iter().filter(|v| v["t"] == "error").collect();
    assert!(errors.contains(&&said), "{errors:?}");
}

/// The refusals a single frame gets, in the same words, and only one line about each in the log.
#[tokio::test(flavor = "multi_thread")]
async fn a_chunked_paste_is_refused_as_the_single_frame_is() {
    let mut f = Fixture::start().await;
    let pane = f.pane().await;
    let body = b64((8 << 20) + 4);
    for chunked in [false, true] {
        match chunked {
            true => {
                Upload::open(&mut f.client, 4, &pane, &body, json!({ "id": "c1" })).await;
                assert_eq!(f.client.reply("paste.stop").await["rid"], 4);
            }
            false => {
                f.client
                    .send(json!({ "t": "paste", "pane": pane, "b64": body, "id": "c1" }))
                    .await;
            }
        }
        let answer = f.client.reply("pasted").await;
        assert_eq!(
            answer["refused"], "that is larger than this node will take",
            "{answer}"
        );
    }
    let mut up = Upload::open(&mut f.client, 5, &pane, "AAAA", json!({ "id": "c2" })).await;
    up.rest = "AAAAAAAA".into();
    up.chunk(&mut f.client).await;
    let answer = f.client.reply("pasted").await;
    assert_eq!(
        answer["refused"], "the file was not sent as it was announced",
        "{answer}"
    );

    let mut reader = connect(&f.herd, Role::Readonly).await;
    Upload::open(&mut reader, 6, &pane, "AAAA", json!({})).await;
    assert_eq!(reader.reply("error").await["code"], "not_writer");
    assert_eq!(reader.reply("paste.stop").await["rid"], 6);
    assert_eq!(f.audited("paste"), (3, 0));
}

/// An empty file is said to be one in the same words either way, whoever asks and however, and
/// nothing typed after it waits.
pub(crate) async fn refused_when_empty(client: &mut Client, pane: &str) {
    const WHY: &str = "there were no bytes to paste";
    let hows = [
        json!({ "id": "c1" }),
        json!({}),
        json!({ "typed": false, "id": "c1" }),
        json!({ "typed": false }),
    ];
    for (n, how) in hows.iter().enumerate() {
        for chunked in [false, true] {
            let mut frame = json!({ "t": "paste", "pane": pane, "b64": "", "name": "empty" });
            if chunked {
                frame = json!({ "t": "paste.open", "rid": n, "pane": pane, "size": 0, "name": "empty" });
            }
            for (key, value) in how.as_object().unwrap() {
                frame[key] = value.clone();
            }
            client.send(frame).await;
            client
                .send(json!({ "t": "input", "pane": pane, "text": format!("NEXT{n}{chunked}\n") }))
                .await;
            if how == &json!({}) {
                assert_eq!(client.reply("error").await["message"], WHY, "chunked {chunked}");
            } else {
                let answer = client.reply("pasted").await;
                assert_eq!(answer["refused"], WHY, "{how}, chunked {chunked}: {answer}");
                assert_eq!(answer["id"], how["id"], "{answer}");
            }
            if chunked {
                assert_eq!(client.reply("paste.stop").await["rid"], n);
            }
            client.shows(pane, &format!("NEXT{n}{chunked}")).await;
        }
    }
    client.pump(Duration::from_millis(300)).await;
    let said: Vec<_> = client
        .others
        .iter()
        .filter(|v| ["error", "pasted", "paste.stop", "paste.more"].contains(&v["t"].as_str().unwrap_or("")))
        .collect();
    assert!(said.is_empty(), "said twice: {said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_file_for_a_peers_pane_is_refused_at_once_and_holds_no_typing() {
    let mut f = Fixture::start().await;
    let pane = f.pane().await;
    refused_when_empty(&mut f.client, &pane).await;
}

/// Once the peer has stopped a file, or the link to it has gone, the hub has nothing left of it and
/// has said so once: the chunks already on their way change nothing.
#[tokio::test(flavor = "multi_thread")]
async fn chunks_in_flight_behind_a_stopped_paste_are_dropped_in_silence() {
    for stopped in [true, false] {
        let mut f = Fixture::start_with(Role::Full, SLOW, if stopped { 1 } else { 60 }).await;
        let pane = f.pane().await;
        f.client.send(json!({ "t": "unwatch", "pane": pane })).await;
        let mut up = Upload::open(&mut f.client, 3, &pane, &b64(1 << 20), json!({ "id": "c1" })).await;
        up.chunk(&mut f.client).await;
        if stopped {
            assert_eq!(f.client.reply("paste.stop").await["rid"], 3);
        }
        f.herd.cut();
        for _ in 0..3 {
            f.client
                .send(json!({ "t": "paste.chunk", "rid": 3, "b64": "AAAA" }))
                .await;
            f.client.pump(Duration::from_millis(100)).await;
        }
        while f.client.pump(Duration::from_millis(700)).await {}
        let about = |v: &&Value| v["pane"] == pane.as_str() || v["rid"] == 3;
        let count = |tag: &str| {
            let said = f.client.others.iter().filter(about);
            said.filter(|v| v["t"] == tag).count()
        };
        let once = usize::from(!stopped);
        assert_eq!(
            (count("error"), count("paste.stop")),
            (once, once),
            "stopped {stopped}: {:?}",
            f.client.others
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_will_not_take_input_from_the_hub_refuses_its_chunked_pastes() {
    let mut f = Fixture::start_with(Role::Full, SLOW, 60).await;
    let pane = f.pane().await;
    f.herd.demote().await;
    Upload::open(&mut f.client, 6, &pane, "AAAA", json!({ "id": "c1" })).await;
    let error = f.client.reply("error").await;
    assert_eq!(error["code"], "not_writer", "{error}");
    assert_eq!(f.client.reply("paste.stop").await["rid"], 6);
}

/// One typist's files are received one at a time, so a socket's memory is what one of them takes.
#[tokio::test(flavor = "multi_thread")]
async fn files_sent_together_all_arrive() {
    let mut f = Fixture::start().await;
    let pane = f.pane().await;
    let body = b64(100_000);
    let mut ups = HashMap::new();
    for rid in 1..=3 {
        let id = json!({ "typed": false, "id": format!("c{rid}") });
        ups.insert(rid, Upload::open(&mut f.client, rid, &pane, &body, id).await);
    }
    f.client
        .until("room for the first file", |c| {
            c.others.iter().any(|v| v["t"] == "paste.more").then_some(())
        })
        .await;
    f.client.pump(Duration::from_millis(500)).await;
    while f.client.pump(Duration::from_millis(100)).await {}
    let granted: Vec<_> = f
        .client
        .others
        .iter()
        .filter(|v| v["t"] == "paste.more")
        .collect();
    assert_eq!(
        granted.len(),
        1,
        "room for a second file while one arrives: {granted:?}"
    );
    for rid in 1..=3 {
        ups.remove(&rid).unwrap().finish(&mut f.client).await;
        let answer = f.client.reply("pasted").await;
        assert_eq!(answer["id"], format!("c{rid}"), "{answer}");
        assert_eq!(f.written(&answer), body);
    }
}
