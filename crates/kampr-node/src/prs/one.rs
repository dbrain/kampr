//! A branch's pull request for whoever asks (docs/37 §8): one read of it at a time, given to everybody.

use super::hub::{JUST_NOW, ask};
use super::{LOOK, ONE, choose};
use crate::state::Node;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

const FRESH: Duration = Duration::from_secs(30);
/// Every token tried. A client stops waiting a little after.
const TRIED_IN: Duration = Duration::from_secs(100);

struct Told {
    at: Instant,
    said: Result<Value, String>,
}

type Slot = Arc<tokio::sync::Mutex<Option<Told>>>;

#[derive(Default)]
pub struct Held(Mutex<HashMap<(String, String), Slot>>);

impl Held {
    fn slot(&self, repo: &str, branch: &str) -> Slot {
        let mut held = self.0.lock().unwrap();
        // One nobody is reading and nobody would be given again.
        held.retain(|_, slot| {
            let told = slot.try_lock();
            Arc::strong_count(slot) > 1
                || told.is_ok_and(|told| told.as_ref().is_some_and(|told| told.at.elapsed() < FRESH))
        });
        let key = (repo.to_lowercase(), branch.to_string());
        held.entry(key).or_default().clone()
    }
}

/// `repo` as a repository summary names it: `github.com/owner/name`.
pub async fn one(node: &Node, repo: &str, branch: &str, fresh: bool) -> Result<Value, String> {
    let parts: Vec<&str> = repo.split('/').collect();
    let (host, owner, name) = match parts[..] {
        [host, owner, name] if ![host, owner, name, branch.trim()].contains(&"") => (host, owner, name),
        _ => {
            return Err(format!(
                "{ONE} needs `name`, as github.com/owner/name, and a branch in `args`"
            ));
        }
    };
    let slot = node.prs.ones.slot(repo, branch);
    let mut told = slot.lock().await;
    if let Some(told) = told.as_ref() {
        let stands = match fresh || told.said.is_err() {
            true => JUST_NOW,
            false => FRESH,
        };
        if told.at.elapsed() < stands {
            return told.said.clone();
        }
    }
    let read = tried(node, [host, owner, name], branch, fresh);
    let said = tokio::time::timeout(TRIED_IN, read)
        .await
        .unwrap_or_else(|_| Err("GitHub was not read in time".into()));
    *told = Some(Told {
        at: Instant::now(),
        said: said.clone(),
    });
    said
}

async fn tried(node: &Node, repo: [&str; 3], branch: &str, fresh: bool) -> Result<Value, String> {
    let [host, owner, name] = repo;
    let tokens = node.prs.tokens(node, fresh).await;
    let mut first = None;
    for token in choose::readers(&tokens, host, owner)? {
        let args = json!([token.id, format!("{owner}/{name}"), branch]);
        match ask(node, &token.node, json!({ "op": LOOK, "args": args })).await {
            Ok(mut said) => return Ok(said["pull"].take()),
            Err(why) => {
                tracing::debug!(
                    machine = token.node,
                    why,
                    "a machine did not read a branch's pull request"
                );
                first.get_or_insert(why);
            }
        }
    }
    let why = first.unwrap_or_default();
    Err(format!("no login here could read {host}/{owner}/{name}: {why}"))
}
