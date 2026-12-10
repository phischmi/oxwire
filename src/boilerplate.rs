//! Recurring blocks ("boilerplate") in feed content: advertising boxes,
//! "follow us" bars, newsletter or donation appeals that a feed appends to
//! every entry.
//!
//! No rules are needed: article HTML is split into blocks (paragraphs, boxes,
//! list items, …) and each block gets a fingerprint from its normalised text
//! and images. A block whose fingerprint shows up in a good share of the
//! feed's recent articles is not part of any one story and is removed. The
//! fingerprints of every article are stored (`articles.block_hashes`), so
//! the detection follows layout changes and also cleans earlier articles once
//! a block is recognised (see migrations/0011).
//!
//! Removed blocks are kept in `articles.boilerplate_html`, so the reading view
//! can show what was taken out.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use dom_query::{Document, NodeRef};
use sha2::{Digest, Sha256};

use crate::{
    db::{self, Db},
    poller::parse::MAX_SUMMARY_CHARS,
    text::{collapse_ws, html_to_text, truncate},
};

/// Recent analysed articles of a feed the detection looks at.
pub const WINDOW: i64 = 50;
/// A block must occur in at least this many of them …
pub const MIN_ARTICLES: usize = 3;
/// … and in at least this share.
pub const MIN_SHARE: f64 = 0.25;

/// Elements that make up a block. Only the innermost ones count: a box with
/// several paragraphs yields one block per paragraph.
const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "section",
    "aside",
    "article",
    "header",
    "footer",
    "nav",
    "blockquote",
    "figure",
    "figcaption",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "table",
    "tr",
    "td",
    "th",
    "pre",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
];

/// Fingerprint of a block: hex of the first 8 bytes of a SHA-256 hash.
pub type Hash = String;

fn is_block(n: &NodeRef) -> bool {
    n.node_name()
        .is_some_and(|name| BLOCK_TAGS.contains(&name.to_ascii_lowercase().as_str()))
}

/// Innermost block elements: blocks without a block element inside.
fn leaf_blocks<'a>(doc: &'a Document) -> Vec<NodeRef<'a>> {
    doc.root()
        .descendants_it()
        .filter(|n| n.is_element() && is_block(n))
        .filter(|n| !n.descendants_it().any(|d| d.is_element() && is_block(&d)))
        .collect()
}

/// Fingerprint of one block, or None for blocks without text or images.
/// Case, whitespace and numbers (prices, dates, counters) do not matter.
fn fingerprint(n: &NodeRef) -> Option<Hash> {
    let text = collapse_ws(&n.text()).to_lowercase();
    let mut norm = String::with_capacity(text.len());
    let mut in_digits = false;
    for c in text.chars() {
        if c.is_numeric() {
            if !in_digits {
                norm.push('#');
            }
            in_digits = true;
        } else {
            norm.push(c);
            in_digits = false;
        }
    }
    let mut images: Vec<String> = n
        .descendants_it()
        .filter(|d| d.node_name().is_some_and(|t| t.eq_ignore_ascii_case("img")))
        .filter_map(|d| d.attr("src").map(|s| s.to_string()))
        .collect();
    images.sort();
    if norm.chars().filter(|c| c.is_alphanumeric()).count() < 3 && images.is_empty() {
        return None;
    }
    let mut h = Sha256::new();
    h.update(norm.as_bytes());
    for i in &images {
        h.update(b"\0");
        h.update(i.as_bytes());
    }
    let digest = h.finalize();
    Some(digest[..8].iter().map(|b| format!("{b:02x}")).collect())
}

/// Fingerprints of all blocks of an article, without duplicates.
pub fn block_hashes(html: &str) -> Vec<Hash> {
    let doc = Document::fragment(html);
    let mut seen = HashSet::new();
    leaf_blocks(&doc)
        .iter()
        .filter_map(fingerprint)
        .filter(|h| seen.insert(h.clone()))
        .collect()
}

/// Stored form of [`block_hashes`].
pub fn join(hashes: &[Hash]) -> String {
    hashes.join(" ")
}

pub fn split(stored: &str) -> impl Iterator<Item = &str> {
    stored.split_ascii_whitespace()
}

/// Fingerprints that occur in enough of the given articles (each entry: the
/// fingerprints of one article).
pub fn recurring<'a>(articles: impl IntoIterator<Item = Vec<&'a str>>) -> HashSet<Hash> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut total = 0usize;
    for hashes in articles {
        total += 1;
        for h in hashes.into_iter().collect::<HashSet<_>>() {
            *counts.entry(h).or_default() += 1;
        }
    }
    let need = MIN_ARTICLES.max((total as f64 * MIN_SHARE).ceil() as usize);
    counts
        .into_iter()
        .filter(|(_, n)| *n >= need)
        .map(|(h, _)| h.to_string())
        .collect()
}

