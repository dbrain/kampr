//! The file browser and the diff viewer, driven by keys and presses against a real node in process,
//! over a real git repository.

use crate::press::Press as _;
use crate::shell::{self, Fake, painted, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::{Client, Event, Role, Session, resolve};
use kampr_node::{Config, Node, http};
use kampr_tui::app::{App, Options};
use kampr_tui::convo::Spot;
use kampr_tui::image::{Caps, Images};
use kampr_tui::prefs::Prefs;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

const WIDE: (u16, u16) = (140, 40);
const NARROW: (u16, u16) = (80, 24);

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=Tester"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const BEFORE: &str = "use std::fmt;\n\n/// Says hello.\nfn greet(name: &str) -> String {\n    let count = 1;\n    format!(\"hello {name}\")\n}\n";
const AFTER: &str = "use std::fmt;\n\n/// Says hello.\nfn greet(name: &str) -> String {\n    let count = 2;\n    let loud = true;\n    format!(\"hello {name}\")\n}\n";

/// A real node in process, on throwaway directories, whose git and `gh` see nothing of this machine's.
pub(crate) struct Machine {
    pub node: Arc<Node>,
    pub session: Session,
}

/// Opens one pull request and remembers it, as `gh` answers for the branch of one.
const GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$2" in
  view) cat "$here/pr" 2>/dev/null || exit 1 ;;
  create)
    cat > "$here/body"
    printf '%s\n' "$@" > "$here/args"
    echo '{"number":7,"url":"https://example.test/pull/7","state":"OPEN","isDraft":true}' > "$here/pr"
    echo "https://example.test/pull/7" ;;
esac
"#;

impl Machine {
    pub(crate) async fn start(base: &Path) -> Self {
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(bin.join("gh"), GH).expect("gh");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(bin.join("gh"), mode).expect("a mode");
        let gitconfig = base.join("gitconfig");
        std::fs::write(&gitconfig, "[user]\n\tname = Tester\n\temail = t@example.com\n").expect("a config");
        let path = std::env::var("PATH").expect("a PATH");
        let env = [
            ("HOME", base.display().to_string()),
            ("PATH", format!("{}:{path}", bin.display())),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_CONFIG_GLOBAL", gitconfig.display().to_string()),
        ];
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let at = listener.local_addr().expect("an address");
        let (config_dir, state) = (base.join("config"), base.join("state"));
        let mut config = Config::bootstrap("scripted");
        config.muffit.enabled = Some(false);
        config.git.env = Some(env.map(|(key, value)| (key.to_owned(), value)).into());
        config.server.bind = at.to_string();
        config.server.origin = format!("http://{at}");
        config.config_dir = config_dir.display().to_string();
        config.state_dir = state.display().to_string();
        config.herdr.socket = base.join("no-herdr.sock").display().to_string();
        config.native.root = base.join("native").display().to_string();
        config.herdr.sessions = Some(Vec::new());
        config.update.check = false;
        std::fs::create_dir_all(&state).expect("a state dir");
        config.save(&config_dir).expect("a config");
        let node = Node::start(config, &state).await.expect("a node");
        let router = http::router(node.clone());
        tokio::spawn(async move { http::serve_on(listener, router).await });
        let session = resolve(&config_dir, None, false).await.expect("a herd").session;
        Self { node, session }
    }
}

struct Desk {
    app: App,
    size: (u16, u16),
    root: PathBuf,
    saves: PathBuf,
    config: PathBuf,
    node: Arc<Node>,
    _home: tempfile::TempDir,
}

impl Desk {
    /// The browser on a repository with one of everything, opened from the machine's own menu.
    async fn open(size: (u16, u16)) -> Self {
        Self::on(size, Caps::default()).await
    }

