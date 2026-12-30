//! docs/16 "The desktop app raises its own", at this desk: what the hub's rules say this device is
//! told is toasted, and nothing else is.

use crate::press::Press as _;
use crate::shell::{Conn, Fake, node, painted, pane, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::admin::ALL_PANES;
use kampr_client::{Client, Event};
use kampr_tui::alert::{Delivery, Toast};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use kampr_tui::mouse::Click;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(150);
const HERE: &str = "01JNODE/w1:p1";
const BETA: &str = "01JNODE/w2:p2";
const GAMMA: &str = "01JNODE/w3:p3";
const TOLD: &[&str] = &["notices"];

fn panes(here: &str, beta: &str, gamma: &str) -> Value {
    let all = [
        (HERE, "alpha", here),
        (BETA, "beta", beta),
        (GAMMA, "gamma", gamma),
    ];
    all.map(|(id, workspace, status)| {
        let mut entry = pane(id, workspace, Some("codex"), status);
        let at = id.split(':').next().unwrap();
        entry["workspace_id"] = json!(at);
        entry["tab_id"] = json!(format!("{at}:t1"));
        entry
    })
    .into()
}

fn set(kind: &str, alert: bool, of: &[&str]) -> Value {
    let panes: Vec<Value> = of
        .iter()
        .map(|id| json!({ "pane": id, "node": "comingclean", "agent": "codex", "label": "x", "title": "x" }))
        .collect();
    json!({
        "v": 7, "kind": kind, "title": format!("{} of {kind}", of.len()), "body": "one line\n\nand another",
        "tag": format!("kampr.{kind}"), "count": of.len(), "alert": alert, "panes": panes
    })
}

fn rule(tag: &str) -> Value {
    json!({
        "v": 7, "kind": "rule", "title": "Review klaxon#228?", "body": "sam asked", "tag": tag,
        "count": 1, "alert": true, "pane": null, "panes": [], "url": "https://github.com/megaport/klaxon/pull/228"
    })
}

fn pressable(tag: &str) -> Value {
    let mut note = rule(tag);
    note["act"] = json!({ "id": "W1", "choices": [{ "key": "run", "label": "Run" }] });
    note
}

fn gone(mut note: Value) -> Value {
    note["count"] = json!(0);
    note["alert"] = json!(false);
    note
}

struct Desk {
    app: App,
    conn: Conn,
    events: tokio::sync::broadcast::Receiver<Event>,
    fake: Fake,
    _client: Arc<Client>,
    able: Vec<&'static str>,
    role: &'static str,
}

impl Desk {
    async fn open(role: &'static str, able: &[&'static str], standing: Value) -> Self {
        Self::set(role, able, standing, Delivery::Terminal, json!([])).await
    }

    async fn set(
        role: &'static str,
        able: &[&'static str],
        standing: Value,
        toast: Delivery,
        mutes: Value,
    ) -> Self {
        let mutes = json!({ "rules": mutes }).to_string();
        let mut fake = Fake::serving(move |path| (path == "/api/push").then(|| mutes.clone())).await;
        let client = Arc::new(fake.client());
        let events = client.events();
        let conn = fake.accept().await;
        let options = Options {
            toast,
            toast_delay: DEBOUNCE,
            ..Options::default()
        };
        let mut desk = Self {
            app: App::new(client.clone(), options, Images::default()),
            conn,
            events,
            fake,
            _client: client,
            able: able.to_vec(),
            role,
        };
        desk.greet(standing).await;
        desk.app.clicked(Click::Focus(HERE.into()));
        desk
    }

    async fn greet(&mut self, standing: Value) {
        let nodes = json!([node("01JNODE", "comingclean", true)]);
        self.conn.greet_able(nodes, standing, self.role, &self.able);
        self.take(|e| matches!(e, Event::Prefs { greeting: true })).await;
    }

    async fn redial(&mut self, standing: Value) {
        self.conn.hang_up();
        self.conn = self.fake.accept().await;
        self.greet(standing).await;
    }

    /// Everything up to the one wanted, taken in.
    async fn take(&mut self, wanted: impl Fn(&Event) -> bool) {
        loop {
            let event = until(&mut self.events, Some).await;
            self.app.absorb(&event);
            if wanted(&event) {
                return;
            }
        }
    }

    async fn herd(&mut self, panes: Value) {
        let nodes = json!([node("01JNODE", "comingclean", true)]);
        self.conn
            .send(json!({ "t": "herd", "nodes": nodes, "panes": panes }));
        self.take(|e| matches!(e, Event::Herd)).await;
    }

    async fn note(&mut self, note: Value) {
        self.conn.send(json!({ "t": "notice", "note": note }));
        self.take(|e| matches!(e, Event::Notice(_))).await;
    }

    /// What a node says on `notices.watch` with this blocked, and nothing else standing.
    async fn standing(&mut self, blocked: &[&str]) {
        for kind in ["blocked", "done", "adoption", "approval"] {
            let of = if kind == "blocked" { blocked } else { &[] };
            self.note(set(kind, false, of)).await;
        }
    }

    async fn toasts(&mut self) -> Vec<Toast> {
        tokio::time::sleep(DEBOUNCE * 2).await;
        self.app.toasts()
    }

    async fn titles(&mut self) -> Vec<String> {
        self.toasts().await.into_iter().map(|t| t.title).collect()
    }

    async fn watches(&mut self) -> usize {
        let heard = self.conn.heard().await;
        heard.iter().filter(|f| f["t"] == "notices.watch").count()
    }

    async fn lists(&mut self) -> Vec<Value> {
        let heard = self.conn.heard().await;
        heard.into_iter().filter(|f| f["op"] == "auto.list").collect()
    }

    /// The hub's list with this many waiting, as the answer to `asked`.
    async fn tell(&mut self, asked: &Value, waiting: usize) {
        let one =
            |id| json!({ "id": format!("W{id}"), "rule": "R", "name": "Review", "title": "x", "at": 1 });
        let waiting: Vec<Value> = (0..waiting).map(one).collect();
        self.conn.send(json!({
            "t": "managed", "rid": asked["rid"], "op": "auto.list", "ok": true,
            "autos": { "paused": false, "triggers": [], "actions": [], "rules": [], "waiting": waiting, "log": [] }
        }));
        tokio::time::sleep(DEBOUNCE).await;
    }

    fn screen(&mut self) -> String {
        painted(&mut self.app, 120, 30)
    }
}

const NONE: Vec<String> = Vec::new();

#[tokio::test]
async fn an_agent_is_toasted_when_the_hubs_set_holds_it_and_in_the_words_it_always_was() {
    let mut desk = Desk::open("full", TOLD, panes("blocked", "working", "blocked")).await;
    assert_eq!(desk.watches().await, 1);
    desk.note(set("blocked", false, &[HERE, GAMMA])).await;
    desk.note(set("approval", false, &["ask-1"])).await;
    assert_eq!(desk.titles().await, NONE, "what stood at launch is not news");

    desk.herd(panes("blocked", "blocked", "blocked")).await;
    assert_eq!(desk.titles().await, NONE, "the rules have not said so");
    desk.note(set("blocked", true, &[HERE, BETA, GAMMA])).await;
    assert_eq!(desk.app.toasts(), Vec::new(), "not before the debounce");
    let toasts = desk.toasts().await;
    let said = Toast {
        pane: Some(BETA.into()),
        title: "codex needs attention".into(),
        body: "beta · beta · comingclean".into(),
    };
    assert_eq!(toasts, vec![said], "and not for those that stood");
    desk.note(set("blocked", true, &[HERE, BETA, GAMMA])).await;
    assert_eq!(desk.titles().await, NONE, "said once");

    desk.herd(panes("blocked", "done", "blocked")).await;
    desk.note(set("blocked", false, &[HERE, GAMMA])).await;
    assert_eq!(desk.titles().await, NONE, "a rule may leave a finish out");
    desk.note(set("done", true, &[BETA])).await;
    assert_eq!(desk.titles().await, ["codex finished"]);
}

#[tokio::test]
async fn one_seen_to_block_is_not_said_once_it_is_left() {
    let mut desk = Desk::open("full", TOLD, panes("working", "idle", "idle")).await;
    desk.standing(&[]).await;
    desk.herd(panes("blocked", "idle", "idle")).await;
    desk.app.clicked(Click::Focus(BETA.into()));
    desk.note(set("blocked", true, &[HERE])).await;
    assert_eq!(desk.titles().await, NONE);
}

#[tokio::test]
async fn one_that_is_over_before_the_debounce_is_not_said() {
    let quiet = || panes("idle", "working", "working");
    let blocked = || panes("idle", "blocked", "working");
    for over in ["herd", "set", "looked at"] {
        let mut desk = Desk::open("full", TOLD, quiet()).await;
        desk.standing(&[]).await;
        desk.herd(blocked()).await;
        desk.note(set("blocked", true, &[BETA])).await;
        match over {
            "herd" => desk.herd(quiet()).await,
            "set" => desk.note(set("blocked", false, &[])).await,
            _ => desk.app.clicked(Click::Focus(BETA.into())),
        }
        assert_eq!(desk.titles().await, NONE, "{over}");
        if over == "set" {
            desk.note(set("blocked", true, &[BETA])).await;
            assert_eq!(
                desk.titles().await,
                ["codex needs attention"],
                "never said, so still news"
            );
        }
    }
}

#[tokio::test]
async fn whatever_else_the_hub_alerts_to_is_toasted_with_where_to_answer_it() {
    let mut desk = Desk::open("full", TOLD, panes("idle", "idle", "idle")).await;
    desk.standing(&[]).await;
    let body = "one line · and another";
    let cases = [
        (set("adoption", true, &["01JNODE/docker:web"]), body.to_string()),
        (
            set("approval", true, &["ask-1"]),
            format!("{body} · answer on the herd, prefix shift+h"),
        ),
        (rule("kampr.rule.a"), "sam asked".into()),
        (
            pressable("kampr.rule.b"),
            "sam asked · answer in Automations, prefix ctrl+w".into(),
        ),
    ];
    for (note, body) in cases {
        let title = note["title"].as_str().unwrap().to_string();
        desk.note(note.clone()).await;
        assert_eq!(desk.app.toasts(), Vec::new(), "not before the debounce: {note}");
        let pane = None;
        assert_eq!(desk.toasts().await, vec![Toast { pane, title, body }]);

        let mut quiet = note.clone();
        quiet["alert"] = json!(false);
        desk.note(quiet).await;
        assert_eq!(desk.titles().await, NONE, "no news: {note}");
    }
}

#[tokio::test]
async fn one_taken_down_while_it_waits_is_never_said() {
    for note in [
        set("adoption", true, &["01JNODE/docker:web"]),
        set("approval", true, &["ask-1"]),
        pressable("kampr.rule.b"),
    ] {
        let mut desk = Desk::open("full", TOLD, panes("idle", "idle", "idle")).await;
        desk.standing(&[]).await;
        desk.note(rule("kampr.rule.other")).await;
        desk.note(note.clone()).await;
        let mut empty = gone(note.clone());
        empty["panes"] = json!([]);
        desk.note(empty).await;
        assert_eq!(
            desk.titles().await,
            ["Review klaxon#228?"],
            "only the other: {note}"
        );
    }
}

#[tokio::test]
async fn one_that_changes_while_it_waits_is_said_as_it_is_now() {
    let mut desk = Desk::open("full", TOLD, panes("idle", "idle", "idle")).await;
    desk.standing(&[]).await;
    desk.note(set("approval", true, &["ask-1", "ask-2"])).await;
    desk.note(set("approval", false, &["ask-2"])).await;
    assert_eq!(desk.titles().await, ["1 of approval"]);
}

#[tokio::test]
async fn this_devices_mutes_and_its_toast_setting_hold_for_all_of_it() {
    let muted = |pane: &str| json!([{ "pane_id": pane, "muted": true, "snooze_until": null }]);
    let (review, codex) = ("Review klaxon#228?", "codex needs attention");
    let cases = [
        (muted(BETA), Delivery::Terminal, vec![review]),
        (muted(ALL_PANES), Delivery::Terminal, vec![]),
        (json!([]), Delivery::Off, vec![]),
        (json!([]), Delivery::System, vec![review, codex]),
    ];
    for (mutes, delivery, want) in cases {
        let standing = panes("idle", "idle", "idle");
        let mut desk = Desk::set("full", TOLD, standing, delivery, mutes.clone()).await;
        desk.standing(&[]).await;
        tokio::time::sleep(DEBOUNCE).await;
        desk.screen();
        desk.herd(panes("idle", "blocked", "idle")).await;
        desk.note(set("blocked", true, &[BETA])).await;
        desk.note(rule("kampr.rule.a")).await;
        let mut said = desk.titles().await;
        said.sort();
        assert_eq!(said, want, "{delivery:?} {mutes}");
    }
}

#[tokio::test]
async fn a_new_connection_asks_again_and_says_only_what_came_while_it_was_away() {
    let mut desk = Desk::open("full", TOLD, panes("idle", "idle", "idle")).await;
    desk.standing(&[]).await;
    desk.herd(panes("idle", "blocked", "idle")).await;
    desk.note(set("blocked", true, &[BETA])).await;
    desk.note(set("approval", true, &["ask-1"])).await;
    assert_eq!(desk.toasts().await.len(), 2);
    assert_eq!(desk.watches().await, 1);

    desk.redial(panes("idle", "blocked", "idle")).await;
    assert_eq!(desk.watches().await, 1);
    desk.note(set("blocked", false, &[BETA])).await;
    desk.note(set("approval", false, &["ask-1"])).await;
    assert_eq!(desk.titles().await, NONE, "the same ones");

    desk.redial(panes("idle", "blocked", "blocked")).await;
    desk.note(set("blocked", false, &[BETA, GAMMA])).await;
    desk.note(set("approval", false, &["ask-1", "ask-2"])).await;
    let mut said = desk.toasts().await;
    said.sort_by(|a, b| a.title.cmp(&b.title));
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0].title, "2 of approval");
    assert_eq!(said[1].pane.as_deref(), Some(GAMMA));
}

