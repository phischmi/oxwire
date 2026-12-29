//! Settings: digest and polling options, connections, sign-in.

use super::*;

pub(super) struct SettingVm {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub value: i64,
    pub default: i64,
    pub min: i64,
    pub max: i64,
}

pub(super) struct ModelVm {
    pub id: &'static str,
    pub label: String,
    pub selected: bool,
}

pub(super) struct FeedbackVm {
    pub id: i64,
    pub more: bool,
    pub topic: String,
    pub headline: String,
    pub link: String,
    pub when: String,
}

pub(super) struct ClientVm {
    pub client_id: String,
    pub name: String,
    pub kind: String,
    pub connected: String,
    pub last_used: String,
    pub revoke_confirm: String,
}

#[derive(Template)]
#[template(path = "settings.html")]
pub(super) struct SettingsPage {
    t: &'static Tr,
    lang: Lang,
    title: String,
    nav: &'static str,
    flash: Flash,
    skip_read: bool,
    read_on_ack: bool,
    merge_unread: bool,
    full_text: bool,
    page_images: bool,
    preferences: String,
    max_preferences: usize,
    settings: Vec<SettingVm>,
    mcp_url: String,
    clients: Vec<ClientVm>,
    static_token: bool,
    atom_url: Option<String>,
    open: i64,
    ack_all_text: String,
    ack_all_confirm: String,
    greader_url: String,
    greader_user: String,
    greader_enabled: bool,
    greader_sessions: String,
    new_password: Option<String>,
    login_enabled: bool,
    login_sessions: i64,
    min_password_len: usize,
    api_configured: bool,
    api_enabled: bool,
    api_times: String,
    api_models: Vec<ModelVm>,
    api_lang: &'static str,
    api_has_claude: bool,
    api_has_openai: bool,
    api_provider: &'static str,
    api_openai_model: String,
    api_openai_base: String,
    feedback: Vec<FeedbackVm>,
    feedback_more_count: i64,
    push_key: String,
    push_devices: Vec<PushDeviceVm>,
    push_secure: bool,
}

/// Feedback rows shown in the settings.
const FEEDBACK_SHOWN: i64 = 50;

