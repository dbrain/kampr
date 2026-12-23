//! W4 — the management surface, against a node scripted frame by frame.
//!
//! The harness is `shell.rs`'s, with one thing added: this suite has to read what the client
//! *sent*, because the whole workstream is about addressing an op correctly. A `tab.rename` that
//! reaches the node with a pane id in its `at` is refused by a real herdr and looks, from the
//! outside, exactly like one that worked and did nothing.
//!
//! **No real herdr is driven here, and no `manage` op is ever aimed at a live node.** Creating or
//! closing panes in somebody's session is precisely the side effect this project has rules about.

use crate::press::Press as _;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use futures_util::{SinkExt, StreamExt};
use kampr_client::{Client, Event, Policy, Session, Via};
use kampr_core::Backoff;
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use kampr_tui::render::fit::{Chrome, Display, Need};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const BEAT: Duration = Duration::from_secs(2);
/// Long enough that a frame the client meant to send has been written and read; short enough that
/// a test asserting silence does not cost a second.
const HUSH: Duration = Duration::from_millis(250);

struct Conn {
    to_client: mpsc::UnboundedSender<Message>,
    from_client: mpsc::UnboundedReceiver<Value>,
}

impl Conn {
    fn send(&self, frame: Value) {
        self.to_client
            .send(Message::text(frame.to_string()))
            .expect("the scripted node still has a client");
    }

    fn greet(&self, nodes: Value, panes: Value, role: &str, manage: bool) {
        self.greet_with(nodes, panes, role, manage, true);
    }

    fn greet_with(&self, nodes: Value, panes: Value, role: &str, manage: bool, find: bool) {
        self.send(json!({
            "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "comingclean",
            "build": "0.1.29", "role": role,
            "caps": {
                "push": false, "scrollback": true, "conversation": true,
                "manage": manage, "find": find
            }
        }));
        self.send(json!({ "t": "herd", "nodes": nodes, "panes": panes }));
        self.send(json!({ "t": "prefs", "panes": {} }));
    }

    /// The next frame of this kind the client wrote.
    async fn frame(&mut self, kind: &str) -> Value {
        for _ in 0..64 {
            let frame = tokio::time::timeout(BEAT, self.from_client.recv())
                .await
                .unwrap_or_else(|_| panic!("the client never sent a {kind}"))
                .expect("the scripted node lost its client");
            if frame["t"] == kind {
                return frame;
            }
        }
        panic!("the client never sent a {kind}");
    }

    /// The next `manage` op the client wrote. Watches and pings go past.
    async fn op(&mut self) -> Value {
        for _ in 0..64 {
            let frame = tokio::time::timeout(BEAT, self.from_client.recv())
                .await
                .expect("the client sent no manage op")
                .expect("the scripted node lost its client");
            // A node that keeps sessions is asked on its own what to resume after a reboot
            // (docs/25), which is no op the operator chose.
            if frame["t"] == "manage" && frame["op"] != "native.resumable" {
                return frame;
            }
        }
        panic!("the client sent no manage op");
    }

    /// Nothing structural left this client. A confirmation that is not a confirmation is an op
    /// already in flight before the operator was told what it does.
    async fn sent_nothing(&mut self) {
        let until = tokio::time::Instant::now() + HUSH;
        while let Ok(Some(frame)) = tokio::time::timeout_at(until, self.from_client.recv()).await {
            assert!(
                frame["t"] != "manage" || frame["op"] == "native.resumable",
                "an op went out with no confirmation: {frame}"
            );
        }
    }
}

struct Fake {
    origin: String,
    conns: mpsc::UnboundedReceiver<Conn>,
}

impl Fake {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let origin = format!("http://{}", listener.local_addr().expect("an address"));
        let (conns, incoming) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let conns = conns.clone();
                tokio::spawn(async move {
                    let accepted = tokio_tungstenite::accept_hdr_async(
                        stream,
                        #[allow(clippy::result_large_err)]
                        |request: &Request, mut response: Response| {
                            if let Some(protocol) = request.headers().get("sec-websocket-protocol") {
                                response
                                    .headers_mut()
                                    .insert("sec-websocket-protocol", protocol.clone());
                            }
                            Ok(response)
                        },
                    )
                    .await;
                    let Ok(socket) = accepted else { return };
                    let (mut sink, mut source) = socket.split();
                    let (to_client, mut outbox) = mpsc::unbounded_channel::<Message>();
                    let (heard, from_client) = mpsc::unbounded_channel::<Value>();
                    if conns
                        .send(Conn {
                            to_client,
                            from_client,
                        })
                        .is_err()
                    {
                        return;
                    }
                    tokio::spawn(async move {
                        while let Some(message) = outbox.recv().await {
                            if sink.send(message).await.is_err() {
                                return;
                            }
                        }
                    });
                    while let Some(Ok(message)) = source.next().await {
                        if let Message::Text(text) = message
                            && let Ok(frame) = serde_json::from_str::<Value>(&text)
                            && heard.send(frame).is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        Self {
            origin,
            conns: incoming,
        }
    }

    async fn accept(&mut self) -> Conn {
        tokio::time::timeout(BEAT, self.conns.recv())
            .await
            .expect("no client dialled")
            .expect("the listener died")
    }

    fn client(&self) -> Client {
        Client::with_policy(
            Session {
                origin: self.origin.clone(),
                token: "scripted-token".into(),
                gate: None,
                via: Via::Profile {
                    name: "scripted".into(),
                },
            },
            Policy {
                backoff: Backoff {
                    initial: Duration::from_millis(10),
                    max: Duration::from_millis(50),
                },
                connect_timeout: Duration::from_secs(2),
                manage_timeout: Duration::from_millis(500),
                event_capacity: 256,
            },
        )
    }
}

async fn until<T>(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    want: impl Fn(Event) -> Option<T>,
) -> T {
    for _ in 0..64 {
        let event = tokio::time::timeout(BEAT, events.recv())
            .await
            .expect("no event arrived")
            .expect("the event stream ended");
        if let Some(found) = want(event) {
            return found;
        }
    }
    panic!("the event never arrived");
}

/// Drains the event stream through [`absorb`] until `want` has been seen.
async fn pump(
    app: &mut App,
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    want: impl Fn(&Event) -> bool,
) {
    for _ in 0..64 {
        let event = tokio::time::timeout(BEAT, events.recv())
            .await
            .expect("no event arrived")
            .expect("the event stream ended");
        let done = want(&event);
        app.absorb(&event);
        if done {
            return;
        }
    }
    panic!("the event never arrived");
}

fn node(id: &str, name: &str, online: bool) -> Value {
    json!({ "id": id, "name": name, "kind": "local", "online": online })
}

fn pane(id: &str, workspace: &str, agent: Option<&str>, status: &str) -> Value {
    json!({
        "id": id, "node_id": id.split('/').next().unwrap(),
        "workspace_id": "01JNODE/w1", "tab_id": "01JNODE/w1:t1",
        "workspace": workspace, "tab": "1", "cwd": "/home/dbrain/dev/kampr",
        "agent": agent, "agent_status": status, "rows": 4, "cols": 12
    })
}

fn painted(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    let buffer = terminal.backend().buffer().clone();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn app(client: &Arc<Client>) -> App {
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.refocus();
    app
}

const PREFIX: KeyEvent = KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL);

fn tap(app: &mut App, code: KeyCode) {
    app.press(KeyEvent::new(code, KeyModifiers::NONE));
}

fn ch(app: &mut App, c: char) {
    app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

/// `prefix` then a shifted letter — herdr's own grammar for the write binds (#289).
fn shifted(app: &mut App, c: char) {
    app.press(PREFIX);
    app.press(KeyEvent::new(
        KeyCode::Char(c.to_ascii_uppercase()),
        KeyModifiers::SHIFT,
    ));
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        ch(app, c);
    }
}

/// One node, one pane, `manage` claimed, a writer — and **the sidebar closed**, so a word found
/// on the screen is one the prompt put there rather than one the `agents` header always draws.
async fn desk(fake: &mut Fake) -> (Arc<Client>, tokio::sync::broadcast::Receiver<Event>, Conn, App) {
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);
    (client, events, conn, app)
}

fn bare(app: &mut App) {
    app.press(PREFIX);
    ch(app, 'b');
}

#[tokio::test]
async fn an_op_the_node_refuses_is_not_a_success_and_the_in_flight_state_clears() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'p');
    typed(&mut app, "build");
    tap(&mut app, KeyCode::Enter);

    let sent = conn.op().await;
    assert_eq!(sent["op"], "rename");
    let waiting = painted(&mut app, 100, 20);
    assert!(
        waiting.contains("rename sent"),
        "an op in flight says so and claims nothing:\n{waiting}"
    );

    // The wire's own sequence for a refusal: the ack, carrying the `rid` it was sent with, and
    // then the ordinary `error` frame. The ack goes to the op's own waiter; the error is the half
    // this surface ever sees, and it is what has to take the in-flight state down.
    conn.send(json!({
        "t": "managed", "rid": sent["rid"], "op": "rename", "ok": false,
        "code": "not_writer", "message": "this device is read-only"
    }));
    conn.send(json!({
        "t": "error", "code": "not_writer", "message": "this device is read-only", "pane": null
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Error(_))).await;

    let after = painted(&mut app, 100, 20);
    assert!(
        after.contains("rename was refused"),
        "a refusal is read, not waited through:\n{after}"
    );
    assert!(
        !after.contains("rename sent"),
        "and the in-flight state goes with it:\n{after}"
    );
}

