//! The shells an interactive Claude leaves running: who is told they ended, and what opening one
//! reads (docs/20).

use super::hooks::{Hooked, claude_args, fire_at, task_dir, tasks_in, tasks_under};
use super::*;

const TAIL: usize = 256 * 1024;

fn stop(ids: &[&str]) -> Value {
    let tasks: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "type": "shell", "status": "running", "description": id }))
        .collect();
    json!({ "hook_event_name": "Stop", "background_tasks": tasks })
}

fn notification(task: &str, status: &str) -> Value {
    json!({
        "hook_event_name": "UserPromptSubmit",
        "prompt": format!(
            "<task-notification>\n<task-id>{task}</task-id>\n<output-file>/tmp/out</output-file>\n\
             <status>{status}</status>\n<summary>done</summary>\n</task-notification>"
        ),
    })
}

fn listed(frame: &Value) -> Vec<(&str, &str)> {
    frame["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| (t["id"].as_str().unwrap(), t["state"].as_str().unwrap()))
        .collect()
}

async fn fired(c: &mut Hooked, event: Value) {
    let name = c.fire(event);
    c.ran(&name).await;
}

async fn tasks(client: &mut Client, want: &[(&str, &str)]) {
    client
        .until(&format!("the tasks {want:?}"), |c| {
            c.others
                .iter()
                .position(|v| v["t"] == "convo.tasks" && listed(v) == want)
                .map(|at| c.others.drain(..=at))
                .map(drop)
        })
        .await;
}

async fn first(client: &mut Client, tag: &str) -> Value {
    client.reply(tag).await
}

async fn follow(c: &mut Hooked, id: &str) {
    c.client
        .send(json!({ "t": "convo.follow", "pane": c.pane, "id": id, "from": 0 }))
        .await;
}

async fn output(client: &mut Client, id: &str) -> Value {
    client
        .until(&format!("output of {id}"), |c| {
            c.others
                .iter()
                .position(|v| v["t"] == "convo.task" && v["id"] == id)
                .map(|at| c.others.remove(at))
        })
        .await
}

fn file(c: &Hooked, id: &str) -> PathBuf {
    let dir = task_dir(c);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{id}.output"))
}

fn append(path: &Path, text: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn refused(c: &Client) -> Option<&Value> {
    c.others.iter().find(|v| v["t"] == "error")
}

#[derive(Clone, Copy, Debug)]
enum Back {
    Unwatched,
    WatchedOver,
    NewSocket,
}

async fn away(c: &mut Hooked, how: Back) {
    if matches!(how, Back::Unwatched | Back::NewSocket) {
        c.client.send(json!({ "t": "unwatch", "pane": c.pane })).await;
        c.settle(Duration::from_millis(200)).await;
    }
}

async fn back(c: &mut Hooked, how: Back) {
    c.client.others.clear();
    if matches!(how, Back::NewSocket) {
        c.client = c.h.client().await;
        c.client.others.clear();
    }
    c.client
        .send(json!({ "t": "watch", "pane": c.pane, "conversation": true }))
        .await;
}

/// A client keeps what it last held, and a list that emptied while it was away is one it was never
/// sent.
#[tokio::test]
async fn a_client_that_was_away_is_told_what_ended_while_it_was() {
    for how in [Back::Unwatched, Back::WatchedOver, Back::NewSocket] {
        let mut c = Hooked::start().await;
        c.watch(true).await;
        fired(&mut c, stop(&["b1", "b2"])).await;
        tasks(&mut c.client, &[("b1", "running"), ("b2", "running")]).await;
        fired(
            &mut c,
            json!({ "hook_event_name": "StopFailure", "error": "rate_limit", "last_assistant_message": "limit" }),
        )
        .await;
        away(&mut c, how).await;
        fired(&mut c, stop(&[])).await;
        if matches!(how, Back::WatchedOver) {
            tasks(&mut c.client, &[]).await;
        }
        back(&mut c, how).await;
        assert_eq!(listed(&first(&mut c.client, "convo.tasks").await), [], "{how:?}");
        let trouble = first(&mut c.client, "convo.trouble").await;
        assert!(
            trouble.get("trouble").is_some_and(Value::is_null),
            "{how:?} {trouble}"
        );
        assert_eq!(
            first(&mut c.client, "convo.state").await["state"],
            "idle",
            "{how:?}"
        );
        assert_eq!(
            first(&mut c.client, "convo.actions").await["actions"],
            json!([]),
            "{how:?}"
        );
        assert_eq!(
            first(&mut c.client, "convo.live").await["live"]["text"],
            "",
            "{how:?}"
        );
    }
}

/// What is still standing is what the first word says: an empty list ahead of it would flash.
#[tokio::test]
async fn a_client_back_to_running_shells_is_never_told_there_are_none() {
    for how in [Back::Unwatched, Back::WatchedOver, Back::NewSocket] {
        let mut c = Hooked::start().await;
        c.watch(true).await;
        fired(&mut c, stop(&["b1"])).await;
        tasks(&mut c.client, &[("b1", "running")]).await;
        away(&mut c, how).await;
        back(&mut c, how).await;
        c.client.reply("convo.actions").await;
        c.settle(Duration::from_millis(500)).await;
        let said: Vec<_> = c
            .client
            .others
            .iter()
            .filter(|v| v["t"] == "convo.tasks")
            .collect();
        assert_eq!(said.len(), 1, "{how:?} {said:?}");
        assert_eq!(listed(said[0]), [("b1", "running")], "{how:?}");
    }
}

#[tokio::test]
async fn a_plain_terminal_states_nothing_standing() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let pane = client
        .create(
            &["sh", "-c", "sleep 60"],
            json!({ "cwd": h.work().display().to_string() }),
        )
        .await;
    client
        .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    assert_eq!(listed(&first(&mut client, "convo.tasks").await), []);
    assert_eq!(first(&mut client, "convo.controls").await["controls"], json!([]));
}

#[tokio::test]
async fn opening_a_running_shell_reads_its_output_from_the_start_and_then_its_growth_and_its_end() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    let out = file(&c, "b1");
    append(&out, "one\ntwo\n");
    fired(&mut c, stop(&["b1"])).await;
    follow(&mut c, "b1").await;
    let opened = output(&mut c.client, "b1").await;
    assert_eq!(
        (&opened["text"], &opened["start"], &opened["at"], &opened["ended"]),
        (&json!("one\ntwo\n"), &json!(true), &json!(0), &Value::Null)
    );
    append(&out, "thr\u{e9}e\n");
    let grown = output(&mut c.client, "b1").await;
    assert_eq!(
        (&grown["text"], &grown["start"], &grown["at"]),
        (&json!("thr\u{e9}e\n"), &Value::Null, &json!(8))
    );
    append(&out, "last\n");
    fired(&mut c, stop(&[])).await;
    let mut text = String::new();
    let ended = loop {
        let frame = output(&mut c.client, "b1").await;
        text.push_str(frame["text"].as_str().unwrap());
        if !frame["ended"].is_null() {
            break frame;
        }
    };
    assert_eq!(text, "last\n");
    assert_eq!(ended["ended"]["ok"], true);
    assert_eq!(refused(&c.client), None);
}

