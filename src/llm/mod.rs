//! Digests written by oxwire itself through an LLM API, at fixed times: the
//! Claude API, or any OpenAI-compatible API (OpenAI, Ollama, LM Studio, …).
//!
//! This is the alternative to the MCP workflow: no public address, no Claude
//! app and no scheduled task are needed, only an API key. A run takes a batch
//! exactly like `get_pending_articles`, sends it with the same context and
//! rules ([`crate::digest::context`]) and publishes the answer through
//! [`DigestService::ack_batch`], so both paths produce the same digests.

pub mod anthropic;
pub mod http;
pub mod openai;

use std::sync::Arc;

use anyhow::{Result, bail};
use chrono::{DateTime, Duration as ChronoDuration, NaiveTime, TimeZone, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use self::http::{ApiError, Http};
use crate::{
    config::Config,
    db::{self, Db, api_runs},
    digest::{
        DigestService, PendingArticle, UnreadDigest,
        context::{DIGEST_RULES, FeedbackItem, RecentDigest, TopicInfo},
        doc::{DigestInput, InvalidDigest},
    },
    web::i18n::Lang,
};

/// A model the user can choose, with list prices in US$ per million tokens.
pub struct ModelInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub input_price: f64,
    pub output_price: f64,
    /// Whether the API offers fallback models when this one declines.
    pub fallbacks: bool,
}

pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5",
        input_price: 2.0,
        output_price: 10.0,
        fallbacks: true,
    },
    ModelInfo {
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        input_price: 4.0,
        output_price: 20.0,
        fallbacks: true,
    },
    ModelInfo {
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5",
        input_price: 0.10,
        output_price: 0.50,
        fallbacks: false,
    },
];
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

pub fn model_info(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
}

/// Estimated cost in US$ at list prices.
pub fn cost(model: &str, input: i64, output: i64) -> f64 {
    model_info(model).map_or(0.0, |m| {
        (input as f64 * m.input_price + output as f64 * m.output_price) / 1_000_000.0
    })
}

/// Batches per run at most, if more articles are pending than fit in one.
const MAX_BATCHES_PER_RUN: usize = 3;
/// Attempts per batch (an answer oxwire cannot use is sent back once more).
const ATTEMPTS: usize = 3;
/// A missed time (machine off, restart) is caught up within this window.
const CATCH_UP_MINUTES: i64 = 60;
/// Runs are kept this long for the usage figures.
const KEEP_RUNS_DAYS: i64 = 400;

// ---------------------------------------------------------------------------
// Settings

const KEY_ENABLED: &str = "api_enabled";
const KEY_TIMES: &str = "api_times";
const KEY_MODEL: &str = "api_model";
const KEY_PROVIDER: &str = "api_provider";
const KEY_OPENAI_MODEL: &str = "api_openai_model";
const KEY_LANG: &str = "api_lang";
/// Last scheduled time that was handled, as `YYYY-MM-DD HH:MM` (local).
const META_LAST_SLOT: &str = "api_last_slot";

/// Which API writes the digests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Provider {
    #[default]
    Anthropic,
    OpenAi,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "anthropic" => Some(Provider::Anthropic),
            "openai" => Some(Provider::OpenAi),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiSettings {
    pub enabled: bool,
    pub times: Vec<NaiveTime>,
    pub provider: Provider,
    /// Claude model (one of [`MODELS`]).
    pub model: String,
    /// Model name for the OpenAI-compatible API, as the server calls it.
    pub openai_model: String,
    /// Language of the digest; unset until the settings were saved once.
    pub lang: Option<Lang>,
}

impl ApiSettings {
    pub async fn load(db: &Db) -> Result<Self> {
        let get = |k| db::settings::get_text(db, k);
        let model = get(KEY_MODEL).await?;
        Ok(Self {
            enabled: get(KEY_ENABLED).await? == "1",
            times: parse_times(&get(KEY_TIMES).await?).unwrap_or_default(),
            model: if model_info(&model).is_some() {
                model
            } else {
                DEFAULT_MODEL.into()
            },
            provider: Provider::parse(&get(KEY_PROVIDER).await?).unwrap_or_default(),
            openai_model: get(KEY_OPENAI_MODEL).await?,
            lang: Lang::parse(&get(KEY_LANG).await?),
        })
    }

