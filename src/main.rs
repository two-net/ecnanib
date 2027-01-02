//! Ecnanib: one application that serves the interface, runs the agents and
//! schedules their decision cycles (ARC-001).

use std::{
    collections::HashMap,
    future::Future,
    io,
    net::SocketAddr,
    path::Path,
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context, anyhow, bail};
use chrono::Utc;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use sea_orm::DatabaseConnection;
use tokio::{net::TcpListener, sync::Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    config::{HttpSettings, Settings},
    exchange::{Exchange, MarketType, binance::Binance},
    health::Job,
    provider::{Provider, ProviderId},
};

mod accounts;
mod agents;
mod amounts;
mod audit;
mod catalog;
mod changes;
mod config;
mod costs;
mod credentials;
mod db;
mod decisions;
mod equity;
mod exchange;
mod experience;
mod health;
mod logging;
mod market;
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

/// How long a background job that broke off is left alone before it is
/// started again. The pause doubles each time the job breaks off again
/// soon after, up to [`RESTART_PAUSE_MOST`]: a job that breaks off at every
/// start does not ask the exchange or a provider every few seconds.
const RESTART_PAUSE: Duration = Duration::from_secs(5);

/// The longest pause before a background job is started again. A job that
/// ran for longer than this before it broke off starts over with
/// [`RESTART_PAUSE`].
const RESTART_PAUSE_MOST: Duration = Duration::from_secs(60);

/// How long a stop waits for the database to take the end of the run. A
/// stop is not held up by a database that does not answer.
const END_WITHIN: Duration = Duration::from_secs(5);

/// The part of the limit for connecting that the look-up of a name gets
/// when the name has addresses from before: a fifth. The rest is for the
/// connection, which is then made to those (see [`Remembered`]).
const LOOKUP_SHARE: u32 = 5;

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
    /// The market as the pages show it, as it moves (UI-002).
    pub market: Arc<market::Hub>,
    /// Whose data changed, for the pages that are open (UI-002).
    pub changes: Arc<changes::Changes>,
    /// How many decisions the agents of the service have made.
    pub decided: Arc<decisions::Decided>,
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
    let exchange: Arc<dyn Exchange> =
        Arc::new(Binance::new(&settings.exchange.binance, http.clone()));
    let state = AppState {
        market: Arc::new(market::Hub::new(exchange.clone())),
        exchange,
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
        changes: Arc::default(),
        decided: Arc::default(),
    };

    // Before anything is served: an account whose address is no longer
    // listed does not act as an Administrator (ACC-006).
    accounts::apply_administrators(&state, Utc::now())
        .await
        .map_err(|error| anyhow!("cannot apply `administrators.emails`: {error}"))?;

    // Before anything is served: while Live mode is closed, no agent of a
    // user runs in it (LEG-006). After the roles, which say whose agents
    // those are.
    let paused = agents::apply_live_mode(&state, Utc::now())
        .await
        .map_err(|error| anyhow!("cannot apply `legal.live_mode_open`: {error}"))?;
    if paused > 0 {
        tracing::warn!(
            paused,
            "Live mode is closed: the Live agents of users are paused"
        );
    }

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

    // From here on the service serves. It records that it does, so that it
    // can tell how much of a month it was available (REL-004).
    let run = health::availability::begin(&state.db, Utc::now())
        .await
        .context("cannot record the start of the service")?;
    state.work.runs_as(run);

    let shutdown = CancellationToken::new();
    // The lock outlives everything else: it is released only when this
    // instance's work has stopped.
    let release_lock = CancellationToken::new();
    let lock_holder = tokio::spawn(lock.hold(shutdown.clone(), release_lock.clone()));

    // Everything else that runs in the background is in-process and tracked here.
    let tasks = TaskTracker::new();
    let server = tasks.spawn(serve(listener, state.clone(), shutdown.clone()));
    tasks.spawn(check_external_systems(state.clone()));
    // Each job runs until shutdown, and is started again if it breaks off
    // before (REL-004).
    let jobs = Jobs {
        tasks: &tasks,
        state: &state,
        shutdown: &shutdown,
    };
    let clocked = tasks.clone();
    jobs.keep(Some(Job::CandleClock), move |state, shutdown| {
        scheduler::run(state, shutdown, clocked.clone())
    });
    // Reconciles every agent with its venue at once (REL-001), then follows
    // the orders (EXC-007).
    jobs.keep(Some(Job::Orders), orders::run);
    jobs.keep(Some(Job::Retention), db::retention::run);
    // Scores the stances whose evaluation horizon has passed (DXP-002).
    jobs.keep(Some(Job::Scoring), experience::run);
    // Asks for the review of every trade that has closed (TXP-004).
    jobs.keep(Some(Job::Reviews), experience::lessons::run);
    // Says what became of every proposal to open a position, and measures
    // the entries whose follow-up window has passed (ENX-001, ENX-002).
    jobs.keep(Some(Job::Measuring), experience::entries::run);
    // Says what became of the proposal of every cycle, and scores the
    // actions whose evaluation horizon has passed (ACX-001, ACX-003).
    jobs.keep(Some(Job::Actions), experience::actions::run);
    jobs.keep(Some(Job::Catalog), catalog::run);
    // Follows the market for the pages that are open (UI-002).
    jobs.keep(None, market::run);
    // Writes that the service runs (REL-004).
    jobs.keep(None, move |state, shutdown| {
        health::availability::run(state, run, shutdown)
    });
    tokio::spawn(cancel_on_signal(shutdown.clone()));
    tracing::info!(%address, "listening");

    shutdown.cancelled().await;
    stop(&state, &tasks).await;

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

