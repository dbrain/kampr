//! Claude with no terminal and the programs to resume after a reboot (docs/21 "Starting a
//! conversation without a terminal", docs/25), from the keyboard.

use super::*;
use kampr_tui::app::View;
use kampr_tui::manage::Target;

type Events = tokio::sync::broadcast::Receiver<Event>;

const NODE: &str = "01JNODE";

pub(super) fn greet_node(conn: &Conn, node: Value, panes: Value) {
    conn.send(json!({
        "t": "hello", "protocol": 1, "node_id": NODE, "node_name": "comingclean",
        "build": "0.1.29", "role": "full",
        "caps": { "push": false, "scrollback": true, "conversation": true, "manage": true }
    }));
    conn.send(json!({ "t": "herd", "nodes": [node], "panes": panes }));
    conn.send(json!({ "t": "prefs", "panes": {} }));
}

pub(super) fn node(extra: Value) -> Value {
    let mut node = json!({ "id": NODE, "name": "comingclean", "kind": "local", "online": true });
    for (k, v) in extra.as_object().expect("fields") {
        node[k] = v.clone();
    }
    node
}

pub(super) async fn ready(
    conn: &Conn,
    events: &mut Events,
    client: &Arc<Client>,
    node: Value,
    panes: Value,
) -> App {
    greet_node(conn, node, panes);
    until(events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = app(client);
    app.absorb(&Event::Herd);
    app
}

pub(super) fn key(app: &mut App, code: KeyCode) {
    app.press(KeyEvent::new(code, KeyModifiers::NONE));
}

pub(super) fn press(app: &mut App, c: char) {
    key(app, KeyCode::Char(c));
}

fn typed(app: &mut App, words: &str) {
    words.chars().for_each(|c| press(app, c));
}

/// The ack lands on a task; the next key is what settles it into the app.
pub(super) async fn answered(conn: &Conn, app: &mut App, ack: Value) {
    conn.send(ack);
    tokio::time::sleep(SETTLE).await;
    key(app, KeyCode::F(12));
}

pub(super) fn host_menu(app: &mut App) {
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    press(app, 'w');
    press(app, '.');
}

pub(super) fn manages(frames: &[Value]) -> Vec<Value> {
    frames
        .iter()
        .filter(|f| f["t"] == json!("manage"))
        .map(|f| {
            let mut f = f.clone();
            f.as_object_mut().unwrap().remove("rid");
            f
        })
        .collect()
}

#[tokio::test]
async fn a_claude_with_no_terminal_is_started_or_resumed_from_the_host_menu() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = ready(
        &conn,
        &mut events,
        &client,
        node(json!({ "claude": true })),
        json!([]),
    )
    .await;
    let _ = conn.heard().await;

    host_menu(&mut app);
    assert!(painted(&mut app, 120, 30).contains("Claude without a terminal"));
    press(&mut app, 'c');
    typed(&mut app, "/srv/app");
    key(&mut app, KeyCode::Enter);
    let asked = conn.sent("manage").await;
    assert_eq!(asked["op"], json!("claude.resumable"));
    assert_eq!(asked["node"], json!(NODE));
    assert_eq!(asked["cwd"], json!("/srv/app"));
    answered(
        &conn,
        &mut app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "claude.resumable", "ok": true,
                "resumable": [{ "id": "s-old", "cwd": "/srv/app", "title": "the parser work" }] }),
    )
    .await;
    assert!(painted(&mut app, 120, 30).contains("the parser work"));

    typed(&mut app, "look at the logs");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await),
        [
            json!({ "t": "manage", "op": "claude.create", "node": NODE, "cwd": "/srv/app", "prompt": "look at the logs" })
        ]
    );

    host_menu(&mut app);
    press(&mut app, 'c');
    typed(&mut app, "/srv/app");
    key(&mut app, KeyCode::Enter);
    let asked = conn.sent("manage").await;
    answered(
        &conn,
        &mut app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "claude.resumable", "ok": true,
                "resumable": [{ "id": "s-old", "cwd": "/srv/app", "title": "the parser work" }] }),
    )
    .await;
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "claude.resume", "node": NODE, "id": "s-old" })]
    );
}

