//! `pane.clear`: the screen and the scrollback go, the line the cursor is on stays.

use super::*;

const PROMPT: &str = "kampr$ ";

async fn bash(h: &Harness, client: &mut Client) -> String {
    let rc = h.work().join("rc");
    std::fs::write(&rc, format!("PS1='{PROMPT}'\nPROMPT_COMMAND=\n")).unwrap();
    let id = client
        .create(
            &["bash", "--noprofile", "--rcfile", rc.to_str().unwrap(), "-i"],
            json!({ "cwd": h.work() }),
        )
        .await;
    client.watch(&id, true).await;
    client.shows(&id, PROMPT.trim()).await;
    id
}

async fn clear(client: &mut Client, id: &str) -> Value {
    client.manage(json!({ "op": "pane.clear", "at": id })).await
}

fn drawn(c: &Client, id: &str) -> Vec<String> {
    let mut rows = c.screen(id);
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows
}

async fn found(client: &mut Client, id: &str, query: &str) -> u64 {
    client
        .send(json!({ "t": "find", "pane": id, "query": query, "rid": "1" }))
        .await;
    client.reply("find").await["total"].as_u64().unwrap()
}

async fn settled(client: &mut Client, id: &str, want: &[&str]) {
    client
        .until(&format!("{want:?} on screen"), |c| {
            (drawn(c, id) == want).then_some(())
        })
        .await;
}

async fn ends(client: &mut Client, id: &str, want: &[&str]) {
    client
        .until(&format!("{want:?} at the foot of the screen"), |c| {
            drawn(c, id)
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .ends_with(want)
                .then_some(())
        })
        .await;
}

#[tokio::test]
async fn a_cleared_bash_keeps_its_prompt_line_and_nothing_else_across_a_restart() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let mut other = h.client().await;
    let id = bash(&h, &mut client).await;
    other.watch(&id, true).await;
    client.type_text(&id, "seq 1 300\r").await;
    client
        .until("the history", |c| {
            c.history
                .get(&id)
                .is_some_and(|rows| rows.iter().any(|r| r == "250"))
                .then_some(())
        })
        .await;
    client.type_text(&id, "echo half").await;
    client.shows(&id, "echo half").await;
    let era = client.docs[&id]["era"].clone();

    let cleared = clear(&mut client, &id).await;
    assert_eq!(cleared["ok"], json!(true), "{cleared}");
    for c in [&mut client, &mut other] {
        settled(c, &id, &["kampr$ echo half"]).await;
        c.until("no history", |c| {
            let rows = c.history.get(&id).map_or(0, Vec::len);
            (c.docs[&id]["era"] != era || c.docs[&id]["total_rows"] == json!(0))
                .then_some(())
                .filter(|_| rows == 0)
        })
        .await;
    }
    assert_eq!(found(&mut client, &id, "250").await, 0);
    client.pane(&id, |p| p["scrollback_rows"] == json!(0)).await;

    client.type_text(&id, " way\r").await;
    settled(&mut client, &id, &["kampr$ echo half way", "half way", "kampr$"]).await;

    drop(client);
    drop(other);
    let h = h.restart().await;
    let mut client = h.client().await;
    client.pane(&id, |_| true).await;
    client.watch(&id, true).await;
    settled(&mut client, &id, &["kampr$ echo half way", "half way", "kampr$"]).await;
    assert_eq!(found(&mut client, &id, "250").await, 0);
    client.type_text(&id, "seq 1 60\r").await;
    client.shows(&id, "60").await;
    assert_eq!(found(&mut client, &id, "250").await, 0, "what scrolls off is new");
}

/// A prompt too long for one row is one line to whoever reads it, and an editor's redraw counts
/// its rows from the first.
#[tokio::test]
async fn a_prompt_line_wrapped_over_rows_is_kept_whole() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = bash(&h, &mut client).await;
    client.type_text(&id, "seq 1 40\r").await;
    ends(&mut client, &id, &["40", PROMPT.trim()]).await;
    let long = format!("echo {}", "abcdefghij".repeat(10));
    let line = format!("{PROMPT}{long}");
    client.type_text(&id, &long).await;
    ends(&mut client, &id, &[&line[..80], &line[80..]]).await;
    let ack = clear(&mut client, &id).await;
    assert_eq!(ack["ok"], json!(true), "{ack}");
    settled(&mut client, &id, &[&line[..80], &line[80..]]).await;
    client.type_text(&id, "\x15echo short\r").await;
    settled(&mut client, &id, &["kampr$ echo short", "short", "kampr$"]).await;
}

/// It types nothing and answers nothing, and a program drawing its own screen is left alone.
#[tokio::test]
async fn a_clear_types_nothing_and_is_refused_under_a_full_screen_program_and_an_agent() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client
        .create(&["sh", "-c", "seq 1 5; printf 'half'; exec cat -v"], json!({}))
        .await;
    client.watch(&id, true).await;
    client.shows(&id, "half").await;
    assert_eq!(clear(&mut client, &id).await["ok"], json!(true));
    settled(&mut client, &id, &["half"]).await;
    client.type_text(&id, "x\r").await;
    settled(&mut client, &id, &["halfx", "x"]).await;

    let full = client
        .create(
            &["sh", "-c", "seq 1 5; printf '\\033[?1049hTUI'; exec cat"],
            json!({}),
        )
        .await;
    client.watch(&full, true).await;
    client.shows(&full, "TUI").await;
    let refused = clear(&mut client, &full).await;
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert!(
        refused["message"].as_str().unwrap().contains("full-screen"),
        "{refused}"
    );
    client.shows(&full, "TUI").await;

    let agent = client
        .create(
            &["bash", "-c", "printf 'asking'; exec -a claude sleep 60"],
            json!({}),
        )
        .await;
    client.watch(&agent, true).await;
    client.shows(&agent, "asking").await;
    client.pane(&agent, |p| p["agent"] == json!("claude")).await;
    let refused = clear(&mut client, &agent).await;
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|m| m.contains("agent is drawing")),
        "{refused}"
    );
    client.shows(&agent, "asking").await;

    let gone = clear(&mut client, &format!("{NODE}/n:nobody")).await;
    assert_eq!(gone["ok"], json!(false), "{gone}");
}
