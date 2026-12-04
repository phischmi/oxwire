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
        .route("/settings", get(settings_page).post(settings_save))
        .route("/settings/reader", post(settings_reader))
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

// ---------------------------------------------------------------------------
// Dashboard

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    open: i64,
    unread: i64,
    oldest_open: String,
    ack_class: &'static str,
    ack_headline: String,
    ack_abs: String,
    last_pending_call: String,
    stale_warning: String,
    feed_count: usize,
    feeds_sub: String,
    failing: Vec<FeedVm>,
    recent: Vec<ArticleVm>,
    last_digest: Option<(i64, String, String)>,
}

async fn dashboard(
    State(s): State<AppState>,
    lang: Lang,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    let now = db::now();
    let st = s.digest.status().await?;
    let settings = s.digest.settings().await?;
    let stale = settings.stale_ack_hours * 3600;

    let (ack_class, ack_headline) = match st.last_ack {
        None if st.open == 0 => ("", lang.pick("Noch keine", "None yet").to_string()),
        None => ("danger", lang.pick("Noch nie", "Never").to_string()),
        Some(t) => {
            let age = now - t;
            let class = if age < stale || st.open == 0 {
                "ok"
            } else if age < 2 * stale {
                "warn"
            } else {
                "danger"
            };
            (class, lang.ago(t, now))
        }
    };

    let overview = db::feeds::overview(&s.db).await?;
    let feed_count = overview.len();
    let failing: Vec<FeedVm> = overview
        .into_iter()
        .filter(|o| o.feed.error_count > 0 && o.feed.enabled)
        .map(|o| FeedVm::from_overview(o, now, lang))
        .collect();
    let recent = db::articles::list(
        &s.db,
        &db::articles::ListFilter {
            unread_only: true,
            limit: 8,
            ..Default::default()
        },
    )
    .await?
    .into_iter()
    .map(|a| ArticleVm::from_row(a, now, lang))
    .collect();
    let last_digest = db::digests::list(&s.db, 1, 0)
        .await?
        .into_iter()
        .next()
        .map(|d| (d.id, lang.ago(d.created_at, now), d.preview(280)));
    let iv = settings.poll_interval_min;
    let feeds_sub = match (lang, failing.len()) {
        (Lang::De, 0) => format!("alle ohne Fehler · alle {iv} Min."),
        (Lang::De, n) => format!("{n} mit Fehlern · alle {iv} Min."),
        (Lang::En, 0) => format!("all healthy · every {iv} min"),
        (Lang::En, n) => format!("{n} failing · every {iv} min"),
    };
    let h = settings.stale_ack_hours;

    render(&DashboardPage {
        t: lang.t(),
        lang,
        title: lang.t().nav_dashboard.into(),
        nav: "dashboard",
        flash,
        open: st.open,
        unread: db::articles::count_unread(&s.db).await?,
        oldest_open: match (lang, st.oldest_open) {
            (Lang::De, Some(t)) => format!("ältester {}", lang.ago(t, now)),
            (Lang::En, Some(t)) => format!("oldest {}", lang.ago(t, now)),
            (_, None) => lang.pick("alles erledigt", "nothing pending").into(),
        },
        ack_class,
        ack_headline,
        ack_abs: lang.opt_datetime(st.last_ack),
        last_pending_call: lang.opt_ago(st.last_pending_call, now),
        stale_warning: match lang {
            Lang::De => {
                format!(
                    "Seit über {h} Std. kein Digest quittiert – laufen die geplanten Läufe noch?"
                )
            }
            Lang::En => {
                format!(
                    "No digest acknowledged for over {h} h – are the scheduled runs still working?"
                )
            }
        },
        feed_count,
        feeds_sub,
        failing,
        recent,
        last_digest,
    })
}

async fn poll_all(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
) -> AppResult<Response> {
    sqlx::query("UPDATE feeds SET last_fetched_at = NULL WHERE enabled = 1")
        .execute(&s.db)
        .await?;
    s.poller.wake();
    if is_htmx(&headers) {
        return Ok(Html(format!(
            "<span class=\"badge ok\">{}</span>",
            lang.pick("Abruf gestartet", "Fetch started")
        ))
        .into_response());
    }
    Ok(redirect_ok(
        "/",
        lang.pick("Abruf aller Feeds gestartet.", "Fetching all feeds."),
    ))
}

// ---------------------------------------------------------------------------
// Feeds

#[derive(Template)]
#[template(path = "feeds.html")]
struct FeedsPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    feeds: Vec<FeedVm>,
    topics: Vec<Topic>,
    filters: Vec<FilterVm>,
}

pub struct FilterVm {
    pub id: i64,
    pub scope: String,
    pub keep: bool,
    pub mode: &'static str,
    pub field: &'static str,
    pub terms: String,
    pub hits: i64,
    pub delete_confirm: String,
}

impl FilterVm {
    fn from_row(r: db::filters::RuleRow, lang: Lang) -> Self {
        let t = lang.t();
        let keep = r.rule.mode == "keep";
        Self {
            id: r.rule.id,
            scope: r.feed_name.unwrap_or_else(|| t.filter_all_feeds.into()),
            keep,
            mode: if keep { t.filter_keep } else { t.filter_block },
            field: match r.rule.field.as_str() {
                "title" => t.filter_field_title,
                "url" => t.filter_field_url,
                _ => t.filter_field_text,
            },
            delete_confirm: match lang {
                Lang::De => format!(
                    "Regel „{}“ löschen? Bereits gefilterte Artikel bleiben gelesen.",
                    r.rule.terms
                ),
                Lang::En => format!(
                    "Delete rule “{}”? Articles it already filtered stay read.",
                    r.rule.terms
                ),
            },
            terms: r.rule.terms,
            hits: r.hits,
        }
    }
}