/// The output of a shell is sent to nobody who has not opened it, so opening it sends nothing twice.
#[tokio::test]
async fn a_shell_opened_again_starts_over_and_never_doubles() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    append(&file(&c, "b1"), "one\n");
    fired(&mut c, stop(&["b1"])).await;
    c.settle(Duration::from_millis(900)).await;
    assert!(!c.client.others.iter().any(|v| v["t"] == "convo.task"));
    for _ in 0..2 {
        follow(&mut c, "b1").await;
        let opened = output(&mut c.client, "b1").await;
        assert_eq!(
            (&opened["text"], &opened["start"]),
            (&json!("one\n"), &json!(true))
        );
    }
    c.settle(Duration::from_millis(900)).await;
    assert!(
        !c.client.others.iter().any(|v| v["t"] == "convo.task"),
        "once each"
    );
    back(&mut c, Back::WatchedOver).await;
    c.client.reply("convo.actions").await;
    follow(&mut c, "b1").await;
    let opened = output(&mut c.client, "b1").await;
    assert_eq!(
        (&opened["text"], &opened["start"]),
        (&json!("one\n"), &json!(true))
    );
}

#[tokio::test]
async fn an_ended_shell_gives_its_output_and_its_end_or_says_its_output_is_gone() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    append(&file(&c, "kept"), "all of it\n");
    follow(&mut c, "kept").await;
    let kept = output(&mut c.client, "kept").await;
    assert_eq!(kept["text"], "all of it\n");
    assert_eq!(kept["ended"]["ok"], true);

    let outside = c.home().join("secret");
    std::fs::write(&outside, "SECRET").unwrap();
    std::os::unix::fs::symlink(&outside, file(&c, "linked")).unwrap();
    std::fs::create_dir_all(file(&c, "dir")).unwrap();
    std::fs::write(task_dir(&c).parent().unwrap().join("up.output"), "SECRET").unwrap();
    for id in [
        "never",
        "linked",
        "dir",
        "../up",
        "tasks/../kept",
        "",
        "kept.output/..",
        "k\u{e9}pt",
    ] {
        follow(&mut c, id).await;
        let gone = output(&mut c.client, id).await;
        assert_eq!(gone["text"], "", "{id:?}");
        assert_eq!(gone["ended"]["summary"], "its output is gone", "{id:?}");
    }
    assert_eq!(refused(&c.client), None);
}

