//! "More / less like this" on digest stories.

use std::collections::HashMap;

use anyhow::Result;

use super::{Db, now};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Feedback {
    pub id: i64,
    pub digest_id: i64,
    pub section_idx: i64,
    pub item_idx: i64,
    pub topic: String,
    pub headline: String,
    pub vote: i64,
    pub created_at: i64,
}

/// A story of a digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StoryRef {
    pub digest_id: i64,
    pub section: i64,
    pub item: i64,
}

/// Votes of one digest by (section, item).
pub async fn votes(db: &Db, digest_id: i64) -> Result<HashMap<(i64, i64), i64>> {
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT section_idx, item_idx, vote FROM story_feedback WHERE digest_id = ?",
    )
    .bind(digest_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(s, i, v)| ((s, i), v)).collect())
}

pub async fn vote(db: &Db, story: StoryRef) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT vote FROM story_feedback WHERE digest_id = ? AND section_idx = ? AND item_idx = ?",
    )
    .bind(story.digest_id)
    .bind(story.section)
    .bind(story.item)
    .fetch_optional(db)
    .await?
    .unwrap_or(0))
}

/// Store a vote (1 or -1); the same vote again removes it. Returns the vote
/// now in place (0 = none).
pub async fn toggle(
    db: &Db,
    story: StoryRef,
    topic: &str,
    headline: &str,
    vote: i64,
) -> Result<i64> {
    if self::vote(db, story).await? == vote {
        sqlx::query(
            "DELETE FROM story_feedback WHERE digest_id = ? AND section_idx = ? AND item_idx = ?",
        )
        .bind(story.digest_id)
        .bind(story.section)
        .bind(story.item)
        .execute(db)
        .await?;
        return Ok(0);
    }
    sqlx::query(
        "INSERT INTO story_feedback
             (digest_id, section_idx, item_idx, topic, headline, vote, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (digest_id, section_idx, item_idx)
         DO UPDATE SET vote = excluded.vote, created_at = excluded.created_at",
    )
    .bind(story.digest_id)
    .bind(story.section)
    .bind(story.item)
    .bind(topic)
    .bind(headline)
    .bind(vote)
    .bind(now())
    .execute(db)
    .await?;
    Ok(vote)
}

/// The newest feedback since `since`, at most `per_vote` of each kind.
pub async fn recent(db: &Db, since: i64, per_vote: i64) -> Result<Vec<Feedback>> {
    Ok(sqlx::query_as(
        "SELECT * FROM (
             SELECT *, row_number() OVER (PARTITION BY vote ORDER BY created_at DESC, id DESC) AS n
             FROM story_feedback WHERE created_at >= ?
         ) WHERE n <= ? ORDER BY created_at DESC, id DESC",
    )
    .bind(since)
    .bind(per_vote)
    .fetch_all(db)
    .await?)
}

/// For the settings page, newest first.
pub async fn list(db: &Db, limit: i64) -> Result<Vec<Feedback>> {
    Ok(
        sqlx::query_as("SELECT * FROM story_feedback ORDER BY created_at DESC, id DESC LIMIT ?")
            .bind(limit)
            .fetch_all(db)
            .await?,
    )
}

pub async fn count(db: &Db) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM story_feedback")
        .fetch_one(db)
        .await?)
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM story_feedback WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}
