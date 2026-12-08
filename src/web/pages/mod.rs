//! Server-rendered UI pages (askama + htmx).

use askama::Template;
use axum::{
    Form, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;

use super::{
    i18n::{Lang, referer_path},
    tr::Tr,
    views,
};
use crate::{
    app::AppState,
    db::{self, articles::ArticleRow, feeds::FeedOverview, topics::Topic},
    digest::{
        digest_title,
        doc::{RenderSection, render_sections},
    },
    error::{AppError, AppResult},
    opml,
    util::{ct_eq, random_token},
};

mod articles;
mod dashboard;
mod digests;
mod feeds;
mod push;
mod settings;
mod topics;

use articles::*;
use dashboard::*;
pub use digests::digest_atom;
use digests::*;
use feeds::*;
use push::*;
use settings::*;
use topics::*;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(dashboard))
        .route("/poll-all", post(poll_all))
        .route("/feeds", get(feeds_page).post(feed_add))
        .route("/feeds/import", post(feeds_import))
        .route("/feeds/export.opml", get(feeds_export))
        .route("/feeds/{id}", get(feed_edit).post(feed_update))
        .route("/feeds/{id}/refresh", post(feed_refresh))
        .route("/feeds/{id}/delete", post(feed_delete))
        .route("/filters", post(filter_add))
        .route("/filters/{id}/delete", post(filter_delete))
        .route("/topics", get(topics_page).post(topic_add))
        .route("/topics/fallback", post(fallback_rename))
        .route("/topics/{id}", post(topic_update))
        .route("/topics/{id}/delete", post(topic_delete))
        .route("/articles", get(articles_page))
        .route("/articles/mark-all-read", post(articles_mark_all_read))
        .route("/articles/{id}", get(article_page))
        .route("/articles/{id}/read", post(article_set_read))
        .route("/articles/{id}/star", post(article_set_star))
        .route("/articles/{id}/fulltext", post(article_fulltext))
        .route("/digests", get(digests_page))
        .route("/digests/{id}", get(digest_page))
        .route("/digests/{id}/delete", post(digest_delete))
        .route("/digests/{id}/feedback", post(digest_feedback))
        .route("/feedback/{id}/delete", post(feedback_delete))
        .route("/settings", get(settings_page).post(settings_save))
        .route("/settings/reader", post(settings_reader))
        .route("/settings/api", post(settings_api))
        .route("/api-digest/run", post(api_digest_run))
        .route("/settings/clients/revoke", post(client_revoke))
        .route("/settings/ack-all", post(ack_all))
        .route("/push/subscribe", post(push_subscribe))
        .route("/push/unsubscribe", post(push_unsubscribe))
        .route("/push/test", post(push_test))
        .route("/push/{id}/delete", post(push_delete))
}

// ---------------------------------------------------------------------------
// Helpers

fn render<T: Template>(t: &T) -> AppResult<Response> {
    Ok(Html(t.render().map_err(anyhow::Error::from)?).into_response())
}

fn is_htmx(h: &HeaderMap) -> bool {
    h.get("hx-request").is_some()
}

/// One-shot message passed via query string after a redirect.
#[derive(Debug, Default, Deserialize)]
pub struct Flash {
    ok: Option<String>,
    err: Option<String>,
}

pub(crate) fn redirect_ok(path: &str, msg: &str) -> Response {
    redirect_msg(path, "ok", msg)
}

pub(crate) fn redirect_err(path: &str, msg: &str) -> Response {
    redirect_msg(path, "err", msg)
}

fn redirect_msg(path: &str, kind: &str, msg: &str) -> Response {
    let q: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(kind, msg)
        .finish();
    // The query goes before a #fragment, else the browser drops it.
    let (path, frag) = match path.split_once('#') {
        Some((p, f)) => (p, format!("#{f}")),
        None => (path, String::new()),
    };
    let sep = if path.contains('?') { '&' } else { '?' };
    Redirect::to(&format!("{path}{sep}{q}{frag}")).into_response()
}

