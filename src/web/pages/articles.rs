//! Reading: article lists, reading view, read/star state.

use super::*;

#[derive(Debug, Default, Deserialize)]
pub(super) struct ArticleQuery {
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
    /// Unread view: keep articles read since this time, so the list looks the
    /// same when coming back from an article (see [`article_page`]).
    #[serde(default)]
    seen: Option<String>,
    #[serde(flatten)]
    flash: Flash,
}

#[derive(Template)]
#[template(path = "articles.html")]
pub(super) struct ArticlesPage {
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

pub(super) fn list_url(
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

pub(super) const ARTICLES_PER_PAGE: i64 = 50;

pub(super) async fn articles_page(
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

    let seen = opt_id(&aq.seen);
    let mut more_link = None;
    let articles: Vec<ArticleVm> = if q.is_empty() {
        let rows = db::articles::list(
            &s.db,
            &db::articles::ListFilter {
                feed_id: feed,
                topic_id: topic,
                unread_only: view == "unread",
                read_since: seen,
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
        .unwrap_or_else(|| lang.tr().articles_articles.into());
    let unread = db::articles::count_unread(&s.db).await?;
    let pending = s.digest.count_pending().await?;
    let mut resp = render(&ArticlesPage {
        t: lang.tr(),
        lang,
        title: heading.clone(),
        nav: "articles",
        flash: aq.flash,
        heading,
        counts_line: (lang.tr().articles_counts)(&unread, &pending),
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
    })?;
    // The browser's back button must not show an outdated read state.
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

/// Remove query parameters from a local path.
fn without_params(path: &str, names: &[&str]) -> String {
    let Some((p, query)) = path.split_once('?') else {
        return path.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|kv| !names.contains(&kv.split('=').next().unwrap_or("")))
        .collect();
    if kept.is_empty() {
        p.to_string()
    } else {
        format!("{p}?{}", kept.join("&"))
    }
}

fn query_param(path: &str, name: &str) -> Option<String> {
    let (_, query) = path.split_once('?')?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

fn is_list(path: &str) -> bool {
    path == "/articles" || path.starts_with("/articles?")
}

/// The list an article was opened from: handed on from article to article
/// (`?back=`), else the Referer, else the unread list. For the unread list,
/// `seen` keeps the articles read since then in it.
fn list_of(explicit: Option<&str>, headers: &HeaderMap, seen: i64) -> String {
    let list = explicit
        .map(str::to_string)
        .or_else(|| referer_path(headers))
        .filter(|p| is_list(p))
        .unwrap_or_else(|| "/articles".into());
    let list = without_params(&list, &["ok", "err"]);
    let unread = !matches!(
        query_param(&list, "view").as_deref(),
        Some("all" | "starred")
    );
    if !unread || query_param(&list, "seen").is_some() {
        return list;
    }
    let sep = if list.contains('?') { '&' } else { '?' };
    format!("{list}{sep}seen={seen}")
}

/// Address of an article that leads back to `list`.
fn article_url(id: i64, list: &str) -> String {
    let q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("back", list)
        .finish();
    format!("/articles/{id}?{q}")
}

#[derive(Debug, Deserialize)]
pub(super) struct ArticleParams {
    #[serde(default)]
    back: Option<String>,
    #[serde(flatten)]
    flash: Flash,
}

#[derive(Template)]
#[template(path = "article.html")]
pub(super) struct ArticlePage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    a: ArticleVm,
    author: Option<String>,
    content: Option<String>,
    /// Blocks removed as recurring boilerplate.
    boilerplate: Option<String>,
    full_article: bool,
    /// Entry of oxwire's own digest feed: no full text, no ack badge.
    is_digest: bool,
    show_hero: bool,
    back: String,
    /// This page, with the way back.
    here: String,
    newer: Option<String>,
    older: Option<String>,
    next_unread: Option<String>,
}

pub(super) async fn article_page(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    Query(params): Query<ArticleParams>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let mut row = db::articles::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let now = db::now();
    // A reload of the page still counts as just read.
    let seen = row.read_at.filter(|r| now - r < 3600).unwrap_or(now);
    // Opening an article marks it as read.
    if row.read_at.is_none() {
        db::articles::set_read(&s.db, &[id], true).await?;
        row.read_at = Some(now);
    }
    let content = db::articles::content_html(&s.db, id).await?;
    let boilerplate = db::articles::boilerplate_html(&s.db, id).await?;
    let full_article =
        db::articles::fulltext_state(&s.db, id).await? == Some(crate::fulltext::STATE_FULL);
    let is_digest = db::feeds::get(&s.db, row.feed_id)
        .await?
        .is_some_and(|f| f.is_digest());
    let (newer, older) = db::articles::neighbours(&s.db, &row).await?;
    let next_unread = db::articles::next_unread(&s.db, &row).await?;
    let author = row.author.clone();
    let a = ArticleVm::from_row(row, db::now(), lang);
    let list = list_of(params.back.as_deref(), &headers, seen);
    let link = |id: Option<i64>| id.map(|id| article_url(id, &list));
    // Feeds often repeat the preview image in the text (in another size).
    let show_hero = a.image.is_some() && content.as_deref().is_none_or(|h| !h.contains("<img"));
    render(&ArticlePage {
        t: lang.tr(),
        lang,
        title: a.title.clone(),
        nav: "articles",
        flash: params.flash,
        author,
        content,
        boilerplate,
        full_article,
        is_digest,
        show_hero,
        back: format!("{list}#article-{id}"),
        here: article_url(id, &list),
        newer: link(newer),
        older: link(older),
        next_unread: link(next_unread),
        a,
    })
}

/// Fetch the full article now (button in the reading view), regardless of
/// the full-text settings.
pub(super) async fn article_fulltext(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Response> {
    db::articles::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let back = referer_path(&headers)
        .and_then(|p| query_param(&p, "back"))
        .filter(|p| is_list(p))
        .map_or_else(|| format!("/articles/{id}"), |list| article_url(id, &list));
    Ok(match s.poller.fulltext.process(id, true).await? {
        crate::fulltext::Outcome::Replaced => {
            redirect_ok(&back, lang.tr().articles_full_article_loaded)
        }
        crate::fulltext::Outcome::Kept => redirect_err(&back, lang.tr().articles_fulltext_kept),
        crate::fulltext::Outcome::Failed(e) => redirect_err(
            &back,
            &format!("{}: {e}", lang.tr().articles_could_not_load_article),
        ),
    })
}

#[derive(Debug, Deserialize)]
pub(super) struct FlagForm {
    value: String,
    #[serde(default)]
    back: Option<String>,
}

pub(super) async fn article_flag(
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
            t: lang.tr(),
            a: ArticleVm::from_row(row, db::now(), lang),
        });
    }
    Ok(Redirect::to(&back_path(f.back.as_deref(), headers, "/articles")).into_response())
}

pub(super) async fn article_set_read(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(f): Form<FlagForm>,
) -> AppResult<Response> {
    article_flag(&s, lang, id, &headers, &f, false).await
}

pub(super) async fn article_set_star(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(f): Form<FlagForm>,
) -> AppResult<Response> {
    article_flag(&s, lang, id, &headers, &f, true).await
}

#[derive(Debug, Deserialize)]
pub(super) struct MarkAllForm {
    until: i64,
    #[serde(default)]
    feed: Option<String>,
    #[serde(default)]
    topic: Option<String>,
}

pub(super) async fn articles_mark_all_read(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Form(f): Form<MarkAllForm>,
) -> AppResult<Response> {
    let n = db::articles::mark_all_read(&s.db, opt_id(&f.feed), opt_id(&f.topic), f.until).await?;
    let back = back_path(None, &headers, "/articles");
    // Drop an old flash message, and do not keep what was just read.
    let back = without_params(&back, &["ok", "err", "seen"]);
    Ok(redirect_ok(
        &back,
        &(lang.tr().articles_marked_read)(n as i64),
    ))
}
