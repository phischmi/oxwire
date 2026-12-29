//! Batch / acknowledgement logic – the core of oxwire.
//!
//! * [`DigestService::create_batch`] snapshots the oldest open articles into a
//!   batch. It never changes article status, so calling it repeatedly without
//!   an ack consumes nothing.
//! * [`DigestService::ack_batch`] marks exactly the articles of that batch as
//!   acknowledged (idempotent) and stores the structured digest (see [`doc`]):
//!   in the archive and as an entry of the digest feed for reader apps.
//! * [`DigestService::housekeeping`] auto-acks articles that stayed open too
//!   long and prunes old data.
//!
//! The MCP tools are a thin layer over this service.

pub mod context;
pub mod doc;

/// SQL condition for "a digest run still has to cover this article" on
/// `articles a`; `?1` is the `skip_read` setting (0/1).
macro_rules! pending_sql {
    () => {
        "a.status = 'open' AND (?1 = 0 OR a.read_at IS NULL)"
    };
}

use std::{collections::HashSet, sync::Arc};

use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use tracing::{info, warn};

use self::doc::{DigestDoc, DigestInput, PreviousStory};
use crate::{
    config::Config,
    db::{self, Db, settings::Settings},
    text::{html_to_text, truncate},
    util::{random_token, ts_rfc3339},
};

/// Hard upper bound for a single batch regardless of settings / tool input.
pub const MAX_BATCH: i64 = 500;
/// Unacknowledged batches are forgotten after this many days.
pub const BATCH_TTL_DAYS: i64 = 7;
/// Article text per batch at most, shared evenly between the articles, so a
/// large batch still fits into one tool result or request.
const TEXT_BUDGET_CHARS: usize = 60_000;
/// Stories of an unread digest go into the next one as long as an article
/// they are based on is not older than this. Keeps the digest from growing
/// forever while the user is away.
const MERGE_DAYS: i64 = 3;

