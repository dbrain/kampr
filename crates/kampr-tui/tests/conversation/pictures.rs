//! Pictures in the reply box: each is handed to the node at once, stands in the box as a label, and
//! goes with the reply as what the node said to say for it.

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really a picture";

struct Box_ {
    app: App,
    conn: Conn,
    events: tokio::sync::broadcast::Receiver<Event>,
    _fake: Fake,
    dir: tempfile::TempDir,
}

impl Box_ {
    async fn open() -> Self {
        let mut fake = Fake::start().await;
        let client = Arc::new(fake.client());
        let mut events = client.events();
        let conn = fake.accept().await;
        conn.greet(json!([entry(PANE, Some("claude"), "idle", true)]));
        until(&mut events, |e| matches!(e, Event::Prefs { .. }).then_some(())).await;
        let app = showing_conversation(&client);
        Self {
            app,
            conn,
            events,
            _fake: fake,
            dir: tempfile::tempdir().expect("a dir"),
        }
    }

    fn drop_files(&mut self, names: &[&str]) {
        let paths: Vec<String> = names
            .iter()
            .map(|name| {
                let path = self.dir.path().join(format!("{name}.png"));
                std::fs::write(&path, PNG).expect("a picture on disk");
                format!("'{}'", path.display())
            })
            .collect();
        self.app.paste(&paths.join(" "));
    }

    async fn handed(&mut self) -> String {
        let frame = self.conn.sent("paste").await;
        assert_eq!(
            frame["typed"],
            json!(false),
            "nothing is typed at the pane: {frame}"
        );
        frame["id"].as_str().expect("an id").to_string()
    }

    async fn pump(&mut self, frame: Value) {
        self.conn.send(frame);
        pump(&mut self.app, &mut self.events, |e| {
            matches!(e, Event::Pasted(_) | Event::Error(_) | Event::ConvoUpdate { .. })
        })
        .await;
    }

    async fn landed(&mut self, id: &str, text: &str) {
        self.pump(json!({ "t": "pasted", "pane": PANE, "id": id, "path": text, "text": text }))
            .await;
    }

    fn words(&mut self, words: &str) {
        for c in words.chars() {
            self.hit(KeyCode::Char(c));
        }
    }

