//! Thinking reaches a client as a token count and a handle. Its words go only to one that opens it,
//! on the session's own conversation and on a worker's.

use serde_json::{Value, json};
use std::time::Duration;

use super::sources::{daemon, watched};
use super::{Client, Harness, eventually, pane};
use crate::muffit::fake::{Daemon, text};

const WORKER: &str = "s1.s1";

fn thinking(text: &str) -> Value {
    json!({ "type": "thinking", "text": text })
}

fn content(blocks: Value) -> Value {
    json!({ "type": "content", "blocks": blocks })
}

/// The session's own conversation, or the worker's.
#[derive(Clone, Copy, Debug)]
enum Whose {
    Session,
    Worker,
}

impl Whose {
    fn say(self, fake: &Daemon, blocks: Value) {
        match self {
            Whose::Session => fake.push(content(blocks)),
            Whose::Worker => fake.push_child(content(blocks)),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Whose::Session => "s1",
            Whose::Worker => WORKER,
        }
    }

    fn sub(self) -> Value {
        match self {
            Whose::Session => Value::Null,
            Whose::Worker => json!(WORKER),
        }
    }

    fn live(self) -> &'static str {
        match self {
            Whose::Session => "convo.live",
            Whose::Worker => "convo.sub.live",
        }
    }

    async fn opened(self, fake: &Daemon, client: &mut Client, id: &str) {
        let Whose::Worker = self else {
            return;
        };
        client
            .send(json!({ "t": "convo.sub", "pane": id, "id": WORKER }))
            .await;
        client
            .frame("the worker's page", |f| f["t"] == "convo" && f["sub"] == WORKER)
            .await;
        eventually("the worker is observed", || {
            fake.child_hellos()
                .iter()
                .any(|h| h["capabilities"].as_array().unwrap().contains(&json!("live")))
                .then_some(())
        })
        .await;
    }

    async fn think(self, client: &mut Client, id: &str, thought: &str, open: bool) {
        client
            .send(json!({ "t": "convo.think", "pane": id, "sub": self.sub(), "id": thought, "open": open }))
            .await;
    }

    async fn words(self, client: &mut Client, thought: &str, wanted: &str) -> Value {
        let sub = self.sub();
        client
            .frame(&format!("{self:?} {thought}: {wanted}"), |f| {
                f["t"] == "convo.thought" && f["id"] == thought && f["sub"] == sub && f["text"] == wanted
            })
            .await
    }
}

fn thoughts(client: &Client) -> usize {
    client.frames.iter().filter(|f| f["t"] == "convo.thought").count()
}

#[tokio::test]
async fn thinking_is_counted_for_everyone_and_worded_for_who_opens_it() {
    for whose in [Whose::Session, Whose::Worker] {
        let fake = daemon().await;
        fake.set_transcript(WORKER, vec![text(1, "user", "Find the leak")]);
        let (_h, mut client, id) = watched(&fake).await;
        whose.opened(&fake, &mut client, &id).await;

        let first = "a".repeat(440);
        whose.say(&fake, json!([thinking(&first)]));
        let live = client
            .frame("the thinking counted", |f| {
                f["t"] == whose.live() && f["live"]["thinking"] == 100
            })
            .await;
        assert_eq!(live["live"]["thought"], "live", "{live}");
        assert_eq!(live["live"]["text"], "", "{live}");
        assert_eq!(live["sub"], whose.sub(), "{live}");
        assert_eq!(thoughts(&client), 0, "nobody opened it: {:?}", client.frames);

        whose.think(&mut client, &id, "live", true).await;
        let held = whose.words(&mut client, "live", &first).await;
        assert_eq!(held["start"], true, "{held}");
        whose.say(&fake, json!([thinking(" so the socket")]));
        let more = whose.words(&mut client, "live", " so the socket").await;
        assert!(more["start"].is_null(), "{more}");

        whose.think(&mut client, &id, "live", false).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        whose.say(
            &fake,
            json!([thinking(" is never closed"), { "type": "text", "text": "Found it." }]),
        );
        client
            .frame("the reply after it", |f| {
                f["t"] == whose.live() && f["live"]["text"] == "Found it."
            })
            .await;
        assert!(
            !client.frames.iter().any(|f| f["text"] == " is never closed"),
            "it was closed"
        );
    }
}