#[tokio::test]
async fn an_unsolicited_refusal_is_read_off_ok_and_never_off_its_arrival() {
    let mut fake = Fake::start().await;
    let (_client, mut events, conn, mut app) = desk(&mut fake).await;

    // No `rid`, so nothing is waiting on it — a hub's relay, or an ack that crossed a timeout.
    // `quota_exhausted` is not in the v1 code list on purpose: the vocabulary is open and an
    // unrecognised code must render its `message` rather than fail.
    conn.send(json!({
        "t": "managed", "op": "pane.split", "ok": false,
        "code": "quota_exhausted", "message": "too many panes"
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Managed(_))).await;

    let screen = painted(&mut app, 100, 20);
    assert!(
        screen.contains("pane.split was refused"),
        "arrival is not success:\n{screen}"
    );
    assert!(
        screen.contains("too many panes"),
        "an unknown code still shows its message:\n{screen}"
    );
}

#[tokio::test]
async fn a_node_that_does_not_claim_manage_offers_no_manage_affordance_at_all() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([pane("01JNODE/w1:p1", "herdr", Some("claude"), "working")]),
        "full",
        false,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 'p');
    let screen = painted(&mut app, 100, 20);
    // Absent, not disabled (findings §3.7): there is no prompt, no greyed row and no `+`.
    assert!(
        !screen.contains("rename pane"),
        "a node that does not claim manage draws no prompt:\n{screen}"
    );
    assert!(
        screen.contains("does not claim manage"),
        "and says why, once, in the status line:\n{screen}"
    );
    assert!(!screen.contains("^b c new"), "{screen}");
    assert!(!screen.contains(" + "), "{screen}");
}

#[tokio::test]
async fn a_demotion_to_readonly_mid_connection_takes_the_prompts_away() {
    let mut fake = Fake::start().await;
    let (_client, mut events, conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'p');
    let before = painted(&mut app, 100, 20);
    assert!(before.contains("rename pane"), "{before}");
    tap(&mut app, KeyCode::Esc);

    // Not a second greeting: a client gated on the role it was *greeted* with keeps every write
    // affordance drawn after this frame.
    conn.send(json!({ "t": "role", "role": "readonly" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Role(_))).await;

    shifted(&mut app, 'p');
    let after = painted(&mut app, 100, 20);
    assert!(
        !after.contains("rename pane"),
        "a read-only device is refused every op with not_writer, so it is offered none:\n{after}"
    );
    assert!(after.contains("read-only"), "{after}");
}

#[tokio::test]
async fn renaming_a_tab_addresses_the_tab_id_and_never_the_pane_id() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 't');
    typed(&mut app, "tests");
    tap(&mut app, KeyCode::Enter);

    let sent = conn.op().await;
    assert_eq!(sent["op"], "rename");
    // A pane id carries its workspace (`w3:p2` -> `w3`) and **never its tab**, so this can only
    // come off the pane entry's own `tab_id`.
    assert_eq!(
        sent["at"], "01JNODE/w1:t1",
        "tab.rename addresses the tab: {sent}"
    );
    assert_eq!(sent["label"], "tests");
    assert!(sent["rid"].is_u64(), "several ops are in flight at once: {sent}");
}

#[tokio::test]
async fn a_pane_entry_with_no_tab_id_offers_no_tab_op_rather_than_a_broken_one() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let mut entry = pane("01JNODE/w1:p1", "herdr", None, "idle");
    entry["tab_id"] = Value::Null;
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([entry]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 't');
    let screen = painted(&mut app, 100, 20);
    assert!(
        !screen.contains("What is this tab called"),
        "without a tab_id a client cannot address the tab at all:\n{screen}"
    );
}

#[tokio::test]
async fn a_split_says_what_it_does_to_everyone_else_before_it_does_it() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    app.press(PREFIX);
    ch(&mut app, 'v');
    let asked = painted(&mut app, 110, 24);
    assert!(asked.contains("Split 01JNODE/w1:p1 right?"), "{asked}");
    // Single words, because the copy is wrapped at the popup's width and a phrase may not be.
    assert!(
        asked.contains("re-lays") && asked.contains("size") && asked.contains("desk"),
        "the copy names the consequence, not just the act:\n{asked}"
    );
    assert!(asked.contains("#298"), "and cites what measured it:\n{asked}");
    conn.sent_nothing().await;

    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["op"], "pane.split");
    assert_eq!(sent["at"], "01JNODE/w1:p1");
    // herdr's split grammar is exactly two directions (#46/#47).
    assert_eq!(sent["direction"], "right");
}

#[tokio::test]
async fn the_herd_does_not_move_until_the_patch_says_so() {
    let mut fake = Fake::start().await;
    let (client, mut events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'p');
    typed(&mut app, "build");
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["label"], "build");

    let waiting = painted(&mut app, 100, 20);
    assert_eq!(
        client
            .state()
            .herd
            .pane("01JNODE/w1:p1")
            .and_then(|p| p.label.clone()),
        None,
        "the node is authoritative: nothing is renamed here first"
    );
    assert!(
        !waiting.contains("build"),
        "and the screen does not claim it either:\n{waiting}"
    );
    assert!(waiting.contains("rename sent"), "{waiting}");

    let mut renamed = pane("01JNODE/w1:p1", "herdr", Some("claude"), "working");
    renamed["label"] = json!("build");
    conn.send(json!({
        "t": "managed", "rid": sent["rid"], "op": "rename", "ok": true
    }));
    conn.send(json!({ "t": "herd.patch", "changed": { "panes": [renamed] }, "removed_ids": [] }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Herd)).await;

    let after = painted(&mut app, 100, 20);
    assert!(
        after.contains("build"),
        "and it lands when the patch does:\n{after}"
    );
}

#[tokio::test]
async fn agent_start_offers_only_the_kinds_the_node_named() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    // No `caps` answer yet: a client that compiled a list of harnesses in would offer one here.
    shifted(&mut app, 'n');
    let cold = painted(&mut app, 110, 24);
    assert!(cold.contains("workspace"), "the menu is open:\n{cold}");
    assert!(
        !cold.contains("this node named"),
        "kinds come from the node, so before it has answered there is nothing to offer:\n{cold}"
    );
    tap(&mut app, KeyCode::Esc);

    app.manage.observe(&Event::Caps(
        serde_json::from_value(json!({
            "node": "01JNODE",
            "agent_kinds": ["claude", "codex"],
            "sessions": [{ "name": "default", "running": true, "served": true }]
        }))
        .expect("node caps"),
    ));

    shifted(&mut app, 'n');
    ch(&mut app, 'a');
    let kinds = painted(&mut app, 110, 24);
    assert!(kinds.contains("claude") && kinds.contains("codex"), "{kinds}");
    assert!(
        !kinds.contains("gemini") && !kinds.contains("aider"),
        "only what the node named:\n{kinds}"
    );

    ch(&mut app, '1');
    let sent = conn.op().await;
    assert_eq!(sent["op"], "agent.start");
    assert_eq!(sent["at"], "01JNODE/w1:p1");
    assert_eq!(sent["kind"], "claude");
}

