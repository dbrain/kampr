//! docs/30 §2 and §4 at this desk: filter terms in the goto box, the line above the sidebar that
//! says what is in force, a machine's own focus, and a pane's tags.

use crate::press::Press as _;
use crate::shell::{Conn, Fake, node, painted, pane, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::{Client, Event, Role};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use kampr_tui::mouse::{Click, Menu};
use serde_json::{Value, json};
use std::sync::Arc;

const WIDE: u16 = 120;
const TALL: u16 = 30;

pub(crate) fn named(id: &str, workspace: &str, label: &str, tags: &[&str]) -> Value {
    let mut entry = pane(id, workspace, None, "unknown");
    entry["node_id"] = json!(id.split('/').next().unwrap());
    entry["label"] = json!(label);
    if !tags.is_empty() {
        entry["tags"] = json!(tags);
    }
    entry
}

fn machine(id: &str, name: &str) -> Value {
    let mut entry = node(id, name, true);
    entry["ops"] = json!(["pane.tags", "history.list"]);
    entry
}

pub(crate) struct Desk {
    pub(crate) app: App,
    pub(crate) conn: Conn,
    events: tokio::sync::broadcast::Receiver<Event>,
    _client: Arc<Client>,
    _fake: Fake,
}

impl Desk {
    pub(crate) async fn open(dir: Option<&std::path::Path>) -> Self {
        let nodes = json!([machine("01JNODE", "comingclean"), machine("01JOTHER", "threnody")]);
        let panes = json!([
            named("01JNODE/w1:p1", "alpha", "builder", &["deploy"]),
            named("01JNODE/w1:p2", "alpha", "notebook", &["scratch"]),
            named("01JOTHER/w2:p3", "beta", "watcher", &[]),
        ]);
        let mut desk = Self::start(nodes, panes, dir).await;
        desk.app.list(kampr_tui::sidebar::Listing::Machines);
        desk
    }

    pub(crate) async fn start(nodes: Value, panes: Value, dir: Option<&std::path::Path>) -> Self {
        Self::able(nodes, panes, dir, "full", &[]).await
    }

    /// One whose device is a `role`, on a node that also promises `able`.
    pub(crate) async fn able(
        nodes: Value,
        panes: Value,
        dir: Option<&std::path::Path>,
        role: &str,
        able: &[&str],
    ) -> Self {
        Self::over(Fake::start().await, nodes, panes, dir, role, able).await
    }

    pub(crate) async fn over(
        mut fake: Fake,
        nodes: Value,
        panes: Value,
        dir: Option<&std::path::Path>,
        role: &str,
        able: &[&str],
    ) -> Self {
        let client = Arc::new(fake.client_waiting(std::time::Duration::from_secs(5)));
        let mut events = client.events();
        let mut conn = fake.accept().await;
        conn.greet_able(nodes, panes, role, able);
        until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
        let mut app = App::new(client.clone(), Options::default(), Images::default());
        if let Some(dir) = dir {
            app.remember_in(dir.to_path_buf());
        }
        app.refocus();
        painted(&mut app, WIDE, TALL);
        conn.heard().await;
        Self {
            app,
            conn,
            events,
            _client: client,
            _fake: fake,
        }
    }

    /// The node goes, and comes back as it was.
    pub(crate) async fn redial(&mut self, nodes: Value, panes: Value, able: &[&str]) {
        self.conn = self._fake.accept().await;
        self.conn.greet_able(nodes, panes, "full", able);
    }

    /// A fresh client on the same herd, reading what `dir` keeps.
    pub(crate) fn reopen(&mut self, dir: &std::path::Path) {
        self.app = App::new(self._client.clone(), Options::default(), Images::default());
        self.app.remember_in(dir.to_path_buf());
        self.app.refocus();
    }

    /// Everything up to the next herd the node sends, taken in.
    pub(crate) async fn heard_herd(&mut self) {
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), self.events.recv())
                .await
                .expect("no herd arrived")
                .expect("the event stream ended");
            self.app.absorb(&event);
            if matches!(event, Event::Herd) {
                return;
            }
        }
    }

    /// Whatever has arrived, taken in.
    pub(crate) fn absorb(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.app.absorb(&event);
        }
    }

    pub(crate) fn hit(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.app.press(KeyEvent::new(code, modifiers));
    }

    pub(crate) fn prefix(&mut self, c: char) {
        self.hit(KeyCode::Char('b'), KeyModifiers::CONTROL);
        self.hit(KeyCode::Char(c), modifier(c));
    }

    pub(crate) fn words(&mut self, words: &str) {
        words
            .chars()
            .for_each(|c| self.hit(KeyCode::Char(c), modifier(c)));
    }

    pub(crate) fn goto(&mut self, query: &str) {
        self.prefix('g');
        self.words(query);
    }

    pub(crate) fn screen(&mut self) -> String {
        painted(&mut self.app, WIDE, TALL)
    }

    /// The sidebar's columns alone, so a name in the pane's title or the strip does not count.
    pub(crate) fn sidebar(&mut self) -> String {
        self.screen()
            .lines()
            .map(|line| {
                line.chars()
                    .take(kampr_tui::sidebar::WIDTH as usize)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) async fn ops(&mut self) -> Vec<Value> {
        self.conn
            .heard()
            .await
            .into_iter()
            .filter(|f| f["t"] == "manage")
            .map(|mut f| {
                f.as_object_mut().expect("an op").remove("rid");
                f.as_object_mut().expect("an op").remove("t");
                f
            })
            .collect()
    }

    pub(crate) fn click(&mut self, text: &str) {
        let screen = self.screen();
        let (row, line) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(text))
            .unwrap_or_else(|| panic!("{text} is not on screen:\n{screen}"));
        let column = line[..line.find(text).expect("on the line")].chars().count();
        let click = self.app.mouse.hit(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: column as u16,
                row: row as u16,
                modifiers: KeyModifiers::NONE,
            },
            &self.app.layout,
            Role::Full,
        );
        self.app.clicked(click);
    }
}

