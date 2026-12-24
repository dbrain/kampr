//! docs/30 §5 at this desk: the goto box searching conversations, files and output on every machine,
//! off until `ctrl+f` or `tui.toml` says so.

use crate::filters::{Desk, named};
use crate::shell::node;
use crossterm::event::{KeyCode, KeyModifiers};
use serde_json::{Value, json};
use std::time::Duration;

const PAUSE: Duration = Duration::from_millis(400);
const ALL: [&str; 3] = ["search.convos", "search.files", "history.search"];
const PAST: &str = "01JNODE/past:c3Vi";

async fn desk(prefs: Option<&str>) -> Desk {
    let dir = tempfile::tempdir().unwrap();
    if let Some(prefs) = prefs {
        std::fs::write(dir.path().join("tui.toml"), prefs).unwrap();
    }
    let machine = |id: &str, name: &str, ops: &[&str]| {
        let mut entry = node(id, name, true);
        entry["ops"] = json!(ops);
        entry
    };
    Desk::start(
        json!([
            machine("01JNODE", "comingclean", &ALL),
            machine("01JOTHER", "threnody", &["search.convos"]),
            machine("01JQUIET", "quietbox", &["history.search"]),
        ]),
        json!([
            named("01JNODE/w1:p1", "alpha", "builder", &[]),
            named("01JNODE/w1:p2", "zoo", "rabid elephant", &[]),
        ]),
        Some(dir.path()),
    )
    .await
}

struct Asks(Vec<Value>);

impl Asks {
    fn of(&self, op: &str, node: &str) -> &Value {
        self.0
            .iter()
            .find(|a| a["op"] == op && a["node"] == node)
            .unwrap_or_else(|| panic!("{node} was not asked {op}: {:?}", self.0))
    }

    fn places(&self) -> Vec<(&str, &str)> {
        let mut places: Vec<_> = self
            .0
            .iter()
            .map(|a| (a["op"].as_str().unwrap(), a["node"].as_str().unwrap()))
            .collect();
        places.sort_unstable();
        places
    }
}

async fn asked(desk: &mut Desk) -> Asks {
    desk.screen();
    tokio::time::sleep(PAUSE).await;
    desk.screen();
    let heard = desk.conn.heard().await;
    let searches = |f: &Value| f["t"] == "manage" && ALL.iter().any(|op| f["op"] == *op);
    Asks(heard.into_iter().filter(searches).collect())
}

fn answer(desk: &Desk, asked: &Value, hits: Value, more: Value) {
    let mut frame = json!({ "t": "managed", "rid": asked["rid"], "op": asked["op"], "ok": true,
                            "total": hits.as_array().unwrap().len(), "hits": hits });
    frame
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    desk.conn.send(frame);
}

