use super::*;
use kampr_core::provider::PaneInfo;
use kampr_core::wire::{FleetEntry, PaneAsk, PendingKind};

fn node(id: &str, kind: &str) -> NodeEntry {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": format!("{id}-box"), "kind": kind, "online": true,
    }))
    .unwrap()
}

fn pane(status: AgentStatus) -> PaneEntry {
    let info = PaneInfo {
        pane_id: "n:1".into(),
        agent: Some("claude".into()),
        agent_status: status,
        ..PaneInfo::default()
    };
    PaneEntry::new("a", &info, true)
}

fn herd(nodes: Vec<NodeEntry>, panes: Vec<PaneEntry>) -> HerdModel {
    HerdModel { nodes, panes }
}

/// A watch that has seen `model` for long enough to call what follows news.
struct Seen {
    watch: Watch,
    at: Instant,
}

impl Seen {
    fn new(model: &HerdModel) -> Self {
        let (mut watch, at) = (Watch::new(), Instant::now());
        assert_eq!(
            watch.moved(&Arc::new(model.clone()), at),
            [],
            "what stood already is not news"
        );
        Self {
            watch,
            at: at + PEER_SETTLING,
        }
    }

    fn then(&mut self, model: &HerdModel) -> Vec<String> {
        self.watch
            .moved(&Arc::new(model.clone()), self.at)
            .into_iter()
            .map(|fact| fact.on)
            .collect()
    }

    fn after(&mut self, wait: Duration, model: &HerdModel) -> Vec<String> {
        self.at += wait;
        self.then(model)
    }
}

fn asking(id: &str) -> PaneEntry {
    let ask = PaneAsk {
        id: id.into(),
        kind: PendingKind::Permission,
        text: "?".into(),
        options: vec![],
    };
    PaneEntry {
        ask: Some(ask),
        ..pane(AgentStatus::Blocked)
    }
}

#[test]
fn an_agent_is_news_as_it_changes_and_not_while_it_stands() {
    let with = |pane| herd(vec![node("a", "local")], vec![pane]);
    let mut seen = Seen::new(&with(pane(AgentStatus::Done)));
    for (what, now, told) in [
        ("still done", pane(AgentStatus::Done), vec![]),
        ("working", pane(AgentStatus::Working), vec![]),
        ("blocked", pane(AgentStatus::Blocked), vec![BLOCKED]),
        ("its question learnt late", asking("1"), vec![]),
        ("between two questions", pane(AgentStatus::Blocked), vec![]),
        ("the same one", asking("1"), vec![]),
        ("another", asking("2"), vec![BLOCKED]),
        ("done", pane(AgentStatus::Done), vec![DONE]),
        (
            "no agent in it",
            PaneEntry {
                agent: None,
                ..pane(AgentStatus::Blocked)
            },
            vec![],
        ),
    ] {
        assert_eq!(seen.then(&with(now)), told, "{what}");
    }
}

#[test]
fn a_link_that_drops_does_not_make_its_panes_news_again() {
    let up = herd(vec![node("a", "peer")], vec![pane(AgentStatus::Done)]);
    let mut seen = Seen::new(&up);
    let gone = herd(
        vec![NodeEntry {
            online: false,
            ..node("a", "peer")
        }],
        vec![],
    );
    assert!(seen.then(&gone).is_empty());
    assert!(
        seen.after(GONE_FOR / 2, &up).is_empty(),
        "back before anybody was told"
    );
    assert!(seen.then(&gone).is_empty());
    assert_eq!(seen.watch.due(), Some(seen.at + GONE_FOR));
    assert_eq!(seen.after(GONE_FOR, &gone), [OFFLINE]);
    assert_eq!(seen.watch.due(), None);
    assert!(seen.after(GONE_FOR, &gone).is_empty(), "said once");
    assert_eq!(seen.then(&up), [ONLINE]);
}

