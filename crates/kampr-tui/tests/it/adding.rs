//! The two ways to add beside each machine, and the lines typed on the way to one.

use crate::docker_rows::{host, native, term};
use crate::press::Press as _;
use crate::shell::{Conn, Fake, painted, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::{Client, Event, Role};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use serde_json::{Value, json};
use std::sync::Arc;

const W: u16 = 120;
const H: u16 = 40;

async fn herd(role: &str) -> (Arc<Client>, Conn, App) {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let mut peer = host("01JSHED", "shed");
    peer["kind"] = json!("peer");
    let mut old = host("01JOLD", "oldbox");
    old["kind"] = json!("peer");
    old.as_object_mut().expect("a node").remove("native");
    let mut gone = host("01JGONE", "gonebox");
    gone["kind"] = json!("peer");
    gone["online"] = json!(false);
    gone["reachable"] = json!(false);
    let mut here = host("01JNODE", "comingclean");
    for node in [&mut here, &mut peer, &mut gone] {
        node["native"] = json!(true);
    }
    conn.greet(
        json!([here, peer, old, gone]),
        json!([term("01JNODE/w1:p1"), term("01JSHED/w1:p1"), term("01JOLD/w1:p1")]),
        role,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.list(kampr_tui::sidebar::Listing::Machines);
    app.refocus();
    (client, conn, app)
}

async fn ops(conn: &mut Conn) -> Vec<Value> {
    conn.heard()
        .await
        .into_iter()
        .filter(|f| f["t"] == "manage" && f["op"] != "native.resumable")
        .collect()
}

fn press(app: &mut App, column: u16, row: u16) {
    let click = app.mouse.hit(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        &app.layout,
        Role::Full,
    );
    app.clicked(click);
}

/// The cell `needle` is drawn in, on the sidebar's heading of `machine`.
fn on_heading(screen: &str, machine: &str, needle: char) -> Option<(u16, u16)> {
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.chars().take(38).collect::<String>().contains(machine))?;
    let x = line
        .chars()
        .take(38)
        .collect::<Vec<_>>()
        .iter()
        .rposition(|c| *c == needle)?;
    Some((x as u16, y as u16))
}

fn key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.press(KeyEvent::new(code, modifiers));
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c), KeyModifiers::NONE);
    }
}

fn prefix(app: &mut App, c: char) {
    key(app, KeyCode::Char('b'), KeyModifiers::CONTROL);
    key(app, KeyCode::Char(c), KeyModifiers::NONE);
}

#[tokio::test]
async fn the_plus_beside_a_machine_opens_a_shell_on_that_machine_at_once() {
    let (client, mut conn, mut app) = herd("full").await;
    let mut events = client.events();
    ops(&mut conn).await;
    let screen = painted(&mut app, W, H);
    let (x, y) = on_heading(&screen, "shed", '+').unwrap_or_else(|| panic!("no +:\n{screen}"));
    for _ in 0..3 {
        press(&mut app, x, y);
    }
    let sent = ops(&mut conn).await;
    assert_eq!(sent.len(), 1, "one create at a time: {sent:?}");
    assert_eq!(
        (&sent[0]["op"], &sent[0]["node"]),
        (&json!("native.create"), &json!("01JSHED"))
    );
    assert!(
        sent[0]["command"].is_null() && sent[0]["desk"].is_null(),
        "{sent:?}"
    );

    conn.send(json!({ "t": "managed", "rid": sent[0]["rid"], "op": "native.create", "ok": true, "id": "01JSHED/n:new" }));
    let mut made = native("01JSHED/n:new", "native", None);
    made["node_id"] = json!("01JSHED");
    conn.send(
        json!({ "t": "herd.patch", "added": { "nodes": [], "panes": [made] },
        "changed": { "nodes": [], "panes": [] }, "removed_ids": [] }),
    );
    until(&mut events, |e| matches!(e, Event::Herd).then_some(())).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    painted(&mut app, W, H);
    assert_eq!(app.focused(), Some("01JSHED/n:new"), "what the + made is opened");
}

#[tokio::test]
async fn a_machine_that_keeps_no_sessions_gets_the_workspace_it_always_did() {
    let (_client, mut conn, mut app) = herd("full").await;
    ops(&mut conn).await;
    let screen = painted(&mut app, W, H);
    let (x, y) = on_heading(&screen, "oldbox", '+').expect("a +");
    press(&mut app, x, y);
    let sent = ops(&mut conn).await;
    assert_eq!(
        (&sent[0]["op"], &sent[0]["node"]),
        (&json!("workspace.create"), &json!("01JOLD"))
    );
}

