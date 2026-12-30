//! `autos.json`: the rules, what they have already acted on, and what is waiting to be allowed.

use super::fact::Fact;
use super::rule::{Rule, builtins};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MOST_LOGGED: usize = 200;
const MOST_WAITING: usize = 50;
const MOST_RULES: usize = 200;
/// Longer than a pull request is searched for (docs/37 §2), so nothing still found is forgotten.
const KNOWN_FOR: i64 = 60 * 86_400;

/// Something a rule would do once somebody says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub id: String,
    pub rule: Rule,
    pub fact: Fact,
    pub at: i64,
}

impl Waiting {
    pub fn new(rule: &Rule, fact: &Fact) -> Self {
        Self {
            id: ulid::Ulid::generate().to_string(),
            rule: rule.clone(),
            fact: fact.clone(),
            at: kampr_auth::now(),
        }
    }
}

/// Something to be done that has to wait.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub id: String,
    pub rule: Rule,
    pub fact: Fact,
    pub at: i64,
    /// When it has been quiet for long enough.
    #[serde(default)]
    pub due: i64,
    /// Not before this, after its machine could not be reached.
    #[serde(default)]
    pub again: i64,
    /// Somebody has said to, or it has been started once: it is not asked about or counted again.
    #[serde(default)]
    pub asked: bool,
}

impl Queued {
    pub fn new(rule: &Rule, fact: &Fact) -> Self {
        Self {
            id: ulid::Ulid::generate().to_string(),
            rule: rule.clone(),
            fact: fact.clone(),
            at: kampr_auth::now(),
            due: 0,
            again: 0,
            asked: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Logged {
    pub at: i64,
    pub rule: String,
    pub name: String,
    pub title: String,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub paused: bool,
    pub rules: Vec<Rule>,
    pub waiting: Vec<Waiting>,
    pub queue: Vec<Queued>,
    pub log: VecDeque<Logged>,
    /// What has been acted on or was there before anybody was listening, and when it was last seen.
    known: BTreeMap<String, i64>,
    /// The accounts whose standing pull requests are in `known`.
    primed: BTreeSet<String>,
    spent: BTreeMap<String, (i64, u32)>,
}

pub struct Store {
    path: PathBuf,
    kept: Mutex<Kept>,
}

impl Kept {
    pub fn logs(&mut self, logged: Logged) {
        self.log.push_front(logged);
        self.log.truncate(MOST_LOGGED);
    }

    pub fn waits(&mut self, waiting: Waiting) {
        self.waiting.insert(0, waiting);
        self.waiting.truncate(MOST_WAITING);
    }

    pub fn taken(&mut self, id: &str) -> Result<Waiting, String> {
        let at = self.waiting.iter().position(|w| w.id == id);
        Ok(self.waiting.remove(at.ok_or("that is no longer waiting")?))
    }

    /// Takes one of today's runs, if any is left.
    pub fn spend(&mut self, rule: &Rule, now: i64) -> bool {
        let today = now.div_euclid(86_400);
        self.spent.retain(|_, (day, _)| *day == today);
        let (_, spent) = self.spent.entry(rule.id.clone()).or_insert((today, 0));
        let left = *spent < rule.most;
        *spent += u32::from(left);
        left
    }

    /// Those of `keys` that are new since the last time `account` was read.
    pub fn news(&mut self, account: &str, keys: &[String], now: i64) -> Vec<String> {
        let first = self.primed.insert(account.to_string());
        let mut news = Vec::new();
        for key in keys {
            if self.known.insert(key.clone(), now).is_none() && !first {
                news.push(key.clone());
            }
        }
        self.known.retain(|_, seen| *seen > now - KNOWN_FOR);
        news
    }

    /// What a rule has queued is done as the rule now is, or not at all.
    fn requeue(&mut self, rule: &Rule) {
        self.queue.retain(|held| held.rule.id != rule.id || rule.enabled);
        for held in self.queue.iter_mut().filter(|held| held.rule.id == rule.id) {
            held.rule = rule.clone();
        }
    }

    pub fn put(&mut self, rule: Rule) -> Result<(), String> {
        self.requeue(&rule);
        match self.rules.iter().position(|held| held.id == rule.id) {
            Some(at) => self.rules[at] = rule,
            None if self.rules.len() >= MOST_RULES => return Err(format!("at most {MOST_RULES} rules")),
            None => self.rules.push(rule),
        }
        Ok(())
    }
}

impl Store {
    pub fn open(state_dir: &Path) -> Self {
        let path = state_dir.join("autos.json");
        let mut kept: Kept = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                // Written over by the next change, and it is the operator's own work.
                let aside = path.with_extension("json.unread");
                tracing::error!(error = %e, kept = %aside.display(), "the automations could not be read");
                let _ = std::fs::rename(&path, aside);
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        for (at, rule) in builtins().into_iter().enumerate() {
            if !kept.rules.iter().any(|held| held.id == rule.id) {
                kept.rules.insert(at.min(kept.rules.len()), rule);
            }
        }
        Self {
            path,
            kept: Mutex::new(kept),
        }
    }

    pub fn read<T>(&self, read: impl FnOnce(&Kept) -> T) -> T {
        read(&self.kept.lock().unwrap())
    }

    /// Nothing is changed that could not be written down.
    pub fn change<T>(&self, change: impl FnOnce(&mut Kept) -> Result<T, String>) -> Result<T, String> {
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        let changed = change(&mut next)?;
        let staged = self.path.with_extension("json.tmp");
        serde_json::to_vec(&next)
            .map_err(std::io::Error::from)
            .and_then(|bytes| std::fs::write(&staged, bytes))
            .and_then(|()| std::fs::rename(&staged, &self.path))
            .map_err(|e| format!("cannot keep it: {e}"))?;
        *kept = next;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> Store {
        Store::open(dir)
    }

    #[test]
    fn what_an_account_already_had_is_not_news_and_nothing_is_news_twice() {
        let dir = tempfile::tempdir().unwrap();
        let news = |store: &Store, account: &str, keys: &[&str]| {
            let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
            store.change(|kept| Ok(kept.news(account, &keys, 5))).unwrap()
        };
        let kept = store(dir.path());
        assert!(news(&kept, "dana", &["a", "b"]).is_empty());
        assert_eq!(news(&kept, "dana", &["a", "c"]), ["c"]);
        assert!(news(&kept, "kim", &["d"]).is_empty());
        let kept = store(dir.path());
        assert_eq!(news(&kept, "dana", &["c", "b", "e"]), ["e"], "after a restart");
    }

    #[test]
    fn a_days_runs_are_counted_over_a_restart_and_begin_again_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let rule = Rule {
            most: 2,
            ..builtins().remove(0)
        };
        let spend = |store: &Store, now| store.change(|kept| Ok(kept.spend(&rule, now))).unwrap();
        let kept = store(dir.path());
        assert!(spend(&kept, 10));
        let kept = store(dir.path());
        assert!(spend(&kept, 20));
        assert!(!spend(&kept, 30));
        assert!(spend(&kept, 86_400));
    }

    #[test]
    fn rules_that_cannot_be_read_are_put_aside_rather_than_written_over() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("autos.json"), "{ half").unwrap();
        assert_eq!(store(dir.path()).read(|kept| kept.rules.len()), builtins().len());
        let aside = std::fs::read_to_string(dir.path().join("autos.json.unread")).unwrap();
        assert_eq!(aside, "{ half");
    }
}
