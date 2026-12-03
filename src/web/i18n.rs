//! UI language: German or English, chosen via cookie or Accept-Language.

use std::convert::Infallible;

use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, HeaderValue, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{DateTime, TimeZone, Utc};

use super::tr::{DE, EN, Tr};

pub const COOKIE: &str = "oxwire_lang";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    De,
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

    pub fn t(self) -> &'static Tr {
        match self {
            Lang::De => &DE,
            Lang::En => &EN,
        }
    }

    /// Pick one of two literal texts.
    pub fn pick<'a>(self, de: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::De => de,
            Lang::En => en,
        }
    }

    /// Cookie first, then the browser's preference, else German.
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
        local
            .format(self.pick("%d.%m.%Y, %H:%M", "%Y-%m-%d %H:%M"))
            .to_string()
    }

    pub fn opt_datetime(self, ts: Option<i64>) -> String {
        ts.map(|t| self.datetime(t)).unwrap_or_else(|| "–".into())
    }

    /// "vor 5 Min." / "5 min ago"
    pub fn ago(self, ts: i64, now: i64) -> String {
        let d = now - ts;
        match (self, d) {
            (Lang::De, ..0) => "in der Zukunft".into(),
            (Lang::En, ..0) => "in the future".into(),
            (Lang::De, 0..60) => "gerade eben".into(),
            (Lang::En, 0..60) => "just now".into(),
            (Lang::De, 60..3600) => format!("vor {} Min.", d / 60),
            (Lang::En, 60..3600) => format!("{} min ago", d / 60),
            (Lang::De, 3600..86_400) => format!("vor {} Std.", d / 3600),
            (Lang::En, 3600..86_400) => format!("{} h ago", d / 3600),
            (Lang::De, 86_400..172_800) => "vor 1 Tag".into(),
            (Lang::En, 86_400..172_800) => "1 day ago".into(),
            (Lang::De, _) => format!("vor {} Tagen", d / 86_400),
            (Lang::En, _) => format!("{} days ago", d / 86_400),
        }
    }

    pub fn opt_ago(self, ts: Option<i64>, now: i64) -> String {
        ts.map(|t| self.ago(t, now))
            .unwrap_or_else(|| self.pick("nie", "never").into())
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

    #[test]
    fn ago_formats() {
        assert_eq!(Lang::De.ago(100, 110), "gerade eben");
        assert_eq!(Lang::De.ago(0, 7200), "vor 2 Std.");
        assert_eq!(Lang::En.ago(0, 3 * 86_400), "3 days ago");
    }
}
