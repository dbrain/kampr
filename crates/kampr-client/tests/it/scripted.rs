//! A node scripted frame by frame.
//!
//! The client is written against `04-wire-protocol.md` and never against herdr, so the honest
//! counterpart for it is a server that says exactly what that document says a node may say — in
//! the orders and shapes a real one is hard to provoke into. `node.rs` beside this drives the
//! real node for the handshake and the greeting; this drives the rules.

use futures_util::{SinkExt, StreamExt};
use kampr_client::{Client, ConvoUpdate, Event, Policy, Role, Session, Via};
use kampr_core::Backoff;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const BEAT: Duration = Duration::from_secs(2);

struct Conn {
    to_client: mpsc::UnboundedSender<Message>,
    from_client: mpsc::UnboundedReceiver<String>,
    extensions: Option<String>,
}

impl Conn {
    fn send(&self, frame: Value) {
        self.to_client
            .send(Message::text(frame.to_string()))
            .expect("the scripted node still has a client");
    }

    fn close(&self) {
        let _ = self.to_client.send(Message::Close(None));
    }

    async fn recv(&mut self) -> Value {
        let text = tokio::time::timeout(BEAT, self.from_client.recv())
            .await
            .expect("the client sent nothing")
            .expect("the client hung up");
        serde_json::from_str(&text).expect("the client sent JSON")
    }

    /// The three greeting frames, in the order the protocol names them.
    fn greet(&self, nodes: Value, panes: Value) {
        self.send(json!({
            "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "scripted",
            "build": "0.1.29", "role": "full",
            "caps": { "push": false, "scrollback": true, "conversation": true, "manage": true }
        }));
        self.send(json!({ "t": "herd", "nodes": nodes, "panes": panes }));
        self.send(json!({ "t": "prefs", "panes": {} }));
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
                    // The node echoes the token subprotocol back verbatim, and a client that is
                    // offered nothing back has no way to tell a node from anything else on the
                    // port. The fake does what the node does.
                    let mut offered = None;
                    let mut extensions = None;
                    let accepted = tokio_tungstenite::accept_hdr_async(
                        stream,
                        #[allow(clippy::result_large_err)]
                        |request: &Request, mut response: Response| {
                            offered = request.headers().get("sec-websocket-protocol").cloned();
                            extensions = request
                                .headers()
                                .get("sec-websocket-extensions")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string);
                            if let Some(protocol) = offered.clone() {
                                response.headers_mut().insert("sec-websocket-protocol", protocol);
                            }
                            Ok(response)
                        },
                    )
                    .await;
                    let Ok(socket) = accepted else { return };
                    let (mut sink, mut source) = socket.split();
                    let (to_client, mut outbox) = mpsc::unbounded_channel::<Message>();
                    let (inbox, from_client) = mpsc::unbounded_channel::<String>();
                    if conns
                        .send(Conn {
                            to_client,
                            from_client,
                            extensions,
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
                            && inbox.send(text.to_string()).is_err()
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

async fn next(events: &mut tokio::sync::broadcast::Receiver<Event>) -> Event {
    tokio::time::timeout(BEAT, events.recv())
        .await
        .expect("no event arrived")
        .expect("the event stream ended")
}

/// Waits for the event `want` matches, failing rather than hanging if something else arrives.
async fn until<T>(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    want: impl Fn(Event) -> Option<T>,
) -> T {
    for _ in 0..64 {
        if let Some(found) = want(next(events).await) {
            return found;
        }
    }
    panic!("the event never arrived");
}

fn node(id: &str, name: &str) -> Value {
    json!({ "id": id, "name": name, "kind": "local", "online": true })
}

fn pane(id: &str, node_id: &str) -> Value {
    json!({ "id": id, "node_id": node_id, "rows": 4, "agent_status": "idle" })
}

fn run(style: u32, text: &str, link: Option<u32>) -> Value {
    match link {
        Some(l) => json!({ "s": style, "x": text, "l": l }),
        None => json!({ "s": style, "x": text }),
    }
}

#[tokio::test]
async fn the_greeting_is_three_frames_and_the_first_prefs_is_not_a_write_ack() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));