    /// Store the settings. Times that already passed today don't fire
    /// afterwards, so saving never starts a run by itself.
    pub async fn save(&self, db: &Db, tz: chrono_tz::Tz) -> Result<()> {
        let set = |k, v: String| async move { db::settings::set_text(db, k, &v).await };
        set(KEY_ENABLED, if self.enabled { "1" } else { "0" }.into()).await?;
        set(KEY_TIMES, format_times(&self.times)).await?;
        set(KEY_MODEL, self.model.clone()).await?;
        set(KEY_PROVIDER, self.provider.as_str().into()).await?;
        set(KEY_OPENAI_MODEL, self.openai_model.trim().into()).await?;
        set(KEY_LANG, self.lang.unwrap_or_default().code().into()).await?;
        db::settings::set_meta(
            db,
            META_LAST_SLOT,
            &slot_key(&Utc::now().with_timezone(&tz)),
        )
        .await
    }

    pub fn times_text(&self) -> String {
        format_times(&self.times)
    }
}

/// Parse `"7:00, 18:30"` (commas, semicolons or spaces between entries).
pub fn parse_times(s: &str) -> Result<Vec<NaiveTime>, String> {
    let mut times = Vec::new();
    for part in s
        .split([',', ';', ' ', '\n'])
        .filter(|p| !p.trim().is_empty())
    {
        let t = NaiveTime::parse_from_str(part.trim(), "%H:%M")
            .map_err(|_| format!("„{}“", part.trim()))?;
        times.push(t);
    }
    times.sort();
    times.dedup();
    if times.len() > 24 {
        return Err("> 24".into());
    }
    Ok(times)
}

pub fn format_times(times: &[NaiveTime]) -> String {
    times
        .iter()
        .map(|t| t.format("%H:%M").to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn slot_key<Tz: TimeZone>(t: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    t.format("%Y-%m-%d %H:%M").to_string()
}

/// The scheduled time that is due now and was not handled yet, as its slot
/// key. A time counts as due from its minute on for [`CATCH_UP_MINUTES`];
/// if several are due, only the latest runs.
pub fn due_slot(
    now: DateTime<chrono_tz::Tz>,
    times: &[NaiveTime],
    last_handled: Option<&str>,
) -> Option<String> {
    let tz = now.timezone();
    let today = now.date_naive();
    [today.pred_opt()?, today]
        .into_iter()
        .flat_map(|d| times.iter().map(move |t| d.and_time(*t)))
        .filter_map(|local| tz.from_local_datetime(&local).earliest())
        .filter(|slot| *slot <= now && now - *slot < ChronoDuration::minutes(CATCH_UP_MINUTES))
        .map(|slot| slot_key(&slot))
        .filter(|key| last_handled.is_none_or(|last| key.as_str() > last))
        .max()
}

/// When the next scheduled run starts.
pub fn next_run(
    now: DateTime<chrono_tz::Tz>,
    times: &[NaiveTime],
) -> Option<DateTime<chrono_tz::Tz>> {
    let tz = now.timezone();
    let today = now.date_naive();
    [today, today.succ_opt()?]
        .into_iter()
        .flat_map(|d| times.iter().map(move |t| d.and_time(*t)))
        .filter_map(|local| tz.from_local_datetime(&local).earliest())
        .find(|slot| *slot > now)
}

// ---------------------------------------------------------------------------
// Prompt

/// The JSON schema of the answer: [`DigestInput`], written out by hand because
/// structured outputs need `additionalProperties: false` on every object.
fn digest_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "title": {
                "type": "string",
                "description": "Short headline for the whole digest naming the two or three biggest stories."
            },
            "intro": {
                "type": "string",
                "description": "Overview of one to three sentences, or an empty string."
            },
            "sections": {
                "type": "array",
                "description": "One entry per topic that has stories.",
                "items": {
                    "type": "object",
                    "properties": {
                        "topic": {"type": "string", "description": "Exact topic name from topics."},
                        "items": {
                            "type": "array",
                            "description": "The stories of this topic, most important first.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "headline": {"type": "string"},
                                    "text": {
                                        "type": "string",
                                        "description": "TL;DR of the articles: usually two or three short sentences of plain text, at most four; **bold** is allowed. No links."
                                    },
                                    "article_ids": {
                                        "type": "array",
                                        "description": "Ids of the articles the story is based on, most relevant first.",
                                        "items": {"type": "integer"}
                                    },
                                    "from_previous": {
                                        "type": "array",
                                        "description": "Ids of the unread_digest stories this story updates; otherwise empty.",
                                        "items": {"type": "integer"}
                                    }
                                },
                                "required": ["headline", "text", "article_ids", "from_previous"],
                                "additionalProperties": false
                            }
                        }
                    },
                    "required": ["topic", "items"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["title", "intro", "sections"],
        "additionalProperties": false
    })
}

