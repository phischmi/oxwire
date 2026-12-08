//! HTTP plumbing shared by the providers: one client, status handling and
//! retries for temporary failures.

use std::time::Duration;

use serde_json::Value;
use tracing::warn;

/// A digest is written in one request; local models can be slow.
const TIMEOUT: Duration = Duration::from_secs(900);

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// The key is missing, wrong or lacks permission. Retrying won't help.
    #[error("the API key was rejected (HTTP {0}): {1}")]
    Auth(u16, String),
    /// Overloaded, rate-limited or unreachable, still after retries.
    #[error("the API is not available right now: {0}")]
    Unavailable(String),
    /// The request itself was not accepted, or the answer was unreadable.
    #[error("the API rejected the request (HTTP {0}): {1}")]
    Rejected(u16, String),
}

#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    retry_delays: Vec<Duration>,
}

impl Http {
    pub fn new(user_agent: &str) -> anyhow::Result<Self> {
        crate::util::init_crypto();
        Ok(Self {
            client: reqwest::Client::builder()
                .user_agent(user_agent)
                .timeout(TIMEOUT)
                .connect_timeout(Duration::from_secs(15))
                .build()?,
            retry_delays: [10, 30, 90].map(Duration::from_secs).to_vec(),
        })
    }

    /// Shorter waits between retries (tests).
    pub fn with_retry_delays(mut self, delays: Vec<Duration>) -> Self {
        self.retry_delays = delays;
        self
    }

    /// Send a request built by `build` (again for each retry) and return the
    /// body of a successful answer.
    pub async fn send(
        &self,
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<String, ApiError> {
        let mut attempt = 0;
        loop {
            let err = match build(&self.client).send().await {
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
                        return Ok(text);
                    }
                    let msg = error_message(&text);
                    match status {
                        401 | 403 => return Err(ApiError::Auth(status, msg)),
                        408 | 429 | 500..=599 => {
                            if let Some(wait) = retry_after
                                && attempt < self.retry_delays.len()
                            {
                                warn!(status, attempt, "API busy, retrying");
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
            warn!(error = %err, attempt, "API request failed, retrying");
            tokio::time::sleep(*wait).await;
            attempt += 1;
        }
    }
}

/// The `error.message` of an API error body (both providers use this
/// shape), or the body itself.
fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| crate::text::truncate(body.trim(), 300))
}