    assert!(matches!(next(&mut events).await, Event::Connected(_)));
    assert!(matches!(next(&mut events).await, Event::Herd));
    assert!(
        matches!(next(&mut events).await, Event::Prefs { greeting: true }),
        "the third greeting frame arrives unasked and is not the answer to a write"
    );

    assert!(client.write_prefs("01JNODE/w1:p1", json!({ "zoom": 1.6 })));
    assert_eq!(conn.recv().await["t"], "prefs");
    conn.send(json!({ "t": "prefs", "panes": { "01JNODE/w1:p1": { "zoom": 1.6 } } }));
    assert!(
        matches!(next(&mut events).await, Event::Prefs { greeting: false }),
        "a prefs frame after the greeting is the answer to a write"
    );
    assert_eq!(client.state().prefs["01JNODE/w1:p1"]["zoom"], json!(1.6));
}

/// A terminal on a hotel's Wi-Fi is the same paid-for link a phone is. The fake agrees to nothing,
/// so the greeting that follows is also the client falling back to plain text.
#[tokio::test]
async fn the_client_offers_compression_and_still_reads_a_node_that_declines_it() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    let offered = conn.extensions.clone().unwrap_or_default();
    assert!(offered.starts_with("permessage-deflate"), "offered {offered:?}");
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    assert!(matches!(next(&mut events).await, Event::Connected(_)));
}

const PASTED: &str = "01JNODE/w1:p1";

async fn greeted(chunks: bool) -> (Fake, Client, Conn, tokio::sync::broadcast::Receiver<Event>) {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.send(json!({
        "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "scripted",
        "build": "0.1.29", "role": "full", "caps": { "paste.chunk": chunks }
    }));
    until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;
    (fake, client, conn, events)
}

/// A file goes up only as the node asks for it, so a keystroke waits behind the chunks in flight
/// and never the file; a node that does not say it takes chunks is sent the one frame.
#[tokio::test]
async fn a_file_goes_up_in_the_chunks_the_node_asks_for() {
    use base64::Engine;
    let bytes: Vec<u8> = (0..60_000u32).map(|n| (n % 251) as u8).collect();
    let whole = base64::engine::general_purpose::STANDARD.encode(&bytes);
    for (chunks, quiet) in [(false, false), (false, true), (true, false), (true, true)] {
        let (_fake, client, mut conn, _events) = greeted(chunks).await;
        assert!(match quiet {
            true => client.hand_over(PASTED, &bytes, "shot", "c1"),
            false => client.paste(PASTED, &bytes, "shot"),
        });
        let first = conn.recv().await;
        assert_eq!(first.get("typed").cloned().unwrap_or(json!(true)), json!(!quiet));
        assert_eq!(first["id"], if quiet { json!("c1") } else { Value::Null });
        if !chunks {
            assert_eq!((&first["t"], &first["b64"]), (&json!("paste"), &json!(whole)));
            continue;
        }
        assert_eq!(
            (&first["t"], &first["size"]),
            (&json!("paste.open"), &json!(whole.len()))
        );
        client.typed(PASTED, "ahead");
        assert_eq!(
            conn.recv().await["t"],
            "input",
            "a chunk went before it was asked for"
        );
        let mut sent = String::new();
        while sent.len() < whole.len() {
            conn.send(json!({ "t": "paste.more", "rid": first["rid"], "n": 1 }));
            let chunk = conn.recv().await;
            assert_eq!(chunk["t"], "paste.chunk", "{chunk}");
            sent += chunk["b64"].as_str().unwrap();
        }
        assert_eq!(sent, whole);
        conn.send(json!({ "t": "paste.more", "rid": first["rid"], "n": 1 }));
        client.typed(PASTED, "after");
        assert_eq!(conn.recv().await["t"], "input");
    }
}

