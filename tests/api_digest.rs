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
    llm::{ApiSettings, DigestRunner, Provider, Trigger},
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
        .route("/v1/chat/completions", post(messages))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut cfg = (*t.cfg).clone();
    cfg.anthropic_api_key = Some(Secret("sk-ant-test".into()));
    cfg.anthropic_base_url = format!("http://{addr}");
    cfg.openai_base_url = Some(format!("http://{addr}/v1"));
    (mock, Arc::new(cfg))
}

/// Only the OpenAI-compatible API, as with a local server: no Claude key.
async fn mock_openai(t: &common::TestDb, key: Option<&str>) -> (Mock, Arc<Config>) {
    let (mock, cfg) = mock_api(t).await;
    let mut cfg = (*cfg).clone();
    cfg.anthropic_api_key = None;
    cfg.openai_api_key = key.map(|k| Secret(k.into()));
    (mock, Arc::new(cfg))
}

async fn use_openai(t: &common::TestDb, cfg: &Config, model: &str) {
    ApiSettings {
        enabled: true,
        times: oxwire::llm::parse_times("07:00").unwrap(),
        provider: Provider::OpenAi,
        model: oxwire::llm::DEFAULT_MODEL.into(),
        openai_model: model.into(),
        lang: Some(oxwire::web::i18n::Lang::En),
    }
    .save(&t.db, cfg.timezone)
    .await
    .unwrap();
}

/// A Chat Completions answer with `content`.
fn openai_reply(content: &str) -> Value {
    json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 900, "completion_tokens": 250, "total_tokens": 1150}
    })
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
    assert!(payload.get("feedback").is_none(), "no feedback yet");
    assert!(body["system"].as_str().unwrap().contains("in English"));

    // A rated story goes into the next request.
    db::feedback::toggle(
        &t.db,
        db::feedback::StoryRef {
            digest_id: digest.id,
            section: 0,
            item: 0,
        },
        "Other",
        "Meldung",
        1,
    )
    .await
    .unwrap();
    common::add_articles(&t.db, feed, "Neu", 1).await;
    mock.answer(200, reply(story_digest(&[ids[2] + 1])));
    runner(&t, &cfg).run(Trigger::Manual).await.unwrap();
    let reqs = mock.requests();
    let user = reqs[1].1["messages"][0]["content"].as_str().unwrap();
    let payload: Value = serde_json::from_str(user).unwrap();
    assert_eq!(
        payload["feedback"][0],
        json!({"rating": "more", "topic": "Other", "headline": "Meldung",
               "rated_at": payload["feedback"][0]["rated_at"]})
    );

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
async fn the_minimum_applies_to_scheduled_runs_only() {
    let t = common::setup().await;
    let (mock, cfg) = mock_api(&t).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 2).await;
    db::settings::set(&t.db, "min_articles", 3).await.unwrap();
    let runner = runner(&t, &cfg);

    let report = runner.run(Trigger::Schedule).await.unwrap().unwrap();
    assert_eq!(report.status, "too_few");
    assert!(mock.requests().is_empty());
    assert_eq!(open_count(&t.db).await, 2);

    mock.answer(200, reply(story_digest(&ids)));
    let report = runner.run(Trigger::Manual).await.unwrap().unwrap();
    assert_eq!(report.status, "ok", "{report:?}");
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
        provider: Provider::Anthropic,
        model: "claude-haiku-5-5".into(),
        openai_model: String::new(),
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

#[tokio::test]
async fn an_openai_compatible_api_writes_the_digest() {
    let t = common::setup().await;
    let (mock, cfg) = mock_openai(&t, Some("sk-openai-test")).await;
    use_openai(&t, &cfg, "gpt-test").await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 2).await;
    // Local models like to wrap the JSON in a code fence.
    mock.answer(
        200,
        openai_reply(&format!("```json\n{}\n```", story_digest(&ids))),
    );

    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "ok", "{report:?}");
    assert_eq!(open_count(&t.db).await, 0);

    let (headers, body) = &mock.requests()[0];
    assert_eq!(headers["authorization"], "Bearer sk-openai-test");
    assert!(headers.get("x-api-key").is_none());
    assert_eq!(body["model"], "gpt-test");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(body["response_format"]["json_schema"]["strict"], true);

    let run = db::api_runs::last(&t.db).await.unwrap().unwrap();
    assert_eq!(
        (run.model.as_str(), run.input_tokens, run.output_tokens),
        ("gpt-test", 900, 250)
    );
}

#[tokio::test]
async fn a_local_server_needs_no_key_but_a_model_name() {
    let t = common::setup().await;
    let (mock, cfg) = mock_openai(&t, None).await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 1).await;

    // No model name yet: the run fails without a request.
    use_openai(&t, &cfg, "").await;
    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "error");
    assert!(report.error.unwrap().contains("model name"));
    assert!(mock.requests().is_empty());

    use_openai(&t, &cfg, "llama3.3").await;
    mock.answer(200, openai_reply(&story_digest(&ids).to_string()));
    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "ok", "{report:?}");
    assert!(mock.requests()[0].0.get("authorization").is_none());
}

#[tokio::test]
async fn an_openai_refusal_leaves_the_articles_open() {
    let t = common::setup().await;
    let (mock, cfg) = mock_openai(&t, Some("sk-openai-test")).await;
    use_openai(&t, &cfg, "gpt-test").await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "Artikel", 1).await;
    mock.answer(
        200,
        json!({
            "choices": [{"index": 0, "message": {"role": "assistant", "content": null, "refusal": "I can't help with that."}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 5}
        }),
    );
    let report = runner(&t, &cfg)
        .run(Trigger::Manual)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.status, "error");
    assert!(report.error.unwrap().contains("can't help"));
    assert_eq!(open_count(&t.db).await, 1);
}

#[tokio::test]
async fn the_dashboard_shows_tokens_for_models_without_a_price() {
    let t = common::setup().await;
    let (mock, cfg) = mock_openai(&t, Some("sk-openai-test")).await;
    use_openai(&t, &cfg, "gpt-test").await;
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "Artikel", 1).await;
    mock.answer(200, openai_reply(&story_digest(&ids).to_string()));
    runner(&t, &cfg).run(Trigger::Manual).await.unwrap();

    let app = oxwire::web::router(
        AppState::new(t.db.clone(), cfg.clone()).unwrap(),
        CancellationToken::new(),
    );
    let resp = app
        .clone()
        .oneshot(
            Request::get("/")
                .header("accept-language", "en")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let b = axum::body::to_bytes(resp.into_body(), 4 << 20)
        .await
        .unwrap();
    let html = String::from_utf8_lossy(&b);
    assert!(html.contains("1,150 Tokens"), "{html}");
    assert!(!html.contains("estimated"));

    // Only the OpenAI-compatible API: no provider choice, a model name field.
    let resp = app
        .oneshot(Request::get("/settings").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let b = axum::body::to_bytes(resp.into_body(), 4 << 20)
        .await
        .unwrap();
    let html = String::from_utf8_lossy(&b);
    assert!(html.contains("name=\"openai_model\" type=\"text\" value=\"gpt-test\""));
    assert!(!html.contains("name=\"model\""));
    assert!(!html.contains("type=\"radio\" name=\"provider\""));
}
