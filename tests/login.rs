//! Built-in login for the web UI.

mod common;

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
    response::Response,
};
use oxwire::{
    app::AppState,
    auth::login,
    config::{Config, UiAuth},
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

async fn state(t: &common::TestDb) -> AppState {
    let mut cfg: Config = (*t.cfg).clone();
    cfg.ui_auth = UiAuth::Password;
    AppState::new(t.db.clone(), Arc::new(cfg)).unwrap()
}

fn app(s: &AppState) -> axum::Router {
    oxwire::web::router(s.clone(), CancellationToken::new())
}

async fn get(s: &AppState, path: &str, cookie: Option<&str>) -> Response {
    let mut r = Request::get(path);
    if let Some(c) = cookie {
        r = r.header(header::COOKIE, format!("{}={c}", login::COOKIE));
    }
    app(s)
        .oneshot(r.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn post(s: &AppState, path: &str, form: &str, cookie: Option<&str>) -> Response {
    let mut r = Request::post(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin");
    if let Some(c) = cookie {
        r = r.header(header::COOKIE, format!("{}={c}", login::COOKIE));
    }
    app(s)
        .oneshot(r.body(Body::from(form.to_string())).unwrap())
        .await
        .unwrap()
}

fn location(r: &Response) -> &str {
    r.headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap())
        .unwrap_or("")
}

/// Session token from a Set-Cookie header ("" when the cookie is cleared).
fn session_from(r: &Response) -> Option<String> {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(login::COOKIE))
        .map(|v| v.split(';').next().unwrap()[login::COOKIE.len() + 1..].to_string())
}

async fn body(r: Response) -> String {
    let b = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    String::from_utf8_lossy(&b).into_owned()
}

async fn signed_in(s: &AppState) -> String {
    login::set_password(&s.db, "a long enough password")
        .await
        .unwrap();
    let r = post(s, "/login", "password=a+long+enough+password", None).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    session_from(&r).unwrap()
}

#[tokio::test]
async fn fresh_instance_needs_setup_code() {
    let t = common::setup().await;
    let s = state(&t).await;

    let r = get(&s, "/feeds", None).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&r), "/setup?next=%2Ffeeds");
    let r = get(&s, "/login", None).await;
    assert_eq!(location(&r), "/setup");
    let r = get(&s, "/setup", None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(body(r).await.contains("Einrichtungscode"));

    let code = s.login.setup_code(&s.cfg.base());
    let r = post(
        &s,
        "/setup",
        "code=WRONG&password=0123456789&password2=0123456789",
        None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    assert!(!login::password_is_set(&s.db).await.unwrap());

    let form = |pw2: &str| format!("code={code}&password=0123456789&password2={pw2}&next=%2Ffeeds");
    let r = post(&s, "/setup", &form("0123456780"), None).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "passwords differ");
    let r = post(&s, "/setup", "code=x&password=short&password2=short", None).await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    let r = post(&s, "/setup", &form("0123456789"), None).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&r), "/feeds");
    let cookie = r
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    assert!(!cookie.contains("Secure"), "public URL in tests is http");
    let token = session_from(&r).unwrap();
    assert!(login::password_is_set(&s.db).await.unwrap());

    assert_eq!(
        get(&s, "/feeds", Some(&token)).await.status(),
        StatusCode::OK
    );
    // Setup is closed once a password exists, and the code is used up.
    let r = get(&s, "/setup", None).await;
    assert_eq!(location(&r), "/login");
    let r = post(&s, "/setup", &form("0123456789"), None).await;
    assert_eq!(location(&r), "/login?next=%2Ffeeds");
}

