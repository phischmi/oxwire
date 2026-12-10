//! Full articles for feeds that only ship a teaser: fetch the article page
//! and extract the main content with the Readability algorithm (the same
//! approach as the reader view in Firefox).
//!
//! Article links come from third-party feeds, so the HTTP client refuses
//! private, loopback and link-local addresses (also after redirects) unless
//! `OXWIRE_FULL_TEXT_ALLOW_PRIVATE` is set.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    header,
};
use tokio::{sync::Semaphore, task::JoinSet};
use tracing::{debug, info};
use url::Url;

use crate::{
    config::Config,
    db::{self, Db},
    poller::parse::{MAX_SUMMARY_CHARS, sanitize_html},
    text::{html_to_text, truncate},
};

/// Article page replaced the feed content.
pub const STATE_FULL: i64 = 1;
/// Feed content kept: already complete, or the page had no more text.
pub const STATE_KEPT: i64 = 2;
/// Fetching or extracting failed.
pub const STATE_FAILED: i64 = 3;

/// `articles.image_lookup`: preview image taken from the article page.
pub const IMAGE_FOUND: i64 = 1;
/// No usable image on the page, or the page could not be fetched.
pub const IMAGE_NONE: i64 = 2;
/// The page's image is a site-wide default (the same on other articles).
pub const IMAGE_GENERIC: i64 = 3;

/// Feed content with at least this much text counts as the full article.
const ALREADY_FULL_CHARS: usize = 2500;
/// Extracted text must be this much longer than the feed text to be used.
const MIN_GAIN: f64 = 1.15;
/// Less extracted text than this is treated as a failed extraction
/// (paywall, cookie wall, JavaScript-only page).
const MIN_EXTRACTED_CHARS: usize = 250;
const MAX_PAGE_BYTES: usize = 5 * 1024 * 1024;
/// Image lookups read at most this much of a page, normally just its head.
const MAX_HEAD_BYTES: usize = 512 * 1024;
const HEAD_END: &[u8] = b"</head>";
/// Only articles this recent are processed in the background, so adding a
/// feed with a long history does not trigger hundreds of page fetches.
const WINDOW_SECS: i64 = 3 * 86_400;
/// Articles processed per poller tick.
const BATCH: i64 = 40;

#[derive(Clone)]
pub struct FullText {
    db: Db,
    client: reqwest::Client,
    allow_private: bool,
    concurrency: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Replaced,
    Kept,
    Failed(String),
}

