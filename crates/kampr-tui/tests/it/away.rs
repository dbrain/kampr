//! docs/35 at this desk: what every machine says its agents did, and a
//! summary asked for by hand.

use crate::filters::Desk;
use crate::shell::{node, pane};
use crossterm::event::{KeyCode, KeyModifiers};
use serde_json::{Value, json};

const HOUR: i64 = 3600;

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs() as i64
}

fn machine(id: &str, name: &str, ops: &[&str]) -> Value {
    let mut entry = node(id, name, true);
    entry["ops"] = json!(ops);
    entry
}

fn agent(id: &str, label: &str) -> Value {
    let mut entry = pane(id, "alpha", Some("claude"), "idle");
    entry["label"] = json!(label);
    entry["updated_at"] = json!("2126-12-24T10:00:00Z");
    entry
}

async fn desk(dir: Option<&std::path::Path>) -> Desk {
    let nodes = json!([
        machine("01JNODE", "comingclean", &["away.digest", "away.summary"]),
        machine("01JOTHER", "threnody", &["away.digest"]),
        machine("01JOLD", "attic", &[]),
    ]);
    let mut busy = agent("01JOTHER/w1:p1", "harbour");
    busy["agent_status"] = json!("working");
    let panes = json!([
        agent("01JNODE/w1:p1", "tides"),
        agent("01JNODE/w1:p2", "maps"),
        busy,
        agent("01JOLD/w1:p1", "lofts"),
    ]);
    Desk::start(nodes, panes, dir).await
}

fn told(pane: &str, state: &str, did: &str) -> Value {
    json!({ "pane": pane, "agent": "claude", "state": state, "asked": "Fix the tide tables", "asks": 1,
            "did": did, "busy": 4000, "ended": now(), "changed": 1,
            "files": [{ "path": "src/tide.rs", "added": 40, "removed": 2 }],
            "links": [{ "url": "https://example.com/a/pull/7", "pr": true }],
            "repo": { "root": "/srv/tide", "branch": "main", "commits": ["x"], "committed": 2, "uncommitted": 0 } })
}

async fn answered(desk: &mut Desk) -> Vec<Value> {
    let asked = desk.asked("away.digest").await;
    for ask in &asked {
        let agents = match ask["node"].as_str() {
            Some("01JNODE") => json!([
                told("01JNODE/w1:p1", "finished", "The tide tables load again."),
                told("01JNODE/w1:p2", "asking", "Two maps could be the default."),
            ]),
            _ => json!([told("01JOTHER/w1:p1", "working", "Reading the harbour charts.")]),
        };
        desk.answer(ask, json!({ "agents": agents }));
    }
    desk.shows("harbour charts").await;
    asked
}

#[tokio::test]
async fn coming_back_one_key_opens_what_happened_from_when_they_left() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk(Some(dir.path())).await;
    let left = now() - 2 * HOUR;
    desk.app.present(left);
    desk.reopen(dir.path());
    desk.app.present(now());

    desk.prefix('B');
    let asked = answered(&mut desk).await;
    assert_eq!(asked.len(), 2, "only the machines that can say: {asked:?}");
    let from = json!(left.to_string());
    assert!(asked.iter().all(|a| a["since"] == from), "{asked:?}");
    let screen = desk.screen();
    assert!(
        screen.contains("What happened · the last 2h 00m, since you left"),
        "{screen}"
    );
    assert!(screen.contains("attic runs a Kampr too old to say"), "{screen}");
    let at = |what: &str| {
        screen
            .find(what)
            .unwrap_or_else(|| panic!("no {what}:\n{screen}"))
    };
    assert!(at("needs you") < at("finished ·"), "who waits leads:\n{screen}");
    assert!(at("finished ·") < at("still working"), "{screen}");
    assert!(screen.contains("2 commits on main"), "{screen}");
    assert!(screen.contains("worked 1h 06m"), "{screen}");

    desk.hit(KeyCode::Down, KeyModifiers::NONE);
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(desk.app.focused(), Some("01JNODE/w1:p1"));
}

#[tokio::test]
async fn what_it_said_last_time_is_there_before_any_machine_answers() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk(Some(dir.path())).await;
    desk.prefix('B');
    answered(&mut desk).await;
    desk.reopen(dir.path());
    desk.prefix('B');
    let screen = desk.screen();
    assert!(screen.contains("The tide tables load again."), "{screen}");
    assert!(screen.contains("harbour charts"), "{screen}");

    let asked = desk.asked("away.digest").await;
    assert_eq!(asked.len(), 2, "and it asks again: {asked:?}");
    let here = asked.iter().find(|a| a["node"] == "01JNODE").unwrap();
    desk.answer(
        here,
        json!({ "agents": [told("01JNODE/w1:p1", "finished", "And the harbour lights.")] }),
    );
    let screen = desk.shows("harbour lights").await;
    assert!(
        !screen.contains("The tide tables load again."),
        "replaced:\n{screen}"
    );
    assert!(
        screen.contains("harbour charts"),
        "the other machine's stands:\n{screen}"
    );
}

#[tokio::test]
async fn a_summary_is_asked_for_only_by_its_key_and_says_what_it_cost() {
    let mut desk = desk(None).await;
    desk.prefix('B');
    answered(&mut desk).await;
    assert!(desk.asked("away.summary").await.is_empty(), "never on its own");
    let screen = desk.shows("on that machine's plan").await;
    assert!(screen.contains("s summarise"), "{screen}");
    desk.hit(KeyCode::Char('s'), KeyModifiers::NONE);
    desk.hit(KeyCode::Char('s'), KeyModifiers::NONE);
    let asked = desk.asked("away.summary").await;
    assert_eq!(asked.len(), 1, "one at a time: {asked:?}");
    assert_eq!(asked[0]["at"], "01JNODE/w1:p2");
    desk.answer(
        &asked[0],
        json!({ "summary": { "text": "It drew both maps and wants one chosen.", "model": "claude-haiku-5-5",
                             "usd": 0.002, "tokens_in": 900, "tokens_out": 40 } }),
    );
    let screen = desk.shows("wants one chosen").await;
    assert!(screen.contains("940 tokens · $0.0020 at list price"), "{screen}");

    desk.hit(KeyCode::End, KeyModifiers::NONE);
    let screen = desk.screen();
    assert!(
        !screen.contains("s summarise"),
        "threnody has no Claude to ask:\n{screen}"
    );
}
