//! The mosaic a desk was left with, back on the next open, and mosaics kept by name.

use crate::filters::Desk;
use crate::press::Press as _;
use crate::shell::{node, painted, pane};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_tui::mouse::Click;
use kampr_tui::prefs::Prefs;
use serde_json::{Value, json};
use std::path::Path;

const A: &str = "01JNODE/w1:a";
const B: &str = "01JOTHER/w2:b";
const C: &str = "01JNODE/w3:c";

fn session(id: &str) -> Value {
    let mut entry = pane(id, "alpha", None, "unknown");
    entry["label"] = json!(format!("pane-{}", id.rsplit(':').next().unwrap()));
    entry["tab_id"] = json!(format!("{id}-tab"));
    entry
}

fn nodes(other: bool) -> Value {
    json!([
        node("01JNODE", "comingclean", true),
        node("01JOTHER", "threnody", other)
    ])
}

async fn desk(dir: &Path, panes: &[&str], other: bool) -> Desk {
    let panes: Vec<Value> = panes.iter().map(|id| session(id)).collect();
    Desk::start(nodes(other), json!(panes), Some(dir)).await
}

/// A fresh client on the same herd as `desk`.
fn relaunched(desk: &mut Desk, dir: &Path) {
    desk.prefix('q');
    desk.screen();
    desk.reopen(dir);
}

/// Puts `id` beside what is on screen by way of the navigator, as an operator does.
fn pin(desk: &mut Desk, id: &str) {
    desk.prefix('w');
    let label = format!("pane-{}", id.rsplit(':').next().unwrap());
    for _ in 0..12 {
        let screen = desk.screen();
        let at = desk.app.picked_row().expect("the navigator");
        if screen.lines().nth(at).is_some_and(|l| l.contains(&label)) {
            break;
        }
        desk.hit(KeyCode::Down, KeyModifiers::NONE);
    }
    desk.hit(KeyCode::Char(' '), KeyModifiers::NONE);
    desk.hit(KeyCode::Esc, KeyModifiers::NONE);
}

fn beside(desk: &mut Desk, first: &str, rest: &[&str]) {
    desk.app.clicked(Click::Focus(first.into()));
    rest.iter().for_each(|id| pin(desk, id));
    assert_eq!(desk.app.pinned().len(), 1 + rest.len(), "{}", desk.screen());
}

fn boxes(desk: &mut Desk) -> Vec<(String, ratatui::layout::Rect)> {
    painted(&mut desk.app, 140, 40);
    let panes = &desk.app.layout.panes;
    panes.iter().map(|p| (p.pane.clone(), p.rect)).collect()
}

fn widen(desk: &mut Desk) {
    desk.prefix('r');
    desk.words("ll");
    desk.hit(KeyCode::Esc, KeyModifiers::NONE);
}

fn save(desk: &mut Desk, name: &str) {
    desk.prefix('L');
    desk.hit(KeyCode::Char('s'), KeyModifiers::NONE);
    desk.hit(KeyCode::Char('u'), KeyModifiers::CONTROL);
    desk.words(name);
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
}

#[tokio::test]
async fn the_mosaic_left_on_screen_is_there_on_the_next_open() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = desk(dir.path(), &[A, B, C], true).await;
    beside(&mut desk, A, &[B]);
    widen(&mut desk);
    let left = boxes(&mut desk);
    assert_eq!(left.len(), 2);
    relaunched(&mut desk, dir.path());
    assert_eq!(boxes(&mut desk), left);

    desk.app.clicked(Click::Focus(C.into()));
    assert_eq!(boxes(&mut desk).len(), 1, "a pane outside it is shown by itself");
    desk.app.clicked(Click::Focus(A.into()));
    assert_eq!(boxes(&mut desk), left, "and the mosaic is still there");

    desk.prefix('M');
    relaunched(&mut desk, dir.path());
    assert_eq!(boxes(&mut desk).len(), 1, "one that was put away stays away");
}

