//! Digests through the Claude API, against a stand-in for the API.

mod common;

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Request, StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use oxwire::{
    app::AppState,
    config::{Config, Secret},
    db,
    llm::{ApiSettings, DigestRunner, Trigger},
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

/// Answers queued by the test, and the requests the API received.
#[derive(Clone, Default)]
struct Mock {
    answers: Arc<Mutex<VecDeque<(u16, Value)>>>,
    requests: Arc<Mutex<Vec<(HeaderMap, Value)>>>,
}

impl Mock {
    fn answer(&self, status: u16, body: Value) {
        self.answers.lock().unwrap().push_back((status, body));
    }

    fn requests(&self) -> Vec<(HeaderMap, Value)> {
        self.requests.lock().unwrap().clone()
    }
}

async fn messages(
    State(m): State<Mock>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    m.requests.lock().unwrap().push((headers, body));
    let (status, body) = m
        .answers
        .lock()
        .unwrap()
        .pop_front()
        .expect("unexpected API request");
    (StatusCode::from_u16(status).unwrap(), Json(body))
}

/// Start the stand-in API and return a config pointing at it.
async fn mock_api(t: &common::TestDb) -> (Mock, Arc<Config>) {
    let mock = Mock::default();
    let app = Router::new()
        .route("/v1/messages", post(messages))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut cfg = (*t.cfg).clone();
    cfg.anthropic_api_key = Some(Secret("sk-ant-test".into()));
    cfg.anthropic_base_url = format!("http://{addr}");
    (mock, Arc::new(cfg))
}

fn runner(t: &common::TestDb, cfg: &Arc<Config>) -> DigestRunner {
    let digest = oxwire::digest::DigestService::new(t.db.clone(), cfg.clone());
    DigestRunner::new(digest, cfg.clone())
        .unwrap()
        .with_retry_delays(vec![Duration::from_millis(10); 3])
}

/// A successful API answer carrying `digest` as JSON text.
fn reply(digest: Value) -> Value {
    json!({
        "id": "msg_test",
        "type": "message",
        "role": "assistant",
        "model": "claude-sonnet-5-5",
        "content": [
            {"type": "thinking", "thinking": "", "signature": "sig"},
            {"type": "text", "text": digest.to_string()}
        ],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 1200, "output_tokens": 300}
    })
}

fn story_digest(ids: &[i64]) -> Value {
    json!({
        "title": "Große Meldung",
        "intro": "",
        "sections": [{"topic": "Other", "items": [
            {"headline": "Meldung", "text": "Zwei Sätze. Zur Meldung.", "article_ids": ids}
        ]}]
    })
}

async fn open_count(db: &db::Db) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM articles WHERE status = 'open'")
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_run_publishes_the_digest_and_acknowledges_the_batch() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 3).await;
    mock.answer(200, reply(story_digest(&ids)));

    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "ok", "{report:?}");
    assert_eq!(report.digests, 1);
    assert_eq!(open_count(&t.db).await, 0);

    let digest = db::digests::list(&t.db, 1, 0).await.unwrap().remove(0);
    assert_eq!(digest.source, "api");
    assert_eq!(Some(digest.id), report.digest_id);
    assert_eq!(digest.doc().unwrap().title, "Große Meldung");

    let reqs = mock.requests();
    assert_eq!(reqs.len(), 1);
    let (headers, body) = &reqs[0];
    assert_eq!(headers["x-api-key"], "sk-ant-test");
    assert_eq!(headers["anthropic-version"], "2026-10-21");
    assert_eq!(headers["anthropic-beta"], "server-side-fallback-2026-07-01");
    assert_eq!(body["model"], "claude-sonnet-5-5");
    assert_eq!(body["fallbacks"], "default");
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert!(body.get("temperature").is_none());
    let user = body["messages"][0]["content"].as_str().unwrap();
    let payload: Value = serde_json::from_str(user).unwrap();
    assert_eq!(payload["articles"].as_array().unwrap().len(), 3);
    assert_eq!(payload["topics"][0]["name"], "Other");
    assert!(body["system"].as_str().unwrap().contains("in English"));

    let run = db::api_runs::last(&t.db).await.unwrap().unwrap();
    assert_eq!(
        (run.status.as_str(), run.input_tokens, run.output_tokens),
        ("ok", 1200, 300)
    );
}

#[tokio::test]
async fn nothing_pending_makes_no_request() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let report = runner(&t, &cfg)
        .run(Trigger::Schedule)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "empty");
    assert!(mock.requests().is_empty());
}

