//! docs/38 at this desk: the hub's rules, what waits, what was done, and a rule written by hand.

use crate::filters::Desk;
use crate::shell::{node, pane};
use crossterm::event::{KeyCode, KeyModifiers};
use kampr_tui::mouse::{Click, Menu};
use serde_json::{Value, json};
use std::cell::RefCell;

const CAP: &str = "autos";
const PR: &str = "https://github.com/megaport/klaxon/pull/228";

thread_local! {
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn opener(url: &str) -> bool {
    OPENED.with_borrow_mut(|all| all.push(url.to_string()));
    true
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs() as i64
}

fn herd() -> (Value, Value) {
    let agent = |id: &str, label: &str| {
        let mut entry = pane(id, "alpha", Some("claude"), "idle");
        entry["label"] = json!(label);
        entry["node_id"] = json!(id.split('/').next().unwrap());
        entry
    };
    let mut host = node("01JNODE", "comingclean", true);
    host["docker"] = json!(true);
    host["containers"] = json!([{ "id": "web-id", "name": "web", "image": "nginx", "state": "running" }]);
    (
        json!([host, node("01JOTHER", "threnody", true)]),
        json!([
            agent("01JNODE/w1:p1", "tides"),
            agent("01JOTHER/w1:p1", "harbour")
        ]),
    )
}

async fn desk(role: &str, able: &[&str]) -> Desk {
    let (nodes, panes) = herd();
    let mut desk = Desk::able(nodes, panes, None, role, able).await;
    desk.app.open_with(opener, false);
    OPENED.take();
    desk
}

fn field(name: &str, label: &str) -> Value {
    json!({ "name": name, "label": label })
}

/// With a trigger, an action, a comparison and an outcome this build has never heard of.
fn everything() -> Value {
    let pr = json!([
        field("repo", "Repository"),
        field("url", "Address"),
        field("title", "Title"),
        { "name": "marked", "label": "Marked in the list", "values": ["yes", "no"] },
    ]);
    json!({
        "paused": false,
        "triggers": [
            { "name": "agent.done", "source": "agent", "label": "An agent finished",
              "fields": [field("pane", "Session"), field("machine", "Machine")] },
            { "name": "pr.asked", "source": "pr", "label": "You're asked for a review", "fields": pr },
            { "name": "pr.pushed", "source": "pr", "label": "Someone pushes to one you reviewed", "fields": pr },
            { "name": "moon.full", "source": "sky", "label": "The moon is full",
              "fields": [{ "name": "tide", "label": "Tide", "values": ["high", "low"] }] },
            { "name": "container.crashed", "source": "container", "label": "A container crashed",
              "fields": [field("machine", "Machine"), field("container", "Container")] },
            { "name": "machine.offline", "source": "machine", "label": "A machine went away",
              "fields": [field("machine", "Machine")] },
        ],
        "actions": [
            { "name": "notify", "label": "Notify me" }, { "name": "run", "label": "Run a command" },
            { "name": "prompt", "label": "Prompt an agent" }, { "name": "sing", "label": "Sing about it" },
        ],
        "fills": ["url", "repo", "machine"],
        "rules": [
            { "id": "prs", "name": "Pull requests that need you", "on": ["pr.asked"],
              "when": [{ "field": "marked", "is": "is", "value": "yes" }],
              "do": [{ "act": "notify" }], "enabled": true, "builtin": true, "start": "auto" },
            { "id": "R1", "name": "Review it", "on": ["pr.asked", "pr.pushed"],
              "when": [{ "field": "repo", "is": "is", "value": "megaport/klaxon,megaport/tide" }],
              "do": [{ "act": "run", "node": "01JOTHER", "args": ["llm-pr-review", "{url}", "be terse"] }],
              "enabled": false, "start": "tap", "most": 5, "colour": "red" },
            { "id": "R2", "name": "Howl", "on": ["moon.full"],
              "when": [{ "field": "tide", "is": "near", "value": "high" }],
              "do": [{ "act": "sing", "tune": "C" }], "enabled": true, "start": "whenever" },
        ],
        "waiting": [
            { "id": "W1", "rule": "R1", "name": "Review it", "says": "sam asked for your review",
              "title": "klaxon#228 Decode traps", "at": now() - 300,
              "does": "Run llm-pr-review on threnody", "url": PR },
            { "id": "W2", "rule": "R1", "name": "Review it", "title": "klaxon#7 Another", "at": now() - 60,
              "does": "Run llm-pr-review on threnody" },
        ],
        "log": [
            { "at": now() - 60, "rule": "R1", "name": "Review it", "title": "In a session", "outcome": "done",
              "pane": "01JOTHER/w1:p1", "url": PR },
            { "at": now() - 90, "rule": "R1", "name": "Review it", "title": "On a page", "outcome": "failed",
              "why": "no such command", "url": PR },
            { "at": now() - 90, "rule": "R2", "name": "Howl", "title": "Nowhere", "outcome": "moonstruck" },
        ],
    })
}

fn about(source: &str, title: &str, fields: Value, rules: Value) -> Value {
    json!({ "about": { "source": source, "title": title, "fields": fields, "rules": rules } })
}

impl Desk {
    fn press(&mut self, code: KeyCode) {
        self.hit(code, KeyModifiers::NONE);
    }

    fn enter(&mut self) {
        self.press(KeyCode::Enter);
    }

    fn ctrl(&mut self, c: char) {
        self.hit(KeyCode::Char(c), KeyModifiers::CONTROL);
    }

    /// What is right of the sidebar, as if it had never been wrapped.
    fn page(&mut self) -> String {
        let screen = self.screen();
        let right = screen.lines().filter_map(|line| line.split_once('│'));
        let words = right.flat_map(|(_, page)| page.split_whitespace());
        words.filter(|word| *word != "│").collect::<Vec<_>>().join(" ")
    }

    /// Down, then up, until the row the cursor is on says `what`.
    fn walk(&mut self, what: &str) {
        for way in [[KeyCode::Down; 30], [KeyCode::Up; 30]].concat() {
            let screen = self.screen();
            if screen
                .lines()
                .any(|line| line.contains('▸') && line.contains(what))
            {
                return;
            }
            self.press(way);
        }
        panic!("never reached {what}:\n{}", self.screen());
    }

    /// Finds `what` in the box that is open and takes it.
    fn take(&mut self, what: &str) {
        self.words(what);
        self.enter();
    }

    async fn one(&mut self, op: &str) -> Value {
        self.screen();
        let mut asked = self.asked(op).await;
        assert_eq!(asked.len(), 1, "{op}: {asked:?}");
        assert_eq!(asked[0]["node"], "01JNODE", "the node connected to");
        asked.remove(0)
    }

    /// The page, with `list` on it.
    async fn autos(&mut self, list: Value) {
        self.ctrl('b');
        self.ctrl('w');
        let asked = self.one("auto.list").await;
        self.answer(&asked, json!({ "autos": list }));
        self.shows("Rules").await;
    }

    /// What the hub says of the thing "Automate" was pressed on, which is `key`.
    async fn told_about(&mut self, key: &str, about: Value) {
        self.screen();
        let heard = self.conn.heard().await;
        let of = |op: &str| {
            let mut ops = heard.iter().filter(|f| f["op"] == op);
            ops.next().unwrap_or_else(|| panic!("no {op}: {heard:?}"))
        };
        let asked = of("auto.about");
        assert_eq!((&asked["key"], &asked["node"]), (&json!(key), &json!("01JNODE")));
        self.answer(of("auto.list"), json!({ "autos": everything() }));
        self.answer(asked, about);
        self.shows("New rule about this").await;
    }

    fn refuses(&self, asked: &Value, why: &str) {
        self.answer(asked, json!({ "ok": false, "code": "refused", "message": why }));
    }
}

#[tokio::test]
async fn it_is_offered_and_asked_for_only_where_the_node_keeps_them() {
    let mut old = desk("full", &[]).await;
    old.goto("automations");
    assert!(
        !old.screen().contains("when something happens"),
        "{}",
        old.screen()
    );
    old.press(KeyCode::Esc);
    old.prefix(':');
    old.words("automat");
    assert!(!old.screen().contains("automations"), "{}", old.screen());
    old.press(KeyCode::Esc);
    old.ctrl('b');
    old.ctrl('w');
    assert!(old.screen().contains("keeps no automations"), "{}", old.screen());
    assert!(old.asked("auto.list").await.is_empty());

    for role in ["full", "readonly"] {
        let mut desk = desk(role, &[CAP]).await;
        desk.goto("automations");
        assert!(
            desk.screen().contains("when something happens"),
            "{}",
            desk.screen()
        );
        desk.enter();
        desk.screen();
        let asked = desk.one("auto.list").await;
        desk.answer(&asked, json!({ "autos": everything() }));
        desk.shows("Review it").await;
    }
}

#[tokio::test]
async fn a_rule_is_a_sentence_in_the_hubs_own_words_and_strange_ones_are_said_as_they_are() {
    let mut desk = desk("full", &[CAP]).await;
    let mut list = everything();
    list["log"] = json!([]);
    desk.autos(list).await;
    let screen = desk.page();
    for said in [
        "Waiting for you 2",
        "klaxon#228 Decode traps",
        "sam asked for your review",
        "Run llm-pr-review on threnody",
        "Review it · 5m ago",
        "☑ Pull requests that need you",
        "When you're asked for a review, only if marked in the list is yes: notify me",
        "built in",
        "☐ Review it off",
        "repository is megaport/klaxon or megaport/tide",
        r#"run llm-pr-review {url} "be terse" on threnody"#,
        "asks you first · 5 a day at most",
        "When the moon is full, only if tide near high: sing about it",
        "whenever",
    ] {
        assert!(screen.contains(said), "no {said}:\n{screen}");
    }
}

#[tokio::test]
async fn what_waits_is_run_or_let_go_of_and_asked_about_again() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.enter();
    let run = desk.one("auto.run").await;
    assert_eq!(run["id"], "W1");
    desk.answer(&run, json!({ "pane": "01JOTHER/f:1" }));
    desk.shows("going ahead").await;
    let asked = desk.one("auto.list").await;
    let mut less = everything();
    less["waiting"].as_array_mut().unwrap().remove(0);
    desk.answer(&asked, json!({ "autos": less }));
    desk.shows("Waiting for you  1").await;

    desk.enter();
    assert!(
        desk.asked("auto.run").await.is_empty(),
        "a second press is not for the one that took its place"
    );
    desk.words("x");
    let dismissed = desk.one("auto.dismiss").await;
    assert_eq!(dismissed["id"], "W2");
    desk.refuses(&dismissed, "it is no longer waiting");
    desk.shows("not done · it is no longer waiting").await;
}

