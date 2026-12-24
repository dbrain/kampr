//! docs/30 §1 and §3 at this desk: what sessions printed, found from the goto box, and the sessions
//! that ended, listed under `is:ended` and opened read-only.

use crate::filters::{Desk, named};
use crate::shell::node;
use crossterm::event::{KeyCode, KeyModifiers};
use serde_json::{Value, json};
use std::time::Duration;

/// Past the goto box's pause before it asks, and a draw after it.
const PAUSE: Duration = Duration::from_millis(400);

fn searching(id: &str, name: &str, ops: &[&str]) -> Value {
    let mut entry = node(id, name, true);
    entry["ops"] = json!(ops);
    entry
}

async fn desk() -> Desk {
    Desk::start(
        json!([
            searching("01JNODE", "comingclean", &["history.list", "history.search"]),
            searching("01JOTHER", "threnody", &["history.search"]),
            searching("01JQUIET", "quietbox", &[]),
        ]),
        json!([named("01JNODE/w1:p1", "alpha", "builder", &[])]),
        None,
    )
    .await
}

impl Desk {
    /// What the client asked of the node, with its rid.
    pub(crate) async fn asked(&mut self, op: &str) -> Vec<Value> {
        self.conn
            .heard()
            .await
            .into_iter()
            .filter(|f| f["t"] == "manage" && f["op"] == op)
            .collect()
    }

    pub(crate) fn answer(&self, asked: &Value, body: Value) {
        let mut frame = json!({ "t": "managed", "rid": asked["rid"], "op": asked["op"], "ok": true });
        frame
            .as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        self.conn.send(frame);
    }

    pub(crate) async fn shows(&mut self, text: &str) -> String {
        for _ in 0..50 {
            let screen = self.screen();
            if screen.contains(text) {
                return screen;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{text} never showed:\n{}", self.screen());
    }

    async fn paused(&mut self) {
        tokio::time::sleep(PAUSE).await;
        self.screen();
    }
}

fn of<'a>(asked: &'a [Value], node: &str) -> &'a Value {
    asked
        .iter()
        .find(|a| a["node"] == node)
        .unwrap_or_else(|| panic!("{node} was not asked: {asked:?}"))
}

fn hit(pane: &str, line: &str, ended: bool, title: &str) -> Value {
    json!({ "pane": pane, "line": line, "ended": ended, "title": title })
}

#[tokio::test]
async fn output_is_searched_once_typing_pauses_on_each_node_that_offers_it_and_a_late_answer_is_dropped() {
    let mut desk = desk().await;
    desk.goto("zebra");
    desk.screen();
    assert!(
        desk.asked("history.search").await.is_empty(),
        "nothing while the query is still moving"
    );
    desk.paused().await;
    let first = desk.asked("history.search").await;
    assert_eq!(
        first.len(),
        2,
        "every node offering it, and only those: {first:?}"
    );
    assert_eq!(of(&first, "01JNODE")["query"], "zebra");
    of(&first, "01JOTHER");

    desk.words(" stripes");
    desk.screen();
    desk.paused().await;
    let second = desk.asked("history.search").await;
    assert_eq!(of(&second, "01JNODE")["query"], "zebra stripes");

    desk.answer(of(&first, "01JNODE"), json!({ "hits": [hit("01JNODE/n:01JA", "zebra once", false, "early")], "total": 1, "scanned_bytes": 9 }));
    desk.answer(
        of(&second, "01JOTHER"),
        json!({ "hits": [hit("01JOTHER/n:01JB", "zebra stripes everywhere", true, "zoo")], "total": 1, "scanned_bytes": 9, "stopped": "timeout" }),
    );
    let screen = desk.shows("zebra stripes everywhere").await;
    assert!(screen.contains("threnody stopped early"), "{screen}");
    assert!(
        !screen.contains("zebra once"),
        "an answer to a query since replaced:\n{screen}"
    );
}

#[tokio::test]
async fn an_ended_hit_opens_its_session_read_only_with_the_find_started() {
    let mut desk = desk().await;
    desk.goto("zebra");
    desk.screen();
    desk.paused().await;
    let asked = desk.asked("history.search").await;
    desk.answer(of(&asked, "01JOTHER"), json!({ "hits": [hit("01JOTHER/n:01JB", "zebra crossing", true, "zoo")], "total": 1, "scanned_bytes": 9 }));
    desk.answer(
        of(&asked, "01JNODE"),
        json!({ "hits": [], "total": 0, "scanned_bytes": 9 }),
    );
    desk.shows("zebra crossing").await;
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.screen();

    assert_eq!(desk.app.focused(), Some("01JOTHER/n:01JB"));
    let heard = desk.conn.heard().await;
    assert!(
        heard
            .iter()
            .any(|f| f["t"] == "watch" && f["pane"] == "01JOTHER/n:01JB"),
        "{heard:?}"
    );
    assert!(
        heard
            .iter()
            .any(|f| f["t"] == "find" && f["pane"] == "01JOTHER/n:01JB" && f["query"] == "zebra"),
        "{heard:?}"
    );
    assert!(desk.screen().contains("zoo"), "{}", desk.screen());

    desk.words("ls");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    let typed = desk.conn.heard().await;
    assert!(
        !typed.iter().any(|f| f["t"] == "input" || f["t"] == "keys"),
        "an ended session takes no input: {typed:?}"
    );
    desk.app.refocus();
    assert_eq!(
        desk.app.focused(),
        Some("01JOTHER/n:01JB"),
        "not in the herd, and still open"
    );
}

