use super::super::fact::{Fact, Fields};
use super::super::rule::{Act, builtins};
use super::*;
use kampr_core::provider::{AgentStatus, PaneInfo};
use kampr_core::wire::{NodeEntry, PaneEntry};

fn fact(on: &str, about: &str) -> Fact {
    Fact {
        on: on.into(),
        key: String::new(),
        about: about.into(),
        says: "It".into(),
        title: "happened".into(),
        at: 1,
        fields: Fields::new(),
        url: None,
        pane: None,
        cohort: None,
    }
}

fn rule(id: &str) -> Rule {
    Rule {
        id: id.into(),
        builtin: false,
        acts: vec![Act::Run {
            node: "01A".into(),
            args: vec!["true".into()],
            cwd: None,
        }],
        ..builtins().remove(0)
    }
}

fn herd(online: bool, status: AgentStatus) -> HerdModel {
    let node: NodeEntry = serde_json::from_value(json!({
        "id": "01A", "name": "shed", "kind": "peer", "online": online,
    }))
    .unwrap();
    let info = PaneInfo {
        pane_id: "n:1".into(),
        agent: Some("claude".into()),
        agent_status: status,
        ..PaneInfo::default()
    };
    HerdModel {
        nodes: vec![node],
        panes: vec![PaneEntry::new("01A", &info, true)],
    }
}

struct Desk {
    engine: Engine,
    kept: Kept,
    herd: HerdModel,
    now: i64,
    _dir: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::into_inner(Engine::open(dir.path())).unwrap();
        Self {
            engine,
            kept: Kept::default(),
            herd: herd(true, AgentStatus::Working),
            now: kampr_auth::now(),
            _dir: dir,
        }
    }

    fn holds(&mut self, rule: &Rule, fact: &Fact) -> String {
        let held = Queued::new(rule, fact);
        let id = held.id.clone();
        self.kept.queue.push(held);
        id
    }

    fn stands(&self, id: &str) -> String {
        let held = self.kept.queue.iter().find(|q| q.id == id).expect("queued");
        match self
            .engine
            .stands(&self.kept, held, &self.herd, &Going::default(), self.now)
        {
            Stands::Go => "go".into(),
            Stands::Not { why, on } => format!("{why} {}", on.unwrap_or_default()).trim().into(),
            Stands::GivenUp(why) => why,
        }
    }

    fn takes(&mut self, id: &str) -> Taken {
        self.engine
            .take(&mut self.kept, id, &self.herd, &Going::default(), self.now)
    }

    fn last(&self) -> (&str, &str) {
        let last = self.kept.log.front().expect("something logged");
        (&last.outcome, last.why.as_deref().unwrap_or_default())
    }
}

#[test]
fn what_is_for_a_machine_away_is_kept_for_a_day_and_then_a_persons_to_try() {
    let mut desk = Desk::new();
    let id = desk.holds(&rule("r"), &fact("fired", "x"));
    assert_eq!(desk.stands(&id), "go");
    desk.kept.queue[0].again = desk.now + 5;
    assert_eq!(desk.stands(&id), "offline shed", "not reached a moment ago");
    desk.kept.queue[0].again = 0;

    desk.herd = herd(false, AgentStatus::Working);
    assert_eq!(desk.stands(&id), "offline shed");
    desk.now += KEPT_FOR;
    assert_eq!(desk.stands(&id), "shed has been offline for a day");
    assert!(matches!(desk.takes(&id), Taken::GaveUp(..)));
    assert_eq!(desk.last(), ("failed", "shed has been offline for a day"));
    assert_eq!((desk.kept.queue.len(), desk.kept.waiting.len()), (0, 1));

    let id = desk.holds(&rule("r"), &fact("fired", "x"));
    desk.herd.nodes.clear();
    desk.now = kampr_auth::now();
    assert_eq!(
        desk.stands(&id),
        "offline 01A",
        "a hub just started has not heard from it"
    );
    desk.engine.opened = Instant::now().checked_sub(HEARS_IN).unwrap();
    assert_eq!(desk.stands(&id), "no machine in the herd is 01A");
}