// A Claude with no terminal and a muffit session have no grid to watch: each is its conversation,
// and is listed with the host's background sessions rather than among its terminals.
#[tokio::test]
async fn a_pane_with_no_terminal_opens_on_its_conversation_and_is_listed_in_the_background() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let headless = json!({ "id": "01JNODE/c:k1", "node_id": NODE, "agent": "claude", "cwd": "/srv/app",
        "agent_status": "idle", "rows": 0, "converses": true });
    let muffit = json!({ "id": "01JNODE/m:s1", "node_id": NODE, "agent": "muffit", "provider": "muffit",
        "agent_status": "idle", "rows": 0, "converses": true });
    let shell = json!({ "id": "01JNODE/w1:p1", "node_id": NODE, "workspace": "pissant",
        "agent_status": "idle", "rows": 24 });
    let mut app = ready(
        &conn,
        &mut events,
        &client,
        node(json!({ "claude": true })),
        json!([headless, muffit, shell]),
    )
    .await;
    assert_eq!(app.view("01JNODE/c:k1"), View::Conversation);
    assert_eq!(app.view("01JNODE/m:s1"), View::Conversation);
    assert_eq!(app.view("01JNODE/w1:p1"), View::Terminal);
    let screen = painted(&mut app, 120, 30);
    assert!(
        screen.contains("◉ 2"),
        "both belong in the background list:\n{screen}"
    );
}

#[tokio::test]
async fn a_node_without_headless_claude_is_not_offered_one() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let mut app = ready(&conn, &mut events, &client, node(json!({})), json!([])).await;
    host_menu(&mut app);
    assert!(!painted(&mut app, 120, 30).contains("Claude without a terminal"));
}

#[tokio::test]
async fn a_busy_hand_over_is_asked_about_and_sent_again_with_interrupt() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let headless = json!({ "id": "01JNODE/c:k1", "node_id": NODE, "agent": "claude",
        "agent_status": "working", "rows": 24, "converses": true });
    let terminal = json!({ "id": "01JNODE/n:k2", "node_id": NODE, "agent": "claude", "provider": "native",
        "agent_status": "idle", "rows": 24 });
    let mut app = ready(
        &conn,
        &mut events,
        &client,
        node(json!({ "claude": true, "native": true })),
        json!([headless, terminal]),
    )
    .await;
    let _ = conn.heard().await;

    let menu = |app: &mut App, pane: &str| {
        let state = client.state();
        let caps = state.caps();
        app.manage
            .context(Target::Pane, &state.herd, pane, &caps, state.role);
    };
    menu(&mut app, "01JNODE/c:k1");
    let screen = painted(&mut app, 120, 30);
    assert!(
        screen.contains("open in terminal") && screen.contains("end"),
        "{screen}"
    );
    press(&mut app, 't');
    let asked = conn.sent("manage").await;
    assert_eq!(asked["op"], json!("claude.to_terminal"));
    assert_eq!(asked["at"], json!("01JNODE/c:k1"));
    assert_eq!(asked["interrupt"], Value::Null, "an idle Claude is just moved");
    answered(
        &conn,
        &mut app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "claude.to_terminal", "ok": false,
                "code": "busy", "message": "Claude is busy: moving it now stops the turn in progress." }),
    )
    .await;
    let screen = painted(&mut app, 120, 30);
    assert!(
        screen.contains("moving it now stops the turn in progress"),
        "{screen}"
    );
    press(&mut app, 'y');
    let again = conn.sent("manage").await;
    assert_eq!(again["op"], json!("claude.to_terminal"));
    assert_eq!(again["interrupt"], json!(true));

    menu(&mut app, "01JNODE/c:k1");
    press(&mut app, 'e');
    assert!(
        manages(&conn.heard().await).is_empty(),
        "ending is confirmed first"
    );
    press(&mut app, 'y');
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "claude.end", "at": "01JNODE/c:k1" })]
    );

    menu(&mut app, "01JNODE/n:k2");
    assert!(painted(&mut app, 120, 30).contains("continue without terminal"));
    press(&mut app, 'h');
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "claude.from_terminal", "at": "01JNODE/n:k2" })]
    );
}

