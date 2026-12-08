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

pub(super) fn setting_meta(lang: Lang) -> [(&'static str, &'static str, &'static str); 6] {
    let p = |de, en| lang.pick(de, en);
    [
        (
            "poll_interval_min",
            p("Poll-Intervall (Minuten)", "Poll interval (minutes)"),
            p(
                "Wie oft jeder Feed abgerufen wird.",
                "How often each feed is fetched.",
            ),
        ),
        (
            "batch_limit",
            p("Batch-Limit", "Batch limit"),
            p(
                "Maximale Artikel pro get_pending_articles.",
                "Maximum articles per get_pending_articles.",
            ),
        ),
        (
            "auto_ack_days",
            p("Auto-Quittierung (Tage)", "Auto-acknowledge (days)"),
            p(
                "Artikel, die länger offen sind, werden automatisch quittiert.",
                "Articles pending for longer are acknowledged automatically.",
            ),
        ),
        (
            "teaser_chars",
            p("Teaser-Länge (Zeichen)", "Teaser length (characters)"),
            p(
                "Länge der Zusammenfassung pro Artikel für die KI.",
                "Length of the summary per article for the AI.",
            ),
        ),
        (
            "retention_days",
            p("Aufbewahrung (Tage)", "Retention (days)"),
            p(
                "Quittierte Artikel werden danach gelöscht, gemerkte bleiben.",
                "Acknowledged articles are deleted afterwards; starred ones are kept.",
            ),
        ),
        (
            "stale_ack_hours",
            p(
                "Warnschwelle Quittierung (Stunden)",
                "Acknowledgement warning (hours)",
            ),
            p(
                "Ab wann das Dashboard warnt, dass keine Quittierung kam.",
                "When the dashboard warns that no acknowledgement arrived.",
            ),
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
        "auto_ack_days" => (cur.auto_ack_days, d.auto_ack_days),
        "teaser_chars" => (cur.teaser_chars, d.teaser_chars),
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
                .unwrap_or_else(|| lang.pick("Unbenannt", "Unnamed").into());
            ClientVm {
                revoke_confirm: match lang {
                    Lang::De => format!(
                        "Client „{name}“ trennen? Geplante Läufe schlagen danach fehl, bis du neu verbindest."
                    ),
                    Lang::En => format!(
                        "Disconnect client “{name}”? Scheduled runs will fail until you reconnect."
                    ),
                },
                name,
                kind: if c.kind == "cimd" {
                    lang.pick("Metadata-Dokument", "metadata document").into()
                } else {
                    lang.pick("Registriert", "registered").into()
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
        t: lang.t(),
        lang,
        title: lang.t().nav_settings.into(),
        nav: "settings",
        flash,
        skip_read: cur.skip_read(),
        read_on_ack: cur.read_on_ack(),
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
        ack_all_text: match lang {
            Lang::De => format!(
                "Alle {open} offenen Artikel als erledigt markieren, z. B. nach einem langen Ausfall, wenn du keinen Nachhol-Digest möchtest."
            ),
            Lang::En => format!(
                "Mark all {open} pending articles as done, e.g. after a long outage when you don't want a catch-up digest."
            ),
        },
        ack_all_confirm: match lang {
            Lang::De => format!("Wirklich alle {open} offenen Artikel quittieren?"),
            Lang::En => format!("Really acknowledge all {open} pending articles?"),
        },
        greader_url: s.cfg.base(),
        greader_user: db::greader::user(&s.db).await?,
        greader_enabled: db::greader::enabled(&s.db).await?,
        greader_sessions: match (sessions, last_session) {
            (0, _) | (_, None) => lang.pick("keine", "none").into(),
            (n, Some(t)) => match lang {
                Lang::De => format!("{n}, zuletzt aktiv {}", lang.ago(t, now)),
                Lang::En => format!("{n}, last active {}", lang.ago(t, now)),
            },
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
    match (lang, usd < 0.01) {
        (Lang::De, true) => "unter 1 Cent".into(),
        (Lang::En, true) => "under 1 cent".into(),
        (Lang::De, false) => format!("ca. {}", money(lang, usd)),
        (Lang::En, false) => format!("about {}", money(lang, usd)),
    }
}

/// "0,84 $" / "$0.84"
pub(super) fn money(lang: Lang, usd: f64) -> String {
    match lang {
        Lang::De => format!("{usd:.2} $").replace('.', ","),
        Lang::En => format!("${usd:.2}"),
    }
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
            return Ok(redirect_err(
                BACK,
                &match lang {
                    Lang::De => format!(
                        "Ungültige Uhrzeit {bad}. Schreib sie als HH:MM, z. B. 07:00, 18:00."
                    ),
                    Lang::En => {
                        format!("Invalid time {bad}. Write times as HH:MM, e.g. 07:00, 18:00.")
                    }
                },
            ));
        }
    };
    let enabled = values("enabled").any(|v| v == "1");
    if enabled && times.is_empty() {
        return Ok(redirect_err(
            BACK,
            lang.pick(
                "Gib mindestens eine Uhrzeit an.",
                "Enter at least one time.",
            ),
        ));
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
        return Ok(redirect_err(
            BACK,
            lang.pick(
                "Gib den Namen des Modells an, z. B. gpt-5-mini oder llama3.3.",
                "Enter the model name, e.g. gpt-5-mini or llama3.3.",
            ),
        ));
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
        lang: Some(if field("lang") == "en" {
            Lang::En
        } else {
            Lang::De
        }),
    };
    settings.save(&s.db, s.cfg.timezone).await?;
    Ok(redirect_ok(
        BACK,
        lang.pick("Einstellungen gespeichert.", "Settings saved."),
    ))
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
                &match lang {
                    Lang::De => format!("Ungültiger Wert für {key}."),
                    Lang::En => format!("Invalid value for {key}."),
                },
            ));
        }
    }
    s.poller.wake();
    Ok(redirect_ok(
        "/settings",
        lang.pick("Einstellungen gespeichert.", "Settings saved."),
    ))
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
            lang.pick(
                "Reader-Schnittstelle deaktiviert, alle Apps abgemeldet.",
                "Reader interface disabled, all apps signed out.",
            ),
        ));
    }
    let user = f.user.trim();
    if user.is_empty() || user.chars().count() > 60 || user.contains(char::is_whitespace) {
        return Ok(redirect_err(
            "/settings#reader-api",
            lang.pick(
                "Benutzername: 1–60 Zeichen, keine Leerzeichen.",
                "User name: 1–60 characters, no spaces.",
            ),
        ));
    }
    // Generated, so it is strong enough for a plain SHA-256 at rest.
    let password = random_token(18);
    db::greader::set_credentials(&s.db, user, &password).await?;
    tracing::info!("reader API password changed");
    let flash = Flash {
        ok: Some(
            lang.pick(
                "Neues Passwort erzeugt. Bisher angemeldete Apps müssen sich neu anmelden.",
                "New password generated. Apps signed in before have to sign in again.",
            )
            .into(),
        ),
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
        lang.pick("Feedback gelöscht.", "Feedback deleted."),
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
    Ok(redirect_ok(
        "/settings",
        lang.pick(
            "Client getrennt. Seine Tokens sind ungültig.",
            "Client disconnected. Its tokens are invalid now.",
        ),
    ))
}

pub(super) async fn ack_all(State(s): State<AppState>, lang: Lang) -> AppResult<Response> {
    let n = s.digest.ack_all_manual().await?;
    Ok(redirect_ok(
        "/settings",
        &match lang {
            Lang::De => format!("{n} offene Artikel manuell quittiert."),
            Lang::En => format!("{n} pending articles acknowledged manually."),
        },
    ))
}
