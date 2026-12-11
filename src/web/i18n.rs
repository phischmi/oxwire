//! UI language, chosen via cookie or Accept-Language. The texts live in
//! `locales/*.yml` and are compiled in by rust-i18n.

use std::{borrow::Cow, convert::Infallible};

use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, HeaderValue, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{DateTime, TimeZone, Utc};

use super::tr::Tr;

pub const COOKIE: &str = "oxwire_lang";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    De,
    #[default]
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::De => "de",
            Lang::En => "en",
        }
    }

    /// Short label for the switch button.
    pub fn label(self) -> &'static str {
        match self {
            Lang::De => "DE",
            Lang::En => "EN",
        }
    }

    pub fn other(self) -> Lang {
        match self {
            Lang::De => Lang::En,
            Lang::En => Lang::De,
        }
    }

    pub fn parse(s: &str) -> Option<Lang> {
        let s = s.trim().to_ascii_lowercase();
        if s.starts_with("de") {
            Some(Lang::De)
        } else if s.starts_with("en") {
            Some(Lang::En)
        } else {
            None
        }
    }

    /// Text for a key in `locales/<code>.yml`. A missing key falls back to
    /// English and then to the key itself; the `locales_complete` test catches both.
    pub fn t(self, key: &'static str) -> &'static str {
        match crate::_rust_i18n_try_translate(self.code(), key) {
            Some(Cow::Borrowed(s)) => s,
            _ => key,
        }
    }

    /// Text with `%{name}` placeholders filled in.
    pub fn tf(self, key: &'static str, args: &[(&str, &(dyn std::fmt::Display + Sync))]) -> String {
        let mut s = self.t(key).to_string();
        for (name, value) in args {
            s = s.replace(&format!("%{{{name}}}"), &value.to_string());
        }
        s
    }

    /// `<key>.one` for 1, else `<key>.other`; `%{count}` is filled in.
    pub fn plural(self, key: &'static str, count: i64) -> String {
        let form = if count == 1 { "one" } else { "other" };
        let k: &'static str =
            match crate::_rust_i18n_try_translate(self.code(), format!("{key}.{form}")) {
                Some(Cow::Borrowed(s)) => s,
                _ => key,
            };
        k.replace("%{count}", &count.to_string())
    }

    /// String table for the templates: `{{ t.get("key") }}`.
    pub fn tr(self) -> Tr {
        Tr(self)
    }

    /// Cookie first, then the browser's preference, else English.
    pub fn from_headers(h: &HeaderMap) -> Lang {
        let cookie = h
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|kv| kv.trim().split_once('='))
            .find(|(k, _)| *k == COOKIE)
            .and_then(|(_, v)| Lang::parse(v));
        cookie
            .or_else(|| {
                h.get(header::ACCEPT_LANGUAGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(from_accept_language)
            })
            .unwrap_or_default()
    }

    /// "03.12.2026, 13:45" / "2026-12-03 13:45"
    pub fn datetime(self, ts: i64) -> String {
        let dt: DateTime<Utc> = DateTime::from_timestamp(ts, 0).unwrap_or_default();
        let local = super::views::tz().from_utc_datetime(&dt.naive_utc());
        local.format(self.t("format.datetime")).to_string()
    }

    pub fn opt_datetime(self, ts: Option<i64>) -> String {
        ts.map(|t| self.datetime(t)).unwrap_or_else(|| "–".into())
    }

    /// "vor 5 Min." / "5 min ago"
    pub fn ago(self, ts: i64, now: i64) -> String {
        let d = now - ts;
        match d {
            ..0 => self.t("ago.future").into(),
            0..60 => self.t("ago.now").into(),
            60..3600 => self.plural("ago.minutes", d / 60),
            3600..86_400 => self.plural("ago.hours", d / 3600),
            _ => self.plural("ago.days", d / 86_400),
        }
    }

    pub fn opt_ago(self, ts: Option<i64>, now: i64) -> String {
        ts.map(|t| self.ago(t, now))
            .unwrap_or_else(|| self.t("ago.never").into())
    }
}

/// First supported language in an Accept-Language header, honouring q-values.
fn from_accept_language(v: &str) -> Option<Lang> {
    let mut best: Option<(f32, usize, Lang)> = None;
    for (i, part) in v.split(',').enumerate() {
        let mut it = part.split(';');
        let tag = it.next().unwrap_or("");
        let q = it
            .find_map(|p| p.trim().strip_prefix("q="))
            .and_then(|q| q.parse::<f32>().ok())
            .unwrap_or(1.0);
        if let Some(lang) = Lang::parse(tag)
            && q > 0.0
            && best.is_none_or(|(bq, bi, _)| q > bq || (q == bq && i < bi))
        {
            best = Some((q, i, lang));
        }
    }
    best.map(|(_, _, l)| l)
}

impl<S: Send + Sync> FromRequestParts<S> for Lang {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Lang::from_headers(&parts.headers))
    }
}

/// Same-origin path of the Referer, for "go back to where you were".
pub fn referer_path(h: &HeaderMap) -> Option<String> {
    let r = url::Url::parse(h.get(header::REFERER)?.to_str().ok()?).ok()?;
    let host = h.get(header::HOST)?.to_str().ok()?;
    let r_host = match r.port() {
        Some(p) => format!("{}:{p}", r.host_str()?),
        None => r.host_str()?.to_string(),
    };
    if r_host != host {
        return None;
    }
    let mut p = r.path().to_string();
    if let Some(q) = r.query() {
        p.push('?');
        p.push_str(q);
    }
    Some(p)
}