/// Local path to return to: explicit form value, else the Referer, else `fallback`.
fn back_path(explicit: Option<&str>, h: &HeaderMap, fallback: &str) -> String {
    explicit
        .map(str::to_string)
        .or_else(|| referer_path(h))
        .filter(|p| p.starts_with('/') && !p.starts_with("//") && !p.contains('\\'))
        .unwrap_or_else(|| fallback.to_string())
}

/// Parse an optional numeric form field ("" → None).
fn opt_id(s: &Option<String>) -> Option<i64> {
    s.as_deref().and_then(|v| v.trim().parse().ok())
}

fn valid_feed_url(raw: &str, lang: Lang) -> Result<String, String> {
    let u = url::Url::parse(raw.trim())
        .map_err(|_| lang.pick("Ungültige URL.", "Invalid URL.").to_string())?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(lang
            .pick(
                "Nur http- und https-Feeds werden unterstützt.",
                "Only http and https feeds are supported.",
            )
            .into());
    }
    Ok(u.to_string())
}

// ---------------------------------------------------------------------------
// View models

pub struct FeedVm {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub site_url: Option<String>,
    pub topic: Option<String>,
    pub enabled: bool,
    pub error_count: i64,
    pub last_error: Option<String>,
    pub last_fetched: String,
    pub last_success: String,
    pub open_count: i64,
    pub unread_count: i64,
    pub article_count: i64,
    pub delete_confirm: String,
}

impl FeedVm {
    fn from_overview(o: FeedOverview, now: i64, lang: Lang) -> Self {
        let f = o.feed;
        let name = f.display_name().to_string();
        Self {
            id: f.id,
            delete_confirm: match lang {
                Lang::De => format!("Feed „{name}“ und alle seine Artikel löschen?"),
                Lang::En => format!("Delete feed “{name}” and all its articles?"),
            },
            name,
            url: f.url.clone(),
            site_url: f.site_url.clone(),
            topic: o.topic_name,
            enabled: f.enabled,
            error_count: f.error_count,
            last_error: f.last_error.clone(),
            last_fetched: lang.opt_ago(f.last_fetched_at, now),
            last_success: lang.opt_ago(f.last_success_at, now),
            open_count: o.open_count,
            unread_count: o.unread_count,
            article_count: o.article_count,
        }
    }
}

async fn feed_vm(s: &AppState, id: i64, lang: Lang) -> AppResult<FeedVm> {
    let now = db::now();
    db::feeds::overview(&s.db)
        .await?
        .into_iter()
        .find(|o| o.feed.id == id)
        .map(|o| FeedVm::from_overview(o, now, lang))
        .ok_or(AppError::NotFound)
}

pub struct ArticleVm {
    pub id: i64,
    pub feed_id: i64,
    pub title: String,
    pub url: Option<String>,
    pub image: Option<String>,
    pub feed: String,
    pub summary: String,
    pub when: String,
    pub when_abs: String,
    pub status: String,
    pub reason: String,
    pub read: bool,
    pub starred: bool,
}

fn ack_reason(r: Option<&str>, filtered: bool, lang: Lang) -> String {
    if filtered {
        return lang.pick("gefiltert", "filtered").into();
    }
    match r {
        Some("batch") => "Digest",
        Some("auto_expired") => lang.pick("Auto-Quittierung", "auto-ack"),
        Some("initial_import") => lang.pick("Erstimport", "initial import"),
        Some("manual") => lang.pick("manuell quittiert", "acknowledged manually"),
        _ => "",
    }
    .to_string()
}

impl ArticleVm {
    fn from_row(a: ArticleRow, now: i64, lang: Lang) -> Self {
        let ts = a.published_at.unwrap_or(a.first_seen_at);
        Self {
            id: a.id,
            feed_id: a.feed_id,
            title: a.title,
            url: a.url,
            image: a.image_url,
            feed: a.feed_name,
            summary: crate::text::truncate(&a.summary, 240),
            when: lang.ago(ts, now),
            when_abs: lang.datetime(ts),
            reason: ack_reason(a.ack_reason.as_deref(), a.filtered_by.is_some(), lang),
            status: a.status,
            read: a.read_at.is_some(),
            starred: a.starred_at.is_some(),
        }
    }
}

#[derive(Template)]
#[template(path = "article_item.html")]
struct ArticleItem {
    t: &'static Tr,
    a: ArticleVm,
}
