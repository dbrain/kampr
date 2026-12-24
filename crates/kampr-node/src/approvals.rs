//! What agent grants are waiting on the operator for (docs/28 phase 2). Held by whichever node the
//! agent dialled, which in a mesh is the hub, because only it knows the device behind a write.
//!
//! In memory on purpose: an approval is worth something only while the agent that asked is still
//! waiting on it, and a restart drops the agent's socket too.

use kampr_auth::grants::Asked;
use kampr_core::wire::{Approval, ApprovalPlace, ApprovalState};
use std::sync::Mutex;
use tokio::sync::watch;

/// How long an approval waits for an answer. `kampr mcp` waits as long, then tells the agent
/// nobody answered.
pub const PATIENCE: i64 = 600;
/// How long an answered approval stays listed, so the agent sees the answer and a second phone
/// sees why the card went.
const KEPT: i64 = 120;

pub struct Approvals {
    items: Mutex<Vec<Item>>,
    changed: watch::Sender<u64>,
}

struct Item {
    approval: Approval,
    key: String,
    device: String,
    /// An allowed approval permits the write it was for, once.
    used: bool,
    gone_at: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Standing {
    Permitted,
    Denied,
    /// The approval to wait on, and whether it was asked just now.
    Waiting {
        id: String,
        fresh: bool,
    },
}

/// One write an agent device is making, as a person reads it.
pub struct Write<'a> {
    pub device: &'a str,
    pub grant: &'a str,
    pub session: Option<&'a str>,
    pub asked: &'a Asked,
    /// The other end of a copy, when that is asked about too.
    pub also: Option<&'a Asked>,
    pub pane: Option<&'a str>,
    pub summary: &'a str,
    /// What makes another write the same one, when it is not the summary.
    pub key: Option<&'a str>,
}

impl Write<'_> {
    fn key(&self) -> &str {
        self.key.unwrap_or(self.summary)
    }

    fn other(&self) -> Option<ApprovalPlace> {
        self.also.map(|also| ApprovalPlace {
            action: also.action.as_str().to_string(),
            node: also.node.clone(),
            cwd: also.cwd.clone(),
        })
    }
}

impl Default for Approvals {
    fn default() -> Self {
        Self {
            items: Mutex::new(Vec::new()),
            changed: watch::channel(0).0,
        }
    }
}

impl Approvals {
    /// What this write stands on: an allowed approval not yet used, a no, or an approval to wait
    /// for, which is asked if there is not one already pending for the same write.
    pub fn stand(&self, write: &Write, now: i64) -> Standing {
        let mut items = self.items.lock().expect("approvals");
        let moved = prune(&mut items, now);
        let same = items.iter_mut().rev().find(|i| {
            !i.used
                && i.device == write.device
                && same_write(i, write)
                && i.approval.state != ApprovalState::Lapsed
        });
        let standing = match same {
            Some(item) => match item.approval.state {
                ApprovalState::Allowed => {
                    item.used = true;
                    Standing::Permitted
                }
                // Used, so the agent asking again after a no is asked about again rather than
                // refused for as long as the no stays listed.
                ApprovalState::Denied => {
                    item.used = true;
                    Standing::Denied
                }
                _ => Standing::Waiting {
                    id: item.approval.id.clone(),
                    fresh: false,
                },
            },
            None => {
                let id = ulid::Ulid::generate().to_string();
                items.push(Item {
                    approval: Approval {
                        id: id.clone(),
                        grant: write.grant.to_string(),
                        session: write.session.map(str::to_string),
                        action: write.asked.action.as_str().to_string(),
                        node: write.asked.node.clone(),
                        cwd: write.asked.cwd.clone(),
                        also: write.other(),
                        pane: write.pane.map(str::to_string),
                        summary: write.summary.to_string(),
                        state: ApprovalState::Pending,
                        at: now,
                        expires_at: now + PATIENCE,
                    },
                    key: write.key().to_string(),
                    device: write.device.to_string(),
                    used: false,
                    gone_at: now + PATIENCE + KEPT,
                });
                Standing::Waiting { id, fresh: true }
            }
        };
        drop(items);
        if moved || matches!(standing, Standing::Waiting { fresh: true, .. }) {
            self.bump();
        }
        standing
    }

    /// A pending approval and the agent device it belongs to.
    pub fn pending_one(&self, id: &str, now: i64) -> Option<(Approval, String)> {
        let mut items = self.items.lock().expect("approvals");
        prune(&mut items, now);
        items
            .iter()
            .find(|i| i.approval.id == id && i.approval.state == ApprovalState::Pending)
            .map(|i| (i.approval.clone(), i.device.clone()))
    }

    /// Answers a pending approval. `None` when there is no such approval or it was already
    /// answered or lapsed. `remembered` is an allow a rule now covers, which leaves no permit
    /// behind: one would outlive the rule if the operator took the rule back.
    pub fn decide(&self, id: &str, allowed: bool, remembered: bool, now: i64) -> Option<Approval> {
        let mut items = self.items.lock().expect("approvals");
        prune(&mut items, now);
        let item = items
            .iter_mut()
            .find(|i| i.approval.id == id && i.approval.state == ApprovalState::Pending)?;
        item.used = remembered;
        item.approval.state = match allowed {
            true => ApprovalState::Allowed,
            false => ApprovalState::Denied,
        };
        item.gone_at = now + KEPT;
        let answered = item.approval.clone();
        drop(items);
        self.bump();
        Some(answered)
    }

