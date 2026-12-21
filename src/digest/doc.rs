//! Structured digests.
//!
//! The assistant supplies the content – topics, stories (headline, a few
//! sentences) and the ids of the articles each story is based on. oxwire
//! resolves those ids into sources and pictures and does the layout, so a
//! digest looks the same in the web UI, the Atom feed and reader apps.
//!
//! The resolved result ([`DigestDoc`]) is stored as a snapshot: it still
//! renders after the source articles were pruned.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use askama::Template;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    db::{Db, topics::Topic},
    text::{collapse_ws, truncate},
};

pub const MAX_SECTIONS: usize = 30;
pub const MAX_ITEMS: usize = 200;
pub const MAX_IDS_PER_ITEM: usize = 20;
const MAX_TITLE: usize = 200;
const MAX_INTRO: usize = 1000;
const MAX_HEADLINE: usize = 200;
const MAX_TEXT: usize = 5000;

// ---------------------------------------------------------------------------
// Input (MCP tool)

/// A digest as written by the assistant. oxwire adds pictures, sources and layout.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct DigestInput {
    /// Short headline for the whole digest naming the two or three biggest stories.
    #[serde(default)]
    pub title: Option<String>,
    /// Optional overview of one to three sentences, shown above all topics.
    #[serde(default)]
    pub intro: Option<String>,
    /// One entry per topic, using the names from get_topics (the last one,
    /// the fallback topic, for everything else).
    /// oxwire orders them like the user's topic list.
    pub sections: Vec<SectionInput>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct SectionInput {
    /// Topic name from get_topics.
    pub topic: String,
    /// The stories of this topic, most important first.
    pub items: Vec<ItemInput>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct ItemInput {
    /// Your own short headline for the story.
    pub headline: String,
    /// The essential information of the articles, as long as that takes. Plain
    /// text; **bold** and blank lines between paragraphs are allowed. No links –
    /// sources are added by oxwire.
    #[serde(default)]
    pub text: String,
    /// Ids of the articles (from get_pending_articles) this story is based on,
    /// most relevant first. The first one with a picture supplies the image;
    /// all of them are listed as sources.
    #[serde(default)]
    pub article_ids: Vec<i64>,
    /// Ids of the stories of unread_digest that this story updates and
    /// replaces. Their sources are added to this story.
    #[serde(default)]
    pub from_previous: Vec<i64>,
}

/// The input cannot be used; nothing was changed. The text tells the
/// assistant what to fix.
#[derive(Debug)]
pub struct InvalidDigest(pub String);

impl std::fmt::Display for InvalidDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidDigest {}

// ---------------------------------------------------------------------------
// Stored snapshot

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DigestDoc {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub intro: String,
    #[serde(default)]
    pub sections: Vec<DocSection>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocSection {
    pub topic: String,
    pub items: Vec<DocItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocItem {
    pub headline: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub sources: Vec<DocSource>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocSource {
    pub article_id: i64,
    pub title: String,
    pub feed: String,
    pub url: Option<String>,
}

impl DigestDoc {
    pub fn parse(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    pub fn item_count(&self) -> usize {
        self.sections.iter().map(|s| s.items.len()).sum()
    }

    pub fn first_image(&self) -> Option<&str> {
        self.sections
            .iter()
            .flat_map(|s| &s.items)
            .find_map(|i| i.image.as_deref())
    }

    /// Short plain-text teaser: the intro, otherwise the headlines.
    pub fn preview(&self, max: usize) -> String {
        if !self.intro.is_empty() {
            return truncate(&collapse_ws(&self.intro), max);
        }
        let heads: Vec<&str> = self
            .sections
            .iter()
            .flat_map(|s| &s.items)
            .map(|i| i.headline.as_str())
            .collect();
        truncate(&heads.join(" · "), max)
    }

    /// Markdown rendition, kept in `digests.content` (export, old views).
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        if !self.title.is_empty() {
            out.push_str(&format!("# {}\n\n", self.title));
        }
        if !self.intro.is_empty() {
            out.push_str(&format!("{}\n\n", self.intro));
        }
        for s in &self.sections {
            out.push_str(&format!("## {}\n\n", s.topic));
            for i in &s.items {
                out.push_str(&format!("### {}\n\n", i.headline));
                if !i.text.is_empty() {
                    out.push_str(&format!("{}\n\n", i.text));
                }
                let links: Vec<String> = i
                    .sources
                    .iter()
                    .map(|src| match &src.url {
                        Some(u) => format!("[{}]({u})", src.feed.replace(['[', ']'], "")),
                        None => src.feed.clone(),
                    })
                    .collect();
                if !links.is_empty() {
                    out.push_str(&format!("{}\n\n", links.join(" · ")));
                }
            }
        }
        out.trim_end().to_string()
    }
}

// ---------------------------------------------------------------------------
// Building the snapshot

/// The unread digest that goes into the new one.
#[derive(Debug, Clone)]
pub struct Previous {
    pub stories: Vec<PreviousStory>,
}

#[derive(Debug, Clone)]
pub struct PreviousStory {
    /// Position in the old digest, counted from 1.
    pub id: i64,
    pub topic: String,
    pub item: DocItem,
    /// Taken over unchanged if no new story refers to it.
    pub keep: bool,
}

/// Result of [`build`].
#[derive(Debug, Clone)]
pub struct Built {
    pub doc: DigestDoc,
    /// Things that were fixed or dropped, for the assistant.
    pub warnings: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct SourceRow {
    id: i64,
    title: String,
    url: Option<String>,
    image_url: Option<String>,
    feed_name: String,
}

fn clean_line(s: &str, max: usize) -> String {
    truncate(&collapse_ws(s), max)
}

fn clean_text(s: &str, max: usize) -> String {
    let paragraphs: Vec<String> = s
        .replace("\r\n", "\n")
        .split("\n\n")
        .map(collapse_ws)
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    truncate(&paragraphs.join("\n\n"), max)
}

fn is_http(u: &str) -> bool {
    let l = u.trim_start().to_ascii_lowercase();
    l.starts_with("https://") || l.starts_with("http://")
}

/// Check the input, resolve article ids and order the sections like the
/// user's topic list (the fallback topic last). Fails with [`InvalidDigest`] if
/// nothing usable is left. Stories of `previous` that the input does not
/// refer to are added after the new stories of their topic.
pub async fn build(
    db: &Db,
    input: &DigestInput,
    topics: &[Topic],
    fallback: &str,
    previous: Option<&Previous>,
) -> Result<Built> {
    let mut warnings = Vec::new();

    // Resolve all referenced articles in one query (not the digest feed itself).
    let mut ids: Vec<i64> = input
        .sections
        .iter()
        .flat_map(|s| &s.items)
        .flat_map(|i| i.article_ids.iter().copied())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let rows: Vec<SourceRow> = if ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT a.id, a.title, a.url, a.image_url,
                    coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name
             FROM articles a JOIN feeds f ON f.id = a.feed_id
             WHERE f.kind = 'rss' AND a.id IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::to_string(&ids)?)
        .fetch_all(db)
        .await?
    };
    let known: HashMap<i64, SourceRow> = rows.into_iter().map(|r| (r.id, r)).collect();
    let unknown: Vec<String> = ids
        .iter()
        .filter(|id| !known.contains_key(id))
        .map(|id| id.to_string())
        .collect();
    if !unknown.is_empty() {
        warnings.push(format!(
            "Unknown article ids ignored: {}",
            unknown.join(", ")
        ));
    }

    // Section order: user's topics, then unknown topic names in input order,
    // then the fallback topic.
    let rank_of = |name: &str, seen: usize| -> (usize, String) {
        let key = name.to_lowercase();
        if key == fallback.to_lowercase() || key.is_empty() {
            return (usize::MAX, fallback.to_string());
        }
        match topics.iter().position(|t| t.name.to_lowercase() == key) {
            Some(i) => (i, topics[i].name.clone()),
            None => (topics.len() + seen, name.to_string()),
        }
    };

    let old_stories = previous.map_or(&[][..], |p| &p.stories);
    let mut replaced: HashSet<i64> = HashSet::new();
    let mut sections: Vec<(usize, DocSection)> = Vec::new();
    let mut items_total = 0usize;
    let mut dropped = 0usize;
    for (n, sec) in input.sections.iter().take(MAX_SECTIONS).enumerate() {
        let (rank, topic) = rank_of(&clean_line(&sec.topic, 100), n);
        let mut items = Vec::new();
        for it in &sec.items {
            if items_total >= MAX_ITEMS {
                dropped += 1;
                continue;
            }
            let mut seen = HashSet::new();
            let sources: Vec<&SourceRow> = it
                .article_ids
                .iter()
                .filter(|id| seen.insert(**id))
                .filter_map(|id| known.get(id))
                .take(MAX_IDS_PER_ITEM)
                .collect();
            let old: Vec<&PreviousStory> = it
                .from_previous
                .iter()
                .filter_map(|id| old_stories.iter().find(|p| p.id == *id))
                .collect();
            let mut headline = clean_line(&it.headline, MAX_HEADLINE);
            if headline.is_empty()
                && let Some(p) = old.first()
            {
                headline = p.item.headline.clone();
            }
            if headline.is_empty() {
                headline = sources
                    .first()
                    .map(|s| clean_line(&s.title, MAX_HEADLINE))
                    .unwrap_or_default();
            }
            let mut text = clean_text(&it.text, MAX_TEXT);
            if text.is_empty()
                && let Some(p) = old.first()
            {
                text = p.item.text.clone();
            }
            if headline.is_empty() {
                if !text.is_empty() {
                    dropped += 1;
                }
                continue;
            }
            let mut sources: Vec<DocSource> = sources
                .iter()
                .map(|s| DocSource {
                    article_id: s.id,
                    title: s.title.clone(),
                    feed: s.feed_name.clone(),
                    url: s.url.clone().filter(|u| is_http(u)),
                })
                .collect();
            for p in &old {
                replaced.insert(p.id);
                for s in &p.item.sources {
                    if sources.len() < MAX_IDS_PER_ITEM && seen.insert(s.article_id) {
                        sources.push(s.clone());
                    }
                }
            }
            items.push(DocItem {
                headline,
                text,
                image: old.iter().find_map(|p| p.item.image.clone()),
                sources,
            });
            items_total += 1;
        }
        if items.is_empty() {
            continue;
        }
        match sections.iter_mut().find(|(_, s)| s.topic == topic) {
            Some((_, s)) => s.items.extend(items),
            None => sections.push((rank, DocSection { topic, items })),
        }
    }
    if dropped > 0 {
        warnings.push(format!(
            "{dropped} stories without a headline or beyond the limit of {MAX_ITEMS} were left out."
        ));
    }
    if sections.is_empty() {
        return Err(InvalidDigest(
            "The digest contains no story. Every story needs a headline (or article_ids to \
             take one from). Nothing was acknowledged – fix the digest and call ack_batch again."
                .into(),
        )
        .into());
    }

    // The rest of the unread digest. Only after the check above: the assistant
    // still has to write something about the new articles.
    for p in old_stories
        .iter()
        .filter(|p| p.keep && !replaced.contains(&p.id))
    {
        if items_total >= MAX_ITEMS {
            break;
        }
        let (rank, topic) = rank_of(&p.topic, MAX_SECTIONS);
        match sections.iter_mut().find(|(_, s)| s.topic == topic) {
            Some((_, s)) => s.items.push(p.item.clone()),
            None => sections.push((
                rank,
                DocSection {
                    topic,
                    items: vec![p.item.clone()],
                },
            )),
        }
        items_total += 1;
    }
    sections.sort_by_key(|(rank, _)| *rank);

    // Pictures in reading order, so the top stories get theirs first: the
    // first source with a picture not shown yet.
    let mut used_images: HashSet<String> = HashSet::new();
    for item in sections.iter_mut().flat_map(|(_, s)| s.items.iter_mut()) {
        let old_image = item.image.take().filter(|u| !used_images.contains(u));
        item.image = item
            .sources
            .iter()
            .filter_map(|s| known.get(&s.article_id)?.image_url.as_deref())
            .find(|u| is_http(u) && !used_images.contains(*u))
            .map(str::to_string)
            .or(old_image);
        if let Some(u) = &item.image {
            used_images.insert(u.clone());
        }
    }

    Ok(Built {
        doc: DigestDoc {
            title: input
                .title
                .as_deref()
                .map(|t| clean_line(t, MAX_TITLE))
                .unwrap_or_default(),
            intro: input
                .intro
                .as_deref()
                .map(|t| clean_text(t, MAX_INTRO))
                .unwrap_or_default(),
            sections: sections.into_iter().map(|(_, s)| s).collect(),
        },
        warnings,
    })
}

// ---------------------------------------------------------------------------
// Rendering

pub struct RenderSection {
    pub topic: String,
    pub items: Vec<RenderItem>,
}

pub struct RenderItem {
    pub headline: String,
    pub text_html: String,
    pub image: Option<String>,
    /// Where the headline and picture point to.
    pub link: Option<String>,
    pub sources: Vec<DocSource>,
}

/// Prepare the sections for a template. `internal` holds the ids of source
/// articles that still exist; for those, `local_links` makes the headline
/// open oxwire's reader instead of the original site.
pub fn render_sections(
    doc: &DigestDoc,
    internal: &HashSet<i64>,
    local_links: bool,
) -> Vec<RenderSection> {
    doc.sections
        .iter()
        .map(|s| RenderSection {
            topic: s.topic.clone(),
            items: s
                .items
                .iter()
                .map(|i| {
                    let first = i.sources.first();
                    let link = match first {
                        Some(f) if local_links && internal.contains(&f.article_id) => {
                            Some(format!("/articles/{}", f.article_id))
                        }
                        Some(f) => f.url.clone(),
                        None => None,
                    };
                    RenderItem {
                        headline: i.headline.clone(),
                        text_html: crate::web::views::markdown(&i.text),
                        image: i.image.clone(),
                        link,
                        sources: i.sources.clone(),
                    }
                })
                .collect(),
        })
        .collect()
}

#[derive(Template)]
#[template(path = "digest_feed.html")]
struct FeedBody<'a> {
    intro: &'a str,
    sections: Vec<RenderSection>,
}

/// Self-contained HTML for feed readers (Atom feed, reader apps): no CSS,
/// absolute links to the original articles only.
pub fn feed_html(doc: &DigestDoc) -> String {
    let body = FeedBody {
        intro: &doc.intro,
        sections: render_sections(doc, &HashSet::new(), false),
    };
    let html = body.render().unwrap_or_default();
    crate::poller::parse::sanitize_html(&html, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> DigestDoc {
        DigestDoc {
            title: "Titel".into(),
            intro: "Überblick".into(),
            sections: vec![DocSection {
                topic: "Politik".into(),
                items: vec![DocItem {
                    headline: "Wahl <b>entschieden</b>".into(),
                    text: "Erster Satz.\n\n**Zweiter** Absatz <script>x</script>".into(),
                    image: Some("https://img.example/a.jpg".into()),
                    sources: vec![DocSource {
                        article_id: 3,
                        title: "Original".into(),
                        feed: "tagesschau".into(),
                        url: Some("https://news.example/a".into()),
                    }],
                }],
            }],
        }
    }

    #[test]
    fn feed_html_is_escaped_and_complete() {
        let h = feed_html(&doc());
        assert!(h.contains("<h2>Politik</h2>"));
        assert!(h.contains("Wahl &lt;b&gt;entschieden&lt;/b&gt;"));
        assert!(h.contains("<strong>Zweiter</strong>"));
        assert!(!h.contains("<script"));
        assert!(h.contains("src=\"https://img.example/a.jpg\""));
        assert!(h.contains("href=\"https://news.example/a\""));
        assert!(h.contains(">tagesschau</a>"));
    }

    #[test]
    fn markdown_and_preview() {
        let d = doc();
        let md = d.to_markdown();
        assert!(md.starts_with("# Titel\n\nÜberblick\n\n## Politik\n\n### Wahl"));
        assert!(md.contains("[tagesschau](https://news.example/a)"));
        assert_eq!(d.preview(100), "Überblick");
        let mut d2 = d.clone();
        d2.intro.clear();
        assert_eq!(d2.preview(100), "Wahl <b>entschieden</b>");
        assert_eq!(d.first_image(), Some("https://img.example/a.jpg"));
    }

    #[test]
    fn text_keeps_paragraphs() {
        assert_eq!(clean_text("  a \n b\r\n\r\n\n c  ", 100), "a b\n\nc");
    }
}
