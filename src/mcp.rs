//! MCP server (Streamable HTTP) exposing the digest workflow as tools.

use std::sync::Arc;

use rmcp::{
    Json, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    config::Config,
    db::{self, topics::FALLBACK_DESCRIPTION},
    digest::{
        AckOutcome, DigestService, MAX_BATCH, PendingBatch,
        doc::{DigestInput, InvalidDigest},
    },
    util::ts_rfc3339,
};

pub const INSTRUCTIONS: &str = "\
oxwire collects new articles from the user's RSS/Atom feeds. You turn them into a news digest; \
oxwire lays it out with the articles' pictures and sources and publishes it (web UI, Atom feed \
and the feed \"oxwire Digest\" in the user's reader app).

Digest workflow (follow these steps in order):
1. get_topics – the user's fixed topic list with descriptions, and the user's preferences \
for the digest. Follow those preferences when choosing, weighting and wording stories.
2. get_pending_articles – returns a batch of open articles (oldest first) and a batch_id. \
This call does not change anything; calling it again returns the same articles.
3. Assign every article to exactly one topic based on its content. The feed's default_topic \
is only a hint – one feed can deliver articles for many topics. Articles that fit no topic go \
to the fallback topic (the last entry of get_topics). Merge reports about the same story from different feeds into one story and \
list all their article ids. recent_digests (in the get_pending_articles response) lists the \
stories of the last digests: do not repeat them; if a story has real news, report only what \
is new and make clear that it is a follow-up.
4. ack_batch(batch_id, digest) – digest is structured: sections (one per topic) with stories \
(headline, two to four sentences of text, article_ids). Do not add links or Markdown \
headings – oxwire adds pictures, sources and layout. This stores and publishes the digest and \
marks exactly the articles of that batch as done; articles that arrived meanwhile stay open \
for the next run. If the digest is rejected, nothing was acknowledged: fix it and call again. \
Repeating ack_batch is harmless.
5. Tell the user in one short line that the digest is ready and give the digest_url from the \
ack_batch response. Do not repeat the digest in the chat.

If remaining_after_batch > 0 you may repeat steps 2–4.
search_articles is for ad-hoc questions between digests and never changes any status.";

/// Digests from this many days are handed back as `recent_digests` …
const RECENT_DIGEST_DAYS: i64 = 3;
/// … at most this many.
const RECENT_DIGESTS: i64 = 3;