#[tokio::test]
async fn a_rule_is_switched_and_deleted_and_a_built_in_one_only_switched() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.walk("Pull requests that need you");
    assert!(!desk.screen().contains("x delete"), "{}", desk.screen());
    desk.words("xx");
    assert!(desk.asked("auto.drop").await.is_empty());
    desk.words(" ");
    let off = desk.one("auto.set").await;
    assert_eq!(
        (&off["rule"]["id"], &off["rule"]["enabled"]),
        (&json!("prs"), &json!(false))
    );

    desk.walk("Review it");
    desk.words(" ");
    let mut want = everything()["rules"][1].clone();
    want["enabled"] = json!(true);
    assert_eq!(
        desk.one("auto.set").await["rule"],
        want,
        "all of it, and what this build does not know"
    );
    desk.words("x");
    assert!(desk.screen().contains("x again deletes it"), "{}", desk.screen());
    assert!(desk.asked("auto.drop").await.is_empty());
    desk.words("x");
    assert_eq!(desk.one("auto.drop").await["id"], "R1");
}

#[tokio::test]
async fn everything_is_paused_and_let_go_on() {
    for (paused, mode, key) in [(false, "on", "p pause all"), (true, "off", "p go on")] {
        let mut desk = desk("full", &[CAP]).await;
        let mut list = everything();
        list["paused"] = json!(paused);
        desk.autos(list).await;
        let screen = desk.screen();
        assert_eq!(screen.contains("Paused: nothing runs"), paused, "{screen}");
        assert!(screen.contains(key), "{screen}");
        desk.words("p");
        assert_eq!(desk.one("auto.pause").await["mode"], mode);
    }
}

