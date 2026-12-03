mod common;

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use oxwire::{db, poller::Poller};

#[derive(Clone, Default)]
struct Mock {
    hits: Arc<AtomicUsize>,
    /// 0 = normal, 1 = server error
    mode: Arc<AtomicUsize>,
    items: Arc<AtomicUsize>,
}

fn rss(items: usize, now: chrono::DateTime<chrono::Utc>) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Mock</title><link>https://mock.example/</link>"#,
    );
    // One very old item: must be auto-acked on first import.
    s.push_str(r#"<item><title>Uralt</title><guid>old-1</guid><pubDate>Mon, 01 Jan 2024 00:00:00 GMT</pubDate></item>"#);
    for i in 0..items {
        s.push_str(&format!(
            "<item><title>Item {i}</title><guid>item-{i}</guid><link>https://mock.example/{i}</link>\
             <description>Text {i}</description><pubDate>{}</pubDate></item>",
            now.to_rfc2822()
        ));
    }
    s.push_str("</channel></rss>");
    s
}

async fn feed(State(m): State<Mock>, headers: HeaderMap) -> impl IntoResponse {
    m.hits.fetch_add(1, Ordering::SeqCst);
    if m.mode.load(Ordering::SeqCst) == 1 {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            HeaderMap::new(),
            String::new(),
        );
    }
    let items = m.items.load(Ordering::SeqCst);
    let etag = format!("\"v{items}\"");
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        == Some(etag.as_str())
    {
        return (StatusCode::NOT_MODIFIED, HeaderMap::new(), String::new());
    }
    let mut h = HeaderMap::new();
    h.insert(header::ETAG, etag.parse().unwrap());
    h.insert(header::CONTENT_TYPE, "application/rss+xml".parse().unwrap());
    (StatusCode::OK, h, rss(items, chrono::Utc::now()))
}

async fn spawn_mock(m: Mock) -> String {
    let app = Router::new().route("/feed.xml", get(feed)).with_state(m);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/feed.xml")
}

#[tokio::test]
async fn polls_with_etag_dedup_and_error_counter() {
    let t = common::setup().await;
    let mock = Mock::default();
    mock.items.store(3, Ordering::SeqCst);
    let url = spawn_mock(mock.clone()).await;
    let feed_id = common::add_feed(&t.db, &url).await;
    let poller = Poller::new(t.db.clone(), t.cfg.clone()).unwrap();

    // First poll: 3 new + 1 old (auto-acked as initial import).
    let f = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    let r = poller.poll_feed(&f, 3).await.unwrap();
    assert_eq!(r.new_articles, 4);
    assert_eq!(db::articles::count_open(&t.db).await.unwrap(), 3);
    let reason: String = sqlx::query_scalar("SELECT ack_reason FROM articles WHERE guid = 'old-1'")
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(reason, "initial_import");
    let f = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    assert_eq!(f.title, "Mock");
    assert_eq!(f.etag.as_deref(), Some("\"v3\""));

    // Second poll: ETag matches → 304, nothing new.
    let r = poller.poll_feed(&f, 3).await.unwrap();
    assert!(r.not_modified);

    // Feed grows: only the new item is inserted (dedup by GUID).
    mock.items.store(5, Ordering::SeqCst);
    let r = poller.poll_feed(&f, 3).await.unwrap();
    assert_eq!(r.new_articles, 2);
    assert_eq!(db::articles::count_open(&t.db).await.unwrap(), 5);

    // Server errors increment the error counter and are visible.
    mock.mode.store(1, Ordering::SeqCst);
    let f = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    assert!(poller.poll_feed(&f, 3).await.is_err());
    assert!(poller.poll_feed(&f, 3).await.is_err());
    let f = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    assert_eq!(f.error_count, 2);
    assert!(f.last_error.as_deref().unwrap().contains("500"));
    assert_eq!(db::feeds::failing(&t.db).await.unwrap().len(), 1);

    // Failing feed backs off: not due right after the error...
    let due = db::feeds::due(&t.db, 1800, db::now()).await.unwrap();
    assert!(due.is_empty());
    // ...but due after 2 * interval (error_count = 2).
    let due = db::feeds::due(&t.db, 1800, db::now() + 3600).await.unwrap();
    assert_eq!(due.len(), 1);

    // Recovery resets the counter.
    mock.mode.store(0, Ordering::SeqCst);
    poller.poll_feed(&f, 3).await.unwrap();
    let f = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    assert_eq!(f.error_count, 0);
    assert!(f.last_error.is_none());
}

#[tokio::test]
async fn search_finds_articles() {
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://example.com/feed").await;
    common::add_articles(&t.db, feed_id, "Bundesregierung", 2).await;
    common::add_articles(&t.db, feed_id, "Fußball", 1).await;
    let hits = db::articles::search(&t.db, "bundesreg", 0, 10)
        .await
        .unwrap();
    assert_eq!(hits.len(), 2);
    let hits = db::articles::search(&t.db, "fussball OR \"", 0, 10)
        .await
        .unwrap();
    assert!(hits.is_empty(), "quoted terms are ANDed, no syntax error");
    let hits = db::articles::search(&t.db, "Fußball", 0, 10).await.unwrap();
    assert_eq!(hits.len(), 1);
}