#[derive(Template)]
#[template(path = "feed_row.html")]
struct FeedRow {
    t: &'static Tr,
    f: FeedVm,
}

async fn feeds_page(
    State(s): State<AppState>,
    lang: Lang,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    let now = db::now();
    let feeds = db::feeds::overview(&s.db)
        .await?
        .into_iter()
        .map(|o| FeedVm::from_overview(o, now, lang))
        .collect();
    render(&FeedsPage {
        t: lang.t(),
        lang,
        title: lang.t().nav_feeds.into(),
        nav: "feeds",
        flash,
        feeds,
        topics: db::topics::list(&s.db).await?,
        filters: db::filters::list(&s.db)
            .await?
            .into_iter()
            .map(|r| FilterVm::from_row(r, lang))
            .collect(),
    })
}

#[derive(Debug, Deserialize)]
struct FilterForm {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    field: String,
    #[serde(default)]
    terms: String,
    #[serde(default)]
    feed_id: Option<String>,
    #[serde(default)]
    apply: Option<String>,
}

async fn filter_add(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<FilterForm>,
) -> AppResult<Response> {
    const BACK: &str = "/feeds#filters";
    if db::filters::parse_terms(&f.terms).is_empty() {
        return Ok(redirect_err(
            BACK,
            lang.pick(
                "Bitte mindestens ein Stichwort angeben.",
                "Please enter at least one keyword.",
            ),
        ));
    }
    let feed_id = opt_id(&f.feed_id);
    if let Some(id) = feed_id
        && db::feeds::get(&s.db, id).await?.is_none()
    {
        return Err(AppError::NotFound);
    }
    db::filters::create(&s.db, feed_id, &f.mode, &f.field, &f.terms).await?;
    let mut msg = lang
        .pick("Filterregel angelegt.", "Filter rule added.")
        .to_string();
    if f.apply.as_deref() == Some("1") {
        let rules = db::filters::load(&s.db).await?;
        let n = db::filters::apply_existing(&s.db, &rules).await?;
        msg = match lang {
            Lang::De => format!("{msg} {n} vorhandene Artikel ausgefiltert."),
            Lang::En => format!("{msg} {n} existing articles filtered."),
        };
    }
    Ok(redirect_ok(BACK, &msg))
}

async fn filter_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::filters::delete(&s.db, id).await?;
    Ok(redirect_ok(
        "/feeds#filters",
        lang.pick("Filterregel gelöscht.", "Filter rule deleted."),
    ))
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
    /// Edit form only: "" = global setting, "1" = on, "0" = off.
    #[serde(default)]
    full_text: Option<String>,
    /// "1" = the URL is a known feed, skip discovery.
    #[serde(default)]
    direct: Option<String>,
}

#[derive(Template)]
#[template(path = "feed_choose.html")]
struct FeedChoosePage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    intro: String,
    found: Vec<crate::discover::Found>,
    custom_title: String,
    topic_id: String,
}

async fn feed_add(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<FeedForm>,
) -> AppResult<Response> {
    let Some(input) = crate::discover::normalize(&f.url) else {
        return Ok(redirect_err(
            "/feeds",
            lang.pick(
                "Bitte eine Feed- oder Website-Adresse angeben (http oder https).",
                "Please enter a feed or website address (http or https).",
            ),
        ));
    };
    let exists = || {
        redirect_err(
            "/feeds",
            lang.pick(
                "Dieser Feed ist bereits vorhanden.",
                "This feed already exists.",
            ),
        )
    };
    let url = if f.direct.as_deref() == Some("1") {
        input.to_string()
    } else {
        if db::feeds::find_by_url(&s.db, input.as_str())
            .await?
            .is_some()
        {
            return Ok(exists());
        }
        match crate::discover::discover(s.poller.http(), &input).await {
            // Unreachable right now: add it anyway, the feed list shows the error.
            Err(e) => {
                tracing::info!(url = %input, error = %e, "feed discovery failed");
                input.to_string()
            }
            Ok(found) if found.is_empty() => {
                return Ok(redirect_err(
                    "/feeds",
                    &match lang {
                        Lang::De => format!(
                            "Unter {input} wurde kein Feed gefunden. Gib die Adresse des Feeds direkt an."
                        ),
                        Lang::En => format!(
                            "No feed found at {input}. Please enter the feed address directly."
                        ),
                    },
                ));
            }
            Ok(found) if found.len() == 1 => found[0].url.clone(),
            Ok(found) => {
                return render(&FeedChoosePage {
                    t: lang.t(),
                    lang,
                    title: lang.t().choose_feed_title.into(),
                    nav: "feeds",
                    intro: match lang {
                        Lang::De => format!(
                            "{input} bietet {} Feeds an. Welchen möchtest du abonnieren?",
                            found.len()
                        ),
                        Lang::En => format!(
                            "{input} offers {} feeds. Which one do you want to subscribe to?",
                            found.len()
                        ),
                    },
                    found,
                    custom_title: f.custom_title.clone().unwrap_or_default(),
                    topic_id: f.topic_id.clone().unwrap_or_default(),
                });
            }
        }
    };
    if url != input.as_str() && db::feeds::find_by_url(&s.db, &url).await?.is_some() {
        return Ok(exists());
    }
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
        return Ok(exists());
    };
    // Fetch right away so problems are visible immediately.
    let feed = db::feeds::get(&s.db, id).await?.ok_or(AppError::NotFound)?;
    let settings = s.digest.settings().await?;
    Ok(
        match s.poller.poll_feed(&feed, settings.auto_ack_days).await {
            Ok(r) => redirect_ok(
                "/feeds",
                &match lang {
                    Lang::De if url != input.as_str() => format!(
                        "Feed {url} gefunden und hinzugefügt, {} Artikel geladen.",
                        r.new_articles
                    ),
                    Lang::En if url != input.as_str() => format!(
                        "Found and added feed {url}, {} articles loaded.",
                        r.new_articles
                    ),
                    Lang::De => format!("Feed hinzugefügt, {} Artikel geladen.", r.new_articles),
                    Lang::En => format!("Feed added, {} articles loaded.", r.new_articles),
                },
            ),
            Err(e) => redirect_err(
                "/feeds",
                &match lang {
                    Lang::De => format!("Feed hinzugefügt, aber der Abruf schlug fehl: {e:#}"),
                    Lang::En => format!("Feed added, but fetching failed: {e:#}"),
                },
            ),
        },
    )
}