#[tokio::test]
async fn neither_way_to_add_is_drawn_where_nothing_can_be_made() {
    let (_client, _conn, mut app) = herd("full").await;
    let screen = painted(&mut app, W, H);
    for glyph in ['+', '…'] {
        assert!(on_heading(&screen, "shed", glyph).is_some(), "{screen}");
        assert_eq!(on_heading(&screen, "gonebox", glyph), None, "{screen}");
    }
    let (_client, _conn, mut app) = herd("readonly").await;
    let screen = painted(&mut app, W, H);
    for glyph in ['+', '…'] {
        assert_eq!(on_heading(&screen, "shed", glyph), None, "{screen}");
    }
}

#[tokio::test]
async fn the_dots_list_what_that_machine_makes_and_a_click_takes_one() {
    let (_client, mut conn, mut app) = herd("full").await;
    ops(&mut conn).await;
    let screen = painted(&mut app, W, H);
    let (x, y) = on_heading(&screen, "shed", '…').expect("the dots");
    press(&mut app, x, y);
    let menu = painted(&mut app, W, H);
    assert!(menu.contains("new on shed"), "{menu}");
    for pane_op in ["split", "zoom", "focus", "layout", "size"] {
        assert!(
            !menu.contains(&format!("  {pane_op}  ")),
            "{pane_op} is not made:\n{menu}"
        );
    }
    let (at, line) = menu
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("a shell on shed"))
        .unwrap_or_else(|| panic!("no shell row:\n{menu}"));
    let x = line
        .find("a shell")
        .map(|b| line[..b].chars().count())
        .expect("drawn");
    press(&mut app, x as u16, at as u16);
    let sent = ops(&mut conn).await;
    assert_eq!(
        (&sent[0]["op"], &sent[0]["node"]),
        (&json!("native.create"), &json!("01JSHED"))
    );

    let (x, y) = on_heading(&painted(&mut app, W, H), "shed", '…').expect("the dots");
    press(&mut app, x, y);
    painted(&mut app, W, H);
    key(&mut app, KeyCode::Char('p'), KeyModifiers::NONE);
    let ask = painted(&mut app, W, H);
    assert!(ask.contains("01JSHED"), "no machine is asked for:\n{ask}");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    press(&mut app, x, y);
    painted(&mut app, W, H);
    press(&mut app, W - 1, H - 1);
    assert!(
        !painted(&mut app, W, H).contains("new on shed"),
        "a click outside closes it"
    );
}

#[tokio::test]
async fn the_navigator_adds_to_the_machine_it_is_on() {
    for (c, shift) in [('n', false), ('N', true)] {
        let (_client, mut conn, mut app) = herd("full").await;
        painted(&mut app, W, H);
        ops(&mut conn).await;
        prefix(&mut app, 'w');
        key(&mut app, KeyCode::Char('4'), KeyModifiers::NONE);
        let on = match shift {
            true => KeyModifiers::SHIFT,
            false => KeyModifiers::NONE,
        };
        key(&mut app, KeyCode::Char(c), on);
        match shift {
            true => assert!(painted(&mut app, W, H).contains("new on ")),
            false => {
                let sent = ops(&mut conn).await;
                assert_eq!(
                    (&sent[0]["op"], &sent[0]["node"]),
                    (&json!("native.create"), &json!("01JSHED"))
                );
            }
        }
    }
}

#[tokio::test]
async fn the_bars_menu_leads_with_a_shell_on_the_focused_machine() {
    let (_client, mut conn, mut app) = herd("full").await;
    painted(&mut app, W, H);
    ops(&mut conn).await;
    key(&mut app, KeyCode::Char('b'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('N'), KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let sent = ops(&mut conn).await;
    assert_eq!(
        (&sent[0]["op"], &sent[0]["node"]),
        (&json!("native.create"), &json!("01JNODE"))
    );
}

#[tokio::test]
async fn a_prompt_is_edited_where_the_caret_is() {
    let (_client, mut conn, mut app) = herd("full").await;
    painted(&mut app, W, H);
    ops(&mut conn).await;
    let screen = painted(&mut app, W, H);
    let (x, y) = on_heading(&screen, "shed", '…').expect("the dots");
    press(&mut app, x, y);
    key(&mut app, KeyCode::Char('p'), KeyModifiers::NONE);
    typed(&mut app, "argo test");
    key(&mut app, KeyCode::Home, KeyModifiers::NONE);
    typed(&mut app, "c");
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    typed(&mut app, "check");
    assert!(painted(&mut app, W, H).contains("cargo check▏"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let sent = ops(&mut conn).await;
    assert_eq!(sent[0]["command"], "cargo check", "{sent:?}");

    prefix(&mut app, 'g');
    typed(&mut app, "zz");
    key(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
    typed(&mut app, "sed");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    typed(&mut app, "h");
    assert!(painted(&mut app, W, H).contains("sh▏ed"), "go to");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);

    prefix(&mut app, '/');
    typed(&mut app, "ab");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert!(painted(&mut app, W, H).contains("/▏ab"), "find");
}
