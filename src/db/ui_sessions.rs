//! Browser sessions of the web UI. Only SHA-256 hashes of cookie values are stored.

use anyhow::Result;

use super::{Db, now};
use crate::util::{random_token, sha256_hex};

/// Sessions expire after this much inactivity.
pub const IDLE_SECS: i64 = 90 * 86_400;
/// `last_used_at` is refreshed at most this often (saves writes on every click).
const TOUCH_SECS: i64 = 3_600;

/// Create a session and return the cookie value.
pub async fn create(db: &Db, user_agent: Option<&str>) -> Result<String> {
    let token = random_token(32);
    let t = now();
    sqlx::query("DELETE FROM ui_sessions WHERE last_used_at < ?")
        .bind(t - IDLE_SECS)
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO ui_sessions (token_hash, created_at, last_used_at, user_agent) VALUES (?, ?, ?, ?)",
    )
    .bind(sha256_hex(&token))
    .bind(t)
    .bind(t)
    .bind(user_agent.map(|u| u.chars().take(200).collect::<String>()))
    .execute(db)
    .await?;
    Ok(token)
}

/// Check a cookie value. Returns `Some(refreshed)` for a valid session, where
/// `refreshed` says whether the idle timer was just reset (so the cookie
/// should be re-issued with a fresh expiry).
pub async fn validate(db: &Db, token: &str) -> Result<Option<bool>> {
    let t = now();
    let hash = sha256_hex(token);
    let last: Option<i64> =
        sqlx::query_scalar("SELECT last_used_at FROM ui_sessions WHERE token_hash = ?")
            .bind(&hash)
            .fetch_optional(db)
            .await?;
    match last {
        Some(l) if l >= t - IDLE_SECS => {
            if l < t - TOUCH_SECS {
                sqlx::query("UPDATE ui_sessions SET last_used_at = ? WHERE token_hash = ?")
                    .bind(t)
                    .bind(&hash)
                    .execute(db)
                    .await?;
                Ok(Some(true))
            } else {
                Ok(Some(false))
            }
        }
        _ => Ok(None),
    }
}

pub async fn delete(db: &Db, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM ui_sessions WHERE token_hash = ?")
        .bind(sha256_hex(token))
        .execute(db)
        .await?;
    Ok(())
}

/// Sign out every session except `keep` (if given). Returns how many were removed.
pub async fn delete_others(db: &Db, keep: Option<&str>) -> Result<u64> {
    let keep = keep.map(sha256_hex).unwrap_or_default();
    Ok(sqlx::query("DELETE FROM ui_sessions WHERE token_hash <> ?")
        .bind(keep)
        .execute(db)
        .await?
        .rows_affected())
}

pub async fn count(db: &Db) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM ui_sessions WHERE last_used_at >= ?")
            .bind(now() - IDLE_SECS)
            .fetch_one(db)
            .await?,
    )
}
