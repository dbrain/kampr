//! What a rule is to do and has not yet: waiting for quiet, for its turn, or for a machine to be back
//! (docs/38 §4).

use super::act::{self, targets};
use super::going::Going;
use super::rule::Rule;
use super::still::still;
use super::store::{Kept, Queued, Waiting};
use super::{Engine, Went, logged, tag};
use crate::herd::HerdModel;
use crate::state::Node;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How long something is kept for a machine that is offline.
const KEPT_FOR: i64 = 86_400;
/// A machine the herd says is there and that could not be reached is tried again after this.
const AGAIN_IN: i64 = 30;
/// A hub that has just started has not heard from every machine it knows.
const HEARS_IN: Duration = Duration::from_secs(60);
const MOST_QUEUED: usize = 200;

const WAIT: &str = "wait";
const TURN: &str = "turn";
pub const OFFLINE: &str = "offline";
const PAUSED: &str = "paused";

enum Stands {
    Go,
    Not { why: &'static str, on: Option<String> },
    GivenUp(String),
}

enum Taken {
    Nothing,
    Ask(Waiting),
    GaveUp(Waiting, String),
    Carry(Queued),
}

fn not(why: &'static str) -> Stands {
    Stands::Not { why, on: None }
}

impl Engine {
    fn stands(&self, kept: &Kept, held: &Queued, herd: &HerdModel, going: &Going, now: i64) -> Stands {
        let rule = &held.rule;
        if kept.paused && !rule.builtin && !held.asked {
            return not(PAUSED);
        }
        if held.due > now {
            return not(WAIT);
        }
        if !rule.does() || (rule.asks() && !held.asked) {
            return Stands::Go;
        }
        for id in targets(rule) {
            let machine = herd.node(id);
            if machine.is_some_and(|m| m.is_serving()) && held.again <= now {
                continue;
            }
            let name = machine.map_or_else(|| id.to_string(), |m| m.name.clone());
            if machine.is_none() && self.opened.elapsed() >= HEARS_IN {
                return Stands::GivenUp(format!("no machine in the herd is {name}"));
            }
            if now - held.at >= KEPT_FOR {
                return Stands::GivenUp(format!("{name} has been offline for a day"));
            }
            return Stands::Not {
                why: OFFLINE,
                on: Some(name),
            };
        }
        match rule.at_once as usize {
            0 => Stands::Go,
            most if going.of(&rule.id, herd) < most => Stands::Go,
            _ => not(TURN),
        }
    }

    pub(super) fn queues(&self, rule: &Rule, fact: &super::Fact) {
        let now = kampr_auth::now();
        let due = match rule.wait {
            0 => 0,
            wait => now + i64::from(wait),
        };
        let kept = self.store.change(|kept| {
            let same = kept
                .queue
                .iter_mut()
                .find(|q| q.due > now && !q.asked && q.rule.id == rule.id && q.fact.about == fact.about);
            if let Some(same) = same {
                (same.fact, same.due) = (fact.clone(), due);
                return Ok(());
            }
            if kept.queue.len() >= MOST_QUEUED {
                let why = format!("{MOST_QUEUED} things are already queued");
                kept.logs(logged(rule, fact, "skipped", Some(why), None));
                return Ok(());
            }
            kept.queue.push(Queued {
                due,
                ..Queued::new(rule, fact)
            });
            Ok(())
        });
        if let Err(why) = kept {
            tracing::error!(rule = %rule.name, why, "an automation was not queued");
        }
        self.stirred.notify_one();
    }

    /// Starts everything that can go.
    pub(super) fn pump(self: &Arc<Self>, node: &Arc<Node>) {
        loop {
            let herd = node.herd();
            // Held throughout, so two cannot both be next.
            let mut going = self.going.lock().unwrap();
            going.look(&herd, Instant::now());
            let now = kampr_auth::now();
            let next = self.store.read(|kept| {
                let mut each = kept.queue.iter();
                each.find(|q| !matches!(self.stands(kept, q, &herd, &going, now), Stands::Not { .. }))
                    .map(|q| q.id.clone())
            });
            let Some(id) = next else { return };
            let taken = self
                .store
                .change(|kept| Ok(self.take(kept, &id, &herd, &going, now)));
            let (engine, node) = (self.clone(), node.clone());
            match taken {
                Ok(Taken::Nothing) => {}
                Ok(Taken::Ask(waiting)) => {
                    tokio::spawn(async move { engine.ask(&node, &waiting, None).await });
                }
                Ok(Taken::GaveUp(waiting, why)) => {
                    tokio::spawn(async move { engine.ask(&node, &waiting, Some(&why)).await });
                }
                Ok(Taken::Carry(held)) => {
                    let ticket = held.rule.does().then(|| going.start(&held.rule.id));
                    tokio::spawn(async move { engine.carry(&node, &held, ticket).await });
                }
                Err(why) => {
                    tracing::error!(why, "an automation was not started");
                    return;
                }
            }
        }
    }

