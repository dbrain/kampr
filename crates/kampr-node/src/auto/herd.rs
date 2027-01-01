//! What the herd's own movements say has happened. Everything here is in the hub's herd for every
//! machine, so nothing is asked of a peer.

use super::catalog::{ADOPTION, BLOCKED, CRASHED, DONE, FINISHED, FIRE, OFFLINE, ONLINE, UNHEALTHY};
use super::fact::{Fact, Field, Fields, put, yes};
use super::sessions::{self, Sessions};
use crate::herd::HerdModel;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::{ContainerEntry, NodeEntry, PaneEntry};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// A link that drops and is dialled again is not a machine going away.
const GONE_FOR: Duration = Duration::from_secs(120);
/// A machine's panes and containers arrive over a few rebuilds, a peer's over more of them, and all
/// of them stood already.
const SETTLING: Duration = Duration::from_secs(3);
const PEER_SETTLING: Duration = Duration::from_secs(20);
const REMEMBERED: usize = 5000;

#[derive(Default)]
struct Seen {
    status: Option<AgentStatus>,
    ask: Option<String>,
    exited: bool,
}

#[derive(Default)]
struct Held {
    crash: Option<i64>,
    unhealthy: bool,
    failing: bool,
}

struct Machine {
    /// In the herd as last looked at. Only a look at it there can say it is offline, so the time to
    /// say so is waited for only then.
    listed: bool,
    known_from: Instant,
    down: Option<Instant>,
    /// Said to be offline, so its return is news too.
    said: bool,
    serving: bool,
    /// When its sessions are all back, after it was away.
    settled: Instant,
}

/// Memory of a pane or a container outlives its absence: a peer whose link drops takes them all out
/// of the herd, and they come back as they were.
pub struct Watch {
    began: i64,
    machines: HashMap<String, Machine>,
    panes: HashMap<String, Seen>,
    containers: HashMap<String, Held>,
    fired: HashSet<String>,
    sessions: Sessions,
}

fn there(machines: &HashMap<String, Machine>, id: &str) -> Option<sessions::Machine> {
    machines.get(id).map(|m| sessions::Machine {
        serving: m.serving,
        settled: m.settled,
    })
}

fn machine(fields: &mut Fields, node: &NodeEntry) {
    put(fields, "machine", Some(&node.name));
    if !node.tags.is_empty() {
        fields.insert("machine_tags".into(), Field::Many(node.tags.clone()));
    }
}

pub fn machine_fields(node: &NodeEntry) -> Fields {
    let mut fields = Fields::new();
    machine(&mut fields, node);
    fields
}

pub fn pane_title(pane: &PaneEntry) -> String {
    let named = [&pane.label, &pane.title, &pane.workspace, &pane.cwd];
    let named = named.into_iter().flatten().find(|name| !name.is_empty());
    named.unwrap_or(&pane.id).clone()
}

pub fn pane_fields(model: &HerdModel, pane: &PaneEntry) -> Fields {
    let mut fields = Fields::new();
    if let Some(node) = model.node(&pane.node_id) {
        machine(&mut fields, node);
    }
    put(&mut fields, "agent", pane.agent.as_deref());
    put(&mut fields, "workspace", pane.workspace.as_deref());
    put(&mut fields, "cwd", pane.cwd.as_deref());
    put(&mut fields, "title", Some(&pane_title(pane)));
    put(&mut fields, "pane", Some(&pane.id));
    if !pane.tags.is_empty() {
        fields.insert("tags".into(), Field::Many(pane.tags.clone()));
    }
    fields
}

pub fn container_id(node: &NodeEntry, container: &ContainerEntry) -> String {
    format!("{}/docker:{}", node.id, container.name)
}

pub fn container_fields(node: &NodeEntry, container: &ContainerEntry) -> Fields {
    let mut fields = machine_fields(node);
    put(&mut fields, "container", Some(&container.name));
    put(&mut fields, "image", Some(&container.image));
    put(&mut fields, "project", container.project.as_deref());
    put(&mut fields, "service", container.service.as_deref());
    fields
}

pub fn cohort(pane: &PaneEntry) -> Option<String> {
    Some(pane.fleet.as_ref()?.cohort.clone())
}

