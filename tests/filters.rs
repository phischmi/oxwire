//! Keyword filter rules.

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use oxwire::{app::AppState, db, poller::store_entries};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

async fn post(t: &common::TestDb, path: &str, form: &str) -> axum::response::Response {
    let app = oxwire::web::router(
        AppState::new(t.db.clone(), t.cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    app.oneshot(
        Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(form.to_string()))
            .unwrap(),
    )
    .await
    .unwrap()
}

async fn get_page(t: &common::TestDb, path: &str) -> String {
    let app = oxwire::web::router(
        AppState::new(t.db.clone(), t.cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    let r = app
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let b = axum::body::to_bytes(r.into_body(), 1 << 22).await.unwrap();
    String::from_utf8_lossy(&b).into_owned()
}

#[derive(sqlx::FromRow, Debug)]
struct State {
    status: String,
    read: bool,
    filtered_by: Option<i64>,
}

async fn states(t: &common::TestDb) -> Vec<State> {
    sqlx::query_as(
        "SELECT status, read_at IS NOT NULL AS read, filtered_by FROM articles ORDER BY id",
    )
    .fetch_all(&t.db)
    .await
    .unwrap()
}

fn entry(key: &str, title: &str, summary: &str) -> db::articles::NewArticle {
    db::articles::NewArticle {
        dedup_key: key.into(),
        title: title.into(),
        summary: summary.into(),
        url: Some(format!("https://news.example/{key}")),
        published_at: Some(db::now()),
        ..Default::default()
    }
}

#[tokio::test]
async fn rule_filters_existing_and_new_articles() {
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://news.example/feed").await;
    let mut feed = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    feed.last_success_at = Some(1);
    store_entries(
        &t.db,
        &feed,
        &[
            entry("a", "Anzeige: Tolle Uhr", ""),
            entry("b", "Bundestag beschließt Gesetz", "Mit Anzeigepflicht"),
            entry("c", "Wetter", "Sonne"),
        ],
        3,
        db::now(),
    )
    .await
    .unwrap();

    let r = post(
        &t,
        "/filters",
        "mode=block&field=text&terms=anzeige%2C+Gewinnspiel&feed_id=&apply=1",
    )
    .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let loc = r.headers()[header::LOCATION].to_str().unwrap().to_string();
    assert!(loc.contains("1+existing+article"), "{loc}");
    assert!(
        loc.starts_with("/feeds?ok=") && loc.ends_with("#filters"),
        "{loc}"
    );

    let s = states(&t).await;
    let rule = s[0].filtered_by.expect("first article filtered");
    assert_eq!((s[0].status.as_str(), s[0].read), ("acked", true));
    // Whole words only: "Anzeigepflicht" stays.
    assert_eq!(
        (s[1].status.as_str(), s[1].read, s[1].filtered_by),
        ("open", false, None)
    );

    // New articles are filtered while being stored.
    store_entries(
        &t.db,
        &feed,
        &[
            entry("d", "Großes GEWINNSPIEL", ""),
            entry("e", "Politik", ""),
        ],
        3,
        db::now(),
    )
    .await
    .unwrap();
    let s = states(&t).await;
    assert_eq!(s[3].filtered_by, Some(rule));
    assert!(s[3].read);
    assert_eq!(s[4].status, "open");

    // Filtered articles never reach a digest.
    let digest = oxwire::digest::DigestService::new(t.db.clone(), t.cfg.clone());
    let batch = digest.create_batch(None).await.unwrap();
    let titles: Vec<_> = batch.articles.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(titles, ["Bundestag beschließt Gesetz", "Wetter", "Politik"]);

    let page = get_page(&t, "/feeds").await;
    assert!(page.contains("anzeige, gewinnspiel"));
    assert!(page.contains("<td class=\"num\">2</td>"), "hit counter");
    let page = get_page(&t, "/articles?view=all&status=acked").await;
    assert!(page.contains("filtered"));

    // Deleting the rule keeps the articles read.
    let r = post(&t, &format!("/filters/{rule}/delete"), "").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let s = states(&t).await;
    assert_eq!(
        (s[0].status.as_str(), s[0].read, s[0].filtered_by),
        ("acked", true, None)
    );
}

#[tokio::test]
async fn keep_rule_only_affects_its_feed() {
    let t = common::setup().await;
    let a = common::add_feed(&t.db, "https://a.example/feed").await;
    let b = common::add_feed(&t.db, "https://b.example/feed").await;
    for (id, key, title) in [
        (a, "1", "Rust 2.0 erschienen"),
        (a, "2", "Fußballergebnisse"),
        (b, "3", "Fußballergebnisse"),
    ] {
        let feed = db::feeds::get(&t.db, id).await.unwrap().unwrap();
        store_entries(&t.db, &feed, &[entry(key, title, "")], 3, db::now())
            .await
            .unwrap();
    }
    let r = post(
        &t,
        "/filters",
        &format!("mode=keep&field=title&terms=rust&feed_id={a}&apply=1"),
    )
    .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let s = states(&t).await;
    assert_eq!(
        s.iter()
            .map(|x| x.filtered_by.is_some())
            .collect::<Vec<_>>(),
        [false, true, false]
    );

    // Empty keyword lists are refused.
    let r = post(&t, "/filters", "mode=block&field=text&terms=+%2C+").await;
    assert!(
        r.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .contains("err=")
    );
    // Unknown feed.
    let r = post(&t, "/filters", "mode=block&field=text&terms=x&feed_id=999").await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM filter_rules")
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(n, 1);
}
