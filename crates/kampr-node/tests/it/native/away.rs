//! docs/35's ops over the wire: what a terminal Claude did since a moment, told from its transcript,
//! and the same told by a stand-in for the model it asks.

use super::convo::Claude;
use super::*;

const LATER: i64 = 60;

/// Answers as `claude -p --output-format stream-json` does (2.1.357), and keeps what it was asked.
const MODEL: &str = r#"#!/bin/sh
here=$(dirname "$0")
printf '%s\n' "$*" >> "$here/asked"
cat >> "$here/asked"
echo '{"type":"system","subtype":"init","apiKeySource":"none","model":"claude-haiku-5-5"}'
echo '{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.002,"result":"It fixed the tide tables.","usage":{"input_tokens":900,"output_tokens":40}}'
"#;

fn model(home: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = home.join("model-claude");
    std::fs::write(&path, MODEL).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn git(dir: &Path, args: &[&str]) {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// A Claude that was asked something, edited a file, committed another and answered.
async fn worked(status: Option<&str>) -> (Claude, i64) {
    let claude = Claude::start_tweaked(|home, config| {
        config.claude.binary = model(home).display().to_string();
    })
    .await;
    if let Some(status) = status {
        says(&claude, status);
    }
    let work = claude.h.work().canonicalize().unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "The tide tables load again",
        ],
    );
    let since = now() + 5;
    let edited = work.join("src/tide.rs").display().to_string();
    for record in [
        json!({ "type": "user", "message": { "role": "user", "content": "Fix the tide tables" } }),
        json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": "t1", "name": "Edit",
              "input": { "file_path": edited, "old_string": "a", "new_string": "b\nc" } },
        ] } }),
        json!({ "type": "user", "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": "t1", "content": "ok" },
        ] }, "toolUseResult": { "filePath": edited, "structuredPatch": [
            { "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": ["-a", "+b", "+c"] },
        ] } }),
        json!({ "type": "assistant", "message": { "content": [
            { "type": "text", "text": "**The tide tables load again.**\n\nPR: https://github.com/a/b/pull/7\n\nShall I merge it?" },
        ] } }),
    ]
    .into_iter()
    .enumerate()
    .map(|(at, mut record)| {
        let stamp = time::OffsetDateTime::from_unix_timestamp(since + LATER + at as i64 * 30).unwrap();
        record["uuid"] = json!(format!("w{at}"));
        record["cwd"] = json!(work.display().to_string());
        record["timestamp"] = json!(stamp.format(&time::format_description::well_known::Rfc3339).unwrap());
        record
    }) {
        claude.append(super::convo::FIRST, &format!("{record}\n"));
    }
    let last = Duration::from_secs((since + 2 * LATER) as u64);
    claude.written_at(super::convo::FIRST, std::time::UNIX_EPOCH + last);
    (claude, since)
}

/// Other words of the same length, leaving the file as it was by everything a look can tell.
fn reworded(transcript: &Path) {
    let written = transcript.metadata().unwrap().modified().unwrap();
    let text = std::fs::read_to_string(transcript).unwrap();
    assert!(text.contains("load again"));
    std::fs::write(transcript, text.replace("load again", "never load")).unwrap();
    let file = std::fs::File::options().append(true).open(transcript).unwrap();
    file.set_modified(written).unwrap();
}

/// The status Claude's own marker names.
fn says(claude: &Claude, status: &str) {
    let dir = claude.h.home.as_ref().unwrap().path().join(".claude/sessions");
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let mut marker: Value = serde_json::from_slice(&std::fs::read(entry.path()).unwrap()).unwrap();
        marker["status"] = json!(status);
        std::fs::write(entry.path(), marker.to_string()).unwrap();
    }
}

fn state(h: &Harness) -> PathBuf {
    h.home.as_ref().unwrap().path().join("state/away")
}

