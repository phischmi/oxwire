//! Adding a feed by website address, against local mock sites.

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
    response::{Html, IntoResponse},
    routing::get,
};
use oxwire::app::AppState;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

fn rss(title: &str) -> impl IntoResponse + Clone {
    let body = format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>{title}</title>\
         <item><title>Eintrag</title><guid>1</guid><link>https://example.com/1</link></item>\
         </channel></rss>"
    );
    ([(header::CONTENT_TYPE, "application/rss+xml")], body)
}

async fn spawn(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn site_with_feeds() -> String {
    spawn(
        Router::new()
            .route(
                "/",
                get(|| async {
                    Html(r#"<html><head><link rel="alternate" type="application/rss+xml" title="Blog" href="/blog/rss.xml"></head><body>Hallo</body></html>"#)
                }),
            )
            .route(
                "/multi",
                get(|| async {
                    Html(r#"<html><head>
                    <link rel="alternate" type="application/rss+xml" title="Alle Artikel" href="/blog/rss.xml">
                    <link rel="alternate" type="application/atom+xml" title="Kommentare" href="/comments.atom">
                    </head></html>"#)
                }),
            )
            .route("/plain", get(|| async { Html("<html><body>Kein Link</body></html>") }))
            .route("/blog/rss.xml", get(|| async { rss("Blog") }))
            .route("/feed", get(|| async { rss("Fallback") }))
            .route("/comments.atom", get(|| async { rss("Kommentare") }))
            .route(
                "/broken",
                get(|| async {
                    Html(r#"<html><head>
                    <link rel="alternate" type="application/rss+xml" title="Kaputt" href="/gone.xml">
                    <link rel="alternate" type="application/rss+xml" href="/blog/rss.xml">
                    </head></html>"#)
                }),
            ),
    )
    .await
}

async fn post(t: &common::TestDb, form: String) -> axum::response::Response {
    let app = oxwire::web::router(
        AppState::new(t.db.clone(), t.cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    app.oneshot(
        Request::post("/feeds")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(form))
            .unwrap(),
    )
    .await
    .unwrap()
}

fn location(r: &axum::response::Response) -> String {
    let l = r.headers()[header::LOCATION].to_str().unwrap();
    url::form_urlencoded::parse(l.split_once('?').map(|x| x.1).unwrap_or("").as_bytes())
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

async fn feed_urls(t: &common::TestDb) -> Vec<String> {
    sqlx::query_scalar("SELECT url FROM feeds ORDER BY id")
        .fetch_all(&t.db)
        .await
        .unwrap()
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[tokio::test]
async fn website_address_finds_feed() {
    let t = common::setup().await;
    let a = site_with_feeds().await;

    // Linked feed.
    let r = post(&t, format!("url={}", enc(&format!("{a}/")))).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let msg = location(&r);
    assert!(
        msg.starts_with("ok=Feed") && msg.contains("gefunden"),
        "{msg}"
    );
    assert_eq!(feed_urls(&t).await, [format!("{a}/blog/rss.xml")]);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM articles")
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(n, 1, "fetched right away");

    // Same feed again, via website or directly.
    let r = post(&t, format!("url={}", enc(&format!("{a}/")))).await;
    assert!(location(&r).contains("bereits vorhanden"));
    let r = post(&t, format!("url={}", enc(&format!("{a}/blog/rss.xml")))).await;
    assert!(location(&r).contains("bereits vorhanden"));

    // Several feeds: the user chooses.
    let r = post(&t, format!("url={}&topic_id=", enc(&format!("{a}/multi")))).await;
    assert_eq!(r.status(), StatusCode::OK);
    let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    let page = String::from_utf8_lossy(&b);
    assert!(page.contains("Alle Artikel") && page.contains("Kommentare"));
    assert!(page.contains(&format!("{a}/comments.atom")));
    assert!(page.contains(r#"name="direct" value="1""#));

    // No link on the page: common paths.
    let r = post(&t, format!("url={}", enc(&format!("{a}/plain")))).await;
    assert!(location(&r).starts_with("ok="), "{}", location(&r));
    assert_eq!(feed_urls(&t).await[1], format!("{a}/feed"));

    // Links to dead feeds are skipped; one working feed is added directly.
    let r = post(&t, format!("url={}", enc(&format!("{a}/broken")))).await;
    assert!(
        location(&r).contains("bereits vorhanden"),
        "{}",
        location(&r)
    );

    // Chosen from the list: added as given.
    let r = post(
        &t,
        format!("url={}&direct=1", enc(&format!("{a}/comments.atom"))),
    )
    .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(feed_urls(&t).await.len(), 3);
}

#[tokio::test]
async fn page_without_feed_is_refused() {
    let t = common::setup().await;
    let b = spawn(Router::new().route(
        "/",
        get(|| async { Html("<html><body>Nur eine Seite</body></html>") }),
    ))
    .await;
    let r = post(&t, format!("url={}", enc(&format!("{b}/")))).await;
    assert!(
        location(&r).contains("kein Feed gefunden"),
        "{}",
        location(&r)
    );
    assert!(feed_urls(&t).await.is_empty());

    let r = post(&t, "url=kein+feed".into()).await;
    assert!(location(&r).starts_with("err="));
}
