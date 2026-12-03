//! View helpers: time formatting and safe Markdown rendering.

use std::sync::OnceLock;

use pulldown_cmark::{Event, Options, Parser, Tag, html};

static TZ: OnceLock<chrono_tz::Tz> = OnceLock::new();

pub fn set_timezone(tz: chrono_tz::Tz) {
    let _ = TZ.set(tz);
}

pub fn tz() -> chrono_tz::Tz {
    *TZ.get().unwrap_or(&chrono_tz::Europe::Berlin)
}

fn safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with('/')
        || lower.starts_with('#')
}

/// Render Markdown to HTML. Raw HTML is escaped (digest text is derived from
/// untrusted feed content), and only http(s)/mailto links are kept.
pub fn markdown(src: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let events = Parser::new_ext(src, opts).map(|ev| match ev {
        Event::Html(h) | Event::InlineHtml(h) => Event::Text(h),
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) if !safe_url(&dest_url) => Event::Start(Tag::Link {
            link_type,
            dest_url: "#".into(),
            title,
            id,
        }),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) if !safe_url(&dest_url) => Event::Start(Tag::Image {
            link_type,
            dest_url: "#".into(),
            title,
            id,
        }),
        other => other,
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}

/// First characters of a Markdown text as plain preview.
pub fn preview(src: &str, max: usize) -> String {
    let plain: String = Parser::new(src)
        .filter_map(|ev| match ev {
            Event::Text(t) | Event::Code(t) => Some(t.into_string()),
            Event::SoftBreak | Event::HardBreak => Some(" ".into()),
            Event::End(pulldown_cmark::TagEnd::Heading(_)) => Some(": ".into()),
            Event::End(
                pulldown_cmark::TagEnd::Paragraph
                | pulldown_cmark::TagEnd::Item
                | pulldown_cmark::TagEnd::TableCell,
            ) => Some(" ".into()),
            _ => None,
        })
        .collect();
    crate::text::truncate(&crate::text::collapse_ws(&plain), max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_is_sanitized() {
        let h = markdown(
            "# Hi\n<script>alert(1)</script>\n[x](javascript:alert(1)) [y](https://ok.example)",
        );
        assert!(!h.contains("<script>"));
        assert!(h.contains("&lt;script&gt;"));
        assert!(!h.contains("javascript:"));
        assert!(h.contains("href=\"https://ok.example\""));
    }

    #[test]
    fn preview_is_plain() {
        assert_eq!(
            preview("## Politik\n- **A** ([x](https://e.x))\n- B", 100),
            "Politik: A (x) B"
        );
    }
}
