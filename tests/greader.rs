//! Google Reader API as used by reader apps (Capy Reader, Reeder, …).

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use oxwire::{app::AppState, db};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

struct Api {
    app: axum::Router,
    auth: String,
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let b = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&b).into_owned())
}

impl Api {
    async fn get(&self, path: &str) -> Value {
        let (st, body) = send(
            &self.app,
            Request::get(path)
                .header(header::AUTHORIZATION, &self.auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{path}: {body}");
        serde_json::from_str(&body).unwrap_or(Value::String(body))
    }

    async fn post(&self, path: &str, form: &str) -> (StatusCode, String) {
        send(
            &self.app,
            Request::post(path)
                .header(header::AUTHORIZATION, &self.auth)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(form.to_string()))
                .unwrap(),
        )
        .await
    }
}

async fn login(t: &common::TestDb, prefix: &str) -> Api {
    db::greader::set_credentials(&t.db, "alice", "s3cret-password")
        .await
        .unwrap();
    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());

    let (st, _) = send(
        &app,
        Request::post(format!("{prefix}/accounts/ClientLogin"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("Email=alice&Passwd=wrong"))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, body) = send(
        &app,
        Request::post(format!("{prefix}/accounts/ClientLogin"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("Email=Alice&Passwd=s3cret-password"))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let token = body
        .lines()
        .find_map(|l| l.strip_prefix("Auth="))
        .unwrap()
        .to_string();
    Api {
        app,
        auth: format!("GoogleLogin auth={token}"),
    }
}

#[tokio::test]
async fn requires_auth() {
    let t = common::setup().await;
    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    for auth in [None, Some("GoogleLogin auth=bogus")] {
        let mut r = Request::get("/reader/api/0/subscription/list?output=json");
        if let Some(a) = auth {
            r = r.header(header::AUTHORIZATION, a);
        }
        let (st, _) = send(&app, r.body(Body::empty()).unwrap()).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    // No password set → login impossible.
    let (st, _) = send(
        &app,
        Request::post("/accounts/ClientLogin")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("Email=oxwire&Passwd="))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn sync_flow() {
    let t = common::setup().await;
    let topic = db::topics::create(&t.db, "Tech", "", 0).await.unwrap();
    let feed = common::add_feed(&t.db, "https://tech.example/feed").await;
    sqlx::query("UPDATE feeds SET default_topic_id = ? WHERE id = ?")
        .bind(topic)
        .bind(feed)
        .execute(&t.db)
        .await
        .unwrap();
    let other = common::add_feed(&t.db, "https://other.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "t", 3).await;
    let other_ids = common::add_articles(&t.db, other, "o", 2).await;
    sqlx::query("UPDATE articles SET image_url = 'https://img.example/x.png' WHERE id = ?")
        .bind(ids[0])
        .execute(&t.db)
        .await
        .unwrap();

    // FreshRSS-style base path works as well.
    let api = login(&t, "/api/greader.php").await;
    let token = api.get("/reader/api/0/token").await;
    assert!(token.as_str().unwrap().trim().len() >= 40);

    let subs = api.get("/reader/api/0/subscription/list?output=json").await;
    let subs = subs["subscriptions"].as_array().unwrap();
    assert_eq!(subs.len(), 2);
    let tech = subs
        .iter()
        .find(|s| s["id"] == format!("feed/{feed}"))
        .unwrap();
    assert_eq!(tech["categories"][0]["id"], "user/-/label/Tech");
    assert_eq!(tech["url"], "https://tech.example/feed");

    let tags = api.get("/reader/api/0/tag/list?output=json").await;
    assert!(
        tags["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "user/-/label/Tech")
    );

    let counts = api.get("/reader/api/0/unread-count?output=json").await;
    let rl = counts["unreadcounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "user/-/state/com.google/reading-list")
        .unwrap();
    assert_eq!(rl["count"], 5);

    // Unread ids, paged.
    let page1 = api
        .get("/reader/api/0/stream/items/ids?s=user/-/state/com.google/reading-list&xt=user/-/state/com.google/read&n=3&output=json")
        .await;
    assert_eq!(page1["itemRefs"].as_array().unwrap().len(), 3);
    let cont = page1["continuation"].as_str().unwrap();
    let page2 = api
        .get(&format!("/reader/api/0/stream/items/ids?s=user/-/state/com.google/reading-list&xt=user/-/state/com.google/read&n=3&c={cont}"))
        .await;
    assert_eq!(page2["itemRefs"].as_array().unwrap().len(), 2);
    assert!(page2.get("continuation").is_none());

    // Contents via POST with long and short ids.
    let (st, body) = api
        .post(
            "/reader/api/0/stream/items/contents?output=json",
            &format!(
                "i=tag%3Agoogle.com%2C2005%3Areader%2Fitem%2F{:016x}&i={}",
                ids[0], other_ids[0]
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).unwrap();
    let items = v["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["origin"]["streamId"], format!("feed/{feed}"));
    assert_eq!(
        items[0]["enclosure"][0]["href"],
        "https://img.example/x.png"
    );
    assert!(
        items[0]["categories"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "user/-/label/Tech")
    );

    // Mark read + star via edit-tag.
    let (st, body) = api
        .post(
            "/reader/api/0/edit-tag",
            &format!(
                "i={}&i={}&a=user/-/state/com.google/read&a=user/-/state/com.google/starred&T=x",
                ids[0], ids[1]
            ),
        )
        .await;
    assert_eq!((st, body.as_str()), (StatusCode::OK, "OK"));
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 3);
    let starred = api
        .get("/reader/api/0/stream/items/ids?s=user/-/state/com.google/starred")
        .await;
    assert_eq!(starred["itemRefs"].as_array().unwrap().len(), 2);
    let read = api
        .get("/reader/api/0/stream/items/ids?s=user/-/state/com.google/read")
        .await;
    assert_eq!(read["itemRefs"].as_array().unwrap().len(), 2);

    // Read in the app → skipped by the digest (default setting).
    let digest = oxwire::digest::DigestService::new(t.db.clone(), t.cfg.clone());
    assert_eq!(digest.count_pending().await.unwrap(), 3);

    // Mark the label as read, then the remaining feed.
    let (st, _) = api
        .post("/reader/api/0/mark-all-as-read", "s=user/-/label/Tech")
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 2);
    api.post("/reader/api/0/mark-all-as-read", &format!("s=feed/{other}"))
        .await;
    assert_eq!(db::articles::count_unread(&t.db).await.unwrap(), 0);

    // Stream contents of a label, as some apps use instead of ids.
    let c = api
        .get("/reader/api/0/stream/contents/user/-/label/Tech?n=2&r=o")
        .await;
    let items = c["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(c["continuation"].is_string());
}

#[tokio::test]
async fn manage_subscriptions() {
    let t = common::setup().await;
    db::topics::create(&t.db, "Wissen", "", 0).await.unwrap();
    let api = login(&t, "").await;

    let (st, body) = api
        .post(
            "/reader/api/0/subscription/quickadd",
            "quickadd=https%3A%2F%2Fnew.example%2Frss",
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let stream = v["streamId"].as_str().unwrap().to_string();
    let id: i64 = stream.strip_prefix("feed/").unwrap().parse().unwrap();

    let (st, _) = api
        .post(
            "/reader/api/0/subscription/edit",
            &format!("ac=edit&s={stream}&t=Mein%20Feed&a=user/-/label/Wissen"),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let f = db::feeds::get(&t.db, id).await.unwrap().unwrap();
    assert_eq!(f.custom_title.as_deref(), Some("Mein Feed"));
    assert!(f.default_topic_id.is_some());

    let (st, _) = api
        .post(
            "/reader/api/0/subscription/edit",
            "ac=subscribe&s=feed/https%3A%2F%2Fsecond.example%2Fatom.xml&t=Second",
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(db::feeds::list(&t.db).await.unwrap().len(), 2);

    let (st, _) = api
        .post(
            "/reader/api/0/subscription/edit",
            &format!("ac=unsubscribe&s={stream}"),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(db::feeds::get(&t.db, id).await.unwrap().is_none());

    // New password signs out existing sessions.
    db::greader::set_credentials(&t.db, "alice", "another-password")
        .await
        .unwrap();
    let (st, _) = api
        .post(
            "/reader/api/0/edit-tag",
            "i=1&a=user/-/state/com.google/read",
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}
