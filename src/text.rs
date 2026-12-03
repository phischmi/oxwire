//! Text helpers: HTML → plain text, truncation, URL normalisation.

use url::Url;

/// Convert an HTML fragment to compact plain text.
///
/// Drops `<script>`, `<style>` and comment contents, turns block-level tags
/// into whitespace, decodes entities and collapses whitespace. Deliberately
/// simple: feed teasers are short and we only need readable text.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt..];
        if after.starts_with("<!--") {
            rest = after.find("-->").map(|i| &after[i + 3..]).unwrap_or("");
            continue;
        }
        let Some(gt) = after.find('>') else {
            // Not a tag: keep the literal '<'.
            out.push('<');
            rest = &after[1..];
            continue;
        };
        let tag = &after[1..gt];
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        rest = &after[gt + 1..];
        if (name == "script" || name == "style") && !tag.starts_with('/') {
            let close = format!("</{name}");
            let lower = rest.to_ascii_lowercase();
            rest = match lower.find(&close) {
                Some(i) => {
                    let r = &rest[i..];
                    r.find('>').map(|j| &r[j + 1..]).unwrap_or("")
                }
                None => "",
            };
            continue;
        }
        if is_block(&name) {
            out.push(' ');
        }
    }
    out.push_str(rest);
    let decoded = html_escape::decode_html_entities(&out);
    collapse_ws(&decoded)
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "br"
            | "div"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "td"
            | "th"
            | "table"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "figure"
            | "figcaption"
            | "hr"
            | "img"
            | "dd"
            | "dt"
    )
}

pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for c in s.chars() {
        // Treat NBSP and other unicode whitespace like spaces.
        if c.is_whitespace() || c == '\u{a0}' {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else if !c.is_control() {
            out.push(c);
            last_space = false;
        }
    }
    out.trim_end().to_string()
}

/// Truncate to at most `max` chars, preferably at a word boundary, adding `…`.
pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    let trimmed = match cut.rfind(' ') {
        Some(i) if i > cut.len() * 2 / 3 => &cut[..i],
        _ => cut.as_str(),
    };
    format!(
        "{}…",
        trimmed.trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ';')
    )
}

const TRACKING_PARAMS: &[&str] = &[
    "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "yclid", "_hsenc",
    "_hsmi", "wt_mc", "wt.mc_id", "ocid", "cmpid",
];

/// Normalise a link for de-duplication: lower-case scheme/host (done by
/// `url`), drop fragment, default port, tracking parameters and a trailing
/// slash. Returns the input unchanged if it is not an absolute URL.
pub fn normalize_url(raw: &str) -> String {
    let Ok(mut u) = Url::parse(raw.trim()) else {
        return raw.trim().to_string();
    };
    u.set_fragment(None);
    if u.scheme() == "http" || u.scheme() == "https" {
        // Treat http and https as the same resource.
        let _ = u.set_scheme("https");
        let _ = u.set_port(None);
    }
    let kept: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| {
            let k = k.to_ascii_lowercase();
            !k.starts_with("utm_") && !TRACKING_PARAMS.contains(&k.as_str())
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        u.set_query(None);
    } else {
        u.query_pairs_mut().clear().extend_pairs(kept);
    }
    let mut s = u.to_string();
    if u.query().is_none() && s.ends_with('/') && u.path() != "/" {
        s.pop();
    }
    if u.path() == "/" && u.query().is_none() {
        s = s.trim_end_matches('/').to_string();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html() {
        let s = html_to_text(
            "<p>Hallo&nbsp;<b>Welt</b> &amp; mehr</p><script>alert(1)</script><p>Zweiter<br/>Absatz</p><!-- x -->",
        );
        assert_eq!(s, "Hallo Welt & mehr Zweiter Absatz");
    }

    #[test]
    fn keeps_literal_lt() {
        assert_eq!(html_to_text("a < b"), "a < b");
    }

    #[test]
    fn truncates_at_word() {
        let s = truncate("Das ist ein ziemlich langer Satz mit vielen Wörtern", 20);
        assert!(s.ends_with('…'));
        assert!(s.chars().count() <= 20);
        assert_eq!(truncate("kurz", 10), "kurz");
    }

    #[test]
    fn normalizes_urls() {
        assert_eq!(
            normalize_url("HTTP://Example.COM:80/a/b/?utm_source=x&id=3#frag"),
            "https://example.com/a/b/?id=3"
        );
        assert_eq!(
            normalize_url("https://example.com/a/b/"),
            "https://example.com/a/b"
        );
        assert_eq!(normalize_url("https://example.com/"), "https://example.com");
        assert_eq!(
            normalize_url("https://example.com/x?fbclid=abc"),
            "https://example.com/x"
        );
        assert_eq!(normalize_url("not a url"), "not a url");
    }
}
