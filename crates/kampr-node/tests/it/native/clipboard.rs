//! What a program copies reaches the device last used on its pane, and no other (docs/34).

use super::*;
use base64::Engine;

fn copies(text: &str) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(text);
    format!("\u{1b}]52;c;{b64}\u{7}")
}

/// A pane that writes back whatever it is sent, so a test copies by typing the sequence.
async fn echoing(client: &mut Client) -> String {
    let script = "stty raw -echo; echo READY; exec cat";
    let id = client.create(&["sh", "-c", script], json!({})).await;
    client.watch(&id, false).await;
    client.shows(&id, "READY").await;
    id
}

async fn nothing_copied(client: &mut Client, why: &str) {
    let until = tokio::time::Instant::now() + Duration::from_millis(500);
    while let Some(left) = until.checked_duration_since(tokio::time::Instant::now()) {
        client.pump(left).await;
    }
    let got: Vec<_> = client.others.iter().filter(|v| v["t"] == "clipboard").collect();
    assert!(got.is_empty(), "{why}: {got:?}");
}

#[tokio::test]
async fn a_copy_goes_to_the_device_last_used_on_the_pane() {
    let h = Harness::start().await;
    let mut desk = h.client().await;
    let mut phone = h.client().await;
    let id = echoing(&mut desk).await;

    desk.type_text(&id, &copies("from the desk\n")).await;
    let got = desk.reply("clipboard").await;
    assert_eq!(
        got,
        json!({ "t": "clipboard", "pane": id, "text": "from the desk\n", "bytes": 14 })
    );

    phone.watch(&id, false).await;
    phone.shows(&id, "READY").await;
    phone.type_text(&id, &copies("from the phone")).await;
    assert_eq!(phone.reply("clipboard").await["text"], "from the phone");
    nothing_copied(&mut desk, "the phone was used last").await;

    phone.send(json!({ "t": "unwatch", "pane": id })).await;
    phone.type_text(&id, &copies("nobody here")).await;
    assert_eq!(desk.reply("clipboard").await["text"], "nobody here");
    nothing_copied(&mut phone, "it stopped looking").await;

    desk.type_text(&id, "\u{1b}]52;c;?\u{7}\u{1b}]52;p;aGk=\u{7}")
        .await;
    nothing_copied(&mut desk, "a read and a primary selection").await;
}

#[tokio::test]
async fn a_copy_made_while_nobody_looked_or_before_a_restart_is_not_made_again() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = echoing(&mut client).await;
    client.send(json!({ "t": "unwatch", "pane": id })).await;
    client.type_text(&id, &copies("unseen")).await;
    nothing_copied(&mut client, "nobody was looking").await;
    client.watch(&id, false).await;
    nothing_copied(&mut client, "watching is not copying").await;
    client.type_text(&id, &copies("seen")).await;
    assert_eq!(client.reply("clipboard").await["text"], "seen");

    drop(client);
    let h = h.restart().await;
    let mut client = h.client().await;
    client.pane(&id, |_| true).await;
    client.watch(&id, false).await;
    client.shows(&id, "READY").await;
    nothing_copied(&mut client, "the log was replayed").await;
}

/// The hub's own client takes it whichever width it watches at, and the hub settles between its
/// clients itself: the peer sees one hub.
#[tokio::test]
async fn a_copy_on_a_peer_reaches_the_hubs_client_last_used_on_it() {
    let mut f = crate::paste_mesh::Fixture::start().await;
    let id = f.pane().await;
    let mut phone = crate::paste_mesh::connect(&f.herd, Role::Full).await;
    phone
        .send(json!({ "t": "watch", "pane": id, "scrollback": false, "reflow": { "cols": 40 } }))
        .await;
    phone.shows(&id, "READY").await;

    phone.type_text(&id, &(copies("to the phone") + "\n")).await;
    assert_eq!(
        phone.reply("clipboard").await,
        json!({ "t": "clipboard", "pane": id, "text": "to the phone", "bytes": 12 })
    );
    nothing_copied(&mut f.client, "the phone was used last").await;

    f.client.type_text(&id, &(copies("to the desk") + "\n")).await;
    assert_eq!(f.client.reply("clipboard").await["text"], "to the desk");
    nothing_copied(&mut phone, "the desk was used last").await;
}
