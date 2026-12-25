//! docs/36 §3: when each session was last looked at, from any device of this hub.

use crate::absent::Absences;
use crate::herd::HerdModel;
use kampr_auth::visits::Rest;
use kampr_auth::{Auth, StoreError};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::watch;

/// Checked before a manage op is routed: the visits are this hub's, so one naming a peer's session
/// must not be relayed to it.
pub const OP: &str = "herd.visit";

/// What one client has been told.
#[derive(Default)]
pub struct Told {
    at: HashMap<String, i64>,
    rests: Option<Vec<Rest>>,
}

pub struct Visits {
    auth: Arc<Auth>,
    at: Mutex<HashMap<String, i64>>,
    rests: Mutex<Vec<Rest>>,
    absences: Mutex<Absences>,
    changed: watch::Sender<u64>,
}

impl Visits {
    pub async fn load(auth: Arc<Auth>) -> Result<Arc<Self>, StoreError> {
        let at = auth.store().visits().await?;
        let rests = auth.store().rests().await?;
        Ok(Arc::new(Self {
            auth,
            at: Mutex::new(at),
            rests: Mutex::new(rests),
            absences: Mutex::default(),
            changed: watch::Sender::new(0),
        }))
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub async fn record(&self, pane: &str, now: i64) -> Result<(), StoreError> {
        if self.auth.store().set_visit(pane, now).await? {
            let rests = self.auth.store().rests().await?;
            *self.rests.lock().unwrap() = rests;
        }
        self.at.lock().unwrap().insert(pane.to_string(), now);
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
        Ok(())
    }

    /// The `visits` frame for a client that has heard `told`, which now has this too.
    pub fn frame(&self, told: &mut Told) -> Value {
        let at = self.at.lock().unwrap();
        let news: HashMap<&String, i64> = at
            .iter()
            .filter(|(pane, when)| told.at.get(*pane) != Some(when))
            .map(|(pane, when)| (pane, *when))
            .collect();
        let mut frame = json!({ "t": "visits", "at": news });
        told.at.clone_from(&at);
        let rests = self.rests.lock().unwrap();
        if told.rests.as_ref() != Some(&rests) {
            frame["rests"] = json!(*rests);
            told.rests = Some(rests.clone());
        }
        frame
    }

    pub async fn forget_the_gone(&self, model: &HerdModel) {
        let gone = {
            let at = self.at.lock().unwrap();
            let mut absences = self.absences.lock().unwrap();
            absences.gone(model, at.keys(), Instant::now())
        };
        if gone.is_empty() {
            return;
        }
        if let Err(e) = self.auth.store().forget_visits(&gone).await {
            tracing::warn!(error = %e, "could not forget the visits to sessions that are gone");
            return;
        }
        self.at.lock().unwrap().retain(|pane, _| !gone.contains(pane));
    }
}
