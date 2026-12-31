//! Reading a transcript: what folds, what opens, what is copied, and what is played.

use super::declared::{abilities, alt, hit, of, opened, told, typed};
use super::*;
use kampr_tui::convo::Go;
use kampr_tui::sound::Sounds;

fn click(app: &mut App, screen: &str, needle: &str) {
    let y = row_of(screen, needle);
    let row = screen.lines().nth(y).expect("a row");
    let at = row.find(needle).expect("the words");
    let x = row[..at].chars().count();
    let role = app.client().state().role;
    let click = app.mouse.hit(down(x as u16, y as u16), &app.layout, role);
    app.clicked(click);
}

fn call(name: &str, summary: &str, state: &str, output: &str) -> Value {
    json!([{ "b": "tool", "name": name, "summary": summary, "lines": 2, "state": state },
           { "b": "code", "text": output, "role": "output" }])
}

fn worked() -> Convo {
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn(
                "u1",
                "user",
                Some("2026-08-20T13:30:10Z"),
                md("why does it fail?")
            ),
            turn(
                "a1",
                "assistant",
                Some("2026-08-20T13:30:20Z"),
                md("I will **look**, then run it.")
            ),
            turn(
                "a2",
                "assistant",
                Some("2026-08-20T13:30:30Z"),
                call("Read", "src/main.rs", "done", "fn main")
            ),
            turn(
                "a3",
                "assistant",
                Some("2026-08-20T13:31:00Z"),
                call("Bash", "cargo test", "error", "it broke")
            ),
            turn(
                "a4",
                "assistant",
                Some("2026-08-20T13:31:10Z"),
                call("Grep", "needle", "done", "found here")
            ),
            turn(
                "a5",
                "assistant",
                Some("2026-08-20T13:42:00Z"),
                md("It was the `parser`.\n\nFixed.")
            ),
        ]),
    ));
    convo
}

#[test]
fn a_reply_is_one_block_whose_calls_fold_away_and_open() {
    let mut convo = worked();
    let shut = screen(&mut convo, 100, 30);
    assert!(shut.contains("5 steps · 3 calls"), "{shut}");
    assert!(shut.contains(":30 → ") && shut.contains(":42"), "{shut}");
    let run = shut.lines().nth(row_of(&shut, "3 tool calls")).expect("a run");
    assert!(
        run.contains("Read · Bash · Grep") && run.contains("1 failed"),
        "{run}"
    );
    assert!(
        !shut.contains("it broke") && !shut.contains("cargo test"),
        "{shut}"
    );
    assert!(
        shut.contains("I will look, then run it."),
        "no space before the comma:\n{shut}"
    );

    press(&mut convo, "3 tool calls");
    let calls = screen(&mut convo, 100, 30);
    assert!(calls.contains("✓ Read src/main.rs · 2 lines"), "{calls}");
    assert!(calls.contains("✗ Bash cargo test · 2 lines · failed"), "{calls}");
    assert!(calls.contains("✓ Searched needle"), "{calls}");
    assert!(!calls.contains("it broke"), "{calls}");

    press(&mut convo, "Bash cargo test");
    assert!(screen(&mut convo, 100, 40).contains("it broke"));

    press(&mut convo, "agent");
    let put_away = screen(&mut convo, 100, 30);
    assert!(
        put_away.contains("I will look, then run it.  5 steps · 3 calls"),
        "{put_away}"
    );
    assert!(!put_away.contains("Fixed."), "{put_away}");
}

#[test]
fn a_copy_takes_what_was_written_and_not_the_rows_it_was_drawn_as() {
    let mut convo = worked();
    let _ = screen(&mut convo, 100, 30);
    assert_eq!(
        convo.last_message(PANE).as_deref(),
        Some("It was the `parser`.\n\nFixed.")
    );
    convo.start_reading(PANE);
    let exchange = convo.exchange(PANE).expect("an exchange");
    assert!(exchange.starts_with("> why does it fail?\n"), "{exchange}");
    assert!(exchange.contains("I will **look**, then run it."), "{exchange}");
    assert!(
        exchange.ends_with("Fixed.") && !exchange.contains("it broke"),
        "{exchange}"
    );
}

