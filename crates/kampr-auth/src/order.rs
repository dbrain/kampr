use crate::store::{Store, StoreError};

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
}
