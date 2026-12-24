//! docs/30 §3 and §5 at this desk: what the goto box finds past the names in it, and opening it.

use super::history::offers;
use super::{App, Asker};
use crate::searches::{Kind, Place};
use crate::switcher::{Item, Mark, Pick};
use kampr_client::{SearchHit, history::is_past};
use kampr_core::wire::ConvoMatch;
use serde_json::json;
use std::time::Instant;

impl App {
    pub(super) fn open_goto(&mut self) {
        self.switcher.open();
        self.searches
            .search_everywhere(self.prefs.search_everywhere == Some(true));
    }

    pub(super) fn toggle_everywhere(&mut self) {
        let on = !self.searches.everywhere();
        self.searches.search_everywhere(on);
    }

    pub(super) fn ask_searches(&mut self) {
        let query = self.switcher.query().to_string();
        let everywhere = self.searches.everywhere();
        let output = self.prefs.output_search != Some(false);
        let searching = self.switcher.active()
            && !self.switcher.commanding()
            && (output || everywhere)
            && crate::filter::parse(&query).is_none();
        if !searching {
            self.searches.close();
            return;
        }
        let now = Instant::now();
        self.searches.typed(&query, now);
        let asks: Vec<(u64, Place)> = match self.searches.due(now) {
            Some((generation, _)) => {
                let places = self.places(everywhere, output);
                places.into_iter().map(|place| (generation, place)).collect()
            }
            None => self.searches.again(now),
        };
        let Some(query) = self.searches.query().map(str::to_string) else {
            return;
        };
        self.searches.asking(asks.len());
        for (generation, place) in asks {
            let op = json!({
                "op": place.kind.op(), "node": place.node, "query": query, "ask": self.ask_id,
            });
            self.spawn_manage(op, Asker::Search { generation, place }, None);
        }
    }

    fn places(&self, everywhere: bool, output: bool) -> Vec<Place> {
        let state = self.client.state();
        let writes = state.role.writes();
        Kind::ALL
            .into_iter()
            .filter(|kind| match kind {
                Kind::Convos => everywhere,
                Kind::Files => everywhere && writes,
                Kind::Output => output || everywhere,
            })
            .flat_map(|kind| {
                state
                    .herd
                    .nodes
                    .iter()
                    .filter(move |n| offers(n, kind.op()))
                    .map(move |n| Place {
                        kind,
                        node: n.id.clone(),
                        name: n.name.clone(),
                    })
            })
            .collect()
    }

    pub(super) fn found_items(&self) -> Vec<Item> {
        let Some(query) = self.searches.query() else {
            return Vec::new();
        };
        self.searches
            .hits()
            .into_iter()
            .filter_map(|(place, hit)| item(query, place, hit))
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

    /// The conversation a turn is in, with its search standing on that turn.
    pub(super) fn open_said(
        &mut self,
        pane: String,
        query: &str,
        hit: Option<ConvoMatch>,
        ended: Option<String>,
    ) {
        if let Some(title) = ended {
            self.archived.insert(pane.clone(), title);
        }
        self.views.insert(pane.clone(), super::View::Conversation);
        self.go_to(Pick::Pane(pane.clone()));
        let Some(hit) = hit else { return };
        self.router.enter(crate::keymap::Mode::Results);
        self.search.stand(&pane, query, hit);
        if self.convo.has(&pane) {
            self.stand_on_match(&pane);
        }
    }

    /// A page of the conversation a hit opened has arrived, so there is something to stand on, and
    /// the whole transcript can be asked for the rest.
    pub(super) fn stand_on_match(&mut self, pane: &str) {
        let Some(query) = self.search.landing(pane) else {
            return;
        };
        self.aim_at_match(pane);
        if self.client.state().caps().convo_find {
            self.client.convo_find(pane, &query);
        }
    }
}

fn item(query: &str, place: &Place, hit: &SearchHit) -> Option<Item> {
    let ended = hit.ended.then(|| hit.title.clone());
    let (to, mark) = match place.kind {
        Kind::Output => (
            Pick::Output {
                pane: hit.pane.clone(),
                query: query.to_string(),
                ended,
            },
            Mark::Output,
        ),
        Kind::Convos => (
            Pick::Said {
                pane: hit.pane.clone(),
                query: query.to_string(),
                hit: hit.turn.clone().map(|turn| ConvoMatch {
                    turn,
                    role: hit.role.clone().unwrap_or_default(),
                    at: None,
                    from_end: 0,
                    hits: 1,
                    text: hit.line.clone(),
                }),
                ended,
            },
            Mark::Said,
        ),
        Kind::Files => (
            Pick::File {
                node: place.node.clone(),
                path: hit.path.clone()?,
                line: hit.row,
            },
            Mark::File,
        ),
    };
    let from = match (place.kind, hit.row) {
        (Kind::Files, Some(row)) => format!("{}:{row}", hit.title),
        _ => hit.title.clone(),
    };
    let named = hit.line.trim().is_empty();
    let mut around = vec![place.name.clone()];
    if !named && !from.is_empty() {
        around.insert(0, from.chars().take(30).collect());
    }
    if hit.ended {
        around.push(if is_past(&hit.pane) { "past" } else { "ended" }.into());
    }
    Some(Item {
        to,
        name: if named { from } else { hit.line.trim().to_string() },
        place: around.join(" · "),
        mark,
        hidden: false,
    })
}