#[test]
fn a_long_code_line_wraps_whole_or_moves_sideways() {
    let long = format!("start {} the-end", "x".repeat(90));
    let mut convo = one_turn(json!([{ "b": "code", "lang": "sh", "text": long }]));
    let wrapped = screen(&mut convo, 60, 20);
    assert!(wrapped.contains("the-end") && wrapped.contains("↳"), "{wrapped}");

    assert!(!convo.sideways(true), "nothing to move while it wraps");
    assert!(!convo.toggle_wrap());
    let cut = screen(&mut convo, 60, 20);
    assert!(!cut.contains("the-end") && cut.contains('…'), "{cut}");
    for _ in 0..8 {
        convo.sideways(true);
    }
    assert!(screen(&mut convo, 60, 20).contains("the-end"));
}

#[test]
fn the_header_of_the_reply_being_read_stays_on_the_first_row() {
    let body = (0..40).map(|n| format!("line {n}\n\n")).collect::<String>();
    let mut convo = Convo::new();
    convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn("u1", "user", None, md("go on")),
            turn("a1", "assistant", None, md(&body))
        ]),
    ));
    let bottom = screen(&mut convo, 60, 12);
    let first = bottom.lines().next().expect("a row");
    assert!(first.contains("▴ agent  line 0"), "{bottom}");
    press(&mut convo, "▴ agent");
    let shut = screen(&mut convo, 60, 12);
    assert!(
        shut.contains("▸ agent  line 0") && !shut.contains("line 39"),
        "{shut}"
    );
}

#[test]
fn markdown_keeps_its_breaks_its_tasks_its_nesting_and_its_links() {
    let mut convo = one_turn(md(
        "# Top `code`\n\none\\\ntwo\n\n- [x] done it\n- [ ] not yet\n  - deeper\n\n3. three\n4. four\n\nsee [the docs](https://a.dev/d) and https://b.dev/x.\n\n> quoted\n> more",
    ));
    let screen = screen(&mut convo, 70, 30);
    let rows: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let after = |what: &str| rows[row_of(&screen, what) + 1];
    assert_eq!(after("  one"), "  two", "{screen}");
    assert_eq!(after("  ☑ done it"), "  ☐ not yet", "{screen}");
    assert_eq!(after("☐ not yet"), "    • deeper", "{screen}");
    assert_eq!(after("  3. three"), "  4. four", "{screen}");
    assert!(rows.contains(&"  │ quoted more"), "{screen}");
    assert_eq!(
        press(&mut convo, "the docs"),
        Pressed::Url("https://a.dev/d".into())
    );
    assert_eq!(
        press(&mut convo, "https://b.dev"),
        Pressed::Url("https://b.dev/x".into())
    );
}

#[test]
fn code_and_patches_are_in_the_colours_of_their_language() {
    let mut convo = one_turn(json!([
        { "b": "md", "text": "```rust\nlet a = \"b\";\n```" },
        { "b": "diff", "path": "src/lib.rs", "text": "@@ -1 +1 @@\n-fn one() {}\n+fn two() {}\n" },
    ]));
    let buf = drawn(&mut convo, 60, 20);
    assert_eq!(ink(&buf, "let a"), PHOSPHOR.accent);
    assert_eq!(ink(&buf, "\"b\""), PHOSPHOR.done);
    assert_eq!(ink(&buf, "fn two"), PHOSPHOR.accent, "{}", rows(&buf).join("\n"));
}

#[test]
fn a_table_wraps_its_cells_and_one_with_no_room_is_read_down() {
    let table = "| name | what it does |\n|---|--:|\n| **a** | a sentence with rather a lot of words in it |\n| b | short |";
    let mut convo = one_turn(md(table));
    let wide = screen(&mut convo, 40, 20);
    assert!(wide.contains("words in it") || wide.contains("in it"), "{wide}");
    assert!(!wide.contains('…'), "nothing is cut:\n{wide}");
    assert_eq!(wide.lines().filter(|l| l.contains("┼")).count(), 2, "{wide}");
    let narrow = screen(&mut convo, 14, 30);
    assert!(narrow.contains("name a") && !narrow.contains('│'), "{narrow}");
}