#[derive(Template)]
#[template(path = "feed_edit.html")]
struct FeedEditPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    f: FeedVm,
    custom_title: String,
    topic_id: Option<i64>,
    full_text: Option<i64>,
    global_full_text: bool,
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
    lang: Lang,
    Path(id): Path<i64>,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    let feed = db::feeds::get(&s.db, id).await?.ok_or(AppError::NotFound)?;
    let now = db::now();
    let articles = db::articles::list(
        &s.db,
        &db::articles::ListFilter {
            feed_id: Some(id),
            limit: 15,
            ..Default::default()
        },
    )
    .await?
    .into_iter()
    .map(|a| ArticleVm::from_row(a, now, lang))
    .collect();
    let f = feed_vm(&s, id, lang).await?;
    render(&FeedEditPage {
        t: lang.t(),
        lang,
        title: f.name.clone(),
        nav: "feeds",
        flash,
        f,
        custom_title: feed.custom_title.unwrap_or_default(),
        topic_id: feed.default_topic_id,
        full_text: feed.full_text,
        global_full_text: s.digest.settings().await?.full_text(),
        topics: db::topics::list(&s.db).await?,
        articles,
    })
}

async fn feed_update(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    Form(f): Form<FeedForm>,
) -> AppResult<Response> {
    let back = format!("/feeds/{id}");
    let url = match valid_feed_url(&f.url, lang) {
        Ok(u) => u,
        Err(e) => return Ok(redirect_err(&back, &e)),
    };
    if let Some(other) = db::feeds::find_by_url(&s.db, &url).await?
        && other.id != id
    {
        return Ok(redirect_err(
            &back,
            lang.pick(
                "Diese URL gehört bereits zu einem anderen Feed.",
                "This URL already belongs to another feed.",
            ),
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
    if let Some(ft) = &f.full_text {
        db::feeds::set_full_text(&s.db, id, ft.trim().parse().ok()).await?;
        s.poller.wake();
    }
    Ok(redirect_ok(
        "/feeds",
        lang.pick("Feed gespeichert.", "Feed saved."),
    ))
}

async fn feed_refresh(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let feed = db::feeds::get(&s.db, id).await?.ok_or(AppError::NotFound)?;
    let settings = s.digest.settings().await?;
    let result = s.poller.poll_feed(&feed, settings.auto_ack_days).await;
    if is_htmx(&headers) {
        return render(&FeedRow {
            t: lang.t(),
            f: feed_vm(&s, id, lang).await?,
        });
    }
    let back = back_path(None, &headers, "/feeds");
    Ok(match result {
        Ok(r) => redirect_ok(
            &back,
            &match lang {
                Lang::De => format!("{} neue Artikel.", r.new_articles),
                Lang::En => format!("{} new articles.", r.new_articles),
            },
        ),
        Err(e) => redirect_err(
            &back,
            &match lang {
                Lang::De => format!("Abruf fehlgeschlagen: {e:#}"),
                Lang::En => format!("Fetch failed: {e:#}"),
            },
        ),
    })
}

#[derive(Debug, Default, Deserialize)]
struct BackQuery {
    #[serde(default)]
    back: Option<String>,
}

async fn feed_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    Query(bq): Query<BackQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    db::feeds::delete(&s.db, id).await?;
    if is_htmx(&headers) && bq.back.is_none() {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok(
        "/feeds",
        lang.pick("Feed gelöscht.", "Feed deleted."),
    ))
}

async fn feeds_import(
    State(s): State<AppState>,
    lang: Lang,
    mut mp: Multipart,
) -> AppResult<Response> {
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
        return Ok(redirect_err(
            "/feeds",
            lang.pick("Keine OPML-Datei ausgewählt.", "No OPML file selected."),
        ));
    }
    match opml::import(&s.db, &xml, create_topics).await {
        Ok(r) => {
            s.poller.wake();
            let mut parts = vec![match lang {
                Lang::De => format!(
                    "OPML importiert: {} neu, {} bereits vorhanden",
                    r.added, r.existing
                ),
                Lang::En => format!(
                    "OPML imported: {} new, {} already present",
                    r.added, r.existing
                ),
            }];
            if r.invalid > 0 {
                parts.push(format!(
                    "{} {}",
                    r.invalid,
                    lang.pick("ungültig", "invalid")
                ));
            }
            if r.with_topic > 0 {
                parts.push(format!(
                    "{} {}",
                    r.with_topic,
                    lang.pick("mit Standardthema", "with default topic")
                ));
            }
            if r.topics_created > 0 {
                parts.push(format!(
                    "{} {}",
                    r.topics_created,
                    lang.pick("Themen angelegt", "topics created")
                ));
            }
            Ok(redirect_ok("/feeds", &format!("{}.", parts.join(", "))))
        }
        Err(e) => Ok(redirect_err(
            "/feeds",
            &match lang {
                Lang::De => format!("OPML konnte nicht gelesen werden: {e:#}"),
                Lang::En => format!("Could not read OPML: {e:#}"),
            },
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
    pub feeds_hint: String,
    pub delete_confirm: String,
}

#[derive(Template)]
#[template(path = "topics.html")]
struct TopicsPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    topics: Vec<TopicVm>,
    fallback_name: &'static str,
    next_order: i64,
}

async fn topics_page(
    State(s): State<AppState>,
    lang: Lang,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    let topics = db::topics::list(&s.db).await?;
    let counts: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT default_topic_id, count(*) FROM feeds WHERE default_topic_id IS NOT NULL GROUP BY 1",
    )
    .fetch_all(&s.db)
    .await?;
    let next_order = topics.iter().map(|t| t.sort_order).max().unwrap_or(0) + 10;
    render(&TopicsPage {
        t: lang.t(),
        lang,
        title: lang.t().nav_topics.into(),
        nav: "topics",
        flash,
        topics: topics
            .into_iter()
            .map(|t| {
                let n = counts
                    .iter()
                    .find(|(id, _)| *id == t.id)
                    .map(|c| c.1)
                    .unwrap_or(0);
                TopicVm {
                    feeds_hint: match lang {
                        Lang::De => format!("Standardthema von {n} Feed(s)"),
                        Lang::En => format!("Default topic of {n} feed(s)"),
                    },
                    delete_confirm: match lang {
                        Lang::De => format!(
                            "Thema „{}“ löschen? Feeds verlieren damit ihr Standardthema.",
                            t.name
                        ),
                        Lang::En => format!(
                            "Delete topic “{}”? Feeds lose it as their default topic.",
                            t.name
                        ),
                    },
                    t,
                }
            })
            .collect(),
        fallback_name: db::topics::FALLBACK_TOPIC,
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

fn check_topic_name(name: &str, lang: Lang) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err(lang
            .pick(
                "Der Name darf nicht leer sein.",
                "The name must not be empty.",
            )
            .into());
    }
    if name.trim().chars().count() > 60 {
        return Err(lang
            .pick(
                "Der Name ist zu lang (max. 60 Zeichen).",
                "The name is too long (max. 60 characters).",
            )
            .into());
    }
    if db::topics::is_reserved(name) {
        return Err(match lang {
            Lang::De => format!(
                "„{}“ ist immer vorhanden und kann nicht angelegt werden.",
                db::topics::FALLBACK_TOPIC
            ),
            Lang::En => format!(
                "“{}” always exists and cannot be created.",
                db::topics::FALLBACK_TOPIC
            ),
        });
    }
    Ok(())
}

fn topic_exists(lang: Lang) -> &'static str {
    lang.pick(
        "Ein Thema mit diesem Namen existiert bereits.",
        "A topic with this name already exists.",
    )
}

async fn topic_add(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<TopicForm>,
) -> AppResult<Response> {
    if let Err(e) = check_topic_name(&f.name, lang) {
        return Ok(redirect_err("/topics", &e));
    }
    if db::topics::find_by_name(&s.db, &f.name).await?.is_some() {
        return Ok(redirect_err("/topics", topic_exists(lang)));
    }
    let order = opt_id(&f.sort_order).unwrap_or(0);
    db::topics::create(&s.db, &f.name, &f.description, order).await?;
    Ok(redirect_ok(
        "/topics",
        lang.pick("Thema angelegt.", "Topic created."),
    ))
}

async fn topic_update(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    Form(f): Form<TopicForm>,
) -> AppResult<Response> {
    if let Err(e) = check_topic_name(&f.name, lang) {
        return Ok(redirect_err("/topics", &e));
    }
    if let Some(other) = db::topics::find_by_name(&s.db, &f.name).await?
        && other.id != id
    {
        return Ok(redirect_err("/topics", topic_exists(lang)));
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
    Ok(redirect_ok(
        "/topics",
        lang.pick("Thema gespeichert.", "Topic saved."),
    ))
}

async fn topic_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Response> {
    db::topics::delete(&s.db, id).await?;
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok(
        "/topics",
        lang.pick("Thema gelöscht.", "Topic deleted."),
    ))
}

// ---------------------------------------------------------------------------
// Reading

#[derive(Debug, Default, Deserialize)]
struct ArticleQuery {
    #[serde(default)]
    view: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    feed: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    q: Option<String>,
    /// Keyset cursor "first_seen_at_id".
    #[serde(default)]
    before: Option<String>,
    #[serde(flatten)]
    flash: Flash,
}

#[derive(Template)]
#[template(path = "articles.html")]
struct ArticlesPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    heading: String,
    counts_line: String,
    view: String,
    status: String,
    feed: Option<i64>,
    topic: Option<i64>,
    q: String,
    filters_active: bool,
    feeds: Vec<(i64, String)>,
    topics: Vec<(i64, String)>,
    articles: Vec<ArticleVm>,
    until: i64,
    more_link: Option<String>,
}

impl ArticlesPage {
    fn feed_selected(&self, id: &&i64) -> bool {
        self.feed == Some(**id)
    }

    fn topic_selected(&self, id: &&i64) -> bool {
        self.topic == Some(**id)
    }

    /// Link to another view, keeping feed / topic / status filters.
    fn view_link(&self, view: &str) -> String {
        list_url(view, self.feed, self.topic, &self.status, None)
    }
}

fn list_url(
    view: &str,
    feed: Option<i64>,
    topic: Option<i64>,
    status: &str,
    before: Option<(i64, i64)>,
) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("view", view);
    if let Some(f) = feed {
        q.append_pair("feed", &f.to_string());
    }
    if let Some(t) = topic {
        q.append_pair("topic", &t.to_string());
    }
    if !status.is_empty() {
        q.append_pair("status", status);
    }
    if let Some((ts, id)) = before {
        q.append_pair("before", &format!("{ts}_{id}"));
    }
    format!("/articles?{}", q.finish())
}