#[test]
fn a_pause_holds_what_nobody_has_said_to_do() {
    let mut desk = Desk::new();
    let id = desk.holds(&rule("r"), &fact("fired", "x"));
    desk.kept.paused = true;
    assert_eq!(desk.stands(&id), "paused");
    desk.kept.queue[0].asked = true;
    assert_eq!(desk.stands(&id), "go");
}

#[test]
fn a_wait_over_something_that_is_no_longer_so_comes_to_nothing() {
    use super::super::catalog::{BLOCKED, DONE, OFFLINE as GONE, ONLINE};
    for (on, about, online, status, done) in [
        (GONE, "01A", false, AgentStatus::Working, true),
        (GONE, "01A", true, AgentStatus::Working, false),
        (ONLINE, "01A", true, AgentStatus::Working, true),
        (ONLINE, "01A", false, AgentStatus::Working, false),
        (BLOCKED, "01A/n:1", true, AgentStatus::Blocked, true),
        (BLOCKED, "01A/n:1", true, AgentStatus::Working, false),
        (DONE, "01A/n:1", true, AgentStatus::Idle, true),
        (DONE, "01A/n:1", true, AgentStatus::Working, false),
        ("fired", "x", true, AgentStatus::Working, true),
    ] {
        for (wait, asked) in [(5, false), (0, false), (5, true)] {
            let mut desk = Desk::new();
            desk.herd = herd(online, status);
            let notify = Rule {
                acts: vec![Act::Notify],
                wait,
                ..rule("r")
            };
            let id = desk.holds(&notify, &fact(on, about));
            desk.kept.queue[0].asked = asked;
            let took = matches!(desk.takes(&id), Taken::Carry(_));
            let want = done || wait == 0 || asked;
            assert_eq!(
                took, want,
                "{on}, online {online}, {status:?}, wait {wait}, asked {asked}"
            );
        }
    }
}

#[test]
fn a_day_is_spent_as_each_goes_and_not_again_for_one_a_person_said_to_do() {
    let mut desk = Desk::new();
    let one = Rule { most: 1, ..rule("r") };
    let ids: Vec<String> = (0..3).map(|_| desk.holds(&one, &fact("fired", "x"))).collect();
    desk.kept.queue[2].asked = true;
    assert!(matches!(desk.takes(&ids[0]), Taken::Carry(_)));
    assert!(matches!(desk.takes(&ids[1]), Taken::Nothing));
    assert_eq!(desk.last(), ("skipped", "it has already run 1 times today"));
    assert!(matches!(desk.takes(&ids[2]), Taken::Carry(_)));
}

#[test]
fn a_rule_for_once_goes_as_its_first_is_done_and_takes_what_else_it_queued() {
    let mut desk = Desk::new();
    let once = Rule {
        once: true,
        ..rule("r")
    };
    desk.kept.rules = vec![once.clone(), rule("other")];
    let first = desk.holds(&once, &fact("fired", "x"));
    desk.holds(&once, &fact("fired", "y"));
    desk.holds(&rule("other"), &fact("fired", "y"));
    assert!(matches!(desk.takes(&first), Taken::Carry(_)));
    let left: Vec<&str> = desk.kept.queue.iter().map(|q| q.rule.id.as_str()).collect();
    assert_eq!(left, ["other"]);
    assert_eq!(desk.kept.rules.len(), 1);
}

#[test]
fn a_restart_keeps_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let waits = Rule {
        wait: 60,
        ..rule("r")
    };
    let engine = Engine::open(dir.path());
    engine.queues(&waits, &fact("fired", "x"));
    let queued = |engine: &Engine| engine.store.read(|kept| kept.queue.clone());
    assert_eq!(queued(&engine).len(), 1);
    assert_eq!(queued(&Engine::open(dir.path())), queued(&engine));
}
