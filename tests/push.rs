//! Push notifications: subscribing from the settings, delivery to a stand-in
//! push service, and the notification after a new digest.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, Request, StatusCode, header},
    routing::post,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use oxwire::{app::AppState, db, digest::DigestService, push::Pusher};
use ring::{agreement, rand::SystemRandom};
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

/// A browser's subscription keys: (p256dh, auth).
fn keys() -> (String, String) {
    let k = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &SystemRandom::new())
        .unwrap();
    (
        B64.encode(k.compute_public_key().unwrap().as_ref()),
        B64.encode([7u8; 16]),
    )
}

fn json_post(path: &str, json: serde_json::Value) -> Request<Body> {
    Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("sec-fetch-site", "same-origin")
        .header(
            header::USER_AGENT,
            "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36",
        )
        .header(header::ACCEPT_LANGUAGE, "de")
        .body(Body::from(json.to_string()))
        .unwrap()
}

#[tokio::test]
async fn a_device_subscribes_and_unsubscribes() {
    let t = common::setup().await;
    let app = app(&t).await;
    let (p256dh, auth) = keys();
    let endpoint = "https://fcm.googleapis.com/fcm/send/device-1";

    let html = body(
        app.clone()
            .oneshot(Request::get("/settings").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    assert!(
        html.contains("id=\"push-box\" data-key=\"B"),
        "public key for the browser"
    );
    assert!(html.contains("Noch kein Gerät."));

    // Refused: unknown push service, broken keys.
    for (ep, p, a) in [
        (
            "https://push.evil.example/x",
            p256dh.as_str(),
            auth.as_str(),
        ),
        (
            "http://fcm.googleapis.com/x",
            p256dh.as_str(),
            auth.as_str(),
        ),
        (endpoint, "AAAA", auth.as_str()),
        (endpoint, p256dh.as_str(), "AAAA"),
    ] {
        let resp = app
            .clone()
            .oneshot(json_post(
                "/push/subscribe",
                serde_json::json!({"endpoint": ep, "keys": {"p256dh": p, "auth": a}}),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{ep}");
    }
    assert!(db::push::list(&t.db).await.unwrap().is_empty());

    // Subscribing twice keeps one row.
    for _ in 0..2 {
        let resp = app
            .clone()
            .oneshot(json_post(
                "/push/subscribe",
                serde_json::json!({"endpoint": endpoint, "expirationTime": null,
                                   "keys": {"p256dh": p256dh, "auth": auth}}),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    }
    let subs = db::push::list(&t.db).await.unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(
        (subs[0].label.as_str(), subs[0].lang.as_str()),
        ("Chrome · Android", "de")
    );

    let html = body(
        app.clone()
            .oneshot(Request::get("/settings").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("Chrome · Android"));
    assert!(html.contains("/push/test"));

    // A cross-site page cannot subscribe.
    let mut req = json_post(
        "/push/subscribe",
        serde_json::json!({"endpoint": endpoint, "keys": {"p256dh": p256dh, "auth": auth}}),
    );
    req.headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    assert_eq!(
        app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let resp = app
        .clone()
        .oneshot(json_post(
            "/push/unsubscribe",
            serde_json::json!({ "endpoint": endpoint }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert!(db::push::list(&t.db).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_service_worker_is_served_from_the_root() {
    let t = common::setup().await;
    let resp = app(&t)
        .await
        .oneshot(Request::get("/sw.js").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
    assert!(body(resp).await.contains("showNotification"));
}

/// Requests the stand-in push service received: (path, headers, body).
type Received = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

async fn push_service() -> (String, Received) {
    let received: Received = Arc::default();
    let app = Router::new()
        .route(
            "/push/{id}",
            post(
                |State(r): State<Received>, Path(id): Path<String>, h: HeaderMap, b: Bytes| async move {
                    r.lock().unwrap().push((id.clone(), h, b));
                    match id.as_str() {
                        "gone" => StatusCode::GONE,
                        "broken" => StatusCode::INTERNAL_SERVER_ERROR,
                        _ => StatusCode::CREATED,
                    }
                },
            ),
        )
        .with_state(received.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, received)
}

/// Subscriptions are stored directly: the subscribe route only accepts the
/// browsers' push services.
async fn add_device(t: &common::TestDb, base: &str, id: &str, lang: &str) {
    let (p256dh, auth) = keys();
    db::push::upsert(
        &t.db,
        &db::push::NewSubscription {
            endpoint: &format!("{base}/push/{id}"),
            p256dh: &p256dh,
            auth: &auth,
            lang,
            label: id,
        },
    )
    .await
    .unwrap();
}

async fn publish(t: &common::TestDb, s: &DigestService, headline: &str) -> i64 {
    let feed = common::add_feed(&t.db, &format!("https://{headline}.example/feed")).await;
    let ids = common::add_articles(&t.db, feed, headline, 1).await;
    let b = s.create_batch(None).await.unwrap();
    let mut input = common::digest("Politik", headline, &ids);
    input.title = Some(format!("Titel {headline}"));
    s.ack_batch(b.batch_id.as_deref().unwrap(), Some(&input), "mcp")
        .await
        .unwrap()
        .digest_id
        .unwrap()
}

#[tokio::test]
async fn a_new_digest_is_pushed_to_every_device() {
    let t = common::setup().await;
    let (base, received) = push_service().await;
    for (id, lang) in [
        ("phone", "de"),
        ("laptop", "en"),
        ("gone", "en"),
        ("broken", "de"),
    ] {
        add_device(&t, &base, id, lang).await;
    }
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let pusher = Pusher::new(t.db.clone(), t.cfg.clone())
        .unwrap()
        .with_debounce(Duration::from_millis(300));
    let shutdown = CancellationToken::new();
    let task = tokio::spawn(pusher.run(s.subscribe_published(), shutdown.clone()));

    let id = publish(&t, &s, "Haushalt").await;
    tokio::time::sleep(Duration::from_millis(800)).await;

    let reqs = received.lock().unwrap().clone();
    assert_eq!(reqs.len(), 4, "one request per device");
    let (_, h, b) = reqs.iter().find(|r| r.0 == "phone").unwrap();
    assert_eq!(h["content-encoding"], "aes128gcm");
    assert_eq!(h["ttl"], "86400");
    let auth = h["authorization"].to_str().unwrap();
    assert!(
        auth.starts_with("vapid t=ey") && auth.contains(", k=B"),
        "{auth}"
    );
    // salt, record size, key length, sender key, then the encrypted record
    assert_eq!(&b[16..21], &[0, 0, 16, 0, 65]);
    assert!(b.len() > 86 + 16);

    let subs = db::push::list(&t.db).await.unwrap();
    let names: Vec<&str> = subs.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        names,
        ["phone", "laptop", "broken"],
        "expired device removed"
    );
    assert!(subs[0].last_ok_at.is_some());
    let broken = &subs[2];
    assert_eq!(broken.fail_count, 1);
    assert!(broken.last_error.as_deref().unwrap().contains("500"));

    // The message itself (encrypted on the wire).
    let msg = Pusher::new(t.db.clone(), t.cfg.clone())
        .unwrap()
        .digest_message(id, 1)
        .await
        .unwrap()
        .unwrap();
    let de = msg(oxwire::web::i18n::Lang::De);
    assert_eq!(de.title, "Titel Haushalt");
    assert_eq!(de.body, "1 Story · Politik");
    assert_eq!(de.url, format!("/digests/{id}"));
    assert_eq!(msg(oxwire::web::i18n::Lang::En).body, "1 story · Politik");

    // Two digests in quick succession: one notification per device.
    received.lock().unwrap().clear();
    publish(&t, &s, "Wahl").await;
    publish(&t, &s, "Streik").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(received.lock().unwrap().len(), 3);
    let two = Pusher::new(t.db.clone(), t.cfg.clone())
        .unwrap()
        .digest_message(id + 2, 2)
        .await
        .unwrap()
        .unwrap()(oxwire::web::i18n::Lang::De);
    assert_eq!(
        (two.title.as_str(), two.url.as_str()),
        ("2 neue Digests", "/digests")
    );

    shutdown.cancel();
    task.await.unwrap();
}

#[tokio::test]
async fn without_devices_nothing_is_sent() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let pusher = Pusher::new(t.db.clone(), t.cfg.clone()).unwrap();
    let id = publish(&t, &s, "Haushalt").await;
    let r = pusher.notify_digests(id, 1).await.unwrap();
    assert_eq!(r, oxwire::push::Report::default());
    // No key is created just for that.
    assert!(
        db::settings::get_meta(&t.db, "vapid_pkcs8")
            .await
            .unwrap()
            .is_none()
    );
}
