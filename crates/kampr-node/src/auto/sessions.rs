//! Sessions opening and closing (docs/38 §3). A machine that goes away takes its sessions out of the
//! herd without any of them having closed.

use super::catalog::{CLOSED_SESSION, OPENED_SESSION};
use super::fact::{Fact, put};
use super::herd::of_pane;
use crate::herd::HerdModel;
use kampr_core::wire::PaneEntry;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How long until what is in a session is known: herdr names an agent some seconds in.
const NAMED_IN: Duration = Duration::from_secs(5);
/// herdr restarting takes every pane away and gives them back.
const GONE_FOR: Duration = Duration::from_secs(10);

struct Open {
    since: Instant,
    said: bool,
    gone: Option<(Instant, Fact)>,
}

/// What is known of a machine: whether it is there, and since when its sessions have been.
#[derive(Clone, Copy)]
pub struct Machine {
    pub serving: bool,
    pub settled: Instant,
}

#[derive(Default)]
pub struct Sessions {
    open: HashMap<String, Open>,
    last: Option<Arc<HerdModel>>,
}

fn of_session(on: &str, model: &HerdModel, pane: &PaneEntry) -> Fact {
    let mut fact = of_pane(on, model, pane);
    let kind = if pane.fleet.is_some() {
        "command"
    } else {
        "terminal"
    };
    put(&mut fact.fields, "kind", Some(kind));
    if let Some(run) = &pane.fleet {
        put(&mut fact.fields, "command", Some(&run.command));
        put(&mut fact.fields, "started_by", run.grant.as_deref());
    }
    let what = match pane.agent.as_deref() {
        Some(agent) => format!("A {agent} session"),
        None => "A session".into(),
    };
    let did = if on == OPENED_SESSION { "opened" } else { "closed" };
    fact.says = format!("{what} {did}");
    fact.key = format!("{on}:{}:{}", pane.id, fact.at);
    if on == CLOSED_SESSION {
        fact.pane = None;
    }
    fact
}

impl Sessions {
    pub fn moved(
        &mut self,
        model: &Arc<HerdModel>,
        machine: impl Fn(&str) -> Option<Machine>,
        now: Instant,
    ) -> Vec<Fact> {
        let mut facts = Vec::new();
        for pane in &model.panes {
            let known = machine(&pane.node_id).is_some_and(|m| now >= m.settled);
            let open = self.open.entry(pane.id.clone()).or_insert(Open {
                since: now,
                said: !known,
                gone: None,
            });
            open.gone = None;
            if !open.said && (pane.agent.is_some() || now >= open.since + NAMED_IN) {
                open.said = true;
                facts.push(of_session(OPENED_SESSION, model, pane));
            }
        }
        let last = self.last.replace(model.clone());
        self.open.retain(|id, open| {
            if model.pane(id).is_some() {
                return true;
            }
            if open.gone.is_none() {
                let was = last.as_ref().and_then(|last| Some((last, last.pane(id)?)));
                let Some((last, pane)) = was.filter(|_| open.said) else {
                    return false;
                };
                open.gone = Some((now, of_session(CLOSED_SESSION, last, pane)));
            }
            let Some((since, fact)) = &open.gone else {
                return false;
            };
            let Some(there) = machine(id.split('/').next().unwrap_or_default()) else {
                return false;
            };
            let over = there.serving && now >= there.settled && now >= *since + GONE_FOR;
            if over {
                facts.push(fact.clone());
            }
            !over
        });
        facts
    }

    /// When to look again though nothing in the herd moved.
    pub fn due(&self, machine: impl Fn(&str) -> Option<Machine>) -> Option<Instant> {
        let each = self.open.iter().filter_map(|(id, open)| match &open.gone {
            Some((since, _)) => {
                let there = machine(id.split('/').next()?)?;
                there.serving.then(|| (*since + GONE_FOR).max(there.settled))
            }
            None => (!open.said).then(|| open.since + NAMED_IN),
        });
        each.min()
    }
}

#[cfg(test)]
mod tests;
