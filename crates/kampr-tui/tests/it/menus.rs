//! A menu with more rows than the screen has.

use crate::arrange::{desk, key, op};
use crate::press::Press as _;
use crate::shell::painted;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::Role;
use kampr_tui::app::App;
use kampr_tui::mouse::Click;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;

const W: u16 = 120;
const H: u16 = 9;

fn open(app: &mut App) {
    painted(app, W, H);
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
}

/// The menu's rows as they are drawn, with where the marked one is.
fn menu(app: &mut App) -> (Vec<(u16, String)>, Option<usize>) {
    let screen = painted(app, W, H);
    let (popup, rects) = app
        .layout
        .menu
        .clone()
        .unwrap_or_else(|| panic!("no menu:\n{screen}"));
    let lines: Vec<Vec<char>> = screen.lines().map(|l| l.chars().collect()).collect();
    let rows: Vec<(u16, String)> = rects
        .iter()
        .map(|r| {
            let from = usize::from(popup.x + 1);
            let to = usize::from(popup.right() - 1);
            (r.y, lines[usize::from(r.y)][from..to].iter().collect())
        })
        .collect();
    let on = rows.iter().position(|(_, text)| text.contains('▸'));
    (rows, on)
}

fn name(row: &str) -> String {
    row.replace('▸', " ").trim().to_string()
}

#[tokio::test]
async fn the_row_walked_to_is_always_the_one_on_screen_and_the_one_enter_runs() {
    let (_client, mut conn, mut app) = desk(json!(["native.move", "native.swap", "pane.clear"])).await;
    open(&mut app);
    let (rows, on) = menu(&mut app);
    let first = name(&rows[on.expect("a row is marked")].1);
    let mut seen = vec![first.clone()];
    loop {
        key(&mut app, KeyCode::Down);
        let (rows, on) = menu(&mut app);
        let row = name(&rows[on.unwrap_or_else(|| panic!("walked out of sight: {rows:?}"))].1);
        if row == first {
            break;
        }
        assert!(!seen.contains(&row), "{row}: {seen:?}");
        seen.push(row);
    }
    assert!(
        seen.len() > rows.len(),
        "the menu fits, so nothing scrolled: {seen:?}"
    );
    for row in seen.iter().rev() {
        key(&mut app, KeyCode::Up);
        let (rows, on) = menu(&mut app);
        assert_eq!(&name(&rows[on.expect("walked back out of sight")].1), row);
    }
    while !menu(&mut app)
        .0
        .iter()
        .any(|(_, r)| r.contains('▸') && r.contains("clear"))
    {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    assert_eq!(op(&mut conn).await["op"], "pane.clear");
}

#[tokio::test]
async fn a_click_on_a_scrolled_menu_takes_the_row_under_it() {
    let (_client, mut conn, mut app) = desk(json!(["native.move", "native.swap", "pane.clear"])).await;
    open(&mut app);
    key(&mut app, KeyCode::Up);
    let mut y = None;
    for _ in 0..40 {
        y = menu(&mut app)
            .0
            .iter()
            .find(|(_, r)| r.contains("clear"))
            .map(|(y, _)| *y);
        if y.is_some() {
            break;
        }
        key(&mut app, KeyCode::Up);
    }
    let popup = app.layout.menu.clone().expect("a menu").0;
    let click = app.mouse.hit(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: popup.x + 3,
            row: y.expect("a row to clear"),
            modifiers: KeyModifiers::NONE,
        },
        &app.layout,
        Role::Full,
    );
    assert!(matches!(click, Click::Choose(_)), "{click:?}");
    app.clicked(click);
    assert_eq!(op(&mut conn).await["op"], "pane.clear");
}

#[tokio::test]
async fn enter_runs_nothing_from_a_menu_there_is_no_room_to_draw() {
    let (_client, mut conn, mut app) = desk(json!(["pane.clear"])).await;
    open(&mut app);
    painted(&mut app, W, 3);
    let _ = conn.heard().await;
    key(&mut app, KeyCode::Enter);
    assert!(
        !conn.heard().await.iter().any(|f| f["t"] == "manage"),
        "a row nobody could see was run"
    );
    assert!(app.manage.active());
    painted(&mut app, W, H);
    key(&mut app, KeyCode::Enter);
}

