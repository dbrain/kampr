//! docs/30: an ended Kampr session leaves the herd and keeps its output in the archive, where
//! `history.list` lists it, `history.search` finds what it printed, and its pane id still watches.

use super::*;
use std::time::Instant;

fn merged(mut op: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().into_iter().flatten() {
        op[k] = v.clone();
    }
    op
}

pub(crate) async fn history(client: &mut Client, extra: Value) -> Value {
    let ack = client
        .manage(merged(json!({ "op": "history.list", "node": NODE }), extra))
        .await;
    assert_eq!(ack["ok"], json!(true), "{ack}");
    ack
}

fn entry(listed: &Value, id: &str) -> Option<Value> {
    listed["history"]
        .as_array()?
        .iter()
        .find(|e| e["id"] == id)
        .cloned()
}

pub(crate) async fn archived(client: &mut Client, id: &str) -> Value {
    let deadline = Instant::now() + SOON;
    loop {
        let listed = history(client, json!({})).await;
        if let Some(found) = entry(&listed, id) {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "{id} never reached the history: {listed}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn search(client: &mut Client, query: &str, extra: Value) -> Value {
    client
        .manage(merged(
            json!({ "op": "history.search", "node": NODE, "query": query }),
            extra,
        ))
        .await
}

fn history_dir(h: &Harness) -> PathBuf {
    h.home.as_ref().expect("a home").path().join("state/history")
}

/// What a session that printed `said` and then waited leaves behind once it is told to end.
async fn ended(client: &mut Client, said: &str) -> String {
    let line = format!("echo {said}; read x; exit 2");
    let id = client.create(&["sh", "-c", &line], json!({})).await;
    client.watch(&id, false).await;
    client.shows(&id, said).await;
    client.type_text(&id, "\r").await;
    client.gone(&id).await;
    id
}

async fn agent(h: &Harness) -> Client {
    let client = h
        .client_labelled(kampr_auth::Role::Agent, Some("~%2Fdev%2Fkampr"))
        .await;
    let store = h.node.auth.store();
    let devices = store.devices().await.expect("the devices");
    let grant = devices
        .iter()
        .find(|d| d.role == kampr_auth::Role::Agent)
        .expect("an agent");
    store
        .set_grant_mode(&grant.id, kampr_auth::grants::Mode::Yolo, kampr_auth::now())
        .await
        .expect("a mode");
    client
}

async fn run(client: &mut Client, command: &str, extra: Value) -> String {
    let ack = client
        .manage(merged(
            json!({ "op": "fleet.run", "node": NODE, "cohort": "c", "command": command }),
            extra,
        ))
        .await;
    assert_eq!(ack["ok"], json!(true), "{ack}");
    ack["id"].as_str().expect("an id").to_string()
}

/// The report: a shell left with ctrl+d stayed in the list as `exited 127`, because its code is
/// its last command's.
#[tokio::test]
async fn a_shell_left_with_ctrl_d_leaves_the_herd_with_its_code_in_history() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client.create(&["sh"], json!({})).await;
    client.watch(&id, false).await;
    client.type_text(&id, "no-such-command-kampr\r").await;
    client.shows(&id, "not found").await;
    client.type_text(&id, "\u{4}").await;
    client.gone(&id).await;
    assert!(removed(session_of(&h.root(), &id).path()));

    let found = archived(&mut client, &id).await;
    assert_eq!(found["exit"], json!({ "code": 127 }), "{found}");
    assert_eq!(found["node_id"], NODE, "{found}");
    assert_eq!(found["kind"], "native", "{found}");
    assert!(
        found.get("command").is_none(),
        "a command line is off the wire unless [naming] send_argv says: {found}"
    );
}

#[tokio::test]
async fn a_session_closed_on_purpose_is_in_history() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client.create(&["cat"], json!({})).await;
    let closed = client.manage(json!({ "op": "native.close", "at": id })).await;
    assert_eq!(closed["ok"], json!(true), "{closed}");
    client.gone(&id).await;
    let found = archived(&mut client, &id).await;
    assert!(found["exit"].is_object(), "{found}");
    assert!(
        found["ended_unix"].as_u64() >= found["started_unix"].as_u64(),
        "{found}"
    );
}