const ARTICLES_PER_PAGE: i64 = 50;

async fn articles_page(
    State(s): State<AppState>,
    lang: Lang,
    Query(aq): Query<ArticleQuery>,
) -> AppResult<Response> {
    let now = db::now();
    let view = match aq.view.as_deref() {
        Some("all") => "all",
        Some("starred") => "starred",
        _ => "unread",
    }
    .to_string();
    let status = match aq.status.as_deref() {
        Some(v @ ("open" | "acked")) => v.to_string(),
        _ => String::new(),
    };
    let feed = opt_id(&aq.feed);
    let topic = opt_id(&aq.topic);
    let q = aq.q.clone().unwrap_or_default().trim().to_string();
    let before = aq
        .before
        .as_deref()
        .and_then(|b| b.split_once('_'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));

    let mut more_link = None;
    let articles: Vec<ArticleVm> = if q.is_empty() {
        let rows = db::articles::list(
            &s.db,
            &db::articles::ListFilter {
                feed_id: feed,
                topic_id: topic,
                unread_only: view == "unread",
                starred_only: view == "starred",
                status: (!status.is_empty()).then(|| status.clone()),
                before,
                limit: ARTICLES_PER_PAGE,
            },
        )
        .await?;
        if rows.len() as i64 == ARTICLES_PER_PAGE
            && let Some(last) = rows.last()
        {
            more_link = Some(list_url(
                &view,
                feed,
                topic,
                &status,
                Some((last.first_seen_at, last.id)),
            ));
        }
        rows.into_iter()
            .map(|a| ArticleVm::from_row(a, now, lang))
            .collect()
    } else {
        db::articles::search(&s.db, &q, 0, 100)
            .await?
            .into_iter()
            .map(|h| {
                let ts = h.published_at.unwrap_or(h.first_seen_at);
                ArticleVm {
                    id: h.id,
                    feed_id: 0,
                    title: h.title,
                    url: h.url,
                    image: h.image_url,
                    feed: h.feed_name,
                    summary: h.snippet,
                    when: lang.ago(ts, now),
                    when_abs: lang.datetime(ts),
                    status: h.status,
                    reason: String::new(),
                    read: h.read_at.is_some(),
                    starred: h.starred_at.is_some(),
                }
            })
            .collect()
    };
    let feeds: Vec<(i64, String)> = db::feeds::list(&s.db)
        .await?
        .into_iter()
        .map(|f| (f.id, f.display_name().to_string()))
        .collect();
    let topics: Vec<(i64, String)> = db::topics::list(&s.db)
        .await?
        .into_iter()
        .map(|t| (t.id, t.name))
        .collect();
    let heading = feed
        .and_then(|id| feeds.iter().find(|f| f.0 == id).map(|f| f.1.clone()))
        .or_else(|| topic.and_then(|id| topics.iter().find(|t| t.0 == id).map(|t| t.1.clone())))
        .unwrap_or_else(|| lang.pick("Artikel", "Articles").into());
    let unread = db::articles::count_unread(&s.db).await?;
    let pending = s.digest.count_pending().await?;
    render(&ArticlesPage {
        t: lang.t(),
        lang,
        title: heading.clone(),
        nav: "articles",
        flash: aq.flash,
        heading,
        counts_line: match lang {
            Lang::De => format!("{unread} ungelesen · {pending} offen für den Digest"),
            Lang::En => format!("{unread} unread · {pending} pending for the digest"),
        },
        filters_active: feed.is_some() || topic.is_some() || !status.is_empty() || !q.is_empty(),
        view,
        status,
        feed,
        topic,
        q,
        feeds,
        topics,
        articles,
        until: now,
        more_link,
    })
}

