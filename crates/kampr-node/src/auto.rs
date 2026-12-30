//! Something happens, and something else is done about it (docs/38).

mod about;
mod act;
mod asks;
pub(crate) mod catalog;
pub(crate) mod fact;
mod herd;
mod pulls;
mod rule;
mod store;

use crate::herd::HerdModel;
use crate::manage::ManageOp;
use crate::state::Node;
use act::Stopped;
use fact::{Fact, put};
use kampr_core::wire::{ErrorCode, PaneEntry};
use kampr_push::{Action, Told};
use rule::Rule;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use store::{Logged, Store, Waiting};
use tokio::sync::watch;

pub const CAP: &str = "autos";
pub(crate) use rule::is_name as is_field;

const LIST: &str = "auto.list";
const ABOUT: &str = "auto.about";
const TRY: &str = "auto.try";
const RECENT: usize = 200;
const RUN: &str = "run";
const DISMISS: &str = "dismiss";
const GONE: &str = "that is no longer waiting";

/// Changes nothing, so a read-only device may send it.
pub fn reads(op: &str) -> bool {
    matches!(op, LIST | ABOUT | TRY)
}

pub fn is_op(op: &str) -> bool {
    reads(op)
        || matches!(
            op,
            "auto.set" | "auto.drop" | "auto.pause" | "auto.now" | "auto.run" | "auto.dismiss"
        )
}

pub struct Engine {
    store: Store,
    /// Moves when a rule does, for whoever works out who is in a standing set.
    changed: watch::Sender<u64>,
    recent: Mutex<VecDeque<Fact>>,
    /// The rules that have started something, by id. One for once is gone by the time its run ends, which
    /// can be before the log says it began.
    began: Mutex<HashMap<String, String>>,
    /// Sessions a rule typed into, until they next finish.
    prompted: Mutex<HashMap<String, String>>,
    /// Which notifications are up, by what they are about.
    told: Mutex<HashMap<String, Vec<String>>>,
}

fn tag(of: &str, about: &str) -> String {
    let mut hasher = DefaultHasher::new();
    (of, about).hash(&mut hasher);
    format!("{}.{:016x}", kampr_push::TAG_RULE, hasher.finish())
}

fn ran(outcome: Result<Option<String>, Stopped>) -> (&'static str, Option<String>, Option<String>) {
    match outcome {
        Ok(pane) => ("done", None, pane),
        Err(Stopped::Failed(why)) => ("failed", Some(why), None),
        Err(Stopped::Unknown(why)) => ("unknown", Some(why), None),
    }
}

