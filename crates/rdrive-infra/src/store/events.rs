use super::*;

impl SqliteStore {
    pub(crate) async fn latest_event_seq(&self, owner_id: &str) -> Result<i64, AppError> {
        sqlx::query_scalar("SELECT COALESCE(MAX(rowid), 0) FROM outbox_events WHERE owner_id = ?")
            .bind(owner_id)
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)
    }

    pub(crate) async fn events_after(
        &self,
        owner_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<ServerEvent>, AppError> {
        let rows = sqlx::query(
            "SELECT rowid AS seq, kind, aggregate_id, payload, created_at
             FROM outbox_events
             WHERE owner_id = ? AND rowid > ?
             ORDER BY rowid
             LIMIT ?",
        )
        .bind(owner_id)
        .bind(after.max(0))
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)?;
        rows.iter()
            .map(|row| {
                let payload: String = row.get("payload");
                Ok(ServerEvent {
                    seq: row.get("seq"),
                    kind: row.get("kind"),
                    aggregate_id: row.get("aggregate_id"),
                    payload: serde_json::from_str(&payload)
                        .unwrap_or(serde_json::Value::String(payload)),
                    created_at: row.get("created_at"),
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }
}
