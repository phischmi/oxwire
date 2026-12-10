//! Background feed poller.
//!
//! A simple loop: every minute (or when woken) it polls all feeds whose
//! interval has elapsed. The interval is read from the settings on every
//! tick, so UI changes apply without a restart.

pub mod fetch;
pub mod parse;

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use tokio::{
    sync::{Notify, Semaphore},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::{
    boilerplate,
    config::Config,
    db::{self, Db, articles::InitialStatus, feeds::Feed},
};

const TICK: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Poller {
    db: Db,
    cfg: Arc<Config>,
    client: reqwest::Client,
    wake: Arc<Notify>,
    pub fulltext: crate::fulltext::FullText,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PollResult {
    pub new_articles: usize,
    pub not_modified: bool,
}

impl Poller {
    pub fn new(db: Db, cfg: Arc<Config>) -> Result<Self> {
        let client = fetch::build_client(&cfg.user_agent, cfg.feed_timeout)?;
        Ok(Self {
            fulltext: crate::fulltext::FullText::new(db.clone(), &cfg)?,
            db,
            cfg,
            client,
            wake: Arc::new(Notify::new()),
        })
    }

    /// HTTP client for feed requests (also used for feed discovery).
    pub fn http(&self) -> &reqwest::Client {
        &self.client
    }

    /// Ask the loop to run a tick now (e.g. after adding a feed).
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub async fn run(self, shutdown: CancellationToken) {
        info!("poller started");
        loop {
            let work = async {
                if let Err(e) = self.poll_due().await {
                    warn!(error = ?e, "poll tick failed");
                }
                if let Err(e) = boilerplate::backfill(&self.db).await {
                    warn!(error = ?e, "boilerplate backfill failed");
                }
                if let Err(e) = self.load_full_texts().await {
                    warn!(error = ?e, "full-text tick failed");
                }
                if let Err(e) = self.load_page_images().await {
                    warn!(error = ?e, "page-image tick failed");
                }
            };
            tokio::select! {
                _ = work => {}
                _ = shutdown.cancelled() => break,
            }
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = self.wake.notified() => {}
                _ = shutdown.cancelled() => break,
            }
        }
        info!("poller stopped");
    }

    /// Fetch full articles for new items of feeds that only ship teasers.
    pub async fn load_full_texts(&self) -> Result<usize> {
        let settings = db::settings::load(&self.db, &self.cfg.defaults).await?;
        self.fulltext.run_pending(settings.full_text()).await
    }

    /// Take preview images from article pages for entries without one.
    pub async fn load_page_images(&self) -> Result<usize> {
        let settings = db::settings::load(&self.db, &self.cfg.defaults).await?;
        if !settings.page_images() {
            return Ok(0);
        }
        self.fulltext.run_page_images(settings.full_text()).await
    }

    /// Poll all due feeds with bounded concurrency.
    pub async fn poll_due(&self) -> Result<usize> {
        let settings = db::settings::load(&self.db, &self.cfg.defaults).await?;
        let feeds = db::feeds::due(&self.db, settings.poll_interval_min * 60, db::now()).await?;
        if feeds.is_empty() {
            return Ok(0);
        }
        debug!(count = feeds.len(), "polling due feeds");
        let sem = Arc::new(Semaphore::new(self.cfg.fetch_concurrency));
        let mut set = JoinSet::new();
        for feed in feeds {
            let this = self.clone();
            let sem = sem.clone();
            let auto_ack_days = settings.auto_ack_days;
            set.spawn(async move {
                let _permit = sem.acquire_owned().await;
                this.poll_feed(&feed, auto_ack_days).await
            });
        }
        let mut total = 0;
        while let Some(res) = set.join_next().await {
            if let Ok(Ok(r)) = res {
                total += r.new_articles;
            }
        }
        if total > 0 {
            info!(new_articles = total, "poll finished");
        }
        Ok(total)
    }

    /// Fetch and store one feed. Errors are recorded on the feed and also
    /// returned.
    pub async fn poll_feed(&self, feed: &Feed, auto_ack_days: i64) -> Result<PollResult> {
        if feed.is_digest() {
            // oxwire's own digest feed is written on ack, never fetched.
            return Ok(PollResult {
                new_articles: 0,
                not_modified: true,
            });
        }
        match self.poll_feed_inner(feed, auto_ack_days).await {
            Ok(r) => Ok(r),
            Err(e) => {
                let msg = format!("{e:#}");
                warn!(feed_id = feed.id, url = %feed.url, error = %msg, "feed fetch failed");
                db::feeds::record_error(&self.db, feed.id, &msg).await?;
                Err(e)
            }
        }
    }

    async fn poll_feed_inner(&self, feed: &Feed, auto_ack_days: i64) -> Result<PollResult> {
        let outcome = fetch::fetch(&self.client, feed).await?;
        let fetch::FetchOutcome::Body {
            bytes,
            etag,
            last_modified,
            final_url,
        } = outcome
        else {
            db::feeds::record_not_modified(&self.db, feed.id).await?;
            return Ok(PollResult {
                new_articles: 0,
                not_modified: true,
            });
        };

        let now = db::now();
        let parsed = parse::parse_feed(&bytes, &final_url, now)?;
        let new = store_entries(&self.db, feed, &parsed.entries, auto_ack_days, now).await?;
        db::feeds::record_success(
            &self.db,
            feed.id,
            parsed.title.as_deref(),
            parsed.site_url.as_deref(),
            etag.as_deref(),
            last_modified.as_deref(),
        )
        .await?;
        if new > 0 {
            debug!(feed_id = feed.id, new, "stored new articles");
        }
        Ok(PollResult {
            new_articles: new,
            not_modified: false,
        })
    }
}

/// Insert parsed entries. Entries older than `auto_ack_days` are stored as
/// already acknowledged, so adding a feed with a long history (or a feed
/// re-surfacing old items) does not flood the next digest.
pub async fn store_entries(
    db: &Db,
    feed: &Feed,
    entries: &[db::articles::NewArticle],
    auto_ack_days: i64,
    now: i64,
) -> Result<usize> {
    let cutoff = now - auto_ack_days * 86_400;
    let first_import = feed.last_success_at.is_none();
    let rules = db::filters::load(db).await?;
    // Block fingerprints before taking the write lock (HTML parsing).
    let hashes: Vec<Vec<boilerplate::Hash>> = entries
        .iter()
        .map(|a| {
            a.content_html
                .as_deref()
                .map(boilerplate::block_hashes)
                .unwrap_or_default()
        })
        .collect();
    let mut tx = db::begin_write(db).await?;
    // Only entries not stored yet are new evidence for recurring blocks.
    let mut fresh = Vec::with_capacity(entries.len());
    for a in entries {
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM articles WHERE feed_id = ? AND dedup_key = ?)",
        )
        .bind(feed.id)
        .bind(&a.dedup_key)
        .fetch_one(&mut *tx)
        .await?;
        fresh.push(!known);
    }
    let recurring = if feed.strip_boilerplate {
        let incoming: Vec<_> = hashes
            .iter()
            .zip(&fresh)
            .filter(|(_, f)| **f)
            .map(|(h, _)| h.clone())
            .collect();
        boilerplate::detect(&mut tx, feed.id, &incoming).await?
    } else {
        Default::default()
    };
    let mut new = 0;
    for ((a, h), _) in entries.iter().zip(&hashes).zip(&fresh).filter(|(_, f)| **f) {
        let mut a = a.clone();
        a.block_hashes = Some(boilerplate::join(h));
        if let Some(c) = boilerplate::clean_entry(
            a.content_html.as_deref(),
            &a.summary,
            a.summary_html.as_deref(),
            &recurring,
        ) {
            a.content_html = c.content_html;
            a.summary = c.summary;
            a.boilerplate_html = c.boilerplate_html;
        }
        let filtered = rules.verdict(&db::filters::Candidate {
            feed_id: feed.id,
            title: &a.title,
            summary: &a.summary,
            url: a.url.as_deref(),
        });
        let status = match (filtered, a.published_at) {
            (Some(rule), _) => InitialStatus::Filtered(rule),
            (None, Some(p)) if p < cutoff => InitialStatus::Acked(if first_import {
                "initial_import"
            } else {
                "auto_expired"
            }),
            _ => InitialStatus::Open,
        };
        if db::articles::insert(&mut tx, feed.id, &a, status).await? {
            new += 1;
        }
    }
    if feed.strip_boilerplate {
        // Blocks recognised just now are also taken out of earlier articles.
        boilerplate::apply_to_feed(&mut tx, feed.id, &recurring).await?;
    }
    tx.commit().await?;
    Ok(new)
}
