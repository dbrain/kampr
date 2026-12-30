//! docs/37 at this desk: the hub's list of pull requests, a row opened, and what one may say.

use crate::filters::Desk;
use crate::shell::{node, pane};
use crossterm::event::{KeyCode, KeyModifiers};
use serde_json::{Value, json};
use std::cell::RefCell;

const CAP: &str = "prs.list";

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
    let mut panes = pane("01JNODE/w1:p1", "alpha", Some("claude"), "idle");
    panes["label"] = json!("tides");
    (
        json!([
            node("01JNODE", "comingclean", true),
            node("01JOTHER", "threnody", true)
        ]),
        json!([panes]),
    )
}

async fn desk(dir: Option<&std::path::Path>, role: &str) -> Desk {
    let (nodes, panes) = herd();
    let mut desk = Desk::able(nodes, panes, dir, role, &[CAP]).await;
    desk.app.open_with(opener, false);
    OPENED.take();
    desk
}

fn url(number: u64) -> String {
    format!("https://github.com/megaport/klaxon/pull/{number}")
}

/// One of the login's own when it is in `mine`, with `more` over the plain row.
fn row(group: &str, number: u64, title: &str, more: Value) -> Value {
    let author = if group == "mine" { "dbrain" } else { "SKKapalavai" };
    let mut row = json!({ "url": url(number), "host": "github.com", "repo": "megaport/klaxon", "number": number,
        "title": title, "author": author, "login": "dbrain", "state": "open", "updated": 1_798_085_400,
        "group": group, "why": "waiting", "others": 0, "loud": false });
    let more = more.as_object().unwrap().clone();
    row.as_object_mut().unwrap().extend(more);
    row
}

fn list(prs: Value) -> Value {
    json!({ "at": now() - 300, "prs": prs, "more": {}, "notify": {},
            "accounts": [{ "host": "github.com", "login": "dbrain", "node": "01JOTHER", "blocked": [] }] })
}

fn everything() -> Value {
    let who = "CpuID";
    let mut all = list(json!([
        row("old", 1, "An old one", json!({ "why": "asked", "who": who })),
        row(
            "needs",
            228,
            "Decode traps",
            json!({ "why": "dismissed", "who": "SKKapalavai", "when": 1_797_940_800, "loud": true, "checks": "fail" })
        ),
        row(
            "needs",
            7,
            "Another",
            json!({ "why": "asked", "who": "SKKapalavai", "others": 6 })
        ),
        row(
            "changed",
            24,
            "Moved along",
            json!({ "why": "merged", "who": who, "state": "merged" })
        ),
        row(
            "mine",
            30,
            "My draft",
            json!({ "why": "replied", "who": who, "state": "draft", "checks": "pending",
            "review": "required", "bot": { "who": "copilot", "when": 1_797_940_800 } })
        ),
        row(
            "mine",
            31,
            "My approved",
            json!({ "why": "approved", "who": who, "review": "approved", "checks": "pass" })
        ),
        row("team", 40, "For the team", json!({ "why": "team", "who": who })),
    ]));
    all["more"] = json!({ "team": 119 });
    all
}

impl Desk {
    async fn listed(&mut self, pulls: Value) -> Value {
        let mut asked = self.asked("prs.list").await;
        assert_eq!(asked.len(), 1, "{asked:?}");
        self.answer(&asked[0], json!({ "pulls": pulls }));
        asked.remove(0)
    }

    fn fails(&self, asked: &Value, why: &str) {
        let refusal = json!({ "ok": false, "code": "failed", "message": why });
        self.answer(asked, refusal);
    }

    fn code(&mut self, code: KeyCode) {
        self.hit(code, KeyModifiers::NONE);
    }

    fn pulls(&mut self) {
        self.hit(KeyCode::Char('b'), KeyModifiers::CONTROL);
        self.hit(KeyCode::Char('p'), KeyModifiers::CONTROL);
    }
}

fn line<'a>(screen: &'a str, what: &str) -> &'a str {
    screen
        .lines()
        .find(|line| line.contains(what))
        .unwrap_or_else(|| panic!("no {what}:\n{screen}"))
}

