//! `[keys]` in `tui.toml`, and the box that runs a command by name.

use crate::press::Press as _;
use crate::shell::{Fake, node, painted, pane, until};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::{Client, Event};
use kampr_tui::app::{App, Options};
use kampr_tui::image::Images;
use kampr_tui::input::{Outcome, Router};
use kampr_tui::keymap::{Action, Dir, Mode};
use kampr_tui::keys::{Chord, Keymap, action_name};
use kampr_tui::prefs::Prefs;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;

const PANE: &str = "01JNODE/w1:p1";

fn keys(text: &str) -> Keymap {
    Keymap::configured(Some(&toml::Value::Table(text.parse().expect("a table"))))
}

fn key(code: KeyCode, held: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, held)
}

fn ch(c: char) -> KeyEvent {
    key(KeyCode::Char(c), KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    key(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn after_prefix(map: &Keymap, pressed: KeyEvent) -> Outcome {
    let mut router = Router::with(map.clone());
    router.key(ctrl('b'));
    router.key(pressed)
}

fn navigating(map: &Keymap, pressed: KeyEvent) -> Outcome {
    let mut router = Router::with(map.clone());
    router.enter(Mode::Navigate);
    router.key(pressed)
}

#[test]
fn a_chord_is_read_however_it_is_written_and_said_one_way() {
    for (text, said) in [
        ("x", "x"),
        ("N", "shift+n"),
        ("shift+n", "shift+n"),
        ("Ctrl+A", "ctrl+a"),
        ("ctrl+a", "ctrl+a"),
        ("alt+ctrl+k", "ctrl+alt+k"),
        ("?", "?"),
        ("minus", "-"),
        ("+", "+"),
        ("ctrl++", "ctrl++"),
        ("space", "space"),
        ("shift+tab", "shift+tab"),
        ("F5", "f5"),
        ("PageUp", "pgup"),
        ("pgdn", "pgdn"),
    ] {
        assert_eq!(
            Chord::parse(text).map(Chord::label).as_deref(),
            Some(said),
            "{text}"
        );
    }
    for text in ["", "hyper+x", "ctrl+", "ctrl+ctrl+x", "nokey", "f13", "x+ctrl"] {
        assert_eq!(Chord::parse(text), None, "{text}");
    }
    for (pressed, said) in [
        (key(KeyCode::Char('N'), KeyModifiers::NONE), "shift+n"),
        (key(KeyCode::Char('N'), KeyModifiers::SHIFT), "shift+n"),
        (key(KeyCode::Char('n'), KeyModifiers::SHIFT), "shift+n"),
        (key(KeyCode::Char('?'), KeyModifiers::SHIFT), "?"),
        (key(KeyCode::BackTab, KeyModifiers::SHIFT), "shift+tab"),
        (key(KeyCode::BackTab, KeyModifiers::NONE), "shift+tab"),
    ] {
        assert_eq!(Chord::of(pressed).label(), said, "{pressed:?}");
    }
}

#[test]
fn every_command_has_a_name_of_its_own_and_every_name_is_taken_in_keys() {
    let map = Keymap::default();
    assert!(map.problems.is_empty());
    let names: Vec<String> = map.commands().map(|(_, name, _)| name.to_string()).collect();
    assert_eq!(
        names.len(),
        names.iter().collect::<HashSet<_>>().len(),
        "{names:?}"
    );
    for name in &names {
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{name}"
        );
        assert_eq!(
            keys(&format!("{name} = \"f9\"")).problems,
            Vec::<String>::new(),
            "{name}"
        );
    }
    assert_eq!(action_name(Action::FocusPane(Dir::Left)), "focus-left");
}

#[test]
fn an_action_moves_to_the_chords_it_was_given_and_off_the_ones_it_had() {
    let map = keys("close-pane = [\"ctrl+x\", \"prefix+F4\"]\ndetach = \"shift+q\"");
    assert_eq!(map.problems, Vec::<String>::new());
    for pressed in [ctrl('x'), key(KeyCode::F(4), KeyModifiers::NONE)] {
        assert_eq!(after_prefix(&map, pressed), Outcome::Do(Action::ClosePane));
    }
    assert_eq!(after_prefix(&map, ch('x')), Outcome::ToPane("x".into()));
    assert_eq!(after_prefix(&map, ch('Q')), Outcome::Do(Action::Detach));
    assert_eq!(
        after_prefix(&map, ch('c')),
        Outcome::Do(Action::NewTab),
        "the rest is herdr's table"
    );
}

#[test]
fn an_empty_chord_or_list_leaves_an_action_on_no_key() {
    for text in ["close-pane = \"\"", "close-pane = []"] {
        let map = keys(text);
        assert_eq!(map.problems, Vec::<String>::new());
        assert_eq!(after_prefix(&map, ch('x')), Outcome::ToPane("x".into()), "{text}");
        assert_eq!(map.keys("close-pane"), None);
    }
}

#[test]
fn two_actions_may_swap_their_keys() {
    let map = keys("close-pane = \"q\"\ndetach = \"x\"");
    assert_eq!(map.problems, Vec::<String>::new());
    assert_eq!(after_prefix(&map, ch('q')), Outcome::Do(Action::ClosePane));
    assert_eq!(after_prefix(&map, ch('x')), Outcome::Do(Action::Detach));
}

#[test]
fn the_navigator_has_its_own_keys_and_esc_always_leaves_it() {
    let map = keys("toggle-order = \"z\"\nmove-up = \"w\"\nleave = []");
    assert_eq!(map.problems, Vec::<String>::new());
    assert_eq!(navigating(&map, ch('z')), Outcome::Do(Action::ToggleOrder));
    assert_eq!(navigating(&map, ch('o')), Outcome::Nothing);
    assert_eq!(navigating(&map, ch('w')), Outcome::Do(Action::Move(Dir::Up)));
    assert_eq!(navigating(&map, ch('k')), Outcome::Nothing);
    assert_eq!(navigating(&map, ch('q')), Outcome::Nothing);
    assert_eq!(
        navigating(&map, key(KeyCode::Esc, KeyModifiers::NONE)),
        Outcome::Redrew
    );
}

#[test]
fn the_prefix_and_the_keys_with_no_prefix_move_too() {
    let map = keys("prefix = \"ctrl+a\"\ndirect-go-to = \"ctrl+k\"\ndirect-toggle-view = \"\"");
    assert_eq!(map.problems, Vec::<String>::new());
    assert_eq!(map.prefix, Chord::of(ctrl('a')));
    assert_eq!(map.goto, Some(Chord::of(ctrl('k'))));
    assert_eq!(map.swap, None);
}

#[test]
fn what_cannot_be_done_is_said_and_ignored() {
    let table = [
        ("close-pan = \"x\"", "close-pan is not an action"),
        ("word-next = \"x\"", "word-next is not an action"),
        ("close-pane = \"hyper+x\"", "\"hyper+x\" is not a chord"),
        ("close-pane = 7", "close-pane wants a chord or a list of them"),
        (
            "close-pane = [\"f9\", 7]",
            "close-pane wants a chord or a list of them",
        ),
        ("close-pane = \"q\"", "close-pane: q is already detach"),
        (
            "close-pane = \"ctrl+b\"",
            "close-pane: ctrl+b is already the prefix",
        ),
        ("close-pane = \"esc\"", "esc always leaves"),
        ("prefix = \"\"", "prefix cannot be unbound"),
        ("prefix = \"a\"", "a is typing"),
        ("prefix = \"alt+g\"", "alt+g is already direct-go-to"),
    ];
    for (text, want) in table {
        let map = keys(text);
        assert_eq!(map.problems.len(), 1, "{text}: {:?}", map.problems);
        assert!(map.problems[0].contains(want), "{text}: {:?}", map.problems);
        assert_eq!(
            after_prefix(&map, ch('x')),
            Outcome::Do(Action::ClosePane),
            "{text}: the default came back"
        );
        assert_eq!(after_prefix(&map, ch('q')), Outcome::Do(Action::Detach), "{text}");
    }
    let not_a_table = Keymap::configured(Some(&toml::Value::String("ctrl+a".into())));
    assert_eq!(not_a_table.problems.len(), 1);
    assert_eq!(
        after_prefix(&not_a_table, ch('x')),
        Outcome::Do(Action::ClosePane)
    );

    let both = keys("close-pane = \"f9\"\ndetach = \"f9\"");
    assert_eq!(
        both.problems,
        vec!["detach: f9 is already close-pane".to_string()]
    );
    assert_eq!(
        after_prefix(&both, key(KeyCode::F(9), KeyModifiers::NONE)),
        Outcome::Do(Action::ClosePane)
    );
    assert_eq!(after_prefix(&both, ch('q')), Outcome::Do(Action::Detach));
}

#[test]
fn saving_what_this_desk_remembers_leaves_the_keys_as_they_were_written() {
    let dir = tempfile::tempdir().expect("a config dir");
    let path = Prefs::path(dir.path());
    let mine = "# mine\n[keys]\n# by the thumb\nclose-pane = [\"f9\"] # not x\n";
    let later = "[later]\nkampr = \"newer\"\n";
    std::fs::write(
        &path,
        format!("order = \"priority\"\nsidebar = 31\n\n{mine}\n{later}"),
    )
    .expect("written");
    let mut prefs = Prefs::load(dir.path());
    prefs.viewed("http://hub", PANE);
    prefs.sidebar = None;
    prefs.save(dir.path()).expect("saved");
    let kept = std::fs::read_to_string(&path).expect("read back");
    assert!(kept.contains(mine) && kept.contains(later), "{kept}");
    assert!(!kept.contains("sidebar = 31"), "{kept}");
    let again = Prefs::load(dir.path());
    assert_eq!(again.recent("http://hub"), [PANE.to_string()]);
    assert_eq!(again.keys, prefs.keys);

    let broken = "[keys\nclose-pane = \"f9\"\n";
    std::fs::write(&path, broken).expect("written");
    prefs.sidebar = Some(40);
    assert!(prefs.save(dir.path()).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        broken,
        "a typo cost the whole file"
    );
}

pub(crate) async fn launched(config: &str) -> (App, Arc<Client>, crate::shell::Conn, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a config dir");
    std::fs::write(Prefs::path(dir.path()), config).expect("a tui.toml");
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(
        json!([node("01JNODE", "comingclean", true)]),
        json!([pane(PANE, "herdr", None, "idle")]),
        "full",
    );
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), Images::default());
    app.remember_in(dir.path().to_path_buf());
    app.refocus();
    (app, client, conn, dir)
}

