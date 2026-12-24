//! Manage ops that wait on something other than this node's own memory, run beside the loop that
//! reads the socket. Ops in one lane run one at a time in the order they arrived, so a client may
//! send an op about what the one before it changes.
//!
//! An op outlives the socket it came in on: what a device that hung up had queued still runs. One
//! cut off or taken down to read-only meanwhile has nothing more run for it, which is asked when an
//! op's turn comes rather than when it was sent.

use super::{Session, audit_refused, managing, refuse_on};
use crate::manage::{ManageOp, Settle};
use crate::sessions::SessionNode;
use crate::state::Node;
use crate::wire::Wire;
use kampr_auth::Device;
use kampr_core::wire::ErrorCode;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// What one lane holds behind the op it is running.
const WAITING: usize = 256;

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;
type Refused = (ErrorCode, String);
type Settling = Pin<Box<dyn Future<Output = Result<Value, Refused>> + Send>>;

/// A layout starts a session for every leaf and a container takes its time to stop, so each has a
/// lane of its own that nothing else waits in: not even the kill of a container that will not stop.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Lane {
    Layouts,
    Containers,
    Kills,
    Git,
    /// Git ops that wait on a network, and on the hooks a push runs.
    Remotes,
    Rest,
}

impl Lane {
    fn of(op: &str) -> Self {
        match op.split('.').next() {
            _ if op == "docker.kill" => Self::Kills,
            Some("layout") => Self::Layouts,
            Some("docker") => Self::Containers,
            Some("git") if crate::git::is_remote(op) => Self::Remotes,
            Some("git") => Self::Git,
            _ => Self::Rest,
        }
    }
}

/// Ops that run git over whole checkouts, beside each other as well as beside the loop.
pub(super) fn unordered(op: &str) -> bool {
    op.starts_with("worktree.") || crate::history::reads(op) || op == crate::away::SUMMARY
}

/// Ops a client orders against the keys it types and the panes it watches, on the loop for that: a
/// release is scoped by the lease the claim before it took.
pub(super) fn inline(op: &str) -> bool {
    matches!(op, "pane.size" | "pane.clear")
}

/// Where an op's answer goes.
struct Ticket {
    wire: Arc<Wire>,
    op: ManageOp,
    rid: Option<Value>,
}

impl Ticket {
    fn answer(&self, ran: Result<Value, Refused>) {
        let (op, rid) = (&self.op, self.rid.as_ref());
        match ran {
            Ok(mut ack) => {
                match rid {
                    Some(rid) => ack["rid"] = rid.clone(),
                    None => {
                        if let Some(object) = ack.as_object_mut() {
                            object.remove("rid");
                        }
                    }
                }
                self.wire.send_json(&ack);
            }
            Err((code, message)) => refuse_on(&self.wire, &op.op, op.at.as_deref(), code, &message, rid),
        }
    }

    fn answer_later(self, work: impl Future<Output = Result<Value, Refused>> + Send + 'static) {
        tokio::spawn(async move { self.answer(whole(work).await) });
    }
}

/// What an op came to in its turn.
enum Came {
    To(Value),
    /// A run written into the book before its answer, so a client reading the book on the ack finds
    /// it there, and told to every socket after it, so the book's frame does not overtake the ack.
    Booked(Value, Arc<Node>),
    /// The herdr call was made in turn, so two creates cannot race, and only its settling is waited
    /// for, out of the lane. Nor with the socket: what settling tells the node is every client's,
    /// and one hanging up inside the 52-303 ms window (#241) would leave the herd stale for the rest
    /// until the next discovery poll.
    Settling(Settling),
}

/// `work`, whose panic is an answer too: a client waits on its ack for as long as it is connected.
async fn whole<T: Send + 'static>(
    work: impl Future<Output = Result<T, Refused>> + Send + 'static,
) -> Result<T, Refused> {
    tokio::spawn(work).await.unwrap_or_else(|e| {
        tracing::error!(error = %e, "a manage op broke off");
        Err((
            ErrorCode::BadRequest,
            "this node failed part way through, and may have done some of it".into(),
        ))
    })
}

