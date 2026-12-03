//! Credentials and session tokens for the Google Reader API.

use anyhow::Result;

use super::{Db, now};
use crate::util::{ct_eq, random_token, sha256_hex};

const USER_KEY: &str = "meta:greader_user";
const PW_KEY: &str = "meta:greader_pw_sha256";
pub const DEFAULT_USER: &str = "oxwire";

async fn get(db: &Db, key: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn user(db: &Db) -> Result<String> {
    Ok(get(db, USER_KEY)
        .await?
        .unwrap_or_else(|| DEFAULT_USER.to_string()))
}

pub async fn enabled(db: &Db) -> Result<bool> {
    Ok(get(db, PW_KEY).await?.is_some())
}

/// Store a new user name and (generated, high-entropy) password. All
/// existing app sessions are signed out.
pub async fn set_credentials(db: &Db, user: &str, password: &str) -> Result<()> {
    let mut tx = super::begin_write(db).await?;
    for (k, v) in [(USER_KEY, user.to_string()), (PW_KEY, sha256_hex(password))] {
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(k)
        .bind(v)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("DELETE FROM greader_tokens")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn disable(db: &Db) -> Result<()> {
    let mut tx = super::begin_write(db).await?;
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(PW_KEY)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM greader_tokens")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn check_login(db: &Db, user: &str, password: &str) -> Result<bool> {
    let Some(hash) = get(db, PW_KEY).await? else {
        return Ok(false);
    };
    let user_ok = ct_eq(
        &self::user(db).await?.to_lowercase(),
        &user.trim().to_lowercase(),
    );
    Ok(ct_eq(&hash, &sha256_hex(password)) && user_ok)
}

/// Issue a long-lived session token (apps keep it until it is rejected).
pub async fn issue_token(db: &Db) -> Result<String> {
    let token = random_token(32);
    sqlx::query("INSERT INTO greader_tokens (token_hash, created_at) VALUES (?, ?)")
        .bind(sha256_hex(&token))
        .bind(now())
        .execute(db)
        .await?;
    Ok(token)
}

pub async fn verify_token(db: &Db, token: &str) -> Result<bool> {
    let t = now();
    // Touch at most every 10 minutes to avoid a write per request.
    let found: Option<Option<i64>> =
        sqlx::query_scalar("SELECT last_used_at FROM greader_tokens WHERE token_hash = ?")
            .bind(sha256_hex(token))
            .fetch_optional(db)
            .await?;
    match found {
        None => Ok(false),
        Some(last) => {
            if last.is_none_or(|l| t - l > 600) {
                sqlx::query("UPDATE greader_tokens SET last_used_at = ? WHERE token_hash = ?")
                    .bind(t)
                    .bind(sha256_hex(token))
                    .execute(db)
                    .await?;
            }
            Ok(true)
        }
    }
}

/// (number of sessions, last use)
pub async fn sessions(db: &Db) -> Result<(i64, Option<i64>)> {
    Ok(sqlx::query_as(
        "SELECT count(*), max(coalesce(last_used_at, created_at)) FROM greader_tokens",
    )
    .fetch_one(db)
    .await?)
}
