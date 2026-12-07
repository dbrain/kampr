//! Manage ops over a keeper, a herdr or a docker that takes as long as a test wants it to, on this
//! node and through a hub.

use super::*;
use crate::paste_mesh::Fixture;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;

/// The herdr calls that wait on the gate; the rest are what a herd is read with.
const HELD: &[&str] = &["layout.apply", "layout.export", "workspace.create", "tab.create"];

struct Gate {
    dir: tempfile::TempDir,
    shut: watch::Sender<bool>,
    /// What the herdr was asked for.
    called: Arc<Mutex<Vec<String>>>,
}

impl Gate {
    fn new() -> Self {
        let dir = Harness::home();
        let keeper = dir.path().join("keeper");
        let script = format!(
            "#!/bin/sh\n[ -e {0}/shut ] && touch {0}/held.$$\nwhile [ -e {0}/shut ]; do sleep 0.02; done\n[ -d {0} ] || exit 1\nexec {1} \"$@\"\n",
            dir.path().display(),
            kampr_testkit::keeper().display()
        );
        std::fs::write(&keeper, script).unwrap();
        std::fs::set_permissions(&keeper, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            dir,
            shut: watch::channel(false).0,
            called: Arc::default(),
        }
    }

    /// Keepers that have started since the gate shut, and so ops that are under way.
    fn held(&self) -> usize {
        let entries = std::fs::read_dir(self.dir.path()).unwrap();
        entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("held."))
            .count()
    }

    fn times(&self, method: &str) -> usize {
        self.called
            .lock()
            .unwrap()
            .iter()
            .filter(|m| *m == method)
            .count()
    }

    fn tweak(&self, config: &mut Config) {
        config.native.keeper = self.dir.path().join("keeper").display().to_string();
        config.herdr.enabled = Some(true);
        let socket = self.dir.path().join("herdr.sock");
        config.herdr.socket = socket.display().to_string();
        let listener = UnixListener::bind(socket).unwrap();
        let (shut, called) = (self.shut.subscribe(), self.called.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(herdr(stream, shut.clone(), called.clone()));
            }
        });
        config.docker.enabled = Some(true);
        let socket = self.dir.path().join("docker.sock");
        config.docker.socket = socket.display().to_string();
        let listener = UnixListener::bind(socket).unwrap();
        let shut = self.shut.subscribe();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(docker(stream, shut.clone()));
            }
        });
    }

    fn shut(&self) {
        std::fs::write(self.dir.path().join("shut"), "").unwrap();
        self.shut.send_replace(true);
    }

    fn open(&self) {
        std::fs::remove_file(self.dir.path().join("shut")).unwrap();
        self.shut.send_replace(false);
    }
}

/// A daemon with no containers to list, whose stops wait on the gate.
async fn docker(stream: UnixStream, mut shut: watch::Receiver<bool>) {
    let mut reader = BufReader::new(stream);
    let mut asked = String::new();
    let _ = reader.read_line(&mut asked).await;
    let mut header = String::new();
    while reader.read_line(&mut header).await.is_ok_and(|n| n > 2) {
        header.clear();
    }
    if asked.contains("/stop") && shut.wait_for(|shut| !shut).await.is_err() {
        return;
    }
    let body = match asked.contains("/containers/json") {
        true => "[]",
        false => "{}",
    };
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = reader.into_inner().write_all(reply.as_bytes()).await;
}

async fn herdr(stream: UnixStream, mut shut: watch::Receiver<bool>, called: Arc<Mutex<Vec<String>>>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
        return;
    }
    let request: Value = serde_json::from_str(&line).unwrap_or_default();
    let method = request["method"].as_str().unwrap_or_default();
    called.lock().unwrap().push(method.to_string());
    if HELD.contains(&method) && shut.wait_for(|shut| !shut).await.is_err() {
        return;
    }
    let result = match method {
        "session.snapshot" => json!({ "snapshot": { "version": "0.9.0", "protocol": 1 } }),
        "layout.export" => json!({ "layout": { "root": { "type": "pane" } } }),
        _ => json!({}),
    };
    let reply = json!({ "id": request["id"], "result": result });
    let _ = reader
        .into_inner()
        .write_all(format!("{reply}\n").as_bytes())
        .await;
}

