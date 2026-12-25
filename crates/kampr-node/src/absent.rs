use crate::herd::HerdModel;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Longer than an update, a reboot or a daemon restarting takes to put the same sessions back.
const GRACE: Duration = Duration::from_secs(3600);

/// Which of the sessions something is remembered about have left the herd for good.
#[derive(Default)]
pub struct Absences(HashMap<String, Instant>);

impl Absences {
    pub fn gone<'a>(
        &mut self,
        model: &HerdModel,
        known: impl Iterator<Item = &'a String>,
        now: Instant,
    ) -> Vec<String> {
        let present: HashSet<&str> = model.panes.iter().map(|p| p.id.as_str()).collect();
        let mut missing = HashMap::new();
        let mut gone = Vec::new();
        for pane in known.filter(|p| !present.contains(p.as_str()) && judged(model, p)) {
            let since = self.0.get(pane).copied().unwrap_or(now);
            match now.duration_since(since) >= GRACE {
                true => gone.push(pane.clone()),
                false => {
                    missing.insert(pane.clone(), since);
                }
            }
        }
        self.0 = missing;
        gone
    }
}

/// Whether a session missing from the herd says anything: one on a machine that is away, or a herdr
/// pane while that herdr is down, is only out of sight.
fn judged(model: &HerdModel, pane: &str) -> bool {
    let Some((node, local)) = pane.split_once('/') else {
        return true;
    };
    let Some(node) = model.node(node) else {
        return false;
    };
    let ours = [
        kampr_native::PREFIX,
        kampr_native::FLEET_PREFIX,
        kampr_claude::provider::PREFIX,
        kampr_muffit::PREFIX,
    ];
    match ours.iter().any(|prefix| local.starts_with(prefix)) {
        true => node.is_reachable(),
        false => node.online,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn herd(node: serde_json::Value, panes: &[&str]) -> HerdModel {
        HerdModel {
            nodes: vec![serde_json::from_value(node).unwrap()],
            panes: panes
                .iter()
                .map(|id| serde_json::from_value(json!({ "id": id, "node_id": "n", "rows": 1 })).unwrap())
                .collect(),
        }
    }

    #[test]
    fn a_session_is_gone_an_hour_after_a_machine_that_is_there_stopped_listing_it() {
        let up = json!({ "id": "n", "name": "n", "kind": "peer", "online": true, "reachable": true });
        let no_herdr = json!({ "id": "n", "name": "n", "kind": "peer", "online": false, "reachable": true, "native": true });
        let away = json!({ "id": "n", "name": "n", "kind": "peer", "online": false, "reachable": false });
        let known = [
            "n/w1:p1".to_string(),
            "n/n:a".to_string(),
            "other/w1:p1".to_string(),
        ];
        let start = Instant::now();
        let hour = |n: u32| start + GRACE * n;
        for (node, want) in [
            (&up, vec!["n/w1:p1", "n/n:a"]),
            (&no_herdr, vec!["n/n:a"]),
            (&away, vec![]),
        ] {
            let mut absences = Absences::default();
            let model = herd(node.clone(), &[]);
            assert!(absences.gone(&model, known.iter(), start).is_empty());
            assert_eq!(absences.gone(&model, known.iter(), hour(1)), want, "{node}");
        }

        let mut absences = Absences::default();
        absences.gone(&herd(up.clone(), &[]), known.iter(), start);
        absences.gone(&herd(up.clone(), &["n/w1:p1", "n/n:a"]), known.iter(), hour(1));
        let back = absences.gone(&herd(up, &[]), known.iter(), hour(2));
        assert!(
            back.is_empty(),
            "an absence that ended counted towards the next: {back:?}"
        );
    }
}