#[derive(Default)]
pub(super) struct Lanes {
    waiting: HashMap<Lane, mpsc::Sender<Job>>,
}

impl Lanes {
    fn run(&mut self, ticket: Ticket, work: impl Future<Output = Result<Came, Refused>> + Send + 'static) {
        let lane = self.waiting.entry(Lane::of(&ticket.op.op)).or_insert_with(|| {
            let (tx, mut rx) = mpsc::channel::<Job>(WAITING);
            tokio::spawn(async move {
                while let Some(job) = rx.recv().await {
                    let _ = tokio::spawn(job).await;
                }
            });
            tx
        });
        let Ok(turn) = lane.try_reserve() else {
            let message =
                format!("{WAITING} ops are waiting already; send it again once some have been answered");
            ticket.answer(Err((ErrorCode::BadRequest, message)));
            return;
        };
        turn.send(Box::pin(async move {
            match whole(work).await {
                Ok(Came::To(ack)) => ticket.answer(Ok(ack)),
                Ok(Came::Booked(ack, node)) => {
                    ticket.answer(Ok(ack));
                    node.book_changed();
                }
                Ok(Came::Settling(rest)) => ticket.answer_later(rest),
                Err(refused) => ticket.answer(Err(refused)),
            }
        }));
    }
}

impl Session {
    /// `op` in its lane, on `session` or on the peer that has what it names.
    pub(super) fn run_in_turn(
        &mut self,
        op: ManageOp,
        raw: Value,
        rid: Option<Value>,
        session: Option<Arc<SessionNode>>,
    ) {
        let (node, device, peer) = (self.node.clone(), self.device.clone(), self.peer.clone());
        let ticket = Ticket {
            wire: self.wire.clone(),
            op: op.clone(),
            rid,
        };
        self.lanes.run(ticket, async move {
            still_allowed(&node, &device, &peer, &op).await?;
            let Some(session) = session else {
                let target = op.at.as_deref().or(op.node.as_deref()).unwrap_or_default();
                let ack = managing::relayed(&node, target, raw).await?;
                return Ok(booked(node, &op, ack).await);
            };
            let ran = managing::run(&node, &session, &device.name, &op)
                .await
                .map_err(|e| (e.code(), e.to_string()))?;
            Ok(match ran.settle {
                Some(settle) => Came::Settling(Box::pin(settle_then(node, settle, ran.ack))),
                None => booked(node, &op, ran.ack).await,
            })
        });
    }

    /// An op beside the loop and beside every other.
    pub(super) fn answer_later(
        &self,
        op: ManageOp,
        rid: Option<Value>,
        work: impl Future<Output = Result<Value, Refused>> + Send + 'static,
    ) {
        let wire = self.wire.clone();
        Ticket { wire, op, rid }.answer_later(work);
    }
}

/// The device as it stands now. A store that cannot be read is left to [`Session::refresh`], which
/// closes the socket over it once it has gone on.
async fn still_allowed(node: &Node, device: &Device, peer: &str, op: &ManageOp) -> Result<(), Refused> {
    let now = match node.auth.store().device(&device.id).await {
        Ok(now) => now.filter(|d| d.active(kampr_auth::now())),
        Err(e) => {
            tracing::debug!(error = %e, "could not re-read the device of a queued op");
            return Ok(());
        }
    };
    let (device, code, message) = match &now {
        Some(device) if device.role.writes() => return Ok(()),
        Some(device) => (device, ErrorCode::NotWriter, "this device is read-only"),
        None => (device, ErrorCode::Revoked, "this device is no longer authorised"),
    };
    audit_refused(
        node,
        device,
        peer,
        "manage",
        op.at.as_deref(),
        code,
        json!({ "op": op.op }),
    );
    Err((code, message.into()))
}