#[tokio::test]
async fn a_file_the_node_refuses_or_the_socket_dies_under_goes_no_further() {
    let bytes = vec![7u8; 60_000];
    let (_fake, client, mut conn, _events) = greeted(true).await;
    client.paste(PASTED, &bytes, "shot");
    let rid = conn.recv().await["rid"].clone();
    conn.send(json!({ "t": "paste.stop", "rid": rid }));
    conn.send(json!({ "t": "paste.more", "rid": rid, "n": 2 }));
    client.ping(1);
    assert_eq!(
        conn.recv().await["t"],
        "ping",
        "a refused file went on being sent"
    );

    let (mut fake, client, mut conn, mut events) = greeted(true).await;
    client.paste(PASTED, &bytes, "typed");
    client.hand_over(PASTED, &bytes, "held", "c1");
    for _ in 0..2 {
        assert_eq!(conn.recv().await["t"], "paste.open");
    }
    conn.close();
    let (mut typed, mut held) = (false, false);
    while !(typed && held) {
        match next(&mut events).await {
            Event::Error(failure) => {
                assert_eq!(failure.pane.as_deref(), Some(PASTED));
                typed = true;
            }
            Event::Pasted(answer) => {
                assert_eq!(answer.id.as_deref(), Some("c1"));
                assert!(answer.refused.is_some());
                held = true;
            }
            _ => {}
        }
    }
    let mut again = fake.accept().await;
    again.greet(json!([]), json!([]));
    again.send(json!({ "t": "paste.more", "rid": 1, "n": 4 }));
    assert!(
        tokio::time::timeout(Duration::from_millis(300), again.from_client.recv())
            .await
            .is_err(),
        "a dead socket's file went up the next one"
    );
}

/// The last chunk leaving is not the node having the file, and the tile waits for that.
#[tokio::test]
async fn a_file_that_went_up_whole_is_lost_with_its_socket_unless_the_node_answered() {
    for answered in [false, true] {
        let (_fake, client, mut conn, mut events) = greeted(true).await;
        client.hand_over(PASTED, &[7u8; 300], "held", "c1");
        let rid = conn.recv().await["rid"].clone();
        conn.send(json!({ "t": "paste.more", "rid": rid, "n": 4 }));
        assert_eq!(conn.recv().await["t"], "paste.chunk");
        if answered {
            conn.send(json!({ "t": "pasted", "pane": PASTED, "id": "c1", "path": "/p/a", "text": "/p/a " }));
        }
        client.ping(1);
        assert_eq!(conn.recv().await["t"], "ping");
        if answered {
            while !matches!(next(&mut events).await, Event::Pasted(_)) {}
        }
        conn.close();
        while !matches!(next(&mut events).await, Event::Disconnected { .. }) {}
        let mut refused = false;
        while let Ok(event) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
            if let Ok(Event::Pasted(answer)) = event {
                refused = answer.refused.is_some() && answer.id.as_deref() == Some("c1");
            }
        }
        assert_eq!(refused, !answered, "answered: {answered}");
    }
}

#[tokio::test]
async fn an_unknown_t_is_ignored_rather_than_an_error() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;

    conn.send(json!({ "t": "weather.report", "pane": "01JNODE/w1:p1", "sky": "clear" }));
    conn.send(json!({ "t": "herd.patch", "added": { "panes": [pane("01JNODE/w1:p1", "01JNODE")] } }));

    match next(&mut events).await {
        Event::Herd => {}
        other => panic!("an unknown `t` produced {other:?} instead of being ignored"),
    }
    assert_eq!(client.state().herd.panes.len(), 1, "the socket carried on");
}

#[tokio::test]
async fn an_unrecognised_error_code_renders_its_message() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));

    // A hub forwards a peer's codes verbatim, so a newer peer's code reaches a client that has
    // never heard of it — and the message beside it is the whole diagnosis.
    conn.send(json!({
        "t": "error", "code": "the_flux_capacitor_is_unavailable",
        "message": "this pane needs 1.21 gigawatts", "pane": "01JNODE/w1:p1"
    }));
    let failure = until(&mut events, |e| match e {
        Event::Error(f) => Some(f),
        _ => None,
    })
    .await;
    assert_eq!(failure.code, "the_flux_capacitor_is_unavailable");
    assert_eq!(failure.message, "this pane needs 1.21 gigawatts");
    assert_eq!(failure.pane.as_deref(), Some("01JNODE/w1:p1"));

    // And the connection is unharmed by a code it could not name.
    conn.send(json!({ "t": "pong", "n": 9 }));
    assert!(matches!(next(&mut events).await, Event::Pong { n: 9 }));
}