impl FullText {
    pub fn new(db: Db, cfg: &Config) -> Result<Self> {
        crate::util::init_crypto();
        let allow_private = cfg.full_text_allow_private;
        let mut b = reqwest::Client::builder()
            .user_agent(&cfg.user_agent)
            .timeout(cfg.feed_timeout)
            .connect_timeout(cfg.feed_timeout.min(Duration::from_secs(10)))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 5 {
                    attempt.error("too many redirects")
                } else if let Err(e) = check_url(attempt.url(), allow_private) {
                    attempt.error(e.to_string())
                } else {
                    attempt.follow()
                }
            }));
        if !allow_private {
            b = b.dns_resolver(Arc::new(PublicOnly));
        }
        Ok(Self {
            db,
            client: b.build()?,
            allow_private,
            concurrency: cfg.fetch_concurrency,
        })
    }

    /// Process recent articles of feeds with full text enabled.
    pub async fn run_pending(&self, global_on: bool) -> Result<usize> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT a.id FROM articles a JOIN feeds f ON f.id = a.feed_id
             WHERE a.fulltext_state IS NULL AND a.url IS NOT NULL AND a.filtered_by IS NULL
               AND f.kind = 'rss'
               AND a.first_seen_at >= ?1 AND coalesce(a.published_at, a.first_seen_at) >= ?1
               AND coalesce(f.full_text, ?2) = 1
             ORDER BY a.first_seen_at DESC, a.id DESC LIMIT ?3",
        )
        .bind(db::now() - WINDOW_SECS)
        .bind(i64::from(global_on))
        .bind(BATCH)
        .fetch_all(&self.db)
        .await?;
        if ids.is_empty() {
            return Ok(0);
        }
        let sem = Arc::new(Semaphore::new(self.concurrency));
        let mut set = JoinSet::new();
        for id in ids {
            let this = self.clone();
            let sem = sem.clone();
            set.spawn(async move {
                let _permit = sem.acquire_owned().await;
                this.process(id, false).await
            });
        }
        let mut replaced = 0;
        while let Some(res) = set.join_next().await {
            if let Ok(Ok(Outcome::Replaced)) = res {
                replaced += 1;
            }
        }
        if replaced > 0 {
            info!(replaced, "full articles loaded");
        }
        Ok(replaced)
    }

    /// Fetch the full article for one stored article. With `force`, the page
    /// is fetched even if the feed content already looks complete (button in
    /// the reading view).
    pub async fn process(&self, article_id: i64, force: bool) -> Result<Outcome> {
        let row: Option<SourceRow> = sqlx::query_as(
            "SELECT feed_id, url, title, content_html, summary, image_url FROM articles WHERE id = ?",
        )
        .bind(article_id)
        .fetch_optional(&self.db)
        .await?;
        let Some(SourceRow {
            feed_id,
            url: Some(url),
            title,
            content,
            summary,
            image,
        }) = row
        else {
            self.set_state(article_id, STATE_FAILED).await?;
            return Ok(Outcome::Failed("no link".into()));
        };
        let feed_chars = content
            .as_deref()
            .map(|h| html_to_text(h).chars().count())
            .unwrap_or(0);
        if !force && feed_chars >= ALREADY_FULL_CHARS {
            self.set_state(article_id, STATE_KEPT).await?;
            return Ok(Outcome::Kept);
        }

        let ex = match self.fetch(&url).await {
            Ok(ex) => ex,
            Err(e) => {
                let msg = format!("{e:#}");
                debug!(article_id, %url, error = %msg, "full text failed");
                self.set_state(article_id, STATE_FAILED).await?;
                if image.is_none() {
                    self.store_image(article_id, feed_id, None).await?;
                }
                return Ok(Outcome::Failed(msg));
            }
        };
        // The page is here anyway: take its preview image if the feed had none.
        if image.is_none() {
            self.store_image(article_id, feed_id, ex.image.clone())
                .await?;
        }
        if ex.text_chars < MIN_EXTRACTED_CHARS
            || (ex.text_chars as f64) < feed_chars as f64 * MIN_GAIN
            || !about_same_story(&title, &ex)
        {
            self.set_state(article_id, STATE_KEPT).await?;
            return Ok(Outcome::Kept);
        }

        // Feeds without any teaser get one from the article, so the digest and
        // the search have something to work with.
        let new_summary =
            (summary.chars().count() < 80).then(|| truncate(&ex.text, MAX_SUMMARY_CHARS));
        // The page may carry the same recurring boxes as the feed.
        let recurring = crate::boilerplate::current(&self.db, feed_id).await?;
        let stripped = crate::boilerplate::strip(&ex.html, &recurring);
        let (html, removed) = match &stripped {
            Some(s) => (&s.html, Some(&s.removed_html)),
            None => (&ex.html, None),
        };
        sqlx::query(
            "UPDATE articles SET content_html = ?1, fulltext_state = ?2, fulltext_at = ?3,
                 summary = coalesce(?4, summary),
                 boilerplate_html = CASE WHEN ?5 IS NULL THEN boilerplate_html
                                         ELSE coalesce(boilerplate_html, '') || ?5 END
             WHERE id = ?6",
        )
        .bind(html)
        .bind(STATE_FULL)
        .bind(db::now())
        .bind(new_summary)
        .bind(removed)
        .bind(article_id)
        .execute(&self.db)
        .await?;
        Ok(Outcome::Replaced)
    }

    async fn set_state(&self, article_id: i64, state: i64) -> Result<()> {
        sqlx::query("UPDATE articles SET fulltext_state = ?, fulltext_at = ? WHERE id = ?")
            .bind(state)
            .bind(db::now())
            .bind(article_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    async fn fetch(&self, url: &str) -> Result<Extracted> {
        let page = self.get_page(url, false).await?;
        tokio::task::spawn_blocking(move || extract(&page.html, &page.url)).await?
    }

    /// Fetch an HTML page through the guarded client. With `head_only`,
    /// reading stops after `</head>` (enough for the page's metadata).
    async fn get_page(&self, url: &str, head_only: bool) -> Result<Page> {
        let url = Url::parse(url).context("invalid link")?;
        check_url(&url, self.allow_private)?;
        let mut resp = self
            .client
            .get(url)
            .header(
                header::ACCEPT,
                "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5",
            )
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let ctype = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ctype.is_empty() && !ctype.contains("html") {
            bail!("not an HTML page ({ctype})");
        }
        let final_url = resp.url().clone();
        let limit = if head_only {
            MAX_HEAD_BYTES
        } else {
            MAX_PAGE_BYTES
        };
        if !head_only && resp.content_length().is_some_and(|l| l as usize > limit) {
            bail!("page too large");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            let searched = bytes.len().saturating_sub(HEAD_END.len());
            if bytes.len() + chunk.len() > limit {
                if !head_only {
                    bail!("page too large");
                }
                bytes.extend_from_slice(&chunk[..limit - bytes.len()]);
                break;
            }
            bytes.extend_from_slice(&chunk);
            if head_only
                && bytes[searched..]
                    .windows(HEAD_END.len())
                    .any(|w| w.eq_ignore_ascii_case(HEAD_END))
            {
                break;
            }
        }
        Ok(Page {
            html: decode(&bytes, &ctype),
            url: final_url,
        })
    }

    /// Look for preview images of recent articles whose feed ships none.
    /// Articles waiting for the full-text pass are skipped: that pass reads
    /// the same page and takes the image along.
    pub async fn run_page_images(&self, full_text_on: bool) -> Result<usize> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT a.id FROM articles a JOIN feeds f ON f.id = a.feed_id
             WHERE a.image_url IS NULL AND a.image_lookup IS NULL AND a.url IS NOT NULL
               AND a.filtered_by IS NULL AND f.kind = 'rss'
               AND a.first_seen_at >= ?1 AND coalesce(a.published_at, a.first_seen_at) >= ?1
               AND NOT (a.fulltext_state IS NULL AND coalesce(f.full_text, ?2) = 1)
             ORDER BY a.first_seen_at DESC, a.id DESC LIMIT ?3",
        )
        .bind(db::now() - WINDOW_SECS)
        .bind(i64::from(full_text_on))
        .bind(BATCH)
        .fetch_all(&self.db)
        .await?;
        let sem = Arc::new(Semaphore::new(self.concurrency));
        let mut set = JoinSet::new();
        for id in ids {
            let this = self.clone();
            let sem = sem.clone();
            set.spawn(async move {
                let _permit = sem.acquire_owned().await;
                this.lookup_image(id).await
            });
        }
        let mut found = 0;
        while let Some(res) = set.join_next().await {
            if let Ok(Ok(true)) = res {
                found += 1;
            }
        }
        if found > 0 {
            info!(found, "preview images taken from article pages");
        }
        Ok(found)
    }

    /// Read the head of an article page and store its preview image.
    pub async fn lookup_image(&self, article_id: i64) -> Result<bool> {
        let row: Option<(i64, Option<String>)> =
            sqlx::query_as("SELECT feed_id, url FROM articles WHERE id = ?")
                .bind(article_id)
                .fetch_optional(&self.db)
                .await?;
        let Some((feed_id, Some(url))) = row else {
            return Ok(false);
        };
        let image = match self.get_page(&url, true).await {
            Ok(page) => page_image(&page.html, &page.url),
            Err(e) => {
                debug!(article_id, %url, error = %format!("{e:#}"), "page image lookup failed");
                None
            }
        };
        self.store_image(article_id, feed_id, image).await
    }

    /// Store a looked-up preview image. A picture another article of the
    /// same feed already has is a site-wide default (usually the logo): it is
    /// rejected here and removed where an earlier lookup set it.
    async fn store_image(
        &self,
        article_id: i64,
        feed_id: i64,
        image: Option<String>,
    ) -> Result<bool> {
        let Some(image) = image else {
            sqlx::query("UPDATE articles SET image_lookup = ? WHERE id = ?")
                .bind(IMAGE_NONE)
                .bind(article_id)
                .execute(&self.db)
                .await?;
            return Ok(false);
        };
        let mut tx = db::begin_write(&self.db).await?;
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM articles WHERE feed_id = ? AND image_url = ? AND id <> ?)",
        )
        .bind(feed_id)
        .bind(&image)
        .bind(article_id)
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            sqlx::query(
                "UPDATE articles SET image_url = NULL, image_lookup = ?1
                 WHERE feed_id = ?2 AND image_url = ?3 AND image_lookup = ?4",
            )
            .bind(IMAGE_GENERIC)
            .bind(feed_id)
            .bind(&image)
            .bind(IMAGE_FOUND)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE articles SET image_url = coalesce(image_url, ?1), image_lookup = ?2 WHERE id = ?3",
        )
        .bind((!taken).then_some(&image))
        .bind(if taken { IMAGE_GENERIC } else { IMAGE_FOUND })
        .bind(article_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(!taken)
    }
}

