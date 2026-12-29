//! Configuration from environment variables.

use std::{env, net::SocketAddr, path::PathBuf, time::Duration};

use anyhow::{Context, Result, bail};
use url::Url;

/// Defaults for values that can later be overridden in the UI (stored in the
/// `settings` table).
#[derive(Debug, Clone)]
pub struct SettingDefaults {
    pub poll_interval_min: i64,
    pub batch_limit: i64,
    pub min_articles: i64,
    pub auto_ack_days: i64,
    pub teaser_chars: i64,
    pub article_chars: i64,
    pub retention_days: i64,
    pub stale_ack_hours: i64,
    /// 1 = articles read in the UI or a reader app are left out of digests.
    pub skip_read: i64,
    /// 1 = articles covered by an acknowledged digest are marked read.
    pub read_on_ack: i64,
    /// 1 = the last digest is worked into the next one if it is still unread.
    pub merge_unread: i64,
    /// 1 = fetch the full article page when a feed only ships a teaser.
    pub full_text: i64,
    /// 1 = take a preview image from the article page when the feed has none.
    pub page_images: i64,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    pub database_url: String,
    /// Public base URL without trailing slash, e.g. `https://oxwire.example.com`.
    pub public_url: Url,
    pub defaults: SettingDefaults,
    pub feed_timeout: Duration,
    pub fetch_concurrency: usize,
    pub user_agent: String,
    /// Allow full-text fetches from private/loopback addresses (default: no,
    /// article links come from third parties).
    pub full_text_allow_private: bool,
    /// Optional static bearer token accepted on `/mcp` in addition to OAuth.
    pub mcp_static_token: Option<String>,
    /// Secret path token for the Atom feed of archived digests.
    pub digest_feed_token: Option<String>,
    /// Allowed OAuth redirect URIs (exact match).
    pub oauth_redirect_uris: Vec<String>,
    /// Additionally allow loopback redirect URIs (e.g. Claude Code).
    pub oauth_allow_loopback: bool,
    pub access_token_ttl: Duration,
    pub refresh_token_ttl: Duration,
    pub log_json: bool,
    /// Time zone for displaying timestamps in the UI.
    pub timezone: chrono_tz::Tz,
    /// Who protects the web UI.
    pub ui_auth: UiAuth,
    /// Key for the Claude API. Set: oxwire can write digests itself on a
    /// schedule (see [`crate::llm`]).
    pub anthropic_api_key: Option<Secret>,
    /// Base URL of the Claude API, without trailing slash. Only changed for
    /// tests or an API gateway.
    pub anthropic_base_url: String,
    /// Key for an OpenAI-compatible API (not needed for local servers).
    pub openai_api_key: Option<Secret>,
    /// Base URL of an OpenAI-compatible API including `/v1`, e.g.
    /// `http://ollama:11434/v1`. Unset: OpenAI itself, if a key is set.
    pub openai_base_url: Option<String>,
}

/// A credential that never shows up in `Debug` output or logs.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// How the web UI is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAuth {
    /// Built-in login with password and session cookie (default).
    Password,
    /// A reverse proxy in front of oxwire handles authentication.
    Proxy,
}

fn var(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn parse_var<T: std::str::FromStr>(name: &str, default: T) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    match var(name) {
        None => Ok(default),
        Some(v) => v
            .parse::<T>()
            .map_err(|e| anyhow::anyhow!("invalid value for {name}: {e}")),
    }
}

