//! Smoke tests for the web UI.

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use oxwire::{app::AppState, db};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

async fn app(t: &common::TestDb) -> axum::Router {
    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    oxwire::web::router(state, CancellationToken::new())
}

async fn body(resp: axum::response::Response) -> String {
    let b = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8_lossy(&b).into_owned()
}

#[tokio::test]
async fn all_pages_render() {
    let t = common::setup().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "<b>Titel</b>", 2).await;
    db::topics::create(&t.db, "Politik", "Beschreibung", 0)
        .await
        .unwrap();
    let s = oxwire::digest::DigestService::new(t.db.clone(), t.cfg.clone());
    let b = s.create_batch(Some(1)).await.unwrap();
    s.ack_batch(
        b.batch_id.as_deref().unwrap(),
        Some("## Politik\n- x"),
        "mcp",
    )
    .await
    .unwrap();

    let app = app(&t).await;
    for path in [
        "/",
        "/feeds",
        &format!("/feeds/{feed}"),
        "/topics",
        "/articles",
        "/articles?status=all",
        "/articles?q=Titel",
        "/digests",
        "/digests/1",
        "/settings",
        "/feeds/export.opml",
        "/healthz",
        "/static/app.css",
        "/static/htmx.min.js",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        let html = body(resp).await;
        assert!(
            !html.contains("<b>Titel</b>"),
            "{path}: HTML in titles must be escaped"
        );
    }
    let resp = app
        .clone()
        .oneshot(Request::get("/feeds/999").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn csrf_and_htmx_behaviour() {
    let t = common::setup().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let app = app(&t).await;

    // Cross-site POST is rejected.
    let req = Request::post(format!("/feeds/{feed}/delete"))
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    // Foreign Origin without Sec-Fetch-Site is rejected too.
    let req = Request::post(format!("/feeds/{feed}/delete"))
        .header(header::HOST, "oxwire.local")
        .header(header::ORIGIN, "https://evil.example")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert!(db::feeds::get(&t.db, feed).await.unwrap().is_some());

    // Topic creation via plain form → redirect with flash.
    let req = Request::post("/topics")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(
            "name=Sport&description=Fu%C3%9Fball&sort_order=5",
        ))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    // Reserved name is refused.
    let req = Request::post("/topics")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("name=sonstiges"))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert!(
        resp.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .contains("err=")
    );
    assert_eq!(db::topics::list(&t.db).await.unwrap().len(), 1);

    // htmx delete of a row returns an empty fragment.
    let req = Request::post(format!("/feeds/{feed}/delete"))
        .header("hx-request", "true")
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(body(resp).await.is_empty());
    assert!(db::feeds::get(&t.db, feed).await.unwrap().is_none());

    // htmx request that ends in a redirect gets HX-Redirect instead.
    let req = Request::post("/settings/ack-all")
        .header("hx-request", "true")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().get("hx-redirect").is_some());

    // Settings are clamped and stored.
    let req = Request::post("/settings")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(
            "poll_interval_min=1&batch_limit=99&auto_ack_days=",
        ))
        .unwrap();
    app.clone().oneshot(req).await.unwrap();
    let s = db::settings::load(&t.db, &t.cfg.defaults).await.unwrap();
    assert_eq!(s.poll_interval_min, 5, "clamped to minimum");
    assert_eq!(s.batch_limit, 99);
    assert_eq!(s.auto_ack_days, 3, "empty = default");
}

#[tokio::test]
async fn atom_feed_requires_token() {
    let t = common::setup().await;
    let app = app(&t).await;
    let resp = app
        .oneshot(
            Request::get("/feed/whatever/digests.atom")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "disabled without OXWIRE_DIGEST_FEED_TOKEN"
    );

    let mut cfg = (*t.cfg).clone();
    cfg.digest_feed_token = Some("0123456789abcdef".into());
    let state = AppState::new(t.db.clone(), std::sync::Arc::new(cfg)).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    let ok = app
        .clone()
        .oneshot(
            Request::get("/feed/0123456789abcdef/digests.atom")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(
        body(ok)
            .await
            .contains("<feed xmlns=\"http://www.w3.org/2005/Atom\">")
    );
    let bad = app
        .oneshot(
            Request::get("/feed/0123456789abcdeX/digests.atom")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::NOT_FOUND);
}