fn two_panes() -> Value {
    let pane = json!({ "type": "pane", "command": "cat" });
    json!({ "root": { "type": "split", "direction": "right", "first": pane, "second": pane } })
}

/// The socket is read, and the pane typed into, for as long as an op has not answered.
async fn served_while_an_op_waits(client: &mut Client, gate: &Gate, node: &str, pane: &str) {
    let tab = format!("{node}/w1:t1");
    for (n, op) in [
        json!({ "op": "layout.apply", "node": node, "layout": two_panes() }),
        json!({ "op": "native.create", "node": node, "args": ["cat"] }),
        json!({ "op": "workspace.create", "node": node, "label": "w" }),
        json!({ "op": "pane.split", "at": pane, "direction": "right" }),
        json!({ "op": "layout.apply", "at": tab, "layout": two_panes() }),
        json!({ "op": "layout.export", "at": tab }),
        json!({ "op": "tab.create", "at": format!("{node}/w1") }),
        json!({ "op": "workspace.create", "node": node, "label": "w", "provider": "herdr" }),
        json!({ "op": "docker.stop", "node": node, "id": "c1" }),
    ]
    .into_iter()
    .enumerate()
    {
        let mut op = op;
        op["t"] = json!("manage");
        op["rid"] = json!(format!("held-{n}"));
        gate.shut();
        client.send(op.clone()).await;
        client.send(json!({ "t": "ping", "n": n })).await;
        assert_eq!(client.reply("pong").await["n"], n, "{op}");
        client
            .send(json!({ "t": "input", "pane": pane, "text": format!("KEY{n}\n") }))
            .await;
        client.shows(pane, &format!("KEY{n}")).await;
        assert!(
            !client.others.iter().any(|v| v["t"] == "managed"),
            "{op} was not held: {:?}",
            client.others
        );
        gate.open();
        let ack = client.reply("managed").await;
        assert_eq!(
            (&ack["ok"], &ack["op"], &ack["rid"]),
            (&json!(true), &op["op"], &op["rid"]),
            "{ack}"
        );
    }
}

/// A client may send a second op without waiting for the first, and what it names may be what the
/// first changes: a layout put on a tab and read back, a session made and one after it renamed.
async fn answered_in_the_order_sent(client: &mut Client, gate: &Gate, node: &str, pane: &str) {
    let tab = format!("{node}/w1:t1");
    let layouts = [
        json!({ "op": "layout.apply", "at": tab, "layout": two_panes() }),
        json!({ "op": "layout.export", "at": tab }),
        json!({ "op": "layout.apply", "node": node, "layout": two_panes() }),
        json!({ "op": "layout.export", "at": pane }),
    ];
    let others = [
        json!({ "op": "native.create", "node": node, "args": ["cat"] }),
        json!({ "op": "rename", "at": pane, "label": "renamed" }),
        json!({ "op": "workspace.create", "node": node, "label": "w", "provider": "herdr" }),
        json!({ "op": "rename", "at": pane, "label": "again" }),
    ];
    for ops in [layouts, others] {
        gate.shut();
        for (n, op) in ops.iter().enumerate() {
            let mut op = op.clone();
            op["t"] = json!("manage");
            op["rid"] = json!(n);
            client.send(op).await;
        }
        client.send(json!({ "t": "ping", "n": 1 })).await;
        client.reply("pong").await;
        gate.open();
        for (n, op) in ops.iter().enumerate() {
            let ack = client.reply("managed").await;
            assert!(ack.get("worktrees").is_none(), "only a list has any: {ack}");
            assert_eq!(
                (&ack["ok"], &ack["op"], &ack["rid"]),
                (&json!(true), &op["op"], &json!(n)),
                "{ack}"
            );
        }
    }
    client.pane(pane, |p| p["label"] == "again").await;
}

