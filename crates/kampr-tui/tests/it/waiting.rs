//! What needs the operator next, from the go-to box and by its own key, and the machine either side.

use crate::filters::Desk;
use crate::press::Press as _;
use crate::shell::{node, pane};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

fn agent(id: &str, status: &str, at: &str) -> Value {
    let mut entry = pane(id, "alpha", Some("claude"), status);
    entry["label"] = json!(id.rsplit(':').next().unwrap());
    entry["tab_id"] = json!(format!("{id}-tab"));
    entry["updated_at"] = json!(at);
    entry
}

async fn desk(panes: Value) -> Desk {
    let nodes = json!([
        node("01JNODE", "comingclean", true),
        node("01JOTHER", "threnody", true),
        node("01JGONE", "workbox", false),
    ]);
    Desk::start(nodes, panes, None).await
}

fn waiting() -> Value {
    json!([
        agent("01JNODE/w1:idle", "idle", "2026-12-24T09:00:00Z"),
        agent("01JNODE/w1:old", "blocked", "2026-12-24T10:00:00Z"),
        agent("01JOTHER/w1:new", "blocked", "2026-12-24T11:00:00Z"),
        agent("01JOTHER/w1:done", "done", "2026-12-24T12:00:00Z"),
        agent("01JGONE/w1:away", "blocked", "2026-12-24T13:00:00Z"),
    ])
}

const ROUND: [&str; 4] = [
    "01JOTHER/w1:new",
    "01JNODE/w1:old",
    "01JOTHER/w1:done",
    // Read by being looked at, so it is not offered twice.
    "01JOTHER/w1:new",
];

#[tokio::test]
async fn an_empty_goto_box_leads_with_what_needs_you_and_so_does_the_key() {
    type Go = fn(&mut Desk);
    let ways: [(&str, Go); 3] = [
        ("prefix a", |desk| desk.prefix('a')),
        ("prefix g, enter", |desk| {
            desk.prefix('g');
            desk.hit(KeyCode::Enter, KeyModifiers::NONE);
        }),
        ("alt+g, enter", |desk| {
            desk.hit(KeyCode::Char('g'), KeyModifiers::ALT);
            desk.hit(KeyCode::Enter, KeyModifiers::NONE);
        }),
    ];
    for (way, go) in ways {
        let mut desk = desk(waiting()).await;
        desk.app
            .clicked(kampr_tui::mouse::Click::Focus("01JNODE/w1:idle".into()));
        for want in ROUND {
            go(&mut desk);
            assert_eq!(desk.app.focused(), Some(want), "{way}");
        }
    }
}

#[tokio::test]
async fn the_row_says_why_it_leads_and_nothing_leads_when_nothing_waits() {
    let mut desk = desk(waiting()).await;
    desk.app
        .clicked(kampr_tui::mouse::Click::Focus("01JOTHER/w1:new".into()));
    desk.prefix('g');
    let screen = desk.screen();
    let first = screen.lines().find(|l| l.contains(" 1 ⚑")).expect("a first row");
    assert!(
        first.contains("old") && first.contains("needs you · alpha · comingclean"),
        "{screen}"
    );
    assert_eq!(screen.matches("needs you ·").count(), 1, "{screen}");
    desk.words("idle");
    assert!(
        !desk.screen().contains("needs you ·"),
        "only while nothing is typed"
    );
    desk.hit(KeyCode::Esc, KeyModifiers::NONE);

    let mut quiet = self::desk(json!([
        agent("01JNODE/w1:idle", "idle", "2026-12-24T09:00:00Z"),
        agent("01JNODE/w1:asks", "blocked", "2026-12-24T10:00:00Z"),
    ]))
    .await;
    assert_eq!(quiet.app.focused(), Some("01JNODE/w1:asks"));
    quiet.prefix('g');
    assert!(
        !quiet.screen().contains("needs you ·"),
        "the pane in hand is never offered:\n{}",
        quiet.screen()
    );
    quiet.hit(KeyCode::Esc, KeyModifiers::NONE);
    quiet.prefix('a');
    assert_eq!(quiet.app.focused(), Some("01JNODE/w1:asks"));
    assert!(
        quiet.screen().contains("nothing else needs you"),
        "{}",
        quiet.screen()
    );
}

#[tokio::test]
async fn the_next_machine_opens_at_the_pane_last_looked_at_there() {
    let mut desk = desk(waiting()).await;
    for pane in ["01JNODE/w1:old", "01JOTHER/w1:new"] {
        desk.app.clicked(kampr_tui::mouse::Click::Focus(pane.into()));
    }
    for (key, want) in [
        ('J', "01JNODE/w1:old"),
        ('J', "01JOTHER/w1:new"),
        ('K', "01JNODE/w1:old"),
    ] {
        desk.prefix(key);
        assert_eq!(desk.app.focused(), Some(want), "{key}");
    }
    desk.goto("@comingclean");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.prefix('J');
    assert_eq!(desk.app.focused(), Some("01JNODE/w1:old"));
    assert!(
        desk.screen().contains("no other machine"),
        "a machine the focus hides is not stepped to:\n{}",
        desk.screen()
    );
    desk.app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
}
