use kampr_client::HistoryEntry;
use kampr_core::wire::PaneEntry;

/// A session this agent started: still in the herd, or gone from it into its machine's history.
pub enum Run {
    Live(Box<PaneEntry>),
    Ended(Box<HistoryEntry>),
}

impl Run {
    pub fn id(&self) -> &str {
        match self {
            Self::Live(pane) => &pane.id,
            Self::Ended(entry) => &entry.id,
        }
    }

    pub fn node_id(&self) -> &str {
        match self {
            Self::Live(pane) => &pane.node_id,
            Self::Ended(entry) => &entry.node_id,
        }
    }

    pub fn command(&self) -> &str {
        match self {
            Self::Live(pane) => pane.fleet.as_ref().map_or("", |f| f.command.as_str()),
            Self::Ended(entry) => entry.command.as_deref().unwrap_or_default(),
        }
    }

    pub fn started_unix(&self) -> i64 {
        match self {
            Self::Live(pane) => pane.fleet.as_ref().map_or(0, |f| f.started_unix),
            Self::Ended(entry) => entry.started_unix,
        }
    }
}