impl Engine {
    pub fn open(state_dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            store: Store::open(state_dir),
            changed: watch::Sender::new(0),
            recent: Mutex::default(),
            began: Mutex::default(),
            prompted: Mutex::default(),
            told: Mutex::default(),
        })
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn moved(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Whether a pane belongs in the set a phone shows for `on` (docs/16).
    pub fn shows(&self, on: &str, model: &HerdModel, pane: &PaneEntry) -> bool {
        self.keeps(&self.traced(herd::of_pane(on, model, pane), pane))
    }

    pub fn shows_adoption(&self, model: &HerdModel, id: &str) -> bool {
        let of = |node: &'_ kampr_core::wire::NodeEntry| {
            let container = node
                .containers
                .iter()
                .find(|c| herd::container_id(node, c) == id)?;
            Some(herd::of_container(catalog::ADOPTION, node, container))
        };
        model
            .nodes
            .iter()
            .find_map(of)
            .is_some_and(|fact| self.keeps(&fact))
    }

    /// Whether anybody is told an agent waits on them. It waits all the same, and its card is in the app.
    pub fn shows_ask(&self, model: &HerdModel, approval: &kampr_core::wire::Approval) -> bool {
        self.keeps(&asks::of(approval, model))
    }

    fn keeps(&self, fact: &Fact) -> bool {
        let now = kampr_auth::now();
        self.store.read(|kept| {
            let live = kept
                .rules
                .iter()
                .filter(|r| r.enabled && !r.over(now) && (r.builtin || !kept.paused));
            live.into_iter()
                .any(|rule| rule.keeps(&fact.on) && rule.wants(fact))
        })
    }

    /// With the name of the rule that started it, if one did.
    fn traced(&self, mut fact: Fact, pane: &PaneEntry) -> Fact {
        let cohort = pane.fleet.as_ref().map(|run| run.cohort.as_str());
        let rule = match cohort.and_then(act::rule_of) {
            Some(id) => Some(self.began.lock().unwrap().get(id).cloned().unwrap_or_else(|| {
                self.store.read(|kept| {
                    let rules = kept.rules.iter().map(|r| (&r.id, &r.name));
                    let logged = kept.log.iter().map(|l| (&l.rule, &l.name));
                    let named = rules.chain(logged).find(|(held, _)| *held == id);
                    named.map_or_else(|| "a rule".to_string(), |(_, name)| name.clone())
                })
            })),
            None => self.prompted.lock().unwrap().get(&pane.id).cloned(),
        };
        put(&mut fact.fields, "rule", rule.as_deref());
        fact
    }

    fn happened(self: &Arc<Self>, node: &Arc<Node>, mut fact: Fact) {
        let herd = node.herd();
        if let Some(pane) = fact.pane.as_deref().and_then(|id| herd.pane(id)) {
            fact = self.traced(fact, pane);
            if fact.on == catalog::DONE {
                self.prompted.lock().unwrap().remove(&pane.id);
            }
        }
        {
            let mut recent = self.recent.lock().unwrap();
            recent.push_front(fact.clone());
            recent.truncate(RECENT);
        }
        let now = kampr_auth::now();
        let (rules, over) = self.store.read(|kept| {
            let live = kept
                .rules
                .iter()
                .filter(|r| r.enabled && (r.builtin || !kept.paused));
            let wanted: Vec<Rule> = live.filter(|r| !r.over(now) && r.wants(&fact)).cloned().collect();
            (wanted, kept.rules.iter().any(|r| r.over(now)))
        });
        if over {
            self.expire(now);
        }
        for rule in rules {
            self.begin(node, rule, &fact);
        }
    }

    fn expire(&self, now: i64) {
        let dropped = self.store.change(|kept| {
            kept.rules.retain(|rule| !rule.over(now));
            Ok(())
        });
        if let Err(why) = dropped {
            tracing::warn!(why, "an automation that has expired is still listed");
        }
        self.moved();
    }

    fn begin(self: &Arc<Self>, node: &Arc<Node>, rule: Rule, fact: &Fact) {
        if rule.does() && !rule.chains() && fact.fields.contains_key("rule") {
            return;
        }
        // A place in a standing set is all its notification is, and docs/16 sees to that.
        if !rule.does() && rule.keeps(&fact.on) {
            return;
        }
        let looked = fact
            .url
            .as_deref()
            .is_some_and(|url| node.prs.looked(url, fact.at));
        if !rule.does() && looked {
            return;
        }
        let now = kampr_auth::now();
        let waiting = rule.asks().then(|| Waiting {
            id: ulid::Ulid::generate().to_string(),
            rule: rule.clone(),
            fact: fact.clone(),
            at: now,
        });
        // Written down before anything starts, so a restart cannot do it twice.
        let may = self.store.change(|kept| {
            if rule.does() && !kept.spend(&rule, now) {
                let why = format!("it has already run {} times today", rule.most);
                kept.logs(logged(&rule, fact, "skipped", Some(why), None));
                return Ok(false);
            }
            if rule.once {
                kept.rules.retain(|held| held.id != rule.id);
            }
            if let Some(waiting) = &waiting {
                kept.waits(waiting.clone());
            }
            Ok(true)
        });
        match may {
            Ok(true) => {}
            Ok(false) => return,
            Err(why) => {
                tracing::error!(rule = %rule.name, why, "an automation was not started");
                return;
            }
        }
        if rule.once {
            self.moved();
        }
        let (engine, node, fact) = (self.clone(), node.clone(), fact.clone());
        tokio::spawn(async move {
            match waiting {
                Some(waiting) => engine.ask(&node, &waiting, None).await,
                None => drop(engine.carry(&node, &rule, &fact).await),
            }
        });
    }

    /// Tells every device what a rule would do, with the buttons that decide it.
    async fn ask(&self, node: &Arc<Node>, waiting: &Waiting, trouble: Option<&str>) {
        let (rule, fact) = (&waiting.rule, &waiting.fact);
        let does = act::said(rule, fact, &node.herd());
        let title = match trouble {
            Some(_) => format!("{} did not run", rule.name),
            None => format!("{}?", rule.name),
        };
        let body = match trouble {
            Some(why) => format!("{why}\n{does}"),
            None => format!("{}: {}\n{does}", fact.says, fact.title),
        };
        let key = |key: &str, label: &str| (key.to_string(), label.to_string());
        let choices = vec![
            key(RUN, if trouble.is_some() { "Try again" } else { "Run" }),
            key(DISMISS, "Not now"),
        ];
        let told = Told {
            tag: tag(&waiting.id, ""),
            title,
            body,
            pane: None,
            url: None,
            screen: Some("automations".into()),
            act: Some(Action::new(&waiting.id, choices)),
        };
        node.push
            .tell(node.auth.store(), &format!("rule:{}", rule.id), told)
            .await;
    }

    /// Does it, writes down how it went, and says so where the rule wants that or it went wrong.
    async fn carry(
        &self,
        node: &Arc<Node>,
        rule: &Rule,
        fact: &Fact,
    ) -> (&'static str, Option<String>, Option<String>) {
        if rule.does() {
            self.began
                .lock()
                .unwrap()
                .insert(rule.id.clone(), rule.name.clone());
        }
        let (outcome, why, pane) = ran(act::done(node, rule, fact).await);
        if outcome == "done" {
            let into = rule.acts.iter().filter_map(|act| match act {
                rule::Act::Prompt { pane, .. } => Some((pane.clone(), rule.name.clone())),
                _ => None,
            });
            self.prompted.lock().unwrap().extend(into);
        }
        // What did not start may be started again, which is not so of what nobody can speak for.
        let again = (outcome == "failed").then(|| Waiting {
            id: ulid::Ulid::generate().to_string(),
            rule: rule.clone(),
            fact: fact.clone(),
            at: kampr_auth::now(),
        });
        let kept = self.store.change(|kept| {
            kept.logs(logged(rule, fact, outcome, why.clone(), pane.clone()));
            if let Some(again) = &again {
                kept.waits(again.clone());
            }
            Ok(())
        });
        if let Err(why) = kept {
            tracing::warn!(rule = %rule.name, why, "what an automation did was not written down");
        }
        match (&again, outcome) {
            (Some(again), _) => self.ask(node, again, why.as_deref()).await,
            (_, "unknown") => {
                let title = format!("{} may not have run", rule.name);
                self.tell(node, rule, fact, title, why.clone().unwrap_or_default(), None)
                    .await;
            }
            _ if rule.tells() && rule.does() => {
                let title = format!("{}: started", rule.name);
                self.tell(node, rule, fact, title, fact.title.clone(), pane.clone())
                    .await;
            }
            _ if rule.tells() => {
                self.tell(
                    node,
                    rule,
                    fact,
                    fact.says.clone(),
                    fact.title.clone(),
                    fact.pane.clone(),
                )
                .await;
            }
            _ => {}
        }
        (outcome, why, pane)
    }

    async fn tell(
        &self,
        node: &Arc<Node>,
        rule: &Rule,
        fact: &Fact,
        title: String,
        body: String,
        pane: Option<String>,
    ) {
        let tag = tag(&rule.id, &fact.about);
        {
            let mut told = self.told.lock().unwrap();
            let up = told.entry(fact.about.clone()).or_default();
            if !up.contains(&tag) {
                up.push(tag.clone());
            }
        }
        let told = Told {
            tag,
            title,
            body,
            url: fact.url.clone().filter(|_| pane.is_none()),
            pane,
            screen: Some("automations".into()),
            act: None,
        };
        node.push
            .tell(node.auth.store(), &format!("rule:{}", rule.id), told)
            .await;
    }

    /// Takes down what was said about something somebody has since looked at.
    pub fn looked(&self, node: &Node, abouts: &[String]) {
        let up: Vec<String> = {
            let mut told = self.told.lock().unwrap();
            abouts
                .iter()
                .filter_map(|about| told.remove(about))
                .flatten()
                .collect()
        };
        if up.is_empty() {
            return;
        }
        let (push, store) = (node.push.clone(), node.auth.store().clone());
        tokio::spawn(async move {
            for tag in up {
                push.untell(&store, tag).await;
            }
        });
    }

    /// What scripts have called their fields, by what they fired lately and the rules written for them.
    fn given(&self) -> Vec<String> {
        let known = catalog::Trigger::named(catalog::FIRE).expect("a trigger");
        let recent = self.recent.lock().unwrap();
        let fired = recent.iter().filter(|fact| fact.on == catalog::FIRE);
        let mut given: Vec<String> = fired.flat_map(|fact| fact.fields.keys().cloned()).collect();
        self.store.read(|kept| {
            let rules = kept
                .rules
                .iter()
                .filter(|r| r.on.iter().any(|on| on == catalog::FIRE));
            given.extend(rules.flat_map(|r| r.when.iter().map(|cond| cond.field.clone())));
        });
        given.retain(|name| !known.has(name));
        given.sort();
        given.dedup();
        given
    }

    fn list(&self, herd: &HerdModel) -> Value {
        let given = self.given();
        let fills = catalog::FILLS.iter().map(|name| name.to_string());
        let fills: Vec<String> = fills.chain(given.iter().cloned()).collect();
        let now = kampr_auth::now();
        self.store.read(|kept| {
            let rules: Vec<&Rule> = kept.rules.iter().filter(|r| !r.over(now)).collect();
            let waiting = kept.waiting.iter().map(|w| {
                let mut said = json!({
                    "id": w.id, "rule": w.rule.id, "name": w.rule.name, "at": w.at,
                    "title": w.fact.title, "says": w.fact.says, "does": act::said(&w.rule, &w.fact, herd),
                });
                for (name, value) in [("url", &w.fact.url), ("pane", &w.fact.pane)] {
                    if let Some(value) = value {
                        said[name] = json!(value);
                    }
                }
                said
            });
            json!({
                "paused": kept.paused, "triggers": catalog::triggers(&given), "actions": catalog::actions(),
                "fills": fills, "rules": rules, "waiting": waiting.collect::<Vec<_>>(), "log": kept.log,
            })
        })
    }

    fn taken(&self, id: &str) -> Result<Waiting, String> {
        self.store.change(|kept| {
            let at = kept.waiting.iter().position(|w| w.id == id).ok_or(GONE)?;
            Ok(kept.waiting.remove(at))
        })
    }

    /// A press on something waiting, from the list or a notification. Whoever is first has it.
    pub(crate) async fn press(
        self: &Arc<Self>,
        node: &Arc<Node>,
        id: &str,
        key: &str,
    ) -> Result<Option<String>, String> {
        if !matches!(key, RUN | DISMISS) {
            return Err(format!("{key:?} is not something to do with it"));
        }
        let waiting = self.taken(id)?;
        node.push.untell(node.auth.store(), tag(id, "")).await;
        if key == DISMISS {
            let logged = logged(&waiting.rule, &waiting.fact, "dismissed", None, None);
            return self.store.change(|kept| {
                kept.logs(logged);
                Ok(None)
            });
        }
        match self.carry(node, &waiting.rule, &waiting.fact).await {
            ("done", _, pane) => Ok(pane),
            (_, why, _) => Err(why.unwrap_or_default()),
        }
    }

    #[cfg(test)]
    pub fn switched(&self, id: &str, enabled: bool) {
        let held = self
            .store
            .read(|kept| kept.rules.iter().find(|r| r.id == id).cloned());
        let rule = Rule {
            enabled,
            ..held.expect("a rule")
        };
        self.set(&json!(rule)).expect("a rule kept");
    }

    fn set(&self, rule: &Value) -> Result<String, String> {
        let mut rule: Rule = serde_json::from_value(rule.clone()).map_err(|e| format!("not a rule: {e}"))?;
        rule.check()?;
        if rule.over(kampr_auth::now()) {
            return Err("it would be over before it began".into());
        }
        let id = self.store.change(|kept| {
            match kept.rules.iter().find(|held| held.id == rule.id) {
                Some(held) => rule.builtin = held.builtin,
                None if rule.id.is_empty() => {
                    rule.id = ulid::Ulid::generate().to_string();
                    rule.builtin = false;
                }
                None => return Err("that rule is gone".into()),
            }
            kept.put(rule.clone())?;
            Ok(rule.id.clone())
        })?;
        self.moved();
        Ok(id)
    }

    fn drop_rule(&self, id: &str) -> Result<(), String> {
        self.store.change(|kept| {
            let held = kept
                .rules
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or("that rule is gone")?;
            match held.builtin {
                true => held.enabled = false,
                false => kept.rules.retain(|r| r.id != id),
            }
            Ok(())
        })?;
        self.moved();
        Ok(())
    }

    async fn would(&self, node: &Arc<Node>, rule: &Value) -> Result<Vec<Value>, String> {
        let rule: Rule = serde_json::from_value(rule.clone()).map_err(|e| format!("not a rule: {e}"))?;
        rule.check()?;
        let mut facts: Vec<Fact> = self.recent.lock().unwrap().iter().cloned().collect();
        for (_, held) in node.prs.happened(&node.herd()).await {
            facts.extend(
                held.into_iter()
                    .filter(|f| !facts.iter().any(|seen| seen.key == f.key))
                    .collect::<Vec<_>>(),
            );
        }
        facts.retain(|fact| rule.wants(fact));
        facts.sort_by_key(|fact| std::cmp::Reverse(fact.at));
        let herd = node.herd();
        let told = facts.iter().take(50).map(|fact| {
            json!({ "title": format!("{}: {}", fact.says, fact.title), "at": fact.at, "does": act::said(&rule, fact, &herd) })
        });
        Ok(told.collect())
    }
}

