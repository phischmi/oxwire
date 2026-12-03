//! Error type for HTTP handlers.

use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        AppError::Internal(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, msg) = match &self {
            AppError::NotFound => (
                StatusCode::NOT_FOUND,
                "Nicht gefunden · Not found".to_string(),
            ),
            AppError::BadRequest(m) => (StatusCode::BAD_REQUEST, m.clone()),
            AppError::Internal(e) => {
                tracing::error!(error = ?e, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Interner Fehler · Internal error".to_string(),
                )
            }
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>Error</title>\
             <body style=\"font-family:system-ui;padding:2rem\"><h1>{}</h1><p>{}</p>\
             <p><a href=\"/\">oxwire</a></p></body>",
            status.as_u16(),
            html_escape::encode_text(&msg)
        );
        (status, Html(body)).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