/// Result of [`strip`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stripped {
    pub html: String,
    /// The removed blocks, in document order.
    pub removed_html: String,
    /// Plain text of each removed block.
    pub removed_text: Vec<String>,
}

/// Remove the blocks with these fingerprints. None if nothing matched, or if
/// nothing (no text, no image) would be left of the article.
pub fn strip(html: &str, remove: &HashSet<Hash>) -> Option<Stripped> {
    if remove.is_empty() {
        return None;
    }
    let doc = Document::fragment(html);
    let hits: Vec<NodeRef> = leaf_blocks(&doc)
        .into_iter()
        .filter(|n| fingerprint(n).is_some_and(|h| remove.contains(&h)))
        .collect();
    if hits.is_empty() {
        return None;
    }
    let removed_html: String = hits.iter().map(|n| n.html().to_string()).collect();
    let removed_text = hits
        .iter()
        .map(|n| html_to_text(&n.html()))
        .filter(|t| !t.is_empty())
        .collect();
    for n in &hits {
        // Containers left empty (the box around the removed paragraphs).
        let mut empty = *n;
        while let Some(p) = empty.parent() {
            if !p.is_element()
                || p.node_name()
                    .is_some_and(|t| t.eq_ignore_ascii_case("html"))
                || p.children_it(false)
                    .any(|c| c.id != empty.id && !is_blank(&c))
            {
                break;
            }
            empty = p;
        }
        empty.remove_from_parent();
    }
    let root = doc.root();
    let rest = root
        .first_element_child()
        .filter(|n| {
            n.node_name()
                .is_some_and(|t| t.eq_ignore_ascii_case("html"))
        })
        .unwrap_or(root);
    let left = rest.inner_html().to_string();
    let has_image = rest
        .descendants_it()
        .any(|d| d.node_name().is_some_and(|t| t.eq_ignore_ascii_case("img")));
    if html_to_text(&left).is_empty() && !has_image {
        return None;
    }
    Some(Stripped {
        html: left.trim().to_string(),
        removed_html,
        removed_text,
    })
}

/// Whitespace text, comments and empty `<br>`s.
fn is_blank(n: &NodeRef) -> bool {
    if n.is_comment() {
        return true;
    }
    if n.is_text() {
        return n.text().trim().is_empty();
    }
    n.node_name().is_some_and(|t| t.eq_ignore_ascii_case("br"))
}

/// Take the text of removed blocks out of a stored plain-text teaser. The
/// teaser may be cut off (`…`) inside the last removed block.
pub fn strip_summary(summary: &str, removed: &[String]) -> String {
    let mut s = summary.to_string();
    for t in removed {
        if let Some(i) = s.find(t.as_str()) {
            s.replace_range(i..i + t.len(), " ");
            continue;
        }
        // Cut-off tail: the teaser ends inside this block.
        let head: String = t.chars().take(24).collect();
        if head.chars().count() < 8 {
            continue;
        }
        if let Some(i) = s.find(head.as_str()) {
            let tail = s[i..].trim_end_matches('…').trim_end();
            if t.starts_with(tail) {
                s.truncate(i);
            }
        }
    }
    collapse_ws(&s)
}

/// Removal applied to a parsed entry before it is stored.
#[derive(Debug, Clone, Default)]
pub struct Cleaned {
    pub content_html: Option<String>,
    pub summary: String,
    pub boilerplate_html: Option<String>,
}

/// Clean an entry's content and teaser. `summary_html` is the HTML the teaser
/// was made from (feed summary or content).
pub fn clean_entry(
    content_html: Option<&str>,
    summary: &str,
    summary_html: Option<&str>,
    remove: &HashSet<Hash>,
) -> Option<Cleaned> {
    let content = content_html.and_then(|h| strip(h, remove));
    let teaser = summary_html.and_then(|h| strip(h, remove));
    if content.is_none() && teaser.is_none() {
        return None;
    }
    let summary = match (&teaser, &content) {
        (Some(t), _) => truncate(&html_to_text(&t.html), MAX_SUMMARY_CHARS),
        (None, Some(c)) => strip_summary(summary, &c.removed_text),
        (None, None) => summary.to_string(),
    };
    Some(Cleaned {
        content_html: content
            .as_ref()
            .map(|c| c.html.clone())
            .or_else(|| content_html.map(str::to_string)),
        summary,
        boilerplate_html: content.or(teaser).map(|c| c.removed_html),
    })
}

