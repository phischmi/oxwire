#![allow(dead_code)]

use std::sync::Arc;

use oxwire::{config::Config, db};

pub struct TestDb {
    pub db: db::Db,
    pub cfg: Arc<Config>,
    _dir: tempfile::TempDir,
}

pub async fn setup() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("test.db").display());
    let db = db::connect(&url).await.unwrap();
    TestDb {
        db,
        cfg: Arc::new(Config::for_tests(url)),
        _dir: dir,
    }
}

pub async fn count_open(db: &db::Db) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM articles WHERE status = 'open'")
        .fetch_one(db)
        .await
        .unwrap()
}

/// Insert a feed and return its id.
pub async fn add_feed(db: &db::Db, url: &str) -> i64 {
    db::feeds::create(
        db,
        &db::feeds::NewFeed {
            url: url.into(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .unwrap()
}

/// Insert `n` open articles into a feed, keys prefixed by `prefix`.
pub async fn add_articles(db: &db::Db, feed_id: i64, prefix: &str, n: usize) -> Vec<i64> {
    let mut conn = db.acquire().await.unwrap();
    let mut ids = Vec::new();
    for i in 0..n {
        let a = db::articles::NewArticle {
            dedup_key: format!("g:{prefix}-{i}"),
            title: format!("{prefix} {i}"),
            summary: format!("Teaser {prefix} {i}"),
            url: Some(format!("https://example.com/{prefix}/{i}")),
            ..Default::default()
        };
        assert!(
            db::articles::insert(&mut conn, feed_id, &a, db::articles::InitialStatus::Open)
                .await
                .unwrap()
        );
        ids.push(
            sqlx::query_scalar("SELECT last_insert_rowid()")
                .fetch_one(&mut *conn)
                .await
                .unwrap(),
        );
    }
    ids
}

/// A one-story digest for `ack_batch`.
pub fn digest(
    topic: &str,
    headline: &str,
    article_ids: &[i64],
) -> oxwire::digest::doc::DigestInput {
    use oxwire::digest::doc::{DigestInput, ItemInput, SectionInput};
    DigestInput {
        sections: vec![SectionInput {
            topic: topic.into(),
            items: vec![ItemInput {
                headline: headline.into(),
                text: "Zwei Sätze. Zur Meldung.".into(),
                article_ids: article_ids.to_vec(),
                ..Default::default()
            }],
        }],
        ..Default::default()
    }
}