/// Stops the work of the service within `server.shutdown_grace_seconds`
/// (REL-003), and says whether all of it ended in that time.
///
/// - What runs in the background is waited for. A decision cycle ends as
///   hold, unless its order was on its way: that order arrives, and is
///   recorded. A request that is being answered is answered.
/// - Then the entries that still rest are cancelled ([`orders::at_stop`]),
///   so that nothing can fill while nobody is there to protect it
///   (REL-002). The cycles have ended by then, so none sends another.
/// - What still runs after the grace period is abandoned. Every order was
///   recorded before it was sent, so the next start finds what became of
///   it, and cancels an entry that still rests once its candle has closed.
///
/// Last, the end of the run is recorded (REL-004): a run without one broke
/// off.
async fn stop(state: &AppState, tasks: &TaskTracker) -> bool {
    tasks.close();
    let ending = async {
        tasks.wait().await;
        orders::at_stop(state, Utc::now()).await;
    };
    let grace = state.settings.server.shutdown_grace;
    let in_time = tokio::time::timeout(grace, ending).await.is_ok();
    if !in_time {
        // The entries that rest are then cancelled by the next start.
        tracing::warn!("work still running after the grace period; abandoning it");
    }
    if let Some(run) = state.work.run() {
        let ended = health::availability::end(&state.db, run, Utc::now());
        match tokio::time::timeout(END_WITHIN, ended).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "the stop of the service could not be recorded");
            }
            Err(_) => tracing::warn!("the stop of the service could not be recorded in time"),
        }
    }
    in_time
}

/// What a background job is started with.
struct Jobs<'a> {
    tasks: &'a TaskTracker,
    state: &'a AppState,
    shutdown: &'a CancellationToken,
}

impl Jobs<'_> {
    /// Starts the job that `start` starts, and keeps it running until
    /// shutdown ([`kept_running`]). `job` is what service health knows it
    /// as, if it does.
    fn keep<F, R>(&self, job: Option<Job>, start: F)
    where
        F: Fn(AppState, CancellationToken) -> R + Send + 'static,
        R: Future<Output = ()> + Send + 'static,
    {
        let (state, shutdown) = (self.state.clone(), self.shutdown.clone());
        let (work, stopped) = (state.work.clone(), shutdown.clone());
        let start = move || start(state.clone(), shutdown.clone());
        self.tasks.spawn(kept_running(job, work, stopped, start));
    }
}

