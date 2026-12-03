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

use super::views::{self, ago, datetime, opt_ago, opt_datetime};
use crate::{
    app::AppState,
    db::{self, feeds::FeedOverview, topics::Topic},
    error::{AppError, AppResult},
    opml,
    util::ct_eq,
};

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
        .route("/topics", get(topics_page).post(topic_add))
        .route("/topics/{id}", post(topic_update))
        .route("/topics/{id}/delete", post(topic_delete))
        .route("/articles", get(articles_page))
        .route("/digests", get(digests_page))
        .route("/digests/{id}", get(digest_page))
        .route("/digests/{id}/delete", post(digest_delete))
        .route("/settings", get(settings_page).post(settings_save))
        .route("/settings/clients/revoke", post(client_revoke))
        .route("/settings/ack-all", post(ack_all))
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

fn redirect_ok(path: &str, msg: &str) -> Response {
    redirect_msg(path, "ok", msg)
}

fn redirect_err(path: &str, msg: &str) -> Response {
    redirect_msg(path, "err", msg)
}

fn redirect_msg(path: &str, kind: &str, msg: &str) -> Response {
    let q: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(kind, msg)
        .finish();
    Redirect::to(&format!("{path}?{q}")).into_response()
}

/// Parse an optional numeric form field ("" → None).
fn opt_id(s: &Option<String>) -> Option<i64> {
    s.as_deref().and_then(|v| v.trim().parse().ok())
}

fn valid_feed_url(raw: &str) -> Result<String, String> {
    let u = url::Url::parse(raw.trim()).map_err(|_| "Ungültige URL.".to_string())?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err("Nur http- und https-Feeds werden unterstützt.".into());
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
    pub article_count: i64,
}

impl FeedVm {
    fn from_overview(o: FeedOverview, now: i64) -> Self {
        let f = o.feed;
        Self {
            id: f.id,
            name: f.display_name().to_string(),
            url: f.url.clone(),
            site_url: f.site_url.clone(),
            topic: o.topic_name,
            enabled: f.enabled,
            error_count: f.error_count,
            last_error: f.last_error.clone(),
            last_fetched: opt_ago(f.last_fetched_at, now),
            last_success: opt_ago(f.last_success_at, now),
            open_count: o.open_count,
            article_count: o.article_count,
        }
    }
}

async fn feed_vm(s: &AppState, id: i64) -> AppResult<FeedVm> {
    let now = db::now();
    db::feeds::overview(&s.db)
        .await?
        .into_iter()
        .find(|o| o.feed.id == id)
        .map(|o| FeedVm::from_overview(o, now))
        .ok_or(AppError::NotFound)
}

pub struct ArticleVm {
    pub title: String,
    pub url: Option<String>,
    pub feed: String,
    pub summary: String,
    pub when: String,
    pub when_abs: String,
    pub status: String,
    pub reason: String,
}

