//! Application settings, read from the one configuration file (CFG-001).
//!
//! The file is read once and validated before anything else starts (CFG-005).
//! Every setting is required: there is no default outside the file. Settings
//! do not change while the service runs, so a changed setting takes effect at
//! the next start (CFG-006).
//!
//! No setting comes from an environment variable, and no variable names an
//! environment (CFG-002).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    fs::File,
    hash::Hash,
    io::Read,
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, anyhow, bail};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use sea_orm::{prelude::Decimal, sqlx::postgres::PgSslMode};
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, MapAccess, Visitor},
};
use zeroize::Zeroize;

use crate::{
    exchange::{Interval, MarketType},
    provider::{Effort, ProviderId, Role},
    scheduler::Timeframe,
};

/// A value that must never appear in a log or an error message (LOG-004).
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The secret itself. Pass it straight to the call that needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// A secret leaves nothing in memory once it is no longer held (KEY-005).
impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// The key that encrypts stored credentials (KEY-002): 32 random bytes,
/// written in the file as base64.
pub struct MasterKey([u8; MasterKey::LENGTH]);

impl MasterKey {
    pub const LENGTH: usize = 32;

    const EXPECTED: &str =
        "expected 32 random bytes in base64, for example from `openssl rand -base64 32`";

    /// The key itself. Pass it straight to the cipher.
    pub fn expose(&self) -> &[u8; Self::LENGTH] {
        &self.0
    }

    /// The key that the file writes as `text`.
    fn decode(text: &str) -> Option<Self> {
        let bytes = BASE64_STANDARD.decode(text.trim()).ok()?;
        <[u8; Self::LENGTH]>::try_from(bytes).ok().map(Self)
    }

    /// A key that a test chooses.
    #[cfg(test)]
    pub fn from_bytes(bytes: [u8; Self::LENGTH]) -> Self {
        Self(bytes)
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey(***)")
    }
}

impl<'de> Deserialize<'de> for MasterKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::decode(&text).ok_or_else(|| D::Error::custom(Self::EXPECTED))
    }
}

/// A master key that is empty in the file unless it is in use.
fn optional_master_key<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<MasterKey>, D::Error> {
    let text = String::deserialize(deserializer)?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    match MasterKey::decode(&text) {
        Some(key) => Ok(Some(key)),
        None => Err(D::Error::custom(format_args!(
            "{}, or nothing",
            MasterKey::EXPECTED
        ))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub server: ServerSettings,
    pub database: DatabaseSettings,
    pub security: SecuritySettings,
    pub administrators: AdministratorSettings,
    pub accounts: AccountSettings,
    pub logging: LoggingSettings,
    pub http: HttpSettings,
    pub exchange: ExchangeSettings,
    pub paper: PaperSettings,
    pub providers: ProvidersSettings,
    pub catalog: CatalogSettings,
    pub decision: DecisionSettings,
    pub initial_roles: InitialRoles,
    pub team: TeamSettings,
    pub experience: ExperienceSettings,
    pub risk: RiskSettings,
    pub limits: LimitSettings,
    pub retention: RetentionSettings,
    pub legal: LegalSettings,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSettings {
    pub listen: SocketAddr,
    /// The addresses the service's outbound requests come from. Users restrict
    /// their Binance keys to them (KEY-008).
    pub outbound_ips: Vec<IpAddr>,
    /// How long shutdown waits for background work that is still running.
    #[serde(rename = "shutdown_grace_seconds", deserialize_with = "seconds")]
    pub shutdown_grace: Duration,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseSettings {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: Secret,
    #[serde(deserialize_with = "ssl_mode")]
    pub ssl_mode: PgSslMode,
    /// How long start-up waits for the database to accept a connection.
    #[serde(rename = "connect_timeout_seconds", deserialize_with = "seconds")]
    pub connect_timeout: Duration,
    /// How many connections the service keeps to the database at most,
    /// beside the one that holds the instance lock (PRF-004).
    pub max_connections: NonZeroU32,
}

impl DatabaseSettings {
    /// The fewest connections that the service runs with: a candle close
    /// takes half for what it does before the cycles decide, and a page
    /// needs one meanwhile.
    pub const FEWEST_CONNECTIONS: u32 = 4;

    /// How many agents a candle close attends to at a time before their
    /// cycles decide: its checks, and starting the cycles (PRF-001). Half
    /// of the connections, so that a page finds one meanwhile (PRF-004).
    pub fn at_a_close(&self) -> usize {
        usize::try_from(self.max_connections.get() / 2)
            .unwrap_or(1)
            .max(1)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecuritySettings {
    pub master_key: MasterKey,
    /// The key that `master_key` replaces, while the stored credentials are
    /// still encrypted with it (KEY-010). Empty in the file otherwise.
    #[serde(deserialize_with = "optional_master_key")]
    pub previous_master_key: Option<MasterKey>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdministratorSettings {
    /// The accounts that may hold the Administrator role, by email address,
    /// in lower case (ACC-006).
    #[serde(deserialize_with = "lower_case")]
    pub emails: Vec<String>,
    /// What such an account presents to take the role. No email is sent, so
    /// an address alone proves nothing about who registered it.
    pub sign_up_code: Secret,
}

impl AdministratorSettings {
    /// The fewest characters of the sign-up code.
    const SHORTEST_SIGN_UP_CODE: usize = 20;

    /// Whether the account of this address, in lower case, may hold the
    /// Administrator role.
    pub fn lists(&self, email: &str) -> bool {
        self.emails.iter().any(|listed| listed == email)
    }
}

/// Accounts and sign-in (ACC-002, SEC-004).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSettings {
    /// How long a sign-in lasts.
    pub session_days: NonZeroU32,
    /// How many failed attempts in a row lock an account.
    pub lockout_failures: NonZeroU32,
    /// How long a locked account stays locked.
    pub lockout_minutes: NonZeroU32,
    pub rate_limits: RateLimitSettings,
}

/// How many forms of each kind the service takes from one client address
/// within a window, whatever they hold (SEC-004). The lockout counts the
/// failures of one account: this counts the attempts of one client, on any
/// account and on none.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimitSettings {
    /// How long a window lasts.
    pub window_minutes: NonZeroU32,
    pub sign_in: NonZeroU32,
    pub sign_up: NonZeroU32,
    /// Not `reset_password`: a setting whose name ends in `password` is
    /// taken for one where the settings are logged, and masked (LOG-004).
    pub password_reset: NonZeroU32,
}

/// What is logged and where (LOG-002).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoggingSettings {
    /// The lowest level of the service's own entries. Libraries are logged
    /// from info, or from this level if it is higher.
    pub level: LogLevel,
    /// Another level for one part, by module path: of the service or of a
    /// library.
    pub overrides: BTreeMap<String, LogLevel>,
    pub console: ConsoleSettings,
    pub file: FileSettings,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsoleSettings {
    pub enabled: bool,
    pub format: LogFormat,
}

/// Rolling files: one for each day or hour, in UTC.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSettings {
    pub enabled: bool,
    pub format: LogFormat,
    pub directory: PathBuf,
    pub rotation: Rotation,
    /// How many files are kept. Older files are deleted.
    pub keep_files: NonZeroU32,
}

/// A level, written in the file as error, warn, info, debug or trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogLevel(pub tracing::Level);

impl<'de> Deserialize<'de> for LogLevel {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map(Self)
            .map_err(|_| D::Error::custom("expected error, warn, info, debug or trace"))
    }
}

/// How an output writes an entry: a line of text, or a JSON object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Text,
    Json,
}

/// How often the file output starts a new file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rotation {
    Daily,
    Hourly,
}

/// Outbound calls to the exchange and the providers.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSettings {
    /// Limit for one call. A call to a provider within a decision cycle has
    /// its own: `decision.call_timeout_seconds` (DEC-010).
    #[serde(rename = "timeout_seconds", deserialize_with = "seconds")]
    pub timeout: Duration,
    #[serde(rename = "connect_timeout_seconds", deserialize_with = "seconds")]
    pub connect_timeout: Duration,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExchangeSettings {
    pub binance: BinanceSettings,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinanceSettings {
    #[serde(deserialize_with = "base_url")]
    pub spot_url: String,
    #[serde(deserialize_with = "base_url")]
    pub futures_url: String,
    /// Where the market data that the pages show is streamed from (UI-002).
    #[serde(deserialize_with = "stream_url")]
    pub spot_stream_url: String,
    /// The Futures order book.
    #[serde(deserialize_with = "stream_url")]
    pub futures_public_stream_url: String,
    /// Everything else of the Futures market.
    #[serde(deserialize_with = "stream_url")]
    pub futures_market_stream_url: String,
    /// How often the state of the open Live orders is read from the exchange
    /// (EXC-007).
    #[serde(rename = "follow_interval_seconds", deserialize_with = "seconds")]
    pub follow_interval: Duration,
    /// How often the records are reconciled with the exchange in full. They
    /// are also reconciled at every start (EXC-007).
    #[serde(rename = "reconcile_interval_seconds", deserialize_with = "seconds")]
    pub reconcile_interval: Duration,
    pub fees: FeeSettings,
}

/// What the exchange charges for an order, by market (DEC-002). An agent is
/// told these before it decides, and a Paper order is charged them
/// (EXC-011). What a Live order really cost is read from the exchange with
/// its fills (EXC-010).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeeSettings {
    pub spot: FeeRates,
    pub futures: FeeRates,
}

impl FeeSettings {
    pub fn get(&self, market: MarketType) -> FeeRates {
        match market {
            MarketType::Spot => self.spot,
            MarketType::Futures => self.futures,
        }
    }
}

/// Percentages of an order's value, written as percentages: 0.1 is 0.1%.
/// Exact, as the file writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeeRates {
    /// For an order that rests in the book.
    pub maker: Decimal,
    /// For an order that is filled at once.
    pub taker: Decimal,
}

/// What a simulated order assumes beside the fees (EXC-011).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperSettings {
    /// How much worse than its price a market order, and a stop that
    /// triggers, is filled, as a percentage of that price: 0.05 is 0.05%.
    pub slippage_percent: Decimal,
    /// Whether a simulated Futures position pays and receives funding, at
    /// the rates that the exchange publishes.
    pub funding: bool,
}

/// The settings of each provider: `[providers.<name>]`, a section for every
/// provider of the service and for nothing else. Which providers there are
/// is not said here: [`ProviderId`] says it (MNT-003).
#[derive(Debug)]
pub struct ProvidersSettings {
    /// In the order of [`ProviderId::ALL`].
    sections: Vec<(ProviderId, ProviderSettings)>,
}

impl ProvidersSettings {
    pub fn get(&self, id: ProviderId) -> &ProviderSettings {
        let section = self.sections.iter().find(|(provider, _)| *provider == id);
        // A file that lacks the section of a provider is not read at all.
        &section.expect("every provider has its section").1
    }
}

impl<'de> Deserialize<'de> for ProvidersSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Sections;

        impl<'de> Visitor<'de> for Sections {
            type Value = ProvidersSettings;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a section for each provider")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut read = HashMap::new();
                while let Some(name) = map.next_key::<String>()? {
                    let Some(provider) = ProviderId::named(&name) else {
                        return Err(A::Error::unknown_field(&name, &ProviderId::SLUGS));
                    };
                    read.insert(provider, map.next_value::<ProviderSettings>()?);
                }
                let mut sections = Vec::with_capacity(ProviderId::ALL.len());
                for provider in ProviderId::ALL {
                    let Some(section) = read.remove(&provider) else {
                        return Err(A::Error::missing_field(provider.slug()));
                    };
                    sections.push((provider, section));
                }
                Ok(ProvidersSettings { sections })
            }
        }

        deserializer.deserialize_map(Sections)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettings {
    #[serde(deserialize_with = "base_url")]
    pub base_url: String,
    /// The model of the provider that a new agent is proposed (TEAM-004), by
    /// the identifier its provider gives it. Empty in the file for none.
    #[serde(deserialize_with = "trimmed")]
    pub default_model: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogSettings {
    /// How often the catalog is synchronized with the providers (CAT-002).
    pub sync_interval_hours: NonZeroU32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionSettings {
    /// Limit for one call to a provider within a cycle (DEC-010).
    #[serde(rename = "call_timeout_seconds", deserialize_with = "seconds")]
    pub call_timeout: Duration,
    /// How many times a call that failed is made again before the cycle
    /// gives up (DEC-011). An invalid answer is asked for once more whatever
    /// this says (DEC-004).
    pub call_retries: u8,
    /// How many calls a minute are started with one user's key for one
    /// provider, evenly spaced (PRF-003).
    pub key_calls_per_minute: NonZeroU32,
    pub deadline_seconds: Deadlines,
    pub effort: Efforts,
}

impl DecisionSettings {
    /// The most calls a minute that one key is set to: one every
    /// millisecond would be no spacing at all.
    pub const MOST_CALLS_PER_MINUTE: u32 = 6_000;

    /// How long lies between the starts of two calls with one key
    /// (PRF-003).
    pub fn call_spacing(&self) -> Duration {
        Duration::from_secs(60) / self.key_calls_per_minute.get()
    }
}

/// The deadline of one decision cycle, by the agent's timeframe (DEC-010).
/// The keys are the timeframes as the interface shows them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deadlines {
    #[serde(rename = "15m", deserialize_with = "seconds")]
    m15: Duration,
    #[serde(rename = "1H", deserialize_with = "seconds")]
    h1: Duration,
    #[serde(rename = "4H", deserialize_with = "seconds")]
    h4: Duration,
    #[serde(rename = "1D", deserialize_with = "seconds")]
    d1: Duration,
}

impl Deadlines {
    pub fn get(&self, timeframe: Timeframe) -> Duration {
        match timeframe {
            Timeframe::M15 => self.m15,
            Timeframe::H1 => self.h1,
            Timeframe::H4 => self.h4,
            Timeframe::D1 => self.d1,
        }
    }
}

/// How much effort a model is told to put into an answer, by the agent's
/// timeframe, so that the four roles answer within the deadline of their
/// cycle (PRF-002). `None`: a model is told nothing, and works as its
/// provider has it work then. The keys are the timeframes as the interface
/// shows them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Efforts {
    #[serde(rename = "15m", deserialize_with = "effort")]
    m15: Option<Effort>,
    #[serde(rename = "1H", deserialize_with = "effort")]
    h1: Option<Effort>,
    #[serde(rename = "4H", deserialize_with = "effort")]
    h4: Option<Effort>,
    #[serde(rename = "1D", deserialize_with = "effort")]
    d1: Option<Effort>,
}