fn type_in(app: &mut App, text: &str) {
    for c in text.chars() {
        app.press(ch(c));
    }
}

#[tokio::test]
async fn the_help_and_the_footers_say_the_keys_as_they_are_now() {
    let (mut app, _client, _conn, _dir) = launched(
        "[keys]\nprefix = \"ctrl+a\"\nclose-pane = \"shift+k\"\ndetach = []\nnew-session = \"t\"\nnavigate-mode = \"f2\"\ngo-to = \"shift+s\"\n",
    )
    .await;
    app.press(ctrl('a'));
    let footer = painted(&mut app, 180, 30);
    assert!(
        footer.contains(
            "PREFIX  esc cancel · ? help · ctrl+a send prefix · shift+s go to · : commands · f2 sidebar"
        ),
        "{footer}"
    );
    app.press(ch('?'));
    let help = painted(&mut app, 110, 120);
    for want in [
        "the prefix is ctrl+a · ctrl+a ctrl+a",
        "alt+g, or prefix shift+s",
        "prefix shift+k",
        "prefix f2",
        "in the sidebar: t / N",
        "prefix h/j/k/l",
        "prefix , / shift+t",
        "prefix 1-9",
    ] {
        assert!(help.contains(want), "{want}:\n{help}");
    }
    assert!(help.contains("unbound                     detach"), "{help}");
    assert!(!help.contains("prefix q"), "{help}");
    assert!(help.contains("w/b/e { } 0 ^ $ move"), "{help}");
    assert!(
        !help.replace("{ }", "").contains('{'),
        "a key nothing filled in:\n{help}"
    );
    app.press(key(KeyCode::Esc, KeyModifiers::NONE));
    app.press(ctrl('a'));
    app.press(key(KeyCode::F(2), KeyModifiers::NONE));
    let navigating = painted(&mut app, 200, 30);
    assert!(
        navigating.contains("1-9 machine · K/J move machine · t new there"),
        "{navigating}"
    );
}