impl ArticleVm {
    fn from_row(a: db::articles::ArticleRow, now: i64) -> Self {
        let ts = a.published_at.unwrap_or(a.first_seen_at);
        Self {
            title: a.title,
            url: a.url,
            feed: a.feed_name,
            summary: crate::text::truncate(&a.summary, 220),
            when: ago(ts, now),
            when_abs: datetime(ts),
            status: a.status,
            reason: match a.ack_reason.as_deref() {
                Some("batch") => "Digest".into(),
                Some("auto_expired") => "Auto-Ack".into(),
                Some("initial_import") => "Erstimport".into(),
                Some("manual") => "Manuell".into(),
                _ => String::new(),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Dashboard

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardPage {
    title: &'static str,
    nav: &'static str,
    flash: Flash,
    open: i64,
    oldest_open: String,
    ack_class: &'static str,
    ack_headline: String,
    ack_abs: String,
    last_pending_call: String,
    stale_hours: i64,
    feed_count: usize,
    failing: Vec<FeedVm>,
    recent: Vec<ArticleVm>,
    last_digest: Option<(i64, String, String)>,
    poll_interval: i64,
}

async fn dashboard(State(s): State<AppState>, Query(flash): Query<Flash>) -> AppResult<Response> {
    let now = db::now();
    let st = s.digest.status().await?;
    let settings = s.digest.settings().await?;
    let stale = settings.stale_ack_hours * 3600;

    let (ack_class, ack_headline) = match st.last_ack {
        None if st.open == 0 => ("", "Noch keine".to_string()),
        None => ("danger", "Noch nie".to_string()),
        Some(t) => {
            let age = now - t;
            let class = if age < stale || st.open == 0 {
                "ok"
            } else if age < 2 * stale {
                "warn"
            } else {
                "danger"
            };
            (class, ago(t, now))
        }
    };

    let overview = db::feeds::overview(&s.db).await?;
    let feed_count = overview.len();
    let failing = overview
        .into_iter()
        .filter(|o| o.feed.error_count > 0 && o.feed.enabled)
        .map(|o| FeedVm::from_overview(o, now))
        .collect();
    let recent = db::articles::recent(&s.db, None, Some("open"), 8)
        .await?
        .into_iter()
        .map(|a| ArticleVm::from_row(a, now))
        .collect();
    let last_digest = db::digests::list(&s.db, 1, 0)
        .await?
        .into_iter()
        .next()
        .map(|d| {
            (
                d.id,
                ago(d.created_at, now),
                views::preview(&d.content, 280),
            )
        });

    render(&DashboardPage {
        title: "Dashboard",
        nav: "dashboard",
        flash,
        open: st.open,
        oldest_open: st
            .oldest_open
            .map(|t| format!("ältester {}", ago(t, now)))
            .unwrap_or_else(|| "alles erledigt".into()),
        ack_class,
        ack_headline,
        ack_abs: opt_datetime(st.last_ack),
        last_pending_call: opt_ago(st.last_pending_call, now),
        stale_hours: settings.stale_ack_hours,
        feed_count,
        failing,
        recent,
        last_digest,
        poll_interval: settings.poll_interval_min,
    })
}

async fn poll_all(State(s): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    sqlx::query("UPDATE feeds SET last_fetched_at = NULL WHERE enabled = 1")
        .execute(&s.db)
        .await?;
    s.poller.wake();
    if is_htmx(&headers) {
        return Ok(Html("<span class=\"badge ok\">Abruf gestartet</span>").into_response());
    }
    Ok(redirect_ok("/", "Abruf aller Feeds gestartet."))
}

// ---------------------------------------------------------------------------
// Feeds

#[derive(Template)]
#[template(path = "feeds.html")]
struct FeedsPage {
    title: &'static str,
    nav: &'static str,
    flash: Flash,
    feeds: Vec<FeedVm>,
    topics: Vec<Topic>,
}

#[derive(Template)]
#[template(path = "feed_row.html")]
struct FeedRow {
    f: FeedVm,
}

async fn feeds_page(State(s): State<AppState>, Query(flash): Query<Flash>) -> AppResult<Response> {
    let now = db::now();
    let feeds = db::feeds::overview(&s.db)
        .await?
        .into_iter()
        .map(|o| FeedVm::from_overview(o, now))
        .collect();
    render(&FeedsPage {
        title: "Feeds",
        nav: "feeds",
        flash,
        feeds,
        topics: db::topics::list(&s.db).await?,
    })
}

#[derive(Debug, Deserialize)]
struct FeedForm {
    url: String,
    #[serde(default)]
    custom_title: Option<String>,
    #[serde(default)]
    topic_id: Option<String>,
    #[serde(default)]
    enabled: Option<String>,
}

async fn feed_add(State(s): State<AppState>, Form(f): Form<FeedForm>) -> AppResult<Response> {
    let url = match valid_feed_url(&f.url) {
        Ok(u) => u,
        Err(e) => return Ok(redirect_err("/feeds", &e)),
    };
    let id = db::feeds::create(
        &s.db,
        &db::feeds::NewFeed {
            url: url.clone(),
            custom_title: f.custom_title.clone(),
            site_url: None,
            default_topic_id: opt_id(&f.topic_id),
        },
    )
    .await?;
    let Some(id) = id else {
        return Ok(redirect_err("/feeds", "Dieser Feed ist bereits vorhanden."));
    };
    // Fetch right away so problems are visible immediately.
    let feed = db::feeds::get(&s.db, id).await?.ok_or(AppError::NotFound)?;
    let settings = s.digest.settings().await?;
    Ok(
        match s.poller.poll_feed(&feed, settings.auto_ack_days).await {
            Ok(r) => redirect_ok(
                "/feeds",
                &format!("Feed hinzugefügt, {} Artikel geladen.", r.new_articles),
            ),
            Err(e) => redirect_err(
                "/feeds",
                &format!("Feed hinzugefügt, aber der Abruf schlug fehl: {e:#}"),
            ),
        },
    )
}

#[derive(Template)]
#[template(path = "feed_edit.html")]
struct FeedEditPage {
    title: &'static str,
    nav: &'static str,
    flash: Flash,
    f: FeedVm,
    custom_title: String,
    topic_id: Option<i64>,
    topics: Vec<Topic>,
    articles: Vec<ArticleVm>,
}

impl FeedEditPage {
    fn topic_selected(&self, id: impl std::borrow::Borrow<i64>) -> bool {
        self.topic_id == Some(*id.borrow())
    }
}

async fn feed_edit(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    let feed = db::feeds::get(&s.db, id).await?.ok_or(AppError::NotFound)?;
    let now = db::now();
    let articles = db::articles::recent(&s.db, Some(id), None, 15)
        .await?
        .into_iter()
        .map(|a| ArticleVm::from_row(a, now))
        .collect();
    render(&FeedEditPage {
        title: "Feed bearbeiten",
        nav: "feeds",
        flash,
        f: feed_vm(&s, id).await?,
        custom_title: feed.custom_title.unwrap_or_default(),
        topic_id: feed.default_topic_id,
        topics: db::topics::list(&s.db).await?,
        articles,
    })
}

async fn feed_update(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Form(f): Form<FeedForm>,
) -> AppResult<Response> {
    let back = format!("/feeds/{id}");
    let url = match valid_feed_url(&f.url) {
        Ok(u) => u,
        Err(e) => return Ok(redirect_err(&back, &e)),
    };
    if let Some(other) = db::feeds::find_by_url(&s.db, &url).await?
        && other.id != id
    {
        return Ok(redirect_err(
            &back,
            "Diese URL gehört bereits zu einem anderen Feed.",
        ));
    }
    db::feeds::update(
        &s.db,
        id,
        &url,
        f.custom_title.as_deref(),
        opt_id(&f.topic_id),
        f.enabled.is_some(),
    )
    .await?;
    Ok(redirect_ok("/feeds", "Feed gespeichert."))
}

async fn feed_refresh(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let feed = db::feeds::get(&s.db, id).await?.ok_or(AppError::NotFound)?;
    let settings = s.digest.settings().await?;
    let result = s.poller.poll_feed(&feed, settings.auto_ack_days).await;
    if is_htmx(&headers) {
        return render(&FeedRow {
            f: feed_vm(&s, id).await?,
        });
    }
    Ok(match result {
        Ok(r) => redirect_ok("/feeds", &format!("{} neue Artikel.", r.new_articles)),
        Err(e) => redirect_err("/feeds", &format!("Abruf fehlgeschlagen: {e:#}")),
    })
}

#[derive(Debug, Default, Deserialize)]
struct BackQuery {
    #[serde(default)]
    back: Option<String>,
}

async fn feed_delete(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(bq): Query<BackQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    db::feeds::delete(&s.db, id).await?;
    if is_htmx(&headers) && bq.back.is_none() {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok("/feeds", "Feed gelöscht."))
}

async fn feeds_import(State(s): State<AppState>, mut mp: Multipart) -> AppResult<Response> {
    let mut xml = String::new();
    let mut create_topics = false;
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(e.to_string()))?
    {
        match field.name() {
            Some("file") | Some("text") => {
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|e| AppError::BadRequest(e.to_string()))?;
                let text = String::from_utf8_lossy(&bytes);
                if !text.trim().is_empty() && xml.is_empty() {
                    xml = text.into_owned();
                }
            }
            Some("create_topics") => create_topics = true,
            _ => {}
        }
    }
    if xml.trim().is_empty() {
        return Ok(redirect_err("/feeds", "Keine OPML-Datei ausgewählt."));
    }
    match opml::import(&s.db, &xml, create_topics).await {
        Ok(r) => {
            s.poller.wake();
            let mut msg = format!(
                "OPML importiert: {} neu, {} bereits vorhanden",
                r.added, r.existing
            );
            if r.invalid > 0 {
                msg.push_str(&format!(", {} ungültig", r.invalid));
            }
            if r.with_topic > 0 {
                msg.push_str(&format!(", {} mit Standardthema", r.with_topic));
            }
            if r.topics_created > 0 {
                msg.push_str(&format!(", {} Themen angelegt", r.topics_created));
            }
            msg.push('.');
            Ok(redirect_ok("/feeds", &msg))
        }
        Err(e) => Ok(redirect_err(
            "/feeds",
            &format!("OPML konnte nicht gelesen werden: {e:#}"),
        )),
    }
}

async fn feeds_export(State(s): State<AppState>) -> AppResult<Response> {
    let xml = opml::export(&s.db).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/x-opml; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"oxwire-feeds.opml\"",
            ),
        ],
        xml,
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// Topics

pub struct TopicVm {
    pub t: Topic,
    pub feed_count: i64,
}

#[derive(Template)]
#[template(path = "topics.html")]
struct TopicsPage {
    title: &'static str,
    nav: &'static str,
    flash: Flash,
    topics: Vec<TopicVm>,
    fallback_name: &'static str,
    fallback_description: &'static str,
    next_order: i64,
}

async fn topics_page(State(s): State<AppState>, Query(flash): Query<Flash>) -> AppResult<Response> {
    let topics = db::topics::list(&s.db).await?;
    let counts: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT default_topic_id, count(*) FROM feeds WHERE default_topic_id IS NOT NULL GROUP BY 1",
    )
    .fetch_all(&s.db)
    .await?;
    let next_order = topics.iter().map(|t| t.sort_order).max().unwrap_or(0) + 10;
    render(&TopicsPage {
        title: "Themen",
        nav: "topics",
        flash,
        topics: topics
            .into_iter()
            .map(|t| TopicVm {
                feed_count: counts
                    .iter()
                    .find(|(id, _)| *id == t.id)
                    .map(|c| c.1)
                    .unwrap_or(0),
                t,
            })
            .collect(),
        fallback_name: db::topics::FALLBACK_TOPIC,
        fallback_description: db::topics::FALLBACK_DESCRIPTION,
        next_order,
    })
}