#[derive(Clone)]
pub struct OxwireMcp {
    digest: DigestService,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TopicInfo {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TopicsResponse {
    /// Fixed topic list. Assign each article to exactly one of these names.
    pub topics: Vec<TopicInfo>,
    /// The user's wishes for the digest (what to emphasise, shorten or leave
    /// out, tone). Follow them. Absent if the user set none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferences: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecentDigest {
    /// When the digest was published (RFC 3339).
    pub created_at: String,
    pub title: String,
    pub sections: Vec<RecentSection>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecentSection {
    pub topic: String,
    pub headlines: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetPendingParams {
    /// Maximum number of articles in the batch (default: configured batch limit, max 500).
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PendingResponse {
    #[serde(flatten)]
    pub batch: PendingBatch,
    /// The topic list again, so the digest can be written even if get_topics was skipped.
    pub topics: Vec<TopicInfo>,
    /// The user's wishes for the digest. Follow them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferences: Option<String>,
    /// Stories of the digests from the last three days, newest first. Do not
    /// repeat them; report only real news on them, marked as a follow-up.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_digests: Vec<RecentDigest>,
    /// What to do next.
    pub next_step: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AckParams {
    /// The batch_id returned by get_pending_articles.
    pub batch_id: String,
    /// The digest for this batch. oxwire renders and publishes it. Leave it out
    /// only if the batch contains nothing worth reporting.
    #[serde(default)]
    pub digest: Option<DigestInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchParams {
    /// Search words (full-text, prefix match, all words must occur).
    pub query: String,
    /// Only articles from the last N days (default 14, max 365).
    #[serde(default)]
    pub days: Option<i64>,
    /// Maximum number of results (default 20, max 100).
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchResult {
    pub id: i64,
    pub feed: String,
    pub title: String,
    /// Matching excerpt.
    pub snippet: String,
    pub url: Option<String>,
    pub published_at: Option<String>,
    /// `open` (not yet in a digest) or `acked`.
    pub status: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SearchResponse {
    pub query: String,
    pub days: i64,
    pub results: Vec<SearchResult>,
}

fn internal(e: anyhow::Error) -> String {
    tracing::error!(error = ?e, "mcp tool failed");
    format!("Internal error in oxwire: {e}")
}

#[tool_router(router = tool_router)]
impl OxwireMcp {
    pub fn new(digest: DigestService) -> Self {
        Self {
            digest,
            tool_router: Self::tool_router(),
        }
    }

    async fn topic_list(&self) -> anyhow::Result<Vec<TopicInfo>> {
        let mut topics: Vec<TopicInfo> = db::topics::list(self.digest.db())
            .await?
            .into_iter()
            .map(|t| TopicInfo {
                name: t.name,
                description: t.description,
            })
            .collect();
        topics.push(TopicInfo {
            name: db::topics::fallback_name(self.digest.db()).await?,
            description: FALLBACK_DESCRIPTION.into(),
        });
        Ok(topics)
    }

    async fn preferences(&self) -> anyhow::Result<Option<String>> {
        let p = db::settings::get_text(self.digest.db(), db::settings::DIGEST_PREFERENCES).await?;
        Ok((!p.is_empty()).then_some(p))
    }

    async fn recent_digests(&self) -> anyhow::Result<Vec<RecentDigest>> {
        let since = db::now() - RECENT_DIGEST_DAYS * 86_400;
        Ok(db::digests::recent(self.digest.db(), since, RECENT_DIGESTS)
            .await?
            .into_iter()
            .filter_map(|d| {
                let doc = d.doc()?;
                Some(RecentDigest {
                    created_at: ts_rfc3339(d.created_at),
                    title: doc.title,
                    sections: doc
                        .sections
                        .into_iter()
                        .map(|s| RecentSection {
                            topic: s.topic,
                            headlines: s.items.into_iter().map(|i| i.headline).collect(),
                        })
                        .collect(),
                })
            })
            .collect())
    }

    #[tool(
        name = "get_topics",
        description = "Step 1 of a digest run. Returns the user's fixed list of topics (name + \
        description) and the user's preferences for the digest. Every article must later be \
        assigned to exactly one of these topics based on its content; anything that does not fit \
        goes to the fallback topic (the last entry). Follow the preferences when choosing and weighting stories. \
        Read-only."
    )]
    pub async fn get_topics(&self) -> Result<Json<TopicsResponse>, String> {
        Ok(Json(TopicsResponse {
            topics: self.topic_list().await.map_err(internal)?,
            preferences: self.preferences().await.map_err(internal)?,
        }))
    }

    #[tool(
        name = "get_pending_articles",
        description = "Step 2 of a digest run. Returns a batch of open (not yet digested) \
        articles, oldest first, together with a batch_id and the total number of open articles. \
        Does NOT change any article status: calling it again without ack returns the same \
        articles. Each article has id, feed name, the feed's default_topic (only a hint – assign \
        per article!), title, cleaned teaser, url and publication date. Also returns the user's preferences and \
        recent_digests (stories of the last digests – do not repeat them). After the digest has been \
        written, you MUST call ack_batch with this batch_id, otherwise the same articles show \
        up again next run. If batch_id is null there is nothing to do and no ack is needed."
    )]
    pub async fn get_pending_articles(
        &self,
        Parameters(p): Parameters<GetPendingParams>,
    ) -> Result<Json<PendingResponse>, String> {
        let limit = p.limit.map(|l| l.clamp(1, MAX_BATCH));
        let batch = self.digest.create_batch(limit).await.map_err(internal)?;
        let topics = self.topic_list().await.map_err(internal)?;
        let next_step = match &batch.batch_id {
            None => "Nothing pending. No digest and no ack_batch needed.".to_string(),
            Some(id) => format!(
                "Assign each article to one topic, merge duplicates across feeds, then call \
                 ack_batch(batch_id=\"{id}\", digest={{sections: [...]}}) and post only a \
                 short note with the returned digest_url.{}",
                if batch.remaining_after_batch > 0 {
                    format!(
                        " {} more open articles did not fit into this batch.",
                        batch.remaining_after_batch
                    )
                } else {
                    String::new()
                }
            ),
        };
        let recent_digests = if batch.batch_id.is_some() {
            self.recent_digests().await.map_err(internal)?
        } else {
            Vec::new()
        };
        Ok(Json(PendingResponse {
            batch,
            topics,
            preferences: self.preferences().await.map_err(internal)?,
            recent_digests,
            next_step,
        }))
    }

    #[tool(
        name = "ack_batch",
        description = "Final step of a digest run. Pass the structured digest: optional title \
        (the two or three biggest stories) and intro, then sections – one per topic from \
        get_topics – each with stories {headline, text: two to four plain sentences, article_ids: \
        the ids of the articles the story is based on, most relevant first}. oxwire adds the \
        pictures, source links and layout, archives the digest and publishes it in the web UI, \
        the Atom feed and the reader feed \"oxwire Digest\". The response contains digest_url – \
        give the user only a short note with this link. Also marks exactly the articles of the \
        batch as done; articles that arrived after get_pending_articles stay open for the next \
        run. An unusable digest is rejected without acknowledging anything. Idempotent: \
        acknowledging the same batch again changes nothing and returns status \
        \"already_acknowledged\"; an unknown or expired batch returns status \"unknown_batch\" \
        (its articles stay open)."
    )]
    pub async fn ack_batch(
        &self,
        Parameters(p): Parameters<AckParams>,
    ) -> Result<Json<AckOutcome>, String> {
        self.digest
            .ack_batch(&p.batch_id, p.digest.as_ref(), "mcp")
            .await
            .map(Json)
            .map_err(|e| match e.downcast_ref::<InvalidDigest>() {
                Some(invalid) => invalid.0.clone(),
                None => internal(e),
            })
    }

    #[tool(
        name = "search_articles",
        description = "For ad-hoc questions between digest runs. Full-text search over titles \
        and teasers of all collected articles (open and already digested) from the last N days. \
        Read-only; does not affect batches or article status."
    )]
    pub async fn search_articles(
        &self,
        Parameters(p): Parameters<SearchParams>,
    ) -> Result<Json<SearchResponse>, String> {
        let days = p.days.unwrap_or(14).clamp(1, 365);
        let limit = p.limit.unwrap_or(20).clamp(1, 100);
        let since = db::now() - days * 86_400;
        let hits = db::articles::search(self.digest.db(), &p.query, since, limit)
            .await
            .map_err(internal)?;
        Ok(Json(SearchResponse {
            query: p.query,
            days,
            results: hits
                .into_iter()
                .map(|h| SearchResult {
                    id: h.id,
                    feed: h.feed_name,
                    title: h.title,
                    snippet: h.snippet,
                    url: h.url,
                    published_at: h.published_at.map(ts_rfc3339),
                    status: h.status,
                })
                .collect(),
        }))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for OxwireMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("oxwire", env!("CARGO_PKG_VERSION"))
                    .with_title("oxwire feed digest"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}

/// Build the Streamable HTTP tower service for `/mcp`.
pub fn service(
    digest: DigestService,
    cfg: &Arc<Config>,
    shutdown: CancellationToken,
) -> StreamableHttpService<OxwireMcp, LocalSessionManager> {
    let config = StreamableHttpServerConfig::default()
        // Stateless: no server-side sessions, survives container restarts.
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_hosts(cfg.mcp_allowed_hosts())
        .with_cancellation_token(shutdown);
    StreamableHttpService::new(
        move || Ok(OxwireMcp::new(digest.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    )
}