struct Page {
    html: String,
    url: Url,
}

/// The page's own preview image (Open Graph, Twitter card, `image_src`).
pub fn page_image(html: &str, base: &Url) -> Option<String> {
    const CANDIDATES: &[(&str, &str)] = &[
        ("meta[property='og:image:secure_url']", "content"),
        ("meta[property='og:image']", "content"),
        ("meta[name='og:image']", "content"),
        ("meta[name='twitter:image']", "content"),
        ("meta[name='twitter:image:src']", "content"),
        ("meta[property='twitter:image']", "content"),
        ("link[rel='image_src']", "href"),
    ];
    let doc = dom_query::Document::from(html);
    CANDIDATES.iter().find_map(|(sel, attr)| {
        doc.select(sel).iter().find_map(|el| {
            let v = el.attr(attr)?;
            let u = base.join(v.trim()).ok()?;
            matches!(u.scheme(), "http" | "https").then(|| u.to_string())
        })
    })
}

#[derive(sqlx::FromRow)]
struct SourceRow {
    feed_id: i64,
    url: Option<String>,
    title: String,
    #[sqlx(rename = "content_html")]
    content: Option<String>,
    summary: String,
    #[sqlx(rename = "image_url")]
    image: Option<String>,
}

#[derive(Debug)]
pub struct Extracted {
    /// Sanitised article HTML.
    pub html: String,
    pub text: String,
    pub text_chars: usize,
    pub image: Option<String>,
    pub title: String,
}

