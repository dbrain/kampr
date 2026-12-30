//! The last answer of each herd, kept on this desk, less what has been opened here since.

use super::words::cleaned;
use crate::kept::Kept;
use kampr_client::PullList;
use std::collections::HashMap;
use std::path::Path;

pub struct Held {
    kept: Kept<PullList>,
    /// What was opened here and how new it was then, for an answer that was on its way.
    seen: HashMap<String, i64>,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            kept: Kept::new("pulls.json"),
            seen: HashMap::new(),
        }
    }
}

impl Held {
    pub fn load(&mut self, config_dir: &Path) {
        self.kept.load(config_dir);
    }

    pub fn save(&self, config_dir: &Path) -> std::io::Result<()> {
        self.kept.save(config_dir)
    }

    pub fn of(&self, herd: &str) -> Option<PullList> {
        self.kept.of(herd).cloned()
    }

    pub fn take(&mut self, herd: &str, list: PullList) {
        let mut list = cleaned(list);
        self.settle(&mut list);
        self.kept.keep(herd, list);
    }

    pub fn opened(&mut self, herd: &str, url: &str) {
        let Some(mut list) = self.of(herd) else { return };
        let newest = list.prs.iter().filter(|p| p.url == url).map(|p| p.updated).max();
        self.seen.extend(newest.map(|at| (url.to_string(), at)));
        self.settle(&mut list);
        self.kept.keep(herd, list);
    }

    pub fn unseen(&mut self, url: &str) {
        self.seen.remove(url);
    }

    fn settle(&self, list: &mut PullList) {
        let seen = |url: &str, updated: i64| self.seen.get(url).is_some_and(|at| *at >= updated);
        for pull in list.prs.iter_mut().filter(|p| seen(&p.url, p.updated)) {
            pull.loud = false;
        }
        list.prs
            .retain(|p| p.group != "changed" || !seen(&p.url, p.updated));
    }
}