pub(super) fn setting_meta(lang: Lang) -> [(&'static str, &'static str, &'static str); 8] {
    [
        (
            "poll_interval_min",
            lang.tr().setting_poll_interval_min_label,
            lang.tr().setting_poll_interval_min_hint,
        ),
        (
            "batch_limit",
            lang.tr().setting_batch_limit_label,
            lang.tr().setting_batch_limit_hint,
        ),
        (
            "min_articles",
            lang.tr().setting_min_articles_label,
            lang.tr().setting_min_articles_hint,
        ),
        (
            "auto_ack_days",
            lang.tr().setting_auto_ack_days_label,
            lang.tr().setting_auto_ack_days_hint,
        ),
        (
            "teaser_chars",
            lang.tr().setting_teaser_chars_label,
            lang.tr().setting_teaser_chars_hint,
        ),
        (
            "article_chars",
            lang.tr().setting_article_chars_label,
            lang.tr().setting_article_chars_hint,
        ),
        (
            "retention_days",
            lang.tr().setting_retention_days_label,
            lang.tr().setting_retention_days_hint,
        ),
        (
            "stale_ack_hours",
            lang.tr().setting_stale_ack_hours_label,
            lang.tr().setting_stale_ack_hours_hint,
        ),
    ]
}

pub(super) async fn settings_view(
    s: &AppState,
    lang: Lang,
    flash: Flash,
    new_password: Option<String>,
) -> AppResult<Response> {
    let now = db::now();
    let cur = s.digest.settings().await?;
    let d = &s.cfg.defaults;
    let value = |k: &str| match k {
        "poll_interval_min" => (cur.poll_interval_min, d.poll_interval_min),
        "batch_limit" => (cur.batch_limit, d.batch_limit),
        "min_articles" => (cur.min_articles, d.min_articles),
        "auto_ack_days" => (cur.auto_ack_days, d.auto_ack_days),
        "teaser_chars" => (cur.teaser_chars, d.teaser_chars),
        "article_chars" => (cur.article_chars, d.article_chars),
        "retention_days" => (cur.retention_days, d.retention_days),
        _ => (cur.stale_ack_hours, d.stale_ack_hours),
    };
    let settings = setting_meta(lang)
        .into_iter()
        .map(|(key, label, hint)| {
            let (_, min, max) = *db::settings::BOUNDS
                .iter()
                .find(|(k, _, _)| *k == key)
                .unwrap();
            let (value, default) = value(key);
            SettingVm {
                key,
                label,
                hint,
                value,
                default,
                min,
                max,
            }
        })
        .collect();
    let clients = db::oauth::connected_clients(&s.db)
        .await?
        .into_iter()
        .map(|c| {
            let name = c
                .client_name
                .clone()
                .unwrap_or_else(|| lang.tr().settings_unnamed.into());
            ClientVm {
                revoke_confirm: (lang.tr().settings_client_revoke_confirm)(&name),
                name,
                kind: if c.kind == "cimd" {
                    lang.tr().settings_metadata_document.into()
                } else {
                    lang.tr().settings_registered.into()
                },
                connected: lang.datetime(c.created_at),
                last_used: lang.opt_ago(c.last_used_at, now),
                client_id: c.client_id,
            }
        })
        .collect();
    let open = s.digest.count_pending().await?;
    let api = s.api.settings().await?;
    let api_models = crate::llm::MODELS
        .iter()
        .map(|m| ModelVm {
            id: m.id,
            label: format!(
                "{} · {}",
                m.label,
                per_digest(lang, crate::llm::cost(m.id, 30_000, 4_000))
            ),
            selected: m.id == api.model,
        })
        .collect();
    let (sessions, last_session) = db::greader::sessions(&s.db).await?;
    let feedback: Vec<FeedbackVm> = db::feedback::list(&s.db, FEEDBACK_SHOWN)
        .await?
        .into_iter()
        .map(|f| FeedbackVm {
            id: f.id,
            more: f.vote > 0,
            topic: f.topic,
            headline: f.headline,
            link: format!(
                "/digests/{}#story-{}-{}",
                f.digest_id, f.section_idx, f.item_idx
            ),
            when: lang.ago(f.created_at, now),
        })
        .collect();
    let feedback_more_count = db::feedback::count(&s.db).await? - feedback.len() as i64;
    let push_key = match s.push.public_key().await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!(error = ?e, "VAPID key unavailable");
            String::new()
        }
    };
    let push_secure = s.cfg.public_url.scheme() == "https"
        || matches!(s.cfg.public_url.host_str(), Some("localhost" | "127.0.0.1"));
    render(&SettingsPage {
        push_key,
        push_devices: push_devices(s, lang).await?,
        push_secure,
        feedback,
        feedback_more_count,
        t: lang.tr(),
        lang,
        title: lang.tr().nav_settings.into(),
        nav: "settings",
        flash,
        skip_read: cur.skip_read(),
        read_on_ack: cur.read_on_ack(),
        merge_unread: cur.merge_unread(),
        full_text: cur.full_text(),
        page_images: cur.page_images(),
        preferences: db::settings::get_text(&s.db, db::settings::DIGEST_PREFERENCES).await?,
        max_preferences: db::settings::MAX_PREFERENCES_CHARS,
        settings,
        mcp_url: s.cfg.mcp_resource(),
        clients,
        static_token: s.cfg.mcp_static_token.is_some(),
        atom_url: s
            .cfg
            .digest_feed_token
            .as_ref()
            .map(|t| format!("{}/feed/{t}/digests.atom", s.cfg.base())),
        open,
        ack_all_text: (lang.tr().settings_ack_all_text)(&open),
        ack_all_confirm: (lang.tr().settings_ack_all_confirm)(&open),
        greader_url: s.cfg.base(),
        greader_user: db::greader::user(&s.db).await?,
        greader_enabled: db::greader::enabled(&s.db).await?,
        greader_sessions: match (sessions, last_session) {
            (0, _) | (_, None) => lang.tr().settings_none.into(),
            (n, Some(t)) => (lang.tr().settings_sessions_last_active)(&n, &lang.ago(t, now)),
        },
        new_password,
        login_enabled: s.cfg.ui_auth == crate::config::UiAuth::Password,
        login_sessions: db::ui_sessions::count(&s.db).await?,
        min_password_len: crate::auth::login::MIN_LEN,
        api_configured: s.api.configured(),
        api_enabled: api.enabled,
        api_times: api.times_text(),
        api_models,
        api_lang: api.lang.unwrap_or(lang).code(),
        api_has_claude: s.api.providers().0,
        api_has_openai: s.api.providers().1,
        api_provider: api.provider.as_str(),
        api_openai_base: s
            .cfg
            .openai_base_url
            .clone()
            .unwrap_or_else(|| crate::llm::openai::DEFAULT_BASE_URL.into()),
        api_openai_model: api.openai_model,
    })
}

/// Rough cost of one digest: "ca. 0,10 $" / "about $0.10"
fn per_digest(lang: Lang, usd: f64) -> String {
    if usd < 0.01 {
        lang.tr().settings_under_one_cent.into()
    } else {
        (lang.tr().settings_about)(&money(lang, usd))
    }
}

/// "0,84 $" / "$0.84"
pub(super) fn money(lang: Lang, usd: f64) -> String {
    (lang.tr().format_usd)(&format!("{usd:.2}")).replace('.', lang.tr().number_decimal_sep)
}

