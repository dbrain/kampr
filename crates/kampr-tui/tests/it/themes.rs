//! The colours kampr draws itself in: tried on from the picker, kept in `tui.toml`.

use crate::filters::Desk;
use crate::press::Press as _;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use kampr_client::Role;
use kampr_tui::app::App;
use kampr_tui::prefs::Prefs;
use kampr_tui::theme::{PHOSPHOR, TERMINAL, THEMES, theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

fn drawn(app: &mut App) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("a test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    terminal.backend().buffer().clone()
}

fn click_row(desk: &mut Desk, text: &str) {
    let screen = desk.screen();
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains(text))
        .unwrap_or_else(|| panic!("no {text}:\n{screen}"));
    let x = line[..line.find(text).unwrap()].chars().count() as u16;
    let event = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    };
    let click = desk.app.mouse.hit(event, &desk.app.layout, Role::Full);
    desk.app.clicked(click);
}

#[tokio::test]
async fn a_theme_is_shown_as_it_is_picked_and_only_enter_keeps_it() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = Desk::open(Some(dir.path())).await;
    assert_eq!(desk.app.options.theme, PHOSPHOR);

    desk.prefix('t');
    desk.hit(KeyCode::Down, KeyModifiers::NONE);
    let light = theme("phosphor-light").expect("a theme");
    assert_eq!(desk.app.options.theme, light);
    assert_eq!(
        drawn(&mut desk.app)[(0, 0)].bg,
        light.bar,
        "the sidebar wears it now"
    );
    desk.hit(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(desk.app.options.theme, PHOSPHOR, "esc puts back what was there");
    assert_eq!(Prefs::load(dir.path()).theme, None);

    desk.prefix('t');
    desk.hit(KeyCode::Down, KeyModifiers::NONE);
    desk.hit(KeyCode::Char('s'), KeyModifiers::NONE);
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    assert!(!desk.screen().contains(" theme "), "enter closes it");
    drop(desk);
    let again = Desk::open(Some(dir.path())).await;
    assert_eq!(again.app.options.theme, light.skinned(true));
}

#[tokio::test]
async fn the_picker_answers_the_pointer_and_the_command_list() {
    let dir = tempfile::tempdir().expect("a config dir");
    let mut desk = Desk::open(Some(dir.path())).await;
    desk.prefix(':');
    desk.words("theme");
    desk.hit(KeyCode::Enter, KeyModifiers::NONE);
    let warm = theme("warm-dark").expect("a theme");
    click_row(&mut desk, "Warm · dark");
    assert_eq!(desk.app.options.theme, warm);
    assert_eq!(Prefs::load(dir.path()).theme, None, "one click only shows it");
    click_row(&mut desk, "builder");
    assert_eq!(desk.app.options.theme, PHOSPHOR, "a press outside puts it back");

    desk.prefix('t');
    click_row(&mut desk, "Warm · dark");
    click_row(&mut desk, "Warm · dark");
    assert_eq!(Prefs::load(dir.path()).theme.as_deref(), Some("warm-dark"));
}

#[tokio::test]
async fn a_theme_nobody_has_is_said_and_the_usual_one_stands() {
    let dir = tempfile::tempdir().expect("a config dir");
    std::fs::write(Prefs::path(dir.path()), "theme = \"vapor\"\n").expect("written");
    let mut desk = Desk::open(Some(dir.path())).await;
    assert_eq!(desk.app.options.theme, PHOSPHOR);
    assert!(
        desk.screen().contains("vapor is not a theme"),
        "{}",
        desk.screen()
    );
}

/// Every surface this drives draws in the theme in force: a colour of the default one left on
/// screen under another is one somebody wrote in by hand.
#[tokio::test]
async fn nothing_drawn_keeps_a_colour_of_another_theme() {
    let absolute = |c: Color| matches!(c, Color::Rgb(..) | Color::Indexed(_));
    for each in &THEMES {
        let mut desk = Desk::open(None).await;
        desk.app.options.theme = each.theme;
        for keys in ["", "?", "g", "w", "H", "F", "N", "L", "w."] {
            for c in keys.chars() {
                match c == '.' {
                    true => desk.words("2."),
                    false => desk.prefix(c),
                }
            }
            let buf = drawn(&mut desk.app);
            let own = format!("{:?}", each.theme);
            for cell in &buf.content {
                for colour in [cell.fg, cell.bg] {
                    assert!(
                        !absolute(colour) || own.contains(&format!("{colour:?}")),
                        "{} draws {colour:?} after {keys:?}",
                        each.key
                    );
                }
            }
            for _ in 0..3 {
                desk.app.press(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            }
        }
    }
}

#[tokio::test]
async fn the_terminals_own_colours_mark_a_picked_row_in_reverse() {
    let mut desk = Desk::open(None).await;
    desk.app.options.theme = TERMINAL;
    desk.prefix('g');
    let buf = drawn(&mut desk.app);
    let reversed = |y: u16| {
        (0..120)
            .filter(|x| buf[(*x, y)].modifier.contains(Modifier::REVERSED))
            .count()
    };
    let rows: Vec<usize> = (0..30).map(reversed).filter(|n| *n > 0).collect();
    assert_eq!(rows, [70], "one row, the width of the box");
}
