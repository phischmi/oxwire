use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use oxwire::{app::AppState, config::Config, db, web};
use tokio_util::sync::CancellationToken;
use tracing::info;
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

fn init_logging(json: bool) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info,sqlx=warn,rmcp=warn"));
    let registry = tracing_subscriber::registry().with(filter);
    if json {
        registry
            .with(
                fmt::layer()
                    .json()
                    .flatten_event(true)
                    .with_current_span(false),
            )
            .init();
    } else {
        registry.with(fmt::layer().compact()).init();
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    oxwire::util::init_crypto();
    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => serve().await,
        Some("healthcheck") => healthcheck().await,
        Some("reset-password") => reset_password().await,
        Some("--version" | "-V" | "version") => {
            println!("oxwire {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(other) => {
            eprintln!(
                "unknown command {other:?}. Usage: oxwire [serve|healthcheck|reset-password|version]"
            );
            std::process::exit(2);
        }
    }
}

/// Forget the web UI password and sign out every browser. The next visit
/// leads to `/setup`; the setup code appears in the server log.
async fn reset_password() -> Result<()> {
    let cfg = Config::from_env()?;
    let db = db::connect(&cfg.database_url).await?;
    oxwire::auth::login::reset(&db).await?;
    println!(
        "Password removed and all browsers signed out.\n\
         Open {}/setup – the setup code is in the log: docker compose logs oxwire | grep setup",
        cfg.base()
    );
    Ok(())
}

/// Used as Docker HEALTHCHECK (the runtime image has no curl).
async fn healthcheck() -> Result<()> {
    let port = std::env::var("OXWIRE_BIND")
        .ok()
        .and_then(|b| b.rsplit(':').next().map(str::to_string))
        .unwrap_or_else(|| "8080".into());
    let resp = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()?
        .get(format!("http://127.0.0.1:{port}/healthz"))
        .send()
        .await
        .context("health endpoint not reachable")?;
    if resp.status().is_success() {
        Ok(())
    } else {
        anyhow::bail!("unhealthy: HTTP {}", resp.status())
    }
}

async fn serve() -> Result<()> {
    let cfg = Arc::new(Config::from_env()?);
    init_logging(cfg.log_json);
    info!(version = env!("CARGO_PKG_VERSION"), public_url = %cfg.base(), "starting oxwire");
    if cfg.public_url.scheme() != "https" {
        tracing::warn!("OXWIRE_PUBLIC_URL is not https – OAuth with claude.ai requires https");
    }

    if !cfg.database_url.contains(":memory:") {
        std::fs::create_dir_all(&cfg.data_dir).ok();
    }
    oxwire::web::views::set_timezone(cfg.timezone);
    let db = db::connect(&cfg.database_url).await?;
    let state = AppState::new(db, cfg.clone())?;
    if cfg.ui_auth == oxwire::config::UiAuth::Password
        && !oxwire::auth::login::password_is_set(&state.db).await?
    {
        state.login.setup_code(&cfg.base());
    }
    let shutdown = CancellationToken::new();

    let poller = tokio::spawn(state.poller.clone().run(shutdown.clone()));
    let housekeeping = tokio::spawn(state.digest.clone().run_housekeeping(shutdown.clone()));
    if state.api.configured() {
        info!("Claude API key found – scheduled API digests available");
    }
    tokio::spawn(state.api.clone().run_scheduler(shutdown.clone()));
    tokio::spawn(
        state
            .push
            .clone()
            .run(state.digest.subscribe_published(), shutdown.clone()),
    );

    let app = web::router(state, shutdown.clone());
    let listener = tokio::net::TcpListener::bind(cfg.bind)
        .await
        .with_context(|| format!("binding {}", cfg.bind))?;
    info!(addr = %cfg.bind, "listening");

    let sd = shutdown.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            info!("shutting down");
            sd.cancel();
        })
        .await?;

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        let _ = poller.await;
        let _ = housekeeping.await;
    })
    .await;
    info!("bye");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}