#[tokio::test]
async fn an_archived_session_is_watched_and_searched_under_the_id_it_had() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let line = "echo archived-marker; seq 1 300; read x";
    let id = client.create(&["sh", "-c", line], json!({})).await;
    client.watch(&id, false).await;
    client.shows(&id, "300").await;
    client.type_text(&id, "\r").await;
    client.gone(&id).await;
    archived(&mut client, &id).await;
    drop(client);

    let mut client = h.client().await;
    client.watch(&id, true).await;
    client.shows(&id, "299").await;
    client
        .send(json!({ "t": "find", "pane": id, "query": "archived-marker" }))
        .await;
    let found = client.reply("find").await;
    assert_eq!(found["total"], json!(1), "{found}");

    client.type_text(&id, "more\r").await;
    let refused = client
        .until("the input refused", |c| {
            c.others
                .iter()
                .find(|v| v["t"] == "error" && v["pane"] == id)
                .cloned()
        })
        .await;
    assert!(
        refused["message"].as_str().is_some_and(|m| m.contains("ended")),
        "{refused}"
    );
}

/// The first look at an ended session replays its log, and a search that arrived with it was answered
/// from the half-read screen: picking an In output hit, or `kampr_grep` on a run that had left the
/// herd, found nothing under load.
#[tokio::test]
async fn a_search_that_wakes_an_archived_session_waits_for_its_replay() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let line = "seq 1 200000; echo replayed-to-the-end; read x";
    let id = client.create(&["sh", "-c", line], json!({})).await;
    client.watch(&id, false).await;
    client.shows(&id, "replayed-to-the-end").await;
    client.type_text(&id, "\r").await;
    client.gone(&id).await;
    archived(&mut client, &id).await;
    drop(client);

    let mut client = h.client().await;
    client
        .send(json!({ "t": "find", "pane": id, "query": "replayed-to-the-end" }))
        .await;
    let found = client.reply("find").await;
    assert_eq!(found["total"], json!(1), "{found}");
}

/// An agent's run stays long enough for a `kampr_run` still waiting on it to read its end, then goes.
#[tokio::test]
async fn an_agents_run_lingers_after_it_exits_and_then_leaves_for_history() {
    // An end is kept to the second, so up to one of these is already gone when it is seen.
    let h = Harness::start_with(Harness::home(), |c| c.history.linger_secs = 3).await;
    let mut client = h.client().await;
    let mut agent = agent(&h).await;
    let id = run(&mut agent, "echo the agent ran this", json!({})).await;
    client.pane(&id, |p| p["fleet"]["state"] == "exited").await;
    let exited = Instant::now();
    client.gone(&id).await;
    assert!(
        exited.elapsed() > Duration::from_millis(1000),
        "{:?}",
        exited.elapsed()
    );
    let found = archived(&mut client, &id).await;
    assert_eq!(found["kind"], "fleet", "{found}");
    assert_eq!(found["grant"], DEVICE, "{found}");
    assert_eq!(found["agent_label"], "~/dev/kampr", "{found}");
    assert_eq!(found["command"], "echo the agent ran this", "{found}");
    assert_eq!(found["exit"], json!({ "code": 0 }), "{found}");
}

#[tokio::test]
async fn a_board_run_stays_until_it_is_forgotten_and_then_is_in_history() {
    let h = Harness::start_with(Harness::home(), |c| c.history.linger_secs = 1).await;
    let mut client = h.client().await;
    let id = run(&mut client, "echo on the board", json!({})).await;
    client.pane(&id, |p| p["fleet"]["state"] == "exited").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    client.pane(&id, |_| true).await;
    assert!(entry(&history(&mut client, json!({})).await, &id).is_none());

    let forgot = client.manage(json!({ "op": "fleet.forget", "at": id })).await;
    assert_eq!(forgot["ok"], json!(true), "{forgot}");
    client.gone(&id).await;
    let found = archived(&mut client, &id).await;
    assert!(found.get("grant").is_none(), "{found}");
}