#[tokio::test]
async fn it_is_offered_and_asked_for_only_where_the_node_lists_them() {
    let (nodes, panes) = herd();
    let mut old = Desk::start(nodes, panes, None).await;
    old.goto("pull req");
    assert!(
        !old.screen().contains("what waits on you, and yours"),
        "{}",
        old.screen()
    );
    old.code(KeyCode::Esc);
    old.prefix(':');
    old.words("pull");
    assert!(!old.screen().contains("pull requests"), "{}", old.screen());
    old.code(KeyCode::Esc);
    old.pulls();
    let screen = old.screen();
    assert!(screen.contains("does not list pull requests"), "{screen}");
    assert!(old.asked("prs.list").await.is_empty());

    for role in ["full", "readonly"] {
        let mut desk = desk(None, role).await;
        desk.goto("pull req");
        let screen = desk.screen();
        assert!(
            screen.contains("what waits on you, and yours"),
            "{role}:\n{screen}"
        );
        desk.code(KeyCode::Enter);
        let asked = desk.listed(everything()).await;
        assert_eq!(asked["node"], "01JNODE", "the node connected to");
        assert_eq!(asked.get("mode"), None, "{asked}");
        desk.shows("Decode traps").await;
    }
}

#[tokio::test]
async fn sections_are_in_order_with_the_quiet_ones_folded_and_each_row_says_why() {
    let mut desk = desk(None, "full").await;
    desk.pulls();
    desk.listed(everything()).await;
    let screen = desk.shows("Decode traps").await;
    let heads = [
        "Needs you  2",
        "Yours  2",
        "Changed since you looked  1",
        "▸ Your teams  120",
        "▸ Older than 30 days  1",
    ];
    let at: Vec<usize> = heads
        .iter()
        .map(|head| {
            screen
                .find(head)
                .unwrap_or_else(|| panic!("no {head}:\n{screen}"))
        })
        .collect();
    assert!(at.is_sorted(), "{screen}");
    for absent in ["Bots", "For the team", "An old one", "What you have set"] {
        assert!(!screen.contains(absent), "{absent}:\n{screen}");
    }
    for said in [
        "as GitHub had it 5m ago",
        "megaport/klaxon#228  Decode traps",
        "your review was dismissed · 22 Dec",
        "checks failing",
        "SKKapalavai asked you and 6 others",
        "CpuID commented after you · checks running · needs a review · draft",
        "copilot, a bot, commented · 22 Dec",
        "merged by CpuID",
    ] {
        assert!(screen.contains(said), "no {said}:\n{screen}");
    }
    assert!(line(&screen, "Decode traps").contains('●'), "{screen}");
    assert_eq!(
        screen.matches("● megaport").count(),
        1,
        "only the loud one:\n{screen}"
    );
    let approved = line(&screen, "approved by CpuID");
    assert_eq!(approved.matches("approved").count(), 1, "said once:\n{screen}");

    desk.click("Your teams");
    let screen = desk.screen();
    assert!(
        screen.contains("▾ Your teams") && screen.contains("For the team"),
        "{screen}"
    );
    desk.shows("and 119 more").await;
}

#[tokio::test]
async fn a_word_it_does_not_know_and_a_strangers_control_characters_do_not_break_the_page() {
    let mut desk = desk(None, "full").await;
    desk.pulls();
    let title = "Red \u{1b}[31mpaint\u{202e} and\nmore";
    desk.listed(list(json!([
        row("needs", 5, title, json!({ "why": "queued", "who": "CpuID" })),
        row("stacked", 6, "On top", json!({ "why": "rebased" })),
    ])))
    .await;
    let screen = desk.shows("Red [31mpaint and more").await;
    assert!(screen.contains("queued · CpuID"), "{screen}");
    assert!(
        screen.contains("stacked  1") && screen.contains("rebased"),
        "{screen}"
    );
}

#[tokio::test]
async fn opening_one_opens_its_page_and_it_is_seen_here_before_anybody_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk(Some(dir.path()), "full").await;
    desk.pulls();
    desk.listed(everything()).await;
    desk.shows("Decode traps").await;
    desk.code(KeyCode::Enter);
    let screen = desk.screen();
    assert!(!screen.contains("● megaport"), "not loud:\n{screen}");
    assert!(
        screen.contains("Decode traps"),
        "it still needs an answer:\n{screen}"
    );
    desk.click("Moved along");
    desk.click("Moved along");
    let screen = desk.screen();
    assert!(!screen.contains("Changed since you looked"), "{screen}");
    assert_eq!(OPENED.take(), [url(228), url(24)]);
    let seen: Vec<Value> = desk.asked("prs.seen").await;
    let sent: Vec<&Value> = seen.iter().map(|op| &op["args"]).collect();
    assert_eq!(sent, [&json!([url(228)]), &json!([url(24)])]);
    assert!(seen.iter().all(|op| op["node"] == "01JNODE"), "{seen:?}");

    desk.code(KeyCode::Char('r'));
    let asked = desk.listed(everything()).await;
    assert_eq!(asked["mode"], "fresh");
    let screen = desk.shows("as GitHub had it 5m ago ").await;
    assert!(
        !screen.contains("● megaport") && !screen.contains("Moved along"),
        "an answer from before it was marked:\n{screen}"
    );

    desk.code(KeyCode::Char('r'));
    let mut moved = everything();
    moved["prs"][1]["updated"] = json!(1_798_085_401);
    desk.listed(moved).await;
    desk.shows("● megaport/klaxon#228").await;
}

