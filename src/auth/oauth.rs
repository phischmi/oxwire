//! Minimal OAuth 2.1 authorization server for a single user.
//!
//! * Discovery: RFC 9728 (protected resource) + RFC 8414 (AS metadata)
//! * Clients: Dynamic Client Registration (RFC 7591) and Client ID Metadata
//!   Documents (client_id is an HTTPS URL)
//!   Documents (client_id is an HTTPS URL). Only the configured redirect URIs
//!   (claude.ai / claude.com, optionally loopback) are accepted.
//! * Authorization code + PKCE (S256 only); codes are single-use and live
//!   five minutes.
//! * Tokens are 256-bit random values stored only as SHA-256 hashes.
//!   Refresh tokens rotate; the previous one stays valid for two minutes so
//!   parallel refreshes do not lock the client out. Disconnecting a client
//!   in the UI revokes all its tokens at once.
//! * The consent page (`/oauth/authorize`) sits behind the web UI sign-in
//!   (or the proxy's authentication with `OXWIRE_UI_AUTH=proxy`) and adds a
//!   single-use CSRF nonce.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use askama::Template;
use axum::{
    Form, Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;

use crate::{
    app::AppState,
    db::{self, oauth::REFRESH_GRACE_SECS},
    error::{AppError, AppResult},
    util::{ct_eq, random_token, sha256_b64url, sha256_hex},
    web::{i18n::Lang, tr::Tr},
};

pub const SCOPE: &str = "oxwire";
const CODE_TTL_SECS: i64 = 300;
const CONSENT_TTL_SECS: i64 = 600;
const MAX_PENDING_CONSENTS: usize = 64;

/// In-memory state: pending consent requests (CSRF nonce → request).
pub struct OAuthState {
    pending: Mutex<HashMap<String, PendingConsent>>,
    http: reqwest::Client,
}

impl OAuthState {
    pub fn new(user_agent: &str) -> anyhow::Result<Self> {
        crate::util::init_crypto();
        Ok(Self {
            pending: Mutex::new(HashMap::new()),
            http: reqwest::Client::builder()
                .user_agent(user_agent)
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }
}

#[derive(Clone, Debug)]
struct PendingConsent {
    client_id: String,
    client_name: String,
    redirect_uri: String,
    state: Option<String>,
    code_challenge: String,
    scope: String,
    expires_at: i64,
}

// ---------------------------------------------------------------------------
// Discovery

pub async fn protected_resource(State(s): State<AppState>) -> Response {
    no_store(Json(json!({
        "resource": s.cfg.mcp_resource(),
        "authorization_servers": [s.cfg.base()],
        "scopes_supported": [SCOPE],
        "bearer_methods_supported": ["header"],
        "resource_name": "oxwire",
    })))
}

pub async fn authorization_server(State(s): State<AppState>) -> Response {
    let base = s.cfg.base();
    no_store(Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "scopes_supported": [SCOPE],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
        "code_challenge_methods_supported": ["S256"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    })))
}

fn no_store(body: impl IntoResponse) -> Response {
    let mut r = body.into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    r
}

// ---------------------------------------------------------------------------
// Redirect URI policy

fn is_loopback_redirect(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|u| {
        u.scheme() == "http"
            && matches!(
                u.host_str(),
                Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
            )
    })
}

/// Is this redirect URI allowed by the server configuration at all?
fn redirect_allowed(s: &AppState, uri: &str) -> bool {
    s.cfg.oauth_redirect_uris.iter().any(|u| u == uri)
        || (s.cfg.oauth_allow_loopback && is_loopback_redirect(uri))
}

/// Does `uri` match one of the client's registered URIs? Loopback URIs match
/// regardless of port (RFC 8252 §7.3).
fn redirect_matches(registered: &[String], uri: &str) -> bool {
    registered.iter().any(|r| {
        if r == uri {
            return true;
        }
        match (Url::parse(r), Url::parse(uri)) {
            (Ok(mut a), Ok(mut b)) if is_loopback_redirect(r) && is_loopback_redirect(uri) => {
                let _ = a.set_port(None);
                let _ = b.set_port(None);
                a == b
            }
            _ => false,
        }
    })
}

// ---------------------------------------------------------------------------
// Dynamic Client Registration

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    #[serde(default)]
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    token_endpoint_auth_method: Option<String>,
}

#[derive(Debug, Serialize)]
struct OAuthError {
    error: &'static str,
    error_description: String,
}

