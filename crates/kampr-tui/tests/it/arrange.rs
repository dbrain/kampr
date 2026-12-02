//! Worktrees, a pane cleared, and where a Kampr session stands: offered only by a node that takes
//! the op, and sent addressed at what the operator picked.

use crate::press::Press as _;
use crate::shell::{Conn, Fake, painted, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Client, Event};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use serde_json::{Value, json};
use std::sync::Arc;

const W: u16 = 120;
const H: u16 = 50;

fn session(id: &str, tab: &str) -> Value {
    json!({
        "id": format!("01JNODE/n:{id}"), "node_id": "01JNODE", "provider": "native",
        "tab_id": format!("01JNODE/{tab}"), "label": id, "cwd": "/home/dbrain/api",
        "agent_status": "idle", "rows": 4, "cols": 12
    })
}

pub(crate) async fn desk(ops: Value) -> (Arc<Client>, Conn, App) {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    let mut first = session("alpha", "k:1");
    first["workspace_id"] = json!("01JNODE/kw:api");
    first["workspace"] = json!("api");
    conn.greet(
        json!([{ "id": "01JNODE", "name": "comingclean", "kind": "local", "online": false,
                 "reachable": true, "native": true, "herdr": false, "ops": ops }]),
        json!([first, session("bravo", "k:1"), session("carol", "k:3")]),
        "full",
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.refocus();
    app.clicked(kampr_tui::mouse::Click::Focus("01JNODE/n:alpha".into()));
    (client, conn, app)
}

pub(crate) fn key(app: &mut App, code: KeyCode) {
    app.press(KeyEvent::new(code, KeyModifiers::NONE));
}

fn menu(app: &mut App) -> String {
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
    painted(app, W, H)
}

/// Takes the row drawn with `label`, by walking to it.
fn take(app: &mut App, label: &str) {
    for _ in 0..40 {
        let on = painted(app, W, H)
            .lines()
            .any(|l| l.contains('▸') && l.contains(&format!("  {label}")));
        if on {
            return key(app, KeyCode::Enter);
        }
        key(app, KeyCode::Down);
    }
    panic!("no row {label}:\n{}", painted(app, W, H));
}

pub(crate) async fn op(conn: &mut Conn) -> Value {
    conn.heard()
        .await
        .into_iter()
        .rfind(|f| f["t"] == "manage" && f["op"] != "native.resumable")
        .expect("an op")
}

const ALL: [&str; 5] = [
    "native.move",
    "native.swap",
    "pane.clear",
    "worktree.list",
    "worktree.remove",
];

#[tokio::test]
async fn a_node_that_takes_none_of_them_is_offered_none() {
    let (_client, _conn, mut app) = desk(json!([])).await;
    let shown = menu(&mut app);
    for label in [
        "clear",
        "move right of",
        "move below",
        "swap with",
        "unsplit",
        "leave",
    ] {
        assert!(!shown.contains(&format!("  {label} ")), "{label}:\n{shown}");
    }
    key(&mut app, KeyCode::Char('g'));
    assert!(!painted(&mut app, W, H).contains("to open or remove"));
}

#[tokio::test]
async fn each_row_sends_the_op_it_names() {
    for (path, want) in [
        (
            vec!["clear"],
            json!({ "op": "pane.clear", "at": "01JNODE/n:alpha" }),
        ),
        (
            vec!["unsplit"],
            json!({ "op": "native.move", "at": "01JNODE/n:alpha" }),
        ),
        (
            vec!["leave"],
            json!({ "op": "native.move", "at": "01JNODE/n:alpha", "workspace": null }),
        ),
        (
            vec!["swap with", "bravo"],
            json!({ "op": "native.swap", "at": "01JNODE/n:alpha", "with": "01JNODE/n:bravo" }),
        ),
        (
            vec!["move below", "carol"],
            json!({ "op": "native.move", "at": "01JNODE/n:alpha", "beside": "01JNODE/n:carol", "direction": "down" }),
        ),
    ] {
        let (_client, mut conn, mut app) = desk(json!(ALL)).await;
        painted(&mut app, W, H);
        conn.heard().await;
        menu(&mut app);
        for step in &path {
            take(&mut app, step);
        }
        let mut sent = op(&mut conn).await;
        let body = sent.as_object_mut().expect("an op");
        body.remove("t");
        body.remove("rid");
        assert_eq!(sent, want, "{path:?}");
    }
}

#[tokio::test]
async fn a_worktree_is_listed_removed_and_asked_about_again_when_it_is_dirty() {
    let (_client, mut conn, mut app) = desk(json!(ALL)).await;
    painted(&mut app, W, H);
    conn.heard().await;
    menu(&mut app);
    key(&mut app, KeyCode::Char('g'));
    take(&mut app, "list");
    let asked = op(&mut conn).await;
    assert_eq!(
        (&asked["op"], &asked["node"], &asked["at"]),
        (
            &json!("worktree.list"),
            &json!("01JNODE"),
            &json!("01JNODE/n:alpha")
        )
    );
    conn.send(
        json!({ "t": "managed", "rid": asked["rid"], "op": "worktree.list", "ok": true, "worktrees": [
        { "path": "/home/dbrain/api", "branch": "main", "main": true, "dirty": false },
        { "path": "/w/feat-x", "branch": "feat/x", "main": false, "dirty": true },
        { "path": "/w/feat-y", "branch": "feat/y", "main": false, "dirty": false, "open": "01JNODE/n:carol" }
    ] }),
    );
    settle().await;
    let listed = painted(&mut app, W, H);
    assert!(
        listed.contains("feat/x") && listed.contains("the repository itself"),
        "{listed}"
    );

    take(&mut app, "main");
    assert!(
        !painted(&mut app, W, H).contains("the branch stays"),
        "the repository is never removed"
    );
    key(&mut app, KeyCode::Esc);

    menu(&mut app);
    key(&mut app, KeyCode::Char('g'));
    take(&mut app, "list");
    let asked = op(&mut conn).await;
    conn.send(
        json!({ "t": "managed", "rid": asked["rid"], "op": "worktree.list", "ok": true, "worktrees": [
        { "path": "/w/feat-x", "branch": "feat/x", "main": false, "dirty": true }
    ] }),
    );
    settle().await;
    take(&mut app, "feat/x");
    take(&mut app, "remove");
    key(&mut app, KeyCode::Enter);
    let first = op(&mut conn).await;
    assert_eq!(
        (&first["op"], &first["path"], &first["force"]),
        (&json!("worktree.remove"), &json!("/w/feat-x"), &Value::Null)
    );
    conn.send(
        json!({ "t": "managed", "rid": first["rid"], "op": "worktree.remove", "ok": false,
        "code": "worktree_dirty", "message": "3 files changed in it" }),
    );
    settle().await;
    assert!(painted(&mut app, W, H).contains("3 files changed in it"));
    key(&mut app, KeyCode::Enter);
    let second = op(&mut conn).await;
    assert_eq!(
        (&second["path"], &second["force"]),
        (&json!("/w/feat-x"), &json!(true))
    );
}

/// Removing a checkout is asked with what goes with it, shown as going on for as long as it does, and
/// one whose directory is already gone is only taken off the list.
#[tokio::test]
async fn a_removal_says_what_goes_with_it_and_that_it_is_still_going() {
    let (_client, mut conn, mut app) = desk(json!(ALL)).await;
    painted(&mut app, W, H);
    conn.heard().await;
    for (name, says, never, removes) in [
        (
            "feat/x",
            vec![
                "2 commits on no branch",
                "Also deletes ignored files: .env, target/",
            ],
            "already gone",
            "/w/feat-x",
        ),
        (
            "feat/z",
            vec!["directory is already gone"],
            "ignored files",
            "/w/feat-z",
        ),
    ] {
        menu(&mut app);
        key(&mut app, KeyCode::Char('g'));
        take(&mut app, "list");
        let asked = op(&mut conn).await;
        conn.send(
            json!({ "t": "managed", "rid": asked["rid"], "op": "worktree.list", "ok": true, "worktrees": [
            { "path": "/home/dbrain/api", "branch": "main", "main": true, "dirty": false },
            { "path": "/w/feat-x", "branch": "feat/x", "main": false, "dirty": false, "commits": 2, "ignored": ".env, target/" },
            { "path": "/w/feat-z", "branch": "feat/z", "main": false, "dirty": false, "gone": true }
        ] }),
        );
        settle().await;
        let mut seen = painted(&mut app, W, H);
        take(&mut app, name);
        if name == "feat/z" {
            assert!(
                !painted(&mut app, W, H).contains("a session in"),
                "a directory that is gone is not opened"
            );
        }
        take(&mut app, "remove");
        seen.push_str(&painted(&mut app, W, H));
        for said in says {
            assert!(seen.contains(said), "{said}:\n{seen}");
        }
        assert!(!painted(&mut app, W, H).contains(never), "{seen}");
        key(&mut app, KeyCode::Enter);
        let sent = op(&mut conn).await;
        assert_eq!(
            (&sent["op"], &sent["path"], &sent["cwd"]),
            (
                &json!("worktree.remove"),
                &json!(removes),
                &json!("/home/dbrain/api")
            )
        );
        assert!(painted(&mut app, W, H).contains("worktree.remove · still going"));
        conn.send(json!({ "t": "managed", "rid": sent["rid"], "op": "worktree.remove", "ok": true }));
        settle().await;
        let after = painted(&mut app, W, H);
        assert!(
            after.contains("worktree.remove · done") && !after.contains("still going"),
            "{after}"
        );
    }
}

async fn settle() {
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
}