#[tokio::test]
async fn a_row_with_no_https_address_is_never_opened_or_marked() {
    let mut desk = desk(None, "full").await;
    desk.pulls();
    desk.listed(list(json!([row(
        "needs",
        5,
        "Odd",
        json!({ "url": "http://example.com/x" })
    )])))
    .await;
    desk.shows("Odd").await;
    desk.code(KeyCode::Enter);
    let screen = desk.screen();
    assert!(screen.contains("no https address"), "{screen}");
    assert!(OPENED.take().is_empty());
    assert!(desk.asked("prs.seen").await.is_empty());
}

#[tokio::test]
async fn a_read_only_device_opens_rows_and_changes_nothing() {
    let mut desk = desk(None, "readonly").await;
    desk.pulls();
    let mut pulls = everything();
    pulls["notify"] = json!({ "megaport": "list" });
    desk.listed(pulls).await;
    let screen = desk.shows("Decode traps").await;
    assert!(
        !screen.contains("s settings") && !screen.contains("What you have set"),
        "{screen}"
    );
    desk.code(KeyCode::Char('s'));
    assert!(!desk.screen().contains("What it may say"), "{}", desk.screen());
    desk.code(KeyCode::Enter);
    assert_eq!(OPENED.take(), [url(228)]);
    let ops = desk.ops().await;
    assert!(
        !ops.iter()
            .any(|op| op["op"].as_str().unwrap().starts_with("prs.")),
        "{ops:?}"
    );
}

#[tokio::test]
async fn a_repository_or_its_organisation_is_set_from_a_row_and_asked_about_again() {
    // From the repository's own setting, which is none, the last of its four.
    for (downs, name, mode) in [
        (0, "Megaport/klaxon", None),
        (1, "Megaport", Some("named")),
        (2, "Megaport", Some("list")),
        (3, "Megaport", Some("muted")),
    ] {
        let mut desk = desk(None, "full").await;
        desk.pulls();
        let mut pulls = everything();
        pulls["prs"][1]["repo"] = json!("Megaport/klaxon");
        pulls["notify"] = json!({ "megaport": "list" });
        desk.listed(pulls).await;
        desk.shows("Megaport/klaxon is list, as Megaport is").await;
        desk.code(KeyCode::Char('s'));
        assert!(desk.screen().contains("What it may say"), "{}", desk.screen());
        (0..downs).for_each(|_| desk.code(KeyCode::Down));
        desk.code(KeyCode::Enter);
        let set = desk.asked("prs.notify").await;
        assert_eq!(set.len(), 1, "{set:?}");
        assert_eq!(
            (&set[0]["node"], &set[0]["name"]),
            (&json!("01JNODE"), &json!(name))
        );
        assert_eq!(set[0].get("mode").and_then(Value::as_str), mode);
        desk.answer(&set[0], json!({}));
        desk.shows("asking again").await;
        desk.listed(list(json!([]))).await;
        desk.shows("Nothing needs you").await;
    }
}

#[tokio::test]
async fn what_is_muted_can_be_heard_from_again_though_no_row_of_it_is_left() {
    let mut desk = desk(None, "full").await;
    desk.pulls();
    let mut pulls = list(json!([]));
    pulls["notify"] = json!({ "megaport/klaxon": "muted" });
    desk.listed(pulls).await;
    let screen = desk.shows("▸ What you have set  1").await;
    assert!(screen.contains("Nothing needs you"), "{screen}");
    desk.code(KeyCode::Enter);
    desk.code(KeyCode::Down);
    assert!(
        desk.screen().contains("megaport/klaxon · muted"),
        "{}",
        desk.screen()
    );
    desk.code(KeyCode::Enter);
    assert!(
        desk.screen().contains("megaport/klaxon is muted"),
        "{}",
        desk.screen()
    );
    desk.click("as its organisation is");
    let set = desk.asked("prs.notify").await;
    assert_eq!(set[0]["name"], "megaport/klaxon");
    assert_eq!(set[0].get("mode"), None);
    desk.fails(&set[0], "the disk is full");
    desk.shows("megaport/klaxon is as it was · the disk is full")
        .await;
}

