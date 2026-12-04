//! Full articles for teaser-only feeds, against a local mock site.

mod common;

use axum::{
    Router,
    body::Body,
    extract::Path,
    http::{Request, StatusCode, header},
    response::{Html, IntoResponse},
    routing::get,
};
use oxwire::{
    app::AppState,
    config::Config,
    db,
    fulltext::{FullText, Outcome, STATE_FAILED, STATE_FULL, STATE_KEPT},
    poller::Poller,
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const PARA: &str = "Der Gemeinderat hat am Dienstagabend nach langer Debatte beschlossen, die Brücke über den Fluss zu sanieren. Die Arbeiten sollen im Frühjahr beginnen und rund zwei Jahre dauern. ";

async fn article(Path(slug): Path<String>) -> impl IntoResponse {
    match slug.as_str() {
        "paywall" => Html(
            "<html><body><nav>Start</nav><p>Jetzt abonnieren, um weiterzulesen.</p></body></html>"
                .to_string(),
        )
        .into_response(),
        "missing" => StatusCode::NOT_FOUND.into_response(),
        n => Html(format!(
            r#"<html><head><title>Meldung {n} | Lokalzeitung</title><meta property="og:image" content="/img/{n}.jpg"></head>
            <body><nav><a href="/">Start</a><a href="/lokales">Lokales</a></nav>
            <article><h1>Meldung {n}</h1><p>{PARA}{PARA}</p><p>{PARA}{PARA}</p><p>Schluss {n}. {PARA}</p></article>
            <footer>Impressum · Datenschutz · Cookies</footer></body></html>"#
        ))
        .into_response(),
    }
}

/// Mock site: a teaser-only feed and its article pages.
async fn spawn_site() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let feed_base = base.clone();
    let app = Router::new()
        .route(
            "/feed.xml",
            get(move || {
                let b = feed_base.clone();
                async move {
                    let now = chrono::Utc::now().to_rfc2822();
                    let items: String = ["1", "2", "paywall", "missing"]
                        .iter()
                        .map(|s| {
                            format!(
                                "<item><title>Meldung {s}</title><guid>{s}</guid><link>{b}/a/{s}</link>\
                                 <description>Kurzer Teaser {s}.</description><pubDate>{now}</pubDate></item>"
                            )
                        })
                        .collect();
                    (
                        [(header::CONTENT_TYPE, "application/rss+xml")],
                        format!(r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Lokal</title>{items}</channel></rss>"#),
                    )
                }
            }),
        )
        .route("/a/{slug}", get(article));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn state_of(db: &db::Db, guid: &str) -> (Option<i64>, String, String, Option<String>) {
    sqlx::query_as(
        "SELECT fulltext_state, coalesce(content_html, ''), summary, image_url FROM articles WHERE guid = ?",
    )
    .bind(guid)
    .fetch_one(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn loads_full_articles_only_when_enabled() {
    let t = common::setup().await;
    let base = spawn_site().await;
    let feed_id = common::add_feed(&t.db, &format!("{base}/feed.xml")).await;
    let poller = Poller::new(t.db.clone(), t.cfg.clone()).unwrap();
    let feed = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    assert_eq!(poller.poll_feed(&feed, 3).await.unwrap().new_articles, 4);

    // Off by default: nothing is fetched.
    assert_eq!(poller.load_full_texts().await.unwrap(), 0);
    assert_eq!(state_of(&t.db, "1").await.0, None);

    // Global switch on.
    db::settings::set(&t.db, "full_text", 1).await.unwrap();
    assert_eq!(poller.load_full_texts().await.unwrap(), 2);

    let (state, html, summary, image) = state_of(&t.db, "1").await;
    assert_eq!(state, Some(STATE_FULL));
    assert!(
        html.contains("Gemeinderat") && html.contains("Schluss 1."),
        "{html}"
    );
    assert!(!html.contains("Impressum"));
    // The teaser was short, so the summary now comes from the article.
    assert!(
        summary.starts_with("Meldung 1") || summary.contains("Gemeinderat"),
        "{summary}"
    );
    assert_eq!(image.as_deref(), Some(format!("{base}/img/1.jpg").as_str()));

    // Paywall: feed teaser kept. Missing page: failed. Neither is retried.
    assert_eq!(state_of(&t.db, "paywall").await.0, Some(STATE_KEPT));
    let (state, html, ..) = state_of(&t.db, "missing").await;
    assert_eq!(state, Some(STATE_FAILED));
    assert!(html.contains("Kurzer Teaser"));
    assert_eq!(poller.load_full_texts().await.unwrap(), 0);
}

#[tokio::test]
async fn feed_override_beats_global_setting() {
    let t = common::setup().await;
    let base = spawn_site().await;
    let feed_id = common::add_feed(&t.db, &format!("{base}/feed.xml")).await;
    let poller = Poller::new(t.db.clone(), t.cfg.clone()).unwrap();
    let feed = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    poller.poll_feed(&feed, 3).await.unwrap();

    db::settings::set(&t.db, "full_text", 1).await.unwrap();
    db::feeds::set_full_text(&t.db, feed_id, Some(0))
        .await
        .unwrap();
    assert_eq!(poller.load_full_texts().await.unwrap(), 0);
    assert_eq!(state_of(&t.db, "1").await.0, None);

    db::settings::set(&t.db, "full_text", 0).await.unwrap();
    db::feeds::set_full_text(&t.db, feed_id, Some(1))
        .await
        .unwrap();
    assert_eq!(poller.load_full_texts().await.unwrap(), 2);
}

#[tokio::test]
async fn complete_feed_content_is_not_fetched_again() {
    let t = common::setup().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Lang", 1).await;
    let long = format!("<p>{}</p>", PARA.repeat(20));
    sqlx::query(
        "UPDATE articles SET content_html = ?, url = 'http://127.0.0.1:9/never' WHERE id = ?",
    )
    .bind(&long)
    .bind(ids[0])
    .execute(&t.db)
    .await
    .unwrap();
    let ft = FullText::new(t.db.clone(), &t.cfg).unwrap();
    // No request is made: the port is closed, so a fetch would fail.
    assert_eq!(ft.process(ids[0], false).await.unwrap(), Outcome::Kept);
}

#[tokio::test]
async fn home_network_is_refused_by_default() {
    let t = common::setup().await;
    let base = spawn_site().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Intern", 1).await;
    sqlx::query("UPDATE articles SET url = ? WHERE id = ?")
        .bind(format!("{base}/a/1"))
        .bind(ids[0])
        .execute(&t.db)
        .await
        .unwrap();
    let mut cfg = Config::for_tests(String::new());
    cfg.full_text_allow_private = false;
    let ft = FullText::new(t.db.clone(), &cfg).unwrap();
    match ft.process(ids[0], true).await.unwrap() {
        Outcome::Failed(e) => assert!(e.contains("private"), "{e}"),
        o => panic!("expected refusal, got {o:?}"),
    }
}

#[tokio::test]
async fn button_in_reading_view_loads_article() {
    let t = common::setup().await;
    let base = spawn_site().await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let id = common::add_articles(&t.db, feed, "Knopf", 1).await[0];
    sqlx::query("UPDATE articles SET url = ?, title = 'Meldung 2' WHERE id = ?")
        .bind(format!("{base}/a/2"))
        .bind(id)
        .execute(&t.db)
        .await
        .unwrap();
    let app = oxwire::web::router(
        AppState::new(t.db.clone(), t.cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    let page = |app: axum::Router| async move {
        let resp = app
            .oneshot(
                Request::get(format!("/articles/{id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let b = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        String::from_utf8_lossy(&b).into_owned()
    };
    assert!(page(app.clone()).await.contains("/fulltext"));

    let resp = app
        .clone()
        .oneshot(
            Request::post(format!("/articles/{id}/fulltext"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let loc = resp.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_string();
    assert!(loc.contains("ok="), "{loc}");

    let html = page(app).await;
    assert!(html.contains("Gemeinderat"));
    assert!(!html.contains("/fulltext\""), "button gone once loaded");
}

async fn page(Path(slug): Path<String>) -> impl IntoResponse {
    let head = match slug.as_str() {
        "a" => {
            r#"<meta property="og:image" content="/img/a.jpg"><meta name="twitter:image" content="/img/other.jpg">"#
        }
        "b" => r#"<meta name="twitter:image" content="img/b.png">"#,
        "logo1" | "logo2" => r#"<meta property="og:image" content="https://cdn.example/logo.png">"#,
        _ => "",
    };
    Html(format!(
        "<html><head><title>{slug}</title>{head}</head><body>{}</body></html>",
        "<p>Text</p>".repeat(2000)
    ))
}

#[tokio::test]
async fn preview_images_from_article_pages() {
    let t = common::setup().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route("/p/{slug}", get(page));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let feed_id = common::add_feed(&t.db, &format!("{base}/feed.xml")).await;
    let mut conn = t.db.acquire().await.unwrap();
    for slug in ["a", "b", "logo1", "logo2", "none"] {
        db::articles::insert(
            &mut conn,
            feed_id,
            &db::articles::NewArticle {
                dedup_key: slug.into(),
                guid: Some(slug.into()),
                title: slug.into(),
                url: Some(format!("{base}/p/{slug}")),
                ..Default::default()
            },
            db::articles::InitialStatus::Open,
        )
        .await
        .unwrap();
    }
    drop(conn);
    let poller = Poller::new(t.db.clone(), t.cfg.clone()).unwrap();

    // Off: nothing is fetched.
    assert_eq!(poller.load_page_images().await.unwrap(), 0);

    db::settings::set(&t.db, "page_images", 1).await.unwrap();
    // a, b and the first logo page; the second logo page rejects the first.
    assert_eq!(poller.load_page_images().await.unwrap(), 3);
    let image = |guid: &'static str| {
        let db = t.db.clone();
        async move {
            sqlx::query_as::<_, (Option<String>, Option<i64>)>(
                "SELECT image_url, image_lookup FROM articles WHERE guid = ?",
            )
            .bind(guid)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    assert_eq!(
        image("a").await,
        (Some(format!("{base}/img/a.jpg")), Some(1))
    );
    assert_eq!(
        image("b").await,
        (Some(format!("{base}/p/img/b.png")), Some(1))
    );
    // The same picture on two pages of one site is its logo, not a preview.
    assert_eq!(image("logo1").await, (None, Some(3)));
    assert_eq!(image("logo2").await, (None, Some(3)));
    assert_eq!(image("none").await, (None, Some(2)));
    // Each article is looked up once.
    assert_eq!(poller.load_page_images().await.unwrap(), 0);
}
