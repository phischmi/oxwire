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
pub(super) struct ArticlePage {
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

pub(super) async fn article_page(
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
pub(super) async fn article_fulltext(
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
            t: lang.t(),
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
