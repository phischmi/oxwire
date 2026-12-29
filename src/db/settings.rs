//! Runtime settings: env values are defaults, UI changes are stored in the DB.

use anyhow::Result;
use serde::Serialize;

use super::Db;
use crate::config::SettingDefaults;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Settings {
    pub poll_interval_min: i64,
    pub batch_limit: i64,
    /// No digest as long as fewer articles are pending; 0 = no minimum.
    pub min_articles: i64,
    pub auto_ack_days: i64,
    pub teaser_chars: i64,
    /// Article text per article handed to the assistant; 0 = teasers only.
    pub article_chars: i64,
    pub retention_days: i64,
    pub stale_ack_hours: i64,
    /// 1 = read articles are left out of digests.
    pub skip_read: i64,
    /// 1 = articles of an acknowledged batch are marked read.
    pub read_on_ack: i64,
    /// 1 = the last digest is worked into the next one if it is still unread.
    pub merge_unread: i64,
    /// 1 = fetch full articles for feeds that only ship a teaser.
    pub full_text: i64,
    /// 1 = take a preview image from the article page when the feed has none.
    pub page_images: i64,
}

/// (key, min, max)
pub const BOUNDS: &[(&str, i64, i64)] = &[
    ("poll_interval_min", 5, 1440),
    ("batch_limit", 10, 500),
    ("min_articles", 0, 500),
    ("auto_ack_days", 1, 60),
    ("teaser_chars", 100, 2000),
    ("article_chars", 0, 20_000),
    ("retention_days", 7, 3650),
    ("stale_ack_hours", 1, 168),
    ("skip_read", 0, 1),
    ("read_on_ack", 0, 1),
    ("merge_unread", 0, 1),
    ("full_text", 0, 1),
    ("page_images", 0, 1),
];

pub fn clamp(key: &str, v: i64) -> i64 {
    BOUNDS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, lo, hi)| v.clamp(*lo, *hi))
        .unwrap_or(v)
}

pub async fn load(db: &Db, d: &SettingDefaults) -> Result<Settings> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM settings")
        .fetch_all(db)
        .await?;
    let get = |key: &str, default: i64| -> i64 {
        rows.iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.parse().ok())
            .map(|v| clamp(key, v))
            .unwrap_or_else(|| clamp(key, default))
    };
    Ok(Settings {
        poll_interval_min: get("poll_interval_min", d.poll_interval_min),
        batch_limit: get("batch_limit", d.batch_limit),
        min_articles: get("min_articles", d.min_articles),
        auto_ack_days: get("auto_ack_days", d.auto_ack_days),
        teaser_chars: get("teaser_chars", d.teaser_chars),
        article_chars: get("article_chars", d.article_chars),
        retention_days: get("retention_days", d.retention_days),
        stale_ack_hours: get("stale_ack_hours", d.stale_ack_hours),
        skip_read: get("skip_read", d.skip_read),
        read_on_ack: get("read_on_ack", d.read_on_ack),
        merge_unread: get("merge_unread", d.merge_unread),
        full_text: get("full_text", d.full_text),
        page_images: get("page_images", d.page_images),
    })
}

pub async fn set(db: &Db, key: &str, value: i64) -> Result<()> {
    anyhow::ensure!(
        BOUNDS.iter().any(|(k, _, _)| *k == key),
        "unknown setting {key}"
    );
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(clamp(key, value).to_string())
    .execute(db)
    .await?;
    Ok(())
}

/// Remove a stored override so the env default applies again.
pub async fn reset(db: &Db, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

/// Free-text setting: the user's wishes for the digest, handed to the assistant.
pub const DIGEST_PREFERENCES: &str = "digest_preferences";
pub const MAX_PREFERENCES_CHARS: usize = 2000;

/// Read a free-text setting (empty if unset).
pub async fn get_text(db: &Db, key: &str) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(db)
            .await?
            .unwrap_or_default(),
    )
}

/// Store a free-text setting; an empty value removes it.
pub async fn set_text(db: &Db, key: &str, value: &str) -> Result<()> {
    let value = value.replace("\r\n", "\n");
    let value = value.trim();
    if value.is_empty() {
        return reset(db, key).await;
    }
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(crate::text::truncate(value, MAX_PREFERENCES_CHARS))
    .execute(db)
    .await?;
    Ok(())
}

/// Internal bookkeeping values (not user settings), stored with a `meta:` prefix.
pub async fn set_meta(db: &Db, key: &str, value: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(format!("meta:{key}"))
    .bind(value)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn get_meta(db: &Db, key: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(format!("meta:{key}"))
            .fetch_optional(db)
            .await?,
    )
}

impl Settings {
    pub fn skip_read(&self) -> bool {
        self.skip_read != 0
    }

    pub fn read_on_ack(&self) -> bool {
        self.read_on_ack != 0
    }

    pub fn merge_unread(&self) -> bool {
        self.merge_unread != 0
    }

    pub fn full_text(&self) -> bool {
        self.full_text != 0
    }

    pub fn page_images(&self) -> bool {
        self.page_images != 0
    }
}