fn oauth_error(status: StatusCode, error: &'static str, desc: impl Into<String>) -> Response {
    no_store((
        status,
        Json(OAuthError {
            error,
            error_description: desc.into(),
        }),
    ))
}

pub async fn register(State(s): State<AppState>, body: axum::body::Bytes) -> Response {
    let req: RegisterRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                e.to_string(),
            );
        }
    };
    if req.redirect_uris.is_empty() {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "redirect_uris is required",
        );
    }
    if let Some(bad) = req.redirect_uris.iter().find(|u| !redirect_allowed(&s, u)) {
        tracing::warn!(redirect_uri = %bad, "client registration with disallowed redirect URI");
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            format!("redirect URI not allowed by this server: {bad}"),
        );
    }
    let method = match req.token_endpoint_auth_method.as_deref() {
        None | Some("none") => "none",
        Some("client_secret_post") => "client_secret_post",
        Some("client_secret_basic") => "client_secret_basic",
        Some(other) => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                format!("unsupported token_endpoint_auth_method {other}"),
            );
        }
    };
    let client_id = format!("oxc_{}", random_token(16));
    let secret = (method != "none").then(|| random_token(32));
    let name: Option<String> = req.client_name.map(|n| n.chars().take(100).collect());
    if let Err(e) = db::oauth::upsert_client(
        &s.db,
        &client_id,
        name.as_deref(),
        &req.redirect_uris,
        "dcr",
        secret.as_deref(),
    )
    .await
    {
        tracing::error!(error = ?e, "client registration failed");
        return oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "storage failed",
        );
    }
    tracing::info!(%client_id, client_name = ?name, "OAuth client registered");
    let mut body = json!({
        "client_id": client_id,
        "client_id_issued_at": db::now(),
        "redirect_uris": req.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": method,
        "scope": SCOPE,
    });
    if let Some(n) = name {
        body["client_name"] = json!(n);
    }
    if let Some(sec) = secret {
        body["client_secret"] = json!(sec);
        body["client_secret_expires_at"] = json!(0);
    }
    no_store((StatusCode::CREATED, Json(body)))
}

// ---------------------------------------------------------------------------
// Client ID Metadata Documents

