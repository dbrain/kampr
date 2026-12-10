use crate::store::{Store, StoreError};
use std::collections::HashMap;

impl Store {
    pub async fn herd_order(&self) -> Result<Vec<String>, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT node_id FROM herd_order ORDER BY position")
                .fetch_all(self.pool())
                .await?,
        )
    }

    pub async fn set_herd_order(&self, nodes: &[String]) -> Result<(), StoreError> {
        let mut tx = self.pool().begin().await?;
        sqlx::query("DELETE FROM herd_order").execute(&mut *tx).await?;
        for (position, node) in nodes.iter().enumerate() {
            sqlx::query("INSERT INTO herd_order (node_id, position) VALUES (?1, ?2)")
                .bind(node)
                .bind(position as i64)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn machine_tags(&self) -> Result<HashMap<String, Vec<String>>, StoreError> {
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT node_id, tags FROM machine_tags")
            .fetch_all(self.pool())
            .await?;
        Ok(rows
            .into_iter()
            .map(|(node, tags)| (node, tags.split_whitespace().map(String::from).collect()))
            .collect())
    }

    /// No tags forgets the machine.
    pub async fn set_machine_tags(&self, node: &str, tags: &[String]) -> Result<(), StoreError> {
        match tags.is_empty() {
            true => {
                sqlx::query("DELETE FROM machine_tags WHERE node_id = ?1")
                    .bind(node)
                    .execute(self.pool())
                    .await?
            }
            false => {
                sqlx::query(
                    "INSERT INTO machine_tags (node_id, tags) VALUES (?1, ?2) \
                 ON CONFLICT(node_id) DO UPDATE SET tags = excluded.tags",
                )
                .bind(node)
                .bind(tags.join(" "))
                .execute(self.pool())
                .await?
            }
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_last_order_written_is_the_one_read_back_by_the_next_process() {
        let dir = tempfile::tempdir().expect("a dir");
        let path = dir.path().join("kampr.db");
        let store = Store::open(&path).await.expect("a store");
        assert!(store.herd_order().await.unwrap().is_empty());
        for order in [vec!["b", "c", "a"], vec!["a", "b"]] {
            let order: Vec<String> = order.into_iter().map(String::from).collect();
            store.set_herd_order(&order).await.unwrap();
            let reopened = Store::open(&path).await.expect("the store again");
            assert_eq!(reopened.herd_order().await.unwrap(), order);
        }
    }

    #[tokio::test]
    async fn a_machines_tags_are_kept_replaced_and_cleared() {
        let dir = tempfile::tempdir().expect("a dir");
        let path = dir.path().join("kampr.db");
        let store = Store::open(&path).await.expect("a store");
        let tags = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        store.set_machine_tags("a", &tags("work db.v2")).await.unwrap();
        store.set_machine_tags("b", &tags("home")).await.unwrap();
        store.set_machine_tags("a", &tags("work")).await.unwrap();
        store.set_machine_tags("b", &[]).await.unwrap();
        let reopened = Store::open(&path).await.expect("the store again");
        let kept = reopened.machine_tags().await.unwrap();
        assert_eq!(kept, HashMap::from([("a".to_string(), tags("work"))]));
    }
}