fn logged(rule: &Rule, fact: &Fact, outcome: &str, why: Option<String>, pane: Option<String>) -> Logged {
    Logged {
        at: kampr_auth::now(),
        rule: rule.id.clone(),
        name: rule.name.clone(),
        title: format!("{}: {}", fact.says, fact.title),
        outcome: outcome.into(),
        why,
        pane: pane.or_else(|| fact.pane.clone()),
        url: fact.url.clone(),
    }
}

async fn run(node: &Arc<Node>, op: &ManageOp) -> Result<Value, String> {
    let engine = &node.auto;
    let id = op.id.as_deref().unwrap_or_default();
    let key = op.key.as_deref().unwrap_or_default();
    let rule = op.rule.as_ref().unwrap_or(&Value::Null);
    let pane = |pane: Option<String>| pane.map_or_else(|| json!({}), |pane| json!({ "pane": pane }));
    match op.op.as_str() {
        LIST => Ok(json!({ "autos": engine.list(&node.herd()) })),
        ABOUT => {
            let about = about::about(node, key).await.ok_or("that is not here any more")?;
            let rules: Vec<String> = engine.store.read(|kept| {
                let may = kept
                    .rules
                    .iter()
                    .filter(|r| r.may_want(about.source, &about.fact));
                may.map(|r| r.id.clone()).collect()
            });
            Ok(json!({ "about": {
                "source": about.source, "title": about.title(), "fields": about.fields(), "rules": rules,
            } }))
        }
        TRY => Ok(json!({ "would": engine.would(node, rule).await? })),
        "auto.set" => Ok(json!({ "id": engine.set(rule)? })),
        "auto.drop" => engine.drop_rule(id).map(|()| json!({})),
        "auto.pause" => {
            let paused = match op.mode.as_deref() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("auto.pause needs `mode`, on or off".into()),
            };
            engine.store.change(|kept| {
                kept.paused = paused;
                Ok(())
            })?;
            engine.moved();
            Ok(json!({}))
        }
        "auto.now" => {
            let rule = match op.id.as_deref() {
                Some(id) => {
                    let held = engine
                        .store
                        .read(|kept| kept.rules.iter().find(|r| r.id == id).cloned());
                    held.ok_or("that rule is gone")?
                }
                None => serde_json::from_value(rule.clone()).map_err(|e| format!("not a rule: {e}"))?,
            };
            rule.check()?;
            if !rule.does() {
                return Err("that rule only notifies".into());
            }
            let fact = about::about(node, key)
                .await
                .ok_or("that is not here any more")?
                .now(rule.on.first());
            match engine.carry(node, &rule, &fact).await {
                ("done", _, started) => Ok(pane(started)),
                (_, why, _) => Err(why.unwrap_or_default()),
            }
        }
        "auto.run" => engine.press(node, id, RUN).await.map(pane),
        "auto.dismiss" => engine.press(node, id, DISMISS).await.map(pane),
        other => Err(format!("{other} is not something automations do")),
    }
}

