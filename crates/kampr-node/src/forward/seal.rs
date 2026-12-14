//! The forward session cookie (docs/31 §3). Signed rather than remembered, so a restarted hub
//! still honours it. It names the device token that opened it, which the hub checks on every
//! request, so a revoke still ends it at once.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use kampr_auth::secret::random_bytes;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const LIFETIME: i64 = 24 * 60 * 60;
const RENEW_AFTER: i64 = 12 * 60 * 60;
const ROTATE_AFTER: i64 = 24 * 60 * 60;
/// A key signs only before it is ROTATE_AFTER old, so nothing it signed outlives this.
const KEY_LIFE: i64 = ROTATE_AFTER + LIFETIME;
const SKEW: i64 = 60;
/// However often it is renewed, a session ends this long after the tap that opened it.
const MAX_AGE: i64 = 7 * 24 * 60 * 60;
const CONTEXT: &[u8] = b"kampr/forward-session/v1\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claims {
    /// The digest of the device token, never the token: the cookie is not a bearer credential.
    #[serde(rename = "t")]
    pub token_digest: String,
    #[serde(rename = "h")]
    pub host: String,
    #[serde(rename = "m")]
    pub machine: String,
    #[serde(rename = "p")]
    pub port: u16,
    #[serde(rename = "i")]
    pub issued: i64,
    #[serde(rename = "o")]
    pub opened: i64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Key {
    id: String,
    at: i64,
    secret: String,
}

pub struct Seal {
    path: Option<PathBuf>,
    keys: Mutex<Vec<Key>>,
}

fn mac(key: &Key, signed: &str) -> Option<Hmac<Sha256>> {
    let secret = URL_SAFE_NO_PAD.decode(&key.secret).ok()?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret).ok()?;
    mac.update(CONTEXT);
    mac.update(signed.as_bytes());
    Some(mac)
}

impl Seal {
    /// `None` keeps the keys in memory only. A missing or unreadable file starts a fresh ring,
    /// which is also how every open forward is ended at once: delete the file and restart.
    pub fn load(path: Option<&Path>) -> Self {
        let keys = path
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path: path.map(Path::to_path_buf),
            keys: Mutex::new(keys),
        }
    }

    pub fn sign(&self, claims: &Claims) -> Option<String> {
        let key = self.signing_key(claims.issued)?;
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).ok()?);
        let signed = format!("{}.{body}", key.id);
        let tag = mac(&key, &signed)?.finalize().into_bytes();
        Some(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(tag)))
    }

    /// The claims a cookie carries for `host`, and a fresh cookie to set when it is half spent.
    pub fn admit(&self, cookie: &str, host: &str, now: i64) -> Option<(Claims, Option<String>)> {
        let (signed, tag) = cookie.rsplit_once('.')?;
        let (id, body) = signed.split_once('.')?;
        let key = self
            .keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|k| k.id == id && now < k.at + KEY_LIFE)
            .cloned()?;
        mac(&key, signed)?
            .verify_slice(&URL_SAFE_NO_PAD.decode(tag).ok()?)
            .ok()?;
        let claims: Claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).ok()?).ok()?;
        let live = claims.opened <= claims.issued
            && claims.issued <= now + SKEW
            && now < claims.issued + LIFETIME
            && now < claims.opened + MAX_AGE;
        if !live || claims.host != host {
            return None;
        }
        let renewed = (now - claims.issued >= RENEW_AFTER)
            .then(|| {
                self.sign(&Claims {
                    issued: now,
                    ..claims.clone()
                })
            })
            .flatten();
        Some((claims, renewed))
    }

    fn signing_key(&self, now: i64) -> Option<Key> {
        let mut keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        let stale = keys.last().is_none_or(|k| now >= k.at + ROTATE_AFTER);
        if stale {
            keys.push(Key {
                id: URL_SAFE_NO_PAD.encode(random_bytes(9).ok()?),
                at: now,
                secret: URL_SAFE_NO_PAD.encode(random_bytes(32).ok()?),
            });
            keys.retain(|k| now < k.at + KEY_LIFE);
            if let Some(path) = &self.path
                && let Err(e) = save(path, &keys)
            {
                tracing::warn!(error = %e, path = %path.display(), "forward sessions will not survive a restart");
            }
        }
        keys.last().cloned()
    }
}

