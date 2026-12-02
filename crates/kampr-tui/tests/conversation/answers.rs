//! Questions answered with words rather than a key, questions answered only at the terminal, and a
//! question whose context is a whole plan.

use super::*;

fn asked(multi: bool, options: Value) -> Value {
    json!({
        "t": "pending", "pane": PANE, "question": "Which fruit?", "header": "Fruit",
        "source": "hook", "id": "q1", "multi": multi, "options": options
    })
}

fn fruit() -> Value {
    asked(
        false,
        json!([
            { "key": "1", "label": "Apple" },
            { "key": "2", "label": "Pear" },
            { "key": "3", "label": "Type something", "text": true }
        ]),
    )
}

async fn on_a_blocked_claude(conn: &mut Conn, events: &mut Events, client: &Arc<Client>) -> App {
    conn.greet(json!([entry(PANE, Some("claude"), "blocked", true)]));
    pump_until_prefs(events).await;
    showing_conversation(client)
}

type Events = tokio::sync::broadcast::Receiver<Event>;

async fn pump_until_prefs(events: &mut Events) {
    until(events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
}

fn press(app: &mut App, c: char) {
    app.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

fn typed(app: &mut App, words: &str) {
    words.chars().for_each(|c| press(app, c));
}

fn hit(app: &mut App, code: KeyCode) {
    app.press(KeyEvent::new(code, KeyModifiers::NONE));
}

fn answers(frames: &[Value]) -> Vec<&Value> {
    frames.iter().filter(|f| f["t"] == json!("answer")).collect()
}

#[tokio::test]
async fn a_text_option_opens_a_line_for_the_words_and_sends_them_with_its_key() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(&mut conn, &mut app, &mut events, fruit()).await;

    press(&mut app, '3');
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("esc cancels"), "{screen}");
    hit(&mut app, KeyCode::Enter);
    typed(&mut app, "2 ripe mangos");
    let frames = conn.heard().await;
    assert!(
        answers(&frames).is_empty(),
        "nothing is sent while typing: {frames:?}"
    );
    assert!(
        !frames.iter().any(|f| f["t"] == json!("input")),
        "and nothing reaches the pane: {frames:?}"
    );
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("2 ripe mangos"), "{screen}");

    hit(&mut app, KeyCode::Enter);
    let frames = conn.heard().await;
    assert_eq!(
        answers(&frames),
        [&json!({ "t": "answer", "pane": PANE, "key": "3", "id": "q1", "text": "2 ripe mangos" })],
        "{frames:?}"
    );
    assert!(!frames.iter().any(|f| f["t"] == json!("input")), "{frames:?}");
    let screen = painted(&mut app, 110, 24);
    assert!(
        !screen.contains("esc cancels"),
        "the line closes once sent:\n{screen}"
    );

    for cancelled in ["", "half a thought"] {
        press(&mut app, '3');
        typed(&mut app, cancelled);
        hit(&mut app, KeyCode::Esc);
        assert!(answers(&conn.heard().await).is_empty(), "{cancelled:?}");
        press(&mut app, '1');
        assert_eq!(
            answers(&conn.heard().await),
            [&json!({ "t": "answer", "pane": PANE, "key": "1", "id": "q1" })],
            "esc after {cancelled:?} gives the keys back to the question"
        );
    }

    painted(&mut app, 110, 24);
    let chip = app.layout.chips[0].rects[2];
    let click = app.mouse.hit(down(chip.x, chip.y), &app.layout, Role::Full);
    app.clicked(click);
    assert!(
        answers(&conn.heard().await).is_empty(),
        "a click opens the line too"
    );
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("esc cancels"), "{screen}");
    typed(&mut app, "kiwi");
    hit(&mut app, KeyCode::Enter);
    assert_eq!(answers(&conn.heard().await)[0]["text"], json!("kiwi"));
}

#[tokio::test]
async fn the_line_for_words_closes_when_its_question_goes() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(&mut conn, &mut app, &mut events, fruit()).await;

    press(&mut app, '3');
    typed(&mut app, "mango");
    conn.send(json!({ "t": "pending", "pane": PANE, "question": null, "options": [], "source": "hook" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Pending(_))).await;
    let screen = painted(&mut app, 110, 24);
    assert!(!screen.contains("esc cancels"), "{screen}");
    hit(&mut app, KeyCode::Enter);
    let frames = conn.heard().await;
    assert!(
        answers(&frames).is_empty(),
        "an answer to a question nobody is asking is never sent: {frames:?}"
    );
}