// ---------------------------------------------------------------------------
// Database side

/// Recurring fingerprints among the feed's last [`WINDOW`] analysed articles,
/// plus the fingerprints of entries about to be stored.
pub async fn detect(
    conn: &mut sqlx::SqliteConnection,
    feed_id: i64,
    incoming: &[Vec<Hash>],
) -> Result<HashSet<Hash>> {
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT block_hashes FROM articles
         WHERE feed_id = ? AND block_hashes IS NOT NULL
         ORDER BY id DESC LIMIT ?",
    )
    .bind(feed_id)
    .bind(WINDOW)
    .fetch_all(&mut *conn)
    .await?;
    Ok(recurring(
        incoming
            .iter()
            .map(|v| v.iter().map(String::as_str).collect())
            .chain(stored.iter().map(|s| split(s).collect())),
    ))
}

/// id, block_hashes, content_html, summary, boilerplate_html
type StoredRow = (i64, String, Option<String>, String, Option<String>);

/// Store the feed's recurring fingerprints and clean earlier articles that
/// contain fingerprints new to the set. Returns the number of articles changed.
pub async fn apply_to_feed(
    conn: &mut sqlx::SqliteConnection,
    feed_id: i64,
    set: &HashSet<Hash>,
) -> Result<usize> {
    let previous: Option<String> =
        sqlx::query_scalar("SELECT boilerplate_hashes FROM feeds WHERE id = ?")
            .bind(feed_id)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    let previous: HashSet<&str> = previous
        .as_deref()
        .map(|p| split(p).collect())
        .unwrap_or_default();
    let added: HashSet<&str> = set
        .iter()
        .map(String::as_str)
        .filter(|h| !previous.contains(h))
        .collect();
    let mut sorted: Vec<&str> = set.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    sqlx::query("UPDATE feeds SET boilerplate_hashes = ? WHERE id = ?")
        .bind(sorted.join(" "))
        .bind(feed_id)
        .execute(&mut *conn)
        .await?;
    if added.is_empty() {
        return Ok(0);
    }
    let rows: Vec<StoredRow> = sqlx::query_as(
        "SELECT id, block_hashes, content_html, summary, boilerplate_html FROM articles
         WHERE feed_id = ? AND block_hashes IS NOT NULL AND block_hashes <> ''",
    )
    .bind(feed_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut changed = 0;
    for (id, hashes, content, summary, earlier) in rows {
        if !split(&hashes).any(|h| added.contains(h)) {
            continue;
        }
        let Some(c) = content.as_deref().and_then(|h| strip(h, set)) else {
            continue;
        };
        sqlx::query(
            "UPDATE articles SET content_html = ?, summary = ?, boilerplate_html = ? WHERE id = ?",
        )
        .bind(&c.html)
        .bind(strip_summary(&summary, &c.removed_text))
        .bind(earlier.unwrap_or_default() + &c.removed_html)
        .bind(id)
        .execute(&mut *conn)
        .await?;
        changed += 1;
    }
    Ok(changed)
}

/// Whether the feed has the removal switched on.
pub async fn enabled(conn: &mut sqlx::SqliteConnection, feed_id: i64) -> Result<bool> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT strip_boilerplate FROM feeds WHERE id = ?")
            .bind(feed_id)
            .fetch_optional(&mut *conn)
            .await?
            .unwrap_or(false),
    )
}

/// Fingerprint articles stored before this feature (or with the switch off
/// while their feed's set changed) and clean them. Runs on poller ticks;
/// handles a limited number of articles per call.
pub async fn backfill(db: &Db) -> Result<usize> {
    const BATCH: i64 = 500;
    let rows: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.feed_id, a.content_html FROM articles a JOIN feeds f ON f.id = a.feed_id
         WHERE a.block_hashes IS NULL AND f.kind = 'rss'
         ORDER BY a.id DESC LIMIT ?",
    )
    .bind(BATCH)
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let hashed: Vec<(i64, i64, String)> = tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|(id, feed, html)| {
                (
                    id,
                    feed,
                    join(&html.as_deref().map(block_hashes).unwrap_or_default()),
                )
            })
            .collect()
    })
    .await?;
    let mut tx = db::begin_write(db).await?;
    let mut feeds = HashSet::new();
    for (id, feed, hashes) in &hashed {
        sqlx::query("UPDATE articles SET block_hashes = ? WHERE id = ? AND block_hashes IS NULL")
            .bind(hashes)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        feeds.insert(*feed);
    }
    for feed in feeds {
        refresh_feed(&mut tx, feed).await?;
    }
    tx.commit().await?;
    Ok(hashed.len())
}