#[tokio::test]
async fn a_session_that_is_running_and_unserved_is_never_offered_as_somewhere_to_put_a_pane() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([
            node("01JNODE", "comingclean", true),
            { "id": "01JWORKBOX", "name": "workbox", "kind": "peer", "online": true }
        ]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    app.manage.observe(&Event::Caps(
        serde_json::from_value(json!({
            "node": "01JNODE",
            "agent_kinds": ["claude"],
            "sessions": [
                { "name": "default", "running": true,  "served": true },
                { "name": "agents",  "running": true,  "served": false }
            ]
        }))
        .expect("node caps"),
    ));

    // A `node`-scoped op names a machine, and the machines are the **herd's** — a session that is
    // running and not served never joins this herd, so a workspace made in one would be a
    // workspace nothing here could ever reach.
    shifted(&mut app, 'n');
    ch(&mut app, 'w');
    let machines = painted(&mut app, 110, 24);
    assert!(
        machines.contains("comingclean") && machines.contains("workbox"),
        "{machines}"
    );
    assert!(
        !machines.contains("agents"),
        "an unserved session is not a machine to make anything on:\n{machines}"
    );
    tap(&mut app, KeyCode::Esc);

    // It is still listed where a session belongs, said plainly, and it can still be stopped.
    shifted(&mut app, 'n');
    ch(&mut app, 'n');
    let sessions = painted(&mut app, 110, 24);
    assert!(sessions.contains("agents"), "{sessions}");
    assert!(
        sessions.contains("not served"),
        "and why it is not somewhere to work:\n{sessions}"
    );
}

#[tokio::test]
async fn a_session_ack_carries_a_bare_name_and_is_never_dressed_up_as_a_pane_id() {
    let mut fake = Fake::start().await;
    let (_client, mut events, conn, mut app) = desk(&mut fake).await;

    conn.send(json!({ "t": "managed", "op": "tab.create", "ok": true, "id": "01JNODE/w1:t2" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Managed(_))).await;
    let container = painted(&mut app, 110, 20);
    assert!(container.contains("tab.create · done"), "{container}");
    assert!(
        !container.contains("01JNODE/w1:t2"),
        "an id is nothing an operator can read:\n{container}"
    );

    conn.send(json!({ "t": "managed", "op": "session.create", "ok": true, "id": "agents" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Managed(_))).await;
    let session = painted(&mut app, 110, 20);
    assert!(
        session.contains("the session agents"),
        "a session's id is its bare name:\n{session}"
    );
    assert!(
        session.contains("joins the herd as a node"),
        "and it is a node joining the herd, not a pane arriving in it:\n{session}"
    );
}

#[tokio::test]
async fn layout_export_holds_the_tree_and_only_then_is_there_one_to_apply() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'n');
    ch(&mut app, 'l');
    let cold = painted(&mut app, 110, 24);
    assert!(cold.contains("export"), "{cold}");
    assert!(
        !cold.contains("apply"),
        "there is nothing to apply until a tree has been held:\n{cold}"
    );
    ch(&mut app, 'e');
    let sent = conn.op().await;
    assert_eq!(sent["op"], "layout.export");
    // layout.export needs a **tab**, which a pane id does not carry.
    assert_eq!(sent["at"], "01JNODE/w1:t1");

    // The tree rides on the ack, and it is opaque here: held exactly as it arrived.
    conn.send(json!({
        "t": "managed", "op": "layout.export", "ok": true,
        "layout": { "workspace_id": "w1", "tab_id": "w1:t1",
                    "root": { "type": "split", "direction": "right", "ratio": 0.5 } }
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Managed(_))).await;

    shifted(&mut app, 'n');
    ch(&mut app, 'l');
    let warm = painted(&mut app, 110, 24);
    assert!(warm.contains("apply"), "{warm}");
    ch(&mut app, 'a');
    tap(&mut app, KeyCode::Enter);
    let applied = conn.op().await;
    assert_eq!(applied["op"], "layout.apply");
    assert_eq!(applied["at"], "01JNODE/w1:t1");
    assert_eq!(applied["layout"]["root"]["direction"], "right");
}

#[tokio::test]
async fn a_new_tab_lands_with_no_prompt_at_the_workspace_the_pane_is_in() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    app.press(PREFIX);
    ch(&mut app, 'c');

    let sent = conn.op().await;
    assert_eq!(sent["op"], "tab.create");
    // `at` for tab.create is a WORKSPACE id — nodes take a tab id and derive it, but a client
    // that has the workspace in hand names it.
    assert_eq!(sent["at"], "01JNODE/w1");
}

#[tokio::test]
async fn a_pane_rename_clears_with_nothing_typed_and_a_tab_rename_refuses_to() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    // Only a pane's label is nullable: herdr's tab and workspace renames take a required string,
    // so there is nothing to clear them to and an empty answer must not become a round trip.
    shifted(&mut app, 't');
    tap(&mut app, KeyCode::Enter);
    conn.sent_nothing().await;
    tap(&mut app, KeyCode::Esc);

    shifted(&mut app, 'p');
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["op"], "rename");
    assert_eq!(sent["at"], "01JNODE/w1:p1");
    assert!(sent["label"].is_null(), "null clears a pane's label: {sent}");
}

/// The rest of the surface, as a table: every op the wire carries, the key that reaches it, and
/// the target it must be addressed at. `rename`, `close` and `focus` are **one verb each** that
/// route by the kind of id in `at`, so the whole risk is which id a client puts there.
#[tokio::test]
async fn every_bound_op_reaches_the_node_addressed_at_the_right_kind_of_id() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
    app.manage.observe(&Event::Caps(
        serde_json::from_value(json!({
            "node": "01JNODE",
            "agent_kinds": ["claude"],
            "sessions": [{ "name": "default", "running": true, "served": true }]
        }))
        .expect("node caps"),
    ));

    shifted(&mut app, 'x');
    tap(&mut app, KeyCode::Enter);
    let close_tab = conn.op().await;
    assert_eq!(
        (&close_tab["op"], &close_tab["at"]),
        (&json!("close"), &json!("01JNODE/w1:t1"))
    );

    shifted(&mut app, 'd');
    tap(&mut app, KeyCode::Enter);
    let close_ws = conn.op().await;
    assert_eq!(
        (&close_ws["op"], &close_ws["at"]),
        (&json!("close"), &json!("01JNODE/w1"))
    );

    shifted(&mut app, 'w');
    typed(&mut app, "kampr");
    tap(&mut app, KeyCode::Enter);
    let rename_ws = conn.op().await;
    assert_eq!(rename_ws["at"], "01JNODE/w1");
    assert_eq!(rename_ws["label"], "kampr");

    app.press(PREFIX);
    ch(&mut app, 'x');
    tap(&mut app, KeyCode::Enter);
    let close_pane = conn.op().await;
    assert_eq!(
        (&close_pane["op"], &close_pane["at"]),
        (&json!("close"), &json!("01JNODE/w1:p1"))
    );

    app.press(PREFIX);
    ch(&mut app, '-');
    tap(&mut app, KeyCode::Enter);
    let down = conn.op().await;
    assert_eq!(
        down["direction"], "down",
        "herdr splits right or down and nothing else"
    );

    shifted(&mut app, 'n');
    ch(&mut app, 'f');
    let focus = conn.op().await;
    assert_eq!(
        (&focus["op"], &focus["at"]),
        (&json!("focus"), &json!("01JNODE/w1:p1"))
    );

    shifted(&mut app, 'n');
    ch(&mut app, 'z');
    tap(&mut app, KeyCode::Enter);
    let zoom = conn.op().await;
    assert_eq!(
        (&zoom["op"], &zoom["mode"]),
        (&json!("pane.zoom"), &json!("toggle"))
    );

    // `workspace.create`, `worktree.*` and `session.*` name a **node**, not a container.
    shifted(&mut app, 'n');
    ch(&mut app, 'w');
    typed(&mut app, "spike");
    tap(&mut app, KeyCode::Enter);
    let workspace = conn.op().await;
    assert_eq!(workspace["op"], "workspace.create");
    assert_eq!(workspace["node"], "01JNODE");
    assert_eq!(workspace["label"], "spike");
    assert!(workspace["at"].is_null(), "a create names a machine: {workspace}");

    shifted(&mut app, 'n');
    ch(&mut app, 'g');
    ch(&mut app, 'c');
    typed(&mut app, "feat/x");
    tap(&mut app, KeyCode::Enter);
    let worktree = conn.op().await;
    assert_eq!(worktree["op"], "worktree.create");
    assert_eq!(worktree["node"], "01JNODE");
    assert_eq!(worktree["branch"], "feat/x");

    shifted(&mut app, 'n');
    ch(&mut app, 'g');
    ch(&mut app, 'o');
    typed(&mut app, "~/dev/kampr-feat-x");
    tap(&mut app, KeyCode::Enter);
    let opened = conn.op().await;
    assert_eq!(opened["op"], "worktree.open");
    assert_eq!(opened["path"], "~/dev/kampr-feat-x");

    shifted(&mut app, 'n');
    ch(&mut app, 'n');
    ch(&mut app, '+');
    typed(&mut app, "agents");
    tap(&mut app, KeyCode::Enter);
    let created = conn.op().await;
    assert_eq!(created["op"], "session.create");
    assert_eq!(created["node"], "01JNODE");
    assert_eq!(created["name"], "agents");

    // A running one is stopped, and it is asked first: a named session is its own herdr server
    // and every pane in it goes with it.
    shifted(&mut app, 'n');
    ch(&mut app, 'n');
    ch(&mut app, '1');
    let asked = painted(&mut app, 110, 24);
    assert!(asked.contains("Stop the named session default?"), "{asked}");
    conn.sent_nothing().await;
    tap(&mut app, KeyCode::Enter);
    let stopped = conn.op().await;
    assert_eq!(stopped["op"], "session.stop");
    assert_eq!(stopped["name"], "default");
}

