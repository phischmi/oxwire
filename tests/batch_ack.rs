mod common;

use oxwire::{
    db,
    digest::{AckStatus, DigestService},
};

fn service(t: &common::TestDb) -> DigestService {
    DigestService::new(t.db.clone(), t.cfg.clone())
}

#[tokio::test]
async fn empty_pending_returns_no_batch() {
    let t = common::setup().await;
    let b = service(&t).create_batch(None).await.unwrap();
    assert!(b.batch_id.is_none());
    assert_eq!(b.total_pending, 0);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM batches")
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(n, 0, "no empty batch rows are created");
}

#[tokio::test]
async fn get_pending_is_read_only_and_oldest_first() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "a", 5).await;

    let b1 = s.create_batch(Some(3)).await.unwrap();
    let b2 = s.create_batch(Some(3)).await.unwrap();
    assert_ne!(b1.batch_id, b2.batch_id);
    assert_eq!(b1.total_pending, 5);
    assert_eq!(b1.remaining_after_batch, 2);
    let got: Vec<i64> = b1.articles.iter().map(|a| a.id).collect();
    assert_eq!(got, ids[..3], "oldest first");
    let got2: Vec<i64> = b2.articles.iter().map(|a| a.id).collect();
    assert_eq!(
        got, got2,
        "repeated calls without ack return the same articles"
    );
    assert_eq!(common::count_open(&t.db).await, 5, "nothing consumed");
}

#[tokio::test]
async fn ack_only_touches_batch_articles_even_if_new_ones_arrived() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "old", 4).await;

    let b = s.create_batch(None).await.unwrap();
    assert_eq!(b.batch_size, 4);
    // New articles arrive while the assistant is writing the digest.
    let new_ids = common::add_articles(&t.db, feed, "new", 3).await;

    let r = s
        .ack_batch(
            b.batch_id.as_deref().unwrap(),
            Some(&common::digest("Politik", "Digest", &[])),
            "mcp",
        )
        .await
        .unwrap();
    assert_eq!(r.status, AckStatus::Acknowledged);
    assert_eq!(r.acked_now, 4);
    assert_eq!(r.already_acked, 0);
    assert_eq!(r.still_pending, 3);
    assert!(r.digest_archived);

    let open: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM articles WHERE status = 'open' ORDER BY id")
            .fetch_all(&t.db)
            .await
            .unwrap();
    assert_eq!(
        open, new_ids,
        "articles that arrived during the batch stay open"
    );

    let next = s.create_batch(None).await.unwrap();
    assert_eq!(
        next.articles.iter().map(|a| a.id).collect::<Vec<_>>(),
        new_ids
    );
}

#[tokio::test]
async fn double_ack_is_idempotent() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "x", 3).await;
    let b = s.create_batch(None).await.unwrap();
    let id = b.batch_id.unwrap();

    let first = s.ack_batch(&id, None, "mcp").await.unwrap();
    assert_eq!(first.status, AckStatus::Acknowledged);
    assert!(!first.digest_archived);

    // New articles must not be swallowed by a repeated ack.
    common::add_articles(&t.db, feed, "y", 2).await;
    let second = s
        .ack_batch(
            &id,
            Some(&common::digest("Politik", "Nachgereicht", &[])),
            "mcp",
        )
        .await
        .unwrap();
    assert_eq!(second.status, AckStatus::AlreadyAcknowledged);
    assert_eq!(second.acked_now, 0);
    assert_eq!(second.still_pending, 2);
    assert!(
        second.digest_archived,
        "digest sent with a repeated ack is archived once"
    );
    assert_eq!(second.acked_at, first.acked_at);

    let third = s
        .ack_batch(
            &id,
            Some(&common::digest("Politik", "Noch einer", &[])),
            "mcp",
        )
        .await
        .unwrap();
    assert_eq!(third.status, AckStatus::AlreadyAcknowledged);
    let digests: i64 = sqlx::query_scalar("SELECT count(*) FROM digests")
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(digests, 1);
}

