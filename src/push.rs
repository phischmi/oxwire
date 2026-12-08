//! Web Push notifications for new digests.
//!
//! Browsers (and the installed web app on Android and iOS) subscribe with
//! their push service; oxwire encrypts a small JSON message per device
//! (RFC 8291, `aes128gcm`) and signs the request with its own VAPID key
//! (RFC 8292). The push service wakes the service worker (`/sw.js`), which
//! shows the notification. No third-party account is needed.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::{
    aead, agreement, hkdf,
    rand::{SecureRandom, SystemRandom},
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use serde::Serialize;
use tokio::sync::{OnceCell, broadcast};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use url::Url;

use crate::{
    config::Config,
    db::{self, Db, push::Subscription},
    web::i18n::Lang,
};

/// Push services of the browsers that support Web Push. Subscriptions for
/// other hosts are refused, so oxwire cannot be made to send requests to
/// arbitrary servers.
const PUSH_HOSTS: &[&str] = &[
    "fcm.googleapis.com",
    "android.googleapis.com",
    "push.services.mozilla.com",
    "push.apple.com",
    "notify.windows.com",
];
const VAPID_META: &str = "vapid_pkcs8";
/// How long the push service keeps a message for a device that is offline.
const TTL_SECS: u32 = 24 * 3600;
/// Record size announced in the header; one record holds the whole message.
const RECORD_SIZE: u32 = 4096;
/// Plain text limit: 4096 bytes minus header, padding delimiter and tag.
const MAX_PLAINTEXT: usize = 3900;
/// After a new digest, wait this long for more (an API run can publish
/// several), then send one notification.
const DEBOUNCE: Duration = Duration::from_secs(20);

/// Is this a push service endpoint oxwire sends to?
pub fn endpoint_allowed(endpoint: &str) -> bool {
    let Ok(u) = Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = u.host_str() else {
        return false;
    };
    u.scheme() == "https"
        && u.port().is_none()
        && PUSH_HOSTS
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

// ---------------------------------------------------------------------------
// Payload encryption (RFC 8291)

struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(ikm);
    let mut out = vec![0; len];
    prk.expand(&[info], Len(len))
        .and_then(|okm| okm.fill(&mut out))
        .expect("HKDF output length is valid");
    out
}

/// Encrypt `plaintext` for a subscription with the browser's public key
/// (`p256dh`, 65 bytes) and auth secret (16 bytes). Returns the request body.
pub fn encrypt(ua_public: &[u8], auth_secret: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    if ua_public.len() != 65 || ua_public[0] != 4 {
        bail!("invalid p256dh key");
    }
    if auth_secret.len() != 16 {
        bail!("invalid auth secret");
    }
    if plaintext.len() > MAX_PLAINTEXT {
        bail!("message too long");
    }
    let rng = SystemRandom::new();
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).map_err(|_| anyhow!("no randomness"))?;
    let ephemeral = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)
        .map_err(|_| anyhow!("key generation failed"))?;
    let as_public = ephemeral
        .compute_public_key()
        .map_err(|_| anyhow!("key generation failed"))?;
    let ecdh = agreement::agree_ephemeral(
        ephemeral,
        &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, ua_public),
        |secret| secret.to_vec(),
    )
    .map_err(|_| anyhow!("invalid p256dh key"))?;
    seal(
        &salt,
        as_public.as_ref(),
        &ecdh,
        ua_public,
        auth_secret,
        plaintext,
    )
}

/// The deterministic part of [`encrypt`].
fn seal(
    salt: &[u8; 16],
    as_public: &[u8],
    ecdh: &[u8],
    ua_public: &[u8],
    auth_secret: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let key_info = [b"WebPush: info\0".as_slice(), ua_public, as_public].concat();
    let ikm = hkdf(auth_secret, ecdh, &key_info, 32);
    let cek = hkdf(salt, &ikm, b"Content-Encoding: aes128gcm\0", 16);
    let nonce = hkdf(salt, &ikm, b"Content-Encoding: nonce\0", 12);

    let key = aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_128_GCM, &cek).map_err(|_| anyhow!("bad key"))?,
    );
    // A single (last) record: the plain text followed by the delimiter 0x02.
    let mut record = Vec::with_capacity(plaintext.len() + 17);
    record.extend_from_slice(plaintext);
    record.push(2);
    key.seal_in_place_append_tag(
        aead::Nonce::try_assume_unique_for_key(&nonce).map_err(|_| anyhow!("bad nonce"))?,
        aead::Aad::empty(),
        &mut record,
    )
    .map_err(|_| anyhow!("encryption failed"))?;

    let mut body = Vec::with_capacity(86 + record.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.len() as u8);
    body.extend_from_slice(as_public);
    body.extend_from_slice(&record);
    Ok(body)
}