    async fn on(size: (u16, u16), caps: Caps) -> Self {
        let home = tempfile::tempdir().expect("a home");
        let base = home.path().canonicalize().expect("a path");
        let root = base.join("work");
        std::fs::create_dir_all(root.join("src")).expect("src");
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("src/lib.rs"), BEFORE).expect("write");
        std::fs::write(root.join("src/old.rs"), "fn old() {}\n").expect("write");
        std::fs::write(root.join("notes.md"), "# Notes\n\n- one\n").expect("write");
        std::fs::write(root.join(".hidden"), "h\n").expect("write");
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "the first one"]);
        std::fs::write(root.join("src/lib.rs"), AFTER).expect("write");
        git(&root, &["rm", "-q", "src/old.rs"]);
        std::fs::write(root.join("new.txt"), "new\n").expect("write");

        let Machine { node, session } = Machine::start(&base).await;
        let images = Images::with(&session, None, caps, None);
        let client = Arc::new(Client::start(session));
        let mut events = client.events();
        until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
        let saves = base.join("saves");
        std::fs::create_dir_all(&saves).expect("saves");
        let mut app = App::new(client, Options::default(), images);
        app.remember_in(base.join("desk"));
        app.list(kampr_tui::sidebar::Listing::Machines);
        app.save_in(saves.clone());
        app.refocus();
        let mut desk = Self {
            app,
            size,
            root,
            saves,
            config: base.join("desk"),
            node,
            _home: home,
        };
        desk.app
            .press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        desk.keys("w.b");
        desk.shows("esc").await;
        let root = desk.root.display().to_string();
        desk.keys(":");
        desk.keys(&root);
        desk.press(KeyCode::Enter);
        desk.shows("notes.md").await;
        desk
    }

    fn press(&mut self, code: KeyCode) {
        self.app.press(KeyEvent::from(code));
    }

    fn keys(&mut self, keys: &str) {
        for c in keys.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    fn screen(&mut self) -> String {
        painted(&mut self.app, self.size.0, self.size.1)
    }

    async fn until(&mut self, what: &str, wanted: impl Fn(&str) -> bool) -> String {
        for _ in 0..200 {
            let screen = self.screen();
            if wanted(&screen) {
                return screen;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what} never came:\n{}", self.screen());
    }

    async fn shows(&mut self, text: &str) -> String {
        self.until(text, |screen| screen.contains(text)).await
    }

    fn click(&mut self, text: &str) {
        let screen = self.screen();
        let (row, line) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(text))
            .unwrap_or_else(|| panic!("no {text}:\n{screen}"));
        let column = line[..line.find(text).unwrap_or_default()].chars().count();
        click(&mut self.app, column as u16 + 1, row as u16);
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.node.shutdown();
    }
}

fn click(app: &mut App, column: u16, row: u16) {
    let event = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let click = app.mouse.hit(event, &app.layout, Role::Full);
    app.clicked(click);
}

