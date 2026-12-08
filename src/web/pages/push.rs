//! Push notifications: devices subscribe from the settings page.

use super::*;

pub(super) struct PushDeviceVm {
    pub id: i64,
    pub label: String,
    pub since: String,
    pub status: String,
    pub failing: bool,
}

pub(super) async fn push_devices(s: &AppState, lang: Lang) -> AppResult<Vec<PushDeviceVm>> {
    let now = db::now();
    Ok(db::push::list(&s.db)
        .await?
        .into_iter()
        .map(|d| PushDeviceVm {
            id: d.id,
            label: d.label,
            since: lang.datetime(d.created_at),
            failing: d.fail_count > 0,
            status: match (&d.last_error, d.last_ok_at) {
                (Some(e), _) => e.clone(),
                (None, Some(t)) => match lang {
                    Lang::De => format!("zuletzt zugestellt {}", lang.ago(t, now)),
                    Lang::En => format!("last delivered {}", lang.ago(t, now)),
                },
                (None, None) => String::new(),
            },
        })
        .collect())
}

/// "Chrome · Android" from a user agent.
fn device_label(ua: &str) -> String {
    let browser = if ua.contains("Edg/") || ua.contains("EdgA/") {
        "Edge"
    } else if ua.contains("SamsungBrowser") {
        "Samsung Internet"
    } else if ua.contains("Firefox/") || ua.contains("FxiOS") {
        "Firefox"
    } else if ua.contains("Chrome/") || ua.contains("CriOS") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else {
        "Browser"
    };
    let os = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        "macOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        return browser.into();
    };
    format!("{browser} · {os}")
}

#[derive(Deserialize)]
pub(super) struct SubscriptionJson {
    endpoint: String,
    keys: Option<SubscriptionKeys>,
}

#[derive(Deserialize)]
struct SubscriptionKeys {
    p256dh: String,
    auth: String,
}

fn b64_len(s: &str) -> Option<usize> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .ok()
        .map(|b| b.len())
}

/// Called by app.js with the browser's `PushSubscription`.
pub(super) async fn push_subscribe(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    axum::Json(sub): axum::Json<SubscriptionJson>,
) -> AppResult<Response> {
    let keys = sub
        .keys
        .ok_or_else(|| AppError::BadRequest("keys missing".into()))?;
    if sub.endpoint.len() > 2048 || !crate::push::endpoint_allowed(&sub.endpoint) {
        return Err(AppError::BadRequest("unknown push service".into()));
    }
    if b64_len(&keys.p256dh) != Some(65) || b64_len(&keys.auth) != Some(16) {
        return Err(AppError::BadRequest("invalid keys".into()));
    }
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let label = device_label(ua);
    db::push::upsert(
        &s.db,
        &db::push::NewSubscription {
            endpoint: &sub.endpoint,
            p256dh: &keys.p256dh,
            auth: &keys.auth,
            lang: lang.code(),
            label: &label,
        },
    )
    .await?;
    tracing::info!(device = %label, "push notifications enabled");
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
pub(super) struct EndpointJson {
    endpoint: String,
}

pub(super) async fn push_unsubscribe(
    State(s): State<AppState>,
    axum::Json(e): axum::Json<EndpointJson>,
) -> AppResult<Response> {
    db::push::delete_endpoint(&s.db, &e.endpoint).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(super) async fn push_delete(
    State(s): State<AppState>,
    lang: Lang,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    db::push::delete(&s.db, id).await?;
    if is_htmx(&headers) {
        return Ok(Html("").into_response());
    }
    Ok(redirect_ok(
        "/settings#push",
        lang.pick("Gerät entfernt.", "Device removed."),
    ))
}

pub(super) async fn push_test(State(s): State<AppState>, lang: Lang) -> AppResult<Response> {
    let r = s
        .push
        .send_all(|l| crate::push::Message {
            title: "oxwire".into(),
            body: l
                .pick(
                    "Push-Nachrichten funktionieren. So meldet sich oxwire bei neuen Digests.",
                    "Push notifications work. This is how oxwire tells you about new digests.",
                )
                .into(),
            url: "/settings#push".into(),
            tag: "test".into(),
        })
        .await?;
    let msg = match lang {
        Lang::De => format!(
            "Testnachricht an {} Gerät(e) gesendet{}{}.",
            r.sent,
            if r.failed > 0 {
                format!(", {} fehlgeschlagen", r.failed)
            } else {
                String::new()
            },
            if r.removed > 0 {
                format!(", {} abgelaufene entfernt", r.removed)
            } else {
                String::new()
            }
        ),
        Lang::En => format!(
            "Test notification sent to {} device(s){}{}.",
            r.sent,
            if r.failed > 0 {
                format!(", {} failed", r.failed)
            } else {
                String::new()
            },
            if r.removed > 0 {
                format!(", {} expired ones removed", r.removed)
            } else {
                String::new()
            }
        ),
    };
    Ok(if r.failed > 0 {
        redirect_err("/settings#push", &msg)
    } else {
        redirect_ok("/settings#push", &msg)
    })
}

#[cfg(test)]
mod tests {
    use super::device_label;

    #[test]
    fn devices_are_named_from_the_user_agent() {
        assert_eq!(
            device_label(
                "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36"
            ),
            "Chrome · Android"
        );
        assert_eq!(
            device_label(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1"
            ),
            "Safari · iPhone"
        );
        assert_eq!(
            device_label(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0"
            ),
            "Firefox · Windows"
        );
        assert_eq!(device_label(""), "Browser");
    }
}
