//! The settings screen, against a node that answers its HTTP routes and its socket on one address.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use futures_util::{SinkExt, StreamExt};
use kampr_client::{Client, Event, Policy, Role, Session, Via};
use kampr_core::Backoff;
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

const BEAT: Duration = Duration::from_secs(5);
const SIZE: (u16, u16) = (140, 40);

pub(crate) type Heard = Arc<Mutex<Vec<(String, Value)>>>;

/// Every request the panel made, as `METHOD path` and its body, and every frame it sent.
pub(crate) struct Hub {
    pub(crate) app: App,
    pub(crate) asked: Heard,
    frames: Heard,
    pub(crate) say: tokio::sync::broadcast::Sender<Value>,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn answer(request: &str) -> (u16, Value) {
    let hour = 3600;
    let device = |id: &str, name: &str, role: &str| {
        json!({ "id": id, "name": name, "role": role, "created_at": 0, "last_seen_at": now() - 2 * hour,
                "expires_at": null, "revoked_at": null, "origin": "https://k.example.com", "active": true })
    };
    let body = match request {
        "GET /api/devices" => {
            let mut lapsed = device("D-TABLET", "Tablet", "full");
            lapsed["active"] = json!(false);
            lapsed["expires_at"] = json!(now() - 5 * hour);
            let mut gone = device("D-OLD", "Old laptop", "full");
            gone["active"] = json!(false);
            gone["revoked_at"] = json!(now() - 50 * hour);
            json!({ "devices": [
                device("D-ME", "cli@desk", "full"), device("D-PHONE", "Pixel", "full"),
                device("D-CLAUDE", "Claude on dev", "agent"), lapsed, gone,
            ] })
        }
        "GET /api/grants" => json!({ "grants": [{ "device": "D-CLAUDE", "mode": "ask_new", "rules": [
            { "id": "R1", "action": "start", "node": "01JPEER", "cwd": "/srv/app", "created_at": 0 },
            { "id": "R2", "action": "input", "expires_at": now() + 3 * hour, "created_at": 0 },
            { "id": "R3", "action": "read", "node": "01JPEER", "cwd": "~/logs", "created_at": 0 },
            { "id": "R4", "action": "write", "node": "01JNODE", "cwd": "~/site", "created_at": 0 },
            { "id": "R5", "action": "manage", "node": "01JNODE", "cwd": "~/dev/kob", "created_at": 0 },
        ] }] }),
        r if r.starts_with("GET /api/audit?device=D-CLAUDE") => {
            let entry = |action: &str, detail: Value| json!({ "at": "2026-12-01T10:00:00Z", "action": action, "detail": detail });
            let mut entries = vec![entry("refused", json!({ "op": "start" }))];
            entries.extend((1..=8).map(|n| entry("native.create", json!(format!("make step{n}")))));
            json!({ "entries": entries })
        }
        "GET /api/mesh" => json!({
            "node_id": "01JNODE", "fingerprint": "aaaa-bbbb", "accepts": true, "hubs": [],
            "peers": [
                { "node_id": "01JPEER", "name": "devbox", "fingerprint": "cccc-dddd", "online": true },
                { "node_id": "01JGONE", "name": "attic", "fingerprint": "eeee-ffff", "online": false,
                  "revoked_at": now() - 60 * hour },
            ],
        }),
        "POST /api/mesh/invite" => json!({ "code": "join-code", "expires_in": 600,
            "fingerprint": "aaaa-bbbb", "url": "https://k.example.com" }),
        "GET /api/push" => json!({ "available": true, "subscribed": false, "rules": [] }),
        "POST /api/forward" => json!({ "url": "https://5173-devbox.k.example.com/_kampr/open?t=tkt" }),
        "POST /api/pair" => json!({ "code": "ab12-cd34", "role": "full", "expires_in": 600 }),
        "POST /api/devices/D-REFUSED/revoke" => return (404, json!({ "error": "no such device" })),
        _ => json!({}),
    };
    (200, body)
}

async fn http(mut stream: TcpStream, asked: Heard) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let (request, body) = loop {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")?
                    .trim()
                    .parse()
                    .ok()
            })
            .unwrap_or(0);
        if body.len() >= length {
            let line = head.lines().next().unwrap_or_default();
            let request = line
                .rsplit_once(' ')
                .map_or(line, |(request, _)| request)
                .to_string();
            break (request, serde_json::from_str(body).unwrap_or(Value::Null));
        }
    };
    let (status, mut reply) = answer(&request);
    if request == "GET /api/push" {
        let asked = asked.lock().unwrap();
        let kept = asked.iter().filter(|(r, _)| r == "POST /api/push/rules");
        reply["rules"] = kept.map(|(_, rule)| rule.clone()).collect();
    }
    asked.lock().unwrap().push((request, body));
    let reply = reply.to_string();
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        reply.len()
    );
    let _ = stream.write_all(format!("{head}{reply}").as_bytes()).await;
}

