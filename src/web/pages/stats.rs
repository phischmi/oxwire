//! Statistics: articles published per feed and over time. The chart is plain
//! SVG drawn here (as in easy-rustic); `app.js` adds the tooltips.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, TimeDelta, TimeZone};

use super::*;

/// Selectable periods in days, today included.
const RANGES: [i64; 4] = [7, 30, 90, 365];
const DEFAULT_RANGE: i64 = 30;

/// Acknowledged articles are deleted after the retention time, so longer
/// periods would show figures that are too low.
fn ranges(retention_days: i64) -> impl Iterator<Item = i64> {
    RANGES.into_iter().filter(move |d| *d <= retention_days)
}

/// The requested period if it is offered, else the default one.
fn pick_range(requested: Option<&str>, retention_days: i64) -> i64 {
    requested
        .and_then(|r| r.parse().ok())
        .filter(|d| ranges(retention_days).any(|r| r == *d))
        .unwrap_or_else(|| {
            ranges(retention_days)
                .filter(|d| *d <= DEFAULT_RANGE)
                .last()
                .unwrap_or(RANGES[0])
        })
}

/// Width of one column in the chart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bucket {
    Day,
    Week,
}

impl Bucket {
    fn start(self, d: NaiveDate) -> NaiveDate {
        match self {
            Self::Day => d,
            Self::Week => d - Days::new(u64::from(d.weekday().num_days_from_monday())),
        }
    }

    fn next(self, d: NaiveDate) -> NaiveDate {
        d + Days::new(match self {
            Self::Day => 1,
            Self::Week => 7,
        })
    }

    fn label(self, d: NaiveDate, t: &Tr) -> String {
        let day = d.format(t.format_date);
        match self {
            Self::Day => day.to_string(),
            Self::Week => (t.stat_week_of)(&day),
        }
    }
}

fn local_date(ts: i64) -> NaiveDate {
    DateTime::from_timestamp(ts, 0)
        .unwrap_or_default()
        .with_timezone(&views::tz())
        .date_naive()
}

/// Local midnight; the first valid time where the clock change skips it.
fn day_start(d: NaiveDate) -> i64 {
    let midnight = d.and_time(NaiveTime::MIN);
    views::tz()
        .from_local_datetime(&midnight)
        .earliest()
        .or_else(|| {
            views::tz()
                .from_local_datetime(&(midnight + TimeDelta::hours(1)))
                .earliest()
        })
        .map_or(0, |dt| dt.timestamp())
}

// ---------------------------------------------------------------------------
// Chart geometry (SVG user units)

const W: f64 = 720.0;
const H: f64 = 240.0;
const LEFT: f64 = 56.0;
const RIGHT: f64 = W - 16.0;
const TOP: f64 = 12.0;
const BASE: f64 = H - 28.0;

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Round, whole tick step for about four intervals up to `max`.
fn nice_step(max: i64) -> i64 {
    let raw = (max as f64 / 4.0).max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * mag) as i64
}

struct Tick {
    pos: f64,
    /// SVG text-anchor.
    anchor: &'static str,
    label: String,
}

struct Column {
    slot_x: f64,
    /// Empty for a period without articles.
    path: String,
    tip: String,
}

struct Chart {
    w: f64,
    h: f64,
    left: f64,
    right: f64,
    top: f64,
    plot_h: f64,
    slot_w: f64,
    y_ticks: Vec<Tick>,
    x_ticks: Vec<Tick>,
    cols: Vec<Column>,
    /// For the table view, newest first: (period, articles).
    rows: Vec<(String, String)>,
}

/// A column with a 4px rounded top, square at the baseline.
fn column_path(x: f64, w: f64, y: f64, base: f64) -> String {
    let r = 4f64.min(w / 2.0).min(base - y);
    format!(
        "M{},{}V{}Q{},{} {},{}H{}Q{},{} {},{}V{}Z",
        r1(x),
        r1(base),
        r1(y + r),
        r1(x),
        r1(y),
        r1(x + r),
        r1(y),
        r1(x + w - r),
        r1(x + w),
        r1(y),
        r1(x + w),
        r1(y + r),
        r1(base),
    )
}