#[tokio::test]
async fn is_ended_lists_each_nodes_history_newest_first_and_opens_one_read_only() {
    let mut desk = desk().await;
    desk.goto("is:ended");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.screen();
    let asked = desk.asked("history.list").await;
    assert_eq!(asked.len(), 1, "only the node offering it: {asked:?}");
    let entry = |id: &str, label: &str, ended: i64, exit: Value| {
        json!({ "id": id, "node_id": "01JNODE", "session": id, "kind": "native", "label": label,
                "tags": [], "started_unix": 1, "ended_unix": ended, "exit": exit, "bytes": 10 })
    };
    desk.answer(
        &asked[0],
        json!({ "history": [
            entry("01JNODE/n:01JOLD", "deploy", 100, json!({ "code": 1 })),
            entry("01JNODE/n:01JNEW", "migrate", 200, json!({})),
        ], "more": false }),
    );
    desk.shows("migrate").await;
    let sidebar = desk.sidebar();
    let (newer, older) = (sidebar.find("migrate").unwrap(), sidebar.find("deploy").unwrap());
    assert!(newer < older, "newest first:\n{sidebar}");
    assert!(sidebar.contains("exited 1"), "{sidebar}");
    assert!(
        !sidebar.contains("builder"),
        "a live pane is not ended:\n{sidebar}"
    );

    desk.click("deploy");
    assert_eq!(desk.app.focused(), Some("01JNODE/n:01JOLD"));
    let heard = desk.conn.heard().await;
    assert!(
        heard
            .iter()
            .any(|f| f["t"] == "watch" && f["pane"] == "01JNODE/n:01JOLD"),
        "{heard:?}"
    );
    desk.words("ls");
    let typed = desk.conn.heard().await;
    assert!(
        !typed.iter().any(|f| f["t"] == "input" || f["t"] == "keys"),
        "{typed:?}"
    );
}

/// docs/28: an agent's ended runs are listed the way its live ones are, under the agent that started
/// them — its grant and the label of its socket — on the machine they ran on.
#[tokio::test]
async fn ended_agent_runs_are_listed_under_their_agent() {
    let mut desk = desk().await;
    desk.goto("is:ended");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.screen();
    let asked = desk.asked("history.list").await;
    let run = |id: &str, command: &str, label: Option<&str>, ended: i64| {
        json!({ "id": format!("01JNODE/fleet:{id}"), "node_id": "01JNODE", "session": id, "kind": "fleet",
                "command": command, "cohort": id, "grant": "Claude on dev", "agent_label": label,
                "tags": [], "started_unix": 1, "ended_unix": ended, "exit": { "code": 0 }, "bytes": 10 })
    };
    desk.answer(
        &asked[0],
        json!({ "history": [
            run("A", "make alpha", Some("~/dev/kampr"), 300),
            run("M", "make mu", Some("~/dev/muffit"), 250),
            run("B", "make beta", Some("~/dev/kampr"), 200),
            { "id": "01JNODE/n:01JOLD", "node_id": "01JNODE", "session": "01JOLD", "kind": "native",
              "label": "deploy", "tags": [], "started_unix": 1, "ended_unix": 100, "exit": {}, "bytes": 10 },
        ], "more": false }),
    );
    desk.shows("make beta").await;
    let sidebar = desk.sidebar();
    let at = |text: &str| {
        sidebar
            .find(text)
            .unwrap_or_else(|| panic!("{text} is not listed:\n{sidebar}"))
    };
    let kampr = at("Claude on dev · ~/dev/kampr");
    let muffit = at("Claude on dev · ~/dev/muffit");
    assert_eq!(
        sidebar.matches("Claude on dev · ~/dev/kampr").count(),
        1,
        "one heading per agent:\n{sidebar}"
    );
    assert!(
        kampr < at("make alpha") && at("make alpha") < at("make beta") && at("make beta") < muffit,
        "an agent's ended runs sit together under it:\n{sidebar}"
    );
    assert!(muffit < at("make mu"), "{sidebar}");
}