#[tokio::test]
async fn a_line_of_the_log_goes_to_its_session_or_its_page() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.walk("Nowhere");
    assert!(desk.screen().contains("moonstruck"), "{}", desk.screen());
    desk.enter();
    assert!(desk.screen().contains("nothing left"), "{}", desk.screen());
    desk.press(KeyCode::Up);
    assert!(
        desk.screen().contains("failed · no such command"),
        "{}",
        desk.screen()
    );
    desk.enter();
    assert_eq!(OPENED.take(), [PR]);
    desk.press(KeyCode::Up);
    desk.enter();
    assert_eq!(desk.app.focused(), Some("01JOTHER/w1:p1"));
    assert!(!desk.screen().contains("Automations"), "{}", desk.screen());
}

#[tokio::test]
async fn a_read_only_device_sees_it_all_and_changes_nothing() {
    let mut desk = desk("readonly", &[CAP, "prs.list"]).await;
    desk.autos(everything()).await;
    let screen = desk.screen();
    assert!(!screen.contains("n new") && !screen.contains("↵ run"), "{screen}");
    for what in ["Decode traps", "Review it"] {
        desk.press(KeyCode::Home);
        desk.walk(what);
        desk.enter();
        desk.words(" xxnp");
        assert!(desk.screen().contains("Automations"), "{}", desk.screen());
    }
    desk.press(KeyCode::Esc);
    desk.prefix('w');
    desk.words(".");
    assert!(!desk.screen().contains("Automate"), "{}", desk.screen());
    let ops = desk.ops().await;
    assert!(ops.iter().all(|op| op["op"] == "auto.list"), "{ops:?}");
}

