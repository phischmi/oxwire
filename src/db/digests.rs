use anyhow::Result;
use serde::Serialize;

use super::Db;
use crate::digest::doc::DigestDoc;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Digest {
    pub id: i64,
    pub created_at: i64,
    pub batch_id: Option<String>,
    pub source: String,
    pub article_count: i64,
    pub content: String,
    /// Structured digest (JSON of [`DigestDoc`]); `None` for old Markdown digests.
    pub structure: Option<String>,
}

impl Digest {
    pub fn doc(&self) -> Option<DigestDoc> {
        self.structure.as_deref().and_then(DigestDoc::parse)
    }

    /// Short plain-text teaser for lists.
    pub fn preview(&self, max: usize) -> String {
        match self.doc() {
            Some(d) => d.preview(max),
            None => crate::web::views::preview(&self.content, max),
        }
    }
}

pub async fn list(db: &Db, limit: i64, offset: i64) -> Result<Vec<Digest>> {
    Ok(sqlx::query_as::<_, Digest>(
        "SELECT id, created_at, batch_id, source, article_count, content, structure
         FROM digests ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(db)
    .await?)
}

/// Digests created since `since`, newest first.
pub async fn recent(db: &Db, since: i64, limit: i64) -> Result<Vec<Digest>> {
    Ok(sqlx::query_as::<_, Digest>(
        "SELECT id, created_at, batch_id, source, article_count, content, structure
         FROM digests WHERE created_at >= ? ORDER BY created_at DESC, id DESC LIMIT ?",
    )
    .bind(since)
    .bind(limit)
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
        "SELECT id, created_at, batch_id, source, article_count, content, structure FROM digests WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

/// Delete a digest together with its entry in the digest feed.
pub async fn delete(db: &Db, id: i64) -> Result<()> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM digests WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM articles WHERE dedup_key = ?
           AND feed_id IN (SELECT id FROM feeds WHERE kind = ?)",
    )
    .bind(crate::digest::feed_key(id))
    .bind(super::feeds::KIND_DIGEST)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