// A 0.1.153 node keeps sessions and refuses the op, which a direct connection would show and
// audit on every connect.
#[tokio::test]
async fn a_node_that_keeps_sessions_but_cannot_resume_them_is_not_asked() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = ready(
        &conn,
        &mut events,
        &client,
        node(json!({ "native": true })),
        json!([]),
    )
    .await;
    app.absorb(&Event::Herd);
    assert!(manages(&conn.heard().await).is_empty());
}

#[tokio::test]
async fn programs_to_resume_after_a_reboot_are_asked_for_listed_and_resumed_or_dismissed() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = ready(
        &conn,
        &mut events,
        &client,
        node(json!({ "native": true, "resume": true })),
        json!([]),
    )
    .await;
    let asked = conn.sent("manage").await;
    assert_eq!(asked["op"], json!("native.resumable"));
    assert_eq!(asked["node"], json!(NODE));
    answered(
        &conn,
        &mut app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true, "resumable": [
            { "id": "01k8/1", "label": "work", "argv": ["nvim", "-S", "/home/u/s.vim"], "cwd": "/home/u" },
            { "id": "01k8/2", "argv": ["htop", "it's"], "cwd": "/home/u" }] }),
    )
    .await;
    app.absorb(&Event::Herd);
    assert!(
        manages(&conn.heard().await).is_empty(),
        "asked once per socket, not on every herd frame"
    );

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
    let herd = painted(&mut app, 120, 30);
    assert!(herd.contains("resume after reboot"), "{herd}");
    assert!(herd.contains("nvim -S /home/u/s.vim"), "{herd}");
    assert!(
        herd.contains("htop 'it'\\''s'"),
        "each argument is shown quoted:\n{herd}"
    );

    host_menu(&mut app);
    let menu = painted(&mut app, 120, 30);
    assert!(menu.contains("nvim -S /home/u/s.vim"), "{menu}");
    key(&mut app, KeyCode::Down);
    press(&mut app, 'x');
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "native.resume.dismiss", "node": NODE, "id": "01k8/2" })]
    );
    key(&mut app, KeyCode::Up);
    painted(&mut app, 120, 30);
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "native.resume", "node": NODE, "id": "01k8/1" })]
    );
    assert!(!painted(&mut app, 120, 30).contains("nvim -S"), "both are spent");
}

fn records(n: usize) -> Value {
    (0..n)
        .map(|i| {
            json!({ "id": format!("01k8/{i}"), "argv": ["run", format!("job-{i}"), "x".repeat(90), format!("end-{i}")],
                    "cwd": format!("/srv/dir-{i}") })
        })
        .collect()
}

async fn offering(conn: &mut Conn, app: &mut App, n: usize) {
    let asked = conn.sent("manage").await;
    answered(
        conn,
        app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true, "resumable": records(n) }),
    )
    .await;
}

fn herd_screen(app: &mut App) {
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
}

