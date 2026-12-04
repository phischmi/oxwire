//! Shared application state.

use std::sync::Arc;

use crate::{
    auth::{login::LoginGuard, oauth::OAuthState},
    config::Config,
    db::Db,
    digest::DigestService,
    poller::Poller,
};

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub cfg: Arc<Config>,
    pub digest: DigestService,
    pub poller: Poller,
    pub oauth: Arc<OAuthState>,
    pub login: Arc<LoginGuard>,
}

impl AppState {
    pub fn new(db: Db, cfg: Arc<Config>) -> anyhow::Result<Self> {
        Ok(Self {
            digest: DigestService::new(db.clone(), cfg.clone()),
            poller: Poller::new(db.clone(), cfg.clone())?,
            oauth: Arc::new(OAuthState::new(&cfg.user_agent)?),
            login: Arc::default(),
            db,
            cfg,
        })
    }
}
