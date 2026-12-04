//! Google Reader API (the dialect spoken by FreshRSS and Miniflux), so reader
//! apps such as Capy Reader, Reeder, NetNewsWire or FeedMe can sync with
//! oxwire: subscriptions, articles, read and starred state.
//!
//! Served at the root (`/accounts/ClientLogin`, `/reader/api/0/…`) and,
//! for apps that expect a FreshRSS address, under `/api/greader.php`.
//!
//! Feeds map to `feed/<id>`, the feed's default topic maps to the label
//! (folder) `user/-/label/<topic>`. Item ids are article ids.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use serde_json::{Value, json};
use tower_http::limit::RequestBodyLimitLayer;

use crate::{
    app::AppState,
    db::{self, Db, feeds::Feed},
    util::sha256_hex,
};

const READING_LIST: &str = "user/-/state/com.google/reading-list";
const STATE_READ: &str = "user/-/state/com.google/read";
const STATE_STARRED: &str = "user/-/state/com.google/starred";
const STATE_KEPT_UNREAD: &str = "user/-/state/com.google/kept-unread";
const ITEM_PREFIX: &str = "tag:google.com,2005:reader/item/";

pub fn router(state: AppState) -> Router<AppState> {
    let api = Router::new()
        .route("/token", get(token))
        .route("/user-info", get(user_info))
        .route("/subscription/list", get(subscription_list))
        .route("/subscription/export", get(subscription_export))
        .route("/subscription/edit", post(subscription_edit))
        .route("/subscription/quickadd", post(quickadd))
        .route("/tag/list", get(tag_list))
        .route("/unread-count", get(unread_count))
        .route("/stream/items/ids", get(stream_item_ids))
        .route("/stream/items/contents", any(stream_item_contents))
        .route("/stream/contents", get(stream_contents))
        .route("/stream/contents/{*stream}", get(stream_contents_path))
        .route("/edit-tag", post(edit_tag))
        .route("/mark-all-as-read", post(mark_all_as_read))
        .layer(middleware::from_fn_with_state(state, require_auth));
    let inner = Router::new()
        .route("/accounts/ClientLogin", any(client_login))
        .nest("/reader/api/0", api);
    Router::new()
        .nest("/api/greader.php", inner.clone())
        .merge(inner)
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
}

// ---------------------------------------------------------------------------
// Plumbing

type ApiResult = Result<Response, ApiError>;

pub struct ApiError(StatusCode, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!(error = ?e, "reader API request failed");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

fn bad(msg: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg)
}

fn ok_text() -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "OK").into_response()
}

/// Query string and form body merged; keys may repeat (`i`, `a`, `r`).
struct Params(Vec<(String, String)>);

impl Params {
    fn new(uri: &Uri, body: &[u8]) -> Self {
        let mut v: Vec<(String, String)> = uri
            .query()
            .map(|q| {
                url::form_urlencoded::parse(q.as_bytes())
                    .into_owned()
                    .collect()
            })
            .unwrap_or_default();
        v.extend(url::form_urlencoded::parse(body).into_owned());
        Params(v)
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }

    fn all(&self, k: &str) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .filter(move |(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    }

    fn int(&self, k: &str) -> Option<i64> {
        self.get(k).and_then(|v| v.trim().parse().ok())
    }
}

fn auth_token(h: &HeaderMap) -> Option<&str> {
    let v = h.get(header::AUTHORIZATION)?.to_str().ok()?;
    let rest = v.strip_prefix("GoogleLogin")?.trim_start();
    let token = rest.strip_prefix("auth=")?.trim();
    (!token.is_empty()).then_some(token)
}

async fn require_auth(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let ok = match auth_token(req.headers()) {
        Some(t) => db::greader::verify_token(&s.db, t).await.unwrap_or(false),
        None => false,
    };
    if !ok {
        return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    }
    next.run(req).await
}

/// `user/-/label/x`, `user/1/label/x` → `label/x`; other ids unchanged.
fn normalize_stream(s: &str) -> &str {
    match s.strip_prefix("user/") {
        Some(rest) => rest.split_once('/').map(|(_, r)| r).unwrap_or(rest),
        None => s,
    }
}

/// Short (decimal) or long (`tag:…/item/<hex>`) item id → article id.
pub fn parse_item_id(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix(ITEM_PREFIX) {
        return u64::from_str_radix(hex, 16).ok().map(|v| v as i64);
    }
    if let Ok(v) = s.parse::<i64>() {
        return Some(v);
    }
    (s.len() == 16)
        .then(|| u64::from_str_radix(s, 16).ok().map(|v| v as i64))
        .flatten()
}

pub fn long_item_id(id: i64) -> String {
    format!("{ITEM_PREFIX}{:016x}", id as u64)
}

fn label_id(name: &str) -> String {
    format!("user/-/label/{name}")
}

// ---------------------------------------------------------------------------
// Login

async fn client_login(State(s): State<AppState>, uri: Uri, body: Bytes) -> ApiResult {
    let p = Params::new(&uri, &body);
    let (Some(user), Some(pw)) = (p.get("Email"), p.get("Passwd")) else {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Error=BadAuthentication",
        ));
    };
    if !db::greader::check_login(&s.db, user, pw).await? {
        tracing::warn!("reader API login failed");
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Error=BadAuthentication",
        ));
    }
    let token = db::greader::issue_token(&s.db).await?;
    tracing::info!("reader API login");
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("SID={token}\nLSID=null\nAuth={token}\n"),
    )
        .into_response())
}

/// Write token (`T` parameter). Requests are already authenticated by the
/// header, so it is accepted but not required on writes.
async fn token(headers: HeaderMap) -> Response {
    let t = auth_token(&headers).map(sha256_hex).unwrap_or_default();
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{}\n", &t[..t.len().min(57)]),
    )
        .into_response()
}

async fn user_info(State(s): State<AppState>) -> ApiResult {
    let user = db::greader::user(&s.db).await?;
    Ok(Json(json!({
        "userId": "1",
        "userName": user,
        "userProfileId": "1",
        "userEmail": "",
    }))
    .into_response())
}

// ---------------------------------------------------------------------------
// Subscriptions and labels

struct FeedInfo {
    feed: Feed,
    topic: Option<String>,
}

async fn feeds_with_topics(db: &Db) -> anyhow::Result<Vec<FeedInfo>> {
    Ok(db::feeds::overview_all(db)
        .await?
        .into_iter()
        .map(|o| FeedInfo {
            feed: o.feed,
            topic: o.topic_name,
        })
        .collect())
}

async fn subscription_list(State(s): State<AppState>) -> ApiResult {
    let subs: Vec<Value> = feeds_with_topics(&s.db)
        .await?
        .into_iter()
        .map(|fi| {
            let f = &fi.feed;
            json!({
                "id": format!("feed/{}", f.id),
                "title": f.display_name(),
                "categories": fi.topic.iter().map(|t| json!({"id": label_id(t), "label": t})).collect::<Vec<_>>(),
                "url": f.url,
                "htmlUrl": f.site_url.clone().unwrap_or_else(|| f.url.clone()),
                "iconUrl": "",
                "firstitemmsec": (f.created_at * 1000).to_string(),
                "sortid": format!("{:08X}", f.id),
            })
        })
        .collect();
    Ok(Json(json!({ "subscriptions": subs })).into_response())
}

async fn subscription_export(State(s): State<AppState>) -> ApiResult {
    let xml = crate::opml::export(&s.db).await?;
    Ok(([(header::CONTENT_TYPE, "text/x-opml; charset=utf-8")], xml).into_response())
}

