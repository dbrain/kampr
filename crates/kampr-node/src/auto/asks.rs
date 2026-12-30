//! An agent waiting for the operator to allow something (docs/28), as rules see it.

use super::catalog::ASKS;
use super::fact::{Fact, Fields, put};
use super::herd::{cohort, machine_fields};
use crate::herd::HerdModel;
use kampr_core::wire::Approval;
use std::collections::HashSet;

pub fn of(approval: &Approval, herd: &HerdModel) -> Fact {
    let mut fields = herd.node(&approval.node).map_or_else(Fields::new, machine_fields);
    put(&mut fields, "agent", Some(&approval.grant));
    put(&mut fields, "session", approval.session.as_deref());
    put(&mut fields, "action", Some(&approval.action));
    put(&mut fields, "cwd", approval.cwd.as_deref());
    put(&mut fields, "asks", Some(&approval.summary));
    Fact {
        on: ASKS.into(),
        key: format!("{ASKS}:{}", approval.id),
        about: approval.id.clone(),
        says: format!("{} asks permission", approval.asker()),
        title: approval.summary.clone(),
        at: approval.at,
        fields,
        url: None,
        pane: approval.pane.clone(),
        cohort: approval.pane.as_deref().and_then(|id| cohort(herd.pane(id)?)),
    }
}

/// Those not heard of before. One answered or lapsed is forgotten: its id never comes again.
pub fn news(seen: &mut HashSet<String>, pending: &[Approval], herd: &HerdModel) -> Vec<Fact> {
    let new = pending.iter().filter(|a| !seen.contains(&a.id));
    let facts = new.map(|a| of(a, herd)).collect();
    *seen = pending.iter().map(|a| a.id.clone()).collect();
    facts
}
