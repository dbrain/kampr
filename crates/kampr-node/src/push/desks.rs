//! Clients that raise notifications themselves, off their own live socket (docs/16): the same
//! payloads a push service would carry, under the same device rules.

use kampr_auth::{ALL_PANES, Device, Role, Store};
use kampr_push::{Agent, Change, Kind, Notification};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::mpsc;
use tracing::warn;

const KINDS: [Kind; 4] = [Kind::Blocked, Kind::Done, Kind::Adoption, Kind::Approval];

#[derive(Default)]
pub struct Desks {
    standing: Mutex<HashMap<Kind, Vec<Agent>>>,
    open: Mutex<HashMap<u64, Desk>>,
}

#[derive(Clone)]
struct Desk {
    device: Device,
    notes: mpsc::UnboundedSender<Notification>,
}

impl Desks {
    /// What this device should be showing now, a payload per kind and none of them news, then each
    /// change as it comes until the receiver goes.
    pub async fn open(&self, store: &Store, device: &Device) -> mpsc::UnboundedReceiver<Notification> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let (notes, rx) = mpsc::unbounded_channel();
        let desk = Desk {
            device: device.clone(),
            notes,
        };
        {
            let mut open = self.open.lock().unwrap();
            open.retain(|_, desk| !desk.notes.is_closed());
            open.insert(
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                desk.clone(),
            );
        }
        let standing = self.standing.lock().unwrap().clone();
        for kind in KINDS {
            let mut mine = Vec::new();
            for agent in standing.get(&kind).into_iter().flatten() {
                if desk.may_see(store, kind, &agent.pane).await {
                    mine.push(agent.clone());
                }
            }
            let _ = desk.notes.send(Notification::resync(kind, mine));
        }
        rx
    }

    pub fn any(&self) -> bool {
        self.open
            .lock()
            .unwrap()
            .values()
            .any(|desk| !desk.notes.is_closed())
    }

    /// One notification that is no part of a set, so nothing of it is kept for whoever opens later.
    pub async fn tell(&self, store: &Store, subject: &str, note: &Notification) {
        let desks: Vec<Desk> = self.open.lock().unwrap().values().cloned().collect();
        for desk in desks {
            let pressable = note.act.is_none() || desk.device.role == Role::Full;
            if pressable && desk.may_see(store, note.kind, subject).await {
                let _ = desk.notes.send(note.clone());
            }
        }
    }

    pub async fn deliver(&self, store: &Store, change: &Change) {
        self.standing
            .lock()
            .unwrap()
            .insert(change.kind, change.outstanding.clone());
        let desks: Vec<(u64, Desk)> = self
            .open
            .lock()
            .unwrap()
            .iter()
            .map(|(id, desk)| (*id, desk.clone()))
            .collect();
        let mut eligible: HashMap<String, Vec<u64>> = HashMap::new();
        for pane in change.panes() {
            for (id, desk) in &desks {
                if desk.may_see(store, change.kind, pane).await {
                    eligible.entry(pane.to_string()).or_default().push(*id);
                }
            }
        }
        for (id, note) in kampr_push::per_target(change, &eligible) {
            if let Some((_, desk)) = desks.iter().find(|(at, _)| *at == id) {
                let _ = desk.notes.send(note);
            }
        }
    }
}

impl Desk {
    async fn may_see(&self, store: &Store, kind: Kind, pane: &str) -> bool {
        if kind == Kind::Approval && self.device.role != Role::Full {
            return false;
        }
        let now = kampr_auth::now();
        match store.push_rules(&self.device.id).await {
            Ok(rules) => !rules
                .iter()
                .any(|r| (r.pane_id == pane || r.pane_id == ALL_PANES) && r.silences(now)),
            Err(e) => {
                warn!(error = %e, "could not read a device's notification rules");
                false
            }
        }
    }
}
