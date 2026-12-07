//! A terminal running muffit's TUI is that session's pane (docs/18): the daemon lists the TUI's
//! pid among the session's clients, so the terminal gets the conversation and the session has no
//! pane of its own beside it.

use super::fake::{Fake, TOKEN, session, text};
use super::{Client, Harness, NODE, eventually, pane};
use serde_json::{Value, json};
use std::path::Path;

const ONE_PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

fn hostname() -> String {
    kampr_muffit::this_host().expect("a hostname")
}

pub(super) fn tui(pid: u32) -> Value {
    json!([{ "kind": "tui", "pid": pid, "host": hostname(), "observing": false }])
}

impl Client {
    async fn manage(&mut self, op: Value) -> Value {
        let mut op = op;
        op["t"] = json!("manage");
        self.send(op).await;
        self.frame("the ack", |f| f["t"] == "managed").await
    }

    /// A terminal standing in for the TUI: it records its pid, then everything typed into it.
    pub(super) async fn terminal(&mut self, dir: &Path) -> (String, u32) {
        self.terminal_showing(dir, "").await
    }

    async fn terminal_showing(&mut self, dir: &Path, shown: &str) -> (String, u32) {
        let script = format!(
            "printf '{shown}'; echo $$ > {0}/pid; stty raw -echo; exec cat > {0}/typed",
            dir.display()
        );
        let ack = self
            .manage(json!({ "op": "native.create", "node": NODE, "args": ["sh", "-c", script] }))
            .await;
        assert_eq!(ack["ok"], json!(true), "{ack}");
        let id = ack["id"].as_str().unwrap().to_string();
        let pid = eventually("the terminal's pid", || {
            std::fs::read_to_string(dir.join("pid"))
                .ok()
                .and_then(|p| p.trim().parse().ok())
        })
        .await;
        (id, pid)
    }
}

pub(super) fn typed(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("typed")).unwrap_or_default()
}