/// Every screen as it is drawn, for somebody to look at: `KAMPR_DUMP=1 cargo nextest run … --no-capture`.
fn dump(name: &str, screen: &str) {
    if std::env::var_os("KAMPR_DUMP").is_some() {
        println!("=== {name}\n{screen}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_filtered_walked_and_left() {
    let mut desk = Desk::open(NARROW).await;
    let screen = desk.screen();
    dump("folder", &screen);
    assert!(
        !screen.contains(".hidden") && screen.contains("2 hidden"),
        "{screen}"
    );
    assert!(screen.contains("main · 3 changed"), "{screen}");
    desk.keys(".");
    desk.shows(".hidden").await;
    desk.keys("/lib");
    let screen = desk.shows("src/lib.rs").await;
    dump("filter", &screen);
    assert!(!screen.contains("notes.md"), "{screen}");
    desk.press(KeyCode::Enter);
    desk.shows("Says hello").await;
    desk.press(KeyCode::Esc);
    desk.press(KeyCode::Esc);
    desk.click("src/");
    desk.shows("lib.rs").await;
    desk.press(KeyCode::Backspace);
    desk.shows("notes.md").await;
    desk.keys("q");
    let screen = desk.screen();
    assert!(!screen.contains("notes.md"), "{screen}");
    let kept = Prefs::load(&desk.config);
    assert!(kept.files.hidden, "the hidden toggle is remembered");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_read_searched_and_copied_here() {
    let mut desk = Desk::open(NARROW).await;
    desk.click("notes.md");
    let screen = desk.shows("rendered").await;
    dump("markdown", &screen);
    assert!(
        screen.contains("Notes") && !screen.contains("# Notes"),
        "{screen}"
    );
    desk.keys("t");
    desk.shows("# Notes").await;
    desk.keys(":src/lib.rs:5");
    desk.press(KeyCode::Enter);
    let screen = desk.shows("  5  ").await;
    dump("file", &screen);
    assert!(screen.contains("let count = 2;"), "{screen}");
    desk.keys("/HELLO");
    desk.press(KeyCode::Enter);
    desk.shows("on 2 lines").await;
    for saved in ["lib.rs", "lib (1).rs"] {
        desk.keys("d");
        let to = desk.saves.join(saved);
        desk.until(saved, |_| {
            std::fs::read_to_string(&to).is_ok_and(|text| text == AFTER)
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_saved_whole_and_a_file_is_sent_to_it() {
    let mut desk = Desk::open(NARROW).await;
    desk.keys("jd");
    let to = desk.saves.join("src.zip");
    desk.until("src.zip", |_| {
        std::fs::read(&to).is_ok_and(|bytes| bytes.starts_with(b"PK"))
    })
    .await;
    let from = desk.saves.join("notes.md");
    std::fs::write(&from, "from here").expect("write");
    desk.app.paste(&from.display().to_string());
    desk.shows("send which file").await;
    desk.press(KeyCode::Enter);
    let screen = desk.shows("notes (1).md").await;
    assert!(screen.contains("notes.md"), "{screen}");
    let kept = std::fs::read_to_string(desk.root.join("notes.md")).expect("still there");
    assert!(kept.starts_with("# Notes"), "what was there is not written over");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archive_lists_what_it_holds_and_what_is_not_text_says_so() {
    let mut desk = Desk::open(NARROW).await;
    desk.keys("jd");
    let archive = desk.saves.join("src.zip");
    desk.until("src.zip", |_| {
        std::fs::metadata(&archive).is_ok_and(|m| m.len() > 0)
    })
    .await;
    desk.shows("saved").await;
    desk.keys(&format!(":{}", archive.display()));
    desk.press(KeyCode::Enter);
    let screen = desk.shows("lib.rs").await;
    dump("archive", &screen);
    assert!(screen.contains("134 B") && screen.contains("archive"), "{screen}");

    std::fs::write(desk.root.join("blob"), [0u8, 1, 2, 255].repeat(300)).expect("write");
    let picture = image::DynamicImage::new_rgb8(4, 4);
    picture.save(desk.root.join("dot.png")).expect("a picture");
    for (name, said) in [
        ("blob", "1.1 KB of something that is not text"),
        ("dot.png", "draws no picture"),
    ] {
        desk.keys(&format!(":{}/{name}", desk.root.display()));
        desk.press(KeyCode::Enter);
        desk.shows(said).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_is_drawn_where_the_terminal_can_and_taken_down_on_the_way_out() {
    let mut desk = Desk::on(NARROW, crate::images::KITTY).await;
    let picture = image::DynamicImage::new_rgb8(40, 40);
    picture.save(desk.root.join("dot.png")).expect("a picture");
    desk.keys(":dot.png");
    desk.press(KeyCode::Enter);
    desk.until("the picture", |s| {
        s.contains("work/dot.png") && !s.contains("reading") && !s.contains("d saves it")
    })
    .await;
    desk.app.wiping();
    desk.press(KeyCode::Esc);
    assert!(
        desk.app.wiping(),
        "the pixels are not in the buffer, so the screen is wiped"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_are_read_side_by_side_or_unified_and_the_choice_is_kept() {
    let mut desk = Desk::open(WIDE).await;
    desk.keys("c");
    let screen = desk.shows("the first one").await;
    dump("repository", &screen);
    for said in [
        "staged · 1",
        "not staged · 1",
        "untracked · 1",
        "src/old.rs",
        "new.txt",
    ] {
        assert!(screen.contains(said), "{said}:\n{screen}");
    }
    desk.keys("a");
    let screen = desk.shows("2 files").await;
    dump("side by side", &screen);
    assert!(screen.contains("side by side"), "{screen}");
    let changed = screen
        .lines()
        .find(|l| l.contains("let count = 1;"))
        .expect("the old line");
    assert!(
        changed.contains("│") && changed.contains("let count = 2;"),
        "{changed}"
    );
    desk.keys("s");
    let screen = desk.shows("unified").await;
    dump("unified", &screen);
    let changed = screen
        .lines()
        .find(|l| l.contains("let count = 1;"))
        .expect("the old line");
    assert!(!changed.contains("let count = 2;"), "{changed}");
    assert_eq!(
        Prefs::load(&desk.config).files.diff,
        kampr_tui::diff::Mode::Unified
    );
    desk.shows("deleted src/old.rs").await;
    desk.keys("a");
    let screen = desk
        .until("staged", |s| s.contains("work  staged") && s.contains("+0 -1"))
        .await;
    assert!(!screen.contains("let count"), "only what is staged:\n{screen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_lists_its_files_and_opens_one() {
    let mut desk = Desk::open(NARROW).await;
    desk.keys("c");
    desk.shows("the first one").await;
    desk.click("the first one");
    let screen = desk.shows("4 files").await;
    dump("commit", &screen);
    assert!(screen.contains("Tester"), "{screen}");
    desk.keys("]]]");
    let screen = desk.screen();
    assert!(screen.contains("src/lib.rs"), "{screen}");
    desk.press(KeyCode::Enter);
    desk.shows("let count = 2;").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_that_is_not_there_says_so() {
    let mut desk = Desk::open(NARROW).await;
    desk.keys(":no/such/thing.rs");
    desk.press(KeyCode::Enter);
    let screen = desk.shows("Nothing below").await;
    dump("missing", &screen);
    desk.press(KeyCode::Esc);
    desk.shows("notes.md").await;
}

const PANE: &str = "01JNODE/w1:p1";

async fn beside_a_pane(role: &str) -> (App, shell::Conn) {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([shell::node("01JNODE", "comingclean", true)]),
        json!([shell::pane(PANE, "herdr", Some("claude"), "working")]),
        role,
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    (shell::app(&client), conn)
}

#[tokio::test]
async fn a_panes_folder_and_its_changes_open_from_the_prefix_and_from_its_menu() {
    for (key, place) in [('f', "/home/dbrain/dev/kampr"), ('d', "changes")] {
        let (mut app, _conn) = beside_a_pane("full").await;
        app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        app.press(KeyEvent::from(KeyCode::Char(key)));
        let screen = painted(&mut app, 120, 30);
        assert!(app.layout.files.is_some(), "{key}:\n{screen}");
        assert!(screen.contains(place), "{key}:\n{screen}");
        app.press(KeyEvent::from(KeyCode::Esc));
        painted(&mut app, 120, 30);
        assert!(app.layout.files.is_none() && !app.layout.panes.is_empty());
    }
    let (mut app, _conn) = beside_a_pane("full").await;
    painted(&mut app, 120, 30);
    app.clicked(kampr_tui::mouse::Click::Menu(kampr_tui::mouse::Menu::Pane(
        PANE.into(),
    )));
    let screen = painted(&mut app, 120, 40);
    assert!(screen.contains("browse the folder it is in"), "{screen}");
    app.press(KeyEvent::from(KeyCode::Char('b')));
    painted(&mut app, 120, 30);
    assert!(app.layout.files.is_some());
}

#[tokio::test]
async fn a_read_only_device_is_told_files_are_not_for_it() {
    let (mut app, _conn) = beside_a_pane("readonly").await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::from(KeyCode::Char('f')));
    let screen = painted(&mut app, 120, 30);
    assert!(app.layout.files.is_none(), "{screen}");
    assert!(screen.contains("read-only"), "{screen}");
}

#[tokio::test]
async fn a_path_a_conversation_names_opens_from_a_press() {
    let (mut app, _conn) = beside_a_pane("full").await;
    app.press(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT));
    let page = json!({
        "pane": PANE, "fresh": true, "cursor": null, "more": false,
        "turns": [{ "id": "t1", "role": "assistant",
                    "blocks": [{ "b": "md", "text": "Fixed in src/app/mod.rs:42 for you." }] }]
    });
    app.absorb(&Event::Convo(serde_json::from_value(page).expect("a page")));
    let screen = painted(&mut app, 120, 30);
    let rect = app
        .layout
        .spots
        .iter()
        .find_map(|(_, spot, rect)| (*spot == Spot::Path("src/app/mod.rs:42".into())).then_some(*rect))
        .unwrap_or_else(|| panic!("{screen}"));
    click(&mut app, rect.x + 2, rect.y);
    painted(&mut app, 120, 30);
    assert!(app.layout.files.is_some());
    app.press(KeyEvent::from(KeyCode::Char('q')));
    painted(&mut app, 120, 30);
    assert!(app.layout.files.is_none(), "the panel has the keys");

    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::from(KeyCode::Char('[')));
    painted(&mut app, 120, 30);
    app.press(KeyEvent::from(KeyCode::Char('G')));
    app.press(KeyEvent::from(KeyCode::Enter));
    let screen = painted(&mut app, 120, 30);
    assert!(app.layout.files.is_some(), "{screen}");
    app.press(KeyEvent::from(KeyCode::Char('q')));
    painted(&mut app, 120, 30);
    assert!(
        app.layout.files.is_none(),
        "read from the keyboard, it has the keys too"
    );
}
