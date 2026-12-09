//! Topics that structure the digest.

use super::*;

pub(super) struct TopicVm {
    pub t: Topic,
    pub feeds_hint: String,
    pub delete_confirm: String,
}

#[derive(Template)]
#[template(path = "topics.html")]
pub(super) struct TopicsPage {
    t: Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    topics: Vec<TopicVm>,
    fallback_name: String,
    next_order: i64,
}

pub(super) async fn topics_page(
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
        t: lang.tr(),
        lang,
        title: lang.t("nav_topics").into(),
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
                    feeds_hint: lang.plural("topics.default_of_feeds", n as i64),
                    delete_confirm: lang.tf("topics.delete_confirm", &[("name", &t.name)]),
                    t,
                }
            })
            .collect(),
        fallback_name: db::topics::fallback_name(&s.db).await?,
        next_order,
    })
}

#[derive(Debug, Deserialize)]
pub(super) struct TopicForm {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    sort_order: Option<String>,
}

pub(super) fn check_topic_name(name: &str, fallback: &str, lang: Lang) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err(lang.t("topics.name_empty").into());
    }
    if name.trim().chars().count() > 60 {
        return Err(lang.t("topics.name_too_long").into());
    }
    if db::topics::is_reserved(name, fallback) {
        return Err(lang.tf("topics.reserved", &[("name", &fallback)]));
    }
    Ok(())
}

pub(super) fn topic_exists(lang: Lang) -> &'static str {
    lang.t("topics.name_exists")
}

pub(super) async fn topic_add(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<TopicForm>,
) -> AppResult<Response> {
    let fallback = db::topics::fallback_name(&s.db).await?;
    if let Err(e) = check_topic_name(&f.name, &fallback, lang) {
        return Ok(redirect_err("/topics", &e));
    }
    if db::topics::find_by_name(&s.db, &f.name).await?.is_some() {
        return Ok(redirect_err("/topics", topic_exists(lang)));
    }
    let order = opt_id(&f.sort_order).unwrap_or(0);
    db::topics::create(&s.db, &f.name, &f.description, order).await?;
    Ok(redirect_ok("/topics", lang.t("topics.topic_created")))
}

pub(super) async fn topic_update(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    Form(f): Form<TopicForm>,
) -> AppResult<Response> {
    let fallback = db::topics::fallback_name(&s.db).await?;
    if let Err(e) = check_topic_name(&f.name, &fallback, lang) {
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
    Ok(redirect_ok("/topics", lang.t("topics.topic_saved")))
}

pub(super) async fn topic_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> AppResult<Response> {
    db::topics::delete(&s.db, id).await?;
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok("/topics", lang.t("topics.topic_deleted")))
}

#[derive(Debug, Deserialize)]
pub(super) struct FallbackForm {
    name: String,
}

/// Rename the catch-all topic.
pub(super) async fn fallback_rename(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<FallbackForm>,
) -> AppResult<Response> {
    let name = f.name.trim();
    // Same rules as for topics, except that the old name may be kept.
    if let Err(e) = check_topic_name(name, "", lang) {
        return Ok(redirect_err("/topics#fallback", &e));
    }
    if db::topics::find_by_name(&s.db, name).await?.is_some() {
        return Ok(redirect_err("/topics#fallback", topic_exists(lang)));
    }
    db::topics::set_fallback_name(&s.db, name).await?;
    Ok(redirect_ok(
        "/topics#fallback",
        lang.t("topics.catch_all_topic_renamed"),
    ))
}