/// Runs a background job until `shutdown`, and keeps it running (REL-004).
///
/// `start` starts the job, which runs until `shutdown` by itself. One that
/// ends before, because it panicked or returned, would leave the service
/// running without it: with no candle clock, or with nobody following the
/// orders. So that is logged as an error, service health is told that a
/// pass of `job` failed, and after [`RESTART_PAUSE`] the job is started
/// again. It then begins as it does when the service starts: the clock at
/// the next candle close, order following with a reconciliation. A job
/// that breaks off again soon after is left alone twice as long each time,
/// up to [`RESTART_PAUSE_MOST`].
async fn kept_running<F, R>(
    job: Option<Job>,
    work: Arc<health::Work>,
    shutdown: CancellationToken,
    start: F,
) where
    F: Fn() -> R,
    R: Future<Output = ()> + Send + 'static,
{
    let name = job.map_or("Availability", Job::name);
    let mut pause = RESTART_PAUSE;
    loop {
        let started = tokio::time::Instant::now();
        let ended = tokio::spawn(start()).await;
        if shutdown.is_cancelled() {
            if let Err(error) = ended {
                tracing::error!(job = name, %error, "a background job broke off as the service stopped");
            }
            return;
        }
        match ended {
            Ok(()) => {
                tracing::error!(
                    job = name,
                    "a background job ended by itself; starting it again"
                );
            }
            Err(error) => {
                tracing::error!(job = name, %error, "a background job broke off; starting it again");
            }
        }
        if let Some(job) = job {
            work.failed(job, Utc::now());
        }
        if started.elapsed() > RESTART_PAUSE_MOST {
            pause = RESTART_PAUSE;
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(pause) => {}
        }
        pause = (pause * 2).min(RESTART_PAUSE_MOST);
    }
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
    let patience = settings.connect_timeout / LOOKUP_SHARE;
    reqwest::Client::builder()
        .timeout(settings.timeout)
        .connect_timeout(settings.connect_timeout)
        // The limit for connecting covers the look-up of the name. A slow
        // look-up does not use it up for a name that was found before.
        .dns_resolver(Remembered::new(system_lookup, patience))
        // A redirect could lead to a host that is not in the configuration.
        .redirect(reqwest::redirect::Policy::none())
        // Proxy settings would come from the environment (CFG-002).
        .no_proxy()
}

/// What a look-up found: the addresses of a name, each with port 0, which
/// the client replaces with the port of the call.
type Found = io::Result<Vec<SocketAddr>>;

/// The look-up of the system: the one that the client makes when it is
/// given no resolver.
async fn system_lookup(name: String) -> Found {
    Ok(tokio::net::lookup_host((name, 0)).await?.collect())
}

/// How the one client resolves a name: with `lookup`, and with a memory of
/// what each name resolved to.
///
/// A call mostly begins with a new connection, and so with a look-up of the
/// name: a cycle asks its providers once a candle, and no connection rests
/// for that long. The limit for connecting, `http.connect_timeout_seconds`,
/// covers the look-up. So a resolver that answers late ends the call before
/// anything is sent, and the call that is made again right away ends the
/// same way, though the provider is where it was. The resolver of a
/// container host is late like that now and then, by seconds.
///
/// So a name keeps the addresses it had. A later look-up that fails, or is
/// not done within `patience`, leaves the call with those. The look-up
/// itself goes on to its end, and what it finds is for the next call. A
/// name that was never resolved has nothing to fall back on: it waits for
/// its look-up, as long as the limit for connecting lets it.
///
/// The system asks for the IPv4 and the IPv6 addresses of a name apart, and
/// gives one kind alone when the answer for the other does not come. So a
/// name also keeps its addresses of a kind until a look-up finds others of
/// that kind: what is left of a late look-up may be the kind that the host
/// has no route for.
struct Remembered<L> {
    lookup: L,
    patience: Duration,
    known: Arc<Mutex<HashMap<String, Vec<SocketAddr>>>>,
}

impl<L> Remembered<L> {
    fn new(lookup: L, patience: Duration) -> Self {
        Self {
            lookup,
            patience,
            known: Arc::default(),
        }
    }
}