/// A host nobody has visited for a month: the node answers, its herdr does not, and the herd is
/// one offline machine with no panes. The op lands and starts herdr (#324, #325), so hiding the
/// row leaves the operator with a node they can see and nothing they can do to it.
#[tokio::test]
async fn a_workspace_can_be_made_on_a_local_node_whose_herdr_is_not_running() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "coldbox", false)]),
        json!([]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 'n');
    let menu = painted(&mut app, 110, 24);
    assert!(menu.contains("workspace"), "no way to make anything:\n{menu}");

    ch(&mut app, 'w');
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["op"], "workspace.create");
    assert_eq!(sent["node"], "01JNODE");
}

/// The same charity is not extended to a peer. `online: false` on one of those can equally mean
/// the mesh link is down, and nothing in the herd tells that from a stopped herdr.
#[tokio::test]
async fn an_offline_peer_is_still_not_somewhere_to_put_a_workspace() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([
            node("01JNODE", "comingclean", true),
            { "id": "01JGONE", "name": "gonebox", "kind": "peer", "online": false }
        ]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 'w');
    let picked = painted(&mut app, 110, 24);
    assert!(
        !picked.contains("gonebox"),
        "an unreachable peer was offered as somewhere to put a workspace:\n{picked}"
    );
}

#[tokio::test]
async fn a_run_on_every_node_counts_the_nodes_it_will_run_on_not_the_ones_with_herdr_up() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(
        json!([
            node("01JNODE", "comingclean", true),
            { "id": "01JBARE", "name": "barebox", "kind": "peer", "online": false,
              "reachable": true, "native": true },
            { "id": "01JGONE", "name": "gonebox", "kind": "peer", "online": false, "reachable": false }
        ]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 'e');
    let asked = painted(&mut app, 110, 24);
    assert!(asked.contains("all 2 "), "{asked}");
    typed(&mut app, "uptime");
    tap(&mut app, KeyCode::Enter);
    let mut nodes = vec![conn.op().await["node"].clone(), conn.op().await["node"].clone()];
    nodes.sort_by_key(|n| n.to_string());
    assert_eq!(nodes, vec![json!("01JBARE"), json!("01JNODE")]);
}

#[tokio::test]
async fn a_kampr_session_can_be_started_on_a_node_with_no_herdr_and_its_pane_shown_or_forgotten() {
    let native = |id: &str, extra: Value| {
        let mut p = pane(id, "herdr", None, "idle");
        p["provider"] = json!("native");
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    let cases = [
        (
            json!({ "detached": true }),
            'h',
            json!({ "op": "native.desk", "at": "01JNODE/n:s1" }),
        ),
        (
            json!({ "detached": true, "exited": { "code": 0 } }),
            'x',
            json!({ "op": "native.forget", "at": "01JNODE/n:s1" }),
        ),
    ];
    for (extra, key, want) in cases {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        conn.greet(
            json!([
                { "id": "01JNODE", "name": "comingclean", "kind": "local", "online": true, "native": true },
                { "id": "01JBARE", "name": "barebox", "kind": "peer", "online": false,
                  "reachable": true, "native": true },
                { "id": "01JHERD", "name": "herdbox", "kind": "peer", "online": true, "reachable": true }
            ]),
            json!([native("01JNODE/n:s1", extra)]),
            "full",
            true,
        );
        until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
        let mut app = app(&client);
        bare(&mut app);

        shifted(&mut app, 'n');
        ch(&mut app, 'p');
        let picked = painted(&mut app, 110, 24);
        assert!(picked.contains("barebox"), "{picked}");
        assert!(
            !picked.contains("herdbox"),
            "a node with no native sessions was offered:\n{picked}"
        );
        app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        shifted(&mut app, 'n');
        ch(&mut app, 'p');
        let row = picked
            .lines()
            .find(|l| l.contains("barebox"))
            .and_then(|l| l.chars().find(char::is_ascii_digit))
            .expect("barebox has a key");
        ch(&mut app, row);
        typed(&mut app, "claude");
        tap(&mut app, KeyCode::Enter);
        let sent = conn.op().await;
        assert_eq!(
            (&sent["op"], &sent["node"], &sent["command"]),
            (&json!("native.create"), &json!("01JBARE"), &json!("claude"))
        );

        shifted(&mut app, 'n');
        ch(&mut app, key);
        let sent = conn.op().await;
        assert_eq!((&sent["op"], &sent["at"]), (&want["op"], &want["at"]), "{sent}");
    }
}

#[tokio::test]
async fn the_client_asks_a_node_what_it_can_be_told_to_make_and_routes_the_answer() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    // The app exists before the greeting, so the whole greeting goes through the router the
    // shipped binary uses rather than past it.
    let mut app = app(&client);
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        "full",
        true,
    );
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    bare(&mut app);

    // Nothing else on the wire carries the agent kinds or the named sessions, so a client that
    // never asks hides those rows for the wrong reason.
    let asked = conn.frame("caps").await;
    assert_eq!(asked["t"], "caps");

    conn.send(json!({
        "t": "caps", "node": "01JNODE", "agent_kinds": ["claude", "codex"],
        "sessions": [{ "name": "default", "running": true, "served": true }]
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Caps(_))).await;

    shifted(&mut app, 'n');
    ch(&mut app, 'a');
    let kinds = painted(&mut app, 110, 24);
    assert!(
        kinds.contains("claude") && kinds.contains("codex"),
        "the answer reaches the menu:\n{kinds}"
    );
}

#[tokio::test]
async fn a_successful_op_resolves_its_notice_rather_than_ageing_out_in_flight() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'p');
    typed(&mut app, "build");
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["op"], "rename");
    let waiting = painted(&mut app, 100, 20);
    assert!(waiting.contains("rename sent"), "{waiting}");

    // A success is acked and produces **no other frame** — no `error`, and the `herd.patch` names
    // no op — so an ack that is dropped leaves the surface waiting on something that is done.
    conn.send(json!({
        "t": "managed", "rid": sent["rid"], "op": "rename", "ok": true,
        "id": "01JNODE/w1:p1"
    }));
    tokio::time::sleep(HUSH).await;

    let after = painted(&mut app, 100, 20);
    assert!(!after.contains("rename sent"), "the ack resolves it:\n{after}");
    assert!(
        after.contains("rename · done"),
        "and says what the node said:\n{after}"
    );
}

#[tokio::test]
async fn a_layout_export_ack_hands_back_a_tree_that_layout_apply_can_be_offered() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'n');
    ch(&mut app, 'l');
    ch(&mut app, 'e');
    let sent = conn.op().await;
    assert_eq!(sent["op"], "layout.export");

    conn.send(json!({
        "t": "managed", "rid": sent["rid"], "op": "layout.export", "ok": true,
        "layout": { "root": { "direction": "right", "children": [] } }
    }));
    tokio::time::sleep(HUSH).await;
    painted(&mut app, 110, 24);

    shifted(&mut app, 'n');
    ch(&mut app, 'l');
    let screen = painted(&mut app, 110, 24);
    assert!(
        screen.contains("apply"),
        "the tree is held, so applying it is offered:\n{screen}"
    );
}

