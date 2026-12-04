//! Find the feed behind a website address.
//!
//! 1. If the address itself is a feed, use it.
//! 2. Otherwise read `<link rel="alternate" type="…rss/atom/json…">` from the page.
//! 3. Otherwise try common feed paths (`/feed`, `/rss.xml`, …).

use anyhow::{Result, bail};
use reqwest::header;
use url::Url;

/// Pages are only read up to this size when looking for feed links.
const MAX_BYTES: usize = 3 * 1024 * 1024;

/// Common locations, tried in this order when a page links no feed.
const COMMON_PATHS: &[&str] = &[
    "/feed",
    "/rss",
    "/feed.xml",
    "/rss.xml",
    "/atom.xml",
    "/index.xml",
    "/feed/",
    "/rss/",
    "/feeds/posts/default",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub url: String,
    pub title: Option<String>,
}

/// Accept addresses without scheme ("example.com/blog").
pub fn normalize(raw: &str) -> Option<Url> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix("feed://")
        .map(|r| format!("https://{r}"))
        .unwrap_or_else(|| raw.to_string());
    let u = match Url::parse(&raw) {
        Ok(u) => u,
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            Url::parse(&format!("https://{}", raw.trim_start_matches('/'))).ok()?
        }
        Err(_) => return None,
    };
    (matches!(u.scheme(), "http" | "https")
        && u.host_str()
            .is_some_and(|h| h.contains('.') || h == "localhost"))
    .then_some(u)
}

struct Page {
    final_url: Url,
    is_html: bool,
    body: Vec<u8>,
}

async fn get(client: &reqwest::Client, url: &Url) -> Result<Page> {
    let mut resp = client
        .get(url.clone())
        .header(
            header::ACCEPT,
            "application/rss+xml, application/atom+xml, application/feed+json, \
             text/html;q=0.9, application/xml;q=0.8, */*;q=0.5",
        )
        .send()
        .await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let final_url = resp.url().clone();
    let is_html = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.contains("html"));
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() >= MAX_BYTES {
            body.truncate(MAX_BYTES);
            break;
        }
    }
    Ok(Page {
        final_url,
        is_html,
        body,
    })
}

/// Parse `body` as a feed; Some(title) on success.
fn as_feed(body: &[u8], url: &Url) -> Option<Option<String>> {
    let head = String::from_utf8_lossy(&body[..body.len().min(1024)]).to_ascii_lowercase();
    if head.contains("<!doctype html") || head.contains("<html") {
        return None;
    }
    crate::poller::parse::parse_feed(body, url.as_str(), 0)
        .ok()
        .map(|f| f.title)
}

/// Feed links announced in an HTML page, in page order, without duplicates.
pub fn feed_links(html: &str, base: &Url) -> Vec<Found> {
    let doc = dom_query::Document::from(html);
    let mut out: Vec<Found> = Vec::new();
    for link in doc.select("link[href]").iter() {
        let rel = link
            .attr("rel")
            .map(|r| r.to_ascii_lowercase())
            .unwrap_or_default();
        let ty = link
            .attr("type")
            .map(|t| t.to_ascii_lowercase())
            .unwrap_or_default();
        let rel_ok = rel
            .split_whitespace()
            .any(|r| r == "alternate" || r == "feed");
        let type_ok = [
            "rss+xml",
            "atom+xml",
            "feed+json",
            "application/json",
            "rdf+xml",
        ]
        .iter()
        .any(|t| ty.contains(t));
        if !rel_ok || !(type_ok || (rel.contains("feed") && ty.is_empty())) {
            continue;
        }
        let Some(href) = link.attr("href") else {
            continue;
        };
        let Ok(url) = base.join(href.trim()) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        let url = url.to_string();
        if out.iter().any(|f| f.url == url) {
            continue;
        }
        let title = link
            .attr("title")
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        out.push(Found { url, title });
    }
    out
}