#[tokio::test]
async fn a_long_list_of_worktrees_scrolls_to_the_one_being_chosen() {
    let (_client, mut conn, mut app) =
        desk(json!(["worktree.list", "worktree.remove", "worktree.open"])).await;
    open(&mut app);
    key(&mut app, KeyCode::Char('g'));
    key(&mut app, KeyCode::Char('l'));
    let asked = op(&mut conn).await;
    assert_eq!(asked["op"], "worktree.list");
    let trees: Vec<_> = (0..20)
        .map(|n| json!({ "path": format!("/srv/t{n}"), "branch": format!("feature-{n}") }))
        .collect();
    conn.send(
        json!({ "t": "managed", "rid": asked["rid"], "op": "worktree.list", "ok": true,
                      "worktrees": trees }),
    );
    let _ = conn.heard().await;
    for n in 0..20 {
        let (rows, on) = menu(&mut app);
        let on = on.unwrap_or_else(|| panic!("worktree {n} is out of sight: {rows:?}"));
        assert!(rows[on].1.contains(&format!("feature-{n} ")), "{rows:?}");
        key(&mut app, KeyCode::Down);
    }
}

/// What was sent that an operator chose.
async fn ran(conn: &mut crate::shell::Conn) -> Vec<String> {
    let heard = conn.heard().await;
    let ops = heard.iter().filter(|f| f["t"] == "manage");
    ops.map(|f| f["op"].as_str().unwrap_or_default().to_string())
        .filter(|op| op != "native.resumable")
        .collect()
}

#[tokio::test]
async fn a_key_whose_row_is_out_of_sight_shows_it_before_it_runs_it() {
    let (_client, mut conn, mut app) = desk(json!([
        "native.move",
        "native.swap",
        "pane.clear",
        "worktree.list"
    ]))
    .await;
    open(&mut app);
    let shell = |row: &str| row.contains("a shell on comingclean");
    while menu(&mut app).0.iter().any(|(_, row)| shell(row)) {
        key(&mut app, KeyCode::Down);
    }
    let _ = ran(&mut conn).await;

    key(&mut app, KeyCode::Char('+'));
    assert_eq!(ran(&mut conn).await, [""; 0], "a row nobody could see was run");
    let (rows, on) = menu(&mut app);
    assert!(shell(&rows[on.expect("a row is marked")].1), "{rows:?}");
    key(&mut app, KeyCode::Char('+'));
    assert_eq!(ran(&mut conn).await, ["native.create"]);
}

#[tokio::test]
async fn a_digit_whose_worktree_is_out_of_sight_shows_it_before_it_takes_it() {
    let (_client, mut conn, mut app) =
        desk(json!(["worktree.list", "worktree.remove", "worktree.open"])).await;
    painted(&mut app, W, 50);
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
    key(&mut app, KeyCode::Char('g'));
    key(&mut app, KeyCode::Char('l'));
    let asked = op(&mut conn).await;
    let trees: Vec<_> = (0..20)
        .map(|n| json!({ "path": format!("/srv/t{n}"), "branch": format!("feature-{n}") }))
        .collect();
    conn.send(
        json!({ "t": "managed", "rid": asked["rid"], "op": "worktree.list", "ok": true,
                      "worktrees": trees }),
    );
    let _ = conn.heard().await;
    menu(&mut app);
    for _ in 0..15 {
        key(&mut app, KeyCode::Down);
    }
    menu(&mut app);
    key(&mut app, KeyCode::Char('2'));
    let (rows, on) = menu(&mut app);
    assert!(
        rows[on.expect("a row is marked")].1.contains("feature-1 "),
        "{rows:?}"
    );
    key(&mut app, KeyCode::Char('2'));
    assert!(
        !menu(&mut app).0.iter().any(|(_, row)| row.contains("feature-0 ")),
        "the second press did not take it"
    );
}