#[tokio::test]
async fn a_rejected_digest_is_sent_back_once_with_the_reason() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 2).await;
    mock.answer(
        200,
        reply(json!({"title": "", "intro": "", "sections": []})),
    );
    mock.answer(200, reply(story_digest(&ids)));

    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "ok", "{report:?}");
    let reqs = mock.requests();
    assert_eq!(reqs.len(), 2);
    let second = reqs[1].1["messages"][0]["content"].as_str().unwrap();
    assert!(second.contains("rejected by oxwire: The digest contains no story"));
    // Both attempts are counted.
    let run = db::api_runs::last(&t.db).await.unwrap().unwrap();
    assert_eq!(run.input_tokens, 2400);
}

#[tokio::test]
async fn a_refusal_leaves_the_articles_open() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "Artikel", 2).await;
    mock.answer(
        200,
        json!({
            "content": [],
            "stop_reason": "refusal",
            "stop_details": {"type": "refusal", "category": "general_harms"},
            "usage": {"input_tokens": 500, "output_tokens": 0}
        }),
    );

    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "error");
    assert!(report.error.unwrap().contains("general_harms"));
    assert_eq!(open_count(&t.db).await, 2);
}

#[tokio::test]
async fn a_wrong_key_is_not_retried() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "Artikel", 1).await;
    mock.answer(
        401,
        json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
    );

    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "error");
    assert!(report.error.unwrap().contains("invalid x-api-key"));
    assert_eq!(mock.requests().len(), 1);
}

#[tokio::test]
async fn an_overloaded_api_is_retried() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 1).await;
    mock.answer(
        529,
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    );
    mock.answer(200, reply(story_digest(&ids)));

    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "ok", "{report:?}");
    assert_eq!(mock.requests().len(), 2);
}

#[tokio::test]
async fn model_and_language_come_from_the_settings() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    ApiSettings {
        enabled: true,
        times: oxwire::llm::parse_times("07:00").unwrap(),
        model: "claude-haiku-5-5".into(),
        lang: Some(oxwire::web::i18n::Lang::De),
    }
    .save(&t.db, cfg.timezone)
    .await
    .unwrap();
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 1).await;
    mock.answer(200, reply(story_digest(&ids)));

    runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    let (headers, body) = &mock.requests()[0];
    assert_eq!(body["model"], "claude-haiku-5-5");
    // No server-side fallback for this model.
    assert!(body.get("fallbacks").is_none());
    assert!(headers.get("anthropic-beta").is_none());
    assert!(body["system"].as_str().unwrap().contains("in German"));
}

#[tokio::test]
async fn settings_and_dashboard_show_the_api_digest() {
    let t = common::setup().await;
    let (_mock, cfg) = mock_api(&t).await;
    let app = oxwire::web::router(
        AppState::new(t.db.clone(), cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    let get = |path: &'static str| {
        let app = app.clone();
        async move {
            let resp = app
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{path}");
            let b = axum::body::to_bytes(resp.into_body(), 4 << 20)
                .await
                .unwrap();
            String::from_utf8_lossy(&b).into_owned()
        }
    };
    let post = |body: &'static str| {
        let app = app.clone();
        async move {
            let resp = app
                .oneshot(
                    Request::post("/settings/api")
                        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            resp.headers()[header::LOCATION]
                .to_str()
                .unwrap()
                .to_string()
        }
    };

    assert!(get("/settings").await.contains("action=\"/settings/api\""));

    let loc = post("enabled=0&enabled=1&times=7+Uhr&model=claude-sonnet-5-5&lang=de").await;
    assert!(loc.contains("err="), "{loc}");
    let loc = post("enabled=0&enabled=1&times=&model=claude-sonnet-5-5&lang=de").await;
    assert!(loc.contains("err="), "{loc}");
    let loc =
        post("enabled=0&enabled=1&times=18%3A00%2C+7%3A00&model=claude-opus-5-5&lang=de").await;
    assert!(loc.contains("ok="), "{loc}");

    let st = ApiSettings::load(&t.db).await.unwrap();
    assert!(st.enabled);
    assert_eq!(st.times_text(), "07:00, 18:00");
    assert_eq!(st.model, "claude-opus-5-5");

    let dash = get("/").await;
    assert!(dash.contains("action=\"/api-digest/run\""));
    assert!(dash.contains("nächster Lauf") || dash.contains("next run"));
}

#[tokio::test]
async fn without_a_key_the_settings_explain_the_setup() {
    let t = common::setup().await;
    let app = oxwire::web::router(
        AppState::new(t.db.clone(), t.cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    for (path, expect) in [("/settings", true), ("/", false)] {
        let resp = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let b = axum::body::to_bytes(resp.into_body(), 4 << 20)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&b);
        assert_eq!(html.contains("OXWIRE_ANTHROPIC_API_KEY"), expect, "{path}");
        assert!(!html.contains("/api-digest/run"), "{path}");
    }
}