#[tokio::test]
async fn a_rule_is_written_from_the_keyboard_out_of_what_the_hub_announces() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.words("n");
    assert!(desk.screen().contains("The moon is full"), "{}", desk.screen());
    desk.take("asked for");
    desk.enter();
    desk.take("moon");
    desk.walk("any of them");
    desk.enter();
    assert!(
        desk.screen().contains("not known for: The moon is full"),
        "{}",
        desk.screen()
    );
    desk.take("repos");
    desk.take("contains");
    desk.app.paste("klaxon\n");
    desk.enter();
    desk.enter();
    desk.take("marked");
    let screen = desk.screen();
    assert!(
        screen.contains("is not") && !screen.contains("contains  "),
        "{screen}"
    );
    desk.enter();
    desk.take("no");
    assert!(
        desk.screen().contains("repository contains klaxon"),
        "{}",
        desk.screen()
    );

    desk.walk("what to do");
    desk.enter();
    desk.take("sing");
    assert!(desk.screen().contains("starts by itself") || desk.screen().contains("Ask me first"));
    desk.enter();
    desk.take("run");
    desk.take("thren");
    let screen = desk.screen();
    assert!(
        screen.contains("filled in for you:") && screen.contains("{url} {repo}"),
        "{screen}"
    );
    assert!(
        !desk.screen().contains("{title}"),
        "prose is never offered:\n{}",
        desk.screen()
    );
    desk.words("review '{url}' \"be terse\"");
    desk.words(" ");
    desk.app.paste("&& rm -rf $HOME");
    assert!(
        desk.screen().contains("review · {url} · be terse · && · rm"),
        "{}",
        desk.screen()
    );
    desk.enter();
    desk.words("~/src");
    desk.enter();
    desk.walk("every time");
    desk.enter();
    desk.walk("never stops");
    desk.enter();
    desk.take("week");
    desk.walk("a day at most");
    desk.words("3");
    let from = now();
    desk.ctrl('s');
    let set = desk.one("auto.set").await;
    let mut rule = set["rule"].clone();
    let until = rule
        .as_object_mut()
        .unwrap()
        .remove("until")
        .unwrap()
        .as_i64()
        .unwrap();
    assert!((until - from - 7 * 86_400).abs() < 60, "{until}");
    let want = json!({
        "name": "You're asked for a review", "on": ["pr.asked", "moon.full"],
        "when": [{ "field": "repo", "is": "has", "value": "klaxon" }, { "field": "marked", "is": "is", "value": "no" }],
        "do": [{ "act": "sing" },
               { "act": "run", "node": "01JOTHER", "cwd": "~/src",
                 "args": ["review", "{url}", "be terse", "&&", "rm", "-rf", "$HOME"] }],
        "enabled": true, "start": "tap", "most": 3, "once": true,
    });
    assert_eq!(rule, want);

    desk.refuses(&set, "sing needs a tune");
    let screen = desk.shows("not saved · sing needs a tune").await;
    assert!(
        screen.contains("repository contains klaxon"),
        "all of it is still here:\n{screen}"
    );
    desk.ctrl('s');
    let again = desk.one("auto.set").await;
    desk.answer(&again, json!({ "id": "R9" }));
    desk.shows("Waiting for you").await;
    desk.one("auto.list").await;
}

#[tokio::test]
async fn a_rule_that_lacks_something_is_not_sent_and_the_cursor_goes_to_it() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.words("n");
    desk.press(KeyCode::Esc);
    for (why, row) in [
        ("say when it starts", "what starts it"),
        ("say what it does", "what to do"),
    ] {
        desk.ctrl('s');
        let screen = desk.screen();
        assert!(screen.contains(why), "{screen}");
        let on = screen.lines().find(|line| line.contains('▸')).unwrap();
        assert!(on.contains(row), "{on}");
        if row == "what starts it" {
            desk.enter();
            desk.enter();
        }
    }
    desk.press(KeyCode::Esc);
    assert!(
        desk.screen().contains("not saved · esc again"),
        "{}",
        desk.screen()
    );
    desk.press(KeyCode::Esc);
    assert!(desk.screen().contains("Waiting for you"), "{}", desk.screen());
    assert!(desk.asked("auto.set").await.is_empty());
}

#[tokio::test]
async fn only_a_notification_goes_by_itself_until_somebody_says_so() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.words("n");
    desk.enter();
    desk.walk("what to do");
    desk.enter();
    desk.take("notify");
    assert!(desk.screen().contains("Start by itself"), "{}", desk.screen());
    desk.enter();
    desk.take("sing");
    assert!(desk.screen().contains("Ask me first"), "{}", desk.screen());
    desk.walk("Ask me first");
    desk.enter();
    desk.walk("sing about it");
    desk.press(KeyCode::Up);
    assert!(desk.screen().contains("Start by itself"), "{}", desk.screen());
}

#[tokio::test]
async fn a_built_in_rule_is_narrowed_and_nothing_else_about_it_changes() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.walk("Pull requests that need you");
    desk.enter();
    let screen = desk.screen();
    assert!(screen.contains("built in: narrow it here"), "{screen}");
    for absent in [
        "Ask me first",
        "Start by itself",
        "+ or something else",
        "+ and then",
        "a day at most",
    ] {
        assert!(!screen.contains(absent), "{absent}:\n{screen}");
    }
    desk.walk("and something else");
    desk.enter();
    desk.take("repos");
    desk.take("is not");
    desk.words("megaport/noise");
    desk.enter();
    desk.ctrl('s');
    let mut want = everything()["rules"][0].clone();
    let more = json!({ "field": "repo", "is": "not", "value": "megaport/noise" });
    want["when"].as_array_mut().unwrap().push(more);
    assert_eq!(desk.one("auto.set").await["rule"], want);
}