async fn tag_list(State(s): State<AppState>) -> ApiResult {
    let mut tags = vec![json!({ "id": STATE_STARRED, "sortid": "A0000001" })];
    for t in db::topics::list(&s.db).await? {
        tags.push(json!({ "id": label_id(&t.name), "type": "folder", "sortid": format!("B{:07X}", t.id) }));
    }
    Ok(Json(json!({ "tags": tags })).into_response())
}

async fn unread_count(State(s): State<AppState>) -> ApiResult {
    let rows: Vec<(i64, Option<String>, i64, Option<i64>)> = sqlx::query_as(
        "SELECT f.id, t.name, count(a.id), max(a.first_seen_at)
         FROM feeds f
         LEFT JOIN topics t ON t.id = f.default_topic_id
         JOIN articles a ON a.feed_id = f.id AND a.read_at IS NULL
         GROUP BY f.id",
    )
    .fetch_all(&s.db)
    .await?;
    let usec = |t: Option<i64>| (t.unwrap_or(0) * 1_000_000).to_string();
    let mut out = Vec::new();
    let mut labels: Vec<(String, i64, Option<i64>)> = Vec::new();
    let (mut total, mut newest) = (0, None::<i64>);
    for (feed, topic, n, last) in rows {
        out.push(json!({ "id": format!("feed/{feed}"), "count": n, "newestItemTimestampUsec": usec(last) }));
        total += n;
        newest = newest.max(last);
        if let Some(t) = topic {
            match labels.iter_mut().find(|l| l.0 == t) {
                Some(l) => {
                    l.1 += n;
                    l.2 = l.2.max(last);
                }
                None => labels.push((t, n, last)),
            }
        }
    }
    for (t, n, last) in labels {
        out.push(json!({ "id": label_id(&t), "count": n, "newestItemTimestampUsec": usec(last) }));
    }
    out.push(
        json!({ "id": READING_LIST, "count": total, "newestItemTimestampUsec": usec(newest) }),
    );
    Ok(Json(json!({ "max": total.max(1000), "unreadcounts": out })).into_response())
}

/// `feed/<id>` or `feed/<url>`.
async fn resolve_feed(db: &Db, stream: &str) -> anyhow::Result<Option<Feed>> {
    let Some(rest) = stream.strip_prefix("feed/") else {
        return Ok(None);
    };
    if let Ok(id) = rest.parse::<i64>() {
        return db::feeds::get(db, id).await;
    }
    let normalized = url::Url::parse(rest)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| rest.to_string());
    db::feeds::find_by_url(db, &normalized).await
}

async fn topic_for_label(db: &Db, label: &str) -> anyhow::Result<Option<i64>> {
    let Some(name) = normalize_stream(label).strip_prefix("label/") else {
        return Ok(None);
    };
    Ok(db::topics::find_by_name(db, name).await?.map(|t| t.id))
}

/// Add a feed by URL (also used by quickadd). Returns (feed, created).
async fn add_feed(
    s: &AppState,
    raw: &str,
    title: Option<&str>,
    topic: Option<i64>,
) -> Result<(Feed, bool), ApiError> {
    let raw = raw.strip_prefix("feed/").unwrap_or(raw).trim();
    let u = crate::discover::normalize(raw).ok_or(bad("invalid feed URL"))?;
    if let Some(f) = db::feeds::find_by_url(&s.db, u.as_str()).await? {
        return Ok((f, false));
    }
    // Apps often pass a website address: take the first feed it announces.
    let url = match crate::discover::discover(s.poller.http(), &u).await {
        Ok(found) => {
            found
                .into_iter()
                .next()
                .ok_or(bad("no feed found at this address"))?
                .url
        }
        // Unreachable right now: subscribe anyway, polling will retry.
        Err(_) => u.to_string(),
    };
    if let Some(f) = db::feeds::find_by_url(&s.db, &url).await? {
        return Ok((f, false));
    }
    let id = db::feeds::create(
        &s.db,
        &db::feeds::NewFeed {
            url,
            custom_title: title.map(str::to_string),
            site_url: None,
            default_topic_id: topic,
        },
    )
    .await?
    .ok_or(bad("feed exists"))?;
    s.poller.wake();
    let f = db::feeds::get(&s.db, id)
        .await?
        .ok_or(bad("feed vanished"))?;
    tracing::info!(feed = %f.url, "feed added via reader API");
    Ok((f, true))
}