#[tokio::test]
async fn with_history_off_an_ended_session_is_deleted_and_nothing_is_kept() {
    let h = Harness::start_with(Harness::home(), |c| c.history.keep = false).await;
    let mut client = h.client().await;
    let id = ended(&mut client, "kept-nowhere").await;
    assert!(removed(session_of(&h.root(), &id).path()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(history(&mut client, json!({})).await["history"], json!([]));
    let kept = std::fs::read_dir(history_dir(&h)).map_or(0, |d| d.count());
    assert_eq!(kept, 0);
}

fn planted(dir: &Path, sid: &str, ended_unix: u64, bytes: usize) {
    let at = dir.join(sid);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("log.00000000000000000000"), vec![b'x'; bytes]).unwrap();
    let record = json!({
        "id": format!("n:{sid}"), "session": sid, "kind": "native", "command": "sh",
        "tags": [], "started_unix": ended_unix - 10, "ended_unix": ended_unix, "exit": { "code": 0 },
        "bytes": bytes,
    });
    std::fs::write(at.join("record.json"), record.to_string()).unwrap();
}

/// Oldest first, until the archive is under its size and nothing in it is past its age.
#[tokio::test]
async fn the_archive_is_pruned_oldest_first_at_start_and_on_every_archive() {
    let home = Harness::home();
    let dir = home.path().join("state/history");
    kampr_keep::make_private_dir(&dir).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    planted(&dir, "01aaaaaaaaaaaaaaaaaaaaaaaa", now - 40 * 86_400, 10);
    planted(&dir, "01bbbbbbbbbbbbbbbbbbbbbbbb", now - 300, 400_000);
    planted(&dir, "01cccccccccccccccccccccccc", now - 200, 400_000);
    planted(&dir, "01dddddddddddddddddddddddd", now - 100, 400_000);
    let h = Harness::start_with(home, |c| c.history.max_size_mb = 1).await;
    let mut client = h.client().await;
    let listed = history(&mut client, json!({})).await;
    let ids: Vec<&str> = listed["history"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["session"].as_str())
        .collect();
    assert_eq!(
        ids,
        ["01dddddddddddddddddddddddd", "01cccccccccccccccccccccccc"],
        "{listed}"
    );

    let id = client
        .create(&["sh", "-c", "seq 1 60000; read x"], json!({}))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "60000").await;
    client.type_text(&id, "\r").await;
    client.gone(&id).await;
    archived(&mut client, &id).await;
    assert!(removed(&dir.join("01cccccccccccccccccccccccc")));
    assert!(dir.join("01dddddddddddddddddddddddd").exists());
}

#[tokio::test]
async fn history_list_matches_a_query_and_pages_by_ended_time() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let first = ended(&mut client, "first-of-two").await;
    archived(&mut client, &first).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let second = client
        .create(&["sh", "-c", "read x"], json!({ "label": "deploy-step" }))
        .await;
    client.watch(&second, false).await;
    client.pane(&second, |p| p["cmd"].is_null()).await;
    client.type_text(&second, "\r").await;
    client.gone(&second).await;
    let newest = archived(&mut client, &second).await;
    assert_eq!(newest["label"], "deploy-step", "{newest}");

    let named = history(&mut client, json!({ "query": "DEPLOY" })).await;
    assert_eq!(named["history"].as_array().map(Vec::len), Some(1), "{named}");
    let one = history(&mut client, json!({ "limit": 1 })).await;
    assert_eq!(one["history"][0]["id"], second, "{one}");
    assert_eq!(one["more"], json!(true), "{one}");
    let before = history(&mut client, json!({ "before": newest["ended_unix"] })).await;
    assert_eq!(before["history"][0]["id"], first, "{before}");
    let ids = history(&mut client, json!({ "ids": [first] })).await;
    assert_eq!(ids["history"].as_array().map(Vec::len), Some(1), "{ids}");
}