#[tokio::test]
async fn words_typed_on_a_question_taking_several_answers_go_with_the_ticks() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    let several = asked(
        true,
        json!([
            { "key": "1", "label": "unit", "chosen": true },
            { "key": "2", "label": "live" },
            { "key": "3", "label": "Type something", "text": true }
        ]),
    );
    blocked_on(&mut conn, &mut app, &mut events, several).await;

    press(&mut app, '3');
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("with the ticked"), "{screen}");
    typed(&mut app, "and e2e");
    hit(&mut app, KeyCode::Enter);
    let frames = conn.heard().await;
    assert_eq!(
        answers(&frames),
        [&json!({ "t": "answer", "pane": PANE, "key": "3", "id": "q1", "text": "and e2e" })],
        "{frames:?}"
    );
    assert_eq!(
        submits(&frames),
        0,
        "the words are the submit; a second commit would answer the next question: {frames:?}"
    );
}

#[tokio::test]
async fn a_hooked_question_with_nothing_to_press_sends_the_operator_to_the_terminal() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(
        &mut conn,
        &mut app,
        &mut events,
        json!({
            "t": "pending", "pane": PANE, "question": "Sign in to Linear", "header": "linear",
            "source": "hook", "id": "q2", "context": "Email address", "options": []
        }),
    )
    .await;

    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("linear · Sign in to Linear"), "{screen}");
    assert!(screen.contains("Email address"), "{screen}");
    assert!(screen.contains("answer at the terminal"), "{screen}");
    assert!(screen.contains("alt+v"), "{screen}");
    assert!(!screen.contains("no keys were offered"), "{screen}");

    press(&mut app, '1');
    hit(&mut app, KeyCode::Enter);
    let frames = conn.heard().await;
    assert!(answers(&frames).is_empty(), "{frames:?}");
    assert_eq!(submits(&frames), 0, "{frames:?}");
}

fn plan(steps: usize) -> Value {
    let body: String = (1..=steps).map(|n| format!("{n}. step number {n}\n")).collect();
    json!({
        "t": "pending", "pane": PANE, "question": "Approve Claude's plan?", "header": "Plan",
        "source": "hook", "id": "q3", "context": format!("# Split the router\n\n{body}"),
        "options": [
            { "key": "1", "label": "Yes, auto-accept edits" },
            { "key": "2", "label": "Yes, manually approve edits" },
            { "key": "3", "label": "No, tell Claude what to change", "text": true }
        ]
    })
}

#[tokio::test]
async fn a_long_plan_is_one_line_in_the_strip_and_opens_whole_above_it() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(&mut conn, &mut app, &mut events, plan(60)).await;

    let shut = painted(&mut app, 110, 24);
    assert!(shut.contains("Split the router"), "{shut}");
    assert!(shut.contains("alt+o"), "the rest is offered:\n{shut}");
    assert!(
        !shut.contains("step number 1"),
        "and the strip does not swamp the transcript:\n{shut}"
    );

    app.press(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT));
    let open = painted(&mut app, 110, 24);
    assert!(open.contains("Split the router"), "{open}");
    assert!(open.contains("step number 1 "), "it opens at the top:\n{open}");
    assert!(!open.contains("step number 60"), "{open}");
    assert!(
        open.contains(" 3  No, tell"),
        "the question stays answerable while it is read:\n{open}"
    );
    for _ in 0..80 {
        hit(&mut app, KeyCode::Down);
    }
    let read = painted(&mut app, 110, 24);
    assert!(read.contains("step number 60"), "and it scrolls:\n{read}");

    hit(&mut app, KeyCode::Esc);
    let back = painted(&mut app, 110, 24);
    assert!(!back.contains("step number 60"), "esc comes back:\n{back}");
    assert!(back.contains("alt+o"), "{back}");

    app.press(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT));
    conn.send(json!({ "t": "pending", "pane": PANE, "question": null, "options": [], "source": "hook" }));
    pump(&mut app, &mut events, |e| matches!(e, Event::Pending(_))).await;
    let gone = painted(&mut app, 110, 24);
    assert!(
        !gone.contains("step number"),
        "a plan nobody is asking about any more is not left open:\n{gone}"
    );
    let frames = conn.heard().await;
    assert!(answers(&frames).is_empty(), "{frames:?}");
}

fn form() -> Value {
    json!({
        "t": "pending", "pane": PANE, "question": "Pick a colour", "header": "probe",
        "source": "transcript", "id": "form1", "kind": "form",
        "options": [{ "key": "1", "label": "Submit" }, { "key": "3", "label": "Decline" }],
        "fields": [
            { "name": "colour", "title": "Colour", "type": "string", "required": true, "choices": ["red", "teal"] },
            { "name": "count", "type": "integer", "detail": "how many" },
            { "name": "loud", "type": "boolean" }
        ]
    })
}

fn erase(app: &mut App, n: usize) {
    (0..n).for_each(|_| hit(app, KeyCode::Backspace));
}