impl<L, F> Resolve for Remembered<L>
where
    L: Fn(String) -> F + Send + Sync,
    F: Future<Output = Found> + Send + 'static,
{
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_owned();
        let known = self.known.clone();
        let had = known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&name)
            .cloned();
        let lookup = (self.lookup)(name.clone());
        // A task of its own: the look-up is not over when the call stops
        // waiting for it.
        let looking = tokio::spawn({
            let name = name.clone();
            async move {
                let found = lookup.await?;
                if found.is_empty() {
                    return Err(io::Error::other("the name has no address"));
                }
                let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
                let had = known.get(&name).map_or(&[][..], Vec::as_slice);
                let found = with_the_other_kind(found, had);
                known.insert(name, found.clone());
                Ok(found)
            }
        });
        let patience = self.patience;
        Box::pin(async move {
            let found = async { looking.await.map_err(io::Error::other)? };
            let Some(had) = had else {
                return Ok(Box::new(found.await?.into_iter()) as Addrs);
            };
            let in_time = tokio::time::timeout(patience, found).await;
            let addresses = match in_time.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into())) {
                Ok(found) => found,
                Err(error) => {
                    // LOG-005. The name is one of the configuration file.
                    tracing::warn!(name, %error, "a name was not resolved: its last addresses are used");
                    had
                }
            };
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// `found`, and after it the addresses among `had` of a kind, IPv4 or IPv6,
/// that `found` has none of.
fn with_the_other_kind(mut found: Vec<SocketAddr>, had: &[SocketAddr]) -> Vec<SocketAddr> {
    for ipv4 in [true, false] {
        let of_the_kind = |address: &&SocketAddr| address.is_ipv4() == ipv4;
        if !found.iter().any(|address| of_the_kind(&address)) {
            found.extend(had.iter().filter(of_the_kind));
        }
    }
    found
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
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    use sea_orm::{ActiveModelTrait, EntityTrait, Set, prelude::Decimal};

    use super::*;
    use crate::{
        db::entity::{agent, order, service_run},
        exchange::Interval,
        scheduler::Timeframe,
    };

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
            effort: None,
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

    /// MNT-002: agent logic reaches the exchange and the providers through
    /// the two contracts, and in no other way. So the test doubles of a
    /// state stand in for all of it, and a decision cycle that runs on them
    /// makes no external call.
    ///
    /// Outside the adapters and this file, the code names no adapter and
    /// asks nothing itself: it has what `AppState` holds, a `dyn Exchange`
    /// and a `dyn Provider` for each provider. The adapters are made in one
    /// place, at start-up.
    ///
    /// What is found is listed here on purpose, with the code that needs it.
    #[test]
    fn agent_logic_reaches_the_exchange_and_the_providers_through_the_contracts_only() {
        let sources = testutil::sources();
        // The adapters, with the list of the providers, and this file,
        // which makes them and the client they ask with.
        let of_an_adapter = |file: &str| {
            let folders = ["provider/", "exchange/binance/"];
            ["main.rs", "provider.rs", "exchange/binance.rs"].contains(&file)
                || folders.iter().any(|folder| file.starts_with(folder))
        };
        let found = |pattern: &str, among: &dyn Fn(&str) -> bool| {
            let pattern = regex::Regex::new(pattern).unwrap();
            let mut found = Vec::new();
            for (file, code) in &sources {
                let file = file.rsplit_once("/src/").unwrap().1;
                if !among(file) {
                    continue;
                }
                // What is written about the code is not the code.
                let code = code
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"));
                for line in code {
                    for part in pattern.find_iter(line) {
                        found.push((file.to_owned(), part.as_str().to_owned()));
                    }
                }
            }
            found.sort();
            found
        };
        let elsewhere = |file: &str| !of_an_adapter(file);
        let none: [(String, String); 0] = [];

        // Nothing asks over HTTP but an adapter. The one use of the library
        // reads an address of the configuration file, and sends nothing.
        let url = ("config.rs".to_owned(), "reqwest::Url::parse".to_owned());
        assert_eq!(found(r"\breqwest(?:::\w+)*", &elsewhere), [url]);
        // No adapter is named: not the exchange's, and not a provider's,
        // by the module that the list of the providers gives it.
        assert_eq!(found(r"\bbinance::|\bBinance::", &elsewhere), none);
        let modules = ProviderId::SLUGS.join("|");
        assert_eq!(found(&format!(r"\b(?:{modules})::"), &elsewhere), none);
        assert_eq!(found(r"\bprovider::all\b", &elsewhere), none);
        // The contracts themselves, and the doubles in them, are among what
        // was read.
        let contract = |file: &str| file == "exchange.rs";
        assert!(!found(r"\bpub trait Exchange\b", &contract).is_empty());
        assert!(!found(r"\bimpl Exchange for FakeExchange\b", &contract).is_empty());

        // The adapters are made once, here, and nowhere else.
        let here = |file: &str| file == "main.rs";
        assert_eq!(found(r"\bBinance::new\(", &here).len(), 1);
        assert_eq!(found(r"\bprovider::all\(", &here).len(), 1);
        let anywhere = |_: &str| true;
        assert_eq!(found(r"\bBinance::new\(", &anywhere).len(), 1);
        assert_eq!(found(r"\bprovider::all\(", &anywhere).len(), 1);
        // What the patterns look for is found where it is.
        let adapter = |file: &str| of_an_adapter(file) && file != "main.rs";
        assert!(!found(r"\breqwest(?:::\w+)*", &adapter).is_empty());
        assert!(!found(&format!(r"\b(?:{modules})::"), &adapter).is_empty());
    }

    /// REL-004: a background job that breaks off, because it panicked or
    /// returned, is started again after a pause, and service health is
    /// told. A stop of the service ends it.
    #[tokio::test(start_paused = true)]
    async fn a_background_job_that_breaks_off_is_started_again() {
        let state = testutil::state();
        let shutdown = CancellationToken::new();
        let starts = Arc::new(AtomicUsize::new(0));
        // The first start panics, the second returns though nobody stopped
        // it, and the third runs until the service stops.
        let (counted, stopped) = (starts.clone(), shutdown.clone());
        let start = move || {
            let nth = counted.fetch_add(1, Ordering::SeqCst);
            let stopped = stopped.clone();
            async move {
                match nth {
                    0 => panic!("the job breaks off"),
                    1 => {}
                    _ => stopped.cancelled().await,
                }
            }
        };
        let work = state.work.clone();
        let job = Some(Job::Orders);
        let kept = tokio::spawn(kept_running(job, work, shutdown.clone(), start));
        let second = Duration::from_secs(1);

        tokio::time::sleep(second).await;
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        let told = state.work.of(Job::Orders);
        assert!(matches!(told.last, Some((_, true))), "{told:?}");
        assert!(told.failed_at.is_some());
        // No other job is told of.
        assert_eq!(state.work.of(Job::CandleClock).last, None);
        // It is left alone for the pause, then started again.
        tokio::time::sleep(RESTART_PAUSE - second * 2).await;
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        tokio::time::sleep(second * 2).await;
        assert_eq!(starts.load(Ordering::SeqCst), 2);
        // It broke off again at once: it is left alone twice as long.
        tokio::time::sleep(RESTART_PAUSE * 2 - second * 2).await;
        assert_eq!(starts.load(Ordering::SeqCst), 2);
        tokio::time::sleep(second * 2).await;
        assert_eq!(starts.load(Ordering::SeqCst), 3);
        // A job that runs is left to run.
        tokio::time::sleep(RESTART_PAUSE * 100).await;
        assert_eq!(starts.load(Ordering::SeqCst), 3);
        assert!(!kept.is_finished());

        shutdown.cancel();
        kept.await.unwrap();
        assert_eq!(starts.load(Ordering::SeqCst), 3);

        // A job that breaks off at every start is left alone longer each
        // time, and a minute at most: it starts after 0, 5, 15, 35, 75, 135
        // and 195 seconds.
        let shutdown = CancellationToken::new();
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = starts.clone();
        let start = move || {
            counted.fetch_add(1, Ordering::SeqCst);
            async {}
        };
        let work = state.work.clone();
        // One that service health does not know by name.
        let kept = tokio::spawn(kept_running(None, work, shutdown.clone(), start));
        tokio::time::sleep(second).await;
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        tokio::time::sleep(second * 133).await;
        assert_eq!(starts.load(Ordering::SeqCst), 5);
        tokio::time::sleep(second * 66).await;
        assert_eq!(starts.load(Ordering::SeqCst), 7);
        // A stop during the pause: the job is not started again.
        shutdown.cancel();
        kept.await.unwrap();
        assert_eq!(starts.load(Ordering::SeqCst), 7);

        // One that ends because the service stops is not started again
        // either, and is no failure.
        let shutdown = CancellationToken::new();
        let starts = Arc::new(AtomicUsize::new(0));
        let (counted, stopped) = (starts.clone(), shutdown.clone());
        let start = move || {
            counted.fetch_add(1, Ordering::SeqCst);
            stopped.clone().cancelled_owned()
        };
        let work = Arc::new(health::Work::new(Utc::now()));
        let job = Some(Job::Catalog);
        let kept = tokio::spawn(kept_running(job, work.clone(), shutdown.clone(), start));
        tokio::time::sleep(second).await;
        shutdown.cancel();
        kept.await.unwrap();
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(work.of(Job::Catalog).last, None);
    }

    /// A limit entry of `agent` that rests, as its cycle recorded it.
    async fn resting_entry(state: &AppState, agent: &agent::Model, name: &str) -> order::Model {
        let at = Utc::now();
        order::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            decision_id: Set(None),
            trade_id: Set(None),
            mode: Set(agent.mode),
            market_type: Set(agent.market_type),
            pair: Set(agent.pair.clone()),
            client_order_id: Set(name.to_owned()),
            exchange_order_id: Set(None),
            side: Set(order::Side::Buy),
            kind: Set(order::Kind::Limit),
            reduce_only: Set(false),
            quantity: Set(Decimal::new(2, 2)),
            price: Set(Some(Decimal::from(49_900))),
            stop_price: Set(None),
            state: Set(order::State::New),
            filled_quantity: Set(Decimal::ZERO),
            average_price: Set(None),
            external: Set(false),
            cancel_requested_at: Set(None),
            followed_until: Set(Some(at)),
            stop_loss: Set(Some(Decimal::from(49_000))),
            take_profit: Set(Some(Decimal::from(52_000))),
            created_at: Set(at),
            updated_at: Set(at),
            ..Default::default()
        }
        .insert(&state.db)
        .await
        .unwrap()
    }

    async fn state_of(state: &AppState, entry: &order::Model) -> order::State {
        let found = order::Entity::find_by_id(entry.id).one(&state.db).await;
        found.unwrap().unwrap().state
    }

    // The test below needs the database of `config.toml`:
    // `cargo test -- --ignored`

    /// REL-003, REL-002, REL-004: a stop waits for the work that is under
    /// way, then cancels the entries that rest, and records the end of the
    /// run. Work that does not end within the grace period is abandoned.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_stop_ends_the_work_then_cancels_the_entries_that_rest() {
        let _turn = db::testing::TURN.lock().await;
        let (state, _fakes) = agents::tests::service().await;
        let ready = agents::tests::ready(&state).await;
        assert_eq!(ready.agent.mode, agent::Mode::Paper);
        let run_of = async |id: i64| {
            let found = service_run::Entity::find_by_id(id).one(&state.db).await;
            found.unwrap().unwrap()
        };

        let started = Utc::now();
        let run = health::availability::begin(&state.db, started)
            .await
            .unwrap();
        state.work.runs_as(run);
        assert_eq!(run_of(run).await.stopped_at, None);
        let entry = resting_entry(&state, &ready.agent, "ecn-test-1").await;
        // Work that is under way when the stop begins, and ends a moment
        // later: the entry rests while it runs.
        let tasks = TaskTracker::new();
        let (working, resting) = (state.clone(), entry.clone());
        let under_way = tasks.spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            state_of(&working, &resting).await
        });
        assert!(stop(&state, &tasks).await);
        assert_eq!(under_way.await.unwrap(), order::State::New);
        assert_eq!(state_of(&state, &entry).await, order::State::Canceled);
        let ended = run_of(run).await;
        assert!(
            ended.stopped_at.is_some_and(|at| at >= started),
            "{ended:?}"
        );
        assert_eq!(ended.stopped_at, Some(ended.seen_at));

        // The service starts again, with a grace period of one second, and
        // is stopped while some of its work does not end.
        let text =
            agents::tests::config_with("shutdown_grace_seconds = 30", "shutdown_grace_seconds = 1");
        let state = AppState {
            settings: Arc::new(Settings::parse(&text).unwrap()),
            work: Arc::new(health::Work::new(Utc::now())),
            ..state
        };
        let second = health::availability::begin(&state.db, Utc::now()).await;
        let second = second.unwrap();
        state.work.runs_as(second);
        let entry = resting_entry(&state, &ready.agent, "ecn-test-2").await;
        let tasks = TaskTracker::new();
        let endless = tasks.spawn(std::future::pending::<()>());
        let began = std::time::Instant::now();
        assert!(!stop(&state, &tasks).await);
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
        endless.abort();
        // The entry rests on: the cycles had not ended, so one of them
        // might still have sent another.
        assert_eq!(state_of(&state, &entry).await, order::State::New);
        // The service stopped all the same, and says so.
        let run_of = async |id: i64| {
            let found = service_run::Entity::find_by_id(id).one(&state.db).await;
            found.unwrap().unwrap()
        };
        assert!(run_of(second).await.stopped_at.is_some());
        let before = health::availability::before(&state.db, second).await;
        assert!(before.unwrap().is_some_and(|before| before.stopped));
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

    /// The look-ups of a test, in order: each is done after a while, and
    /// finds what the test says.
    #[derive(Clone, Default)]
    struct LookUps {
        next: Arc<Mutex<std::collections::VecDeque<(Duration, Found)>>>,
        made: Arc<AtomicUsize>,
    }

    impl LookUps {
        fn then(&self, after: Duration, found: Found) {
            self.next.lock().unwrap().push_back((after, found));
        }

        fn made(&self) -> usize {
            self.made.load(Ordering::SeqCst)
        }

        /// What a [`Remembered`] looks a name up with.
        fn lookup(
            &self,
        ) -> impl Fn(String) -> std::pin::Pin<Box<dyn Future<Output = Found> + Send>> + use<>
        {
            let script = self.clone();
            move |_| {
                script.made.fetch_add(1, Ordering::SeqCst);
                let next = script.next.lock().unwrap().pop_front();
                let (after, found) = next.expect("a look-up that the test did not expect");
                Box::pin(async move {
                    tokio::time::sleep(after).await;
                    found
                })
            }
        }
    }

    /// The look-up of the system finds the addresses of a name, and names
    /// no port.
    #[tokio::test]
    async fn the_system_looks_a_name_up() {
        let found = system_lookup("localhost".to_owned()).await.unwrap();
        assert!(!found.is_empty());
        let local = |address: &SocketAddr| address.ip().is_loopback() && address.port() == 0;
        assert!(found.iter().all(local), "{found:?}");
    }

    /// A name keeps the addresses it had while its look-up is late or
    /// fails, and gets new ones from every look-up that is done, also from
    /// one that nobody waited for. A name that was never resolved waits.
    #[tokio::test(start_paused = true)]
    async fn a_name_keeps_its_addresses_while_its_lookup_is_late() {
        let patience = Duration::from_secs(1);
        let at = |address: &str| -> SocketAddr { address.parse().unwrap() };
        let (first, moved) = (at("192.0.2.1:0"), at("192.0.2.2:0"));
        let failed = || Err(io::Error::other("the resolver did not answer"));
        let script = LookUps::default();
        let names = Remembered::new(script.lookup(), patience);
        let resolve = |name: &str| {
            let resolving = names.resolve(name.parse().unwrap());
            async move {
                let asked = tokio::time::Instant::now();
                let found = resolving.await.map(Iterator::collect::<Vec<_>>);
                (found.map_err(|error| error.to_string()), asked.elapsed())
            }
        };

        // Never resolved: there is nothing but the look-up, however late.
        script.then(patience * 3, Ok(vec![first]));
        let (found, took) = resolve("provider.test").await;
        assert_eq!(found.unwrap(), [first]);
        assert!(took >= patience * 3, "{took:?}");

        // Done in time: what it finds.
        script.then(patience / 2, Ok(vec![moved]));
        let (found, took) = resolve("provider.test").await;
        assert_eq!(found.unwrap(), [moved]);
        assert!(took < patience, "{took:?}");

        // Late: the addresses that the name had, and no later than that.
        script.then(patience * 9, Ok(vec![first]));
        let (found, took) = resolve("provider.test").await;
        assert_eq!(found.unwrap(), [moved]);
        assert!(took >= patience && took < patience * 2, "{took:?}");

        // The late look-up went on. What it found is the name's once it is
        // done, and a look-up that fails leaves the name with it, at once.
        tokio::time::sleep(patience * 9).await;
        script.then(Duration::ZERO, failed());
        let (found, took) = resolve("provider.test").await;
        assert_eq!(found.unwrap(), [first]);
        assert!(took < patience, "{took:?}");
        // So does one that finds no address.
        script.then(Duration::ZERO, Ok(Vec::new()));
        assert_eq!(resolve("provider.test").await.0.unwrap(), [first]);

        // The addresses are those of the one name. Another has none yet.
        script.then(Duration::ZERO, failed());
        let (found, _) = resolve("exchange.test").await;
        assert_eq!(found.unwrap_err(), "the resolver did not answer");
        script.then(Duration::ZERO, Ok(Vec::new()));
        let (found, _) = resolve("exchange.test").await;
        assert_eq!(found.unwrap_err(), "the name has no address");
        assert_eq!(script.made(), 7);

        // A look-up that finds one kind of address only, as a late one
        // does, leaves the name the other kind that it had: here the kind
        // that a host without IPv6 reaches.
        let (newer, other) = (at("[2001:db8::1]:0"), at("[2001:db8::2]:0"));
        script.then(patience * 9, Ok(vec![newer]));
        assert_eq!(resolve("provider.test").await.0.unwrap(), [first]);
        tokio::time::sleep(patience * 9).await;
        script.then(patience * 9, failed());
        let (found, _) = resolve("provider.test").await;
        assert_eq!(found.unwrap(), [newer, first]);
        // Each kind is the name's until others of the kind are found.
        script.then(Duration::ZERO, Ok(vec![moved]));
        assert_eq!(resolve("provider.test").await.0.unwrap(), [moved, newer]);
        script.then(Duration::ZERO, Ok(vec![other, first]));
        assert_eq!(resolve("provider.test").await.0.unwrap(), [other, first]);
        script.then(Duration::ZERO, failed());
        assert_eq!(resolve("provider.test").await.0.unwrap(), [other, first]);
    }

    /// DEC-011: a call is not lost to a resolver that answers late. The
    /// client connects to the addresses that the name had, within its limit
    /// for connecting. A client that has none for the name gives up at
    /// that limit, before anything is sent: what a decision records as a
    /// call that timed out.
    #[tokio::test]
    async fn a_call_connects_while_the_resolver_does_not_answer() {
        let reached = Arc::new(AtomicUsize::new(0));
        let count = reached.clone();
        let base_url = testutil::serve(axum::Router::new().fallback(move || {
            count.fetch_add(1, Ordering::SeqCst);
            async { "reached" }
        }))
        .await;
        // The server by a name, which only the look-ups of the test know.
        let (_, port) = base_url.rsplit_once(':').unwrap();
        let address = format!("http://provider.test:{port}/v1/models");
        let local: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let limits = HttpSettings {
            timeout: Duration::from_secs(5),
            connect_timeout: Duration::from_millis(500),
        };
        let patience = limits.connect_timeout / LOOKUP_SHARE;
        let never = Duration::from_secs(3600);
        let client = |script: &LookUps| {
            outbound(&limits)
                .dns_resolver(Remembered::new(script.lookup(), patience))
                // Every call connects anew, as the call of the next candle
                // does.
                .pool_max_idle_per_host(0)
                .build()
                .unwrap()
        };

        let script = LookUps::default();
        let known = client(&script);
        script.then(Duration::ZERO, Ok(vec![local]));
        let answer = known.get(&address).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "reached");
        script.then(never, Ok(vec![local]));
        let asked = std::time::Instant::now();
        let answer = known.get(&address).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "reached");
        // It waited for the look-up, as long as a name with addresses does.
        assert!(asked.elapsed() >= patience);
        assert_eq!((script.made(), reached.load(Ordering::SeqCst)), (2, 2));

        // A late look-up that found an IPv6 address alone, where nothing
        // listens, does not leave the name without the one that answers.
        let nowhere: SocketAddr = "[::1]:0".parse().unwrap();
        script.then(patience * 2, Ok(vec![nowhere]));
        let answer = known.get(&address).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "reached");
        tokio::time::sleep(patience * 2).await;
        script.then(never, Ok(vec![local]));
        let answer = known.get(&address).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "reached");
        assert_eq!((script.made(), reached.load(Ordering::SeqCst)), (4, 4));

        let script = LookUps::default();
        let unknown = client(&script);
        script.then(never, Ok(vec![local]));
        let asked = std::time::Instant::now();
        let error = unknown.get(&address).send().await.unwrap_err();
        assert!(error.is_connect() && error.is_timeout(), "{error:?}");
        assert!(asked.elapsed() >= limits.connect_timeout);
        assert_eq!(reached.load(Ordering::SeqCst), 4);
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
        // is the SDK's, which is given this client to send with, each
        // request with the limit of its own call.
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
        assert!(claude.contains(".http_client(Limited(self.http.clone()))"));
        assert!(claude.contains("self.0.execute(request)"));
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
        // One name is looked up in one place: for the one client, the way
        // the client would do it itself.
        assert_eq!(
            listed(found(r"\b(?:lookup_host|to_socket_addrs)\b")),
            expected(&[("main.rs", "lookup_host")])
        );
        let (main, _) = include_str!("main.rs").split_once("\nmod tests {").unwrap();
        assert!(main.contains(".dns_resolver(Remembered::new(system_lookup, patience))"));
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

    /// LEG-006: at every start, the service holds the agents to whether
    /// Live mode is open before it serves anything and before a job runs:
    /// after the roles are applied, which say whose agents are an
    /// Administrator's, and before the candle clock could start a cycle of
    /// an agent that is not to run. So an operator who closes Live mode
    /// and starts the service again has ended the Live trading of users.
    #[test]
    fn live_mode_is_applied_before_anything_is_served() {
        let (code, _) = include_str!("main.rs").split_once("\nmod tests {").unwrap();
        let steps = [
            "accounts::apply_administrators(&state, Utc::now())",
            "agents::apply_live_mode(&state, Utc::now())",
            "TcpListener::bind(address)",
            "tasks.spawn(serve(",
            "jobs.keep(",
        ];
        let places = steps.map(|step| code.find(step).unwrap_or_else(|| panic!("no {step}")));
        assert!(places.is_sorted(), "{places:?}");
        // What it paused is in the log, for the operator who closed it.
        assert!(code.contains("\"Live mode is closed: the Live agents of users are paused\""));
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
