//! Whether a herdr pane's reported `scrollback_rows: 0` is a program hiding the ring behind it. herdr
//! counts no rows behind the alternate screen, and none behind a pane that has not filled its screen.
//! The count is as old as the node's last sweep while the rows arrive live, so a zero that a ring has
//! grown since says nothing until it has been counted again.

use kampr_core::wire::PaneEntry;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The rows a pane had before it was opened arrive in this long and are not it filling now.
const OPENS: Duration = Duration::from_secs(1);

/// Past the node's 3 s sweep and the way here: by now a zero that was only old has been corrected.
const COUNTED: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Ring {
    rows: u32,
    end: u32,
    opened: Option<Instant>,
    grew: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Hidden {
    rings: HashMap<String, Ring>,
}

impl Hidden {
    pub(super) fn opened(&mut self, pane: &str, now: Instant) {
        self.ring(pane).opened = Some(now);
    }

    pub(super) fn counted(&mut self, panes: &[PaneEntry]) {
        self.rings.retain(|id, _| panes.iter().any(|p| p.id == *id));
        for pane in panes {
            let ring = self.ring(&pane.id);
            if pane.scrollback_rows == 0 && ring.rows > 0 {
                ring.grew = None;
            }
            ring.rows = pane.scrollback_rows;
        }
    }

    pub(super) fn held(&mut self, pane: &str, end: u32, now: Instant) {
        let ring = self.ring(pane);
        if end > ring.end && ring.opened.is_some_and(|at| now - at >= OPENS) {
            ring.grew = Some(now);
        }
        ring.end = end;
    }

    pub(super) fn behind(&self, entry: &PaneEntry, now: Instant) -> bool {
        let grew = self.rings.get(&entry.id).and_then(|ring| ring.grew);
        entry.provider.is_none() && entry.scrollback_rows == 0 && grew.is_none_or(|at| now - at >= COUNTED)
    }

    fn ring(&mut self, pane: &str) -> &mut Ring {
        self.rings.entry(pane.to_string()).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(rows: u32) -> PaneEntry {
        serde_json::from_value(
            serde_json::json!({ "id": "p", "node_id": "n", "rows": 24, "scrollback_rows": rows }),
        )
        .expect("a pane")
    }

    #[test]
    fn a_zero_stands_until_the_ring_grows_and_again_once_it_has_been_counted() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut hidden = Hidden::default();
        hidden.opened("p", start);
        hidden.held("p", 40, at(300));
        assert!(
            hidden.behind(&counted(0), at(1500)),
            "the rows it was opened with"
        );

        hidden.held("p", 60, at(2000));
        hidden.counted(&[counted(0)]);
        assert!(!hidden.behind(&counted(0), at(2100)), "the same zero, said again");
        assert!(
            hidden.behind(&counted(0), at(7000)),
            "a pager opened before a sweep saw the rows"
        );

        hidden.held("p", 80, at(8000));
        hidden.counted(&[counted(80)]);
        assert!(!hidden.behind(&counted(80), at(20000)));
        hidden.counted(&[counted(0)]);
        assert!(
            hidden.behind(&counted(0), at(8100)),
            "a pager over rows that were counted"
        );

        hidden.held("p", 90, at(9000));
        assert!(
            !hidden.behind(&counted(0), at(9100)),
            "cleared, and filling again"
        );
    }
}