#[tokio::test]
async fn the_terminal_running_the_tui_is_the_session_s_pane() {
    let fake = Fake::start(vec![]).await;
    fake.set_transcript(
        "t1",
        vec![text(1, "user", "hello"), text(2, "assistant", "[mock] hello")],
    );
    let h = Harness::start(&fake).await;
    let dir = tempfile::tempdir().unwrap();
    let mut client = h.client().await;
    let (terminal, pid) = client.terminal(dir.path()).await;

    let mut row = session("t1", "waiting_user", Some("from the tui"));
    row["clients"] = tui(pid);
    fake.insert(row);
    let linked = client.pane(&terminal, |p| p["agent"] == "muffit").await;
    for (field, want) in [
        ("converses", json!(true)),
        ("has_conversation", json!(true)),
        ("title", json!("from the tui")),
        ("agent_status", json!("done")),
        ("provider", json!("native")),
    ] {
        assert_eq!(linked[field], want, "{field}: {linked}");
    }
    let settle = tokio::time::Instant::now() + std::time::Duration::from_millis(300);
    while tokio::time::Instant::now() < settle {
        client.pump(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        !client.panes.contains_key(&pane("t1")),
        "the session has a pane beside its terminal: {:?}",
        client.panes.keys()
    );

    client.watch(&terminal).await;
    let page = client.convo(&terminal).await;
    assert_eq!(super::ids(&page), ["m1", "m2"], "{page}");
    eventually("the node watches the session", || {
        fake.seen()
            .into_iter()
            .find(|s| s.path == "/sessions/t1/attach")
            .map(|s| assert_eq!(s.query.as_deref(), Some("observe=true")))
    })
    .await;

    let prompt = json!({ "action": "run `make`", "id": 4, "tool": "bash" });
    fake.update("t1", |row| row["permission"] = prompt.clone());
    fake.status(prompt, json!([]));
    client
        .frame("the prompt", |f| {
            f["t"] == "pending" && f["pane"] == terminal && f["question"] == "run `make`"
        })
        .await;
    client
        .send(json!({ "t": "answer", "pane": terminal, "key": "1" }))
        .await;
    let answered = eventually("an answer over rest", || {
        fake.posts("/sessions/t1/permission").into_iter().next()
    })
    .await;
    assert_eq!(answered, json!({ "id": 4, "answer": "allow" }));

    client.input(&terminal, "typed at the desk").await;
    client
        .send(json!({ "t": "paste", "pane": terminal, "b64": ONE_PIXEL, "name": "shot" }))
        .await;
    let got = eventually("the paste in the terminal", || {
        let got = typed(dir.path());
        got.contains("\u{1b}[201~").then_some(got)
    })
    .await;
    let (before, pasted) = got.split_once("\u{1b}[200~").expect("a bracketed paste");
    assert_eq!(before, "typed at the desk", "{got:?}");
    let path = pasted.strip_suffix("\u{1b}[201~").expect("closed");
    assert!(Path::new(path).is_file(), "{got:?}");
    assert!(path.ends_with(".png"), "{got:?}");
    assert!(
        fake.attach_frames("input").is_empty() && fake.posts("/sessions/t1/input").is_empty(),
        "typing goes to the TUI, never around it"
    );

    fake.update("t1", |row| row["clients"] = json!([]));
    client.pane(&pane("t1"), |_| true).await;
    client.pane(&terminal, |p| p["agent"] != "muffit").await;
}

/// The operator opens a shell and only then types `muffit` in it, so the pane is already watched
/// when the TUI links it: the watch has to change to muffit's conversation, controls and all.
#[tokio::test]
async fn a_tui_started_in_a_watched_terminal_brings_the_session_s_controls() {
    let fake = Fake::start(vec![]).await;
    fake.set_transcript("t1", vec![text(1, "user", "hello")]);
    let h = Harness::start(&fake).await;
    let dir = tempfile::tempdir().unwrap();
    let mut client = h.client().await;
    let (terminal, pid) = client.terminal(dir.path()).await;
    client.watch(&terminal).await;

    let mut row = session("t1", "running", Some("from the tui"));
    row["clients"] = tui(pid);
    fake.insert(row);
    client.pane(&terminal, |p| p["agent"] == "muffit").await;
    eventually("the node watches the session", || {
        fake.seen()
            .into_iter()
            .any(|s| s.path == "/sessions/t1/attach")
            .then_some(())
    })
    .await;
    fake.status(Value::Null, json!([]));
    let controls = client
        .frame("muffit's controls on the terminal", |f| {
            f["t"] == "convo.controls" && f["pane"] == terminal && f["controls"] != json!([])
        })
        .await;
    assert!(
        controls["controls"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["id"] == "model")),
        "{controls}"
    );
    client
        .frame("muffit's facts on the terminal", |f| {
            f["t"] == "convo.session" && f["pane"] == terminal && f["facts"]["model"] == "mock"
        })
        .await;
}

