//! docs/30 §5: what was said in a machine's conversations, live or past, and what is in the files of
//! the repositories its panes are in.

use super::*;
use kampr_auth::Role;
use std::process::Command;

const PAST: &str = "0b000000-0000-4000-8000-000000000001";
const OTHER: &str = "0b000000-0000-4000-8000-000000000002";
const OLD: &str = "0b000000-0000-4000-8000-000000000003";
const DAY: i64 = 86_400;

fn at(ago: i64) -> String {
    (time::OffsetDateTime::now_utc() - time::Duration::seconds(ago))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

fn user(uuid: &str, text: &str, ago: i64) -> Value {
    json!({ "type": "user", "uuid": uuid, "timestamp": at(ago), "cwd": "/u/demo",
            "message": { "role": "user", "content": text } })
}

fn agent(uuid: &str, content: Value, ago: i64) -> Value {
    json!({ "type": "assistant", "uuid": uuid, "timestamp": at(ago), "cwd": "/u/demo",
            "message": { "id": uuid, "role": "assistant", "content": content } })
}

fn project(home: &Path) -> PathBuf {
    home.join(".claude/projects/-u-demo")
}

pub(crate) fn transcript(home: &Path, session: &str, records: &[Value]) {
    let project = project(home);
    std::fs::create_dir_all(&project).unwrap();
    let lines: String = records.iter().map(|r| format!("{r}\n")).collect();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(project.join(format!("{session}.jsonl")))
        .unwrap();
    std::io::Write::write_all(&mut file, lines.as_bytes()).unwrap();
}

fn past(home: &Path) {
    transcript(
        home,
        PAST,
        &[
            user("u1", "Why is the relay so slow?", 40 * DAY),
            agent(
                "a1",
                json!([
                    { "type": "text", "text": "The relay copies every frame twice." },
                    { "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "wc -l relay.rs" } },
                ]),
                40 * DAY,
            ),
            json!({ "type": "user", "uuid": "u2", "timestamp": at(40 * DAY), "message": { "role": "user",
                "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "relay-only-printed" }] } }),
        ],
    );
}

async fn convos(client: &mut Client, query: &str) -> Value {
    client
        .manage(json!({ "op": "search.convos", "node": NODE, "query": query, "ask": "box" }))
        .await
}

fn lines(found: &Value) -> Vec<&str> {
    let hits = found["hits"].as_array().unwrap_or_else(|| panic!("{found}"));
    hits.iter().map(|h| h["line"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn a_past_conversation_is_found_by_what_was_said_and_opens_to_read() {
    let home = Harness::home();
    past(home.path());
    let h = Harness::start_with(home, |_| {}).await;
    let mut client = h.client_as(Role::Readonly).await;

    let printed = convos(&mut client, "relay-only-printed").await;
    assert_eq!(
        (&printed["ok"], &printed["total"]),
        (&json!(true), &json!(0)),
        "{printed}"
    );

    let found = convos(&mut client, "every FRAME").await;
    let hit = &found["hits"][0];
    assert_eq!(hit["line"], "The relay copies every frame twice.", "{found}");
    assert_eq!(
        (&hit["ended"], &hit["agent"]),
        (&json!(true), &json!("claude")),
        "{found}"
    );
    assert_eq!(
        (&hit["cwd"], &hit["title"]),
        (&json!("/u/demo"), &json!("Why is the relay so slow?"))
    );
    let pane = hit["pane"].as_str().unwrap().to_string();
    assert!(pane.starts_with(&format!("{NODE}/past:")), "{pane}");

    client
        .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    let page = client.reply("convo").await;
    let turns = page["turns"].as_array().unwrap();
    assert!(turns.iter().any(|t| t["id"] == hit["turn"]), "{page}");
    client
        .send(json!({ "t": "convo.find", "pane": pane, "query": "copies" }))
        .await;
    let inside = client.reply("convo.find").await;
    assert_eq!(inside["matches"][0]["turn"], hit["turn"], "{inside}");
}

#[tokio::test]
async fn a_pane_id_that_is_no_conversation_here_opens_nothing() {
    let home = Harness::home();
    past(home.path());
    std::fs::write(home.path().join(".claude/secret.jsonl"), "{}\n").unwrap();
    let h = Harness::start_with(home, |_| {}).await;
    let mut client = h.client().await;
    let named = |path: &str| {
        let sub = kampr_journal::SubRef {
            agent: "claude".into(),
            path: path.into(),
        };
        format!("{NODE}/past:{}", sub.encode())
    };
    for pane in [
        named("secret.jsonl"),
        named("../state/audit.jsonl"),
        format!("{NODE}/past:nonsense"),
    ] {
        client
            .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
            .await;
        let refused = client.reply("error").await;
        assert_eq!(refused["pane"], pane, "{refused}");
    }
}

#[tokio::test]
async fn recent_comes_before_old_and_a_phrase_before_its_words_apart() {
    let home = Harness::home();
    past(home.path());
    transcript(
        home.path(),
        OTHER,
        &[
            user("n1", "tidy the docs", 300),
            agent(
                "n2",
                json!([{ "type": "text", "text": "so slow going: the relay is fine" }]),
                200,
            ),
            agent(
                "n3",
                json!([{ "type": "text", "text": "the relay so slow it stalls" }]),
                250,
            ),
        ],
    );
    transcript(
        home.path(),
        OLD,
        &[user("o1", "relay so slow last month", 40 * DAY)],
    );
    std::fs::File::options()
        .append(true)
        .open(project(home.path()).join(format!("{OLD}.jsonl")))
        .and_then(|f| f.set_modified(std::time::SystemTime::now() - Duration::from_secs(40 * DAY as u64)))
        .unwrap();
    let h = Harness::start_with(home, |_| {}).await;
    let mut client = h.client().await;
    let found = convos(&mut client, "relay so slow").await;
    assert_eq!(
        lines(&found),
        [
            "Why is the relay so slow?",
            "the relay so slow it stalls",
            "so slow going: the relay is fine",
            "relay so slow last month"
        ],
        "{found}"
    );
    assert_eq!(
        found["hits"][0]["turn"], "u1",
        "a title opens where it was said: {found}"
    );
    assert_eq!(convos(&mut client, "  ").await["hits"], json!([]));
}

#[tokio::test]
async fn what_was_read_is_kept_and_only_what_moved_is_read_again() {
    let home = Harness::home();
    past(home.path());
    let h = Harness::start_with(home, |_| {}).await;
    let mut client = h.client().await;
    assert_eq!(convos(&mut client, "copies").await["total"], 1);
    let kept = h.home.as_ref().unwrap().path().join("state/search");
    let files: Vec<PathBuf> = std::fs::read_dir(&kept)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&files[0]).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let raw = std::fs::read_to_string(&files[0]).unwrap();
    std::fs::write(&files[0], raw.replace("copies", "duplicates")).unwrap();
    drop(client);
    let h = h.restart().await;
    let mut client = h.client().await;
    assert_eq!(
        convos(&mut client, "duplicates").await["total"],
        1,
        "read from what was kept"
    );
    drop(client);

    let home = h.home.as_ref().unwrap().path().to_path_buf();
    transcript(&home, PAST, &[user("u9", "and the relay copies again", 5)]);
    let h = h.restart().await;
    let mut client = h.client().await;
    let grown = convos(&mut client, "copies").await;
    assert_eq!(
        grown["total"], 2,
        "a transcript that moved is read again: {grown}"
    );
    std::fs::remove_file(home.join(format!(".claude/projects/-u-demo/{PAST}.jsonl"))).unwrap();
    assert_eq!(convos(&mut client, "copies").await["total"], 0);
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

async fn files(client: &mut Client, query: &str) -> Value {
    client
        .manage(json!({ "op": "search.files", "node": NODE, "query": query }))
        .await
}

#[tokio::test]
async fn files_are_searched_by_name_and_by_line_in_the_repositories_panes_are_in() {
    let h = Harness::start().await;
    let work = h.work().canonicalize().unwrap();
    git(&work, &["init", "-q"]);
    for (path, text) in [
        (".gitignore", "built/\n"),
        ("src/relay.rs", "fn one() {}\n    let Needle_a = 1;\n"),
        ("src/needle.rs", "fn two() {}\n"),
        ("built/out.rs", "needle_a\n"),
    ] {
        let path = work.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-qm", "first"]);
    std::fs::write(work.join("new.txt"), "a needle_a not yet added\n").unwrap();

    let mut client = h.client().await;
    let nowhere = files(&mut client, "needle").await;
    assert_eq!(nowhere["total"], 0, "no pane is in a repository: {nowhere}");
    let id = client
        .create(&["cat"], json!({ "cwd": work.join("src").display().to_string() }))
        .await;
    client.pane(&id, |p| p["cwd"].is_string()).await;

    let found = files(&mut client, "needle").await;
    let hits = found["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 3, "{found}");
    assert_eq!(
        (&hits[0]["title"], &hits[0]["row"]),
        (&json!("src/needle.rs"), &Value::Null),
        "{found}"
    );
    let line = hits.iter().find(|h| h["title"] == "src/relay.rs").unwrap();
    assert_eq!(
        (&line["row"], &line["line"]),
        (&json!(2), &json!("let Needle_a = 1;")),
        "{found}"
    );
    assert_eq!(line["path"], work.join("src/relay.rs").display().to_string());

    let both = files(&mut client, "= let").await;
    assert_eq!(lines(&both), ["let Needle_a = 1;"], "{both}");
    assert_eq!(files(&mut client, "-needle").await["total"], 0);

    let mut reader = h.client_as(Role::Readonly).await;
    let refused = files(&mut reader, "needle").await;
    assert_eq!(
        refused["ok"],
        json!(false),
        "files are for a device that may type: {refused}"
    );
}

#[tokio::test]
async fn a_node_offers_each_search_and_one_turned_off_is_refused() {
    let ops = |c: &mut Client| Some(c.nodes.get(NODE)?["ops"].to_string());
    let h = Harness::start().await;
    let mut client = h.client().await;
    let offered = client.until("the node", ops).await;
    assert!(
        offered.contains("search.convos") && offered.contains("search.files"),
        "{offered}"
    );

    let off = |c: &mut Config| {
        c.search.conversations = false;
        c.search.files = false;
    };
    let h = Harness::start_with(Harness::home(), off).await;
    let mut client = h.client().await;
    let offered = client.until("the node", ops).await;
    assert!(!offered.contains("search."), "{offered}");
    assert_eq!(convos(&mut client, "any").await["ok"], json!(false));
    assert_eq!(files(&mut client, "any").await["ok"], json!(false));
}
