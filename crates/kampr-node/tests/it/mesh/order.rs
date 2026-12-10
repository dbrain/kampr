use super::*;

fn ids(herd: &Value) -> Vec<String> {
    herd["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|n| n["id"].as_str().expect("an id").to_string())
        .collect()
}

fn places(herd: &Value) -> Vec<Option<u64>> {
    herd["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|n| n["order"].as_u64())
        .collect()
}

async fn greeting(hub: &Running) -> Value {
    let mut socket = hub.connect().await;
    until(&mut socket, "herd", 10).await
}

async fn order(socket: &mut Socket, nodes: &[&str]) -> Value {
    send(
        socket,
        json!({ "t": "manage", "op": "herd.order", "nodes": nodes, "rid": 7 }),
    )
    .await;
    until(socket, "managed", 10).await
}

async fn listed(hub: &Running, want: &[&str]) {
    herd_becomes(&hub.node, 15, |herd| {
        herd.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>() == want
            && herd.nodes.iter().all(|n| n.online || n.kind == "local")
    })
    .await;
}

/// Advertises a first place for itself, which is this hub's operator's to give and not a peer's.
async fn claiming(hub: &Running, home: &Home, node: &str, name: &str, enrolled: bool) -> Scripted {
    let mut peer = match enrolled {
        true => Scripted::dial(hub, home, node, name, None).await,
        false => Scripted::join(hub, home, node, name).await,
    };
    peer.say(json!({ "t": "herd", "panes": [], "nodes": [
        { "id": node, "name": name, "kind": "local", "online": true, "order": 0 } ] }))
        .await;
    peer
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chosen_order_is_every_clients_and_outlives_a_restart_and_a_peers_own_claim() {
    let hub_home = Home::new();
    let front = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let (zulu_home, alpha_home) = (Home::new(), Home::new());
    let mut zulu = claiming(&hub, &zulu_home, "01JZULU", "zulu", false).await;
    let _alpha = claiming(&hub, &alpha_home, "01JALPHA", "Alpha", false).await;

    listed(&hub, &[&front, "01JALPHA", "01JZULU"]).await;
    let plain = greeting(&hub).await;
    assert_eq!(
        places(&plain),
        [None, None, None],
        "a peer placed itself: {plain}"
    );

    let unclaimed = |hub: &Running| hub.node.peers.herd().nodes.iter().all(|n| n.order.is_none());
    assert!(unclaimed(&hub));

    let mut watcher = hub.connect().await;
    let hello = until(&mut watcher, "hello", 10).await;
    assert_eq!(hello["caps"]["herd.order"], true, "{hello}");
    until(&mut watcher, "fleet.book", 10).await;
    let mut mover = hub.connect().await;
    until(&mut mover, "fleet.book", 10).await;

    while zulu.next_within(Duration::from_millis(300)).await.is_some() {}
    send(
        &mut mover,
        json!({ "t": "manage", "op": "herd.order", "node": "01JZULU", "rid": 7,
                "nodes": ["01JZULU", front, "01JALPHA"] }),
    )
    .await;
    let ack = until(&mut mover, "managed", 10).await;
    assert_eq!((&ack["ok"], &ack["rid"]), (&json!(true), &json!(7)), "{ack}");

    let mut told: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    while told.len() < 3 {
        let patch = until(&mut watcher, "herd.patch", 10).await;
        for node in patch["changed"]["nodes"].as_array().into_iter().flatten() {
            if let Some(place) = node["order"].as_u64() {
                told.insert(node["id"].as_str().expect("an id").to_string(), place);
            }
        }
    }
    assert_eq!(
        [told["01JZULU"], told[&front], told["01JALPHA"]],
        [0, 1, 2],
        "{told:?}"
    );
    let relayed = zulu.next_within(Duration::from_millis(500)).await;
    assert!(
        relayed.is_none(),
        "the hub's own order went to a peer: {relayed:?}"
    );
    let chosen = greeting(&hub).await;
    assert_eq!(ids(&chosen), ["01JZULU", &front, "01JALPHA"]);
    assert_eq!(places(&chosen), [Some(0), Some(1), Some(2)]);

    drop(zulu);
    herd_becomes(&hub.node, 15, |herd| {
        herd.nodes.first().is_some_and(|n| n.id == "01JZULU" && !n.online)
    })
    .await;
    assert!(unclaimed(&hub));
    assert_eq!(
        ids(&greeting(&hub).await),
        ["01JZULU", &front, "01JALPHA"],
        "a machine that went away kept its place"
    );
    hub.stop();

    let hub = Running::hub(&hub_home, "front").await;
    let _alpha = claiming(&hub, &alpha_home, "01JALPHA", "Alpha", true).await;
    listed(&hub, &[&front, "01JALPHA"]).await;

    let mut mover = hub.connect().await;
    until(&mut mover, "fleet.book", 10).await;
    let ack = order(&mut mover, &["01JALPHA", &front]).await;
    assert_eq!(ack["ok"], true, "{ack}");
    listed(&hub, &["01JALPHA", &front]).await;

    let _zulu = claiming(&hub, &zulu_home, "01JZULU", "zulu", true).await;
    listed(&hub, &["01JZULU", "01JALPHA", &front]).await;
    hub.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_comes_back_takes_the_row_it_had_on_every_client() {
    let hub_home = Home::new();
    let front = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let homes = [Home::new(), Home::new(), Home::new()];
    let names = [("01JC", "charlie"), ("01JB", "Bravo"), ("01JA", "alpha")];
    let mut peers = Vec::new();
    for (home, (id, name)) in homes.iter().zip(names) {
        peers.push(Some(claiming(&hub, home, id, name, false).await));
    }
    let want = [front.as_str(), "01JA", "01JB", "01JC"];
    listed(&hub, &want).await;
    let early = greeting(&hub).await;

    for at in 0..peers.len() {
        peers[at] = None;
        herd_becomes(&hub.node, 15, |herd| {
            herd.nodes.iter().any(|n| n.id == names[at].0 && !n.online)
        })
        .await;
        assert_eq!(ids(&greeting(&hub).await), want, "{} away", names[at].1);
        peers[at] = Some(claiming(&hub, &homes[at], names[at].0, names[at].1, true).await);
        listed(&hub, &want).await;
    }
    assert_eq!(ids(&early), ids(&greeting(&hub).await));
    hub.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_device_and_an_unreadable_list_move_nothing() {
    let hub_home = Home::new();
    let front = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let home = Home::new();
    let _peer = claiming(&hub, &home, "01JPEER", "peer", false).await;
    listed(&hub, &[&front, "01JPEER"]).await;

    let readonly = hub.token_for(Role::Readonly).await;
    let mut reader = hub.socket_for(&readonly).await;
    until(&mut reader, "fleet.book", 10).await;
    let ack = order(&mut reader, &["01JPEER", &front]).await;
    assert_eq!(
        (&ack["ok"], &ack["code"]),
        (&json!(false), &json!("not_writer")),
        "{ack}"
    );

    let mut writer = hub.connect().await;
    until(&mut writer, "fleet.book", 10).await;
    let long = "x".repeat(200);
    for (nodes, why) in [
        (json!([]), "empty"),
        (json!(null), "absent"),
        (json!([""]), "a blank id"),
        (json!([long]), "an id no node has"),
        (
            json!((0..300).map(|n| n.to_string()).collect::<Vec<_>>()),
            "too many",
        ),
    ] {
        send(
            &mut writer,
            json!({ "t": "manage", "op": "herd.order", "nodes": nodes, "rid": 8 }),
        )
        .await;
        let ack = until(&mut writer, "managed", 10).await;
        assert_eq!(
            (&ack["ok"], &ack["code"]),
            (&json!(false), &json!("bad_request")),
            "{why}: {ack}"
        );
    }
    let after = greeting(&hub).await;
    assert_eq!(ids(&after), [front.as_str(), "01JPEER"]);
    assert_eq!(places(&after), [None, None]);

    let audit = std::fs::read_to_string(hub_home.state().join("audit.jsonl")).unwrap_or_default();
    assert!(
        audit
            .lines()
            .any(|l| l.contains("herd.order") && l.contains("not_writer")),
        "{audit}"
    );
    hub.stop();
}

fn tags_of(herd: &kampr_node::herd::HerdModel, id: &str) -> Option<Vec<String>> {
    herd.nodes.iter().find(|n| n.id == id).map(|n| n.tags.clone())
}

async fn tag(socket: &mut Socket, node: Value, tags: Value) -> Value {
    send(
        socket,
        json!({ "t": "manage", "op": "herd.tags", "node": node, "tags": tags, "rid": 9 }),
    )
    .await;
    until(socket, "managed", 10).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machines_tags_are_the_hubs_on_every_client_and_outlive_a_restart_and_a_peers_claim() {
    let hub_home = Home::new();
    let front = hub_home.settle("front");
    let hub = Running::hub(&hub_home, "front").await;
    let peer_home = Home::new();
    let mut peer = Scripted::join(&hub, &peer_home, "01JPEER", "peer").await;
    peer.say(json!({ "t": "herd", "panes": [], "nodes": [
        { "id": "01JPEER", "name": "peer", "kind": "local", "online": true, "tags": ["mine"] } ] }))
        .await;
    listed(&hub, &[&front, "01JPEER"]).await;
    let plain = greeting(&hub).await;
    let claimed = plain["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|n| n["id"] == "01JPEER")
        .cloned();
    assert_eq!(
        claimed.map(|n| n["tags"].clone()),
        Some(Value::Null),
        "a peer tagged itself: {plain}"
    );

    let mut tagger = hub.connect().await;
    let hello = until(&mut tagger, "hello", 10).await;
    assert_eq!(hello["caps"]["herd.tags"], true, "{hello}");
    until(&mut tagger, "fleet.book", 10).await;
    while peer.next_within(Duration::from_millis(300)).await.is_some() {}

    let ack = tag(&mut tagger, json!("01JPEER"), json!(["work", "gpu"])).await;
    assert_eq!((&ack["ok"], &ack["rid"]), (&json!(true), &json!(9)), "{ack}");
    herd_becomes(&hub.node, 15, |herd| {
        tags_of(herd, "01JPEER") == Some(vec!["work".into(), "gpu".into()])
    })
    .await;
    let relayed = peer.next_within(Duration::from_millis(500)).await;
    assert!(
        relayed.is_none(),
        "the hub's own tags went to a peer: {relayed:?}"
    );

    for (node, tags, why) in [
        (json!("01JPEER"), json!(["Not A Tag"]), "a bad tag"),
        (json!(null), json!(["work"]), "no node"),
        (json!(""), json!(["work"]), "a blank node"),
    ] {
        let ack = tag(&mut tagger, node, tags).await;
        assert_eq!(
            (&ack["ok"], &ack["code"]),
            (&json!(false), &json!("bad_request")),
            "{why}: {ack}"
        );
    }
    let readonly = hub.token_for(Role::Readonly).await;
    let mut reader = hub.socket_for(&readonly).await;
    until(&mut reader, "fleet.book", 10).await;
    let ack = tag(&mut reader, json!("01JPEER"), json!([])).await;
    assert_eq!(
        (&ack["ok"], &ack["code"]),
        (&json!(false), &json!("not_writer")),
        "{ack}"
    );

    let ack = tag(&mut tagger, json!(front), json!(["home"])).await;
    assert_eq!(ack["ok"], true, "{ack}");
    herd_becomes(&hub.node, 15, |herd| {
        tags_of(herd, &front) == Some(vec!["home".into()])
    })
    .await;
    hub.stop();

    let hub = Running::hub(&hub_home, "front").await;
    let _peer = claiming(&hub, &peer_home, "01JPEER", "peer", true).await;
    listed(&hub, &[&front, "01JPEER"]).await;
    herd_becomes(&hub.node, 15, |herd| {
        tags_of(herd, "01JPEER") == Some(vec!["work".into(), "gpu".into()])
            && tags_of(herd, &front) == Some(vec!["home".into()])
    })
    .await;
    let mut clearer = hub.connect().await;
    until(&mut clearer, "fleet.book", 10).await;
    let ack = tag(&mut clearer, json!("01JPEER"), json!([])).await;
    assert_eq!(ack["ok"], true, "{ack}");
    herd_becomes(&hub.node, 15, |herd| tags_of(herd, "01JPEER") == Some(vec![])).await;
    hub.stop();
}