#[derive(Debug, Deserialize)]
struct TopicForm {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    sort_order: Option<String>,
}

fn check_topic_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("Der Name darf nicht leer sein.");
    }
    if name.trim().chars().count() > 60 {
        return Err("Der Name ist zu lang (max. 60 Zeichen).");
    }
    if db::topics::is_reserved(name) {
        return Err("„Sonstiges“ ist immer vorhanden und kann nicht angelegt werden.");
    }
    Ok(())
}

async fn topic_add(State(s): State<AppState>, Form(f): Form<TopicForm>) -> AppResult<Response> {
    if let Err(e) = check_topic_name(&f.name) {
        return Ok(redirect_err("/topics", e));
    }
    if db::topics::find_by_name(&s.db, &f.name).await?.is_some() {
        return Ok(redirect_err(
            "/topics",
            "Ein Thema mit diesem Namen existiert bereits.",
        ));
    }
    let order = opt_id(&f.sort_order).unwrap_or(0);
    db::topics::create(&s.db, &f.name, &f.description, order).await?;
    Ok(redirect_ok("/topics", "Thema angelegt."))
}

async fn topic_update(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Form(f): Form<TopicForm>,
) -> AppResult<Response> {
    if let Err(e) = check_topic_name(&f.name) {
        return Ok(redirect_err("/topics", e));
    }
    if let Some(other) = db::topics::find_by_name(&s.db, &f.name).await?
        && other.id != id
    {
        return Ok(redirect_err(
            "/topics",
            "Ein Thema mit diesem Namen existiert bereits.",
        ));
    }
    db::topics::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    db::topics::update(
        &s.db,
        id,
        &f.name,
        &f.description,
        opt_id(&f.sort_order).unwrap_or(0),
    )
    .await?;
    Ok(redirect_ok("/topics", "Thema gespeichert."))
}

