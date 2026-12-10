use anyhow::Result;
use serde::Serialize;

use super::{Db, now};

/// A parsed feed entry ready for insertion.
#[derive(Debug, Clone, Default)]
pub struct NewArticle {
    pub dedup_key: String,
    pub guid: Option<String>,
    pub url: Option<String>,
    pub title: String,
    pub summary: String,
    pub author: Option<String>,
    pub published_at: Option<i64>,
    /// Sanitised HTML body for reading (see `poller::parse`).
    pub content_html: Option<String>,
    pub image_url: Option<String>,
    /// HTML the teaser was made from (not stored; lets the teaser be cleaned
    /// like the content, see [`crate::boilerplate`]).
    pub summary_html: Option<String>,
    /// Fingerprints of the content's blocks (see [`crate::boilerplate`]).
    pub block_hashes: Option<String>,
    /// Blocks removed from the content as recurring boilerplate.
    pub boilerplate_html: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialStatus {
    Open,
    /// Insert as already acknowledged with the given reason.
    Acked(&'static str),
    /// Removed by the filter rule with this id: acknowledged and read.
    Filtered(i64),
}

/// Insert an article unless (feed_id, dedup_key) already exists.
/// Returns true if a new row was inserted.
pub async fn insert(
    conn: &mut sqlx::SqliteConnection,
    feed_id: i64,
    a: &NewArticle,
    status: InitialStatus,
) -> Result<bool> {
    let t = now();
    let (status_s, acked_at, reason, filtered_by) = match status {
        InitialStatus::Open => ("open", None, None, None),
        InitialStatus::Acked(r) => ("acked", Some(t), Some(r), None),
        InitialStatus::Filtered(rule) => ("acked", Some(t), Some("manual"), Some(rule)),
    };
    let res = sqlx::query(
        "INSERT INTO articles (feed_id, dedup_key, guid, url, title, summary, author,
                               published_at, first_seen_at, status, acked_at, ack_reason,
                               content_html, image_url, filtered_by, read_at,
                               block_hashes, boilerplate_html)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(feed_id, dedup_key) DO NOTHING",
    )
    .bind(feed_id)
    .bind(&a.dedup_key)
    .bind(&a.guid)
    .bind(&a.url)
    .bind(&a.title)
    .bind(&a.summary)
    .bind(&a.author)
    .bind(a.published_at)
    .bind(t)
    .bind(status_s)
    .bind(acked_at)
    .bind(reason)
    .bind(&a.content_html)
    .bind(&a.image_url)
    .bind(filtered_by)
    .bind(filtered_by.map(|_| t))
    .bind(&a.block_hashes)
    .bind(&a.boilerplate_html)
    .execute(&mut *conn)
    .await?;
    Ok(res.rows_affected() > 0)
}

pub async fn count_open(db: &Db) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM articles WHERE status = 'open'")
            .fetch_one(db)
            .await?,
    )
}

/// Article as shown in UI lists.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct ArticleRow {
    pub id: i64,
    pub feed_id: i64,
    pub feed_name: String,
    pub title: String,
    pub summary: String,
    pub url: Option<String>,
    pub image_url: Option<String>,
    pub author: Option<String>,
    pub published_at: Option<i64>,
    pub first_seen_at: i64,
    pub status: String,
    pub ack_reason: Option<String>,
    pub read_at: Option<i64>,
    pub starred_at: Option<i64>,
    pub filtered_by: Option<i64>,
}

macro_rules! row_cols {
    () => {
        "a.id, a.feed_id,
         coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name,
         a.title, a.summary, a.url, a.image_url, a.author, a.published_at, a.first_seen_at,
         a.status, a.ack_reason, a.read_at, a.starred_at, a.filtered_by"
    };
}

