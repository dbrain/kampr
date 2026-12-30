//! What the hub's rules say this device is to be told, off `notices.watch` (docs/16, docs/38 §5).

use super::{Alerts, Toast, about};
use kampr_client::{Herd, Notice};
use kampr_core::provider::AgentStatus;
use std::collections::{HashMap, HashSet};

const SETS: [(&str, AgentStatus); 2] = [("blocked", AgentStatus::Blocked), ("done", AgentStatus::Done)];
/// These too are sets, of things that are not panes in the herd.
const LISTS: [&str; 2] = ["adoption", "approval"];

#[derive(Default)]
pub(super) struct Rules {
    pub follows: bool,
    /// Who the rules put in each agent set, by its kind.
    sets: HashMap<&'static str, HashSet<String>>,
    /// What each pane was when it was told of, or stood as before there was anything to tell. A
    /// node that restarts says its whole sets again, and none of this is news then.
    known: HashMap<String, AgentStatus>,
    lists: HashMap<String, List>,
}

#[derive(Default)]
struct List {
    holds: HashSet<String>,
    /// Told on this connection.
    told: bool,
}

fn asks(status: AgentStatus) -> bool {
    SETS.iter().any(|(_, of)| *of == status)
}

impl Rules {
    pub fn stands(&mut self, now: &HashMap<String, AgentStatus>) {
        let standing = now.iter().filter(|(_, status)| asks(**status));
        self.known
            .extend(standing.map(|(pane, status)| (pane.clone(), *status)));
    }

    /// What of a list is news. The first one of a connection may be from a node that has only just
    /// started and holds less than it is about to.
    fn news(&mut self, note: &Notice) -> bool {
        let first = !self.lists.contains_key(&note.tag);
        let list = self.lists.entry(note.tag.clone()).or_default();
        let holds: HashSet<String> = note.panes.iter().map(|p| p.pane.clone()).collect();
        let more = !holds.is_subset(&list.holds);
        match std::mem::replace(&mut list.told, true) {
            true => list.holds = holds,
            false => list.holds.extend(holds),
        }
        more && (note.alert || !first)
    }
}

impl Alerts {
    /// Whether the node connected to says what to tell, or this client goes by the herd alone.
    pub fn follow(&mut self, rules: bool) {
        self.rules.follows = rules;
    }

    /// The socket went: the sets are said again on the next one.
    pub fn lost(&mut self) {
        self.rules.lists.values_mut().for_each(|list| list.told = false);
    }

    /// `answer` is where what it asks is answered. An agent set is only taken in: the herd, which is
    /// fresher, decides with it in [`Alerts::herd`].
    pub fn notice(&mut self, note: &Notice, answer: Option<String>) {
        if let Some((kind, _)) = SETS.iter().find(|(kind, _)| *kind == note.kind) {
            let panes = note.panes.iter().map(|p| p.pane.clone()).collect();
            self.rules.sets.insert(*kind, panes);
            return;
        }
        let news = match LISTS.contains(&note.kind.as_str()) {
            true => self.rules.news(note),
            false => note.alert,
        };
        if note.count == 0 {
            self.waiting.remove(&note.tag);
            return;
        }
        let lines = note.body.lines().map(str::to_string).chain(answer);
        let toast = Toast {
            pane: note.pane.clone(),
            title: note.title.clone(),
            body: lines
                .filter(|line| !line.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        };
        match self.waiting.get_mut(&note.tag) {
            Some(held) => held.toast = toast,
            None if news => self.hold(note.tag.clone(), None, toast),
            None => {}
        }
    }

    pub(super) fn judge(&mut self, herd: &Herd, now: &HashMap<String, AgentStatus>, on_screen: &[String]) {
        if self.seen.is_none() {
            self.rules.stands(now);
        }
        let mut known = std::mem::take(&mut self.rules.known);
        known.retain(|pane, was| now.get(pane).is_none_or(|status| status == was));
        let sets = std::mem::take(&mut self.rules.sets);
        let told = |pane: &str, status| {
            SETS.iter()
                .filter(|(_, of)| *of == status)
                .any(|(kind, _)| sets.get(kind).is_some_and(|set| set.contains(pane)))
        };
        self.waiting.retain(|pane, held| {
            let Some(status) = held.status else { return true };
            let stands = now.get(pane) == Some(&status) && !on_screen.contains(pane);
            let keeps = told(pane, status);
            if stands && !keeps {
                known.remove(pane);
            }
            stands && keeps
        });
        for pane in herd.panes.iter().filter(|p| asks(p.agent_status)) {
            if known.contains_key(&pane.id) {
                continue;
            }
            let quiet = on_screen.contains(&pane.id);
            if !quiet && !told(&pane.id, pane.agent_status) {
                continue;
            }
            if let Some(toast) = about(herd, pane) {
                known.insert(pane.id.clone(), pane.agent_status);
                if !quiet {
                    self.hold(pane.id.clone(), Some(pane.agent_status), toast);
                }
            }
        }
        self.rules.known = known;
        self.rules.sets = sets;
    }
}
