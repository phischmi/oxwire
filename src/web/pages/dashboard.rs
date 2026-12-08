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
        (true, _) => (lang.t().api_running.to_string(), String::new()),
        (false, Some(n)) => (
            format!(
                "{} {}",
                if n.date_naive() == local_now.date_naive() {
                    lang.pick("heute", "today")
                } else {
                    lang.pick("morgen", "tomorrow")
                },
                n.format("%H:%M")
            ),
            lang.pick("nächster Lauf", "next run").into(),
        ),
        (false, None) => (
            lang.pick("Aus", "Off").into(),
            lang.pick(
                "in den Einstellungen einschalten",
                "switch it on in the settings",
            )
            .into(),
        ),
    };

    let last_run = db::api_runs::last(&s.db).await?;
    let mut class = "";
    let mut error = None;
    let last = match &last_run {
        None => lang.pick("Noch kein Lauf", "No run yet").to_string(),
        Some(r) => {
            let when = lang.ago(r.started_at, now);
            let what = match r.status.as_str() {
                "running" => lang.pick("läuft", "running").to_string(),
                "empty" => lang.pick("nichts offen", "nothing pending").to_string(),
                "error" => {
                    class = "danger";
                    error = r.error.clone();
                    lang.pick("fehlgeschlagen", "failed").to_string()
                }
                _ => {
                    class = "ok";
                    match (lang, r.digests) {
                        (Lang::De, 1) => "1 Digest".into(),
                        (Lang::De, n) => format!("{n} Digests"),
                        (Lang::En, 1) => "1 digest".into(),
                        (Lang::En, n) => format!("{n} digests"),
                    }
                }
            };
            match lang {
                Lang::De => format!("Letzter Lauf {when}: {what}"),
                Lang::En => format!("Last run {when}: {what}"),
            }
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
            lang.pick("(geschätzt)", "(estimated)")
        ));
    }
    if tokens > 0 {
        parts.push(format!("{} Tokens", group_thousands(tokens, lang)));
    }
    let runs = match (lang, runs) {
        (Lang::De, 1) => "1 Lauf".to_string(),
        (Lang::De, n) => format!("{n} Läufe"),
        (Lang::En, 1) => "1 run".to_string(),
        (Lang::En, n) => format!("{n} runs"),
    };
    let month = format!(
        "{}: {} · {runs}",
        lang.pick("Diesen Monat", "This month"),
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
fn group_thousands(n: i64, lang: Lang) -> String {
    let sep = lang.pick(".", ",");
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
        return Ok(redirect_err(
            "/",
            lang.pick("Keine API eingerichtet.", "No API set up."),
        ));
    }
    if !s.api.spawn_manual() {
        return Ok(redirect_err(
            "/",
            lang.pick(
                "Es läuft schon ein Digest.",
                "A digest run is already going on.",
            ),
        ));
    }
    Ok(redirect_ok(
        "/",
        lang.pick(
            "Digest wird erstellt. Das dauert meist ein bis zwei Minuten; lade die Seite danach neu.",
            "Creating the digest. This usually takes a minute or two; reload the page afterwards.",
        ),
    ))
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
            lang.pick("Abruf gestartet", "Fetch started")
        ))
        .into_response());
    }
    Ok(redirect_ok(
        "/",
        lang.pick("Abruf aller Feeds gestartet.", "Fetching all feeds."),
    ))
}
