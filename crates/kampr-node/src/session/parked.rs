use super::Session;

/// A client names a handful of panes; this only bounds one that names panes nobody has.
const MOST: usize = 256;

/// A watch refused because no node here had its pane yet. A client asks for its panes the moment
/// its socket is back, which after a restart is before the herd is, and it never asks again.
pub(super) struct Parked {
    pub scrollback: bool,
    pub conversation: bool,
    pub reflow: Option<u16>,
}

impl Session {
    pub(super) fn park(&mut self, pane: &str, watch: Parked) {
        if self.parked.len() < MOST {
            self.parked.insert(pane.to_string(), watch);
        }
    }

    pub(super) async fn watch_parked(&mut self) {
        if self.parked.is_empty() {
            return;
        }
        let herd = self.node.herd();
        let back: Vec<String> = self
            .parked
            .keys()
            .filter(|pane| herd.pane(self.upstream(pane).0).is_some())
            .cloned()
            .collect();
        for pane in back {
            if let Some(watch) = self.parked.remove(&pane) {
                self.watch(&pane, watch.scrollback, watch.conversation, watch.reflow)
                    .await;
            }
        }
    }
}