fn system_prompt(lang: Lang) -> String {
    let language = lang.tr().language_english_name;
    format!(
        "You write a news digest for one user from the new articles of their RSS/Atom feeds. \
oxwire lays it out with the articles' pictures and sources and publishes it in its web UI and \
the user's reader app.

The user message is a JSON object:
- topics: the user's fixed topic list with descriptions; the last entry is the fallback topic.
- preferences: the user's wishes for the digest (may be missing).
- recent_digests: the stories of the last digests.
- unread_digest: the last digest, if the user has not read it (may be missing).
- feedback: earlier stories the user rated \"more\" or \"less\" (may be missing).
- articles: the new articles (id, feed, default_topic, title, summary, text, url, published_at).

Rules:
{DIGEST_RULES}
- Use only ids from articles.
- Write the digest in {language}."
    )
}

#[derive(Serialize)]
struct Payload<'a> {
    topics: &'a [TopicInfo],
    #[serde(skip_serializing_if = "Option::is_none")]
    preferences: Option<&'a str>,
    recent_digests: &'a [RecentDigest],
    #[serde(skip_serializing_if = "Option::is_none")]
    unread_digest: Option<&'a UnreadDigest>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    feedback: &'a [FeedbackItem],
    articles: &'a [PendingArticle],
}

// ---------------------------------------------------------------------------
// Providers

/// One digest request, the same for every provider.
pub struct Request<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub user: &'a str,
    pub schema: &'a Value,
}

/// How the answer ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Done,
    /// Cut off at the output limit.
    Length,
    /// The model declined, with a category or reason if given.
    Refusal(Option<String>),
}

#[derive(Debug, Clone)]
pub struct Completion {
    pub text: String,
    pub stop: Stop,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

#[derive(Clone)]
enum Backend {
    Anthropic(anthropic::Client),
    OpenAi(openai::Client),
}

impl Backend {
    async fn complete(&self, r: &Request<'_>) -> Result<Completion, ApiError> {
        match self {
            Backend::Anthropic(c) => c.complete(r).await,
            Backend::OpenAi(c) => c.complete(r).await,
        }
    }
}

/// The JSON object in an answer: local models sometimes wrap it in a code
/// fence or add a sentence around it.
fn extract_json(text: &str) -> &str {
    let t = text.trim();
    match (t.find('{'), t.rfind('}')) {
        (Some(a), Some(b)) if a < b => &t[a..=b],
        _ => t,
    }
}

// ---------------------------------------------------------------------------
// Runner

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Schedule,
    Manual,
}

impl Trigger {
    fn as_str(self) -> &'static str {
        match self {
            Trigger::Schedule => "schedule",
            Trigger::Manual => "manual",
        }
    }
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// `ok`, `empty`, `too_few` or `error` (as stored in `api_runs`).
    pub status: &'static str,
    pub digests: i64,
    pub digest_id: Option<i64>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct DigestRunner {
    digest: DigestService,
    cfg: Arc<Config>,
    anthropic: Option<anthropic::Client>,
    openai: Option<openai::Client>,
    /// Held while a run is going on; a second one is not started.
    busy: Arc<Mutex<()>>,
}

impl DigestRunner {
    pub fn new(digest: DigestService, cfg: Arc<Config>) -> Result<Self> {
        let http = Http::new(&cfg.user_agent)?;
        Ok(Self {
            anthropic: anthropic::Client::new(&cfg, http.clone()),
            openai: openai::Client::new(&cfg, http),
            digest,
            cfg,
            busy: Arc::default(),
        })
    }

