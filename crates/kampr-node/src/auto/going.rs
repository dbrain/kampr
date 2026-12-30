//! What rules have started that is not over, for a rule that does one thing at a time (docs/38 §4).

use super::act::rule_of;
use crate::herd::HerdModel;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::PaneEntry;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

/// How long a session may take to be in the herd, and an agent in it to begin.
const BEGINS_IN: Duration = Duration::from_secs(30);

struct One {
    rule: String,
    /// Not there while the machine is still being asked.
    pane: Option<String>,
    prompted: bool,
    since: Instant,
    seen: bool,
    worked: bool,
}

#[derive(Default)]
pub struct Going {
    held: HashMap<u64, One>,
    next: u64,
}

fn exited(pane: &PaneEntry) -> bool {
    pane.fleet.as_ref().is_some_and(|run| run.state == "exited")
}

fn rests(pane: &PaneEntry) -> bool {
    pane.agent.is_some() && matches!(pane.agent_status, AgentStatus::Done | AgentStatus::Idle)
}

impl One {
    fn over(&mut self, herd: &HerdModel, now: Instant) -> bool {
        let Some(id) = &self.pane else { return false };
        let late = now >= self.since + BEGINS_IN;
        let Some(pane) = herd.pane(id) else {
            return self.seen || late;
        };
        self.seen = true;
        self.worked |= matches!(pane.agent_status, AgentStatus::Working | AgentStatus::Blocked);
        exited(pane)
            || (rests(pane) && (self.worked || late))
            || (self.prompted && pane.agent.is_none() && late)
    }
}

impl Going {
    pub fn start(&mut self, rule: &str) -> u64 {
        self.next += 1;
        let one = One {
            rule: rule.into(),
            pane: None,
            prompted: false,
            since: Instant::now(),
            seen: false,
            worked: false,
        };
        self.held.insert(self.next, one);
        self.next
    }

    /// Where it went, or nowhere, which is the end of it.
    pub fn went(&mut self, id: u64, pane: Option<String>, prompted: bool) {
        match (pane, self.held.get_mut(&id)) {
            (Some(pane), Some(one)) => {
                one.pane = Some(pane);
                one.prompted = prompted;
                one.since = Instant::now();
            }
            _ => drop(self.held.remove(&id)),
        }
    }

    pub fn look(&mut self, herd: &HerdModel, now: Instant) {
        self.held.retain(|_, one| !one.over(herd, now));
    }

    /// How many of a rule's are going, with those from before a restart, which only the herd remembers.
    pub fn of(&self, rule: &str, herd: &HerdModel) -> usize {
        let held = self.held.values().filter(|one| one.rule == rule);
        let is_held = |pane: &PaneEntry| self.held.values().any(|one| one.pane.as_ref() == Some(&pane.id));
        let found = herd.panes.iter().filter(|pane| {
            let of = pane.fleet.as_ref().and_then(|run| rule_of(&run.cohort));
            of == Some(rule) && !exited(pane) && !rests(pane) && !is_held(pane)
        });
        // One still being asked for may be in the herd before its answer is here.
        let asking = held.clone().filter(|one| one.pane.is_none()).count();
        held.count() + found.count().saturating_sub(asking)
    }

    /// When one may be over with nothing in the herd having moved.
    pub fn due(&self, now: Instant) -> Option<Instant> {
        let late = self.held.values().map(|one| one.since + BEGINS_IN);
        late.filter(|at| *at > now).min()
    }
}

#[cfg(test)]
mod tests;