#[derive(Template)]
#[template(path = "article.html")]
struct ArticlePage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    a: ArticleVm,
    author: Option<String>,
    content: Option<String>,
    full_article: bool,
    /// Entry of oxwire's own digest feed: no full text, no ack badge.
    is_digest: bool,
    show_hero: bool,
    back: String,
    newer: Option<i64>,
    older: Option<i64>,
    next_unread: Option<i64>,
}

async fn article_page(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    Query(flash): Query<Flash>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let mut row = db::articles::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    // Opening an article marks it as read.
    if row.read_at.is_none() {
        db::articles::set_read(&s.db, &[id], true).await?;
        row.read_at = Some(db::now());
    }
    let content = db::articles::content_html(&s.db, id).await?;
    let full_article =
        db::articles::fulltext_state(&s.db, id).await? == Some(crate::fulltext::STATE_FULL);
    let is_digest = db::feeds::get(&s.db, row.feed_id)
        .await?
        .is_some_and(|f| f.is_digest());
    let (newer, older) = db::articles::neighbours(&s.db, &row).await?;
    let next_unread = db::articles::next_unread(&s.db, &row).await?;
    let author = row.author.clone();
    let a = ArticleVm::from_row(row, db::now(), lang);
    // Lists only: keep filters when going back; otherwise the unread list.
    let back = referer_path(&headers)
        .filter(|p| p == "/articles" || p.starts_with("/articles?"))
        .unwrap_or_else(|| "/articles".into());
    // Feeds often repeat the preview image in the text (in another size).
    let show_hero = a.image.is_some() && content.as_deref().is_none_or(|h| !h.contains("<img"));
    render(&ArticlePage {
        t: lang.t(),
        lang,
        title: a.title.clone(),
        nav: "articles",
        flash,
        author,
        content,
        full_article,
        is_digest,
        show_hero,
        back,
        newer,
        older,
        next_unread,
        a,
    })
}

