//! Figures for the statistics page.
//!
//! An article counts at the time it was published, or first seen if the feed
//! gives no date or one in the future.

use anyhow::Result;

use super::Db;

/// (feed id, time) of every article published since `since`. Leaves out
/// oxwire's own digest feed.
pub async fn published_since(db: &Db, since: i64) -> Result<Vec<(i64, i64)>> {
    // The first condition follows from the second and lets SQLite use the
    // index on first_seen_at.
    Ok(sqlx::query_as(
        "SELECT a.feed_id, min(coalesce(a.published_at, a.first_seen_at), a.first_seen_at) AS at
         FROM articles a JOIN feeds f ON f.id = a.feed_id
         WHERE a.first_seen_at >= ?1
           AND min(coalesce(a.published_at, a.first_seen_at), a.first_seen_at) >= ?1
           AND f.kind = 'rss'",
    )
    .bind(since)
    .fetch_all(db)
    .await?)
}

/// (feed id, time of its latest stored article).
pub async fn latest_per_feed(db: &Db) -> Result<Vec<(i64, i64)>> {
    Ok(sqlx::query_as(
        "SELECT feed_id, max(min(coalesce(published_at, first_seen_at), first_seen_at))
         FROM articles GROUP BY feed_id",
    )
    .fetch_all(db)
    .await?)
}