pub(crate) async fn served(
    node: &Arc<Node>,
    op: &ManageOp,
    raw: Value,
) -> Result<Value, (ErrorCode, String)> {
    if let Some(target) = op.node.as_deref().filter(|target| node.route(target).is_none()) {
        return crate::session::managing::relayed(node, target, raw).await;
    }
    let mut ack = run(node, op).await.map_err(|why| (ErrorCode::BadRequest, why))?;
    ack["t"] = json!("managed");
    ack["op"] = json!(op.op);
    ack["ok"] = json!(true);
    Ok(ack)
}

/// Watches the herd for as long as there is a node.
pub(crate) async fn follow(weak: Weak<Node>) {
    let Some((mut herd, mut asked)) = weak
        .upgrade()
        .map(|node| (node.subscribe_herd(), node.approvals.subscribe()))
    else {
        return;
    };
    let mut asking = std::collections::HashSet::new();
    let mut watch = herd::Watch::new();
    loop {
        let due = watch.due();
        tokio::select! {
            moved = herd.changed() => if moved.is_err() { return },
            moved = asked.changed() => if moved.is_err() { return },
            () = async { tokio::time::sleep_until(due.expect("guarded")).await }, if due.is_some() => {}
        }
        let model = herd.borrow_and_update().clone();
        let mut facts = watch.moved(&model, tokio::time::Instant::now());
        let Some(node) = weak.upgrade() else { return };
        let pending = node.approvals.pending(kampr_auth::now());
        facts.extend(asks::news(&mut asking, &pending, &model));
        for fact in facts {
            node.auto.happened(&node, fact);
        }
    }
}

pub(crate) use pulls::follow as follow_pulls;
