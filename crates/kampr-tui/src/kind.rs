use kampr_core::wire::PaneEntry;

pub fn muffit(pane: &PaneEntry) -> bool {
    pane.provider.as_deref() == Some("muffit")
}

/// A headless Claude's pane id is `c:<keeper>` on its node (`kampr-claude`'s `provider::PREFIX`).
pub fn headless(pane: &PaneEntry) -> bool {
    pane.provider.is_none()
        && pane
            .id
            .split_once('/')
            .is_some_and(|(_, local)| local.starts_with("c:"))
}

/// A muffit session and a headless Claude have no grid: the conversation is the whole pane.
pub fn has_terminal(pane: &PaneEntry) -> bool {
    !muffit(pane) && !headless(pane)
}

/// The agent grant that started a run (docs/28).
pub fn grant(pane: &PaneEntry) -> Option<&str> {
    pane.fleet.as_ref()?.grant.as_deref()
}

/// A pty whose geometry nobody here may take: a board run keeps the size its cohort started at,
/// and a finished agent run has nothing left to size. A live agent run is the operator's to take
/// over (docs/28), like any session.
pub fn own_geometry(pane: &PaneEntry) -> bool {
    pane.fleet
        .as_ref()
        .is_some_and(|f| f.grant.is_none() || f.state == "exited")
}

/// Running or asking: neither a finished run nor an agent's shell sitting `idle` at its prompt.
pub fn busy(fleet: &kampr_core::wire::FleetEntry) -> bool {
    !matches!(fleet.state.as_str(), "exited" | "idle")
}

/// A terminal listed on the machine's desk: an agent's runs have terminals and are not there.
pub fn on_desk(pane: &PaneEntry) -> bool {
    has_terminal(pane) && grant(pane).is_none()
}