#[tokio::test]
async fn a_form_is_filled_one_field_at_a_time_and_sent_as_its_values() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(&mut conn, &mut app, &mut events, form()).await;

    let screen = painted(&mut app, 110, 24);
    assert!(
        screen.contains("Colour (colour) · string · required"),
        "the fields are drawn:\n{screen}"
    );

    press(&mut app, '1');
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("Colour · 1 of 3"), "{screen}");
    hit(&mut app, KeyCode::Enter);
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("Colour is required"), "{screen}");
    typed(&mut app, "blue");
    hit(&mut app, KeyCode::Enter);
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("one of red, teal"), "{screen}");
    erase(&mut app, 4);
    typed(&mut app, "teal");
    hit(&mut app, KeyCode::Enter);
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("count · 2 of 3"), "{screen}");
    conn.send(form());
    pump(&mut app, &mut events, |e| matches!(e, Event::Pending(_))).await;
    let screen = painted(&mut app, 110, 24);
    assert!(
        screen.contains("count · 2 of 3"),
        "the same form published again leaves it half filled:\n{screen}"
    );
    typed(&mut app, "x");
    hit(&mut app, KeyCode::Enter);
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("count is a whole number"), "{screen}");
    erase(&mut app, 1);
    typed(&mut app, "3");
    hit(&mut app, KeyCode::Enter);
    assert!(
        answers(&conn.heard().await).is_empty(),
        "nothing is sent before the last field"
    );
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("loud · 3 of 3"), "{screen}");
    hit(&mut app, KeyCode::Enter);
    assert_eq!(
        answers(&conn.heard().await),
        [&json!({
            "t": "answer", "pane": PANE, "key": "1", "id": "form1",
            "reply": { "form": { "values": { "colour": "teal", "count": 3 } } }
        })],
        "a field left empty is left out"
    );

    press(&mut app, '1');
    hit(&mut app, KeyCode::Esc);
    press(&mut app, '3');
    assert_eq!(
        answers(&conn.heard().await),
        [&json!({ "t": "answer", "pane": PANE, "key": "3", "id": "form1" })],
        "esc gives the keys back, and declining is a key"
    );
}

#[tokio::test]
async fn a_form_fills_a_yes_or_no_and_a_number_with_their_own_types() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    let mut asked = form();
    asked["fields"] = json!([
        { "name": "loud", "type": "boolean", "required": true },
        { "name": "ratio", "type": "number" }
    ]);
    blocked_on(&mut conn, &mut app, &mut events, asked).await;

    press(&mut app, '1');
    typed(&mut app, "maybe");
    hit(&mut app, KeyCode::Enter);
    let screen = painted(&mut app, 110, 24);
    assert!(screen.contains("loud is yes or no"), "{screen}");
    erase(&mut app, 5);
    typed(&mut app, "y");
    hit(&mut app, KeyCode::Enter);
    typed(&mut app, "0.5");
    hit(&mut app, KeyCode::Enter);
    assert_eq!(
        answers(&conn.heard().await)[0]["reply"],
        json!({ "form": { "values": { "loud": true, "ratio": 0.5 } } })
    );
}

fn long(multi: bool) -> Value {
    let options: Vec<Value> = (1..=5)
        .map(|n| json!({ "key": n.to_string(), "label": format!("the answer number {n}"), "chosen": multi }))
        .collect();
    asked(multi, json!(options))
}

#[tokio::test]
async fn every_option_a_key_answers_is_on_screen_however_narrow_the_pane() {
    for multi in [false, true] {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
        blocked_on(&mut conn, &mut app, &mut events, long(multi)).await;

        let screen = painted(&mut app, 50, 24);
        for n in 1..=5 {
            assert!(
                screen.contains(&format!("the answer number {n}")),
                "{n}:\n{screen}"
            );
        }
        assert_eq!(screen.contains(" Submit"), multi, "{screen}");
        let chips = app.layout.chips[0].clone();
        assert!(
            chips.rects.iter().chain(&chips.submit).all(|r| r.right() <= 50),
            "{chips:?}"
        );
        for (i, chip) in chips.rects.iter().enumerate() {
            let line = screen.lines().nth(chip.y.into()).expect("its row");
            let there: String = line.chars().skip(chip.x.into()).take(chip.width.into()).collect();
            assert_eq!(there.trim(), (i + 1).to_string(), "{screen}");
        }
        let click = app
            .mouse
            .hit(down(chips.rects[4].x, chips.rects[4].y), &app.layout, Role::Full);
        app.clicked(click);
        assert_eq!(answers(&conn.heard().await)[0]["key"], json!("5"));
        press(&mut app, '4');
        assert_eq!(answers(&conn.heard().await)[0]["key"], json!("4"));
    }
}