async fn socket(
    stream: TcpStream,
    role: &'static str,
    frames: Heard,
    mut said: tokio::sync::broadcast::Receiver<Value>,
) {
    let accepted = tokio_tungstenite::accept_hdr_async(
        stream,
        #[allow(clippy::result_large_err)]
        |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
         mut response: tokio_tungstenite::tungstenite::handshake::server::Response| {
            if let Some(p) = request.headers().get("sec-websocket-protocol") {
                response.headers_mut().insert("sec-websocket-protocol", p.clone());
            }
            Ok(response)
        },
    );
    let Ok(ws) = accepted.await else { return };
    let (mut sink, mut source) = ws.split();
    for frame in [
        json!({ "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "comingclean",
                "build": "0.1.195", "role": role, "device": { "id": "D-ME", "name": "cli@desk" },
                "security": { "encrypted": false },
                "caps": { "manage": true, "mesh": true, "herd.tags": true, "forward": true } }),
        json!({ "t": "herd",
            "nodes": [
                { "id": "01JNODE", "name": "comingclean", "kind": "local", "online": true,
                  "build": "0.1.195", "herdr_version": "0.9.1", "update": "0.1.196" },
                { "id": "01JPEER", "name": "devbox", "kind": "peer", "online": true, "reachable": true,
                  "build": "0.1.190", "tags": ["work"] },
            ],
            "panes": [{ "id": "01JNODE/w1:p1", "node_id": "01JNODE", "workspace_id": "01JNODE/w1",
                        "tab_id": "01JNODE/w1:t1", "workspace": "herdr", "agent": "claude",
                        "agent_status": "working", "rows": 4, "cols": 12 }] }),
        json!({ "t": "approvals", "items": [{ "id": "A1", "grant": "Claude on dev", "action": "start",
            "node": "01JPEER", "cwd": "/srv/app", "summary": "cargo test", "state": "pending",
            "at": now(), "expires_at": now() + 600 }] }),
        json!({ "t": "prefs", "panes": {} }),
    ] {
        let _ = sink.send(Message::text(frame.to_string())).await;
    }
    tokio::spawn(async move {
        while let Ok(frame) = said.recv().await {
            let _ = sink.send(Message::text(frame.to_string())).await;
        }
    });
    while let Some(Ok(message)) = source.next().await {
        if let Message::Text(text) = message
            && let Ok(frame) = serde_json::from_str::<Value>(&text)
        {
            let kind = frame["t"].as_str().unwrap_or_default().to_string();
            frames.lock().unwrap().push((kind, frame));
        }
    }
}

