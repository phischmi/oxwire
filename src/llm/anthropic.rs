//! Minimal client for the Claude Messages API.
//!
//! There is no official Anthropic SDK for Rust, so this speaks the HTTP API
//! directly through reqwest: one request with a JSON-schema output format,
//! retries for temporary failures, and the parts of the response oxwire needs.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::config::Config;

pub const API_VERSION: &str = "2026-10-21";
/// Beta that lets the API answer with another model when the requested one
/// declines (`fallbacks: "default"`).
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Room for thinking plus a long digest.
const MAX_TOKENS: u32 = 32_000;
/// A digest is written in one request; give it time.
const TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    url: String,
    key: String,
    retry_delays: Vec<Duration>,
}

/// One digest request.
pub struct Request<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub user: &'a str,
    pub schema: &'a Value,
    pub effort: &'a str,
    /// Ask the API to retry a declined request on another model.
    pub fallbacks: bool,
}

#[derive(Debug, Deserialize)]
pub struct Response {
    #[serde(default)]
    pub content: Vec<Block>,
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub stop_details: Option<Value>,
    #[serde(default)]
    pub usage: Usage,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_creation_input_tokens: Option<i64>,
    #[serde(default)]
    pub cache_read_input_tokens: Option<i64>,
}

impl Usage {
    /// All input tokens, cached or not.
    pub fn input(&self) -> i64 {
        self.input_tokens
            + self.cache_creation_input_tokens.unwrap_or(0)
            + self.cache_read_input_tokens.unwrap_or(0)
    }
}

impl Response {
    /// The text blocks joined (thinking and other blocks are skipped).
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|b| match b {
                Block::Text { text } => Some(text.as_str()),
                Block::Other => None,
            })
            .collect()
    }

    /// Refusal category, if the API reported one.
    pub fn refusal_category(&self) -> Option<String> {
        self.stop_details
            .as_ref()?
            .get("category")?
            .as_str()
            .map(str::to_string)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// The key is missing, wrong or lacks permission. Retrying won't help.
    #[error("the API key was rejected (HTTP {0}): {1}")]
    Auth(u16, String),
    /// Overloaded, rate-limited or unreachable, still after retries.
    #[error("the Claude API is not available right now: {0}")]
    Unavailable(String),
    /// The request itself was not accepted.
    #[error("the Claude API rejected the request (HTTP {0}): {1}")]
    Rejected(u16, String),
}

impl Client {
    pub fn new(cfg: &Config) -> anyhow::Result<Option<Self>> {
        let Some(key) = &cfg.anthropic_api_key else {
            return Ok(None);
        };
        crate::util::init_crypto();
        Ok(Some(Self {
            http: reqwest::Client::builder()
                .user_agent(&cfg.user_agent)
                .timeout(TIMEOUT)
                .connect_timeout(Duration::from_secs(15))
                .build()?,
            url: format!("{}/v1/messages", cfg.anthropic_base_url),
            key: key.0.clone(),
            retry_delays: [10, 30, 90].map(Duration::from_secs).to_vec(),
        }))
    }

    /// Shorter waits between retries (tests).
    pub fn with_retry_delays(mut self, delays: Vec<Duration>) -> Self {
        self.retry_delays = delays;
        self
    }

    pub async fn create(&self, r: &Request<'_>) -> Result<Response, ApiError> {
        let mut body = json!({
            "model": r.model,
            "max_tokens": MAX_TOKENS,
            "system": r.system,
            "messages": [{"role": "user", "content": r.user}],
            "output_config": {
                "effort": r.effort,
                "format": {"type": "json_schema", "schema": r.schema},
            },
        });
        if r.fallbacks {
            body["fallbacks"] = json!("default");
        }

        let mut attempt = 0;
        loop {
            let mut req = self
                .http
                .post(&self.url)
                .header("x-api-key", &self.key)
                .header("anthropic-version", API_VERSION)
                .json(&body);
            if r.fallbacks {
                req = req.header("anthropic-beta", FALLBACK_BETA);
            }
            let err = match req.send().await {
                Err(e) => ApiError::Unavailable(e.without_url().to_string()),
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(|s| Duration::from_secs(s.min(120)));
                    let text = resp.text().await.unwrap_or_default();
                    if (200..300).contains(&status) {
                        return serde_json::from_str(&text).map_err(|e| {
                            ApiError::Rejected(status, format!("unreadable response: {e}"))
                        });
                    }
                    let msg = error_message(&text);
                    match status {
                        401 | 403 => return Err(ApiError::Auth(status, msg)),
                        408 | 429 | 500..=599 => {
                            if let Some(wait) = retry_after
                                && attempt < self.retry_delays.len()
                            {
                                warn!(status, attempt, "Claude API busy, retrying");
                                tokio::time::sleep(wait).await;
                                attempt += 1;
                                continue;
                            }
                            ApiError::Unavailable(format!("HTTP {status}: {msg}"))
                        }
                        _ => return Err(ApiError::Rejected(status, msg)),
                    }
                }
            };
            let Some(wait) = self.retry_delays.get(attempt) else {
                return Err(err);
            };
            warn!(error = %err, attempt, "Claude API request failed, retrying");
            tokio::time::sleep(*wait).await;
            attempt += 1;
        }
    }
}

/// The `error.message` of an API error body, or the body itself.
fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| crate::text::truncate(body.trim(), 300))
}