#[tokio::test]
async fn a_long_list_to_resume_is_three_rows_and_a_command_runs_only_once_it_was_on_screen_whole() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let offers = node(json!({ "native": true, "resume": true }));
    let mut app = ready(&conn, &mut events, &client, offers, json!([])).await;
    offering(&mut conn, &mut app, 8).await;

    herd_screen(&mut app);
    let herd = painted(&mut app, 100, 40);
    assert!(herd.contains("resume after reboot · 8"), "{herd}");
    assert_eq!(
        herd.matches("· /srv/dir-").count(),
        3,
        "one row each, three of them:\n{herd}"
    );
    assert!(herd.contains("5 more"), "{herd}");

    host_menu(&mut app);
    for code in [KeyCode::Enter, KeyCode::Char('x'), KeyCode::Char('n')] {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
        assert!(
            manages(&conn.heard().await).is_empty(),
            "{code:?} ran before anything was drawn"
        );
    }
    painted(&mut app, 100, 40);
    key(&mut app, KeyCode::Up);
    let small = painted(&mut app, 100, 6);
    key(&mut app, KeyCode::Enter);
    assert!(manages(&conn.heard().await).is_empty(), "ran half read:\n{small}");
    assert!(painted(&mut app, 100, 6).contains("command"), "and said why");

    let menu = painted(&mut app, 100, 40);
    assert!(
        menu.contains("resume after reboot · 8") && menu.contains("5 more"),
        "{menu}"
    );
    assert!(
        menu.contains("end-0") && !menu.contains("end-1 "),
        "only the one picked is whole:\n{menu}"
    );
    assert!(menu.matches('x').count() >= 90, "{menu}");
    for code in [[KeyCode::Down; 4].as_slice(), &[KeyCode::Enter]].concat() {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    assert!(
        manages(&conn.heard().await).is_empty(),
        "the one drawn is not the one picked"
    );
    let menu = painted(&mut app, 100, 40);
    assert!(menu.contains("end-4") && menu.contains("/srv/dir-4"), "{menu}");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "native.resume", "node": NODE, "id": "01k8/4" })]
    );
}

#[tokio::test]
async fn a_list_to_resume_folds_to_its_count_stays_folded_and_goes_all_at_once_when_asked_twice() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let offers = node(json!({ "native": true, "resume": true }));
    let mut app = ready(&conn, &mut events, &client, offers, json!([])).await;
    let dir = tempfile::tempdir().expect("a config dir");
    app.remember_in(dir.path().to_path_buf());
    app.list(kampr_tui::sidebar::Listing::Machines);
    offering(&mut conn, &mut app, 4).await;

    host_menu(&mut app);
    assert!(painted(&mut app, 120, 40).contains("r hide"));
    press(&mut app, 'r');
    let menu = painted(&mut app, 120, 40);
    assert!(
        menu.contains("resume after reboot · 4") && !menu.contains("job-"),
        "{menu}"
    );
    assert!(
        menu.contains("r show") && !menu.contains("enter resume"),
        "{menu}"
    );
    key(&mut app, KeyCode::Enter);
    press(&mut app, 'x');
    press(&mut app, 'X');
    press(&mut app, 'X');
    assert!(
        manages(&conn.heard().await).is_empty(),
        "nothing acts on a row that is not shown"
    );
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    herd_screen(&mut app);
    let herd = painted(&mut app, 120, 40);
    assert!(
        herd.contains("resume after reboot · 4") && !herd.contains("job-"),
        "{herd}"
    );

    let kept = kampr_tui::prefs::Prefs::load(dir.path());
    assert!(kept.hosts.resumes_folded(NODE), "{kept:?}");

    host_menu(&mut app);
    press(&mut app, 'r');
    press(&mut app, 'X');
    assert!(painted(&mut app, 120, 40).contains("X again dismisses all 4"));
    key(&mut app, KeyCode::Down);
    press(&mut app, 'X');
    assert!(
        manages(&conn.heard().await).is_empty(),
        "another key between takes it back"
    );
    press(&mut app, 'X');
    let sent = manages(&conn.heard().await);
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert!(
        sent.iter().all(|m| m["op"] == "native.resume.dismiss"),
        "{sent:?}"
    );
    assert!(!painted(&mut app, 120, 40).contains("resume after reboot"));
}