pub(super) async fn settings_api(
    State(s): State<AppState>,
    lang: Lang,
    Form(form): Form<Vec<(String, String)>>,
) -> AppResult<Response> {
    const BACK: &str = "/settings#api-digest";
    // A checkbox comes with a hidden "0" before it, so look at all values.
    let values = |key: &'static str| {
        form.iter()
            .filter(move |(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let field = |key: &'static str| values(key).next_back().unwrap_or_default();
    let times = match crate::llm::parse_times(field("times")) {
        Ok(t) => t,
        Err(bad) => {
            return Ok(redirect_err(BACK, &(lang.tr().settings_invalid_time)(&bad)));
        }
    };
    let enabled = values("enabled").any(|v| v == "1");
    if enabled && times.is_empty() {
        return Ok(redirect_err(BACK, lang.tr().settings_time_missing));
    }
    let (has_claude, has_openai) = s.api.providers();
    let provider = match crate::llm::Provider::parse(field("provider")) {
        Some(p) => p,
        None if has_claude => crate::llm::Provider::Anthropic,
        None => crate::llm::Provider::OpenAi,
    };
    let openai_model = field("openai_model").trim();
    if enabled && has_openai && provider == crate::llm::Provider::OpenAi && openai_model.is_empty()
    {
        return Ok(redirect_err(BACK, lang.tr().settings_model_missing));
    }
    let current = s.api.settings().await?;
    let settings = crate::llm::ApiSettings {
        enabled,
        times,
        provider,
        model: crate::llm::model_info(field("model"))
            .map_or(current.model.as_str(), |m| m.id)
            .into(),
        openai_model: if has_openai {
            crate::text::truncate(openai_model, 100)
        } else {
            current.openai_model
        },
        lang: Some(Lang::parse(field("lang")).unwrap_or_default()),
    };
    settings.save(&s.db, s.cfg.timezone).await?;
    Ok(redirect_ok(BACK, lang.tr().settings_settings_saved))
}

pub(super) async fn settings_page(
    State(s): State<AppState>,
    lang: Lang,
    Query(flash): Query<Flash>,
) -> AppResult<Response> {
    settings_view(&s, lang, flash, None).await
}

pub(super) async fn settings_save(
    State(s): State<AppState>,
    lang: Lang,
    Form(form): Form<Vec<(String, String)>>,
) -> AppResult<Response> {
    for (key, value) in form {
        if key == db::settings::DIGEST_PREFERENCES {
            db::settings::set_text(&s.db, &key, &value).await?;
            continue;
        }
        if !db::settings::BOUNDS.iter().any(|(k, _, _)| *k == key) {
            continue;
        }
        let v = value.trim();
        if v.is_empty() {
            db::settings::reset(&s.db, &key).await?;
        } else if let Ok(n) = v.parse::<i64>() {
            db::settings::set(&s.db, &key, n).await?;
        } else {
            return Ok(redirect_err(
                "/settings",
                &(lang.tr().settings_invalid_value)(&key),
            ));
        }
    }
    s.poller.wake();
    Ok(redirect_ok("/settings", lang.tr().settings_settings_saved))
}

#[derive(Debug, Deserialize)]
pub(super) struct ReaderForm {
    action: String,
    #[serde(default)]
    user: String,
}

pub(super) async fn settings_reader(
    State(s): State<AppState>,
    lang: Lang,
    Form(f): Form<ReaderForm>,
) -> AppResult<Response> {
    if f.action == "disable" {
        db::greader::disable(&s.db).await?;
        return Ok(redirect_ok(
            "/settings#reader-api",
            lang.tr().settings_reader_disabled,
        ));
    }
    let user = f.user.trim();
    if user.is_empty() || user.chars().count() > 60 || user.contains(char::is_whitespace) {
        return Ok(redirect_err(
            "/settings#reader-api",
            lang.tr().settings_reader_user_invalid,
        ));
    }
    // Generated, so it is strong enough for a plain SHA-256 at rest.
    let password = random_token(18);
    db::greader::set_credentials(&s.db, user, &password).await?;
    tracing::info!("reader API password changed");
    let flash = Flash {
        ok: Some(lang.tr().settings_reader_password_generated.into()),
        err: None,
    };
    let mut resp = settings_view(&s, lang, flash, Some(password)).await?;
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(resp)
}

pub(super) async fn feedback_delete(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::feedback::delete(&s.db, id).await?;
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok(
        "/settings#feedback",
        lang.tr().settings_feedback_deleted,
    ))
}

#[derive(Debug, Deserialize)]
pub(super) struct RevokeForm {
    client_id: String,
}

pub(super) async fn client_revoke(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Form(f): Form<RevokeForm>,
) -> AppResult<Response> {
    db::oauth::revoke_client(&s.db, &f.client_id).await?;
    tracing::info!(client_id = %f.client_id, "OAuth client revoked");
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok("/settings", lang.tr().settings_client_revoked))
}

pub(super) async fn ack_all(State(s): State<AppState>, lang: Lang) -> AppResult<Response> {
    let n = s.digest.ack_all_manual().await?;
    Ok(redirect_ok(
        "/settings",
        &(lang.tr().settings_acked_manually)(n as i64),
    ))
}
