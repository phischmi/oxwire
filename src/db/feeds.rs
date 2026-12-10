use anyhow::Result;
use serde::Serialize;

use super::{Db, now};

/// `feeds.kind` of the feed that carries oxwire's own digests (reader apps).
pub const KIND_DIGEST: &str = "digest";
/// Fixed pseudo-URL of the digest feed (never fetched).
pub const DIGEST_FEED_URL: &str = "oxwire:digests";

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Feed {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub custom_title: Option<String>,
    pub site_url: Option<String>,
    pub default_topic_id: Option<i64>,
    pub enabled: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_fetched_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub error_count: i64,
    pub last_error: Option<String>,
    pub created_at: i64,
    /// Full-article override: None = global setting, 0 = off, 1 = on.
    pub full_text: Option<i64>,
    /// "rss" for polled feeds, "digest" for oxwire's own digest feed.
    pub kind: String,
    /// Remove recurring blocks (ads, "follow us" bars) from articles.
    pub strip_boilerplate: bool,
}

impl Feed {
    /// Name shown to users and the AI.
    pub fn display_name(&self) -> &str {
        self.custom_title
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(Some(self.title.as_str()).filter(|s| !s.is_empty()))
            .unwrap_or(&self.url)
    }

    pub fn is_digest(&self) -> bool {
        self.kind == KIND_DIGEST
    }

    pub fn has_error(&self) -> bool {
        self.error_count > 0
    }
}

/// Feed row with joined topic name and article counts, for the UI.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct FeedOverview {
    #[sqlx(flatten)]
    pub feed: Feed,
    pub topic_name: Option<String>,
    pub article_count: i64,
    pub open_count: i64,
    pub unread_count: i64,
}

macro_rules! cols {
    () => {
        "f.id, f.url, f.title, f.custom_title, f.site_url, f.default_topic_id, f.enabled, \
     f.etag, f.last_modified, f.last_fetched_at, f.last_success_at, f.error_count, f.last_error, f.created_at, f.full_text, f.kind, f.strip_boilerplate"
    };
}

pub async fn list(db: &Db) -> Result<Vec<Feed>> {
    Ok(sqlx::query_as::<_, Feed>(concat!("SELECT ", cols!(),  " FROM feeds f WHERE f.kind = 'rss' ORDER BY lower(coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url))"))
    .fetch_all(db)
    .await?)
}

/// Polled feeds with counts (the digest feed is left out).
pub async fn overview(db: &Db) -> Result<Vec<FeedOverview>> {
    overview_inner(db, false).await
}

/// Like [`overview`], including the digest feed (for reader apps).
pub async fn overview_all(db: &Db) -> Result<Vec<FeedOverview>> {
    overview_inner(db, true).await
}