    fn hit(&mut self, code: KeyCode) {
        self.app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    async fn inputs(&mut self) -> Vec<Value> {
        self.conn
            .heard()
            .await
            .into_iter()
            .filter(|f| f["t"] == "input")
            .collect()
    }

    async fn texts(&mut self) -> Vec<String> {
        let inputs = self.inputs().await;
        inputs
            .iter()
            .map(|f| f["text"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn draft(&self) -> String {
        self.app.composer.text(PANE).to_string()
    }
}

#[tokio::test]
async fn several_pictures_go_with_one_reply_where_each_was_attached() {
    let mut b = Box_::open().await;
    b.words("compare");
    b.drop_files(&["before", "after"]);
    let (one, two) = (b.handed().await, b.handed().await);
    b.words("please");
    assert_eq!(b.draft(), "compare [image 1: before] [image 2: after] please");

    b.hit(KeyCode::Enter);
    assert!(b.inputs().await.is_empty(), "held until both have landed");
    b.landed(&two, "\u{1b}[200~/p/after.png\u{1b}[201~").await;
    b.hit(KeyCode::Enter);
    assert!(b.inputs().await.is_empty());
    assert_eq!(b.draft(), "compare [image 1: before] [image 2: after] please");

    b.landed(&one, "/p/before.png ").await;
    b.hit(KeyCode::Enter);
    assert_eq!(
        b.texts().await,
        [
            "compare /p/before.png \u{1b}[200~/p/after.png\u{1b}[201~ please",
            "\r"
        ]
    );
    assert!(b.draft().is_empty());
}

#[tokio::test]
async fn a_reply_of_several_lines_pastes_its_words_and_not_its_pictures() {
    let mut b = Box_::open().await;
    b.words("one");
    b.app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    b.drop_files(&["shot"]);
    let id = b.handed().await;
    b.landed(&id, "\u{1b}[200~/p/shot.png\u{1b}[201~").await;
    b.hit(KeyCode::Enter);
    let inputs = b.inputs().await;
    assert_eq!(inputs[0]["text"], json!("\u{1b}[200~one\n\u{1b}[201~"));
    assert_eq!(inputs[0]["paste"], json!(true));
    assert_eq!(inputs[1]["text"], json!("\u{1b}[200~/p/shot.png\u{1b}[201~"));
    assert!(inputs[1].get("paste").is_none());
    assert_eq!(inputs[2]["text"], json!("\r"));
}

#[tokio::test]
async fn one_backspace_takes_a_whole_picture_and_it_is_not_sent() {
    let mut b = Box_::open().await;
    b.drop_files(&["a", "b"]);
    let (one, two) = (b.handed().await, b.handed().await);
    b.landed(&one, "/p/a.png").await;
    b.landed(&two, "/p/b.png").await;
    b.hit(KeyCode::Backspace);
    b.hit(KeyCode::Backspace);
    assert_eq!(b.draft(), "[image 1: a] ");
    b.hit(KeyCode::Left);
    b.hit(KeyCode::Left);
    b.hit(KeyCode::Right);
    b.words("!");
    b.hit(KeyCode::Enter);
    assert_eq!(b.texts().await, ["/p/a.png!", "\r"]);
}

#[tokio::test]
async fn a_picture_the_node_will_not_take_leaves_the_box_and_says_why() {
    for refusal in [
        |id: &str| json!({ "t": "pasted", "pane": PANE, "id": id, "refused": "too large" }),
        |_: &str| json!({ "t": "error", "code": "node_offline", "message": "gone", "pane": PANE }),
    ] {
        let mut b = Box_::open().await;
        b.words("look");
        b.drop_files(&["shot"]);
        let id = b.handed().await;
        b.pump(refusal(&id)).await;
        assert_eq!(b.draft(), "look ");
        assert!(painted(&mut b.app, 140, 24).contains("[image 1: shot]"));
        b.hit(KeyCode::Enter);
        assert_eq!(b.texts().await, ["look", "\r"]);
    }
}

#[tokio::test]
async fn another_clients_answer_is_not_this_ones() {
    let mut b = Box_::open().await;
    b.drop_files(&["shot"]);
    b.handed().await;
    b.landed("somebody-else", "/p/theirs.png").await;
    b.hit(KeyCode::Enter);
    assert!(b.inputs().await.is_empty());
}

#[tokio::test]
async fn a_queued_message_taken_back_still_has_its_pictures() {
    let mut b = Box_::open().await;
    b.pump(json!({ "t": "convo.abilities", "pane": PANE, "abilities": { "input": ["images", "queuenext", "unqueue"] } })).await;
    b.words("see");
    b.drop_files(&["shot"]);
    let id = b.handed().await;
    b.landed(&id, "/p/shot.png ").await;
    b.hit(KeyCode::Enter);
    let sent = b.conn.sent("input").await;
    assert_eq!(sent["text"], json!("see /p/shot.png"));
    b.pump(json!({ "t": "convo.input", "pane": PANE, "id": sent["id"], "state": "withdrawn" }))
        .await;
    assert_eq!(b.draft(), "see [image 1: shot]");
    b.hit(KeyCode::Enter);
    assert_eq!(b.conn.sent("input").await["text"], json!("see /p/shot.png"));
}

#[tokio::test]
async fn a_conversation_that_takes_no_pictures_is_given_none() {
    let mut b = Box_::open().await;
    b.pump(json!({ "t": "convo.abilities", "pane": PANE, "abilities": { "input": ["queuenext"] } }))
        .await;
    b.drop_files(&["shot"]);
    assert!(b.conn.heard().await.iter().all(|f| f["t"] != "paste"));
    assert!(b.draft().is_empty());
}

#[tokio::test]
async fn pasted_text_is_the_reply_boxs_and_not_the_terminals_behind_it() {
    let mut b = Box_::open().await;
    b.app.paste("one\r\ntwo");
    assert!(b.inputs().await.is_empty());
    assert_eq!(b.draft(), "one\ntwo");
}
