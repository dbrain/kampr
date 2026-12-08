//! docs/28 phases 2 and 3 from the keyboard: an agent's approvals on the herd board, answered by a
//! full device, and Kampr MCP installed into Claude from a host's menu.

use crate::press::Press as _;
use crate::shell::{Conn, Fake, app, node, painted, pane, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Client, Event};
use kampr_tui::app::App;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const NODE: &str = "01JNODE";

fn approval(id: &str, summary: &str, state: &str, expires_at: i64) -> Value {
    json!({ "id": id, "grant": "Claude on dev", "session": "~/dev/kampr", "action": "start", "node": "01JOTHER", "cwd": "~/dev",
            "summary": summary, "state": state, "at": 1, "expires_at": expires_at })
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs() as i64
}

async fn greeted(role: &str, me: Value) -> (Arc<Client>, Conn, App, Fake) {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(
        json!([me, node("01JOTHER", "threnody", true)]),
        json!([pane("01JNODE/w1:p1", "herdr", None, "idle")]),
        role,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(&client);
    app.absorb(&Event::Herd);
    let _ = conn.heard().await;
    (client, conn, app, fake)
}

async fn board(role: &str) -> (Arc<Client>, Conn, App, Fake) {
    let (client, conn, mut app, fake) = greeted(role, node(NODE, "comingclean", true)).await;
    let mut events = client.events();
    conn.send(json!({ "t": "approvals", "items": [
        approval("01JWAIT", "cargo test", "pending", now() + 300),
        approval("01JPAST", "rm -rf stale", "pending", now() - 1),
        approval("01JLAPSED", "make lapsed", "lapsed", now() + 300),
        approval("01JALLOWED", "make allowed", "allowed", now() + 300),
    ] }));
    until(&mut events, |e| matches!(e, Event::Approvals).then_some(())).await;
    app.absorb(&Event::Approvals);
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
    painted(&mut app, 120, 30);
    (client, conn, app, fake)
}

fn hit(app: &mut App, c: char) {
    app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

#[tokio::test]
async fn a_pending_approval_is_on_the_herd_board_and_a_lapsed_or_answered_one_is_not() {
    let (_client, _conn, mut app, _fake) = board("full").await;
    let screen = painted(&mut app, 120, 30);
    assert!(
        screen.lines().any(|l| l.contains("Claude on dev · ~/dev/kampr")
            && l.contains("cargo test")
            && l.contains("threnody")),
        "{screen}"
    );
    for gone in ["rm -rf stale", "make lapsed", "make allowed"] {
        assert!(!screen.contains(gone), "{gone}: {screen}");
    }
}

#[tokio::test]
async fn the_digits_allow_always_and_deny_an_approval() {
    let (_client, mut conn, mut app, _fake) = board("full").await;
    for (key, decision) in [('1', "allow"), ('2', "always"), ('3', "deny")] {
        hit(&mut app, key);
        let sent: Vec<Value> = conn
            .heard()
            .await
            .into_iter()
            .filter(|f| f["t"] == "approve")
            .collect();
        assert_eq!(
            sent,
            [json!({ "t": "approve", "id": "01JWAIT", "decision": decision })],
            "{key}"
        );
    }
}

#[tokio::test]
async fn a_read_only_device_sees_an_approval_and_cannot_answer_it() {
    let (_client, mut conn, mut app, _fake) = board("readonly").await;
    assert!(painted(&mut app, 120, 30).contains("cargo test"));
    hit(&mut app, '1');
    let screen = painted(&mut app, 120, 30);
    assert!(screen.contains("read-only"), "{screen}");
    assert!(!conn.heard().await.iter().any(|f| f["t"] == "approve"));
}

fn host_menu(app: &mut App) -> String {
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    hit(app, 'w');
    hit(app, '.');
    painted(app, 120, 30)
}

#[tokio::test]
async fn the_host_menu_installs_kampr_mcp_and_says_how_it_went() {
    for (ack, said) in [
        (
            json!({ "ok": true, "installed": true }),
            "Kampr MCP installed into Claude",
        ),
        (
            json!({ "ok": true, "installed": false }),
            "Kampr MCP was already installed in Claude",
        ),
        (
            json!({ "ok": false, "code": "failed", "message": "claude is not on this machine's PATH" }),
            "claude is not on this machine's PATH",
        ),
    ] {
        let (_client, mut conn, mut app, _fake) = greeted("full", node(NODE, "comingclean", true)).await;
        let menu = host_menu(&mut app);
        assert!(menu.contains("Install Kampr MCP into Claude"), "{menu}");
        hit(&mut app, 'i');
        let asked: Vec<Value> = conn
            .heard()
            .await
            .into_iter()
            .filter(|f| f["t"] == "manage")
            .collect();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let mut op = asked[0].clone();
        let rid = op.as_object_mut().expect("an op").remove("rid").expect("a rid");
        assert_eq!(op, json!({ "t": "manage", "op": "mcp.install", "node": NODE }));
        let mut reply = json!({ "t": "managed", "rid": rid, "op": "mcp.install" });
        for (k, v) in ack.as_object().expect("fields") {
            reply[k] = v.clone();
        }
        conn.send(reply);
        tokio::time::sleep(Duration::from_millis(250)).await;
        app.press(KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE));
        let screen = painted(&mut app, 160, 30);
        assert!(screen.contains(said), "{said}: {screen}");
    }
}

#[tokio::test]
async fn a_read_only_device_is_not_offered_the_install() {
    let (_client, _conn, mut app, _fake) = greeted("readonly", node(NODE, "comingclean", true)).await;
    let menu = host_menu(&mut app);
    assert!(menu.contains("New session"), "{menu}");
    assert!(!menu.contains("Install Kampr MCP"), "{menu}");
}