#[tokio::test]
async fn a_launch_says_what_keys_asked_for_that_could_not_be_done() {
    let (mut app, _client, _conn, _dir) = launched("[keys]\nclose-pan = \"f9\"\ndetach = \"x\"\n").await;
    let screen = painted(&mut app, 160, 30);
    assert!(
        screen.contains("tui.toml [keys] · close-pan is not an action · 1 more in the help"),
        "{screen}"
    );
    app.press(ctrl('b'));
    app.press(ch('?'));
    let help = painted(&mut app, 110, 140);
    assert!(help.contains("detach: x is already close-pane"), "{help}");
}

#[tokio::test]
async fn a_command_is_found_by_name_and_run() {
    let (mut app, _client, _conn, _dir) = launched("[keys]\nclose-pane = \"f9\"\n").await;
    app.press(ctrl('b'));
    app.press(ch(':'));
    let listed = painted(&mut app, 120, 30);
    assert!(listed.contains(" run "), "{listed}");
    type_in(&mut app, "closepane");
    let found = painted(&mut app, 120, 30);
    assert!(
        found.contains("close pane") && found.contains("prefix f9"),
        "{found}"
    );
    app.press(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.manage.active(), "it asks, as its key does");
    app.press(key(KeyCode::Esc, KeyModifiers::NONE));

    app.press(key(KeyCode::Char('g'), KeyModifiers::ALT));
    type_in(&mut app, ">copy mode");
    app.press(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.router.mode(), Mode::Copy);
    app.press(key(KeyCode::Esc, KeyModifiers::NONE));
    app.press(key(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.router.mode(), Mode::Pane);

    app.press(key(KeyCode::Char('g'), KeyModifiers::ALT));
    type_in(&mut app, "> navigate");
    app.press(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.router.mode(), Mode::Navigate);
}
