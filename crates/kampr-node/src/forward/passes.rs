//! Tickets and sessions for forward hosts (docs/31 §3). Memory only: a restarted hub forgets
//! both, and the client mints again.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kampr_auth::secret::{RandomError, random_bytes};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const TICKET_TTL: Duration = Duration::from_secs(60);
pub const SESSION_IDLE: Duration = Duration::from_secs(12 * 60 * 60);
const CAP: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    pub token: String,
    pub host: String,
    pub machine: String,
    pub port: u16,
}

#[derive(Default)]
pub struct Passes {
    tickets: Mutex<HashMap<String, (Pass, Instant)>>,
    sessions: Mutex<HashMap<String, (Pass, Instant)>>,
}

fn fresh() -> Result<String, RandomError> {
    Ok(URL_SAFE_NO_PAD.encode(random_bytes(32)?))
}

fn bounded(map: &mut HashMap<String, (Pass, Instant)>, ttl: Duration, now: Instant) {
    map.retain(|_, (_, at)| now.duration_since(*at) < ttl);
    while map.len() >= CAP {
        let Some(oldest) = map.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| k.clone()) else {
            break;
        };
        map.remove(&oldest);
    }
}

impl Passes {
    pub fn ticket(&self, pass: Pass) -> Result<String, RandomError> {
        self.ticket_at(pass, Instant::now())
    }

    pub fn ticket_at(&self, pass: Pass, now: Instant) -> Result<String, RandomError> {
        let ticket = fresh()?;
        let mut tickets = self.tickets.lock().unwrap_or_else(|e| e.into_inner());
        bounded(&mut tickets, TICKET_TTL, now);
        tickets.insert(ticket.clone(), (pass, now));
        Ok(ticket)
    }

    /// Spent whether or not it was for `host`: a ticket shown to the wrong host has been seen by
    /// something it was not meant for.
    pub fn redeem(&self, ticket: &str, host: &str) -> Option<(String, Pass)> {
        self.redeem_at(ticket, host, Instant::now())
    }

    pub fn redeem_at(&self, ticket: &str, host: &str, now: Instant) -> Option<(String, Pass)> {
        let (pass, minted) = self
            .tickets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(ticket)?;
        if pass.host != host || now.duration_since(minted) >= TICKET_TTL {
            return None;
        }
        let session = fresh().ok()?;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        bounded(&mut sessions, SESSION_IDLE, now);
        sessions.insert(session.clone(), (pass.clone(), now));
        Some((session, pass))
    }

    pub fn session(&self, id: &str, host: &str) -> Option<Pass> {
        self.session_at(id, host, Instant::now())
    }

    pub fn session_at(&self, id: &str, host: &str, now: Instant) -> Option<Pass> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let (pass, used) = sessions.get_mut(id)?;
        if now.duration_since(*used) >= SESSION_IDLE {
            sessions.remove(id);
            return None;
        }
        if pass.host != host {
            return None;
        }
        *used = now;
        Some(pass.clone())
    }

    pub fn end(&self, id: &str) {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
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
        let (session, got) = passes.redeem_at(&t, "a.x", now).expect("open");
        assert_eq!(got, pass("a.x"));
        assert!(passes.redeem_at(&t, "a.x", now).is_none());
        assert_eq!(passes.session_at(&session, "a.x", now), Some(pass("a.x")));
        assert_eq!(passes.session_at(&session, "b.x", now), None);
    }

    #[test]
    fn a_session_lasts_while_it_is_used() {
        let passes = Passes::default();
        let now = Instant::now();
        let t = passes.ticket_at(pass("a.x"), now).unwrap();
        let (session, _) = passes.redeem_at(&t, "a.x", now).unwrap();
        let later = now + SESSION_IDLE - Duration::from_secs(1);
        assert!(passes.session_at(&session, "a.x", later).is_some());
        assert!(
            passes
                .session_at(&session, "a.x", later + SESSION_IDLE - Duration::from_secs(1))
                .is_some()
        );
        assert!(
            passes
                .session_at(&session, "a.x", later + SESSION_IDLE * 2)
                .is_none()
        );
    }
}