#[derive(Clone)]
pub struct DigestService {
    db: Db,
    cfg: Arc<Config>,
    /// Ids of newly published digests (for push notifications).
    published: tokio::sync::broadcast::Sender<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PendingArticle {
    /// Internal article id.
    pub id: i64,
    /// Name of the feed the article came from.
    pub feed: String,
    /// Default topic configured for the feed. Only a hint – assign each article individually.
    pub default_topic: Option<String>,
    pub title: String,
    /// Teaser/summary from the feed, HTML stripped and shortened.
    pub summary: String,
    /// The article itself as plain text, if oxwire has more than the teaser;
    /// long articles are cut.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub url: Option<String>,
    /// Preview image from the feed, if any. Only use it if the digest format supports images.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    /// Publication date (RFC 3339, UTC) if the feed provides one.
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PendingBatch {
    /// Pass this to `ack_batch` after the digest was delivered. `null` if nothing is pending.
    pub batch_id: Option<String>,
    /// Number of articles in this batch.
    pub batch_size: usize,
    /// Number of open articles in total (including this batch).
    pub total_pending: i64,
    /// Set if no batch was created because fewer articles than this are open:
    /// the user wants no digest yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<i64>,
    /// Open articles that did not fit into this batch.
    pub remaining_after_batch: i64,
    pub articles: Vec<PendingArticle>,
    /// The last digest, if the user has not read it: the new digest replaces
    /// it. Update its stories where the articles bring news (from_previous);
    /// oxwire takes over the others unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_digest: Option<UnreadDigest>,
}

/// The unread digest that the next one replaces.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnreadDigest {
    #[serde(skip)]
    #[schemars(skip)]
    pub id: i64,
    /// When it was published (RFC 3339).
    pub created_at: String,
    pub stories: Vec<UnreadStory>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnreadStory {
    /// For from_previous. Not an article id.
    pub id: i64,
    pub topic: String,
    pub headline: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AckStatus {
    /// The batch was acknowledged now.
    Acknowledged,
    /// The batch had already been acknowledged earlier – nothing changed.
    AlreadyAcknowledged,
    /// No such batch (wrong id or expired). Its articles stay open.
    UnknownBatch,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AckOutcome {
    pub status: AckStatus,
    pub batch_id: String,
    /// Articles switched from open to acknowledged by this call.
    pub acked_now: i64,
    /// Articles of this batch that were already acknowledged before (e.g. by an overlapping batch).
    pub already_acked: i64,
    /// When the batch was acknowledged (RFC 3339).
    pub acked_at: Option<String>,
    /// Whether a digest is archived for this batch.
    pub digest_archived: bool,
    /// Link to the finished digest in oxwire. Post this link in the chat
    /// instead of repeating the digest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest_url: Option<String>,
    /// Notes about the digest input (ignored article ids, dropped stories).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Open articles remaining after this call.
    pub still_pending: i64,
    /// Human-readable summary of what happened.
    pub message: String,
    /// Id of the archived digest (internal; the assistant gets `digest_url`).
    #[serde(skip)]
    #[schemars(skip)]
    pub digest_id: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct PendingRow {
    id: i64,
    feed_name: String,
    topic_name: Option<String>,
    title: String,
    summary: String,
    content_html: Option<String>,
    url: Option<String>,
    image_url: Option<String>,
    published_at: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct BatchRow {
    article_count: i64,
    acked_at: Option<i64>,
    acked_count: Option<i64>,
    digest_id: Option<i64>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HousekeepingReport {
    pub auto_acked: u64,
    pub batches_pruned: u64,
    pub articles_pruned: u64,
}

impl DigestService {
    pub fn new(db: Db, cfg: Arc<Config>) -> Self {
        Self {
            db,
            cfg,
            published: tokio::sync::broadcast::channel(16).0,
        }
    }

    /// Receives the id of every digest published from now on.
    pub fn subscribe_published(&self) -> tokio::sync::broadcast::Receiver<i64> {
        self.published.subscribe()
    }

    fn announce(&self, digest_id: i64) {
        // No receiver (push not running) is fine.
        let _ = self.published.send(digest_id);
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub async fn settings(&self) -> Result<Settings> {
        db::settings::load(&self.db, &self.cfg.defaults).await
    }

    /// (open articles, minimum) if some are open, but fewer than the user
    /// wants for a digest.
    pub async fn too_few_pending(&self) -> Result<Option<(i64, i64)>> {
        let min = self.settings().await?.min_articles;
        let open = self.count_pending().await?;
        Ok((open > 0 && open < min).then_some((open, min)))
    }

    /// [`Self::create_batch`], but without a batch while there are too few
    /// open articles.
    pub async fn create_batch_if_enough(&self, limit: Option<i64>) -> Result<PendingBatch> {
        let Some((open, min)) = self.too_few_pending().await? else {
            return self.create_batch(limit).await;
        };
        db::settings::set_meta(&self.db, "last_pending_call", &db::now().to_string()).await?;
        Ok(PendingBatch {
            batch_id: None,
            batch_size: 0,
            total_pending: open,
            minimum: Some(min),
            remaining_after_batch: 0,
            articles: vec![],
            unread_digest: None,
        })
    }

    /// Snapshot the oldest open articles into a new batch, regardless of the
    /// minimum.
    pub async fn create_batch(&self, limit: Option<i64>) -> Result<PendingBatch> {
        let settings = self.settings().await?;
        let limit = limit.unwrap_or(settings.batch_limit).clamp(1, MAX_BATCH);
        db::settings::set_meta(&self.db, "last_pending_call", &db::now().to_string()).await?;
        let teaser = settings.teaser_chars as usize;

        let mut tx = db::begin_write(&self.db).await?;
        let skip_read = settings.skip_read;
        let total_pending: i64 = sqlx::query_scalar(concat!(
            "SELECT count(*) FROM articles a WHERE ",
            pending_sql!()
        ))
        .bind(skip_read)
        .fetch_one(&mut *tx)
        .await?;
        let rows: Vec<PendingRow> = sqlx::query_as(concat!(
            "SELECT a.id,
                    coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name,
                    t.name AS topic_name, a.title, a.summary,
                    CASE WHEN ?3 > 0 THEN a.content_html END AS content_html, a.url, a.image_url, a.published_at
             FROM articles a
             JOIN feeds f ON f.id = a.feed_id
             LEFT JOIN topics t ON t.id = f.default_topic_id
             WHERE ",
            pending_sql!(),
            " ORDER BY a.first_seen_at, a.id
             LIMIT ?2"
        ))
        .bind(skip_read)
        .bind(limit)
        .bind(settings.article_chars)
        .fetch_all(&mut *tx)
        .await?;

        if rows.is_empty() {
            tx.commit().await?;
            return Ok(PendingBatch {
                batch_id: None,
                batch_size: 0,
                total_pending,
                minimum: None,
                remaining_after_batch: 0,
                articles: vec![],
                unread_digest: None,
            });
        }

        let batch_id = format!("b_{}", random_token(12));
        let unread_digest = if settings.merge_unread() {
            unread_digest(&mut tx).await?
        } else {
            None
        };
        sqlx::query(
            "INSERT INTO batches (id, created_at, article_count, previous_digest_id)
             VALUES (?, ?, ?, ?)",
        )
        .bind(&batch_id)
        .bind(db::now())
        .bind(rows.len() as i64)
        .bind(unread_digest.as_ref().map(|d| d.id))
        .execute(&mut *tx)
        .await?;
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        sqlx::query(
            "INSERT INTO batch_articles (batch_id, article_id)
             SELECT ?, value FROM json_each(?)",
        )
        .bind(&batch_id)
        .bind(serde_json::to_string(&ids)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        let batch_size = rows.len();
        let text_chars = (settings.article_chars as usize).min(TEXT_BUDGET_CHARS / batch_size);
        let articles = rows
            .into_iter()
            .map(|r| PendingArticle {
                id: r.id,
                feed: r.feed_name,
                default_topic: r.topic_name,
                title: r.title,
                text: article_text(r.content_html.as_deref(), &r.summary, teaser, text_chars),
                summary: truncate(&r.summary, teaser),
                url: r.url,
                image_url: r.image_url,
                published_at: r.published_at.map(ts_rfc3339),
            })
            .collect();
        info!(%batch_id, batch_size, total_pending, "batch created");
        Ok(PendingBatch {
            batch_id: Some(batch_id),
            batch_size,
            total_pending,
            minimum: None,
            remaining_after_batch: total_pending - batch_size as i64,
            articles,
            unread_digest,
        })
    }

    /// Acknowledge a batch. Idempotent; unknown ids are not an error.
    ///
    /// A digest is checked before anything changes: if it is unusable the
    /// call fails with [`doc::InvalidDigest`] and the batch stays open.
    pub async fn ack_batch(
        &self,
        batch_id: &str,
        digest: Option<&DigestInput>,
        source: &str,
    ) -> Result<AckOutcome> {
        let batch_id = batch_id.trim();
        let previous = match digest {
            Some(_) => self.previous_of(batch_id).await?,
            None => None,
        };
        let (prepared, warnings) = match digest {
            Some(input) => {
                let topics = db::topics::list(&self.db).await?;
                let fallback = db::topics::fallback_name(&self.db).await?;
                let built = doc::build(
                    &self.db,
                    input,
                    &topics,
                    &fallback,
                    previous.as_ref().map(|(_, p)| p),
                )
                .await?;
                (Some(Prepared::new(built.doc)?), built.warnings)
            }
            None => (None, Vec::new()),
        };
        let prepared = prepared.as_ref();
        let previous_id = previous.map(|(id, _)| id);
        let base = self.cfg.base();
        let url_of = |id: i64| format!("{base}/digests/{id}");
        let now = db::now();
        let mut tx = db::begin_write(&self.db).await?;

        let batch: Option<BatchRow> = sqlx::query_as(
            "SELECT article_count, acked_at, acked_count, digest_id FROM batches WHERE id = ?",
        )
        .bind(batch_id)
        .fetch_optional(&mut *tx)
        .await?;

        let Some(batch) = batch else {
            tx.commit().await?;
            let still_pending = self.count_pending().await?;
            warn!(%batch_id, "ack for unknown batch");
            return Ok(AckOutcome {
                status: AckStatus::UnknownBatch,
                batch_id: batch_id.to_string(),
                acked_now: 0,
                already_acked: 0,
                acked_at: None,
                digest_archived: false,
                digest_url: None,
                digest_id: None,
                warnings,
                still_pending,
                message: format!(
                    "Batch '{batch_id}' is unknown or expired. Nothing was acknowledged; its \
                     articles stay pending and come back with the next get_pending_articles."
                ),
            });
        };

        let members: i64 =
            sqlx::query_scalar("SELECT count(*) FROM batch_articles WHERE batch_id = ?")
                .bind(batch_id)
                .fetch_one(&mut *tx)
                .await?;

        // Already acknowledged: change nothing, except archiving a digest that
        // was not sent the first time.
        if let Some(acked_at) = batch.acked_at {
            let mut digest_id = batch.digest_id;
            if digest_id.is_none()
                && let Some(p) = prepared
            {
                let id = insert_digest(&mut tx, batch_id, source, members, p, now, &base).await?;
                sqlx::query("UPDATE batches SET digest_id = ? WHERE id = ?")
                    .bind(id)
                    .bind(batch_id)
                    .execute(&mut *tx)
                    .await?;
                if let Some(old) = previous_id {
                    db::digests::mark_read(&mut *tx, old).await?;
                }
                digest_id = Some(id);
                tx.commit().await?;
                self.announce(id);
            } else {
                tx.commit().await?;
            }
            let still_pending = self.count_pending().await?;
            return Ok(AckOutcome {
                status: AckStatus::AlreadyAcknowledged,
                batch_id: batch_id.to_string(),
                acked_now: 0,
                already_acked: members,
                acked_at: Some(ts_rfc3339(acked_at)),
                digest_archived: digest_id.is_some(),
                digest_url: digest_id.map(url_of),
                digest_id,
                warnings,
                still_pending,
                message: format!(
                    "Batch '{batch_id}' was already acknowledged at {} ({} articles). Nothing changed.",
                    ts_rfc3339(acked_at),
                    batch.acked_count.unwrap_or(batch.article_count)
                ),
            });
        }

        let acked_now = sqlx::query(
            "UPDATE articles
             SET status = 'acked', acked_at = ?1, ack_reason = 'batch', acked_batch_id = ?2
             WHERE status = 'open'
               AND id IN (SELECT article_id FROM batch_articles WHERE batch_id = ?2)",
        )
        .bind(now)
        .bind(batch_id)
        .execute(&mut *tx)
        .await?
        .rows_affected() as i64;

        // Optionally treat what the digest covered as read (e.g. in reader apps).
        let marked_read = if self.settings().await?.read_on_ack() {
            sqlx::query(
                "UPDATE articles SET read_at = ?1
                 WHERE acked_batch_id = ?2 AND acked_at = ?1 AND read_at IS NULL",
            )
            .bind(now)
            .bind(batch_id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
        } else {
            0
        };

        let digest_id = match prepared {
            Some(p) => {
                let id = insert_digest(&mut tx, batch_id, source, members, p, now, &base).await?;
                if let Some(old) = previous_id {
                    db::digests::mark_read(&mut *tx, old).await?;
                }
                Some(id)
            }
            None => None,
        };
        sqlx::query("UPDATE batches SET acked_at = ?, acked_count = ?, digest_id = ? WHERE id = ?")
            .bind(now)
            .bind(acked_now)
            .bind(digest_id)
            .bind(batch_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if let Some(id) = digest_id {
            self.announce(id);
        }

        let still_pending = self.count_pending().await?;
        let already_acked = members - acked_now;
        info!(%batch_id, acked_now, already_acked, still_pending, marked_read, digest = digest_id.is_some(), "batch acknowledged");
        Ok(AckOutcome {
            status: AckStatus::Acknowledged,
            batch_id: batch_id.to_string(),
            acked_now,
            already_acked,
            acked_at: Some(ts_rfc3339(now)),
            digest_archived: digest_id.is_some(),
            digest_url: digest_id.map(url_of),
            digest_id,
            warnings,
            still_pending,
            message: format!(
                "{acked_now} articles acknowledged.{}{}",
                match digest_id {
                    Some(id) => format!(
                        " Digest published at {} – just give the user this link.",
                        url_of(id)
                    ),
                    None => String::new(),
                },
                if still_pending > 0 {
                    format!(
                        " {still_pending} articles are still pending (new, or not in this \
                         batch) and come with the next run."
                    )
                } else {
                    " Nothing else is pending.".to_string()
                }
            ),
        })
    }

    /// The unread digest a batch was handed out with, and its stories.
    async fn previous_of(&self, batch_id: &str) -> Result<Option<(i64, doc::Previous)>> {
        let id: Option<i64> =
            sqlx::query_scalar("SELECT previous_digest_id FROM batches WHERE id = ?")
                .bind(batch_id)
                .fetch_optional(&self.db)
                .await?
                .flatten();
        let Some(id) = id else { return Ok(None) };
        let mut conn = self.db.acquire().await?;
        let Some(d) = db::digests::get(&self.db, id).await? else {
            return Ok(None);
        };
        let mut stories = previous_stories(&mut conn, &d).await?;
        // Read in the meantime (or already merged by another batch): only
        // what the assistant updated goes into the new digest.
        if !db::digests::is_unread(&mut conn, id).await? {
            stories.iter_mut().for_each(|s| s.keep = false);
        }
        Ok(Some((id, doc::Previous { stories })))
    }

    /// Articles a digest run would still get: open, and unread if read
    /// articles are skipped.
    pub async fn count_pending(&self) -> Result<i64> {
        let skip = self.settings().await?.skip_read;
        Ok(sqlx::query_scalar(concat!(
            "SELECT count(*) FROM articles a WHERE ",
            pending_sql!()
        ))
        .bind(skip)
        .fetch_one(&self.db)
        .await?)
    }

    /// Since when there are enough open articles for a digest: when the one
    /// that reached the minimum was first seen. `None` while there are too few.
    async fn ready_since(&self) -> Result<Option<i64>> {
        let s = self.settings().await?;
        Ok(sqlx::query_scalar(concat!(
            "SELECT a.first_seen_at FROM articles a WHERE ",
            pending_sql!(),
            " ORDER BY a.first_seen_at LIMIT 1 OFFSET ?2"
        ))
        .bind(s.skip_read)
        .bind((s.min_articles - 1).max(0))
        .fetch_optional(&self.db)
        .await?)
    }

    /// Acknowledge open articles older than `days` (by first_seen_at) that no
    /// digest run picked up. Articles that only wait for the minimum stay
    /// open: they expire once a digest has been possible for that long.
    pub async fn auto_ack_expired(&self, days: i64) -> Result<u64> {
        let now = db::now();
        let cutoff = now - days * 86_400;
        let overdue = self.ready_since().await?.is_some_and(|t| t < cutoff);
        let n = sqlx::query(concat!(
            "UPDATE articles AS a SET status = 'acked', acked_at = ?2, ack_reason = 'auto_expired'
             WHERE a.status = 'open' AND a.first_seen_at < ?3 AND (?4 OR NOT (",
            pending_sql!(),
            "))"
        ))
        .bind(self.settings().await?.skip_read)
        .bind(now)
        .bind(cutoff)
        .bind(overdue)
        .execute(&self.db)
        .await?
        .rows_affected();
        if n > 0 {
            warn!(
                count = n,
                days, "auto-acknowledged stale articles (no digest run picked them up)"
            );
        }
        Ok(n)
    }

    /// Manually acknowledge everything that is open (UI action).
    pub async fn ack_all_manual(&self) -> Result<u64> {
        Ok(sqlx::query(
            "UPDATE articles SET status = 'acked', acked_at = ?, ack_reason = 'manual' WHERE status = 'open'",
        )
        .bind(db::now())
        .execute(&self.db)
        .await?
        .rows_affected())
    }

    pub async fn housekeeping(&self) -> Result<HousekeepingReport> {
        let s = self.settings().await?;
        let now = db::now();
        let auto_acked = self.auto_ack_expired(s.auto_ack_days).await?;
        let batches_pruned = sqlx::query(
            "DELETE FROM batches WHERE (acked_at IS NULL AND created_at < ?1)
                                     OR (acked_at IS NOT NULL AND acked_at < ?2)",
        )
        .bind(now - BATCH_TTL_DAYS * 86_400)
        .bind(now - s.retention_days * 86_400)
        .execute(&self.db)
        .await?
        .rows_affected();
        let articles_pruned =
            sqlx::query(
                "DELETE FROM articles WHERE status = 'acked' AND starred_at IS NULL AND first_seen_at < ?",
            )
                .bind(now - s.retention_days * 86_400)
                .execute(&self.db)
                .await?
                .rows_affected();
        db::oauth::prune(&self.db).await?;
        Ok(HousekeepingReport {
            auto_acked,
            batches_pruned,
            articles_pruned,
        })
    }

    /// Hourly housekeeping loop.
    pub async fn run_housekeeping(self, shutdown: tokio_util::sync::CancellationToken) {
        loop {
            match self.housekeeping().await {
                Ok(r) if r.auto_acked + r.batches_pruned + r.articles_pruned > 0 => {
                    info!(?r, "housekeeping done")
                }
                Ok(_) => {}
                Err(e) => warn!(error = ?e, "housekeeping failed"),
            }
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(3600)) => {}
                _ = shutdown.cancelled() => break,
            }
        }
    }

    /// Status figures for the dashboard.
    pub async fn status(&self) -> Result<Status> {
        let open = self.count_pending().await?;
        let (last_ack, last_batch): (Option<i64>, Option<i64>) =
            sqlx::query_as("SELECT max(acked_at), max(created_at) FROM batches")
                .fetch_one(&self.db)
                .await?;
        let oldest_open: Option<i64> = sqlx::query_scalar(concat!(
            "SELECT min(first_seen_at) FROM articles a WHERE ",
            pending_sql!()
        ))
        .bind(self.settings().await?.skip_read)
        .fetch_one(&self.db)
        .await?;
        let last_digest: Option<i64> = sqlx::query_scalar("SELECT max(created_at) FROM digests")
            .fetch_one(&self.db)
            .await?;
        let last_pending_call = db::settings::get_meta(&self.db, "last_pending_call")
            .await?
            .and_then(|v| v.parse().ok());
        Ok(Status {
            open,
            last_ack,
            last_batch,
            oldest_open,
            ready_since: self.ready_since().await?,
            last_digest,
            last_pending_call,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub open: i64,
    pub last_ack: Option<i64>,
    pub last_batch: Option<i64>,
    pub oldest_open: Option<i64>,
    /// Since when there are enough open articles for a digest.
    pub ready_since: Option<i64>,
    pub last_digest: Option<i64>,
    /// Last call of get_pending_articles (also when nothing was pending).
    pub last_pending_call: Option<i64>,
}

/// The article's plain text, at most `max` characters, if it says more than
/// the teaser of `teaser` characters.
fn article_text(html: Option<&str>, summary: &str, teaser: usize, max: usize) -> Option<String> {
    let text = truncate(&html_to_text(html?), max);
    let shown = summary.chars().count().min(teaser);
    (text.chars().count() > shown).then_some(text)
}

/// The last digest for the assistant, if it is unread and has stories that
/// are recent enough.
async fn unread_digest(conn: &mut sqlx::SqliteConnection) -> Result<Option<UnreadDigest>> {
    let Some(d) = db::digests::last_unread(conn).await? else {
        return Ok(None);
    };
    let stories: Vec<UnreadStory> = previous_stories(conn, &d)
        .await?
        .into_iter()
        .filter(|s| s.keep)
        .map(|s| UnreadStory {
            id: s.id,
            topic: s.topic,
            headline: s.item.headline,
            text: s.item.text,
        })
        .collect();
    Ok((!stories.is_empty()).then(|| UnreadDigest {
        id: d.id,
        created_at: ts_rfc3339(d.created_at),
        stories,
    }))
}

/// All stories of a digest; `keep` is set for those that are recent enough.
async fn previous_stories(
    conn: &mut sqlx::SqliteConnection,
    d: &db::digests::Digest,
) -> Result<Vec<PreviousStory>> {
    let Some(doc) = d.doc() else {
        return Ok(Vec::new());
    };
    let since = db::now() - MERGE_DAYS * 86_400;
    let ids: Vec<i64> = doc
        .sections
        .iter()
        .flat_map(|s| &s.items)
        .flat_map(|i| i.sources.iter().map(|s| s.article_id))
        .collect();
    let recent: HashSet<i64> = sqlx::query_scalar(
        "SELECT id FROM articles
         WHERE first_seen_at >= ? AND id IN (SELECT value FROM json_each(?))",
    )
    .bind(since)
    .bind(serde_json::to_string(&ids)?)
    .fetch_all(conn)
    .await?
    .into_iter()
    .collect();
    let mut stories = Vec::new();
    for s in doc.sections {
        for item in s.items {
            let keep = if item.sources.is_empty() {
                d.created_at >= since
            } else {
                item.sources.iter().any(|s| recent.contains(&s.article_id))
            };
            stories.push(PreviousStory {
                id: stories.len() as i64 + 1,
                topic: s.topic.clone(),
                item,
                keep,
            });
        }
    }
    Ok(stories)
}

/// A checked digest, rendered for storage.
struct Prepared {
    doc: DigestDoc,
    structure: String,
    markdown: String,
    feed_html: String,
}

impl Prepared {
    fn new(doc: DigestDoc) -> Result<Self> {
        Ok(Self {
            structure: serde_json::to_string(&doc)?,
            markdown: doc.to_markdown(),
            feed_html: doc::feed_html(&doc),
            doc,
        })
    }
}

/// Title of a digest: the assistant's headline or "Digest vom …".
pub fn digest_title(doc: Option<&DigestDoc>, lang: crate::web::i18n::Lang, ts: i64) -> String {
    match doc.map(|d| d.title.as_str()).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => (lang.tr().digest_default_title)(&lang.datetime(ts)),
    }
}

/// `dedup_key` of a digest's entry in the digest feed.
pub fn feed_key(digest_id: i64) -> String {
    format!("digest:{digest_id}")
}

async fn insert_digest(
    tx: &mut sqlx::SqliteConnection,
    batch_id: &str,
    source: &str,
    count: i64,
    p: &Prepared,
    now: i64,
    base: &str,
) -> Result<i64> {
    let id = sqlx::query(
        "INSERT INTO digests (created_at, batch_id, source, article_count, content, structure)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(now)
    .bind(batch_id)
    .bind(source)
    .bind(count)
    .bind(&p.markdown)
    .bind(&p.structure)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    publish_to_feed(tx, id, p, now, base).await?;
    Ok(id)
}

/// Add the digest as an entry of oxwire's own digest feed, so reader apps
/// (Google Reader API) show it next to the other feeds. The entry is
/// acknowledged right away – it never ends up in a digest itself.
async fn publish_to_feed(
    tx: &mut sqlx::SqliteConnection,
    digest_id: i64,
    p: &Prepared,
    now: i64,
    base: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO feeds (url, title, site_url, kind, full_text, created_at)
         VALUES (?, 'oxwire Digest', ?, ?, 0, ?) ON CONFLICT (url) DO NOTHING",
    )
    .bind(db::feeds::DIGEST_FEED_URL)
    .bind(format!("{base}/digests"))
    .bind(db::feeds::KIND_DIGEST)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let feed_id: i64 = sqlx::query_scalar("SELECT id FROM feeds WHERE url = ?")
        .bind(db::feeds::DIGEST_FEED_URL)
        .fetch_one(&mut *tx)
        .await?;
    let key = feed_key(digest_id);
    sqlx::query(
        "INSERT INTO articles (feed_id, dedup_key, guid, url, title, summary, published_at,
                               first_seen_at, status, acked_at, ack_reason, content_html,
                               image_url, fulltext_state)
         VALUES (?1, ?2, ?2, ?3, ?4, ?5, ?6, ?6, 'acked', ?6, 'manual', ?7, ?8, ?9)
         ON CONFLICT (feed_id, dedup_key) DO NOTHING",
    )
    .bind(feed_id)
    .bind(&key)
    .bind(format!("{base}/digests/{digest_id}"))
    .bind(digest_title(Some(&p.doc), Default::default(), now))
    .bind(p.doc.preview(400))
    .bind(now)
    .bind(&p.feed_html)
    .bind(p.doc.first_image())
    .bind(crate::fulltext::STATE_KEPT)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE feeds SET last_success_at = ?, last_fetched_at = ? WHERE id = ?")
        .bind(now)
        .bind(now)
        .bind(feed_id)
        .execute(&mut *tx)
        .await?;
    Ok(())
}