#[tokio::test]
async fn unknown_batch_is_a_clear_answer_not_an_error() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "x", 2).await;
    let r = s
        .ack_batch(
            "b_doesnotexist",
            Some(&common::digest("Politik", "text", &[])),
            "mcp",
        )
        .await
        .unwrap();
    assert_eq!(r.status, AckStatus::UnknownBatch);
    assert_eq!(r.acked_now, 0);
    assert_eq!(r.still_pending, 2);
    assert!(!r.digest_archived);
}

#[tokio::test]
async fn overlapping_batches() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "x", 4).await;
    let a = s.create_batch(Some(2)).await.unwrap();
    let b = s.create_batch(Some(4)).await.unwrap();

    let ra = s
        .ack_batch(a.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(ra.acked_now, 2);
    let rb = s
        .ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(rb.status, AckStatus::Acknowledged);
    assert_eq!(rb.acked_now, 2);
    assert_eq!(rb.already_acked, 2);
    assert_eq!(rb.still_pending, 0);
}

#[tokio::test]
async fn auto_ack_only_stale_articles() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    let stale = common::add_articles(&t.db, feed, "stale", 2).await;
    common::add_articles(&t.db, feed, "fresh", 3).await;
    for id in &stale {
        sqlx::query("UPDATE articles SET first_seen_at = ? WHERE id = ?")
            .bind(db::now() - 4 * 86_400)
            .bind(id)
            .execute(&t.db)
            .await
            .unwrap();
    }
    // A batch that still contains a stale article can be acked afterwards.
    let b = s.create_batch(None).await.unwrap();

    let n = s.auto_ack_expired(3).await.unwrap();
    assert_eq!(n, 2);
    assert_eq!(common::count_open(&t.db).await, 3);
    let reasons: Vec<String> =
        sqlx::query_scalar("SELECT ack_reason FROM articles WHERE status = 'acked' ORDER BY id")
            .fetch_all(&t.db)
            .await
            .unwrap();
    assert_eq!(reasons, ["auto_expired", "auto_expired"]);

    let r = s
        .ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(r.acked_now, 3);
    assert_eq!(r.already_acked, 2);
}

#[tokio::test]
async fn housekeeping_prunes_stale_unacked_batches() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "x", 1).await;
    let b = s.create_batch(None).await.unwrap();
    let id = b.batch_id.unwrap();
    sqlx::query("UPDATE batches SET created_at = ? WHERE id = ?")
        .bind(db::now() - 8 * 86_400)
        .bind(&id)
        .execute(&t.db)
        .await
        .unwrap();
    let r = s.housekeeping().await.unwrap();
    assert_eq!(r.batches_pruned, 1);
    assert_eq!(
        s.ack_batch(&id, None, "mcp").await.unwrap().status,
        AckStatus::UnknownBatch
    );
    assert_eq!(common::count_open(&t.db).await, 1);
}

#[tokio::test]
async fn teaser_is_truncated_and_status_reflects_ack() {
    let t = common::setup().await;
    let s = service(&t);
    db::settings::set(&t.db, "teaser_chars", 100).await.unwrap();
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "x", 1).await;
    sqlx::query("UPDATE articles SET summary = ?")
        .bind("wort ".repeat(100))
        .execute(&t.db)
        .await
        .unwrap();
    let b = s.create_batch(None).await.unwrap();
    assert!(b.articles[0].summary.chars().count() <= 100);
    assert!(s.status().await.unwrap().last_ack.is_none());
    s.ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    let st = s.status().await.unwrap();
    assert!(st.last_ack.is_some());
    assert_eq!(st.open, 0);
}

#[tokio::test]
async fn read_articles_are_skipped_unless_disabled() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "r", 4).await;
    db::articles::set_read(&t.db, &ids[..2], true)
        .await
        .unwrap();

    // Default: read articles are left out.
    let b = s.create_batch(None).await.unwrap();
    let got: Vec<i64> = b.articles.iter().map(|a| a.id).collect();
    assert_eq!(got, ids[2..]);
    assert_eq!(b.total_pending, 2);
    assert_eq!(s.count_pending().await.unwrap(), 2);

    // Unread again → back in the digest.
    db::articles::set_read(&t.db, &ids[..1], false)
        .await
        .unwrap();
    assert_eq!(s.count_pending().await.unwrap(), 3);

    // Switch off: everything open counts again.
    db::settings::set(&t.db, "skip_read", 0).await.unwrap();
    let b = s.create_batch(None).await.unwrap();
    assert_eq!(b.batch_size, 4);

    // Acking still covers read articles that were part of the batch.
    let out = s
        .ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(out.acked_now, 4);
    assert_eq!(out.still_pending, 0);
}

