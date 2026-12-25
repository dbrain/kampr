use super::*;

const PEER: &str = "01JPEER";
const PANE: &str = "01JPEER/w1:p1";

async fn visit(socket: &mut Socket, at: &str) -> Value {
    send(
        socket,
        json!({ "t": "manage", "op": "herd.visit", "at": at, "rid": 7 }),
    )
    .await;
    until(socket, "managed", 10).await
}

async fn greeted(hub: &Running, token: &str) -> (Socket, Value, Value) {
    let mut socket = hub.socket_for(token).await;
    let hello = until(&mut socket, "hello", 10).await;
    let visits = until(&mut socket, "visits", 10).await;
    (socket, hello, visits)
}

async fn peer(hub: &Running, home: &Home, enrolled: bool) -> Scripted {
    let mut peer = match enrolled {
        true => Scripted::dial(hub, home, PEER, "peer", None).await,
        false => Scripted::join(hub, home, PEER, "peer").await,
    };
    peer.advertise(&[(PEER, "peer")], &[PANE, "01JPEER/w1:p2"]).await;
    herd_becomes(&hub.node, 15, |herd| herd.pane(PANE).is_some()).await;
    peer
}

fn created(hub: &Running) -> i64 {
    let herd = hub.node.herd();
    herd.pane(PANE)
        .and_then(|p| p.created_unix)
        .expect("a creation time")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visit_to_a_peers_session_is_the_hubs_and_reaches_every_device_and_outlives_both() {
    let hub_home = Home::new();
    let _ = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let home = Home::new();
    let mut far = peer(&hub, &home, false).await;
    let first_seen = created(&hub);
    let token = hub.token().await;

    let (mut phone, hello, visits) = greeted(&hub, &token).await;
    assert_eq!(hello["caps"]["herd.visits"], true, "{hello}");
    assert_eq!(
        (&visits["at"], &visits["rests"]),
        (&json!({}), &json!([])),
        "{visits}"
    );
    let (mut desk, ..) = greeted(&hub, &hub.token_for(Role::Full).await).await;
    while far.next_within(Duration::from_millis(300)).await.is_some() {}

    let before = kampr_auth::now();
    let ack = visit(&mut phone, PANE).await;
    assert_eq!((&ack["ok"], &ack["rid"]), (&json!(true), &json!(7)), "{ack}");
    let told = until(&mut desk, "visits", 10).await;
    let at = told["at"][PANE].as_i64().expect("a time");
    assert!((before..=kampr_auth::now()).contains(&at), "{told}");
    let relayed = far.next_within(Duration::from_millis(500)).await;
    assert!(relayed.is_none(), "a visit went to the peer: {relayed:?}");

    visit(&mut phone, "01JPEER/w1:p2").await;
    let told = until(&mut desk, "visits", 10).await;
    assert_eq!(
        told["at"].as_object().map(|at| at.len()),
        Some(1),
        "only what changed: {told}"
    );
    let ack = visit(&mut phone, "01JPEER/w9:p9").await;
    assert_eq!(ack["ok"], true, "a session already closed: {ack}");

    drop(far);
    herd_becomes(&hub.node, 15, |herd| {
        herd.nodes.iter().any(|n| n.id == PEER && !n.online)
    })
    .await;
    hub.stop();

    let hub = Running::hub(&hub_home, "front").await;
    let (.., visits) = greeted(&hub, &hub.token().await).await;
    let mut kept: Vec<&String> = visits["at"].as_object().expect("visits").keys().collect();
    kept.sort();
    assert_eq!(kept, [PANE, "01JPEER/w1:p2"], "{visits}");
    let _far = peer(&hub, &home, true).await;
    assert_eq!(created(&hub), first_seen, "first seen again after a restart");
    hub.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_night_nobody_was_here_for_is_told_to_every_device_once_and_outlives_a_restart() {
    let hub_home = Home::new();
    let _ = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let home = Home::new();
    let _far = peer(&hub, &home, false).await;
    let (mut desk, _, visits) = greeted(&hub, &hub.token().await).await;
    assert_eq!(visits["rests"], json!([]), "{visits}");

    let evening = 1_800_000_000;
    let morning = evening + 9 * 3600;
    for (at, rests) in [
        (evening, json!(null)),
        (morning, json!([[evening, morning]])),
        (morning + 600, json!(null)),
    ] {
        hub.node.visits.record(PANE, at).await.expect("kept");
        let told = until(&mut desk, "visits", 10).await;
        assert_eq!(
            (&told["at"], &told["rests"]),
            (&json!({ PANE: at }), &rests),
            "{told}"
        );
    }
    hub.stop();

    let hub = Running::hub(&hub_home, "front").await;
    let (.., visits) = greeted(&hub, &hub.token().await).await;
    assert_eq!(visits["rests"], json!([[evening, morning]]), "{visits}");
    hub.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_may_not_write_and_an_agent_leave_no_visit_and_no_audit_line() {
    let hub_home = Home::new();
    let _ = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let home = Home::new();
    let _far = peer(&hub, &home, false).await;

    let (mut reader, ..) = greeted(&hub, &hub.token_for(Role::Readonly).await).await;
    let mut agent = hub.socket_for(&hub.token_for(Role::Agent).await).await;
    let hello = until(&mut agent, "hello", 10).await;
    assert_ne!(hello["caps"]["herd.visits"], true, "{hello}");
    for socket in [&mut reader, &mut agent] {
        let ack = visit(socket, PANE).await;
        assert_eq!(
            (&ack["ok"], &ack["code"]),
            (&json!(false), &json!("not_writer")),
            "{ack}"
        );
        while let Some(message) = recv(socket, Duration::from_millis(300)).await {
            assert_ne!(message["t"], "error", "{message}");
        }
    }
    let (mut writer, _, visits) = greeted(&hub, &hub.token().await).await;
    assert_eq!(visits["at"], json!({}), "{visits}");
    let ack = visit(&mut writer, "").await;
    assert_eq!(ack["code"], "bad_request", "{ack}");
    visit(&mut writer, PANE).await;

    let audit = std::fs::read_to_string(hub_home.state().join("audit.jsonl")).unwrap_or_default();
    assert!(!audit.contains("herd.visit"), "{audit}");
    hub.stop();
}
