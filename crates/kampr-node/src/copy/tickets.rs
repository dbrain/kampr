use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kampr_auth::secret::{RandomError, random_bytes};
use kampr_copy::{Source, Target};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// From being allowed to the first byte, and from breaking off to being asked why.
const TTL: Duration = Duration::from_secs(60);

/// Whichever end of a copy it is, on the machine the agent runs on or on a node of the herd.
#[derive(Debug, Clone)]
pub(super) enum End<T> {
    Agent,
    Node { id: String, name: String, at: T },
}

/// A copy that has been allowed and not yet begun.
#[derive(Debug, Clone)]
pub(super) struct Plan {
    /// The only device that may carry it out.
    pub device: String,
    pub from: End<Source>,
    pub to: End<Target>,
    /// What the audit log says of it.
    pub said: serde_json::Value,
}

/// Memory only, like the approvals they come from: an agent whose hub restarted asks again.
#[derive(Default)]
pub(crate) struct Copies {
    allowed: Mutex<Held<Plan>>,
    broken: Mutex<Held<Broken>>,
}

struct Broken {
    device: String,
    why: String,
}

struct Held<T>(HashMap<String, (T, Instant)>);

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> Held<T> {
    fn put(&mut self, ticket: String, held: T) {
        self.0.retain(|_, (_, at)| at.elapsed() < TTL);
        self.0.insert(ticket, (held, Instant::now()));
    }

    fn take(&mut self, ticket: &str, wanted: impl Fn(&T) -> bool) -> Option<T> {
        self.0.retain(|_, (_, at)| at.elapsed() < TTL);
        self.0.get(ticket).filter(|(held, _)| wanted(held))?;
        self.0.remove(ticket).map(|(held, _)| held)
    }
}

impl Copies {
    pub(super) fn allow(&self, plan: Plan) -> Result<String, RandomError> {
        let ticket = URL_SAFE_NO_PAD.encode(random_bytes(32)?);
        self.allowed.lock().unwrap().put(ticket.clone(), plan);
        Ok(ticket)
    }

    /// Spent by the one copy it was for.
    pub(super) fn begin(&self, ticket: &str, device: &str) -> Option<Plan> {
        self.allowed
            .lock()
            .unwrap()
            .take(ticket, |plan| plan.device == device)
    }

    /// Why a body that was already going out stopped, for the agent to come back and ask: a
    /// response cut short has nowhere left to say it.
    pub(super) fn broke(&self, ticket: &str, device: &str, why: String) {
        let device = device.to_string();
        self.broken
            .lock()
            .unwrap()
            .put(ticket.to_string(), Broken { device, why });
    }

    pub(super) fn why(&self, ticket: &str, device: &str) -> Option<String> {
        let mut broken = self.broken.lock().unwrap();
        broken.take(ticket, |b| b.device == device).map(|b| b.why)
    }
}