#[tokio::test]
async fn a_session_ack_asks_the_node_what_it_can_make_now_rather_than_trusting_the_old_answer() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;
    conn.send(json!({
        "t": "caps", "node": "01JNODE", "agent_kinds": [],
        "sessions": [{ "name": "spike", "running": false, "served": false }]
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Caps(_))).await;

    shifted(&mut app, 'n');
    ch(&mut app, 'n');
    ch(&mut app, '1');
    let sent = conn.op().await;
    assert_eq!(sent["op"], "session.create");

    conn.send(json!({
        "t": "managed", "rid": sent["rid"], "op": "session.create", "ok": true, "id": "spike"
    }));
    tokio::time::sleep(HUSH).await;
    painted(&mut app, 110, 24);
    // #241: the ack already waited for the host to agree, so this is the moment the cached answer
    // is out of date rather than a guess about when it might be.
    let asked = conn.frame("caps").await;
    assert_eq!(asked["t"], "caps");
}

#[tokio::test]
async fn a_digit_typed_into_a_manage_prompt_is_not_an_answer_to_a_blocked_agent() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;
    conn.send(json!({
        "t": "pending", "pane": "01JNODE/w1:p1", "question": "Do you want to make this edit?",
        "options": [{ "key": "1", "label": "Yes" }], "source": "screen"
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Pending(_))).await;
    assert!(app.convo.has("01JNODE/w1:p1"), "the pane is on its conversation");

    shifted(&mut app, 'p');
    ch(&mut app, '1');
    let screen = painted(&mut app, 110, 24);
    assert!(
        screen.contains("❯ 1"),
        "the modal has the keyboard while it is open:\n{screen}"
    );

    let until = tokio::time::Instant::now() + HUSH;
    while let Ok(Some(frame)) = tokio::time::timeout_at(until, conn.from_client.recv()).await {
        assert_ne!(
            frame["t"], "answer",
            "a digit meant for a prompt is not an answer to a question: {frame}"
        );
    }
}

#[tokio::test]
async fn a_demotion_closes_a_modal_that_is_still_collecting_an_op() {
    let mut fake = Fake::start().await;
    let (_client, mut events, conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'p');
    assert!(app.manage.active());

    conn.send(json!({ "t": "role", "role": "readonly" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Role(_))).await;

    assert!(
        !app.manage.active(),
        "an op this device may no longer send is not left half-collected"
    );
    let screen = painted(&mut app, 110, 24);
    assert!(!screen.contains("Call it what?"), "{screen}");
}

/// The one op that reshapes a pane, and the only one whose consequence lands on a person rather
/// than on a layout — so it says what it will do, names both outcomes, and fires nothing until the
/// operator agrees.
#[tokio::test]
async fn a_resize_says_which_way_it_can_go_before_it_claims_anything() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;

    // `shifted` carries the prefix itself (#289), so this is prefix+shift+n into the manage menu.
    shifted(&mut app, 'n');
    ch(&mut app, 'r');
    let sizes = painted(&mut app, 110, 24);
    assert!(sizes.contains("80x24") && sizes.contains("200x50"), "{sizes}");
    // A menu, not a typed number: a pane keeps the size it is given, so the operator is offered
    // sizes that clear the node's floor rather than a prompt they can put 40 into.
    conn.sent_nothing().await;

    tap(&mut app, KeyCode::Enter);
    let asked = painted(&mut app, 110, 24);
    assert!(asked.contains("Resize 01JNODE/w1:p1 to 80x24?"), "{asked}");
    assert!(
        asked.contains("headless") && asked.contains("desk"),
        "the copy names both outcomes, because they are opposite:\n{asked}"
    );
    assert!(
        asked.contains("#219") && asked.contains("#19"),
        "and cites what measured them:\n{asked}"
    );
    conn.sent_nothing().await;

    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["op"], "pane.size");
    assert_eq!(sent["at"], "01JNODE/w1:p1");
    assert_eq!((&sent["cols"], &sent["rows"]), (&json!(80), &json!(24)));
    // The safe mode is the absent one: a plain resize hands the PTY straight back.
    assert!(
        sent.get("mode").is_none(),
        "a resize does not hold unless asked: {sent}"
    );
}

/// **The one claim this client makes without being asked, and the switch that turns it off.**
///
/// A desk holds the pane it is looking at at its own size for as long as it is looking (ADR 0013).
/// That is a shape change on somebody else's screen (#298), so the two things that keep it inside
/// rule 3 are both asserted here: it never asks for a size the node's floor would refuse, and the
/// way out of it is a row in the menu the resize already lives in rather than an environment
/// variable nobody will find.
#[tokio::test]
async fn a_desk_holds_the_pane_it_is_looking_at_and_says_how_to_stop() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
    let at = "01JNODE/w1:p1";

    // A window too small to give a pane asks for nothing. `pane.size` refuses below 80x24 and an
    // op that is always refused is a toast the operator cannot act on.
    app.match_view(Some(at), 40, 12);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 40, 12);
    conn.sent_nothing().await;

    // The window has to hold still first: a drag is a run of resize events and every one of them
    // would otherwise claim the PTY again.
    app.match_view(Some(at), 120, 40);
    conn.sent_nothing().await;
    app.match_view(Some(at), 120, 40);
    let claimed = conn.op().await;
    assert_eq!(claimed["op"], "pane.size");
    assert_eq!(claimed["at"], at);
    assert_eq!(claimed["mode"], "match");
    assert_eq!((&claimed["cols"], &claimed["rows"]), (&json!(120), &json!(40)));

    // And the pane is held when the node says it is. Everything below this line is a sentence
    // about a hold, and a claim is an op that can be refused.
    conn.send(
        json!({ "t": "managed", "rid": claimed["rid"], "op": "pane.size", "ok": true,
                      "cols": 120, "rows": 40, "held": true, "matched": true, "lease": 1 }),
    );
    tokio::time::sleep(HUSH).await;

    // **The hold is the steady state of a desk, so it takes no row.** A terminal client always
    // matches the pane it shows; a standing "holding 120x40" over the pane's last line was chrome
    // covering the shell prompt for as long as kampr was open. The menu is where it is said.
    let screen = painted(&mut app, 110, 24);
    assert!(
        !screen.contains("holding"),
        "the hold camps on the pane's last row:\n{screen}"
    );

    // The draw loop's own next pass, which is what carries the answer to the menu.
    app.match_view(Some(at), 120, 40);
    shifted(&mut app, 'n');
    ch(&mut app, 'r');
    let menu = painted(&mut app, 110, 24);
    assert!(
        menu.contains("stop matching"),
        "a pane is being held and the menu does not say how to stop:\n{menu}"
    );

    // And pressing it is a real op rather than a switch with no wire behind it — which is also
    // what stops the next fit claiming the pane straight back.
    ch(&mut app, 'm');
    let released = conn.op().await;
    assert_eq!(released["mode"], "release", "{released}");
    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    conn.sent_nothing().await;
}

/// docs/28: a live agent run is the operator's to take over, so a desk holds it like any session. A
/// board run keeps the geometry its cohort started at, and a finished run has nothing left to size.
#[tokio::test]
async fn a_desk_holds_a_live_agent_run_and_not_a_board_run_or_a_finished_one() {
    let at = "01JNODE/fleet:01R";
    for (grant, state, held) in [
        (Some("Claude on dev"), "running", true),
        (Some("Claude on dev"), "exited", false),
        (None, "running", false),
    ] {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let mut run = pane(at, "fleet", None, "working");
        run["fleet"] = json!({
            "cohort": "c1", "grant": grant, "command": "make test", "state": state, "started_unix": 1
        });
        conn.greet(
            json!([node("01JNODE", "comingclean", true)]),
            json!([run]),
            "full",
            true,
        );
        until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
        let mut app = app(&client);
        bare(&mut app);

        app.match_view(Some(at), 120, 40);
        tokio::time::sleep(HUSH).await;
        app.match_view(Some(at), 120, 40);
        if held {
            let claimed = conn.op().await;
            assert_eq!(claimed["op"], "pane.size", "{grant:?} {state}");
            assert_eq!(claimed["at"], at);
            assert_eq!(claimed["mode"], "match");
        } else {
            conn.sent_nothing().await;
        }
    }
}

