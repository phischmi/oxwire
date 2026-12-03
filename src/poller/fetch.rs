//! HTTP fetching with conditional requests and a body size limit.

use anyhow::{Result, bail};
use reqwest::{StatusCode, header};

use crate::db::feeds::Feed;

pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;

pub enum FetchOutcome {
    NotModified,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
        last_modified: Option<String>,
        /// Final URL after redirects (used as base for relative links).
        final_url: String,
    },
}

pub fn build_client(user_agent: &str, timeout: std::time::Duration) -> Result<reqwest::Client> {
    crate::util::init_crypto();
    Ok(reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(timeout)
        .connect_timeout(timeout.min(std::time::Duration::from_secs(10)))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?)
}

pub async fn fetch(client: &reqwest::Client, feed: &Feed) -> Result<FetchOutcome> {
    let mut req = client.get(&feed.url).header(
        header::ACCEPT,
        "application/rss+xml, application/atom+xml, application/feed+json, application/xml;q=0.9, text/xml;q=0.9, */*;q=0.5",
    );
    if let Some(etag) = &feed.etag {
        req = req.header(header::IF_NONE_MATCH, etag);
    }
    if let Some(lm) = &feed.last_modified {
        req = req.header(header::IF_MODIFIED_SINCE, lm);
    }
    let mut resp = req.send().await?;
    let status = resp.status();
    if status == StatusCode::NOT_MODIFIED {
        return Ok(FetchOutcome::NotModified);
    }
    if !status.is_success() {
        bail!("HTTP {status}");
    }
    let header_str = |name: header::HeaderName| {
        resp.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let etag = header_str(header::ETAG);
    let last_modified = header_str(header::LAST_MODIFIED);
    let final_url = resp.url().to_string();
    if resp
        .content_length()
        .is_some_and(|l| l as usize > MAX_BODY_BYTES)
    {
        bail!("feed too large (> {} MiB)", MAX_BODY_BYTES / 1024 / 1024);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len() + chunk.len() > MAX_BODY_BYTES {
            bail!("feed too large (> {} MiB)", MAX_BODY_BYTES / 1024 / 1024);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(FetchOutcome::Body {
        bytes,
        etag,
        last_modified,
        final_url,
    })
}