#[tokio::test]
async fn a_running_shell_whose_file_is_gone_says_so_only_once_it_ends() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    fired(&mut c, stop(&["b1"])).await;
    follow(&mut c, "b1").await;
    c.settle(Duration::from_millis(900)).await;
    assert!(!c.client.others.iter().any(|v| v["t"] == "convo.task"));
    fired(&mut c, stop(&[])).await;
    let gone = output(&mut c.client, "b1").await;
    assert_eq!(gone["ended"]["summary"], "its output is gone");
}

#[tokio::test]
async fn a_long_output_is_served_from_its_tail_cut_at_a_line() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    let line = format!("{}\n", "x".repeat(99));
    let out = file(&c, "b1");
    append(&out, &line.repeat(10_000));
    fired(&mut c, stop(&["b1"])).await;
    follow(&mut c, "b1").await;
    let opened = output(&mut c.client, "b1").await;
    let text = opened["text"].as_str().unwrap();
    assert!(text.len() <= TAIL && text.len() > TAIL - 200, "{}", text.len());
    assert_eq!(text.len() % line.len(), 0, "a line was cut in half");
    assert_eq!(opened["at"], json!(1_000_000 - text.len()));
    assert_eq!(opened["start"], true);

    std::fs::write(&out, "over\n").unwrap();
    let over = output(&mut c.client, "b1").await;
    assert_eq!((&over["text"], &over["start"]), (&json!("over\n"), &json!(true)));
}

#[tokio::test]
async fn a_read_only_device_opens_a_shell_as_it_reads_the_conversation() {
    let mut c = Hooked::start().await;
    append(&file(&c, "b1"), "one\n");
    c.client = c.h.client_as(Role::Readonly).await;
    let pane = c.pane.clone();
    c.client.pane(&pane, |_| true).await;
    c.watch(true).await;
    follow(&mut c, "b1").await;
    assert_eq!(output(&mut c.client, "b1").await["text"], "one\n");
    assert_eq!(refused(&c.client), None);
}