async fn topic_delete(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Response> {
    db::topics::delete(&s.db, id).await?;
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok("/topics", "Thema gelöscht."))
}

// ---------------------------------------------------------------------------
// Articles

#[derive(Debug, Default, Deserialize)]
struct ArticleQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    feed: Option<String>,
    #[serde(default)]
    q: Option<String>,
}

#[derive(Template)]
#[template(path = "articles.html")]
struct ArticlesPage {
    title: &'static str,
    nav: &'static str,
    status: String,
    feed: Option<i64>,
    q: String,
    feeds: Vec<(i64, String)>,
    articles: Vec<ArticleVm>,
    open_total: i64,
}

impl ArticlesPage {
    fn feed_selected(&self, id: &&i64) -> bool {
        self.feed == Some(**id)
    }
}

async fn articles_page(
    State(s): State<AppState>,
    Query(aq): Query<ArticleQuery>,
) -> AppResult<Response> {
    let now = db::now();
    let status = aq.status.clone().unwrap_or_else(|| "open".into());
    let feed = opt_id(&aq.feed);
    let q = aq.q.clone().unwrap_or_default();
    let articles: Vec<ArticleVm> = if q.trim().is_empty() {
        let st = match status.as_str() {
            "open" | "acked" => Some(status.as_str()),
            _ => None,
        };
        db::articles::recent(&s.db, feed, st, 200)
            .await?
            .into_iter()
            .map(|a| ArticleVm::from_row(a, now))
            .collect()
    } else {
        db::articles::search(&s.db, &q, 0, 100)
            .await?
            .into_iter()
            .map(|h| {
                let ts = h.published_at.unwrap_or(h.first_seen_at);
                ArticleVm {
                    title: h.title,
                    url: h.url,
                    feed: h.feed_name,
                    summary: h.snippet,
                    when: ago(ts, now),
                    when_abs: datetime(ts),
                    status: h.status,
                    reason: String::new(),
                }
            })
            .collect()
    };
    let feeds = db::feeds::list(&s.db)
        .await?
        .into_iter()
        .map(|f| (f.id, f.display_name().to_string()))
        .collect();
    render(&ArticlesPage {
        title: "Artikel",
        nav: "articles",
        status,
        feed,
        q,
        feeds,
        articles,
        open_total: db::articles::count_open(&s.db).await?,
    })
}

