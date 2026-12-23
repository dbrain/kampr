//! Who may use a herd and what they did, over the routes the app's settings screens ask.

use crate::frames::Role;
use crate::http::Api;
use crate::pair::PairError;
use reqwest::Method;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The rule that covers every agent rather than one pane.
pub const ALL_PANES: &str = "*";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub origin: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Grant {
    pub device: String,
    pub mode: String,
    pub rules: Vec<GrantRule>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GrantRule {
    pub id: String,
    pub action: String,
    pub node: Option<String>,
    pub cwd: Option<String>,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuditEntry {
    /// RFC 3339.
    pub at: String,
    pub action: String,
    pub pane: Option<String>,
    pub detail: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Mesh {
    pub fingerprint: Option<String>,
    /// Whether this node is a hub others may join.
    pub accepts: bool,
    pub peers: Vec<MeshNode>,
    pub hubs: Vec<MeshNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MeshNode {
    pub node_id: String,
    pub name: String,
    pub fingerprint: String,
    pub url: Option<String>,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub online: bool,
    pub build: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MeshInvite {
    pub code: String,
    pub expires_in: u64,
    pub fingerprint: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PushRule {
    pub pane_id: String,
    pub muted: bool,
    pub snooze_until: Option<i64>,
}

impl PushRule {
    pub fn holds(&self, now: i64) -> bool {
        self.muted || self.snooze_until.is_some_and(|until| until > now)
    }
}

/// Everything these routes change, so a screen can ask before it does any of them.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    RevokeDevice(String),
    RenewDevice(String),
    Role { device: String, role: Role },
    GrantMode { device: String, mode: String },
    DropRule { device: String, rule: String },
    RevokeMachine(String),
    Push(PushRule),
    SignOut,
}

impl Change {
    fn request(&self) -> (Method, String, Option<Value>) {
        match self {
            Self::RevokeDevice(id) => (Method::POST, format!("/api/devices/{id}/revoke"), None),
            Self::RenewDevice(id) => (Method::POST, format!("/api/devices/{id}/renew"), None),
            Self::Role { device, role } => (
                Method::POST,
                format!("/api/devices/{device}/role"),
                Some(json!({ "role": role.as_str() })),
            ),
            Self::GrantMode { device, mode } => (
                Method::PUT,
                format!("/api/grants/{device}/mode"),
                Some(json!({ "mode": mode })),
            ),
            Self::DropRule { device, rule } => {
                (Method::DELETE, format!("/api/grants/{device}/rules/{rule}"), None)
            }
            Self::RevokeMachine(id) => (Method::POST, format!("/api/mesh/{id}/revoke"), None),
            Self::Push(rule) => (
                Method::POST,
                "/api/push/rules".into(),
                Some(json!({
                    "pane_id": rule.pane_id, "muted": rule.muted, "snooze_until": rule.snooze_until,
                })),
            ),
            Self::SignOut => (Method::POST, "/auth/logout".into(), None),
        }
    }
}

impl Api {
    pub async fn devices(&self) -> Result<Vec<Device>, PairError> {
        self.listed("/api/devices", "devices").await
    }

    pub async fn grants(&self) -> Result<Vec<Grant>, PairError> {
        self.listed("/api/grants", "grants").await
    }

    /// Newest first.
    pub async fn audit(&self, device: &str, limit: usize) -> Result<Vec<AuditEntry>, PairError> {
        self.listed(&format!("/api/audit?device={device}&limit={limit}"), "entries")
            .await
    }

    pub async fn mesh(&self) -> Result<Mesh, PairError> {
        let body = self.json(self.request(Method::GET, "/api/mesh")).await?;
        self.read(body)
    }

    pub async fn invite_machine(&self) -> Result<MeshInvite, PairError> {
        let body = self.json(self.request(Method::POST, "/api/mesh/invite")).await?;
        self.read(body)
    }

    pub async fn push_rules(&self) -> Result<Vec<PushRule>, PairError> {
        self.listed("/api/push", "rules").await
    }

    pub async fn change(&self, change: &Change) -> Result<(), PairError> {
        let (method, path, body) = change.request();
        let request = self.request(method, &path);
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        self.json(request).await.map(drop)
    }

    async fn listed<T: DeserializeOwned>(&self, path: &str, key: &str) -> Result<Vec<T>, PairError> {
        let mut body = self.json(self.request(Method::GET, path)).await?;
        self.read(body[key].take())
    }

    fn read<T: DeserializeOwned>(&self, body: Value) -> Result<T, PairError> {
        serde_json::from_value(body).map_err(|e| PairError::Unread(self.origin().to_string(), e.to_string()))
    }
}
