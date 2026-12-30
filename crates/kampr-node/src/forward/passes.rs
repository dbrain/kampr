//! One-shot tickets for forward hosts (docs/31 §3). Memory only: a restarted hub forgets them,
//! and the client mints again. What a ticket opens is a sealed cookie (`seal.rs`).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kampr_auth::secret::{RandomError, random_bytes};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const TICKET_TTL: Duration = Duration::from_secs(60);
const CAP: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    pub token: String,
    pub host: String,
    pub machine: String,
    pub port: u16,
    pub landing: String,
}

#[derive(Default)]
pub struct Passes {
    tickets: Mutex<HashMap<String, (Pass, Instant)>>,
}

impl Passes {
    pub fn ticket(&self, pass: Pass) -> Result<String, RandomError> {
        self.ticket_at(pass, Instant::now())
    }

    pub fn ticket_at(&self, pass: Pass, now: Instant) -> Result<String, RandomError> {
        let ticket = URL_SAFE_NO_PAD.encode(random_bytes(32)?);
        let mut tickets = self.tickets.lock().unwrap_or_else(|e| e.into_inner());
        tickets.retain(|_, (_, at)| now.duration_since(*at) < TICKET_TTL);
        while tickets.len() >= CAP {
            let Some(oldest) = tickets
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            tickets.remove(&oldest);
        }
        tickets.insert(ticket.clone(), (pass, now));
        Ok(ticket)
    }

    /// Spent whether or not it was for `host`: a ticket shown to the wrong host has been seen by
    /// something it was not meant for.
    pub fn redeem(&self, ticket: &str, host: &str) -> Option<Pass> {
        self.redeem_at(ticket, host, Instant::now())
    }

    pub fn redeem_at(&self, ticket: &str, host: &str, now: Instant) -> Option<Pass> {
        let (pass, minted) = self
            .tickets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(ticket)?;
        (pass.host == host && now.duration_since(minted) < TICKET_TTL).then_some(pass)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(host: &str) -> Pass {
        Pass {
            token: "kmp_t".into(),
            host: host.into(),
            machine: "01A".into(),
            port: 5173,
            landing: "/".into(),
        }
    }

    #[test]
    fn a_ticket_opens_its_own_host_once_and_only_while_fresh() {
        let passes = Passes::default();
        let now = Instant::now();
        let t = passes.ticket_at(pass("a.x"), now).unwrap();
        assert!(passes.redeem_at(&t, "b.x", now).is_none());
        assert!(
            passes.redeem_at(&t, "a.x", now).is_none(),
            "the wrong host spent it"
        );
        let t = passes.ticket_at(pass("a.x"), now).unwrap();
        assert!(passes.redeem_at(&t, "a.x", now + TICKET_TTL).is_none());
        let t = passes.ticket_at(pass("a.x"), now).unwrap();
        assert_eq!(passes.redeem_at(&t, "a.x", now), Some(pass("a.x")));
        assert!(passes.redeem_at(&t, "a.x", now).is_none());
    }
}