async fn subscription_edit(State(s): State<AppState>, uri: Uri, body: Bytes) -> ApiResult {
    let p = Params::new(&uri, &body);
    let ac = p.get("ac").unwrap_or("edit");
    let streams: Vec<&str> = p.all("s").collect();
    if streams.is_empty() {
        return Err(bad("missing s"));
    }
    let add_topic = match p.get("a") {
        Some(l) => topic_for_label(&s.db, l).await?,
        None => None,
    };
    for stream in streams {
        match ac {
            "subscribe" => {
                add_feed(&s, stream, p.get("t"), add_topic).await?;
            }
            "unsubscribe" => {
                if let Some(f) = resolve_feed(&s.db, stream).await? {
                    db::feeds::delete(&s.db, f.id).await?;
                    tracing::info!(feed = %f.url, "feed removed via reader API");
                }
            }
            "edit" => {
                let Some(f) = resolve_feed(&s.db, stream).await? else {
                    return Err(ApiError(StatusCode::NOT_FOUND, "unknown feed"));
                };
                let mut topic = f.default_topic_id;
                if let Some(l) = p.get("r")
                    && topic_for_label(&s.db, l).await? == topic
                {
                    topic = None;
                }
                if add_topic.is_some() {
                    topic = add_topic;
                }
                let title = p.get("t").or(f.custom_title.as_deref());
                db::feeds::update(&s.db, f.id, &f.url, title, topic, f.enabled).await?;
            }
            _ => return Err(bad("unknown ac")),
        }
    }
    Ok(ok_text())
}

async fn quickadd(State(s): State<AppState>, uri: Uri, body: Bytes) -> ApiResult {
    let p = Params::new(&uri, &body);
    let q = p.get("quickadd").ok_or(bad("missing quickadd"))?;
    let (f, _) = add_feed(&s, q, None, None).await?;
    Ok(Json(json!({
        "numResults": 1,
        "query": f.url,
        "streamId": format!("feed/{}", f.id),
        "streamName": f.display_name(),
    }))
    .into_response())
}

// ---------------------------------------------------------------------------
// Streams

#[derive(Debug, Default)]
struct StreamQuery {
    feed_id: Option<i64>,
    topic_id: Option<i64>,
    unread_only: bool,
    read_only: bool,
    starred_only: bool,
    exclude_starred: bool,
    /// Only items first seen at/after this time (seconds).
    since: Option<i64>,
    /// Only items first seen before this time (seconds).
    until: Option<i64>,
    oldest_first: bool,
    after: Option<(i64, i64)>,
    limit: i64,
    /// The stream does not exist: return nothing.
    empty: bool,
}

/// Apply a stream id as include (`s`, `it`) or exclude (`xt`) filter.
async fn apply_stream(
    db: &Db,
    q: &mut StreamQuery,
    stream: &str,
    exclude: bool,
) -> anyhow::Result<()> {
    let n = normalize_stream(stream);
    match (n, exclude) {
        ("state/com.google/reading-list", false) => {}
        ("state/com.google/read", false) => q.read_only = true,
        ("state/com.google/read", true) => q.unread_only = true,
        ("state/com.google/kept-unread", false) => q.unread_only = true,
        ("state/com.google/kept-unread", true) => q.read_only = true,
        ("state/com.google/starred", false) => q.starred_only = true,
        ("state/com.google/starred", true) => q.exclude_starred = true,
        (other, false) if other.starts_with("feed/") => match resolve_feed(db, other).await? {
            Some(f) => q.feed_id = Some(f.id),
            None => q.empty = true,
        },
        (other, false) if other.starts_with("label/") => match topic_for_label(db, other).await? {
            Some(t) => q.topic_id = Some(t),
            None => q.empty = true,
        },
        // Unsupported excludes and states are ignored.
        _ => {}
    }
    Ok(())
}

