use anyhow::Result;
use serde::Serialize;

use super::{Db, now};

/// Default name of the implicit catch-all topic. The topic is not stored in
/// the `topics` table; its name can be changed (settings key below).
pub const DEFAULT_FALLBACK_TOPIC: &str = "Other";
const FALLBACK_KEY: &str = "fallback_topic";
pub const FALLBACK_DESCRIPTION: &str =
    "Anything that does not clearly fit one of the other topics.";

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Topic {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub sort_order: i64,
}

pub async fn list(db: &Db) -> Result<Vec<Topic>> {
    Ok(sqlx::query_as::<_, Topic>(
        "SELECT id, name, description, sort_order FROM topics ORDER BY sort_order, name",
    )
    .fetch_all(db)
    .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Topic>> {
    Ok(sqlx::query_as::<_, Topic>(
        "SELECT id, name, description, sort_order FROM topics WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

pub async fn find_by_name(db: &Db, name: &str) -> Result<Option<Topic>> {
    Ok(sqlx::query_as::<_, Topic>(
        "SELECT id, name, description, sort_order FROM topics WHERE name = ? COLLATE NOCASE",
    )
    .bind(name.trim())
    .fetch_optional(db)
    .await?)
}

pub async fn create(db: &Db, name: &str, description: &str, sort_order: i64) -> Result<i64> {
    let id = sqlx::query(
        "INSERT INTO topics (name, description, sort_order, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind(name.trim())
    .bind(description.trim())
    .bind(sort_order)
    .bind(now())
    .execute(db)
    .await?
    .last_insert_rowid();
    Ok(id)
}

pub async fn update(
    db: &Db,
    id: i64,
    name: &str,
    description: &str,
    sort_order: i64,
) -> Result<()> {
    sqlx::query("UPDATE topics SET name = ?, description = ?, sort_order = ? WHERE id = ?")
        .bind(name.trim())
        .bind(description.trim())
        .bind(sort_order)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM topics WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Current name of the catch-all topic.
pub async fn fallback_name(db: &Db) -> Result<String> {
    let name = super::settings::get_text(db, FALLBACK_KEY).await?;
    Ok(if name.is_empty() {
        DEFAULT_FALLBACK_TOPIC.to_string()
    } else {
        name
    })
}

/// Rename the catch-all topic. The caller checks for collisions.
pub async fn set_fallback_name(db: &Db, name: &str) -> Result<()> {
    super::settings::set_text(db, FALLBACK_KEY, name.trim()).await
}

/// True if `name` is the catch-all topic's name `fallback`.
pub fn is_reserved(name: &str, fallback: &str) -> bool {
    name.trim().to_lowercase() == fallback.trim().to_lowercase()
}