#[tokio::test]
async fn a_pane_that_closed_leaves_the_mosaic_and_one_on_an_offline_machine_keeps_its_place() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = desk(dir.path(), &[A, B, C], true).await;
    beside(&mut desk, A, &[B, C]);
    desk.conn
        .send(json!({ "t": "herd", "nodes": nodes(false), "panes": [session(A)] }));
    desk.heard_herd().await;
    let shown: Vec<String> = boxes(&mut desk).into_iter().map(|(pane, _)| pane).collect();
    assert_eq!(shown, [A, B]);
    let screen = painted(&mut desk.app, 140, 40);
    assert!(
        screen.contains("pane-b") && screen.contains("threnody is offline"),
        "{screen}"
    );
}

#[tokio::test]
async fn a_layout_is_saved_opened_renamed_and_deleted_by_name() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = desk(dir.path(), &[A, B, C], true).await;
    beside(&mut desk, A, &[B]);
    widen(&mut desk);
    let left = boxes(&mut desk);
    save(&mut desk, "work");
    desk.prefix('M');
    assert_eq!(boxes(&mut desk).len(), 1);
    relaunched(&mut desk, dir.path());

    desk.prefix('L');
    let list = desk.screen();
    assert!(
        list.contains("work") && list.contains("2 panes · tiled"),
        "{list}"
    );
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(boxes(&mut desk), left);

    desk.prefix('L');
    desk.words("r");
    desk.words("shop");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    let names = |dir: &Path| -> Vec<String> {
        let kept = Prefs::load(dir).layouts.into_values().flatten();
        kept.map(|layout| layout.name).collect()
    };
    assert_eq!(names(dir.path()), ["workshop"]);

    desk.hit(KeyCode::Esc, KeyModifiers::NONE);
    save(&mut desk, "other");
    assert_eq!(names(dir.path()), ["workshop", "other"]);
    save(&mut desk, "other");
    assert_eq!(
        names(dir.path()),
        ["workshop", "other"],
        "the same name is saved over"
    );

    desk.prefix('L');
    desk.words("x");
    assert!(desk.screen().contains("x again deletes"), "{}", desk.screen());
    assert_eq!(names(dir.path()).len(), 2);
    desk.words("x");
    assert_eq!(names(dir.path()), ["other"]);
}

#[tokio::test]
async fn opening_a_layout_says_which_of_its_panes_are_gone_and_keeps_them_in_it() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = desk(dir.path(), &[A, B, C], true).await;
    beside(&mut desk, A, &[B, C]);
    save(&mut desk, "work");
    desk.conn
        .send(json!({ "t": "herd", "nodes": nodes(true), "panes": [session(A), session(B)] }));
    desk.heard_herd().await;
    desk.prefix('L');
    assert!(
        desk.screen().contains("3 panes · tiled · 1 closed"),
        "{}",
        desk.screen()
    );
    desk.app.clicked(Click::Choose(1));
    let shown: Vec<String> = boxes(&mut desk).into_iter().map(|(pane, _)| pane).collect();
    assert_eq!(shown, [A, B]);
    assert!(
        desk.screen().contains("closed since: pane-c"),
        "{}",
        desk.screen()
    );
    let kept = Prefs::load(dir.path()).layouts.into_values().flatten().next();
    assert_eq!(kept.expect("the layout").panes, [A, B, C]);

    desk.conn
        .send(json!({ "t": "herd", "nodes": nodes(true), "panes": [session("01JNODE/w9:z")] }));
    desk.heard_herd().await;
    desk.prefix('L');
    desk.app.press(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        desk.screen().contains("every pane of work has closed"),
        "{}",
        desk.screen()
    );
}

#[tokio::test]
async fn a_fifth_pane_is_refused_rather_than_pinned_out_of_sight() {
    let dir = tempfile::tempdir().expect("a config dir");
    let (d, e) = ("01JNODE/w4:d", "01JNODE/w5:e");
    let mut desk = desk(dir.path(), &[A, B, C, d, e], true).await;
    beside(&mut desk, A, &[B, C, d]);
    pin(&mut desk, e);
    assert_eq!(desk.app.pinned(), [A, B, C, d]);
    assert!(desk.screen().contains("4 panes at most"), "{}", desk.screen());
}
