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
    db,
    digest::{
        AckOutcome, DigestService, MAX_BATCH, PendingBatch,
        context::{DIGEST_RULES, FeedbackItem, RecentDigest, TopicInfo},
        doc::{DigestInput, InvalidDigest},
    },
    util::ts_rfc3339,
};

/// Server instructions shown to the assistant when it connects.
pub fn instructions() -> String {
    format!(
        "\
oxwire collects new articles from the user's RSS/Atom feeds. You turn them into a news digest; \
oxwire lays it out with the articles' pictures and sources and publishes it (web UI, Atom feed \
and the feed \"oxwire Digest\" in the user's reader app).

Digest workflow (follow these steps in order):
1. get_topics – the user's fixed topic list with descriptions, and the user's preferences \
for the digest.
2. get_pending_articles – returns a batch of open articles (oldest first) and a batch_id. \
This call does not change anything; calling it again returns the same articles. If batch_id is \
null, stop here: nothing is open, or too few articles for the user's minimum.
3. Write the digest:
{DIGEST_RULES}
4. ack_batch(batch_id, digest) – this stores and publishes the digest and marks exactly the \
articles of that batch as done; articles that arrived meanwhile stay open for the next run. If \
the digest is rejected, nothing was acknowledged: fix it and call again. Repeating ack_batch is \
harmless.
5. Tell the user in one short line that the digest is ready and give the digest_url from the \
ack_batch response. Do not repeat the digest in the chat.

If remaining_after_batch > 0 you may repeat steps 2–4.
search_articles is for ad-hoc questions between digests and never changes any status."
    )
}

#[derive(Clone)]
pub struct OxwireMcp {
    digest: DigestService,
    tool_router: ToolRouter<Self>,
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

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetPendingParams {
    /// Maximum number of articles in the batch (default: configured batch limit, max 500).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Return a batch even if fewer articles are open than the user's minimum
    /// for a digest. Only if the user explicitly asks for a digest anyway,
    /// never in a scheduled run.
    #[serde(default)]
    pub ignore_minimum: bool,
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
    /// Earlier stories the user rated "more" or "less", newest first. Give
    /// similar stories more or less weight; do not drop important news.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub feedback: Vec<FeedbackItem>,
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
            topics: self.digest.topic_list().await.map_err(internal)?,
            preferences: self.digest.preferences().await.map_err(internal)?,
        }))
    }

    #[tool(
        name = "get_pending_articles",
        description = "Step 2 of a digest run. Returns a batch of open (not yet digested) \
        articles, oldest first, together with a batch_id and the total number of open articles. \
        Does NOT change any article status: calling it again without ack returns the same \
        articles. Each article has id, feed name, the feed's default_topic (only a hint – assign \
        per article!), title, cleaned teaser, url and publication date, and the article text where oxwire has it. Also returns the user's preferences and \
        recent_digests (stories of the last digests – do not repeat them), unread_digest (the last digest if the user \
        has not read it – the new digest replaces it) and feedback (stories the \
        user rated \"more\" or \"less\" – weigh similar stories accordingly). After the digest has been \
        written, you MUST call ack_batch with this batch_id, otherwise the same articles show \
        up again next run. If batch_id is null there is nothing to do and no ack is needed: nothing is open, or fewer articles than the user's minimum for a digest."
    )]
    pub async fn get_pending_articles(
        &self,
        Parameters(p): Parameters<GetPendingParams>,
    ) -> Result<Json<PendingResponse>, String> {
        let limit = p.limit.map(|l| l.clamp(1, MAX_BATCH));
        let batch = if p.ignore_minimum {
            self.digest.create_batch(limit).await
        } else {
            self.digest.create_batch_if_enough(limit).await
        }
        .map_err(internal)?;
        let topics = self.digest.topic_list().await.map_err(internal)?;
        let next_step = match (&batch.batch_id, batch.minimum) {
            (None, Some(min)) => format!(
                "Only {} open; the user wants a digest from {min} articles on. Write no digest \
                 and do not call ack_batch. The articles stay open for a later run.",
                batch.total_pending
            ),
            (None, None) => "Nothing pending. No digest and no ack_batch needed.".to_string(),
            (Some(id), _) => format!(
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
        let (recent_digests, feedback) = if batch.batch_id.is_some() {
            (
                self.digest
                    .recent_digests(batch.unread_digest.as_ref().map(|d| d.id))
                    .await
                    .map_err(internal)?,
                self.digest.feedback().await.map_err(internal)?,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        Ok(Json(PendingResponse {
            batch,
            topics,
            preferences: self.digest.preferences().await.map_err(internal)?,
            recent_digests,
            feedback,
            next_step,
        }))
    }

    #[tool(
        name = "ack_batch",
        description = "Final step of a digest run. Pass the structured digest: optional title \
        (the two or three biggest stories) and intro, then sections – one per topic from \
        get_topics – each with stories {headline, text: a TL;DR of the articles, usually \
        two or three short sentences, at most four, article_ids: the ids of the articles the \
        story is based on, most relevant first, from_previous: the ids of the unread_digest stories \
        it updates, if any}. Stories of unread_digest that no story refers to are taken over \
        unchanged by oxwire. oxwire adds the \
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
            .with_instructions(instructions())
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