    /// Shorter waits between API retries (tests).
    pub fn with_retry_delays(mut self, delays: Vec<std::time::Duration>) -> Self {
        let http = Http::new(&self.cfg.user_agent)
            .expect("http client")
            .with_retry_delays(delays);
        self.anthropic = self.anthropic.map(|c| c.with_http(http.clone()));
        self.openai = self.openai.map(|c| c.with_http(http));
        self
    }

    /// Some API is configured.
    pub fn configured(&self) -> bool {
        self.anthropic.is_some() || self.openai.is_some()
    }

    /// Which providers are configured: (Claude, OpenAI-compatible).
    pub fn providers(&self) -> (bool, bool) {
        (self.anthropic.is_some(), self.openai.is_some())
    }

    /// The configured backend for the chosen provider, or the other one if
    /// only that is configured.
    fn backend(&self, st: &ApiSettings) -> Option<(Backend, String)> {
        let claude = self
            .anthropic
            .clone()
            .map(|c| (Backend::Anthropic(c), st.model.clone()));
        let openai = self
            .openai
            .clone()
            .map(|c| (Backend::OpenAi(c), st.openai_model.trim().to_string()));
        match st.provider {
            Provider::Anthropic => claude.or(openai),
            Provider::OpenAi => openai.or(claude),
        }
    }

    pub fn is_running(&self) -> bool {
        self.busy.try_lock().is_err()
    }

    pub async fn settings(&self) -> Result<ApiSettings> {
        ApiSettings::load(self.digest.db()).await
    }