/// `GET /lang/{code}`: remember the choice and go back.
pub async fn switch(
    axum::extract::Path(code): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    let lang = Lang::parse(&code).unwrap_or_default();
    let back = referer_path(&headers)
        .filter(|p| !p.starts_with("/lang/"))
        .unwrap_or_else(|| "/".into());
    let mut resp = Redirect::to(&back).into_response();
    let cookie = format!(
        "{COOKIE}={}; Path=/; Max-Age=31536000; SameSite=Lax; HttpOnly",
        lang.code()
    );
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_language() {
        assert_eq!(
            from_accept_language("en-US,en;q=0.9,de;q=0.8"),
            Some(Lang::En)
        );
        assert_eq!(
            from_accept_language("fr-FR, de;q=0.7, en;q=0.5"),
            Some(Lang::De)
        );
        assert_eq!(from_accept_language("en;q=0.4, de-AT"), Some(Lang::De));
        assert_eq!(from_accept_language("fr"), None);
    }

    #[test]
    fn cookie_wins() {
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT_LANGUAGE, "de-DE".parse().unwrap());
        h.insert(header::COOKIE, "x=1; oxwire_lang=en".parse().unwrap());
        assert_eq!(Lang::from_headers(&h), Lang::En);
    }

    fn messages(locale: &str) -> std::collections::BTreeMap<String, String> {
        crate::_rust_i18n_backend()
            .messages_for_locale(locale)
            .unwrap_or_default()
            .into_iter()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .filter(|(k, _)| k != "_version")
            .collect()
    }

    fn placeholders(s: &str) -> Vec<&str> {
        let mut v: Vec<&str> = s
            .match_indices("%{")
            .filter_map(|(i, _)| s[i..].find('}').map(|e| &s[i..i + e + 1]))
            .collect();
        v.sort();
        v
    }

    /// Keys the code asks for: `.t("…")`, `.tf("…"`, `.plural("…"`,
    /// `t.get("…")` and `tr("…")` in app.js (as `kb.…`).
    fn used_keys() -> std::collections::BTreeSet<String> {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
        fn quoted_after<'a>(text: &'a str, pat: &str) -> Vec<&'a str> {
            text.match_indices(pat)
                // `t.get(` only as a whole word, not `st.get(` or `map.get(`.
                .filter(|(i, _)| {
                    !pat.starts_with('t')
                        || !text[..*i]
                            .ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.')
                })
                .filter_map(|(i, _)| {
                    // rustfmt may put the key on the next line.
                    let rest = text[i + pat.len()..].trim_start().strip_prefix('"')?;
                    let key = &rest[..rest.find('"')?];
                    let ok = !key.is_empty()
                        && key.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.'
                        });
                    ok.then_some(key)
                })
                .collect()
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        walk(&root.join("templates"), &mut files);
        let mut keys = std::collections::BTreeSet::new();
        for f in files {
            // Comments may show examples, not real keys.
            let text: String = std::fs::read_to_string(&f)
                .unwrap()
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            for pat in [".t(", ".tf(", "t.get("] {
                keys.extend(quoted_after(&text, pat).into_iter().map(String::from));
            }
            for k in quoted_after(&text, ".plural(") {
                keys.insert(format!("{k}.one"));
                keys.insert(format!("{k}.other"));
            }
        }
        let js = std::fs::read_to_string(root.join("static/app.js")).unwrap();
        keys.extend(
            quoted_after(&js, "tr(")
                .into_iter()
                .map(|k| format!("kb.{k}")),
        );
        keys
    }

    #[test]
    fn locales_complete() {
        let en = messages("en");
        assert!(en.len() > 300, "locales not loaded");
        for lang in [Lang::De, Lang::En] {
            let m = messages(lang.code());
            let missing: Vec<_> = en.keys().filter(|k| !m.contains_key(*k)).collect();
            let extra: Vec<_> = m.keys().filter(|k| !en.contains_key(*k)).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "{}: missing {missing:?}, extra {extra:?}",
                lang.code()
            );
            for (k, v) in &m {
                assert_eq!(
                    placeholders(v),
                    placeholders(&en[k]),
                    "placeholders of {k} in {}",
                    lang.code()
                );
            }
        }
        let used = used_keys();
        let undefined: Vec<_> = used.iter().filter(|k| !en.contains_key(*k)).collect();
        assert!(
            undefined.is_empty(),
            "keys used but not in locales/: {undefined:?}"
        );
        let unused: Vec<_> = en.keys().filter(|k| !used.contains(*k)).collect();
        assert!(
            unused.is_empty(),
            "keys in locales/ that nothing uses: {unused:?}"
        );
    }

    #[test]
    fn ago_formats() {
        assert_eq!(Lang::De.ago(100, 110), "gerade eben");
        assert_eq!(Lang::De.ago(0, 7200), "vor 2 Std.");
        assert_eq!(Lang::En.ago(0, 3 * 86_400), "3 days ago");
    }
}