#[tokio::test]
async fn an_action_is_changed_in_place_from_the_command_it_was() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.walk("Review it");
    desk.enter();
    desk.walk("run llm-pr-review");
    desk.enter();
    desk.enter();
    assert!(
        desk.screen().contains(r#"llm-pr-review {url} "be terse"▏"#),
        "{}",
        desk.screen()
    );
    desk.words(" now");
    desk.enter();
    desk.enter();
    desk.ctrl('s');
    let mut want = everything()["rules"][1].clone();
    want["do"][0]["args"] = json!(["llm-pr-review", "{url}", "be terse", "now"]);
    assert_eq!(desk.one("auto.set").await["rule"], want);
}

#[tokio::test]
async fn a_rule_is_tried_on_what_happened_lately() {
    let would = json!([{ "title": "klaxon#228 Decode traps", "at": now() - 300, "does": "Run llm-pr-review on threnody" }]);
    for (answer, said) in [
        (json!({ "would": would }), "klaxon#228 Decode traps · 5m ago"),
        (json!({ "would": [] }), "Nothing that happened lately"),
        (
            json!({ "ok": false, "message": "no such field" }),
            "not tried · no such field",
        ),
    ] {
        let mut desk = desk("full", &[CAP]).await;
        let mut list = everything();
        list["waiting"] = json!([]);
        list["log"] = json!([]);
        desk.autos(list).await;
        desk.walk("Review it");
        desk.enter();
        desk.ctrl('t');
        assert!(desk.screen().contains("trying it"), "{}", desk.screen());
        let tried = desk.one("auto.try").await;
        assert_eq!(tried["rule"], everything()["rules"][1]);
        desk.answer(&tried, answer);
        desk.shows(said).await;
        assert!(desk.asked("auto.set").await.is_empty());
    }
}

#[tokio::test]
async fn a_pull_request_is_automated_from_its_row() {
    let row = json!({ "url": PR, "host": "github.com", "repo": "megaport/klaxon", "number": 228,
        "title": "Decode traps", "author": "x", "login": "dbrain", "state": "open", "group": "needs", "why": "asked" });
    let fields = json!({ "url": PR, "repo": "megaport/klaxon", "number": 228, "machine": "threnody" });
    let told = about("pr", "klaxon#228 Decode traps", fields, json!(["R1"]));
    let open = async || {
        let mut desk = desk("full", &[CAP, "prs.list"]).await;
        desk.ctrl('b');
        desk.ctrl('p');
        desk.screen();
        let asked = desk.asked("prs.list").await;
        let accounts = json!([{ "host": "github.com", "login": "dbrain", "node": "01JNODE" }]);
        desk.answer(
            &asked[0],
            json!({ "pulls": { "at": now(), "prs": [row], "accounts": accounts } }),
        );
        desk.shows("a automate").await;
        desk.words("a");
        desk.told_about(PR, told.clone()).await;
        desk
    };

    let mut desk = open().await;
    let screen = desk.screen();
    assert!(
        screen.contains("Rules it can start  1") && screen.contains("klaxon#228 Decode traps"),
        "{screen}"
    );
    assert!(!screen.contains("Howl"), "only those about it:\n{screen}");
    desk.words("g");
    let run = desk.one("auto.now").await;
    assert_eq!((&run["id"], &run["key"]), (&json!("R1"), &json!(PR)));
    assert_eq!(run.get("rule"), None);
    desk.press(KeyCode::Esc);
    assert!(
        desk.screen().contains("Pull requests"),
        "back where it was:\n{}",
        desk.screen()
    );

    let mut desk = open().await;
    desk.walk("New rule about this");
    desk.enter();
    desk.enter();
    desk.walk("what to do");
    desk.enter();
    desk.take("notify");
    desk.walk("and something else");
    desk.enter();
    desk.take("repos");
    desk.enter();
    assert!(
        desk.screen().contains("megaport/klaxon▏"),
        "its own is filled in:\n{}",
        desk.screen()
    );
    desk.enter();
    desk.ctrl('s');
    let rule = desk.one("auto.set").await["rule"].clone();
    assert_eq!(
        rule["on"],
        json!(["pr.asked"]),
        "its own sort of thing comes first"
    );
    assert_eq!(
        rule.get("about"),
        None,
        "another sort of trigger may be added to it"
    );
    let of = |field: &str, value: &str| json!({ "field": field, "is": "is", "value": value });
    assert_eq!(
        rule["when"],
        json!([of("url", PR), of("repo", "megaport/klaxon")])
    );

    for (later, op, text) in [
        (false, "auto.now", "Look at {url}."),
        (true, "auto.set", "{url} has new commits. Review what changed."),
    ] {
        let mut desk = open().await;
        desk.walk(if later {
            "When it has new commits"
        } else {
            "Prompt an open agent"
        });
        desk.enter();
        desk.take("harbour");
        desk.words(" Now");
        desk.enter();
        let sent = desk.one(op).await;
        assert_eq!(sent["key"], if later { Value::Null } else { json!(PR) });
        let rule = &sent["rule"];
        assert_eq!(
            rule["do"],
            json!([{ "act": "prompt", "pane": "01JOTHER/w1:p1", "text": format!("{text} Now") }])
        );
        assert_eq!(rule["start"], "auto");
        if later {
            assert_eq!(
                (&rule["on"], &rule["once"]),
                (&json!(["pr.pushed"]), &json!(true))
            );
            assert_eq!(rule["when"], json!([of("url", PR)]));
        }
        desk.refuses(&sent, "that agent is busy");
        let screen = desk.shows("not done · that agent is busy").await;
        assert!(screen.contains("Now▏"), "what was typed is still here:\n{screen}");
        desk.enter();
        let again = desk.one(op).await;
        desk.answer(&again, json!({}));
        desk.shows("New rule about this").await;
        assert!(!desk.screen().contains("Now▏"), "{}", desk.screen());
    }
}

