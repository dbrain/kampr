//! A native Claude's conversation reaches the client when it changes, not on the pump's next tick:
//! a transcript line, a `/clear` that opens a new transcript, and a key typed into the box.

use super::*;
use std::io::Write;
use tokio::time::Instant;

pub(crate) const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";

/// The node looks at a harness's directories at most this often (`RETRY_EVERY` in `convo.rs`),
/// and a write to any file in them counts as a change, so a measurement that starts inside it
/// measures what is left of it rather than the wake.
const LOOK_FLOOR: Duration = Duration::from_millis(2_100);

/// A `claude` that writes a transcript under the project directory its working directory names,
/// with or without the marker 2.1.239 publishes, and then sits at its box with the tty echoing, keeping
/// the bytes it is typed in `keys`.
pub(crate) fn claude_at_its_box(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude");
    let script = r#"#!/bin/sh
home=$1; id=$2; marker=$3
cwd=$(pwd -P)
start=$(cut -d' ' -f22 /proc/$$/stat 2>/dev/null || LC_ALL=C TZ=UTC ps -o lstart= -p $$ | sed 's/^ *//; s/ *$//')
project="$home/.claude/projects/$(printf %s "$cwd" | tr / -)"
mkdir -p "$project" "$home/.claude/sessions"
now=$(date -u +%Y-%m-%dT%H:%M:%S.999Z)
printf '{"type":"user","uuid":"%s-1","cwd":"%s","timestamp":"%s","message":{"role":"user","content":"hello"}}\n' "$id" "$cwd" "$now" > "$project/$id.part"
printf '{"type":"assistant","uuid":"%s-2","cwd":"%s","timestamp":"%s","message":{"content":[{"type":"text","text":"FIRST TURN"}]}}\n' "$id" "$cwd" "$now" >> "$project/$id.part"
mv "$project/$id.part" "$project/$id.jsonl"
if [ "$marker" = yes ]; then
  printf '{"pid":%s,"sessionId":"%s","cwd":"%s","procStart":"%s","version":"2.1.239","kind":"interactive","entrypoint":"cli","status":"idle"}' $$ "$id" "$cwd" "$start" > "$home/.claude/sessions/$$.json"
fi
stty -icanon
[ -f said ] && cat said
printf '\342\235\257\302\240'
[ -f said ] && printf '\0337\r\n────────────\0338'
while :; do dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n' >> keys; done
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

pub(super) struct Claude {
    pub(super) h: Harness,
    client: Client,
    pub(super) pane: String,
    project: PathBuf,
}

impl Claude {
    async fn start(marker: bool) -> Self {
        Self::start_under(marker, None).await
    }

    /// Its box drawn between two rules, with `said` above it.
    async fn start_under(marker: bool, said: Option<&str>) -> Self {
        Self::start_on(Harness::start().await, marker, said).await
    }

    pub(super) async fn start_tweaked(tweak: impl FnOnce(&Path, &mut Config)) -> Self {
        let home = Harness::home();
        let path = home.path().to_path_buf();
        let h = Harness::start_with(home, |config| tweak(&path, config)).await;
        Self::start_on(h, true, None).await
    }

    async fn start_on(h: Harness, marker: bool, said: Option<&str>) -> Self {
        let home = h.home.as_ref().unwrap().path().to_path_buf();
        let work = h.work();
        let claude = claude_at_its_box(&work);
        if let Some(said) = said {
            std::fs::write(work.join("said"), format!("{said}\n\n────────────\n")).unwrap();
        }
        let mut client = h.client().await;
        let pane = client
            .create(
                &[
                    &claude.display().to_string(),
                    &home.display().to_string(),
                    FIRST,
                    if marker { "yes" } else { "no" },
                ],
                json!({ "cwd": work.display().to_string() }),
            )
            .await;
        client
            .pane(&pane, |p| {
                p["agent"] == "claude" && p["has_conversation"] == json!(true)
            })
            .await;
        let cwd = work.canonicalize().unwrap().display().to_string();
        let project = home.join(".claude/projects").join(cwd.replace('/', "-"));
        client
            .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
            .await;
        let page = client.reply("convo").await;
        assert!(page["turns"].to_string().contains("FIRST TURN"), "{page}");
        Self {
            h,
            client,
            pane,
            project,
        }
    }

    fn record(&self, session: &str, uuid: &str, text: &str, ahead: i64) -> String {
        let cwd = self.h.work().canonicalize().unwrap().display().to_string();
        let at = (time::OffsetDateTime::now_utc() + time::Duration::seconds(ahead))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let record = json!({
            "type": "assistant", "uuid": uuid, "cwd": cwd, "timestamp": at, "sessionId": session,
            "message": { "content": [ { "type": "text", "text": text } ] },
        });
        format!("{record}\n")
    }

    /// As if last written at `at`, for a transcript whose turns are stamped ahead of the clock.
    pub(super) fn written_at(&self, session: &str, at: std::time::SystemTime) {
        let file = std::fs::File::options()
            .append(true)
            .open(self.project.join(format!("{session}.jsonl")))
            .unwrap();
        file.set_modified(at).unwrap();
    }

    pub(super) fn transcript(&self, session: &str) -> PathBuf {
        self.project.join(format!("{session}.jsonl"))
    }

    pub(super) fn append(&self, session: &str, line: &str) {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.project.join(format!("{session}.jsonl")))
            .unwrap();
        file.write_all(line.as_bytes()).unwrap();
    }

    fn keys(&self) -> String {
        std::fs::read_to_string(self.h.work().join("keys")).unwrap_or_default()
    }

    /// The status Claude's own marker names.
    fn says(&self, status: &str) {
        let dir = self.h.home.as_ref().unwrap().path().join(".claude/sessions");
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let mut marker: Value = serde_json::from_slice(&std::fs::read(entry.path()).unwrap()).unwrap();
            marker["status"] = json!(status);
            std::fs::write(entry.path(), marker.to_string()).unwrap();
        }
    }

    /// How long until a conversation message carrying `text` reached the client.
    async fn arrives(&mut self, text: &str, since: Instant) -> Duration {
        let pane = self.pane.clone();
        self.client
            .until(&format!("{text:?} in the conversation"), |c| {
                let at = c.others.iter().position(|v| {
                    (v["t"] == "convo" || v["t"] == "convo.turn")
                        && v["pane"] == pane
                        && v["turns"].to_string().contains(text)
                })?;
                Some(c.others.remove(at))
            })
            .await;
        since.elapsed()
    }

    /// Settles past the pump's own floor, so what is measured next is the wake and not the pace.
    async fn quiet(&mut self) {
        self.settle(Duration::from_millis(150)).await;
    }

    async fn settle(&mut self, quiet: Duration) {
        let until = Instant::now() + quiet;
        while let left = until.saturating_duration_since(Instant::now())
            && !left.is_zero()
        {
            self.client.pump(left).await;
        }
    }
}