/// A pane being given back as the window moves on is nobody's op: neither its ack nor its refusal
/// is a sentence over the pane that was moved to, and it answers nothing the operator asked.
#[tokio::test]
async fn a_resize_that_worked_says_nothing_and_one_nobody_asked_for_never_does() {
    let at = "01JNODE/w1:p1";
    for (ok, menu) in [(true, false), (false, false), (true, true)] {
        let mut fake = Fake::start().await;
        let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
        let sent = if menu {
            shifted(&mut app, 'n');
            ch(&mut app, 'r');
            tap(&mut app, KeyCode::Enter);
            tap(&mut app, KeyCode::Enter);
            conn.op().await
        } else {
            app.match_view(Some(at), 120, 40);
            tokio::time::sleep(HUSH).await;
            app.match_view(Some(at), 120, 40);
            let claimed = conn.op().await;
            conn.send(
                json!({ "t": "managed", "rid": claimed["rid"], "op": "pane.size", "ok": true,
                "cols": 120, "rows": 40, "held": true, "matched": true, "lease": 1 }),
            );
            tokio::time::sleep(HUSH).await;
            let _ = painted(&mut app, 110, 24);
            app.match_view(None, 120, 40);
            let released = conn.op().await;
            assert_eq!(released["mode"], "release", "{released}");
            released
        };
        conn.send(
            json!({ "t": "managed", "rid": sent["rid"], "op": "pane.size", "ok": ok,
            "code": "herdr", "message": "no such pane" }),
        );
        tokio::time::sleep(HUSH).await;
        let screen = painted(&mut app, 110, 24);
        assert!(
            !screen.contains("pane.size"),
            "ok {ok}, from the menu {menu}:\n{screen}"
        );
    }
}

/// **A claim is an op, and an op can be refused.**
///
/// herdr allows one controller on a pane at a time and refuses the second outright (#21), so a
/// window asking for a pane something else is holding gets a refusal — and this client wrote the
/// claim down as a hold before the answer arrived. [`matching_step`] then declined to ask again,
/// because the only thing that would make it ask is a size it believed it already had: the strip
/// said the pane was held at the window's size, the pane was whatever the desk had left it at, and
/// nothing recovered it but the operator resizing by hand. The wasm desktop had the same defect
/// written the same way, and it is what the operator saw on 0.1.80.
///
/// The mutation that must fail: set `matching` when the claim is *sent* rather than when it is
/// answered, and the second claim never goes.
#[tokio::test]
async fn a_claim_the_node_refused_is_asked_again_rather_than_remembered_as_a_hold() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
    let at = "01JNODE/w1:p1";

    app.match_view(Some(at), 120, 40);
    conn.sent_nothing().await;
    app.match_view(Some(at), 120, 40);
    let claimed = conn.op().await;
    assert_eq!(claimed["mode"], "match", "{claimed}");

    conn.send(
        json!({ "t": "managed", "rid": claimed["rid"], "op": "pane.size", "ok": false,
                      "code": "herdr", "message": "pane already has an attached client" }),
    );
    tokio::time::sleep(HUSH).await;

    let screen = painted(&mut app, 110, 24);
    assert!(
        !screen.contains("holding"),
        "a refused claim was reported as a hold:\n{screen}"
    );

    // And the window asks again, because the pane is still the wrong size and the view has not
    // moved. This is the whole recovery: there is no re-measuring loop against what the node says
    // about the pane, and ADR 0013 point 2 is why there must not be one.
    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    let again = conn.op().await;
    assert_eq!(
        again["mode"], "match",
        "the window never asked again for a size it never got: {again}",
    );
    assert_eq!((&again["cols"], &again["rows"]), (&json!(120), &json!(40)));
}

/// **The node says when somebody else took a pane this window was holding** (ADR 0013, amended
/// 2026-10-30): a phone in a pocket reconnected and claimed it. This window stops saying it holds
/// the pane and does not take it straight back, which is two viewers alternating over it; it asks
/// again when the window or the pane moves.
///
/// The mutation that must fail: ignore `hold.lost`, and the size menu goes on offering to stop a
/// hold somebody else has replaced.
#[tokio::test]
async fn a_hold_somebody_else_took_is_not_taken_straight_back_and_is_asked_for_on_the_next_move() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;
    let at = "01JNODE/w1:p1";

    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    let claimed = conn.op().await;
    conn.send(
        json!({ "t": "managed", "rid": claimed["rid"], "op": "pane.size", "ok": true,
                      "held": true, "lease": 7 }),
    );
    tokio::time::sleep(HUSH).await;
    painted(&mut app, 110, 24);
    app.match_view(Some(at), 120, 40);

    conn.send(json!({ "t": "hold.lost", "pane": at, "lease": 7 }));
    pump(&mut app, &mut events, |e| matches!(e, Event::HoldLost { .. })).await;
    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    conn.sent_nothing().await;
    shifted(&mut app, 'n');
    ch(&mut app, 'r');
    let menu = painted(&mut app, 110, 24);
    assert!(
        !menu.contains("stop matching"),
        "a hold somebody else took is still offered to be stopped:\n{menu}"
    );
    tap(&mut app, KeyCode::Esc);

    app.match_view(Some(at), 130, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 130, 40);
    let again = conn.op().await;
    assert_eq!(
        again["mode"], "match",
        "the window moved and asked nothing: {again}"
    );
    assert_eq!(again["cols"], json!(130), "{again}");

    // And back to the size it lost, which is a move like any other.
    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    let mut back = conn.op().await;
    if back["mode"] == "release" {
        back = conn.op().await;
    }
    assert_eq!(
        (&back["mode"], &back["cols"]),
        (&json!("match"), &json!(120)),
        "{back}"
    );
}

/// **The ladder does not climb into the gap a claim leaves.**
///
/// Rung 2 asks the *terminal* to grow to the pane, and a matched pane is already the size of the
/// terminal — so the two are the same argument from both ends and running both is the ping-pong
/// ADR 0013 exists to have thought about. The claim is answered a round trip after it is sent, and
/// a window that reads that gap as "holding nothing" climbs the ladder inside it.
///
/// The mutation that must fail: gate the ladder on the hold alone, and the resize request goes.
#[tokio::test]
async fn the_ladder_does_not_ask_the_terminal_to_grow_while_a_claim_is_out() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
    let at = "01JNODE/w1:p1";

    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    let claimed = conn.op().await;
    assert_eq!(claimed["mode"], "match", "{claimed}");

    // Nothing has answered it yet, which is the whole of the window being tested.
    let mut display = Screen {
        cells: (80, 24),
        asked: Vec::new(),
    };
    app.fit(
        &mut display,
        Need { cols: 171, rows: 40 },
        Chrome { cols: 32, rows: 5 },
    );
    assert!(
        display.asked.is_empty(),
        "the window asked the terminal to grow to a pane it was in the middle of claiming: {:?}",
        display.asked,
    );
}

/// Rows and columns kept back from the pane are ones nothing draws in.
#[tokio::test]
async fn a_desk_asks_for_every_cell_it_draws_the_pane_in() {
    for (panes, border) in [(1, 0), (2, 2)] {
        let mut fake = Fake::start().await;
        let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;
        if panes == 2 {
            conn.send(json!({
                "t": "herd",
                "nodes": [node("01JNODE", "comingclean", true)],
                "panes": [
                    pane("01JNODE/w1:p1", "herdr", None, "idle"),
                    pane("01JNODE/w1:p2", "herdr", None, "idle")
                ]
            }));
            until(&mut events, |e| matches!(e, Event::Herd).then_some(())).await;
        }
        let mut screen = Screen {
            cells: (260, 75),
            asked: Vec::new(),
        };
        painted(&mut app, 260, 75);
        kampr_tui::fit(&mut app, &mut screen);
        tokio::time::sleep(HUSH).await;
        kampr_tui::fit(&mut app, &mut screen);
        let claimed = conn.op().await;
        let at = claimed["at"].as_str().expect("a pane");
        let rect = app.layout.pane(at).expect("the pane on screen").rect;
        assert_eq!(
            (&claimed["cols"], &claimed["rows"]),
            (&json!(rect.width - border), &json!(rect.height - border)),
            "{panes} on screen: {claimed}"
        );
    }
}

/// A terminal that reports its size and records what it was asked to become.
struct Screen {
    cells: (u16, u16),
    asked: Vec<(u16, u16)>,
}

impl Display for Screen {
    fn cells(&mut self) -> Option<(u16, u16)> {
        Some(self.cells)
    }
    fn host(&mut self) -> Option<String> {
        Some("fake 1.0".into())
    }
    fn largest(&mut self) -> Option<(u16, u16)> {
        Some((300, 80))
    }
    fn request(&mut self, cols: u16, rows: u16) {
        self.asked.push((cols, rows));
    }
    fn settle(&mut self, _was: (u16, u16)) -> Option<(u16, u16)> {
        None
    }
}

