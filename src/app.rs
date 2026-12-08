//! Shared application state.

use std::sync::Arc;

use crate::{
    auth::{login::LoginGuard, oauth::OAuthState},
    config::Config,
    db::Db,
    digest::DigestService,
    llm::DigestRunner,
    poller::Poller,
};

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub cfg: Arc<Config>,
    pub digest: DigestService,
    /// Digests through the Claude API (inactive without a key).
    pub api: DigestRunner,
    pub poller: Poller,
    /// Push notifications for new digests.
    pub push: crate::push::Pusher,
    pub oauth: Arc<OAuthState>,
    pub login: Arc<LoginGuard>,
}

impl AppState {
    pub fn new(db: Db, cfg: Arc<Config>) -> anyhow::Result<Self> {
        let digest = DigestService::new(db.clone(), cfg.clone());
        Ok(Self {
            api: DigestRunner::new(digest.clone(), cfg.clone())?,
            digest,
            poller: Poller::new(db.clone(), cfg.clone())?,
            push: crate::push::Pusher::new(db.clone(), cfg.clone())?,
            oauth: Arc::new(OAuthState::new(&cfg.user_agent)?),
            login: Arc::default(),
            db,
            cfg,
        })
    }
}