    fn take(&self, kept: &mut Kept, id: &str, herd: &HerdModel, going: &Going, now: i64) -> Taken {
        let Some(at) = kept.queue.iter().position(|q| q.id == id) else {
            return Taken::Nothing;
        };
        let stands = self.stands(kept, &kept.queue[at], herd, going, now);
        let held = kept.queue.remove(at);
        let (rule, fact) = (&held.rule, &held.fact);
        if !held.asked && rule.wait > 0 && !still(fact, herd) {
            let why = "it was over before the wait was".to_string();
            kept.logs(logged(rule, fact, "skipped", Some(why), None));
            return Taken::Nothing;
        }
        if !held.asked && rule.does() && !kept.spend(rule, now) {
            let why = format!("it has already run {} times today", rule.most);
            kept.logs(logged(rule, fact, "skipped", Some(why), None));
            return Taken::Nothing;
        }
        if rule.once {
            kept.rules.retain(|other| other.id != rule.id);
            kept.queue.retain(|other| other.rule.id != rule.id || other.asked);
        }
        let waiting = Waiting::new(rule, fact);
        match stands {
            Stands::GivenUp(why) => {
                kept.logs(logged(rule, fact, "failed", Some(why.clone()), None));
                kept.waits(waiting.clone());
                Taken::GaveUp(waiting, why)
            }
            _ if rule.asks() && !held.asked => {
                kept.waits(waiting.clone());
                Taken::Ask(waiting)
            }
            _ => Taken::Carry(held),
        }
    }

    /// Back in the queue, for a machine that went away as it was asked.
    pub(super) fn returns(&self, held: &Queued, herd: &HerdModel) -> Result<(), String> {
        let known = targets(&held.rule).any(|id| herd.node(id).is_none_or(|m| !m.is_serving()));
        let again = Queued {
            asked: true,
            due: 0,
            again: if known { 0 } else { kampr_auth::now() + AGAIN_IN },
            ..held.clone()
        };
        self.store.change(|kept| {
            kept.queue.insert(0, again);
            Ok(())
        })
    }

    /// Somebody said to do it now: something waiting to be allowed, or something queued, which goes out of
    /// turn.
    pub(super) async fn hurried(self: &Arc<Self>, node: &Arc<Node>, id: &str) -> Result<Went, String> {
        let herd = node.herd();
        let (held, ticket) = {
            let mut going = self.going.lock().unwrap();
            going.look(&herd, Instant::now());
            let now = kampr_auth::now();
            let went = self.store.change(|kept| {
                let queued = kept.queue.iter().position(|q| q.id == id);
                let mut held = match queued {
                    Some(at) => {
                        let mut held = kept.queue.remove(at);
                        (held.due, held.again, held.rule.at_once) = (0, 0, 0);
                        held
                    }
                    None => {
                        let waiting = kept.taken(id)?;
                        Queued::new(&waiting.rule, &waiting.fact)
                    }
                };
                held.asked = true;
                if let Stands::Not { why, .. } = self.stands(kept, &held, &herd, &going, now) {
                    kept.queue.insert(queued.unwrap_or(kept.queue.len()), held);
                    return Ok(Err(why));
                }
                Ok(Ok(held))
            })?;
            match went {
                Err(why) => return Ok(Went::Queued(why)),
                Ok(held) => {
                    let ticket = going.start(&held.rule.id);
                    (held, ticket)
                }
            }
        };
        self.carry(node, &held, Some(ticket)).await
    }

    /// When the queue is to be looked at again though nothing moved.
    pub(super) fn due(&self) -> Option<Instant> {
        let (now, at) = (kampr_auth::now(), Instant::now());
        let (clock, held) = self.store.read(|kept| {
            let each = kept.queue.iter();
            let times = each.flat_map(|q| [q.due, q.again, q.at + KEPT_FOR]);
            (times.filter(|t| *t > now).min(), !kept.queue.is_empty())
        });
        if !held {
            return None;
        }
        let clock = clock.map(|t| at + Duration::from_secs((t - now).unsigned_abs()));
        let going = self.going.lock().unwrap().due(at);
        let heard = Some(self.opened + HEARS_IN).filter(|t| *t > at);
        [clock, going, heard].into_iter().flatten().min()
    }

    pub(super) fn queued(&self, kept: &Kept, herd: &HerdModel, going: &Going) -> Vec<Value> {
        let now = kampr_auth::now();
        let each = kept.queue.iter().map(|q| {
            let mut said = json!({
                "id": q.id, "rule": q.rule.id, "name": q.rule.name, "at": q.at, "title": q.fact.title,
                "says": q.fact.says, "does": act::said(&q.rule, &q.fact, herd), "why": TURN,
            });
            if let Stands::Not { why, on } = self.stands(kept, q, herd, going, now) {
                said["why"] = json!(why);
                let due = (why == WAIT).then_some(q.due);
                for (name, value) in [("on", json!(on)), ("due", json!(due))] {
                    if !value.is_null() {
                        said[name] = value;
                    }
                }
            }
            for (name, value) in [("url", &q.fact.url), ("pane", &q.fact.pane)] {
                if let Some(value) = value {
                    said[name] = json!(value);
                }
            }
            said
        });
        each.collect()
    }

    /// Drops something waiting or queued.
    pub(super) async fn dismissed(&self, node: &Arc<Node>, id: &str) -> Result<Went, String> {
        self.store.change(|kept| {
            let (rule, fact) = match kept.queue.iter().position(|q| q.id == id) {
                Some(at) => {
                    let held = kept.queue.remove(at);
                    (held.rule, held.fact)
                }
                None => {
                    let waiting = kept.taken(id)?;
                    (waiting.rule, waiting.fact)
                }
            };
            kept.logs(logged(&rule, &fact, "dismissed", None, None));
            Ok(())
        })?;
        node.push.untell(node.auth.store(), tag(id, "")).await;
        Ok(Went::Done(None))
    }
}

#[cfg(test)]
mod tests;