/// **And it gives up rather than asking for ever.** A pane that keeps refusing is one something
/// else is holding, and a claim every quarter second is a hot loop against herdr rather than a
/// recovery. The window stops asking about that pane at that size until one of them moves.
#[tokio::test]
async fn a_claim_refused_over_and_over_stops_being_asked_for() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
    let at = "01JNODE/w1:p1";

    for _ in 0..3 {
        app.match_view(Some(at), 120, 40);
        tokio::time::sleep(HUSH).await;
        app.match_view(Some(at), 120, 40);
        let claimed = conn.op().await;
        assert_eq!(claimed["mode"], "match", "{claimed}");
        conn.send(
            json!({ "t": "managed", "rid": claimed["rid"], "op": "pane.size", "ok": false,
                          "code": "herdr", "message": "pane already has an attached client" }),
        );
        tokio::time::sleep(HUSH).await;
        let _ = painted(&mut app, 110, 24);
    }

    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    conn.sent_nothing().await;

    // A window the operator dragged is a different question, and it is asked.
    app.match_view(Some(at), 140, 44);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 140, 44);
    let moved = conn.op().await;
    assert_eq!(moved["mode"], "match", "{moved}");
    assert_eq!((&moved["cols"], &moved["rows"]), (&json!(140), &json!(44)));
}

/// **A socket dying is how a matched hold ends** (ADR 0013 point 1): the node lets the lease go and
/// puts the pane back the moment this client stops answering, which is what
/// `a_matched_pane_is_put_back_when_the_socket_holding_it_stops_answering` proves from the node's
/// end. So a reconnect arrives at a pane that is no longer held.
///
/// This client remembered it anyway, and [`matching_step`] declines a target it believes it already
/// holds — so a desk-sized window came back showing the pane at its own small geometry, the strip
/// still said it was holding it, and the menu offered to *stop* a hold nobody had. Rule 3 wants the
/// hold visible wherever it is held; that made it visible where it was not.
///
/// The mutation that must fail: leave `matching` standing across `Event::Disconnected`, and the
/// second claim never goes.
#[tokio::test]
async fn a_reconnect_claims_the_pane_again_rather_than_believing_it_still_holds_one() {
    let mut fake = Fake::start().await;
    let (_client, _events, mut conn, mut app) = desk(&mut fake).await;
    let at = "01JNODE/w1:p1";

    app.match_view(Some(at), 120, 40);
    conn.sent_nothing().await;
    app.match_view(Some(at), 120, 40);
    let claimed = conn.op().await;
    assert_eq!(claimed["mode"], "match", "{claimed}");

    app.absorb(&Event::Disconnected {
        reason: "the wifi went".to_string(),
    });

    app.match_view(Some(at), 120, 40);
    tokio::time::sleep(HUSH).await;
    app.match_view(Some(at), 120, 40);
    let again = conn.op().await;
    assert_eq!(
        again["mode"], "match",
        "the pane was never claimed again after the socket came back: {again}",
    );
    assert_eq!((&again["cols"], &again["rows"]), (&json!(120), &json!(40)));
}

/// **The refusal that is a question, not an outcome.**
///
/// herdr will not close a workspace that still has linked worktree workspaces open — the group
/// goes together or nothing does (#514) — so the node counts what would go and refuses with
/// `workspace_group_close_required`. Every other refusal ends the op; this one has to re-open,
/// carrying the node's count, because the operator has a real second choice to make and no way to
/// express it otherwise: `group` is not on the menu and never will be.
#[tokio::test]
async fn a_workspace_that_owns_worktrees_re_asks_instead_of_reporting_a_failure() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;

    shifted(&mut app, 'd');
    tap(&mut app, KeyCode::Enter);

    let sent = conn.op().await;
    assert_eq!(sent["op"], "close");
    assert!(
        sent.get("group").is_none_or(|g| g == false),
        "the first close must never take the group unasked: {sent}"
    );
    let at = sent["at"].clone();

    let counted = "closing this workspace closes 3 workspaces — it and the 2 worktree workspaces \
                   herdr linked to it, which cannot be closed separately";
    conn.send(json!({
        "t": "managed", "rid": sent["rid"], "op": "close", "ok": false,
        "code": "workspace_group_close_required", "message": counted
    }));
    conn.send(json!({
        "t": "error", "code": "workspace_group_close_required", "message": counted, "pane": null
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Error(_))).await;

    let asked = painted(&mut app, 100, 20);
    assert!(
        asked.contains("3 workspaces"),
        "the operator decides with the node's count in front of them:\n{asked}"
    );
    assert!(
        !asked.contains("was refused"),
        "a question is not a failure notice:\n{asked}"
    );

    tap(&mut app, KeyCode::Enter);
    let group = conn.op().await;
    assert_eq!(group["op"], "close");
    assert_eq!(group["at"], at, "the second ask closes what the first one named");
    assert_eq!(
        group["group"], true,
        "and it is the only thing that changed: {group}"
    );
}

