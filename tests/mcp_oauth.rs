//! End-to-end: OAuth flow as claude.ai performs it, then MCP tool calls.

mod common;

use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use oxwire::{app::AppState, config::Config, db};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";

struct Server {
    base: String,
    http: reqwest::Client,
    db: db::Db,
    _dir: tempfile::TempDir,
}

async fn start(static_token: Option<&str>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("t.db").display());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let mut cfg = Config::for_tests(url.clone());
    cfg.public_url = url::Url::parse(&base).unwrap();
    cfg.mcp_static_token = static_token.map(str::to_string);
    let db = db::connect(&url).await.unwrap();
    let state = AppState::new(db.clone(), Arc::new(cfg)).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    Server {
        base,
        http,
        db,
        _dir: dir,
    }
}

async fn mcp(s: &Server, token: &str, id: i64, method: &str, params: Value) -> (StatusCode, Value) {
    let resp = s
        .http
        .post(format!("{}/mcp", s.base))
        .bearer_auth(token)
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .json(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let ctype = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let text = resp.text().await.unwrap();
    let body = if ctype.starts_with("text/event-stream") {
        let data = text
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("null")
            .to_string();
        serde_json::from_str(&data).unwrap_or(Value::Null)
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (status, body)
}

fn tool_json(result: &Value) -> Value {
    if let Some(sc) = result["result"].get("structuredContent") {
        return sc.clone();
    }
    let text = result["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

async fn oauth_login(s: &Server) -> (String, Value) {
    // Discovery via 401.
    let r = s
        .http
        .post(format!("{}/mcp", s.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let www = r.headers()[header::WWW_AUTHENTICATE]
        .to_str()
        .unwrap()
        .to_string();
    assert!(www.contains("resource_metadata=\""), "{www}");
    let prm_url = www.split('"').nth(1).unwrap().to_string();
    let prm: Value = s
        .http
        .get(&prm_url)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prm["resource"], format!("{}/mcp", s.base));
    let issuer = prm["authorization_servers"][0].as_str().unwrap();
    let asm: Value = s
        .http
        .get(format!("{issuer}/.well-known/oauth-authorization-server"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(asm["code_challenge_methods_supported"], json!(["S256"]));

    // Dynamic client registration.
    let reg: Value = s
        .http
        .post(asm["registration_endpoint"].as_str().unwrap())
        .json(
            &json!({ "client_name": "Claude", "redirect_uris": [REDIRECT],
                       "token_endpoint_auth_method": "none" }),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let client_id = reg["client_id"].as_str().unwrap().to_string();

    // Authorization request with PKCE.
    let verifier = "v".repeat(20) + &"x".repeat(30);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let page = s
        .http
        .get(asm["authorization_endpoint"].as_str().unwrap())
        .query(&[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", REDIRECT),
            ("state", "st4te"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("scope", "oxwire"),
            ("resource", &format!("{}/mcp", s.base)),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::X_FRAME_OPTIONS], "DENY");
    let html = page.text().await.unwrap();
    assert!(html.contains("Claude"));
    let nonce = html
        .split("name=\"nonce\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();

    // A cross-site POST of the consent form is blocked.
    let r = s
        .http
        .post(format!("{}/oauth/authorize", s.base))
        .header("Sec-Fetch-Site", "cross-site")
        .form(&[("nonce", nonce), ("decision", "allow")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    let r = s
        .http
        .post(format!("{}/oauth/authorize", s.base))
        .header("Sec-Fetch-Site", "same-origin")
        .form(&[("nonce", nonce), ("decision", "allow")])
        .send()
        .await
        .unwrap();
    assert!(r.status().is_redirection());
    let loc = url::Url::parse(r.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    assert!(loc.as_str().starts_with(REDIRECT));
    let q: std::collections::HashMap<_, _> = loc.query_pairs().into_owned().collect();
    assert_eq!(q["state"], "st4te");
    let code = q["code"].clone();

    // Wrong verifier fails, and the code is single-use.
    let bad = s
        .http
        .post(asm["token_endpoint"].as_str().unwrap())
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", REDIRECT),
            ("client_id", client_id.as_str()),
            ("code_verifier", &"w".repeat(50)),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let r = s
        .http
        .post(asm["token_endpoint"].as_str().unwrap())
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", REDIRECT),
            ("client_id", client_id.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(
        r.status(),
        StatusCode::BAD_REQUEST,
        "code already consumed by failed attempt"
    );

    // Full flow again, correctly this time.
    let page = s
        .http
        .get(format!("{}/oauth/authorize", s.base))
        .query(&[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", REDIRECT),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let nonce = page
        .split("name=\"nonce\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let r = s
        .http
        .post(format!("{}/oauth/authorize", s.base))
        .form(&[("nonce", nonce), ("decision", "allow")])
        .send()
        .await
        .unwrap();
    let loc = url::Url::parse(r.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    let code = loc
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let tokens: Value = s
        .http
        .post(format!("{}/oauth/token", s.base))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", REDIRECT),
            ("client_id", client_id.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tokens["token_type"], "Bearer");
    (client_id, tokens)
}

#[tokio::test]
async fn oauth_flow_and_mcp_tools() {
    let s = start(None).await;
    let (client_id, tokens) = oauth_login(&s).await;
    let access = tokens["access_token"].as_str().unwrap();

    // Seed data.
    db::topics::create(&s.db, "Politik", "Innen- und Außenpolitik", 0)
        .await
        .unwrap();
    let feed = common::add_feed(&s.db, "https://news.example/feed").await;
    common::add_articles(&s.db, feed, "n", 3).await;

    let (st, init) = mcp(
        &s,
        access,
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{init}");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("ack_batch")
    );

    let (_, list) = mcp(&s, access, 2, "tools/list", json!({})).await;
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for n in [
        "get_topics",
        "get_pending_articles",
        "ack_batch",
        "search_articles",
    ] {
        assert!(names.contains(&n), "{names:?}");
    }

    let (_, r) = mcp(
        &s,
        access,
        3,
        "tools/call",
        json!({ "name": "get_topics", "arguments": {} }),
    )
    .await;
    let topics = tool_json(&r);
    assert_eq!(topics["topics"][0]["name"], "Politik");
    assert_eq!(topics["topics"][1]["name"], "Sonstiges");

    let (_, r) = mcp(
        &s,
        access,
        4,
        "tools/call",
        json!({ "name": "get_pending_articles", "arguments": { "limit": 2 } }),
    )
    .await;
    let batch = tool_json(&r);
    assert_eq!(batch["batch_size"], 2);
    assert_eq!(batch["total_pending"], 3);
    assert_eq!(batch["remaining_after_batch"], 1);
    let batch_id = batch["batch_id"].as_str().unwrap().to_string();

    // An unusable digest is rejected and acknowledges nothing.
    let (_, r) = mcp(
        &s,
        access,
        50,
        "tools/call",
        json!({ "name": "ack_batch",
        "arguments": { "batch_id": batch_id, "digest": { "sections": [] } } }),
    )
    .await;
    assert_eq!(r["result"]["isError"], json!(true), "{r}");
    assert!(r.to_string().contains("keine Meldung"), "{r}");

    let (_, r) = mcp(
        &s,
        access,
        5,
        "tools/call",
        json!({ "name": "ack_batch",
        "arguments": { "batch_id": batch_id, "digest": { "title": "Test",
            "sections": [{ "topic": "Politik", "items": [{ "headline": "Test",
            "text": "Text.", "article_ids": [1] }] }] } } }),
    )
    .await;
    let ack = tool_json(&r);
    assert_eq!(ack["status"], "acknowledged");
    assert_eq!(ack["acked_now"], 2);
    assert_eq!(ack["still_pending"], 1);
    assert!(
        ack["digest_url"].as_str().unwrap().ends_with("/digests/1"),
        "{ack}"
    );

    let (_, r) = mcp(
        &s,
        access,
        6,
        "tools/call",
        json!({ "name": "ack_batch",
        "arguments": { "batch_id": batch_id } }),
    )
    .await;
    assert_eq!(tool_json(&r)["status"], "already_acknowledged");
    assert_ne!(r["result"]["isError"], json!(true));

    let (_, r) = mcp(
        &s,
        access,
        7,
        "tools/call",
        json!({ "name": "search_articles",
        "arguments": { "query": "Teaser n" } }),
    )
    .await;
    assert_eq!(tool_json(&r)["results"].as_array().unwrap().len(), 3);

    // Refresh with rotation; the old refresh token works within the grace period.
    let refresh = tokens["refresh_token"].as_str().unwrap();
    let refresh_once = || async {
        s.http
            .post(format!("{}/oauth/token", s.base))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", client_id.as_str()),
            ])
            .send()
            .await
            .unwrap()
    };
    let r1 = refresh_once().await;
    assert_eq!(r1.status(), StatusCode::OK);
    let new: Value = r1.json().await.unwrap();
    assert_ne!(new["refresh_token"], tokens["refresh_token"]);
    assert_eq!(
        refresh_once().await.status(),
        StatusCode::OK,
        "grace period"
    );
    sqlx::query(
        "UPDATE oauth_tokens SET rotated_at = rotated_at - 3600 WHERE rotated_at IS NOT NULL",
    )
    .execute(&s.db)
    .await
    .unwrap();
    assert_eq!(
        refresh_once().await.status(),
        StatusCode::BAD_REQUEST,
        "reuse after grace"
    );

    let (st, _) = mcp(
        &s,
        new["access_token"].as_str().unwrap(),
        8,
        "tools/list",
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Revoking the client invalidates its tokens.
    assert_eq!(db::oauth::connected_clients(&s.db).await.unwrap().len(), 1);
    db::oauth::revoke_client(&s.db, &client_id).await.unwrap();
    let (st, _) = mcp(
        &s,
        new["access_token"].as_str().unwrap(),
        9,
        "tools/list",
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rejects_foreign_redirect_and_bad_tokens() {
    let s = start(Some(&"s".repeat(40))).await;
    let r = s
        .http
        .post(format!("{}/oauth/register", s.base))
        .json(&json!({ "redirect_uris": ["https://evil.example/cb"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    let (st, _) = mcp(&s, "oxa_wrong", 1, "tools/list", json!({})).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Static token works.
    let (st, body) = mcp(
        &s,
        &"s".repeat(40),
        1,
        "initialize",
        json!({
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": { "name": "t", "version": "1" } }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Unknown client on the consent page: no redirect, error page instead.
    let r = s
        .http
        .get(format!("{}/oauth/authorize", s.base))
        .query(&[
            ("client_id", "nope"),
            ("redirect_uri", REDIRECT),
            ("response_type", "code"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
}
