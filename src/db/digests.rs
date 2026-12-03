use anyhow::Result;
use serde::Serialize;

use super::Db;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Digest {
    pub id: i64,
    pub created_at: i64,
    pub batch_id: Option<String>,
    pub source: String,
    pub article_count: i64,
    pub content: String,
}

pub async fn list(db: &Db, limit: i64, offset: i64) -> Result<Vec<Digest>> {
    Ok(sqlx::query_as::<_, Digest>(
        "SELECT id, created_at, batch_id, source, article_count, content
         FROM digests ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(db)
    .await?)
}

pub async fn count(db: &Db) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM digests")
        .fetch_one(db)
        .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Digest>> {
    Ok(sqlx::query_as::<_, Digest>(
        "SELECT id, created_at, batch_id, source, article_count, content FROM digests WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM digests WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}
