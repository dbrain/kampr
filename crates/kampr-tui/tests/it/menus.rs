//! A menu with more rows than the screen has.

use crate::arrange::{desk, key, op};
use crate::shell::painted;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::Role;
use kampr_tui::app::App;
use kampr_tui::mouse::Click;
use serde_json::json;

const W: u16 = 120;
const H: u16 = 9;

fn open(app: &mut App) {
    painted(app, W, H);
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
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
