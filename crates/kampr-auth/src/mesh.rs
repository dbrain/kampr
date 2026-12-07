use crate::secret;
use crate::store::{Store, StoreError};
use serde::Serialize;
use sqlx::Row;

type Result<T> = std::result::Result<T, StoreError>;

/// Wrong guesses against outstanding join codes before every outstanding code is dead. Same
/// bound, and the same reasoning, as [`crate::store::PAIRING_ATTEMPT_LIMIT`].
pub const INVITE_ATTEMPT_LIMIT: i64 = 10;

/// Which way the link is dialled, which is the only asymmetry between two nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MeshRole {
    /// It dials us. We hold its key so we can recognise it when it does.
    Peer,
    /// We dial it. We hold its key so we can refuse an impostor answering at that URL.
    Hub,
}

impl MeshRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Peer => "peer",
            Self::Hub => "hub",
        }
    }
}

/// What an operator did to a key that keeps it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutOff {
    Revoked,
    Forgotten,
}

impl std::fmt::Display for CutOff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Revoked => "revoked",
            Self::Forgotten => "forgotten",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MeshNode {
    /// Hex ed25519 verifying key. The credential, and the primary key: a node that regenerates
    /// its identity is a different node and has to be enrolled again.
    pub pubkey: String,
    pub node_id: String,
    pub name: String,
    pub role: MeshRole,
    pub url: Option<String>,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
    /// A hub row's gate secret, which no client is ever shown.
    #[serde(skip)]
    pub gate: Option<String>,
    /// A hub row the operator joined over cleartext to a public address.
    pub insecure: bool,
}

impl MeshNode {
    pub fn active(&self) -> bool {
        self.revoked_at.is_none()
    }

    pub fn fingerprint(&self) -> String {
        crate::identity::fingerprint_of(&self.pubkey)
    }
}

/// Enrolled nodes and the join codes that enrol them.
///
/// Deliberately a different table and a different credential from `devices`: a device token
/// authenticates a person's browser, an ed25519 key authenticates a node, and neither can be
/// presented in the other's place. A compromised viewer session holds a bearer token, which the
/// mesh handshake never asks for.
pub struct Mesh<'a> {
    store: &'a Store,
}

impl Store {
    pub fn mesh(&self) -> Mesh<'_> {
        Mesh { store: self }
    }
}

