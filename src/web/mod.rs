//! HTTP routing: UI, OAuth, MCP, reader API, Atom feed, health, static assets.
//!
//! The UI rejects cross-site form posts (`Sec-Fetch-Site` / `Origin` check)
//! and sends a strict CSP plus `X-Frame-Options: DENY`. Images are loaded
//! directly from the publishers (`img-src https:`, no referrer). The MCP
//! transport checks the `Host` header against DNS rebinding.

pub mod i18n;
pub mod pages;
pub mod tr;
pub mod views;

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use tokio_util::sync::CancellationToken;
use tower_http::{
    limit::RequestBodyLimitLayer, set_header::SetResponseHeaderLayer, trace::TraceLayer,
};

use crate::{app::AppState, auth, mcp};

/// Cache-busting token for static assets.
pub const ASSET_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Linked in the footer of every page. The AGPL asks anyone who runs a
/// modified version as a service to offer its source, so forks point
/// `repository` in Cargo.toml at their own code.
pub const SOURCE_URL: &str = env!("CARGO_PKG_REPOSITORY");

/// Whether the UI uses oxwire's own password login (and so shows a sign-out
/// button in the top bar). Set once in [`router`] from the config.
static PASSWORD_LOGIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn password_login() -> bool {
    PASSWORD_LOGIN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn router(state: AppState, shutdown: CancellationToken) -> Router {
    PASSWORD_LOGIN.store(
        state.cfg.ui_auth == crate::config::UiAuth::Password,
        std::sync::atomic::Ordering::Relaxed,
    );
    let mcp_service = mcp::service(state.digest.clone(), &state.cfg, shutdown);

    // Machine-facing endpoints, called by Claude's backend and reader apps.
    // They check their own credentials and need no UI sign-in, nor any proxy
    // authentication in front of them.
    let mcp_routes =
        Router::new()
            .nest_service("/mcp", mcp_service)
            .layer(middleware::from_fn_with_state(
                state.clone(),
                auth::require_bearer,
            ));
    let oauth_public = Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(auth::oauth::protected_resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(auth::oauth::protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(auth::oauth::authorization_server),
        )
        .route("/oauth/register", post(auth::oauth::register))
        .route("/oauth/token", post(auth::oauth::token))
        .layer(RequestBodyLimitLayer::new(64 * 1024));

    // Human-facing endpoints: behind the built-in login (or a proxy's).
    let protected = pages::routes()
        .route(
            "/oauth/authorize",
            get(auth::oauth::authorize_get).post(auth::oauth::authorize_post),
        )
        .route("/settings/password", post(auth::login::change_password))
        .route(
            "/settings/sessions/revoke",
            post(auth::login::revoke_sessions),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::login::require_login,
        ));
    let ui = protected
        .route(
            "/login",
            get(auth::login::login_get).post(auth::login::login_post),
        )
        .route(
            "/setup",
            get(auth::login::setup_get).post(auth::login::setup_post),
        )
        .route("/logout", post(auth::login::logout))
        .route("/lang/{code}", get(i18n::switch))
        .layer(middleware::from_fn(htmx_redirect))
        .layer(middleware::from_fn(csrf_guard))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; img-src 'self' data: https:; style-src 'self'; script-src 'self'; \
                 frame-ancestors 'none'; form-action 'self' https:; base-uri 'none'",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ));

    Router::new()
        .merge(mcp_routes)
        .merge(oauth_public)
        .merge(crate::greader::router(state.clone()))
        .merge(ui)
        .route("/healthz", get(healthz))
        .route("/feed/{token}/digests.atom", get(pages::digest_atom))
        .route("/static/{file}", get(static_file))
        .route("/sw.js", get(service_worker))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Reject cross-site state-changing requests to the UI. The session cookie is
/// SameSite=Lax, but with OXWIRE_UI_AUTH=proxy browsers attach cached proxy
/// credentials to cross-site form posts, so this matters there.
async fn csrf_guard(req: Request, next: Next) -> Response {
    let unsafe_method = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if unsafe_method {
        let h = req.headers();
        let sec_fetch = h.get("sec-fetch-site").and_then(|v| v.to_str().ok());
        let cross = match sec_fetch {
            Some(v) => !matches!(v, "same-origin" | "none"),
            None => {
                // Fallback: compare Origin with Host.
                match (
                    h.get(header::ORIGIN).and_then(|v| v.to_str().ok()),
                    h.get(header::HOST).and_then(|v| v.to_str().ok()),
                ) {
                    (Some(origin), Some(host)) => {
                        url::Url::parse(origin)
                            .ok()
                            .and_then(|u| {
                                u.host_str().map(|oh| match u.port() {
                                    Some(p) => format!("{oh}:{p}"),
                                    None => oh.to_string(),
                                })
                            })
                            .as_deref()
                            != Some(host)
                    }
                    _ => false,
                }
            }
        };
        if cross {
            tracing::warn!(path = %req.uri().path(), "blocked cross-site request");
            return (StatusCode::FORBIDDEN, "cross-site request blocked").into_response();
        }
    }
    next.run(req).await
}

/// htmx follows redirects inside XHR and would swap the whole target page
/// into a fragment. Turn redirects into `HX-Redirect` for htmx requests so the
/// browser navigates instead.
async fn htmx_redirect(req: Request, next: Next) -> Response {
    let is_htmx = req.headers().contains_key("hx-request");
    let mut resp = next.run(req).await;
    if is_htmx
        && resp.status().is_redirection()
        && let Some(loc) = resp.headers().get(header::LOCATION).cloned()
    {
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut().remove(header::LOCATION);
        resp.headers_mut().insert("hx-redirect", loc);
    }
    resp
}

async fn healthz(State(s): State<AppState>) -> Response {
    match sqlx::query_scalar::<_, i64>("SELECT 1")
        .fetch_one(&s.db)
        .await
    {
        Ok(_) => axum::Json(serde_json::json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
        }))
        .into_response(),
        Err(e) => {
            tracing::error!(error = ?e, "health check failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(serde_json::json!({ "status": "error" })),
            )
                .into_response()
        }
    }
}