/// **A line written to the transcript is on the client at once**, rather than at the next of the
/// pump's 400 ms re-reads, which with the reads in step with the writes every one of them would wait
/// most of.
#[tokio::test]
async fn a_line_written_to_the_transcript_reaches_the_client_at_once() {
    let mut c = Claude::start(true).await;
    let mut quickest = Duration::MAX;
    for n in 0..4 {
        c.quiet().await;
        let text = format!("LINE {n}");
        let line = c.record(FIRST, &format!("{FIRST}-line-{n}"), &text, 0);
        let written = Instant::now();
        c.append(FIRST, &line);
        quickest = quickest.min(c.arrives(&text, written).await);
    }
    // The quickest, because a tick delays all four, by 250 ms (measured), and a busy machine only
    // some of them.
    assert!(
        quickest < Duration::from_millis(150),
        "the quickest line took {quickest:?} to arrive"
    );
}

/// **A `/clear` under a harness that names no session is seen when its new transcript appears**
/// (#259). The pane's handle does not move, so the only news is the file, and it used to wait out a
/// 15 s recheck.
#[tokio::test]
async fn a_new_transcript_in_the_panes_directory_replaces_the_conversation_at_once() {
    let mut c = Claude::start(false).await;
    // The old transcript's last write before the `/clear`, from a known moment rather than from
    // however long the start took, which on a fast runner left the new file inside the floor.
    c.append(FIRST, &c.record(FIRST, &format!("{FIRST}-3"), "BEFORE CLEAR", 0));
    c.arrives("BEFORE CLEAR", Instant::now()).await;
    c.settle(LOOK_FLOOR).await;
    let line = c.record(SECOND, &format!("{SECOND}-1"), "AFTER CLEAR", 2);
    let written = Instant::now();
    c.append(SECOND, &line);
    let took = c.arrives("AFTER CLEAR", written).await;
    assert!(
        took < Duration::from_millis(350),
        "the new conversation took {took:?}"
    );
}