#[tokio::test]
async fn retention_keeps_starred_articles() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "old", 2).await;
    sqlx::query("UPDATE articles SET status = 'acked', first_seen_at = 0")
        .execute(&t.db)
        .await
        .unwrap();
    db::articles::set_starred(&t.db, &ids[..1], true)
        .await
        .unwrap();
    s.housekeeping().await.unwrap();
    let left: Vec<i64> = sqlx::query_scalar("SELECT id FROM articles")
        .fetch_all(&t.db)
        .await
        .unwrap();
    assert_eq!(left, ids[..1]);
}

#[tokio::test]
async fn ack_marks_batch_read_unless_disabled() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "x", 3).await;

    // Default: articles of the acknowledged batch become read.
    let b = s.create_batch(Some(2)).await.unwrap();
    s.ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 1);
    // Repeating the ack changes nothing.
    s.ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 1);

    // Switched off: the rest stays unread after its digest.
    db::settings::set(&t.db, "read_on_ack", 0).await.unwrap();
    let b = s.create_batch(None).await.unwrap();
    let out = s
        .ack_batch(b.batch_id.as_deref().unwrap(), None, "mcp")
        .await
        .unwrap();
    assert_eq!(out.acked_now, 1);
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 1);

    // Auto-ack never marks read.
    common::add_articles(&t.db, feed, "old", 1).await;
    db::settings::set(&t.db, "read_on_ack", 1).await.unwrap();
    // Five days old: past auto-ack (3 days), within retention (90 days).
    sqlx::query("UPDATE articles SET first_seen_at = ? WHERE status = 'open'")
        .bind(db::now() - 5 * 86_400)
        .execute(&t.db)
        .await
        .unwrap();
    s.housekeeping().await.unwrap();
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 2);
}

/// Below the minimum there is no batch, and the waiting articles neither
/// expire nor count as a missed run.
#[tokio::test]
async fn too_few_articles_wait_for_the_next_digest() {
    let t = common::setup().await;
    let s = service(&t);
    let feed = common::add_feed(&t.db, "https://a.example/feed").await;
    common::add_articles(&t.db, feed, "old", 4).await;
    let age = |days: i64| db::now() - days * 86_400;
    sqlx::query("UPDATE articles SET first_seen_at = ?")
        .bind(age(5))
        .execute(&t.db)
        .await
        .unwrap();
    db::settings::set(&t.db, "min_articles", 5).await.unwrap();

    let b = s.create_batch_if_enough(None).await.unwrap();
    assert!(b.batch_id.is_none() && b.articles.is_empty());
    assert_eq!((b.total_pending, b.minimum), (4, Some(5)));
    assert_eq!(s.auto_ack_expired(3).await.unwrap(), 0);
    assert!(s.status().await.unwrap().ready_since.is_none());

    // The fifth article makes a digest possible, with the old ones in it.
    let new = common::add_articles(&t.db, feed, "new", 1).await;
    assert_eq!(s.auto_ack_expired(3).await.unwrap(), 0);
    let b = s.create_batch_if_enough(None).await.unwrap();
    assert_eq!((b.batch_size, b.minimum), (5, None));

    // Possible for too long without a run: the articles expire.
    sqlx::query("UPDATE articles SET first_seen_at = ? WHERE id = ?")
        .bind(age(4))
        .bind(new[0])
        .execute(&t.db)
        .await
        .unwrap();
    assert_eq!(s.auto_ack_expired(3).await.unwrap(), 5);

    // Read articles are not waiting for a digest and expire as usual.
    let read = common::add_articles(&t.db, feed, "read", 1).await;
    sqlx::query("UPDATE articles SET first_seen_at = ?, read_at = 1 WHERE id = ?")
        .bind(age(4))
        .bind(read[0])
        .execute(&t.db)
        .await
        .unwrap();
    assert_eq!(s.auto_ack_expired(3).await.unwrap(), 1);
}