impl Efforts {
    pub fn get(&self, timeframe: Timeframe) -> Option<Effort> {
        match timeframe {
            Timeframe::M15 => self.m15,
            Timeframe::H1 => self.h1,
            Timeframe::H4 => self.h4,
            Timeframe::D1 => self.d1,
        }
    }
}

/// The provider that holds each role until experience data exists (TEAM-004).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialRoles {
    pub market_analyst: ProviderId,
    pub sentiment_news_analyst: ProviderId,
    pub strategist: ProviderId,
    pub risk_reviewer: ProviderId,
}

impl InitialRoles {
    pub fn get(&self, role: Role) -> ProviderId {
        match role {
            Role::MarketAnalyst => self.market_analyst,
            Role::SentimentNewsAnalyst => self.sentiment_news_analyst,
            Role::Strategist => self.strategist,
            Role::RiskReviewer => self.risk_reviewer,
        }
    }
}

/// The team of an agent (TEAM-006).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamSettings {
    /// How many scored decisions a model needs in a role before it has a
    /// strength score there.
    pub min_scored_decisions: NonZeroU32,
}

/// Provider experience. Decision experience (DXP-002, DXP-006, DXP-007): how
/// a stance is scored against the price move that followed, and how the
/// record is told. Trading experience (TXP-002, TXP-005): what a prompt tells
/// of the latest trades, and which results are set against AI cost. Entry
/// experience (ENX-002, ENX-004, ENX-007): what the price after an entry is
/// measured from, for how long, and when a stop-out counts as early.
/// Take-profit experience (TPX-005): how near a take-profit that was not
/// reached the price must have come for it to count as a near miss. Action
/// experience (ACX-003, ACX-009): how far the price must go after a decision
/// for the move to be decisive, and when a close by a decision counts as
/// early.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExperienceSettings {
    /// The evaluation horizon: how many candles of the agent's timeframe
    /// after a decision its stances are scored (DXP-002).
    pub horizon_candles: NonZeroU32,
    /// How far the price must have moved over the horizon to count as a
    /// move, as a share of the average true range before the decision.
    pub min_move_atr: Decimal,
    /// The sample below which a rate is marked as not yet reliable
    /// (DXP-006).
    pub min_sample: NonZeroU32,
    /// How many of its latest scored stances the summary covers that a model
    /// is told of its own record (DXP-007).
    pub summary_decisions: NonZeroU32,
    /// How many of the latest closed trades of an agent, each with its
    /// result and its lesson, the prompts of its Strategist and its Risk
    /// Reviewer tell (TXP-005).
    pub prompt_trades: NonZeroU32,
    /// The quote assets that count as US dollars, one for one, such as
    /// `USDT`. Only a result in one of them is set against AI cost, which is
    /// in US dollars (TXP-002).
    pub usd_quote_assets: Vec<String>,
    /// The follow-up window: for how many candles of the agent's timeframe
    /// the price is measured after a position has closed, and after a
    /// proposal to open one that opened none (ENX-004).
    pub follow_up_candles: NonZeroU32,
    /// Within how many candles of the agent's timeframe after its entry a
    /// position that its stop-loss closed counts as stopped out early
    /// (ENX-007).
    pub early_stop_candles: NonZeroU32,
    /// How much of the distance from its entry to its take-profit the price
    /// must have covered for a position that closed without reaching it to
    /// count as a near miss, in percent: 80 is 80% (TPX-005).
    pub near_miss_percent: Decimal,
    /// How far the price must go from the price at a decision for the move
    /// to be decisive, as a multiple of the volatility measure in the
    /// snapshot of the decision: 1 is once that measure (ACX-003).
    pub decisive_move_atr: Decimal,
    /// Within how many candles of the agent's timeframe after its entry a
    /// position that a decision of the agent closed counts as closed early
    /// (ACX-009).
    pub early_close_candles: NonZeroU32,
    pub measure_interval: MeasureIntervals,
}

impl ExperienceSettings {
    /// The longest evaluation horizon, in candles. One request to the
    /// exchange returns the candles of a horizon and those before it.
    pub const LONGEST_HORIZON: u32 = 100;

    /// The most trades that a prompt tells. A prompt is read at every cycle.
    pub const MOST_PROMPT_TRADES: u32 = 20;

    /// The longest follow-up window, and the longest time after an entry in
    /// which a stop-out or a close by a decision counts as early, in
    /// candles.
    pub const LONGEST_FOLLOW_UP: u32 = 100;

    /// Whether an amount of `asset` is taken as that many US dollars.
    pub fn counts_as_dollars(&self, asset: &str) -> bool {
        self.usd_quote_assets.iter().any(|listed| listed == asset)
    }
}

/// The candles that the price after an entry is measured from, by the
/// agent's timeframe (ENX-002): shorter than the timeframe, so that they tell
/// which of two prices was reached first more often than its own candles
/// would. The keys are the timeframes as the interface shows them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasureIntervals {
    #[serde(rename = "15m", deserialize_with = "interval")]
    m15: Interval,
    #[serde(rename = "1H", deserialize_with = "interval")]
    h1: Interval,
    #[serde(rename = "4H", deserialize_with = "interval")]
    h4: Interval,
    #[serde(rename = "1D", deserialize_with = "interval")]
    d1: Interval,
}

impl MeasureIntervals {
    pub fn get(&self, timeframe: Timeframe) -> Interval {
        match timeframe {
            Timeframe::M15 => self.m15,
            Timeframe::H1 => self.h1,
            Timeframe::H4 => self.h4,
            Timeframe::D1 => self.d1,
        }
    }
}

/// The Aggressive profile (RSK-003). Percentages are written as percentages:
/// 2.0 is 2%. Every number is exact, as the file writes it: an agent's value
/// is compared with its limit as a decimal (DB-006).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiskSettings {
    /// Share of allocated capital lost if the stop-loss is hit.
    pub risk_per_trade_percent: AtMost<Decimal>,
    /// Futures leverage.
    pub leverage: AtMost<NonZeroU32>,
    pub daily_loss_percent: AtMost<Decimal>,
    pub max_drawdown_percent: AtMost<Decimal>,
    /// Minimum reward-to-risk ratio at entry.
    pub min_reward_to_risk: AtLeast<Decimal>,
    /// Minimum Strategist confidence to act, from 0 to 1.
    pub min_confidence: AtLeast<Decimal>,
    /// How long after an entry its stop-loss order may be missing. After
    /// that the position is closed (RSK-004).
    #[serde(rename = "stop_loss_deadline_seconds", deserialize_with = "seconds")]
    pub stop_loss_deadline: Duration,
    /// How far short of its liquidation price the stop-loss of a Futures
    /// position must lie, as a percentage of the distance from the entry to
    /// the liquidation price (RSK-005).
    pub liquidation_safety_percent: Decimal,
    /// How far the price may have moved from the price at the decision when
    /// a market order is sent, as a percentage of it (RSK-007).
    pub market_entry_max_move_percent: Decimal,
}

/// A parameter with an upper limit: an agent's value may be anywhere up to
/// `max`. A new agent gets `default`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtMost<T> {
    pub default: T,
    pub max: T,
}

/// A parameter with a lower limit: an agent's value may be anywhere down to
/// `min`. A new agent gets `default`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtLeast<T> {
    pub default: T,
    pub min: T,
}

/// Fair-use limits for each user (AGT-011), and what the service carries
/// (PRF-005).
///
/// They protect the service and are the same for every account: there is one
/// set of values, and nothing about a user changes them (SVC-004).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitSettings {
    pub agents_per_user: NonZeroU32,
    pub running_agents_per_user: NonZeroU32,
    /// How many agents run at the same time over all accounts: what one
    /// instance carries (PRF-005).
    pub running_agents: NonZeroU32,
}

/// How long high-volume records are kept before a scheduled job removes or
/// summarizes them (DB-005).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionSettings {
    pub snapshots_days: NonZeroU32,
    pub provider_outputs_days: NonZeroU32,
    pub ai_calls_days: NonZeroU32,
    /// How long the records of a deleted account are kept (ACC-007).
    pub deleted_accounts_days: NonZeroU32,
    /// How often the job runs.
    pub cleanup_interval_hours: NonZeroU32,
}

/// Who offers the service, and whether Live mode is open to its users
/// (LEG-004, LEG-006).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegalSettings {
    /// Who offers the service, as the terms of service and the privacy
    /// notice name them: a person or a company.
    #[serde(deserialize_with = "trimmed")]
    pub operator: String,
    /// Where a user reaches the operator: an email address, or the address
    /// of a page. The service itself sends no email.
    #[serde(deserialize_with = "trimmed")]
    pub contact: String,
    /// Whether Live mode is open to users (LEG-006). While it is not, only
    /// an Administrator switches an agent to Live or runs one in Live mode.
    /// The operator opens it once qualified counsel has reviewed the
    /// regulatory status of offering automated trading to the public.
    pub live_mode_open: bool,
}

impl LegalSettings {
    /// Whether the contact is the address of a page, and not an email
    /// address.
    fn contact_is_a_page(&self) -> bool {
        self.contact.contains("://")
    }

    /// Where a link to the contact leads: to the page, or to a message for
    /// the email address.
    pub fn contact_link(&self) -> String {
        match self.contact_is_a_page() {
            true => self.contact.clone(),
            false => format!("mailto:{}", self.contact),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let cannot_read = || format!("cannot read configuration file {}", path.display());
        let mut file = File::open(path).with_context(cannot_read)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = file
                .metadata()
                .with_context(cannot_read)?
                .permissions()
                .mode();
            if is_open_to_others(mode) {
                bail!(
                    "configuration file {path} holds secrets and other accounts can access it; \
                     run: chmod 600 {path}",
                    path = path.display()
                );
            }
        }
        let mut text = String::new();
        file.read_to_string(&mut text).with_context(cannot_read)?;
        Self::parse(&text).with_context(|| format!("invalid configuration file {}", path.display()))
    }

    /// Errors name the setting and never repeat a value from the file, which
    /// may be a secret.
    pub(crate) fn parse(text: &str) -> anyhow::Result<Self> {
        let document = toml::Deserializer::parse(text).map_err(|error| {
            let line = error
                .span()
                .and_then(|span| text.get(..span.start))
                .map(|before| before.matches('\n').count() + 1);
            match line {
                Some(line) => anyhow!("not valid TOML at line {line}: {}", error.message()),
                None => anyhow!("not valid TOML: {}", error.message()),
            }
        })?;
        let settings: Self = serde_path_to_error::deserialize(document).map_err(|error| {
            let reason = without_value(error.inner().message());
            match error.path().to_string().as_str() {
                // The top level of the file: the message names the missing section.
                "." => anyhow!("{reason}"),
                path => invalid(path, &reason),
            }
        })?;
        settings.validate()?;
        Ok(settings)
    }

    /// Every secret in the file, as the file writes it, for the log redaction
    /// (LOG-004). A new secret setting is added here.
    pub fn secrets(&self) -> Vec<String> {
        let security = &self.security;
        // Without the padding, so that a key is found with and without it.
        let as_written = |key: &MasterKey| {
            let text = BASE64_STANDARD.encode(key.expose());
            text.trim_end_matches('=').to_owned()
        };
        let mut secrets = vec![
            self.database.password.expose().to_owned(),
            as_written(&security.master_key),
            self.administrators.sign_up_code.expose().to_owned(),
        ];
        secrets.extend(security.previous_master_key.as_ref().map(as_written));
        secrets
    }

