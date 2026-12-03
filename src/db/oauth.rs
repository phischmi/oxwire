//! OAuth persistence: clients, authorization codes, tokens (hashed).

use anyhow::Result;
use serde::Serialize;

use super::{Db, now};
use crate::util::sha256_hex;

/// Grace period during which a rotated refresh token is still accepted
/// (covers concurrent refreshes / lost responses).
pub const REFRESH_GRACE_SECS: i64 = 120;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Client {
    pub client_id: String,
    pub client_name: Option<String>,
    pub redirect_uris: String,
    pub kind: String,
    pub client_secret_hash: Option<String>,
    pub created_at: i64,
}

impl Client {
    pub fn redirect_uris(&self) -> Vec<String> {
        serde_json::from_str(&self.redirect_uris).unwrap_or_default()
    }
}

pub async fn upsert_client(
    db: &Db,
    client_id: &str,
    name: Option<&str>,
    redirect_uris: &[String],
    kind: &str,
    secret: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO oauth_clients (client_id, client_name, redirect_uris, kind, client_secret_hash, created_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(client_id) DO UPDATE SET client_name = excluded.client_name,
             redirect_uris = excluded.redirect_uris",
    )
    .bind(client_id)
    .bind(name)
    .bind(serde_json::to_string(redirect_uris)?)
    .bind(kind)
    .bind(secret.map(sha256_hex))
    .bind(now())
    .execute(db)
    .await?;
    Ok(())
}

pub async fn get_client(db: &Db, client_id: &str) -> Result<Option<Client>> {
    Ok(sqlx::query_as::<_, Client>(
        "SELECT client_id, client_name, redirect_uris, kind, client_secret_hash, created_at
         FROM oauth_clients WHERE client_id = ?",
    )
    .bind(client_id)
    .fetch_optional(db)
    .await?)
}

pub async fn insert_code(
    db: &Db,
    code: &str,
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    scope: Option<&str>,
    ttl_secs: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO oauth_codes (code_hash, client_id, redirect_uri, code_challenge, scope, expires_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(sha256_hex(code))
    .bind(client_id)
    .bind(redirect_uri)
    .bind(code_challenge)
    .bind(scope)
    .bind(now() + ttl_secs)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Code {
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub scope: Option<String>,
    pub expires_at: i64,
}

/// Consume a code (single use): it is deleted whether or not it is valid.
pub async fn take_code(db: &Db, code: &str) -> Result<Option<Code>> {
    Ok(sqlx::query_as::<_, Code>(
        "DELETE FROM oauth_codes WHERE code_hash = ?
         RETURNING client_id, redirect_uri, code_challenge, scope, expires_at",
    )
    .bind(sha256_hex(code))
    .fetch_optional(db)
    .await?)
}

pub async fn insert_token(
    db: &Db,
    token: &str,
    kind: &str,
    client_id: &str,
    scope: Option<&str>,
    ttl_secs: i64,
) -> Result<()> {
    let t = now();
    sqlx::query(
        "INSERT INTO oauth_tokens (token_hash, kind, client_id, scope, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(sha256_hex(token))
    .bind(kind)
    .bind(client_id)
    .bind(scope)
    .bind(t)
    .bind(t + ttl_secs)
    .execute(db)
    .await?;
    Ok(())
}

/// Validate an access token; returns the client id and records usage.
pub async fn validate_access(db: &Db, token: &str) -> Result<Option<String>> {
    let t = now();
    Ok(sqlx::query_scalar(
        "UPDATE oauth_tokens SET last_used_at = ?1
         WHERE token_hash = ?2 AND kind = 'access' AND revoked_at IS NULL AND expires_at > ?1
         RETURNING client_id",
    )
    .bind(t)
    .bind(sha256_hex(token))
    .fetch_optional(db)
    .await?)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RefreshToken {
    pub client_id: String,
    pub scope: Option<String>,
    pub expires_at: i64,
    pub rotated_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

pub async fn get_refresh(db: &Db, token: &str) -> Result<Option<RefreshToken>> {
    Ok(sqlx::query_as::<_, RefreshToken>(
        "SELECT client_id, scope, expires_at, rotated_at, revoked_at
         FROM oauth_tokens WHERE token_hash = ? AND kind = 'refresh'",
    )
    .bind(sha256_hex(token))
    .fetch_optional(db)
    .await?)
}

pub async fn mark_rotated(db: &Db, token: &str) -> Result<()> {
    let t = now();
    sqlx::query(
        "UPDATE oauth_tokens SET rotated_at = coalesce(rotated_at, ?1), last_used_at = ?1
         WHERE token_hash = ?2",
    )
    .bind(t)
    .bind(sha256_hex(token))
    .execute(db)
    .await?;
    Ok(())
}

/// Revoke all tokens of a client and remove the client.
pub async fn revoke_client(db: &Db, client_id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE oauth_tokens SET revoked_at = ? WHERE client_id = ? AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(client_id)
    .execute(db)
    .await?;
    sqlx::query("DELETE FROM oauth_clients WHERE client_id = ?")
        .bind(client_id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct ClientUsage {
    pub client_id: String,
    pub client_name: Option<String>,
    pub kind: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub active_tokens: i64,
}

/// Clients that currently hold at least one valid token.
pub async fn connected_clients(db: &Db) -> Result<Vec<ClientUsage>> {
    Ok(sqlx::query_as::<_, ClientUsage>(
        "SELECT c.client_id, c.client_name, c.kind, c.created_at,
                max(t.last_used_at) AS last_used_at,
                count(t.token_hash) AS active_tokens
         FROM oauth_clients c
         JOIN oauth_tokens t ON t.client_id = c.client_id
         WHERE t.revoked_at IS NULL AND t.expires_at > ?
         GROUP BY c.client_id
         ORDER BY last_used_at DESC",
    )
    .bind(now())
    .fetch_all(db)
    .await?)
}

/// Remove expired codes/tokens and clients that never obtained a token.
pub async fn prune(db: &Db) -> Result<()> {
    let t = now();
    sqlx::query("DELETE FROM oauth_codes WHERE expires_at < ?")
        .bind(t)
        .execute(db)
        .await?;
    sqlx::query(
        "DELETE FROM oauth_tokens WHERE expires_at < ?1
            OR (revoked_at IS NOT NULL AND revoked_at < ?1 - 86400)
            OR (rotated_at IS NOT NULL AND rotated_at < ?1 - 86400)",
    )
    .bind(t)
    .execute(db)
    .await?;
    sqlx::query(
        "DELETE FROM oauth_clients WHERE created_at < ? AND client_id NOT IN
            (SELECT DISTINCT client_id FROM oauth_tokens)",
    )
    .bind(t - 86_400)
    .execute(db)
    .await?;
    Ok(())
}
