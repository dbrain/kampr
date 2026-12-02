//! The fleet board's own ops: stop and forget a run, and the book of commands the node remembers.

use crate::press::Press as _;
use crate::shell::{Conn, Fake, app, node, painted, pane, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Client, Event};
use kampr_tui::app::App;
use kampr_tui::mouse::Click;
use serde_json::{Value, json};
use std::sync::Arc;

fn run(id: &str, state: &str) -> Value {
    let mut run = pane(id, "fleet", None, "unknown");
    run["fleet"] = json!({
        "cohort": "01JCOHORT", "command": "cargo test", "state": state, "started_unix": 1
    });
    run
}

fn book() -> Value {
    json!({ "t": "fleet.book",
        "recent": [{ "id": "01JRECENT", "args": ["uptime"], "at": 1 }],
        "saved": [{ "id": "01JSAVED", "args": ["kampr", "update"], "cwd": "/srv", "label": "update everything", "at": 1 }] })
}

struct Board {
    app: App,
    conn: Conn,
    client: Arc<Client>,
    _fake: Fake,
}

impl Board {
    async fn open(panes: Value, book: Value, role: &str) -> Self {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        conn.greet(
            json!([
                node("01JNODE", "comingclean", true),
                node("01JOTHER", "threnody", true)
            ]),
            panes,
            role,
        );
        conn.send(book);
        until(&mut events, |e| matches!(e, Event::Book).then_some(())).await;
        let mut app = app(&client);
        app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        app.press(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
        painted(&mut app, 120, 30);
        conn.heard().await;
        Self {
            app,
            conn,
            client,
            _fake: fake,
        }
    }

    fn at(&mut self, row: usize) {
        self.hit(KeyCode::Home);
        for _ in 0..row {
            self.hit(KeyCode::Down);
        }
    }

    fn hit(&mut self, code: KeyCode) {
        self.app.press(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn words(&mut self, words: &str) {
        words.chars().for_each(|c| self.hit(KeyCode::Char(c)));
    }

    fn screen(&mut self) -> String {
        painted(&mut self.app, 120, 30)
    }

    async fn ops(&mut self) -> Vec<Value> {
        self.conn
            .heard()
            .await
            .into_iter()
            .filter(|f| f["t"] == "manage")
            .map(|mut f| {
                let op = f.as_object_mut().expect("an op");
                op.remove("rid");
                op.remove("t");
                op.remove("cohort");
                f
            })
            .collect()
    }
}

fn runs() -> Value {
    json!([
        run("01JNODE/fleet:1", "running"),
        run("01JOTHER/fleet:2", "exited")
    ])
}

#[tokio::test]
async fn a_live_run_is_stopped_after_asking_and_a_finished_one_forgotten() {
    let mut b = Board::open(runs(), book(), "full").await;
    assert!(
        b.screen().contains("comingclean        running"),
        "{}",
        b.screen()
    );
    b.at(0);
    b.hit(KeyCode::Char('x'));
    let screen = b.screen();
    assert!(screen.contains("Stop it on comingclean?"), "{screen}");
    assert!(b.ops().await.is_empty(), "nothing before the yes");
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.stop", "at": "01JNODE/fleet:1" })]
    );

    b.at(1);
    b.hit(KeyCode::Char('x'));
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.forget", "at": "01JOTHER/fleet:2" })]
    );
}

#[tokio::test]
async fn a_remembered_command_runs_on_every_node_by_key_or_click_once_confirmed() {
    for click in [false, true] {
        let mut b = Board::open(runs(), book(), "full").await;
        let screen = b.screen();
        assert!(
            screen
                .lines()
                .any(|l| l.contains("update everything") && l.contains("kampr update")),
            "{screen}"
        );
        match click {
            false => {
                b.at(2);
                b.hit(KeyCode::Enter);
            }
            true => {
                let (id, rect) = b.app.layout.kept[0].clone();
                assert_eq!(id, "01JSAVED");
                let event = crossterm::event::MouseEvent {
                    kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                    column: rect.x + 4,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                };
                let role = b.client.state().role;
                let click = b.app.mouse.hit(event, &b.app.layout, role);
                assert_eq!(click, Click::Kept(id));
                b.app.clicked(click);
            }
        }
        let screen = b.screen();
        assert!(screen.contains("Run it on all 2 nodes?"), "{screen}");
        assert!(b.ops().await.is_empty());
        b.hit(KeyCode::Enter);
        let op =
            |node: &str| json!({ "op": "fleet.run", "node": node, "command": "kampr update", "cwd": "/srv" });
        let mut ops = b.ops().await;
        ops.sort_by_key(|o| o["node"].to_string());
        assert_eq!(ops, [op("01JNODE"), op("01JOTHER")]);
    }
}

#[tokio::test]
async fn a_command_is_kept_by_entry_where_the_book_has_it_and_forgotten() {
    let mut b = Board::open(runs(), book(), "full").await;
    b.at(3);
    b.hit(KeyCode::Char('s'));
    b.words("load");
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.save", "entry": "01JRECENT", "label": "load" })]
    );
    b.at(0);
    b.hit(KeyCode::Char('s'));
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.save", "args": ["cargo test"] })]
    );
    b.at(2);
    b.hit(KeyCode::Char('x'));
    assert!(b.screen().contains("Forget this command?"));
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.drop", "entry": "01JSAVED" })]
    );

    let held = json!({ "t": "fleet.book", "recent": [{ "id": "01JHELD", "args": ["cargo test"], "at": 1 }], "saved": [] });
    let mut b = Board::open(runs(), held, "full").await;
    b.at(0);
    b.hit(KeyCode::Char('s'));
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.save", "entry": "01JHELD" })],
        "a run whose command the book has is kept by that entry"
    );
}

#[tokio::test]
async fn keeping_a_command_that_looks_secret_says_what_it_saw() {
    let mut secret = run("01JNODE/fleet:1", "running");
    secret["fleet"]["command"] = json!("TOKEN=abc ./deploy");
    let mut b = Board::open(json!([secret]), json!({ "t": "fleet.book" }), "full").await;
    b.at(0);
    b.hit(KeyCode::Char('s'));
    let screen = b.screen();
    assert!(
        screen.contains("looks like it carries a secret (TOKEN)"),
        "{screen}"
    );
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.ops().await,
        [json!({ "op": "fleet.save", "args": ["TOKEN=abc ./deploy"] })]
    );
}

#[tokio::test]
async fn a_read_only_device_is_offered_none_of_it() {
    let mut b = Board::open(runs(), book(), "readonly").await;
    assert!(!b.screen().contains("x stop"));
    for row in 0..4 {
        for key in ['x', 's', 'n'] {
            b.at(row);
            b.hit(KeyCode::Char(key));
            assert!(!b.app.manage.active(), "{key} on row {row}");
        }
    }
    b.app.clicked(Click::Kept("01JSAVED".into()));
    assert!(!b.app.manage.active());
    assert!(b.ops().await.is_empty());
}

#[tokio::test]
async fn the_book_is_there_with_no_runs_and_n_starts_one() {
    let mut b = Board::open(json!([]), book(), "full").await;
    let screen = b.screen();
    assert!(
        screen.contains("no fleet runs") && screen.contains("uptime"),
        "{screen}"
    );
    b.hit(KeyCode::Char('n'));
    b.words("df -h");
    b.hit(KeyCode::Enter);
    let ops = b.ops().await;
    assert_eq!(ops.len(), 2, "{ops:?}");
    assert!(ops.iter().all(|o| o["command"] == "df -h"));
}