/// Recompute a feed's recurring blocks and clean its articles (if enabled).
pub async fn refresh_feed(conn: &mut sqlx::SqliteConnection, feed_id: i64) -> Result<usize> {
    if !enabled(conn, feed_id).await? {
        return Ok(0);
    }
    let set = detect(conn, feed_id, &[]).await?;
    apply_to_feed(conn, feed_id, &set).await
}

/// The feed's current recurring fingerprints (for the full-text pass).
pub async fn current(db: &Db, feed_id: i64) -> Result<HashSet<Hash>> {
    let row: Option<(bool, Option<String>)> =
        sqlx::query_as("SELECT strip_boilerplate, boilerplate_hashes FROM feeds WHERE id = ?")
            .bind(feed_id)
            .fetch_optional(db)
            .await?;
    Ok(match row {
        Some((true, Some(h))) => split(&h).map(str::to_string).collect(),
        _ => HashSet::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AD: &str = r#"<div style="background:#fff8e6"><strong>Dir gefällt, was wir machen?</strong> Dann hilft uns ein Einkauf über unseren Amazon-Link.<br><a href="https://link.amazon/x">Amazon.de öffnen →</a></div>"#;
    const FOLLOW: &str = r#"<div><strong>Wo du uns folgen kannst:</strong> <a href="https://x.com/a">X</a><a href="https://bsky.app/a">Bluesky</a></div>"#;

    const TITLES: &[&str] = &[
        "Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Hotel",
    ];

    fn entry(n: usize) -> String {
        let t = TITLES[n];
        format!(
            r#"<div><img src="https://e.x/{n}.webp"></div>Teaser {t} with its own words.<p><strong>Zum Beitrag:</strong> <a href="https://e.x/{n}">Story {t}</a></p> {AD} {FOLLOW}"#
        )
    }

    #[test]
    fn finds_and_removes_recurring_boxes() {
        let hashes: Vec<Vec<Hash>> = (0..5).map(|n| block_hashes(&entry(n))).collect();
        let set = recurring(
            hashes
                .iter()
                .map(|v| v.iter().map(String::as_str).collect()),
        );
        assert_eq!(set.len(), 2, "{set:?}");
        let s = strip(&entry(7), &set).expect("stripped");
        assert!(!s.html.contains("Amazon"), "{}", s.html);
        assert!(!s.html.contains("folgen"), "{}", s.html);
        assert!(s.html.contains("Teaser Hotel"));
        assert!(s.html.contains("Story Hotel"));
        assert!(s.html.contains("7.webp"));
        assert!(s.removed_html.contains("Amazon"));
        assert_eq!(s.removed_text.len(), 2);
    }

    #[test]
    fn needs_enough_articles() {
        let hashes: Vec<Vec<Hash>> = (0..2).map(|n| block_hashes(&entry(n))).collect();
        let set = recurring(
            hashes
                .iter()
                .map(|v| v.iter().map(String::as_str).collect()),
        );
        assert!(set.is_empty());
    }

    #[test]
    fn numbers_do_not_matter() {
        let a = block_hashes("<p>Read 12 comments on our site</p>");
        let b = block_hashes("<p>Read 345 comments on our site</p>");
        assert_eq!(a, b);
    }

    #[test]
    fn keeps_article_that_would_be_empty() {
        let set: HashSet<Hash> = block_hashes("<p>Only this</p>").into_iter().collect();
        assert!(strip("<p>Only this</p>", &set).is_none());
    }

    #[test]
    fn removes_emptied_container() {
        let html = "<p>Story text here.</p><aside><p>Ad line one</p><p>Ad line two</p></aside>";
        let set: HashSet<Hash> = block_hashes("<p>Ad line one</p><p>Ad line two</p>")
            .into_iter()
            .collect();
        let s = strip(html, &set).unwrap();
        assert_eq!(s.html, "<p>Story text here.</p>");
    }

    #[test]
    fn summary_text_is_cleaned() {
        let removed = vec!["Dir gefällt, was wir machen? Dann hilft uns".to_string()];
        assert_eq!(
            strip_summary(
                "Story. Dir gefällt, was wir machen? Dann hilft uns",
                &removed
            ),
            "Story."
        );
        // Cut-off teaser ending inside the removed block.
        assert_eq!(
            strip_summary("Story. Dir gefällt, was wir mach…", &removed),
            "Story."
        );
    }
}
