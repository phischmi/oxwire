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
        Some(&common::digest("Politik", "Meldung", &[1])),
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
        "/articles?view=all&status=acked",
        "/articles?view=starred",
        "/articles/1",
        "/articles?q=Titel",
        "/digests",
        "/digests/1",
        "/statistics",
        "/statistics?range=7",
        "/settings",
        "/feeds/export.opml",
        "/healthz",
        "/static/app.css",
        "/static/htmx.min.js",
        "/static/logo.svg",
        "/static/manifest.webmanifest",
        "/static/apple-touch-icon.png",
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
        // Static files are cached for good: pages must name them with ?v=.
        for (i, _) in html.match_indices("\"/static/") {
            let url = html[i + 1..].split('"').next().unwrap();
            assert!(
                url.contains("?v=") || url == "/static/manifest.webmanifest",
                "{path}: {url} without ?v="
            );
        }
        if html.contains("</html>") {
            assert!(
                html.contains(r#"<a href="https://github.com/phischmi/oxwire""#),
                "{path}: every page links to the source code (AGPL)"
            );
        }
    }
    // Without a theme_color, Chrome draws the installed app's Android
    // navigation bar in its own colour, which follows the phone's light/dark
    // setting. With one, the bar keeps that single colour in both modes.
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../static/manifest.webmanifest")).unwrap();
    assert!(manifest.get("theme_color").is_none());
    assert_eq!(manifest["id"], "/");

    // Versioned assets are cached for good, the manifest is revalidated.
    for (path, cache) in [
        ("/static/app.css", "public, max-age=604800, immutable"),
        ("/static/manifest.webmanifest", "no-cache"),
    ] {
        let resp = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.headers()[header::CACHE_CONTROL], cache, "{path}");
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
        .body(Body::from("name=other"))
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

