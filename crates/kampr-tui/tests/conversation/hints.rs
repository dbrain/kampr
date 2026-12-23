//! A hint says the keys an action is on, and none where it is on none, whatever `[keys]` did.

use super::headless::{answered, node};
use super::*;
use kampr_tui::keys::Keymap;
use kampr_tui::prefs::Prefs;
use std::collections::BTreeSet;

const NODE: &str = "01JNODE";
const DIRECT: [(&str, &str); 3] = [
    ("prefix", "ctrl+alt+f1"),
    ("direct-go-to", "ctrl+alt+f2"),
    ("direct-toggle-view", "ctrl+alt+f3"),
];
const HELD: [&str; 4] = ["ctrl+alt+", "ctrl+alt+shift+", "alt+shift+", "ctrl+shift+"];
const NAVIGATOR: [&str; 19] = [
    "leave",
    "open",
    "move-up",
    "move-down",
    "move-left",
    "move-right",
    "machine-up",
    "machine-down",
    "toggle-order",
    "pin-pane",
    "container-shell",
    "container-restart",
    "container-power",
    "container-adopt",
    "previous-list",
    "next-list",
    "host-menu",
    "new-session",
    "focus-machine",
];

fn names() -> BTreeSet<String> {
    let map = Keymap::default();
    let digits = (1..=9).flat_map(|n| [format!("switch-tab-{n}"), format!("switch-machine-{n}")]);
    map.commands()
        .map(|(_, name, _)| name.to_string())
        .chain(NAVIGATOR.iter().map(|name| name.to_string()))
        .chain(["commands".to_string(), "make-on-host".to_string()])
        .chain(digits)
        .collect()
}

fn chords() -> Vec<(String, String)> {
    let letters = HELD
        .iter()
        .flat_map(|held| ('a'..='z').map(move |c| format!("{held}{c}")))
        .chain(('0'..='9').map(|c| format!("ctrl+alt+{c}")))
        .collect::<Vec<_>>();
    let names = names();
    assert!(
        names.len() <= letters.len(),
        "a chord for each of {}",
        names.len()
    );
    let moved = names.into_iter().zip(letters);
    let direct = DIRECT
        .iter()
        .map(|(name, chord)| (name.to_string(), chord.to_string()));
    moved.chain(direct).collect()
}

fn chord(name: &str) -> String {
    chords()
        .into_iter()
        .find(|(named, _)| named == name)
        .unwrap_or_else(|| panic!("no chord for {name}"))
        .1
}

fn everything_moved() -> String {
    let rows: Vec<String> = chords()
        .iter()
        .map(|(name, chord)| format!("{name} = \"{chord}\""))
        .collect();
    format!("[keys]\n{}\n", rows.join("\n"))
}

fn press(app: &mut App, chord: &str) {
    let (held, key) = chord.rsplit_once('+').expect("a chord with something held");
    let held = held.split('+').fold(KeyModifiers::NONE, |all, one| {
        all | match one {
            "ctrl" => KeyModifiers::CONTROL,
            "alt" => KeyModifiers::ALT,
            _ => KeyModifiers::SHIFT,
        }
    });
    let code = match key.strip_prefix('f').and_then(|n| n.parse().ok()) {
        Some(n) => KeyCode::F(n),
        None => KeyCode::Char(key.chars().next().expect("a key")),
    };
    app.key(KeyEvent::new(code, held));
}

fn after_prefix(app: &mut App, name: &str) {
    press(app, &chord("prefix"));
    press(app, &chord(name));
}

/// Every default key a screen still names.
fn defaults(screen: &str) -> Vec<String> {
    let words: Vec<&str> = screen.split_whitespace().collect();
    let named = words
        .iter()
        .filter(|word| ["alt+v", "alt+g", "^b", "ctrl+b"].contains(word))
        .map(|word| word.to_string());
    let after = words
        .windows(2)
        .filter(|pair| {
            pair[0] == "prefix" && !pair[1].contains('+') && !["is", "while", "·"].contains(&pair[1])
        })
        .map(|pair| pair.join(" "));
    named.chain(after).collect()
}

