//! Whether a reply typed into a native pane's box was submitted (docs/04 `convo.input`): the lone
//! carriage return that carries the message's id is checked against the box on the screen.

use super::*;

const SESSION: &str = "cdcdcdcd-cdcd-4dcd-8dcd-cdcdcdcdcdcd";

/// Publishes its marker and transcript before it becomes the box, so no boot hold stands.
const STARTED: &str = r#"#!/bin/sh
home=$1; id=$2; bin=$3
cwd=$(pwd -P)
start=$(cut -d' ' -f22 /proc/$$/stat 2>/dev/null || LC_ALL=C TZ=UTC ps -o lstart= -p $$ | sed 's/^ *//; s/ *$//')
project="$home/.claude/projects/$(printf %s "$cwd" | tr / -)"
mkdir -p "$project" "$home/.claude/sessions"
now=$(date -u +%Y-%m-%dT%H:%M:%S.999Z)
printf '{"type":"user","uuid":"%s-1","cwd":"%s","timestamp":"%s","message":{"role":"user","content":"hello"}}\n' "$id" "$cwd" "$now" > "$project/$id.jsonl"
printf '{"pid":%s,"sessionId":"%s","cwd":"%s","procStart":"%s","version":"2.1.311","kind":"interactive","entrypoint":"cli","status":"idle"}' $$ "$id" "$cwd" "$start" > "$home/.claude/sessions/$$.json"
exec "$bin"
"#;

struct Boxes {
    h: Harness,
    client: Client,
    home: PathBuf,
    bin: PathBuf,
    opened: usize,
}

struct Boxed {
    pane: String,
    ready: PathBuf,
    log: PathBuf,
}