/// Fetch the full article now (button in the reading view), regardless of
/// the full-text settings.
async fn article_fulltext(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::articles::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let back = format!("/articles/{id}");
    Ok(match s.poller.fulltext.process(id, true).await? {
        crate::fulltext::Outcome::Replaced => redirect_ok(
            &back,
            lang.pick("Vollständiger Artikel geladen.", "Full article loaded."),
        ),
        crate::fulltext::Outcome::Kept => redirect_err(
            &back,
            lang.pick(
                "Die Webseite liefert keinen passenden längeren Text als der Feed, z. B. wegen einer Bezahlschranke, eines Cookie-Banners oder weil sie nur per JavaScript lädt.",
                "The web page has no matching text beyond the feed, e.g. because of a paywall, a cookie banner or because it only loads via JavaScript.",
            ),
        ),
        crate::fulltext::Outcome::Failed(e) => redirect_err(
            &back,
            &format!(
                "{}: {e}",
                lang.pick(
                    "Artikel konnte nicht geladen werden",
                    "Could not load the article"
                )
            ),
        ),
    })
}

#[derive(Debug, Deserialize)]
struct FlagForm {
    value: String,
    #[serde(default)]
    back: Option<String>,
}

async fn article_flag(
    s: &AppState,
    lang: Lang,
    id: i64,
    headers: &HeaderMap,
    f: &FlagForm,
    starred: bool,
) -> AppResult<Response> {
    let on = f.value == "1";
    if starred {
        db::articles::set_starred(&s.db, &[id], on).await?;
    } else {
        db::articles::set_read(&s.db, &[id], on).await?;
    }
    if is_htmx(headers) {
        let row = db::articles::get(&s.db, id)
            .await?
            .ok_or(AppError::NotFound)?;
        return render(&ArticleItem {
            t: lang.t(),
            a: ArticleVm::from_row(row, db::now(), lang),
        });
    }
    Ok(Redirect::to(&back_path(f.back.as_deref(), headers, "/articles")).into_response())
}

async fn article_set_read(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(f): Form<FlagForm>,
) -> AppResult<Response> {
    article_flag(&s, lang, id, &headers, &f, false).await
}

async fn article_set_star(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(f): Form<FlagForm>,
) -> AppResult<Response> {
    article_flag(&s, lang, id, &headers, &f, true).await
}

#[derive(Debug, Deserialize)]
struct MarkAllForm {
    until: i64,
    #[serde(default)]
    feed: Option<String>,
    #[serde(default)]
    topic: Option<String>,
}

async fn articles_mark_all_read(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Form(f): Form<MarkAllForm>,
) -> AppResult<Response> {
    let n = db::articles::mark_all_read(&s.db, opt_id(&f.feed), opt_id(&f.topic), f.until).await?;
    let back = back_path(None, &headers, "/articles");
    // Drop an old flash message from the query string.
    let back = back
        .split('&')
        .filter(|p| !p.starts_with("ok=") && !p.starts_with("err="))
        .collect::<Vec<_>>()
        .join("&");
    Ok(redirect_ok(
        &back,
        &match lang {
            Lang::De => format!("{n} Artikel als gelesen markiert."),
            Lang::En => format!("{n} articles marked as read."),
        },
    ))
}

// ---------------------------------------------------------------------------
// Digest archive

pub struct DigestVm {
    pub id: i64,
    pub title: String,
    pub image: Option<String>,
    pub when: String,
    pub when_abs: String,
    pub source: String,
    pub article_count: i64,
    pub preview: String,
}