// ---------------------------------------------------------------------------
// Digest archive

pub struct DigestVm {
    pub id: i64,
    pub when: String,
    pub when_abs: String,
    pub source: String,
    pub article_count: i64,
    pub preview: String,
}

#[derive(Template)]
#[template(path = "digests.html")]
struct DigestsPage {
    title: &'static str,
    nav: &'static str,
    flash: Flash,
    digests: Vec<DigestVm>,
    page: i64,
    has_next: bool,
    atom_enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
struct PageQuery {
    #[serde(default)]
    page: Option<String>,
    #[serde(flatten)]
    flash: Flash,
}

const DIGESTS_PER_PAGE: i64 = 20;

async fn digests_page(
    State(s): State<AppState>,
    Query(pq): Query<PageQuery>,
) -> AppResult<Response> {
    let now = db::now();
    let page = opt_id(&pq.page).unwrap_or(1).max(1);
    let total = db::digests::count(&s.db).await?;
    let digests = db::digests::list(&s.db, DIGESTS_PER_PAGE, (page - 1) * DIGESTS_PER_PAGE)
        .await?
        .into_iter()
        .map(|d| DigestVm {
            id: d.id,
            when: ago(d.created_at, now),
            when_abs: datetime(d.created_at),
            source: d.source,
            article_count: d.article_count,
            preview: views::preview(&d.content, 240),
        })
        .collect();
    render(&DigestsPage {
        title: "Archiv",
        nav: "digests",
        flash: pq.flash,
        digests,
        page,
        has_next: page * DIGESTS_PER_PAGE < total,
        atom_enabled: s.cfg.digest_feed_token.is_some(),
    })
}

#[derive(Template)]
#[template(path = "digest.html")]
struct DigestPage {
    title: &'static str,
    nav: &'static str,
    d: DigestVm,
    batch_id: String,
    html: String,
}

async fn digest_page(State(s): State<AppState>, Path(id): Path<i64>) -> AppResult<Response> {
    let d = db::digests::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let now = db::now();
    render(&DigestPage {
        title: "Digest",
        nav: "digests",
        html: views::markdown(&d.content),
        batch_id: d.batch_id.clone().unwrap_or_default(),
        d: DigestVm {
            id: d.id,
            when: ago(d.created_at, now),
            when_abs: datetime(d.created_at),
            source: d.source,
            article_count: d.article_count,
            preview: String::new(),
        },
    })
}

async fn digest_delete(State(s): State<AppState>, Path(id): Path<i64>) -> AppResult<Response> {
    db::digests::delete(&s.db, id).await?;
    Ok(redirect_ok("/digests", "Digest gelöscht."))
}

// ---------------------------------------------------------------------------
// Settings

pub struct SettingVm {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub value: i64,
    pub default: i64,
    pub min: i64,
    pub max: i64,
}

pub struct ClientVm {
    pub client_id: String,
    pub name: String,
    pub kind: String,
    pub connected: String,
    pub last_used: String,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    title: &'static str,
    nav: &'static str,
    flash: Flash,
    settings: Vec<SettingVm>,
    mcp_url: String,
    clients: Vec<ClientVm>,
    static_token: bool,
    atom_url: Option<String>,
    open: i64,
}

async fn settings_page(
    State(s): State<AppState>,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    let now = db::now();
    let cur = s.digest.settings().await?;
    let d = &s.cfg.defaults;
    let meta: [(&str, &str, &str, i64, i64); 6] = [
        (
            "poll_interval_min",
            "Poll-Intervall (Minuten)",
            "Wie oft jeder Feed abgerufen wird.",
            cur.poll_interval_min,
            d.poll_interval_min,
        ),
        (
            "batch_limit",
            "Batch-Limit",
            "Maximale Artikel pro get_pending_articles.",
            cur.batch_limit,
            d.batch_limit,
        ),
        (
            "auto_ack_days",
            "Auto-Quittierung (Tage)",
            "Artikel, die länger offen sind, werden automatisch quittiert.",
            cur.auto_ack_days,
            d.auto_ack_days,
        ),
        (
            "teaser_chars",
            "Teaser-Länge (Zeichen)",
            "Länge der Zusammenfassung pro Artikel für die KI.",
            cur.teaser_chars,
            d.teaser_chars,
        ),
        (
            "retention_days",
            "Aufbewahrung (Tage)",
            "Quittierte Artikel werden danach gelöscht.",
            cur.retention_days,
            d.retention_days,
        ),
        (
            "stale_ack_hours",
            "Warnschwelle Quittierung (Stunden)",
            "Ab wann das Dashboard warnt, dass keine Quittierung kam.",
            cur.stale_ack_hours,
            d.stale_ack_hours,
        ),
    ];
    let settings = meta
        .into_iter()
        .map(|(key, label, hint, value, default)| {
            let (_, min, max) = *db::settings::BOUNDS
                .iter()
                .find(|(k, _, _)| *k == key)
                .unwrap();
            SettingVm {
                key,
                label,
                hint,
                value,
                default,
                min,
                max,
            }
        })
        .collect();
    let clients = db::oauth::connected_clients(&s.db)
        .await?
        .into_iter()
        .map(|c| ClientVm {
            name: c.client_name.clone().unwrap_or_else(|| "Unbenannt".into()),
            kind: if c.kind == "cimd" {
                "Metadata-Dokument".into()
            } else {
                "Registriert".into()
            },
            connected: datetime(c.created_at),
            last_used: opt_ago(c.last_used_at, now),
            client_id: c.client_id,
        })
        .collect();
    render(&SettingsPage {
        title: "Einstellungen",
        nav: "settings",
        flash,
        settings,
        mcp_url: s.cfg.mcp_resource(),
        clients,
        static_token: s.cfg.mcp_static_token.is_some(),
        atom_url: s
            .cfg
            .digest_feed_token
            .as_ref()
            .map(|t| format!("{}/feed/{t}/digests.atom", s.cfg.base())),
        open: db::articles::count_open(&s.db).await?,
    })
}

async fn settings_save(
    State(s): State<AppState>,
    Form(form): Form<Vec<(String, String)>>,
) -> AppResult<Response> {
    for (key, value) in form {
        if !db::settings::BOUNDS.iter().any(|(k, _, _)| *k == key) {
            continue;
        }
        let v = value.trim();
        if v.is_empty() {
            db::settings::reset(&s.db, &key).await?;
        } else if let Ok(n) = v.parse::<i64>() {
            db::settings::set(&s.db, &key, n).await?;
        } else {
            return Ok(redirect_err(
                "/settings",
                &format!("Ungültiger Wert für {key}."),
            ));
        }
    }
    s.poller.wake();
    Ok(redirect_ok("/settings", "Einstellungen gespeichert."))
}

#[derive(Debug, Deserialize)]
struct RevokeForm {
    client_id: String,
}

async fn client_revoke(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<RevokeForm>,
) -> AppResult<Response> {
    db::oauth::revoke_client(&s.db, &f.client_id).await?;
    tracing::info!(client_id = %f.client_id, "OAuth client revoked");
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok(
        "/settings",
        "Client getrennt. Seine Tokens sind ungültig.",
    ))
}

