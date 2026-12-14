//! A Claude turn stopped before it wrote anything puts its prompt back in the box and keeps no
//! record of taking it back (#700), so the conversation must not go on showing it as sent.

use super::*;

const SESSION: &str = "70707070-7070-4070-8070-707070707070";

/// A `claude` that keeps its box itself, as the real one does in raw mode: a carriage return
/// files the box as a prompt and starts a turn, and an Escape before anything is written ends the
/// turn and puts the prompt back in the box, writing nothing about it.
fn claude_that_puts_back(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude");
    let script = r#"#!/bin/sh
home=$1; id=$2
cwd=$(pwd -P)
start=$(cut -d' ' -f22 /proc/$$/stat 2>/dev/null || LC_ALL=C TZ=UTC ps -o lstart= -p $$ | sed 's/^ *//; s/ *$//')
project="$home/.claude/projects/$(printf %s "$cwd" | tr / -)"
transcript="$project/$id.jsonl"
mkdir -p "$project" "$home/.claude/sessions"
stamp() { date -u +%Y-%m-%dT%H:%M:%S.999Z; }
marker() {
  printf '{"pid":%s,"sessionId":"%s","cwd":"%s","procStart":"%s","version":"2.1.326","kind":"interactive","entrypoint":"cli","status":"%s"}' $$ "$id" "$cwd" "$start" "$1" > "$home/.claude/sessions/$$.json"
}
printf '{"type":"user","uuid":"%s-1","cwd":"%s","timestamp":"%s","message":{"role":"user","content":"hello"}}\n' "$id" "$cwd" "$(stamp)" > "$project/$id.part"
printf '{"type":"assistant","uuid":"%s-2","parentUuid":"%s-1","cwd":"%s","timestamp":"%s","message":{"content":[{"type":"text","text":"FIRST TURN"}]}}\n' "$id" "$id" "$cwd" "$(stamp)" >> "$project/$id.part"
mv "$project/$id.part" "$transcript"
marker idle
stty raw -echo
text=; prompt=; busy=
draw() { printf '\033[2J\033[H\342\235\257\302\240%s' "$text"; }
draw
while :; do
  c=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
  case $c in
    0d)
      [ -n "$text" ] || continue
      n=$((n + 1))
      printf '{"type":"user","uuid":"%s-p%s","parentUuid":"%s-2","cwd":"%s","timestamp":"%s","message":{"role":"user","content":"%s"}}\n' "$id" "$n" "$id" "$cwd" "$(stamp)" "$text" >> "$transcript"
      prompt=$text; text=; busy=yes
      marker busy ;;
    1b)
      [ -n "$busy" ] || continue
      busy=; text=$prompt
      marker idle ;;
    *) text="$text$(printf "\\$(printf %03o "0x$c")")" ;;
  esac
  draw
done
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn page_of(frame: &Value) -> String {
    frame["turns"].to_string()
}

fn withdrawn(frame: &Value, id: &str) -> bool {
    frame["turns"]
        .as_array()
        .is_some_and(|turns| turns.iter().any(|t| t["id"] == id && t["blocks"] == json!([])))
}

async fn opened(client: &mut Client, pane: &str, what: &str) -> Value {
    client
        .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    let page = client
        .until(what, |c| {
            let at = c.others.iter().position(|v| v["t"] == "convo")?;
            Some(c.others.remove(at))
        })
        .await;
    assert!(page_of(&page).contains("FIRST TURN"), "{page}");
    page
}

/// **A prompt Claude put back in its box is off the conversation**, at once, on the conversation
/// another client opens, and on one opened again; and the prompt sent again is drawn.
#[tokio::test]
async fn a_prompt_stopped_before_any_answer_is_taken_off_the_conversation() {
    let h = Harness::start().await;
    let home = h.home.as_ref().unwrap().path().to_path_buf();
    let work = h.work();
    let claude = claude_that_puts_back(&work);
    let mut client = h.client().await;
    let pane = client
        .create(
            &[
                &claude.display().to_string(),
                &home.display().to_string(),
                SESSION,
            ],
            json!({ "cwd": work.display().to_string() }),
        )
        .await;
    client
        .pane(&pane, |p| {
            p["agent"] == "claude" && p["has_conversation"] == json!(true)
        })
        .await;
    opened(&mut client, &pane, "the conversation").await;
    let prompt = format!("{SESSION}-p1");

    client.type_text(&pane, "any gaps").await;
    client.type_text(&pane, "\r").await;
    client
        .until("the prompt in the conversation", |c| {
            let at = c.others.iter().position(|v| {
                v["t"] == "convo.turn" && v["pane"] == pane && page_of(v).contains("any gaps")
            })?;
            Some(c.others.remove(at))
        })
        .await;
    client
        .until("a running turn", |c| {
            c.others
                .iter()
                .any(|v| v["t"] == "convo.state" && v["pane"] == pane && v["state"] == "running")
                .then_some(())
        })
        .await;

    client
        .send(json!({ "t": "convo.steer", "pane": pane, "steer": "interrupt" }))
        .await;
    client
        .until("the box reading back the prompt", |c| {
            c.others
                .iter()
                .any(|v| v["t"] == "convo.composer" && v["pane"] == pane && v["text"] == "any gaps")
                .then_some(())
        })
        .await;
    client
        .until("the prompt withdrawn", |c| {
            c.others
                .iter()
                .any(|v| v["t"] == "convo.turn" && v["pane"] == pane && withdrawn(v, &prompt))
                .then_some(())
        })
        .await;

    let mut other = h.client().await;
    let theirs = opened(&mut other, &pane, "the conversation another client opens").await;
    assert!(!page_of(&theirs).contains("any gaps"), "another client: {theirs}");

    drop(other);
    drop(client);
    let mut client = h.client().await;
    let again = opened(&mut client, &pane, "the conversation opened again").await;
    assert!(!page_of(&again).contains("any gaps"), "opened again: {again}");

    client.type_text(&pane, "\r").await;
    let sent_again = format!("{SESSION}-p2");
    // A page served fresh (the node reading the transcript again) carries it as well as a turn does.
    let drawn = |c: &Client| {
        c.others.iter().any(|v| {
            (v["t"] == "convo.turn" || v["t"] == "convo")
                && v["pane"] == pane
                && v["turns"].as_array().is_some_and(|t| {
                    t.iter()
                        .any(|t| t["id"] == sent_again && t["blocks"] != json!([]))
                })
        })
    };
    let deadline = tokio::time::Instant::now() + SOON;
    while !drawn(&client) && tokio::time::Instant::now() < deadline {
        client.pump(Duration::from_millis(200)).await;
    }
    // Failing only on a loaded runner, so it says what did arrive rather than only that this did not.
    let heard: Vec<&Value> = client
        .others
        .iter()
        .filter(|v| v["pane"] == pane && v["t"].as_str().is_some_and(|t| t.starts_with("convo")))
        .collect();
    assert!(
        drawn(&client),
        "the prompt sent again never arrived; transcript: {:?}; heard: {heard:?}",
        std::fs::read_to_string(
            home.join(".claude/projects")
                .join(
                    work.canonicalize()
                        .unwrap()
                        .display()
                        .to_string()
                        .replace('/', "-")
                )
                .join(format!("{SESSION}.jsonl"))
        )
    );
}
