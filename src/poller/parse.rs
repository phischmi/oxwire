//! Feed parsing: feed-rs model → [`NewArticle`].

use anyhow::{Context, Result};
use feed_rs::model::{Entry, Link};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{
    db::articles::NewArticle,
    text::{html_to_text, normalize_url, truncate},
};

/// Maximum stored summary length (chars). The MCP teaser is cut further.
pub const MAX_SUMMARY_CHARS: usize = 2000;
/// Raw HTML beyond this is cut before sanitising (the sanitiser closes tags).
const MAX_CONTENT_BYTES: usize = 300_000;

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
        .filter_map(|e| convert_entry(e, feed_url, now))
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

fn convert_entry(e: &Entry, base_url: &str, now: i64) -> Option<NewArticle> {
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
        .filter(|s| !s.trim().is_empty());
    let raw_content = e
        .content
        .as_ref()
        .and_then(|c| c.body.as_deref())
        .filter(|s| !s.trim().is_empty());
    let summary = truncate(
        &html_to_text(raw_summary.or(raw_content).unwrap_or("")),
        MAX_SUMMARY_CHARS,
    );
    // Full content if the feed has it, else the teaser.
    let raw_html = raw_content.or(raw_summary);
    let base = url
        .as_deref()
        .or(Some(base_url))
        .and_then(|u| Url::parse(u).ok());
    let content_html = raw_html
        .map(|h| sanitize_html(h, base.as_ref()))
        .filter(|h| !h.trim().is_empty());
    let image_url = find_image(e, raw_html, base.as_ref());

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
            "–".into()
        } else {
            title
        },
        summary,
        author,
        published_at,
        content_html,
        image_url,
    })
}

/// Clean feed HTML so it can be shown in the UI and handed to reader apps:
/// no scripts, styles, event handlers or forms; links open in a new tab
/// without referrer; relative URLs become absolute.
pub fn sanitize_html(html: &str, base: Option<&Url>) -> String {
    let mut cut = html.len().min(MAX_CONTENT_BYTES);
    while !html.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut b = ammonia::Builder::default();
    b.url_schemes(["http", "https", "mailto"].into())
        .link_rel(Some("noopener noreferrer nofollow"))
        .set_tag_attribute_value("a", "target", "_blank")
        .set_tag_attribute_value("img", "loading", "lazy")
        .set_tag_attribute_value("img", "referrerpolicy", "no-referrer")
        .rm_tag_attributes("img", ["width", "height", "align"]);
    if let Some(base) = base {
        b.url_relative(ammonia::UrlRelative::RewriteWithBase(base.clone()));
    } else {
        b.url_relative(ammonia::UrlRelative::Deny);
    }
    b.clean(&html[..cut]).to_string()
}

/// Preview image: media:thumbnail, image media:content / enclosure, then the
/// first reasonably sized `<img>` in the HTML.
fn find_image(e: &Entry, html: Option<&str>, base: Option<&Url>) -> Option<String> {
    let media = e.media.iter();
    let candidates = media
        .clone()
        .flat_map(|m| m.thumbnails.iter().map(|t| t.image.uri.clone()))
        .chain(media.flat_map(|m| {
            m.content
                .iter()
                .filter(|c| {
                    c.content_type
                        .as_ref()
                        .is_none_or(|t| t.to_string().starts_with("image/"))
                })
                .filter_map(|c| c.url.as_ref().map(|u| u.to_string()))
        }))
        .chain(
            e.links
                .iter()
                .filter(|l| l.rel.as_deref() == Some("enclosure"))
                .filter(|l| {
                    l.media_type
                        .as_deref()
                        .is_some_and(|t| t.starts_with("image/"))
                })
                .map(|l| l.href.clone()),
        )
        .chain(html.and_then(first_img_src));
    candidates
        .filter_map(|c| absolute_http(&c, base))
        .find(|u| !looks_like_tracker(u))
}