// ---------------------------------------------------------------------------
// VAPID (RFC 8292)

struct Vapid {
    key: EcdsaKeyPair,
    public: String,
}

impl Vapid {
    /// The server key, created on first use and kept in the database.
    async fn load_or_create(db: &Db) -> Result<Self> {
        let rng = SystemRandom::new();
        let pkcs8 = match db::settings::get_meta(db, VAPID_META).await? {
            Some(s) => B64.decode(s.trim()).context("stored VAPID key")?,
            None => {
                let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
                    .map_err(|_| anyhow!("VAPID key generation failed"))?;
                db::settings::set_meta(db, VAPID_META, &B64.encode(doc.as_ref())).await?;
                info!("created VAPID key for push notifications");
                doc.as_ref().to_vec()
            }
        };
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8, &rng)
            .map_err(|_| anyhow!("stored VAPID key is invalid"))?;
        let public = B64.encode(key.public_key().as_ref());
        Ok(Self { key, public })
    }

    /// `Authorization` header for a request to `endpoint`.
    fn authorization(&self, endpoint: &Url, subject: &str) -> Result<String> {
        let aud = endpoint.origin().ascii_serialization();
        let exp = db::now() + 12 * 3600;
        let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = B64.encode(serde_json::to_vec(
            &serde_json::json!({"aud": aud, "exp": exp, "sub": subject}),
        )?);
        let input = format!("{header}.{claims}");
        let sig = self
            .key
            .sign(&SystemRandom::new(), input.as_bytes())
            .map_err(|_| anyhow!("signing failed"))?;
        Ok(format!(
            "vapid t={input}.{}, k={}",
            B64.encode(sig.as_ref()),
            self.public
        ))
    }
}

// ---------------------------------------------------------------------------
// Sending

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// What the service worker shows.
#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub title: String,
    pub body: String,
    /// Opened on click (path on this server).
    pub url: String,
    /// Notifications with the same tag replace each other.
    pub tag: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub sent: usize,
    pub failed: usize,
    /// Subscriptions the push service no longer knows; deleted.
    pub removed: usize,
}

#[derive(Clone)]
pub struct Pusher {
    db: Db,
    cfg: Arc<Config>,
    http: reqwest::Client,
    vapid: Arc<OnceCell<Vapid>>,
    debounce: Duration,
}

impl Pusher {
    pub fn new(db: Db, cfg: Arc<Config>) -> Result<Self> {
        crate::util::init_crypto();
        Ok(Self {
            http: reqwest::Client::builder()
                .user_agent(&cfg.user_agent)
                .timeout(Duration::from_secs(30))
                .connect_timeout(Duration::from_secs(10))
                // Push services answer directly; never follow elsewhere.
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            db,
            cfg,
            vapid: Arc::default(),
            debounce: DEBOUNCE,
        })
    }

    /// Shorter wait for more digests (tests).
    pub fn with_debounce(mut self, d: Duration) -> Self {
        self.debounce = d;
        self
    }

    async fn vapid(&self) -> Result<&Vapid> {
        self.vapid
            .get_or_try_init(|| Vapid::load_or_create(&self.db))
            .await
    }

    /// The public VAPID key browsers subscribe with (base64url).
    pub async fn public_key(&self) -> Result<String> {
        Ok(self.vapid().await?.public.clone())
    }

    /// Contact for the push services: the public URL if it is https,
    /// otherwise the project page.
    fn subject(&self) -> String {
        if self.cfg.public_url.scheme() == "https" {
            self.cfg.base()
        } else {
            crate::web::SOURCE_URL.to_string()
        }
    }