#[test]
fn a_read_only_device_is_offered_no_path_and_a_writer_is() {
    let mut convo = one_turn(md("look at `src/main.rs` and /etc/hosts"));
    assert_eq!(
        press(&mut convo, "src/main.rs"),
        Pressed::Path("src/main.rs".into())
    );
    let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
    let area = buf.area;
    let marks = convo.render(
        &mut buf,
        area,
        PANE,
        &PHOSPHOR,
        &mut Images::default(),
        Role::Readonly,
    );
    assert!(
        !marks
            .spots
            .iter()
            .any(|(s, _)| matches!(s, kampr_tui::convo::Spot::Path(_)))
    );
}

#[test]
fn a_search_opens_what_holds_the_words_and_lights_them() {
    let mut convo = worked();
    assert!(!screen(&mut convo, 100, 30).contains("it broke"));
    convo.seek(PANE, Some("IT BROKE"));
    let buf = drawn(&mut convo, 100, 40);
    let shown = rows(&buf);
    let y = shown
        .iter()
        .position(|l| l.contains("it broke"))
        .expect("the hit is drawn");
    let x = shown[y].chars().position(|c| c == 'i').expect("a column");
    let at = shown[y].find("it broke").expect("the words");
    let x = x.max(shown[y][..at].chars().count()) as u16;
    assert_eq!(buf[(x, y as u16)].bg, PHOSPHOR.accent);
    convo.seek(PANE, None);
    assert!(!screen(&mut convo, 100, 40).contains("it broke"));
}

#[tokio::test]
async fn a_thoughts_words_are_asked_for_when_it_is_opened_and_again_with_each_opening() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    let recorded = turn(
        "m2",
        "assistant",
        None,
        json!([
        { "b": "think", "id": "m2.0", "tokens": 2400 }, { "b": "md", "text": "Found it." }]),
    );
    told(
        &conn,
        &mut app,
        &mut events,
        vec![json!({ "t": "convo.turn", "pane": PANE, "turns": [recorded] })],
    )
    .await;
    let screen = painted(&mut app, 100, 24);
    click(&mut app, &screen, "thought ~2k");
    let asked = conn.sent("convo.think").await;
    assert_eq!(
        asked,
        json!({ "t": "convo.think", "pane": PANE, "id": "m2.0", "open": true })
    );

    let word = |start: bool, text: &str| json!({ "t": "convo.thought", "pane": PANE, "id": "m2.0", "start": start, "text": text });
    told(
        &conn,
        &mut app,
        &mut events,
        vec![word(true, "The parser "), word(false, "eats it")],
    )
    .await;
    let open = painted(&mut app, 100, 24);
    assert!(open.contains("The parser eats it"), "{open}");

    told(&conn, &mut app, &mut events, vec![abilities(json!({}))]).await;
    assert_eq!(conn.sent("convo.think").await["open"], json!(true));

    let screen = painted(&mut app, 100, 24);
    click(&mut app, &screen, "thought ~2k");
    assert_eq!(conn.sent("convo.think").await["open"], json!(false));
    assert!(!painted(&mut app, 100, 24).contains("The parser"));
}

#[tokio::test]
async fn a_cut_edit_comes_a_part_at_a_time_and_only_while_it_is_open() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    let long = "z".repeat(9_000);
    let patch = format!("@@ -1 +1 @@\n-{long} was {long}\n+{long} became {long}\n");
    let mut edit = turn(
        "m9",
        "assistant",
        None,
        json!([
        { "b": "tool", "name": "Edit", "summary": "/x/l.json", "state": "done" },
        { "b": "diff", "path": "/x/l.json", "text": "@@ -1 +1 @@\n-z… 18 KB more\n" }]),
    );
    edit["cut"] = json!([{ "block": 1, "bytes": patch.len(), "added": 7, "removed": 5 }]);
    let sent = json!({ "t": "convo.turn", "pane": PANE, "turns": [edit] });
    told(&conn, &mut app, &mut events, vec![sent.clone()]).await;
    let screen = painted(&mut app, 100, 24);
    assert!(screen.contains("+7") && screen.contains("−5"), "{screen}");

    let whole = |at: usize| json!({ "t": "convo.whole", "pane": PANE, "turn": "m9", "block": 1, "at": at });
    let piece = |at: usize, end: usize| {
        let next = (end < patch.len()).then_some(end);
        json!({ "t": "convo.piece", "pane": PANE, "turn": "m9", "block": 1, "at": at,
                "text": &patch[at..end], "next": next })
    };
    click(&mut app, &screen, "Edited");
    assert_eq!(conn.sent("convo.whole").await, whole(0));
    let screen = painted(&mut app, 100, 24);
    assert!(screen.contains("loading"), "{screen}");

    click(&mut app, &screen, "Edited");
    told(&conn, &mut app, &mut events, vec![piece(0, 9_000)]).await;
    let screen = painted(&mut app, 100, 24);
    click(&mut app, &screen, "Edited");
    assert_eq!(
        conn.sent("convo.whole").await,
        whole(9_000),
        "nothing was asked while it was shut"
    );
    told(
        &conn,
        &mut app,
        &mut events,
        vec![piece(9_000, patch.len()), sent],
    )
    .await;
    let screen = painted(&mut app, 100, 24);
    assert!(
        screen.contains(" became z") && screen.contains("more bytes"),
        "{screen}"
    );
    assert!(
        !screen.contains("loading") && !screen.contains("KB more"),
        "{screen}"
    );
}

