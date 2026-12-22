//! Ecnanib: one application that serves the interface, runs the agents and
//! schedules their decision cycles (ARC-001).

use std::{collections::HashMap, path::Path, process::ExitCode, sync::Arc};

use anyhow::{Context, anyhow, bail};
use chrono::Utc;
use sea_orm::DatabaseConnection;
use tokio::net::TcpListener;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing::Instrument;

use crate::{
    config::{HttpSettings, Settings},
    exchange::{Exchange, MarketType, binance::Binance},
    provider::{Provider, ProviderId},
};

mod accounts;
mod agents;
mod audit;
mod config;
mod credentials;
mod db;
mod exchange;
mod logging;
mod provider;
mod scheduler;
#[cfg(test)]
mod testutil;
mod web;

const DEFAULT_CONFIG_PATH: &str = "config.toml";

/// What every part of the application shares. Cloning is cheap.
#[derive(Clone)]
pub struct AppState {
    pub settings: Arc<Settings>,
    pub db: DatabaseConnection,
    pub exchange: Arc<dyn Exchange>,
    pub providers: Arc<HashMap<ProviderId, Arc<dyn Provider>>>,
}

fn main() -> ExitCode {
    // Until logging is set up, a failure can only be printed.
    let started = configuration().and_then(|(path, settings)| {
        let logging = logging::init(&settings.logging, settings.secrets())?;
        Ok((path, settings, logging))
    });
    // Held to the end: dropping it writes out what the file output still holds.
    let (path, settings, _logging) = match started {
        Ok(started) => started,
        Err(error) => {
            eprintln!("ecnanib: {error:#}");
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(config = %path, "configuration loaded");

    match runtime().and_then(|runtime| runtime.block_on(run(settings))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

/// What must hold before anything starts: an environment that changes
/// nothing (CFG-002) and one valid configuration file (CFG-001, CFG-005).
fn configuration() -> anyhow::Result<(String, Settings)> {
    config::check_environment()?;
    let path = config_path(std::env::args().skip(1))?;
    let settings = Settings::load(Path::new(&path))?;
    Ok((path, settings))
}

/// The configuration file is the one optional argument. Without it, it is
/// `config.toml` in the working directory.
fn config_path(mut arguments: impl Iterator<Item = String>) -> anyhow::Result<String> {
    let path = arguments.next();
    if arguments.next().is_some() {
        bail!("there is exactly one configuration file; usage: ecnanib [CONFIG_FILE]");
    }
    Ok(path.unwrap_or_else(|| DEFAULT_CONFIG_PATH.to_owned()))
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    // The worker count is given here because the runtime would otherwise take
    // it from an environment variable (CFG-002).
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .context("cannot start the async runtime")
}

async fn run(settings: Settings) -> anyhow::Result<()> {
    let db = db::connect(&settings.database).await?;
    tracing::info!("database connected");

    let Some(lock) = db::acquire_instance_lock(&db).await? else {
        bail!("another instance is active on this database; this one will not start");
    };
    tracing::info!("instance lock acquired");

    // Only the active instance changes the schema, and nothing is served
    // until the schema is the one this build expects (DB-003).
    db::migrate(&db).await?;

    let http = http_client(&settings.http)?;
    let state = AppState {
        exchange: Arc::new(Binance::new(&settings.exchange.binance, http.clone())),
        providers: Arc::new(provider::all(
            &settings.providers,
            settings.http.timeout,
            &http,
        )),
        settings: Arc::new(settings),
        db,
    };

    // Before anything is served: an account whose address is no longer
    // listed does not act as an Administrator (ACC-006).
    accounts::apply_administrators(&state, Utc::now())
        .await
        .map_err(|error| anyhow!("cannot apply `administrators.emails`: {error}"))?;

    // Before anything is served: every stored credential opens with the
    // master key of the file, and with no other (KEY-010).
    credentials::apply_master_key(&state, Utc::now())
        .await
        .map_err(|error| anyhow!("cannot use the stored credentials: {error}"))?;

    let address = state.settings.server.listen;
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;

    let shutdown = CancellationToken::new();
    // The lock outlives everything else: it is released only when this
    // instance's work has stopped.
    let release_lock = CancellationToken::new();
    let lock_holder = tokio::spawn(lock.hold(shutdown.clone(), release_lock.clone()));

    // Everything else that runs in the background is in-process and tracked here.
    let tasks = TaskTracker::new();
    let server = tasks.spawn(serve(listener, state.clone(), shutdown.clone()));
    tasks.spawn(check_external_systems(state.clone()));
    tasks.spawn(scheduler::run(
        state.clone(),
        shutdown.clone(),
        tasks.clone(),
    ));
    tasks.spawn(db::retention::run(state.clone(), shutdown.clone()));
    tokio::spawn(cancel_on_signal(shutdown.clone()));
    tracing::info!(%address, "listening");

    shutdown.cancelled().await;
    tasks.close();
    let grace = state.settings.server.shutdown_grace;
    if tokio::time::timeout(grace, tasks.wait()).await.is_err() {
        tracing::warn!("work still running after the grace period; abandoning it");
    }

    // Only now may another instance take over.
    release_lock.cancel();
    let lock_held = lock_holder.await;
    if let Err(error) = state.db.close().await {
        tracing::warn!(%error, "closing the database");
    }
    tracing::info!("stopped");

    // A failed server or a lost lock is a failure of the run, so that a
    // supervisor restarts the service.
    if server.is_finished() {
        server
            .await
            .context("web server task failed")?
            .context("web server failed")?;
    }
    lock_held.context("instance lock task failed")?
}

/// Serves the interface until `shutdown`. Whatever ends the server, the rest
/// of the application stops with it.
async fn serve(
    listener: TcpListener,
    state: AppState,
    shutdown: CancellationToken,
) -> std::io::Result<()> {
    let result = axum::serve(listener, web::router(state))
        .with_graceful_shutdown(shutdown.clone().cancelled_owned())
        .await;
    shutdown.cancel();
    result
}

/// The one HTTP client for every outbound call. Adapters give it addresses
/// from the configuration file and nothing else (SEC-006).
pub fn http_client(settings: &HttpSettings) -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(settings.timeout)
        .connect_timeout(settings.connect_timeout)
        // A redirect could lead to a host that is not in the configuration.
        .redirect(reqwest::redirect::Policy::none())
        // Proxy settings would come from the environment (CFG-002).
        .no_proxy()
        .build()
        .context("cannot build the HTTP client")
}

/// Logs whether each external system answers. Never fatal: an outage at
/// start-up is handled like an outage at any other time.
async fn check_external_systems(state: AppState) {
    for market in [MarketType::Spot, MarketType::Futures] {
        match state.exchange.server_time(market).await {
            Ok(time) => {
                let skew_ms = (time - Utc::now()).num_milliseconds();
                tracing::info!(?market, skew_ms, "exchange reachable");
            }
            Err(error) => tracing::warn!(?market, %error, "exchange not reachable"),
        }
    }
    for provider in state.providers.values() {
        let id = provider.id();
        let key = &state.settings.providers.get(id).catalog_api_key;
        let check = async {
            if key.is_empty() {
                tracing::info!("no catalog key configured; not checked");
                return;
            }
            match provider.list_models(key).await {
                Ok(models) => tracing::info!(models = models.len(), "provider reachable"),
                Err(error) => tracing::warn!(%error, "provider not reachable"),
            }
        };
        // Whatever is logged during the call, by the adapter or by a
        // library, carries the provider (LOG-003).
        check
            .instrument(tracing::info_span!("provider_check", provider = %id))
            .await;
    }
}

/// Requests shutdown on SIGINT or SIGTERM.
async fn cancel_on_signal(shutdown: CancellationToken) {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => tracing::info!("interrupt received; shutting down"),
        () = terminate => tracing::info!("termination requested; shutting down"),
        () = shutdown.cancelled() => return,
    }
    shutdown.cancel();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MNT-002: every external system can be replaced by a test double, and
    /// the rest of the application reaches it only through the contract.
    #[tokio::test]
    async fn external_systems_are_replaceable_by_test_doubles() {
        let state = testutil::state();

        let time = state
            .exchange
            .server_time(MarketType::Futures)
            .await
            .unwrap();
        assert_eq!(time, testutil::exchange_time());

        assert_eq!(state.providers.len(), 4);
        for (id, provider) in state.providers.iter() {
            assert_eq!(provider.id(), *id);
            let models = provider.list_models(&testutil::key()).await.unwrap();
            assert_eq!(models[0].id, format!("{id}-fake-1"));
        }
    }

    #[test]
    fn real_adapters_cover_the_four_providers() {
        let settings = testutil::settings();
        let providers = provider::all(
            &settings.providers,
            settings.http.timeout,
            &testutil::http_client(),
        );
        for id in ProviderId::ALL {
            assert_eq!(providers[&id].id(), id);
        }
    }

    #[test]
    fn there_is_exactly_one_configuration_file() {
        let path = |arguments: &[&str]| config_path(arguments.iter().map(|&a| a.to_owned()));
        assert_eq!(path(&[]).unwrap(), "config.toml");
        assert_eq!(path(&["/etc/ecnanib.toml"]).unwrap(), "/etc/ecnanib.toml");
        let error = path(&["a.toml", "b.toml"]).unwrap_err().to_string();
        assert!(error.contains("exactly one configuration file"), "{error}");
    }
}
