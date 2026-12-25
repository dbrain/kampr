//! docs/36 at this desk: what was looked at and when, the sections that makes of the herd, and the
//! line at the foot of the sidebar that says what has changed.

use super::{App, unix_now};
use crate::sections::{Rests, Sections, Session};
use crate::sidebar;
use kampr_client::Herd;
use kampr_core::provider::AgentStatus;
use std::collections::HashMap;

/// The newest thing nobody here has looked at, and how many more there are.
pub(super) struct News {
    pub said: String,
    pub status: AgentStatus,
    pub count: usize,
}

fn sessions(herd: &Herd, visits: &HashMap<String, i64>) -> Vec<Session> {
    sidebar::listed(herd)
        .map(|pane| Session {
            id: pane.id.clone(),
            created: pane.created_unix.unwrap_or(i64::MAX),
            changed: sidebar::changed(pane),
            visited: visits.get(&pane.id).copied(),
            idle: matches!(pane.agent_status, AgentStatus::Idle | AgentStatus::Unknown),
        })
        .collect()
}

impl App {
    fn hub_keeps_visits(&self) -> bool {
        let state = self.client.state();
        state.caps().herd_visits && state.role.writes()
    }

    /// Somebody at this desk is looking at `pane`, or was until now.
    pub(super) fn visit(&mut self, pane: &str) {
        if self
            .client
            .state()
            .herd
            .pane(pane)
            .is_none_or(|p| p.fleet.is_some())
        {
            return;
        }
        let now = unix_now();
        self.rests.visited(self.visits.values().max().copied(), now);
        self.visits.insert(pane.to_string(), now);
        if self.hub_keeps_visits() {
            self.client.visit(pane);
            return;
        }
        let known: Vec<String> = {
            let state = self.client.state();
            state.herd.panes.iter().map(|p| p.id.clone()).collect()
        };
        let origin = self.origin();
        self.prefs
            .rests
            .insert(origin.clone(), self.rests.list().to_vec());
        let kept = self.prefs.visited.entry(origin).or_default();
        kept.insert(pane.to_string(), now);
        kept.retain(|id, _| known.contains(id));
        self.keep_prefs();
    }

    /// The sections worked out afresh. A row of moved that `opening` has just read stays where it is
    /// until another session is opened.
    pub(super) fn settle_sections(&mut self, opening: Option<&str>) {
        let mut visits = self.visits.clone();
        if let Some(pane) = opening.filter(|pane| self.sections.moved.iter().any(|m| m == pane)) {
            match self.unread.take() {
                Some(at) => visits.insert(pane.to_string(), at),
                None => visits.remove(pane),
            };
        }
        let sessions = sessions(&self.client.state().herd, &visits);
        self.sections = Sections::of(&sessions, &self.rests, &self.sections.moved);
        self.follow_sections();
    }

    pub(super) fn follow_sections(&mut self) {
        let sessions = sessions(&self.client.state().herd, &self.visits);
        self.sections = self.sections.follow(&sessions);
    }

    /// Opening `pane` from `last`: both are visits, and the sections are what they were made of.
    pub(super) fn opened(&mut self, last: Option<&str>, pane: &str) {
        if let Some(last) = last {
            self.visit(last);
        }
        self.unread = self.visits.get(pane).copied();
        self.visit(pane);
        self.settle_sections(Some(pane));
    }

    /// What this desk kept, until the hub says what it has.
    pub(super) fn adopt_visits(&mut self) {
        if self.hub_keeps_visits() {
            return;
        }
        let origin = self.origin();
        if let Some(kept) = self.prefs.rests.get(&origin) {
            self.rests = Rests::new(kept.clone());
        }
        if let Some(kept) = self.prefs.visited.get(&origin) {
            for (pane, at) in kept {
                let had = self.visits.entry(pane.clone()).or_insert(*at);
                *had = (*had).max(*at);
            }
        }
        self.settle_sections(None);
    }

    /// The hub's own times, over any this desk stamped while it waited for them.
    pub(super) fn visits_told(&mut self) {
        let (told, rests) = {
            let state = self.client.state();
            (state.visits.clone(), state.rests.clone())
        };
        self.rests.told(&rests);
        let first = !std::mem::replace(&mut self.told_visits, true);
        // A session opened before the hub had said when the last one was: that visit ended a rest
        // this desk could not have known of.
        if first && let Some(last) = told.values().max().copied() {
            let since = self.visits.values().filter(|at| **at > last).min().copied();
            if let Some(since) = since.filter(|_| rests.last().is_none_or(|(_, to)| *to <= last)) {
                self.rests = Rests::new(rests.clone());
                self.rests.visited(Some(last), since);
            }
        }
        self.visits.extend(told);
        match first {
            true => self.settle_sections(None),
            false => self.follow_sections(),
        }
    }

    pub(super) fn news(&self) -> Option<News> {
        let on_screen = self.mosaic();
        let state = self.client.state();
        let mut news: Vec<(i64, String, AgentStatus)> =
            super::approvals::outstanding(&state.approvals, unix_now())
                .map(|a| (a.at, format!("{} asks", a.asker()), AgentStatus::Blocked))
                .collect();
        for pane in sidebar::listed(&state.herd) {
            let changed = sidebar::changed(pane).unwrap_or_default();
            let seen = self.visits.get(&pane.id).is_some_and(|at| *at >= changed);
            let current = !self.sections.quiet.contains(&pane.id);
            let said = match pane.agent_status {
                AgentStatus::Blocked => "needs you",
                AgentStatus::Done => "finished",
                AgentStatus::Idle
                    if pane.agent.is_some() && pane.updated_at.is_some() && !seen && current =>
                {
                    "finished"
                }
                _ => continue,
            };
            if !on_screen.contains(&pane.id) {
                let name = sidebar::row_name(pane, false);
                news.push((changed, format!("{name} {said}"), pane.agent_status));
            }
        }
        news.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let count = news.len();
        let (_, said, status) = news.into_iter().next()?;
        Some(News { said, status, count })
    }
}