/// A finished shell's own notification (#656) says so before the turn it starts has stopped.
#[tokio::test]
async fn a_shells_notification_ends_it_at_once() {
    for (status, ok) in [("completed", true), ("failed", false), ("killed", false)] {
        let mut c = Hooked::start().await;
        c.watch(true).await;
        append(&file(&c, "b1"), "one\n");
        fired(&mut c, stop(&["b1", "b2"])).await;
        tasks(&mut c.client, &[("b1", "running"), ("b2", "running")]).await;
        follow(&mut c, "b1").await;
        output(&mut c.client, "b1").await;
        fired(&mut c, notification("b1", status)).await;
        let ended = output(&mut c.client, "b1").await;
        assert_eq!(ended["ended"]["ok"], ok, "{status}");
        tasks(&mut c.client, &[("b1", "ended"), ("b2", "running")]).await;
    }
}

#[tokio::test]
async fn a_prompt_that_only_mentions_a_notification_ends_nothing() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    fired(&mut c, stop(&["b1"])).await;
    tasks(&mut c.client, &[("b1", "running")]).await;
    let quoted = format!(
        "why this? {}",
        notification("b1", "completed")["prompt"].as_str().unwrap()
    );
    fired(
        &mut c,
        json!({ "hook_event_name": "UserPromptSubmit", "prompt": quoted }),
    )
    .await;
    fired(&mut c, notification("b1", "running")).await;
    c.settle(Duration::from_millis(500)).await;
    back(&mut c, Back::WatchedOver).await;
    assert_eq!(
        listed(&first(&mut c.client, "convo.tasks").await),
        [("b1", "running")]
    );
}

#[tokio::test]
async fn a_claude_that_went_without_a_word_leaves_nothing_running() {
    for word in [true, false] {
        let mut c = Hooked::start().await;
        c.watch(true).await;
        fired(&mut c, stop(&["b1"])).await;
        tasks(&mut c.client, &[("b1", "running")]).await;
        match word {
            true => {
                fired(
                    &mut c,
                    json!({ "hook_event_name": "SessionEnd", "reason": "other" }),
                )
                .await
            }
            false => c.drop_in("exit", ""),
        }
        tasks(&mut c.client, &[]).await;
    }
}

