//! docs/34 at this desk: when it was last looked at, the quiet offer on coming back, and the box
//! that says what every agent did in between.

use super::overlay::Overlay;
use super::{App, Asker, unix_now};
use crate::away::{Away, Named, Took};
use crate::convo::stamps;
use crate::files::Ask;
use crate::keymap::{Action, Bind};
use crate::switcher::{Item, Mark, Pick};
use kampr_client::Managed;
use kampr_core::wire::NodeEntry;
use serde_json::json;
use std::collections::HashMap;

/// How long the offer stays on the strip for somebody who does not take it.
const OFFERED: i64 = 3 * 60;

pub(super) struct Offer {
    since: i64,
    until: i64,
}

fn does(node: &NodeEntry, op: &str) -> bool {
    node.ops.iter().any(|o| o == op)
}

impl App {
    /// Somebody is at the keyboard.
    pub fn present(&mut self, now: i64) {
        let herd = self.origin();
        let looked = self.prefs.away.look(&herd, now);
        if let Some(since) = looked.back
            && self.prefs.away.offer
        {
            self.offer = Some(Offer {
                since,
                until: now + OFFERED,
            });
        }
        if looked.keep {
            self.keep_prefs();
        }
    }

    /// What the strip says to somebody who has come back to something.
    pub(super) fn away_offer(&self) -> Option<String> {
        let now = unix_now();
        let offer = self.offer.as_ref().filter(|offer| now < offer.until)?;
        let state = self.client.state();
        let moved = state.herd.panes.iter().filter(|p| {
            let at = p.updated_at.as_deref().and_then(stamps::unix);
            p.agent.is_some() && at.is_some_and(|at| at > offer.since)
        });
        let said = match moved.count() {
            0 => return None,
            1 => "1 agent has news".to_string(),
            n => format!("{n} agents have news"),
        };
        let keys = self.router.keys.hint(" · {away} says what happened");
        Some(format!("{said}{}", keys.unwrap_or_default()))
    }

    pub(super) fn away_item(&self) -> Item {
        Item {
            to: Pick::Run(Bind::Do(Action::Away)),
            name: "While you were away".into(),
            place: "what every agent did".into(),
            mark: Mark::Command,
            hidden: false,
        }
    }

    pub(super) fn open_away(&mut self) {
        self.offer = None;
        let left = self.prefs.away.since(&self.origin(), unix_now());
        self.ask_away(Away::new(left));
    }

    fn ask_away(&mut self, mut away: Away) {
        let since = away.since(unix_now());
        let (able, unable): (Vec<_>, Vec<_>) = {
            let state = self.client.state();
            let herd = &state.herd;
            let serving = herd.ordered_nodes().into_iter().filter(|n| n.is_serving());
            serving
                .filter(|n| herd.panes.iter().any(|p| p.node_id == n.id && p.agent.is_some()))
                .map(|n| (n.id.clone(), n.name.clone(), does(n, "away.digest")))
                .partition(|(.., able)| *able)
        };
        away.asking(able.len(), unable.into_iter().map(|(_, name, _)| name).collect());
        for (node, machine, _) in able {
            let op = json!({ "op": "away.digest", "node": node, "since": since.to_string() });
            self.spawn_manage(op, Asker::Away { since, machine }, None);
        }
        self.overlay = Some(Overlay::Away(away));
    }

    pub(super) fn away_told(&mut self, since: i64, machine: &str, ack: Managed) {
        let now = unix_now();
        if let Some(Overlay::Away(away)) = self.overlay.as_mut()
            // An answer to a window since changed. One counted back from now has moved by seconds.
            && (away.since(now) - since).abs() < 600
        {
            away.told(machine, ack);
        }
    }

    pub(super) fn away_summarised(&mut self, pane: &str, ack: Managed) {
        if let Some(Overlay::Away(away)) = self.overlay.as_mut() {
            away.summarised(pane, ack);
        }
    }

    pub(super) fn away_took(&mut self, mut away: Away, took: Took) {
        match took {
            Took::Stay => {}
            Took::Back => return,
            Took::Open(pane) => return self.go_to(Pick::Pane(pane)),
            Took::Changes { pane, dir } => {
                if let Some(node) = self.machine_of(&pane) {
                    self.browse(&node, Ask::Repo(dir));
                }
                return;
            }
            Took::Link { pane, url } => {
                let node = self.machine_of(&pane);
                self.open_link(&url, node.as_deref());
            }
            Took::Summarise(pane) => self.summarise(&mut away, pane),
            Took::Window => return self.ask_away(away),
            Took::Offer => {
                self.prefs.away.offer = !self.prefs.away.offer;
                self.keep_prefs();
            }
        }
        self.overlay = Some(Overlay::Away(away));
    }

    fn summarise(&mut self, away: &mut Away, pane: String) {
        if !self.writes() {
            self.note("this device is read-only, and a summary spends that machine's plan");
            return;
        }
        let offered = {
            let state = self.client.state();
            let node = state.herd.pane(&pane).and_then(|p| state.herd.node(&p.node_id));
            node.is_some_and(|n| does(n, "away.summary"))
        };
        if !offered {
            self.note("that machine has no Claude to ask");
            return;
        }
        let since = away.since(unix_now());
        away.summarising(&pane);
        let op = json!({ "op": "away.summary", "at": pane, "since": since.to_string() });
        self.spawn_manage(op, Asker::Summary { pane }, None);
    }

    pub(super) fn away_names(&self) -> HashMap<String, Named> {
        let writes = self.writes();
        let state = self.client.state();
        let agents = state.herd.panes.iter().filter(|p| p.agent.is_some());
        agents
            .map(|p| {
                let node = state.herd.node(&p.node_id);
                let named = Named {
                    title: crate::sidebar::row_name(p, false),
                    machine: node.map(|n| n.name.clone()).unwrap_or_default(),
                    summarises: writes && node.is_some_and(|n| does(n, "away.summary")),
                };
                (p.id.clone(), named)
            })
            .collect()
    }
}