/// The daemon says what the session waits on, so a list in the turn's output above the TUI's input
/// is never the ask: at the watch, when the question is raised mid-watch, or once it is answered.
#[tokio::test]
async fn a_numbered_list_on_the_tui_s_screen_is_never_the_session_s_ask() {
    for watched_first in [true, false] {
        let fake = Fake::start(vec![]).await;
        fake.set_transcript("t1", vec![text(1, "user", "hello")]);
        let h = Harness::start(&fake).await;
        let dir = tempfile::tempdir().unwrap();
        let mut client = h.client().await;
        let (terminal, pid) = client
            .terminal_showing(
                dir.path(),
                "Which of these is next?\\n1. Tidy the parser\\n2. Ship it\\n",
            )
            .await;
        let mut row = session("t1", "running", Some("from the tui"));
        row["clients"] = tui(pid);
        fake.insert(row);
        client.pane(&terminal, |p| p["agent"] == "muffit").await;
        if watched_first {
            client.watch(&terminal).await;
            eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;
        }
        let asked = json!({ "id": 1, "text": "Which approach?", "options": ["Refactor", "Patch"], "free_text": true });
        fake.update("t1", |row| row["question"] = asked.clone());
        client.pane(&terminal, |p| p["agent_status"] == "blocked").await;
        if !watched_first {
            client.watch(&terminal).await;
            eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;
        }
        fake.snapshot(json!({ "session_id": "t1", "state": "running", "subagents": [], "question": asked }));
        client
            .frame("muffit's question", |f| {
                f["t"] == "pending" && f["pane"] == terminal && f["id"] == "q1"
            })
            .await;
        let settle = tokio::time::Instant::now() + std::time::Duration::from_millis(1500);
        while tokio::time::Instant::now() < settle {
            client.pump(std::time::Duration::from_millis(50)).await;
        }
        let scraped: Vec<&Value> = client
            .frames
            .iter()
            .filter(|f| f["t"] == "pending" && f["pane"] == terminal && f["source"] == "screen")
            .collect();
        assert!(scraped.is_empty(), "watched first {watched_first}: {scraped:?}");

        client.frames.clear();
        fake.snapshot(json!({ "session_id": "t1", "state": "running", "subagents": [] }));
        client
            .frame("the question answered", |f| {
                f["t"] == "pending" && f["pane"] == terminal && f["question"].is_null()
            })
            .await;
        // The session list hears later than the conversation, so the pane is still blocked here.
        let settle = tokio::time::Instant::now() + std::time::Duration::from_millis(1500);
        while tokio::time::Instant::now() < settle {
            client.pump(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            !client
                .frames
                .iter()
                .any(|f| f["t"] == "pending" && f["pane"] == terminal && !f["question"].is_null()),
            "an answered ask came back: {:?}",
            client.frames
        );
    }
}

/// The terminal goes back to being a terminal: what muffit was writing and offering goes with it,
/// or the phone keeps a half-written reply and controls nothing answers.
#[tokio::test]
async fn a_tui_that_leaves_a_watched_terminal_takes_its_controls_and_its_reply_with_it() {
    let fake = Fake::start(vec![]).await;
    fake.set_transcript("t1", vec![text(1, "user", "hello")]);
    let h = Harness::start(&fake).await;
    let dir = tempfile::tempdir().unwrap();
    let mut client = h.client().await;
    let (terminal, pid) = client.terminal(dir.path()).await;
    let mut row = session("t1", "running", Some("from the tui"));
    row["clients"] = tui(pid);
    fake.insert(row);
    client.pane(&terminal, |p| p["agent"] == "muffit").await;
    client.watch(&terminal).await;
    eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;
    fake.status(
        json!({ "action": "run `make`", "id": 4, "tool": "bash" }),
        json!([{ "id": "t1.s1", "liveness": "Alive", "role": "TaskChimp", "state": "running", "title": "dig" }]),
    );
    fake.push(json!({ "type": "content", "blocks": [{ "type": "text", "text": "half a rep" }] }));
    type Held = fn(&Value) -> bool;
    let held: [(&str, Held); 4] = [
        ("convo.controls", |f| f["controls"] != json!([])),
        ("convo.tasks", |f| f["tasks"] != json!([])),
        ("convo.live", |f| f["live"]["text"] == "half a rep"),
        ("pending", |f| f["question"] == "run `make`"),
    ];
    for (tag, held) in held {
        client
            .frame(tag, |f| f["t"] == tag && f["pane"] == terminal && held(f))
            .await;
    }

    fake.update("t1", |row| row["clients"] = json!([]));
    client.pane(&terminal, |p| p["agent"] != "muffit").await;
    let gone: [(&str, Held); 6] = [
        ("convo.controls", |f| f["controls"] == json!([])),
        ("convo.actions", |f| f["actions"] == json!([])),
        ("convo.tasks", |f| f["tasks"] == json!([])),
        ("convo.live", |f| {
            f["live"]["text"] == "" && f["live"]["tools"] == json!([])
        }),
        ("convo.state", |f| f["state"] == "idle"),
        ("pending", |f| f["question"].is_null()),
    ];
    for (tag, gone) in gone {
        client
            .frame(&format!("{tag} withdrawn"), |f| {
                f["t"] == tag && f["pane"] == terminal && gone(f)
            })
            .await;
    }
}

#[tokio::test]
async fn a_node_that_goes_takes_the_terminals_it_started_with_it() {
    let fake = Fake::start(vec![]).await;
    let h = Harness::start(&fake).await;
    let dir = tempfile::tempdir().unwrap();
    let mut client = h.client().await;
    let (_, pid) = client.terminal(dir.path()).await;
    let alive = |pid: u32| unsafe { libc::kill(pid as i32, 0) } == 0;
    assert!(alive(pid));
    drop(client);
    drop(h);
    eventually("the terminal gone", || (!alive(pid)).then_some(())).await;
}

#[tokio::test]
async fn a_tui_elsewhere_or_in_no_terminal_here_links_nothing() {
    let fake = Fake::start(vec![]).await;
    let h = Harness::start(&fake).await;
    let dir = tempfile::tempdir().unwrap();
    let mut client = h.client().await;
    let (terminal, pid) = client.terminal(dir.path()).await;

    let mut elsewhere = session("t1", "running", Some("on the laptop"));
    elsewhere["clients"] =
        json!([{ "kind": "tui", "pid": pid, "host": "not-this-host", "observing": false }]);
    let mut watched = session("t2", "running", Some("watched"));
    watched["clients"] = json!([{ "kind": "kampr", "pid": pid, "observing": true }]);
    fake.insert(elsewhere);
    fake.insert(watched);
    client.pane(&pane("t1"), |_| true).await;
    client.pane(&pane("t2"), |_| true).await;
    let mine = client.pane(&terminal, |_| true).await;
    assert_ne!(mine["agent"], "muffit", "{mine}");
}

#[tokio::test]
async fn a_picture_pasted_into_a_background_session_goes_with_the_next_message() {
    let fake = Fake::start(vec![session("s1", "waiting_user", None)]).await;
    fake.set_transcript("s1", vec![]);
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.watch(&id).await;
    client.convo(&id).await;
    eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;

    client
        .send(json!({ "t": "paste", "pane": id, "b64": ONE_PIXEL, "name": "shot" }))
        .await;
    client.input(&id, "what is this?").await;
    client.input(&id, "\r").await;
    let input = eventually("the message", || fake.attach_frames("input").into_iter().next()).await;
    assert_labelled(&input, "", " what is this?");
    assert_eq!(
        input["images"],
        json!([{ "mime": "image/png", "data": ONE_PIXEL }]),
        "{input}"
    );
    let hello = &fake.attach_frames("hello")[0];
    assert_eq!(hello["client"], json!({ "kind": "kampr" }), "{hello}");
}

impl Client {
    async fn quiet_paste(&mut self, pane: &str, id: &str, b64: &str) -> Value {
        self.send(json!({
            "t": "paste", "pane": pane, "b64": b64, "name": "shot", "typed": false, "id": id,
        }))
        .await;
        self.frame("the pasted answer", |f| f["t"] == "pasted" && f["id"] == id)
            .await
    }
}

async fn quiet_for(client: &mut Client, dir: &Path) {
    let settle = tokio::time::Instant::now() + std::time::Duration::from_millis(600);
    while tokio::time::Instant::now() < settle {
        client.pump(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(typed(dir), "", "a quiet paste typed into the pane");
}

#[tokio::test]
async fn a_quiet_paste_types_nothing_and_answers_with_what_to_type_for_it() {
    let fake = Fake::start(vec![]).await;
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;

    let plain = tempfile::tempdir().unwrap();
    let (shell, _) = client.terminal(plain.path()).await;
    let answer = client.quiet_paste(&shell, "c1", ONE_PIXEL).await;
    assert_eq!(answer["pane"], shell, "{answer}");
    let path = answer["path"].as_str().expect("a path");
    assert!(path.ends_with(".png") && Path::new(path).is_file(), "{answer}");
    assert_eq!(answer["text"], format!("{path} "), "{answer}");
    quiet_for(&mut client, plain.path()).await;

    let tui_dir = tempfile::tempdir().unwrap();
    let (terminal, pid) = client.terminal(tui_dir.path()).await;
    let mut row = session("t1", "waiting_user", Some("from the tui"));
    row["clients"] = tui(pid);
    fake.insert(row);
    client.pane(&terminal, |p| p["agent"] == "muffit").await;
    let answer = client.quiet_paste(&terminal, "c2", ONE_PIXEL).await;
    let path = answer["path"].as_str().expect("a path");
    assert_eq!(
        answer["text"],
        format!("\u{1b}[200~{path}\u{1b}[201~"),
        "the TUI attaches a picture only from a bracketed paste: {answer}"
    );
    quiet_for(&mut client, tui_dir.path()).await;

    let refused = client.quiet_paste(&shell, "c3", "").await;
    assert!(refused["path"].is_null(), "{refused}");
    assert!(
        refused["refused"].as_str().is_some_and(|r| !r.is_empty()),
        "{refused}"
    );
}

#[tokio::test]
async fn a_picture_pasted_quietly_into_a_background_session_goes_with_the_reply_that_names_it() {
    let fake = Fake::start(vec![session("s1", "waiting_user", None)]).await;
    fake.set_transcript("s1", vec![]);
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.watch(&id).await;
    client.convo(&id).await;
    eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;

    let answer = client.quiet_paste(&id, "c1", ONE_PIXEL).await;
    let text = answer["text"].as_str().expect("what to type").to_string();
    client.input(&id, &format!("{text}what is this?")).await;
    client.input(&id, "\r").await;
    let input = eventually("the message", || fake.attach_frames("input").into_iter().next()).await;
    assert_labelled(&input, "", " what is this?");
    assert_eq!(
        input["images"],
        json!([{ "mime": "image/png", "data": ONE_PIXEL }]),
        "{input}"
    );
}

/// The reply box puts a picture where its caret was, so the words around it are about it. Muffit
/// takes pictures beside the text rather than in it, so the path leaves the text and a label in
/// muffit's own TUI style stays where it stood (#621).
#[tokio::test]
async fn a_picture_in_the_middle_of_a_reply_leaves_its_label_where_it_stood() {
    let fake = Fake::start(vec![session("s1", "waiting_user", None)]).await;
    fake.set_transcript("s1", vec![]);
    let h = Harness::start(&fake).await;
    let mut client = h.client().await;
    let id = pane("s1");
    client.watch(&id).await;
    client.convo(&id).await;
    eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;

    let answer = client.quiet_paste(&id, "c1", ONE_PIXEL).await;
    let path = answer["path"].as_str().expect("a path").to_string();
    client
        .input(&id, &format!("compare {path} with the last one"))
        .await;
    client.input(&id, "\r").await;
    let input = eventually("the message", || fake.attach_frames("input").into_iter().next()).await;
    assert_labelled(&input, "compare ", " with the last one");
    assert_eq!(
        input["images"],
        json!([{ "mime": "image/png", "data": ONE_PIXEL }]),
        "{input}"
    );
}

/// The reply box lets a word or a line butt against a label, so the path it becomes is not always
/// a whole word.
#[tokio::test]
async fn a_picture_with_punctuation_or_a_line_against_it_is_still_lifted() {
    for (before, after) in [("is ", ", or not?"), ("", "\nand the next line"), ("(", ")")] {
        let fake = Fake::start(vec![session("s1", "waiting_user", None)]).await;
        fake.set_transcript("s1", vec![]);
        let h = Harness::start(&fake).await;
        let mut client = h.client().await;
        let id = pane("s1");
        client.watch(&id).await;
        client.convo(&id).await;
        eventually("the node attaches", || (fake.attached() > 0).then_some(())).await;

        let answer = client.quiet_paste(&id, "c1", ONE_PIXEL).await;
        let path = answer["path"].as_str().expect("a path").to_string();
        client.input(&id, &format!("{before}{path}{after}")).await;
        client.input(&id, "\r").await;
        let input = eventually("the message", || fake.attach_frames("input").into_iter().next()).await;
        assert_labelled(&input, before, after);
        assert_eq!(input["images"].as_array().map(Vec::len), Some(1), "{input}");
    }
}

/// `[image 1: shot-<millis>.png]` between `before` and `after`.
fn assert_labelled(input: &Value, before: &str, after: &str) {
    let text = input["text"].as_str().expect("the text");
    let label = text
        .strip_prefix(before)
        .and_then(|rest| rest.strip_suffix(after))
        .unwrap_or_else(|| panic!("{input}"));
    assert!(
        label.starts_with("[image 1: shot-") && label.ends_with(".png]"),
        "{input}"
    );
}

/// A TUI that records the arguments it was started with and its pid, then waits.
fn recording_tui(dir: &Path) -> std::path::PathBuf {
    let script = dir.join("muffit");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$@\" > {0}/args\necho $$ > {0}/pid\nexec sleep 600\n",
            dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    script
}

#[tokio::test]
async fn a_new_session_opens_in_a_terminal_running_the_tui() {
    let fake = Fake::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let script = recording_tui(dir.path());
    let h = Harness::beside_with(&fake.url, TOKEN, |config| {
        config.muffit.tui = script.display().to_string();
    })
    .await;
    let mut client = h.client().await;
    let work = dir.path().display().to_string();
    let ack = client
        .manage(
            json!({ "op": "muffit.create", "node": NODE, "cwd": work, "prompt": "fix it", "terminal": true }),
        )
        .await;
    assert_eq!(ack["ok"], json!(true), "{ack}");
    assert_eq!(
        fake.posts("/sessions"),
        [json!({ "cwd": work, "prompt": "fix it" })]
    );
    let terminal = ack["id"].as_str().unwrap().to_string();
    assert!(terminal.starts_with(&format!("{NODE}/n:")), "{ack}");
    let args = eventually("the tui started", || {
        std::fs::read_to_string(dir.path().join("args"))
            .ok()
            .filter(|args| args.ends_with('\n'))
    })
    .await;
    assert_eq!(args.trim(), "--resume new1");

    let pid: u32 = eventually("its pid", || {
        std::fs::read_to_string(dir.path().join("pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    })
    .await;
    fake.update("new1", |row| row["clients"] = tui(pid));
    client.pane(&terminal, |p| p["agent"] == "muffit").await;
    assert!(
        !client.panes.contains_key(&pane("new1")),
        "{:?}",
        client.panes.keys()
    );
}

/// The session id comes back from the daemon, and the terminal that resumes it starts under a
/// login shell. Whatever the daemon names it, the shell runs no part of it.
#[tokio::test]
async fn a_session_id_from_the_daemon_is_never_run_by_the_terminals_shell() {
    let fake = Fake::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let script = recording_tui(dir.path());
    let h = Harness::beside_with(&fake.url, TOKEN, |config| {
        config.muffit.tui = script.display().to_string();
    })
    .await;
    let mut client = h.client().await;
    let work = dir.path().display().to_string();
    for id in ["x; touch pwned", "x$(touch pwned)", "x`touch pwned`"] {
        fake.name_next(id);
        let ack = client
            .manage(json!({ "op": "muffit.create", "node": NODE, "cwd": work, "terminal": true }))
            .await;
        assert_eq!(ack["ok"], json!(false), "{id}: {ack}");
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        !dir.path().join("pwned").exists(),
        "the shell ran part of a session id"
    );
    assert!(
        !dir.path().join("args").exists(),
        "a terminal started for an id that is not one"
    );
}
