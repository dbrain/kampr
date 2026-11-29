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

    client
        .send(json!({ "t": "input.unqueue", "pane": id, "id": "m2" }))
        .await;
    eventually("the daemon is asked for the message back", || {
        fake.attach_frames("control")
            .iter()
            .any(|f| f["verb"] == "queue.unqueue" && f["args"]["msg_id"] == "m2")
            .then_some(())
    })
    .await;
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
    assert_eq!(super::linked::typed(dir.path()), "");
}