fn modifier(c: char) -> KeyModifiers {
    match c.is_ascii_uppercase() {
        true => KeyModifiers::SHIFT,
        false => KeyModifiers::NONE,
    }
}

#[tokio::test]
async fn a_machine_typed_in_the_goto_box_is_focused_on_until_the_focus_is_cleared() {
    let mut desk = Desk::open(None).await;
    assert!(desk.sidebar().contains("comingclean"), "{}", desk.sidebar());
    assert!(
        !desk.sidebar().contains("clear"),
        "no line while nothing is in force:\n{}",
        desk.sidebar()
    );

    desk.goto("@thr");
    let offered = desk.screen();
    assert!(offered.contains("Focus on thr"), "{offered}");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);

    let focused = desk.sidebar();
    assert!(
        focused.contains("threnody") && focused.contains("watcher"),
        "{focused}"
    );
    assert!(
        !focused.contains("comingclean") && !focused.contains("builder"),
        "{focused}"
    );
    assert!(
        focused.contains("@thr") && focused.contains("clear"),
        "the line says what is in force:\n{focused}"
    );

    desk.prefix('u');
    let cleared = desk.sidebar();
    assert!(
        cleared.contains("comingclean") && !cleared.contains("@thr"),
        "{cleared}"
    );
}

#[tokio::test]
async fn a_focus_ends_from_its_chip_as_well() {
    let mut desk = Desk::open(None).await;
    desk.goto("@thr");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    desk.click("@thr ×");
    let cleared = desk.sidebar();
    assert!(
        cleared.contains("comingclean") && !cleared.contains("@thr"),
        "{cleared}"
    );
}

#[tokio::test]
async fn focus_on_this_machine_is_one_press_from_its_heading() {
    let open_menu: &[&str] = &["", "."];
    for menu in open_menu {
        let mut desk = Desk::open(None).await;
        desk.prefix('w');
        desk.words("2");
        desk.words(menu);
        desk.words("f");
        desk.hit(KeyCode::Esc, KeyModifiers::NONE);
        let focused = desk.sidebar();
        assert!(
            focused.contains("threnody") && !focused.contains("comingclean"),
            "through {menu:?}:\n{focused}"
        );
        assert!(focused.contains("@threnody"), "{focused}");
    }
}

