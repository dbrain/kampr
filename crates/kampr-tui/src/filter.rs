use kampr_client::Herd;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::{ContainerEntry, NodeEntry, PaneEntry};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    Machine(String),
    Is(Is),
    Tag(String),
    Agent(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    Terminal,
    Docker,
    Agent,
    Waiting,
    Working,
    Ended,
}

const IS: [(Is, &str, &str); 6] = [
    (Is::Terminal, "terminal", "terminals"),
    (Is::Docker, "docker", "containers"),
    (Is::Agent, "agent", "agent runs"),
    (Is::Waiting, "waiting", "waiting panes"),
    (Is::Working, "working", "working panes"),
    (Is::Ended, "ended", "ended sessions"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    pub exclude: bool,
    pub term: Term,
}

/// Where a subject is: the machine's name, and the tags its hub's operator gave it (docs/30 §4),
/// which a `#tag` matches as if every session on it carried them.
#[derive(Debug, Clone, Copy)]
pub struct Machine<'a> {
    pub name: &'a str,
    pub tags: &'a [String],
}

impl<'a> Machine<'a> {
    pub fn of(node: &'a NodeEntry) -> Self {
        Self {
            name: &node.name,
            tags: &node.tags,
        }
    }

    pub fn named(name: &'a str) -> Self {
        Self { name, tags: &[] }
    }
}

/// What a term is asked about: a live pane, a container, or a history entry (docs/30 §1).
pub enum Subject<'a> {
    Pane {
        entry: &'a PaneEntry,
        machine: Machine<'a>,
    },
    Container {
        machine: Machine<'a>,
    },
    Ended {
        machine: Machine<'a>,
        tags: &'a [String],
        grant: Option<&'a str>,
    },
}

impl Clause {
    pub fn parse(word: &str) -> Option<Self> {
        let (exclude, rest) = match word.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, word),
        };
        let named = |name: &str| {
            (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| name.to_lowercase())
        };
        let term = if let Some(name) = rest.strip_prefix('@') {
            Term::Machine(named(name)?)
        } else if let Some(tag) = rest.strip_prefix('#') {
            Term::Tag(named(tag)?)
        } else if let Some(grant) = rest.strip_prefix("agent:") {
            Term::Agent(named(grant)?)
        } else {
            let what = rest.strip_prefix("is:")?;
            Term::Is(IS.iter().find(|(_, word, _)| *word == what)?.0)
        };
        Some(Self { exclude, term })
    }

    /// What it covers, in words: `@dev` is "dev", `is:agent` is "agent runs".
    pub fn noun(&self) -> String {
        match &self.term {
            Term::Machine(name) => name.clone(),
            Term::Is(is) => IS
                .iter()
                .find(|(each, ..)| each == is)
                .map_or("", |(.., noun)| noun)
                .into(),
            Term::Tag(tag) => format!("#{tag}"),
            Term::Agent(grant) => format!("{grant}'s runs"),
        }
    }

    fn kind(&self) -> u8 {
        match self.term {
            Term::Machine(_) => 0,
            Term::Is(_) => 1,
            Term::Tag(_) => 2,
            Term::Agent(_) => 3,
        }
    }

    fn holds(&self, subject: &Subject<'_>) -> bool {
        let machine = match subject {
            Subject::Pane { machine, .. }
            | Subject::Container { machine }
            | Subject::Ended { machine, .. } => machine,
        };
        let (tags, grant): (&[String], Option<&str>) = match subject {
            Subject::Pane { entry, .. } => (&entry.tags, crate::kind::grant(entry)),
            Subject::Container { .. } => (&[], None),
            Subject::Ended { tags, grant, .. } => (tags, *grant),
        };
        match &self.term {
            Term::Machine(name) => machine.name.to_lowercase().starts_with(name.as_str()),
            Term::Tag(tag) => tags.iter().chain(machine.tags).any(|t| t == tag),
            Term::Agent(want) => grant == Some(want.as_str()),
            Term::Is(is) => match (is, subject) {
                (Is::Ended, Subject::Ended { .. }) | (Is::Docker, Subject::Container { .. }) => true,
                (Is::Agent, Subject::Pane { .. } | Subject::Ended { .. }) => grant.is_some(),
                (Is::Terminal, Subject::Pane { entry, .. }) => crate::kind::on_desk(entry),
                (Is::Waiting, Subject::Pane { entry, .. }) => {
                    entry.agent_status == AgentStatus::Blocked
                        || entry.fleet.as_ref().is_some_and(|f| f.state == "waiting")
                }
                (Is::Working, Subject::Pane { entry, .. }) => {
                    entry.agent_status == AgentStatus::Working
                        || entry.fleet.as_ref().is_some_and(|f| f.state == "running")
                }
                _ => false,
            },
        }
    }
}