    /// The rules that the type of a single value cannot express.
    fn validate(&self) -> anyhow::Result<()> {
        // SEC-001: the service speaks plain HTTP, so it speaks it to its own
        // host only. What crosses a network is encrypted by the proxy.
        if !self.server.listen.ip().is_loopback() {
            return Err(invalid(
                "server.listen",
                "expected a loopback address such as 127.0.0.1:8080; the service speaks plain \
                 HTTP, to a proxy on the same host that terminates TLS",
            ));
        }
        filled_and_distinct("server.outbound_ips", &self.server.outbound_ips)?;

        if self.database.max_connections.get() < DatabaseSettings::FEWEST_CONNECTIONS {
            // PRF-004: half of them serve a candle close, the rest the pages.
            return Err(invalid(
                "database.max_connections",
                &format!("must be at least {}", DatabaseSettings::FEWEST_CONNECTIONS),
            ));
        }

        let security = &self.security;
        let previous = security.previous_master_key.as_ref();
        if previous.is_some_and(|previous| previous.expose() == security.master_key.expose()) {
            return Err(invalid(
                "security.previous_master_key",
                "is the same key as `security.master_key`; leave it empty unless the master key \
                 is being changed",
            ));
        }

        let emails = &self.administrators.emails;
        if let Some(index) = emails.iter().position(|email| !is_email(email)) {
            return Err(invalid(
                format_args!("administrators.emails[{index}]"),
                "expected an email address",
            ));
        }
        filled_and_distinct("administrators.emails", emails)?;
        let code = self.administrators.sign_up_code.expose().trim();
        if code.chars().count() < AdministratorSettings::SHORTEST_SIGN_UP_CODE {
            return Err(invalid(
                "administrators.sign_up_code",
                "expected at least 20 characters, for example from `openssl rand -base64 24`",
            ));
        }

        // LEG-004: the terms of service and the privacy notice name who
        // offers the service, and where that is reached.
        if self.legal.operator.is_empty() {
            return Err(invalid(
                "legal.operator",
                "expected who offers the service: a person or a company",
            ));
        }
        let contact = &self.legal.contact;
        let reached = match self.legal.contact_is_a_page() {
            true => is_https_url(contact),
            false => is_email(contact),
        };
        if !reached {
            return Err(invalid(
                "legal.contact",
                "expected an email address, or the https URL of a page",
            ));
        }

        let logging = &self.logging;
        if logging
            .overrides
            .keys()
            .any(|module| module.trim().is_empty())
        {
            return Err(invalid("logging.overrides", "a level needs a module path"));
        }
        if !logging.console.enabled && !logging.file.enabled {
            // A failure at start-up must be logged somewhere (DB-003).
            return Err(invalid(
                "logging.console.enabled",
                "at least one output must be enabled: this one or `logging.file`",
            ));
        }
        if logging.file.directory.as_os_str().is_empty() {
            return Err(invalid("logging.file.directory", "must not be empty"));
        }

        for timeframe in Timeframe::ALL {
            let deadline = self.decision.deadline_seconds.get(timeframe);
            if deadline.as_secs() >= timeframe.seconds().unsigned_abs() {
                // The next cycle of the agent would always be skipped (DEC-012).
                return Err(invalid(
                    format_args!("decision.deadline_seconds.{timeframe}"),
                    "must be shorter than the candle",
                ));
            }
            if self.decision.call_timeout >= deadline {
                // One call would use the whole cycle (DEC-010).
                return Err(invalid(
                    "decision.call_timeout_seconds",
                    &format!("must be shorter than `decision.deadline_seconds.{timeframe}`"),
                ));
            }
        }
        let most = DecisionSettings::MOST_CALLS_PER_MINUTE;
        if self.decision.key_calls_per_minute.get() > most {
            return Err(invalid(
                "decision.key_calls_per_minute",
                &format!("must be at most {most}"),
            ));
        }

        let fees = &self.exchange.binance.fees;
        for (market, rates) in [("spot", fees.spot), ("futures", fees.futures)] {
            for (kind, rate) in [("maker", rates.maker), ("taker", rates.taker)] {
                if rate < Decimal::ZERO || rate >= Decimal::ONE_HUNDRED {
                    return Err(invalid(
                        format_args!("exchange.binance.fees.{market}.{kind}"),
                        "must be 0 or more and below 100",
                    ));
                }
            }
        }

        let binance = &self.exchange.binance;
        if binance.reconcile_interval < binance.follow_interval {
            return Err(invalid(
                "exchange.binance.reconcile_interval_seconds",
                "must not be shorter than `exchange.binance.follow_interval_seconds`",
            ));
        }
        let slippage = self.paper.slippage_percent;
        if slippage < Decimal::ZERO || slippage >= Decimal::ONE_HUNDRED {
            return Err(invalid(
                "paper.slippage_percent",
                "must be 0 or more and below 100",
            ));
        }

        let roles = &self.initial_roles;
        let holders = [
            ("market_analyst", roles.market_analyst),
            ("sentiment_news_analyst", roles.sentiment_news_analyst),
            ("strategist", roles.strategist),
            ("risk_reviewer", roles.risk_reviewer),
        ];
        for (index, (role, provider)) in holders.iter().enumerate() {
            if holders[..index].iter().any(|(_, other)| other == provider) {
                return Err(invalid(
                    format_args!("initial_roles.{role}"),
                    "this provider already holds another role; each of the four takes exactly one",
                ));
            }
        }

        let experience = &self.experience;
        if experience.horizon_candles.get() > ExperienceSettings::LONGEST_HORIZON {
            return Err(invalid(
                "experience.horizon_candles",
                &format!("must be at most {}", ExperienceSettings::LONGEST_HORIZON),
            ));
        }
        if experience.min_move_atr < Decimal::ZERO {
            return Err(invalid("experience.min_move_atr", "must be 0 or more"));
        }
        if experience.prompt_trades.get() > ExperienceSettings::MOST_PROMPT_TRADES {
            return Err(invalid(
                "experience.prompt_trades",
                &format!("must be at most {}", ExperienceSettings::MOST_PROMPT_TRADES),
            ));
        }
        for (setting, candles) in [
            ("experience.follow_up_candles", experience.follow_up_candles),
            (
                "experience.early_stop_candles",
                experience.early_stop_candles,
            ),
            (
                "experience.early_close_candles",
                experience.early_close_candles,
            ),
        ] {
            if candles.get() > ExperienceSettings::LONGEST_FOLLOW_UP {
                return Err(invalid(
                    setting,
                    &format!("must be at most {}", ExperienceSettings::LONGEST_FOLLOW_UP),
                ));
            }
        }
        // TPX-005: a part of the distance to a take-profit.
        let near_miss = experience.near_miss_percent;
        if near_miss <= Decimal::ZERO || near_miss > Decimal::ONE_HUNDRED {
            return Err(invalid(
                "experience.near_miss_percent",
                "must be above 0 and at most 100",
            ));
        }
        // ACX-003: a move of no length is reached by every candle.
        if experience.decisive_move_atr <= Decimal::ZERO {
            return Err(invalid("experience.decisive_move_atr", "must be above 0"));
        }
        for timeframe in Timeframe::ALL {
            // ENX-002: candles shorter than the agent's, a whole number of
            // which make one of the agent's.
            let measured = experience.measure_interval.get(timeframe).seconds();
            if measured >= timeframe.seconds() || timeframe.seconds() % measured != 0 {
                return Err(invalid(
                    format_args!("experience.measure_interval.{timeframe}"),
                    "must be a candle length shorter than the timeframe",
                ));
            }
        }
        let dollars = &experience.usd_quote_assets;
        filled_and_distinct("experience.usd_quote_assets", dollars)?;
        // An asset as the exchange writes it.
        let written = |asset: &String| {
            let shaped = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit();
            (1..=20).contains(&asset.len()) && asset.bytes().all(shaped)
        };
        if let Some(index) = dollars.iter().position(|asset| !written(asset)) {
            return Err(invalid(
                format_args!("experience.usd_quote_assets[{index}]"),
                "must be an asset as Binance writes it, such as USDT: capital letters and digits",
            ));
        }

        self.risk.validate()?;

        if self.limits.running_agents_per_user > self.limits.agents_per_user {
            return Err(invalid(
                "limits.running_agents_per_user",
                "must not exceed `limits.agents_per_user`",
            ));
        }
        if self.limits.running_agents < self.limits.running_agents_per_user {
            // PRF-005: one account alone could never use what it may.
            return Err(invalid(
                "limits.running_agents",
                "must not be below `limits.running_agents_per_user`",
            ));
        }
        Ok(())
    }
}

impl RiskSettings {
    fn validate(&self) -> anyhow::Result<()> {
        let percent = |value: Decimal| value > Decimal::ZERO && value <= Decimal::ONE_HUNDRED;
        let percent_range = "must be above 0 and at most 100";
        self.risk_per_trade_percent.validate(
            "risk.risk_per_trade_percent",
            percent,
            percent_range,
        )?;
        // The type already demands a whole number of 1 or more.
        self.leverage.validate("risk.leverage", |_| true, "")?;
        self.daily_loss_percent
            .validate("risk.daily_loss_percent", percent, percent_range)?;
        self.max_drawdown_percent
            .validate("risk.max_drawdown_percent", percent, percent_range)?;
        self.min_reward_to_risk.validate(
            "risk.min_reward_to_risk",
            |value| value > Decimal::ZERO,
            "must be above 0",
        )?;
        self.min_confidence.validate(
            "risk.min_confidence",
            |value| (Decimal::ZERO..=Decimal::ONE).contains(&value),
            "must be between 0 and 1",
        )?;
        // At 100 no stop-loss would be far enough from the liquidation price.
        let safety = self.liquidation_safety_percent;
        if safety <= Decimal::ZERO || safety >= Decimal::ONE_HUNDRED {
            return Err(invalid(
                "risk.liquidation_safety_percent",
                "must be above 0 and below 100",
            ));
        }
        if !percent(self.market_entry_max_move_percent) {
            return Err(invalid("risk.market_entry_max_move_percent", percent_range));
        }
        Ok(())
    }
}

impl<T: PartialOrd + Copy> AtMost<T> {
    /// `range` says in words what `in_range` demands of both values.
    fn validate(
        &self,
        setting: &str,
        in_range: impl Fn(T) -> bool,
        range: &str,
    ) -> anyhow::Result<()> {
        for (key, value) in [("default", self.default), ("max", self.max)] {
            if !in_range(value) {
                return Err(invalid(format_args!("{setting}.{key}"), range));
            }
        }
        if self.default > self.max {
            return Err(invalid(
                format_args!("{setting}.default"),
                &format!("must not exceed `{setting}.max`"),
            ));
        }
        Ok(())
    }
}

impl<T: PartialOrd + Copy> AtLeast<T> {
    /// `range` says in words what `in_range` demands of both values.
    fn validate(
        &self,
        setting: &str,
        in_range: impl Fn(T) -> bool,
        range: &str,
    ) -> anyhow::Result<()> {
        for (key, value) in [("default", self.default), ("min", self.min)] {
            if !in_range(value) {
                return Err(invalid(format_args!("{setting}.{key}"), range));
            }
        }
        if self.default < self.min {
            return Err(invalid(
                format_args!("{setting}.default"),
                &format!("must not be below `{setting}.min`"),
            ));
        }
        Ok(())
    }
}

/// Every refusal of a setting has this shape: its name and the reason, never
/// its value.
fn invalid(setting: impl fmt::Display, reason: &str) -> anyhow::Error {
    anyhow!("setting `{setting}`: {reason}")
}

/// A list that the operator has to fill in, with no entry twice.
fn filled_and_distinct<T: Eq + Hash>(setting: &str, entries: &[T]) -> anyhow::Result<()> {
    if entries.is_empty() {
        return Err(invalid(setting, "at least one entry is required"));
    }
    let mut seen = HashSet::new();
    match entries.iter().position(|entry| !seen.insert(entry)) {
        Some(index) => Err(invalid(
            format_args!("{setting}[{index}]"),
            "listed more than once",
        )),
        None => Ok(()),
    }
}

/// The shape of an email address: one `@` with text on both sides and no
/// white space. Whether the address exists is for its owner to prove.
pub(crate) fn is_email(text: &str) -> bool {
    text.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty() && !domain.is_empty() && !domain.contains('@')
    }) && !text.contains(char::is_whitespace)
}

/// Whether a file of this mode can be read, changed or run by an account
/// other than its owner (SEC-008).
#[cfg(unix)]
fn is_open_to_others(mode: u32) -> bool {
    mode & 0o077 != 0
}

/// Variables that a dependency applies on top of what it is given, with no
/// way to override them. Settings come from the configuration file only
/// (CFG-002), so the application does not start while one is set.
///
/// Every other variable a dependency would read is overridden where the
/// dependency is set up: the database connection, proxies and the runtime's
/// worker count. Log colors follow the terminal: the service writes its
/// entries itself (`logging`), and reads no variable for them.
const CONFLICTING_ENVIRONMENT: [&str; 8] = [
    // The PostgreSQL driver.
    "PGHOSTADDR",
    "PGOPTIONS",
    "PGSSLROOTCERT",
    "PGSSLCERT",
    "PGSSLKEY",
    // The TLS stack. On Linux these replace the certificate authorities that
    // outbound calls trust.
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    // The async runtime.
    "TOKIO_UNSTABLE_SHARDED_BLOCKING_QUEUE",
];

fn conflicting_variable(is_set: impl Fn(&str) -> bool) -> Option<&'static str> {
    CONFLICTING_ENVIRONMENT
        .into_iter()
        .find(|name| is_set(name))
}

/// Call this before anything else is set up: the runtime reads its variable
/// when it is built.
pub fn check_environment() -> anyhow::Result<()> {
    if let Some(name) = conflicting_variable(|name| std::env::var_os(name).is_some()) {
        bail!(
            "environment variable {name} is set and would change how the service runs; \
             settings come from the configuration file only, so unset it"
        );
    }
    Ok(())
}

/// serde reports a mismatch as `invalid type: string "…", expected …`, which
/// repeats the value. Keep what was expected and drop what was found.
fn without_value(message: &str) -> String {
    for kind in ["invalid type", "invalid value", "unknown variant"] {
        if message.starts_with(kind) {
            return match message.rfind(", expected") {
                Some(at) => format!("{kind}{}", &message[at..]),
                None => kind.to_owned(),
            };
        }
    }
    message.to_owned()
}

fn ssl_mode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PgSslMode, D::Error> {
    String::deserialize(deserializer)?.parse().map_err(|_| {
        D::Error::custom("expected disable, allow, prefer, require, verify-ca or verify-full")
    })
}

/// A whole number of seconds, 1 or more.
fn seconds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    NonZeroU32::deserialize(deserializer).map(|seconds| Duration::from_secs(seconds.get().into()))
}

/// An effort by its name, or none where the file has an empty text.
fn effort<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Effort>, D::Error> {
    let text = String::deserialize(deserializer)?;
    match text.trim() {
        "" => Ok(None),
        name => match Effort::named(name) {
            Some(effort) => Ok(Some(effort)),
            None => Err(D::Error::custom(
                "expected low, medium or high, or an empty text",
            )),
        },
    }
}

/// A candle length by its name, as the interface writes a timeframe.
fn interval<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Interval, D::Error> {
    let text = String::deserialize(deserializer)?;
    Interval::named(text.trim())
        .ok_or_else(|| D::Error::custom("expected a candle length: 1m, 15m, 1H, 4H, 1D or 1W"))
}

/// Text that is compared without regard to case, such as an email address.
fn lower_case<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let entries = Vec::<String>::deserialize(deserializer)?;
    Ok(entries
        .iter()
        .map(|entry| entry.trim().to_lowercase())
        .collect())
}