#[tokio::test]
async fn role_changes_the_role_without_throwing_the_herd_away() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "scripted"), node("01JPEER", "laptop")]),
        json!([pane("01JNODE/w1:p1", "01JNODE"), pane("01JPEER/w1:p1", "01JPEER")]),
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    assert_eq!(client.state().role, Role::Full);

    conn.send(json!({ "t": "role", "role": "readonly" }));
    let role = until(&mut events, |e| match e {
        Event::Role(role) => Some(role),
        _ => None,
    })
    .await;

    assert_eq!(role, Role::Readonly);
    let state = client.state();
    assert_eq!(state.role, Role::Readonly);
    assert!(!state.role.writes(), "write affordances gate on this");
    assert_eq!(
        state.herd.nodes.len(),
        2,
        "a permission change is not a second greeting and must not cost the herd"
    );
    assert_eq!(state.herd.panes.len(), 2);
    assert!(state.hello.is_some(), "nor the greeting it arrived with");
}

#[tokio::test]
async fn visits_merge_as_they_come_and_a_reconnect_drops_the_ones_forgotten() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    conn.send(
        json!({ "t": "visits", "at": { "01JNODE/w1:p1": 10, "01JNODE/w1:p2": 20 }, "rests": [[1, 5]] }),
    );
    conn.send(json!({ "t": "visits", "at": { "01JNODE/w1:p1": 30 } }));
    let visited = |e| matches!(e, Event::Visits).then_some(());
    until(&mut events, visited).await;
    until(&mut events, visited).await;
    let held = |client: &Client| {
        let mut held: Vec<(String, i64)> = client.state().visits.clone().into_iter().collect();
        held.sort();
        held
    };
    let (one, two) = ("01JNODE/w1:p1".to_string(), "01JNODE/w1:p2".to_string());
    assert_eq!(held(&client), [(one.clone(), 30), (two, 20)]);
    assert_eq!(client.state().rests, [(1, 5)]);
    conn.send(json!({ "t": "visits", "at": {}, "rests": [[1, 5], [30, 90]] }));
    until(&mut events, visited).await;
    assert_eq!(client.state().rests, [(1, 5), (30, 90)]);

    assert!(client.visit(&one));
    let sent = conn.recv().await;
    assert_eq!(
        (&sent["t"], &sent["op"], &sent["at"]),
        (&json!("manage"), &json!("herd.visit"), &json!(one))
    );
    conn.send(json!({ "t": "managed", "op": "herd.visit", "ok": true, "rid": sent["rid"] }));
    conn.send(json!({ "t": "pong", "n": 1 }));
    loop {
        match next(&mut events).await {
            Event::Managed(ack) => panic!("a visit's ack was news: {ack:?}"),
            Event::Pong { .. } => break,
            _ => {}
        }
    }

    conn.close();
    let conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    conn.send(json!({ "t": "visits", "at": { "01JNODE/w1:p1": 30 } }));
    until(&mut events, visited).await;
    assert_eq!(held(&client), [(one, 30)]);
    assert!(client.state().rests.is_empty());
}

#[tokio::test]
async fn a_herd_patch_removes_a_node_and_not_only_a_pane() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "scripted"), node("01JPEER", "laptop")]),
        json!([pane("01JNODE/w1:p1", "01JNODE"), pane("01JPEER/w1:p1", "01JPEER")]),
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;

    conn.send(json!({ "t": "herd.patch", "removed_ids": ["01JPEER"] }));
    until(&mut events, |e| matches!(e, Event::Herd).then_some(())).await;

    let state = client.state();
    assert!(
        state.herd.node("01JPEER").is_none(),
        "a patch carries nodes as well as panes, or an outage is invisible"
    );
    assert_eq!(state.herd.nodes.len(), 1);
    assert!(
        state.herd.pane("01JPEER/w1:p1").is_none(),
        "a node that left takes its panes with it"
    );
    assert!(state.herd.pane("01JNODE/w1:p1").is_some());
}

