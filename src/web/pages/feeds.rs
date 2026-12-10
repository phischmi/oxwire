//! Feeds: list, add (with discovery), edit, OPML import/export, filter rules.

use super::*;

#[derive(Template)]
#[template(path = "feeds.html")]
pub(super) struct FeedsPage {
    t: Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    feeds: Vec<FeedVm>,
    topics: Vec<Topic>,
    filters: Vec<FilterVm>,
}

pub(super) struct FilterVm {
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
        let t = lang.tr();
        let keep = r.rule.mode == "keep";
        Self {
            id: r.rule.id,
            scope: r
                .feed_name
                .unwrap_or_else(|| t.get("filter_all_feeds").into()),
            keep,
            mode: if keep {
                t.get("filter_keep")
            } else {
                t.get("filter_block")
            },
            field: match r.rule.field.as_str() {
                "title" => t.get("filter_field_title"),
                "url" => t.get("filter_field_url"),
                _ => t.get("filter_field_text"),
            },
            delete_confirm: lang.tf("feeds.filter_delete_confirm", &[("terms", &r.rule.terms)]),
            terms: r.rule.terms,
            hits: r.hits,
        }
    }
}

#[derive(Template)]
#[template(path = "feed_row.html")]
pub(super) struct FeedRow {
    t: Tr,
    f: FeedVm,
}

pub(super) async fn feeds_page(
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
        t: lang.tr(),
        lang,
        title: lang.t("nav_feeds").into(),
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
pub(super) struct FilterForm {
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

pub(super) async fn filter_add(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<FilterForm>,
) -> AppResult<Response> {
    const BACK: &str = "/feeds#filters";
    if db::filters::parse_terms(&f.terms).is_empty() {
        return Ok(redirect_err(BACK, lang.t("feeds.keyword_missing")));
    }
    let feed_id = opt_id(&f.feed_id);
    if let Some(id) = feed_id
        && db::feeds::get(&s.db, id).await?.is_none()
    {
        return Err(AppError::NotFound);
    }
    db::filters::create(&s.db, feed_id, &f.mode, &f.field, &f.terms).await?;
    let mut msg = lang.t("feeds.filter_rule_added").to_string();
    if f.apply.as_deref() == Some("1") {
        let rules = db::filters::load(&s.db).await?;
        let n = db::filters::apply_existing(&s.db, &rules).await?;
        msg = format!("{msg} {}", lang.plural("feeds.filtered_existing", n as i64));
    }
    Ok(redirect_ok(BACK, &msg))
}

pub(super) async fn filter_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::filters::delete(&s.db, id).await?;
    Ok(redirect_ok(
        "/feeds#filters",
        lang.t("feeds.filter_rule_deleted"),
    ))
}

#[derive(Debug, Deserialize)]
pub(super) struct FeedForm {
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
    /// Edit form only: checkbox, present = remove recurring blocks.
    #[serde(default)]
    strip_boilerplate: Option<String>,
    /// Edit form only: marks that the option checkboxes were part of the
    /// form, so an unchecked (absent) checkbox means "off".
    #[serde(default)]
    options: Option<String>,
    /// "1" = the URL is a known feed, skip discovery.
    #[serde(default)]
    direct: Option<String>,
}

#[derive(Template)]
#[template(path = "feed_choose.html")]
pub(super) struct FeedChoosePage {
    t: Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    intro: String,
    found: Vec<crate::discover::Found>,
    custom_title: String,
    topic_id: String,
}

pub(super) async fn feed_add(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<FeedForm>,
) -> AppResult<Response> {
    let Some(input) = crate::discover::normalize(&f.url) else {
        return Ok(redirect_err("/feeds", lang.t("feeds.url_missing")));
    };
    let exists = || redirect_err("/feeds", lang.t("feeds.feed_already_exists"));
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
                    &lang.tf("feeds.none_found", &[("url", &input)]),
                ));
            }
            Ok(found) if found.len() == 1 => found[0].url.clone(),
            Ok(found) => {
                return render(&FeedChoosePage {
                    t: lang.tr(),
                    lang,
                    title: lang.t("choose_feed_title").into(),
                    nav: "feeds",
                    intro: lang.tf(
                        "feeds.choose_intro",
                        &[("url", &input), ("n", &found.len())],
                    ),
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
                &if url != input.as_str() {
                    lang.tf(
                        "feeds.found_and_added",
                        &[("url", &url), ("n", &r.new_articles)],
                    )
                } else {
                    lang.tf("feeds.added", &[("n", &r.new_articles)])
                },
            ),
            Err(e) => redirect_err(
                "/feeds",
                &lang.tf("feeds.added_fetch_failed", &[("error", &format!("{e:#}"))]),
            ),
        },
    )
}