#[tokio::test]
async fn a_long_message_goes_on_when_it_is_asked_to() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    let mut said = turn("m9", "assistant", None, md("The start of it… 1 KB more"));
    said["cut"] = json!([{ "block": 0, "bytes": 3072, "shown": 2048 }]);
    let sent = json!({ "t": "convo.turn", "pane": PANE, "turns": [said] });
    told(&conn, &mut app, &mut events, vec![sent]).await;
    let screen = painted(&mut app, 100, 24);
    assert!(screen.contains("2 kB of 3 kB"), "{screen}");
    click(&mut app, &screen, "show more");
    assert_eq!(
        conn.sent("convo.whole").await,
        json!({ "t": "convo.whole", "pane": PANE, "turn": "m9", "block": 0, "at": 2048 })
    );
    let rest = json!({ "t": "convo.piece", "pane": PANE, "turn": "m9", "block": 0, "at": 2048, "text": " and the end" });
    told(&conn, &mut app, &mut events, vec![rest]).await;
    let screen = painted(&mut app, 100, 24);
    assert!(screen.contains("The start of it and the end"), "{screen}");
    assert!(!screen.contains("3 kB"), "{screen}");
}

#[tokio::test]
async fn a_workers_message_is_drawn_as_it_is_written_and_only_while_it_is_open() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    told(
        &conn,
        &mut app,
        &mut events,
        vec![json!({ "t": "convo.turn", "pane": PANE, "turns": [
        turn("a1", "assistant", None, sub("h1", "Explore", "find it"))] })],
    )
    .await;
    let screen = painted(&mut app, 100, 24);
    click(&mut app, &screen, "find it");
    assert_eq!(conn.sent("convo.sub").await["id"], json!("h1"));

    let live = |sub: &str, text: &str| {
        json!({ "t": "convo.sub.live", "pane": PANE, "sub": sub,
        "live": { "text": text, "thinking": 900, "thought": "live", "tools": [] } })
    };
    told(
        &conn,
        &mut app,
        &mut events,
        vec![live("h1", "half a sentence"), live("h2", "somebody else")],
    )
    .await;
    let screen = painted(&mut app, 100, 24);
    assert!(
        screen.contains("still writing") && screen.contains("half a sentence"),
        "{screen}"
    );
    assert!(!screen.contains("somebody else"), "{screen}");

    click(&mut app, &screen, "~900");
    let asked = conn.sent("convo.think").await;
    assert_eq!((&asked["sub"], &asked["id"]), (&json!("h1"), &json!("live")));
    hit(&mut app, KeyCode::Esc);
    assert_eq!(
        conn.sent("convo.think").await["open"],
        json!(false),
        "the node stops sending it"
    );
    assert!(!painted(&mut app, 100, 24).contains("half a sentence"));
}

