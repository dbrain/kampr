use crate::store::{Store, StoreError};
use std::collections::HashMap;

/// A machine that never comes back keeps its sessions' visits, so the oldest go.
const KEPT: i64 = 2048;

/// Longer than this with no visit is a rest.
const REST: i64 = 4 * 3600;
const RESTS: i64 = 60;

/// From and to, in unix seconds.
pub type Rest = (i64, i64);

impl Store {
    pub async fn visits(&self) -> Result<HashMap<String, i64>, StoreError> {
        let rows: Vec<(String, i64)> = sqlx::query_as("SELECT pane_id, at FROM visits")
            .fetch_all(self.pool())
            .await?;
        Ok(rows.into_iter().collect())
    }

    /// Oldest first.
    pub async fn rests(&self) -> Result<Vec<Rest>, StoreError> {
        Ok(
            sqlx::query_as("SELECT from_at, to_at FROM rests ORDER BY from_at")
                .fetch_all(self.pool())
                .await?,
        )
    }

    /// Whether the visit ended a rest, which is then kept beside it.
    pub async fn set_visit(&self, pane: &str, at: i64) -> Result<bool, StoreError> {
        let mut tx = self.pool().begin().await?;
        let last: Option<i64> = sqlx::query_scalar("SELECT at FROM visited_last")
            .fetch_optional(&mut *tx)
            .await?;
        let rested = last.filter(|last| at - last > REST);
        if let Some(from) = rested {
            sqlx::query("INSERT OR REPLACE INTO rests (from_at, to_at) VALUES (?1, ?2)")
                .bind(from)
                .bind(at)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "DELETE FROM rests WHERE from_at NOT IN \
                 (SELECT from_at FROM rests ORDER BY from_at DESC LIMIT ?1)",
            )
            .bind(RESTS)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO visited_last (only_row, at) VALUES (1, ?1) \
             ON CONFLICT(only_row) DO UPDATE SET at = max(at, excluded.at)",
        )
        .bind(at)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO visits (pane_id, at) VALUES (?1, ?2) \
             ON CONFLICT(pane_id) DO UPDATE SET at = excluded.at",
        )
        .bind(pane)
        .bind(at)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM visits WHERE pane_id NOT IN \
             (SELECT pane_id FROM visits ORDER BY at DESC, pane_id LIMIT ?1)",
        )
        .bind(KEPT)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rested.is_some())
    }

    pub async fn forget_visits(&self, panes: &[String]) -> Result<(), StoreError> {
        let mut tx = self.pool().begin().await?;
        for pane in panes {
            sqlx::query("DELETE FROM visits WHERE pane_id = ?1")
                .bind(pane)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_visit_is_kept_moved_and_forgotten_and_the_oldest_give_way() {
        let dir = tempfile::tempdir().expect("a dir");
        let path = dir.path().join("kampr.db");
        let store = Store::open(&path).await.expect("a store");
        for (pane, at) in [("n/a", 10), ("n/b", 20), ("n/a", 30)] {
            store.set_visit(pane, at).await.unwrap();
        }
        store
            .forget_visits(&["n/b".into(), "n/never".into()])
            .await
            .unwrap();
        let reopened = Store::open(&path).await.expect("the store again");
        assert_eq!(
            reopened.visits().await.unwrap(),
            HashMap::from([("n/a".to_string(), 30)])
        );

        sqlx::query(
            "WITH RECURSIVE many(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM many WHERE n < ?1) \
             INSERT INTO visits SELECT 'n/' || n, 100 + n FROM many",
        )
        .bind(KEPT - 1)
        .execute(store.pool())
        .await
        .unwrap();
        store.set_visit("n/last", 100 + KEPT).await.unwrap();
        let kept = store.visits().await.unwrap();
        assert_eq!(kept.len() as i64, KEPT);
        assert!(!kept.contains_key("n/a"), "the oldest stayed");
    }

    #[tokio::test]
    async fn more_than_four_hours_between_visits_is_a_rest_whatever_became_of_the_sessions() {
        let dir = tempfile::tempdir().expect("a dir");
        let path = dir.path().join("kampr.db");
        let store = Store::open(&path).await.expect("a store");
        let hour = 3600;
        for (pane, at, ended) in [
            ("n/a", hour, false),
            ("n/b", 5 * hour, false),
            ("n/a", 9 * hour + 1, true),
            ("n/b", 10 * hour, false),
        ] {
            assert_eq!(store.set_visit(pane, at).await.unwrap(), ended, "{pane} at {at}");
        }
        store.forget_visits(&["n/a".into(), "n/b".into()]).await.unwrap();
        let store = Store::open(&path).await.expect("the store again");
        assert!(store.set_visit("n/c", 30 * hour).await.unwrap());
        assert!(
            !store.set_visit("n/c", 29 * hour).await.unwrap(),
            "a clock set back"
        );
        assert!(!store.set_visit("n/c", 33 * hour).await.unwrap());
        assert_eq!(
            store.rests().await.unwrap(),
            [(5 * hour, 9 * hour + 1), (10 * hour, 30 * hour)]
        );

        for n in 0..RESTS {
            store.set_visit("n/c", (40 + n * 5) * hour).await.unwrap();
        }
        let rests = store.rests().await.unwrap();
        assert_eq!(rests.len() as i64, RESTS);
        assert_eq!(rests[0], (33 * hour, 40 * hour), "the newest are kept");
    }
}