pub fn of_pane(on: &str, model: &HerdModel, pane: &PaneEntry) -> Fact {
    let who = pane.agent.as_deref().unwrap_or("A session");
    let mut who: String = who.into();
    if let Some(first) = who.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let says = match on {
        BLOCKED => format!("{who} needs you"),
        _ => format!("{who} finished"),
    };
    Fact {
        on: on.into(),
        key: String::new(),
        about: pane.id.clone(),
        says,
        title: pane_title(pane),
        at: kampr_auth::now(),
        fields: pane_fields(model, pane),
        url: None,
        pane: Some(pane.id.clone()),
        cohort: cohort(pane),
    }
}

fn of_run(model: &HerdModel, pane: &PaneEntry) -> Option<Fact> {
    let run = pane.fleet.as_ref()?;
    let ok = run.exit_code == Some(0);
    let mut fact = of_pane(FINISHED, model, pane);
    put(&mut fact.fields, "command", Some(&run.command));
    put(&mut fact.fields, "ok", yes(ok));
    put(
        &mut fact.fields,
        "exit",
        run.exit_code.map(|code| code.to_string()).as_deref(),
    );
    put(&mut fact.fields, "started_by", run.grant.as_deref());
    fact.says = match (ok, run.exit_code) {
        (true, _) => "A command finished".into(),
        (_, Some(code)) => format!("A command failed ({code})"),
        (_, None) => "A command was killed".into(),
    };
    fact.title = run.command.clone();
    fact.key = format!("{FINISHED}:{}:{}", pane.id, run.started_unix);
    Some(fact)
}

pub fn of_container(on: &str, node: &NodeEntry, container: &ContainerEntry) -> Fact {
    let what = match on {
        CRASHED => "crashed",
        UNHEALTHY => "is unhealthy",
        _ => "can't come back",
    };
    Fact {
        on: on.into(),
        key: String::new(),
        about: container_id(node, container),
        says: format!("{} {what}", container.name),
        title: format!("on {}", node.name),
        at: kampr_auth::now(),
        fields: container_fields(node, container),
        url: None,
        pane: None,
        cohort: None,
    }
}

pub fn of_machine(on: &str, node: &NodeEntry) -> Fact {
    let now = kampr_auth::now();
    let what = match on {
        OFFLINE => "is offline",
        _ => "is back",
    };
    Fact {
        on: on.into(),
        key: format!("{on}:{}:{now}", node.id),
        about: node.id.clone(),
        says: format!("{} {what}", node.name),
        title: node.detail.clone().unwrap_or_default(),
        at: now,
        fields: machine_fields(node),
        url: None,
        pane: None,
        cohort: None,
    }
}

impl Watch {
    pub fn new() -> Self {
        Self {
            began: kampr_auth::now(),
            machines: HashMap::new(),
            panes: HashMap::new(),
            containers: HashMap::new(),
            fired: HashSet::new(),
            sessions: Sessions::default(),
        }
    }

    /// When the herd has to be looked at again though nothing in it moved.
    pub fn due(&self) -> Option<Instant> {
        let waiting = self.machines.values().filter(|m| m.listed && !m.said);
        let gone = waiting.filter_map(|m| Some(m.down? + GONE_FOR)).min();
        let sessions = self.sessions.due(|id| there(&self.machines, id));
        gone.into_iter().chain(sessions).min()
    }

    pub fn moved(&mut self, model: &Arc<HerdModel>, now: Instant) -> Vec<Fact> {
        let mut facts = Vec::new();
        for machine in self.machines.values_mut() {
            machine.serving = false;
            machine.listed = false;
        }
        for node in &model.nodes {
            let known = self.machine(node, now, &mut facts);
            for container in &node.containers {
                self.container(node, container, known, &mut facts);
            }
            for fired in &node.fired {
                if !self.fired.insert(fired.id.clone()) || fired.at < self.began {
                    continue;
                }
                let mut fields: Fields = fired
                    .fields
                    .iter()
                    .map(|(name, value)| (name.clone(), Field::One(value.clone())))
                    .collect();
                fields.extend(machine_fields(node));
                put(&mut fields, "name", Some(&fired.name));
                facts.push(Fact {
                    on: FIRE.into(),
                    key: format!("{FIRE}:{}", fired.id),
                    about: fired.name.clone(),
                    says: fired.name.clone(),
                    title: format!("on {}", node.name),
                    at: fired.at,
                    fields,
                    url: None,
                    pane: None,
                    cohort: None,
                });
            }
        }
        for pane in &model.panes {
            let known = self
                .machines
                .get(&pane.node_id)
                .is_some_and(|m| now >= m.known_from);
            self.pane(model, pane, known, &mut facts);
        }
        let machines = &self.machines;
        facts.extend(self.sessions.moved(model, |id| there(machines, id), now));
        self.forget(model);
        facts
    }

