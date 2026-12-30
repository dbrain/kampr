//! docs/35 at this desk: when it was last looked at, and the page that says what wants an answer and
//! what every agent did in between.

use super::overlay::Overlay;
use super::{App, Asker, unix_now};
use crate::away::{Ask as Asked, Away, Named, Standing, Took};
use crate::files::Ask;
use crate::keymap::{Action, Bind};
use crate::switcher::{Item, Mark, Pick};
use kampr_client::Managed;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::{NodeEntry, PaneEntry};
use serde_json::json;
use std::collections::HashMap;

fn does(node: &NodeEntry, op: &str) -> bool {
    node.ops.iter().any(|o| o == op)
}

impl App {
    /// Somebody is at the keyboard.
    pub fn present(&mut self, now: i64) {
        let herd = self.origin();
        let looked = self.prefs.away.look(&herd, now);
        if looked.back.is_some() {
            self.settle_sections(None);
        }
        if looked.keep {
            self.keep_prefs();
        }
    }

    pub(super) fn away_item(&self) -> Item {
        Item {
            to: Pick::Run(Bind::Do(Action::Away)),
            name: "What happened".into(),
            place: "while you were away, and what needs you".into(),
            mark: Mark::Command,
            hidden: false,
        }
    }

    pub(super) fn open_away(&mut self) {
        let herd = self.origin();
        let left = self.prefs.away.since(&herd, unix_now());
        self.ask_away(Box::new(Away::new(
            left,
            self.kept.of(&herd).cloned().unwrap_or_default(),
        )));
    }

    fn ask_away(&mut self, mut away: Box<Away>) {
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
            let op = json!({ "op": "away.digest", "node": &node, "since": since.to_string() });
            self.spawn_manage(op, Asker::Away { since, node, machine }, None);
        }
        self.overlay = Some(Overlay::Away(away));
    }

    pub(super) fn away_told(&mut self, since: i64, node: &str, machine: &str, ack: Managed) {
        let now = unix_now();
        let herd = self.origin();
        let Some(Overlay::Away(away)) = self.overlay.as_mut() else {
            return;
        };
        // An answer to a window since changed. One counted back from now has moved by seconds.
        if (away.since(now) - since).abs() >= 600 {
            return;
        }
        away.told(node, machine, ack);
        if away.settled() {
            self.kept.keep(&herd, away.agents().to_vec());
            if let Some(Err(e)) = self.remembered.as_deref().map(|dir| self.kept.save(dir)) {
                self.note(format!("could not keep what happened · {e}"));
            }
        }
    }

    /// The questions and how every agent stands, as they are and not as a machine last told them.
    pub(super) fn settle_away(&mut self) {
        let Some(Overlay::Away(mut away)) = self.overlay.take_if(|o| matches!(o, Overlay::Away(_))) else {
            return;
        };
        {
            let state = self.client.state();
            let name = |id: &str| {
                state
                    .herd
                    .node(id)
                    .map_or_else(|| id.to_string(), |n| n.name.clone())
            };
            let asks = super::approvals::outstanding(&state.approvals, unix_now())
                .map(|a| Asked {
                    id: a.id.clone(),
                    asker: a.asker(),
                    summary: a.summary.clone(),
                    place: name(&a.node),
                })
                .collect();
            let heard = |p: &&PaneEntry| p.agent.is_some() || p.agent_status == AgentStatus::Blocked;
            let agents = state.herd.panes.iter().filter(heard);
            let standing = agents
                .map(|p| {
                    let pending = self.convo.pending(&p.id);
                    let options = pending.into_iter().flat_map(|q| &q.options);
                    let standing = Standing {
                        agent: p.agent.clone().unwrap_or_default(),
                        status: p.agent_status,
                        question: pending.and_then(|q| q.question.clone()),
                        options: options.map(|o| (o.key.clone(), o.label.clone())).collect(),
                    };
                    (p.id.clone(), standing)
                })
                .collect();
            away.live(asks, standing);
        }
        self.overlay = Some(Overlay::Away(away));
    }

    pub(super) fn away_summarised(&mut self, pane: &str, ack: Managed) {
        if let Some(Overlay::Away(away)) = self.overlay.as_mut() {
            away.summarised(pane, ack);
        }
    }

    pub(super) fn away_took(&mut self, mut away: Box<Away>, took: Took) {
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
            Took::Decide { id, key } => {
                if let Some(decision) = super::approvals::decision(key) {
                    self.approve(&id, decision);
                }
            }
            Took::Answer { pane, key } => {
                let key = key.to_string();
                let asked = self.convo.pending(&pane);
                let id = asked.and_then(|q| q.id.clone());
                // An answer in words, or a form, is written where the question is.
                let written = asked
                    .is_some_and(|q| q.form() || q.multi || q.options.iter().any(|o| o.key == key && o.text));
                if written {
                    self.views.insert(pane.clone(), super::View::Conversation);
                    self.go_to(Pick::Pane(pane.clone()));
                }
                self.press(&pane, &key, id);
                if written {
                    return;
                }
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
        let panes = state.herd.panes.iter();
        panes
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
