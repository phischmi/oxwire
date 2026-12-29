//! "More / less like this" on digest stories.

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use oxwire::{app::AppState, db, digest::DigestService};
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

/// A published digest with one story ("Haushalt beschlossen" in "Politik").
async fn published(t: &common::TestDb) -> i64 {
    db::topics::create(&t.db, "Politik", "", 0).await.unwrap();
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "a", 1).await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let b = s.create_batch(None).await.unwrap();
    s.ack_batch(
        b.batch_id.as_deref().unwrap(),
        Some(&common::digest("Politik", "Haushalt beschlossen", &ids)),
        "mcp",
    )
    .await
    .unwrap()
    .digest_id
    .unwrap()
}

fn vote(digest: i64, form: &str, htmx: bool) -> Request<Body> {
    let mut r = Request::post(format!("/digests/{digest}/feedback"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin");
    if htmx {
        r = r.header("hx-request", "true");
    }
    r.body(Body::from(form.to_string())).unwrap()
}

async fn stored(t: &common::TestDb) -> Vec<(String, String, i64)> {
    db::feedback::list(&t.db, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|f| (f.topic, f.headline, f.vote))
        .collect()
}

#[tokio::test]
async fn thumbs_toggle_the_vote_of_a_story() {
    let t = common::setup().await;
    let id = published(&t).await;
    let app = app(&t).await;

    let page = body(
        app.clone()
            .oneshot(
                Request::get(format!("/digests/{id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(page.contains(&format!("id=\"fb-{id}-0-0\"")));
    assert!(page.contains("id=\"story-0-0\""));
    assert!(page.contains("aria-pressed=\"false\""));

    // Thumbs up: the fragment comes back with the button pressed.
    let resp = app
        .clone()
        .oneshot(vote(id, "s=0&i=0&vote=up", true))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let frag = body(resp).await;
    assert!(frag.starts_with("<form class=\"feedback\""), "{frag}");
    assert!(frag.contains("fb-btn on"));
    assert_eq!(
        stored(&t).await,
        [("Politik".into(), "Haushalt beschlossen".into(), 1)]
    );

    // Thumbs down replaces it, the same thumb again removes it.
    app.clone()
        .oneshot(vote(id, "s=0&i=0&vote=down", true))
        .await
        .unwrap();
    assert_eq!(stored(&t).await[0].2, -1);
    let frag = body(
        app.clone()
            .oneshot(vote(id, "s=0&i=0&vote=down", true))
            .await
            .unwrap(),
    )
    .await;
    assert!(!frag.contains(" on\""));
    assert!(stored(&t).await.is_empty());

    // Without htmx: back to the story.
    let resp = app
        .clone()
        .oneshot(vote(id, "s=0&i=0&vote=up", false))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        resp.headers()[header::LOCATION],
        format!("/digests/{id}#story-0-0")
    );

    // The digest page shows the stored vote.
    let page = body(
        app.clone()
            .oneshot(
                Request::get(format!("/digests/{id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(page.contains("aria-pressed=\"true\""));

    // Unknown stories and votes are refused.
    for (form, status) in [
        ("s=0&i=1&vote=up", StatusCode::NOT_FOUND),
        ("s=1&i=0&vote=up", StatusCode::NOT_FOUND),
        ("s=-1&i=0&vote=up", StatusCode::NOT_FOUND),
        ("s=0&i=0&vote=meh", StatusCode::BAD_REQUEST),
    ] {
        let resp = app.clone().oneshot(vote(id, form, true)).await.unwrap();
        assert_eq!(resp.status(), status, "{form}");
    }
    let resp = app
        .clone()
        .oneshot(vote(id + 1, "s=0&i=0&vote=up", true))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(stored(&t).await.len(), 1);
}

#[tokio::test]
async fn the_assistant_gets_the_feedback() {
    use rmcp::{Json, handler::server::wrapper::Parameters};
    let t = common::setup().await;
    let id = published(&t).await;
    let app = app(&t).await;
    app.clone()
        .oneshot(vote(id, "s=0&i=0&vote=down", false))
        .await
        .unwrap();

    // Feedback outlives the digest.
    db::digests::delete(&t.db, id).await.unwrap();

    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let mcp = oxwire::mcp::OxwireMcp::new(s.clone());
    let feed = common::add_feed(&t.db, "https://other.example/feed").await;
    common::add_articles(&t.db, feed, "b", 1).await;
    let Json(p) = mcp
        .get_pending_articles(Parameters(oxwire::mcp::GetPendingParams {
            limit: None,
            ignore_minimum: false,
        }))
        .await
        .unwrap();
    assert_eq!(p.feedback.len(), 1);
    assert_eq!(p.feedback[0].rating, "less");
    assert_eq!(p.feedback[0].topic, "Politik");
    assert_eq!(p.feedback[0].headline, "Haushalt beschlossen");
    assert!(oxwire::mcp::instructions().contains("feedback lists earlier stories"));
}

#[tokio::test]
async fn the_settings_list_and_delete_feedback() {
    let t = common::setup().await;
    let app = app(&t).await;
    let settings = || Request::get("/settings").body(Body::empty()).unwrap();
    let html = body(app.clone().oneshot(settings()).await.unwrap()).await;
    assert!(html.contains("No feedback yet"));

    let id = published(&t).await;
    app.clone()
        .oneshot(vote(id, "s=0&i=0&vote=up", false))
        .await
        .unwrap();
    let html = body(app.clone().oneshot(settings()).await.unwrap()).await;
    assert!(html.contains("Haushalt beschlossen"));
    assert!(html.contains(&format!("/digests/{id}#story-0-0")));
    assert!(html.contains("More like this"));

    let fb = db::feedback::list(&t.db, 1).await.unwrap().remove(0).id;
    let resp = app
        .clone()
        .oneshot(
            Request::post(format!("/feedback/{fb}/delete"))
                .header("hx-request", "true")
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(body(resp).await.is_empty());
    assert!(stored(&t).await.is_empty());
}