fn absolute_http(raw: &str, base: Option<&Url>) -> Option<String> {
    let raw = html_escape::decode_html_entities(raw.trim()).into_owned();
    let u = match base {
        Some(b) => b.join(&raw).ok()?,
        None => Url::parse(&raw).ok()?,
    };
    matches!(u.scheme(), "http" | "https").then(|| u.to_string())
}

fn looks_like_tracker(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    l.contains("feedburner.com/~r/")
        || l.contains("pixel")
        || l.contains("/tracking")
        || l.contains("feeds.feedblitz")
        || l.ends_with(".gif") && (l.contains("1x1") || l.contains("spacer"))
}

/// `src` of the first `<img>` that is not declared as 1×1.
fn first_img_src(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<img") {
        let start = from + i;
        let end = lower[start..]
            .find('>')
            .map(|j| start + j)
            .unwrap_or(lower.len());
        let tag = &html[start..end];
        let tag_l = &lower[start..end];
        from = end;
        if tag_l.contains("width=\"1\"") || tag_l.contains("height=\"1\"") {
            continue;
        }
        if let Some(src) = attr(tag, tag_l, "src") {
            return Some(src);
        }
    }
    None
}

fn attr(tag: &str, tag_l: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = tag_l[from..].find(name) {
        let p = from + i;
        from = p + name.len();
        // Must be a whole attribute name ("data-src" does not count).
        if p > 0 && !tag_l.as_bytes()[p - 1].is_ascii_whitespace() {
            continue;
        }
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let (q, rest) = match rest.chars().next()? {
            c @ ('"' | '\'') => (Some(c), &rest[1..]),
            _ => (None, rest),
        };
        let end = match q {
            Some(q) => rest.find(q)?,
            None => rest.find(char::is_whitespace).unwrap_or(rest.len()),
        };
        let v = rest[..end].trim();
        return (!v.is_empty()).then(|| v.to_string());
    }
    None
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
    fn extracts_image_and_sanitises_content() {
        let rss = r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/" xmlns:content="http://purl.org/rss/1.0/modules/content/">
<channel><title>T</title><link>https://example.com/</link>
<item><title>Thumb</title><link>https://example.com/a</link><description>x</description>
  <media:thumbnail url="https://cdn.example.com/a.jpg" width="300" height="200"/></item>
<item><title>Enclosure</title><link>https://example.com/b</link><description>x</description>
  <enclosure url="https://cdn.example.com/b.png" type="image/png" length="1"/></item>
<item><title>Inline</title><link>https://example.com/c/post</link><description>teaser</description>
  <content:encoded><![CDATA[<p onclick="x()">Hi <script>alert(1)</script><img src="/px.gif" width="1" height="1"><img alt="a" src="img/c.webp"> <a href="/more">mehr</a> <a href="javascript:alert(1)">bad</a></p>]]></content:encoded></item>
</channel></rss>"#;
        let f = parse_feed(rss.as_bytes(), "https://example.com/feed", 1_900_000_000).unwrap();
        assert_eq!(
            f.entries[0].image_url.as_deref(),
            Some("https://cdn.example.com/a.jpg")
        );
        assert_eq!(
            f.entries[1].image_url.as_deref(),
            Some("https://cdn.example.com/b.png")
        );
        let c = &f.entries[2];
        assert_eq!(
            c.image_url.as_deref(),
            Some("https://example.com/c/img/c.webp")
        );
        let html = c.content_html.as_deref().unwrap();
        assert!(
            !html.contains("script") && !html.contains("onclick") && !html.contains("javascript:")
        );
        assert!(
            html.contains(r#"href="https://example.com/more""#),
            "{html}"
        );
        assert!(html.contains(r#"target="_blank""#));
        assert!(
            html.contains(r#"src="https://example.com/c/img/c.webp""#),
            "{html}"
        );
        assert_eq!(c.summary, "teaser");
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