#[tokio::test]
async fn the_box_of_panes_and_commands_goes_only_where_its_rows_can_be_seen() {
    let panes: Vec<_> = (0..20)
        .map(|n| {
            let mut pane = crate::shell::pane(&format!("01JNODE/w1:p{n}"), "alpha", None, "unknown");
            pane["label"] = json!(format!("pane-{n}."));
            pane
        })
        .collect();
    let mut fake = crate::shell::Fake::start().await;
    let client = std::sync::Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([crate::shell::node("01JNODE", "comingclean", true)]),
        json!(panes),
        "full",
    );
    crate::shell::until(&mut events, |e| {
        matches!(e, kampr_client::Event::Prefs { .. }).then_some(())
    })
    .await;
    let mut app = App::new(client.clone(), Default::default(), Default::default());
    app.refocus();
    let first = app.focused().map(str::to_string);
    // Wide enough that the sidebar is the only other place a pane is named.
    let named = |app: &mut App, height: u16| -> Vec<String> {
        painted(app, W, height);
        let rows = app
            .layout
            .switcher
            .clone()
            .map(|(_, rows)| rows)
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(|(rect, to)| match to {
                kampr_tui::switcher::Pick::Pane(id) => {
                    assert!(rect.y < height - 1, "a row is drawn past the box");
                    Some(id)
                }
                kampr_tui::switcher::Pick::Everywhere => None,
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let goto = |app: &mut App| {
        app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        app.press(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    };

    goto(&mut app);
    let all = named(&mut app, 40);
    let short = named(&mut app, 8);
    assert!(short.len() < 9, "{short:?}");
    key(&mut app, KeyCode::Char('9'));
    assert_eq!(
        app.focused(),
        first.as_deref(),
        "a pane nobody could see was opened"
    );
    assert!(named(&mut app, 8).contains(&all[8]), "and it is shown");
    key(&mut app, KeyCode::Char('9'));
    assert_eq!(app.focused(), Some(all[8].as_str()));

    goto(&mut app);
    let all = named(&mut app, 8);
    for _ in 0..15 {
        key(&mut app, KeyCode::Down);
    }
    let shown = named(&mut app, 8);
    assert!(!shown.contains(&all[0]), "{shown:?}");
    key(&mut app, KeyCode::Char('1'));
    assert!(named(&mut app, 8).contains(&all[0]));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.focused(), Some(all[0].as_str()));

    goto(&mut app);
    let before = app.focused().map(str::to_string);
    for code in [KeyCode::Char('4'), KeyCode::Enter] {
        painted(&mut app, W, 3);
        key(&mut app, code);
        assert_eq!(app.focused(), before.as_deref(), "{code:?} with no box drawn");
    }
}

#[tokio::test]
async fn a_key_pressed_before_its_menu_is_drawn_runs_nothing() {
    let (_client, mut conn, mut app) = desk(json!(["native.move", "native.swap", "pane.clear"])).await;
    painted(&mut app, W, 40);
    let _ = ran(&mut conn).await;
    let undrawn = |app: &mut App, code: KeyCode| app.key(KeyEvent::new(code, KeyModifiers::NONE));

    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
    for code in [KeyCode::Char('+'), KeyCode::Enter] {
        undrawn(&mut app, code);
        assert_eq!(ran(&mut conn).await, [""; 0], "{code:?}");
    }
    key(&mut app, KeyCode::Char('+'));
    assert_eq!(
        ran(&mut conn).await,
        ["native.create"],
        "and the menu is still up"
    );

    let before = app.focused().map(str::to_string);
    for drawn in [false, true] {
        app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        undrawn(&mut app, KeyCode::Char('g'));
        for code in [KeyCode::Char('2'), KeyCode::Enter] {
            undrawn(&mut app, code);
            assert_eq!(
                app.focused(),
                before.as_deref(),
                "{code:?}, drawn earlier: {drawn}"
            );
        }
        painted(&mut app, W, 40);
        key(&mut app, KeyCode::Esc);
    }
}

#[tokio::test]
async fn a_key_is_taken_by_the_screen_the_terminal_has_now() {
    let (_client, mut conn, mut app) = desk(json!(["native.move", "native.swap", "pane.clear"])).await;
    let mut terminal = Terminal::new(TestBackend::new(W, 40)).expect("a test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
    let press = |terminal: &mut Terminal<TestBackend>, app: &mut App, code| {
        kampr_tui::press(terminal, app, KeyEvent::new(code, KeyModifiers::NONE)).expect("a key");
    };
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    press(&mut terminal, &mut app, KeyCode::Up);
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    let _ = ran(&mut conn).await;

    terminal.backend_mut().resize(W, H);
    press(&mut terminal, &mut app, KeyCode::Char('+'));
    assert_eq!(ran(&mut conn).await, [""; 0], "a row nobody could see was run");
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    press(&mut terminal, &mut app, KeyCode::Char('+'));
    assert_eq!(ran(&mut conn).await, ["native.create"]);
}
