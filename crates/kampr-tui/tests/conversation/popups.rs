//! A list in a popup with more rows than the screen has.

use super::headless::{answered, host_menu, key, manages, node, press, ready};
use super::*;

const NODE: &str = "01JNODE";
const W: u16 = 120;
const H: u16 = 14;

#[tokio::test]
async fn the_conversation_chosen_to_resume_is_always_on_screen() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let offers = node(json!({ "claude": true }));
    let mut app = ready(&conn, &mut events, &client, offers, json!([])).await;
    let _ = conn.heard().await;
    host_menu(&mut app);
    press(&mut app, 'c');
    key(&mut app, KeyCode::Enter);
    let asked = conn.sent("manage").await;
    let stored: Vec<Value> = (0..30)
        .map(|n| json!({ "id": format!("s{n}"), "title": format!("chat number {n}.") }))
        .collect();
    let ack = json!({ "t": "managed", "rid": asked["rid"], "op": "claude.resumable", "ok": true, "resumable": stored });
    answered(&conn, &mut app, ack).await;
    for n in 0..30 {
        key(&mut app, KeyCode::Down);
        let screen = painted(&mut app, W, H);
        assert!(screen.contains(&format!("▸ chat number {n}.")), "{n}:\n{screen}");
    }
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "claude.resume", "node": NODE, "id": "s29" })]
    );
}

#[tokio::test]
async fn the_program_chosen_to_resume_is_always_on_screen() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let offers = node(json!({ "native": true, "resume": true }));
    let mut app = ready(&conn, &mut events, &client, offers, json!([])).await;
    let asked = conn.sent("manage").await;
    let records: Vec<Value> = (0..20)
        .map(|n| json!({ "id": format!("r{n}"), "argv": [format!("job-{n}.")], "cwd": "/srv" }))
        .collect();
    let ack = json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true, "resumable": records });
    answered(&conn, &mut app, ack).await;
    host_menu(&mut app);
    for n in 0..20 {
        let screen = painted(&mut app, W, H);
        assert!(
            screen
                .lines()
                .any(|l| l.contains('▸') && l.contains(&format!("job-{n}."))),
            "{n}:\n{screen}"
        );
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    let sent = manages(&conn.heard().await);
    assert_eq!(
        sent,
        [json!({ "t": "manage", "op": "native.resume", "node": NODE, "id": "r19" })]
    );
}
