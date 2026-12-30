//! docs/37 §3: the list pushed to whoever is showing it.

use super::{Desk, pull, rows};
use crate::native::Client;
use crate::paste_mesh::connect;
use kampr_auth::Role;
use serde_json::{Value, json};
use std::time::Duration;

const URL: &str = "https://github.com/Work/klaxon/pull/1";

async fn watching(client: &mut Client) -> Value {
    client.send(json!({ "t": "prs.watch" })).await;
    client.reply("prs").await["pulls"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_somebody_shows_follows_github_and_every_other_device() {
    let mut desk = Desk::start().await;
    desk.peer.put("feed", "one");
    desk.peer.finds("direct", 1, &[pull(1, "sam", json!([]))]);
    let mut phone = connect(&desk.herd, Role::Full).await;
    assert_eq!(rows(&watching(&mut phone).await), [(1, "needs", "asked", true)]);

    // Somebody else opening theirs is answered with what is held, and has the feed looked at.
    let read = desk.peer.searches();
    let mut reader = connect(&desk.herd, Role::Readonly).await;
    assert_eq!(rows(&watching(&mut reader).await), [(1, "needs", "asked", true)]);
    assert_eq!(desk.peer.searches(), read, "what is held is given again");

    assert_eq!(desk.op("prs.seen", json!({ "args": [URL] })).await["ok"], true);
    for client in [&mut phone, &mut reader] {
        // Sooner than the watch's own look round, which would find it too.
        let told = client
            .until_within("the look", Duration::from_secs(5), |c| {
                c.others
                    .iter()
                    .position(|m| m["t"] == "prs")
                    .map(|at| c.others.remove(at))
            })
            .await;
        assert_eq!(rows(&told["pulls"]), [(1, "needs", "asked", false)], "{told}");
    }

    let two = [pull(1, "sam", json!([])), pull(2, "sam", json!([]))];
    desk.peer.finds("direct", 2, &two);
    desk.peer.put("feed", "two");
    let mut wakes = connect(&desk.herd, Role::Full).await;
    watching(&mut wakes).await;
    let told = phone
        .until_within("the new one", Duration::from_secs(20), |c| {
            let told = c.others.iter().rfind(|m| m["t"] == "prs")?;
            (rows(&told["pulls"]).len() == 2).then(|| told.clone())
        })
        .await;
    assert_eq!(rows(&told["pulls"])[0], (2, "needs", "asked", true), "{told}");
}