#[tokio::test]
async fn a_list_to_resume_is_all_run_when_asked_twice_and_none_of_it_is_opened() {
    let pane = |id: &str| json!({ "id": format!("{NODE}/n:{id}"), "node_id": NODE, "provider": "native", "rows": 24 });
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let offers = node(json!({ "native": true, "resume": true, "resumes": 1 }));
    let mut app = ready(&conn, &mut events, &client, offers, json!([pane("mine")])).await;
    offering(&mut conn, &mut app, 4).await;

    host_menu(&mut app);
    assert!(painted(&mut app, 120, 40).contains("R all"));
    press(&mut app, 'X');
    press(&mut app, 'R');
    assert!(painted(&mut app, 120, 40).contains("R again resumes all 4"));
    press(&mut app, 'X');
    assert!(
        manages(&conn.heard().await).is_empty(),
        "one key's first press is not another's second"
    );
    press(&mut app, 'R');
    press(&mut app, 'R');
    let sent: Vec<Value> = conn.heard().await;
    let ran = manages(&sent);
    let ids: Vec<&str> = ran.iter().filter_map(|m| m["id"].as_str()).collect();
    assert_eq!(ids, ["01k8/0", "01k8/1", "01k8/2", "01k8/3"]);
    assert!(ran.iter().all(|m| m["op"] == "native.resume"), "{ran:?}");
    assert!(!painted(&mut app, 120, 40).contains("resume after reboot"));

    let made = json!([pane("mine"), pane("s0")]);
    let marked = node(json!({ "native": true, "resume": true, "resumes": 2 }));
    conn.send(json!({ "t": "herd", "nodes": [marked], "panes": made }));
    for (i, asked) in sent.iter().enumerate() {
        let pane = format!("{NODE}/n:s{i}");
        let ack =
            json!({ "t": "managed", "rid": asked["rid"], "op": "native.resume", "ok": true, "id": pane });
        answered(&conn, &mut app, ack).await;
    }
    app.absorb(&Event::Herd);
    offering(&mut conn, &mut app, 4).await;
    let screen = painted(&mut app, 120, 40);
    assert!(
        !screen.contains("resume after reboot"),
        "an answer from before they ran offered them again:\n{screen}"
    );
    assert_eq!(app.focused(), Some("01JNODE/n:mine"), "one of them was opened");
}

#[tokio::test]
async fn a_lost_shell_is_listed_by_name_place_and_age_and_a_crash_is_asked_about_at_once() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let shell = json!([{ "id": format!("{NODE}/n:s1"), "node_id": NODE, "provider": "native", "rows": 24 }]);
    let offers = node(json!({ "native": true, "resume": true }));
    let mut app = ready(&conn, &mut events, &client, offers, shell).await;
    let asked = conn.sent("manage").await;
    answered(
        &conn,
        &mut app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true, "resumable": [] }),
    )
    .await;

    let marked = node(json!({ "native": true, "resume": true, "resumes": 7 }));
    conn.send(json!({ "t": "herd", "nodes": [marked], "panes": [] }));
    tokio::time::sleep(SETTLE).await;
    app.absorb(&Event::Herd);
    let asked = conn.sent("manage").await;
    assert_eq!(asked["op"], json!("native.resumable"));
    app.absorb(&Event::Herd);
    assert!(
        manages(&conn.heard().await).is_empty(),
        "asked once about a crash"
    );
    let ended = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 3 * 3600;
    answered(
        &conn,
        &mut app,
        json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true, "resumable": [
            { "id": "s1/shell", "shell": true, "label": "build box", "argv": ["/bin/zsh", "-l"],
              "cwd": "/srv/app", "workspace": "My API", "ended": ended }] }),
    )
    .await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
    let herd = painted(&mut app, 120, 30);
    assert!(
        herd.contains("build box · My API · /srv/app · shell, ended 3h ago"),
        "{herd}"
    );
    assert!(
        !herd.contains("/bin/zsh"),
        "a shell is not a command to read before it runs:\n{herd}"
    );
    host_menu(&mut app);
    assert!(painted(&mut app, 120, 30).contains("shell, ended 3h ago"));
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await).pop(),
        Some(json!({ "t": "manage", "op": "native.resume", "node": NODE, "id": "s1/shell" }))
    );
}

