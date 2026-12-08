//! Claude Messages API.
//!
//! There is no official Anthropic SDK for Rust, so this speaks the HTTP API
//! directly: one request with a JSON-schema output format and the parts of
//! the response oxwire needs.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Completion, Request, Stop,
    http::{ApiError, Http},
};
use crate::config::Config;

pub const API_VERSION: &str = "2026-10-21";
/// Beta that lets the API answer with another model when the requested one
/// declines (`fallbacks: "default"`).
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Room for thinking plus a long digest.
const MAX_TOKENS: u32 = 32_000;
/// How hard the model thinks. Writing a digest is sorting and summarising,
/// not a hard problem.
const EFFORT: &str = "medium";

#[derive(Clone)]
pub struct Client {
    http: Http,
    url: String,
    key: String,
}

#[derive(Debug, Deserialize)]
struct Response {
    #[serde(default)]
    content: Vec<Block>,
    stop_reason: Option<String>,
    #[serde(default)]
    stop_details: Option<Value>,
    #[serde(default)]
    usage: Usage,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block {
    Text {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Deserialize)]
struct Usage {
    #[serde(default)]
    input_tokens: i64,
    #[serde(default)]
    output_tokens: i64,
    #[serde(default)]
    cache_creation_input_tokens: Option<i64>,
    #[serde(default)]
    cache_read_input_tokens: Option<i64>,
}

impl Client {
    pub fn new(cfg: &Config, http: Http) -> Option<Self> {
        let key = cfg.anthropic_api_key.as_ref()?;
        Some(Self {
            http,
            url: format!("{}/v1/messages", cfg.anthropic_base_url),
            key: key.0.clone(),
        })
    }

    pub fn with_http(mut self, http: Http) -> Self {
        self.http = http;
        self
    }

    pub async fn complete(&self, r: &Request<'_>) -> Result<Completion, ApiError> {
        let mut body = json!({
            "model": r.model,
            "max_tokens": MAX_TOKENS,
            "system": r.system,
            "messages": [{"role": "user", "content": r.user}],
            "output_config": {
                "effort": EFFORT,
                "format": {"type": "json_schema", "schema": r.schema},
            },
        });
        let fallbacks = super::model_info(r.model).is_some_and(|m| m.fallbacks);
        if fallbacks {
            body["fallbacks"] = json!("default");
        }
        let text = self
            .http
            .send(|c| {
                let req = c
                    .post(&self.url)
                    .header("x-api-key", &self.key)
                    .header("anthropic-version", API_VERSION)
                    .json(&body);
                if fallbacks {
                    req.header("anthropic-beta", FALLBACK_BETA)
                } else {
                    req
                }
            })
            .await?;
        let resp: Response = serde_json::from_str(&text)
            .map_err(|e| ApiError::Rejected(200, format!("unreadable response: {e}")))?;

        let stop = match resp.stop_reason.as_deref() {
            Some("refusal") => Stop::Refusal(
                resp.stop_details
                    .as_ref()
                    .and_then(|d| d.get("category"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
            ),
            Some("max_tokens") => Stop::Length,
            _ => Stop::Done,
        };
        let u = &resp.usage;
        Ok(Completion {
            // Text blocks only; thinking and other blocks are skipped.
            text: resp
                .content
                .iter()
                .filter_map(|b| match b {
                    Block::Text { text } => Some(text.as_str()),
                    Block::Other => None,
                })
                .collect(),
            stop,
            input_tokens: u.input_tokens
                + u.cache_creation_input_tokens.unwrap_or(0)
                + u.cache_read_input_tokens.unwrap_or(0),
            output_tokens: u.output_tokens,
        })
    }
}