#[tokio::test]
async fn a_session_a_machine_and_a_container_are_automated_from_their_menus() {
    type Way = fn(&mut Desk);
    let menu: Way = |desk| {
        desk.app.clicked(Click::Menu(Menu::Pane("01JNODE/w1:p1".into())));
        desk.words("a");
    };
    let keys: Way = |desk| {
        desk.prefix('N');
        desk.walk("automate");
        desk.enter();
    };
    let machine: Way = |desk| {
        desk.app.list(kampr_tui::sidebar::Listing::Machines);
        desk.prefix('w');
        desk.words("2.a");
    };
    let container: Way = |desk| {
        desk.goto("web");
        desk.enter();
        assert!(desk.screen().contains("A automate"), "{}", desk.screen());
        desk.words("A");
    };
    let session = json!({ "pane": "01JNODE/w1:p1", "machine": "comingclean" });
    for (way, key, source, fields, by, first) in [
        (
            menu,
            "01JNODE/w1:p1",
            "agent",
            session.clone(),
            &["pane"][..],
            "agent.done",
        ),
        (keys, "01JNODE/w1:p1", "agent", session, &["pane"], "agent.done"),
        (
            machine,
            "01JOTHER",
            "machine",
            json!({ "machine": "threnody" }),
            &["machine"],
            "machine.offline",
        ),
        (
            container,
            "01JNODE/docker:web",
            "container",
            json!({ "machine": "comingclean", "container": "web", "image": "nginx" }),
            &["machine", "container"],
            "container.crashed",
        ),
    ] {
        let mut desk = desk("full", &[CAP]).await;
        way(&mut desk);
        desk.told_about(key, about(source, "the thing itself", fields.clone(), json!([])))
            .await;
        let screen = desk.screen();
        assert!(
            screen.contains("the thing itself") && !screen.contains("Prompt an open"),
            "{screen}"
        );
        desk.enter();
        desk.enter();
        desk.walk("what to do");
        desk.enter();
        desk.take("notify");
        desk.ctrl('s');
        let rule = desk.one("auto.set").await["rule"].clone();
        let when: Vec<Value> = by
            .iter()
            .map(|name| json!({ "field": name, "is": "is", "value": fields[name] }))
            .collect();
        assert_eq!(
            (&rule["when"], &rule["on"]),
            (&json!(when), &json!([first])),
            "{key}"
        );
        assert_eq!(rule.get("about"), None, "{key}");
    }

    for (role, able) in [("full", &[][..]), ("readonly", &[CAP][..])] {
        let mut desk = desk(role, able).await;
        desk.app.clicked(Click::Menu(Menu::Pane("01JNODE/w1:p1".into())));
        assert!(!desk.screen().contains("automate"), "{role}:\n{}", desk.screen());
        desk.press(KeyCode::Esc);
        container_without(&mut desk);
        assert!(desk.asked("auto.about").await.is_empty());
    }
}

fn container_without(desk: &mut Desk) {
    desk.goto("web");
    desk.enter();
    desk.words("A");
    assert!(!desk.screen().contains("automate"), "{}", desk.screen());
}

#[tokio::test]
async fn a_click_picks_and_opens_and_one_beside_a_half_written_rule_does_not_lose_it() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.click("☐ Review it");
    assert!(desk.screen().contains("↵ edit"), "{}", desk.screen());
    desk.click("☐ Review it");
    desk.click("Ask me first");
    assert!(desk.screen().contains("Start by itself"), "{}", desk.screen());
    desk.app.clicked(Click::Dismiss);
    let screen = desk.screen();
    assert!(
        screen.contains("Edit rule") && screen.contains("esc again leaves it"),
        "{screen}"
    );
}

#[tokio::test]
async fn it_is_asked_again_on_a_new_socket_and_a_half_written_rule_outlives_the_old_one() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.words("n");
    desk.enter();
    desk.conn.hang_up();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    desk.absorb();
    let (nodes, panes) = herd();
    desk.redial(nodes, panes, &[CAP]).await;
    let mut again = Vec::new();
    for _ in 0..20 {
        desk.absorb();
        desk.screen();
        again.extend(desk.asked("auto.list").await);
        if !again.is_empty() {
            break;
        }
    }
    assert_eq!(again.len(), 1);
    assert!(desk.screen().contains("New rule"), "{}", desk.screen());
}