#[derive(Debug, Deserialize)]
struct ClientMetadataDoc {
    client_id: String,
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

async fn resolve_cimd(s: &AppState, client_id: &str) -> Result<db::oauth::Client, String> {
    let url = Url::parse(client_id).map_err(|_| "client_id is not a valid URL".to_string())?;
    if url.scheme() != "https" || url.path() == "/" || url.fragment().is_some() {
        return Err("client_id metadata URL must be https with a path".into());
    }
    let resp = s
        .oauth
        .http
        .get(url.clone())
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| format!("could not fetch client metadata: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("client metadata returned HTTP {}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() > 64 * 1024 {
        return Err("client metadata document too large".into());
    }
    let doc: ClientMetadataDoc =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid client metadata: {e}"))?;
    if doc.client_id != client_id {
        return Err("client_id in metadata document does not match its URL".into());
    }
    db::oauth::upsert_client(
        &s.db,
        client_id,
        doc.client_name.as_deref(),
        &doc.redirect_uris,
        "cimd",
        None,
    )
    .await
    .map_err(|e| e.to_string())?;
    db::oauth::get_client(&s.db, client_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "client vanished".into())
}

// ---------------------------------------------------------------------------
// Authorization endpoint (consent)

#[derive(Debug, Deserialize)]
pub struct AuthorizeQuery {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    scope: Option<String>,
    resource: Option<String>,
}

#[derive(Template)]
#[template(path = "consent.html")]
struct ConsentPage {
    t: &'static Tr,
    lang: Lang,
    title: &'static str,
    nav: &'static str,
    client_name: String,
    client_id: String,
    redirect_host: String,
    nonce: String,
    error: Option<String>,
}

fn consent_error(lang: Lang, msg: impl Into<String>) -> AppResult<Response> {
    let page = ConsentPage {
        t: lang.t(),
        lang,
        title: lang.t().consent_failed,
        nav: "",
        client_name: String::new(),
        client_id: String::new(),
        redirect_host: String::new(),
        nonce: String::new(),
        error: Some(msg.into()),
    };
    Ok((
        StatusCode::BAD_REQUEST,
        Html(page.render().map_err(anyhow::Error::from)?),
    )
        .into_response())
}

fn resource_ok(s: &AppState, resource: Option<&str>) -> bool {
    match resource {
        None => true,
        Some(r) => {
            let r = r.trim_end_matches('/');
            r == s.cfg.mcp_resource() || r == s.cfg.base()
        }
    }
}

pub async fn authorize_get(
    State(s): State<AppState>,
    lang: Lang,
    Query(q): Query<AuthorizeQuery>,
) -> AppResult<Response> {
    // Errors before the redirect URI is validated must not redirect.
    let Some(client_id) = q.client_id.filter(|c| !c.is_empty()) else {
        return consent_error(lang, lang.pick("client_id fehlt.", "client_id is missing."));
    };
    let Some(redirect_uri) = q.redirect_uri.filter(|r| !r.is_empty()) else {
        return consent_error(
            lang,
            lang.pick("redirect_uri fehlt.", "redirect_uri is missing."),
        );
    };
    if !redirect_allowed(&s, &redirect_uri) {
        return consent_error(
            lang,
            match lang {
                Lang::De => format!(
                    "Die Weiterleitungsadresse {redirect_uri} ist nicht freigegeben \
                     (OXWIRE_OAUTH_REDIRECT_URIS)."
                ),
                Lang::En => format!(
                    "The redirect address {redirect_uri} is not allowed \
                     (OXWIRE_OAUTH_REDIRECT_URIS)."
                ),
            },
        );
    }
    let client = match db::oauth::get_client(&s.db, &client_id).await? {
        Some(c) if c.kind == "dcr" => c,
        existing => {
            if client_id.starts_with("https://") {
                match resolve_cimd(&s, &client_id).await {
                    Ok(c) => c,
                    Err(e) => {
                        // Fall back to a previously cached document if refetching failed.
                        match existing {
                            Some(c) => c,
                            None => {
                                return consent_error(
                                    lang,
                                    format!(
                                        "{}: {e}",
                                        lang.pick("Client-Metadaten", "Client metadata")
                                    ),
                                );
                            }
                        }
                    }
                }
            } else {
                return consent_error(
                    lang,
                    lang.pick(
                        "Unbekannter Client. Bitte den Connector neu hinzufügen.",
                        "Unknown client. Please add the connector again.",
                    ),
                );
            }
        }
    };
    if !redirect_matches(&client.redirect_uris(), &redirect_uri) {
        return consent_error(
            lang,
            lang.pick(
                "redirect_uri ist für diesen Client nicht registriert.",
                "redirect_uri is not registered for this client.",
            ),
        );
    }

    // From here on errors are reported to the client via redirect.
    let fail = |err: &str, desc: &str| -> AppResult<Response> {
        Ok(error_redirect(
            &s,
            &redirect_uri,
            q.state.as_deref(),
            err,
            desc,
        ))
    };
    if q.response_type.as_deref() != Some("code") {
        return fail(
            "unsupported_response_type",
            "only response_type=code is supported",
        );
    }
    let Some(challenge) = q.code_challenge.filter(|c| (43..=128).contains(&c.len())) else {
        return fail("invalid_request", "PKCE code_challenge is required");
    };
    if q.code_challenge_method.as_deref() != Some("S256") {
        return fail("invalid_request", "code_challenge_method must be S256");
    }
    if !resource_ok(&s, q.resource.as_deref()) {
        return fail("invalid_target", "unknown resource");
    }

    let nonce = random_token(24);
    let now = db::now();
    {
        let mut pending = s.oauth.pending.lock().unwrap();
        pending.retain(|_, p| p.expires_at > now);
        if pending.len() >= MAX_PENDING_CONSENTS {
            return fail(
                "temporarily_unavailable",
                "too many pending authorization requests",
            );
        }
        pending.insert(
            nonce.clone(),
            PendingConsent {
                client_id: client.client_id.clone(),
                client_name: client
                    .client_name
                    .clone()
                    .unwrap_or_else(|| client.client_id.clone()),
                redirect_uri: redirect_uri.clone(),
                state: q.state.clone(),
                code_challenge: challenge,
                scope: q.scope.unwrap_or_else(|| SCOPE.into()),
                expires_at: now + CONSENT_TTL_SECS,
            },
        );
    }
    let page = ConsentPage {
        t: lang.t(),
        lang,
        title: lang.t().consent_title,
        nav: "",
        client_name: client
            .client_name
            .unwrap_or_else(|| lang.pick("Unbenannter Client", "Unnamed client").into()),
        client_id: client.client_id,
        redirect_host: Url::parse(&redirect_uri)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default(),
        nonce,
        error: None,
    };
    Ok(Html(page.render().map_err(anyhow::Error::from)?).into_response())
}

#[derive(Debug, Deserialize)]
pub struct ConsentForm {
    nonce: String,
    decision: String,
}

pub async fn authorize_post(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<ConsentForm>,
) -> AppResult<Response> {
    let Some(p) = s.oauth.pending.lock().unwrap().remove(&f.nonce) else {
        return consent_error(
            lang,
            lang.pick(
                "Die Anfrage ist abgelaufen. Bitte die Verbindung neu starten.",
                "The request has expired. Please start the connection again.",
            ),
        );
    };
    if p.expires_at < db::now() {
        return consent_error(
            lang,
            lang.pick(
                "Die Anfrage ist abgelaufen. Bitte die Verbindung neu starten.",
                "The request has expired. Please start the connection again.",
            ),
        );
    }
    if f.decision != "allow" {
        tracing::info!(client_id = %p.client_id, "OAuth consent denied");
        return Ok(error_redirect(
            &s,
            &p.redirect_uri,
            p.state.as_deref(),
            "access_denied",
            "denied by user",
        ));
    }
    let code = random_token(32);
    db::oauth::insert_code(
        &s.db,
        &code,
        &p.client_id,
        &p.redirect_uri,
        &p.code_challenge,
        Some(&p.scope),
        CODE_TTL_SECS,
    )
    .await?;
    tracing::info!(client_id = %p.client_id, client_name = %p.client_name, "OAuth consent granted");
    let mut url = Url::parse(&p.redirect_uri).map_err(|e| AppError::BadRequest(e.to_string()))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("code", &code);
        if let Some(st) = &p.state {
            qp.append_pair("state", st);
        }
        qp.append_pair("iss", &s.cfg.base());
    }
    Ok(Redirect::to(url.as_str()).into_response())
}

fn error_redirect(
    s: &AppState,
    redirect_uri: &str,
    state: Option<&str>,
    err: &str,
    desc: &str,
) -> Response {
    let Ok(mut url) = Url::parse(redirect_uri) else {
        return (StatusCode::BAD_REQUEST, "invalid redirect_uri").into_response();
    };
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("error", err);
        qp.append_pair("error_description", desc);
        if let Some(st) = state {
            qp.append_pair("state", st);
        }
        qp.append_pair("iss", &s.cfg.base());
    }
    Redirect::to(url.as_str()).into_response()
}

