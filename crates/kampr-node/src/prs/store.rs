//! What the hub keeps about pull requests (docs/37 §4): how loud each repository is, and when each
//! pull request was last looked at.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MOST_SEEN: usize = 2000;
const MOST_NAMED: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Named,
    List,
    Muted,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    notify: BTreeMap<String, Level>,
    seen: BTreeMap<String, i64>,
}

pub struct Store {
    path: PathBuf,
    kept: Mutex<Kept>,
}

impl Store {
    pub fn open(state_dir: &Path) -> Self {
        let path = state_dir.join("prs.json");
        let kept = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            kept: Mutex::new(kept),
        }
    }

    pub fn notify(&self) -> BTreeMap<String, Level> {
        self.kept.lock().unwrap().notify.clone()
    }

    /// A repository's own setting, then its organisation's.
    pub fn level(&self, repo: &str) -> Level {
        let repo = repo.to_lowercase();
        let kept = self.kept.lock().unwrap();
        let org = repo.split('/').next().unwrap_or_default();
        let set = kept.notify.get(&repo).or_else(|| kept.notify.get(org));
        set.copied().unwrap_or(Level::Named)
    }

    pub fn seen(&self, url: &str) -> Option<i64> {
        self.kept.lock().unwrap().seen.get(url).copied()
    }

    pub fn set(&self, name: &str, level: Option<Level>) -> Result<(), String> {
        let name = name.trim().to_lowercase();
        let part = |p: &str| {
            !p.is_empty()
                && p.len() <= 100
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        if name.split('/').count() > 2 || !name.split('/').all(part) {
            return Err(format!("{name:?} is not a repository or an organisation"));
        }
        self.change(|kept| match level {
            Some(_) if kept.notify.len() >= MOST_NAMED && !kept.notify.contains_key(&name) => {
                Err(format!("at most {MOST_NAMED} repositories and organisations"))
            }
            Some(level) => {
                kept.notify.insert(name.clone(), level);
                Ok(())
            }
            None => {
                kept.notify.remove(&name);
                Ok(())
            }
        })
    }

    pub fn look(&self, urls: &[String], now: i64) -> Result<(), String> {
        if urls.is_empty() || urls.iter().any(|u| !u.starts_with("https://") || u.len() > 500) {
            return Err("prs.seen needs `args`, addresses of pull requests".into());
        }
        self.change(|kept| {
            kept.seen.extend(urls.iter().map(|url| (url.clone(), now)));
            if kept.seen.len() > MOST_SEEN {
                let mut times: Vec<i64> = kept.seen.values().copied().collect();
                times.sort_unstable();
                let oldest = times[times.len() - MOST_SEEN];
                kept.seen.retain(|_, at| *at >= oldest);
            }
            Ok(())
        })
    }

    fn change(&self, change: impl FnOnce(&mut Kept) -> Result<(), String>) -> Result<(), String> {
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        change(&mut next)?;
        let staged = self.path.with_extension("json.tmp");
        serde_json::to_vec(&next)
            .map_err(std::io::Error::from)
            .and_then(|bytes| std::fs::write(&staged, bytes))
            .and_then(|()| std::fs::rename(&staged, &self.path))
            .map_err(|e| format!("cannot keep it: {e}"))?;
        *kept = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repositorys_own_setting_wins_and_both_outlive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        assert_eq!(store.level("Work/Klaxon"), Level::Named);
        store.set("work", Some(Level::Muted)).unwrap();
        store.set("Work/Klaxon", Some(Level::List)).unwrap();
        store.look(&["https://x/1".into()], 7).unwrap();
        let store = Store::open(dir.path());
        assert_eq!(store.level("Work/Klaxon"), Level::List);
        assert_eq!(store.level("work/other"), Level::Muted);
        assert_eq!(store.seen("https://x/1"), Some(7));
        store.set("work/klaxon", None).unwrap();
        assert_eq!(store.level("work/klaxon"), Level::Muted);
        for bad in ["", "a/b/c", "a b", "/"] {
            assert!(store.set(bad, Some(Level::List)).is_err(), "{bad:?}");
        }
        assert!(store.look(&["javascript:x".into()], 7).is_err());
    }
}
