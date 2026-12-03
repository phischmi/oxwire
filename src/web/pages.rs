//! UI pages (filled in step 3).

use axum::{Router, extract::{Path, State}, response::{IntoResponse, Response}, routing::get, http::StatusCode};

use crate::app::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/", get(|| async { "oxwire" }))
}

pub async fn digest_atom(State(_s): State<AppState>, Path(_token): Path<String>) -> Response {
    StatusCode::NOT_FOUND.into_response()
}
