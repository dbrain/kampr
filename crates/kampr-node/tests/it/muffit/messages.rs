//! A whole message carries its id and no carriage return: it is the daemon's to take, under that
//! id, whether the session is a pane of its own or the terminal running the TUI.

use super::fake::{Daemon, Fake, session, text};
use super::{Client, Harness, eventually, pane};
use serde_json::{Value, json};

impl Client {
    async fn message(&mut self, pane: &str, id: &str, text: &str) {
        self.send(json!({ "t": "input", "pane": pane, "id": id, "text": text }))
            .await;
    }

    /// What became of the message `id`, which only its own answer says.
    async fn stands(&mut self, pane: &str, id: &str) -> Value {
        let frame = self
            .frame(&format!("an answer to {id}"), |f| {
                f["t"] == "convo.input" && f["pane"] == pane && f["id"] == id
            })
            .await;
        frame["state"].clone()
    }

    async fn unqueue(&mut self, pane: &str, id: &str) -> Value {
        self.send(json!({ "t": "input.unqueue", "pane": pane, "id": id }))
            .await;
        self.stands(pane, id).await
    }
}

async fn sent(fake: &Daemon, n: usize) -> Vec<(Value, Value)> {
    eventually("the messages reach the daemon", || {
        let frames = fake.attach_frames("input");
        (frames.len() >= n).then(|| {
            frames
                .iter()
                .map(|f| (f["msg_id"].clone(), f["text"].clone()))
                .collect()
        })
    })
    .await
}

fn two_messages() -> Vec<(Value, Value)> {
    vec![
        (json!("m1"), json!("and the tests")),
        (json!("m2"), json!("then\nstop")),
    ]
}

#[tokio::test]
async fn a_message_sent_while_the_session_runs_goes_whole_and_under_its_own_id() {
    let fake = Fake::start(vec![session("s1", "running", Some("busy"))]).await;
    fake.set_transcript("s1", vec![text(1, "user", "hello")]);
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.watch(&id).await;
    client.convo(&id).await;
    client.message(&id, "m1", "and the tests").await;
    client.message(&id, "m2", "then\nstop").await;
    assert_eq!(sent(&fake, 2).await, two_messages());
    for message in ["m1", "m2"] {
        assert_eq!(client.stands(&id, message).await, "queued");
    }

    assert_eq!(client.unqueue(&id, "m2").await, "withdrawn");
    assert_eq!(client.unqueue(&id, "m2").await, "kept");
    assert_eq!(client.unqueue(&id, "never").await, "kept");
    assert_eq!(client.unqueue(&id, "m1").await, "withdrawn");
    assert!(
        !client
            .frames
            .iter()
            .any(|f| f["t"] == "convo.acted" && f["action"] == "queue.unqueue"),
        "a take-back was also said on the session sheet: {:?}",
        client.frames
    );
}

#[tokio::test]
async fn a_command_typed_as_a_message_is_done_with_and_never_queued() {
    let fake = Fake::start(vec![session("s1", "running", Some("busy"))]).await;
    fake.set_transcript("s1", vec![text(1, "user", "hello")]);
    fake.speak(308);
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.watch(&id).await;
    client.convo(&id).await;
    eventually("the node reads the catalog", || {
        fake.attach_frames("control")
            .iter()
            .any(|f| f["verb"] == "commands.list")
            .then_some(())
    })
    .await;
    client
        .frame("the catalog's actions", |f| {
            f["t"] == "convo.actions" && f.to_string().contains("mcp")
        })
        .await;
    client.message(&id, "m1", "/cost").await;
    assert_eq!(client.stands(&id, "m1").await, "done");
    assert!(fake.attach_frames("input").is_empty());
}

#[tokio::test]
async fn a_message_to_the_terminal_running_the_tui_is_the_session_s_and_not_typed_into_it() {
    let fake = Fake::start(vec![]).await;
    fake.set_transcript("t1", vec![text(1, "user", "hello")]);
    let h = Harness::start(&fake).await;
    let dir = tempfile::tempdir().unwrap();
    let mut client = h.client().await;
    let (terminal, pid) = client.terminal(dir.path()).await;
    let mut row = session("t1", "running", Some("from the tui"));
    row["clients"] = super::linked::tui(pid);
    fake.insert(row);
    client.pane(&terminal, |p| p["agent"] == "muffit").await;
    client.watch(&terminal).await;
    client.convo(&terminal).await;
    client.message(&terminal, "m1", "and the tests").await;
    client.message(&terminal, "m2", "then\nstop").await;
    assert_eq!(sent(&fake, 2).await, two_messages());
    assert_eq!(client.unqueue(&terminal, "never").await, "kept");
    for message in ["m1", "m2"] {
        assert_eq!(client.stands(&terminal, message).await, "queued");
        assert_eq!(client.unqueue(&terminal, message).await, "withdrawn");
    }
    assert_eq!(super::linked::typed(dir.path()), "");
}
