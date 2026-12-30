//! Ports of the herd's machines opened in a browser, against a node that mints the address.

use crate::admin::{Hub, hub};
use crossterm::event::KeyCode;
use serde_json::{Value, json};
use std::cell::RefCell;

const MINTED: &str = "https://5173-devbox.k.example.com/_kampr/open?t=tkt";

thread_local! {
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn opener(url: &str) -> bool {
    OPENED.with_borrow_mut(|all| all.push(url.to_string()));
    true
}

fn opened() -> Vec<String> {
    OPENED.with_borrow(Clone::clone)
}

/// A pane on `on`, serving 5173, in a herd of this machine and another.
async fn serving(role: &'static str, on: &str, remote: bool) -> Hub {
    let mut hub = hub(role, None).await;
    hub.app.open_with(opener, remote);
    let nodes = json!([
        { "id": "01JNODE", "name": "comingclean", "kind": "local", "online": true, "addrs": ["192.168.1.6"],
          "ports": [{ "port": 5173, "command": "vite" }] },
        { "id": "01JPEER", "name": "devbox", "kind": "peer", "online": true, "reachable": true,
          "addrs": ["192.168.1.9"],
          "ports": [{ "port": 3000, "command": "node" }, { "port": 5173, "command": "vite" },
                    { "port": 5432, "command": "postgres", "web": false }] },
    ]);
    let pane = json!({ "id": "01JNODE/w1:p1", "node_id": on, "workspace_id": "01JNODE/w1",
        "tab_id": "01JNODE/w1:t1", "workspace": "herdr", "agent": "claude", "converses": true,
        "agent_status": "working", "rows": 4, "cols": 12, "ports": [5173] });
    hub.say
        .send(json!({ "t": "herd", "nodes": nodes, "panes": [pane] }))
        .expect("a socket");
    hub.shows(" :5173").await;
    hub
}

fn asked(hub: &Hub) -> Vec<Value> {
    let asked = hub.asked.lock().unwrap();
    let forwards = asked.iter().filter(|(route, _)| route == "POST /api/forward");
    forwards.map(|(_, body)| body.clone()).collect()
}

type Way = fn(&mut Hub);

#[tokio::test]
async fn a_port_on_another_machine_opens_through_the_forward_from_every_way_in() {
    let ways: [(Way, &str); 4] = [
        (|hub| hub.click(" :5173"), "/"),
        (
            |hub| {
                hub.prefixed('i');
                hub.painted();
                hub.code(KeyCode::Enter);
            },
            "/",
        ),
        (
            |hub| {
                hub.app
                    .open_link("http://localhost:5173/app/?a=%2F#top", Some("01JPEER"))
            },
            "/app/?a=%2F#top",
        ),
        (
            |hub| {
                hub.app
                    .open_link("https://192.168.1.9:5173/somedir", Some("01JNODE"))
            },
            "/somedir",
        ),
    ];
    for (way, path) in ways {
        OPENED.take();
        let mut hub = serving("full", "01JPEER", false).await;
        way(&mut hub);
        hub.shows("opened :5173 on devbox").await;
        assert_eq!(opened(), [MINTED]);
        assert_eq!(
            asked(&hub),
            [json!({ "node": "01JPEER", "port": 5173, "path": path })]
        );
    }
}

#[tokio::test]
async fn this_pane_leads_its_machines_ports_and_a_database_is_not_among_them() {
    let mut hub = serving("full", "01JPEER", false).await;
    hub.prefixed('i');
    let screen = hub.shows("ports on devbox").await;
    let at = |what: &str| {
        screen
            .find(what)
            .unwrap_or_else(|| panic!("no {what}:\n{screen}"))
    };
    assert!(at("this pane · vite") < at(":3000"), "{screen}");
    assert!(at(":3000") < at("192.168.1.9"), "{screen}");
    assert!(!screen.contains("5432"), "{screen}");
    assert_eq!(asked(&hub), [Value::Null; 0], "listing opens nothing");
}

#[tokio::test]
async fn a_port_on_the_machine_this_client_is_on_needs_no_forward() {
    let mut hub = serving("full", "01JNODE", false).await;
    hub.click(" :5173");
    hub.shows("opened :5173").await;
    hub.app.open_link("http://localhost:5173/app", Some("01JNODE"));
    hub.app.open_link("https://herdr.dev/docs", Some("01JNODE"));
    assert_eq!(
        opened(),
        [
            "http://localhost:5173/",
            "http://localhost:5173/app",
            "https://herdr.dev/docs"
        ]
    );
    assert_eq!(asked(&hub), [Value::Null; 0]);
}

#[tokio::test]
async fn over_ssh_the_address_goes_to_the_clipboard_and_no_browser_is_started() {
    let mut hub = serving("full", "01JNODE", true).await;
    hub.click(" :5173");
    hub.shows("on your clipboard").await;
    assert_eq!(opened(), [""; 0]);
    assert_eq!(
        asked(&hub),
        [json!({ "node": "01JNODE", "port": 5173, "path": "/" })]
    );
}

#[tokio::test]
async fn a_read_only_device_opens_no_port() {
    let mut hub = serving("readonly", "01JPEER", false).await;
    hub.click(" :5173");
    hub.shows("read-only").await;
    assert_eq!(asked(&hub), [Value::Null; 0]);
}