pub(crate) async fn hub(role: &'static str, gate: Option<&str>) -> Hub {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let origin = format!("http://{}", listener.local_addr().expect("an address"));
    let (asked, frames) = (Heard::default(), Heard::default());
    let (heard, sent) = (asked.clone(), frames.clone());
    let say = tokio::sync::broadcast::Sender::new(16);
    let says = say.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (heard, sent, said) = (heard.clone(), sent.clone(), says.subscribe());
            tokio::spawn(async move {
                let mut head = [0u8; 8];
                let n = stream.peek(&mut head).await.unwrap_or(0);
                match head[..n].starts_with(b"GET /ws") {
                    true => socket(stream, role, sent, said).await,
                    false => http(stream, heard).await,
                }
            });
        }
    });
    let client = Arc::new(Client::with_policy(
        Session {
            origin,
            token: "a-token".into(),
            gate: gate.map(str::to_string),
            via: Via::Profile { name: "home".into() },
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
    ));
    let mut events = client.events();
    tokio::time::timeout(BEAT, async {
        while !matches!(events.recv().await, Ok(Event::Prefs { .. })) {}
    })
    .await
    .expect("greeted");
    let mut app = App::new(client, Options::default(), Images::default());
    app.list(kampr_tui::sidebar::Listing::Machines);
    app.refocus();
    Hub {
        app,
        asked,
        frames,
        say,
    }
}

impl Hub {
    fn painted_at(&mut self, (width, height): (u16, u16)) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
        terminal.draw(|frame| self.app.draw(frame)).expect("a frame");
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn painted(&mut self) -> String {
        self.painted_at(SIZE)
    }