#[test]
fn a_machine_that_leaves_the_herd_while_it_is_down_is_not_waited_for() {
    let up = || node("a", "local");
    let down = || NodeEntry {
        online: false,
        reachable: Some(false),
        ..node("b", "local")
    };
    let both = herd(vec![up(), node("b", "local")], vec![]);
    let mut seen = Seen::new(&both);
    seen.after(Duration::from_secs(30), &both);
    let cut = herd(vec![up(), down()], vec![]);
    seen.then(&cut);
    assert!(seen.watch.due().is_some(), "waited for while it is there");

    let without = herd(vec![up()], vec![]);
    assert_eq!(seen.after(GONE_FOR, &without), [""; 0]);
    assert_eq!(
        seen.watch.due(),
        None,
        "a deadline no look clears is a loop that never sleeps"
    );

    assert_eq!(
        seen.then(&cut).len(),
        1,
        "back in the herd, and down all this time"
    );
}

#[test]
fn a_run_ends_once_however_short_it_was() {
    let run = |state: &str, code| {
        let fleet: FleetEntry = serde_json::from_value(serde_json::json!({
            "cohort": "c", "command": "make", "state": state, "exit_code": code, "started_unix": 1,
        }))
        .unwrap();
        let pane = PaneEntry {
            agent: None,
            fleet: Some(fleet),
            ..pane(AgentStatus::Done)
        };
        herd(vec![node("a", "local")], vec![pane])
    };
    let mut seen = Seen::new(&herd(vec![node("a", "local")], vec![]));
    let facts = seen.watch.moved(&Arc::new(run("exited", Some(2))), seen.at);
    let told = |field: &str| facts[0].one(field);
    assert_eq!(
        (told("ok"), told("exit"), told("command")),
        (Some("no"), Some("2"), Some("make"))
    );
    assert_eq!(facts.len(), 1);
    assert!(seen.then(&run("exited", Some(2))).is_empty());
}

#[test]
fn a_container_is_news_when_it_falls_over() {
    let with = |container: serde_json::Value| {
        let mut held = serde_json::json!({ "id": "1", "name": "db", "image": "pg", "state": "running" });
        held.as_object_mut()
            .unwrap()
            .extend(container.as_object().unwrap().clone());
        let containers = vec![serde_json::from_value(held).unwrap()];
        herd(
            vec![NodeEntry {
                containers,
                ..node("a", "local")
            }],
            vec![],
        )
    };
    let mut seen = Seen::new(&with(
        serde_json::json!({ "last_crash": { "at": 5, "exit_code": 1 } }),
    ));
    assert!(
        seen.then(&herd(vec![node("a", "local")], vec![])).is_empty(),
        "docker went away"
    );
    for (now, told) in [
        (
            serde_json::json!({ "last_crash": { "at": 5, "exit_code": 1 } }),
            vec![],
        ),
        (
            serde_json::json!({ "last_crash": { "at": 9, "exit_code": 1 } }),
            vec![CRASHED],
        ),
        (serde_json::json!({ "health": "unhealthy" }), vec![UNHEALTHY]),
        (
            serde_json::json!({ "health": "unhealthy", "adopt_error": "no" }),
            vec![ADOPTION],
        ),
    ] {
        assert_eq!(seen.then(&with(now.clone())), told, "{now}");
    }
}

#[test]
fn a_machine_that_comes_back_has_its_sessions_awhile_before_any_is_called_closed() {
    let there = |online: bool, panes: Vec<PaneEntry>| {
        let mut a = node("a", "peer");
        a.online = online;
        herd(vec![a], panes)
    };
    let stood = pane(AgentStatus::Working);
    let mut seen = Seen::new(&there(true, vec![stood.clone()]));
    let sessions = |facts: Vec<String>| -> Vec<String> {
        facts
            .into_iter()
            .filter(|on| on.starts_with("session."))
            .collect()
    };
    let gone = Duration::from_secs(30);
    assert_eq!(sessions(seen.then(&there(false, vec![]))), [""; 0]);
    assert_eq!(
        sessions(seen.after(gone, &there(true, vec![]))),
        [""; 0],
        "just back"
    );
    assert_eq!(
        sessions(seen.after(PEER_SETTLING - Duration::from_secs(1), &there(true, vec![]))),
        [""; 0]
    );
    let due = seen.watch.due().expect("something to look at again");
    assert_eq!(due, seen.at + Duration::from_secs(1));
    assert_eq!(
        sessions(seen.after(Duration::from_secs(1), &there(true, vec![]))),
        ["session.closed"]
    );
}