    /// Send one message per subscription; `msg` builds it in the device's
    /// language.
    pub async fn send_all(&self, msg: impl Fn(Lang) -> Message) -> Result<Report> {
        let subs = db::push::list(&self.db).await?;
        let mut report = Report::default();
        for s in &subs {
            let lang = Lang::parse(&s.lang).unwrap_or(Lang::En);
            match self.send(s, &msg(lang)).await {
                Ok(true) => {
                    report.sent += 1;
                    db::push::delivered(&self.db, s.id).await?;
                }
                Ok(false) => {
                    report.removed += 1;
                    info!(device = %s.label, "push subscription expired, removed");
                    db::push::delete(&self.db, s.id).await?;
                }
                Err(e) => {
                    report.failed += 1;
                    warn!(device = %s.label, error = %e, "push failed");
                    db::push::failed(&self.db, s.id, &format!("{e:#}")).await?;
                }
            }
        }
        Ok(report)
    }

    /// `Ok(false)`: the subscription is gone (404/410).
    async fn send(&self, s: &Subscription, msg: &Message) -> Result<bool> {
        let endpoint = Url::parse(&s.endpoint)?;
        let p256dh = B64.decode(s.p256dh.trim_end_matches('='))?;
        let auth = B64.decode(s.auth.trim_end_matches('='))?;
        let body = encrypt(&p256dh, &auth, &serde_json::to_vec(msg)?)?;
        let authorization = self
            .vapid()
            .await?
            .authorization(&endpoint, &self.subject())?;
        let resp = self
            .http
            .post(endpoint)
            .header("TTL", TTL_SECS.to_string())
            .header("Urgency", "normal")
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("Authorization", authorization)
            .body(body)
            .send()
            .await
            .map_err(|e| anyhow!("push service not reachable: {e}"))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(true);
        }
        if matches!(status.as_u16(), 404 | 410) {
            return Ok(false);
        }
        let text = resp.text().await.unwrap_or_default();
        let text: String = text.trim().chars().take(200).collect();
        bail!("push service answered {status}: {text}")
    }

    /// Notification for new digests (`count` of them, `latest` the newest).
    pub async fn digest_message(
        &self,
        latest: i64,
        count: usize,
    ) -> Result<Option<impl Fn(Lang) -> Message + use<>>> {
        let Some(d) = db::digests::get(&self.db, latest).await? else {
            return Ok(None);
        };
        let doc = d.doc();
        let intro = doc
            .as_ref()
            .map(|x| x.intro.trim().to_string())
            .filter(|i| !i.is_empty());
        let (topics, stories) = doc.as_ref().map_or((String::new(), 0), |x| {
            (
                x.sections
                    .iter()
                    .map(|s| s.topic.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                x.sections.iter().map(|s| s.items.len()).sum::<usize>(),
            )
        });
        let fallback = d.preview(180);
        Ok(Some(move |lang: Lang| {
            let title = crate::digest::digest_title(doc.as_ref(), lang, d.created_at);
            if count > 1 {
                return Message {
                    title: match lang {
                        Lang::De => format!("{count} neue Digests"),
                        Lang::En => format!("{count} new digests"),
                    },
                    body: title,
                    url: "/digests".into(),
                    tag: "digest".into(),
                };
            }
            // The title already names the biggest stories: the body gives the
            // intro, or else what the digest covers.
            let body = match (&intro, stories) {
                (Some(i), _) => shorten(i, 180),
                (None, 0) => fallback.clone(),
                (None, n) => match lang {
                    Lang::De => {
                        format!("{n} {} · {topics}", if n == 1 { "Story" } else { "Storys" })
                    }
                    Lang::En => format!(
                        "{n} {} · {topics}",
                        if n == 1 { "story" } else { "stories" }
                    ),
                },
            };
            Message {
                title,
                body,
                url: format!("/digests/{latest}"),
                tag: "digest".into(),
            }
        }))
    }

    /// Notify about one or more new digests.
    pub async fn notify_digests(&self, latest: i64, count: usize) -> Result<Report> {
        match self.digest_message(latest, count).await? {
            Some(msg) => self.send_all(msg).await,
            None => Ok(Report::default()),
        }
    }

    /// Send a notification for each new digest until shutdown. Digests that
    /// arrive within a short time are announced together.
    pub async fn run(self, mut rx: broadcast::Receiver<i64>, shutdown: CancellationToken) {
        loop {
            let first = tokio::select! {
                _ = shutdown.cancelled() => return,
                r = rx.recv() => r,
            };
            let mut latest = match first {
                Ok(id) => id,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            };
            let mut count = 1;
            let deadline = tokio::time::sleep(self.debounce);
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    _ = shutdown.cancelled() => return,
                    _ = &mut deadline => break,
                    r = rx.recv() => match r {
                        Ok(id) => { latest = latest.max(id); count += 1; }
                        Err(broadcast::error::RecvError::Lagged(n)) => count += n as usize,
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                }
            }
            if db::push::list(&self.db).await.is_ok_and(|s| s.is_empty()) {
                continue;
            }
            match self.notify_digests(latest, count).await {
                Ok(r) => info!(
                    digest = latest,
                    sent = r.sent,
                    failed = r.failed,
                    removed = r.removed,
                    "push notifications sent"
                ),
                Err(e) => warn!(error = %e, "push notifications failed"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_push_services_are_allowed() {
        for ok in [
            "https://fcm.googleapis.com/fcm/send/abc",
            "https://updates.push.services.mozilla.com/wpush/v2/abc",
            "https://web.push.apple.com/QAbc",
            "https://wns2-par02p.notify.windows.com/w/?token=abc",
        ] {
            assert!(endpoint_allowed(ok), "{ok}");
        }
        for bad in [
            "http://fcm.googleapis.com/fcm/send/abc",
            "https://fcm.googleapis.com:8443/x",
            "https://evilpush.apple.com/x",
            "https://push.apple.com.evil.example/x",
            "https://127.0.0.1/x",
            "file:///etc/passwd",
            "",
        ] {
            assert!(!endpoint_allowed(bad), "{bad}");
        }
    }

    /// Decrypt like a browser: the receiver's ECDH key, the auth secret and
    /// the header of the body give the same content key.
    #[test]
    fn a_browser_can_decrypt_the_message() {
        let rng = SystemRandom::new();
        let ua_key = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let ua_public = ua_key.compute_public_key().unwrap().as_ref().to_vec();
        let mut auth = [0u8; 16];
        rng.fill(&mut auth).unwrap();

        let body = encrypt(&ua_public, &auth, b"{\"title\":\"Hallo\"}").unwrap();
        let salt: [u8; 16] = body[..16].try_into().unwrap();
        assert_eq!(&body[16..20], &RECORD_SIZE.to_be_bytes());
        assert_eq!(body[20], 65);
        let as_public = &body[21..86];
        let ecdh = agreement::agree_ephemeral(
            ua_key,
            &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, as_public),
            |s| s.to_vec(),
        )
        .unwrap();
        let key_info = [b"WebPush: info\0".as_slice(), &ua_public, as_public].concat();
        let ikm = hkdf(&auth, &ecdh, &key_info, 32);
        let cek = hkdf(&salt, &ikm, b"Content-Encoding: aes128gcm\0", 16);
        let nonce = hkdf(&salt, &ikm, b"Content-Encoding: nonce\0", 12);
        let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
        let mut record = body[86..].to_vec();
        let plain = key
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(&nonce).unwrap(),
                aead::Aad::empty(),
                &mut record,
            )
            .unwrap();
        assert_eq!(plain, b"{\"title\":\"Hallo\"}\x02");
    }

    #[test]
    fn bad_keys_and_long_messages_are_refused() {
        assert!(encrypt(&[4; 64], &[0; 16], b"x").is_err());
        assert!(encrypt(&[4; 65], &[0; 15], b"x").is_err());
        let mut k = [0u8; 65];
        k[0] = 4;
        assert!(encrypt(&k, &[0; 16], b"x").is_err(), "not a curve point");
    }
}