    pub(crate) async fn shows(&mut self, wanted: &str) -> String {
        let until = tokio::time::Instant::now() + BEAT;
        loop {
            let screen = self.painted();
            if screen.contains(wanted) {
                return screen;
            }
            assert!(
                tokio::time::Instant::now() < until,
                "never showed {wanted:?}:\n{screen}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub(crate) fn code(&mut self, code: KeyCode) {
        self.app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    pub(crate) fn keys(&mut self, keys: &str) {
        keys.chars().for_each(|c| self.code(KeyCode::Char(c)));
    }

    pub(crate) fn prefixed(&mut self, key: char) {
        self.app
            .key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        let held = match key.is_uppercase() {
            true => KeyModifiers::SHIFT,
            false => KeyModifiers::NONE,
        };
        self.app.key(KeyEvent::new(KeyCode::Char(key), held));
    }

    pub(crate) fn click(&mut self, word: &str) {
        let screen = self.painted();
        let (row, column) = screen
            .lines()
            .zip(0..)
            .find_map(|(line, y)| line.find(word).map(|at| (y, line[..at].chars().count() as u16)))
            .unwrap_or_else(|| panic!("no {word:?} to click:\n{screen}"));
        let event = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let click = self.app.mouse.hit(event, &self.app.layout, Role::Full);
        self.app.clicked(click);
    }

    /// Picks the row that names `name`, by clicking it.
    async fn pick(&mut self, name: &str) {
        self.shows(name).await;
        self.click(name);
    }

    /// How many toasts an agent off screen raises by needing the operator.
    async fn toasts_a_finish(&mut self) -> usize {
        self.prefixed('H');
        let mut events = self.app.client().events();
        for status in ["working", "blocked"] {
            let pane = json!({ "id": "01JNODE/w1:p1", "node_id": "01JNODE", "workspace_id": "01JNODE/w1",
                "tab_id": "01JNODE/w1:t1", "workspace": "herdr", "agent": "claude",
                "agent_status": status, "rows": 4, "cols": 12 });
            let nodes = json!([{ "id": "01JNODE", "name": "comingclean", "kind": "local", "online": true }]);
            self.say
                .send(json!({ "t": "herd", "nodes": nodes, "panes": [pane] }))
                .unwrap();
            loop {
                let event = tokio::time::timeout(BEAT, events.recv()).await.unwrap().unwrap();
                self.app.absorb(&event);
                if matches!(event, Event::Herd) {
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(1100)).await;
        self.painted();
        self.app.toasts().len()
    }

    fn requested(&self, request: &str) -> Option<Value> {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .find(|(r, _)| r == request)
            .map(|(_, body)| body.clone())
    }

    async fn requests(&mut self, request: &str) -> Value {
        for _ in 0..500 {
            if let Some(body) = self.requested(request) {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never asked {request}: {:?}", self.asked.lock().unwrap());
    }

    async fn sends(&mut self, matching: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..500 {
            let found = self
                .frames
                .lock()
                .unwrap()
                .iter()
                .find(|(_, f)| matching(f))
                .cloned();
            if let Some((_, frame)) = found {
                return frame;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never sent: {:?}", self.frames.lock().unwrap());
    }
}

#[tokio::test]
async fn settings_open_on_this_node_and_every_section_is_a_key_or_a_click_away() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    let node = hub.shows("comingclean").await;
    for said in ["0.1.196 is out", "Plain HTTP", "cli@desk", "herdr      0.9.1"] {
        assert!(node.contains(said), "{said}:\n{node}");
    }
    for (key, word, shown) in [
        ('2', "2 Devices", "Pixel"),
        ('3', "3 Agents", "Allowed for good"),
        ('4', "4 Pair", "A read-only device"),
        ('5', "5 Machines", "attic"),
        ('6', "6 Alerts", "Every agent"),
    ] {
        hub.keys("1");
        hub.keys(&key.to_string());
        hub.shows(shown).await;
        hub.keys("1");
        hub.click(word);
        hub.shows(shown).await;
    }
    hub.code(KeyCode::Esc);
    assert!(!hub.painted().contains("2 Devices"));
}

#[tokio::test]
async fn a_change_to_a_device_a_grant_or_a_machine_is_asked_about_when_it_takes_access_away() {
    for (section, row, key, question, request) in [
        (
            '1',
            "cli@desk",
            'x',
            Some("Sign this device out?"),
            "POST /auth/logout",
        ),
        (
            '2',
            "Pixel",
            'x',
            Some("Revoke Pixel?"),
            "POST /api/devices/D-PHONE/revoke",
        ),
        ('2', "Tablet", 'n', None, "POST /api/devices/D-TABLET/renew"),
        ('2', "Pixel", 'o', None, "POST /api/devices/D-PHONE/role"),
        (
            '3',
            "ask for new places",
            'e',
            None,
            "PUT /api/grants/D-CLAUDE/mode",
        ),
        (
            '3',
            "ask for new places",
            'w',
            Some("without asking?"),
            "PUT /api/grants/D-CLAUDE/mode",
        ),
        (
            '3',
            "ask for new places",
            'x',
            Some("Revoke Claude on dev?"),
            "POST /api/devices/D-CLAUDE/revoke",
        ),
        (
            '3',
            "Run in /srv/app on devbox",
            'x',
            None,
            "DELETE /api/grants/D-CLAUDE/rules/R1",
        ),
        (
            '5',
            "cccc-dddd",
            'x',
            Some("Revoke devbox?"),
            "POST /api/mesh/01JPEER/revoke",
        ),
    ] {
        let mut hub = hub("full", None).await;
        hub.prefixed('s');
        hub.keys(&section.to_string());
        hub.pick(row).await;
        hub.keys(&key.to_string());
        if let Some(question) = question {
            hub.shows(question).await;
            hub.keys("n");
            assert!(!hub.painted().contains(question), "n puts {question} away");
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(hub.requested(request), None, "{question} was not agreed to");
            hub.keys(&key.to_string());
            hub.keys("y");
        }
        hub.requests(request).await;
    }
}

#[tokio::test]
async fn this_device_is_marked_and_offers_no_way_to_cut_itself_off_from_the_list() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    hub.keys("2");
    let screen = hub.shows("this device").await;
    for said in [
        "Expired",
        "expired 5h ago",
        "Revoked",
        "revoked 2d ago",
        "full · this device",
    ] {
        assert!(screen.contains(said), "{said}:\n{screen}");
    }
    hub.click("cli@desk");
    hub.keys("x");
    assert!(!hub.painted().contains("Revoke cli@desk"));
}

#[tokio::test]
async fn a_mode_and_a_role_go_by_the_names_the_node_knows() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    hub.keys("3");
    hub.pick("ask for new places").await;
    hub.keys("v");
    assert_eq!(
        hub.requests("PUT /api/grants/D-CLAUDE/mode").await,
        json!({ "mode": "read_only" })
    );
    hub.keys("2");
    hub.pick("Pixel").await;
    hub.keys("o");
    assert_eq!(
        hub.requests("POST /api/devices/D-PHONE/role").await,
        json!({ "role": "readonly" })
    );
}

#[tokio::test]
async fn an_agents_asks_are_answered_and_its_whole_activity_unfolds() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    hub.keys("3");
    let screen = hub.shows("make step4").await;
    assert!(screen.contains("refused · op start"), "{screen}");
    assert!(
        screen.contains("Type into panes on any machine · for 3h more") || screen.contains("for 2h more")
    );
    assert!(!screen.contains("make step8"), "{screen}");
    hub.pick("ask for new places").await;
    hub.keys("m");
    hub.shows("make step8").await;

    hub.click("cargo test");
    hub.keys("A");
    let sent = hub.sends(|f| f["t"] == "approve").await;
    assert_eq!((&sent["id"], &sent["decision"]), (&json!("A1"), &json!("always")));
}

#[tokio::test]
async fn pairing_offers_the_role_the_command_and_a_code_a_camera_reads() {
    let mut hub = hub("full", Some("s3cret")).await;
    hub.prefixed('A');
    let screen = hub.shows("ab12-cd34").await;
    assert_eq!(hub.requests("POST /api/pair").await, json!({ "role": "full" }));
    assert!(screen.contains("/_gate/s3cret --code ab12-cd34"), "{screen}");
    assert!(screen.contains("▀▀▀▀▀▀▀▀▀▀▀▀"), "{screen}");

    hub.keys("v");
    let whole = hub.painted_at((80, 24));
    let rows = whole.lines().filter(|line| line.contains("▀▀▀▀▀▀▀▀")).count();
    assert!(rows >= 17, "the whole code fits the smallest window:\n{whole}");
    hub.code(KeyCode::Esc);

    hub.asked.lock().unwrap().clear();
    hub.painted();
    hub.pick("A read-only device").await;
    hub.keys("o");
    assert_eq!(
        hub.requests("POST /api/pair").await,
        json!({ "role": "readonly" })
    );
}

#[tokio::test]
async fn a_machine_is_invited_with_a_command_that_gets_through_the_gate() {
    let mut hub = hub("full", Some("s3cret")).await;
    hub.prefixed('s');
    hub.keys("5");
    let machines = hub.shows("Join code").await;
    for said in ["kampr 0.1.190", "#work", "revoked 2d ago", "0.1.196 is out"] {
        assert!(machines.contains(said), "{said}:\n{machines}");
    }
    hub.click("Join code");
    hub.code(KeyCode::Enter);
    let screen = hub.shows("kampr mesh join").await;
    let words = screen
        .split_whitespace()
        .filter(|w| !"│▸".contains(w))
        .collect::<Vec<_>>()
        .join(" ");
    for said in [
        "--hub https://k.example.com",
        "--code join-code",
        "--fingerprint aaaa-bbbb",
        "--gate s3cret",
    ] {
        assert!(words.contains(said), "{said}:\n{screen}");
    }
}

#[tokio::test]
async fn a_machines_tags_are_edited_from_its_menu_and_from_settings() {
    let mut hub = hub("full", None).await;
    hub.prefixed('w');
    for _ in 0..12 {
        if hub.painted().contains("┌ devbox") {
            break;
        }
        hub.code(KeyCode::Down);
        hub.keys(".");
        if !hub.painted().contains("┌ devbox") {
            hub.code(KeyCode::Esc);
            hub.prefixed('w');
        }
    }
    assert!(hub.painted().contains("┌ devbox"), "{}", hub.painted());
    hub.keys("t");
    let screen = hub.painted();
    assert!(screen.contains("tags for devbox: work"), "{screen}");
    hub.keys(" #GPU");
    hub.code(KeyCode::Enter);
    let sent = hub.sends(|f| f["op"] == "herd.tags").await;
    assert_eq!(
        (&sent["node"], &sent["tags"]),
        (&json!("01JPEER"), &json!(["work", "gpu"]))
    );

    hub.frames.lock().unwrap().clear();
    hub.pick("cccc-dddd").await;
    hub.keys("t");
    hub.app
        .key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    hub.app.paste("night\nshift");
    hub.code(KeyCode::Enter);
    let sent = hub.sends(|f| f["op"] == "herd.tags").await;
    assert_eq!(sent["tags"], json!(["night", "shift"]));
}

#[tokio::test]
async fn a_mute_set_here_quietens_this_terminals_toasts() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    hub.keys("6");
    let screen = hub.shows("Every agent").await;
    assert!(screen.contains("phones and browsers only"), "{screen}");
    hub.pick("Every agent").await;
    hub.keys("m");
    assert_eq!(
        hub.requests("POST /api/push/rules").await,
        json!({ "pane_id": "*", "muted": true, "snooze_until": null })
    );
    hub.shows("Every agent  muted").await;
    hub.code(KeyCode::Esc);
    assert_eq!(hub.toasts_a_finish().await, 0);
}

#[tokio::test]
async fn an_agent_nobody_muted_still_toasts() {
    let mut hub = hub("full", None).await;
    assert_eq!(hub.toasts_a_finish().await, 1);
}

#[tokio::test]
async fn a_read_only_device_sees_the_herd_and_is_told_what_needs_a_full_one() {
    let mut hub = hub("readonly", None).await;
    hub.prefixed('s');
    for (key, shown) in [
        ('2', "read-only"),
        ('3', "read-only"),
        ('4', "read-only"),
        ('5', "devbox"),
        ('6', "Every agent"),
    ] {
        hub.keys(&key.to_string());
        hub.shows(shown).await;
    }
    hub.code(KeyCode::Esc);
    hub.prefixed('A');
    hub.shows("read-only").await;
    for route in [
        "GET /api/devices",
        "GET /api/grants",
        "GET /api/mesh",
        "POST /api/pair",
    ] {
        assert_eq!(hub.requested(route), None, "{route} is a full device's");
    }
}

#[tokio::test]
async fn every_section_fits_the_smallest_window() {
    let mut hub = hub("full", Some("s3cret")).await;
    hub.prefixed('A');
    hub.shows("ab12-cd34").await;
    for (key, shown) in [
        ('1', "address"),
        ('2', "Pixel"),
        ('3', "Recent"),
        ('4', "ab12-cd34"),
        ('5', "attic"),
        ('6', "Every agent"),
    ] {
        hub.keys(&key.to_string());
        hub.shows(shown).await;
        for size in [(80, 24), SIZE] {
            let screen = hub.painted_at(size);
            assert!(screen.contains("esc close"), "{screen}");
        }
        for _ in 0..40 {
            hub.keys("j");
            hub.painted_at((80, 24));
        }
        let end = hub.painted_at((80, 24));
        assert!(!end.contains('▼'), "j reaches the end:\n{end}");
    }
}

#[tokio::test]
async fn a_copy_and_the_rules_about_copies_name_what_they_cover() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    hub.keys("3");
    hub.shows("Read ~/logs on devbox").await;
    hub.shows("Write ~/site on comingclean").await;
    hub.shows("Change ~/dev/kob on comingclean").await;
    let copy = json!({ "id": "A2", "grant": "Claude on dev", "action": "write", "node": "01JNODE", "cwd": "~/site",
        "also": { "action": "read", "node": "01JPEER", "cwd": "~/logs" }, "summary": "copy it",
        "state": "pending", "at": now(), "expires_at": now() + 600 });
    hub.say
        .send(json!({ "t": "approvals", "items": [copy] }))
        .unwrap();
    hub.shows("comingclean · ~/site").await;
    hub.shows("and read devbox · ~/logs").await;
}

#[tokio::test]
async fn an_ask_that_took_the_place_of_the_one_on_screen_is_not_answered_for_it() {
    let mut hub = hub("full", None).await;
    hub.prefixed('s');
    hub.keys("3");
    hub.shows("cargo test").await;
    let mut events = hub.app.client().events();
    let other = json!({ "id": "A2", "grant": "Claude on dev", "action": "start", "node": "01JPEER",
        "summary": "rm -rf target", "state": "pending", "at": now(), "expires_at": now() + 600 });
    hub.say
        .send(json!({ "t": "approvals", "items": [other] }))
        .unwrap();
    while !matches!(events.recv().await, Ok(Event::Approvals)) {}
    hub.keys("a");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        hub.frames
            .lock()
            .unwrap()
            .iter()
            .all(|(kind, _)| kind != "approve")
    );
    hub.shows("rm -rf target").await;
    hub.keys("a");
    let sent = hub.sends(|f| f["t"] == "approve").await;
    assert_eq!(sent["id"], "A2");
}

#[tokio::test]
async fn a_key_for_a_row_scrolled_out_of_sight_only_brings_it_back() {
    let mut hub = hub("full", None).await;
    hub.prefixed('A');
    hub.shows("ab12-cd34").await;
    let small = (80, 24);
    for _ in 0..3 {
        hub.code(KeyCode::PageDown);
        hub.painted_at(small);
    }
    assert!(!hub.painted_at(small).contains("▸"));
    hub.keys("v");
    let back = hub.painted_at(small);
    assert!(
        back.contains("▸ ab12-cd34") && back.contains("v whole QR"),
        "{back}"
    );
}

#[tokio::test]
async fn a_mute_kept_from_another_run_holds_from_the_greeting() {
    let mut hub = hub("full", None).await;
    let rule = json!({ "pane_id": "01JNODE/w1:p1", "muted": true, "snooze_until": null });
    hub.asked
        .lock()
        .unwrap()
        .push(("POST /api/push/rules".into(), rule));
    hub.app.absorb(&Event::Prefs { greeting: true });
    hub.requests("GET /api/push").await;
    assert_eq!(hub.toasts_a_finish().await, 0);
}

#[tokio::test]
async fn signing_out_ends_this_client_and_forgets_the_herd_it_was_saved_as() {
    let mut hub = hub("full", None).await;
    let home = tempfile::tempdir().expect("a config dir");
    let mut config = kampr_client::ClientConfig::default();
    for name in ["home", "work"] {
        let profile = kampr_client::Profile {
            origin: "https://k.example.com".into(),
            token: "a-token".into(),
            gate: None,
        };
        config.profiles.insert(name.into(), profile);
    }
    config.default = Some("home".into());
    config.save(home.path()).expect("saved");
    hub.app.remember_in(home.path().to_path_buf());

    hub.prefixed('s');
    hub.pick("cli@desk").await;
    hub.keys("xy");
    for _ in 0..500 {
        if hub.app.quitting() {
            break;
        }
        hub.painted();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(hub.app.quitting());
    let kept = kampr_client::ClientConfig::load(home.path()).expect("read");
    assert_eq!(kept.default, None);
    assert_eq!(kept.profiles.keys().collect::<Vec<_>>(), ["work"]);
}