#[tokio::test]
async fn a_key_answers_nothing_whose_option_there_was_no_room_to_draw() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(&mut conn, &mut app, &mut events, long(true)).await;

    for height in 2..8 {
        painted(&mut app, 50, height);
        assert!(
            app.layout
                .chips
                .iter()
                .flat_map(|chips| &chips.rects)
                .all(|r| r.is_empty() || r.bottom() <= height),
            "{height}"
        );
    }
    let short = painted(&mut app, 50, 6);
    assert!(
        short.contains("the answer number 1")
            && !short.contains("the answer number 5")
            && !short.contains("Submit"),
        "{short}"
    );
    let mut said = String::new();
    for code in [KeyCode::Char('5'), KeyCode::Enter] {
        hit(&mut app, code);
        let frames = conn.heard().await;
        assert!(
            !frames.iter().any(|f| ["answer", "answer.submit", "input"]
                .iter()
                .any(|t| f["t"] == json!(t))),
            "{code:?}: {frames:?}"
        );
        said = painted(&mut app, 110, 24);
        assert!(said.contains("not on screen"), "{said}");
        painted(&mut app, 50, 6);
    }
    assert!(said.contains(" Submit"), "{said}");
    press(&mut app, '1');
    assert_eq!(answers(&conn.heard().await)[0]["key"], json!("1"));
    painted(&mut app, 50, 24);
    press(&mut app, '5');
    assert_eq!(answers(&conn.heard().await)[0]["key"], json!("5"));
    hit(&mut app, KeyCode::Enter);
    assert!(
        conn.heard()
            .await
            .iter()
            .any(|f| f["t"] == json!("answer.submit"))
    );
}

#[tokio::test]
async fn a_hooks_choice_past_the_edge_is_not_made_by_its_key() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    let absent = hooks("absent", None, true, Some("/srv/a-long-project-name"));
    offered(&mut conn, &mut app, &mut events, absent).await;
    let _ = conn.heard().await;
    let alt = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);

    let narrow = painted(&mut app, 30, 24);
    assert!(
        app.layout.hooks.iter().all(|(_, choice, _)| choice.key != 'd'),
        "{narrow}"
    );
    app.press(alt('d'));
    assert!(manage_ops(&conn.heard().await).is_empty(), "{narrow}");
    painted(&mut app, 120, 24);
    app.press(alt('d'));
    assert_eq!(
        manage_op(conn.sent("manage").await),
        json!({ "t": "manage", "op": "claude.hooks.decline", "at": PANE })
    );
}

fn drawn_rows(app: &mut App, width: u16, height: u16) -> Vec<Vec<String>> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("a frame");
    let buffer = terminal.backend().buffer();
    let cells = |y| (0..width).map(|x| buffer[(x, y)].symbol().to_string()).collect();
    (0..height).map(cells).collect()
}

#[tokio::test]
async fn a_hooks_choice_is_made_by_its_key_only_while_all_of_it_is_on_screen() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    let alt = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
    for project in ["/srv/kampr", "/srv/漢字の名前です"] {
        offered(
            &mut conn,
            &mut app,
            &mut events,
            hooks("absent", None, true, Some(project)),
        )
        .await;
        for (width, height) in (1..=120).flat_map(|w| [(w, 24), (w, 8), (w, 5), (w, 3)]) {
            let screen = Rect::new(0, 0, width, height);
            let rows = drawn_rows(&mut app, width, height);
            let drawn = app.layout.hooks.clone();
            for (_, choice, rect) in &drawn {
                let label: String = match rows.get(rect.y as usize) {
                    Some(cells) => cells
                        .iter()
                        .skip(rect.x.into())
                        .take(rect.width.into())
                        .map(String::as_str)
                        .collect(),
                    None => String::new(),
                };
                let label = label.replace(' ', "");
                assert!(
                    screen.union(*rect) == screen
                        && label.contains(choice.key)
                        && [&choice.label, &choice.short]
                            .iter()
                            .any(|l| label.ends_with(&l.replace(' ', ""))),
                    "{width}x{height}: {choice:?} at {rect} is {label:?}"
                );
            }
            if !drawn.iter().any(|(_, choice, _)| choice.key == 'd') {
                app.press(alt('d'));
            }
        }
        assert!(manage_ops(&conn.heard().await).is_empty());
    }
}

#[tokio::test]
async fn a_key_answers_no_question_that_has_not_been_drawn_yet() {
    let mut fake = Fake::start().await;
    let client = Arc::new(fake.client());
    let mut events = client.events();
    let mut conn = fake.accept().await;
    let mut app = on_a_blocked_claude(&mut conn, &mut events, &client).await;
    blocked_on(&mut conn, &mut app, &mut events, fruit()).await;
    let mut next = fruit();
    next["id"] = json!("q2");
    conn.send(next);
    pump(&mut app, &mut events, |e| matches!(e, Event::Pending(_))).await;

    app.key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert!(answers(&conn.heard().await).is_empty());
    press(&mut app, '1');
    assert_eq!(answers(&conn.heard().await)[0]["id"], json!("q2"));
}