#[tokio::test]
async fn login_logout_and_redirect_back() {
    let t = common::setup().await;
    let s = state(&t).await;
    login::set_password(&s.db, "a long enough password")
        .await
        .unwrap();

    let r = get(&s, "/articles?view=starred", None).await;
    assert_eq!(location(&r), "/login?next=%2Farticles%3Fview%3Dstarred");
    let r = get(&s, "/login?next=%2Farticles", None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(body(r).await.contains("current-password"));

    let r = post(&s, "/login", "password=wrong&next=%2Farticles", None).await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    assert!(session_from(&r).is_none());

    let r = post(
        &s,
        "/login",
        "password=a+long+enough+password&next=%2Farticles",
        None,
    )
    .await;
    assert_eq!(location(&r), "/articles");
    let token = session_from(&r).unwrap();
    assert_eq!(get(&s, "/", Some(&token)).await.status(), StatusCode::OK);
    // Already signed in: the login page just forwards.
    assert_eq!(location(&get(&s, "/login", Some(&token)).await), "/");
    // Open redirects are refused.
    let r = post(
        &s,
        "/login",
        "password=a+long+enough+password&next=%2F%2Fevil.example",
        None,
    )
    .await;
    assert_eq!(location(&r), "/");

    let r = post(&s, "/logout", "", Some(&token)).await;
    assert_eq!(location(&r), "/login");
    assert_eq!(session_from(&r).as_deref(), Some(""));
    let r = get(&s, "/", Some(&token)).await;
    assert_eq!(location(&r), "/login", "old cookie no longer valid");
    let r = get(&s, "/", Some("made-up")).await;
    assert_eq!(location(&r), "/login");
}

#[tokio::test]
async fn machine_endpoints_stay_open() {
    let t = common::setup().await;
    let s = state(&t).await;
    login::set_password(&s.db, "a long enough password")
        .await
        .unwrap();

    for path in [
        "/healthz",
        "/static/app.css",
        "/.well-known/oauth-authorization-server",
    ] {
        assert_eq!(get(&s, path, None).await.status(), StatusCode::OK, "{path}");
    }
    // MCP answers with its own 401, not a login redirect.
    assert_eq!(
        get(&s, "/mcp", None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    // The OAuth consent page needs the login and returns to it afterwards.
    let r = get(&s, "/oauth/authorize?client_id=x&state=y", None).await;
    assert_eq!(
        location(&r),
        "/login?next=%2Foauth%2Fauthorize%3Fclient_id%3Dx%26state%3Dy"
    );
    // The language switch works before signing in.
    assert_eq!(
        get(&s, "/lang/en", None).await.status(),
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn htmx_requests_navigate_to_login() {
    let t = common::setup().await;
    let s = state(&t).await;
    login::set_password(&s.db, "a long enough password")
        .await
        .unwrap();
    let r = app(&s)
        .oneshot(
            Request::post("/poll-all")
                .header("hx-request", "true")
                .header("sec-fetch-site", "same-origin")
                .header(header::HOST, "localhost:8080")
                .header(header::REFERER, "http://localhost:8080/feeds")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.headers().get("hx-redirect").unwrap(),
        "/login?next=%2Ffeeds"
    );
}

#[tokio::test]
async fn password_change_signs_out_other_browsers() {
    let t = common::setup().await;
    let s = state(&t).await;
    let mine = signed_in(&s).await;
    let other =
        session_from(&post(&s, "/login", "password=a+long+enough+password", None).await).unwrap();

    let page = body(get(&s, "/settings", Some(&mine)).await).await;
    assert!(page.contains("/settings/password"));

    let r = post(
        &s,
        "/settings/password",
        "current=nope&password=new+password+1&password2=new+password+1",
        Some(&mine),
    )
    .await;
    assert!(location(&r).contains("err="));
    let r = post(
        &s,
        "/settings/password",
        "current=a+long+enough+password&password=new+password+1&password2=new+password+1",
        Some(&mine),
    )
    .await;
    assert!(location(&r).contains("ok="), "{}", location(&r));

    assert_eq!(get(&s, "/", Some(&mine)).await.status(), StatusCode::OK);
    assert_eq!(location(&get(&s, "/", Some(&other)).await), "/login");
    let r = post(&s, "/login", "password=a+long+enough+password", None).await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let r = post(&s, "/login", "password=new+password+1", None).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);

    // "Sign out all others" keeps the current browser.
    let third = session_from(&r).unwrap();
    let r = post(&s, "/settings/sessions/revoke", "", Some(&mine)).await;
    assert!(location(&r).contains("ok="));
    assert_eq!(get(&s, "/", Some(&mine)).await.status(), StatusCode::OK);
    assert_eq!(location(&get(&s, "/", Some(&third)).await), "/login");
}

#[tokio::test]
async fn reset_removes_password_and_sessions() {
    let t = common::setup().await;
    let s = state(&t).await;
    let token = signed_in(&s).await;
    login::reset(&s.db).await.unwrap();
    assert!(!login::password_is_set(&s.db).await.unwrap());
    assert_eq!(location(&get(&s, "/", Some(&token)).await), "/setup");
}
