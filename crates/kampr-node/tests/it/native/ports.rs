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
/// A port found free here is only taken once the server it is for has started, so each process has
/// ten of its own by pid, which `nextest` runs side by side, and each call in one takes the next.
fn chosen_port() -> u16 {
    static TAKEN: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let ephemeral = kampr_proc::ephemeral_ports();
    let from = 20000 + (std::process::id() % 1200) as u16 * 10;
    let from = from + TAKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
fn listener(host: &str, port: u16) -> String {
    format!(
        "import socket, time; s = socket.create_server(('{host}', {port}), family=socket.AF_INET6 if ':' in '{host}' else socket.AF_INET); time.sleep(600)"
    )
}

fn python_server(port: u16) -> Server {
    Server(
        std::process::Command::new("python3")
            .args(["-c", &listener("127.0.0.1", port)])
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
    let h = Harness::start().await;
    let mut client = h.client().await;
    let lan = kampr_proc::addresses()
        .first()
        .expect("a LAN address")
        .to_string();
    for host in ["127.0.0.1", &lan] {
        let port = chosen_port();
        let serve = format!("python3 -c \"{}\"; :", listener(host, port));
        let id = client.create(&["sh", "-c", &serve], json!({})).await;
        let pane = client
            .pane(&id, |p| p["ports"].as_array().is_some_and(|a| !a.is_empty()))
            .await;
        assert_eq!(pane["ports"], json!([port]), "{host}: {pane}");
        let node = client.nodes.get(NODE).cloned().expect("the node");
        let command = listed(&node, port).and_then(|p| p["command"].as_str().map(str::to_ascii_lowercase));
        assert!(command.is_some_and(|c| c.starts_with("python")), "{host}: {node}");
    }
}

/// Answers every connection with `reply` once it has been asked something.
fn answering(port: u16, reply: &str) -> String {
    format!(
        "import socket; s = socket.socket(); s.bind(('127.0.0.1', {port})); s.listen(); \
         [(c.recv(512), c.sendall(b'{reply}'), c.close()) for c, _ in iter(s.accept, None)]"
    )
}

#[tokio::test]
async fn a_port_that_does_not_answer_http_stays_on_the_machine_and_off_its_pane() {
    let (web, other) = (chosen_port(), chosen_port());
    let h = Harness::start().await;
    let mut client = h.client().await;
    let serve = format!(
        "python3 -c \"{}\" & python3 -c \"{}\"; wait",
        answering(web, "HTTP/1.0 200 OK\\r\\n\\r\\n"),
        answering(other, "SSH-2.0-test\\r\\n"),
    );
    let id = client.create(&["sh", "-c", &serve], json!({})).await;
    let node = client
        .until("both ports asked", |c| {
            let node = c.nodes.get(NODE)?;
            let asked = listed(node, web)?.get("web").is_some() && listed(node, other)?.get("web").is_some();
            asked.then(|| node.clone())
        })
        .await;
    assert_eq!(
        listed(&node, web).map(|p| p["web"].clone()),
        Some(json!(true)),
        "{node}"
    );
    assert_eq!(
        listed(&node, other).map(|p| p["web"].clone()),
        Some(json!(false)),
        "{node}"
    );
    let pane = client.pane(&id, |p| p["ports"] == json!([web])).await;
    assert_eq!(pane["ports"], json!([web]), "{pane}");
}