#[track_caller]
fn says(app: &mut App, want: &str) -> String {
    let screen = painted(app, 220, 40);
    assert!(screen.contains(want), "{want}:\n{screen}");
    assert_eq!(defaults(&screen), Vec::<String>::new(), "{screen}");
    screen
}

struct Desk {
    app: App,
    conn: Conn,
    events: tokio::sync::broadcast::Receiver<Event>,
    _kept: (Fake, Arc<Client>, tempfile::TempDir),
}

async fn desk(config: &str, nodes: Value, panes: Value) -> Desk {
    let dir = tempfile::tempdir().expect("a config dir");
    std::fs::write(Prefs::path(dir.path()), config).expect("a tui.toml");
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.send(json!({
        "t": "hello", "protocol": 1, "node_id": NODE, "node_name": "comingclean", "build": "0.1.29", "role": "full",
        "caps": { "push": false, "scrollback": true, "conversation": true, "manage": true }
    }));
    conn.send(json!({ "t": "herd", "nodes": nodes, "panes": panes }));
    conn.send(json!({ "t": "prefs", "panes": {} }));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.remember_in(dir.path().to_path_buf());
    app.refocus();
    app.absorb(&Event::Herd);
    Desk {
        app,
        conn,
        events,
        _kept: (fake, client, dir),
    }
}

async fn agent(config: &str) -> Desk {
    let node = node(json!({ "native": true, "resume": true }));
    desk(
        config,
        json!([node]),
        json!([entry(PANE, Some("claude"), "blocked", true)]),
    )
    .await
}

impl Desk {
    async fn linked(&mut self) {
        self.conn.send(json!({
            "t": "grid.reset", "pane": PANE, "cols": 30, "rows": 2,
            "rows_data": [{ "row": 0, "runs": [{ "s": 0, "x": "see https://herdr.dev/docs" }] }],
            "cursor": { "col": 0, "row": 0, "visible": false }, "links": []
        }));
        pump(&mut self.app, &mut self.events, |e| {
            matches!(e, Event::Grid { .. })
        })
        .await;
        painted(&mut self.app, 220, 40);
        let grid = self.app.layout.panes[0].placement.expect("a live grid").grid;
        let at = down(grid.x + 10, grid.y);
        let click = self.app.mouse.hit(at, &self.app.layout, Role::Full);
        self.app.clicked(click);
        let up = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            ..at
        };
        let _ = self.app.mouse.hit(up, &self.app.layout, Role::Full);
        painted(&mut self.app, 220, 40);
    }

    async fn resumable(&mut self) {
        let asked = self.conn.sent("manage").await;
        assert_eq!(asked["op"], json!("native.resumable"));
        let ack = json!({ "t": "managed", "rid": asked["rid"], "op": "native.resumable", "ok": true,
                          "resumable": [{ "id": "r1", "argv": ["htop"], "cwd": "/srv" }] });
        answered(&self.conn, &mut self.app, ack).await;
    }

    async fn stuck(&mut self) {
        self.app.clicked(Click::Swap);
        let trouble = json!({ "kind": "auth", "text": "signed out", "status": "stopped", "fix": "login" });
        let frames = vec![
            json!({ "t": "convo.trouble", "pane": PANE, "trouble": trouble }),
            json!({ "t": "pending", "pane": PANE, "question": "Sign in to Linear", "source": "hook",
                    "id": "q2", "options": [] }),
        ];
        super::declared::told(&self.conn, &mut self.app, &mut self.events, frames).await;
    }
}

