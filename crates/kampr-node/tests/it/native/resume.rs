//! `OSC 7577` over the wire (docs/25): what a boot left is listed by `native.resumable` and started
//! by `native.resume`, once. So is a shell that registered nothing, under `resume_shells`.

use super::*;

pub(super) const REPORT: &str = r#"
t=$(date +%s)
m=$(printf '%s:%s' "pid=$$:time=$t:argv=$ARGV" "$OSC7577_TOKEN" | sha256sum | cut -d' ' -f1)
printf '\033]7577;pid=%s:time=%s:argv=%s:mac=%s\033\\' $$ "$t" "$ARGV" "$m"
exec sleep 600
"#;

/// What a boot does to a node's sessions. The node is still up and may be writing in there.
fn boot_takes(root: &std::path::Path, gone: &std::path::Path) {
    kampr_testkit::stop_keepers(root);
    let deadline = std::time::Instant::now() + SOON;
    while let Err(e) = std::fs::remove_dir_all(gone) {
        assert!(std::time::Instant::now() < deadline, "{}: {e}", gone.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A node restarted after a boot that took the keeper of a session whose program registered
/// `sh -c "echo brought-back; …"` under the label `work`, and that record as the node lists it.
async fn left_by_a_boot() -> (Harness, Client, Value) {
    let mut h = Harness::start().await;
    let mut client = h.client().await;
    let argv = ["sh", "-c", "echo brought-back; exec sleep 600"]
        .map(|a| {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(a)
        })
        .join(",");
    let script = REPORT.replace("$ARGV", &argv);
    let id = client
        .create(&["sh", "-c", &script], json!({ "label": "work" }))
        .await;
    let state = h.home.as_ref().unwrap().path().join("state/resume");
    let local = id.rsplit_once("/n:").unwrap().1.to_string();
    let record = state.join(format!("{local}.json"));
    let deadline = std::time::Instant::now() + SOON;
    while !record.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "no record at {}",
            record.display()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(client);

    let root = h.root();
    boot_takes(&root, &root.join(&local));
    h = h.restart().await;
    let mut client = h.client().await;
    let listed = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    let records = listed["resumable"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"))
        .clone();
    assert_eq!(records.len(), 1, "{listed}");
    (h, client, records[0].clone())
}

#[tokio::test]
async fn a_command_a_program_registered_is_offered_after_a_boot_and_runs_once() {
    let (_h, mut client, record) = left_by_a_boot().await;
    assert_eq!(
        record["argv"],
        json!(["sh", "-c", "echo brought-back; exec sleep 600"])
    );
    assert_eq!(record["label"], "work");

    let ran = client
        .manage(json!({ "op": "native.resume", "node": NODE, "id": record["id"] }))
        .await;
    assert_eq!(ran["ok"], true, "{ran}");
    let pane = ran["id"].as_str().expect("the new pane").to_string();
    client.watch(&pane, false).await;
    client.shows(&pane, "brought-back").await;

    let again = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    assert_eq!(again["resumable"], json!([]), "{again}");
    let twice = client
        .manage(json!({ "op": "native.resume", "node": NODE, "id": record["id"] }))
        .await;
    assert_ne!(twice["ok"], true, "a record ran twice: {twice}");
}

/// The mark a client goes by to know that what it was told of a machine's offers is out of date.
fn mark(client: &mut Client) -> Option<u64> {
    client.nodes.get(NODE)?["resumes"].as_u64()
}

#[tokio::test]
async fn a_record_spent_on_one_device_is_news_to_every_other() {
    for op in ["native.resume", "native.resume.dismiss"] {
        let (h, mut client, record) = left_by_a_boot().await;
        let mut other = h.client().await;
        other.until("the offer in the herd", mark).await;
        let spent = client
            .manage(json!({ "op": op, "node": NODE, "id": record["id"] }))
            .await;
        assert_eq!(spent["ok"], true, "{spent}");
        other
            .until("the offer gone from the herd", |c| {
                mark(c).is_none().then_some(())
            })
            .await;
    }
}

#[tokio::test]
async fn a_dismissed_record_is_neither_offered_again_nor_run() {
    let (_h, mut client, record) = left_by_a_boot().await;
    let dismissed = client
        .manage(json!({ "op": "native.resume.dismiss", "node": NODE, "id": record["id"] }))
        .await;
    assert_eq!(dismissed["ok"], true, "{dismissed}");
    assert!(
        dismissed.get("id").is_none(),
        "a dismissal made a pane: {dismissed}"
    );

    let again = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    assert_eq!(again["resumable"], json!([]), "{again}");
    let ran = client
        .manage(json!({ "op": "native.resume", "node": NODE, "id": record["id"] }))
        .await;
    assert_ne!(ran["ok"], true, "a dismissed record ran: {ran}");
    let twice = client
        .manage(json!({ "op": "native.resume.dismiss", "node": NODE, "id": record["id"] }))
        .await;
    assert_ne!(twice["ok"], true, "{twice}");
}

#[tokio::test]
async fn a_shell_that_registered_nothing_is_offered_after_a_boot_and_returns_under_what_it_showed() {
    let mut h = Harness::start_with(Harness::home(), |c| c.native.resume_shells = true).await;
    let mut client = h.client().await;
    let cwd = h.home.as_ref().unwrap().path().canonicalize().unwrap();
    let id = client
        .create(
            &["bash", "--norc", "--noprofile", "-i"],
            json!({ "label": "work", "workspace": "My API", "cwd": cwd }),
        )
        .await;
    client.watch(&id, false).await;
    client.type_text(&id, "echo said-$((40+2))\r").await;
    client.shows(&id, "said-42").await;
    let local = id.rsplit_once("/n:").unwrap().1.to_string();
    let kept = h
        .home
        .as_ref()
        .unwrap()
        .path()
        .join(format!("state/resume/shells/{local}.json"));
    let deadline = std::time::Instant::now() + SOON;
    while !std::fs::read_to_string(&kept).is_ok_and(|k| k.contains("said-42")) {
        assert!(
            std::time::Instant::now() < deadline,
            "nothing at {}",
            kept.display()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(client);

    let root = h.root();
    boot_takes(&root, &root);
    h = h.restart_with(|c| c.native.resume_shells = true).await;
    let mut client = h.client().await;
    let listed = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    let record = &listed["resumable"][0];
    assert_eq!(record["id"], format!("{local}/shell"), "{listed}");
    assert_eq!(record["shell"], true, "{listed}");
    assert_eq!(record["label"], "work");
    assert_eq!(record["workspace"], "My API");
    assert_eq!(record["cwd"], json!(cwd));
    assert_eq!(
        record["argv"][0], "bash",
        "what a client older than `shell` shows"
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(
        now - record["ended"].as_u64().expect("when it ended") < 60,
        "{listed}"
    );

    let ran = client
        .manage(json!({ "op": "native.resume", "node": NODE, "id": record["id"] }))
        .await;
    assert_eq!(ran["ok"], true, "{ran}");
    let pane = ran["id"].as_str().expect("the new pane").to_string();
    client.watch(&pane, false).await;
    client.shows(&pane, "said-42").await;
    client.shows(&pane, " ──").await;
    client.type_text(&pane, "echo again-$((40+2))\r").await;
    client.shows(&pane, "again-42").await;
    let again = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    assert_eq!(again["resumable"], json!([]), "{again}");
    assert!(!kept.exists());
}

#[tokio::test]
async fn a_shell_is_kept_by_nobody_who_did_not_ask_and_one_kept_before_is_refused_by_name() {
    let mut h = Harness::start().await;
    let mut client = h.client().await;
    let id = client
        .create(
            &["bash", "--norc", "--noprofile", "-i"],
            json!({ "label": "work" }),
        )
        .await;
    client.watch(&id, false).await;
    client.type_text(&id, "echo said-$((40+2))\r").await;
    client.shows(&id, "said-42").await;
    let shells = h.home.as_ref().unwrap().path().join("state/resume/shells");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!shells.exists(), "a screen was kept on disk");
    drop(client);

    let root = h.root();
    boot_takes(&root, &root);
    std::fs::create_dir_all(&shells).unwrap();
    let local = id.rsplit_once("/n:").unwrap().1.to_string();
    std::fs::write(shells.join(format!("{local}.json")), "{}").unwrap();
    h = h.restart().await;
    assert!(!shells.exists(), "what an earlier run kept was left on disk");
    let mut client = h.client().await;
    let listed = client
        .manage(json!({ "op": "native.resumable", "node": NODE }))
        .await;
    assert_eq!(listed["resumable"], json!([]), "{listed}");
    for op in ["native.resume", "native.resume.dismiss"] {
        let refused = client
            .manage(json!({ "op": op, "node": NODE, "id": format!("{local}/shell") }))
            .await;
        assert_eq!(refused["code"], "bad_request", "{refused}");
        assert!(
            refused["message"]
                .as_str()
                .is_some_and(|m| m.contains("resume_shells")),
            "{refused}"
        );
    }
}