fn save(path: &Path, keys: &[Key]) -> std::io::Result<()> {
    let spare = path.with_extension("tmp");
    kampr_auth::files::touch_private(&spare)?;
    std::fs::write(&spare, serde_json::to_vec(keys)?)?;
    std::fs::rename(&spare, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_800_000_000;

    fn claims(issued: i64) -> Claims {
        Claims {
            token_digest: "d".into(),
            host: "5173-a.x".into(),
            machine: "01A".into(),
            port: 5173,
            issued,
            opened: issued,
        }
    }

    fn opens(seal: &Seal, cookie: &str, now: i64) -> bool {
        seal.admit(cookie, "5173-a.x", now).is_some()
    }

    #[test]
    fn a_cookie_opens_its_own_host_for_a_day_and_nothing_altered_opens_at_all() {
        let seal = Seal::load(None);
        let cookie = seal.sign(&claims(T0)).unwrap();
        let (signed, tag) = cookie.rsplit_once('.').unwrap();
        let (id, body) = signed.split_once('.').unwrap();
        let mut other = claims(T0);
        other.port = 22;
        let swapped_body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&other).unwrap());
        let cases = [
            ("as signed, at once", cookie.clone(), T0, true),
            ("a second before a day", cookie.clone(), T0 + LIFETIME - 1, true),
            ("a day on", cookie.clone(), T0 + LIFETIME, false),
            ("before it was issued", cookie.clone(), T0 - SKEW - 1, false),
            ("another body", format!("{id}.{swapped_body}.{tag}"), T0, false),
            ("another key id", format!("x{id}.{body}.{tag}"), T0, false),
            ("no tag", signed.to_string(), T0, false),
            ("garbage", "a.b.c".into(), T0, false),
        ];
        for (name, cookie, now, want) in cases {
            assert_eq!(opens(&seal, &cookie, now), want, "{name}");
        }
        assert!(seal.admit(&cookie, "5174-a.x", T0).is_none(), "another host");
        assert!(!opens(&Seal::load(None), &cookie, T0), "another hub's key");
    }

    #[test]
    fn a_cookie_is_renewed_once_it_is_half_spent() {
        let seal = Seal::load(None);
        let cookie = seal.sign(&claims(T0)).unwrap();
        let (_, fresh) = seal.admit(&cookie, "5173-a.x", T0 + RENEW_AFTER - 1).unwrap();
        assert!(fresh.is_none());
        let at = T0 + RENEW_AFTER;
        let (old, fresh) = seal.admit(&cookie, "5173-a.x", at).unwrap();
        let fresh = fresh.expect("a renewed cookie");
        let (renewed, _) = seal.admit(&fresh, "5173-a.x", at + LIFETIME - 1).unwrap();
        assert_eq!(renewed, Claims { issued: at, ..old });
    }

    #[test]
    fn a_session_ends_a_week_after_it_was_opened_however_often_it_is_renewed() {
        let seal = Seal::load(None);
        let mut cookie = seal.sign(&claims(T0)).unwrap();
        let mut now = T0;
        while now + RENEW_AFTER < T0 + MAX_AGE {
            now += RENEW_AFTER;
            let (_, fresh) = seal.admit(&cookie, "5173-a.x", now).expect("still open");
            cookie = fresh.expect("renewed");
        }
        assert!(opens(&seal, &cookie, T0 + MAX_AGE - 1));
        assert!(!opens(&seal, &cookie, T0 + MAX_AGE), "a week on");
    }

    #[test]
    fn keys_rotate_daily_and_a_retired_key_honours_only_what_it_signed_in_time() {
        let seal = Seal::load(None);
        seal.sign(&claims(T0)).unwrap();
        let late = seal.sign(&claims(T0 + ROTATE_AFTER - 1)).unwrap();
        let next = seal.sign(&claims(T0 + ROTATE_AFTER)).unwrap();
        assert_ne!(
            late.split('.').next(),
            next.split('.').next(),
            "a day on, a new key"
        );
        assert!(opens(&seal, &late, T0 + ROTATE_AFTER + LIFETIME - 2));
        seal.sign(&claims(T0 + 2 * ROTATE_AFTER)).unwrap();
        assert_eq!(seal.keys.lock().unwrap().len(), 2, "the oldest key is dropped");
        assert!(opens(&seal, &next, T0 + 2 * ROTATE_AFTER - 1));
    }

    #[test]
    fn the_ring_outlives_the_process_and_deleting_it_ends_every_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forward-keys.json");
        let cookie = Seal::load(Some(&path)).sign(&claims(T0)).unwrap();
        assert!(opens(&Seal::load(Some(&path)), &cookie, T0 + 1));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_file(&path).unwrap();
        assert!(!opens(&Seal::load(Some(&path)), &cookie, T0 + 1));
    }
}
