//! docs/37 §3: when machines are asked who they are logged in as.

use super::{Desk, Machine};
use crate::mesh_files::Joined;
use kampr_auth::Role;
use serde_json::{Value, json};
use std::time::Duration;

const KEY: &str = "7777777777777777777777777777777777777777777777777777777777777777";

impl Machine {
    pub(super) fn is_let_in_to(&self, orgs: &[&str]) {
        let nodes: Vec<Value> = orgs.iter().map(|org| json!({ "login": org })).collect();
        let said = json!({ "data": { "viewer": { "organizations": { "nodes": nodes } } } });
        self.put("orgs", &said.to_string());
    }

    fn asked(&self, what: &str) -> usize {
        let bodies = std::fs::read_to_string(self.at("bodies")).unwrap_or_default();
        bodies.lines().filter(|body| body.contains(what)).count()
    }
}

fn blocked(pulls: &Value) -> Vec<&Value> {
    let accounts = pulls["accounts"].as_array().expect("accounts").iter();
    accounts.map(|account| &account["blocked"]).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_made_just_now_is_seen_by_whoever_presses_refresh_and_not_asked_for_by_the_watch() {
    let mut desk = Desk::start().await;
    desk.peer.is_let_in_to(&["iflix"]);
    desk.peer.put("feed", "one");
    assert_eq!(blocked(&desk.list(None).await), [&json!(["work"])]);
    desk.peer.is_let_in_to(&["iflix", "Work"]);
    tokio::time::sleep(Duration::from_millis(15100)).await;

    // Each rule kept has the watch look at once, and a feed that has moved has it read.
    let rule = |name: &str| json!({ "rule": { "name": name, "on": ["pr.asked"], "start": "auto", "do": [{ "act": "run", "args": ["true"], "node": "x" }] } });
    for (at, feed) in ["one", "two", "three"].into_iter().enumerate() {
        desk.hub.put("feed", feed);
        desk.peer.put("feed", feed);
        assert_eq!(desk.op("auto.set", rule(feed)).await["ok"], true);
        let looked = |desk: &Desk| {
            let calls = |of: &Machine| std::fs::read_to_string(of.at("calls")).unwrap_or_default();
            let all = calls(&desk.hub) + &calls(&desk.peer);
            all.lines().filter(|call| call.contains("notifications")).count()
        };
        for _ in 0..200 {
            if looked(&desk) > at {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(looked(&desk) > at, "the watch never looked");
    }
    let searches = |desk: &Desk| desk.hub.asked("search(") + desk.peer.asked("search(");
    for _ in 0..200 {
        if searches(&desk) >= 10 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let calls = |of: &Machine| std::fs::read_to_string(of.at("calls")).unwrap_or_default();
    assert!(
        searches(&desk) >= 10,
        "the watch never read: {} searches\nthe hub's gh was asked\n{}the peer's\n{}",
        searches(&desk),
        calls(&desk.hub),
        calls(&desk.peer),
    );
    assert_eq!(
        (desk.hub.asked("organizations"), desk.peer.asked("organizations")),
        (1, 1)
    );

    for _ in 0..2 {
        let pulls = desk.list(Some("fresh")).await;
        assert_eq!(blocked(&pulls), [&Value::Null], "{pulls}");
        assert_eq!(pulls["accounts"][0]["node"], desk.herd.peer_id(), "{pulls}");
    }
    assert_eq!(
        desk.peer.asked("organizations"),
        2,
        "two presses are one question"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_joins_is_asked_at_once_and_the_others_are_not_asked_again() {
    let mut desk = Desk::start().await;
    desk.peer.is_let_in_to(&["iflix"]);
    assert_eq!(blocked(&desk.list(None).await), [&json!(["work"])]);
    let late = Machine::new(&["iflix", "Work"]);
    let env = late.env();
    let joined = Joined::to(
        &desk.herd.c,
        KEY,
        "late",
        Role::Full,
        |config| config.git.env = Some(env),
        |out| out,
    )
    .await;
    let id = joined.peer.node_id().to_string();
    let able = |node: &Value| {
        node["ops"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(|op| op == "prs.read"))
    };
    desk.client
        .until("the late machine", |c| {
            c.nodes.get(&id).filter(|node| able(node)).map(|_| ())
        })
        .await;
    let pulls = desk.list(None).await;
    assert_eq!(pulls["accounts"][0]["node"], id, "{pulls}");
    assert_eq!(blocked(&pulls), [&Value::Null], "{pulls}");
    assert_eq!(
        (desk.hub.asked("organizations"), desk.peer.asked("organizations")),
        (1, 1)
    );
}