#[derive(Template)]
#[template(path = "digests.html")]
struct DigestsPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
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
    lang: Lang,
    Query(pq): Query<PageQuery>,
) -> AppResult<Response> {
    let now = db::now();
    let page = opt_id(&pq.page).unwrap_or(1).max(1);
    let total = db::digests::count(&s.db).await?;
    let digests = db::digests::list(&s.db, DIGESTS_PER_PAGE, (page - 1) * DIGESTS_PER_PAGE)
        .await?
        .into_iter()
        .map(|d| {
            let doc = d.doc();
            DigestVm {
                id: d.id,
                title: digest_title(doc.as_ref(), lang, d.created_at),
                image: doc
                    .as_ref()
                    .and_then(|x| x.first_image().map(str::to_string)),
                when: lang.ago(d.created_at, now),
                when_abs: lang.datetime(d.created_at),
                preview: d.preview(240),
                source: d.source,
                article_count: d.article_count,
            }
        })
        .collect();
    render(&DigestsPage {
        t: lang.t(),
        lang,
        title: lang.t().digest_archive.into(),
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
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    d: DigestVm,
    batch_id: String,
    /// Old Markdown digest, rendered.
    html: String,
    intro: String,
    sections: Vec<RenderSection>,
}

async fn digest_page(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    let d = db::digests::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let now = db::now();
    let doc = d.doc();
    let (html, intro, sections) = match &doc {
        Some(doc) => {
            let ids: Vec<i64> = doc
                .sections
                .iter()
                .flat_map(|s| &s.items)
                .flat_map(|i| i.sources.iter().map(|s| s.article_id))
                .collect();
            let existing = db::articles::existing_ids(&s.db, &ids).await?;
            (
                String::new(),
                doc.intro.clone(),
                render_sections(doc, &existing, true),
            )
        }
        None => (views::markdown(&d.content), String::new(), Vec::new()),
    };
    render(&DigestPage {
        t: lang.t(),
        lang,
        title: digest_title(doc.as_ref(), lang, d.created_at),
        nav: "digests",
        html,
        intro,
        sections,
        batch_id: d.batch_id.clone().unwrap_or_default(),
        d: DigestVm {
            id: d.id,
            title: String::new(),
            image: None,
            when: lang.ago(d.created_at, now),
            when_abs: lang.datetime(d.created_at),
            source: d.source,
            article_count: d.article_count,
            preview: String::new(),
        },
    })
}

async fn digest_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::digests::delete(&s.db, id).await?;
    Ok(redirect_ok(
        "/digests",
        lang.pick("Digest gelöscht.", "Digest deleted."),
    ))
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
    pub revoke_confirm: String,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    skip_read: bool,
    read_on_ack: bool,
    full_text: bool,
    page_images: bool,
    preferences: String,
    max_preferences: usize,
    settings: Vec<SettingVm>,
    mcp_url: String,
    clients: Vec<ClientVm>,
    static_token: bool,
    atom_url: Option<String>,
    open: i64,
    ack_all_text: String,
    ack_all_confirm: String,
    greader_url: String,
    greader_user: String,
    greader_enabled: bool,
    greader_sessions: String,
    new_password: Option<String>,
    login_enabled: bool,
    login_sessions: i64,
    min_password_len: usize,
}

fn setting_meta(lang: Lang) -> [(&'static str, &'static str, &'static str); 6] {
    let p = |de, en| lang.pick(de, en);
    [
        (
            "poll_interval_min",
            p("Poll-Intervall (Minuten)", "Poll interval (minutes)"),
            p(
                "Wie oft jeder Feed abgerufen wird.",
                "How often each feed is fetched.",
            ),
        ),
        (
            "batch_limit",
            p("Batch-Limit", "Batch limit"),
            p(
                "Maximale Artikel pro get_pending_articles.",
                "Maximum articles per get_pending_articles.",
            ),
        ),
        (
            "auto_ack_days",
            p("Auto-Quittierung (Tage)", "Auto-acknowledge (days)"),
            p(
                "Artikel, die länger offen sind, werden automatisch quittiert.",
                "Articles pending for longer are acknowledged automatically.",
            ),
        ),
        (
            "teaser_chars",
            p("Teaser-Länge (Zeichen)", "Teaser length (characters)"),
            p(
                "Länge der Zusammenfassung pro Artikel für die KI.",
                "Length of the summary per article for the AI.",
            ),
        ),
        (
            "retention_days",
            p("Aufbewahrung (Tage)", "Retention (days)"),
            p(
                "Quittierte Artikel werden danach gelöscht, gemerkte bleiben.",
                "Acknowledged articles are deleted afterwards; starred ones are kept.",
            ),
        ),
        (
            "stale_ack_hours",
            p(
                "Warnschwelle Quittierung (Stunden)",
                "Acknowledgement warning (hours)",
            ),
            p(
                "Ab wann das Dashboard warnt, dass keine Quittierung kam.",
                "When the dashboard warns that no acknowledgement arrived.",
            ),
        ),
    ]
}

async fn settings_view(
    s: &AppState,
    lang: Lang,
    flash: Flash,
    new_password: Option<String>,
) -> AppResult<Response> {
    let now = db::now();
    let cur = s.digest.settings().await?;
    let d = &s.cfg.defaults;
    let value = |k: &str| match k {
        "poll_interval_min" => (cur.poll_interval_min, d.poll_interval_min),
        "batch_limit" => (cur.batch_limit, d.batch_limit),
        "auto_ack_days" => (cur.auto_ack_days, d.auto_ack_days),
        "teaser_chars" => (cur.teaser_chars, d.teaser_chars),
        "retention_days" => (cur.retention_days, d.retention_days),
        _ => (cur.stale_ack_hours, d.stale_ack_hours),
    };
    let settings = setting_meta(lang)
        .into_iter()
        .map(|(key, label, hint)| {
            let (_, min, max) = *db::settings::BOUNDS
                .iter()
                .find(|(k, _, _)| *k == key)
                .unwrap();
            let (value, default) = value(key);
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
        .map(|c| {
            let name = c
                .client_name
                .clone()
                .unwrap_or_else(|| lang.pick("Unbenannt", "Unnamed").into());
            ClientVm {
                revoke_confirm: match lang {
                    Lang::De => format!(
                        "Client „{name}“ trennen? Geplante Läufe schlagen danach fehl, bis du neu verbindest."
                    ),
                    Lang::En => format!(
                        "Disconnect client “{name}”? Scheduled runs will fail until you reconnect."
                    ),
                },
                name,
                kind: if c.kind == "cimd" {
                    lang.pick("Metadata-Dokument", "metadata document").into()
                } else {
                    lang.pick("Registriert", "registered").into()
                },
                connected: lang.datetime(c.created_at),
                last_used: lang.opt_ago(c.last_used_at, now),
                client_id: c.client_id,
            }
        })
        .collect();
    let open = s.digest.count_pending().await?;
    let (sessions, last_session) = db::greader::sessions(&s.db).await?;
    render(&SettingsPage {
        t: lang.t(),
        lang,
        title: lang.t().nav_settings.into(),
        nav: "settings",
        flash,
        skip_read: cur.skip_read(),
        read_on_ack: cur.read_on_ack(),
        full_text: cur.full_text(),
        page_images: cur.page_images(),
        preferences: db::settings::get_text(&s.db, db::settings::DIGEST_PREFERENCES).await?,
        max_preferences: db::settings::MAX_PREFERENCES_CHARS,
        settings,
        mcp_url: s.cfg.mcp_resource(),
        clients,
        static_token: s.cfg.mcp_static_token.is_some(),
        atom_url: s
            .cfg
            .digest_feed_token
            .as_ref()
            .map(|t| format!("{}/feed/{t}/digests.atom", s.cfg.base())),
        open,
        ack_all_text: match lang {
            Lang::De => format!(
                "Alle {open} offenen Artikel als erledigt markieren, z. B. nach einem langen Ausfall, wenn du keinen Nachhol-Digest möchtest."
            ),
            Lang::En => format!(
                "Mark all {open} pending articles as done, e.g. after a long outage when you don't want a catch-up digest."
            ),
        },
        ack_all_confirm: match lang {
            Lang::De => format!("Wirklich alle {open} offenen Artikel quittieren?"),
            Lang::En => format!("Really acknowledge all {open} pending articles?"),
        },
        greader_url: s.cfg.base(),
        greader_user: db::greader::user(&s.db).await?,
        greader_enabled: db::greader::enabled(&s.db).await?,
        greader_sessions: match (sessions, last_session) {
            (0, _) | (_, None) => lang.pick("keine", "none").into(),
            (n, Some(t)) => match lang {
                Lang::De => format!("{n}, zuletzt aktiv {}", lang.ago(t, now)),
                Lang::En => format!("{n}, last active {}", lang.ago(t, now)),
            },
        },
        new_password,
        login_enabled: s.cfg.ui_auth == crate::config::UiAuth::Password,
        login_sessions: db::ui_sessions::count(&s.db).await?,
        min_password_len: crate::auth::login::MIN_LEN,
    })
}

async fn settings_page(
    State(s): State<AppState>,
    lang: Lang,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    settings_view(&s, lang, flash, None).await
}

async fn settings_save(
    State(s): State<AppState>,
    lang: Lang,
    Form(form): Form<Vec<(String, String)>>,
) -> AppResult<Response> {
    for (key, value) in form {
        if key == db::settings::DIGEST_PREFERENCES {
            db::settings::set_text(&s.db, &key, &value).await?;
            continue;
        }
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
                &match lang {
                    Lang::De => format!("Ungültiger Wert für {key}."),
                    Lang::En => format!("Invalid value for {key}."),
                },
            ));
        }
    }
    s.poller.wake();
    Ok(redirect_ok(
        "/settings",
        lang.pick("Einstellungen gespeichert.", "Settings saved."),
    ))
}

#[derive(Debug, Deserialize)]
struct ReaderForm {
    action: String,
    #[serde(default)]
    user: String,
}

async fn settings_reader(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<ReaderForm>,
) -> AppResult<Response> {
    if f.action == "disable" {
        db::greader::disable(&s.db).await?;
        return Ok(redirect_ok(
            "/settings#reader-api",
            lang.pick(
                "Reader-Schnittstelle deaktiviert, alle Apps abgemeldet.",
                "Reader interface disabled, all apps signed out.",
            ),
        ));
    }
    let user = f.user.trim();
    if user.is_empty() || user.chars().count() > 60 || user.contains(char::is_whitespace) {
        return Ok(redirect_err(
            "/settings#reader-api",
            lang.pick(
                "Benutzername: 1–60 Zeichen, keine Leerzeichen.",
                "User name: 1–60 characters, no spaces.",
            ),
        ));
    }
    // Generated, so it is strong enough for a plain SHA-256 at rest.
    let password = random_token(18);
    db::greader::set_credentials(&s.db, user, &password).await?;
    tracing::info!("reader API password changed");
    let flash = Flash {
        ok: Some(
            lang.pick(
                "Neues Passwort erzeugt. Bisher angemeldete Apps müssen sich neu anmelden.",
                "New password generated. Apps signed in before have to sign in again.",
            )
            .into(),
        ),
        err: None,
    };
    let mut resp = settings_view(&s, lang, flash, Some(password)).await?;
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(resp)
}

#[derive(Debug, Deserialize)]
struct RevokeForm {
    client_id: String,
}

async fn client_revoke(
    State(s): State<AppState>,
    lang: Lang,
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
        lang.pick(
            "Client getrennt. Seine Tokens sind ungültig.",
            "Client disconnected. Its tokens are invalid now.",
        ),
    ))
}

