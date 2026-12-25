//! docs/35's digest over a muffit session, whose transcript is the daemon's.

use super::*;

#[tokio::test]
async fn a_muffit_session_is_told_with_the_question_the_daemon_holds() {
    let mut row = session("s1", "waiting_user", Some("Tides"));
    row["question"] = json!({ "id": 4, "text": "Which harbour?", "options": ["North", "South"] });
    let fake = Fake::start(vec![row]).await;
    let stamped = |seq, role, words, at: u64| {
        let mut entry = text(seq, role, words);
        entry["time_unix_ms"] = json!(at * 1000);
        entry
    };
    fake.set_transcript(
        "s1",
        vec![
            stamped(1, "user", "Fix the tide tables", 1_000),
            stamped(
                2,
                "assistant",
                "Both harbours have tables, and only one can be the default.",
                1_600,
            ),
        ],
    );
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.pane(&id, |p| p["agent"] == "muffit").await;
    client
        .send(json!({ "t": "manage", "op": "away.digest", "node": NODE, "since": "900" }))
        .await;
    let told = client.frame("the digest", |f| f["t"] == "managed").await;
    let agent = &told["agents"][0];
    assert_eq!(agent["pane"], id, "{told}");
    assert_eq!(agent["state"], "asking", "{told}");
    assert_eq!(agent["question"], "Which harbour?", "{told}");
    assert_eq!(agent["asked"], "Fix the tide tables", "{told}");
    assert_eq!(agent["busy"], 600, "{told}");
}

/// The daemon's words change under the same newest entry, so the first ones are what was kept.
#[tokio::test]
async fn a_muffit_session_at_rest_is_told_from_what_was_kept() {
    let fake = Fake::start(vec![session("s1", "completed", Some("Tides"))]).await;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let said = |words: &str| {
        let entries = [
            (1, "user", "Fix the tide tables", 600),
            (2, "assistant", words, 300),
        ];
        entries.map(|(seq, role, words, ago)| {
            let mut entry = text(seq, role, words);
            entry["time_unix_ms"] = json!((now - ago) * 1000);
            entry
        })
    };
    fake.set_transcript("s1", said("The tide tables load again.").to_vec());
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.pane(&id, |p| p["agent"] == "muffit").await;
    for since in [now - 900, now - 400] {
        client
            .send(json!({ "t": "manage", "op": "away.digest", "node": NODE, "since": since.to_string() }))
            .await;
        let told = client.frame("the digest", |f| f["t"] == "managed").await;
        assert_eq!(told["agents"][0]["did"], "The tide tables load again.", "{told}");
        fake.set_transcript("s1", said("The harbour map draws once.").to_vec());
    }
}