async fn shows(desk: &mut Desk, text: &str) -> String {
    for _ in 0..50 {
        desk.absorb();
        let screen = desk.screen();
        if screen.contains(text) {
            return screen;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{text} never showed:\n{}", desk.screen());
}

fn turn(id: &str, text: &str) -> Value {
    json!({ "id": id, "role": "assistant", "blocks": [{ "b": "md", "text": text }] })
}

fn said(pane: &str, line: &str, ended: bool) -> Value {
    json!({ "pane": pane, "turn": "t7", "role": "assistant", "agent": "claude", "line": line,
            "title": "the relay", "ended": ended, "at": 1_765_000_000 })
}

#[tokio::test]
async fn everything_is_searched_only_once_it_is_asked_for() {
    let mut desk = desk(None).await;
    desk.goto("zebra");
    assert!(desk.screen().contains("○ ctrl+f everywhere"), "{}", desk.screen());
    let first = asked(&mut desk).await;
    assert_eq!(
        first.places(),
        [("history.search", "01JNODE"), ("history.search", "01JQUIET")]
    );

    desk.hit(KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(desk.screen().contains("● ctrl+f everywhere"), "{}", desk.screen());
    let all = asked(&mut desk).await;
    assert_eq!(
        all.places(),
        [
            ("history.search", "01JNODE"),
            ("history.search", "01JQUIET"),
            ("search.convos", "01JNODE"),
            ("search.convos", "01JOTHER"),
            ("search.files", "01JNODE"),
        ]
    );
    let convos = all.of("search.convos", "01JNODE");
    assert!(
        convos["ask"].is_string(),
        "what a newer search replaces: {convos}"
    );
    assert_eq!(convos["ask"], all.of("search.convos", "01JOTHER")["ask"]);

    answer(
        &desk,
        all.of("history.search", "01JNODE"),
        json!([{ "pane": "01JNODE/n:A", "line": "zebra printed", "title": "sh" }]),
        json!({}),
    );
    answer(
        &desk,
        all.of("search.files", "01JNODE"),
        json!([{ "path": "/r/src/zoo.rs", "row": 12, "line": "let zebra = 1;", "title": "src/zoo.rs" }]),
        json!({ "stopped": "matches" }),
    );
    answer(
        &desk,
        convos,
        json!([said(PAST, "a zebra was said", true)]),
        json!({}),
    );
    let screen = shows(&mut desk, "a zebra was said").await;
    let at = |text: &str| {
        screen
            .find(text)
            .unwrap_or_else(|| panic!("no {text}:\n{screen}"))
    };
    assert!(at("a zebra was said") < at("let zebra = 1;") && at("let zebra = 1;") < at("zebra printed"));
    assert!(screen.contains("src/zoo.rs:12"), "{screen}");
    assert!(
        screen.contains("1 in conversations · 1 in files · 1 in output"),
        "{screen}"
    );

    desk.hit(KeyCode::Esc, KeyModifiers::NONE);
    desk.goto("zebra");
    assert!(
        desk.screen().contains("○ ctrl+f everywhere"),
        "it was for that search"
    );
}

#[tokio::test]
async fn beside_what_was_found_a_name_has_to_hold_the_words() {
    let mut desk = desk(Some("search_everywhere = true\n")).await;
    desk.goto("rabt");
    assert!(desk.screen().contains("● ctrl+f everywhere"), "{}", desk.screen());
    let all = asked(&mut desk).await;
    answer(
        &desk,
        all.of("search.convos", "01JNODE"),
        json!([said(PAST, "rabt it is", true)]),
        json!({}),
    );
    let screen = shows(&mut desk, "rabt it is").await;
    let popup: Vec<&str> = screen.lines().filter(|l| l.contains(" 1 ")).collect();
    assert!(popup.iter().any(|l| l.contains("rabt it is")), "{screen}");
}

#[tokio::test]
async fn a_node_still_reading_is_asked_again_and_its_answer_replaced() {
    let mut desk = desk(Some("search_everywhere = true\n")).await;
    desk.goto("zebra");
    let all = asked(&mut desk).await;
    answer(
        &desk,
        all.of("search.convos", "01JNODE"),
        json!([said(PAST, "first zebra", true)]),
        json!({ "stopped": "unread", "unread": 7 }),
    );
    shows(&mut desk, "comingclean is still reading 7 conversations").await;
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let again = asked(&mut desk).await;
    assert_eq!(again.places(), [("search.convos", "01JNODE")]);
    answer(
        &desk,
        again.of("search.convos", "01JNODE"),
        json!([said(PAST, "better zebra", true)]),
        json!({}),
    );
    let screen = shows(&mut desk, "better zebra").await;
    assert!(
        !screen.contains("first zebra") && !screen.contains("still reading"),
        "{screen}"
    );
}

#[tokio::test]
async fn a_past_conversation_opens_on_the_turn_and_takes_no_typing() {
    let mut desk = desk(Some("search_everywhere = true\n")).await;
    desk.goto("zebra");
    let all = asked(&mut desk).await;
    answer(
        &desk,
        all.of("search.convos", "01JNODE"),
        json!([said(PAST, "a zebra was said", true)]),
        json!({}),
    );
    shows(&mut desk, "a zebra was said").await;
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.screen();
    assert_eq!(desk.app.focused(), Some(PAST));
    let heard = desk.conn.heard().await;
    assert!(
        heard
            .iter()
            .any(|f| f["t"] == "watch" && f["pane"] == PAST && f["conversation"] == true),
        "{heard:?}"
    );

    desk.conn.send(json!({ "t": "convo", "pane": PAST, "turns": [turn("t9", "the newest")], "cursor": "t9", "more": true, "fresh": true }));
    shows(&mut desk, "the newest").await;
    let heard = desk.conn.heard().await;
    assert!(
        heard
            .iter()
            .any(|f| f["t"] == "convo.load" && f["before"] == "t9"),
        "the walk to the turn: {heard:?}"
    );
    desk.conn.send(json!({ "t": "convo", "pane": PAST, "turns": [turn("t7", "a zebra was said"), turn("t8", "and more")], "more": false }));
    let screen = shows(&mut desk, "and more").await;
    assert!(screen.contains("transcript · zebra · 1 of 1"), "{screen}");

    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.words("ls");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.app.paste("pasted\nwords");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    let typed = desk.conn.heard().await;
    assert!(
        !typed
            .iter()
            .any(|f| ["input", "keys", "paste"].iter().any(|t| f["t"] == *t)),
        "{typed:?}"
    );
}
