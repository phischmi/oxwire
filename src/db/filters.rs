//! Keyword filter rules (see migrations/0004).
//!
//! A *block* rule removes articles that match one of its terms. A *keep*
//! rule turns the scope around: once a feed (or all feeds) has keep rules,
//! only articles matching at least one of them stay. Removed articles are
//! acknowledged (left out of digests), marked read (hidden in reader apps)
//! and remember the rule in `filtered_by`.
//!
//! Terms are comma-separated and match whole words, case-insensitively.
//! A `*` at the start or end allows longer words: `fußball*` also matches
//! „Fußballspiel“. URL rules match plain substrings.

use anyhow::Result;
use serde::Serialize;

use super::{Db, now};

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Rule {
    pub id: i64,
    pub feed_id: Option<i64>,
    /// "block" | "keep"
    pub mode: String,
    /// "title" | "text" (title + teaser) | "url"
    pub field: String,
    pub terms: String,
}

/// Rule with display data for the UI.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RuleRow {
    #[sqlx(flatten)]
    pub rule: Rule,
    pub feed_name: Option<String>,
    pub hits: i64,
}

/// Article fields a rule looks at.
pub struct Candidate<'a> {
    pub feed_id: i64,
    pub title: &'a str,
    pub summary: &'a str,
    pub url: Option<&'a str>,
}

/// All rules, ready for matching.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    rules: Vec<Prepared>,
}

#[derive(Debug, Clone)]
struct Prepared {
    id: i64,
    feed_id: Option<i64>,
    keep: bool,
    field: Field,
    terms: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Text,
    Url,
}

/// Split the user's input into lower-case terms.
pub fn parse_terms(raw: &str) -> Vec<String> {
    raw.split([',', '\n', ';'])
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.trim_matches('*').is_empty())
        .collect()
}

/// Whole-word match; `*` at either end of the term allows more letters there.
fn matches_word(hay: &str, term: &str) -> bool {
    let (open_start, t) = match term.strip_prefix('*') {
        Some(rest) => (true, rest),
        None => (false, term),
    };
    let (open_end, t) = match t.strip_suffix('*') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    if t.is_empty() {
        return false;
    }
    hay.match_indices(t).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + t.len()..].chars().next();
        (open_start || before.is_none_or(|c| !c.is_alphanumeric()))
            && (open_end || after.is_none_or(|c| !c.is_alphanumeric()))
    })
}

impl Prepared {
    fn applies_to(&self, feed_id: i64) -> bool {
        self.feed_id.is_none_or(|f| f == feed_id)
    }

    fn matches(&self, a: &Candidate) -> bool {
        match self.field {
            Field::Url => {
                let url = a.url.unwrap_or_default().to_lowercase();
                self.terms.iter().any(|t| url.contains(t.trim_matches('*')))
            }
            Field::Title | Field::Text => {
                let mut hay = a.title.to_lowercase();
                if self.field == Field::Text {
                    hay.push('\n');
                    hay.push_str(&a.summary.to_lowercase());
                }
                self.terms.iter().any(|t| matches_word(&hay, t))
            }
        }
    }
}