/// Run Readability on a page and sanitise the result.
pub fn extract(html: &str, url: &Url) -> Result<Extracted> {
    let cfg = dom_smoothie::Config {
        max_elements_to_parse: 20_000,
        ..Default::default()
    };
    let mut r = dom_smoothie::Readability::new(html, Some(url.as_str()), Some(cfg))
        .map_err(|e| anyhow!("{e}"))?;
    let article = r.parse().map_err(|e| anyhow!("no article found: {e}"))?;
    let html = sanitize_html(&article.content, Some(url));
    let text = html_to_text(&html);
    let image = article
        .image
        .as_deref()
        .and_then(|i| url.join(i.trim()).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(String::from);
    Ok(Extracted {
        title: article.title.to_string(),
        text_chars: text.chars().count(),
        html,
        text,
        image,
    })
}

/// Cookie consent pages, login walls and error pages often extract to
/// plenty of text that has nothing to do with the article. Require that most
/// significant words of the feed title show up in the extracted title or text.
fn about_same_story(feed_title: &str, ex: &Extracted) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 4)
            .map(str::to_string)
            .collect()
    };
    let wanted = words(feed_title);
    if wanted.is_empty() {
        return true;
    }
    let have: std::collections::HashSet<String> = words(&ex.title)
        .into_iter()
        .chain(words(&ex.text))
        .collect();
    let hits = wanted.iter().filter(|w| have.contains(*w)).count();
    hits * 2 >= wanted.len()
}

/// Decode a page using the charset from the Content-Type header, a
/// `<meta charset>` in the first bytes, or UTF-8.
fn decode(bytes: &[u8], content_type: &str) -> String {
    let label = charset_of(content_type).or_else(|| {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
        charset_of(&head)
    });
    let enc = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    enc.decode(bytes).0.into_owned()
}