async fn overview_inner(db: &Db, include_digest: bool) -> Result<Vec<FeedOverview>> {
    Ok(sqlx::query_as::<_, FeedOverview>(concat!(
        "SELECT ",
        cols!(),
        ", t.name AS topic_name,
                coalesce(c.total, 0) AS article_count,
                coalesce(c.open, 0) AS open_count,
                coalesce(c.unread, 0) AS unread_count
         FROM feeds f
         LEFT JOIN topics t ON t.id = f.default_topic_id
         LEFT JOIN (SELECT feed_id, count(*) AS total,
                           sum(status = 'open') AS open,
                           sum(read_at IS NULL) AS unread
                    FROM articles GROUP BY feed_id) c ON c.feed_id = f.id
         WHERE ?1 OR f.kind = 'rss'
         ORDER BY f.error_count > 0 DESC,
                  lower(coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url))"
    ))
    .bind(include_digest)
    .fetch_all(db)
    .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Feed>> {
    Ok(
        sqlx::query_as::<_, Feed>(concat!("SELECT ", cols!(), " FROM feeds f WHERE f.id = ?"))
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_by_url(db: &Db, url: &str) -> Result<Option<Feed>> {
    Ok(
        sqlx::query_as::<_, Feed>(concat!("SELECT ", cols!(), " FROM feeds f WHERE f.url = ?"))
            .bind(url)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn failing(db: &Db) -> Result<Vec<Feed>> {
    Ok(sqlx::query_as::<_, Feed>(concat!(
        "SELECT ",
        cols!(),
        " FROM feeds f WHERE f.error_count > 0 AND f.enabled = 1 ORDER BY f.error_count DESC"
    ))
    .fetch_all(db)
    .await?)
}

#[derive(Debug, Clone, Default)]
pub struct NewFeed {
    pub url: String,
    pub custom_title: Option<String>,
    pub site_url: Option<String>,
    pub default_topic_id: Option<i64>,
}

/// Insert a feed; returns `None` if the URL already exists.
pub async fn create(db: &Db, f: &NewFeed) -> Result<Option<i64>> {
    let res = sqlx::query(
        "INSERT INTO feeds (url, custom_title, site_url, default_topic_id, created_at)
         VALUES (?, ?, ?, ?, ?) ON CONFLICT(url) DO NOTHING",
    )
    .bind(f.url.trim())
    .bind(
        f.custom_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    )
    .bind(&f.site_url)
    .bind(f.default_topic_id)
    .bind(now())
    .execute(db)
    .await?;
    Ok((res.rows_affected() > 0).then(|| res.last_insert_rowid()))
}

pub async fn update(
    db: &Db,
    id: i64,
    url: &str,
    custom_title: Option<&str>,
    default_topic_id: Option<i64>,
    enabled: bool,
) -> Result<()> {
    // Changing the URL invalidates the cache validators and error state.
    sqlx::query(
        "UPDATE feeds SET
            etag = CASE WHEN url = ?1 THEN etag ELSE NULL END,
            last_modified = CASE WHEN url = ?1 THEN last_modified ELSE NULL END,
            error_count = CASE WHEN url = ?1 THEN error_count ELSE 0 END,
            last_error = CASE WHEN url = ?1 THEN last_error ELSE NULL END,
            last_fetched_at = CASE WHEN url = ?1 THEN last_fetched_at ELSE NULL END,
            url = ?1, custom_title = ?2, default_topic_id = ?3, enabled = ?4
         WHERE id = ?5",
    )
    .bind(url.trim())
    .bind(custom_title.map(str::trim).filter(|s| !s.is_empty()))
    .bind(default_topic_id)
    .bind(enabled)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_full_text(db: &Db, id: i64, value: Option<i64>) -> Result<()> {
    sqlx::query("UPDATE feeds SET full_text = ? WHERE id = ?")
        .bind(value.map(|v| v.clamp(0, 1)))
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn set_strip_boilerplate(db: &Db, id: i64, on: bool) -> Result<()> {
    sqlx::query("UPDATE feeds SET strip_boilerplate = ? WHERE id = ?")
        .bind(on)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Number of block fingerprints currently treated as recurring.
pub async fn boilerplate_count(db: &Db, id: i64) -> Result<usize> {
    let h: Option<String> = sqlx::query_scalar("SELECT boilerplate_hashes FROM feeds WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .flatten();
    Ok(h.as_deref()
        .map(|h| crate::boilerplate::split(h).count())
        .unwrap_or(0))
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM feeds WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Mark feed as due on the next scheduler tick.
pub async fn mark_due(db: &Db, id: i64) -> Result<()> {
    sqlx::query("UPDATE feeds SET last_fetched_at = NULL WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Feeds whose next poll is due. Failing feeds back off exponentially
/// (interval * 2^(errors-1), capped at 24h).
pub async fn due(db: &Db, interval_secs: i64, at: i64) -> Result<Vec<Feed>> {
    Ok(sqlx::query_as::<_, Feed>(concat!(
        "SELECT ",
        cols!(),
        " FROM feeds f
         WHERE f.enabled = 1 AND f.kind = 'rss' AND (
            f.last_fetched_at IS NULL OR
            f.last_fetched_at + min(?1 * (1 << min(max(f.error_count - 1, 0), 6)), 86400) <= ?2
         )
         ORDER BY f.last_fetched_at IS NOT NULL, f.last_fetched_at"
    ))
    .bind(interval_secs)
    .bind(at)
    .fetch_all(db)
    .await?)
}

pub async fn record_success(
    db: &Db,
    id: i64,
    title: Option<&str>,
    site_url: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<()> {
    let t = now();
    sqlx::query(
        "UPDATE feeds SET
            title = coalesce(?, title),
            site_url = coalesce(?, site_url),
            etag = ?, last_modified = ?,
            last_fetched_at = ?, last_success_at = ?,
            error_count = 0, last_error = NULL
         WHERE id = ?",
    )
    .bind(title.filter(|s| !s.is_empty()))
    .bind(site_url.filter(|s| !s.is_empty()))
    .bind(etag)
    .bind(last_modified)
    .bind(t)
    .bind(t)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// 304 Not Modified: success without new content.
pub async fn record_not_modified(db: &Db, id: i64) -> Result<()> {
    let t = now();
    sqlx::query(
        "UPDATE feeds SET last_fetched_at = ?, last_success_at = ?, error_count = 0, last_error = NULL WHERE id = ?",
    )
    .bind(t)
    .bind(t)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn record_error(db: &Db, id: i64, error: &str) -> Result<()> {
    let msg: String = error.chars().take(500).collect();
    sqlx::query(
        "UPDATE feeds SET last_fetched_at = ?, error_count = error_count + 1, last_error = ? WHERE id = ?",
    )
    .bind(now())
    .bind(msg)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}