// ---------------------------------------------------------------------------
// Token endpoint

#[derive(Debug, Deserialize)]
pub struct TokenRequest {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    resource: Option<String>,
}

#[derive(Debug, Serialize)]
struct TokenResponse {
    access_token: String,
    token_type: &'static str,
    expires_in: u64,
    refresh_token: String,
    scope: String,
}

/// Client credentials from Basic auth header or form body.
fn client_credentials(headers: &HeaderMap, req: &TokenRequest) -> (Option<String>, Option<String>) {
    if let Some(basic) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Basic ")
                .or_else(|| v.strip_prefix("basic "))
        })
        && let Ok(decoded) = STANDARD.decode(basic.trim())
        && let Ok(s) = String::from_utf8(decoded)
        && let Some((id, secret)) = s.split_once(':')
    {
        let dec = |x: &str| {
            url::form_urlencoded::parse(format!("x={x}").as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        return (Some(dec(id)), Some(dec(secret)));
    }
    (req.client_id.clone(), req.client_secret.clone())
}

async fn authenticate_client(
    s: &AppState,
    client_id: &str,
    secret: Option<&str>,
) -> Result<db::oauth::Client, Response> {
    let client = db::oauth::get_client(&s.db, client_id)
        .await
        .map_err(|_| oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "storage"))?
        .ok_or_else(|| oauth_error(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client"))?;
    if let Some(hash) = &client.client_secret_hash {
        let ok = secret.is_some_and(|sec| ct_eq(&sha256_hex(sec), hash));
        if !ok {
            return Err(oauth_error(
                StatusCode::UNAUTHORIZED,
                "invalid_client",
                "client authentication failed",
            ));
        }
    }
    Ok(client)
}

pub async fn token(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(req): Form<TokenRequest>,
) -> Response {
    match token_inner(&s, &headers, &req).await {
        Ok(r) | Err(r) => r,
    }
}

async fn token_inner(
    s: &AppState,
    headers: &HeaderMap,
    req: &TokenRequest,
) -> Result<Response, Response> {
    let server_err = |e: anyhow::Error| {
        tracing::error!(error = ?e, "token endpoint failed");
        oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "internal error",
        )
    };
    if !resource_ok(s, req.resource.as_deref()) {
        return Err(oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_target",
            "unknown resource",
        ));
    }
    let (client_id, secret) = client_credentials(headers, req);

    match req.grant_type.as_str() {
        "authorization_code" => {
            let invalid = |d: &str| oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", d);
            let code = req.code.as_deref().ok_or_else(|| invalid("code missing"))?;
            let verifier = req
                .code_verifier
                .as_deref()
                .filter(|v| (43..=128).contains(&v.len()))
                .ok_or_else(|| invalid("code_verifier missing or malformed"))?;
            let stored = db::oauth::take_code(&s.db, code)
                .await
                .map_err(server_err)?
                .ok_or_else(|| invalid("unknown or already used code"))?;
            if stored.expires_at < db::now() {
                return Err(invalid("code expired"));
            }
            let client_id = client_id.unwrap_or_else(|| stored.client_id.clone());
            if client_id != stored.client_id {
                return Err(invalid("code was issued to another client"));
            }
            authenticate_client(s, &client_id, secret.as_deref()).await?;
            if req
                .redirect_uri
                .as_deref()
                .is_some_and(|r| r != stored.redirect_uri)
            {
                return Err(invalid("redirect_uri mismatch"));
            }
            if !ct_eq(&sha256_b64url(verifier), &stored.code_challenge) {
                return Err(invalid("PKCE verification failed"));
            }
            let resp = issue_tokens(s, &client_id, stored.scope.as_deref())
                .await
                .map_err(server_err)?;
            tracing::info!(%client_id, "issued tokens (authorization_code)");
            Ok(resp)
        }
        "refresh_token" => {
            let invalid = |d: &str| oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", d);
            let rt = req
                .refresh_token
                .as_deref()
                .ok_or_else(|| invalid("refresh_token missing"))?;
            let stored = db::oauth::get_refresh(&s.db, rt)
                .await
                .map_err(server_err)?
                .ok_or_else(|| invalid("unknown refresh token"))?;
            let now = db::now();
            if stored.revoked_at.is_some() || stored.expires_at < now {
                return Err(invalid("refresh token expired or revoked"));
            }
            if stored
                .rotated_at
                .is_some_and(|r| r + REFRESH_GRACE_SECS < now)
            {
                return Err(invalid("refresh token was already used"));
            }
            let client_id = client_id.unwrap_or_else(|| stored.client_id.clone());
            if client_id != stored.client_id {
                return Err(invalid("refresh token was issued to another client"));
            }
            authenticate_client(s, &client_id, secret.as_deref()).await?;
            db::oauth::mark_rotated(&s.db, rt)
                .await
                .map_err(server_err)?;
            let resp = issue_tokens(s, &client_id, stored.scope.as_deref())
                .await
                .map_err(server_err)?;
            tracing::debug!(%client_id, "issued tokens (refresh_token)");
            Ok(resp)
        }
        other => Err(oauth_error(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            format!("grant_type {other} is not supported"),
        )),
    }
}

