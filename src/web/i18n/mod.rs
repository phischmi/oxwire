//! UI language, chosen via cookie or Accept-Language. Every language is one
//! file with a complete [`Tr`] table, so a missing text is a compile error. To
//! add one: copy `en.rs`, translate it, and add a variant to [`Lang`].

mod de;
mod en;
mod tr;

use std::convert::Infallible;

use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, HeaderValue, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{DateTime, TimeZone, Utc};

pub use tr::{Kb, Tr};

impl Tr {
    /// The keyboard shortcut help texts (`static/app.js`) as a JSON object,
    /// safe to embed in a `<script>` block.
    pub fn kb_json(&self) -> String {
        serde_json::to_string(&self.kb)
            .unwrap_or_default()
            .replace('<', "\\u003c")
    }
}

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

    /// The texts of this language. Templates get it as `t`: `{{ t.nav_feeds }}`.
    pub fn tr(self) -> &'static Tr {
        match self {
            Lang::De => &de::TR,
            Lang::En => &en::TR,
        }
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
        local.format(self.tr().format_datetime).to_string()
    }

    pub fn opt_datetime(self, ts: Option<i64>) -> String {
        ts.map(|t| self.datetime(t)).unwrap_or_else(|| "–".into())
    }

    /// "vor 5 Min." / "5 min ago"
    pub fn ago(self, ts: i64, now: i64) -> String {
        let d = now - ts;
        match d {
            ..0 => self.tr().ago_future.into(),
            0..60 => self.tr().ago_now.into(),
            60..3600 => (self.tr().ago_minutes)(d / 60),
            3600..86_400 => (self.tr().ago_hours)(d / 3600),
            _ => (self.tr().ago_days)(d / 86_400),
        }
    }

    pub fn opt_ago(self, ts: Option<i64>, now: i64) -> String {
        ts.map(|t| self.ago(t, now))
            .unwrap_or_else(|| self.tr().ago_never.into())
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

    /// Every text `static/app.js` asks for with `tr("…")` is in [`Kb`].
    #[test]
    fn keyboard_help_is_complete() {
        let js = include_str!("../../../static/app.js");
        let kb: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&Lang::En.tr().kb_json()).unwrap();
        let used: Vec<&str> = js
            .match_indices("tr(\"")
            .filter_map(|(i, p)| js[i + p.len()..].split('"').next())
            .collect();
        assert!(used.len() > 10, "no tr(\"…\") calls found in app.js");
        for k in used {
            assert!(kb.contains_key(k), "app.js uses tr(\"{k}\"), not in Kb");
        }
    }

    #[test]
    fn ago_formats() {
        assert_eq!(Lang::De.ago(100, 110), "gerade eben");
        assert_eq!(Lang::De.ago(0, 7200), "vor 2 Std.");
        assert_eq!(Lang::En.ago(0, 3 * 86_400), "3 days ago");
    }
}
