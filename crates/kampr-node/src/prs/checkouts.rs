//! Which sessions have a pull request's branch checked out (docs/37 §8), as each machine says.

use super::hub::{Pulls, ask};
use crate::git::{MOST_PLACES, Place, WHERE};
use crate::state::Node;
use futures_util::future::join_all;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

const FRESH: Duration = Duration::from_secs(30);
/// The list waits this long and no longer.
const SAYS_IN: Duration = Duration::from_secs(2);

/// What one machine said, or that it did not say in time.
struct Told {
    at: Instant,
    places: HashMap<String, Place>,
}

#[derive(Default)]
pub struct Checkouts(Mutex<HashMap<String, Told>>);

/// The repository and branch that is checked out, and in which session.
type On = (String, String, String);

async fn said(node: &Node, machine: &str, dirs: BTreeSet<&str>) -> Told {
    let dirs: Vec<&str> = dirs.into_iter().take(MOST_PLACES).collect();
    let asked = ask(node, machine, json!({ "op": WHERE, "args": dirs }));
    let said = tokio::time::timeout(SAYS_IN, asked).await;
    let said = said.unwrap_or_else(|_| Err("it did not say in time".into()));
    let said = said.inspect_err(|why| tracing::debug!(machine, why, "a machine did not say where it is"));
    let places: Vec<Place> = said
        .ok()
        .and_then(|mut said| serde_json::from_value(said["where"].take()).ok())
        .unwrap_or_default();
    Told {
        at: Instant::now(),
        places: places.into_iter().map(|p| (p.dir.clone(), p)).collect(),
    }
}

impl Checkouts {
    pub async fn now(&self, node: &Node) -> Vec<On> {
        let herd = node.herd();
        let mut sessions: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
        for pane in &herd.panes {
            // A container's directories are its own.
            let cwd = pane.cwd.as_deref().filter(|_| pane.container.is_none());
            let able = herd
                .node(&pane.node_id)
                .filter(|machine| machine.is_reachable() && machine.ops.iter().any(|op| op == WHERE));
            if let (Some(cwd), Some(machine)) = (cwd, able) {
                sessions.entry(&machine.id).or_default().push((cwd, &pane.id));
            }
        }
        let mut told = self.0.lock().await;
        told.retain(|machine, said| sessions.contains_key(machine.as_str()) && said.at.elapsed() < FRESH);
        let due = sessions
            .iter()
            .filter(|(machine, _)| !told.contains_key(**machine));
        let asked = due.map(|(machine, at)| async {
            let dirs = at.iter().map(|(cwd, _)| *cwd).collect();
            (machine.to_string(), said(node, machine, dirs).await)
        });
        let answers = join_all(asked).await;
        told.extend(answers);
        let on = |(machine, at): (&&str, &Vec<(&str, &str)>)| {
            let places = told.get(*machine).map(|told| &told.places);
            let on = at.iter().filter_map(|(cwd, pane)| {
                let place = places?.get(*cwd)?;
                let repo = place.repo.as_ref()?.to_lowercase();
                Some((repo, place.branch.clone()?, pane.to_string()))
            });
            on.collect::<Vec<On>>()
        };
        sessions.iter().flat_map(on).collect()
    }
}

impl Pulls {
    pub fn on(mut self, checkouts: &[On]) -> Self {
        for row in &mut self.prs {
            let Some((from, branch)) = &row.head else { continue };
            let from = format!("{}/{from}", row.host).to_lowercase();
            let here = checkouts
                .iter()
                .filter(|(repo, on, _)| *repo == from && on == branch);
            row.panes = here.map(|(_, _, pane)| pane.clone()).collect();
            row.panes.sort();
        }
        self
    }
}
