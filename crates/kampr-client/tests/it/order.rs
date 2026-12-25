use kampr_client::herd::Herd;
use kampr_core::wire::{HerdDelta, NodeEntry, PaneEntry};
use serde_json::{Value, json};

fn node(id: &str, name: &str, kind: &str, order: Option<u32>) -> NodeEntry {
    let mut entry = json!({ "id": id, "name": name, "kind": kind, "online": true });
    if let Some(order) = order {
        entry["order"] = json!(order);
    }
    serde_json::from_value(entry).expect("a node")
}

fn herd(nodes: Vec<NodeEntry>) -> Herd {
    let mut herd = Herd::default();
    herd.apply(nodes, Vec::new());
    herd
}

fn listed(herd: &Herd) -> Vec<&str> {
    let nodes: Vec<&str> = herd.ordered_nodes().iter().map(|n| n.id.as_str()).collect();
    let groups: Vec<&str> = herd.groups().iter().map(|g| g.node.id.as_str()).collect();
    assert_eq!(nodes, groups);
    nodes
}

/// The table `MachineOrderTest` holds the Kotlin client to.
#[test]
fn the_machines_are_in_the_operators_order_then_this_machine_then_by_name() {
    let tables: [(Vec<NodeEntry>, [&str; 3]); 5] = [
        (
            vec![
                node("z", "zulu", "peer", None),
                node("a", "Alpha", "peer", None),
                node("m", "mike", "local", None),
            ],
            ["m", "a", "z"],
        ),
        (
            vec![
                node("b", "bravo", "peer", None),
                node("c", "Charlie", "peer", None),
                node("a", "ALPHA", "peer", None),
            ],
            ["a", "b", "c"],
        ),
        (
            vec![
                node("2", "same", "peer", None),
                node("3", "Same", "peer", None),
                node("1", "SAME", "peer", None),
            ],
            ["1", "2", "3"],
        ),
        (
            vec![
                node("m", "mike", "local", Some(2)),
                node("a", "alpha", "peer", Some(1)),
                node("z", "zulu", "peer", Some(0)),
            ],
            ["z", "a", "m"],
        ),
        (
            vec![
                node("m", "mike", "local", None),
                node("a", "alpha", "peer", None),
                node("z", "zulu", "peer", Some(5)),
            ],
            ["z", "m", "a"],
        ),
    ];
    for (nodes, want) in tables {
        for turn in 0..nodes.len() {
            let mut nodes = nodes.clone();
            nodes.rotate_left(turn);
            assert_eq!(listed(&herd(nodes)), want);
        }
    }
}

#[test]
fn two_clients_agree_however_the_machines_reached_them() {
    let nodes = [
        node("m", "mike", "local", None),
        node("a", "alpha", "peer", None),
        node("z", "zulu", "peer", Some(0)),
    ];
    let greeted = herd(nodes.to_vec());
    let mut patched = herd(vec![nodes[1].clone()]);
    for late in [&nodes[2], &nodes[0]] {
        patched.apply_patch(
            HerdDelta {
                nodes: vec![late.clone()],
                panes: Vec::new(),
            },
            HerdDelta::default(),
            &[],
        );
    }
    patched.apply_patch(HerdDelta::default(), HerdDelta::default(), &["a".into()]);
    patched.apply_patch(
        HerdDelta {
            nodes: vec![nodes[1].clone()],
            panes: Vec::new(),
        },
        HerdDelta::default(),
        &[],
    );
    assert_eq!(listed(&patched), listed(&greeted));
    assert_eq!(listed(&greeted), ["z", "m", "a"]);
}

#[test]
fn a_moved_machine_steps_one_place_and_a_container_stays_under_its_host() {
    let mut child = node("a-c-1", "aaa", "peer", None);
    child.parent = Some("a".into());
    let herd = herd(vec![
        node("m", "mike", "local", None),
        node("a", "alpha", "peer", None),
        child,
        node("z", "zulu", "peer", None),
    ]);
    for (id, by, want) in [
        ("m", 1, Some("a m z")),
        ("a", -1, Some("a m z")),
        ("a", 1, Some("m z a")),
        ("m", -1, None),
        ("z", 1, None),
        ("a-c-1", -1, None),
        ("gone", 1, None),
    ] {
        let order = herd.moved(id, by).map(|o| o.join(" "));
        assert_eq!(order.as_deref(), want, "{id} {by}");
    }
}

#[test]
fn a_machines_sessions_are_listed_as_they_were_made_whatever_they_are_doing() {
    let pane = |id: &str, status: &str, created: Option<i64>| -> PaneEntry {
        let entry: Value = json!({
            "id": format!("n/{id}"), "node_id": "n", "rows": 30, "agent": "claude",
            "agent_status": status, "created_unix": created
        });
        serde_json::from_value(entry).expect("a pane")
    };
    let mut herd = Herd::default();
    herd.apply(
        vec![node("n", "n", "local", None)],
        vec![
            pane("unsaid", "blocked", None),
            pane("new", "blocked", Some(30)),
            pane("tie-b", "done", Some(20)),
            pane("tie-a", "working", Some(20)),
            pane("old", "idle", Some(10)),
        ],
    );
    let panes: Vec<&str> = herd.groups()[0].panes.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(panes, ["n/old", "n/tie-a", "n/tie-b", "n/new", "n/unsaid"]);
}