impl fmt::Display for Clause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.exclude {
            f.write_str("-")?;
        }
        match &self.term {
            Term::Machine(name) => write!(f, "@{name}"),
            Term::Tag(tag) => write!(f, "#{tag}"),
            Term::Agent(grant) => write!(f, "agent:{grant}"),
            Term::Is(is) => write!(
                f,
                "is:{}",
                IS.iter()
                    .find(|(each, ..)| each == is)
                    .map_or("", |(_, word, _)| word)
            ),
        }
    }
}

/// A query made only of terms, or nothing: `@dev cargo` is a search, not a filter.
pub fn parse(text: &str) -> Option<Vec<Clause>> {
    let clauses: Option<Vec<Clause>> = text.split_whitespace().map(Clause::parse).collect();
    clauses.filter(|c| !c.is_empty())
}

pub fn format(clauses: &[Clause]) -> String {
    clauses
        .iter()
        .map(Clause::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Includes of one kind are alternatives and every kind included must hold; an exclude removes
/// what it matches. A history entry shows only where `is:ended` asks for it.
pub fn admits(clauses: &[Clause], subject: &Subject<'_>) -> bool {
    let asked_ended = clauses
        .iter()
        .any(|c| !c.exclude && c.term == Term::Is(Is::Ended));
    if matches!(subject, Subject::Ended { .. }) && !asked_ended {
        return false;
    }
    if clauses.iter().any(|c| c.exclude && c.holds(subject)) {
        return false;
    }
    (0..4).all(|kind| {
        let mut asked = clauses
            .iter()
            .filter(|c| !c.exclude && c.kind() == kind)
            .peekable();
        asked.peek().is_none() || asked.any(|c| c.holds(subject))
    })
}

/// Whether a machine's heading stays: the machine terms are asked, and a tag the machine carries
/// that is excluded takes it away whole.
pub fn admits_machine(clauses: &[Clause], machine: Machine<'_>) -> bool {
    let machines: Vec<Clause> = clauses
        .iter()
        .filter(|c| c.kind() == 0 || (c.exclude && c.kind() == 2))
        .cloned()
        .collect();
    admits(&machines, &Subject::Container { machine })
}

/// The herd as the sidebar is to draw it: the same shape, less what the filter hides.
pub fn narrow(herd: &Herd, clauses: &[Clause]) -> Herd {
    let mut narrowed = Herd {
        nodes: Vec::with_capacity(herd.nodes.len()),
        panes: Vec::with_capacity(herd.panes.len()),
        known: herd.known,
        stale: herd.stale,
    };
    for node in herd
        .nodes
        .iter()
        .filter(|n| admits_machine(clauses, Machine::of(n)))
    {
        let containers = admits(
            clauses,
            &Subject::Container {
                machine: Machine::of(node),
            },
        );
        let mut kept = node.clone();
        kept.containers.retain(|_: &ContainerEntry| containers);
        narrowed.nodes.push(kept);
    }
    narrowed.panes = herd
        .panes
        .iter()
        .filter(|p| {
            let machine = herd.node(&p.node_id).map_or(Machine::named(""), Machine::of);
            admits(clauses, &Subject::Pane { entry: p, machine })
        })
        .cloned()
        .collect();
    narrowed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(json: serde_json::Value) -> PaneEntry {
        let mut base = serde_json::json!({ "id": "n/w1:p1", "node_id": "n", "rows": 4 });
        base.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        serde_json::from_value(base).expect("a pane")
    }

    #[test]
    fn every_term_reads_back_as_it_was_written_and_anything_else_is_not_a_term() {
        for word in [
            "@dev",
            "-@dev",
            "is:terminal",
            "-is:agent",
            "is:docker",
            "is:waiting",
            "is:working",
            "is:ended",
            "#deploy",
            "-#scratch",
            "agent:ci-bot",
        ] {
            let clause = Clause::parse(word).unwrap_or_else(|| panic!("{word} is a term"));
            assert_eq!(clause.to_string(), word);
        }
        for word in ["dev", "@", "#", "is:nothing", "agent:", "-", "cargo"] {
            assert_eq!(Clause::parse(word), None, "{word}");
        }
        assert_eq!(Clause::parse("@Dev").map(|c| c.to_string()), Some("@dev".into()));
        assert!(
            parse("@dev cargo").is_none(),
            "a query with a plain word in it is a search"
        );
        assert_eq!(
            parse("@dev  -is:agent").map(|c| format(&c)),
            Some("@dev -is:agent".into())
        );
    }

    #[test]
    fn includes_of_a_kind_are_alternatives_kinds_all_hold_and_an_exclude_removes() {
        let shell = entry(serde_json::json!({ "tags": ["deploy"] }));
        let run = entry(serde_json::json!({
            "agent_status": "working",
            "fleet": { "cohort": "c", "grant": "ci-bot", "command": "make", "state": "running", "started_unix": 1 }
        }));
        let blocked = entry(serde_json::json!({ "agent": "claude", "agent_status": "blocked" }));
        let on = |entry, machine| Subject::Pane {
            entry,
            machine: Machine::named(machine),
        };
        let work = ["work".to_string()];
        let at_work = |entry| Subject::Pane {
            entry,
            machine: Machine {
                name: "office",
                tags: &work,
            },
        };
        let ended_tags = ["deploy".to_string()];
        let ended = Subject::Ended {
            machine: Machine::named("dev"),
            tags: &ended_tags,
            grant: None,
        };
        let container = Subject::Container {
            machine: Machine::named("dev"),
        };
        let table: &[(&str, &Subject<'_>, bool)] = &[
            ("", &on(&shell, "dev"), true),
            ("@de", &on(&shell, "Devbox"), true),
            ("@dev", &on(&shell, "shed"), false),
            ("@dev @shed", &on(&shell, "shed"), true),
            ("-@shed", &on(&shell, "shed"), false),
            ("is:terminal", &on(&shell, "dev"), true),
            ("is:terminal", &on(&run, "dev"), false),
            ("is:agent", &on(&run, "dev"), true),
            ("-is:agent", &on(&run, "dev"), false),
            ("-is:agent", &on(&shell, "dev"), true),
            ("is:working", &on(&run, "dev"), true),
            ("is:waiting", &on(&blocked, "dev"), true),
            ("is:waiting is:agent", &on(&run, "dev"), true),
            ("@dev is:agent", &on(&run, "shed"), false),
            ("@dev is:agent", &on(&run, "dev"), true),
            ("#deploy", &on(&shell, "dev"), true),
            ("#deploy", &on(&run, "dev"), false),
            ("-#deploy", &on(&shell, "dev"), false),
            ("agent:ci-bot", &on(&run, "dev"), true),
            ("agent:other", &on(&run, "dev"), false),
            ("is:docker", &container, true),
            ("is:docker", &on(&shell, "dev"), false),
            ("is:terminal", &container, false),
            ("-is:docker", &container, false),
            ("", &ended, false),
            ("#deploy", &ended, false),
            ("is:ended", &ended, true),
            ("is:ended #deploy", &ended, true),
            ("is:ended @shed", &ended, false),
            ("is:ended", &on(&shell, "dev"), false),
            ("#work", &at_work(&run), true),
            ("#work", &on(&run, "office"), false),
            ("-#work", &at_work(&shell), false),
            ("-#work", &on(&shell, "dev"), true),
            ("#work #deploy", &on(&shell, "dev"), true),
            ("#work is:agent", &at_work(&shell), false),
        ];
        for (query, subject, want) in table {
            let clauses = parse(query).unwrap_or_default();
            assert_eq!(admits(&clauses, subject), *want, "{query:?}");
        }
    }

    #[test]
    fn an_excluded_machine_tag_takes_the_machine_away_whole() {
        let work = ["work".to_string()];
        let office = Machine {
            name: "office",
            tags: &work,
        };
        for (query, machine, want) in [
            ("-#work", office, false),
            ("-#work", Machine::named("dev"), true),
            ("#work", Machine::named("dev"), true),
            ("@dev", office, false),
        ] {
            let clauses = parse(query).unwrap_or_default();
            assert_eq!(
                admits_machine(&clauses, machine),
                want,
                "{query} on {}",
                machine.name
            );
        }
    }
}