#[derive(Template)]
#[template(path = "feed_edit.html")]
pub(super) struct FeedEditPage {
    t: Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    f: FeedVm,
    custom_title: String,
    topic_id: Option<i64>,
    full_text: Option<i64>,
    global_full_text: bool,
    strip_boilerplate: bool,
    boilerplate_count: usize,
    topics: Vec<Topic>,
    articles: Vec<ArticleVm>,
}

impl FeedEditPage {
    fn topic_selected(&self, id: impl std::borrow::Borrow<i64>) -> bool {
        self.topic_id == Some(*id.borrow())
    }
}

pub(super) async fn feed_edit(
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
        t: lang.tr(),
        lang,
        title: f.name.clone(),
        nav: "feeds",
        flash,
        f,
        custom_title: feed.custom_title.unwrap_or_default(),
        topic_id: feed.default_topic_id,
        full_text: feed.full_text,
        global_full_text: s.digest.settings().await?.full_text(),
        strip_boilerplate: feed.strip_boilerplate,
        boilerplate_count: db::feeds::boilerplate_count(&s.db, id).await?,
        topics: db::topics::list(&s.db).await?,
        articles,
    })
}

pub(super) async fn feed_update(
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
        return Ok(redirect_err(&back, lang.t("feeds.url_taken")));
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
    if f.options.is_some() {
        let on = f.strip_boilerplate.is_some();
        db::feeds::set_strip_boilerplate(&s.db, id, on).await?;
        let mut tx = db::begin_write(&s.db).await?;
        if on {
            // Clean the stored articles right away.
            crate::boilerplate::refresh_feed(&mut tx, id).await?;
        } else {
            sqlx::query("UPDATE feeds SET boilerplate_hashes = NULL WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    Ok(redirect_ok("/feeds", lang.t("feeds.feed_saved")))
}

pub(super) async fn feed_refresh(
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
            t: lang.tr(),
            f: feed_vm(&s, id, lang).await?,
        });
    }
    let back = back_path(None, &headers, "/feeds");
    Ok(match result {
        Ok(r) => redirect_ok(
            &back,
            &lang.plural("feeds.new_articles", r.new_articles as i64),
        ),
        Err(e) => redirect_err(
            &back,
            &lang.tf("feeds.fetch_failed", &[("error", &format!("{e:#}"))]),
        ),
    })
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct BackQuery {
    #[serde(default)]
    back: Option<String>,
}

pub(super) async fn feed_delete(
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
    Ok(redirect_ok("/feeds", lang.t("feeds.feed_deleted")))
}

pub(super) async fn feeds_import(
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
            lang.t("feeds.no_opml_file_selected"),
        ));
    }
    match opml::import(&s.db, &xml, create_topics).await {
        Ok(r) => {
            s.poller.wake();
            let mut parts = vec![lang.tf(
                "feeds.opml_imported",
                &[("added", &r.added), ("existing", &r.existing)],
            )];
            if r.invalid > 0 {
                parts.push(format!("{} {}", r.invalid, lang.t("feeds.invalid")));
            }
            if r.with_topic > 0 {
                parts.push(format!(
                    "{} {}",
                    r.with_topic,
                    lang.t("feeds.with_default_topic")
                ));
            }
            if r.topics_created > 0 {
                parts.push(format!(
                    "{} {}",
                    r.topics_created,
                    lang.t("feeds.topics_created")
                ));
            }
            Ok(redirect_ok("/feeds", &format!("{}.", parts.join(", "))))
        }
        Err(e) => Ok(redirect_err(
            "/feeds",
            &lang.tf("feeds.opml_failed", &[("error", &format!("{e:#}"))]),
        )),
    }
}

pub(super) async fn feeds_export(State(s): State<AppState>) -> AppResult<Response> {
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