#[tokio::test]
async fn logins_that_cannot_see_everything_are_named() {
    let accounts = json!([
        { "host": "github.com", "login": "dbrain", "node": "01JNODE", "blocked": ["megaport", "iflix"] },
        { "host": "ghe.example.com", "login": "db", "node": "01JOTHER", "blocked": [], "trouble": "the token no longer works" },
    ]);
    let blocked = [
        "megaport needs SSO on every machine logged in as dbrain",
        "iflix needs SSO on every machine logged in as dbrain",
        "gh auth refresh",
        "db at ghe.example.com on threnody · the token no longer works",
    ];
    let none = [
        "No machine in this herd has gh logged in",
        "gh auth login",
        "r asks again",
    ];
    for (accounts, said) in [(accounts, &blocked[..]), (json!([]), &none[..])] {
        let mut desk = desk(None, "full").await;
        desk.pulls();
        let mut pulls = list(json!([]));
        pulls["accounts"] = accounts;
        desk.listed(pulls).await;
        for said in said {
            desk.shows(said).await;
        }
    }
}

#[tokio::test]
async fn the_last_answer_is_drawn_while_the_next_is_asked_for_and_a_failure_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = desk(Some(dir.path()), "full").await;
    desk.pulls();
    desk.listed(everything()).await;
    desk.shows("Decode traps").await;
    desk.reopen(dir.path());
    desk.pulls();
    let screen = desk.screen();
    assert!(
        screen.contains("Decode traps") && screen.contains("5m ago · asking again…"),
        "{screen}"
    );
    let asked = desk.asked("prs.list").await;
    desk.fails(&asked[0], "GitHub is having a day");
    let screen = desk.shows("not answered · GitHub is having a day").await;
    assert!(screen.contains("Decode traps"), "what it had stands:\n{screen}");

    let (nodes, panes) = herd();
    desk.conn.hang_up();
    desk.shows("not connected").await;
    assert!(desk.screen().contains("Decode traps"), "{}", desk.screen());
    desk.redial(nodes, panes, &[CAP]).await;
    let mut again = Vec::new();
    for _ in 0..20 {
        desk.absorb();
        desk.screen();
        again.extend(desk.asked("prs.list").await);
        if !again.is_empty() {
            break;
        }
    }
    assert_eq!(again.len(), 1, "asked at once on the new socket");
}

#[tokio::test]
async fn one_an_agent_has_checked_out_is_gone_to_where_it_is() {
    let row = |panes: Value| list(json!([row("needs", 5, "Checked out", json!({ "panes": panes }))]));
    let (here, there, gone) = ("01JNODE/w1:p1", "01JOTHER/w1:p1", "01JGONE/w1:p1");
    let open = async |panes: Value| {
        let (nodes, mut all) = herd();
        let mut other = pane(there, "beta", Some("codex"), "idle");
        other["label"] = json!("harbour");
        all.as_array_mut().unwrap().push(other);
        let mut desk = Desk::able(nodes, all, None, "full", &[CAP]).await;
        desk.pulls();
        desk.listed(row(panes)).await;
        desk.shows("Checked out").await;
        desk
    };
    let mut one = open(json!([there, gone])).await;
    let screen = one.screen();
    assert!(screen.contains("open in harbour on threnody"), "{screen}");
    one.words("g");
    assert_eq!(one.app.focused(), Some(there));
    assert!(!one.screen().contains("Pull requests"), "{}", one.screen());

    let mut two = open(json!([here, there])).await;
    assert!(two.screen().contains("open in 2 sessions"), "{}", two.screen());
    two.words("g");
    assert!(two.screen().contains("Which session"), "{}", two.screen());
    two.words("harb");
    two.code(KeyCode::Enter);
    assert_eq!(two.app.focused(), Some(there));

    let mut none = open(json!([gone])).await;
    assert!(
        !none.screen().contains("open in") && !none.screen().contains("g go"),
        "{}",
        none.screen()
    );
    none.words("g");
    assert!(none.screen().contains("Pull requests"), "{}", none.screen());
}