/// **What is typed into the box follows the frame that drew it**, not the next of a 100 ms loop:
/// measured from the grid patch carrying the key to the `convo.composer` carrying it.
#[tokio::test]
async fn a_key_typed_into_the_box_follows_its_frame_to_the_reply_box() {
    let mut c = Claude::start(true).await;
    let pane = c.pane.clone();
    let mut typed = String::new();
    let mut slowest = Duration::ZERO;
    for key in ["p", "u", "s", "h", "!"] {
        c.quiet().await;
        typed.push_str(key);
        c.client.type_text(&pane, key).await;
        let want = typed.clone();
        let mut drawn = None;
        let mut composed = None;
        let deadline = Instant::now() + SOON;
        while drawn.is_none() || composed.is_none() {
            assert!(
                Instant::now() < deadline,
                "{want:?} never reached both; screen {:?}",
                c.client.screen(&pane)
            );
            c.client.pump(Duration::from_millis(200)).await;
            if drawn.is_none() && c.client.screen(&pane).iter().any(|r| r.ends_with(want.as_str())) {
                drawn = Some(Instant::now());
            }
            if composed.is_none()
                && let Some(at) = c.client.others.iter().position(|v| {
                    v["t"] == "convo.composer" && v["pane"] == pane && v["text"] == want.as_str()
                })
            {
                c.client.others.remove(at);
                composed = Some(Instant::now());
            }
        }
        slowest = slowest.max(composed.unwrap().saturating_duration_since(drawn.unwrap()));
    }
    assert!(
        slowest < Duration::from_millis(40),
        "the box lagged its frame by {slowest:?}"
    );
}

/// **A reply that ends in a numbered list hides nothing of the box under it**: read as a dialog, it
/// left the reply box not knowing what the pane held, and its message went on the end of that.
#[tokio::test]
async fn a_box_under_a_numbered_list_is_published_as_it_is_typed() {
    let list = "Questions for you?\n  1. Release it?\n  2. Delete it?";
    let mut c = Claude::start_under(true, Some(list)).await;
    let pane = c.pane.clone();
    c.client.type_text(&pane, "half a line").await;
    c.client
        .until("the half-typed line published", |c| {
            c.others
                .iter()
                .any(|v| v["t"] == "convo.composer" && v["pane"] == pane && v["text"] == "half a line")
                .then_some(())
        })
        .await;
}

/// **A pane watched again goes on publishing its box.** A re-watch starts from the pump before it
/// (#409), whose pane had not moved, so the readers chosen when it did were never chosen again:
/// nothing of the box was published for as long as the watch lasted, and the reply box took the
/// last line it had for the pane's.
#[tokio::test]
async fn a_box_watched_again_is_still_published_as_it_is_typed() {
    let mut c = Claude::start(true).await;
    let pane = c.pane.clone();
    for (key, want) in [("hi", "hi"), ("!", "hi!")] {
        c.client.type_text(&pane, key).await;
        c.client
            .until(&format!("{want:?} published"), |c| {
                let at = c
                    .others
                    .iter()
                    .position(|v| v["t"] == "convo.composer" && v["pane"] == pane && v["text"] == want)?;
                Some(c.others.remove(at))
            })
            .await;
        c.client.send(json!({ "t": "unwatch", "pane": pane })).await;
        c.quiet().await;
        c.client
            .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
            .await;
        c.quiet().await;
    }
}