#[tokio::test]
async fn a_muffit_session_is_started_from_the_host_menu_and_from_new_and_its_pane_opened() {
    for from_new in [false, true] {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let mut app = ready(
            &conn,
            &mut events,
            &client,
            node(json!({ "muffit": true })),
            json!([]),
        )
        .await;
        let _ = conn.heard().await;
        match from_new {
            false => {
                host_menu(&mut app);
                press(&mut app, 'u');
            }
            true => {
                app.clicked(Click::New);
                assert!(painted(&mut app, 120, 30).contains("a muffit session"));
                press(&mut app, 'u');
            }
        }
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter);
        assert!(
            manages(&conn.heard().await).is_empty(),
            "a session in the background is its message"
        );
        key(&mut app, KeyCode::BackTab);
        app.paste("/srv/app");
        key(&mut app, KeyCode::Enter);
        typed(&mut app, "fix it");
        key(&mut app, KeyCode::Enter);
        let asked = conn.sent("manage").await;
        assert_eq!(
            [
                &asked["op"],
                &asked["node"],
                &asked["cwd"],
                &asked["prompt"],
                &asked["terminal"]
            ],
            [
                &json!("muffit.create"),
                &json!(NODE),
                &json!("/srv/app"),
                &json!("fix it"),
                &Value::Null
            ]
        );
        let made = json!({ "id": "01JNODE/m:1", "node_id": NODE, "provider": "muffit",
            "agent_status": "working", "rows": 0, "converses": true });
        conn.send(json!({ "t": "managed", "rid": asked["rid"], "op": "muffit.create", "ok": true, "id": "01JNODE/m:1" }));
        conn.send(json!({ "t": "herd", "nodes": [node(json!({ "muffit": true }))], "panes": [made] }));
        tokio::time::sleep(SETTLE).await;
        painted(&mut app, 120, 30);
        app.absorb(&Event::Herd);
        painted(&mut app, 120, 30);
        assert_eq!(app.focused(), Some("01JNODE/m:1"));
    }
}

#[tokio::test]
async fn a_muffit_tui_needs_no_message_and_a_node_without_muffit_offers_none() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = ready(
        &conn,
        &mut events,
        &client,
        node(json!({ "muffit": true })),
        json!([]),
    )
    .await;
    let _ = conn.heard().await;
    host_menu(&mut app);
    press(&mut app, 'u');
    key(&mut app, KeyCode::Up);
    press(&mut app, ' ');
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        manages(&conn.heard().await),
        [json!({ "t": "manage", "op": "muffit.create", "node": NODE, "terminal": true })]
    );

    let mut bare = ready(&conn, &mut events, &client, node(json!({})), json!([])).await;
    host_menu(&mut bare);
    assert!(!painted(&mut bare, 120, 30).contains("muffit"));
    press(&mut bare, 'u');
    key(&mut bare, KeyCode::Esc);
    bare.clicked(Click::New);
    assert!(!painted(&mut bare, 120, 30).contains("muffit"));
}

#[tokio::test]
async fn a_muffit_pane_offers_only_its_close_and_a_kept_session_closes_and_forgets_from_its_own_menu() {
    let cases = [
        (
            json!({ "id": "01JNODE/m:1", "provider": "muffit" }),
            'c',
            true,
            "close",
        ),
        (
            json!({ "id": "01JNODE/n:1", "provider": "native", "detached": true }),
            'c',
            true,
            "close",
        ),
        (
            json!({ "id": "01JNODE/n:1", "provider": "native", "exited": { "code": 0 } }),
            'x',
            false,
            "native.forget",
        ),
    ];
    for (extra, press_key, confirms, op) in cases {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let mut made = json!({ "node_id": NODE, "agent_status": "idle", "rows": 24, "converses": true });
        for (k, v) in extra.as_object().expect("fields") {
            made[k] = v.clone();
        }
        let mut app = ready(
            &conn,
            &mut events,
            &client,
            node(json!({ "native": true })),
            json!([made]),
        )
        .await;
        let _ = conn.heard().await;
        app.clicked(Click::Menu(kampr_tui::mouse::Menu::Pane(
            extra["id"].as_str().unwrap().into(),
        )));
        let screen = painted(&mut app, 120, 30);
        assert_eq!(
            screen.contains("split right"),
            extra["provider"] == "native",
            "{screen}"
        );
        press(&mut app, press_key);
        if confirms {
            key(&mut app, KeyCode::Enter);
        }
        assert_eq!(
            manages(&conn.heard().await),
            [json!({ "t": "manage", "op": op, "at": extra["id"] })]
        );
    }
}
