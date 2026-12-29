//! What the assistant needs besides the articles to write a digest: the
//! topic list, the user's preferences, the stories of the last digests and
//! the writing rules. Shared by the MCP tools and the API runner, so both
//! paths produce the same kind of digest.

use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;

use super::DigestService;
use crate::{
    db::{self, topics::FALLBACK_DESCRIPTION},
    util::ts_rfc3339,
};

/// Digests from this many days are handed back as `recent_digests` …
const RECENT_DIGEST_DAYS: i64 = 3;
/// … at most this many.
const RECENT_DIGESTS: i64 = 3;
/// Story feedback from this many days is handed back …
const FEEDBACK_DAYS: i64 = 60;
/// … at most this many of each rating.
const FEEDBACK_PER_RATING: i64 = 20;

/// How a digest is written. Used in the MCP instructions and in the system
/// prompt of the API runner.
pub const DIGEST_RULES: &str = "\
- Follow the user's preferences when choosing, weighting and wording stories.
- Assign every article to exactly one topic based on its content. The feed's default_topic is \
only a hint – one feed can deliver articles for many topics. Articles that fit no topic go to the \
fallback topic (the last entry of the topic list).
- Merge reports about the same story from different feeds into one story and list all their \
article ids, most relevant first.
- recent_digests lists the stories of the last digests: do not repeat them; if a story has real \
news, report only what is new and make clear that it is a follow-up.
- unread_digest, if present, is the last digest, which the user has not read; the new digest \
replaces it. If new articles belong to one of its stories, write one complete, updated story \
(not only what is new, and not as a follow-up) and give the ids of the old stories in \
from_previous. oxwire takes over all its other stories unchanged: do not write them again. \
Title and intro cover the whole new digest, including those stories.
- feedback lists earlier stories the user rated \"more\" (wants more like this) or \"less\" \
(wants less like this). Give similar stories more or less room and weight accordingly, but do \
not drop important news because of it.
- The digest is structured: an optional title (the two or three biggest stories) and intro, then \
sections – one per topic, with the exact topic names – each with stories (your own short \
headline, plain text, article_ids). Do not add links or Markdown headings – oxwire adds \
pictures, sources and layout.
- A story's text is a TL;DR of its articles: usually two or three short sentences, one if that \
says it all, at most four for a big or complex story, in one paragraph. Start with the core of \
the news, then only the figures, dates, prices, versions or names that matter most, and the \
consequence. Name the answer itself, never just announce that the article has it. Leave out \
background, side aspects and quotes: whoever wants more opens the article. Do not repeat the \
headline.
- An article's text field, if present, holds the article itself (long ones are cut); base the \
story on it. If there is only a teaser, keep to what it says and never fill gaps from your own \
knowledge.";

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct TopicInfo {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RecentDigest {
    /// When the digest was published (RFC 3339).
    pub created_at: String,
    pub title: String,
    pub sections: Vec<RecentSection>,
}

/// A story the user rated.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FeedbackItem {
    /// "more" (wants more like this) or "less" (wants less like this).
    pub rating: &'static str,
    pub topic: String,
    pub headline: String,
    /// When the user rated it (RFC 3339).
    pub rated_at: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RecentSection {
    pub topic: String,
    pub headlines: Vec<String>,
}

impl DigestService {
    /// The user's topics, followed by the fallback topic.
    pub async fn topic_list(&self) -> Result<Vec<TopicInfo>> {
        let mut topics: Vec<TopicInfo> = db::topics::list(self.db())
            .await?
            .into_iter()
            .map(|t| TopicInfo {
                name: t.name,
                description: t.description,
            })
            .collect();
        topics.push(TopicInfo {
            name: db::topics::fallback_name(self.db()).await?,
            description: FALLBACK_DESCRIPTION.into(),
        });
        Ok(topics)
    }

    /// The user's wishes for the digest, if any.
    pub async fn preferences(&self) -> Result<Option<String>> {
        let p = db::settings::get_text(self.db(), db::settings::DIGEST_PREFERENCES).await?;
        Ok((!p.is_empty()).then_some(p))
    }

    /// Headlines of the last digests, newest first, so they are not repeated;
    /// without `except`, the digest that is being merged into the new one.
    pub async fn recent_digests(&self, except: Option<i64>) -> Result<Vec<RecentDigest>> {
        let since = db::now() - RECENT_DIGEST_DAYS * 86_400;
        Ok(db::digests::recent(self.db(), since, RECENT_DIGESTS)
            .await?
            .into_iter()
            .filter(|d| Some(d.id) != except)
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

    /// The user's latest story ratings, newest first.
    pub async fn feedback(&self) -> Result<Vec<FeedbackItem>> {
        let since = db::now() - FEEDBACK_DAYS * 86_400;
        Ok(db::feedback::recent(self.db(), since, FEEDBACK_PER_RATING)
            .await?
            .into_iter()
            .map(|f| FeedbackItem {
                rating: if f.vote > 0 { "more" } else { "less" },
                topic: f.topic,
                headline: f.headline,
                rated_at: ts_rfc3339(f.created_at),
            })
            .collect())
    }
}