#[tokio::test]
async fn a_device_made_read_only_loses_the_rule_it_was_writing() {
    let mut desk = desk("full", &[CAP]).await;
    desk.autos(everything()).await;
    desk.words("n");
    desk.enter();
    desk.conn.send(json!({ "t": "role", "role": "readonly" }));
    let screen = desk.shows("Waiting for you").await;
    assert!(
        !screen.contains("New rule") && !screen.contains("n new"),
        "{screen}"
    );
}

#[tokio::test]
async fn when_and_how_many_are_said_in_words_and_chosen_from_a_list() {
    let mut desk = desk("full", &[CAP]).await;
    let mut list = everything();
    list["rules"][1]["wait"] = json!(90);
    list["rules"][1]["at_once"] = json!(3);
    desk.autos(list).await;
    let page = desk.page();
    assert!(
        page.contains("after 90 seconds of quiet") && page.contains("3 at once"),
        "{page}"
    );
    desk.walk("Review it");
    desk.enter();
    let screen = desk.screen();
    assert!(
        screen.contains("once nothing has changed for 90 seconds") && screen.contains("3 at once"),
        "{screen}"
    );
    desk.walk("changed for");
    desk.enter();
    desk.take("5 minutes");
    desk.walk("3 at once");
    desk.enter();
    desk.take("any number");
    desk.ctrl('s');
    let mut want = everything()["rules"][1].clone();
    want["wait"] = json!(300);
    want["at_once"] = json!(0);
    let set = desk.one("auto.set").await;
    assert_eq!(set["rule"], want);
    desk.refuses(&set, "no");
    desk.shows("not saved · no").await;

    desk.walk("changed for 5 minutes");
    desk.words("x");
    desk.walk("any number at once");
    desk.enter();
    desk.take("one after another");
    let screen = desk.screen();
    assert!(
        screen.contains("straight away") && screen.contains("one after another"),
        "{screen}"
    );
}

fn queued(id: &str, why: &str, more: Value) -> Value {
    let mut one = json!({ "id": id, "rule": "R1", "name": "Review it", "says": "sam asked", "title": format!("klaxon#{id}"),
        "at": now() - 60, "does": "Run llm-pr-review on threnody", "why": why });
    one.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    one
}

#[tokio::test]
async fn what_is_in_line_says_why_and_is_run_now_or_dropped() {
    let mut desk = desk("full", &[CAP]).await;
    let mut list = everything();
    list["queue"] = json!([
        queued("1", "wait", json!({ "due": now() + 240 })),
        queued("2", "turn", json!({})),
        queued("3", "offline", json!({ "on": "threnody" })),
        queued("4", "paused", json!({})),
        queued("5", "tides", json!({})),
    ]);
    list["waiting"] = json!([]);
    desk.autos(list.clone()).await;
    let page = desk.page();
    for said in [
        "Coming up 5",
        "in 4 minutes, if nothing more happens",
        "after the ones before it",
        "once threnody is back",
        "once automations go on again",
        "tides",
    ] {
        assert!(page.contains(said), "no {said}:\n{page}");
    }
    assert!(
        !page.contains("Waiting for you") && !desk.screen().contains("5 waiting"),
        "{page}"
    );
    let screen = desk.screen();
    assert!(
        screen.contains("↵ run now") && screen.contains("x drop it"),
        "{screen}"
    );
    desk.enter();
    let run = desk.one("auto.run").await;
    assert_eq!(run["id"], "1");
    desk.answer(&run, json!({}));
    desk.shows("going ahead").await;
    let asked = desk.one("auto.list").await;
    desk.answer(&asked, json!({ "autos": list }));
    desk.walk("klaxon#3");
    desk.words("x");
    let dropped = desk.one("auto.dismiss").await;
    assert_eq!(dropped["id"], "3");
    desk.answer(&dropped, json!({}));
    desk.shows("dropped").await;
}

#[tokio::test]
async fn something_let_go_ahead_that_has_to_wait_says_what_for() {
    for (word, said) in [
        ("turn", "it goes after the ones before it"),
        ("offline", "it goes once its machine is back"),
        ("paused", "it goes once automations go on again"),
        ("wait", "it goes once it settles"),
        ("tides", "in line · tides"),
    ] {
        let mut desk = desk("full", &[CAP]).await;
        desk.autos(everything()).await;
        desk.enter();
        let run = desk.one("auto.run").await;
        desk.answer(&run, json!({ "queued": word }));
        let screen = desk.shows(said).await;
        assert!(!screen.contains("going ahead"), "{screen}");
    }
}

fn starters() -> Value {
    json!([
        { "label": "Review what I'm asked to", "rule": { "name": "Review it for me", "on": ["pr.asked"],
          "when": [{ "field": "marked", "is": "is", "value": "yes" }], "enabled": true, "start": "tap", "wait": 60,
          "do": [{ "act": "run", "node": "", "args": ["llm-pr-review", "{url}"] }] } },
        { "label": "Tell an agent to look", "rule": { "name": "Look", "on": ["pr.pushed"], "when": [], "enabled": true,
          "start": "auto", "do": [{ "act": "prompt", "pane": "", "text": "Look at {url}." }] } },
    ])
}