    fn machine(&mut self, node: &NodeEntry, now: Instant, facts: &mut Vec<Fact>) -> bool {
        let serving = node.is_serving();
        let settling = match node.kind.as_str() {
            "local" => SETTLING,
            _ => PEER_SETTLING,
        };
        let machine = self.machines.entry(node.id.clone()).or_insert(Machine {
            listed: true,
            known_from: now + settling,
            down: None,
            said: !serving,
            serving,
            settled: now + settling,
        });
        machine.serving = serving;
        machine.listed = true;
        if serving && machine.down.is_some() {
            machine.settled = now + settling;
        }
        match (serving, machine.down) {
            (true, _) => {
                if std::mem::take(&mut machine.said) && now >= machine.known_from {
                    facts.push(of_machine(ONLINE, node));
                }
                machine.down = None;
            }
            (false, None) => machine.down = Some(now),
            (false, Some(down)) if !machine.said && now >= down + GONE_FOR => {
                machine.said = true;
                facts.push(of_machine(OFFLINE, node));
            }
            (false, Some(_)) => {}
        }
        now >= machine.known_from
    }

    fn container(
        &mut self,
        node: &NodeEntry,
        container: &ContainerEntry,
        known: bool,
        facts: &mut Vec<Fact>,
    ) {
        let id = container_id(node, container);
        let now = Held {
            crash: container.last_crash.as_ref().map(|crash| crash.at),
            unhealthy: container.health.as_deref() == Some("unhealthy"),
            failing: container.adopt_error.is_some(),
        };
        let held = self.containers.entry(id.clone()).or_default();
        for (on, is_new, which) in [
            (CRASHED, now.crash > held.crash, now.crash.unwrap_or_default()),
            (UNHEALTHY, now.unhealthy && !held.unhealthy, kampr_auth::now()),
            (ADOPTION, now.failing && !held.failing, kampr_auth::now()),
        ] {
            if is_new && known {
                facts.push(Fact {
                    key: format!("{on}:{id}:{which}"),
                    ..of_container(on, node, container)
                });
            }
        }
        *held = Held {
            crash: now.crash.max(held.crash),
            ..now
        };
    }

    fn pane(&mut self, model: &HerdModel, pane: &PaneEntry, known: bool, facts: &mut Vec<Fact>) {
        let seen = self.panes.entry(pane.id.clone()).or_default();
        let status = Some(pane.agent_status);
        let ask = pane.ask.as_ref().map(|ask| ask.id.clone());
        let moved = seen.status != status;
        // Between two questions a pane stands blocked on nothing for a moment, and one whose first is
        // learnt late has been told of already.
        let another = seen.ask.is_some() && ask.is_some() && seen.ask != ask;
        let exited = pane
            .fleet
            .as_ref()
            .is_some_and(|run| run.state == "exited" && run.shell.is_none());
        if known && pane.agent.is_some() {
            let on = match pane.agent_status {
                AgentStatus::Blocked if moved || another => Some(BLOCKED),
                AgentStatus::Done if moved => Some(DONE),
                _ => None,
            };
            facts.extend(on.map(|on| {
                let which = ask.clone().unwrap_or_else(|| kampr_auth::now().to_string());
                Fact {
                    key: format!("{on}:{}:{which}", pane.id),
                    ..of_pane(on, model, pane)
                }
            }));
        }
        if known && exited && !seen.exited {
            facts.extend(of_run(model, pane));
        }
        seen.status = status;
        seen.exited = exited;
        match pane.agent_status {
            AgentStatus::Blocked => seen.ask = ask.or(seen.ask.take()),
            _ => seen.ask = None,
        }
    }

    fn forget(&mut self, model: &HerdModel) {
        if self.panes.len() > REMEMBERED {
            self.panes.retain(|id, _| model.pane(id).is_some());
        }
        if self.fired.len() > REMEMBERED {
            let now = model
                .nodes
                .iter()
                .flat_map(|n| n.fired.iter().map(|f| f.id.clone()))
                .collect();
            self.fired = now;
        }
    }
}

#[cfg(test)]
mod tests;