#[tokio::test]
async fn recorded_thinking_is_a_block_whose_words_are_asked_for() {
    for whose in [Whose::Session, Whose::Worker] {
        let fake = daemon().await;
        fake.set_transcript(WORKER, vec![text(1, "user", "Find the leak")]);
        let (_h, mut client, id) = watched(&fake).await;
        whose.opened(&fake, &mut client, &id).await;
        whose.say(&fake, json!([thinking("Look at the socket.")]));
        client
            .frame("the live edge", |f| {
                f["t"] == whose.live() && f["live"]["thought"] == "live"
            })
            .await;
        fake.append(
            whose.id(),
            vec![json!({ "seq": 2, "role": "assistant", "blocks": [
                thinking("Look at the socket."), { "type": "text", "text": "Found it." } ] })],
        );
        whose.say(&fake, json!([{ "type": "recorded", "seq": 2 }]));
        let turn = client.turn("the recorded turn", |t| t["id"] == "m2").await;
        assert_eq!(turn["sub"], whose.sub(), "{turn}");
        assert_eq!(
            turn["turns"][0]["blocks"],
            json!([{ "b": "think", "id": "m2.0", "tokens": 5 }, { "b": "md", "text": "Found it." }])
        );
        client
            .frame("the live edge withdrawn", |f| {
                f["t"] == whose.live() && f["live"]["thinking"].is_null() && f["live"]["text"] == ""
            })
            .await;
        assert_eq!(thoughts(&client), 0, "{:?}", client.frames);

        whose.think(&mut client, &id, "m2.0", true).await;
        let words = whose.words(&mut client, "m2.0", "Look at the socket.").await;
        assert_eq!(words["start"], true, "{words}");
        whose.think(&mut client, &id, "m9.0", true).await;
        whose.words(&mut client, "m9.0", "").await;
    }
}

/// A muffit that streams nothing for a worker still has its recorded thinking, and a worker's row
/// does not say the pane itself is thinking.
#[tokio::test]
async fn a_workers_reply_is_never_the_sessions() {
    let fake = daemon().await;
    fake.set_transcript(WORKER, vec![text(1, "user", "Find the leak")]);
    let (_h, mut client, id) = watched(&fake).await;
    Whose::Worker.opened(&fake, &mut client, &id).await;
    client.frames.clear();
    Whose::Worker.say(&fake, json!([{ "type": "text", "text": "Found it." }]));
    client
        .frame("the worker's words", |f| {
            f["t"] == "convo.sub.live" && f["live"]["text"] == "Found it."
        })
        .await;
    assert!(
        !client.frames.iter().any(|f| f["t"] == "convo.live"),
        "{:?}",
        client.frames
    );
}

#[tokio::test]
async fn a_message_cut_for_its_length_is_given_whole_to_who_asks() {
    for whose in [Whose::Session, Whose::Worker] {
        let fake = daemon().await;
        let long = "w".repeat(300_000);
        fake.set_transcript("s1", vec![text(1, "user", "install ripgrep")]);
        fake.set_transcript(whose.id(), vec![text(1, "user", &long)]);
        let h = Harness::start(&fake).await;
        let mut client = h.client().await;
        let id = pane("s1");
        client.watch(&id).await;
        client.convo(&id).await;
        whose.opened(&fake, &mut client, &id).await;
        let sub = whose.sub();
        let mut whole = String::new();
        let mut at = json!(0);
        while !at.is_null() {
            client
                .send(
                    json!({ "t": "convo.whole", "pane": id, "sub": sub, "turn": "m1", "block": 0, "at": at }),
                )
                .await;
            let part = client
                .frame("a part", |f| {
                    f["t"] == "convo.piece" && f["at"] == at && f["sub"] == sub
                })
                .await;
            whole.push_str(part["text"].as_str().unwrap());
            at = part["next"].clone();
        }
        assert!(whole == long, "{whose:?}: {} bytes", whole.len());
    }
}
