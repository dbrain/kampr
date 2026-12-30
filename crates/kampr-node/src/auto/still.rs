//! Whether something that was waited over is still so (docs/38 §4).

use super::catalog::{ADOPTION, BLOCKED, DONE, OFFLINE, ONLINE, UNHEALTHY};
use super::fact::Fact;
use super::herd::container_id;
use crate::herd::HerdModel;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::ContainerEntry;

pub fn still(fact: &Fact, herd: &HerdModel) -> bool {
    let status = || herd.pane(&fact.about).map(|pane| pane.agent_status);
    let serving = || herd.node(&fact.about).is_some_and(|node| node.is_serving());
    let container = |is: fn(&ContainerEntry) -> bool| {
        let mut all = herd
            .nodes
            .iter()
            .flat_map(|node| node.containers.iter().map(move |c| (node, c)));
        all.any(|(node, c)| container_id(node, c) == fact.about && is(c))
    };
    match fact.on.as_str() {
        OFFLINE => !serving(),
        ONLINE => serving(),
        BLOCKED => status() == Some(AgentStatus::Blocked),
        DONE => matches!(status(), Some(AgentStatus::Done | AgentStatus::Idle)),
        UNHEALTHY => container(|c| c.health.as_deref() == Some("unhealthy")),
        ADOPTION => container(|c| c.adopt_error.is_some()),
        _ => true,
    }
}
