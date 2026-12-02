use super::Harness;
use crate::paste_mesh::Upload;
use serde_json::json;

/// With no hub in between, the same: what is typed after a file lands after its path.
#[tokio::test]
async fn a_chunked_paste_into_this_nodes_own_pane_types_its_path_before_what_follows() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client
        .create(&["sh", "-c", "stty -echo; echo READY; exec cat"], json!({}))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "READY").await;
    let up = Upload::open(&mut client, 1, &id, "aGk=", json!({ "id": "c1" })).await;
    client.type_text(&id, "AFTER\n").await;
    client.send(json!({ "t": "ping", "n": 9 })).await;
    assert_eq!(
        client.reply("pong").await["n"],
        9,
        "the socket stopped being read behind a paste"
    );
    up.finish(&mut client).await;
    let answer = client.reply("pasted").await;
    let screen = client.shows(&id, "AFTER").await.concat();
    let path = answer["path"].as_str().expect("a path");
    assert!(screen.contains(&format!("{path} AFTER")), "{screen}");
    let body = std::fs::read(path).expect("the file");
    assert_eq!(body, b"hi");
}

#[tokio::test]
async fn an_empty_file_is_refused_at_once_and_holds_no_typing() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client
        .create(&["sh", "-c", "stty -echo; echo READY; exec cat"], json!({}))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "READY").await;
    crate::paste_mesh::refused_when_empty(&mut client, &id).await;
}

#[tokio::test]
async fn typing_held_behind_a_paste_is_bounded() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = client
        .create(&["sh", "-c", "stty -echo; echo READY; exec cat"], json!({}))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "READY").await;
    Upload::open(&mut client, 1, &id, "aGk=", json!({ "id": "c1" })).await;
    for n in 0..1100 {
        client.type_text(&id, &format!("line {n}\n")).await;
    }
    let answer = client.reply("pasted").await;
    assert_eq!(
        answer["refused"], "too much was typed while it was on its way",
        "{answer}"
    );
    client
        .until_within("the last line typed", std::time::Duration::from_secs(60), |c| {
            c.screen(&id)
                .iter()
                .any(|r| r.contains("line 1099"))
                .then_some(())
        })
        .await;
}