impl Boxed {
    fn took(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Boxes {
    async fn start() -> Self {
        let dir = Harness::home();
        std::fs::create_dir_all(dir.path().join(".claude")).unwrap();
        let h = Harness::start_in(dir).await;
        let home = h.home.as_ref().unwrap().path().to_path_buf();
        let (bin, ..) = crate::live::fake_claude(&h.work());
        let client = h.client().await;
        Self {
            h,
            client,
            home,
            bin,
            opened: 0,
        }
    }

    async fn booting(&mut self, mode: &str) -> Boxed {
        let dir = self.dir();
        let open = self.args(mode, &dir, None);
        self.open(open, &dir).await
    }

    async fn drawn(&mut self, mode: &str) -> Boxed {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.dir();
        std::fs::write(dir.join("ready"), b"").unwrap();
        let start = dir.join("start");
        std::fs::write(&start, STARTED).unwrap();
        std::fs::set_permissions(&start, std::fs::Permissions::from_mode(0o755)).unwrap();
        let session = format!("{}{:02}", &SESSION[..34], self.opened);
        let hook = format!(
            "{}|{}|{session}",
            kampr_testkit::kampr().display(),
            self.home.join("hooks.sock").display()
        );
        let mut args = self.args(mode, &dir, Some(&hook));
        args.splice(
            args.len() - 1..args.len() - 1,
            [
                start.display().to_string(),
                self.home.display().to_string(),
                session,
            ],
        );
        let boxed = self.open(args, &dir).await;
        self.client
            .pane(&boxed.pane, |p| p["has_conversation"] == json!(true))
            .await;
        boxed
    }

    fn dir(&mut self) -> PathBuf {
        self.opened += 1;
        let dir = self.h.work().join(format!("box{}", self.opened));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(&self, mode: &str, dir: &Path, hook: Option<&str>) -> Vec<String> {
        let mut args = vec![
            "env".to_string(),
            format!("FAKE_CLAUDE_BOX={mode}"),
            format!("FAKE_CLAUDE_READY={}", dir.join("ready").display()),
            format!("FAKE_CLAUDE_LOG={}", dir.join("log").display()),
        ];
        args.extend(hook.map(|hook| format!("FAKE_CLAUDE_HOOK={hook}")));
        args.push(self.bin.display().to_string());
        args
    }

    async fn open(&mut self, args: Vec<String>, dir: &Path) -> Boxed {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let pane = self
            .client
            .create(&args, json!({ "cwd": dir.display().to_string() }))
            .await;
        self.client.pane(&pane, |p| p["agent"] == "claude").await;
        Boxed {
            pane,
            ready: dir.join("ready"),
            log: dir.join("log"),
        }
    }

    async fn reply(&mut self, pane: &str, text: &str, id: &str) {
        self.client.type_text(pane, text).await;
        self.client
            .send(json!({ "t": "input", "pane": pane, "text": "\r", "id": id }))
            .await;
    }

    async fn stands(&mut self, pane: &str, id: &str) -> Value {
        let stands = self.client.reply("convo.input").await;
        assert_eq!(
            (&stands["pane"], &stands["id"]),
            (&json!(pane), &json!(id)),
            "{stands}"
        );
        stands
    }

    async fn quiet(&mut self, within: Duration) {
        let until = tokio::time::Instant::now() + within;
        while let left = until.saturating_duration_since(tokio::time::Instant::now())
            && !left.is_zero()
        {
            self.client.pump(left).await;
        }
    }
}

/// **The exact bytes are the assertion.** A carriage return under a question answers it, a second
/// one into a box that took the first is an empty message, and nothing is ever typed again.
#[tokio::test]
async fn a_reply_is_submitted_retried_once_or_refused_by_what_the_box_shows() {
    let mut b = Boxes::start().await;
    for (mode, state, bytes) in [
        ("take", "submitted", "hello\r"),
        ("newline", "submitted", "hello\r\r"),
        ("stuck", "unconfirmed", "hello\r\r"),
        ("dialog", "refused", "hello"),
        ("blind", "unconfirmed", "hello\r"),
        ("deaf", "submitted", "hello\r"),
    ] {
        let boxed = b.drawn(mode).await;
        if mode != "blind" {
            b.client.watch(&boxed.pane, false).await;
            b.client.shows(&boxed.pane, "\u{276f}").await;
            b.client.send(json!({ "t": "unwatch", "pane": boxed.pane })).await;
        }
        b.reply(&boxed.pane, "hello", "m1").await;
        let stands = b.stands(&boxed.pane, "m1").await;
        assert_eq!(
            stands["state"],
            state,
            "{mode}: {stands}, took {:?}",
            boxed.took()
        );
        assert_eq!(stands["text"].is_string(), state == "refused", "{mode}: {stands}");
        b.quiet(Duration::from_millis(2500)).await;
        assert_eq!(boxed.took(), bytes, "{mode}");
        assert!(
            !b.client.others.iter().any(|f| f["t"] == "convo.input"),
            "{mode}: answered twice"
        );
    }
}

/// The boot hold carries the id, so the reply a person types at a Claude still drawing its box is
/// checked like any other, and one that meets a question is not sent.
#[tokio::test]
async fn a_reply_held_for_a_booting_claude_is_checked_when_it_goes() {
    let mut b = Boxes::start().await;
    for (mode, state, bytes) in [("take", "submitted", "hello\r"), ("dialog", "refused", "hello")] {
        let boxed = b.booting(mode).await;
        b.client
            .pane(&boxed.pane, |p| {
                p["cmd"] == "claude" && p["has_conversation"] != json!(true)
            })
            .await;
        b.client.watch(&boxed.pane, false).await;
        b.client.shows(&boxed.pane, "booting").await;
        b.reply(&boxed.pane, "hello", "m1").await;
        b.quiet(Duration::from_millis(500)).await;
        assert_eq!(boxed.took(), "", "{mode}: written before the box was drawn");
        std::fs::write(&boxed.ready, b"").unwrap();
        let stands = b.stands(&boxed.pane, "m1").await;
        assert_eq!(
            stands["state"],
            state,
            "{mode}: {stands}, took {:?}",
            boxed.took()
        );
        b.quiet(Duration::from_millis(1500)).await;
        assert_eq!(boxed.took(), bytes, "{mode}");
    }
}

/// What is typed after the Enter goes behind it and at once, and the Enter is not tried again over it.
#[tokio::test]
async fn an_interrupt_behind_the_enter_goes_at_once_and_ends_the_retry() {
    let mut b = Boxes::start().await;
    let boxed = b.drawn("stuck").await;
    b.client.watch(&boxed.pane, false).await;
    b.client.shows(&boxed.pane, "\u{276f}").await;
    b.reply(&boxed.pane, "hello", "m1").await;
    b.client.type_text(&boxed.pane, "\u{3}").await;
    let sent = tokio::time::Instant::now();
    b.client
        .until("the interrupt", |_| boxed.took().ends_with('\u{3}').then_some(()))
        .await;
    assert!(sent.elapsed() < Duration::from_secs(1), "{:?}", sent.elapsed());
    let stands = b.stands(&boxed.pane, "m1").await;
    assert_eq!(stands["state"], "unconfirmed", "{stands}");
    b.quiet(Duration::from_millis(2500)).await;
    assert_eq!(boxed.took(), "hello\r\u{3}");
}

/// An Enter with no id is a person's own key: it answers the question that is up, and nothing is
/// said about it. Nor is anything about a pane with no agent in it.
#[tokio::test]
async fn an_enter_with_no_id_and_a_pane_with_no_agent_are_left_alone() {
    let mut b = Boxes::start().await;
    let boxed = b.drawn("dialog").await;
    b.client.type_text(&boxed.pane, "hello").await;
    b.client.type_text(&boxed.pane, "\r").await;
    let shell = b.client.create(&["cat"], json!({})).await;
    b.reply(&shell, "hello", "m2").await;
    b.client
        .until("the key", |_| (boxed.took() == "hello\r").then_some(()))
        .await;
    b.quiet(Duration::from_millis(2500)).await;
    assert!(
        !b.client.others.iter().any(|f| f["t"] == "convo.input"),
        "{:?}",
        b.client.others
    );
}

/// A prompt from no client at all goes only into a box that is free, and nothing is typed into one
/// that is not.
#[tokio::test]
async fn a_prompt_is_put_only_into_a_free_box_and_answered_with_what_it_did() {
    let mut b = Boxes::start().await;
    for (mode, draft, state, took) in [
        ("take", "", "submitted", "look again\r"),
        ("stuck", "", "unconfirmed", "look again\r\r"),
        ("take", "half", "", "half"),
        ("dialog", "", "", ""),
    ] {
        let boxed = b.drawn(mode).await;
        b.client.watch(&boxed.pane, false).await;
        b.client.shows(&boxed.pane, "\u{276f}").await;
        if mode == "dialog" {
            b.client.type_text(&boxed.pane, "x").await;
            b.client
                .until("the dialog", |_| (boxed.took() == "x").then_some(()))
                .await;
        }
        if !draft.is_empty() {
            b.client.type_text(&boxed.pane, draft).await;
            b.client.shows(&boxed.pane, draft).await;
        }
        let ack = b
            .client
            .manage(json!({ "op": "pane.say", "at": boxed.pane, "text": "look again" }))
            .await;
        assert_eq!(ack["ok"], !state.is_empty(), "{mode} {draft:?}: {ack}");
        assert_eq!(
            ack["state"].as_str().unwrap_or_default(),
            state,
            "{mode} {draft:?}: {ack}"
        );
        b.quiet(Duration::from_millis(500)).await;
        let took = if mode == "dialog" { "x" } else { took };
        assert_eq!(boxed.took(), took, "{mode} {draft:?}");
    }
    let shell = b.client.create(&["cat"], json!({})).await;
    let ack = b
        .client
        .manage(json!({ "op": "pane.say", "at": shell, "text": "hi" }))
        .await;
    assert_eq!(ack["message"], "no agent is in that session", "{ack}");
}
