//! docs/36 §3: when each session was made, for the ones whose provider does not say.

use crate::absent::Absences;
use crate::herd::HerdModel;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub struct Created {
    path: PathBuf,
    first: BTreeMap<String, i64>,
    absences: Absences,
}

impl Created {
    pub fn open(state_dir: &Path) -> Self {
        let path = state_dir.join("created.json");
        let first = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            first,
            absences: Absences::default(),
        }
    }

    /// A session seen for the first time that last did something before now is at least that old.
    pub fn fill(&mut self, model: &mut HerdModel, now: i64) {
        let mut moved = false;
        for pane in model.panes.iter_mut().filter(|p| p.created_unix.is_none()) {
            let first = self.first.entry(pane.id.clone()).or_insert_with(|| {
                moved = true;
                let did = pane.updated_at.as_deref().and_then(unix);
                did.map_or(now, |did| did.min(now))
            });
            pane.created_unix = Some(*first);
        }
        for pane in self.absences.gone(model, self.first.keys(), Instant::now()) {
            self.first.remove(&pane);
            moved = true;
        }
        if moved && let Err(e) = self.save() {
            tracing::warn!(error = %e, "cannot keep when sessions were first seen");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let staged = self.path.with_extension("json.tmp");
        std::fs::write(&staged, serde_json::to_vec(&self.first)?)?;
        std::fs::rename(staged, &self.path)
    }
}

fn unix(at: &str) -> Option<i64> {
    OffsetDateTime::parse(at, &Rfc3339)
        .ok()
        .map(|at| at.unix_timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_session_nobody_dates_keeps_the_time_it_was_first_seen_over_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let round = |created: &mut Created, now: i64| -> Vec<Option<i64>> {
            let mut model = HerdModel::default();
            for pane in [
                json!({ "id": "n/w1:p1", "node_id": "n", "rows": 1 }),
                json!({ "id": "n/w1:p2", "node_id": "n", "rows": 1, "updated_at": "1970-01-01T00:01:00Z" }),
                json!({ "id": "n/w1:p3", "node_id": "n", "rows": 1, "updated_at": "2126-01-01T00:00:00Z" }),
                json!({ "id": "n/n:a", "node_id": "n", "rows": 1, "created_unix": 7 }),
            ] {
                model.panes.push(serde_json::from_value(pane).unwrap());
            }
            created.fill(&mut model, now);
            model.panes.iter().map(|p| p.created_unix).collect()
        };
        let want = [Some(1000), Some(60), Some(1000), Some(7)];
        let mut created = Created::open(dir.path());
        assert_eq!(round(&mut created, 1000), want);
        assert_eq!(round(&mut created, 2000), want);
        assert_eq!(round(&mut Created::open(dir.path()), 3000), want);
    }
}