#[tokio::test]
async fn links_replace_on_a_reset_and_append_on_a_patch() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let conn = fake.accept().await;
    let id = "01JNODE/w1:p1";
    conn.greet(json!([node("01JNODE", "scripted")]), json!([pane(id, "01JNODE")]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;

    conn.send(json!({
        "t": "grid.reset", "pane": id, "cols": 8, "rows": 1,
        "rows_data": [ { "row": 0, "runs": [ run(0, "one", Some(0)) ] } ],
        "cursor": { "col": 0, "row": 0, "visible": true },
        "links": ["https://one.example", "https://two.example"]
    }));
    until(&mut events, |e| matches!(e, Event::Grid { .. }).then_some(())).await;
    assert_eq!(
        client.state().pane(id).unwrap().links(),
        [
            "https://one.example".to_string(),
            "https://two.example".to_string()
        ]
    );

    // A patch carries only the entries discovered since the last message.
    conn.send(json!({
        "t": "grid.patch", "pane": id,
        "rows": [ { "row": 0, "runs": [ run(0, "two", Some(2)) ] } ],
        "cursor": { "col": 3, "row": 0, "visible": true },
        "links": ["https://three.example"]
    }));
    until(&mut events, |e| matches!(e, Event::Grid { .. }).then_some(())).await;
    {
        let state = client.state();
        let pane = state.pane(id).unwrap();
        assert_eq!(pane.links().len(), 3, "a patch appends to the table");
        assert_eq!(pane.link(2), Some("https://three.example"));
        assert_eq!(pane.link(0), Some("https://one.example"));
    }

    // A reset carries the whole table. Appending it instead puts every later id out by the
    // length of the previous one, which resolves a link to the WRONG URL rather than failing.
    conn.send(json!({
        "t": "grid.reset", "pane": id, "cols": 8, "rows": 1,
        "rows_data": [ { "row": 0, "runs": [ run(0, "new", Some(0)) ] } ],
        "cursor": { "col": 0, "row": 0, "visible": true },
        "links": ["https://after-the-reset.example"]
    }));
    until(&mut events, |e| matches!(e, Event::Grid { .. }).then_some(())).await;
    let state = client.state();
    let pane = state.pane(id).unwrap();
    assert_eq!(pane.links().len(), 1, "a reset replaces the table");
    assert_eq!(pane.link(0), Some("https://after-the-reset.example"));
}

#[tokio::test]
async fn a_reconnect_keeps_the_cached_grid_marked_stale_and_swaps_on_the_reset() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let id = "01JNODE/w1:p1";
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([pane(id, "01JNODE")]));
    until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;
    assert!(client.watch(id, false, false));
    assert_eq!(conn.recv().await["t"], "watch");
    conn.send(json!({
        "t": "grid.reset", "pane": id, "cols": 5, "rows": 1,
        "rows_data": [ { "row": 0, "runs": [ run(0, "first", None) ] } ],
        "cursor": { "col": 0, "row": 0, "visible": true }, "links": []
    }));
    until(&mut events, |e| matches!(e, Event::Grid { .. }).then_some(())).await;
    assert_eq!(text(&client.state(), id), "first");

    conn.close();
    until(&mut events, |e| {
        matches!(e, Event::Disconnected { .. }).then_some(())
    })
    .await;
    {
        let state = client.state();
        let pane = state.pane(id).unwrap();
        assert!(pane.stale(), "what is on screen is no longer known to be true");
        assert!(state.herd.stale);
        assert_eq!(
            pane.rows()[0].iter().map(|c| c.ch).collect::<String>(),
            "first",
            "the cached grid is kept — there is no spinner and nothing to drain"
        );
    }

    // The watch is re-issued on the new socket without the caller asking again.
    let mut second = fake.accept().await;
    assert_eq!(second.recv().await["t"], "watch");
    second.greet(json!([node("01JNODE", "scripted")]), json!([pane(id, "01JNODE")]));
    second.send(json!({
        "t": "grid.reset", "pane": id, "cols": 6, "rows": 1,
        "rows_data": [ { "row": 0, "runs": [ run(0, "second", None) ] } ],
        "cursor": { "col": 0, "row": 0, "visible": true }, "links": []
    }));
    until(&mut events, |e| matches!(e, Event::Grid { .. }).then_some(())).await;
    let state = client.state();
    assert_eq!(text(&state, id), "second");
    assert!(!state.pane(id).unwrap().stale(), "the reset is the swap");
}

