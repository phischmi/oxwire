//! Built-in login for the web UI: one password (Argon2id), session cookies.
//!
//! Until a password is set, `/setup` asks for a one-time setup code that is
//! only written to the server log, so nobody else can claim a fresh instance.
//!
//! * Session cookies hold 256 random bits (stored as SHA-256), are
//!   `HttpOnly`, `SameSite=Lax` and `Secure` behind https, and expire after
//!   90 days without use.
//! * Failed attempts are slowed down; after ten failures in 15 minutes
//!   sign-in pauses.
//! * Redirects after sign-in only go to local paths.
//! * Changing the password signs out all other sessions;
//!   `oxwire reset-password` removes password and sessions.

use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier},
};
use askama::Template;
use axum::{
    Form,
    extract::{Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
};
use serde::Deserialize;

use crate::{
    app::AppState,
    config::UiAuth,
    db,
    error::{AppError, AppResult},
    util::ct_eq,
    web::{i18n::Lang, i18n::referer_path, tr::Tr},
};

pub const COOKIE: &str = "oxwire_session";
const PASSWORD_KEY: &str = "ui_password";
pub const MIN_LEN: usize = 10;
const MAX_LEN: usize = 256;
/// At most this many failed attempts per window, then wait.
const MAX_FAILURES: usize = 10;
const WINDOW: Duration = Duration::from_secs(15 * 60);
const FAIL_DELAY: Duration = Duration::from_millis(700);

/// In-memory state: failed attempts (global, the app has one user) and the
/// setup code while no password exists.
#[derive(Default)]
pub struct LoginGuard {
    failures: Mutex<VecDeque<Instant>>,
    setup_code: Mutex<Option<String>>,
}

impl LoginGuard {
    /// Seconds until the next attempt is allowed, if currently locked.
    fn locked_for(&self) -> Option<u64> {
        let mut f = self.failures.lock().unwrap();
        while f.front().is_some_and(|t| t.elapsed() >= WINDOW) {
            f.pop_front();
        }
        (f.len() >= MAX_FAILURES).then(|| (WINDOW.saturating_sub(f[0].elapsed())).as_secs() + 1)
    }

    fn record_failure(&self) {
        self.failures.lock().unwrap().push_back(Instant::now());
    }

    fn reset_failures(&self) {
        self.failures.lock().unwrap().clear();
    }

    /// The current setup code; generated (and logged) on first use.
    pub fn setup_code(&self, base_url: &str) -> String {
        let mut c = self.setup_code.lock().unwrap();
        if let Some(code) = c.as_ref() {
            return code.clone();
        }
        let code = new_setup_code();
        tracing::warn!(
            "No password set for the web UI yet. Open {base_url}/setup and enter the setup code {code}"
        );
        *c = Some(code.clone());
        code
    }

    fn check_setup_code(&self, input: &str) -> bool {
        let norm = |s: &str| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_uppercase()
        };
        self.setup_code
            .lock()
            .unwrap()
            .as_deref()
            .is_some_and(|c| ct_eq(&norm(c), &norm(input)))
    }

    fn clear_setup_code(&self) {
        *self.setup_code.lock().unwrap() = None;
    }
}

/// 12 characters from an alphabet without look-alikes, e.g. `K7QM-2XWP-9HDA`.
fn new_setup_code() -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut buf = [0u8; 12];
    rand::fill(&mut buf[..]);
    let chars: Vec<char> = buf
        .iter()
        .map(|b| ALPHABET[(*b % 32) as usize] as char)
        .collect();
    chars
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

// ---------------------------------------------------------------------------
// Password storage

fn hash_sync(pw: &str) -> Result<String> {
    let mut salt = [0u8; 16];
    rand::fill(&mut salt[..]);
    Ok(Argon2::default()
        .hash_password_with_salt(pw.as_bytes(), &salt)
        .map_err(|e| anyhow!("hashing password: {e}"))?
        .to_string())
}

/// Checks against a PHC string; its parameters (not the defaults) apply.
fn verify_sync(pw: &str, phc: &str) -> bool {
    Argon2::default()
        .verify_password(pw.as_bytes(), phc)
        .is_ok()
}

pub async fn password_is_set(db: &db::Db) -> Result<bool> {
    Ok(db::settings::get_meta(db, PASSWORD_KEY).await?.is_some())
}

pub async fn set_password(db: &db::Db, pw: &str) -> Result<()> {
    let pw = pw.to_string();
    let phc = tokio::task::spawn_blocking(move || hash_sync(&pw)).await??;
    db::settings::set_meta(db, PASSWORD_KEY, &phc).await
}