impl Rules {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self {
            rules: rules
                .into_iter()
                .map(|r| Prepared {
                    id: r.id,
                    feed_id: r.feed_id,
                    keep: r.mode == "keep",
                    field: match r.field.as_str() {
                        "title" => Field::Title,
                        "url" => Field::Url,
                        _ => Field::Text,
                    },
                    terms: parse_terms(&r.terms),
                })
                .filter(|r| !r.terms.is_empty())
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The rule that removes this article, if any.
    pub fn verdict(&self, a: &Candidate) -> Option<i64> {
        let mut first_keep = None;
        let mut kept = false;
        for r in self.rules.iter().filter(|r| r.applies_to(a.feed_id)) {
            if r.keep {
                first_keep.get_or_insert(r.id);
                kept = kept || r.matches(a);
            } else if r.matches(a) {
                return Some(r.id);
            }
        }
        if kept { None } else { first_keep }
    }
}

pub async fn load(db: &Db) -> Result<Rules> {
    let rules: Vec<Rule> =
        sqlx::query_as("SELECT id, feed_id, mode, field, terms FROM filter_rules ORDER BY id")
            .fetch_all(db)
            .await?;
    Ok(Rules::new(rules))
}

pub async fn list(db: &Db) -> Result<Vec<RuleRow>> {
    Ok(sqlx::query_as(
        "SELECT r.id, r.feed_id, r.mode, r.field, r.terms,
                coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name,
                (SELECT count(*) FROM articles a WHERE a.filtered_by = r.id) AS hits
         FROM filter_rules r LEFT JOIN feeds f ON f.id = r.feed_id
         ORDER BY r.feed_id IS NOT NULL, feed_name, r.id",
    )
    .fetch_all(db)
    .await?)
}

pub async fn create(
    db: &Db,
    feed_id: Option<i64>,
    mode: &str,
    field: &str,
    terms: &str,
) -> Result<i64> {
    let mode = if mode == "keep" { "keep" } else { "block" };
    let field = match field {
        "title" | "url" => field,
        _ => "text",
    };
    let terms = parse_terms(terms).join(", ");
    Ok(sqlx::query_scalar(
        "INSERT INTO filter_rules (feed_id, mode, field, terms, created_at)
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(feed_id)
    .bind(mode)
    .bind(field)
    .bind(terms)
    .bind(now())
    .fetch_one(db)
    .await?)
}

/// Delete a rule. Articles it removed stay acknowledged/read.
pub async fn delete(db: &Db, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM filter_rules WHERE id = ?")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct OpenRow {
    id: i64,
    feed_id: i64,
    title: String,
    summary: String,
    url: Option<String>,
}

/// Apply the rules to articles that are still pending or unread. Returns the
/// number of articles removed.
pub async fn apply_existing(db: &Db, rules: &Rules) -> Result<usize> {
    if rules.is_empty() {
        return Ok(0);
    }
    let rows: Vec<OpenRow> = sqlx::query_as(
        "SELECT id, feed_id, title, summary, url FROM articles
         WHERE filtered_by IS NULL AND (status = 'open' OR read_at IS NULL)
           AND feed_id IN (SELECT id FROM feeds WHERE kind = 'rss')",
    )
    .fetch_all(db)
    .await?;
    let hits: Vec<(i64, i64)> = rows
        .iter()
        .filter_map(|r| {
            rules
                .verdict(&Candidate {
                    feed_id: r.feed_id,
                    title: &r.title,
                    summary: &r.summary,
                    url: r.url.as_deref(),
                })
                .map(|rule| (r.id, rule))
        })
        .collect();
    if hits.is_empty() {
        return Ok(0);
    }
    let t = now();
    let mut tx = super::begin_write(db).await?;
    for (id, rule) in &hits {
        sqlx::query(
            "UPDATE articles SET filtered_by = ?1, read_at = coalesce(read_at, ?2),
                    status = 'acked', acked_at = coalesce(acked_at, ?2),
                    ack_reason = coalesce(ack_reason, 'manual')
             WHERE id = ?3",
        )
        .bind(rule)
        .bind(t)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(hits.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: i64, feed_id: Option<i64>, mode: &str, field: &str, terms: &str) -> Rule {
        Rule {
            id,
            feed_id,
            mode: mode.into(),
            field: field.into(),
            terms: terms.into(),
        }
    }

    fn cand<'a>(feed_id: i64, title: &'a str, summary: &'a str) -> Candidate<'a> {
        Candidate {
            feed_id,
            title,
            summary,
            url: Some("https://news.example/sport/fussball/123"),
        }
    }

    #[test]
    fn whole_words_and_wildcards() {
        assert!(matches_word("die ki von morgen", "ki"));
        assert!(!matches_word("kinder spielen", "ki"));
        assert!(matches_word("kinder spielen", "ki*"));
        assert!(matches_word("das fußballspiel", "fußball*"));
        assert!(matches_word("bundesliga-fußball", "*fußball"));
        assert!(matches_word("formel 1: rennen", "formel 1"));
        assert!(!matches_word("formel 12", "formel 1"));
        assert!(!matches_word("x", "*"));
    }

    #[test]
    fn terms_are_normalised() {
        assert_eq!(
            parse_terms(" Fußball*, ,Formel 1;Tennis\n*"),
            vec!["fußball*", "formel 1", "tennis"]
        );
    }

    #[test]
    fn block_and_keep() {
        let rules = Rules::new(vec![
            rule(1, None, "block", "title", "Anzeige, Sponsored"),
            rule(2, Some(7), "keep", "text", "Rust, Linux"),
            rule(3, Some(8), "block", "url", "/sport/"),
            rule(4, Some(7), "keep", "title", "Release"),
        ]);
        // Global block rule, any feed, case-insensitive.
        assert_eq!(rules.verdict(&cand(5, "ANZEIGE: Kaufen!", "")), Some(1));
        assert_eq!(rules.verdict(&cand(5, "Normal", "Anzeige im Text")), None);
        // Keep rules on feed 7: one match is enough, in title or teaser.
        assert_eq!(rules.verdict(&cand(7, "Neu", "Ein Linux-Kernel")), None);
        assert_eq!(rules.verdict(&cand(7, "Neues Release", "")), None);
        assert_eq!(rules.verdict(&cand(7, "Wetter", "Sonne")), Some(2));
        // Block beats keep.
        assert_eq!(rules.verdict(&cand(7, "Anzeige: Rust", "")), Some(1));
        // URL rule only for feed 8.
        assert_eq!(rules.verdict(&cand(8, "Tor!", "")), Some(3));
        assert_eq!(rules.verdict(&cand(9, "Tor!", "")), None);
    }
}