async fn written_down(dir: &Path, words: &str) {
    let started = std::time::Instant::now();
    loop {
        let kept = std::fs::read_dir(dir).into_iter().flatten().flatten();
        if kept
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .any(|text| text.contains(words))
        {
            return;
        }
        assert!(started.elapsed() < SOON, "never written to {}", dir.display());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn digest(client: &mut Client, since: i64) -> Value {
    client
        .manage(json!({ "op": "away.digest", "node": NODE, "since": since.to_string() }))
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_device_is_told_what_an_agent_did_since_it_looked() {
    let (claude, since) = worked(None).await;
    let mut reader = claude.h.client_as(Role::Readonly).await;
    let told = digest(&mut reader, since).await;
    assert_eq!(told["ok"], json!(true), "{told}");
    let agent = &told["agents"][0];
    assert_eq!(agent["pane"], claude.pane, "{told}");
    assert_eq!(agent["state"], "finished", "{told}");
    assert_eq!(agent["asked"], "Fix the tide tables", "{told}");
    assert_eq!(agent["did"], "The tide tables load again.", "{told}");
    assert_eq!(agent["busy"], 90, "{told}");
    assert_eq!(agent["files"][0]["path"], "src/tide.rs", "{told}");
    assert_eq!(
        agent["links"][0]["url"], "https://github.com/a/b/pull/7",
        "{told}"
    );
    assert_eq!(agent["repo"]["branch"], "main", "{told}");
    assert_eq!(
        agent["repo"]["committed"], 0,
        "the commit was before they left: {told}"
    );

    let earlier = digest(&mut reader, since - 600).await;
    let repo = &earlier["agents"][0]["repo"];
    assert_eq!(
        repo["commits"],
        json!(["The tide tables load again"]),
        "{earlier}"
    );

    let nothing = digest(&mut reader, since + 600).await;
    assert_eq!(nothing["agents"], json!([]), "{nothing}");
    let unsaid = reader.manage(json!({ "op": "away.digest", "node": NODE })).await;
    assert_eq!(unsaid["ok"], json!(false), "{unsaid}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_is_asked_for_once_and_costs_what_it_says() {
    let (claude, since) = worked(None).await;
    let mut client = claude.h.client().await;
    client
        .until("the node to offer a summary", |c| {
            let node = c.nodes.get(NODE)?;
            let ops = node["ops"].as_array()?;
            ops.iter().any(|op| op == "away.summary").then_some(())
        })
        .await;
    let ask = json!({ "op": "away.summary", "at": claude.pane, "since": since.to_string() });

    let mut reader = claude.h.client_as(Role::Readonly).await;
    let refused = reader.manage(ask.clone()).await;
    assert_eq!(
        refused["ok"],
        json!(false),
        "a summary spends the plan's usage: {refused}"
    );

    for _ in 0..2 {
        let ack = client.manage(ask.clone()).await;
        assert_eq!(ack["ok"], json!(true), "{ack}");
        assert_eq!(
            ack["summary"],
            json!({ "text": "It fixed the tide tables.", "model": "claude-haiku-5-5", "usd": 0.002,
                    "tokens_in": 900, "tokens_out": 40 })
        );
    }
    let told = digest(&mut client, since).await;
    assert_eq!(
        told["agents"][0]["summary"]["text"], "It fixed the tide tables.",
        "{told}"
    );

    let asked = std::fs::read_to_string(claude.h.home.as_ref().unwrap().path().join("asked")).unwrap();
    assert_eq!(asked.matches("--model haiku").count(), 1, "asked twice: {asked}");
    assert!(asked.contains("--no-session-persistence"), "{asked}");
    assert!(asked.contains("PERSON: Fix the tide tables"), "{asked}");
}

/// The transcript says something else by the time it is asked about, so an answer in the first words
/// is one that did not open it.
#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_did_is_ready_as_it_stops_and_after_a_restart_without_its_transcript() {
    let (claude, since) = worked(Some("busy")).await;
    let transcript = claude.transcript(super::convo::FIRST);
    let mut client = claude.h.client().await;
    client
        .pane(&claude.pane, |p| p["agent_status"] == "working")
        .await;
    says(&claude, "idle");
    client
        .pane(&claude.pane, |p| p["agent_status"] != "working")
        .await;
    written_down(&state(&claude.h), "The tide tables load again.").await;
    reworded(&transcript);

    let pane = claude.pane.clone();
    let mut h = claude.h;
    for restarted in [false, true] {
        if restarted {
            drop(client);
            h = h.restart().await;
            client = h.client().await;
            client
                .pane(&pane, |p| {
                    p["agent"] == "claude" && p["has_conversation"] == json!(true)
                })
                .await;
        }
        for (window, busy, changed) in [(since, 90, 1), (since + LATER + 40, 50, 0)] {
            let told = digest(&mut client, window).await;
            let agent = &told["agents"][0];
            assert_eq!(agent["did"], "The tide tables load again.", "{told}");
            assert_eq!(
                (&agent["busy"], &agent["changed"]),
                (&json!(busy), &json!(changed)),
                "{told}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_working_agent_is_told_up_to_the_last_thing_it_wrote() {
    let (claude, since) = worked(Some("busy")).await;
    let mut client = claude.h.client().await;
    client
        .pane(&claude.pane, |p| p["agent_status"] == "working")
        .await;
    for (at, words) in [
        (200, "The harbour map draws once."),
        (260, "The harbour map is cached."),
    ] {
        let told = digest(&mut client, since).await;
        assert_ne!(told["agents"][0]["did"], words, "{told}");
        let stamp = time::OffsetDateTime::from_unix_timestamp(since + at).unwrap();
        let record = json!({ "type": "assistant", "uuid": format!("m{at}"),
            "timestamp": stamp.format(&time::format_description::well_known::Rfc3339).unwrap(),
            "message": { "content": [{ "type": "text", "text": words }] } });
        claude.append(super::convo::FIRST, &format!("{record}\n"));
        let written = Duration::from_secs((since + at) as u64);
        claude.written_at(super::convo::FIRST, std::time::UNIX_EPOCH + written);
        let told = digest(&mut client, since).await;
        assert_eq!(told["agents"][0]["state"], "working", "{told}");
        assert_eq!(told["agents"][0]["did"], words, "{told}");
    }
}