#[tokio::test]
async fn a_node_that_restarts_and_says_everything_again_is_not_news() {
    let mut desk = Desk::open("full", TOLD, panes("idle", "idle", "idle")).await;
    desk.standing(&[]).await;
    desk.herd(panes("idle", "blocked", "idle")).await;
    desk.note(set("blocked", true, &[BETA])).await;
    desk.note(set("approval", true, &["ask-1"])).await;
    assert_eq!(desk.toasts().await.len(), 2);

    desk.redial(panes("idle", "blocked", "idle")).await;
    desk.standing(&[]).await;
    desk.note(set("blocked", true, &[BETA])).await;
    desk.note(set("approval", true, &["ask-1"])).await;
    assert_eq!(desk.titles().await, NONE);

    desk.note(gone(set("approval", false, &[]))).await;
    desk.note(set("approval", true, &["ask-1"])).await;
    assert_eq!(desk.titles().await, ["1 of approval"], "asked again since");
}

#[tokio::test]
async fn where_the_node_tells_nothing_the_herd_alone_decides() {
    for (role, able) in [("full", &[][..]), ("agent", TOLD)] {
        let mut desk = Desk::open(role, able, panes("idle", "working", "blocked")).await;
        assert_eq!(desk.watches().await, 0, "{role}");
        desk.herd(panes("blocked", "blocked", "blocked")).await;
        assert_eq!(desk.titles().await, ["codex needs attention"], "{role}");
    }
}