async fn on_this_node(gate: &Gate) -> (Harness, Client, String) {
    let h = Harness::start_with(Harness::home(), |c| gate.tweak(c)).await;
    let mut client = h.client().await;
    let pane = client
        .create(&["sh", "-c", "stty -echo; echo READY; exec cat"], json!({}))
        .await;
    client.watch(&pane, false).await;
    client.shows(&pane, "READY").await;
    (h, client, pane)
}

async fn on_a_peer(gate: &Gate) -> (Fixture, String, String) {
    let mut f = Fixture::start_tweaked(|c| gate.tweak(c)).await;
    let pane = f.pane().await;
    let peer = f.herd.peer_id();
    (f, pane, peer)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_op_leaves_the_socket_read() {
    let gate = Gate::new();
    let (_h, mut client, pane) = on_this_node(&gate).await;
    served_while_an_op_waits(&mut client, &gate, NODE, &pane).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_op_on_a_peer_leaves_both_sockets_read() {
    let gate = Gate::new();
    let (mut f, pane, peer) = on_a_peer(&gate).await;
    served_while_an_op_waits(&mut f.client, &gate, &peer, &pane).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ops_sent_without_waiting_run_in_the_order_sent() {
    let gate = Gate::new();
    let (_h, mut client, pane) = on_this_node(&gate).await;
    answered_in_the_order_sent(&mut client, &gate, NODE, &pane).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ops_sent_to_a_peer_without_waiting_run_in_the_order_sent() {
    let gate = Gate::new();
    let (mut f, pane, peer) = on_a_peer(&gate).await;
    answered_in_the_order_sent(&mut f.client, &gate, &peer, &pane).await;
}

impl Client {
    /// `ops` sent one after another, and read by the node by the time this returns.
    async fn sends(&mut self, ops: &[Value]) {
        for (n, op) in ops.iter().enumerate() {
            let mut op = op.clone();
            op["t"] = json!("manage");
            op["rid"] = json!(n);
            self.send(op).await;
        }
        self.send(json!({ "t": "ping", "n": 1 })).await;
        self.reply("pong").await;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    Revoked,
    Expired,
    Demoted,
}

/// Ops a device had waiting when it was cut off are refused in their turn, and the ones already
/// running are left to it. `hub` is the node `client`'s device is on, `serving` the one its ops
/// are about.
async fn cut_off_with_ops_waiting(
    client: &mut Client,
    gate: &Gate,
    (hub, serving): (&Node, &Node),
    pane: &str,
    cut: Cut,
) {
    let node = serving.node_id();
    let cat = json!(["cat"]);
    let ops = [
        json!({ "op": "native.create", "node": node, "args": cat }),
        json!({ "op": "native.create", "node": node, "args": cat, "label": "after" }),
        json!({ "op": "rename", "at": pane, "label": "after" }),
        json!({ "op": "workspace.create", "node": node, "label": "w", "provider": "herdr" }),
        json!({ "op": "layout.apply", "node": node, "layout": two_panes() }),
        json!({ "op": "layout.export", "at": format!("{node}/w1:t1") }),
    ];
    gate.shut();
    client.sends(&ops).await;
    let deadline = std::time::Instant::now() + SOON;
    // The native create and the layout's first leaf: a layout starts its leaves one by one.
    while gate.held() < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "{cut:?}: the first ops never started"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let store = hub.auth.store();
    let now = kampr_auth::now();
    let device = store.device_for_token(&client.token, now).await.unwrap().unwrap();
    match cut {
        Cut::Revoked => assert!(store.revoke_device(&device.id, now).await.unwrap()),
        Cut::Expired => assert!(
            store
                .extend_device(&device.id, Some(now - 1), Some(now - 1))
                .await
                .unwrap()
                .found
        ),
        Cut::Demoted => assert!(store.set_role(&device.id, Role::Readonly).await.unwrap()),
    }
    gate.open();

    let running = [0, 4];
    let code = match cut {
        Cut::Demoted => "not_writer",
        _ => "revoked",
    };
    let refused = || {
        let log = std::fs::read_to_string(hub.state_dir.join("audit.jsonl")).unwrap_or_default();
        log.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|line| line["action"] == "refused")
            .collect::<Vec<_>>()
    };
    let deadline = std::time::Instant::now() + SOON;
    while !refused().iter().any(|line| line["detail"]["attempt"] == 4) {
        assert!(std::time::Instant::now() < deadline, "{cut:?}: {:?}", refused());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for line in refused() {
        assert_eq!(line["detail"]["code"], code, "{cut:?}: {line}");
        assert_eq!(line["detail"]["verb"], "manage", "{cut:?}: {line}");
        assert!(line["detail"]["op"].is_string(), "{cut:?}: {line}");
    }
    if cut == Cut::Demoted {
        let mut left: Vec<usize> = (0..ops.len()).collect();
        while !left.is_empty() {
            let ack = client.reply("managed").await;
            let n = ack["rid"].as_u64().unwrap() as usize;
            left.retain(|waiting| *waiting != n);
            assert_eq!(ack["ok"], running.contains(&n), "{ack}");
            if !running.contains(&n) {
                assert_eq!(ack["code"], code, "{ack}");
            }
        }
    }
    let panes = || serving.herd().panes.clone();
    let made = 1 + 1 + 2;
    while panes().len() < made {
        assert!(std::time::Instant::now() < deadline, "{cut:?}: {:?}", panes());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(panes().len(), made, "{cut:?}: {:?}", panes());
    assert!(
        panes().iter().all(|p| p.label.as_deref() != Some("after")),
        "{cut:?}: {:?}",
        panes()
    );
    assert_eq!(gate.times("workspace.create"), 0, "{cut:?}");
    assert_eq!(gate.times("layout.export"), 0, "{cut:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_op_waiting_when_its_device_is_cut_off_does_not_run() {
    for cut in [Cut::Revoked, Cut::Expired, Cut::Demoted] {
        let gate = Gate::new();
        let (h, mut client, pane) = on_this_node(&gate).await;
        cut_off_with_ops_waiting(&mut client, &gate, (&h.node, &h.node), &pane, cut).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_op_for_a_peer_waiting_when_its_device_is_cut_off_does_not_run() {
    for cut in [Cut::Revoked, Cut::Expired, Cut::Demoted] {
        let gate = Gate::new();
        let (mut f, pane, _) = on_a_peer(&gate).await;
        let nodes = (&*f.herd.c.h.node, &*f.herd.peer);
        cut_off_with_ops_waiting(&mut f.client, &gate, nodes, &pane, cut).await;
    }
}

/// One failed read is not an answer, and a store that keeps failing closes the socket.
#[tokio::test(flavor = "multi_thread")]
async fn an_op_whose_device_cannot_be_read_in_its_turn_still_runs() {
    let gate = Gate::new();
    let (h, mut client, pane) = on_this_node(&gate).await;
    let ops = [
        json!({ "op": "native.create", "node": NODE, "args": ["cat"] }),
        json!({ "op": "rename", "at": pane, "label": "renamed" }),
    ];
    gate.shut();
    client.sends(&ops).await;
    let db = h.home.as_ref().unwrap().path().join("state/kampr.db");
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", db.display()))
        .await
        .unwrap();
    sqlx::query("ALTER TABLE devices RENAME TO devices_gone")
        .execute(&pool)
        .await
        .unwrap();
    gate.open();
    let label = || h.node.herd().pane(&pane).and_then(|p| p.label.clone());
    let deadline = std::time::Instant::now() + SOON;
    while label().as_deref() != Some("renamed") {
        assert!(std::time::Instant::now() < deadline, "{:?}", label());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn a_kill_does_not_wait(client: &mut Client, gate: &Gate, node: &str) {
    gate.shut();
    let docker = |op: &str| json!({ "op": op, "node": node, "id": "c1" });
    client
        .sends(&["docker.stop", "docker.remove", "docker.kill"].map(docker))
        .await;
    let killed = client.reply("managed").await;
    assert_eq!(
        (&killed["op"], &killed["ok"]),
        (&json!("docker.kill"), &json!(true)),
        "{killed}"
    );
    gate.open();
    for op in ["docker.stop", "docker.remove"] {
        let ack = client.reply("managed").await;
        assert_eq!((&ack["op"], &ack["ok"]), (&json!(op), &json!(true)), "{ack}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_container_that_will_not_stop_can_be_killed_meanwhile() {
    let gate = Gate::new();
    let (_h, mut client, _) = on_this_node(&gate).await;
    a_kill_does_not_wait(&mut client, &gate, NODE).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peers_container_that_will_not_stop_can_be_killed_meanwhile() {
    let gate = Gate::new();
    let (mut f, _, peer) = on_a_peer(&gate).await;
    a_kill_does_not_wait(&mut f.client, &gate, &peer).await;
}

const WAITING: usize = 256;

async fn only_so_many_wait(client: &mut Client, gate: &Gate, node: &str) {
    let export = json!({ "op": "layout.export", "at": format!("{node}/w1:t1") });
    gate.shut();
    client.sends(std::slice::from_ref(&export)).await;
    let deadline = std::time::Instant::now() + SOON;
    while gate.times("layout.export") == 0 {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    client.sends(&vec![export; WAITING + 1]).await;
    let refused = client.reply("managed").await;
    assert_eq!(
        (&refused["ok"], &refused["rid"]),
        (&json!(false), &json!(WAITING)),
        "{refused}"
    );
    let why = refused["message"].as_str().unwrap_or_default();
    assert!(
        why.contains(&WAITING.to_string()) && why.contains("waiting"),
        "{refused}"
    );
    gate.open();
    for n in std::iter::once(0).chain(0..WAITING) {
        let ack = client.reply("managed").await;
        assert_eq!((&ack["ok"], &ack["rid"]), (&json!(true), &json!(n)), "{ack}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_more_than_so_many_ops_wait_on_one_that_is_slow() {
    let gate = Gate::new();
    let (_h, mut client, _) = on_this_node(&gate).await;
    only_so_many_wait(&mut client, &gate, NODE).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_more_than_so_many_ops_wait_on_one_that_is_slow_on_a_peer() {
    let gate = Gate::new();
    let (mut f, _, peer) = on_a_peer(&gate).await;
    only_so_many_wait(&mut f.client, &gate, &peer).await;
}

/// The hub writes a run on a peer into its own book, and before it answers.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_on_a_peer_is_in_the_hubs_book_by_the_time_it_is_answered() {
    let gate = Gate::new();
    let (mut f, _, peer) = on_a_peer(&gate).await;
    for n in 0..10 {
        let line = format!("echo {n}");
        let ack = f
            .client
            .manage(json!({
                "op": "fleet.run", "node": peer, "command": line,
                "cohort": format!("01JCOHORT{n:017}"),
            }))
            .await;
        assert_eq!(ack["ok"], true, "{ack}");
        let book = kampr_node::book::frame(f.herd.c.h.node.auth.store()).await;
        assert_eq!(book["recent"][0]["args"], json!([line]), "{book}");
    }
    let refused = f
        .client
        .manage(json!({ "op": "fleet.run", "node": peer, "command": "echo refused" }))
        .await;
    assert_eq!(refused["ok"], false, "{refused}");
    let book = kampr_node::book::frame(f.herd.c.h.node.auth.store()).await;
    assert_eq!(book["recent"][0]["args"], json!(["echo 9"]), "{book}");
}