#[tokio::test]
async fn always_hiding_a_tag_outlives_the_launch_and_the_goto_box_still_lists_what_it_hides() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = Desk::open(Some(dir.path())).await;
    desk.goto("-#scratch");
    let offered = desk.screen();
    assert!(offered.contains("Always hide #scratch"), "{offered}");
    assert!(offered.contains("Hide #scratch for now"), "{offered}");
    desk.hit(KeyCode::Down, KeyModifiers::NONE);
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert!(!desk.sidebar().contains("notebook"), "{}", desk.sidebar());

    let file = std::fs::read_to_string(dir.path().join("tui.toml")).expect("tui.toml");
    let kept: toml::Table = file.parse().expect("toml");
    assert_eq!(
        kept.get("filters"),
        Some(&toml::Value::from(vec!["-#scratch"])),
        "{file}"
    );
    drop(desk);

    let mut again = Desk::open(Some(dir.path())).await;
    let sidebar = again.sidebar();
    assert!(!sidebar.contains("notebook"), "{sidebar}");
    assert!(
        sidebar.contains("-#scratch"),
        "a standing filter is said too:\n{sidebar}"
    );
    again.prefix('u');
    assert!(
        !again.sidebar().contains("notebook"),
        "clearing the focus leaves it standing"
    );

    again.goto("note");
    let listed = again.screen();
    assert!(
        listed
            .lines()
            .any(|line| line.contains("notebook") && line.contains("hidden")),
        "the goto box lists what is hidden, and says so:\n{listed}"
    );
    again.hit(KeyCode::Esc, KeyModifiers::NONE);

    again.goto("-#scratch");
    assert!(
        again.screen().contains("Stop always hiding #scratch"),
        "{}",
        again.screen()
    );
    again.hit(KeyCode::Down, KeyModifiers::NONE);
    again.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert!(again.sidebar().contains("notebook"), "{}", again.sidebar());
    let file = std::fs::read_to_string(dir.path().join("tui.toml")).expect("tui.toml");
    assert!(!file.contains("scratch"), "{file}");
}

#[tokio::test]
async fn a_panes_tags_sit_beside_it_and_its_menu_replaces_them() {
    let mut desk = Desk::open(None).await;
    let sidebar = desk.sidebar();
    let row = sidebar
        .lines()
        .find(|line| line.contains("builder"))
        .unwrap_or_else(|| panic!("{sidebar}"));
    assert!(row.contains("#deploy"), "{row}");

    desk.app.clicked(Click::Menu(Menu::Pane("01JNODE/w1:p1".into())));
    assert!(desk.screen().contains("tags"), "{}", desk.screen());
    desk.words("#");
    assert!(
        desk.screen().contains("Tagged #deploy."),
        "the prompt says what it has:\n{}",
        desk.screen()
    );
    desk.words("deploy ci");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        desk.ops().await,
        [json!({ "op": "pane.tags", "at": "01JNODE/w1:p1", "tags": ["deploy", "ci"] })]
    );

    desk.app.clicked(Click::Menu(Menu::Pane("01JNODE/w1:p1".into())));
    desk.words("#");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        desk.ops().await,
        [json!({ "op": "pane.tags", "at": "01JNODE/w1:p1", "tags": [] })],
        "nothing typed takes them all off"
    );
}

#[tokio::test]
async fn a_focus_outlives_the_client_until_it_is_taken_off() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = Desk::open(Some(dir.path())).await;
    let kept = |dir: &std::path::Path| {
        let prefs = kampr_tui::prefs::Prefs::load(dir);
        prefs.focus.into_values().next().unwrap_or_default()
    };
    desk.goto("@threnody #deploy");
    desk.screen();
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(kept(dir.path()), ["@threnody", "#deploy"]);

    desk.reopen(dir.path());
    let line = desk.sidebar();
    assert!(
        line.contains("@threnody ×") && line.contains("#deploy ×"),
        "{line}"
    );

    desk.app.clicked(Click::Unfilter(Some("#deploy".into())));
    assert_eq!(kept(dir.path()), ["@threnody"]);
    desk.reopen(dir.path());
    assert!(!desk.sidebar().contains("notebook"), "still only that machine");

    desk.prefix('u');
    assert!(kept(dir.path()).is_empty());
    desk.reopen(dir.path());
    assert!(desk.sidebar().contains("notebook"));

    let mut elsewhere = Desk::open(Some(dir.path())).await;
    desk.goto("@threnody");
    desk.screen();
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    elsewhere.reopen(dir.path());
    assert!(
        elsewhere.sidebar().contains("notebook"),
        "another herd's focus is its own"
    );
}