async fn stream_query(
    db: &Db,
    p: &Params,
    stream: Option<&str>,
    max: i64,
) -> anyhow::Result<StreamQuery> {
    let mut q = StreamQuery {
        limit: p.int("n").unwrap_or(20).clamp(1, max),
        oldest_first: p.get("r") == Some("o"),
        since: p.int("ot").filter(|v| *v > 0),
        until: p.int("nt").filter(|v| *v > 0),
        after: p
            .get("c")
            .and_then(|c| c.split_once('_'))
            .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))),
        ..Default::default()
    };
    if let Some(s) = stream.or(p.get("s")) {
        apply_stream(db, &mut q, s, false).await?;
    }
    for it in p.all("it") {
        apply_stream(db, &mut q, it, false).await?;
    }
    for xt in p.all("xt") {
        apply_stream(db, &mut q, xt, true).await?;
    }
    Ok(q)
}

macro_rules! stream_where {
    () => {
        " FROM articles a JOIN feeds f ON f.id = a.feed_id
          WHERE (?1 IS NULL OR a.feed_id = ?1)
            AND (?2 IS NULL OR f.default_topic_id = ?2)
            AND (?3 = 0 OR a.read_at IS NULL)
            AND (?4 = 0 OR a.read_at IS NOT NULL)
            AND (?5 = 0 OR a.starred_at IS NOT NULL)
            AND (?6 = 0 OR a.starred_at IS NULL)
            AND (?7 IS NULL OR a.first_seen_at >= ?7)
            AND (?8 IS NULL OR a.first_seen_at < ?8)"
    };
}

/// Matching (id, first_seen_at), plus a continuation if there are more.
async fn query_ids(db: &Db, q: &StreamQuery) -> anyhow::Result<(Vec<(i64, i64)>, Option<String>)> {
    if q.empty {
        return Ok((vec![], None));
    }
    let (ct, cid) = q.after.unzip();
    let sql = if q.oldest_first {
        concat!(
            "SELECT a.id, a.first_seen_at",
            stream_where!(),
            " AND (?9 IS NULL OR a.first_seen_at > ?9 OR (a.first_seen_at = ?9 AND a.id > ?10))
              ORDER BY a.first_seen_at, a.id LIMIT ?11"
        )
    } else {
        concat!(
            "SELECT a.id, a.first_seen_at",
            stream_where!(),
            " AND (?9 IS NULL OR a.first_seen_at < ?9 OR (a.first_seen_at = ?9 AND a.id < ?10))
              ORDER BY a.first_seen_at DESC, a.id DESC LIMIT ?11"
        )
    };
    let mut rows: Vec<(i64, i64)> = sqlx::query_as(sql)
        .bind(q.feed_id)
        .bind(q.topic_id)
        .bind(q.unread_only)
        .bind(q.read_only)
        .bind(q.starred_only)
        .bind(q.exclude_starred)
        .bind(q.since)
        .bind(q.until)
        .bind(ct)
        .bind(cid)
        .bind(q.limit + 1)
        .fetch_all(db)
        .await?;
    let more = rows.len() as i64 > q.limit;
    rows.truncate(q.limit as usize);
    let cont = more
        .then(|| rows.last().map(|(id, ts)| format!("{ts}_{id}")))
        .flatten();
    Ok((rows, cont))
}

