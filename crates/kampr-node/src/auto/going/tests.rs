use super::*;
use kampr_core::provider::PaneInfo;
use kampr_core::wire::FleetEntry;

fn run(id: &str, state: &str, agent: Option<AgentStatus>) -> PaneEntry {
    let info = PaneInfo {
        pane_id: id.into(),
        agent: agent.map(|_| "claude".into()),
        agent_status: agent.unwrap_or(AgentStatus::Unknown),
        ..PaneInfo::default()
    };
    let fleet: FleetEntry = serde_json::from_value(serde_json::json!({
        "cohort": super::super::act::cohort("r"), "command": "x", "state": state, "started_unix": 1,
    }))
    .unwrap();
    PaneEntry {
        fleet: Some(fleet),
        ..PaneEntry::new("a", &info, true)
    }
}

fn herd(panes: Vec<PaneEntry>) -> HerdModel {
    HerdModel { nodes: vec![], panes }
}

fn held(going: &mut Going, herd: &HerdModel, after: Duration) -> usize {
    going.look(herd, Instant::now() + after);
    going.of("r", herd)
}

#[test]
fn a_run_is_going_until_its_command_ends_or_its_agent_rests_from_working() {
    use AgentStatus::{Blocked, Done, Idle, Working};
    let soon = Duration::ZERO;
    let late = BEGINS_IN;
    type Step = (&'static str, Option<AgentStatus>, Duration, usize);
    let cases: [(&str, &[Step]); 5] = [
        (
            "a command",
            &[("running", None, late, 1), ("exited", None, soon, 0)],
        ),
        ("a command with a question", &[("waiting", None, late, 1)]),
        (
            "an agent that works and stops",
            &[
                ("running", Some(Idle), soon, 1),
                ("running", Some(Working), soon, 1),
                ("running", Some(Blocked), late, 1),
                ("running", Some(Done), soon, 0),
            ],
        ),
        ("an agent that never starts", &[("running", Some(Idle), late, 0)]),
        ("an agent seen first at rest", &[("running", Some(Done), soon, 1)]),
    ];
    for (what, steps) in cases {
        let mut going = Going::default();
        let id = going.start("r");
        assert_eq!(
            held(&mut going, &herd(vec![]), late),
            1,
            "{what}: being asked for"
        );
        going.went(id, Some("a/f:1".into()), false);
        assert_eq!(
            held(&mut going, &herd(vec![]), soon),
            1,
            "{what}: not in the herd yet"
        );
        for (state, agent, after, want) in steps {
            let now = herd(vec![run("f:1", state, *agent)]);
            assert_eq!(held(&mut going, &now, *after), *want, "{what}: {state} {agent:?}");
        }
    }
}

#[test]
fn one_that_never_appears_or_has_left_or_did_not_start_is_over() {
    let empty = herd(vec![]);
    let mut going = Going::default();
    let id = going.start("r");
    going.went(id, Some("a/f:1".into()), false);
    assert_eq!(held(&mut going, &empty, BEGINS_IN), 0, "never appeared");

    let id = going.start("r");
    going.went(id, Some("a/f:1".into()), false);
    assert_eq!(
        held(
            &mut going,
            &herd(vec![run("f:1", "running", None)]),
            Duration::ZERO
        ),
        1
    );
    assert_eq!(held(&mut going, &empty, Duration::ZERO), 0, "left");

    let id = going.start("r");
    going.went(id, None, false);
    assert_eq!(held(&mut going, &empty, Duration::ZERO), 0, "did not start");
}

#[test]
fn runs_from_before_a_restart_are_counted_and_none_is_counted_twice() {
    let there = herd(vec![run("f:1", "running", None), run("f:2", "exited", None)]);
    let mut going = Going::default();
    assert_eq!(held(&mut going, &there, Duration::ZERO), 1, "after a restart");
    assert_eq!(going.of("other", &there), 0);

    let mut going = Going::default();
    let id = going.start("r");
    assert_eq!(
        held(&mut going, &there, Duration::ZERO),
        1,
        "before its answer is here"
    );
    going.went(id, Some("a/f:1".into()), false);
    assert_eq!(held(&mut going, &there, Duration::ZERO), 1, "after it is");
}