#[tokio::test]
async fn a_first_rule_begins_from_one_ready_made_and_names_its_machine_before_it_is_kept() {
    let mut desk = desk("full", &[CAP]).await;
    let mut list = everything();
    list["starters"] = starters();
    list["waiting"] = json!([]);
    list["rules"].as_array_mut().unwrap().truncate(1);
    desk.autos(list).await;
    let page = desk.page();
    let (begin, rules) = (page.find("Begin with one of these 2"), page.find("Rules 1"));
    assert!(begin.is_some() && begin < rules, "{page}");
    assert!(page.contains("on a machine you choose"), "{page}");
    desk.enter();
    let screen = desk.screen();
    assert!(
        screen.contains("New rule") && screen.contains("Review it for me") && screen.contains("Ask me first"),
        "{screen}"
    );
    assert!(
        screen.contains("on a machine you choose") && screen.contains("choose where it runs"),
        "{screen}"
    );
    desk.press(KeyCode::Up);
    desk.ctrl('s');
    let screen = desk.screen();
    assert!(screen.contains("choose where it runs"), "{screen}");
    assert!(desk.asked("auto.set").await.is_empty());
    desk.enter();
    desk.take("thren");
    desk.enter();
    desk.enter();
    desk.ctrl('s');
    let mut want = starters()[0]["rule"].clone();
    want["do"][0]["node"] = json!("01JOTHER");
    assert_eq!(desk.one("auto.set").await["rule"], want);
}

#[tokio::test]
async fn a_later_rule_is_offered_them_after_nothing_and_an_agent_is_chosen_as_well() {
    for (own, first) in [(true, "From nothing"), (false, "Review what I'm asked to")] {
        let mut desk = desk("full", &[CAP]).await;
        let mut list = everything();
        list["starters"] = starters();
        if !own {
            list["rules"].as_array_mut().unwrap().truncate(1);
        }
        desk.autos(list).await;
        desk.press(KeyCode::Home);
        assert_eq!(desk.screen().contains("Begin with"), !own, "{}", desk.screen());
        desk.words("n");
        let screen = desk.screen();
        let row = |line: &&str| line.contains('▸') && line.contains(first);
        assert!(screen.lines().any(|line| row(&line)), "{screen}");
        desk.take("tell an");
        assert!(desk.screen().contains("choose which agent"), "{}", desk.screen());
        desk.ctrl('s');
        assert!(desk.asked("auto.set").await.is_empty());
        desk.press(KeyCode::Esc);
        desk.words("n");
        desk.take("nothing");
        assert!(desk.screen().contains("The moon is full"), "{}", desk.screen());
    }
}

#[tokio::test]
async fn a_session_that_opens_or_closes_reads_as_a_sentence() {
    let mut desk = desk("full", &[CAP]).await;
    let mut list = everything();
    let fields = json!([{ "name": "kind", "label": "Kind", "values": ["terminal", "command"] },
                        field("command", "Command"), field("started_by", "Started by"), field("machine", "Machine")]);
    let triggers = list["triggers"].as_array_mut().unwrap();
    for (name, label) in [
        ("session.opened", "A session opens"),
        ("session.closed", "A session closes"),
    ] {
        triggers.push(json!({ "name": name, "source": "agent", "label": label, "fields": fields }));
    }
    list["rules"] = json!([{ "id": "S", "name": "Watch", "on": ["session.opened", "session.closed"],
        "when": [{ "field": "kind", "is": "is", "value": "command" }, { "field": "started_by", "is": "not", "value": "me" }],
        "do": [{ "act": "notify" }], "enabled": true, "start": "auto" }]);
    desk.autos(list).await;
    let page = desk.page();
    let said = "When a session opens or a session closes, only if kind is command and started by is not me: notify me";
    assert!(page.contains(said), "{page}");
    desk.words("n");
    desk.words("closes");
    assert!(desk.screen().contains("A session closes"), "{}", desk.screen());
}

#[tokio::test]
async fn a_read_only_device_is_told_that_it_only_reads() {
    let mut desk = desk("readonly", &[CAP]).await;
    let mut list = everything();
    list["starters"] = starters();
    list["queue"] = json!([queued("1", "turn", json!({}))]);
    list["rules"] = json!([]);
    desk.autos(list).await;
    let page = desk.page();
    assert!(page.contains("This device only reads"), "{page}");
    assert!(!page.contains("Begin with"), "{page}");
    desk.walk("klaxon#1");
    desk.enter();
    desk.words("xn");
    assert!(desk.ops().await.is_empty());
}

#[tokio::test]
async fn somebody_who_does_not_know_what_it_is_called_finds_it() {
    let mut desk = desk("full", &[CAP, "prs.list"]).await;
    for (typed, found) in [("rules", "Automations"), ("github", "Pull requests")] {
        desk.goto(typed);
        let screen = desk.screen();
        assert!(screen.contains(found), "{typed}:\n{screen}");
        desk.press(KeyCode::Esc);
    }
}
