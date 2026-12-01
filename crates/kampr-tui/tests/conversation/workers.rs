//! Talking to a conversation the pane's agent launched (`convo.say`), where its source declares it.

use super::declared::{Events, abilities, alt, hit, of, opened, told, typed};
use super::*;

const WORKER: &str = "s1.s1";
const HEAD: &str = "worker · fix the parser";

struct Talk {
    app: App,
    conn: Conn,
    events: Events,
    fake: Fake,
    /// The worker's own transcript, which every page of it is the whole of.
    turns: Vec<Value>,
}

fn tasks(state: &str) -> Value {
    json!({ "t": "convo.tasks", "pane": PANE, "tasks": [
        { "id": WORKER, "kind": "worker", "title": "fix the parser", "backgrounded": true, "state": state }] })
}

fn said(id: &Value, ok: bool, text: Option<&str>) -> Value {
    json!({ "t": "convo.said", "pane": PANE, "sub": WORKER, "id": id, "ok": ok, "text": text })
}

fn spoke(id: &str, text: &str) -> Value {
    turn(id, "user", None, md(text))
}

impl Talk {
    /// The pane's conversation with the worker open on screen.
    async fn with(input: Value) -> Self {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let mut conn = fake.accept().await;
        let app = opened(&mut conn, &mut events, &client).await;
        let mut talk = Self {
            app,
            conn,
            events,
            fake,
            turns: vec![
                spoke("m1", "use tabs"),
                turn("m2", "assistant", None, md("on it")),
            ],
        };
        talk.told(vec![abilities(json!({ "input": input })), tasks("running")])
            .await;
        talk.app.convo.absorb(&page(
            PANE,
            true,
            None,
            false,
            json!([turn(
                "t_a",
                "assistant",
                None,
                json!([
                    { "b": "sub", "id": WORKER, "kind": "worker", "title": "fix the parser" },
                    { "b": "sub", "id": "s1.s2", "kind": "worker", "title": "write the docs" }])
            )]),
        ));
        talk.open(2).await;
        talk
    }

    fn reopen(&mut self, presses: usize) {
        for _ in 0..presses {
            self.app
                .key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
            self.app
                .key(KeyEvent::new(KeyCode::Char('O'), KeyModifiers::SHIFT));
        }
    }

    /// Newest first, so the first worker is the second press.
    async fn open(&mut self, presses: usize) {
        self.reopen(presses);
        self.app.absorb(&launched_page(PANE, WORKER, json!(self.turns)));
        let _ = self.conn.heard().await;
    }

    async fn told(&mut self, frames: Vec<Value>) {
        told(&self.conn, &mut self.app, &mut self.events, frames).await;
    }

    fn screen(&mut self) -> String {
        painted(&mut self.app, 110, 30)
    }

    /// The reply box: the last row but the one the chrome borrows.
    fn reply_box(&mut self) -> String {
        rows_of(&self.screen(), 1).trim_end_matches('▏').to_string()
    }

    fn esc(&mut self) {
        hit(&mut self.app, KeyCode::Esc);
    }

    async fn send(&mut self, words: &str) -> Value {
        typed(&mut self.app, words);
        hit(&mut self.app, KeyCode::Enter);
        self.conn.sent("convo.say").await
    }

    fn recorded(&mut self, turns: Value) {
        self.turns.extend(turns.as_array().expect("turns").clone());
        self.app.absorb(&launched_turn(PANE, WORKER, turns));
    }
}

fn rows_of(screen: &str, up: usize) -> String {
    let rows: Vec<&str> = screen.lines().collect();
    rows[rows.len() - 1 - up].trim_end().to_string()
}

fn waiting(screen: &str) -> usize {
    screen.matches("queued").count()
}

fn to_the_pane(frames: &[Value]) -> Vec<&Value> {
    frames
        .iter()
        .filter(|f| {
            ["input", "input.unqueue", "paste", "answer", "answer.submit"]
                .contains(&f["t"].as_str().unwrap_or_default())
        })
        .collect()
}