impl Mesh<'_> {
    /// A single-use join code. Short-lived and rate limited, exactly like a pairing code — it
    /// authorises one enrolment and then the ed25519 key is the credential forever after.
    pub async fn invite(&self, now: i64, expires_at: i64) -> Result<String> {
        let code = secret::pairing_code()?;
        sqlx::query("INSERT INTO mesh_invites (hash, created_at, expires_at) VALUES (?, ?, ?)")
            .bind(secret::pairing_digest(secret::normalise_code(&code)).await?)
            .bind(now)
            .bind(expires_at)
            .execute(self.store.pool())
            .await?;
        Ok(code)
    }

    /// Marks the code spent in the same statement that claims it, so two nodes racing on one code
    /// cannot both win. A miss charges every outstanding code an attempt.
    pub async fn claim_invite(&self, code: &str, now: i64) -> Result<bool> {
        let hash = secret::pairing_digest(secret::normalise_code(code)).await?;
        let claimed = sqlx::query(
            "UPDATE mesh_invites SET used_at = ?1
             WHERE hash = ?2 AND used_at IS NULL AND expires_at > ?1 AND attempts < ?3
             RETURNING hash",
        )
        .bind(now)
        .bind(&hash)
        .bind(INVITE_ATTEMPT_LIMIT)
        .fetch_optional(self.store.pool())
        .await?;
        if claimed.is_some() {
            return Ok(true);
        }
        sqlx::query(
            "UPDATE mesh_invites SET attempts = attempts + 1 WHERE used_at IS NULL AND expires_at > ?",
        )
        .bind(now)
        .execute(self.store.pool())
        .await?;
        Ok(false)
    }

    pub async fn pending_invites(&self, now: i64) -> Result<u32> {
        let row =
            sqlx::query("SELECT COUNT(*) AS n FROM mesh_invites WHERE used_at IS NULL AND expires_at > ?")
                .bind(now)
                .fetch_one(self.store.pool())
                .await?;
        Ok(row.get::<i64, _>("n") as u32)
    }

    /// The active row holding `node_id` under some *other* key.
    ///
    /// A node id is what a hub routes watches, keystrokes and manage traffic on, and nothing in
    /// the handshake proves one — so it is bound to the key that enrolled with it and no second
    /// key may hold it. A **revoked** row does not hold its id: it has no link and cannot be
    /// dialled back in without a fresh join code, and a machine reinstalled from scratch keeps
    /// the node id in its config while its key is new.
    pub async fn node_id_taken(&self, node_id: &str, except: &str) -> Result<Option<MeshNode>> {
        let row =
            sqlx::query("SELECT * FROM mesh_nodes WHERE node_id = ? AND pubkey != ? AND revoked_at IS NULL")
                .bind(node_id)
                .bind(except)
                .fetch_optional(self.store.pool())
                .await?;
        Ok(row.map(node_from_row))
    }

    /// Re-enrolling a key that is already known keeps its `created_at` and clears a revocation —
    /// which is what an operator asks for by handing out a fresh join code for it.
    ///
    /// **This is the only place a node id and a name are written.** An ordinary reconnect does not
    /// come through here, so what a peer says about itself after it has joined changes nothing an
    /// operator revokes by or a hub routes on.
    pub async fn enrol(
        &self,
        pubkey: &str,
        node_id: &str,
        name: &str,
        role: MeshRole,
        url: Option<&str>,
        now: i64,
    ) -> Result<MeshNode> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("DELETE FROM mesh_forgotten WHERE pubkey = ?")
            .bind(pubkey)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO mesh_nodes (pubkey, node_id, name, role, url, created_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(pubkey) DO UPDATE SET
               node_id = excluded.node_id, name = excluded.name, role = excluded.role,
               url = COALESCE(excluded.url, mesh_nodes.url), revoked_at = NULL",
        )
        .bind(pubkey)
        .bind(node_id)
        .bind(name)
        .bind(role.as_str())
        .bind(url)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(self.node(pubkey).await?.expect("the row just written"))
    }

    /// [`Self::enrol`] for a node this one runs, which nobody handed a join code: what an operator
    /// revoked or forgot stays so. In one statement, because they do it from another process.
    pub async fn enrol_hosted(
        &self,
        pubkey: &str,
        node_id: &str,
        name: &str,
        now: i64,
    ) -> Result<std::result::Result<(), CutOff>> {
        let enrolled = sqlx::query(
            "INSERT INTO mesh_nodes (pubkey, node_id, name, role, created_at)
             SELECT ?1, ?2, ?3, 'peer', ?4
             WHERE NOT EXISTS (SELECT 1 FROM mesh_forgotten WHERE pubkey = ?1)
             ON CONFLICT(pubkey) DO UPDATE SET node_id = excluded.node_id, name = excluded.name
             WHERE revoked_at IS NULL",
        )
        .bind(pubkey)
        .bind(node_id)
        .bind(name)
        .bind(now)
        .execute(self.store.pool())
        .await?;
        if enrolled.rows_affected() > 0 {
            return Ok(Ok(()));
        }
        Ok(Err(match self.node(pubkey).await? {
            Some(_) => CutOff::Revoked,
            None => CutOff::Forgotten,
        }))
    }

    pub async fn forgotten(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("SELECT pubkey FROM mesh_forgotten")
            .fetch_all(self.store.pool())
            .await?;
        Ok(rows.into_iter().map(|row| row.get("pubkey")).collect())
    }

    pub async fn node(&self, pubkey: &str) -> Result<Option<MeshNode>> {
        let row = sqlx::query("SELECT * FROM mesh_nodes WHERE pubkey = ?")
            .bind(pubkey)
            .fetch_optional(self.store.pool())
            .await?;
        Ok(row.map(node_from_row))
    }

    pub async fn nodes(&self, role: MeshRole) -> Result<Vec<MeshNode>> {
        let rows = sqlx::query("SELECT * FROM mesh_nodes WHERE role = ? ORDER BY created_at")
            .bind(role.as_str())
            .fetch_all(self.store.pool())
            .await?;
        Ok(rows.into_iter().map(node_from_row).collect())
    }

    /// Accepts a public key, a fingerprint, a node id or a name, because those are the four
    /// things an operator has in front of them when they decide to cut a node off — and acts only
    /// on the one row that unambiguously answers to it. See [`Self::resolve`].
    pub async fn revoke(&self, needle: &str, now: i64) -> Result<Option<MeshNode>> {
        let Some(node) = self.resolve(needle).await? else {
            return Ok(None);
        };
        sqlx::query("UPDATE mesh_nodes SET revoked_at = ? WHERE pubkey = ? AND revoked_at IS NULL")
            .bind(now)
            .bind(&node.pubkey)
            .execute(self.store.pool())
            .await?;
        self.node(&node.pubkey).await
    }

    pub async fn forget(&self, needle: &str, now: i64) -> Result<Option<MeshNode>> {
        let Some(node) = self.resolve(needle).await? else {
            return Ok(None);
        };
        let mut tx = self.store.pool().begin().await?;
        sqlx::query("INSERT OR REPLACE INTO mesh_forgotten (pubkey, forgotten_at) VALUES (?, ?)")
            .bind(&node.pubkey)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM mesh_nodes WHERE pubkey = ?")
            .bind(&node.pubkey)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(node))
    }

    /// Every row a needle could mean, so an operator can be shown the choice they have to make.
    pub async fn matching(&self, needle: &str) -> Result<Vec<MeshNode>> {
        let rows = sqlx::query("SELECT * FROM mesh_nodes")
            .fetch_all(self.store.pool())
            .await?;
        let needle = needle.trim();
        Ok(rows
            .into_iter()
            .map(node_from_row)
            .filter(|n| {
                n.pubkey == needle || n.fingerprint() == needle || n.node_id == needle || n.name == needle
            })
            .collect())
    }

    /// The one row a destructive gesture may act on.
    ///
    /// The credential is unique and is matched exactly. A **node id** is held by one active row, and
    /// by every revoked one whose machine was added again under a new key: it names the active row,
    /// or the only row there is. A **name** is a needle two active rows can answer to — a peer picks
    /// the name it enrols under, so a machine can take its neighbour's — and it names a node only
    /// while exactly one answers to it. Taking the first match in table order is how `kampr mesh
    /// revoke laptop` cuts off the laptop that was not meant and reports success.
    pub async fn resolve(&self, needle: &str) -> Result<Option<MeshNode>> {
        let rows = self.matching(needle).await?;
        let needle = needle.trim();
        if let Some(node) = rows
            .iter()
            .find(|n| n.pubkey == needle || n.fingerprint() == needle)
        {
            return Ok(Some(node.clone()));
        }
        let active = rows.iter().filter(|n| n.node_id == needle && n.active());
        let all = [active.collect::<Vec<_>>(), rows.iter().collect()];
        let found = all.into_iter().find(|rows| !rows.is_empty());
        Ok(found.filter(|rows| rows.len() == 1).map(|rows| rows[0].clone()))
    }

    pub async fn dial_with(&self, pubkey: &str, gate: Option<&str>, insecure: bool) -> Result<()> {
        sqlx::query("UPDATE mesh_nodes SET gate = ?, insecure = ? WHERE pubkey = ?")
            .bind(gate)
            .bind(insecure)
            .bind(pubkey)
            .execute(self.store.pool())
            .await?;
        Ok(())
    }

    /// `(node_id, pubkey)` of every active row.
    pub async fn bindings(&self) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query("SELECT node_id, pubkey FROM mesh_nodes WHERE revoked_at IS NULL")
            .fetch_all(self.store.pool())
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.get("node_id"), row.get("pubkey")))
            .collect())
    }

    pub async fn touch(&self, pubkey: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE mesh_nodes SET last_seen_at = ? WHERE pubkey = ?")
            .bind(now)
            .bind(pubkey)
            .execute(self.store.pool())
            .await?;
        Ok(())
    }

    /// The authorization row a hub gets on the peer it dials.
    ///
    /// Authentication is the ed25519 handshake and nothing else; this row is what the *session*
    /// layer already checks before every write, so reusing it means a hub is listed alongside the
    /// phones and is cut off the same way. No token is ever minted against it, so a stolen bearer
    /// can never present itself as one — and a revocation here sticks, because the mesh handshake
    /// does not clear it.
    pub async fn hub_device(&self, pubkey: &str, name: &str, now: i64) -> Result<crate::Device> {
        let id = format!("mesh:{}", &pubkey[..pubkey.len().min(16)]);
        sqlx::query(
            "INSERT INTO devices (id, name, role, created_at) VALUES (?, ?, 'full', ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name",
        )
        .bind(&id)
        .bind(name)
        .bind(now)
        .execute(self.store.pool())
        .await?;
        self.store
            .device(&id)
            .await?
            .ok_or_else(|| StoreError::Sql(sqlx::Error::RowNotFound))
    }

    pub async fn expire_invites(&self, now: i64) -> Result<()> {
        sqlx::query("DELETE FROM mesh_invites WHERE expires_at <= ? OR used_at IS NOT NULL")
            .bind(now)
            .execute(self.store.pool())
            .await?;
        Ok(())
    }
}