async fn stream_item_ids(State(s): State<AppState>, uri: Uri) -> ApiResult {
    let p = Params::new(&uri, &[]);
    let q = stream_query(&s.db, &p, None, 10_000).await?;
    let (rows, cont) = query_ids(&s.db, &q).await?;
    let refs: Vec<Value> = rows
        .iter()
        .map(|(id, ts)| {
            json!({
                "id": id.to_string(),
                "directStreamIds": [],
                "timestampUsec": (ts * 1_000_000).to_string(),
            })
        })
        .collect();
    let mut out = json!({ "itemRefs": refs });
    if let Some(c) = cont {
        out["continuation"] = json!(c);
    }
    Ok(Json(out).into_response())
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: i64,
    feed_id: i64,
    feed_name: String,
    site_url: Option<String>,
    feed_url: String,
    topic: Option<String>,
    title: String,
    summary: String,
    content_html: Option<String>,
    url: Option<String>,
    image_url: Option<String>,
    author: Option<String>,
    published_at: Option<i64>,
    first_seen_at: i64,
    read_at: Option<i64>,
    starred_at: Option<i64>,
}

async fn load_items(db: &Db, ids: &[i64]) -> anyhow::Result<Vec<ItemRow>> {
    let mut out = Vec::with_capacity(ids.len());
    // One small query per id keeps the SQL static; ids come in pages of ≤1000.
    for id in ids {
        if let Some(r) = sqlx::query_as::<_, ItemRow>(
            "SELECT a.id, a.feed_id,
                    coalesce(nullif(f.custom_title, ''), nullif(f.title, ''), f.url) AS feed_name,
                    f.site_url, f.url AS feed_url, t.name AS topic,
                    a.title, a.summary, a.content_html, a.url, a.image_url, a.author,
                    a.published_at, a.first_seen_at, a.read_at, a.starred_at
             FROM articles a JOIN feeds f ON f.id = a.feed_id
             LEFT JOIN topics t ON t.id = f.default_topic_id
             WHERE a.id = ?",
        )
        .bind(id)
        .fetch_optional(db)
        .await?
        {
            out.push(r);
        }
    }
    Ok(out)
}

fn image_type(u: &str) -> &'static str {
    let path = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
    match path.rsplit('.').next() {
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("svg") => "image/svg+xml",
        _ => "image/jpeg",
    }
}

fn item_json(r: &ItemRow) -> Value {
    let mut categories = vec![json!(READING_LIST)];
    if r.read_at.is_some() {
        categories.push(json!(STATE_READ));
    } else {
        categories.push(json!(STATE_KEPT_UNREAD));
    }
    if r.starred_at.is_some() {
        categories.push(json!(STATE_STARRED));
    }
    if let Some(t) = &r.topic {
        categories.push(json!(label_id(t)));
    }
    let html = r
        .content_html
        .clone()
        .unwrap_or_else(|| format!("<p>{}</p>", html_escape::encode_text(&r.summary)));
    let published = r.published_at.unwrap_or(r.first_seen_at);
    let links: Vec<Value> = r
        .url
        .iter()
        .map(|u| json!({ "href": u, "type": "text/html" }))
        .collect();
    let mut item = json!({
        "id": long_item_id(r.id),
        "crawlTimeMsec": (r.first_seen_at * 1000).to_string(),
        "timestampUsec": (r.first_seen_at * 1_000_000).to_string(),
        "published": published,
        "updated": published,
        "title": r.title,
        "canonical": links,
        "alternate": links,
        "categories": categories,
        "origin": {
            "streamId": format!("feed/{}", r.feed_id),
            "title": r.feed_name,
            "htmlUrl": r.site_url.clone().unwrap_or_else(|| r.feed_url.clone()),
        },
        "summary": { "direction": "ltr", "content": html },
        "content": { "direction": "ltr", "content": html },
        "author": r.author.clone().unwrap_or_default(),
    });
    if let Some(img) = &r.image_url {
        item["enclosure"] = json!([{ "href": img, "type": image_type(img) }]);
    }
    item
}

fn items_response(stream_id: &str, items: &[ItemRow], cont: Option<String>) -> Response {
    let mut out = json!({
        "id": stream_id,
        "updated": db::now(),
        "items": items.iter().map(item_json).collect::<Vec<_>>(),
    });
    if let Some(c) = cont {
        out["continuation"] = json!(c);
    }
    Json(out).into_response()
}

