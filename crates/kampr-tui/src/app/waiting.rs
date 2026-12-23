//! The panes waiting on the operator, one after another, and the machines either side of this one.

use super::{App, Screen};
use kampr_core::provider::AgentStatus;

impl App {
    /// Blocked first and newest movement first, as the web's triage has it, then what finished with
    /// nobody looking.
    fn waiting(&self) -> Vec<String> {
        let state = self.client.state();
        let herd = &state.herd;
        let of = |status: AgentStatus| {
            let mut panes: Vec<_> = herd
                .panes
                .iter()
                .filter(|p| p.agent_status == status)
                .filter(|p| herd.node(&p.node_id).is_some_and(|n| n.is_serving()))
                .filter(|p| {
                    status != AgentStatus::Done || !self.told.contains(&(p.id.clone(), p.updated_at.clone()))
                })
                .collect();
            panes.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
            panes.into_iter().map(|p| p.id.clone())
        };
        of(AgentStatus::Blocked).chain(of(AgentStatus::Done)).collect()
    }

    /// The one after the pane in hand, around the end, and never the pane in hand itself.
    pub(super) fn next_waiting(&self) -> Option<String> {
        let waiting = self.waiting();
        let here = waiting.iter().position(|p| Some(p.as_str()) == self.focused());
        let next = here.map_or(0, |at| (at + 1) % waiting.len());
        waiting
            .into_iter()
            .nth(next)
            .filter(|p| Some(p.as_str()) != self.focused())
    }

    pub(super) fn needs_you(&mut self) {
        match self.next_waiting() {
            Some(pane) => {
                self.focus(pane);
                self.open(Screen::Panes);
            }
            None => self.note("nothing else needs you"),
        }
    }

    /// The next machine with something open, at the pane last looked at there.
    pub(super) fn step_machine(&mut self, by: i8) {
        let recent = self.recent();
        let in_force = self.in_force();
        let (machines, here) = {
            let state = self.client.state();
            let herd = match in_force.is_empty() {
                true => state.herd.clone(),
                false => crate::filter::narrow(&state.herd, &in_force),
            };
            let machines: Vec<(String, String, String)> = herd
                .ordered_nodes()
                .into_iter()
                .filter(|n| n.is_serving())
                .filter_map(|n| {
                    let mut there = herd
                        .panes
                        .iter()
                        .filter(|p| p.node_id == n.id && p.fleet.is_none());
                    let first = there.clone().next()?;
                    let pane = there
                        .by_ref()
                        .filter_map(|p| Some((recent.iter().position(|r| *r == p.id)?, p)))
                        .min_by_key(|(at, _)| *at)
                        .map_or(first, |(_, p)| p);
                    Some((n.id.clone(), n.name.clone(), pane.id.clone()))
                })
                .collect();
            let here = self
                .focused()
                .and_then(|f| state.herd.pane(f))
                .map(|p| p.node_id.clone());
            (machines, here)
        };
        let at = machines.iter().position(|(id, ..)| Some(id) == here.as_ref());
        let count = machines.len() as i32;
        let next = match at {
            _ if machines.is_empty() => None,
            Some(at) => Some((at as i32 + by as i32).rem_euclid(count) as usize),
            None => Some(0),
        };
        match next.filter(|next| Some(*next) != at) {
            Some(next) => {
                let (_, name, pane) = machines[next].clone();
                self.focus(pane);
                self.open(Screen::Panes);
                self.note(name);
            }
            None => self.note("no other machine has anything open"),
        }
    }
}
