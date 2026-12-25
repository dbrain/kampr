//! A screen too narrow for the sidebar and a pane: the sidebar covers the pane, so it goes whenever
//! the keys go back to the pane.

use crate::shell::{Conn, Fake, painted, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Client, Event};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use kampr_tui::keymap::Mode;
use serde_json::{Value, json};
use std::sync::Arc;

const NODE: &str = "01JNODE";
const PANE: &str = "01JNODE/w1:p1";

async fn desk() -> (Arc<Client>, Conn, App) {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    conn.greet(
        json!([{ "id": NODE, "name": "comingclean", "kind": "local", "online": true,
                 "native": true, "claude": true, "muffit": true, "resume": true }]),
        json!([{ "id": PANE, "node_id": NODE, "workspace_id": "01JNODE/w1", "tab_id": "01JNODE/w1:t1",
                 "workspace": "herdr", "tab": "1", "agent_status": "idle", "rows": 4, "cols": 12 }]),
        "full",
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.list(kampr_tui::sidebar::Listing::Machines);
    app.refocus();
    app.absorb(&Event::Herd);
    let asked = conn
        .heard()
        .await
        .into_iter()
        .find(|f| f["op"] == "native.resumable")
        .expect("asked what to resume");
    conn.send(
        json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true,
                "resumable": [{ "id": "r1", "argv": ["htop"], "cwd": "/srv" }] }),
    );
    let _ = conn.heard().await;
    (client, conn, app)
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn covered(app: &mut App) -> bool {
    painted(app, 60, 30).contains("sessions")
}

fn host_menu(app: &mut App) {
    assert!(!covered(app));
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    press(app, KeyCode::Char('w'));
    assert!(covered(app), "the navigator fills a narrow screen");
    press(app, KeyCode::Char('.'));
    let menu = painted(app, 60, 30);
    assert!(menu.contains("resume after reboot"), "{menu}");
}

fn typed(frames: &[Value]) -> bool {
    frames.iter().any(|f| f["t"] == "input" && f["text"] == "z")
}

#[tokio::test]
async fn every_way_out_of_a_hosts_menu_takes_the_sidebar_off_the_pane_the_keys_go_to() {
    for (code, modal) in [
        (KeyCode::Char('c'), true),
        (KeyCode::Char('u'), true),
        (KeyCode::Char('N'), true),
        (KeyCode::Char('n'), false),
        (KeyCode::Enter, false),
    ] {
        let (_client, mut conn, mut app) = desk().await;
        host_menu(&mut app);
        press(&mut app, code);
        if modal {
            press(&mut app, KeyCode::Esc);
        }
        assert_eq!(app.router.mode(), Mode::Pane, "{code:?}");
        assert!(
            !covered(&mut app),
            "{code:?} leaves the sidebar over the pane the keys go to"
        );
        let _ = conn.heard().await;
        press(&mut app, KeyCode::Char('z'));
        assert!(typed(&conn.heard().await), "{code:?}: the pane has the keys");
    }
}

#[tokio::test]
async fn esc_puts_a_hosts_menu_down_and_stays_in_the_navigator() {
    let (_client, mut conn, mut app) = desk().await;
    host_menu(&mut app);
    let _ = conn.heard().await;
    press(&mut app, KeyCode::Esc);
    assert!(covered(&mut app));
    press(&mut app, KeyCode::Char('z'));
    assert!(
        !typed(&conn.heard().await),
        "a key meant for the sidebar reached the pane under it"
    );
    press(&mut app, KeyCode::Esc);
    assert!(!covered(&mut app));
}

#[tokio::test]
async fn a_screen_narrowed_under_the_navigator_still_shows_what_it_walks() {
    let (_client, _conn, mut app) = desk().await;
    painted(&mut app, 120, 30);
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    press(&mut app, KeyCode::Char('w'));
    assert!(covered(&mut app));
    press(&mut app, KeyCode::Esc);
    assert!(!covered(&mut app));
}
