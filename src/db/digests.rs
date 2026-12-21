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

/// The newest digest, if its entry in the digest feed is still unread.
pub async fn last_unread(conn: &mut sqlx::SqliteConnection) -> Result<Option<Digest>> {
    let last = sqlx::query_as::<_, Digest>(
        "SELECT id, created_at, batch_id, source, article_count, content, structure
         FROM digests ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await?;
    match last {
        Some(d) if is_unread(conn, d.id).await? => Ok(Some(d)),
        _ => Ok(None),
    }
}

/// Whether a digest's entry in the digest feed exists and is unread.
pub async fn is_unread(conn: &mut sqlx::SqliteConnection, id: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM articles WHERE dedup_key = ? AND read_at IS NULL
           AND feed_id IN (SELECT id FROM feeds WHERE kind = ?))",
    )
    .bind(crate::digest::feed_key(id))
    .bind(super::feeds::KIND_DIGEST)
    .fetch_one(conn)
    .await?)
}

/// Mark a digest read, for the web UI and reader apps alike.
pub async fn mark_read(db: impl sqlx::SqliteExecutor<'_>, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE articles SET read_at = ? WHERE dedup_key = ? AND read_at IS NULL
           AND feed_id IN (SELECT id FROM feeds WHERE kind = ?)",
    )
    .bind(super::now())
    .bind(crate::digest::feed_key(id))
    .bind(super::feeds::KIND_DIGEST)
    .execute(db)
    .await?;
    Ok(())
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