#[tokio::test]
async fn how_many_automations_wait_is_at_the_foot_of_the_sidebar_and_opens_them() {
    let mut desk = Desk::open("full", &["notices", "autos"], panes("idle", "idle", "idle")).await;
    desk.app.refocus();
    let asked = desk.lists().await;
    assert_eq!(asked.len(), 1);
    desk.tell(&asked[0], 0).await;
    let quiet = desk.screen();
    assert!(
        quiet.contains("nothing new") && !quiet.contains("0 waiting"),
        "{quiet}"
    );

    desk.note(pressable("kampr.rule.b")).await;
    let asked = desk.lists().await;
    assert_eq!(asked.len(), 1);
    desk.tell(&asked[0], 2).await;
    let screen = desk.screen();
    let line = screen.lines().find(|line| line.contains("2 waiting"));
    let line = line.unwrap_or_else(|| panic!("no mark:\n{screen}"));
    assert!(line.contains("nothing new"), "{line}");
    let at = desk.app.layout.autos.expect("somewhere to press");
    let on: String = line.chars().skip(at.x.into()).take(at.width.into()).collect();
    assert_eq!(on, "2 waiting ");
    assert_eq!(line.split("2 waiting").count(), 2);

    let click = desk.app.mouse.hit(
        crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: at.x,
            row: at.y,
            modifiers: KeyModifiers::NONE,
        },
        &desk.app.layout,
        kampr_client::Role::Full,
    );
    desk.app.clicked(click);
    desk.screen();
    let asked = desk.lists().await;
    desk.tell(&asked[0], 1).await;
    assert!(desk.screen().contains("Waiting for you"), "{}", desk.screen());
    desk.app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        desk.screen().contains("1 waiting"),
        "what the page heard counts:\n{}",
        desk.screen()
    );
}

#[tokio::test]
async fn nobody_else_is_asked_about_what_waits_for_a_full_device() {
    let mut desk = Desk::open("readonly", &["notices", "autos"], panes("idle", "idle", "idle")).await;
    desk.note(rule("kampr.rule.a")).await;
    assert_eq!(desk.lists().await, Vec::<Value>::new());
}

#[tokio::test]
async fn what_the_herd_already_said_is_not_said_again_by_a_node_updated_since() {
    let mut desk = Desk::open("full", &[], panes("idle", "working", "idle")).await;
    desk.herd(panes("idle", "blocked", "idle")).await;
    assert_eq!(desk.titles().await, ["codex needs attention"]);
    desk.able = TOLD.to_vec();
    desk.redial(panes("idle", "blocked", "idle")).await;
    desk.note(set("blocked", true, &[BETA])).await;
    assert_eq!(desk.titles().await, NONE);
}
