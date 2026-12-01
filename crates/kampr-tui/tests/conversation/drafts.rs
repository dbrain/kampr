//! The reply box as it is drawn: the lines written in it, where the caret is, and the rows it takes.

use super::declared::{hit, opened};
use super::*;

fn boxed(app: &mut App, width: u16) -> Vec<String> {
    let screen = painted(app, width, 24);
    let lines: Vec<String> = screen.lines().map(|l| l.trim_end().to_string()).collect();
    let from = lines
        .iter()
        .rposition(|l| l.starts_with(" › "))
        .unwrap_or_else(|| panic!("no reply box:\n{screen}"));
    lines[from..lines.len() - 1].to_vec()
}

struct Writing {
    app: App,
    _wire: (Fake, Conn, Arc<Client>),
}

async fn writing(text: &str) -> Writing {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    painted(&mut app, 60, 24);
    app.paste(text);
    Writing {
        app,
        _wire: (fake, conn, client),
    }
}

#[tokio::test]
async fn a_pasted_paragraph_is_a_row_for_each_line_with_the_caret_at_its_end() {
    let mut desk = writing("fn main() {\n\tgo();\n\n}").await;
    let rows = boxed(&mut desk.app, 60);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0], " › fn main() {");
    assert_eq!(rows[1].trim_start(), "go();");
    assert!(rows[1].len() - rows[1].trim_start().len() > rows[3].len() - rows[3].trim_start().len());
    assert_eq!(rows[2], "");
    assert_eq!(rows[3].trim_start(), "}▏");
}

#[tokio::test]
async fn a_draft_taller_than_the_box_shows_the_row_the_caret_is_on() {
    let text: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
    let mut desk = writing(&text.join("\n")).await;
    let screen = painted(&mut desk.app, 60, 24);
    assert!(screen.contains("line 20▏"), "{screen}");
    assert!(
        !screen.contains("line 14"),
        "the box is six rows at most:\n{screen}"
    );
    hit(&mut desk.app, KeyCode::Home);
    let rows = boxed(&mut desk.app, 60);
    assert_eq!(rows.len(), 6, "{rows:?}");
    assert_eq!(rows[0], " › ▏line 1");
    for _ in 0.."line 1\nline 2\nli".len() {
        hit(&mut desk.app, KeyCode::Right);
    }
    let rows = boxed(&mut desk.app, 60);
    assert!(rows[2].contains("li▏ne 3"), "{rows:?}");
}

#[tokio::test]
async fn wide_characters_wrap_where_the_screen_does() {
    for (text, width) in [
        ("日本語".repeat(20), 40),
        ("日本語".repeat(20), 41),
        ("👩‍💻 wide ".repeat(12), 40),
        (
            "some words that are long enough to run over the edge of the box".into(),
            40,
        ),
        ("a".repeat(100), 40),
    ] {
        let mut desk = writing(&text).await;
        let rows = boxed(&mut desk.app, width);
        let shown: String = rows.concat();
        let flat = |s: &str| s.replace([' ', '›', '▏'], "");
        assert_eq!(flat(&shown), flat(&text), "{width}: {rows:?}");
        assert!(rows.last().expect("a row").contains('▏'), "{width}: {rows:?}");
        assert!(
            rows.iter().all(|r| !flat(r).is_empty() || r.contains('▏')),
            "{rows:?}"
        );
    }
    let mut desk = writing("some words that are long enough to run over the edge of the box").await;
    let rows = boxed(&mut desk.app, 40);
    assert!(
        rows[0].ends_with("enough to") || rows[0].ends_with("enough"),
        "a word is whole: {rows:?}"
    );
}

#[tokio::test]
async fn an_empty_box_draws_no_caret() {
    let mut desk = writing("").await;
    let screen = painted(&mut desk.app, 60, 24);
    assert!(
        screen.contains("type a reply") && !screen.contains('▏'),
        "{screen}"
    );
}