async fn stream_item_contents(State(s): State<AppState>, uri: Uri, body: Bytes) -> ApiResult {
    let p = Params::new(&uri, &body);
    let ids: Vec<i64> = p.all("i").filter_map(parse_item_id).take(1000).collect();
    let items = load_items(&s.db, &ids).await?;
    Ok(items_response(READING_LIST, &items, None))
}

async fn contents(s: &AppState, p: &Params, stream: Option<&str>) -> ApiResult {
    let q = stream_query(&s.db, p, stream, 1000).await?;
    let (rows, cont) = query_ids(&s.db, &q).await?;
    let ids: Vec<i64> = rows.iter().map(|(id, _)| *id).collect();
    let items = load_items(&s.db, &ids).await?;
    let id = stream.or(p.get("s")).unwrap_or(READING_LIST);
    Ok(items_response(id, &items, cont))
}

async fn stream_contents(State(s): State<AppState>, uri: Uri) -> ApiResult {
    contents(&s, &Params::new(&uri, &[]), None).await
}

async fn stream_contents_path(
    State(s): State<AppState>,
    Path(stream): Path<String>,
    uri: Uri,
) -> ApiResult {
    contents(&s, &Params::new(&uri, &[]), Some(&stream)).await
}

// ---------------------------------------------------------------------------
// Writes

async fn edit_tag(State(s): State<AppState>, uri: Uri, body: Bytes) -> ApiResult {
    let p = Params::new(&uri, &body);
    let ids: Vec<i64> = p.all("i").filter_map(parse_item_id).collect();
    if ids.is_empty() {
        return Err(bad("missing i"));
    }
    for (tags, add) in [
        (p.all("a").collect::<Vec<_>>(), true),
        (p.all("r").collect(), false),
    ] {
        for tag in tags {
            match normalize_stream(tag) {
                "state/com.google/read" => {
                    db::articles::set_read(&s.db, &ids, add).await?;
                }
                "state/com.google/kept-unread" => {
                    db::articles::set_read(&s.db, &ids, !add).await?;
                }
                "state/com.google/starred" => {
                    db::articles::set_starred(&s.db, &ids, add).await?;
                }
                // Labels on single items are not supported; ignore quietly.
                _ => {}
            }
        }
    }
    Ok(ok_text())
}

async fn mark_all_as_read(State(s): State<AppState>, uri: Uri, body: Bytes) -> ApiResult {
    let p = Params::new(&uri, &body);
    let stream = p.get("s").ok_or(bad("missing s"))?;
    // `ts` is in microseconds; without it, everything up to now.
    let until = p
        .int("ts")
        .map(|us| us / 1_000_000)
        .filter(|t| *t > 0)
        .unwrap_or_else(db::now);
    let mut q = StreamQuery::default();
    apply_stream(&s.db, &mut q, stream, false).await?;
    if q.empty {
        return Ok(ok_text());
    }
    db::articles::mark_all_read(&s.db, q.feed_id, q.topic_id, until).await?;
    Ok(ok_text())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_ids_round_trip() {
        assert_eq!(
            long_item_id(123),
            "tag:google.com,2005:reader/item/000000000000007b"
        );
        assert_eq!(
            parse_item_id("tag:google.com,2005:reader/item/000000000000007b"),
            Some(123)
        );
        assert_eq!(parse_item_id("123"), Some(123));
        assert_eq!(parse_item_id("000000000000007b"), Some(123));
        assert_eq!(parse_item_id("nope"), None);
    }

    #[test]
    fn streams_normalize() {
        assert_eq!(
            normalize_stream("user/-/state/com.google/read"),
            "state/com.google/read"
        );
        assert_eq!(normalize_stream("user/1/label/Tech"), "label/Tech");
        assert_eq!(normalize_stream("feed/12"), "feed/12");
    }
}