async fn verify_password(db: &db::Db, pw: &str) -> Result<bool> {
    let Some(phc) = db::settings::get_meta(db, PASSWORD_KEY).await? else {
        return Ok(false);
    };
    let pw = pw.to_string();
    Ok(tokio::task::spawn_blocking(move || verify_sync(&pw, &phc)).await?)
}

/// Remove the password and every session (CLI `reset-password`).
pub async fn reset(db: &db::Db) -> Result<()> {
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(format!("meta:{PASSWORD_KEY}"))
        .execute(db)
        .await?;
    db::ui_sessions::delete_others(db, None).await?;
    Ok(())
}

fn check_new_password(pw: &str, pw2: &str, lang: Lang) -> Result<(), String> {
    if pw != pw2 {
        return Err(lang
            .pick(
                "Die beiden Passwörter stimmen nicht überein.",
                "The two passwords do not match.",
            )
            .into());
    }
    let n = pw.chars().count();
    if n < MIN_LEN {
        return Err(match lang {
            Lang::De => format!("Das Passwort braucht mindestens {MIN_LEN} Zeichen."),
            Lang::En => format!("The password needs at least {MIN_LEN} characters."),
        });
    }
    if n > MAX_LEN {
        return Err(lang
            .pick("Das Passwort ist zu lang.", "The password is too long.")
            .into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Cookies

pub fn session_cookie(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
        .filter(|v| !v.is_empty())
}

fn set_cookie(resp: &mut Response, s: &AppState, value: &str, max_age: i64) {
    let secure = if s.cfg.secure_cookies() {
        "; Secure"
    } else {
        ""
    };
    let c = format!("{COOKIE}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}");
    if let Ok(v) = HeaderValue::from_str(&c) {
        resp.headers_mut().append(header::SET_COOKIE, v);
    }
}

fn issue_cookie(resp: &mut Response, s: &AppState, token: &str) {
    set_cookie(resp, s, token, db::ui_sessions::IDLE_SECS);
}

/// Local path to continue to after login. Never another origin, never the
/// login pages themselves.
fn safe_next(next: Option<&str>) -> String {
    next.filter(|p| {
        p.starts_with('/')
            && !p.starts_with("//")
            && !p.contains('\\')
            && p.len() < 2048
            && !["/login", "/setup", "/logout"]
                .iter()
                .any(|x| p.starts_with(x))
    })
    .unwrap_or("/")
    .to_string()
}

fn login_redirect(target: &str, next: &str) -> Response {
    if next == "/" {
        return Redirect::to(target).into_response();
    }
    let q: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("next", next)
        .finish();
    Redirect::to(&format!("{target}?{q}")).into_response()
}

// ---------------------------------------------------------------------------
// Middleware

/// Protects the web UI unless a proxy does (`OXWIRE_UI_AUTH=proxy`).
pub async fn require_login(State(s): State<AppState>, req: Request, next: Next) -> Response {
    if s.cfg.ui_auth == UiAuth::Proxy {
        return next.run(req).await;
    }
    if let Some(token) = session_cookie(req.headers()) {
        match db::ui_sessions::validate(&s.db, &token).await {
            Ok(Some(refreshed)) => {
                let mut resp = next.run(req).await;
                if refreshed {
                    issue_cookie(&mut resp, &s, &token);
                }
                return resp;
            }
            Ok(None) => {}
            Err(e) => return AppError::Internal(e).into_response(),
        }
    }
    // Not signed in: remember where the user wanted to go. For htmx and form
    // posts that is the page they are on, not the fragment/action URL.
    let h = req.headers();
    let wanted = if req.method() == Method::GET && !h.contains_key("hx-request") {
        req.uri().path_and_query().map(|p| p.as_str().to_string())
    } else {
        referer_path(h)
    };
    let next = safe_next(wanted.as_deref());
    let target = match password_is_set(&s.db).await {
        Ok(true) => "/login",
        Ok(false) => "/setup",
        Err(e) => return AppError::Internal(e).into_response(),
    };
    login_redirect(target, &next)
}

// ---------------------------------------------------------------------------
// Pages

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    setup: bool,
    error: Option<String>,
    next: String,
    min_len: usize,
}

fn render(
    lang: Lang,
    setup: bool,
    error: Option<String>,
    next: String,
    status: StatusCode,
) -> AppResult<Response> {
    let t = lang.t();
    let page = LoginPage {
        t,
        lang,
        title: if setup { t.setup_title } else { t.login_title }.into(),
        nav: "",
        setup,
        error,
        next,
        min_len: MIN_LEN,
    };
    let html = page.render().map_err(anyhow::Error::from)?;
    Ok((status, Html(html)).into_response())
}

async fn signed_in(s: &AppState, h: &HeaderMap) -> AppResult<bool> {
    Ok(match session_cookie(h) {
        Some(t) => db::ui_sessions::validate(&s.db, &t).await?.is_some(),
        None => false,
    })
}

fn locked_msg(lang: Lang, secs: u64) -> String {
    let min = secs.div_ceil(60);
    match lang {
        Lang::De => format!("Zu viele Fehlversuche. Bitte in {min} Minuten erneut versuchen."),
        Lang::En => format!("Too many failed attempts. Please try again in {min} minutes."),
    }
}

#[derive(Debug, Deserialize)]
pub struct NextQuery {
    next: Option<String>,
}

pub async fn login_get(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Query(q): Query<NextQuery>,
) -> AppResult<Response> {
    let next = safe_next(q.next.as_deref());
    if s.cfg.ui_auth == UiAuth::Proxy || signed_in(&s, &headers).await? {
        return Ok(Redirect::to(&next).into_response());
    }
    if !password_is_set(&s.db).await? {
        return Ok(login_redirect("/setup", &next));
    }
    render(lang, false, None, next, StatusCode::OK)
}

#[derive(Debug, Deserialize)]
pub struct LoginForm {
    #[serde(default)]
    password: String,
    next: Option<String>,
}

pub async fn login_post(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Form(f): Form<LoginForm>,
) -> AppResult<Response> {
    let next = safe_next(f.next.as_deref());
    if s.cfg.ui_auth == UiAuth::Proxy {
        return Ok(Redirect::to(&next).into_response());
    }
    if let Some(secs) = s.login.locked_for() {
        return render(
            lang,
            false,
            Some(locked_msg(lang, secs)),
            next,
            StatusCode::TOO_MANY_REQUESTS,
        );
    }
    if !verify_password(&s.db, &f.password).await? {
        s.login.record_failure();
        tracing::warn!("failed login to the web UI");
        tokio::time::sleep(FAIL_DELAY).await;
        let msg = lang.pick("Falsches Passwort.", "Wrong password.").into();
        return render(lang, false, Some(msg), next, StatusCode::UNAUTHORIZED);
    }
    s.login.reset_failures();
    start_session(&s, &headers, &next).await
}

async fn start_session(s: &AppState, h: &HeaderMap, next: &str) -> AppResult<Response> {
    let ua = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let token = db::ui_sessions::create(&s.db, ua).await?;
    let mut resp = Redirect::to(next).into_response();
    issue_cookie(&mut resp, s, &token);
    Ok(resp)
}

pub async fn setup_get(
    State(s): State<AppState>,
    lang: Lang,
    Query(q): Query<NextQuery>,
) -> AppResult<Response> {
    let next = safe_next(q.next.as_deref());
    if s.cfg.ui_auth == UiAuth::Proxy {
        return Ok(Redirect::to(&next).into_response());
    }
    if password_is_set(&s.db).await? {
        return Ok(login_redirect("/login", &next));
    }
    s.login.setup_code(&s.cfg.base());
    render(lang, true, None, next, StatusCode::OK)
}

#[derive(Debug, Deserialize)]
pub struct SetupForm {
    #[serde(default)]
    code: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    password2: String,
    next: Option<String>,
}

pub async fn setup_post(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Form(f): Form<SetupForm>,
) -> AppResult<Response> {
    let next = safe_next(f.next.as_deref());
    if s.cfg.ui_auth == UiAuth::Proxy {
        return Ok(Redirect::to(&next).into_response());
    }
    if password_is_set(&s.db).await? {
        return Ok(login_redirect("/login", &next));
    }
    if let Some(secs) = s.login.locked_for() {
        return render(
            lang,
            true,
            Some(locked_msg(lang, secs)),
            next,
            StatusCode::TOO_MANY_REQUESTS,
        );
    }
    s.login.setup_code(&s.cfg.base());
    if !s.login.check_setup_code(&f.code) {
        s.login.record_failure();
        tokio::time::sleep(FAIL_DELAY).await;
        let msg = lang
            .pick(
                "Der Einrichtungscode stimmt nicht. Du findest ihn im Log des Containers.",
                "The setup code is wrong. You find it in the container log.",
            )
            .into();
        return render(lang, true, Some(msg), next, StatusCode::UNAUTHORIZED);
    }
    if let Err(msg) = check_new_password(&f.password, &f.password2, lang) {
        return render(lang, true, Some(msg), next, StatusCode::BAD_REQUEST);
    }
    set_password(&s.db, &f.password).await?;
    s.login.clear_setup_code();
    s.login.reset_failures();
    tracing::info!("password for the web UI set");
    start_session(&s, &headers, &next).await
}

pub async fn logout(State(s): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    if let Some(t) = session_cookie(&headers) {
        db::ui_sessions::delete(&s.db, &t).await?;
    }
    let target = if s.cfg.ui_auth == UiAuth::Proxy {
        "/"
    } else {
        "/login"
    };
    let mut resp = Redirect::to(target).into_response();
    set_cookie(&mut resp, &s, "", 0);
    Ok(resp)
}

// ---------------------------------------------------------------------------
// Settings actions (behind `require_login`)

#[derive(Debug, Deserialize)]
pub struct PasswordForm {
    #[serde(default)]
    current: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    password2: String,
}

/// Change the password; signs out all other browsers.
pub async fn change_password(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Form(f): Form<PasswordForm>,
) -> AppResult<Response> {
    use crate::web::pages::{redirect_err, redirect_ok};
    const BACK: &str = "/settings#login";
    if s.cfg.ui_auth == UiAuth::Proxy {
        return Err(AppError::BadRequest("OXWIRE_UI_AUTH=proxy".into()));
    }
    if let Some(secs) = s.login.locked_for() {
        return Ok(redirect_err(BACK, &locked_msg(lang, secs)));
    }
    if !verify_password(&s.db, &f.current).await? {
        s.login.record_failure();
        tokio::time::sleep(FAIL_DELAY).await;
        return Ok(redirect_err(
            BACK,
            lang.pick(
                "Das aktuelle Passwort stimmt nicht.",
                "The current password is wrong.",
            ),
        ));
    }
    if let Err(msg) = check_new_password(&f.password, &f.password2, lang) {
        return Ok(redirect_err(BACK, &msg));
    }
    set_password(&s.db, &f.password).await?;
    db::ui_sessions::delete_others(&s.db, session_cookie(&headers).as_deref()).await?;
    Ok(redirect_ok(
        BACK,
        lang.pick(
            "Passwort geändert. Andere Geräte wurden abgemeldet.",
            "Password changed. Other devices were signed out.",
        ),
    ))
}

/// Sign out every browser except this one.
pub async fn revoke_sessions(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
) -> AppResult<Response> {
    let n = db::ui_sessions::delete_others(&s.db, session_cookie(&headers).as_deref()).await?;
    let msg = match lang {
        Lang::De => format!("{n} andere Sitzung(en) abgemeldet."),
        Lang::En => format!("Signed out {n} other session(s)."),
    };
    Ok(crate::web::pages::redirect_ok("/settings#login", &msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_roundtrip() {
        let h = hash_sync("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_sync("correct horse battery", &h));
        assert!(!verify_sync("correct horse batterie", &h));
        assert!(!verify_sync("x", "not a hash"));
    }

    #[test]
    fn hashes_from_older_versions_still_verify() {
        // Written by oxwire 0.3.0 (argon2 0.5): passwords set back then keep working.
        let old = "$argon2id$v=19$m=19456,t=2,p=1$dpmSttlln0AmGNHRCEVVUg$rWMRR4wSmXOb8GHmTiYUOnbNi93ExGkIjGQqgwYzksQ";
        assert!(verify_sync("legacy password 0.5", old));
        assert!(!verify_sync("legacy password 0.6", old));
        // Same format and parameters as before.
        assert!(
            hash_sync("x")
                .unwrap()
                .starts_with("$argon2id$v=19$m=19456,t=2,p=1$")
        );
    }

    #[test]
    fn setup_code_format_and_check() {
        let g = LoginGuard::default();
        let c = g.setup_code("http://x");
        assert_eq!(c.len(), 14);
        assert_eq!(g.setup_code("http://x"), c, "stable until cleared");
        assert!(g.check_setup_code(&c.to_lowercase().replace('-', " ")));
        assert!(!g.check_setup_code("AAAA-AAAA-AAAA"));
        g.clear_setup_code();
        assert!(!g.check_setup_code(&c));
    }

    #[test]
    fn next_is_local_only() {
        assert_eq!(safe_next(Some("/articles?q=x")), "/articles?q=x");
        assert_eq!(safe_next(Some("//evil.example")), "/");
        assert_eq!(safe_next(Some("https://evil.example")), "/");
        assert_eq!(safe_next(Some("/\\evil")), "/");
        assert_eq!(safe_next(Some("/login?next=/x")), "/");
        assert_eq!(safe_next(None), "/");
    }

    #[test]
    fn lockout_after_failures() {
        let g = LoginGuard::default();
        for _ in 0..MAX_FAILURES - 1 {
            g.record_failure();
        }
        assert!(g.locked_for().is_none());
        g.record_failure();
        assert!(g.locked_for().is_some_and(|s| s > 800));
        g.reset_failures();
        assert!(g.locked_for().is_none());
    }
}
