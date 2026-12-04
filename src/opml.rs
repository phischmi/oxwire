//! OPML import and export.

use anyhow::{Context, Result};
use quick_xml::{Reader, events::Event};

use crate::db::{self, Db};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpmlFeed {
    pub url: String,
    pub title: Option<String>,
    pub site_url: Option<String>,
    /// Innermost folder name (or `category` attribute).
    pub category: Option<String>,
}

/// Parse an OPML document into a flat list of feeds. Nested folders are
/// supported; the innermost folder becomes the feed's category.
pub fn parse(xml: &str) -> Result<Vec<OpmlFeed>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut feeds = Vec::new();
    // Stack of open <outline> elements: Some(folder name) or None for feed nodes.
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut saw_opml = false;

    loop {
        let ev = reader.read_event().context("invalid OPML/XML")?;
        let (e, is_empty) = match &ev {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(e) => {
                if e.local_name().as_ref().eq_ignore_ascii_case("outline") {
                    stack.pop();
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let name = e.local_name();
        if name.as_ref().eq_ignore_ascii_case("opml") {
            saw_opml = true;
            continue;
        }
        if !name.as_ref().eq_ignore_ascii_case("outline") {
            continue;
        }
        let mut attrs = std::collections::HashMap::new();
        for a in e.attributes().flatten() {
            let key = a.key.local_name().as_ref().to_ascii_lowercase();
            if let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                let v = v.trim().to_string();
                if !v.is_empty() {
                    attrs.insert(key, v);
                }
            }
        }
        let label = attrs.get("title").or_else(|| attrs.get("text")).cloned();
        if let Some(url) = attrs.get("xmlurl").cloned() {
            let folder = stack.iter().rev().find_map(|s| s.clone());
            let category = folder.or_else(|| {
                attrs.get("category").and_then(|c| {
                    c.split(',')
                        .map(|p| p.trim().trim_matches('/').to_string())
                        .find(|p| !p.is_empty())
                })
            });
            feeds.push(OpmlFeed {
                url,
                title: label,
                site_url: attrs.get("htmlurl").cloned(),
                category,
            });
            if !is_empty {
                stack.push(None);
            }
        } else if !is_empty {
            stack.push(label);
        }
    }
    anyhow::ensure!(saw_opml, "no <opml> root element found");
    Ok(feeds)
}

#[derive(Debug, Default, Clone)]
pub struct ImportReport {
    pub added: usize,
    pub existing: usize,
    pub invalid: usize,
    pub with_topic: usize,
    pub topics_created: usize,
}

/// Import feeds. Categories matching a topic name become the default topic;
/// with `create_topics` missing topics are created.
pub async fn import(db: &Db, xml: &str, create_topics: bool) -> Result<ImportReport> {
    let feeds = parse(xml)?;
    let fallback = db::topics::fallback_name(db).await?;
    let mut report = ImportReport::default();
    for f in feeds {
        let Ok(u) = url::Url::parse(&f.url) else {
            report.invalid += 1;
            continue;
        };
        if !matches!(u.scheme(), "http" | "https") {
            report.invalid += 1;
            continue;
        }
        let mut topic_id = None;
        if let Some(cat) = f
            .category
            .as_deref()
            .filter(|c| !db::topics::is_reserved(c, &fallback))
        {
            topic_id = match db::topics::find_by_name(db, cat).await? {
                Some(t) => Some(t.id),
                None if create_topics => {
                    report.topics_created += 1;
                    Some(db::topics::create(db, cat, "", 100).await?)
                }
                None => None,
            };
        }
        let created = db::feeds::create(
            db,
            &db::feeds::NewFeed {
                url: u.to_string(),
                custom_title: f.title.clone(),
                site_url: f.site_url.clone(),
                default_topic_id: topic_id,
            },
        )
        .await?;
        match created {
            Some(_) => {
                report.added += 1;
                if topic_id.is_some() {
                    report.with_topic += 1;
                }
            }
            None => report.existing += 1,
        }
    }
    Ok(report)
}

fn esc(s: &str) -> String {
    html_escape::encode_double_quoted_attribute(s).into_owned()
}

/// Export all feeds, grouped into folders by default topic.
pub async fn export(db: &Db) -> Result<String> {
    let feeds = db::feeds::list(db).await?;
    let topics = db::topics::list(db).await?;
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"2.0\">\n  <head>\n    <title>oxwire feeds</title>\n",
    );
    out.push_str(&format!(
        "    <dateCreated>{}</dateCreated>\n  </head>\n  <body>\n",
        chrono::Utc::now().to_rfc2822()
    ));
    let line = |f: &db::feeds::Feed, indent: &str| {
        let mut s = format!(
            "{indent}<outline type=\"rss\" text=\"{0}\" title=\"{0}\" xmlUrl=\"{1}\"",
            esc(f.display_name()),
            esc(&f.url)
        );
        if let Some(h) = &f.site_url {
            s.push_str(&format!(" htmlUrl=\"{}\"", esc(h)));
        }
        s.push_str("/>\n");
        s
    };
    for t in &topics {
        let in_topic: Vec<_> = feeds
            .iter()
            .filter(|f| f.default_topic_id == Some(t.id))
            .collect();
        if in_topic.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "    <outline text=\"{0}\" title=\"{0}\">\n",
            esc(&t.name)
        ));
        for f in in_topic {
            out.push_str(&line(f, "      "));
        }
        out.push_str("    </outline>\n");
    }
    for f in feeds.iter().filter(|f| f.default_topic_id.is_none()) {
        out.push_str(&line(f, "    "));
    }
    out.push_str("  </body>\n</opml>\n");
    Ok(out)
}
