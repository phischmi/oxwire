//! Authentication for the MCP endpoint: OAuth 2.1 (built-in, single user)
//! plus an optional static bearer token.

pub mod login;
pub mod oauth;

use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::{app::AppState, db, util::ct_eq};

/// Extract the bearer token from the Authorization header.
pub fn bearer(req: &Request) -> Option<&str> {
    let v = req.headers().get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = v.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

/// Middleware protecting `/mcp`.
pub async fn require_bearer(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let token = bearer(&req).map(str::to_string);
    let valid = match token.as_deref() {
        None => false,
        Some(t) => {
            if state
                .cfg
                .mcp_static_token
                .as_deref()
                .is_some_and(|s| ct_eq(s, t))
            {
                true
            } else {
                match db::oauth::validate_access(&state.db, t).await {
                    Ok(client) => client.is_some(),
                    Err(e) => {
                        tracing::error!(error = ?e, "token validation failed");
                        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                    }
                }
            }
        }
    };
    if valid {
        return next.run(req).await;
    }
    unauthorized(&state, token.is_some())
}

fn unauthorized(state: &AppState, had_token: bool) -> Response {
    let metadata = format!(
        "{}/.well-known/oauth-protected-resource/mcp",
        state.cfg.base()
    );
    let challenge = if had_token {
        format!(
            "Bearer resource_metadata=\"{metadata}\", error=\"invalid_token\", \
             error_description=\"The access token is invalid or expired\""
        )
    } else {
        format!(
            "Bearer resource_metadata=\"{metadata}\", scope=\"{}\"",
            oauth::SCOPE
        )
    };
    let mut resp = (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({
            "error": if had_token { "invalid_token" } else { "unauthorized" },
            "error_description": "Bearer token required"
        })),
    )
        .into_response();
    if let Ok(v) = HeaderValue::from_str(&challenge) {
        resp.headers_mut().insert(header::WWW_AUTHENTICATE, v);
    }
    resp
}