#[tokio::test]
async fn the_reading_keys_walk_open_and_copy_and_none_of_them_reach_the_pane() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    app.convo = worked();
    let _ = painted(&mut app, 100, 40);
    alt(&mut app, 'r');
    let screen = painted(&mut app, 150, 40);
    assert!(screen.contains("READ  j/k move"), "{screen}");
    hit(&mut app, KeyCode::Enter);
    assert!(
        painted(&mut app, 100, 40).contains("Searched needle"),
        "the run opened"
    );
    typed(&mut app, "jjy");
    assert_eq!(app.copied(), Some("it broke"));
    typed(&mut app, "Y");
    assert!(app.copied().is_some_and(|t| t.starts_with("> why does it fail?")));
    typed(&mut app, "zwhlGgq");
    let screen = painted(&mut app, 100, 40);
    assert!(!screen.contains("READ"), "{screen}");
    typed(&mut app, "hi");
    assert!(painted(&mut app, 100, 40).contains("› hi"));
    assert!(of(&conn.heard().await, "input").is_empty());
}

#[tokio::test]
async fn the_hits_of_a_search_are_listed_and_stepped() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let (mut app, _conn) = searching(&mut fake, &client, false).await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    typed(&mut app, "/the");
    hit(&mut app, KeyCode::Enter);
    typed(&mut app, "l");
    let screen = painted(&mut app, 100, 24);
    assert!(screen.contains("▸ agent · newest"), "{screen}");
    assert!(
        screen.contains("agent · 2×") || screen.contains("2 back"),
        "{screen}"
    );
    assert!(
        screen.contains("only the turns held here were searched"),
        "{screen}"
    );
    typed(&mut app, "n");
    assert!(painted(&mut app, 100, 24).contains("▸ agent · 2×"));
}

/// A player in a directory of its own, which writes what it was given and goes on until it is told.
fn player(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("paplay");
    let script = format!(
        "#!/bin/sh\necho \"$@\" > {}/given\nexec sleep 30\n",
        dir.display()
    );
    std::fs::write(&path, script).expect("a script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("runnable");
}

async fn with_recording(remote: bool, body: &[u8]) -> (App, tempfile::TempDir, Conn, Fake) {
    let session = serving(body.to_vec(), "audio/wav").await;
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "idle", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), kitty(&session));
    app.refocus();
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([turn(
            "t1",
            "assistant",
            None,
            json!([{ "b": "md", "text": "[audio · wav]",
                 "att": { "id": "r1", "kind": "audio", "mime": "audio/wav", "name": "note.wav" } }])
        )]),
    ));
    let dir = tempfile::tempdir().expect("a directory");
    player(dir.path());
    app.sounds = Sounds::with(&[dir.path().to_path_buf()], remote);
    for _ in 0..200 {
        if painted(&mut app, 100, 24).contains("click to play") {
            return (app, dir, conn, fake);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the recording never landed");
}

#[tokio::test]
async fn a_recording_is_played_paused_and_stopped_from_its_own_row() {
    let (mut app, dir, ..) = with_recording(false, b"RIFF\0\0\0\0WAVEfmt ").await;
    let screen = painted(&mut app, 100, 24);
    click(&mut app, &screen, "click to play");
    let screen = painted(&mut app, 100, 24);
    let y = row_of(&screen, "note.wav 0:0");
    let row = screen.lines().nth(y).expect("a row");
    assert!(row.contains("⏸"), "{row}");
    let mut given = String::new();
    for _ in 0..200 {
        given = std::fs::read_to_string(dir.path().join("given")).unwrap_or_default();
        if given.ends_with('\n') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        given.trim().ends_with("/sound.wav"),
        "a name of this client's own: {given}"
    );
    let file = std::path::PathBuf::from(given.trim());
    assert!(file.exists());

    click(&mut app, &screen, "⏸");
    assert!(
        painted(&mut app, 100, 24).contains("▶  note.wav")
            || painted(&mut app, 100, 24).contains("▶ note.wav")
    );
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    typed(&mut app, ">");
    assert!(painted(&mut app, 100, 24).contains("this player cannot do that"));
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    typed(&mut app, ".");
    let screen = painted(&mut app, 100, 24);
    assert!(!screen.contains("▶ note.wav"), "{screen}");
    assert!(!file.exists(), "its file goes with it");
}

#[tokio::test]
async fn what_is_not_a_recording_or_cannot_be_heard_here_is_not_given_to_a_player() {
    for (remote, body, why) in [
        (true, &b"RIFF\0\0\0\0WAVEfmt "[..], "over ssh"),
        (
            false,
            b"#EXTM3U\nhttp://a.dev/x\n",
            "does not begin as a recording",
        ),
    ] {
        let mut sounds = {
            let dir = tempfile::tempdir().expect("a directory");
            player(dir.path());
            Sounds::with(&[dir.path().to_path_buf()], remote)
        };
        let said = sounds.play("note.wav", body).expect_err("it stays a file");
        assert!(said.contains(why), "{said}");
        assert!(sounds.playing().is_none());
    }
}

#[tokio::test]
async fn a_list_goes_on_with_each_new_line_of_a_reply() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    let down_a_line = |app: &mut App| app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    typed(&mut app, "1. one");
    down_a_line(&mut app);
    typed(&mut app, "two");
    down_a_line(&mut app);
    down_a_line(&mut app);
    typed(&mut app, "after");
    assert_eq!(app.composer.text(PANE), "1. one\n2. two\nafter");
}