async fn issue_tokens(
    s: &AppState,
    client_id: &str,
    scope: Option<&str>,
) -> anyhow::Result<Response> {
    let access = format!("oxa_{}", random_token(32));
    let refresh = format!("oxr_{}", random_token(32));
    let access_ttl = s.cfg.access_token_ttl.as_secs() as i64;
    let refresh_ttl = s.cfg.refresh_token_ttl.as_secs() as i64;
    let scope = scope.unwrap_or(SCOPE);
    db::oauth::insert_token(&s.db, &access, "access", client_id, Some(scope), access_ttl).await?;
    db::oauth::insert_token(
        &s.db,
        &refresh,
        "refresh",
        client_id,
        Some(scope),
        refresh_ttl,
    )
    .await?;
    let mut resp = no_store(Json(TokenResponse {
        access_token: access,
        token_type: "Bearer",
        expires_in: access_ttl as u64,
        refresh_token: refresh,
        scope: scope.to_string(),
    }));
    resp.headers_mut()
        .insert(header::PRAGMA, "no-cache".parse().unwrap());
    Ok(resp)
}

pub type Shared = Arc<OAuthState>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_matching_ignores_port() {
        let reg = vec!["http://localhost:1234/callback".to_string()];
        assert!(redirect_matches(&reg, "http://localhost:9999/callback"));
        assert!(!redirect_matches(&reg, "http://localhost:9999/other"));
        assert!(!redirect_matches(&reg, "https://evil.example/callback"));
    }
}
