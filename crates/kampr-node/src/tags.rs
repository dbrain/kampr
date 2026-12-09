//! Tags on panes (docs/30 §4), kept by the node for every kind of pane, herdr's included, by global
//! pane id: a node serving several herdr sessions has a `w1:p1` in each.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const LONGEST: usize = 32;
const MOST: usize = 16;
const UNSEEN_SECS: u64 = 7 * 86_400;
/// Seen is a week's question, so it is written down at most this often.
const SEEN_EVERY_SECS: u64 = 3_600;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Tagged {
    tags: Vec<String>,
    seen_unix: u64,
}

pub struct Tags {
    path: PathBuf,
    panes: Mutex<BTreeMap<String, Tagged>>,
    changed: watch::Sender<u64>,
}

impl Tags {
    pub fn open(state_dir: &Path) -> Arc<Self> {
        let path = state_dir.join("tags.json");
        let panes = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Arc::new(Self {
            path,
            panes: Mutex::new(panes),
            changed: watch::Sender::new(0),
        })
    }

    pub fn of(&self, pane: &str) -> Vec<String> {
        self.panes
            .lock()
            .unwrap()
            .get(pane)
            .map(|t| t.tags.clone())
            .unwrap_or_default()
    }

    pub fn set(&self, pane: &str, tags: Vec<String>) -> std::io::Result<()> {
        let mut panes = self.panes.lock().unwrap();
        match tags.is_empty() {
            true => panes.remove(pane),
            false => panes.insert(
                pane.to_string(),
                Tagged {
                    tags,
                    seen_unix: kampr_auth::now() as u64,
                },
            ),
        };
        self.save(&panes)?;
        drop(panes);
        self.changed.send_modify(|n| *n += 1);
        Ok(())
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// `judged` says whether a pane missing from `present` is really gone: a herd rebuilt while
    /// herdr is down has none of herdr's panes, and that is not a week of them unseen.
    pub fn seen(&self, present: &HashSet<String>, judged: impl Fn(&str) -> bool) {
        let now = kampr_auth::now() as u64;
        let mut panes = self.panes.lock().unwrap();
        let mut moved = false;
        panes.retain(|pane, tagged| {
            if present.contains(pane) {
                if now.saturating_sub(tagged.seen_unix) >= SEEN_EVERY_SECS {
                    tagged.seen_unix = now;
                    moved = true;
                }
                return true;
            }
            let gone = judged(pane) && now.saturating_sub(tagged.seen_unix) > UNSEEN_SECS;
            moved |= gone;
            !gone
        });
        if moved && let Err(e) = self.save(&panes) {
            tracing::warn!(error = %e, "cannot keep the pane tags");
        }
    }

    fn save(&self, panes: &BTreeMap<String, Tagged>) -> std::io::Result<()> {
        let staged = self.path.with_extension("json.tmp");
        std::fs::write(&staged, serde_json::to_vec(panes)?)?;
        std::fs::rename(staged, &self.path)
    }
}

/// Lowercase letters, digits, `-`, `_` and `.`, each at most 32 long and 16 to a pane.
pub fn checked(tags: &[String]) -> Result<Vec<String>, String> {
    let mut kept: Vec<String> = Vec::new();
    for tag in tags {
        let valid = !tag.is_empty()
            && tag.len() <= LONGEST
            && tag
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
        if !valid {
            return Err(format!(
                "{tag:?} is not a tag: lowercase letters, digits, - _ and ., at most {LONGEST} long"
            ));
        }
        if !kept.contains(tag) {
            kept.push(tag.clone());
        }
    }
    if kept.len() > MOST {
        return Err(format!("a pane carries at most {MOST} tags"));
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aged(dir: &Path, pane: &str, days: u64) -> Arc<Tags> {
        let seen = kampr_auth::now() as u64 - days * 86_400;
        let stored = json(pane, seen);
        std::fs::write(dir.join("tags.json"), stored).unwrap();
        Tags::open(dir)
    }

    fn json(pane: &str, seen: u64) -> String {
        serde_json::json!({ pane: { "tags": ["a"], "seen_unix": seen } }).to_string()
    }

    #[test]
    fn a_pane_unseen_for_a_week_loses_its_tags_unless_its_absence_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let tags = aged(dir.path(), "n/w1:p1", 8);
        tags.seen(&HashSet::new(), |_| false);
        assert_eq!(tags.of("n/w1:p1"), ["a"]);
        tags.seen(&HashSet::new(), |_| true);
        assert!(tags.of("n/w1:p1").is_empty());
        assert!(Tags::open(dir.path()).of("n/w1:p1").is_empty());

        let tags = aged(dir.path(), "n/w1:p1", 6);
        tags.seen(&HashSet::new(), |_| true);
        assert_eq!(tags.of("n/w1:p1"), ["a"]);
    }

    #[test]
    fn a_tag_is_short_lowercase_and_plain() {
        let ok = |t: &[&str]| checked(&t.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            ok(&["deploy", "db.v2", "a_b-c", "deploy"]).unwrap(),
            ["deploy", "db.v2", "a_b-c"]
        );
        for bad in ["Deploy", "a b", "", "é"] {
            assert!(ok(&[bad]).is_err(), "{bad}");
        }
        assert!(ok(&[&"x".repeat(33)]).is_err());
        let many: Vec<String> = (0..17).map(|n| format!("t{n}")).collect();
        assert!(checked(&many).is_err());
    }
}
