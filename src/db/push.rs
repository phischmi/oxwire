//! Web Push subscriptions.

use anyhow::Result;

use super::{Db, now};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Subscription {
    pub id: i64,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub lang: String,
    pub label: String,
    pub created_at: i64,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub fail_count: i64,
}

pub struct NewSubscription<'a> {
    pub endpoint: &'a str,
    pub p256dh: &'a str,
    pub auth: &'a str,
    pub lang: &'a str,
    pub label: &'a str,
}

/// Store a subscription; the same endpoint again replaces its keys.
pub async fn upsert(db: &Db, s: &NewSubscription<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO push_subscriptions (endpoint, p256dh, auth, lang, label, created_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (endpoint) DO UPDATE SET
             p256dh = excluded.p256dh, auth = excluded.auth, lang = excluded.lang,
             label = excluded.label, last_error = NULL, fail_count = 0",
    )
    .bind(s.endpoint)
    .bind(s.p256dh)
    .bind(s.auth)
    .bind(s.lang)
    .bind(s.label)
    .bind(now())
    .execute(db)
    .await?;
    Ok(())
}

pub async fn list(db: &Db) -> Result<Vec<Subscription>> {
    Ok(
        sqlx::query_as("SELECT * FROM push_subscriptions ORDER BY created_at, id")
            .fetch_all(db)
            .await?,
    )
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM push_subscriptions WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delete_endpoint(db: &Db, endpoint: &str) -> Result<()> {
    sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = ?")
        .bind(endpoint)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delivered(db: &Db, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE push_subscriptions SET last_ok_at = ?, last_error = NULL, fail_count = 0
         WHERE id = ?",
    )
    .bind(now())
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn failed(db: &Db, id: i64, error: &str) -> Result<()> {
    sqlx::query(
        "UPDATE push_subscriptions SET last_error = ?, fail_count = fail_count + 1 WHERE id = ?",
    )
    .bind(error)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}
