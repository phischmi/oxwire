//! Digest archive and its Atom feed.

use std::collections::HashMap;

use super::*;

pub(super) struct DigestVm {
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
pub(super) struct DigestsPage {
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
pub(super) struct PageQuery {
    #[serde(default)]
    page: Option<String>,
    #[serde(flatten)]
    flash: Flash,
}

pub(super) const DIGESTS_PER_PAGE: i64 = 20;

pub(super) async fn digests_page(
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
        t: lang.tr(),
        lang,
        title: lang.tr().digest_archive.into(),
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
pub(super) struct DigestPage {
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
    votes: HashMap<(i64, i64), i64>,
}

impl DigestPage {
    /// Thumbs below story `i` of section `s`.
    fn feedback(&self, s: &usize, i: &usize) -> String {
        let (s, i) = (*s as i64, *i as i64);
        FeedbackFrag {
            t: self.t,
            digest_id: self.d.id,
            s,
            i,
            vote: self.votes.get(&(s, i)).copied().unwrap_or(0),
        }
        .render()
        .unwrap_or_default()
    }
}

#[derive(Template)]
#[template(path = "_feedback.html")]
pub(super) struct FeedbackFrag {
    t: &'static Tr,
    digest_id: i64,
    s: i64,
    i: i64,
    vote: i64,
}

#[derive(Deserialize)]
pub(super) struct FeedbackForm {
    s: i64,
    i: i64,
    vote: String,
}

/// "More / less like this" on one story; the same vote again removes it.
pub(super) async fn digest_feedback(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(f): Form<FeedbackForm>,
) -> AppResult<Response> {
    let vote = match f.vote.as_str() {
        "up" => 1,
        "down" => -1,
        _ => return Err(AppError::BadRequest("vote".into())),
    };
    let d = db::digests::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let doc = d.doc().ok_or(AppError::NotFound)?;
    let (section, item) = usize::try_from(f.s)
        .ok()
        .zip(usize::try_from(f.i).ok())
        .and_then(|(si, ii)| {
            let sec = doc.sections.get(si)?;
            Some((sec, sec.items.get(ii)?))
        })
        .ok_or(AppError::NotFound)?;
    let story = db::feedback::StoryRef {
        digest_id: id,
        section: f.s,
        item: f.i,
    };
    let now = db::feedback::toggle(&s.db, story, &section.topic, &item.headline, vote).await?;
    if is_htmx(&headers) {
        return render(&FeedbackFrag {
            t: lang.tr(),
            digest_id: id,
            s: f.s,
            i: f.i,
            vote: now,
        });
    }
    Ok(Redirect::to(&format!("/digests/{id}#story-{}-{}", f.s, f.i)).into_response())
}

pub(super) async fn digest_page(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    let d = db::digests::get(&s.db, id)
        .await?
        .ok_or(AppError::NotFound)?;
    db::digests::mark_read(&s.db, id).await?;
    let now = db::now();
    let doc = d.doc();
    let votes = db::feedback::votes(&s.db, id).await?;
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
        t: lang.tr(),
        lang,
        title: digest_title(doc.as_ref(), lang, d.created_at),
        nav: "digests",
        html,
        intro,
        sections,
        votes,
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

pub(super) async fn digest_delete(
    State(s): State<AppState>,
    lang: Lang,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::digests::delete(&s.db, id).await?;
    Ok(redirect_ok("/digests", lang.tr().digests_digest_deleted))
}

// ---------------------------------------------------------------------------
// Atom feed of archived digests

pub(super) fn xml_esc(s: &str) -> String {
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