fn charset_of(s: &str) -> Option<String> {
    let i = s.find("charset=")? + "charset=".len();
    let v: String = s[i..]
        .trim_start_matches(['"', '\''])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .collect();
    (!v.is_empty()).then_some(v)
}

fn check_url(url: &Url, allow_private: bool) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        bail!("unsupported scheme {}", url.scheme());
    }
    if allow_private {
        return Ok(());
    }
    let ip = match url.host() {
        Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip),
        Some(url::Host::Domain(d))
            if d.eq_ignore_ascii_case("localhost") || d.ends_with(".localhost") =>
        {
            bail!("refusing to fetch from a local address")
        }
        _ => return Ok(()),
    };
    if !is_public(ip) {
        bail!("refusing to fetch from a private address");
    }
    Ok(())
}

/// Addresses reachable on the public internet (no loopback, private,
/// link-local, CGNAT, multicast, documentation or unspecified ranges).
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || s[0] == 0x2001 && s[1] == 0x0db8)
        }
    }
}

/// DNS resolver that drops non-public addresses, so a hostname pointing
/// into the home network cannot be used either.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if addrs.is_empty() {
                return Err("host has no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.178.1",
            "172.20.0.5",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2a00:1450:4001::200e"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn urls_into_the_home_network_are_refused() {
        for u in [
            "http://192.168.1.1/admin",
            "http://localhost:8080/",
            "http://[::1]/",
            "file:///etc/passwd",
        ] {
            assert!(check_url(&Url::parse(u).unwrap(), false).is_err(), "{u}");
        }
        assert!(check_url(&Url::parse("https://example.com/a").unwrap(), false).is_ok());
        assert!(check_url(&Url::parse("http://192.168.1.1/").unwrap(), true).is_ok());
    }

    #[test]
    fn consent_pages_do_not_count_as_the_article() {
        let ex = |title: &str, text: &str| Extracted {
            html: String::new(),
            text: text.into(),
            text_chars: text.len(),
            image: None,
            title: title.into(),
        };
        let consent = ex(
            "Golem.de",
            "Accept cookies. Visit Golem.de as usual with advertising and tracking.",
        );
        assert!(!about_same_story(
            "KI-Governance: Künstliche Intelligenz kontrolliert einsetzen",
            &consent
        ));
        let real = ex(
            "Ölpreise 2027",
            "Der Westen will den Druck auf Russlands Schattenflotte erhöhen; die Ölpreise könnten sinken.",
        );
        assert!(about_same_story(
            "Kampf gegen Russlands Schattenflotte: Warum die Ölpreise 2027 sinken könnten",
            &real
        ));
        assert!(about_same_story("Ja!", &consent));
    }

    #[test]
    fn charset_detection() {
        assert_eq!(
            charset_of("text/html; charset=ISO-8859-1").as_deref(),
            Some("ISO-8859-1")
        );
        assert_eq!(
            charset_of(r#"<meta charset="windows-1252">"#).as_deref(),
            Some("windows-1252")
        );
        let latin1 =
            b"<html><head><meta charset=\"iso-8859-1\"></head><body>Gr\xfc\xdfe</body></html>";
        assert!(decode(latin1, "text/html").contains("Grüße"));
    }

    #[test]
    fn extracts_main_content() {
        let para = "Dies ist ein ausführlicher Absatz über ein wichtiges Thema, der genug Text enthält, damit die Extraktion ihn als Hauptinhalt erkennt. ";
        let html = format!(
            r#"<html><head><title>Titel</title><meta property="og:image" content="/img/lead.jpg"></head><body>
            <nav><a href="/">Start</a> <a href="/a">Ressort</a></nav>
            <article><h1>Titel</h1><p>{0}{0}</p><p>{0}{0}</p><p>{0}{0}</p><script>alert(1)</script></article>
            <footer>Impressum · Datenschutz</footer></body></html>"#,
            para
        );
        let ex = extract(
            &html,
            &Url::parse("https://news.example/2026/artikel").unwrap(),
        )
        .unwrap();
        assert!(ex.text_chars > 600, "{}", ex.text_chars);
        assert!(!ex.html.contains("<script"));
        assert!(!ex.text.contains("Impressum"));
        assert_eq!(
            ex.image.as_deref(),
            Some("https://news.example/img/lead.jpg")
        );
    }
}
