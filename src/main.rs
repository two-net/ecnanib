//! Ecnanib: one application that serves the interface, runs the agents and
//! schedules their decision cycles (ARC-001).

use std::{collections::HashMap, path::Path, process::ExitCode, sync::Arc};

use anyhow::{Context, anyhow, bail};
use chrono::Utc;
use sea_orm::DatabaseConnection;
use tokio::{net::TcpListener, sync::Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    config::{HttpSettings, Settings},
    exchange::{Exchange, MarketType, binance::Binance},
    provider::{Provider, ProviderId},
};

mod accounts;
mod agents;
mod audit;
mod catalog;
mod config;
mod costs;
mod credentials;
mod db;
mod decisions;
mod exchange;
mod experience;
mod health;
mod logging;
mod notifications;
mod orders;
mod prompts;
mod provider;
mod risk;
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
    /// What the orders of every agent share (EXC-007, EXC-012).
    pub orders: Arc<orders::Trading>,
    /// What the background jobs have done since the service started
    /// (ADM-001).
    pub work: Arc<health::Work>,
    /// How many forms each client has sent of those that need no session
    /// (SEC-004).
    pub throttle: Arc<accounts::throttle::Throttle>,
    /// How many agents a candle close attends to at a time before their
    /// cycles decide (PRF-001): half of the connections to the database, so
    /// that a page finds one meanwhile (PRF-004).
    pub at_close: Arc<Semaphore>,
    /// When the calls with each key for an AI provider start (PRF-003).
    pub keys: Arc<provider::limits::Keys>,
    /// What the service has measured of its own pace since it started
    /// (PRF-001, PRF-002, PRF-004).
    pub performance: Arc<health::Performance>,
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
        at_close: Arc::new(Semaphore::new(settings.database.at_a_close())),
        keys: Arc::new(provider::limits::Keys::new(
            settings.decision.call_spacing(),
        )),
        settings: Arc::new(settings),
        db,
        orders: Arc::default(),
        work: Arc::new(health::Work::new(Utc::now())),
        throttle: Arc::default(),
        performance: Arc::default(),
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

    // Before anything is served: every market type, timeframe and role has a
    // prompt, so that no agent decides without one (PRM-001).
    prompts::apply_builtin(&state.db, Utc::now())
        .await
        .map_err(|error| anyhow!("cannot store the built-in prompts: {error}"))?;

    // Before anything is served: a cycle that the last stop interrupted is
    // ended as hold, and is not replayed (REL-001).
    decisions::abandon_running(&state.db, Utc::now())
        .await
        .context("cannot end the decision cycles that the last stop interrupted")?;

    // Before anything is served: an agent that the daily loss limit paused
    // runs again if its day passed while the service was down (RSK-006).
    let resumed = agents::resume_after_daily_loss(&state, None, Utc::now()).await;
    if resumed > 0 {
        tracing::info!(resumed, "agents resumed after their daily loss limit");
    }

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
    // Reconciles every agent with its venue at once (REL-001), then follows
    // the orders (EXC-007).
    tasks.spawn(orders::run(state.clone(), shutdown.clone()));
    tasks.spawn(db::retention::run(state.clone(), shutdown.clone()));
    // Scores the stances whose evaluation horizon has passed (DXP-002).
    tasks.spawn(experience::run(state.clone(), shutdown.clone()));
    // Asks for the review of every trade that has closed (TXP-004).
    tasks.spawn(experience::lessons::run(state.clone(), shutdown.clone()));
    tasks.spawn(catalog::run(state.clone(), shutdown.clone()));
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
/// from the configuration file and nothing else (SEC-006), and it sends
/// nothing that is not encrypted in transit (SEC-001).
pub fn http_client(settings: &HttpSettings) -> anyhow::Result<reqwest::Client> {
    outbound(settings)
        // The addresses of the configuration file are `https`. So is
        // whatever else this client would ever be given.
        .https_only(true)
        .build()
        .context("cannot build the HTTP client")
}

