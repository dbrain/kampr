//! docs/34's digest over a muffit session, whose transcript is the daemon's.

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