#[tokio::test]
async fn with_every_key_moved_nothing_drawn_names_a_default() {
    let config = everything_moved();
    let map = Keymap::configured(config.parse::<toml::Table>().expect("a table").get("keys"));
    assert_eq!(map.problems, Vec::<String>::new());

    let mut at = agent(&config).await;
    at.resumable().await;
    says(
        &mut at.app,
        &format!("conversation {} ", chord("direct-toggle-view")),
    );
    after_prefix(&mut at.app, "open-launched");
    says(
        &mut at.app,
        &format!("{} for the conversation first", chord("direct-toggle-view")),
    );
    at.linked().await;
    says(
        &mut at.app,
        &format!("docs · prefix {} opens it", chord("open-link")),
    );
    at.stuck().await;
    says(
        &mut at.app,
        &format!("log in at the terminal · {}", chord("direct-toggle-view")),
    );
    says(
        &mut at.app,
        &format!("answer at the terminal · {}", chord("direct-toggle-view")),
    );

    at.app.clicked(Click::OpenHerd);
    says(
        &mut at.app,
        &format!(
            "resume after reboot · 1 · prefix {} then {} on the host",
            chord("navigate-mode"),
            chord("host-menu")
        ),
    );
    press(&mut at.app, &chord("prefix"));
    says(&mut at.app, &format!("{} help", chord("help")));
    press(&mut at.app, &chord("help"));
    let mut help = String::new();
    for _ in 0..10 {
        help.push_str(&says(&mut at.app, "the prefix is ctrl+alt+f1"));
        at.app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    }
    assert!(
        help.contains("kampr doctor"),
        "the whole of the help was read:\n{help}"
    );

    let mut empty = desk(&config, json!([]), json!([])).await;
    after_prefix(&mut empty.app, "navigate-mode");
    for (press_one, said) in [
        ("next-list", vec!["previous-list", "next-list"]),
        ("host-menu", vec!["host-menu"]),
        ("new-session", vec!["new-session", "make-on-host"]),
        ("machine-up", vec!["machine-up", "machine-down"]),
        (
            "container-shell",
            vec![
                "container-shell",
                "container-restart",
                "container-power",
                "container-adopt",
            ],
        ),
    ] {
        press(&mut empty.app, &chord(press_one));
        for name in said {
            let screen = painted(&mut empty.app, 220, 40);
            let strip = screen.lines().next().expect("a strip");
            assert!(strip.contains(&chord(name)), "{name}: {strip}");
        }
    }
}

#[tokio::test]
async fn with_an_action_on_no_key_its_hint_names_none() {
    let mut at = agent(
        "[keys]\ndirect-toggle-view = []\ntoggle-view = []\nopen-link = []\nhost-menu = []\nopen-launched = \"f9\"\n",
    )
    .await;
    at.resumable().await;
    says(&mut at.app, "▤ conversation  ");
    at.app
        .key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    at.app.key(KeyEvent::new(KeyCode::F(9), KeyModifiers::NONE));
    says(&mut at.app, "open the conversation first");
    at.linked().await;
    let linked = says(&mut at.app, "link https://herdr.dev/docs");
    assert!(!linked.contains("opens it"), "{linked}");
    at.stuck().await;
    let stuck = says(&mut at.app, "log in at the terminal ");
    assert!(stuck.contains("answer at the terminal "), "{stuck}");
    assert!(
        !stuck.contains("at the terminal ·") && !stuck.contains("unbound"),
        "{stuck}"
    );
    at.app.clicked(Click::OpenHerd);
    let herd = says(&mut at.app, "resume after reboot · 1");
    assert!(
        !herd.contains("on the host") && !herd.contains("unbound"),
        "{herd}"
    );
}

#[tokio::test]
async fn a_view_swap_on_its_prefix_key_alone_is_said_as_that() {
    let mut at = agent("[keys]\ndirect-toggle-view = []\ntoggle-view = \"f7\"\n").await;
    let screen = painted(&mut at.app, 220, 40);
    assert!(screen.contains("conversation prefix f7 "), "{screen}");
}
