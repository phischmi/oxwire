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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialStatus {
    Open,
    /// Insert as already acknowledged with the given reason.
    Acked(&'static str),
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
    let (status_s, acked_at, reason) = match status {
        InitialStatus::Open => ("open", None, None),
        InitialStatus::Acked(r) => ("acked", Some(t), Some(r)),
    };
    let res = sqlx::query(
        "INSERT INTO articles (feed_id, dedup_key, guid, url, title, summary, author,
                               published_at, first_seen_at, status, acked_at, ack_reason)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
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

/// Article as shown in the UI.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct ArticleRow {
    pub id: i64,
    pub feed_id: i64,
    pub feed_name: String,
    pub title: String,
    pub summary: String,
    pub url: Option<String>,
    pub published_at: Option<i64>,
    pub first_seen_at: i64,
    pub status: String,
    pub ack_reason: Option<String>,
}

pub async fn recent(
    db: &Db,
    feed_id: Option<i64>,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<ArticleRow>> {
    Ok(sqlx::query_as::<_, ArticleRow>(
        "SELECT a.id, a.feed_id,
                coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name,
                a.title, a.summary, a.url, a.published_at, a.first_seen_at, a.status, a.ack_reason
         FROM articles a JOIN feeds f ON f.id = a.feed_id
         WHERE (?1 IS NULL OR a.feed_id = ?1) AND (?2 IS NULL OR a.status = ?2)
         ORDER BY a.first_seen_at DESC, a.id DESC LIMIT ?3",
    )
    .bind(feed_id)
    .bind(status)
    .bind(limit)
    .fetch_all(db)
    .await?)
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
                a.url, a.published_at, a.first_seen_at, a.status
         FROM articles_fts
         JOIN articles a ON a.id = articles_fts.rowid
         JOIN feeds f ON f.id = a.feed_id
         WHERE articles_fts MATCH ?1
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