#[tokio::test]
async fn history_search_finds_a_line_in_a_live_session_and_in_an_archived_one() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let gone = ended(&mut client, "needle-from-the-past").await;
    archived(&mut client, &gone).await;
    let live = client
        .create(
            &[
                "sh",
                "-c",
                "printf '\\033[31mneedle\\033[0m-in-red now\\n'; exec cat",
            ],
            json!({}),
        )
        .await;
    client.watch(&live, false).await;
    client.shows(&live, "in-red").await;

    let found = search(&mut client, "NEEDLE", json!({})).await;
    assert_eq!(found["ok"], json!(true), "{found}");
    let hits = found["hits"].as_array().expect("hits").clone();
    let of = |id: &str| hits.iter().find(|h| h["pane"] == id).cloned();
    let old = of(&gone).unwrap_or_else(|| panic!("{found}"));
    assert_eq!(old["ended"], json!(true), "{old}");
    assert!(
        old["line"].as_str().unwrap().contains("needle-from-the-past"),
        "{old}"
    );
    let now = of(&live).unwrap_or_else(|| panic!("{found}"));
    assert_eq!(now["ended"], json!(false), "{now}");
    assert_eq!(now["line"], "needle-in-red now", "{now}");
    assert!(found["scanned_bytes"].as_u64() > Some(0), "{found}");
    assert!(found.get("stopped").is_none(), "{found}");

    let both_words = search(&mut client, "past needle", json!({})).await;
    assert_eq!(
        both_words["hits"].as_array().map(Vec::len),
        Some(1),
        "{both_words}"
    );
    let live_only = search(&mut client, "needle", json!({ "include_ended": false })).await;
    assert!(
        live_only["hits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["ended"] == false),
        "{live_only}"
    );
}

#[tokio::test]
async fn history_search_keeps_to_its_limits_and_says_where_it_stopped() {
    let h = Harness::start_with(Harness::home(), |c| c.search.max_hits = 2).await;
    let mut client = h.client().await;
    let id = client
        .create(
            &["sh", "-c", "for i in 1 2 3 4 5; do echo hay-$i; done; exec cat"],
            json!({}),
        )
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "hay-5").await;
    let other = client
        .create(&["sh", "-c", "echo hay-other; exec cat"], json!({}))
        .await;
    client.watch(&other, false).await;
    client.shows(&other, "hay-other").await;
    let found = search(&mut client, "hay", json!({})).await;
    assert_eq!(found["hits"].as_array().map(Vec::len), Some(2), "{found}");
    let per = search(&mut client, "hay", json!({ "limit": 50 })).await;
    let mine = per["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["pane"] == id)
        .count();
    assert!(mine <= 2, "{per}");
    assert!(per["total"].as_u64() >= Some(6), "{per}");
    drop(client);
    drop(h);

    let h = Harness::start_with(Harness::home(), |c| c.search.max_scan_mb = 0).await;
    let mut client = h.client().await;
    let id = client
        .create(&["sh", "-c", "echo hay; exec cat"], json!({}))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "hay").await;
    let stopped = search(&mut client, "hay", json!({})).await;
    assert_eq!(stopped["stopped"], "bytes", "{stopped}");
}

#[tokio::test]
async fn with_output_search_off_history_search_is_refused_and_not_offered() {
    let h = Harness::start_with(Harness::home(), |c| c.search.output = false).await;
    let mut client = h.client().await;
    let refused = search(&mut client, "anything", json!({})).await;
    assert_eq!(refused["ok"], json!(false), "{refused}");
    let node = client.until("the node", |c| c.nodes.get(NODE).cloned()).await;
    let ops: Vec<&str> = node["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ops.contains(&"history.list") && ops.contains(&"pane.tags"),
        "{node}"
    );
    assert!(!ops.contains(&"history.search"), "{node}");
}

