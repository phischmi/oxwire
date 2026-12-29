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
    api: Option<ApiCardVm>,
}

/// The "Digest via API" card; only shown when an API key is configured.
pub(super) struct ApiCardVm {
    class: &'static str,
    headline: String,
    headline_sub: String,
    last: String,
    error: Option<String>,
    month: String,
    running: bool,
}

async fn api_card(s: &AppState, lang: Lang, now: i64) -> AppResult<Option<ApiCardVm>> {
    use chrono::{Datelike, TimeZone, Utc};
    if !s.api.configured() {
        return Ok(None);
    }
    let st = s.api.settings().await?;
    let running = s.api.is_running();
    let tz = s.cfg.timezone;
    let local_now = Utc::now().with_timezone(&tz);
    let next = st
        .enabled
        .then(|| crate::llm::next_run(local_now, &st.times))
        .flatten();
    let (headline, headline_sub) = match (running, next) {
        (true, _) => (lang.tr().api_running.to_string(), String::new()),
        (false, Some(n)) => (
            format!(
                "{} {}",
                if n.date_naive() == local_now.date_naive() {
                    lang.tr().dashboard_today
                } else {
                    lang.tr().dashboard_tomorrow
                },
                n.format("%H:%M")
            ),
            lang.tr().dashboard_next_run.into(),
        ),
        (false, None) => (
            lang.tr().dashboard_off.into(),
            lang.tr().dashboard_switch_on_in_settings.into(),
        ),
    };

    let last_run = db::api_runs::last(&s.db).await?;
    let mut class = "";
    let mut error = None;
    let last = match &last_run {
        None => lang.tr().dashboard_no_run_yet.to_string(),
        Some(r) => {
            let when = lang.ago(r.started_at, now);
            let what = match r.status.as_str() {
                "running" => lang.tr().dashboard_running.to_string(),
                "empty" => lang.tr().dashboard_nothing_pending.to_string(),
                "too_few" => lang.tr().dashboard_too_few.to_string(),
                "error" => {
                    class = "danger";
                    error = r.error.clone();
                    lang.tr().dashboard_failed.to_string()
                }
                _ => {
                    class = "ok";
                    (lang.tr().dashboard_digests)(r.digests)
                }
            };
            (lang.tr().dashboard_last_run)(&when, &what)
        }
    };

    let month_start = tz
        .with_ymd_and_hms(local_now.year(), local_now.month(), 1, 0, 0, 0)
        .earliest()
        .map_or(now - 30 * 86_400, |t| t.timestamp());
    let usage = db::api_runs::usage_since(&s.db, month_start).await?;
    let runs: i64 = usage.iter().map(|u| u.1).sum();
    let usd: f64 = usage
        .iter()
        .map(|(m, _, i, o)| crate::llm::cost(m, *i, *o))
        .sum();
    // Models without a known price (OpenAI-compatible API): tokens only.
    let tokens: i64 = usage
        .iter()
        .filter(|(m, ..)| crate::llm::model_info(m).is_none())
        .map(|(_, _, i, o)| i + o)
        .sum();
    let has_priced = usage
        .iter()
        .any(|(m, ..)| crate::llm::model_info(m).is_some());
    let mut parts = Vec::new();
    if has_priced || tokens == 0 {
        parts.push(format!(
            "{} {}",
            super::settings::money(lang, usd),
            lang.tr().dashboard_estimated
        ));
    }
    if tokens > 0 {
        parts.push(format!("{} Tokens", group_thousands(tokens, lang)));
    }
    let runs = (lang.tr().dashboard_runs)(runs as i64);
    let month = format!(
        "{}: {} · {runs}",
        lang.tr().dashboard_this_month,
        parts.join(" + ")
    );
    Ok(Some(ApiCardVm {
        class,
        headline,
        headline_sub,
        last,
        error,
        month,
        running,
    }))
}

/// 1234567 → "1.234.567" / "1,234,567"
pub(super) fn group_thousands(n: i64, lang: Lang) -> String {
    let sep = lang.tr().number_thousands_sep;
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub(super) async fn api_digest_run(State(s): State<AppState>, lang: Lang) -> AppResult<Response> {
    if !s.api.configured() {
        return Ok(redirect_err("/", lang.tr().dashboard_no_api_set_up));
    }
    if !s.api.spawn_manual() {
        return Ok(redirect_err(
            "/",
            lang.tr().dashboard_digest_already_running,
        ));
    }
    Ok(redirect_ok("/", lang.tr().dashboard_digest_started))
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
        None if st.ready_since.is_none() => ("", lang.tr().dashboard_none_yet.to_string()),
        None => ("danger", lang.tr().dashboard_never.to_string()),
        Some(t) => {
            // Waiting for enough articles is not a missed run.
            let due = now - st.ready_since.map_or(now, |r| r.max(t));
            let class = if due < stale {
                "ok"
            } else if due < 2 * stale {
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
    let feeds_sub = match failing.len() {
        0 => (lang.tr().dashboard_feeds_healthy)(&iv),
        n => (lang.tr().dashboard_feeds_failing)(&n, &iv),
    };
    let h = settings.stale_ack_hours;

    render(&DashboardPage {
        t: lang.tr(),
        lang,
        title: lang.tr().nav_dashboard.into(),
        nav: "dashboard",
        flash,
        open: st.open,
        unread: db::articles::count_unread(&s.db).await?,
        oldest_open: match st.oldest_open {
            Some(_) if st.ready_since.is_none() => {
                (lang.tr().dashboard_minimum)(&settings.min_articles)
            }
            Some(t) => (lang.tr().dashboard_oldest)(&lang.ago(t, now)),
            None => lang.tr().dashboard_all_done.into(),
        },
        ack_class,
        ack_headline,
        ack_abs: lang.opt_datetime(st.last_ack),
        last_pending_call: lang.opt_ago(st.last_pending_call, now),
        stale_warning: (lang.tr().dashboard_stale_warning)(&h),
        feed_count,
        feeds_sub,
        failing,
        recent,
        last_digest,
        api: api_card(&s, lang, now).await?,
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
            lang.tr().dashboard_fetch_started
        ))
        .into_response());
    }
    Ok(redirect_ok("/", lang.tr().dashboard_fetching_all_feeds))
}
