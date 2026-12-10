//! docs/30 §1 and §3 at this desk: the goto box's In output section, the archive `is:ended` lists,
//! and a session opened from either, which is read-only.

use super::{App, Asker};
use crate::filter::{Clause, Is, Subject, Term};
use crate::sidebar::Row;
use crate::switcher::{Item, Mark, Pick};
use kampr_client::{Herd, HistoryEntry};
use kampr_core::provider::AgentStatus;
use kampr_core::wire::NodeEntry;
use serde_json::json;
use std::time::Instant;

/// What one machine's archive is asked for at a time.
const LISTED: usize = 100;

fn offers(node: &NodeEntry, op: &str) -> bool {
    node.is_serving() && node.ops.iter().any(|o| o == op)
}

fn asks_ended(clauses: &[Clause]) -> bool {
    clauses
        .iter()
        .any(|c| !c.exclude && c.term == Term::Is(Is::Ended))
}

fn title(entry: &HistoryEntry) -> String {
    let name = [&entry.label, &entry.command]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .cloned()
        .unwrap_or_else(|| entry.session.clone());
    match entry.exit.as_ref().map(|exit| (exit.code, exit.signal)) {
        Some((Some(code), _)) => format!("{name} · exited {code}"),
        Some((None, Some(signal))) => format!("{name} · signal {signal}"),
        _ => name,
    }
}

impl App {
    pub(super) fn ask_outputs(&mut self) {
        let query = self.switcher.query().to_string();
        let searching = self.switcher.active()
            && !self.switcher.commanding()
            && self.prefs.output_search != Some(false)
            && crate::filter::parse(&query).is_none();
        if !searching {
            self.outputs.close();
            return;
        }
        let now = Instant::now();
        self.outputs.typed(&query, now);
        let Some((generation, query)) = self.outputs.due(now) else {
            return;
        };
        let nodes: Vec<(String, String)> = {
            let state = self.client.state();
            state
                .herd
                .nodes
                .iter()
                .filter(|n| offers(n, "history.search"))
                .map(|n| (n.id.clone(), n.name.clone()))
                .collect()
        };
        self.outputs.asking(nodes.len());
        for (id, node) in nodes {
            let op = json!({ "op": "history.search", "node": id, "query": query });
            self.spawn_manage(op, Asker::Search { generation, node }, None);
        }
    }

    pub(super) fn output_items(&self) -> Vec<Item> {
        let Some(query) = self.outputs.query() else {
            return Vec::new();
        };
        self.outputs
            .hits()
            .iter()
            .map(|(node, hit)| Item {
                to: Pick::Output {
                    pane: hit.pane.clone(),
                    query: query.to_string(),
                    ended: hit.ended.then(|| hit.title.clone()),
                },
                name: hit.line.trim().to_string(),
                place: match hit.ended {
                    true => format!("{} · {node} · ended", hit.title),
                    false => format!("{} · {node}", hit.title),
                },
                mark: Mark::Output,
                hidden: false,
            })
            .collect()
    }

    /// The pane a line came from, with the in-pane find started on the query.
    pub(super) fn open_found(&mut self, pane: String, query: &str, ended: Option<String>) {
        if let Some(title) = ended {
            self.archived.insert(pane.clone(), title);
        }
        self.go_to(Pick::Pane(pane));
        self.search_scrollback(query, false);
    }

    pub(super) fn list_ended(&mut self) {
        if !asks_ended(&self.in_force()) {
            self.listing = false;
            self.ended.clear();
            return;
        }
        if self.listing {
            return;
        }
        self.listing = true;
        let nodes: Vec<String> = {
            let state = self.client.state();
            state
                .herd
                .nodes
                .iter()
                .filter(|n| offers(n, "history.list"))
                .map(|n| n.id.clone())
                .collect()
        };
        for node in nodes {
            let op = json!({ "op": "history.list", "node": node, "limit": LISTED });
            self.spawn_manage(op, Asker::History { node }, None);
        }
    }

    /// Under the live list, newest first, what the filter admits of every machine's archive.
    pub(super) fn ended_rows(&self, rows: &mut Vec<Row>, herd: &Herd, in_force: &[Clause]) {
        if !asks_ended(in_force) {
            return;
        }
        let mut found: Vec<(crate::filter::Machine<'_>, &HistoryEntry)> = self
            .ended
            .iter()
            .flat_map(|(node, entries)| {
                let machine = herd
                    .node(node)
                    .map_or(crate::filter::Machine::named(node), crate::filter::Machine::of);
                entries.iter().map(move |entry| (machine, entry))
            })
            .filter(|(machine, entry)| {
                let subject = Subject::Ended {
                    machine: *machine,
                    tags: &entry.tags,
                    grant: entry.grant.as_deref(),
                };
                crate::filter::admits(in_force, &subject)
            })
            .collect();
        found.sort_by(|a, b| {
            b.1.ended_unix
                .cmp(&a.1.ended_unix)
                .then_with(|| a.1.id.cmp(&b.1.id))
        });
        rows.push(Row::Blank);
        rows.push(Row::Project(match found.is_empty() {
            true => "ended · none".into(),
            false => "ended".into(),
        }));
        type Agent<'a> = (&'a str, &'a str, Option<&'a str>);
        type Listed<'a> = Vec<(&'a str, &'a HistoryEntry)>;
        let mut groups: Vec<(Option<Agent<'_>>, Listed<'_>)> = Vec::new();
        for (machine, entry) in found {
            let agent = entry
                .grant
                .as_deref()
                .map(|grant| (entry.node_id.as_str(), grant, entry.agent_label.as_deref()));
            match groups
                .iter_mut()
                .find(|(key, _)| agent.is_some() && *key == agent)
            {
                Some((_, runs)) => runs.push((machine.name, entry)),
                None => groups.push((agent, vec![(machine.name, entry)])),
            }
        }
        for (agent, runs) in groups {
            let listed = runs.into_iter().map(|(machine, entry)| ended_row(machine, entry));
            match agent {
                None => rows.extend(listed),
                Some((_, grant, label)) => {
                    rows.push(Row::Project(match label {
                        Some(label) => format!("{grant} · {label}"),
                        None => grant.to_string(),
                    }));
                    rows.extend(listed.map(|row| Row::Nested(Box::new(row))));
                }
            }
        }
    }

    pub(super) fn ended_title(&self, pane: &str) -> Option<String> {
        self.ended
            .values()
            .flatten()
            .find(|entry| entry.id == pane)
            .map(title)
    }

    /// An archived session is served to read and never to type into.
    pub(super) fn read_only(&mut self, pane: &str) -> bool {
        if !self.archived.contains_key(pane) {
            return false;
        }
        self.note("that session has ended · it is read-only");
        true
    }
}

fn ended_row(machine: &str, entry: &HistoryEntry) -> Row {
    Row::Pane {
        name: title(entry),
        status: AgentStatus::Unknown,
        pane: entry.id.clone(),
        place: Some(machine.to_string()),
        dir: None,
        docker: false,
        program: None,
        tags: entry
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" "),
    }
}
