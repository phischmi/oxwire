//! Log of digest runs through the Claude API.

use anyhow::Result;

use super::{Db, now};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ApiRun {
    pub id: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub trigger: String,
    pub model: String,
    pub status: String,
    pub digests: i64,
    pub digest_id: Option<i64>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub error: Option<String>,
}

/// Result of a finished run.
#[derive(Debug, Clone, Default)]
pub struct Finished<'a> {
    pub status: &'a str,
    pub digests: i64,
    pub digest_id: Option<i64>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub error: Option<&'a str>,
}

pub async fn start(db: &Db, trigger: &str, model: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO api_runs (started_at, trigger, model, status) VALUES (?, ?, ?, 'running')
         RETURNING id",
    )
    .bind(now())
    .bind(trigger)
    .bind(model)
    .fetch_one(db)
    .await?)
}

pub async fn finish(db: &Db, id: i64, f: &Finished<'_>) -> Result<()> {
    sqlx::query(
        "UPDATE api_runs SET finished_at = ?, status = ?, digests = ?, digest_id = ?,
                input_tokens = ?, output_tokens = ?, error = ?
         WHERE id = ?",
    )
    .bind(now())
    .bind(f.status)
    .bind(f.digests)
    .bind(f.digest_id)
    .bind(f.input_tokens)
    .bind(f.output_tokens)
    .bind(f.error)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Runs still marked as running belong to a process that has ended.
pub async fn mark_interrupted(db: &Db) -> Result<u64> {
    Ok(sqlx::query(
        "UPDATE api_runs SET status = 'error', finished_at = started_at,
                error = 'interrupted by a restart'
         WHERE status = 'running'",
    )
    .execute(db)
    .await?
    .rows_affected())
}

pub async fn last(db: &Db) -> Result<Option<ApiRun>> {
    Ok(
        sqlx::query_as("SELECT * FROM api_runs ORDER BY started_at DESC, id DESC LIMIT 1")
            .fetch_optional(db)
            .await?,
    )
}

/// Token usage per model since `since`: (model, runs, input, output).
pub async fn usage_since(db: &Db, since: i64) -> Result<Vec<(String, i64, i64, i64)>> {
    Ok(sqlx::query_as(
        "SELECT model, count(*), sum(input_tokens), sum(output_tokens)
         FROM api_runs WHERE started_at >= ? AND status NOT IN ('empty', 'too_few')
         GROUP BY model ORDER BY model",
    )
    .bind(since)
    .fetch_all(db)
    .await?)
}

/// Forget runs older than `before`.
pub async fn prune(db: &Db, before: i64) -> Result<u64> {
    Ok(sqlx::query("DELETE FROM api_runs WHERE started_at < ?")
        .bind(before)
        .execute(db)
        .await?
        .rows_affected())
}
