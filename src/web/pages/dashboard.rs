//! Dashboard: status of polling, digests and the latest articles.

use super::*;

#[derive(Template)]
#[template(path = "dashboard.html")]
pub(super) struct DashboardPage {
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

pub(super) async fn dashboard(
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

pub(super) async fn poll_all(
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