/// **A terminal pane's conversation declares what it can do structurally**, and nothing it can
/// only do by a key the operator types at the terminal: the abilities frame is present and
/// carries the asks and streams the hooks and the transcript provide, with the rest of the
/// key-driven steering and the input left undeclared so the pane draws no control for them.
#[tokio::test]
async fn a_terminal_pane_declares_its_structural_abilities() {
    let mut c = Claude::start(true).await;
    let pane = c.pane.clone();
    let abilities = c
        .client
        .until("the pane's abilities", |c| {
            let at = c
                .others
                .iter()
                .position(|v| v["t"] == "convo.abilities" && v["pane"] == pane)?;
            Some(c.others.remove(at))
        })
        .await;
    let a = &abilities["abilities"];
    let words = |key: &str| -> Vec<String> {
        a[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        words("asks"),
        vec![
            "permission",
            "always",
            "editinput",
            "question",
            "freetext",
            "plan"
        ]
    );
    assert_eq!(words("streams"), vec!["text", "taskoutput", "sublive"]);
    assert_eq!(words("facts"), vec!["trouble"]);
    assert_eq!(
        words("steer"),
        vec!["interrupt"],
        "the one key a press stands for (#700)"
    );
    assert!(words("input").is_empty(), "input beyond text is by key");
    assert!(
        words("lifecycle").is_empty(),
        "a terminal pane's conversation ends with its harness"
    );
}

/// **A stop is one Escape, and only into a turn that is running.** At rest the same key arms the
/// rewind, and a second one opens it (#700), so a press that comes late or twice types nothing.
#[tokio::test]
async fn a_stop_is_one_escape_into_a_running_turn_and_nothing_at_rest() {
    let mut c = Claude::start(true).await;
    let pane = c.pane.clone();
    let state = |c: &mut Client, want: &str| {
        let at = c
            .others
            .iter()
            .position(|v| v["t"] == "convo.state" && v["pane"] == pane && v["state"] == want)?;
        Some(c.others.remove(at))
    };
    let stop = json!({ "t": "convo.steer", "pane": pane, "steer": "interrupt" });
    c.client.until("at rest", |c| state(c, "idle")).await;
    c.client.send(stop.clone()).await;
    c.settle(Duration::from_millis(400)).await;
    assert_eq!(c.keys(), "", "a stop at rest was typed");

    c.says("busy");
    c.client.until("a running turn", |c| state(c, "running")).await;
    c.client.send(stop.clone()).await;
    c.client.send(stop.clone()).await;
    let deadline = Instant::now() + SOON;
    while c.keys().is_empty() {
        assert!(Instant::now() < deadline, "the stop never reached the pane");
        c.settle(Duration::from_millis(50)).await;
    }
    c.settle(Duration::from_millis(400)).await;
    assert_eq!(c.keys(), "1b", "one press, one Escape");

    c.says("waiting");
    c.client.until("a question", |c| state(c, "waiting")).await;
    c.client.send(stop).await;
    c.settle(Duration::from_millis(400)).await;
    assert_eq!(c.keys(), "1b", "a stop answered a dialog");
    c.says("idle");
    c.client.until("at rest again", |c| state(c, "idle")).await;
}

fn thread_cpu() -> Duration {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) },
        0
    );
    Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
}

/// **A pane watched again without an unwatch, as a hub's resync does, leaves one pump behind it.**
/// The first watch's pump was orphaned with its command channel closed, which it took for a wake:
/// it ran as fast as it could, reading every process under the pane each time round, for as long
/// as the socket lived.
#[tokio::test]
async fn a_pane_watched_again_stops_the_pump_of_the_watch_before() {
    let mut c = Claude::start(true).await;
    let pane = c.pane.clone();
    for _ in 0..3 {
        c.client
            .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
            .await;
        c.quiet().await;
    }
    c.settle(Duration::from_secs(1)).await;
    let before = thread_cpu();
    c.settle(Duration::from_secs(2)).await;
    let spent = thread_cpu() - before;
    assert!(
        spent < Duration::from_millis(800),
        "{spent:?} of CPU in two idle seconds"
    );
}

/// **A pane watched again for its terminal alone stops being sent its conversation.**
#[tokio::test]
async fn a_pane_watched_again_without_its_conversation_is_sent_no_more_of_it() {
    let mut c = Claude::start(true).await;
    let pane = c.pane.clone();
    c.client
        .send(json!({ "t": "watch", "pane": pane, "conversation": false }))
        .await;
    c.settle(Duration::from_millis(500)).await;
    let line = c.record(FIRST, &format!("{FIRST}-after"), "AFTER THE CONVERSATION", 0);
    c.append(FIRST, &line);
    c.settle(Duration::from_secs(1)).await;
    let sent = c
        .client
        .others
        .iter()
        .any(|v| v.to_string().contains("AFTER THE CONVERSATION"));
    assert!(
        !sent,
        "the conversation went on after the watch that asked for it"
    );
}

#[tokio::test]
async fn a_search_names_the_pane_a_conversation_is_still_in() {
    let mut claude = Claude::start(true).await;
    let found = claude
        .client
        .manage(json!({ "op": "search.convos", "node": NODE, "query": "first turn" }))
        .await;
    assert_eq!(found["hits"][0]["pane"], claude.pane, "{found}");
    assert_eq!(found["hits"][0]["ended"], json!(false), "{found}");
}