/// Text without the white space around it.
fn trimmed<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    String::deserialize(deserializer).map(|text| text.trim().to_owned())
}

/// An `https` address, returned without a trailing slash so that adapters
/// can append a path. What is sent to the exchange and to a provider is
/// encrypted in transit (SEC-001), so no other scheme is an address. It
/// carries no credential: those have their own settings.
fn base_url<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    match is_https_url(&value) {
        true => Ok(value.trim_end_matches('/').to_owned()),
        false => Err(D::Error::custom(
            "expected an https URL without a user name or password",
        )),
    }
}

/// The address of a websocket, without a trailing slash. Encrypted, as every
/// connection of the service is (SEC-001).
fn stream_url<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    match is_url_of("wss", &value) {
        true => Ok(value.trim_end_matches('/').to_owned()),
        false => Err(D::Error::custom(
            "expected a wss URL without a user name or password",
        )),
    }
}

/// Whether `text` is an `https` address that carries no user name and no
/// password.
fn is_https_url(text: &str) -> bool {
    is_url_of("https", text)
}

/// Whether `text` is an address of `scheme` that carries no user name and no
/// password.
fn is_url_of(scheme: &str, text: &str) -> bool {
    reqwest::Url::parse(text).is_ok_and(|url| {
        url.scheme() == scheme && url.username().is_empty() && url.password().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    /// The template as it is in the repository, with its four blanks.
    const TEMPLATE: &str = include_str!("../config.example.toml");

    /// The error for a valid file in which `from` is replaced by `to`.
    fn error_after(from: &str, to: &str) -> String {
        let valid = testutil::config_text();
        assert!(valid.contains(from), "the template has no `{from}`");
        Settings::parse(&valid.replacen(from, to, 1))
            .unwrap_err()
            .to_string()
    }

    /// `error` names `setting` and repeats nothing of `value`.
    fn assert_names(error: &str, setting: &str, value: &str) {
        assert!(error.contains(&format!("`{setting}`")), "{error}");
        assert!(!error.contains(value), "{error}");
    }

    #[test]
    fn template_values_are_read() {
        let settings = testutil::settings();
        assert_eq!(settings.server.listen.port(), 8080);
        assert_eq!(settings.server.outbound_ips.len(), 1);
        assert_eq!(settings.server.shutdown_grace, Duration::from_secs(30));
        assert_eq!(settings.database.port, 5432);
        assert!(matches!(settings.database.ssl_mode, PgSslMode::Prefer));
        assert_eq!(settings.database.connect_timeout, Duration::from_secs(10));
        assert_eq!(settings.database.max_connections.get(), 20);
        assert_eq!(settings.security.master_key.expose(), &testutil::MASTER_KEY);
        assert_eq!(settings.administrators.emails, ["admin@example.com"]);
        assert_eq!(
            settings.administrators.sign_up_code.expose(),
            testutil::SIGN_UP_CODE
        );
        assert_eq!(settings.accounts.session_days.get(), 30);
        assert_eq!(settings.accounts.lockout_failures.get(), 5);
        assert_eq!(settings.accounts.lockout_minutes.get(), 15);
        let rate_limits = settings.accounts.rate_limits;
        assert_eq!(rate_limits.window_minutes.get(), 15);
        assert_eq!(rate_limits.sign_in.get(), 30);
        assert_eq!(rate_limits.sign_up.get(), 5);
        assert_eq!(rate_limits.password_reset.get(), 10);
        assert_eq!(settings.logging.level.0, tracing::Level::INFO);
        assert!(settings.logging.overrides.is_empty());
        assert!(settings.logging.console.enabled);
        assert_eq!(settings.logging.console.format, LogFormat::Text);
        assert!(settings.logging.file.enabled);
        assert_eq!(settings.logging.file.format, LogFormat::Json);
        assert_eq!(settings.logging.file.directory, Path::new("logs"));
        assert_eq!(settings.logging.file.rotation, Rotation::Daily);
        assert_eq!(settings.logging.file.keep_files.get(), 30);
        assert_eq!(settings.http.timeout, Duration::from_secs(30));
        assert_eq!(settings.http.connect_timeout, Duration::from_secs(5));
        assert_eq!(
            settings.exchange.binance.spot_url,
            "https://api.binance.com"
        );
        assert_eq!(
            settings.exchange.binance.spot_stream_url,
            "wss://stream.binance.com:9443"
        );
        assert_eq!(settings.providers.get(ProviderId::Grok).default_model, "");
        assert_eq!(settings.catalog.sync_interval_hours.get(), 24);
        assert_eq!(settings.team.min_scored_decisions.get(), 30);
        assert_eq!(settings.experience.horizon_candles.get(), 4);
        assert_eq!(settings.experience.min_move_atr, "0.5".parse().unwrap());
        assert_eq!(settings.experience.min_sample.get(), 30);
        assert_eq!(settings.experience.summary_decisions.get(), 50);
        assert_eq!(settings.experience.prompt_trades.get(), 5);
        assert_eq!(
            settings.experience.usd_quote_assets,
            ["USDT", "USDC", "FDUSD"]
        );
        assert_eq!(settings.experience.follow_up_candles.get(), 12);
        assert_eq!(settings.experience.early_stop_candles.get(), 2);
        assert_eq!(settings.experience.near_miss_percent, Decimal::from(80));
        assert_eq!(settings.experience.decisive_move_atr, Decimal::ONE);
        assert_eq!(settings.experience.early_close_candles.get(), 2);
        let measured = Timeframe::ALL.map(|timeframe| {
            let interval = settings.experience.measure_interval.get(timeframe);
            interval.to_string()
        });
        assert_eq!(measured, ["1m", "1m", "15m", "15m"]);
        assert_eq!(settings.limits.agents_per_user.get(), 10);
        assert_eq!(settings.limits.running_agents_per_user.get(), 5);
        assert_eq!(settings.limits.running_agents.get(), 250);
        assert_eq!(settings.retention.snapshots_days.get(), 30);
        assert_eq!(settings.retention.provider_outputs_days.get(), 90);
        assert_eq!(settings.retention.ai_calls_days.get(), 365);
        assert_eq!(settings.retention.deleted_accounts_days.get(), 30);
        assert_eq!(settings.retention.cleanup_interval_hours.get(), 24);
        assert_eq!(settings.legal.operator, testutil::OPERATOR);
        assert_eq!(settings.legal.contact, testutil::CONTACT);
        // The tests run a service whose operator has opened Live mode.
        assert!(settings.legal.live_mode_open);
    }

    /// PRF-002: 180 seconds for 15m agents and 300 for the other timeframes.
    #[test]
    fn template_holds_the_cycle_deadlines() {
        let deadlines = testutil::settings().decision.deadline_seconds;
        let seconds = Timeframe::ALL.map(|timeframe| deadlines.get(timeframe).as_secs());
        assert_eq!(seconds, [180, 300, 300, 300]);
    }

    /// PRF-002: the cycle with the shortest deadline tells its models to
    /// take low effort. The others tell theirs nothing.
    #[test]
    fn template_holds_the_effort_of_each_timeframe() {
        let efforts = |text: &str| {
            let effort = Settings::parse(text).unwrap().decision.effort;
            Timeframe::ALL.map(|timeframe| effort.get(timeframe))
        };
        let template = testutil::config_text();
        assert_eq!(efforts(&template), [Some(Effort::Low), None, None, None]);

        // Each timeframe has its own, by name. An empty text is none.
        let told = "15m = \"low\"";
        for (name, effort) in [
            ("low", Some(Effort::Low)),
            ("medium", Some(Effort::Medium)),
            ("high", Some(Effort::High)),
            (" high ", Some(Effort::High)),
            ("", None),
            ("  ", None),
        ] {
            let text = template.replace(told, &format!("15m = \"{name}\""));
            assert_eq!(efforts(&text), [effort, None, None, None], "{name}");
        }
        let text = template.replace("1D = \"\"", "1D = \"high\"");
        assert_eq!(
            efforts(&text),
            [Some(Effort::Low), None, None, Some(Effort::High)]
        );

        // No other level, and no other kind of value.
        for wrong in ["\"xhigh\"", "\"Medium\"", "\"4242\"", "4242", "[\"4242\"]"] {
            let error = error_after(told, &format!("15m = {wrong}"));
            assert_names(
                &error,
                "decision.effort.15m",
                wrong.trim_matches(['"', '[', ']']),
            );
        }
        let error = error_after(told, "15m = \"xhigh\"");
        assert!(error.contains("expected low, medium or high"), "{error}");
        // Every timeframe says what it tells, also when that is nothing.
        let error = error_after(told, "");
        assert!(
            error.contains("decision.effort") && error.contains("15m"),
            "{error}"
        );
    }

    /// DEC-010, DEC-011: one call has a limit of its own, below every
    /// deadline, and a number of retries.
    #[test]
    fn a_provider_call_has_a_limit_and_retries() {
        let decision = testutil::settings().decision;
        assert_eq!(decision.call_timeout, Duration::from_secs(60));
        assert_eq!(decision.call_retries, 1);

        let text = testutil::config_text().replace("call_retries = 1", "call_retries = 0");
        assert_eq!(Settings::parse(&text).unwrap().decision.call_retries, 0);
        for wrong in ["-4242", "42.42", "\"4242\"", "4242"] {
            let error = error_after("call_retries = 1", &format!("call_retries = {wrong}"));
            assert_names(&error, "decision.call_retries", "42");
        }
        let error = error_after("call_retries = 1", "");
        assert!(
            error.contains("decision") && error.contains("call_retries"),
            "{error}"
        );

        // Not the whole of the shortest cycle, which is the 15m one.
        for wrong in ["180", "4242"] {
            let line = format!("call_timeout_seconds = {wrong}");
            let error = error_after("call_timeout_seconds = 60", &line);
            assert_names(&error, "decision.call_timeout_seconds", wrong);
            assert!(error.contains("`decision.deadline_seconds.15m`"), "{error}");
        }
        let text = testutil::config_text()
            .replace("call_timeout_seconds = 60", "call_timeout_seconds = 179");
        Settings::parse(&text).unwrap();
        let error = error_after("call_timeout_seconds = 60", "");
        assert!(
            error.contains("decision") && error.contains("call_timeout_seconds"),
            "{error}"
        );
    }

    /// PRF-003: the calls with one key are spaced evenly over a minute.
    #[test]
    fn the_calls_with_one_key_are_spaced() {
        let decision = testutil::settings().decision;
        assert_eq!(decision.key_calls_per_minute.get(), 60);
        assert_eq!(decision.call_spacing(), Duration::from_secs(1));

        let with = |calls: &str| {
            let line = format!("key_calls_per_minute = {calls}");
            testutil::config_text().replace("key_calls_per_minute = 60", &line)
        };
        let faster = Settings::parse(&with("600")).unwrap().decision;
        assert_eq!(faster.call_spacing(), Duration::from_millis(100));
        let fastest = Settings::parse(&with("6000")).unwrap().decision;
        assert_eq!(fastest.call_spacing(), Duration::from_millis(10));
        let slower = Settings::parse(&with("12")).unwrap().decision;
        assert_eq!(slower.call_spacing(), Duration::from_secs(5));

        // More than that would be no spacing.
        let error = Settings::parse(&with("6001")).unwrap_err().to_string();
        assert_names(&error, "decision.key_calls_per_minute", "6001");
        let error = error_after("key_calls_per_minute = 60", "");
        assert!(
            error.contains("decision") && error.contains("key_calls_per_minute"),
            "{error}"
        );
    }

    /// PRF-001, PRF-004: the work of a candle close takes half of the
    /// connections to the database, so the service has no fewer than four.
    #[test]
    fn the_pool_leaves_room_for_the_pages() {
        assert_eq!(testutil::settings().database.at_a_close(), 10);
        let with = |connections: &str| {
            let line = format!("max_connections = {connections}");
            testutil::config_text().replace("max_connections = 20", &line)
        };
        for (connections, at_a_close) in [("4", 2), ("5", 2), ("100", 50)] {
            let database = Settings::parse(&with(connections)).unwrap().database;
            assert_eq!(database.at_a_close(), at_a_close, "{connections}");
        }
        for few in ["1", "3"] {
            let error = Settings::parse(&with(few)).unwrap_err().to_string();
            assert_names(&error, "database.max_connections", &format!(" {few}"));
            assert!(error.contains("at least 4"), "{error}");
        }
        let error = error_after("max_connections = 20", "");
        assert!(
            error.contains("database") && error.contains("max_connections"),
            "{error}"
        );
    }

    /// DEC-002: the fees an agent is told, by market, as exact percentages.
    #[test]
    fn template_holds_the_fees_of_each_market() {
        let fees = testutil::settings().exchange.binance.fees;
        let written = |rates: FeeRates| (rates.maker.to_string(), rates.taker.to_string());
        let pair = |maker: &str, taker: &str| (maker.to_owned(), taker.to_owned());
        assert_eq!(written(fees.get(MarketType::Spot)), pair("0.1", "0.1"));
        assert_eq!(written(fees.get(MarketType::Futures)), pair("0.02", "0.05"));

        // An account may pay nothing.
        let text = testutil::config_text().replace(
            "spot = { maker = 0.1, taker = 0.1 }",
            "spot = { maker = 0, taker = 0.075 }",
        );
        let fees = Settings::parse(&text).unwrap().exchange.binance.fees;
        assert_eq!(written(fees.spot), pair("0", "0.075"));

        for (wrong, setting, value) in [
            (
                "futures = { maker = -0.25, taker = 0.05 }",
                "exchange.binance.fees.futures.maker",
                "0.25",
            ),
            (
                "futures = { maker = 0.02, taker = 142.5 }",
                "exchange.binance.fees.futures.taker",
                "142.5",
            ),
            (
                "futures = { maker = 0.02, taker = \"4242\" }",
                "exchange.binance.fees.futures.taker",
                "4242",
            ),
            (
                "futures = { maker = 0.02, taker = 0.05, vip = 4242 }",
                "exchange.binance.fees.futures.vip",
                "4242",
            ),
        ] {
            let error = error_after("futures = { maker = 0.02, taker = 0.05 }", wrong);
            assert_names(&error, setting, value);
        }
        let error = error_after("futures = { maker = 0.02, taker = 0.05 }", "");
        assert!(
            error.contains("fees") && error.contains("futures"),
            "{error}"
        );
    }

    /// EXC-007: how often orders are followed and the records reconciled is
    /// in the file.
    #[test]
    fn template_holds_the_intervals_of_following_and_reconciling() {
        let binance = testutil::settings().exchange.binance;
        assert_eq!(binance.follow_interval, Duration::from_secs(5));
        assert_eq!(binance.reconcile_interval, Duration::from_secs(300));

        let text = testutil::config_text().replace(
            "reconcile_interval_seconds = 300",
            "reconcile_interval_seconds = 5",
        );
        let binance = Settings::parse(&text).unwrap().exchange.binance;
        assert_eq!(binance.reconcile_interval, binance.follow_interval);

        let error = error_after(
            "reconcile_interval_seconds = 300",
            "reconcile_interval_seconds = 4",
        );
        assert_names(&error, "exchange.binance.reconcile_interval_seconds", "4");
        for (from, setting) in [
            (
                "follow_interval_seconds = 5",
                "exchange.binance.follow_interval_seconds",
            ),
            (
                "reconcile_interval_seconds = 300",
                "exchange.binance.reconcile_interval_seconds",
            ),
        ] {
            let name = from.split(' ').next().unwrap();
            for wrong in ["0", "-7", "2.5", "\"soon\""] {
                let error = error_after(from, &format!("{name} = {wrong}"));
                assert_names(&error, setting, wrong.trim_matches('"'));
            }
            let error = error_after(from, "");
            assert!(error.contains(name), "{error}");
        }
    }

    /// EXC-011: what a simulated order assumes is in the file.
    #[test]
    fn template_holds_the_assumptions_of_paper_mode() {
        let paper = testutil::settings().paper;
        assert_eq!(paper.slippage_percent.to_string(), "0.05");
        assert!(paper.funding);

        let text = testutil::config_text()
            .replace("slippage_percent = 0.05", "slippage_percent = 0")
            .replace("funding = true", "funding = false");
        let paper = Settings::parse(&text).unwrap().paper;
        assert_eq!(paper.slippage_percent, Decimal::ZERO);
        assert!(!paper.funding);

        for (wrong, value) in [("-0.25", "0.25"), ("142.5", "142.5"), ("\"4242\"", "4242")] {
            let error = error_after(
                "slippage_percent = 0.05",
                &format!("slippage_percent = {wrong}"),
            );
            assert_names(&error, "paper.slippage_percent", value);
        }
        let error = error_after("funding = true", "funding = \"4242\"");
        assert_names(&error, "paper.funding", "4242");
        let error = error_after("funding = true", "");
        assert!(error.contains("funding"), "{error}");
        let error = error_after("[paper]", "[paper_mode]");
        assert!(error.contains("paper"), "{error}");
    }

    /// Table 2 of the SRS.
    #[test]
    fn template_holds_the_initial_role_map() {
        let roles = testutil::settings().initial_roles;
        assert_eq!(roles.market_analyst, ProviderId::Gemini);
        assert_eq!(roles.sentiment_news_analyst, ProviderId::Grok);
        assert_eq!(roles.strategist, ProviderId::Gpt);
        assert_eq!(roles.risk_reviewer, ProviderId::Claude);
    }

    /// TEAM-004: the template names no model, so that none is proposed that
    /// a provider has since removed. An operator names one for each provider.
    #[test]
    fn a_provider_has_a_default_model_or_none() {
        let providers = testutil::settings().providers;
        for provider in ProviderId::ALL {
            assert_eq!(providers.get(provider).default_model, "", "{provider}");
        }

        let text = testutil::config_text().replacen(
            "default_model = \"\"",
            "default_model = \" claude-test-1 \"",
            1,
        );
        let providers = Settings::parse(&text).unwrap().providers;
        assert_eq!(
            providers.get(ProviderId::Claude).default_model,
            "claude-test-1"
        );
        assert_eq!(providers.get(ProviderId::Gemini).default_model, "");

        let error = error_after("default_model = \"\"", "default_model = 424242");
        assert_names(&error, "providers.claude.default_model", "424242");
    }

    /// Table 3 of the SRS.
    #[test]
    fn template_holds_the_aggressive_profile() {
        let risk = testutil::settings().risk;
        // Exact, as the file writes them: 0.55 is not the nearest binary
        // fraction to it.
        let at_most =
            |parameter: AtMost<Decimal>| (parameter.default.to_string(), parameter.max.to_string());
        let at_least = |parameter: AtLeast<Decimal>| {
            (parameter.default.to_string(), parameter.min.to_string())
        };
        let pair = |first: &str, second: &str| (first.to_owned(), second.to_owned());
        assert_eq!(at_most(risk.risk_per_trade_percent), pair("2", "5"));
        assert_eq!(
            (risk.leverage.default.get(), risk.leverage.max.get()),
            (5, 10)
        );
        assert_eq!(at_most(risk.daily_loss_percent), pair("6", "15"));
        assert_eq!(at_most(risk.max_drawdown_percent), pair("25", "50"));
        assert_eq!(at_least(risk.min_reward_to_risk), pair("1.2", "1"));
        assert_eq!(at_least(risk.min_confidence), pair("0.55", "0.5"));
        // RSK-004, RSK-005, RSK-007: the safeguards that no agent sets.
        assert_eq!(risk.stop_loss_deadline, Duration::from_secs(10));
        assert_eq!(risk.liquidation_safety_percent.to_string(), "25");
        assert_eq!(risk.market_entry_max_move_percent.to_string(), "0.5");
    }

    /// RSK-004, RSK-005, RSK-007: each safeguard is a setting of the file,
    /// and is held to its range.
    #[test]
    fn the_safeguards_stay_within_their_range() {
        for (line, key, setting, wrong) in [
            (
                "stop_loss_deadline_seconds = 10",
                "stop_loss_deadline_seconds",
                "risk.stop_loss_deadline_seconds",
                vec!["0", "-4242", "42.42", "\"4242\""],
            ),
            (
                "liquidation_safety_percent = 25.0",
                "liquidation_safety_percent",
                "risk.liquidation_safety_percent",
                vec!["0.0", "-42.5", "100.0", "142.5", "nan"],
            ),
            (
                "market_entry_max_move_percent = 0.5",
                "market_entry_max_move_percent",
                "risk.market_entry_max_move_percent",
                vec!["0.0", "-42.5", "142.5", "inf"],
            ),
        ] {
            for wrong in wrong {
                let error = error_after(line, &format!("{key} = {wrong}"));
                assert_names(&error, setting, "42");
            }
            // None has a default outside the file.
            let error = error_after(line, "");
            assert!(error.contains(&format!("`{key}`")), "{error}");
        }

        // The widest values that are taken.
        let text = testutil::config_text()
            .replace(
                "liquidation_safety_percent = 25.0",
                "liquidation_safety_percent = 99.9",
            )
            .replace(
                "market_entry_max_move_percent = 0.5",
                "market_entry_max_move_percent = 100",
            );
        let risk = Settings::parse(&text).unwrap().risk;
        assert_eq!(risk.liquidation_safety_percent.to_string(), "99.9");
        assert_eq!(risk.market_entry_max_move_percent.to_string(), "100");
    }

    /// SEC-008: the template holds no secret, so it does not start a service.
    /// It is complete once the operator has filled in six settings. The
    /// last two are who offers the service and where they are reached
    /// (LEG-004).
    #[test]
    fn template_needs_the_six_operator_values() {
        let error = |text: &str| Settings::parse(text).unwrap_err().to_string();
        assert!(
            error(TEMPLATE).contains("`security.master_key`"),
            "{}",
            error(TEMPLATE)
        );

        let key = BASE64_STANDARD.encode(testutil::MASTER_KEY);
        // At the start of its line: `previous_master_key` stays empty.
        let text = TEMPLATE.replace("\nmaster_key = \"\"", &format!("\nmaster_key = \"{key}\""));
        assert!(
            error(&text).contains("`server.outbound_ips`"),
            "{}",
            error(&text)
        );

        let text = text.replace("outbound_ips = []", "outbound_ips = [\"203.0.113.10\"]");
        assert!(
            error(&text).contains("`administrators.emails`"),
            "{}",
            error(&text)
        );

        let text = text.replace("emails = []", "emails = [\"admin@example.com\"]");
        assert!(
            error(&text).contains("`administrators.sign_up_code`"),
            "{}",
            error(&text)
        );

        let code = format!("sign_up_code = \"{}\"", testutil::SIGN_UP_CODE);
        let text = text.replace("sign_up_code = \"\"", &code);
        assert!(
            error(&text).contains("`legal.operator`"),
            "{}",
            error(&text)
        );

        let operator = format!("operator = \"{}\"", testutil::OPERATOR);
        let text = text.replace("operator = \"\"", &operator);
        assert!(error(&text).contains("`legal.contact`"), "{}", error(&text));

        let contact = format!("contact = \"{}\"", testutil::CONTACT);
        let text = text.replace("contact = \"\"", &contact);
        let settings = Settings::parse(&text).unwrap();
        // LEG-006: a service that starts from the template has Live mode
        // closed. The tests run one whose operator has opened it.
        assert!(!settings.legal.live_mode_open);
        assert_eq!(
            text.replace("live_mode_open = false", "live_mode_open = true"),
            testutil::config_text()
        );
    }

    /// LEG-006: Live mode is closed until the operator opens it. The
    /// template leaves it closed, and says what comes first. Nothing opens
    /// it but the word of the file: a setting that is left out stops the
    /// start, as every other does.
    #[test]
    fn the_template_leaves_live_mode_closed() {
        assert_eq!(TEMPLATE.matches("live_mode_open").count(), 1);
        let (before, _) = TEMPLATE.split_once("\nlive_mode_open = false\n").unwrap();
        let said: String = before
            .rsplit("\ncontact = \"\"\n")
            .next()
            .unwrap()
            .lines()
            .map(|line| line.trim_start_matches('#').trim())
            .collect::<Vec<_>>()
            .join(" ");
        for part in [
            "Leave it false until qualified counsel has reviewed the regulatory status",
            "the terms of Binance and of the AI providers",
            "only an Administrator switches an agent to Live",
        ] {
            assert!(said.contains(part), "`{part}` is not in: {said}");
        }

        let error = error_after("live_mode_open = true\n", "");
        assert!(
            error.contains("legal") && error.contains("live_mode_open"),
            "{error}"
        );
        let error = error_after("live_mode_open = true", "live_mode_open = \"yes\"");
        assert_names(&error, "legal.live_mode_open", "yes");
    }

    /// LEG-004: the terms of service and the privacy notice name who offers
    /// the service and where that is reached: an email address, or a page
    /// that is read over HTTPS.
    #[test]
    fn the_operator_is_named_and_reached() {
        let operator = format!("operator = \"{}\"", testutil::OPERATOR);
        for blank in ["operator = \"\"", "operator = \"  \""] {
            let error = error_after(&operator, blank);
            assert!(error.contains("`legal.operator`"), "{error}");
        }

        let contact = format!("contact = \"{}\"", testutil::CONTACT);
        for wrong in [
            "",
            "ask the operator",
            "example.com",
            "http://example.com/contact",
            "ftp://example.com/contact",
            "https://someone:hunter2@example.com/contact",
            "https://",
        ] {
            let error = error_after(&contact, &format!("contact = \"{wrong}\""));
            assert!(error.contains("`legal.contact`"), "{wrong}: {error}");
            if !wrong.is_empty() {
                assert!(!error.contains(wrong), "{error}");
            }
        }

        let with = |contact_as_written: &str| {
            let text = testutil::config_text()
                .replace(&contact, &format!("contact = \"{contact_as_written}\""));
            Settings::parse(&text).unwrap().legal
        };
        let legal = with(" Legal@Example.com ");
        assert_eq!(legal.contact, "Legal@Example.com");
        assert_eq!(legal.contact_link(), "mailto:Legal@Example.com");
        let legal = with("https://example.com/contact");
        assert_eq!(legal.contact_link(), "https://example.com/contact");
        // The operator is written as the file writes it, without the room
        // around it.
        let text = testutil::config_text().replace(&operator, "operator = \" Ada Lovelace \"");
        assert_eq!(
            Settings::parse(&text).unwrap().legal.operator,
            "Ada Lovelace"
        );
    }

    /// SEC-008: the configuration file is kept out of source control, and
    /// the template is in it.
    #[test]
    fn the_configuration_file_is_kept_out_of_source_control() {
        let ignored = include_str!("../.gitignore");
        assert!(
            ignored.lines().any(|line| line.trim() == "/config.toml"),
            "{ignored}"
        );
        assert!(
            !ignored.lines().any(|line| line.contains("config.example")),
            "{ignored}"
        );
    }

    #[test]
    fn unknown_setting_is_rejected() {
        let error = error_after("[logging]", "[logging]\ncolour = true");
        assert!(error.contains("colour"), "{error}");

        let error = error_after("[logging]", "[colours]\nenabled = true\n\n[logging]");
        assert!(error.contains("colours"), "{error}");
    }

    #[test]
    fn missing_setting_is_named() {
        let error = error_after("listen = \"127.0.0.1:8080\"", "");
        assert!(
            error.contains("server") && error.contains("listen"),
            "{error}"
        );

        let error = error_after("ai_calls_days = 365", "");
        assert!(
            error.contains("retention") && error.contains("ai_calls_days"),
            "{error}"
        );

        let error = Settings::parse("[server]\nlisten = \"127.0.0.1:8080\"\n")
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("setting `server`: missing field"),
            "{error}"
        );

        let error = Settings::parse("").unwrap_err().to_string();
        assert_eq!(error, "missing field `server`");
    }

    /// MNT-003: the file has a section for each provider of the service,
    /// and for nothing else. Which providers there are is not written
    /// here: the settings are read by the list of the providers.
    #[test]
    fn every_provider_has_its_section_and_nothing_else_has_one() {
        let settings = testutil::settings();
        for provider in ProviderId::ALL {
            let section = settings.providers.get(provider);
            assert!(section.base_url.starts_with("https://"), "{provider}");
        }

        // Each section in its turn is taken out of the file.
        for provider in ProviderId::ALL {
            let text = testutil::config_text();
            let from = text.find(&format!("[providers.{provider}]")).unwrap();
            let after = from + text[from..].find("\n\n").unwrap();
            let without = format!("{}{}", &text[..from], &text[after..]);
            let error = Settings::parse(&without).unwrap_err().to_string();
            assert_eq!(
                error,
                format!("setting `providers`: missing field `{provider}`")
            );
        }

        let more = "[providers.hunter2]\nbase_url = \"https://example.com\"\n\
                    default_model = \"\"\n\n[catalog]";
        let error = error_after("[catalog]", more);
        assert!(error.starts_with("setting `providers"), "{error}");
        assert!(error.contains("unknown field"), "{error}");
        for provider in ProviderId::ALL {
            assert!(error.contains(&format!("`{provider}`")), "{error}");
        }
    }

    #[test]
    fn a_syntax_error_is_located() {
        let error = Settings::parse("[server]\nlisten = \n")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("not valid TOML at line 2"), "{error}");
    }

    #[test]
    fn a_syntax_error_does_not_repeat_the_value() {
        for broken in [
            "password = hunter2",
            "password = \"hunter2",
            "password = \"hunter2\" \"hunter2\"",
            "password = 'hunter2",
        ] {
            let error = error_after("password = \"change-me\"", broken);
            assert!(error.starts_with("not valid TOML at line"), "{error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
    }

    /// CAT-008: the file holds no key of a provider. A file from before,
    /// which still has one, is refused: the setting is named, and the key is
    /// not repeated.
    #[test]
    fn a_catalog_key_is_no_setting_of_the_file() {
        let model = "default_model = \"\"";
        let with_key = format!("catalog_api_key = \"hunter2-hunter2\"\n{model}");
        let error = error_after(model, &with_key);
        assert_eq!(
            error,
            "setting `providers.claude.catalog_api_key`: unknown field `catalog_api_key`, \
             expected `base_url` or `default_model`"
        );
    }

    #[test]
    fn errors_name_the_setting_but_never_its_value() {
        let error = error_after("default_model = \"\"", "default_model = 424242");
        assert_names(&error, "providers.claude.default_model", "424242");

        for address in [
            "ftp://hunter2@example.com",
            "https://me:hunter2@example.com",
        ] {
            let error = error_after("https://api.binance.com", address);
            assert_names(&error, "exchange.binance.spot_url", "hunter2");
        }

        let error = error_after("ssl_mode = \"prefer\"", "ssl_mode = \"hunter2\"");
        assert_names(&error, "database.ssl_mode", "hunter2");

        let error = error_after("port = 5432", "port = 424242");
        assert_names(&error, "database.port", "424242");
    }

    #[test]
    fn master_key_must_be_32_bytes_in_base64() {
        let key = BASE64_STANDARD.encode(testutil::MASTER_KEY);
        let line = format!("master_key = \"{key}\"");
        for (wrong, secret) in [
            // 31 and 33 bytes.
            (BASE64_STANDARD.encode([7; 31]), "BwcHBwcH"),
            (BASE64_STANDARD.encode([7; 33]), "BwcHBwcH"),
            // Not base64, and 32 characters instead of 32 bytes.
            ("hunter2!".to_owned(), "hunter2"),
            ("hunter2-hunter2-hunter2-hunter2-".to_owned(), "hunter2"),
            (String::new(), "\"\""),
        ] {
            let error = error_after(&line, &format!("master_key = \"{wrong}\""));
            assert_names(&error, "security.master_key", secret);
        }

        let error = error_after(&line, "master_key = 424242");
        assert_names(&error, "security.master_key", "424242");
    }

    /// KEY-010: the key that `master_key` replaces is empty unless the
    /// master key is being changed.
    #[test]
    fn previous_master_key_is_empty_or_another_key() {
        let empty = "previous_master_key = \"\"";
        let settings = testutil::settings();
        assert!(settings.security.previous_master_key.is_none());
        let blank = testutil::config_text().replace(empty, "previous_master_key = \"  \"");
        let settings = Settings::parse(&blank).unwrap();
        assert!(settings.security.previous_master_key.is_none());

        let other = BASE64_STANDARD.encode([9; 32]);
        let line = format!("previous_master_key = \"{other}\"");
        let settings = Settings::parse(&testutil::config_text().replace(empty, &line)).unwrap();
        let previous = settings.security.previous_master_key.as_ref().unwrap();
        assert_eq!(previous.expose(), &[9; 32]);
        assert_eq!(settings.security.master_key.expose(), &testutil::MASTER_KEY);
        // LOG-004: it is a secret like the key it stood for.
        let secrets = settings.secrets();
        assert_eq!(secrets.len(), 4);
        assert!(
            secrets.contains(&other.trim_end_matches('=').to_owned()),
            "{secrets:?}"
        );
        assert!(format!("{settings:?}").contains("Some(MasterKey(***))"));

        for (wrong, secret) in [
            (BASE64_STANDARD.encode([9; 31]), "CQkJCQkJ"),
            ("hunter2!".to_owned(), "hunter2"),
        ] {
            let error = error_after(empty, &format!("previous_master_key = \"{wrong}\""));
            assert_names(&error, "security.previous_master_key", secret);
        }
        // The same key twice is a file that was not finished.
        let same = BASE64_STANDARD.encode(testutil::MASTER_KEY);
        let error = error_after(empty, &format!("previous_master_key = \"{same}\""));
        assert_names(&error, "security.previous_master_key", &same);
        // It is a setting like every other: the file has to hold it.
        let error = error_after(empty, "");
        assert!(error.contains("previous_master_key"), "{error}");
    }

    #[test]
    fn secrets_are_redacted_in_debug_output() {
        let secret = Secret::new("hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(secret.expose(), "hunter2");

        let settings = testutil::settings();
        assert_eq!(
            format!("{:?}", settings.security.master_key),
            "MasterKey(***)"
        );
        let debug = format!("{settings:?}");
        assert!(debug.contains("MasterKey(***)"), "{debug}");
        assert!(!debug.contains("change-me"), "{debug}");
        assert!(!debug.contains("7, 7"), "{debug}");
    }

    /// LOG-002: levels and outputs are settings.
    #[test]
    fn logging_levels_are_level_names() {
        for level in ["error", "warn", "info", "debug", "trace", "INFO"] {
            let text = testutil::config_text()
                .replace("level = \"info\"", &format!("level = \"{level}\""));
            Settings::parse(&text).unwrap();
        }

        let error = error_after("level = \"info\"", "level = \"hunter2\"");
        assert_names(&error, "logging.level", "hunter2");
        let error = error_after("level = \"info\"", "level = 424242");
        assert_names(&error, "logging.level", "424242");

        // An override is named by its module path.
        let overrides = "[logging.overrides]";
        let error = error_after(overrides, "[logging.overrides]\nsqlx = \"hunter2\"");
        assert_names(&error, "logging.overrides.sqlx", "hunter2");
        let error = error_after(overrides, "[logging.overrides]\n\"\" = \"debug\"");
        assert_names(&error, "logging.overrides", "debug");
        let error = error_after(overrides, "");
        assert!(
            error.contains("logging") && error.contains("overrides"),
            "{error}"
        );

        let text = testutil::config_text().replace(
            overrides,
            "[logging.overrides]\nsqlx = \"warn\"\n\"ecnanib::scheduler\" = \"debug\"",
        );
        let logging = Settings::parse(&text).unwrap().logging;
        assert_eq!(logging.overrides["sqlx"].0, tracing::Level::WARN);
        assert_eq!(
            logging.overrides["ecnanib::scheduler"].0,
            tracing::Level::DEBUG
        );
    }

    /// LOG-002: console and rolling-file output, each with its settings.
    #[test]
    fn logging_outputs_are_checked() {
        let error = error_after("format = \"text\"", "format = \"hunter2\"");
        assert_names(&error, "logging.console.format", "hunter2");
        let error = error_after("format = \"json\"", "format = \"hunter2\"");
        assert_names(&error, "logging.file.format", "hunter2");
        let error = error_after("rotation = \"daily\"", "rotation = \"hunter2\"");
        assert_names(&error, "logging.file.rotation", "hunter2");
        let error = error_after("enabled = true", "enabled = \"hunter2\"");
        assert_names(&error, "logging.console.enabled", "hunter2");
        let error = error_after("directory = \"logs\"", "directory = \"\"");
        assert_names(&error, "logging.file.directory", "\"\"");
        let error = error_after("directory = \"logs\"", "directory = 424242");
        assert_names(&error, "logging.file.directory", "424242");
        for wrong in ["0", "-4242", "42.42", "\"4242\""] {
            let error = error_after("keep_files = 30", &format!("keep_files = {wrong}"));
            assert_names(&error, "logging.file.keep_files", "42");
        }

        // Either output may be off, but not both.
        let text = testutil::config_text();
        let console_off = text.replacen("enabled = true", "enabled = false", 1);
        assert!(
            !Settings::parse(&console_off)
                .unwrap()
                .logging
                .console
                .enabled
        );
        let both_off = text.replace("enabled = true", "enabled = false");
        let error = Settings::parse(&both_off).unwrap_err().to_string();
        assert_names(&error, "logging.console.enabled", "false");

        let text = text
            .replace("rotation = \"daily\"", "rotation = \"hourly\"")
            .replace("format = \"text\"", "format = \"json\"");
        let logging = Settings::parse(&text).unwrap().logging;
        assert_eq!(logging.file.rotation, Rotation::Hourly);
        assert_eq!(logging.console.format, LogFormat::Json);
    }

    /// LOG-004: the redaction knows every secret of the file.
    #[test]
    fn every_secret_of_the_file_is_listed() {
        let text = testutil::config_text()
            .replace("password = \"change-me\"", "password = \"database-secret\"");
        let secrets = Settings::parse(&text).unwrap().secrets();
        assert!(
            secrets.contains(&"database-secret".to_owned()),
            "{secrets:?}"
        );
        // 32 bytes of 7, in base64, as `openssl rand -base64 32` writes a key.
        let master_key = BASE64_STANDARD.encode(testutil::MASTER_KEY);
        assert!(master_key.ends_with('='));
        assert!(
            secrets.contains(&master_key.trim_end_matches('=').to_owned()),
            "{secrets:?}"
        );
        assert!(
            secrets.contains(&testutil::SIGN_UP_CODE.to_owned()),
            "{secrets:?}"
        );
        // One for each secret setting: the password, the key and the
        // sign-up code. The file holds no key of a provider (CAT-008).
        assert_eq!(secrets.len(), 3);
    }

    /// LOG-004, MNT-001: the list of the secrets is whole. With every
    /// secret of the file set, each is listed, and there are as many as the
    /// settings hold values of a secret type: a secret setting that is added
    /// and not listed fails here.
    #[test]
    fn every_secret_setting_is_among_the_secrets() {
        let previous = BASE64_STANDARD.encode([9; 32]);
        let text = testutil::config_text().replace(
            "previous_master_key = \"\"",
            &format!("previous_master_key = \"{previous}\""),
        );
        let settings = Settings::parse(&text).unwrap();
        let secrets = settings.secrets();
        let master_key = BASE64_STANDARD.encode(testutil::MASTER_KEY);
        for secret in [
            "change-me",
            testutil::SIGN_UP_CODE,
            master_key.trim_end_matches('='),
            previous.trim_end_matches('='),
        ] {
            assert!(secrets.contains(&secret.to_owned()), "{secrets:?}");
        }
        // Each once, and none of them empty.
        let different: HashSet<&String> = secrets.iter().collect();
        assert_eq!(different.len(), secrets.len(), "{secrets:?}");
        assert!(secrets.iter().all(|secret| !secret.trim().is_empty()));

        // As the settings are shown, a secret tells its type and no more.
        let shown = format!("{settings:?}");
        let held = shown.matches("Secret(***)").count() + shown.matches("MasterKey(***)").count();
        assert_eq!(secrets.len(), held, "{shown}");
        for secret in &secrets {
            assert!(!shown.contains(secret.as_str()), "{shown}");
        }
    }

    /// LOG-004, MNT-001: a secret cannot be written out by mistake. Neither
    /// type can be displayed or serialized: its value is reached through
    /// `expose` alone, and shown as `***`.
    #[test]
    fn a_secret_can_be_neither_displayed_nor_serialized() {
        // Whether a type implements a trait, as the compiler sees it: the
        // method of `Yes` is found first, where the type has the trait.
        macro_rules! implements {
            ($type:ty: $($bound:tt)+) => {{
                struct Probe<T>(std::marker::PhantomData<T>);
                // One of the two is not used, whichever the answer is.
                #[allow(dead_code)]
                trait No {
                    fn implements(&self) -> bool {
                        false
                    }
                }
                impl<T> No for &Probe<T> {}
                #[allow(dead_code)]
                trait Yes {
                    fn implements(&self) -> bool {
                        true
                    }
                }
                impl<T: $($bound)+> Yes for Probe<T> {}
                (&Probe::<$type>(std::marker::PhantomData)).implements()
            }};
        }
        // The probe tells one from the other.
        assert!(implements!(String: fmt::Display));
        assert!(implements!(String: serde::Serialize));
        assert!(!implements!(Vec<u8>: fmt::Display));
        assert!(implements!(Secret: fmt::Debug));
        assert!(implements!(MasterKey: fmt::Debug));

        assert!(!implements!(Secret: fmt::Display));
        assert!(!implements!(Secret: serde::Serialize));
        assert!(!implements!(MasterKey: fmt::Display));
        assert!(!implements!(MasterKey: serde::Serialize));
        // The settings that hold them are not serialized either.
        assert!(!implements!(Settings: serde::Serialize));
        assert!(!implements!(ProviderSettings: serde::Serialize));
        assert!(!implements!(crate::exchange::ApiKeys: serde::Serialize));
        assert!(!implements!(crate::exchange::ApiKeys: fmt::Display));
    }

    #[test]
    fn administrators_are_email_addresses() {
        let line = "emails = [\"admin@example.com\"]";
        let error = error_after(line, "emails = []");
        assert_names(&error, "administrators.emails", "[]");

        for wrong in [
            "hunter2",
            "hunter2@",
            "@hunter2",
            "hun ter2@example.com",
            "a@hunter2@b",
        ] {
            let error = error_after(line, &format!("emails = [\"ok@example.com\", \"{wrong}\"]"));
            assert_names(&error, "administrators.emails[1]", "hunter2");
        }

        // The same account, whatever the case.
        let error = error_after(
            line,
            "emails = [\"Admin@Example.com\", \"other@example.com\", \" admin@example.com\"]",
        );
        assert_names(&error, "administrators.emails[2]", "admin@");

        let error = error_after(line, "emails = [424242]");
        assert_names(&error, "administrators.emails[0]", "424242");

        let text = testutil::config_text().replace(line, "emails = [\" Admin@Example.COM \"]");
        let settings = Settings::parse(&text).unwrap();
        assert_eq!(settings.administrators.emails, ["admin@example.com"]);
        assert!(settings.administrators.lists("admin@example.com"));
        assert!(!settings.administrators.lists("other@example.com"));
    }

    /// ACC-006: an address takes the role with a code that cannot be guessed.
    #[test]
    fn the_sign_up_code_is_at_least_20_characters() {
        let line = format!("sign_up_code = \"{}\"", testutil::SIGN_UP_CODE);
        for wrong in [
            "",
            "hunter2",
            "hunter2-hunter2-19c",
            "  hunter2-hunter2-19c   ",
        ] {
            let error = error_after(&line, &format!("sign_up_code = \"{wrong}\""));
            assert_names(&error, "administrators.sign_up_code", "hunter2");
        }
        let error = error_after(&line, "sign_up_code = 424242");
        assert_names(&error, "administrators.sign_up_code", "424242");
        let error = error_after(&line, "");
        assert!(
            error.contains("administrators") && error.contains("sign_up_code"),
            "{error}"
        );

        let text =
            testutil::config_text().replace(&line, "sign_up_code = \"hunter2-hunter2-20ch\"");
        Settings::parse(&text).unwrap();
    }

    #[test]
    fn outbound_addresses_are_ip_addresses() {
        let line = "outbound_ips = [\"203.0.113.10\"]";
        let error = error_after(line, "outbound_ips = []");
        assert_names(&error, "server.outbound_ips", "[]");

        let error = error_after(line, "outbound_ips = [\"203.0.113.10\", \"hunter2\"]");
        assert_names(&error, "server.outbound_ips[1]", "hunter2");

        let error = error_after(line, "outbound_ips = [\"203.0.113.10\", \"203.0.113.10\"]");
        assert_names(&error, "server.outbound_ips[1]", "203.0");

        let text = testutil::config_text()
            .replace(line, "outbound_ips = [\"203.0.113.10\", \"2001:db8::10\"]");
        assert_eq!(Settings::parse(&text).unwrap().server.outbound_ips.len(), 2);
    }

    /// SEC-001: the service speaks plain HTTP, so it listens on its own host
    /// only. What reaches it from a network comes through the proxy that
    /// terminates TLS.
    #[test]
    fn the_service_listens_on_its_own_host_only() {
        let line = "listen = \"127.0.0.1:8080\"";
        for elsewhere in [
            "0.0.0.0:8080",
            "192.168.1.20:8080",
            "203.0.113.10:443",
            "[::]:8080",
            "[2001:db8::10]:8080",
        ] {
            let error = error_after(line, &format!("listen = \"{elsewhere}\""));
            assert_names(&error, "server.listen", elsewhere);
            assert!(error.contains("loopback"), "{error}");
        }
        for own in ["127.0.0.1:80", "127.0.0.2:8080", "[::1]:8080"] {
            let text = testutil::config_text().replace(line, &format!("listen = \"{own}\""));
            let settings = Settings::parse(&text).unwrap();
            assert!(settings.server.listen.ip().is_loopback(), "{own}");
        }
    }

    /// SEC-001: what is sent to the exchange and to a provider is encrypted
    /// in transit. An address of another scheme is no address.
    #[test]
    fn the_exchange_and_the_providers_are_reached_over_https_only() {
        for (address, setting) in [
            ("https://api.binance.com", "exchange.binance.spot_url"),
            ("https://fapi.binance.com", "exchange.binance.futures_url"),
            ("https://api.anthropic.com", "providers.claude.base_url"),
            (
                "https://generativelanguage.googleapis.com",
                "providers.gemini.base_url",
            ),
            ("https://api.openai.com", "providers.gpt.base_url"),
            ("https://api.grok.com", "providers.grok.base_url"),
        ] {
            let plain = address.replacen("https://", "http://", 1);
            let error = error_after(address, &plain);
            assert_names(&error, setting, &plain);
            assert!(error.contains("expected an https URL"), "{error}");

            for other in ["ws://example.com", "example.com", ""] {
                let error = error_after(address, other);
                assert!(error.contains(&format!("`{setting}`")), "{error}");
            }
        }
        // So is what the market data of the pages is streamed over.
        for (address, setting) in [
            (
                "wss://stream.binance.com:9443",
                "exchange.binance.spot_stream_url",
            ),
            (
                "wss://fstream.binance.com/public",
                "exchange.binance.futures_public_stream_url",
            ),
            (
                "wss://fstream.binance.com/market",
                "exchange.binance.futures_market_stream_url",
            ),
        ] {
            let plain = address.replacen("wss://", "ws://", 1);
            let error = error_after(address, &plain);
            assert_names(&error, setting, &plain);
            assert!(error.contains("expected a wss URL"), "{error}");

            for other in ["https://example.com", "wss://me:pw@example.com", ""] {
                let error = error_after(address, other);
                assert!(error.contains(&format!("`{setting}`")), "{error}");
            }
        }
    }

    #[test]
    fn durations_and_counts_are_whole_and_positive() {
        for (line, key, setting) in [
            (
                "shutdown_grace_seconds = 30",
                "shutdown_grace_seconds",
                "server.shutdown_grace_seconds",
            ),
            (
                "timeout_seconds = 30",
                "timeout_seconds",
                "http.timeout_seconds",
            ),
            (
                "sync_interval_hours = 24",
                "sync_interval_hours",
                "catalog.sync_interval_hours",
            ),
            ("15m = 180", "15m", "decision.deadline_seconds.15m"),
            (
                "call_timeout_seconds = 60",
                "call_timeout_seconds",
                "decision.call_timeout_seconds",
            ),
            (
                "min_scored_decisions = 30",
                "min_scored_decisions",
                "team.min_scored_decisions",
            ),
            (
                "horizon_candles = 4",
                "horizon_candles",
                "experience.horizon_candles",
            ),
            ("min_sample = 30", "min_sample", "experience.min_sample"),
            (
                "summary_decisions = 50",
                "summary_decisions",
                "experience.summary_decisions",
            ),
            (
                "prompt_trades = 5",
                "prompt_trades",
                "experience.prompt_trades",
            ),
            (
                "agents_per_user = 10",
                "agents_per_user",
                "limits.agents_per_user",
            ),
            (
                "snapshots_days = 30",
                "snapshots_days",
                "retention.snapshots_days",
            ),
            (
                "deleted_accounts_days = 30",
                "deleted_accounts_days",
                "retention.deleted_accounts_days",
            ),
            ("session_days = 30", "session_days", "accounts.session_days"),
            (
                "lockout_failures = 5",
                "lockout_failures",
                "accounts.lockout_failures",
            ),
            (
                "lockout_minutes = 15",
                "lockout_minutes",
                "accounts.lockout_minutes",
            ),
            (
                "window_minutes = 15",
                "window_minutes",
                "accounts.rate_limits.window_minutes",
            ),
            ("sign_in = 30", "sign_in", "accounts.rate_limits.sign_in"),
            ("sign_up = 5", "sign_up", "accounts.rate_limits.sign_up"),
            (
                "password_reset = 10",
                "password_reset",
                "accounts.rate_limits.password_reset",
            ),
            (
                "max_connections = 20",
                "max_connections",
                "database.max_connections",
            ),
            (
                "key_calls_per_minute = 60",
                "key_calls_per_minute",
                "decision.key_calls_per_minute",
            ),
            (
                "running_agents = 250",
                "running_agents",
                "limits.running_agents",
            ),
        ] {
            for wrong in ["0", "-4242", "42.42", "\"4242\""] {
                let error = error_after(line, &format!("{key} = {wrong}"));
                assert_names(&error, setting, "42");
            }
        }

        // Both timeouts of a section are checked, not only the first.
        let error = error_after(
            "connect_timeout_seconds = 10",
            "connect_timeout_seconds = 0",
        );
        assert_names(&error, "database.connect_timeout_seconds", " 0");
        let error = error_after("connect_timeout_seconds = 5", "connect_timeout_seconds = 0");
        assert_names(&error, "http.connect_timeout_seconds", " 0");
    }

    #[test]
    fn a_cycle_deadline_is_shorter_than_its_candle() {
        let error = error_after("15m = 180", "15m = 900");
        assert_names(&error, "decision.deadline_seconds.15m", "900");

        let error = error_after("1D = 300", "1D = 86400");
        assert_names(&error, "decision.deadline_seconds.1D", "86400");

        let text = testutil::config_text().replace("15m = 180", "15m = 899");
        Settings::parse(&text).unwrap();
    }

    /// DXP-002: the evaluation horizon is one request of candles at most,
    /// and the move that counts is no less than none.
    #[test]
    fn the_scoring_of_a_stance_stays_within_its_range() {
        let error = error_after("horizon_candles = 4", "horizon_candles = 101");
        assert_names(&error, "experience.horizon_candles", "101");
        let error = error_after("min_move_atr = 0.5", "min_move_atr = -0.25");
        assert_names(&error, "experience.min_move_atr", "0.25");
        let error = error_after("min_move_atr = 0.5", "min_move_atr = \"half\"");
        assert_names(&error, "experience.min_move_atr", "half");

        // Any move counts, and the longest horizon.
        let text = testutil::config_text()
            .replace("horizon_candles = 4", "horizon_candles = 100")
            .replace("min_move_atr = 0.5", "min_move_atr = 0");
        let experience = Settings::parse(&text).unwrap().experience;
        assert_eq!(experience.horizon_candles.get(), 100);
        assert_eq!(experience.min_move_atr, Decimal::ZERO);
    }

    /// TPX-005: the part of the distance to a take-profit that makes a near
    /// miss is a percentage above 0, and no more than the whole distance.
    #[test]
    fn the_near_miss_share_is_a_part_of_the_distance() {
        let set = "near_miss_percent = 80";
        for wrong in ["0", "-42.5", "100.5", "4242"] {
            let error = error_after(set, &format!("near_miss_percent = {wrong}"));
            assert_names(&error, "experience.near_miss_percent", "42");
        }
        let error = error_after(set, "near_miss_percent = \"most\"");
        assert_names(&error, "experience.near_miss_percent", "most");
        let error = error_after(set, "");
        assert!(error.contains("near_miss_percent"), "{error}");

        // Any part of it, as the file writes it, and all of it.
        for (written, taken) in [("0.5", "0.5"), ("62.5", "62.5"), ("100", "100")] {
            let to = format!("near_miss_percent = {written}");
            let text = testutil::config_text().replace(set, &to);
            let experience = Settings::parse(&text).unwrap().experience;
            assert_eq!(experience.near_miss_percent, taken.parse().unwrap());
        }
    }

    /// ACX-003: a decisive move is a multiple of the volatility measure above
    /// 0. ACX-009: the time of an early close by a decision is a bounded
    /// number of candles.
    #[test]
    fn the_measuring_of_an_action_stays_within_its_range() {
        let set = "decisive_move_atr = 1";
        for wrong in ["0", "-42.5", "-4242"] {
            let error = error_after(set, &format!("decisive_move_atr = {wrong}"));
            assert_names(&error, "experience.decisive_move_atr", "42");
        }
        let error = error_after(set, "decisive_move_atr = \"far\"");
        assert_names(&error, "experience.decisive_move_atr", "far");
        let error = error_after(set, "");
        assert!(error.contains("decisive_move_atr"), "{error}");
        // Any multiple, as the file writes it.
        for (written, taken) in [("0.25", "0.25"), ("1.5", "1.5"), ("3", "3")] {
            let to = format!("decisive_move_atr = {written}");
            let text = testutil::config_text().replace(set, &to);
            let experience = Settings::parse(&text).unwrap().experience;
            assert_eq!(experience.decisive_move_atr, taken.parse().unwrap());
        }

        let set = "early_close_candles = 2";
        let error = error_after(set, "early_close_candles = 101");
        assert_names(&error, "experience.early_close_candles", "101");
        for wrong in ["0", "-4242", "42.42", "\"4242\""] {
            let error = error_after(set, &format!("early_close_candles = {wrong}"));
            assert_names(&error, "experience.early_close_candles", "42");
        }
        let error = error_after(set, "");
        assert!(error.contains("early_close_candles"), "{error}");
        let text = testutil::config_text().replace(set, "early_close_candles = 100");
        let experience = Settings::parse(&text).unwrap().experience;
        assert_eq!(experience.early_close_candles.get(), 100);
    }

    /// TXP-005: a prompt tells a bounded number of trades. TXP-002: the
    /// assets that count as US dollars are named, each once, as the exchange
    /// writes them.
    #[test]
    fn the_trades_of_a_prompt_and_the_dollar_assets_are_checked() {
        let error = error_after("prompt_trades = 5", "prompt_trades = 21");
        assert_names(&error, "experience.prompt_trades", "21");
        let error = error_after("prompt_trades = 5", "prompt_trades = 0");
        assert_names(&error, "experience.prompt_trades", "= 0");
        let text = testutil::config_text().replace("prompt_trades = 5", "prompt_trades = 20");
        let experience = Settings::parse(&text).unwrap().experience;
        assert_eq!(experience.prompt_trades.get(), 20);

        let line = "usd_quote_assets = [\"USDT\", \"USDC\", \"FDUSD\"]";
        let error = error_after(line, "usd_quote_assets = []");
        assert_names(&error, "experience.usd_quote_assets", "[]");
        let error = error_after(line, "usd_quote_assets = [\"USDT\", \"USDC\", \"USDT\"]");
        assert_names(&error, "experience.usd_quote_assets[2]", "USDT");
        for written in ["usdt", "US DT", "", "USD-T", "ABCDEFGHIJKLMNOPQRSTU"] {
            let to = format!("usd_quote_assets = [\"USDC\", \"{written}\"]");
            let error = error_after(line, &to);
            assert!(
                error.contains("`experience.usd_quote_assets[1]`"),
                "{written}: {error}"
            );
            assert!(written.is_empty() || !error.contains(&format!("\"{written}\"")));
        }

        let text = testutil::config_text().replace(line, "usd_quote_assets = [\"USD1\"]");
        let experience = Settings::parse(&text).unwrap().experience;
        assert!(experience.counts_as_dollars("USD1"));
        assert!(!experience.counts_as_dollars("USDT"));
        assert!(!experience.counts_as_dollars("usd1"));
        assert!(testutil::settings().experience.counts_as_dollars("FDUSD"));
        assert!(!testutil::settings().experience.counts_as_dollars("BTC"));
    }

    /// ENX-004, ENX-007: the follow-up window and the time of an early
    /// stop-out are bounded numbers of candles. ENX-002: an entry is
    /// measured from candles shorter than those of its agent.
    #[test]
    fn the_measuring_of_an_entry_stays_within_its_range() {
        for (key, set, setting) in [
            (
                "follow_up_candles",
                "follow_up_candles = 12",
                "experience.follow_up_candles",
            ),
            (
                "early_stop_candles",
                "early_stop_candles = 2",
                "experience.early_stop_candles",
            ),
        ] {
            let error = error_after(set, &format!("{key} = 101"));
            assert_names(&error, setting, "101");
            for wrong in ["0", "-4242", "42.42", "\"4242\""] {
                let error = error_after(set, &format!("{key} = {wrong}"));
                assert_names(&error, setting, "42");
            }
            let text = testutil::config_text().replace(set, &format!("{key} = 100"));
            Settings::parse(&text).unwrap();
        }

        // The candles of the agent itself, longer ones, and a length that
        // the exchange has none of.
        for (line, to, setting) in [
            (
                "15m = \"1m\"",
                "15m = \"15m\"",
                "experience.measure_interval.15m",
            ),
            (
                "1H = \"1m\"",
                "1H = \"4H\"",
                "experience.measure_interval.1H",
            ),
            (
                "4H = \"15m\"",
                "4H = \"1W\"",
                "experience.measure_interval.4H",
            ),
            (
                "1D = \"15m\"",
                "1D = \"5m\"",
                "experience.measure_interval.1D",
            ),
            ("1D = \"15m\"", "1D = 15", "experience.measure_interval.1D"),
        ] {
            let error = error_after(line, to);
            assert!(error.contains(setting), "{error}");
        }

        // Any shorter candle that the exchange has will do.
        let text = testutil::config_text()
            .replace("1H = \"1m\"", "1H = \"15m\"")
            .replace("1D = \"15m\"", "1D = \"4H\"");
        let measured = Settings::parse(&text).unwrap().experience.measure_interval;
        assert_eq!(measured.get(Timeframe::M15), Interval::M1);
        assert_eq!(measured.get(Timeframe::H1), Interval::M15);
        assert_eq!(measured.get(Timeframe::H4), Interval::M15);
        assert_eq!(measured.get(Timeframe::D1), Interval::H4);
    }

    #[test]
    fn each_provider_takes_exactly_one_initial_role() {
        let error = error_after("strategist = \"gpt\"", "strategist = \"gemini\"");
        assert_names(&error, "initial_roles.strategist", "gemini");

        let error = error_after("risk_reviewer = \"claude\"", "risk_reviewer = \"hunter2\"");
        assert_names(&error, "initial_roles.risk_reviewer", "hunter2");
        assert!(error.contains("claude"), "{error}");

        // Any assignment of the four providers to the four roles is valid.
        let text = testutil::config_text()
            .replace("strategist = \"gpt\"", "strategist = \"claude\"")
            .replace("risk_reviewer = \"claude\"", "risk_reviewer = \"gpt\"");
        let roles = Settings::parse(&text).unwrap().initial_roles;
        assert_eq!(roles.strategist, ProviderId::Claude);
        assert_eq!(roles.risk_reviewer, ProviderId::Gpt);
    }

    #[test]
    fn risk_defaults_stay_within_their_limits() {
        for (line, wrong, setting, value) in [
            (
                "risk_per_trade_percent = { default = 2.0, max = 5.0 }",
                "risk_per_trade_percent = { default = 7.25, max = 5.0 }",
                "risk.risk_per_trade_percent.default",
                "7.25",
            ),
            (
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 42, max = 10 }",
                "risk.leverage.default",
                "42",
            ),
            (
                "daily_loss_percent = { default = 6.0, max = 15.0 }",
                "daily_loss_percent = { default = 42.5, max = 15.0 }",
                "risk.daily_loss_percent.default",
                "42.5",
            ),
            (
                "max_drawdown_percent = { default = 25.0, max = 50.0 }",
                "max_drawdown_percent = { default = 72.5, max = 50.0 }",
                "risk.max_drawdown_percent.default",
                "72.5",
            ),
            (
                "min_reward_to_risk = { default = 1.2, min = 1.0 }",
                "min_reward_to_risk = { default = 0.75, min = 1.0 }",
                "risk.min_reward_to_risk.default",
                "0.75",
            ),
            (
                "min_confidence = { default = 0.55, min = 0.50 }",
                "min_confidence = { default = 0.42, min = 0.50 }",
                "risk.min_confidence.default",
                "0.42",
            ),
        ] {
            let error = error_after(line, wrong);
            assert_names(&error, setting, value);
        }

        // A default may sit exactly on its limit.
        let text = testutil::config_text()
            .replace(
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 10, max = 10 }",
            )
            .replace(
                "min_confidence = { default = 0.55, min = 0.50 }",
                "min_confidence = { default = 0.5, min = 0.5 }",
            );
        Settings::parse(&text).unwrap();
    }

    #[test]
    fn risk_values_stay_within_their_range() {
        for (line, wrong, setting, value) in [
            (
                "risk_per_trade_percent = { default = 2.0, max = 5.0 }",
                "risk_per_trade_percent = { default = 2.0, max = 142.5 }",
                "risk.risk_per_trade_percent.max",
                "142.5",
            ),
            (
                "risk_per_trade_percent = { default = 2.0, max = 5.0 }",
                "risk_per_trade_percent = { default = 0.0, max = 5.0 }",
                "risk.risk_per_trade_percent.default",
                "0.0",
            ),
            (
                "daily_loss_percent = { default = 6.0, max = 15.0 }",
                "daily_loss_percent = { default = -6.25, max = 15.0 }",
                "risk.daily_loss_percent.default",
                "6.25",
            ),
            (
                "max_drawdown_percent = { default = 25.0, max = 50.0 }",
                "max_drawdown_percent = { default = 25.0, max = nan }",
                "risk.max_drawdown_percent.max",
                "nan",
            ),
            (
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 0, max = 10 }",
                "risk.leverage.default",
                " 0",
            ),
            (
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 5, max = 12.5 }",
                "risk.leverage.max",
                "12.5",
            ),
            (
                "min_reward_to_risk = { default = 1.2, min = 1.0 }",
                "min_reward_to_risk = { default = inf, min = 1.0 }",
                "risk.min_reward_to_risk.default",
                "inf",
            ),
            (
                "min_reward_to_risk = { default = 1.2, min = 1.0 }",
                "min_reward_to_risk = { default = 1.2, min = -0.25 }",
                "risk.min_reward_to_risk.min",
                "0.25",
            ),
            (
                "min_confidence = { default = 0.55, min = 0.50 }",
                "min_confidence = { default = 1.25, min = 0.50 }",
                "risk.min_confidence.default",
                "1.25",
            ),
            (
                "min_confidence = { default = 0.55, min = 0.50 }",
                "min_confidence = { default = 0.55, min = 0.50, max = 0.9 }",
                "risk.min_confidence.max",
                "0.9",
            ),
        ] {
            let error = error_after(line, wrong);
            assert_names(&error, setting, value);
        }

        // A whole number is a valid percentage.
        let text = testutil::config_text().replace(
            "risk_per_trade_percent = { default = 2.0, max = 5.0 }",
            "risk_per_trade_percent = { default = 2, max = 5 }",
        );
        Settings::parse(&text).unwrap();
    }

    #[test]
    fn running_agents_do_not_exceed_agents() {
        let error = error_after(
            "running_agents_per_user = 5",
            "running_agents_per_user = 42",
        );
        assert_names(&error, "limits.running_agents_per_user", "42");

        let text = testutil::config_text().replace(
            "running_agents_per_user = 5",
            "running_agents_per_user = 10",
        );
        Settings::parse(&text).unwrap();
    }

    /// PRF-005: the service carries no fewer running agents than one
    /// account may have.
    #[test]
    fn the_service_carries_what_one_account_may_run() {
        let error = error_after("running_agents = 250", "running_agents = 4");
        assert_names(&error, "limits.running_agents", " 4");
        assert!(
            error.contains("`limits.running_agents_per_user`"),
            "{error}"
        );

        let text = testutil::config_text().replace("running_agents = 250", "running_agents = 5");
        assert_eq!(
            Settings::parse(&text).unwrap().limits.running_agents.get(),
            5
        );
        let error = error_after("running_agents = 250", "");
        assert!(
            error.contains("limits") && error.contains("running_agents"),
            "{error}"
        );
    }

    /// SVC-004: the file has one set of limits. It can hold no other limit,
    /// for a kind of user or for a plan.
    #[test]
    fn fair_use_limits_are_the_same_for_every_user() {
        let error = error_after(
            "agents_per_user = 10",
            "agents_per_user = 10\nagents_per_supporter = 4242",
        );
        assert_names(&error, "limits.agents_per_supporter", "4242");

        let error = error_after(
            "[retention]",
            "[limits.supporter]\nagents_per_user = 4242\n\n[retention]",
        );
        assert_names(&error, "limits.supporter", "4242");
    }

    #[test]
    fn base_url_loses_its_trailing_slash() {
        let text =
            testutil::config_text().replace("https://api.openai.com", "https://api.openai.com/");
        let settings = Settings::parse(&text).unwrap();
        assert_eq!(
            settings.providers.get(ProviderId::Gpt).base_url,
            "https://api.openai.com"
        );
    }

    #[test]
    fn conflicting_variables_are_detected() {
        assert_eq!(conflicting_variable(|_| false), None);
        for name in CONFLICTING_ENVIRONMENT {
            assert_eq!(conflicting_variable(|set| set == name), Some(name));
        }
        // Overridden where the dependency is set up, so harmless.
        for name in [
            "PGPASSWORD",
            "HTTPS_PROXY",
            "TOKIO_WORKER_THREADS",
            "NO_COLOR",
        ] {
            assert_eq!(conflicting_variable(|set| set == name), None);
        }
    }

    #[cfg(unix)]
    mod file_access {
        use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

        use super::*;

        #[test]
        fn only_the_owner_may_have_access() {
            for mode in [0o600, 0o400, 0o700, 0o100600] {
                assert!(!is_open_to_others(mode), "{mode:o}");
            }
            for mode in [0o640, 0o604, 0o644, 0o660, 0o602, 0o601, 0o666, 0o100644] {
                assert!(is_open_to_others(mode), "{mode:o}");
            }
        }

        /// A file with valid settings and the given mode.
        fn file(name: &str, mode: u32) -> PathBuf {
            let path = std::env::temp_dir()
                .join(format!("ecnanib-test-{}-{name}.toml", std::process::id()));
            fs::write(&path, testutil::config_text()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        }

        #[test]
        fn a_file_only_its_owner_can_read_is_loaded() {
            let path = file("private", 0o600);
            let loaded = Settings::load(&path);
            fs::remove_file(&path).unwrap();
            loaded.unwrap();
        }

        #[test]
        fn a_file_others_can_read_is_refused_unread() {
            let path = file("shared", 0o644);
            // Not even valid TOML: the refusal comes before the file is read.
            fs::write(&path, "password = hunter2").unwrap();
            let loaded = Settings::load(&path);
            fs::remove_file(&path).unwrap();
            let error = format!("{:#}", loaded.unwrap_err());
            assert!(error.contains("chmod 600"), "{error}");
            assert!(error.contains(path.to_str().unwrap()), "{error}");
            assert!(!error.contains("hunter2"), "{error}");
        }

        #[test]
        fn a_missing_file_is_named() {
            let path = std::env::temp_dir().join("ecnanib-test-missing.toml");
            let error = format!("{:#}", Settings::load(&path).unwrap_err());
            assert!(
                error.starts_with("cannot read configuration file"),
                "{error}"
            );
            assert!(error.contains(path.to_str().unwrap()), "{error}");
        }
    }
}
