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

/// A terminal listed on the machine's desk: an agent's runs have terminals and are not there.
pub fn on_desk(pane: &PaneEntry) -> bool {
    has_terminal(pane) && grant(pane).is_none()
}