/// What every outbound call is made with, whatever it is sent over. A test
/// builds the client of its local servers from this, which speak plain HTTP.
fn outbound(settings: &HttpSettings) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(settings.timeout)
        .connect_timeout(settings.connect_timeout)
        // A redirect could lead to a host that is not in the configuration.
        .redirect(reqwest::redirect::Policy::none())
        // Proxy settings would come from the environment (CFG-002).
        .no_proxy()
}

/// The client of [`http_client`], which also speaks plain HTTP: to the
/// local servers that stand in for the exchange and the providers in a test.
#[cfg(test)]
pub fn plain_http_client(settings: &HttpSettings) -> reqwest::Client {
    outbound(settings).build().unwrap()
}

/// Logs whether the exchange answers. Never fatal: an outage at start-up is
/// handled like an outage at any other time.
///
/// The providers are asked for their models when the service starts, by
/// [`catalog::run`], which logs how each answered.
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
    use std::time::Duration;

    use super::*;
    use crate::{exchange::Interval, scheduler::Timeframe};

    /// MNT-002: every external system can be replaced by a test double, and
    /// the rest of the application reaches it only through the contract.
    #[tokio::test]
    async fn external_systems_are_replaceable_by_test_doubles() {
        let (state, fakes) = testutil::state_with_fakes();

        let time = state
            .exchange
            .server_time(MarketType::Futures)
            .await
            .unwrap();
        assert_eq!(time, testutil::exchange_time());
        // The market data of a decision (DEC-002).
        let close = decisions::snapshot::tests::close();
        let market = decisions::snapshot::tests::market(Timeframe::H1, close);
        fakes.exchange.market(Some(market.clone()));
        let exchange = state.exchange.as_ref();
        let candles = exchange
            .candles(MarketType::Spot, "BTCUSDT", Interval::H1, 3, close)
            .await
            .unwrap();
        assert_eq!(candles.len(), 3);
        assert_eq!(candles[2].open_time + Interval::H1.length(), close);
        let price = exchange.price(MarketType::Spot, "BTCUSDT").await.unwrap();
        assert_eq!(price, market.price);
        assert_eq!(exchange.funding("BTCUSDT").await.unwrap(), market.funding);

        assert_eq!(state.providers.len(), 4);
        let question = provider::Question {
            model: "a-model",
            prompt: "Decide.",
            data: "{}",
            live_search: false,
            timeout: Duration::from_secs(1),
        };
        for (id, provider) in state.providers.iter() {
            assert_eq!(provider.id(), *id);
            let models = provider.list_models(&testutil::key()).await.unwrap();
            assert_eq!(models[0].id, format!("{id}-fake-1"));
            // The call of a decision (DEC-006).
            fakes.providers[id].say(r#"{"stance": "neutral"}"#);
            let reply = provider.ask(&testutil::key(), &question).await.unwrap();
            assert_eq!(reply.text, r#"{"stance": "neutral"}"#);
            assert_eq!(fakes.providers[id].questions()[0].model, "a-model");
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

    /// SEC-001, SEC-006: the client of every outbound call sends nothing
    /// that is not encrypted. An address that is not `https` is refused
    /// before anything is sent to it, whoever would give the client one.
    #[tokio::test]
    async fn the_client_sends_nothing_in_the_clear() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let reached = Arc::new(AtomicBool::new(false));
        let flag = reached.clone();
        let plain = testutil::serve(axum::Router::new().fallback(move || {
            flag.store(true, Ordering::SeqCst);
            async { "reached" }
        }))
        .await;
        assert!(plain.starts_with("http://"), "{plain}");

        let client = http_client(&testutil::settings().http).unwrap();
        for request in [
            client.get(format!("{plain}/v1/models")),
            client.post(format!("{plain}/v1/responses")).body("{}"),
        ] {
            let error = request.send().await.unwrap_err();
            assert!(error.is_builder(), "{error:?}");
        }
        assert!(!reached.load(Ordering::SeqCst));

        // The server is there: the client of the tests, which is the same
        // but for this, reaches it.
        let answer = testutil::http_client().get(&plain).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "reached");
        assert!(reached.load(Ordering::SeqCst));
    }

    /// SEC-006: the client follows no redirect, so an answer cannot lead a
    /// call to a host that is not in the configuration file. This holds for
    /// every adapter, since each is handed this client and builds none.
    #[tokio::test]
    async fn the_client_follows_no_redirect() {
        let (base_url, reached_elsewhere) = testutil::redirecting_server().await;
        let client = testutil::http_client();
        for request in [
            client.get(format!("{base_url}/v1/models")),
            client.post(format!("{base_url}/v1/responses")).body("{}"),
        ] {
            let answer = request.send().await.unwrap();
            assert_eq!(answer.status(), reqwest::StatusCode::FOUND);
        }
        assert!(!reached_elsewhere.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// SEC-006: outbound requests go to the exchange and provider addresses
    /// of the configuration file, and nowhere else.
    ///
    /// Every call is made with the one client of [`http_client`], which an
    /// adapter is handed, and to an address that starts with a setting. So
    /// outside its tests the source builds no other client, opens no
    /// connection of its own, starts no program, and holds no address.
    ///
    /// What is found is listed here on purpose, with the code that needs
    /// it. A second client, or an address in the code, is never added.
    #[test]
    fn outbound_requests_go_to_configured_addresses_only() {
        let sources = testutil::sources();
        let found = |pattern: &str| {
            let pattern = regex::Regex::new(pattern).unwrap();
            let mut found = Vec::new();
            for (file, code) in &sources {
                let file = file.rsplit_once("/src/").unwrap().1;
                // What is written about the code is not the code.
                let code = code
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"));
                for line in code {
                    for part in pattern.find_iter(line) {
                        found.push((file, part.as_str().to_owned()));
                    }
                }
            }
            found.sort();
            found
        };
        let listed = |found: Vec<(&str, String)>| -> Vec<(String, String)> {
            let listed = found.into_iter();
            listed.map(|(file, part)| (file.to_owned(), part)).collect()
        };
        let expected = |expected: &[(&str, &str)]| -> Vec<(String, String)> {
            let expected = expected.iter();
            expected
                .map(|(file, part)| ((*file).to_owned(), (*part).to_owned()))
                .collect()
        };

        // One client is built: here, from the settings. The other builder
        // is the SDK's, which is given this client to send with.
        assert_eq!(
            listed(found(r"Client(?:Builder)?::(?:builder|new)\(")),
            expected(&[
                ("main.rs", "Client::builder("),
                ("provider/claude.rs", "Client::builder("),
            ])
        );
        let claude = sources
            .iter()
            .find(|(file, _)| file.ends_with("provider/claude.rs"));
        let claude = &claude.unwrap().1;
        assert!(claude.contains(".http_client(self.http.clone())"));
        assert!(claude.contains(".base_url(self.base_url.as_str())"));
        assert!(claude.contains(".max_redirects(0)"));
        // Nothing asks without a client of its own making, or waits on one.
        assert_eq!(found(r"reqwest::(?:get|blocking)\b"), []);

        // The one socket is the one that the service listens on.
        assert_eq!(
            listed(found(
                r"\b(?:TcpListener|TcpStream|TcpSocket|UdpSocket|UnixStream|UnixListener|UnixDatagram)::\w+"
            )),
            expected(&[("main.rs", "TcpListener::bind")])
        );
        assert_eq!(found(r"\b(?:lookup_host|to_socket_addrs)\b"), []);
        // No other program is started, which could ask in its place.
        assert_eq!(found(r"\bprocess::Command\b|\bCommand::new\b"), []);

        // No address is written into the code: each starts with a setting.
        let address = r#"(?i)\b(?:https?|wss?|ftp)://[\w\[]"#;
        let written = regex::Regex::new(address).unwrap();
        assert!(written.is_match(r#".get("https://api.binance.com/api/v3/time")"#));
        assert!(written.is_match(r#"format!("http://[::1]:{port}")"#));
        assert_eq!(found(address), []);
        // What the patterns look for is found where it is.
        assert!(!found(r"\.https_only\(true\)").is_empty());
        let template = include_str!("../config.example.toml");
        assert_eq!(template.matches("\"https://").count(), 6, "{template}");
        assert!(!template.contains("http://"), "{template}");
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