/// A shell for a second, and then another Claude in the same pane.
fn another_claude(work: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = work.join("again");
    let script = format!(
        "#!/bin/sh\nsleep 1.5\nexec '{}' \"$1\" \"$2\" '{}' \"$1/hooks.sock\" \"$1/box2\"\n",
        work.join("claude").display(),
        kampr_testkit::kampr().display(),
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// The pane outlives the Claude, and the next one to run in it is not told what that one left.
#[tokio::test]
async fn a_claude_gone_from_a_pane_that_stays_takes_its_shells_with_it() {
    let mut c = Hooked::then(Some(another_claude)).await;
    c.watch(true).await;
    fired(&mut c, stop(&["b1"])).await;
    tasks(&mut c.client, &[("b1", "running")]).await;
    c.drop_in("exit", "");
    tasks(&mut c.client, &[]).await;
    let inbox = c.home().join("box2");
    c.client
        .until("the next claude", |_| inbox.join("up").exists().then_some(()))
        .await;
    let pane = c.pane.clone();
    c.client.pane(&pane, |p| p["agent"] == "claude").await;
    let said = c.fire_in(
        &inbox,
        json!({ "hook_event_name": "MessageDisplay", "message_id": "m1", "delta": "hello" }),
    );
    c.ran_in(&inbox, &said).await;
    c.settle(Duration::from_millis(500)).await;
    c.client.others.clear();
    back(&mut c, Back::WatchedOver).await;
    assert_eq!(listed(&first(&mut c.client, "convo.tasks").await), []);
}

#[tokio::test]
async fn an_agent_a_stop_lists_is_one_the_client_opens_as_a_conversation() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    fired(
        &mut c,
        json!({ "hook_event_name": "SubagentStart", "agent_id": "a1", "agent_type": "Explore" }),
    )
    .await;
    fired(
        &mut c,
        json!({ "hook_event_name": "Stop", "background_tasks": [
            { "id": "a1", "type": "subagent", "status": "running", "description": "sweep" },
            { "id": "a2", "type": "subagent", "status": "pending", "description": "sweep" },
        ]}),
    )
    .await;
    let frame = c
        .client
        .until("both agents", |c| {
            c.others
                .iter()
                .position(|v| v["t"] == "convo.tasks" && v["tasks"].as_array().is_some_and(|t| t.len() == 2))
                .map(|at| c.others.remove(at))
        })
        .await;
    for task in frame["tasks"].as_array().unwrap() {
        assert_eq!(
            (&task["kind"], &task["state"]),
            (&json!("agent"), &json!("running"))
        );
    }
}

/// A preview left standing when its turn ended unseen has no record to replace it.
#[tokio::test]
async fn a_live_turn_that_ended_while_the_client_was_away_is_taken_off() {
    let mut c = Hooked::start().await;
    c.watch(true).await;
    fired(
        &mut c,
        json!({ "hook_event_name": "MessageDisplay", "message_id": "m1", "delta": "half a thought" }),
    )
    .await;
    c.client
        .until("the live turn", |c| {
            c.others
                .iter()
                .any(|v| v["t"] == "convo.turn" && v["turns"][0]["id"] == kampr_journal::LIVE_ID)
                .then_some(())
        })
        .await;
    away(&mut c, Back::Unwatched).await;
    fired(&mut c, stop(&[])).await;
    back(&mut c, Back::Unwatched).await;
    c.client
        .until("the live turn withdrawn", |c| {
            c.others
                .iter()
                .filter(|v| v["t"] == "convo.turn")
                .flat_map(|v| v["turns"].as_array().unwrap())
                .any(|t| t["id"] == kampr_journal::LIVE_ID && t["blocks"] == json!([]))
                .then_some(())
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peers_shell_is_told_and_opened_through_the_hub() {
    let home = Harness::home();
    let (at, inbox, work) = (home.path(), home.path().join("box"), home.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let mut fixture = crate::paste_mesh::Fixture::start_tweaked(|config| {
        config.journals.home = at.display().to_string();
        config.hooks.socket = at.join("hooks.sock").display().to_string();
    })
    .await;
    let node = fixture.herd.peer_id();
    let client = &mut fixture.client;
    let mut args = vec!["env".to_string()];
    args.extend(claude_args(at, &work, &inbox));
    client
        .send(json!({
            "t": "manage", "op": "native.create", "node": node, "args": args,
            "cwd": work.display().to_string(),
        }))
        .await;
    let ack = client.reply("managed").await;
    let pane = ack["id"].as_str().unwrap_or_else(|| panic!("{ack}")).to_string();
    client
        .pane(&pane, |p| {
            p["agent"] == "claude" && p["has_conversation"] == json!(true)
        })
        .await;
    let cwd = work.canonicalize().unwrap().display().to_string();
    let dir = tasks_under(&work);
    std::fs::create_dir_all(&dir).unwrap();
    append(&dir.join("b1.output"), "one\n");

    let watch = json!({ "t": "watch", "pane": pane, "conversation": true });
    let follow = json!({ "t": "convo.follow", "pane": pane, "id": "b1", "from": 0 });
    client.send(watch.clone()).await;
    client.reply("convo").await;
    fire_at(&inbox, "e1", &cwd, stop(&["b1"]));
    tasks(client, &[("b1", "running")]).await;
    client.send(follow.clone()).await;
    let opened = output(client, "b1").await;
    assert_eq!(
        (&opened["text"], &opened["start"]),
        (&json!("one\n"), &json!(true))
    );
    client.send(json!({ "t": "unwatch", "pane": pane })).await;
    while client.pump(Duration::from_millis(300)).await {}
    fire_at(&inbox, "e2", &cwd, stop(&[]));
    let code = inbox.join("e2.code");
    client.until("the stop", |_| code.exists().then_some(())).await;
    client.others.clear();
    client.send(watch).await;
    assert_eq!(listed(&first(client, "convo.tasks").await), []);
    client.send(follow).await;
    assert_eq!(output(client, "b1").await["ended"]["ok"], true);
    assert_eq!(refused(client), None);
}

#[derive(Clone, Copy, Debug)]
enum Temp {
    Vars(&'static [&'static str]),
    Settings,
    Linked,
    /// Under the node's own, where the environment says nothing of it.
    Node,
}

/// Claude's own rule, read out of 2.1.330: `CLAUDE_CODE_TMPDIR`, or where `os.tmpdir()` is for
/// the process it is, which on a Mac is not where it is for a node launchd started. Both readers of
/// the files follow it: a foreground command's, and a background one a client opened.
#[tokio::test(flavor = "multi_thread")]
async fn the_task_files_are_found_where_that_claude_keeps_its_temporary_files() {
    let found: Vec<_> = [
        Temp::Vars(&["CLAUDE_CODE_TMPDIR=mine", "TMPDIR=other"]),
        Temp::Vars(&["TMPDIR=mine", "TMP=other"]),
        Temp::Vars(&["TMPDIR=", "TMP=mine", "TEMP=other"]),
        Temp::Vars(&["TMPDIR=", "TMP=", "TEMP=mine"]),
        Temp::Settings,
        Temp::Linked,
        Temp::Node,
    ]
    .into_iter()
    .map(|temp| tokio::spawn(task_files_found(temp)))
    .collect();
    for case in found {
        case.await.unwrap();
    }
}

async fn task_files_found(temp: Temp) {
    let mut c = Hooked::in_env(|home| {
        let at = |name: &str| home.join(name).display().to_string();
        for name in ["mine", "other"] {
            std::fs::create_dir(home.join(name)).unwrap();
        }
        match temp {
            Temp::Vars(vars) => vars
                .iter()
                .map(|var| match var.split_once('=').unwrap() {
                    (_, "") => var.to_string(),
                    (key, dir) => format!("{key}={}", at(dir)),
                })
                .collect(),
            Temp::Settings => {
                let settings = json!({ "env": { "CLAUDE_CODE_TMPDIR": at("mine") } });
                std::fs::create_dir_all(home.join(".claude")).unwrap();
                std::fs::write(home.join(".claude/settings.json"), settings.to_string()).unwrap();
                vec![format!("CLAUDE_CODE_TMPDIR={}", at("other"))]
            }
            Temp::Linked => {
                std::os::unix::fs::symlink(home.join("mine"), home.join("link")).unwrap();
                vec![format!("TMPDIR={}", at("link"))]
            }
            Temp::Node => vec![format!("TMPDIR={}", at("other"))],
        }
    })
    .await;
    let root = match temp {
        Temp::Node => std::env::temp_dir(),
        _ => c.home().join("mine"),
    };
    let dir = tasks_in(&root, &c.h.work());
    std::fs::create_dir_all(&dir).unwrap();
    c.watch(true).await;

    fired(&mut c, stop(&["b1"])).await;
    append(&dir.join("b1.output"), "behind\n");
    follow(&mut c, "b1").await;
    assert_eq!(output(&mut c.client, "b1").await["text"], "behind\n", "{temp:?}");

    fired(
        &mut c,
        json!({
            "hook_event_name": "PreToolUse", "tool_name": "Bash",
            "tool_input": { "command": "make" }, "tool_use_id": "t1",
        }),
    )
    .await;
    append(&dir.join("bfront.output"), "in front\n");
    assert_eq!(
        output(&mut c.client, "t1").await["text"],
        "in front\n",
        "{temp:?}"
    );
}