/// Keep only links that really serve a feed we can read (in page order) and
/// fill in missing titles from the feed itself.
async fn check_all(client: &reqwest::Client, links: Vec<Found>) -> Vec<Found> {
    let mut set = tokio::task::JoinSet::new();
    for (i, f) in links.into_iter().take(8).enumerate() {
        let client = client.clone();
        set.spawn(async move {
            let Ok(url) = Url::parse(&f.url) else {
                return None;
            };
            let p = get(&client, &url).await.ok()?;
            let title = as_feed(&p.body, &p.final_url)?;
            Some((
                i,
                Found {
                    url: f.url,
                    title: f.title.or(title),
                },
            ))
        });
    }
    let mut ok: Vec<(usize, Found)> = set.join_all().await.into_iter().flatten().collect();
    ok.sort_by_key(|(i, _)| *i);
    ok.into_iter().map(|(_, f)| f).collect()
}

/// Look for feeds at `url`. `Err` means the address could not be fetched at
/// all; `Ok(vec![])` means it was reachable but has no feed.
pub async fn discover(client: &reqwest::Client, url: &Url) -> Result<Vec<Found>> {
    let page = get(client, url).await?;
    if !page.is_html
        && let Some(title) = as_feed(&page.body, &page.final_url)
    {
        return Ok(vec![Found {
            url: page.final_url.to_string(),
            title,
        }]);
    }
    let html = String::from_utf8_lossy(&page.body);
    let links = feed_links(&html, &page.final_url);
    let links = check_all(client, links).await;
    if !links.is_empty() {
        return Ok(links);
    }
    // Last resort: well-known paths, first relative to the page, then the site root.
    let mut tries: Vec<Url> = Vec::new();
    let base = &page.final_url;
    if base.path().len() > 1 {
        let dir = base.path().trim_end_matches('/');
        for p in ["feed", "rss", "feed.xml", "index.xml"] {
            if let Ok(u) = base.join(&format!("{dir}/{p}")) {
                tries.push(u);
            }
        }
    }
    for p in COMMON_PATHS {
        if let Ok(u) = base.join(p)
            && !tries.contains(&u)
        {
            tries.push(u);
        }
    }
    for u in tries {
        if let Ok(p) = get(client, &u).await
            && !p.is_html
            && let Some(title) = as_feed(&p.body, &p.final_url)
        {
            return Ok(vec![Found {
                url: p.final_url.to_string(),
                title,
            }]);
        }
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_without_scheme() {
        assert_eq!(normalize("heise.de").unwrap().as_str(), "https://heise.de/");
        assert_eq!(
            normalize(" www.example.com/blog ").unwrap().as_str(),
            "https://www.example.com/blog"
        );
        assert_eq!(
            normalize("feed://example.com/rss").unwrap().as_str(),
            "https://example.com/rss"
        );
        assert_eq!(
            normalize("http://localhost:8080/x").unwrap().as_str(),
            "http://localhost:8080/x"
        );
        assert!(normalize("ftp://example.com").is_none());
        assert!(normalize("kein feed").is_none());
        assert!(normalize("").is_none());
    }

    #[test]
    fn finds_alternate_links() {
        let html = r#"<html><head>
            <link rel="stylesheet" href="/a.css">
            <link rel="alternate" type="application/rss+xml" title="Alle Artikel" href="/rss.xml">
            <link rel="alternate" type="application/atom+xml" href="https://cdn.example/atom">
            <link rel="alternate" hreflang="en" href="/en/">
            <link rel="alternate" type="application/rss+xml" href="/rss.xml">
            <link rel="alternate" type="application/rss+xml" href="javascript:alert(1)">
            </head><body></body></html>"#;
        let base = Url::parse("https://www.example.com/blog/post").unwrap();
        assert_eq!(
            feed_links(html, &base),
            vec![
                Found {
                    url: "https://www.example.com/rss.xml".into(),
                    title: Some("Alle Artikel".into())
                },
                Found {
                    url: "https://cdn.example/atom".into(),
                    title: None
                },
            ]
        );
    }
}