    /// Start a run in the background. `false` if one is already going on or
    /// no key is configured.
    pub fn spawn_manual(&self) -> bool {
        if !self.configured() || self.is_running() {
            return false;
        }
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.run(Trigger::Manual).await {
                warn!(error = ?e, "API digest run failed");
            }
        });
        true
    }

    /// Write digests for the pending articles. `None` if a run is already
    /// going on.
    pub async fn run(&self, trigger: Trigger) -> Result<Option<RunReport>> {
        let Ok(_guard) = self.busy.try_lock() else {
            return Ok(None);
        };
        let db = self.digest.db();
        let st = self.settings().await?;
        let Some((backend, model)) = self.backend(&st) else {
            bail!("no API configured (OXWIRE_ANTHROPIC_API_KEY or OXWIRE_OPENAI_API_KEY)");
        };
        let run_id = api_runs::start(db, trigger.as_str(), &model).await?;
        info!(trigger = trigger.as_str(), %model, "API digest run started");

        let mut usage = (0i64, 0i64);
        let mut digests = 0;
        let mut digest_id = None;
        let mut result = Ok(());
        let mut too_few = false;
        for _ in 0..MAX_BATCHES_PER_RUN {
            // "Create now" writes a digest however few articles there are.
            if trigger == Trigger::Schedule && self.digest.too_few_pending().await?.is_some() {
                too_few = true;
                break;
            }
            let r = if model.is_empty() {
                // Checked here, so a run with nothing pending stays free and quiet.
                match self.digest.count_pending().await {
                    Ok(0) => Ok(None),
                    Ok(_) => Err(anyhow::anyhow!(
                        "no model name set for the OpenAI-compatible API (Settings)"
                    )),
                    Err(e) => Err(e),
                }
            } else {
                self.one_batch(&backend, &model, &st, &mut usage).await
            };
            match r {
                Ok(None) => break,
                Ok(Some((id, remaining))) => {
                    digests += 1;
                    digest_id = id.or(digest_id);
                    if remaining <= 0 {
                        break;
                    }
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }

        let error = result.as_ref().err().map(|e| format!("{e:#}"));
        let status = match (&error, digests) {
            (Some(_), _) => "error",
            (None, 0) if too_few => "too_few",
            (None, 0) => "empty",
            (None, _) => "ok",
        };
        api_runs::finish(
            db,
            run_id,
            &api_runs::Finished {
                status,
                digests,
                digest_id,
                input_tokens: usage.0,
                output_tokens: usage.1,
                error: error.as_deref(),
            },
        )
        .await?;
        match &error {
            None => info!(
                status,
                digests,
                input_tokens = usage.0,
                output_tokens = usage.1,
                "API digest run done"
            ),
            Some(e) => warn!(error = %e, digests, "API digest run failed"),
        }
        Ok(Some(RunReport {
            status,
            digests,
            digest_id,
            error,
        }))
    }

    /// One batch: request, check, publish. Returns the digest id and the open
    /// articles that did not fit, or `None` if nothing is pending.
    async fn one_batch(
        &self,
        backend: &Backend,
        model: &str,
        st: &ApiSettings,
        usage: &mut (i64, i64),
    ) -> Result<Option<(Option<i64>, i64)>> {
        let mut batch = self.digest.create_batch(None).await?;
        let Some(mut batch_id) = batch.batch_id.clone() else {
            return Ok(None);
        };
        let topics = self.digest.topic_list().await?;
        let preferences = self.digest.preferences().await?;
        let recent = self
            .digest
            .recent_digests(batch.unread_digest.as_ref().map(|d| d.id))
            .await?;
        let feedback = self.digest.feedback().await?;
        let system = system_prompt(st.lang.unwrap_or(Lang::En));
        let schema = digest_schema();
        let mut note: Option<String> = None;
        let mut last_problem = String::new();

        for attempt in 1..=ATTEMPTS {
            let mut user = serde_json::to_string(&Payload {
                topics: &topics,
                preferences: preferences.as_deref(),
                recent_digests: &recent,
                unread_digest: batch.unread_digest.as_ref(),
                feedback: &feedback,
                articles: &batch.articles,
            })?;
            if let Some(n) = &note {
                user.push_str("\n\n");
                user.push_str(n);
            }
            let resp = backend
                .complete(&Request {
                    model,
                    system: &system,
                    user: &user,
                    schema: &schema,
                })
                .await
                .map_err(|e: ApiError| anyhow::Error::new(e))?;
            usage.0 += resp.input_tokens;
            usage.1 += resp.output_tokens;

            match &resp.stop {
                Stop::Refusal(why) => bail!(
                    "the model declined to write this digest{}",
                    why.as_ref().map(|c| format!(" ({c})")).unwrap_or_default()
                ),
                Stop::Length => {
                    // Too many articles for one answer: try again with half.
                    let half = (batch.batch_size as i64 / 2).max(1);
                    warn!(
                        batch_size = batch.batch_size,
                        "digest hit the output limit, halving the batch"
                    );
                    last_problem = "the answer hit the output limit".into();
                    batch = self.digest.create_batch(Some(half)).await?;
                    let Some(id) = batch.batch_id.clone() else {
                        return Ok(None);
                    };
                    batch_id = id;
                    note = None;
                    continue;
                }
                Stop::Done => {}
            }

            let input: DigestInput = match serde_json::from_str(extract_json(&resp.text)) {
                Ok(i) => i,
                Err(e) => {
                    warn!(attempt, error = %e, "digest answer is not valid JSON");
                    last_problem = format!("the answer was not valid JSON ({e})");
                    note = Some(format!(
                        "A previous answer could not be read ({e}). Answer with the digest JSON only."
                    ));
                    continue;
                }
            };
            match self.digest.ack_batch(&batch_id, Some(&input), "api").await {
                Ok(out) => return Ok(Some((out.digest_id, batch.remaining_after_batch))),
                Err(e) => match e.downcast_ref::<InvalidDigest>() {
                    Some(invalid) => {
                        warn!(attempt, problem = %invalid.0, "digest rejected");
                        last_problem = invalid.0.clone();
                        note = Some(format!(
                            "A previous answer was rejected by oxwire: {} Fix this.",
                            invalid.0
                        ));
                    }
                    None => return Err(e),
                },
            }
        }
        bail!("no usable digest after {ATTEMPTS} attempts: {last_problem}")
    }

    /// Check every 30 seconds whether a scheduled time is due.
    pub async fn run_scheduler(self, shutdown: CancellationToken) {
        if !self.configured() {
            return;
        }
        let db = self.digest.db().clone();
        match api_runs::mark_interrupted(&db).await {
            Ok(n) if n > 0 => warn!(runs = n, "API digest runs interrupted by the last shutdown"),
            Ok(_) => {}
            Err(e) => warn!(error = ?e, "could not clean up API runs"),
        }
        let _ = api_runs::prune(&db, db::now() - KEEP_RUNS_DAYS * 86_400).await;
        loop {
            if let Err(e) = self.tick().await {
                warn!(error = ?e, "API digest schedule check failed");
            }
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
                _ = shutdown.cancelled() => break,
            }
        }
    }

    async fn tick(&self) -> Result<()> {
        let st = self.settings().await?;
        if !st.enabled || st.times.is_empty() {
            return Ok(());
        }
        let db = self.digest.db();
        let now = Utc::now().with_timezone(&self.cfg.timezone);
        let last = db::settings::get_meta(db, META_LAST_SLOT).await?;
        let Some(slot) = due_slot(now, &st.times, last.as_deref()) else {
            return Ok(());
        };
        if self.is_running() {
            return Ok(()); // a manual run is going on; try again next tick
        }
        // Marked first, so a failing run is not repeated every 30 seconds.
        db::settings::set_meta(db, META_LAST_SLOT, &slot).await?;
        info!(%slot, "scheduled API digest due");
        self.run(Trigger::Schedule).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Europe::Berlin;

    fn t(s: &str) -> NaiveTime {
        NaiveTime::parse_from_str(s, "%H:%M").unwrap()
    }

    fn at(s: &str) -> DateTime<chrono_tz::Tz> {
        Berlin
            .from_local_datetime(
                &chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap(),
            )
            .unwrap()
    }

    #[test]
    fn times_are_parsed_sorted_and_deduplicated() {
        assert_eq!(
            parse_times("18:00, 7:30;18:00 06:05").unwrap(),
            vec![t("06:05"), t("07:30"), t("18:00")]
        );
        assert!(parse_times("").unwrap().is_empty());
        assert!(parse_times("7 Uhr").is_err());
        assert!(parse_times("25:00").is_err());
        assert_eq!(format_times(&[t("07:00"), t("18:30")]), "07:00, 18:30");
    }

    #[test]
    fn a_time_is_due_once_within_the_catch_up_window() {
        let times = [t("07:00"), t("18:00")];
        assert_eq!(due_slot(at("2026-12-08 06:59"), &times, None), None);
        assert_eq!(
            due_slot(at("2026-12-08 07:00"), &times, None).as_deref(),
            Some("2026-12-08 07:00")
        );
        assert_eq!(
            due_slot(at("2026-12-08 07:40"), &times, Some("2026-12-07 18:00")).as_deref(),
            Some("2026-12-08 07:00")
        );
        // handled already
        assert_eq!(
            due_slot(at("2026-12-08 07:10"), &times, Some("2026-12-08 07:00")),
            None
        );
        // missed by more than the window
        assert_eq!(
            due_slot(at("2026-12-08 08:05"), &times, Some("2026-12-07 18:00")),
            None
        );
    }

    #[test]
    fn a_late_evening_time_is_caught_up_after_midnight() {
        let times = [t("23:30")];
        assert_eq!(
            due_slot(at("2026-12-09 00:10"), &times, Some("2026-12-07 23:30")).as_deref(),
            Some("2026-12-08 23:30")
        );
    }

    #[test]
    fn next_run_is_today_or_tomorrow() {
        let times = [t("07:00"), t("18:00")];
        assert_eq!(
            next_run(at("2026-12-08 12:00"), &times),
            Some(at("2026-12-08 18:00"))
        );
        assert_eq!(
            next_run(at("2026-12-08 19:00"), &times),
            Some(at("2026-12-09 07:00"))
        );
        assert_eq!(next_run(at("2026-12-08 19:00"), &[]), None);
    }

    #[test]
    fn cost_uses_list_prices() {
        let c = cost("claude-sonnet-5-5", 30_000, 4_000);
        assert!((c - 0.10).abs() < 1e-9, "{c}");
        assert_eq!(cost("unknown", 1, 1), 0.0);
    }

    #[test]
    fn schema_matches_digest_input() {
        let example = json!({
            "title": "T", "intro": "",
            "sections": [{"topic": "A", "items": [{"headline": "H", "text": "x", "article_ids": [1]}]}]
        });
        let parsed: DigestInput = serde_json::from_value(example).unwrap();
        assert_eq!(parsed.sections[0].items[0].article_ids, vec![1]);
        assert_eq!(digest_schema()["additionalProperties"], json!(false));
    }
}