/// A re-laid view is part of the watch, so the watch a reconnect re-issues asks for the same width,
/// and a view put back on the pane's own grid does not come back re-laid.
#[tokio::test]
async fn a_reconnect_re_asks_for_the_reflow_the_watch_last_had() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let id = "01JNODE/n:01ja";
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([pane(id, "01JNODE")]));
    until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;
    assert!(client.watch(id, true, false));
    assert_eq!(conn.recv().await.get("reflow"), None);
    for (cols, want) in [(Some(60), json!({ "cols": 60 })), (None, Value::Null)] {
        assert!(client.reflow(id, cols));
        assert_eq!(conn.recv().await["reflow"], want);
        conn.close();
        until(&mut events, |e| {
            matches!(e, Event::Disconnected { .. }).then_some(())
        })
        .await;
        conn = fake.accept().await;
        let again = conn.recv().await;
        assert_eq!(
            (&again["t"], &again["reflow"]),
            (&json!("watch"), &want),
            "{again}"
        );
        conn.greet(json!([node("01JNODE", "scripted")]), json!([pane(id, "01JNODE")]));
        until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;
    }
}

fn text(state: &kampr_client::State, id: &str) -> String {
    state
        .pane(id)
        .map(|p| {
            p.rows()
                .iter()
                .map(|row| row.iter().map(|c| c.ch).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
                .trim_end()
                .to_string()
        })
        .unwrap_or_default()
}

/// git can take longer over a checkout than any other op takes to answer, and giving up on it would
/// report a removal that goes on to happen as one that did not.
#[tokio::test]
async fn a_worktree_op_is_waited_on_past_the_usual_deadline() {
    for (op, waited) in [
        ("tab.create", false),
        ("worktree.list", true),
        ("worktree.create", true),
        ("worktree.open", true),
        ("worktree.remove", true),
        ("layout.apply", true),
        ("docker.stop", true),
        ("docker.restart", true),
        ("docker.shell", true),
        ("docker.adopt", true),
        ("docker.release", true),
    ] {
        let mut fake = Fake::start().await;
        let client = fake.client();
        let mut events = client.events();
        let mut conn = fake.accept().await;
        conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
        until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;
        let asked = tokio::spawn(async move { client.manage(json!({ "op": op, "node": "01JNODE" })).await });
        let rid = conn.recv().await["rid"].clone();
        tokio::time::sleep(Duration::from_millis(700)).await;
        conn.send(json!({ "t": "managed", "op": op, "ok": true, "rid": rid }));
        assert_eq!(asked.await.expect("the task").is_ok(), waited, "{op}");
    }
}

#[tokio::test]
async fn a_manage_op_is_answered_on_its_own_rid_and_a_refusal_is_not_a_success() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;

    let client = std::sync::Arc::new(client);
    let one = {
        let client = client.clone();
        tokio::spawn(async move {
            client
                .manage(json!({ "op": "tab.create", "at": "01JNODE/w3" }))
                .await
        })
    };
    let first = conn.recv().await;
    assert_eq!(first["t"], "manage");
    let rid = first["rid"].clone();
    assert!(!rid.is_null(), "several ops will be in flight from a keyboard");

    // An ack for something nobody is waiting on must not resolve this one.
    conn.send(json!({ "t": "managed", "op": "tab.create", "ok": true, "rid": 9999 }));
    conn.send(json!({ "t": "managed", "op": "tab.create", "ok": true, "rid": rid, "id": "01JNODE/w3:t2" }));
    let ack = one.await.expect("the task").expect("the ack");
    assert_eq!(ack.id.as_deref(), Some("01JNODE/w3:t2"));

    let two = {
        let client = client.clone();
        tokio::spawn(async move {
            client
                .manage(json!({ "op": "rename", "at": "01JNODE/w1:p1" }))
                .await
        })
    };
    let second = conn.recv().await;
    conn.send(json!({
        "t": "managed", "op": "rename", "ok": false, "rid": second["rid"].clone(),
        "code": "not_writer", "message": "this device is read-only"
    }));
    let refused = two
        .await
        .expect("the task")
        .expect_err("a refusal is not a success");
    assert!(
        matches!(&refused, kampr_client::ManageError::Refused { code, .. } if code == "not_writer"),
        "got {refused:?}",
    );
}