fn parse_bool(name: &str, default: bool) -> Result<bool> {
    match var(name).as_deref().map(str::to_ascii_lowercase).as_deref() {
        None => Ok(default),
        Some("1" | "true" | "yes" | "on") => Ok(true),
        Some("0" | "false" | "no" | "off") => Ok(false),
        Some(other) => bail!("invalid boolean for {name}: {other}"),
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let bind: SocketAddr = parse_var("OXWIRE_BIND", "0.0.0.0:8080".parse().unwrap())?;
        let data_dir = PathBuf::from(var("OXWIRE_DATA_DIR").unwrap_or_else(|| "/data".into()));
        let database_url = var("OXWIRE_DATABASE_URL")
            .unwrap_or_else(|| format!("sqlite://{}", data_dir.join("oxwire.db").display()));

        let public_raw =
            var("OXWIRE_PUBLIC_URL").unwrap_or_else(|| format!("http://localhost:{}", bind.port()));
        let public_url = Url::parse(public_raw.trim_end_matches('/'))
            .with_context(|| format!("OXWIRE_PUBLIC_URL is not a valid URL: {public_raw}"))?;
        if public_url.path() != "/" {
            bail!("OXWIRE_PUBLIC_URL must not contain a path (got {public_url})");
        }

        let defaults = SettingDefaults {
            poll_interval_min: parse_var("OXWIRE_POLL_INTERVAL_MIN", 30)?,
            batch_limit: parse_var("OXWIRE_BATCH_LIMIT", 150)?,
            min_articles: parse_var("OXWIRE_MIN_ARTICLES", 10)?,
            auto_ack_days: parse_var("OXWIRE_AUTO_ACK_DAYS", 3)?,
            teaser_chars: parse_var("OXWIRE_TEASER_CHARS", 500)?,
            article_chars: parse_var("OXWIRE_ARTICLE_CHARS", 4000)?,
            retention_days: parse_var("OXWIRE_RETENTION_DAYS", 90)?,
            stale_ack_hours: parse_var("OXWIRE_STALE_ACK_HOURS", 10)?,
            skip_read: i64::from(parse_var("OXWIRE_DIGEST_SKIP_READ", true)?),
            read_on_ack: i64::from(parse_var("OXWIRE_DIGEST_MARKS_READ", true)?),
            merge_unread: i64::from(parse_var("OXWIRE_DIGEST_MERGE_UNREAD", false)?),
            full_text: i64::from(parse_var("OXWIRE_FULL_TEXT", false)?),
            page_images: i64::from(parse_var("OXWIRE_PAGE_IMAGES", true)?),
        };
        let full_text_allow_private = parse_var("OXWIRE_FULL_TEXT_ALLOW_PRIVATE", false)?;

        let mcp_static_token = var("OXWIRE_MCP_TOKEN");
        if let Some(t) = &mcp_static_token
            && t.len() < 32
        {
            bail!("OXWIRE_MCP_TOKEN must be at least 32 characters long");
        }
        let digest_feed_token = var("OXWIRE_DIGEST_FEED_TOKEN");
        if let Some(t) = &digest_feed_token
            && t.len() < 16
        {
            bail!("OXWIRE_DIGEST_FEED_TOKEN must be at least 16 characters long");
        }

        let oauth_redirect_uris = var("OXWIRE_OAUTH_REDIRECT_URIS")
            .unwrap_or_else(|| {
                "https://claude.ai/api/mcp/auth_callback,https://claude.com/api/mcp/auth_callback"
                    .into()
            })
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        Ok(Self {
            bind,
            data_dir,
            database_url,
            public_url,
            defaults,
            feed_timeout: Duration::from_secs(parse_var("OXWIRE_FEED_TIMEOUT_SECS", 20)?),
            fetch_concurrency: parse_var("OXWIRE_FETCH_CONCURRENCY", 4usize)?.max(1),
            user_agent: var("OXWIRE_USER_AGENT").unwrap_or_else(|| {
                format!(
                    "oxwire/{} (+self-hosted feed aggregator)",
                    env!("CARGO_PKG_VERSION")
                )
            }),
            full_text_allow_private,
            mcp_static_token,
            digest_feed_token,
            oauth_redirect_uris,
            oauth_allow_loopback: parse_bool("OXWIRE_OAUTH_ALLOW_LOOPBACK", false)?,
            access_token_ttl: Duration::from_secs(parse_var("OXWIRE_ACCESS_TOKEN_TTL_SECS", 3600)?),
            refresh_token_ttl: Duration::from_secs(
                parse_var::<u64>("OXWIRE_REFRESH_TOKEN_TTL_DAYS", 180)? * 86_400,
            ),
            log_json: var("OXWIRE_LOG_FORMAT").as_deref() != Some("pretty"),
            timezone: match var("OXWIRE_TIMEZONE").or_else(|| var("TZ")) {
                None => chrono_tz::Europe::Berlin,
                Some(tz) => tz
                    .parse()
                    .map_err(|_| anyhow::anyhow!("unknown time zone in OXWIRE_TIMEZONE: {tz}"))?,
            },
            ui_auth: match var("OXWIRE_UI_AUTH")
                .map(|v| v.to_ascii_lowercase())
                .as_deref()
            {
                None | Some("password") => UiAuth::Password,
                Some("proxy") => UiAuth::Proxy,
                Some(other) => bail!("OXWIRE_UI_AUTH must be 'password' or 'proxy' (got {other})"),
            },
            anthropic_api_key: var("OXWIRE_ANTHROPIC_API_KEY").map(Secret),
            anthropic_base_url: var("OXWIRE_ANTHROPIC_BASE_URL")
                .unwrap_or_else(|| "https://api.anthropic.com".into())
                .trim_end_matches('/')
                .to_string(),
            openai_api_key: var("OXWIRE_OPENAI_API_KEY").map(Secret),
            openai_base_url: var("OXWIRE_OPENAI_BASE_URL")
                .map(|u| u.trim_end_matches('/').to_string()),
        })
    }

    /// Config suitable for tests: in-memory-ish DB path supplied by caller.
    pub fn for_tests(database_url: String) -> Self {
        Self {
            bind: "127.0.0.1:0".parse().unwrap(),
            data_dir: PathBuf::from("."),
            database_url,
            public_url: Url::parse("http://localhost:8080").unwrap(),
            defaults: SettingDefaults {
                poll_interval_min: 30,
                batch_limit: 150,
                min_articles: 0,
                auto_ack_days: 3,
                teaser_chars: 500,
                article_chars: 4000,
                retention_days: 90,
                stale_ack_hours: 10,
                skip_read: 1,
                read_on_ack: 1,
                merge_unread: 0,
                full_text: 0,
                page_images: 0,
            },
            feed_timeout: Duration::from_secs(5),
            fetch_concurrency: 2,
            user_agent: "oxwire-test".into(),
            full_text_allow_private: true,
            mcp_static_token: None,
            digest_feed_token: None,
            oauth_redirect_uris: vec!["https://claude.ai/api/mcp/auth_callback".into()],
            oauth_allow_loopback: false,
            access_token_ttl: Duration::from_secs(3600),
            refresh_token_ttl: Duration::from_secs(180 * 86_400),
            log_json: false,
            timezone: chrono_tz::Europe::Berlin,
            // Most tests exercise pages, not the login; tests/login.rs switches it on.
            ui_auth: UiAuth::Proxy,
            anthropic_api_key: None,
            anthropic_base_url: "http://127.0.0.1:9".into(),
            openai_api_key: None,
            openai_base_url: None,
        }
    }

    /// Session cookies get the `Secure` flag when served over https.
    pub fn secure_cookies(&self) -> bool {
        self.public_url.scheme() == "https"
    }

    /// Base URL as string without trailing slash.
    pub fn base(&self) -> String {
        self.public_url.as_str().trim_end_matches('/').to_string()
    }

    /// The canonical MCP resource URL (`<public>/mcp`).
    pub fn mcp_resource(&self) -> String {
        format!("{}/mcp", self.base())
    }

    /// Host values accepted by the MCP transport's DNS-rebinding protection.
    pub fn mcp_allowed_hosts(&self) -> Vec<String> {
        let mut hosts = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ];
        if let Some(h) = self.public_url.host_str() {
            hosts.push(h.to_string());
            if let Some(p) = self.public_url.port() {
                hosts.push(format!("{h}:{p}"));
            }
        }
        hosts
    }
}