#[tokio::test]
async fn a_node_offers_the_history_ops() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let node = client.until("the node", |c| c.nodes.get(NODE).cloned()).await;
    let ops: Vec<&str> = node["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for op in ["history.list", "history.search", "pane.tags"] {
        assert!(ops.contains(&op), "{op}: {node}");
    }
}

#[tokio::test]
async fn a_read_only_device_may_read_the_history() {
    let h = Harness::start().await;
    let mut client = h.client_as(kampr_auth::Role::Readonly).await;
    let listed = history(&mut client, json!({})).await;
    assert_eq!(listed["history"], json!([]), "{listed}");
    let found = search(&mut client, "anything", json!({})).await;
    assert_eq!(found["ok"], json!(true), "{found}");
    let tagged = client
        .manage(json!({ "op": "pane.tags", "at": format!("{NODE}/n:x"), "tags": ["a"] }))
        .await;
    assert_eq!(tagged["ok"], json!(false), "{tagged}");
}

#[tokio::test]
async fn tags_go_on_the_pane_and_with_it_into_history() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client.create(&["sh", "-c", "read x"], json!({})).await;
    let tagged = client
        .manage(json!({ "op": "pane.tags", "at": id, "tags": ["deploy", "db.v2"] }))
        .await;
    assert_eq!(tagged["ok"], json!(true), "{tagged}");
    let pane = client.pane(&id, |p| p.get("tags").is_some()).await;
    assert_eq!(pane["tags"], json!(["deploy", "db.v2"]), "{pane}");
    for bad in [json!(["Deploy"]), json!(["a b"]), json!([&"x".repeat(33)])] {
        let refused = client
            .manage(json!({ "op": "pane.tags", "at": id, "tags": bad }))
            .await;
        assert_eq!(refused["ok"], json!(false), "{bad}: {refused}");
    }
    let many: Vec<String> = (0..17).map(|n| format!("t{n}")).collect();
    let refused = client
        .manage(json!({ "op": "pane.tags", "at": id, "tags": many }))
        .await;
    assert_eq!(refused["ok"], json!(false), "{refused}");

    client.watch(&id, false).await;
    client.pane(&id, |p| p["cmd"].is_null()).await;
    client.type_text(&id, "\r").await;
    client.gone(&id).await;
    let found = archived(&mut client, &id).await;
    assert_eq!(found["tags"], json!(["deploy", "db.v2"]), "{found}");
    let by_tag = history(&mut client, json!({ "query": "db.v2" })).await;
    assert_eq!(by_tag["history"].as_array().map(Vec::len), Some(1), "{by_tag}");

    let cleared = client.create(&["cat"], json!({})).await;
    client
        .manage(json!({ "op": "pane.tags", "at": cleared, "tags": ["x"] }))
        .await;
    client.pane(&cleared, |p| p.get("tags").is_some()).await;
    client
        .manage(json!({ "op": "pane.tags", "at": cleared, "tags": [] }))
        .await;
    client.pane(&cleared, |p| p.get("tags").is_none()).await;
}

#[tokio::test]
async fn a_fleet_run_takes_its_tags_with_it() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = run(&mut client, "echo tagged run", json!({ "tags": ["nightly"] })).await;
    let pane = client.pane(&id, |p| p.get("tags").is_some()).await;
    assert_eq!(pane["tags"], json!(["nightly"]), "{pane}");
    client.pane(&id, |p| p["fleet"]["state"] == "exited").await;
    let forgot = client.manage(json!({ "op": "fleet.forget", "at": id })).await;
    assert_eq!(forgot["ok"], json!(true), "{forgot}");
    let found = archived(&mut client, &id).await;
    assert_eq!(found["tags"], json!(["nightly"]), "{found}");
    assert_eq!(found["cohort"], "c", "{found}");
}