#[tokio::test]
async fn caps_names_the_agent_kinds_the_node_has_rather_than_a_list_a_client_compiled_in() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    until(&mut events, |e| matches!(e, Event::Connected(_)).then_some(())).await;

    assert!(client.request_caps());
    assert_eq!(conn.recv().await["t"], "caps");
    conn.send(json!({
        "t": "caps", "node": "01JNODE",
        "agent_kinds": ["claude", "codex"],
        "sessions": [ { "name": "default", "running": true, "served": true },
                      { "name": "agents", "running": true, "served": false } ]
    }));
    let caps = until(&mut events, |e| match e {
        Event::Caps(caps) => Some(caps),
        _ => None,
    })
    .await;
    assert_eq!(caps.agent_kinds, ["claude".to_string(), "codex".to_string()]);
    assert_eq!(caps.sessions.len(), 2);
    assert!(
        !caps.sessions[1].served,
        "a session that is running and unserved never appears in the herd, and a client must \
         not offer to open a pane on one"
    );
}

#[tokio::test]
async fn a_hooked_question_its_acknowledgement_and_the_hooks_offer_arrive_as_events() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let pane = "01JNODE/w1:p1";

    conn.send(json!({
        "t": "pending", "pane": pane, "question": "Run the tests?", "header": "Bash",
        "source": "hook", "context": "cargo nextest run -p kampr-tui",
        "options": [{ "key": "1", "label": "Yes" }, { "key": "3", "label": "No" }]
    }));
    let asked = until(&mut events, |e| match e {
        Event::Pending(p) => Some(p),
        _ => None,
    })
    .await;
    assert_eq!(asked.source, "hook");
    assert_eq!(asked.context.as_deref(), Some("cargo nextest run -p kampr-tui"));
    assert_eq!(asked.id, None, "an old node names no question");

    conn.send(json!({
        "t": "pending", "pane": pane, "question": "Run the tests?", "source": "hook", "id": "q7",
        "options": [{ "key": "1", "label": "Yes" }, { "key": "3", "label": "No, say why", "text": true }]
    }));
    let named = until(&mut events, |e| match e {
        Event::Pending(p) => Some(p),
        _ => None,
    })
    .await;
    assert_eq!(named.id.as_deref(), Some("q7"));
    assert_eq!(
        named.options.iter().map(|o| o.text).collect::<Vec<_>>(),
        [false, true],
        "an option answered with typed words says so"
    );

    conn.send(json!({ "t": "convo.heard", "pane": pane, "text": "ship it" }));
    let heard = until(&mut events, |e| match e {
        Event::ConvoHeard { pane, text } => Some((pane, text)),
        _ => None,
    })
    .await;
    assert_eq!(heard, (pane.to_string(), "ship it".to_string()));

    conn.send(json!({
        "t": "claude.hooks", "pane": pane, "state": "stale", "scope": "project",
        "ask": true, "project": "/home/dbrain/dev/kampr"
    }));
    let hooks = until(&mut events, |e| match e {
        Event::ClaudeHooks(hooks) => Some(hooks),
        _ => None,
    })
    .await;
    assert_eq!(hooks.pane, pane);
    assert_eq!(hooks.state, "stale");
    assert_eq!(hooks.scope.as_deref(), Some("project"));
    assert!(hooks.ask);
    assert_eq!(hooks.project.as_deref(), Some("/home/dbrain/dev/kampr"));

    conn.send(json!({ "t": "claude.hooks", "pane": pane, "state": "absent", "ask": false }));
    let bare = until(&mut events, |e| match e {
        Event::ClaudeHooks(hooks) => Some(hooks),
        _ => None,
    })
    .await;
    assert_eq!((bare.scope, bare.project, bare.ask), (None, None, false));

    assert!(client.answer_submit(pane, None));
    assert_eq!(conn.recv().await, json!({ "t": "answer.submit", "pane": pane }));
    assert!(client.answer_submit(pane, Some("q7")));
    assert_eq!(
        conn.recv().await,
        json!({ "t": "answer.submit", "pane": pane, "id": "q7" })
    );
    assert!(client.answer(pane, "1", None, None));
    assert_eq!(
        conn.recv().await,
        json!({ "t": "answer", "pane": pane, "key": "1" })
    );
    assert!(client.answer(pane, "1", Some("q7"), None));
    assert_eq!(
        conn.recv().await,
        json!({ "t": "answer", "pane": pane, "key": "1", "id": "q7" })
    );
    assert!(client.answer(pane, "3", Some("q7"), Some("split the module first")));
    assert_eq!(
        conn.recv().await,
        json!({ "t": "answer", "pane": pane, "key": "3", "id": "q7", "text": "split the module first" })
    );
}