#[tokio::test]
async fn the_usage_sheet_says_what_pays_and_a_long_session_sheet_is_narrowed() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = opened(&mut conn, &mut events, &client).await;
    let action = |id: &str| json!({ "id": id, "label": id, "args": [] });
    told(&conn, &mut app, &mut events, vec![
        abilities(json!({ "facts": ["billing", "limits"] })),
        json!({ "t": "convo.session", "pane": PANE, "facts": { "id": "s1", "account": "work",
            "billing": { "provider": "bedrock", "key": "ANTHROPIC_API_KEY", "rate_limited": true } } }),
        json!({ "t": "convo.limits", "pane": PANE, "limits": { "plan": "max", "usage": 81 } }),
        json!({ "t": "convo.actions", "pane": PANE, "actions": [action("compact"), action("clear"), action("export")] }),
    ]).await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    typed(&mut app, "U");
    let screen = painted(&mut app, 100, 30);
    for says in [
        "ANTHROPIC_API_KEY",
        "bedrock",
        "work",
        "max",
        "81%",
        "rate-limiting",
    ] {
        assert!(screen.contains(says), "{says}:\n{screen}");
    }
    hit(&mut app, KeyCode::Esc);
    alt(&mut app, 's');
    typed(&mut app, "/exp");
    let screen = painted(&mut app, 100, 30);
    assert!(
        screen.contains("▸ export") && !screen.contains("compact"),
        "{screen}"
    );
}

#[tokio::test]
async fn the_pictures_are_seen_one_at_a_time_over_the_pane() {
    let session = serving(png_bytes(), "image/png").await;
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let conn = fake.accept().await;
    conn.greet(json!([entry(PANE, Some("claude"), "idle", true)]));
    until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
    let mut app = App::new(client.clone(), Options::default(), kitty(&session));
    app.refocus();
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    app.press(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT));
    app.convo.absorb(&page(
        PANE,
        true,
        None,
        false,
        json!([
            turn("t1", "assistant", None, shot("p1")),
            turn("t2", "assistant", None, shot("p2"))
        ]),
    ));
    until_drawn(&mut app).await;
    app.press(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    typed(&mut app, "I");
    let screen = painted(&mut app, 100, 24);
    assert!(
        screen.contains("shot.png") && screen.contains("2 of 2"),
        "{screen}"
    );
    until_drawn(&mut app).await;
    hit(&mut app, KeyCode::Left);
    assert!(painted(&mut app, 100, 24).contains("1 of 2"));
    hit(&mut app, KeyCode::Esc);
    assert!(!painted(&mut app, 100, 24).contains("1 of 2"));
}

#[test]
fn the_top_of_a_transcript_stays_its_top_when_the_window_changes_shape() {
    let mut convo = one_turn(md(&"a line\n\n".repeat(40)));
    let _ = screen(&mut convo, 60, 24);
    convo.go(PANE, Go::Top);
    let _ = screen(&mut convo, 60, 24);
    let smaller = screen(&mut convo, 50, 8);
    assert!(smaller.contains("the start of this transcript"), "{smaller}");
}

#[test]
fn a_put_away_message_says_its_words_and_not_their_markdown() {
    let mut convo = one_turn(md(
        "## See [the `docs`](https://a.dev/d), **now**\n\nmore\n\nand more",
    ));
    press(&mut convo, "agent");
    let shut = screen(&mut convo, 80, 10);
    assert!(shut.contains("▸ agent  See the docs, now"), "{shut}");
}
