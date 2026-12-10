//! docs/31 §5: what a node says it listens on, and which pane each port is in.

use super::{Harness, NODE};
use serde_json::{Value, json};

fn listed(node: &Value, port: u16) -> Option<Value> {
    node["ports"]
        .as_array()?
        .iter()
        .find(|p| p["port"] == port)
        .cloned()
}

/// A port a dev server would pick: free, and below the range the kernel hands out for port 0.
/// Each call starts past the last one's, because a port found free here is only taken once the
/// server it is for has started, and `cargo test` runs these side by side in one process.
fn chosen_port() -> u16 {
    static TAKEN: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let ephemeral = kampr_proc::ephemeral_ports();
    let from = 20000 + (std::process::id() % 5000) as u16;
    let from = from + TAKEN.fetch_add(10, std::sync::atomic::Ordering::Relaxed);
    (from..*ephemeral.start())
        .find(|&port| std::net::TcpListener::bind(("127.0.0.1", port)).is_ok())
        .expect("a free port below the ephemeral range")
}

struct Server(std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Not `http.server`: on a macOS CI runner it took about 30 s from starting to listening, twice
/// the wait a test gives it.
fn listener(port: u16) -> String {
    format!(
        "import socket, time; s = socket.socket(); s.bind(('127.0.0.1', {port})); s.listen(); time.sleep(600)"
    )
}

fn python_server(port: u16) -> Server {
    Server(
        std::process::Command::new("python3")
            .args(["-c", &listener(port)])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("python3"),
    )
}

#[tokio::test]
async fn a_dev_server_is_on_the_nodes_entry_and_ports_nobody_chose_are_not() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    client
        .until("the node's first scan", |c| {
            c.nodes.get(NODE)?.get("ports").map(drop)
        })
        .await;
    let handed_out = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let handed_out = handed_out.local_addr().expect("an address").port();
    let own = std::net::TcpListener::bind(("127.0.0.1", chosen_port())).expect("a port");
    let own = own.local_addr().expect("an address").port();
    let port = chosen_port();
    let server = python_server(port);
    let (entry, node) = client
        .until(&format!("{port} on the node"), |c| {
            let node = c.nodes.get(NODE)?;
            Some((listed(node, port)?, node.clone()))
        })
        .await;
    assert_eq!(entry["pid"], json!(server.0.id()), "{entry}");
    let command = entry["command"].as_str().unwrap_or_default().to_ascii_lowercase();
    assert!(command.starts_with("python"), "macOS names it Python: {entry}");
    assert!(node["addrs"].is_array(), "{node}");
    assert_eq!(listed(&node, handed_out), None, "an ephemeral port: {node}");
    assert_eq!(listed(&node, own), None, "the node's own port: {node}");
}

#[tokio::test]
async fn a_server_started_in_a_session_is_a_port_on_that_pane() {
    let port = chosen_port();
    let h = Harness::start().await;
    let mut client = h.client().await;
    let serve = format!("python3 -c \"{}\"; :", listener(port));
    let id = client.create(&["sh", "-c", &serve], json!({})).await;
    let pane = client
        .pane(&id, |p| p["ports"].as_array().is_some_and(|a| !a.is_empty()))
        .await;
    assert_eq!(pane["ports"], json!([port]), "{pane}");
    let node = client.nodes.get(NODE).cloned().expect("the node");
    let command = listed(&node, port).and_then(|p| p["command"].as_str().map(str::to_ascii_lowercase));
    assert!(command.is_some_and(|c| c.starts_with("python")), "{node}");
}
