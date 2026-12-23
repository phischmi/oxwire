//! SQLite access layer. Plain SQL with runtime-checked queries.

pub mod api_runs;
pub mod articles;
pub mod digests;
pub mod feedback;
pub mod feeds;
pub mod filters;
pub mod greader;
pub mod oauth;
pub mod push;
pub mod settings;
pub mod stats;
pub mod topics;
pub mod ui_sessions;

use std::{str::FromStr, time::Duration};

use anyhow::{Context, Result};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

pub type Db = SqlitePool;

/// Current time as unix seconds.
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Open (and create) the database and run migrations.
pub async fn connect(database_url: &str) -> Result<Db> {
    let opts = SqliteConnectOptions::from_str(database_url)
        .with_context(|| format!("invalid database url {database_url}"))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10))
        // Temp tables/sorts in memory: the DB is small and the runtime image
        // has no general-purpose temp directory.
        .pragma("temp_store", "memory");
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await
        .context("opening SQLite database")?;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("running migrations")?;
    Ok(pool)
}

/// Start a write transaction that takes the write lock up front.
/// Avoids `SQLITE_BUSY_SNAPSHOT` when a read is later upgraded to a write.
pub async fn begin_write(db: &Db) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
    Ok(db.begin_with("BEGIN IMMEDIATE").await?)
}