#[tokio::test]
async fn a_worker_on_screen_is_who_the_box_talks_to_and_the_pane_hears_none_of_it() {
    let mut talk = Talk::with(json!(["workers", "queuenext", "sendnow", "unqueue", "slash"])).await;
    assert!(talk.reply_box().contains(HEAD), "{}", talk.reply_box());
    typed(&mut talk.app, "use spaces");
    assert!(
        talk.reply_box().contains(&format!("{HEAD} \u{203a} use spaces")),
        "{}",
        talk.reply_box()
    );
    hit(&mut talk.app, KeyCode::Enter);
    let frames = talk.conn.heard().await;
    let say = of(&frames, "convo.say");
    assert_eq!(say.len(), 1, "{frames:?}");
    let id = say[0]["id"].clone();
    assert!(id.as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(
        say[0],
        &json!({ "t": "convo.say", "pane": PANE, "sub": WORKER, "text": "use spaces", "id": id })
    );
    assert!(to_the_pane(&frames).is_empty(), "{frames:?}");

    let screen = talk.screen();
    assert!(
        screen.contains("use spaces") && waiting(&screen) == 1,
        "shown at once as waiting:\n{screen}"
    );
    let second = talk.send("and the tests").await;
    assert_ne!(second["id"], id, "every message mints its own id");
    assert_eq!(waiting(&talk.screen()), 2);
}

#[tokio::test]
async fn nothing_typed_at_a_worker_reaches_the_pane_underneath() {
    let mut talk = Talk::with(json!(["workers", "queuenext", "sendnow", "unqueue", "slash"])).await;
    talk.esc();
    typed(&mut talk.app, "for the pane");
    hit(&mut talk.app, KeyCode::Enter);
    typed(&mut talk.app, "/co");
    talk.told(vec![
        abilities(
            json!({ "input": ["workers", "queuenext", "sendnow", "unqueue", "slash"], "steer": ["interrupt"] }),
        ),
        json!({ "t": "convo.state", "pane": PANE, "state": "running" }),
        json!({ "t": "convo.suggested", "pane": PANE, "kind": "commands", "query": "co",
            "items": [{ "id": "compact", "label": "/compact" }] }),
    ])
    .await;
    assert!(talk.screen().contains("alt+n"), "{}", talk.screen());
    talk.open(2).await;
    let screen = talk.screen();
    assert!(screen.contains("alt+k stop"), "{screen}");
    for gone in ["/compact", "alt+n", "enter queues"] {
        assert!(!screen.contains(gone), "{gone} is the pane's box's:\n{screen}");
    }

    for c in ['n', 'u'] {
        alt(&mut talk.app, c);
        hit(&mut talk.app, KeyCode::Backspace);
    }
    hit(&mut talk.app, KeyCode::Enter);
    hit(&mut talk.app, KeyCode::Tab);
    talk.app
        .key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    for _ in 0..2 {
        talk.app
            .key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    }
    typed(&mut talk.app, "1");
    assert!(talk.reply_box().ends_with("\u{203a} 1"), "{}", talk.reply_box());
    talk.app.paste("first\r\nsecond");
    let screen = talk.screen();
    assert!(screen.contains("1first") && screen.contains("second"), "{screen}");
    typed(&mut talk.app, "/co");
    let frames = talk.conn.heard().await;
    assert!(to_the_pane(&frames).is_empty(), "{frames:?}");
    assert!(of(&frames, "convo.suggest").is_empty(), "{frames:?}");

    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    std::fs::write(&shot, png_bytes()).unwrap();
    talk.app.paste(shot.to_str().unwrap());
    assert!(to_the_pane(&talk.conn.heard().await).is_empty());
    assert!(talk.screen().contains("a picture goes to the pane"));
    assert_eq!(
        talk.app.composer.text(PANE),
        "/co",
        "the pane's draft is untouched"
    );
}

#[tokio::test]
async fn a_question_of_the_panes_takes_no_key_typed_at_a_worker() {
    let mut talk = Talk::with(json!(["workers"])).await;
    talk.told(vec![
        json!({ "t": "pending", "pane": PANE, "question": "Run the tests?", "multi": true,
            "options": [{ "key": "1", "label": "Yes", "chosen": true }] }),
    ])
    .await;
    hit(&mut talk.app, KeyCode::Enter);
    typed(&mut talk.app, "1");
    assert!(talk.reply_box().ends_with("\u{203a} 1"), "{}", talk.reply_box());
    let frames = talk.conn.heard().await;
    assert!(to_the_pane(&frames).is_empty(), "{frames:?}");
    talk.esc();
    typed(&mut talk.app, "1");
    assert_eq!(of(&talk.conn.heard().await, "answer").len(), 1);
}

#[tokio::test]
async fn each_worker_and_the_pane_keep_their_own_draft() {
    let mut talk = Talk::with(json!(["workers"])).await;
    typed(&mut talk.app, "for the worker");
    talk.esc();
    assert_eq!(talk.app.convo.reading(PANE), None);
    assert!(talk.reply_box().contains("type a reply"), "{}", talk.reply_box());
    typed(&mut talk.app, "for the pane");

    talk.open(1).await;
    assert!(!talk.screen().contains("for the"), "{}", talk.screen());
    talk.open(1).await;
    assert!(
        talk.reply_box().ends_with("\u{203a} for the worker"),
        "{}",
        talk.reply_box()
    );
    talk.esc();
    assert!(
        talk.reply_box().ends_with("\u{203a} for the pane"),
        "{}",
        talk.reply_box()
    );
    hit(&mut talk.app, KeyCode::Enter);
    let frames = talk.conn.heard().await;
    assert!(of(&frames, "convo.say").is_empty(), "{frames:?}");
    assert_eq!(of(&frames, "input")[0]["text"], json!("for the pane"));
}

#[tokio::test]
async fn a_waiting_message_goes_when_the_worker_records_it_and_not_before() {
    let mut talk = Talk::with(json!(["workers"])).await;
    let first = talk.send("use tabs").await;
    assert_eq!(
        waiting(&talk.screen()),
        1,
        "an older turn that says the same is not this one"
    );
    talk.told(vec![said(&first["id"], true, None)]).await;
    assert_eq!(waiting(&talk.screen()), 1, "handed over is not read");
    talk.recorded(json!([
        turn("m3", "assistant", None, md("use tabs")),
        spoke("d1", "use tabs everywhere"),
        spoke("d2", "never use tabs")
    ]));
    assert_eq!(
        waiting(&talk.screen()),
        1,
        "the worker's own words and longer messages are not it"
    );

    talk.send("use tabs").await;
    talk.send("then\n\nstop").await;
    talk.esc();
    talk.open(2).await;
    assert_eq!(waiting(&talk.screen()), 3, "leaving and coming back keeps them");

    talk.recorded(json!([spoke("m4", "use tabs")]));
    assert_eq!(waiting(&talk.screen()), 2, "one turn, one of the two");
    talk.recorded(json!([turn("m5", "assistant", None, md("yes"))]));
    assert_eq!(waiting(&talk.screen()), 2, "and it is spent");
    talk.recorded(json!([spoke("m6", "from the desk\n\nuse tabs\n\nthen\n\nstop")]));
    let screen = talk.screen();
    assert_eq!(waiting(&screen), 0, "several that waited are one turn:\n{screen}");
}

#[tokio::test]
async fn a_message_sent_before_the_transcript_landed_is_not_one_of_its_old_turns() {
    let mut talk = Talk::with(json!(["workers"])).await;
    talk.esc();
    talk.reopen(2);
    talk.send("use tabs").await;
    assert_eq!(waiting(&talk.screen()), 1);
    talk.reopen(2);
    assert_eq!(waiting(&talk.screen()), 1, "drawn before the page is");
    talk.app
        .absorb(&launched_page(PANE, WORKER, json!([spoke("m1", "use tabs")])));
    assert_eq!(waiting(&talk.screen()), 1);
    talk.recorded(json!([spoke("m2", "use tabs")]));
    assert_eq!(waiting(&talk.screen()), 0);
}

#[tokio::test]
async fn a_refused_message_says_why_and_comes_back_to_the_workers_box() {
    let mut talk = Talk::with(json!(["workers"])).await;
    let sent = talk.send("use spaces").await;
    talk.esc();
    let why = "409: it has finished (completed)";
    talk.told(vec![said(&sent["id"], false, Some(why))]).await;
    let screen = talk.screen();
    assert!(screen.contains(why), "{screen}");
    assert!(
        talk.reply_box().contains("type a reply"),
        "never into the pane's box: {}",
        talk.reply_box()
    );
    talk.open(2).await;
    assert_eq!(waiting(&talk.screen()), 0);
    assert!(
        talk.reply_box().ends_with("\u{203a} use spaces"),
        "{}",
        talk.reply_box()
    );
    hit(&mut talk.app, KeyCode::Enter);
    let again = talk.conn.sent("convo.say").await;
    assert_eq!(again["text"], json!("use spaces"));
    assert_ne!(again["id"], sent["id"], "a refused id is spent");
}

#[tokio::test]
async fn a_finished_worker_is_said_and_takes_nothing_and_the_words_stay() {
    for over in [
        tasks("ended"),
        json!({ "t": "convo.tasks", "pane": PANE, "tasks": [] }),
    ] {
        let mut talk = Talk::with(json!(["workers"])).await;
        typed(&mut talk.app, "one more");
        talk.told(vec![over]).await;
        assert!(talk.reply_box().contains("has finished"), "{}", talk.reply_box());
        hit(&mut talk.app, KeyCode::Enter);
        let frames = talk.conn.heard().await;
        assert!(of(&frames, "convo.say").is_empty(), "{frames:?}");
        assert!(to_the_pane(&frames).is_empty(), "{frames:?}");
        assert!(
            talk.reply_box().ends_with("has finished \u{203a} one more"),
            "{}",
            talk.reply_box()
        );
        assert!(talk.screen().contains("not sent"), "{}", talk.screen());
    }
}

#[tokio::test]
async fn without_the_ability_the_box_stays_the_panes_with_a_worker_open() {
    let mut talk = Talk::with(json!(["queuenext"])).await;
    assert!(talk.screen().contains("on it"), "{}", talk.screen());
    assert!(talk.reply_box().contains("type a reply"), "{}", talk.reply_box());
    typed(&mut talk.app, "for the pane");
    hit(&mut talk.app, KeyCode::Enter);
    let frames = talk.conn.heard().await;
    assert!(of(&frames, "convo.say").is_empty(), "{frames:?}");
    assert_eq!(of(&frames, "input")[0]["text"], json!("for the pane"));
    talk.app.paste("pasted");
    assert!(of(&talk.conn.heard().await, "input").is_empty());
    assert!(
        talk.reply_box().ends_with("\u{203a} pasted"),
        "{}",
        talk.reply_box()
    );
}

#[tokio::test]
async fn a_read_only_device_sends_nothing_and_a_demotion_gives_the_words_back() {
    let mut talk = Talk::with(json!(["workers"])).await;
    let sent = talk.send("use spaces").await;
    talk.told(vec![json!({ "t": "error", "code": "not_writer",
        "message": "this device is read-only", "pane": PANE })])
        .await;
    assert_eq!(waiting(&talk.screen()), 0);
    assert!(
        talk.reply_box().ends_with("\u{203a} use spaces"),
        "{}",
        talk.reply_box()
    );
    talk.told(vec![json!({ "t": "role", "role": "read-only" })]).await;
    hit(&mut talk.app, KeyCode::Enter);
    let frames = talk.conn.heard().await;
    assert!(of(&frames, "convo.say").is_empty(), "{frames:?}");

    talk.told(vec![json!({ "t": "role", "role": "full" })]).await;
    hit(&mut talk.app, KeyCode::Enter);
    let again = talk.conn.sent("convo.say").await;
    assert_eq!(again["text"], json!("use spaces"), "kept through the demotion");
    assert_eq!(again["id"], sent["id"], "one message, never delivered twice");
}

#[tokio::test]
async fn a_dropped_socket_keeps_what_was_handed_over_and_gives_back_what_was_not_answered() {
    let mut talk = Talk::with(json!(["workers"])).await;
    let handed = talk.send("use spaces").await;
    talk.told(vec![said(&handed["id"], true, None)]).await;
    let lost = talk.send("and the tests").await;
    talk.conn.close();
    pump(&mut talk.app, &mut talk.events, |e| {
        matches!(e, Event::Disconnected { .. })
    })
    .await;
    assert_eq!(waiting(&talk.screen()), 1);
    assert!(
        talk.reply_box().ends_with("\u{203a} and the tests"),
        "{}",
        talk.reply_box()
    );
    hit(&mut talk.app, KeyCode::Enter);
    assert!(
        talk.reply_box().ends_with("\u{203a} and the tests"),
        "a send with no socket keeps the words: {}",
        talk.reply_box()
    );

    talk.conn = talk.fake.accept().await;
    talk.conn
        .greet(json!([entry(PANE, Some("claude"), "working", true)]));
    pump(&mut talk.app, &mut talk.events, |e| {
        matches!(e, Event::Prefs { .. })
    })
    .await;
    let asked = talk.conn.sent("convo.sub").await;
    assert_eq!(
        asked["id"],
        json!(WORKER),
        "the new socket is told what is being read"
    );
    talk.app.absorb(&launched_page(
        PANE,
        WORKER,
        json!([
            spoke("m1", "use tabs"),
            turn("m2", "assistant", None, md("on it")),
            spoke("m4", "use spaces\n\nand the tests")
        ]),
    ));
    hit(&mut talk.app, KeyCode::Enter);
    let again = talk.conn.sent("convo.say").await;
    assert_eq!(again["text"], json!("and the tests"));
    assert_eq!(again["id"], lost["id"], "one message, never delivered twice");
    let screen = talk.screen();
    assert_eq!(waiting(&screen), 0, "{screen}");
}

#[tokio::test]
async fn the_tasks_sheet_opens_a_worker_to_talk_to() {
    let mut talk = Talk::with(json!(["workers"])).await;
    talk.esc();
    alt(&mut talk.app, 't');
    hit(&mut talk.app, KeyCode::Enter);
    let frames = talk.conn.heard().await;
    assert_eq!(of(&frames, "convo.sub")[0]["id"], json!(WORKER), "{frames:?}");
    assert!(
        talk.reply_box().contains("fix the parser"),
        "{}",
        talk.reply_box()
    );
    let sent = talk.send("use spaces").await;
    assert_eq!(sent["sub"], json!(WORKER));
}

#[tokio::test]
async fn a_question_opened_to_read_is_not_a_worker_and_a_clicked_answer_is_the_panes() {
    let mut talk = Talk::with(json!(["workers"])).await;
    talk.told(vec![
        json!({ "t": "pending", "pane": PANE, "question": "Run the tests?", "id": "q1",
        "context": "# The plan\n\nstep one\n\nstep two",
        "options": [{ "key": "1", "label": "Yes" }, { "key": "3", "label": "No, say why", "text": true }] }),
    ])
    .await;
    let _ = talk.screen();
    let chip = talk.app.layout.chips[0].rects[1];
    talk.app.clicked(Click::Answer {
        pane: PANE.to_string(),
        key: "3".to_string(),
        id: Some("q1".to_string()),
    });
    assert!(chip.width > 0);
    typed(&mut talk.app, "split it");
    assert!(talk.reply_box().contains("No, say why"), "{}", talk.reply_box());
    hit(&mut talk.app, KeyCode::Enter);
    let frames = talk.conn.heard().await;
    assert_eq!(of(&frames, "answer")[0]["text"], json!("split it"), "{frames:?}");
    assert!(of(&frames, "convo.say").is_empty(), "{frames:?}");
    assert!(talk.reply_box().contains(HEAD), "{}", talk.reply_box());

    alt(&mut talk.app, 'o');
    assert!(talk.reply_box().contains("type a reply"), "{}", talk.reply_box());
}