async fn ack_all(State(s): State<AppState>, lang: Lang) -> AppResult<Response> {
    let n = s.digest.ack_all_manual().await?;
    Ok(redirect_ok(
        "/settings",
        &match lang {
            Lang::De => format!("{n} offene Artikel manuell quittiert."),
            Lang::En => format!("{n} pending articles acknowledged manually."),
        },
    ))
}

// ---------------------------------------------------------------------------
// Atom feed of archived digests

fn xml_esc(s: &str) -> String {
    html_escape::encode_text(s).into_owned()
}

pub async fn digest_atom(
    State(s): State<AppState>,
    lang: Lang,
    Path(token): Path<String>,
) -> Response {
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
        let doc = d.doc();
        let ts = crate::util::ts_rfc3339(d.created_at);
        out.push_str(&format!(
            "<entry>\n<title>{}</title>\n<id>{base}/digests/{}</id>\n\
             <link rel=\"alternate\" href=\"{base}/digests/{}\"/>\n<updated>{ts}</updated>\n\
             <published>{ts}</published>\n<summary>{}</summary>\n<content type=\"html\">{}</content>\n</entry>\n",
            xml_esc(&digest_title(doc.as_ref(), lang, d.created_at)),
            d.id,
            d.id,
            xml_esc(&d.preview(300)),
            xml_esc(&match &doc {
                Some(doc) => crate::digest::doc::feed_html(doc),
                None => views::markdown(&d.content),
            }),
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