/// Filter for [`list`]. All conditions are combined with AND.
#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    pub feed_id: Option<i64>,
    pub topic_id: Option<i64>,
    pub unread_only: bool,
    pub starred_only: bool,
    /// "open" / "acked"
    pub status: Option<String>,
    /// Keyset cursor: only rows older than (first_seen_at, id).
    pub before: Option<(i64, i64)>,
    pub limit: i64,
}

/// Newest first.
pub async fn list(db: &Db, f: &ListFilter) -> Result<Vec<ArticleRow>> {
    let (bt, bid) = f.before.unzip();
    Ok(sqlx::query_as::<_, ArticleRow>(concat!(
        "SELECT ",
        row_cols!(),
        " FROM articles a JOIN feeds f ON f.id = a.feed_id
         WHERE (?1 IS NULL OR a.feed_id = ?1)
           AND (?2 IS NULL OR f.default_topic_id = ?2)
           AND (?3 = 0 OR a.read_at IS NULL)
           AND (?4 = 0 OR a.starred_at IS NOT NULL)
           AND (?5 IS NULL OR a.status = ?5)
           AND (?6 IS NULL OR a.first_seen_at < ?6 OR (a.first_seen_at = ?6 AND a.id < ?7))
         ORDER BY a.first_seen_at DESC, a.id DESC LIMIT ?8"
    ))
    .bind(f.feed_id)
    .bind(f.topic_id)
    .bind(f.unread_only)
    .bind(f.starred_only)
    .bind(&f.status)
    .bind(bt)
    .bind(bid)
    .bind(f.limit)
    .fetch_all(db)
    .await?)
}

/// Which of these article ids still exist.
pub async fn existing_ids(db: &Db, ids: &[i64]) -> Result<std::collections::HashSet<i64>> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let rows: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM articles WHERE id IN (SELECT value FROM json_each(?))")
            .bind(serde_json::to_string(ids)?)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().collect())
}

pub async fn get(db: &Db, id: i64) -> Result<Option<ArticleRow>> {
    Ok(sqlx::query_as::<_, ArticleRow>(concat!(
        "SELECT ",
        row_cols!(),
        " FROM articles a JOIN feeds f ON f.id = a.feed_id WHERE a.id = ?"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?)
}

pub async fn content_html(db: &Db, id: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT content_html FROM articles WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?
            .flatten(),
    )
}

/// Blocks removed from an article as recurring boilerplate.
pub async fn boilerplate_html(db: &Db, id: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT boilerplate_html FROM articles WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?
            .flatten()
            .filter(|h: &String| !h.trim().is_empty()),
    )
}

/// Full-text state of an article (see [`crate::fulltext`]).
pub async fn fulltext_state(db: &Db, id: i64) -> Result<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT fulltext_state FROM articles WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?
            .flatten(),
    )
}

/// Neighbours in the default list order (newest first): (newer, older).
pub async fn neighbours(db: &Db, a: &ArticleRow) -> Result<(Option<i64>, Option<i64>)> {
    let newer = sqlx::query_scalar(
        "SELECT id FROM articles WHERE first_seen_at > ?1 OR (first_seen_at = ?1 AND id > ?2)
         ORDER BY first_seen_at, id LIMIT 1",
    )
    .bind(a.first_seen_at)
    .bind(a.id)
    .fetch_optional(db)
    .await?;
    let older = sqlx::query_scalar(
        "SELECT id FROM articles WHERE first_seen_at < ?1 OR (first_seen_at = ?1 AND id < ?2)
         ORDER BY first_seen_at DESC, id DESC LIMIT 1",
    )
    .bind(a.first_seen_at)
    .bind(a.id)
    .fetch_optional(db)
    .await?;
    Ok((newer, older))
}

/// Oldest unread article newer than nothing in particular – "next unread".
pub async fn next_unread(db: &Db, after: &ArticleRow) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM articles
         WHERE read_at IS NULL AND id <> ?2
           AND (first_seen_at < ?1 OR (first_seen_at = ?1 AND id < ?2))
         ORDER BY first_seen_at DESC, id DESC LIMIT 1",
    )
    .bind(after.first_seen_at)
    .bind(after.id)
    .fetch_optional(db)
    .await?)
}

