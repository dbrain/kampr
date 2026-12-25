//! Moving a machine up and down the navigator.

use crate::docker_rows::host;
use crate::shell::{Conn, Fake, painted, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Client, Event};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use serde_json::{Value, json};
use std::sync::Arc;

const W: u16 = 160;
const H: u16 = 40;

fn machines() -> Vec<Value> {
    let mut child = host("01JSEA-c-1", "boxed");
    child["kind"] = json!("peer");
    child["parent"] = json!("01JSEA");
    let peer = |id: &str, name: &str| {
        let mut node = host(id, name);
        node["kind"] = json!("peer");
        node
    };
    vec![
        host("01JNODE", "comingclean"),
        peer("01JSEA", "seashell"),
        peer("01JTOP", "topaz"),
        child,
    ]
}

async fn desk(role: &str, offered: bool) -> (App, Arc<Client>, Conn) {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.send(json!({
        "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "comingclean",
        "build": "0.1.165", "role": role, "caps": { "manage": true, "herd.order": offered }
    }));
    conn.send(json!({ "t": "herd", "nodes": machines(), "panes": [] }));
    conn.send(json!({ "t": "prefs", "panes": {} }));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.list(kampr_tui::sidebar::Listing::Machines);
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE));
    (app, client, conn)
}

fn picked(app: &mut App) -> String {
    let screen = painted(app, W, H);
    let row = app.picked_row().expect("the navigator is open");
    let (_, rect) = app.layout.rows[row];
    let line: String = screen
        .lines()
        .nth(rect.y as usize)
        .expect("a row")
        .chars()
        .take(rect.width as usize)
        .collect();
    line
}

fn to(app: &mut App, name: &str) {
    for _ in 0..20 {
        if picked(app).contains(name) {
            return;
        }
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    panic!("never reached {name}:\n{}", painted(app, W, H));
}

async fn orders(conn: &mut Conn) -> Vec<Value> {
    conn.heard()
        .await
        .into_iter()
        .filter(|f| f["op"] == "herd.order")
        .map(|f| f["nodes"].clone())
        .collect()
}

#[tokio::test]
async fn shift_j_and_k_move_the_machine_and_the_selection_goes_with_it() {
    let (mut app, client, mut conn) = desk("full", true).await;
    let mut events = client.events();
    to(&mut app, "seashell");
    app.key(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT));
    assert_eq!(orders(&mut conn).await, [json!(["01JNODE", "01JTOP", "01JSEA"])]);

    let mut moved = machines();
    for (at, order) in [(0, 0), (2, 1), (1, 2)] {
        moved[at]["order"] = json!(order);
    }
    conn.send(json!({ "t": "herd.patch", "added": {}, "removed_ids": [], "changed": { "nodes": moved } }));
    until(&mut events, |e| matches!(e, Event::Herd).then_some(())).await;
    app.absorb(&Event::Herd);
    let screen = painted(&mut app, W, H);
    assert!(
        screen.find("topaz") < screen.find("seashell"),
        "the row moved:\n{screen}"
    );
    assert!(
        screen.find("seashell") < screen.find("boxed"),
        "its container came too:\n{screen}"
    );
    assert!(picked(&mut app).contains("seashell"), "{}", picked(&mut app));

    app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::SHIFT));
    assert_eq!(
        orders(&mut conn).await,
        [json!(["01JNODE", "01JSEA", "01JTOP"])],
        "a terminal that reports shift apart from the letter"
    );
    app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    app.absorb(&Event::Herd);
    assert!(
        !picked(&mut app).contains("seashell"),
        "the selection is the operator's again once they move it"
    );
}

#[tokio::test]
async fn a_move_that_is_not_offered_says_why_and_sends_nothing() {
    for (role, offered, on, key, says) in [
        ("full", true, "comingclean", 'K', "already the first"),
        ("full", true, "topaz", 'J', "already the last"),
        ("full", true, "boxed", 'J', "stays under its host"),
        ("full", false, "seashell", 'J', "keeps no order"),
        ("readonly", true, "seashell", 'J', "read-only"),
    ] {
        let (mut app, _client, mut conn) = desk(role, offered).await;
        to(&mut app, on);
        app.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::SHIFT));
        let screen = painted(&mut app, W, H);
        assert!(screen.contains(says), "{role} {on} {key}:\n{screen}");
        assert!(orders(&mut conn).await.is_empty(), "{role} {on} {key}");
    }
}

#[tokio::test]
async fn the_footer_and_the_help_name_the_keys() {
    let (mut app, _client, _conn) = desk("full", true).await;
    assert!(painted(&mut app, 220, H).contains("K/J move machine"));
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    let help = painted(&mut app, 220, 200);
    assert!(help.contains("in the sidebar: K / J"), "{help}");
}