#[tokio::test]
async fn language_switch_and_negotiation() {
    let t = common::setup().await;
    let app = app(&t).await;
    let get = |path: &str, hdr: Option<(header::HeaderName, &str)>| {
        let mut r = Request::get(path);
        if let Some((k, v)) = hdr {
            r = r.header(k, v);
        }
        r.body(Body::empty()).unwrap()
    };

    // Browser preference decides without a cookie.
    let html = body(
        app.clone()
            .oneshot(get(
                "/settings",
                Some((header::ACCEPT_LANGUAGE, "en-GB,en;q=0.9")),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("<html lang=\"en\">") && html.contains("Settings"));
    let html = body(
        app.clone()
            .oneshot(get("/settings", Some((header::ACCEPT_LANGUAGE, "de-DE"))))
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("<html lang=\"de\">") && html.contains("Einstellungen"));

    // The switch sets a cookie and returns to the page it came from.
    let resp = app
        .clone()
        .oneshot(
            Request::get("/lang/en")
                .header(header::HOST, "localhost:8080")
                .header(header::REFERER, "http://localhost:8080/feeds?x=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.status().is_redirection());
    assert_eq!(resp.headers()[header::LOCATION], "/feeds?x=1");
    let cookie = resp.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("oxwire_lang=en;"));

    // Foreign referers are ignored.
    let resp = app
        .clone()
        .oneshot(
            Request::get("/lang/de")
                .header(header::HOST, "localhost:8080")
                .header(header::REFERER, "https://evil.example/x")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.headers()[header::LOCATION], "/");

    // Cookie beats Accept-Language.
    let resp = app
        .clone()
        .oneshot(
            Request::get("/")
                .header(header::ACCEPT_LANGUAGE, "de")
                .header(header::COOKIE, "oxwire_lang=en")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let html = body(resp).await;
    assert!(html.contains("Pending for the digest"));
}

#[tokio::test]
async fn reading_marks_read_and_toggles() {
    let t = common::setup().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Nachricht", 3).await;
    sqlx::query("UPDATE articles SET content_html = '<p>Volltext <b>hier</b></p>', image_url = 'https://img.example/a.jpg' WHERE id = ?")
        .bind(ids[0])
        .execute(&t.db)
        .await
        .unwrap();
    let app = app(&t).await;

    // Unread list shows all three, with the thumbnail.
    let html = body(
        app.clone()
            .oneshot(Request::get("/articles").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(html.matches("class=\"article is-unread\"").count(), 3);
    assert!(html.contains("https://img.example/a.jpg"));

    // Opening an article shows the sanitised content and marks it read.
    let html = body(
        app.clone()
            .oneshot(
                Request::get(format!("/articles/{}", ids[0]))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("<p>Volltext <b>hier</b></p>"));
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 2);

    // htmx toggle returns the updated list item.
    let resp = app
        .clone()
        .oneshot(
            Request::post(format!("/articles/{}/star", ids[1]))
                .header("hx-request", "true")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("sec-fetch-site", "same-origin")
                .body(Body::from("value=1"))
                .unwrap(),
        )
        .await
        .unwrap();
    let html = body(resp).await;
    assert!(html.starts_with(&format!("<li id=\"article-{}\"", ids[1])) && html.contains('★'));

    // Mark all as read.
    let resp = app
        .clone()
        .oneshot(
            Request::post("/articles/mark-all-read")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("sec-fetch-site", "same-origin")
                .body(Body::from(format!("until={}", db::now())))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.status().is_redirection());
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 0);
    let html = body(
        app.clone()
            .oneshot(
                Request::get("/articles?view=starred")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(html.matches("class=\"article is-read\"").count(), 1);
}

/// The footer follows the UI language, every part of it. Keep in sync with
/// `footer_follows_language` in easy-rustic.
#[tokio::test]
async fn footer_follows_language() {
    let t = common::setup().await;
    let app = app(&t).await;
    for (lang, want, other) in [
        ("de", "mit ❤️ und 🤖 programmiert", "coded with"),
        ("en", "coded with ❤️ and 🤖", "programmiert"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::get("/")
                    .header(header::COOKIE, format!("oxwire_lang={lang}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let html = body(resp).await;
        let footer = &html[html.find("<footer").expect("footer")..];
        assert!(footer.contains(want), "{lang}: {footer}");
        assert!(!footer.contains(other), "{lang}: {footer}");
    }
}

async fn get_html(app: &axum::Router, path: &str, referer: Option<&str>) -> String {
    let mut req = Request::get(path).header(header::HOST, "localhost");
    if let Some(r) = referer {
        req = req.header(header::REFERER, format!("http://localhost{r}"));
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "{path}");
    body(resp).await
}

/// Value of the first `href` of the element with this `data-kb`.
fn link(html: &str, kb: &str) -> String {
    let tag_end = html.find(&format!("data-kb=\"{kb}\"")).expect(kb);
    let tag = &html[html[..tag_end].rfind('<').unwrap()..tag_end];
    let href = tag.split("href=\"").nth(1).unwrap();
    href.split('"').next().unwrap().replace("&#38;", "&")
}

/// Back from an article, the unread list still has it, marked as read.
#[tokio::test]
async fn back_to_list_keeps_read_articles() {
    let t = common::setup().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Nachricht", 4).await;
    // Read long ago: must not come back.
    sqlx::query("UPDATE articles SET read_at = 1000 WHERE id = ?")
        .bind(ids[0])
        .execute(&t.db)
        .await
        .unwrap();
    let app = app(&t).await;
    let list = format!("/articles?view=unread&feed={feed}");

    let first = get_html(&app, &format!("/articles/{}", ids[3]), Some(&list)).await;
    let back = link(&first, "back");
    assert!(back.starts_with(&format!("{list}&seen=")), "{back}");
    assert!(back.ends_with(&format!("#article-{}", ids[3])), "{back}");

    // The way back survives moving on to the next article.
    let next = link(&first, "next-unread");
    let second = get_html(&app, &next, Some("/articles/1")).await;
    let back = link(&second, "back");
    assert!(back.starts_with(&format!("{list}&seen=")), "{back}");

    let html = get_html(&app, back.split('#').next().unwrap(), None).await;
    assert_eq!(html.matches("class=\"article is-read\"").count(), 2);
    assert_eq!(html.matches("class=\"article is-unread\"").count(), 1);
    // A fresh unread list has unread articles only.
    let html = get_html(&app, &list, None).await;
    assert_eq!(html.matches("class=\"article is-read\"").count(), 0);

    // Only article lists are accepted as the way back.
    let html = get_html(
        &app,
        &format!("/articles/{}?back=https://evil.example/", ids[1]),
        None,
    )
    .await;
    assert!(link(&html, "back").starts_with("/articles?seen="));
}

#[tokio::test]
async fn statistics_count_by_publication_date() {
    let t = common::setup().await;
    let busy = common::add_feed(&t.db, "https://busy.example/feed").await;
    let quiet = common::add_feed(&t.db, "https://quiet.example/feed").await;
    common::add_articles(&t.db, busy, "a", 5).await;
    let old = common::add_articles(&t.db, quiet, "b", 2).await;
    // Seen today, but published 10 and 60 days ago.
    for (id, days) in old.iter().zip([10, 60]) {
        sqlx::query("UPDATE articles SET published_at = ? WHERE id = ?")
            .bind(db::now() - days * 86_400)
            .bind(id)
            .execute(&t.db)
            .await
            .unwrap();
    }
    // A date in the future counts as today.
    sqlx::query("UPDATE articles SET published_at = ? WHERE id = 1")
        .bind(db::now() + 5 * 86_400)
        .execute(&t.db)
        .await
        .unwrap();
    let app = app(&t).await;
    for (range, total, silent) in [
        ("7", 5, "1 without new articles"),
        ("30", 6, "every feed published something"),
        ("90", 7, "every feed published something"),
        // Longer than the retention: not offered, falls back to 30 days.
        ("365", 6, "every feed published something"),
    ] {
        let html = get_html(&app, &format!("/statistics?range={range}"), None).await;
        assert!(
            html.contains(&format!("<div class=\"stat-value\">{total}</div>")),
            "{range}"
        );
        assert!(html.contains(silent), "{range}");
        assert!(!html.contains("range=365"));
        assert!(html.find("busy.example").unwrap() < html.find("quiet.example").unwrap());
    }
}