/// Mark articles read or unread. Returns the number of rows changed.
pub async fn set_read(db: &Db, ids: &[i64], read: bool) -> Result<u64> {
    set_flag(
        db,
        "UPDATE articles SET read_at = CASE WHEN ?1 THEN ?2 END
         WHERE id IN (SELECT value FROM json_each(?3)) AND (read_at IS NULL) = ?1",
        ids,
        read,
    )
    .await
}

pub async fn set_starred(db: &Db, ids: &[i64], starred: bool) -> Result<u64> {
    set_flag(
        db,
        "UPDATE articles SET starred_at = CASE WHEN ?1 THEN ?2 END
         WHERE id IN (SELECT value FROM json_each(?3)) AND (starred_at IS NULL) = ?1",
        ids,
        starred,
    )
    .await
}

/// Set or clear a timestamp flag (`read_at` / `starred_at`) with `sql`.
/// Returns the number of articles whose state changed.
async fn set_flag(db: &Db, sql: &'static str, ids: &[i64], on: bool) -> Result<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    Ok(sqlx::query(sql)
        .bind(on)
        .bind(now())
        .bind(serde_json::to_string(ids)?)
        .execute(db)
        .await?
        .rows_affected())
}

/// Mark everything matching (feed, topic, first seen up to `until`) as read.
pub async fn mark_all_read(
    db: &Db,
    feed_id: Option<i64>,
    topic_id: Option<i64>,
    until: i64,
) -> Result<u64> {
    Ok(sqlx::query(
        "UPDATE articles SET read_at = ?1
         WHERE read_at IS NULL AND first_seen_at <= ?2
           AND (?3 IS NULL OR feed_id = ?3)
           AND (?4 IS NULL OR feed_id IN (SELECT id FROM feeds WHERE default_topic_id = ?4))",
    )
    .bind(now())
    .bind(until)
    .bind(feed_id)
    .bind(topic_id)
    .execute(db)
    .await?
    .rows_affected())
}

pub async fn count_unread(db: &Db) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM articles WHERE read_at IS NULL")
            .fetch_one(db)
            .await?,
    )
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct SearchHit {
    pub id: i64,
    pub feed_name: String,
    pub title: String,
    pub snippet: String,
    pub url: Option<String>,
    pub published_at: Option<i64>,
    pub first_seen_at: i64,
    pub status: String,
    pub image_url: Option<String>,
    pub read_at: Option<i64>,
    pub starred_at: Option<i64>,
}

/// Turn free text into a safe FTS5 query: every term quoted, prefix match,
/// all terms required.
pub fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '(' | ')' | ':' | '^' | '*' | '+' | '-')
        })
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .take(12)
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

pub async fn search(db: &Db, query: &str, since: i64, limit: i64) -> Result<Vec<SearchHit>> {
    let Some(q) = fts_query(query) else {
        return Ok(vec![]);
    };
    Ok(sqlx::query_as::<_, SearchHit>(
        "SELECT a.id,
                coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name,
                a.title,
                snippet(articles_fts, -1, '', '', '…', 24) AS snippet,
                a.url, a.published_at, a.first_seen_at, a.status,
                a.image_url, a.read_at, a.starred_at
         FROM articles_fts
         JOIN articles a ON a.id = articles_fts.rowid
         JOIN feeds f ON f.id = a.feed_id
         WHERE articles_fts MATCH ?1 AND f.kind = 'rss'
           AND coalesce(a.published_at, a.first_seen_at) >= ?2
         ORDER BY bm25(articles_fts, 3.0, 1.0), a.first_seen_at DESC
         LIMIT ?3",
    )
    .bind(q)
    .bind(since)
    .bind(limit)
    .fetch_all(db)
    .await?)
}