/// Served from the root so it may handle the whole site (scope `/`), and
/// revalidated so browsers pick up a new version.
async fn service_worker() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_bytes!("../../static/sw.js").as_slice(),
    )
        .into_response()
}

async fn static_file(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    let (body, ctype): (&'static [u8], &str) = match name.as_str() {
        "app.css" => (
            include_bytes!("../../static/app.css"),
            "text/css; charset=utf-8",
        ),
        "app.js" => (
            include_bytes!("../../static/app.js"),
            "text/javascript; charset=utf-8",
        ),
        "htmx.min.js" => (
            include_bytes!("../../static/htmx.min.js"),
            "text/javascript; charset=utf-8",
        ),
        "favicon.svg" => (include_bytes!("../../static/favicon.svg"), "image/svg+xml"),
        "logo.svg" => (include_bytes!("../../static/logo.svg"), "image/svg+xml"),
        "manifest.webmanifest" => (
            include_bytes!("../../static/manifest.webmanifest"),
            "application/manifest+json",
        ),
        "apple-touch-icon.png" => (
            include_bytes!("../../static/apple-touch-icon.png"),
            "image/png",
        ),
        "icon-192.png" => (include_bytes!("../../static/icon-192.png"), "image/png"),
        "icon-512.png" => (include_bytes!("../../static/icon-512.png"), "image/png"),
        "icon-maskable-512.png" => (
            include_bytes!("../../static/icon-maskable-512.png"),
            "image/png",
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    // Pages reference assets with ?v=<version>, so those can be cached for
    // good. The manifest has a fixed URL that Chrome re-reads to update an
    // installed app, so it must be revalidated.
    let cache = if name == "manifest.webmanifest" {
        "no-cache"
    } else {
        "public, max-age=604800, immutable"
    };
    (
        [
            (header::CONTENT_TYPE, ctype),
            (header::CACHE_CONTROL, cache),
        ],
        body,
    )
        .into_response()
}