fn node_from_row(row: sqlx::sqlite::SqliteRow) -> MeshNode {
    MeshNode {
        pubkey: row.get("pubkey"),
        node_id: row.get("node_id"),
        name: row.get("name"),
        role: match row.get::<String, _>("role").as_str() {
            "hub" => MeshRole::Hub,
            _ => MeshRole::Peer,
        },
        url: row.get("url"),
        created_at: row.get("created_at"),
        last_seen_at: row.get("last_seen_at"),
        revoked_at: row.get("revoked_at"),
        gate: row.get("gate"),
        insecure: row.get::<i64, _>("insecure") != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const OTHER: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    async fn store() -> Store {
        Store::open_memory().await.unwrap()
    }

    #[tokio::test]
    async fn a_join_code_enrols_once_and_is_then_spent() {
        let store = store().await;
        let mesh = store.mesh();
        let code = mesh.invite(100, 700).await.unwrap();
        assert!(mesh.claim_invite(&code, 200).await.unwrap());
        assert!(
            !mesh.claim_invite(&code, 200).await.unwrap(),
            "a join code enrols one node, not a queue of them"
        );
    }

    #[tokio::test]
    async fn two_active_keys_cannot_hold_one_node_id() {
        let store = store().await;
        let mesh = store.mesh();
        mesh.enrol(KEY, "01JA", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        assert!(
            mesh.enrol(OTHER, "01JA", "laptop", MeshRole::Peer, None, 100)
                .await
                .is_err(),
            "a second active key took a node id",
        );
        mesh.revoke(KEY, 150).await.unwrap();
        mesh.enrol(OTHER, "01JA", "laptop", MeshRole::Peer, None, 200)
            .await
            .expect("a revoked row holds no id");
    }

    /// A hosted enrolment wrote an id under a second key before anything forbade it, so a herd
    /// from before the index exists; refusing to open it would take the node down on update.
    #[tokio::test]
    async fn a_store_holding_one_node_id_under_two_keys_still_opens_and_keeps_the_newest() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let all = sqlx::migrate!("./migrations");
        let before = sqlx::migrate::Migrator {
            migrations: all
                .migrations
                .iter()
                .filter(|m| m.version < 10)
                .cloned()
                .collect::<Vec<_>>()
                .into(),
            ..sqlx::migrate!("./migrations")
        };
        before.run(&pool).await.unwrap();
        for (key, created) in [(KEY, 100), (OTHER, 200)] {
            sqlx::query("INSERT INTO mesh_nodes (pubkey, node_id, name, role, created_at) VALUES (?, '01JA', 'laptop', 'peer', ?)")
                .bind(key)
                .bind(created)
                .execute(&pool)
                .await
                .unwrap();
        }
        all.run(&pool)
            .await
            .expect("the migration refused a herd it found");
        let active: Vec<String> =
            sqlx::query_scalar("SELECT pubkey FROM mesh_nodes WHERE node_id = '01JA' AND revoked_at IS NULL")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(active, vec![OTHER.to_string()]);
    }

    #[tokio::test]
    async fn a_hub_row_keeps_how_it_is_dialled() {
        let store = store().await;
        let mesh = store.mesh();
        let url = Some("ws://kampr.example.com/mesh");
        mesh.enrol(KEY, "01JA", "front", MeshRole::Hub, url, 100)
            .await
            .unwrap();
        let plain = mesh.node(KEY).await.unwrap().unwrap();
        assert_eq!((plain.gate, plain.insecure), (None, false));
        mesh.dial_with(KEY, Some("s3cret"), true).await.unwrap();
        let hub = mesh.node(KEY).await.unwrap().unwrap();
        assert_eq!((hub.gate.as_deref(), hub.insecure), (Some("s3cret"), true));
        assert!(
            !serde_json::to_string(&hub).unwrap().contains("s3cret"),
            "a row a client is shown carries the gate secret",
        );
    }

    #[tokio::test]
    async fn an_expired_or_unknown_code_never_claims() {
        let store = store().await;
        let mesh = store.mesh();
        let code = mesh.invite(100, 700).await.unwrap();
        assert!(!mesh.claim_invite(&code, 800).await.unwrap());
        assert!(!mesh.claim_invite("ZZZZ-ZZZZ", 200).await.unwrap());
    }

    #[tokio::test]
    async fn guessing_burns_the_outstanding_codes() {
        let store = store().await;
        let mesh = store.mesh();
        let code = mesh.invite(100, 700).await.unwrap();
        for _ in 0..INVITE_ATTEMPT_LIMIT {
            assert!(!mesh.claim_invite("ZZZZ-ZZZZ", 200).await.unwrap());
        }
        assert!(
            !mesh.claim_invite(&code, 200).await.unwrap(),
            "the guessing budget is spent, so the code is dead rather than guessable"
        );
    }

    #[tokio::test]
    async fn an_enrolled_key_is_found_by_every_name_an_operator_has_for_it() {
        let store = store().await;
        let mesh = store.mesh();
        let node = mesh
            .enrol(KEY, "01JNODE", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        for needle in [KEY, "01JNODE", "laptop", &node.fingerprint()] {
            assert_eq!(mesh.resolve(needle).await.unwrap().unwrap().pubkey, KEY);
        }
        assert!(mesh.resolve(OTHER).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn revoking_leaves_the_row_but_kills_the_credential() {
        let store = store().await;
        let mesh = store.mesh();
        mesh.enrol(KEY, "01JNODE", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        assert!(mesh.node(KEY).await.unwrap().unwrap().active());
        let revoked = mesh.revoke("laptop", 200).await.unwrap().unwrap();
        assert!(!revoked.active());
        assert_eq!(revoked.revoked_at, Some(200));
        assert!(mesh.revoke("nobody", 200).await.unwrap().is_none());
    }

    /// A peer chooses the name it enrols under, so two rows answering to one name is something a
    /// hostile machine can arrange. Picking one of them by table order revokes the wrong node and
    /// tells the operator it worked.
    #[tokio::test]
    async fn a_name_two_nodes_answer_to_revokes_neither_of_them() {
        let store = store().await;
        let mesh = store.mesh();
        mesh.enrol(KEY, "01JA", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        let shadow = mesh
            .enrol(OTHER, "01JB", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();

        assert!(
            mesh.revoke("laptop", 200).await.unwrap().is_none(),
            "an ambiguous name revoked something anyway"
        );
        assert!(mesh.node(KEY).await.unwrap().unwrap().active());
        assert!(mesh.node(OTHER).await.unwrap().unwrap().active());
        assert_eq!(
            mesh.matching("laptop").await.unwrap().len(),
            2,
            "and the operator can be told which two"
        );

        // The credential is never ambiguous, and neither is a bound node id.
        assert_eq!(
            mesh.revoke(&shadow.fingerprint(), 300)
                .await
                .unwrap()
                .unwrap()
                .pubkey,
            OTHER
        );
        assert_eq!(mesh.revoke("01JA", 300).await.unwrap().unwrap().pubkey, KEY);
    }

    /// A machine removed and added again over ssh keeps its node id under a new key, and the revoked
    /// row of the old one stays.
    #[tokio::test]
    async fn a_node_id_names_the_active_key_that_holds_it_whichever_row_came_first() {
        for (first, second) in [(KEY, OTHER), (OTHER, KEY)] {
            for forget in [false, true] {
                let store = store().await;
                let mesh = store.mesh();
                for key in [first, second] {
                    mesh.revoke(first, 150).await.unwrap();
                    mesh.enrol(key, "01JA", "laptop", MeshRole::Peer, None, 100)
                        .await
                        .unwrap();
                }
                let acted = match forget {
                    true => mesh.forget("01JA", 200).await.unwrap(),
                    false => mesh.revoke("01JA", 200).await.unwrap(),
                };
                assert_eq!(acted.expect("one active row").pubkey, second, "forget {forget}");
                let old = mesh.node(first).await.unwrap().expect("the old row, untouched");
                assert_eq!(old.revoked_at, Some(150));
                let now = mesh.node(second).await.unwrap();
                match forget {
                    true => assert!(now.is_none()),
                    false => assert_eq!(now.unwrap().revoked_at, Some(200)),
                }
            }
        }
    }

    #[tokio::test]
    async fn a_node_id_that_names_no_one_row_acts_on_none() {
        let store = store().await;
        let mesh = store.mesh();
        for key in [KEY, OTHER] {
            mesh.enrol(key, "01JA", "laptop", MeshRole::Peer, None, 100)
                .await
                .unwrap();
            mesh.revoke(key, 150).await.unwrap();
        }
        assert!(mesh.revoke("01JA", 200).await.unwrap().is_none());
        assert!(mesh.forget("01JA", 200).await.unwrap().is_none());
        assert_eq!(mesh.matching("01JA").await.unwrap().len(), 2);

        assert_eq!(mesh.forget(OTHER, 200).await.unwrap().unwrap().pubkey, OTHER);
        let last = mesh.forget("01JA", 200).await.unwrap();
        assert_eq!(last.expect("the only row left").pubkey, KEY);
    }

    #[tokio::test]
    async fn a_node_id_belongs_to_one_key() {
        let store = store().await;
        let mesh = store.mesh();
        mesh.enrol(KEY, "01JA", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        assert!(mesh.node_id_taken("01JA", OTHER).await.unwrap().is_some());
        assert!(
            mesh.node_id_taken("01JA", KEY).await.unwrap().is_none(),
            "a node reconnecting is not a collision with itself"
        );
        assert!(mesh.node_id_taken("01JB", OTHER).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn re_enrolling_a_revoked_key_brings_it_back_without_a_second_row() {
        let store = store().await;
        let mesh = store.mesh();
        mesh.enrol(KEY, "01JNODE", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        mesh.revoke(KEY, 200).await.unwrap();
        let back = mesh
            .enrol(KEY, "01JNODE", "laptop", MeshRole::Peer, None, 300)
            .await
            .unwrap();
        assert!(back.active());
        assert_eq!(back.created_at, 100, "the same node, not a new one");
        assert_eq!(mesh.nodes(MeshRole::Peer).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_hub_gets_one_device_row_that_no_token_can_ever_present() {
        let store = store().await;
        let mesh = store.mesh();
        let first = mesh.hub_device(KEY, "hub front", 100).await.unwrap();
        let again = mesh.hub_device(KEY, "hub front", 200).await.unwrap();
        assert_eq!(first.id, again.id, "reconnecting reuses the row");
        assert!(first.id.starts_with("mesh:"));
        assert!(first.role.writes());
        assert!(
            store.device_for_token(&first.id, 300).await.unwrap().is_none(),
            "there is no token to present"
        );
    }

    #[tokio::test]
    async fn revoking_a_hubs_device_survives_it_reconnecting() {
        let store = store().await;
        let mesh = store.mesh();
        let device = mesh.hub_device(KEY, "hub front", 100).await.unwrap();
        store.revoke_device(&device.id, 200).await.unwrap();
        let back = mesh.hub_device(KEY, "hub front", 300).await.unwrap();
        assert!(!back.active(400), "the mesh handshake does not undo a revocation");
    }

    #[tokio::test]
    async fn hubs_and_peers_are_listed_apart() {
        let store = store().await;
        let mesh = store.mesh();
        mesh.enrol(KEY, "01JA", "laptop", MeshRole::Peer, None, 100)
            .await
            .unwrap();
        mesh.enrol(
            OTHER,
            "01JB",
            "front",
            MeshRole::Hub,
            Some("wss://kampr.example.com"),
            100,
        )
        .await
        .unwrap();
        assert_eq!(mesh.nodes(MeshRole::Peer).await.unwrap().len(), 1);
        let hubs = mesh.nodes(MeshRole::Hub).await.unwrap();
        assert_eq!(hubs[0].url.as_deref(), Some("wss://kampr.example.com"));
    }
}
