//! Feed parsing: feed-rs model → [`NewArticle`].

use anyhow::{Context, Result};
use feed_rs::model::{Entry, Link};
use sha2::{Digest, Sha256};

use crate::{
    db::articles::NewArticle,
    text::{html_to_text, normalize_url, truncate},
};

/// Maximum stored summary length (chars). The MCP teaser is cut further.
pub const MAX_SUMMARY_CHARS: usize = 2000;

#[derive(Debug)]
pub struct ParsedFeed {
    pub title: Option<String>,
    pub site_url: Option<String>,
    pub entries: Vec<NewArticle>,
}

pub fn parse_feed(body: &[u8], feed_url: &str, now: i64) -> Result<ParsedFeed> {
    // An empty id from the generator means "no GUID in the feed"; we then
    // derive our own key from the link (see `dedup_key`).
    let parser = feed_rs::parser::Builder::new()
        .base_uri(Some(feed_url))
        .id_generator(|_, _, _| String::new())
        .build();
    let feed = parser.parse(body).context("could not parse feed")?;

    let title = feed
        .title
        .as_ref()
        .map(|t| html_to_text(&t.content))
        .filter(|t| !t.is_empty());
    let site_url = pick_link(&feed.links).map(str::to_string);

    let mut seen = std::collections::HashSet::new();
    let entries = feed
        .entries
        .iter()
        .filter_map(|e| convert_entry(e, now))
        // A feed may list the same item twice; keep the first.
        .filter(|a| seen.insert(a.dedup_key.clone()))
        .collect();

    Ok(ParsedFeed {
        title,
        site_url,
        entries,
    })
}

fn pick_link(links: &[Link]) -> Option<&str> {
    links
        .iter()
        .find(|l| l.rel.as_deref().is_none_or(|r| r == "alternate"))
        .or_else(|| links.first())
        .map(|l| l.href.as_str())
        .filter(|h| h.starts_with("http://") || h.starts_with("https://"))
}

fn convert_entry(e: &Entry, now: i64) -> Option<NewArticle> {
    let url = pick_link(&e.links).map(str::to_string);
    let title = e
        .title
        .as_ref()
        .map(|t| html_to_text(&t.content))
        .unwrap_or_default();

    let raw_summary = e
        .summary
        .as_ref()
        .map(|s| s.content.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| e.content.as_ref().and_then(|c| c.body.as_deref()))
        .unwrap_or("");
    let summary = truncate(&html_to_text(raw_summary), MAX_SUMMARY_CHARS);

    if title.is_empty() && summary.is_empty() && url.is_none() {
        return None;
    }

    let guid = Some(e.id.trim().to_string()).filter(|s| !s.is_empty());
    let published_at = e
        .published
        .as_ref()
        .or(e.updated.as_ref())
        .map(|d| d.timestamp().as_second())
        // Dates in the future are bogus; clamp them.
        .map(|ts| ts.min(now));
    let author = e
        .authors
        .first()
        .and_then(|p| p.name.as_deref().map(|n| n.trim().to_string()))
        .filter(|s| !s.is_empty());

    let dedup_key = dedup_key(guid.as_deref(), url.as_deref(), &title, &summary);
    Some(NewArticle {
        dedup_key,
        guid,
        url,
        title: if title.is_empty() {
            "(ohne Titel)".into()
        } else {
            title
        },
        summary,
        author,
        published_at,
    })
}

/// GUID if present, else the normalised link, else a hash of the content.
pub fn dedup_key(guid: Option<&str>, url: Option<&str>, title: &str, summary: &str) -> String {
    if let Some(g) = guid.filter(|g| !g.trim().is_empty()) {
        return format!("g:{}", g.trim());
    }
    if let Some(u) = url.filter(|u| !u.trim().is_empty()) {
        return format!("u:{}", normalize_url(u));
    }
    let mut h = Sha256::new();
    h.update(title.as_bytes());
    h.update([0]);
    h.update(summary.as_bytes());
    format!("h:{:x}", h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title>Test &amp; Co</title><link>https://example.com/</link>
<item><title>Mit GUID</title><guid>abc-1</guid><link>https://example.com/1?utm_source=rss</link>
  <description>&lt;p&gt;Teaser &lt;b&gt;fett&lt;/b&gt;&lt;/p&gt;</description>
  <pubDate>Tue, 01 Dec 2026 10:00:00 GMT</pubDate></item>
<item><title>Ohne GUID</title><link>https://example.com/2?utm_medium=x</link><description>Zwei</description></item>
<item><title>Ohne GUID dup</title><link>https://example.com/2</link><description>Doppelt</description></item>
</channel></rss>"#;

    #[test]
    fn parses_rss() {
        let now = 1_900_000_000;
        let f = parse_feed(RSS.as_bytes(), "https://example.com/feed", now).unwrap();
        assert_eq!(f.title.as_deref(), Some("Test & Co"));
        assert_eq!(
            f.entries.len(),
            2,
            "duplicate link within one feed is dropped"
        );
        let a = &f.entries[0];
        assert_eq!(a.dedup_key, "g:abc-1");
        assert_eq!(a.summary, "Teaser fett");
        assert!(a.published_at.is_some());
        assert_eq!(f.entries[1].dedup_key, "u:https://example.com/2");
    }

    #[test]
    fn parses_atom() {
        let atom = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>Atom</title><id>urn:x</id><updated>2026-12-01T00:00:00Z</updated>
<entry><title type="html">A &lt;i&gt;b&lt;/i&gt;</title><id>urn:e1</id><updated>2026-12-01T00:00:00Z</updated>
<link href="/post/1"/><content type="html">&lt;p&gt;Body&lt;/p&gt;</content></entry></feed>"#;
        let f = parse_feed(
            atom.as_bytes(),
            "https://blog.example.org/atom.xml",
            1_900_000_000,
        )
        .unwrap();
        let e = &f.entries[0];
        assert_eq!(e.title, "A b");
        assert_eq!(e.summary, "Body");
        assert_eq!(e.url.as_deref(), Some("https://blog.example.org/post/1"));
    }
}