/// **`/ ? n N` were bound to nothing at all**, and that was honest: there was no search to give
/// them. `pane.read recent` caps at 1000 rows with no offset, so every answer this client could
/// have produced was about a window rather than about the pane — and the node can now search the
/// whole scrollback through `pane.copy_search` (#511).
///
/// What this asserts is the round trip: the query leaves as a frame, the answer comes back as one,
/// and the operator is taken to the match rather than told about it. `total` beyond the listed
/// matches is the case that matters most for the wording — a search of four hundred rows says four
/// hundred, and steps through the ones it was handed.
#[tokio::test]
async fn a_search_goes_to_the_node_and_lands_the_operator_on_the_match() {
    let mut fake = Fake::start().await;
    let (_client, mut events, mut conn, mut app) = desk(&mut fake).await;

    // Copy mode, which is where herdr puts its own search grammar and where these four keys have
    // always been bound (#290).
    app.press(PREFIX);
    ch(&mut app, '[');
    ch(&mut app, '/');
    let typing = painted(&mut app, 100, 20);
    assert!(typing.contains("find ·"), "the prompt is on screen:\n{typing}");

    typed(&mut app, "needle");
    tap(&mut app, KeyCode::Enter);

    let sent = conn.frame("find").await;
    assert_eq!(sent["query"], "needle", "{sent}");
    assert_eq!(
        sent["backward"], false,
        "`/` searches the way a pager's does: {sent}"
    );

    let pane = sent["pane"].as_str().expect("a pane").to_string();
    conn.send(json!({
        "t": "find", "pane": pane, "query": "needle", "total": 400, "current": 0,
        "matches": [
            { "from_bottom": 2500, "col": 4, "end_from_bottom": 2500, "end_col": 10, "text": "deep needle here" },
            { "from_bottom": 12, "col": 0, "end_from_bottom": 12, "end_col": 6, "text": "shallow needle" }
        ]
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Found { .. })).await;

    let landed = painted(&mut app, 100, 20);
    assert!(
        landed.contains("1 of 400"),
        "the count is herdr's, not the listed rows':\n{landed}"
    );
    assert!(
        landed.contains("deep needle here"),
        "and the row it matched is shown, even at a depth this client may not hold:\n{landed}"
    );

    ch(&mut app, 'n');
    let stepped = painted(&mut app, 100, 20);
    assert!(
        stepped.contains("2 of 400") && stepped.contains("shallow needle"),
        "`n` steps to the next match:\n{stepped}"
    );
}

/// **A node with no `find` verb gets no find prompt.**
///
/// Every other verb on this wire is fire-and-forget, and an unknown `t` being ignored is exactly
/// what makes a newer client safe against an older node. `find` is the exception: it owes an
/// answer, so a client that opened a prompt, took a query and sent it would then wait for a frame
/// that never arrives — with nothing on screen to say why. The phones this ships to update on
/// their own schedule, so a client newer than its node is the ordinary case.
#[tokio::test]
async fn a_node_that_cannot_search_is_told_apart_from_one_that_found_nothing() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet_with(
        json!([node("01JNODE", "comingclean", true)]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        "full",
        true,
        false,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    app.press(PREFIX);
    ch(&mut app, '[');
    ch(&mut app, '/');

    let said = painted(&mut app, 100, 20);
    assert!(
        said.contains("older than this client"),
        "the reason is said, not left to a prompt that never answers:\n{said}"
    );
    assert!(
        !said.contains("↵ search"),
        "and no prompt is opened at all:\n{said}"
    );
}

/// A finish read at this desk is read everywhere: the node keeps it and publishes the pane as
/// `idle`, which is what takes it off the phone. herdr's own `done` is not this client's to clear.
#[tokio::test]
async fn focusing_a_finished_pane_tells_the_node_which_finish_was_read() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut finished = pane("01JNODE/w1:p1", "herdr", Some("claude"), "done");
    finished["updated_at"] = json!("2026-10-14T09:00:00Z");
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([finished]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;

    let _app = app(&client);

    let read = conn.frame("done.read").await;
    assert_eq!(read["pane"], "01JNODE/w1:p1");
    assert_eq!(read["at"], "2026-10-14T09:00:00Z");
}

/// The mosaic is the focused pane's whole tab, and a finish in any cell of it is on the screen.
#[tokio::test]
async fn every_finished_pane_on_the_screen_is_read_not_only_the_focused_one() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([
            pane("01JNODE/w1:p1", "herdr", Some("claude"), "done"),
            pane("01JNODE/w1:p2", "herdr", Some("claude"), "done"),
        ]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;

    let _app = app(&client);

    let mut read = HashSet::new();
    for _ in 0..2 {
        read.insert(
            conn.frame("done.read").await["pane"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    assert_eq!(
        read,
        HashSet::from(["01JNODE/w1:p1".to_string(), "01JNODE/w1:p2".to_string()])
    );
}

fn kept(id: &str) -> Value {
    json!({
        "id": id, "node_id": id.split('/').next().unwrap(), "provider": "native",
        "detached": true, "cwd": "/home/dbrain", "agent_status": "idle", "rows": 4, "cols": 12
    })
}

/// A node with herdr off is a Kampr machine and nothing else: the menu offers what it can make and
/// says nothing about a herdr it does not have.
#[tokio::test]
async fn a_node_with_herdr_off_is_offered_kampr_sessions_and_nothing_of_herdr() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(
        json!([{ "id": "01JNODE", "name": "shed", "kind": "local", "online": false,
                 "reachable": true, "native": true, "herdr": false }]),
        json!([kept("01JNODE/n:s1")]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 'n');
    let menu = painted(&mut app, 110, 24);
    assert!(menu.contains("kampr"), "{menu}");
    for herdr in ["herdr", "layout", "zoom", "focus", "on desk"] {
        assert!(
            !menu.contains(herdr),
            "{herdr} offered on a node with herdr off:\n{menu}"
        );
    }
    app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    shifted(&mut app, 'n');
    ch(&mut app, 'p');
    typed(&mut app, "claude");
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(
        (&sent["op"], &sent["node"]),
        (&json!("native.create"), &json!("01JNODE"))
    );
}

/// Kampr's own session is the first thing made, and herdr's workspace, tab and worktree come after
/// it on a node that has both.
#[tokio::test]
async fn a_kampr_session_leads_the_menu_where_herdr_is_on_too() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([{ "id": "01JNODE", "name": "comingclean", "kind": "local", "online": true,
                 "native": true, "herdr": true }]),
        json!([pane("01JNODE/w1:p1", "work", None, "idle")]),
        "full",
        true,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    bare(&mut app);

    shifted(&mut app, 'n');
    let menu = painted(&mut app, 110, 24);
    let line = |word: &str| {
        menu.lines()
            .position(|l| l.contains(word))
            .unwrap_or_else(|| panic!("no {word}:\n{menu}"))
    };
    assert!(
        line("session Kampr keeps") < line("a new herdr workspace"),
        "{menu}"
    );
    assert!(line("session Kampr keeps") < line("divide this pane"), "{menu}");
    let _ = conn;
}

fn in_space(id: &str, space: &str, tab: &str) -> Value {
    let node = id.split('/').next().unwrap();
    let mut pane = kept(id);
    pane["workspace"] = json!(space);
    pane["workspace_id"] = json!(format!("{node}/kw:{space}"));
    pane["tab"] = json!("1");
    pane["tab_id"] = json!(format!("{node}/{tab}"));
    pane
}

async fn kampr_desk(
    fake: &mut Fake,
    herdr: bool,
    panes: Value,
) -> (tokio::sync::broadcast::Receiver<Event>, Conn, App) {
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let mut app = app(&client);
    conn.greet(
        json!([{ "id": "01JNODE", "name": "shed", "kind": "local", "online": herdr,
                 "reachable": true, "native": true, "herdr": herdr }]),
        panes,
        "full",
        true,
    );
    pump(&mut app, &mut events, |e| matches!(e, Event::Prefs { .. })).await;
    bare(&mut app);
    conn.send(json!({
        "t": "caps", "node": "01JNODE", "agent_kinds": if herdr { json!(["claude", "goose"]) } else { json!([]) },
        "native_agents": ["claude", "codex"], "sessions": []
    }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Caps(_))).await;
    (events, conn, app)
}

/// The operator: *"let's go full kampr and herdr is the help you migrate/test it out piece"*. A
/// machine with herdr off makes workspaces, agents and worktrees of Kampr's own, and none of what
/// it sends asks for herdr.
#[tokio::test]
async fn a_herdr_off_machine_makes_kampr_workspaces_agents_and_worktrees() {
    let mut fake = Fake::start().await;
    let (_events, mut conn, mut app) =
        kampr_desk(&mut fake, false, json!([in_space("01JNODE/n:s1", "api", "k:s1")])).await;

    shifted(&mut app, 'n');
    let menu = painted(&mut app, 110, 30);
    assert!(!menu.contains("herdr"), "{menu}");
    ch(&mut app, 'a');
    let agents = painted(&mut app, 110, 30);
    assert!(agents.contains("codex") && !agents.contains("goose"), "{agents}");
    ch(&mut app, '1');
    let sent = conn.op().await;
    // A node up to 0.1.165 splits whatever `at` names, and this says it starts on its own.
    assert_eq!(
        (&sent["op"], &sent["kind"], &sent["node"], &sent["cwd"]),
        (
            &json!("agent.start"),
            &json!("claude"),
            &json!("01JNODE"),
            &json!("/home/dbrain")
        ),
        "{sent}"
    );
    assert_eq!(sent["workspace"], "kw:api", "{sent}");
    assert!(
        sent.get("at").is_none() && sent.get("provider").is_none(),
        "{sent}"
    );

    shifted(&mut app, 'n');
    ch(&mut app, 'w');
    typed(&mut app, "web");
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(
        (&sent["op"], &sent["node"], &sent["label"]),
        (&json!("workspace.create"), &json!("01JNODE"), &json!("web")),
        "{sent}"
    );
    assert!(sent.get("provider").is_none(), "{sent}");

    shifted(&mut app, 'n');
    ch(&mut app, 't');
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(
        (&sent["op"], &sent["at"]),
        (&json!("tab.create"), &json!("01JNODE/kw:api")),
        "{sent}"
    );

    shifted(&mut app, 'n');
    ch(&mut app, 'g');
    ch(&mut app, 'c');
    typed(&mut app, "fix-login");
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(
        (&sent["op"], &sent["branch"], &sent["at"]),
        (
            &json!("worktree.create"),
            &json!("fix-login"),
            &json!("01JNODE/n:s1")
        ),
        "{sent}"
    );
    assert!(sent.get("provider").is_none(), "{sent}");
}

/// Where herdr is on too, Kampr's rows keep the plain keys and herdr's are the extra, and every op
/// a herdr row makes says so: a node routes an op with no target to Kampr.
#[tokio::test]
async fn herdrs_rows_are_the_extra_and_ask_for_herdr_by_name() {
    let mut fake = Fake::start().await;
    let (_events, mut conn, mut app) = kampr_desk(
        &mut fake,
        true,
        json!([pane("01JNODE/w1:p1", "work", None, "idle")]),
    )
    .await;

    shifted(&mut app, 'n');
    let menu = painted(&mut app, 110, 30);
    let line = |word: &str| {
        menu.lines()
            .position(|l| l.contains(word))
            .unwrap_or_else(|| panic!("no {word}:\n{menu}"))
    };
    assert!(
        line("a new Kampr workspace") < line("a new herdr workspace"),
        "{menu}"
    );

    ch(&mut app, 'W');
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(
        (&sent["op"], &sent["provider"]),
        (&json!("workspace.create"), &json!("herdr")),
        "{sent}"
    );

    shifted(&mut app, 'n');
    ch(&mut app, 'w');
    tap(&mut app, KeyCode::Enter);
    let sent = conn.op().await;
    assert_eq!(sent["op"], "workspace.create", "{sent}");
    assert!(sent.get("provider").is_none(), "{sent}");

    shifted(&mut app, 'n');
    ch(&mut app, 'A');
    ch(&mut app, '2');
    let sent = conn.op().await;
    assert_eq!(
        (&sent["op"], &sent["kind"], &sent["at"], &sent["provider"]),
        (
            &json!("agent.start"),
            &json!("goose"),
            &json!("01JNODE/w1:p1"),
            &json!("herdr")
        ),
        "{sent}"
    );
}