/// A `fleet.run` the node accepted, written into this node's book.
///
/// **On this node's book whether the run is local or relayed**, because a fan-out is one op
/// per host and the operator has one list. Deduplication is what collapses the four ops one
/// run produces into the one entry; the book is a list of commands, not of runs.
///
/// Once it has run, so an op the node refused — an empty argv, a missing cohort — is not written
/// down as a command that ran.
async fn booked(node: Arc<Node>, op: &ManageOp, ack: Value) -> Came {
    let run = op.op == "fleet.run" && ack["ok"] == true;
    match run && crate::book::record_run(node.auth.store(), op, kampr_auth::now()).await {
        true => Came::Booked(ack, node),
        false => Came::To(ack),
    }
}

/// A named session is its own node, and the discovery loop would otherwise take up to
/// `DISCOVERY_POLL` to notice one appear or go. The ack is what a client acts on, so it has to mean
/// the herd already knows.
async fn settle_then(node: Arc<Node>, settle: Settle, ack: Value) -> Result<Value, Refused> {
    settle.wait().await.map_err(|e| (e.code(), e.to_string()))?;
    reconcile_hard(&node).await;
    Ok(ack)
}

/// Reconciles until the host actually answers, or until the budget is spent.
///
/// Bounded rather than patient: an ack held open for ever is worse than one that arrives with the
/// herd a poll behind, and `DISCOVERY_POLL` is still the backstop. Four attempts over roughly a
/// second covers a list that lost one race with a loaded machine, which is the whole of the
/// failure this exists for.
async fn reconcile_hard(node: &Node) {
    const TRIES: usize = 4;
    const GAP: Duration = Duration::from_millis(250);
    for attempt in 0..TRIES {
        if node.sessions.reconcile().await {
            return;
        }
        if attempt + 1 < TRIES {
            tokio::time::sleep(GAP).await;
        }
    }
    tracing::warn!("could not read the session list after a session op; the herd is a poll behind");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::Outbox;

    fn ticket(wire: &Arc<Wire>, op: &str, rid: u64) -> Ticket {
        Ticket {
            wire: wire.clone(),
            op: ManageOp {
                op: op.into(),
                ..ManageOp::default()
            },
            rid: Some(json!(rid)),
        }
    }

    async fn ack(outbox: &Outbox) -> Value {
        loop {
            let next = tokio::time::timeout(Duration::from_secs(5), outbox.next());
            let frame = next.await.expect("an ack in time").expect("a frame");
            let value: Value = serde_json::from_str(&frame.json).unwrap();
            if value["t"] == "managed" {
                return value;
            }
        }
    }

    async fn panics<T>() -> Result<T, Refused> {
        panic!("an op that breaks off")
    }

    fn done() -> Value {
        json!({ "t": "managed", "op": "rename", "ok": true })
    }

    #[tokio::test]
    async fn an_op_that_panics_is_refused_and_the_ones_after_it_run() {
        let outbox = Arc::new(Outbox::new(64));
        let wire = Arc::new(Wire::new(outbox.clone()));
        let mut lanes = Lanes::default();
        lanes.run(ticket(&wire, "rename", 1), panics::<Came>());
        lanes.run(ticket(&wire, "rename", 2), async { Ok(Came::To(done())) });
        lanes.run(ticket(&wire, "rename", 3), async { Ok(Came::To(done())) });
        for (rid, ok) in [(1, false), (2, true), (3, true)] {
            let ack = ack(&outbox).await;
            assert_eq!((&ack["rid"], &ack["ok"]), (&json!(rid), &json!(ok)), "{ack}");
            assert_eq!(ack["message"].is_string(), !ok, "{ack}");
        }

        lanes.run(ticket(&wire, "session.stop", 4), async {
            Ok(Came::Settling(Box::pin(panics())))
        });
        ticket(&wire, "worktree.list", 5).answer_later(panics());
        let mut rids = Vec::new();
        for _ in 0..2 {
            let ack = ack(&outbox).await;
            assert_eq!(ack["ok"], false, "{ack}");
            rids.push(ack["rid"].as_u64().unwrap());
        }
        rids.sort_unstable();
        assert_eq!(rids, [4, 5]);
    }
}
