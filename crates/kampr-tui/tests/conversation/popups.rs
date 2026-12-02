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

#[tokio::test]
async fn a_host_menu_key_whose_row_is_out_of_sight_shows_it_before_it_acts() {
    for (letter, row) in [
        ('n', "New session"),
        ('N', "New…"),
        ('c', "Claude without a terminal"),
        ('u', "muffit session"),
    ] {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let offers = node(json!({ "native": true, "resume": true, "claude": true, "muffit": true }));
        let mut app = ready(&conn, &mut events, &client, offers, json!([])).await;
        let asked = conn.sent("manage").await;
        let records: Vec<Value> = (0..20)
            .map(|n| json!({ "id": format!("r{n}"), "argv": [format!("job-{n}.")], "cwd": "/srv" }))
            .collect();
        let ack = json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true, "resumable": records });
        answered(&conn, &mut app, ack).await;
        host_menu(&mut app);
        assert!(painted(&mut app, W, 40).contains(row), "{row} is not offered");
        for _ in 0..19 {
            key(&mut app, KeyCode::Down);
        }
        let deep = painted(&mut app, W, 8);
        assert!(deep.contains("job-19.") && !deep.contains(row), "{deep}");
        let _ = conn.heard().await;

        painted(&mut app, W, 3);
        press(&mut app, 'x');
        key(&mut app, KeyCode::Enter);
        assert!(
            manages(&conn.heard().await).is_empty(),
            "a record with no room to be drawn was taken"
        );
        painted(&mut app, W, 8);

        press(&mut app, letter);
        assert!(manages(&conn.heard().await).is_empty(), "{row} ran unseen");
        let shown = painted(&mut app, W, 8);
        assert!(
            shown.contains(row) && shown.contains(" comingclean "),
            "{row}:\n{shown}"
        );
        // What stands under it is not the picked record any more.
        press(&mut app, 'x');
        assert!(
            manages(&conn.heard().await).is_empty(),
            "a record nobody could see was dismissed"
        );
        painted(&mut app, W, 8);
        press(&mut app, letter);
        painted(&mut app, W, 8);
        press(&mut app, letter);
        assert!(
            !painted(&mut app, W, 40).contains("resume after reboot · 20"),
            "{row} did not run on the press that could see it"
        );
    }
}