    /// Every approval for `None`; one agent device's own for `Some`.
    pub fn listed(&self, device: Option<&str>, now: i64) -> Vec<Approval> {
        let mut items = self.items.lock().expect("approvals");
        prune(&mut items, now);
        items
            .iter()
            .filter(|i| device.is_none_or(|d| d == i.device))
            .map(|i| i.approval.clone())
            .collect()
    }

    pub fn pending(&self, now: i64) -> Vec<Approval> {
        let mut listed = self.listed(None, now);
        listed.retain(|a| a.state == ApprovalState::Pending);
        listed
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }
}

fn same_write(item: &Item, write: &Write) -> bool {
    let approval = &item.approval;
    approval.session.as_deref() == write.session
        && approval.action == write.asked.action.as_str()
        && approval.node == write.asked.node
        && approval.cwd == write.asked.cwd
        && approval.pane.as_deref() == write.pane
        && approval.also == write.other()
        && item.key == write.key()
}

/// Lapses what nobody answered and drops what has been listed long enough. True when anything
/// a client was shown moved.
fn prune(items: &mut Vec<Item>, now: i64) -> bool {
    let mut moved = false;
    for item in items.iter_mut() {
        if item.approval.state == ApprovalState::Pending && item.approval.expires_at <= now {
            item.approval.state = ApprovalState::Lapsed;
            moved = true;
        }
    }
    let before = items.len();
    items.retain(|i| i.gone_at > now);
    moved || items.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use kampr_auth::grants::Action;

    const NOW: i64 = 1_800_000_000;

    fn asked() -> Asked {
        Asked {
            action: Action::Start,
            node: "n1".into(),
            cwd: Some("~/dev".into()),
        }
    }

    fn write<'a>(asked: &'a Asked, summary: &'a str) -> Write<'a> {
        Write {
            device: "d1",
            grant: "Claude on dev",
            session: None,
            asked,
            also: None,
            pane: None,
            summary,
            key: None,
        }
    }

    fn waiting(standing: Standing) -> String {
        match standing {
            Standing::Waiting { id, .. } => id,
            other => panic!("expected to wait, got {other:?}"),
        }
    }

    #[test]
    fn the_same_write_waits_on_one_approval_and_an_allow_permits_it_once() {
        let approvals = Approvals::default();
        let asked = asked();
        let id = waiting(approvals.stand(&write(&asked, "make"), NOW));
        assert_eq!(
            approvals.stand(&write(&asked, "make"), NOW + 1),
            Standing::Waiting {
                id: id.clone(),
                fresh: false
            }
        );
        let other = waiting(approvals.stand(&write(&asked, "make install"), NOW + 1));
        assert_ne!(other, id);

        let (_, device) = approvals.pending_one(&id, NOW + 2).unwrap();
        assert_eq!(device, "d1");
        let answered = approvals.decide(&id, true, false, NOW + 2).unwrap();
        assert_eq!(answered.state, ApprovalState::Allowed);
        assert!(
            approvals.decide(&id, false, false, NOW + 2).is_none(),
            "answered once"
        );
        assert_eq!(
            approvals.stand(&write(&asked, "make"), NOW + 3),
            Standing::Permitted
        );
        assert!(matches!(
            approvals.stand(&write(&asked, "make"), NOW + 4),
            Standing::Waiting { fresh: true, .. }
        ));
    }

    #[test]
    fn a_no_refuses_the_retry_and_then_asks_again() {
        let approvals = Approvals::default();
        let asked = asked();
        let id = waiting(approvals.stand(&write(&asked, "rm -rf build"), NOW));
        approvals.decide(&id, false, false, NOW + 1).unwrap();
        assert_eq!(
            approvals.stand(&write(&asked, "rm -rf build"), NOW + 2),
            Standing::Denied
        );
        assert!(matches!(
            approvals.stand(&write(&asked, "rm -rf build"), NOW + 3),
            Standing::Waiting { fresh: true, .. }
        ));
    }

    #[test]
    fn an_unanswered_approval_lapses_and_an_agent_sees_only_its_own() {
        let approvals = Approvals::default();
        let asked = asked();
        let id = waiting(approvals.stand(&write(&asked, "make"), NOW));
        let theirs = Write {
            device: "d2",
            ..write(&asked, "make")
        };
        waiting(approvals.stand(&theirs, NOW));
        assert_eq!(approvals.listed(Some("d1"), NOW).len(), 1);
        assert_eq!(approvals.listed(None, NOW).len(), 2);

        let later = NOW + PATIENCE;
        assert!(approvals.decide(&id, true, false, later).is_none());
        assert_eq!(
            approvals.listed(Some("d1"), later)[0].state,
            ApprovalState::Lapsed
        );
        assert!(approvals.pending(later).is_empty());
        assert_ne!(waiting(approvals.stand(&write(&asked, "make"), later)), id);
        assert!(approvals.listed(None, later + KEPT + PATIENCE).is_empty());
    }
}
