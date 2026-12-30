use super::*;
use kampr_core::provider::PaneInfo;

fn herd(panes: &[(&str, Option<&str>)]) -> Arc<HerdModel> {
    let panes = panes.iter().map(|(id, agent)| {
        let info = PaneInfo {
            pane_id: (*id).into(),
            agent: agent.map(str::to_string),
            cwd: Some("/src".into()),
            ..PaneInfo::default()
        };
        PaneEntry::new("a", &info, true)
    });
    Arc::new(HerdModel {
        nodes: vec![],
        panes: panes.collect(),
    })
}

struct Watched {
    sessions: Sessions,
    at: Instant,
    machine: Machine,
}

impl Watched {
    fn new(stands: &[(&str, Option<&str>)]) -> Self {
        let at = Instant::now();
        let machine = Machine {
            serving: true,
            settled: at + Duration::from_secs(1),
        };
        let mut watched = Self {
            sessions: Sessions::default(),
            at,
            machine,
        };
        assert_eq!(watched.after(0, stands), [""; 0], "what stood already");
        watched.at += Duration::from_secs(1);
        watched
    }

    fn after(&mut self, secs: u64, panes: &[(&str, Option<&str>)]) -> Vec<String> {
        self.at += Duration::from_secs(secs);
        let machine = self.machine;
        let facts = self.sessions.moved(&herd(panes), |_| Some(machine), self.at);
        facts.iter().map(|f| format!("{}: {}", f.about, f.says)).collect()
    }
}

#[test]
fn a_session_opens_when_what_is_in_it_is_known_and_closes_when_it_stays_gone() {
    let old = ("n:1", None);
    let mut watched = Watched::new(&[old]);
    for (what, secs, panes, told) in [
        ("just there", 0, vec![old, ("n:2", None)], vec![]),
        (
            "named",
            1,
            vec![old, ("n:2", Some("claude"))],
            vec!["a/n:2: A claude session opened"],
        ),
        (
            "a shell",
            0,
            vec![old, ("n:2", Some("claude")), ("n:3", None)],
            vec![],
        ),
        (
            "after five seconds",
            5,
            vec![old, ("n:2", Some("claude")), ("n:3", None)],
            vec!["a/n:3: A session opened"],
        ),
        ("two go", 0, vec![old], vec![]),
        ("one is back", 9, vec![old, ("n:3", None)], vec![]),
        (
            "the other is not",
            1,
            vec![old, ("n:3", None)],
            vec!["a/n:2: A claude session closed"],
        ),
        ("said once", 60, vec![old, ("n:3", None)], vec![]),
        (
            "one too short to have opened",
            0,
            vec![old, ("n:3", None), ("n:4", None)],
            vec![],
        ),
        ("gone", 2, vec![old, ("n:3", None)], vec![]),
        ("and not said to close", 60, vec![old, ("n:3", None)], vec![]),
        ("one from before", 0, vec![("n:3", None)], vec![]),
        (
            "closes too",
            10,
            vec![("n:3", None)],
            vec!["a/n:1: A session closed"],
        ),
    ] {
        assert_eq!(watched.after(secs, &panes), told, "{what}");
    }
}

#[test]
fn a_machine_going_away_closes_nothing_until_it_is_back_without_them() {
    let both = [("n:1", None), ("n:2", None)];
    let mut watched = Watched::new(&both);
    watched.machine.serving = false;
    assert_eq!(watched.after(0, &[]), [""; 0]);
    assert_eq!(watched.after(600, &[]), [""; 0], "still away");
    assert_eq!(watched.sessions.due(|_| Some(watched.machine)), None);

    watched.machine = Machine {
        serving: true,
        settled: watched.at + Duration::from_secs(20),
    };
    assert_eq!(watched.after(0, &[]), [""; 0], "its sessions are on their way");
    let machine = watched.machine;
    assert_eq!(watched.sessions.due(|_| Some(machine)), Some(machine.settled));
    assert_eq!(watched.after(5, &[both[0]]), [""; 0]);
    assert_eq!(watched.after(15, &[both[0]]), ["a/n:2: A session closed"]);
}

#[test]
fn what_closed_is_told_as_it_last_was_and_leads_nowhere() {
    let mut watched = Watched::new(&[("n:1", Some("claude"))]);
    watched.after(0, &[]);
    watched.at += GONE_FOR;
    let machine = watched.machine;
    let facts = watched.sessions.moved(&herd(&[]), |_| Some(machine), watched.at);
    let [fact] = &facts[..] else { panic!("{facts:?}") };
    let field = |name: &str| fact.one(name);
    assert_eq!(
        (
            field("agent"),
            field("cwd"),
            field("kind"),
            field("pane"),
            &fact.pane
        ),
        (
            Some("claude"),
            Some("/src"),
            Some("terminal"),
            Some("a/n:1"),
            &None
        )
    );
}
