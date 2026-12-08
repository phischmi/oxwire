//! OpenAI-compatible Chat Completions API.
//!
//! Besides OpenAI itself, many servers speak this API: Ollama and LM Studio
//! for local models, OpenRouter, Mistral and others. oxwire asks for a
//! strict JSON-schema answer (`response_format`); servers that ignore it
//! still usually return the JSON, and anything unusable is sent back once.

use serde::Deserialize;
use serde_json::json;

use super::{
    Completion, Request, Stop,
    http::{ApiError, Http},
};
use crate::config::Config;

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Clone)]
pub struct Client {
    http: Http,
    url: String,
    key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Response {
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: Message,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Message {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    refusal: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Usage {
    #[serde(default)]
    prompt_tokens: i64,
    #[serde(default)]
    completion_tokens: i64,
}

impl Client {
    /// Available when a key or a base URL is configured (local servers such
    /// as Ollama need no key).
    pub fn new(cfg: &Config, http: Http) -> Option<Self> {
        if cfg.openai_api_key.is_none() && cfg.openai_base_url.is_none() {
            return None;
        }
        let base = cfg.openai_base_url.as_deref().unwrap_or(DEFAULT_BASE_URL);
        Some(Self {
            http,
            url: format!("{base}/chat/completions"),
            key: cfg.openai_api_key.as_ref().map(|k| k.0.clone()),
        })
    }

    pub fn with_http(mut self, http: Http) -> Self {
        self.http = http;
        self
    }

    pub async fn complete(&self, r: &Request<'_>) -> Result<Completion, ApiError> {
        let body = json!({
            "model": r.model,
            "messages": [
                {"role": "system", "content": r.system},
                {"role": "user", "content": r.user},
            ],
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": "digest", "strict": true, "schema": r.schema},
            },
        });
        let text = self
            .http
            .send(|c| {
                let req = c.post(&self.url).json(&body);
                match &self.key {
                    Some(k) => req.bearer_auth(k),
                    None => req,
                }
            })
            .await?;
        let resp: Response = serde_json::from_str(&text)
            .map_err(|e| ApiError::Rejected(200, format!("unreadable response: {e}")))?;
        let usage = resp.usage.unwrap_or_default();
        let Some(choice) = resp.choices.into_iter().next() else {
            return Err(ApiError::Rejected(
                200,
                "the answer contains no choice".into(),
            ));
        };
        let stop = match (&choice.message.refusal, choice.finish_reason.as_deref()) {
            (Some(reason), _) => Stop::Refusal(Some(crate::text::truncate(reason, 200))),
            (None, Some("content_filter")) => Stop::Refusal(Some("content_filter".into())),
            (None, Some("length")) => Stop::Length,
            _ => Stop::Done,
        };
        Ok(Completion {
            text: choice.message.content.unwrap_or_default(),
            stop,
            input_tokens: usage.prompt_tokens,
            output_tokens: usage.completion_tokens,
        })
    }
}