fn chart(counts: &BTreeMap<NaiveDate, i64>, bucket: Bucket, lang: Lang) -> Chart {
    let t = lang.tr();
    let step = nice_step(counts.values().copied().max().unwrap_or(0));
    let max = counts.values().copied().max().unwrap_or(0);
    let steps = ((max + step - 1) / step).max(1);
    let top = (steps * step) as f64;
    let y = |v: i64| BASE - v as f64 / top * (BASE - TOP);
    let n = counts.len().max(1);
    let slot = (RIGHT - LEFT) / n as f64;
    let bar = (slot - 2.0).clamp(1.0, 40.0);
    // All days of a week, else six labels; the outer ones stay in the plot.
    let labels = if n <= 7 { n } else { 6 };
    let x_ticks = (0..labels)
        .filter_map(|k| {
            let i = k * (n - 1) / (labels - 1).max(1);
            let (at, anchor) = match k {
                0 if n > 7 => (0.0, "start"),
                5 if n > 7 => (1.0, "end"),
                _ => (0.5, "middle"),
            };
            Some(Tick {
                pos: r1(LEFT + (i as f64 + at) * slot),
                anchor,
                label: counts
                    .keys()
                    .nth(i)?
                    .format(t.format_date_short)
                    .to_string(),
            })
        })
        .collect();
    Chart {
        w: W,
        h: H,
        left: LEFT,
        right: RIGHT,
        top: TOP,
        plot_h: BASE - TOP,
        slot_w: r1(slot),
        y_ticks: (0..=steps)
            .map(|i| Tick {
                pos: r1(y(i * step)),
                anchor: "end",
                label: group_thousands(i * step, lang),
            })
            .collect(),
        x_ticks,
        cols: counts
            .iter()
            .enumerate()
            .map(|(i, (d, count))| {
                let slot_x = LEFT + i as f64 * slot;
                Column {
                    slot_x: r1(slot_x),
                    path: if *count > 0 {
                        let top = y(*count).min(BASE - 2.0);
                        column_path(slot_x + (slot - bar) / 2.0, bar, top, BASE)
                    } else {
                        String::new()
                    },
                    tip: format!(
                        "{}\n{}",
                        bucket.label(*d, t),
                        (t.stat_n_articles)(*count, &group_thousands(*count, lang))
                    ),
                }
            })
            .collect(),
        rows: counts
            .iter()
            .rev()
            .map(|(d, c)| (bucket.label(*d, t), group_thousands(*c, lang)))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Page

struct RangeLink {
    days: i64,
    label: String,
    current: bool,
}

struct FeedStat {
    id: i64,
    name: String,
    enabled: bool,
    count: String,
    per_day: String,
    share: String,
    /// Length of the bar, 0–100.
    bar: f64,
    latest: String,
    latest_abs: String,
}

#[derive(Template)]
#[template(path = "statistics.html")]
pub(super) struct StatisticsPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    ranges: Vec<RangeLink>,
    total: String,
    per_day: String,
    active: String,
    silent: String,
    top: Option<(String, String)>,
    chart_title: &'static str,
    /// None without articles in the period.
    chart: Option<Chart>,
    feeds: Vec<FeedStat>,
    hint: String,
}

fn decimal(v: f64, lang: Lang) -> String {
    format!("{v:.1}").replace('.', lang.tr().number_decimal_sep)
}

/// "12 %", "< 1 %"
fn share(count: i64, total: i64) -> String {
    match (count, total) {
        (0, _) | (_, 0) => "–".into(),
        (c, t) if c * 100 < t => "< 1 %".into(),
        (c, t) => format!("{:.0} %", c as f64 * 100.0 / t as f64),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct StatQuery {
    #[serde(default)]
    range: Option<String>,
}

pub(super) async fn statistics_page(
    State(s): State<AppState>,
    lang: Lang,
    Query(q): Query<StatQuery>,
) -> AppResult<Response> {
    let t = lang.tr();
    let now = db::now();
    let retention = s.digest.settings().await?.retention_days;
    let days = pick_range(q.range.as_deref(), retention);
    let bucket = if days > 92 { Bucket::Week } else { Bucket::Day };
    let today = local_date(now);
    let first = today - Days::new(days as u64 - 1);

    let articles = db::stats::published_since(&s.db, day_start(first)).await?;
    let mut per_bucket = BTreeMap::new();
    let mut d = bucket.start(first);
    while d <= today {
        per_bucket.insert(d, 0);
        d = bucket.next(d);
    }
    let mut per_feed: HashMap<i64, i64> = HashMap::new();
    for (feed, at) in &articles {
        *per_feed.entry(*feed).or_default() += 1;
        if let Some(n) = per_bucket.get_mut(&bucket.start(local_date(*at))) {
            *n += 1;
        }
    }

    let latest: HashMap<i64, i64> = db::stats::latest_per_feed(&s.db)
        .await?
        .into_iter()
        .collect();
    let count = |id: i64| per_feed.get(&id).copied().unwrap_or(0);
    let total = articles.len() as i64;
    let mut feeds = db::feeds::list(&s.db).await?;
    // Stable: feeds with the same count stay in alphabetical order.
    feeds.sort_by_key(|f| std::cmp::Reverse(count(f.id)));
    let max = feeds.first().map_or(0, |f| count(f.id));
    let active = feeds.iter().filter(|f| count(f.id) > 0).count();

    render(&StatisticsPage {
        t,
        lang,
        title: t.nav_stats.into(),
        nav: "stats",
        ranges: ranges(retention)
            .map(|d| RangeLink {
                days: d,
                label: (t.stat_range_days)(d),
                current: d == days,
            })
            .collect(),
        total: group_thousands(total, lang),
        per_day: (t.stat_per_day)(&decimal(total as f64 / days as f64, lang)),
        active: active.to_string(),
        silent: (t.stat_silent)((feeds.len() - active) as i64),
        top: feeds.first().filter(|_| max > 0).map(|f| {
            (
                f.display_name().to_string(),
                (t.stat_n_articles)(max, &group_thousands(max, lang)),
            )
        }),
        chart_title: match bucket {
            Bucket::Day => t.stat_chart_day,
            Bucket::Week => t.stat_chart_week,
        },
        chart: (total > 0).then(|| chart(&per_bucket, bucket, lang)),
        feeds: feeds
            .iter()
            .map(|f| {
                let n = count(f.id);
                let last = latest.get(&f.id).copied();
                FeedStat {
                    id: f.id,
                    name: f.display_name().to_string(),
                    enabled: f.enabled,
                    count: group_thousands(n, lang),
                    per_day: decimal(n as f64 / days as f64, lang),
                    share: share(n, total),
                    bar: r1(n as f64 * 100.0 / max.max(1) as f64),
                    latest: last.map_or_else(|| "–".into(), |ts| lang.ago(ts, now)),
                    latest_abs: lang.opt_datetime(last),
                }
            })
            .collect(),
        hint: (t.stat_hint)(retention),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_nice_steps() {
        for (max, step) in [(0, 1), (3, 1), (9, 5), (40, 10), (900, 500)] {
            assert_eq!(nice_step(max), step, "{max}");
        }
    }

    #[test]
    fn ranges_stay_within_the_retention() {
        assert_eq!(pick_range(None, 90), 30);
        assert_eq!(pick_range(Some("90"), 90), 90);
        assert_eq!(pick_range(Some("365"), 90), 30);
        assert_eq!(pick_range(Some("365"), 400), 365);
        assert_eq!(pick_range(None, 7), 7);
        assert_eq!(pick_range(Some("nonsense"), 90), 30);
    }

    #[test]
    fn weeks_start_on_monday() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(); // a Thursday
        let monday = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        assert_eq!(Bucket::Week.start(d), monday);
        assert_eq!(Bucket::Day.start(d), d);
        assert_eq!(local_date(day_start(d)), d);
    }

    #[test]
    fn shares() {
        assert_eq!(share(0, 10), "–");
        assert_eq!(share(1, 1000), "< 1 %");
        assert_eq!(share(1, 4), "25 %");
    }
}