async fn ack_all(State(s): State<AppState>) -> AppResult<Response> {
    let n = s.digest.ack_all_manual().await?;
    Ok(redirect_ok(
        "/settings",
        &format!("{n} offene Artikel manuell quittiert."),
    ))
}

// ---------------------------------------------------------------------------
// Atom feed of archived digests

fn xml_esc(s: &str) -> String {
    html_escape::encode_text(s).into_owned()
}

pub async fn digest_atom(State(s): State<AppState>, Path(token): Path<String>) -> Response {
    let Some(expected) = s.cfg.digest_feed_token.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !ct_eq(expected, &token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let digests = match db::digests::list(&s.db, 30, 0).await {
        Ok(d) => d,
        Err(e) => {
            tracing::error!(error = ?e, "atom feed failed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let base = s.cfg.base();
    let updated = digests
        .first()
        .map(|d| crate::util::ts_rfc3339(d.created_at))
        .unwrap_or_else(|| crate::util::ts_rfc3339(0));
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\">\n\
         <title>oxwire Digests</title>\n<id>{base}/digests</id>\n<updated>{updated}</updated>\n\
         <link rel=\"alternate\" href=\"{base}/digests\"/>\n<generator>oxwire</generator>\n"
    );
    for d in digests {
        let ts = crate::util::ts_rfc3339(d.created_at);
        out.push_str(&format!(
            "<entry>\n<title>Digest vom {}</title>\n<id>{base}/digests/{}</id>\n\
             <link rel=\"alternate\" href=\"{base}/digests/{}\"/>\n<updated>{ts}</updated>\n\
             <published>{ts}</published>\n<summary>{}</summary>\n<content type=\"html\">{}</content>\n</entry>\n",
            xml_esc(&datetime(d.created_at)),
            d.id,
            d.id,
            xml_esc(&views::preview(&d.content, 300)),
            xml_esc(&views::markdown(&d.content)),
        ));
    }
    out.push_str("</feed>\n");
    (
        [
            (header::CONTENT_TYPE, "application/atom+xml; charset=utf-8"),
            (header::CACHE_CONTROL, "private, max-age=300"),
        ],
        out,
    )
        .into_response()
}