#[tokio::test]
async fn a_message_to_a_worker_is_one_frame_and_its_answer_is_named_by_the_id() {
    let mut fake = Fake::start().await;
    let client = fake.client();
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(json!([node("01JNODE", "scripted")]), json!([]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let pane = "01JNODE/m:s1";

    assert!(client.convo_say(pane, "s1.s1", "use tabs", "c7"));
    assert_eq!(
        conn.recv().await,
        json!({ "t": "convo.say", "pane": pane, "sub": "s1.s1", "text": "use tabs", "id": "c7" })
    );
    for (ok, text) in [(true, None), (false, Some("it has finished (completed)"))] {
        conn.send(
            json!({ "t": "convo.said", "pane": pane, "sub": "s1.s1", "id": "c7",
            "ok": ok, "text": text }),
        );
        let said = until(&mut events, |e| match e {
            Event::ConvoUpdate { pane, update } => Some((pane, update)),
            _ => None,
        })
        .await;
        let want = ConvoUpdate::Said {
            sub: "s1.s1".into(),
            id: "c7".into(),
            ok,
            text: text.map(str::to_string),
        };
        assert_eq!(said, (pane.to_string(), want));
    }
}

/// A node that turns every token away at the handshake, as one does for a revoked or expired
/// device.
async fn refusing() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let origin = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(tokio_tungstenite::accept_hdr_async(
                stream,
                #[allow(clippy::result_large_err)]
                |_: &Request, _: Response| {
                    let mut no = tokio_tungstenite::tungstenite::handshake::server::ErrorResponse::new(Some(
                        "this device is not authorised".into(),
                    ));
                    *no.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
                    Err(no)
                },
            ));
        }
    });
    origin
}

#[tokio::test]
async fn a_token_the_node_turns_away_is_told_apart_from_a_node_that_is_not_there() {
    let dead = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let gone = format!("http://{}", dead.local_addr().expect("an address"));
    drop(dead);
    for (origin, refused) in [(refusing().await, true), (gone, false)] {
        let mut fake = Fake::start().await;
        fake.origin = origin.clone();
        let client = fake.client();
        let mut events = client.events();
        let mut said = Vec::new();
        for _ in 0..4 {
            said.push(next(&mut events).await);
        }
        assert_eq!(
            said.iter()
                .any(|e| matches!(e, Event::Refused { origin: o } if *o == origin)),
            refused,
            "{origin}: {said:?}"
        );
    }
}
