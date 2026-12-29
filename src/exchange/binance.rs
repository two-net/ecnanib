//! Binance adapter: Spot and USDⓈ-margined perpetual Futures (EXC-001).
//!
//! Everything that is specific to Binance is here and in the modules below:
//! its addresses, how a request is signed, what its answers look like and
//! what its error codes mean. The rest of the service sees the
//! [`Exchange`] contract.
//!
//! - **What it reads without a key** (EXC-002): candles, prices, funding,
//!   what each market lists with its trading rules (EXC-003), and whether a
//!   market is open (EXC-012). What a page shows as it moves is streamed, in
//!   [`stream`].
//! - **What it does with the keys of one user** (EXC-002): orders, in
//!   [`spot`] and [`futures`], each with the client identifier that the
//!   service gave it (EXC-005).
//! - **How much it sends** (EXC-009): every request passes the gate of its
//!   host, in [`limits`].
//!
//! It sends no request that withdraws or transfers funds, and none that
//! changes the position mode of an account (RSK-009, EXC-006). A test holds
//! the list of what it calls.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{Method, StatusCode, header::HeaderValue};
use sea_orm::prelude::Decimal;
use serde::{Deserialize, de::DeserializeOwned};
use sha2::Sha256;
use tokio::sync::{mpsc, watch};

use self::{
    limits::{Class, Gate},
    stream::{Depth, Streams, Traded},
};
use super::{
    ApiKeys, Candle, Exchange, ExchangeError, Feed, Fill, Funding, FundingEvent, Holding, Interval,
    KeyPermissions, Listing, MarketTrade, MarketType, NewOrder, News, OrderBook, OrderRef,
    OrderState, Pair, Protected, Protection, RequestStanding, Ticker, TradingRules,
};
use crate::{
    config::{BinanceSettings, Secret},
    db::entity::order::State,
};

mod futures;
mod limits;
mod spot;
mod stream;

/// The most candles that one request returns on both markets.
const MOST_CANDLES: u32 = 1000;

/// The header that carries the API key of a signed request.
const API_KEY_HEADER: &str = "X-MBX-APIKEY";

/// How long after its timestamp Binance still accepts a signed request, in
/// milliseconds. The value Binance recommends.
const RECV_WINDOW_MS: u32 = 5_000;

/// The weight that a host is taken to allow in a minute until it has
/// published its own (EXC-009): less than Binance has published for either
/// market.
const ASSUMED_WEIGHT_LIMIT: u32 = 1200;

/// For how long the list of the Futures market is kept: one answer holds
/// every pair, so that the agents of a candle close share it.
const LISTED_FOR: Duration = Duration::from_secs(60);

/// Most rows that one request returns of fills, fundings and income.
const MOST_ROWS: usize = 1000;

pub struct Binance {
    spot_url: String,
    futures_url: String,
    http: reqwest::Client,
    spot_gate: Gate,
    futures_gate: Gate,
    /// What the Futures market lists, and when that was read.
    futures_listed: tokio::sync::Mutex<Option<(Instant, Listed)>>,
    streams: Streams,
}

/// The perpetual contracts of the Futures market, by pair.
type Listed = Arc<HashMap<String, Listing>>;

/// A request that Binance answered with an error of its own, or that got no
/// answer that tells.
#[derive(Debug)]
enum Failed {
    /// In the words of the contract already: the key, the clock, a limit,
    /// an outage, an answer that is not as documented.
    Error(ExchangeError),
    /// Binance took the request and said no, with a code and a message.
    Answered { code: i64, message: String },
}

impl Failed {
    /// For a request where no code of Binance means anything of its own.
    fn into_error(self) -> ExchangeError {
        match self {
            Self::Error(error) => error,
            Self::Answered { code, .. } => {
                ExchangeError::InvalidResponse(format!("the exchange answered with code {code}"))
            }
        }
    }

    /// For a request that places or changes something: Binance declined it,
    /// and nothing was placed or changed.
    fn into_refusal(self) -> ExchangeError {
        match self {
            Self::Error(error) => error,
            Self::Answered { code, message } => ExchangeError::Refused(refusal(code, &message)),
        }
    }

    /// Whether Binance answered with one of `codes`.
    fn is(&self, codes: &[i64]) -> bool {
        matches!(self, Self::Answered { code, .. } if codes.contains(code))
    }
}

impl From<ExchangeError> for Failed {
    fn from(error: ExchangeError) -> Self {
        Self::Error(error)
    }
}

/// -2013: Binance has no such order. -2011: it has none to cancel, as the
/// order is unknown or has ended.
const NO_SUCH_ORDER: [i64; 2] = [-2013, -2011];

/// Why Binance declined an order, in the service's own words. Its own are
/// not passed on: a code that is not known here is named by its number.
fn refusal(code: i64, message: &str) -> String {
    let known = match code {
        -2018 | -2019 => "the account has not enough balance or margin",
        -4164 => "the order is worth less than the exchange accepts",
        -2021 => "the order would trigger at once",
        -2022 => "an order that can only reduce a position found none to reduce",
        -4061 => "the account is not in one-way position mode",
        -4003 | -4014 | -4023 | -1111 => "the order is not on the steps of the exchange",
        -4131 => "the market has no price near enough for the order",
        -4046 => "the margin of the pair is isolated already",
        -4047 | -4048 => {
            "the margin of the pair cannot be changed while it has orders or a position"
        }
        // Named for the position mode, which the service never sets. Binance
        // answers it as well where the margin or the leverage of a pair is
        // set while a conditional order rests on the pair.
        -4067 => {
            "the pair has orders on the exchange, and its margin and leverage cannot be set \
             while they rest"
        }
        -4116 => "the exchange has an order with this identifier",
        _ if message.contains("insufficient balance") => "the account has not enough balance",
        _ if message.contains("would trigger immediately") => "the order would trigger at once",
        _ if message.contains("Duplicate order") => {
            "the exchange has an order with this identifier"
        }
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    // Spot names the rule that an order breaks.
    let rule = message.strip_prefix("Filter failure: ").unwrap_or_default();
    let named = !rule.is_empty()
        && rule.len() <= 40
        && rule.chars().all(|c| c.is_ascii_uppercase() || c == '_');
    if named {
        format!("the order breaks the exchange's rule {rule}")
    } else {
        format!("code {code}")
    }
}

/// Whether Binance declined an order because it has one with the same
/// client identifier already.
fn is_duplicate(failed: &Failed) -> bool {
    match failed {
        Failed::Answered { code, message } => *code == -4116 || message.contains("Duplicate order"),
        Failed::Error(_) => false,
    }
}

/// A value as it stands in a query. Binance signs and reads what is
/// percent-encoded.
fn encoded(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                text.push(char::from(byte));
            }
            _ => text.push_str(&format!("%{byte:02X}")),
        }
    }
    text
}

/// A number as Binance takes one: plain decimal text.
fn written(number: Decimal) -> String {
    number.normalize().to_string()
}

impl Binance {
    pub fn new(settings: &BinanceSettings, http: reqwest::Client) -> Self {
        Self {
            spot_url: settings.spot_url.clone(),
            futures_url: settings.futures_url.clone(),
            http,
            spot_gate: Gate::new("spot", ASSUMED_WEIGHT_LIMIT),
            futures_gate: Gate::new("futures", ASSUMED_WEIGHT_LIMIT),
            futures_listed: tokio::sync::Mutex::new(None),
            streams: Streams::new(settings),
        }
    }

    /// The address of the host of `market`, and the gate before it.
    fn host(&self, market: MarketType) -> (&str, &Gate) {
        match market {
            MarketType::Spot => (&self.spot_url, &self.spot_gate),
            MarketType::Futures => (&self.futures_url, &self.futures_gate),
        }
    }

    /// Sends a request to the host of `market` when its gate lets it
    /// (EXC-009), and tells the gate what came back.
    ///
    /// `request` makes the request when its turn has come, and not before:
    /// a signed request says when it was made, and Binance refuses one that
    /// is older than [`RECV_WINDOW_MS`]. At a candle close a request may
    /// wait in line for longer than that (PRF-003).
    async fn send(
        &self,
        market: MarketType,
        class: Class,
        weight: u32,
        request: impl FnOnce() -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ExchangeError> {
        let (_, gate) = self.host(market);
        let turn = gate.admit(class, weight).await?;
        // A request that gets no answer ends its turn without one, and the
        // gate counts it as sent.
        let response = request().send().await.map_err(transport_error)?;
        turn.answered(response.status(), response.headers());
        Ok(response)
    }

    /// Public market data: the request carries no key (EXC-002).
    async fn public<T: DeserializeOwned>(
        &self,
        market: MarketType,
        weight: u32,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, Failed> {
        let (host, _) = self.host(market);
        let request = || self.http.get(format!("{host}{path}")).query(query);
        let response = self.send(market, Class::Read, weight, request).await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response.json().await.map_err(transport_error)?);
        }
        let body = response.text().await.unwrap_or_default();
        Err(match serde_json::from_str::<ApiError>(&body) {
            Ok(error) if status.is_client_error() && !limit_status(status) => Failed::Answered {
                code: error.code,
                message: error.msg,
            },
            _ => Failed::Error(status_error(status)),
        })
    }

    /// Market data of one pair. -1121: the market has no such symbol.
    async fn of_pair<T: DeserializeOwned>(
        &self,
        market: MarketType,
        weight: u32,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, ExchangeError> {
        let read = self.public(market, weight, path, query).await;
        read.map_err(|failed| {
            if failed.is(&[-1121]) {
                ExchangeError::InvalidResponse(
                    "the exchange lists no such pair on this market".to_owned(),
                )
            } else {
                failed.into_error()
            }
        })
    }

    /// A request with the keys of one user (EXC-002). The key travels in a
    /// header and the secret never travels: it signs the query. So neither
    /// can end up in a logged address (KEY-004).
    #[allow(clippy::too_many_arguments)]
    async fn signed<T: DeserializeOwned>(
        &self,
        keys: &ApiKeys,
        market: MarketType,
        class: Class,
        weight: u32,
        method: Method,
        path: &str,
        parameters: &[(&str, String)],
    ) -> Result<T, Failed> {
        // What cannot be a header is not a key. The header is marked, so
        // that nothing prints it.
        let mut api_key =
            HeaderValue::from_str(keys.key.expose()).map_err(|_| ExchangeError::Auth)?;
        api_key.set_sensitive(true);
        let (host, _) = self.host(market);
        // Made when the gate lets the request go: the time that it says it
        // was made at is the time it leaves.
        let request = || {
            let mut query = String::new();
            for (name, value) in parameters {
                query.push_str(&format!("{name}={}&", encoded(value)));
            }
            query.push_str(&format!(
                "recvWindow={RECV_WINDOW_MS}&timestamp={}",
                Utc::now().timestamp_millis()
            ));
            // What is signed is what is sent, character for character.
            let signature = sign(&keys.secret, &query);
            let url = format!("{host}{path}?{query}&signature={signature}");
            self.http
                .request(method, url)
                .header(API_KEY_HEADER, api_key)
        };
        let response = self.send(market, class, weight, request).await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response.json().await.map_err(transport_error)?);
        }
        let body = response.text().await.unwrap_or_default();
        Err(signed_failure(status, &body))
    }

    /// What the Futures market lists. One answer holds every pair.
    async fn futures_listed(&self) -> Result<Listed, ExchangeError> {
        // Held while the list is read, so that a burst reads it once.
        let mut held = self.futures_listed.lock().await;
        if let Some((read, listed)) = &*held
            && read.elapsed() < LISTED_FOR
        {
            return Ok(listed.clone());
        }
        let info: ExchangeInfo = self
            .public(MarketType::Futures, 1, "/fapi/v1/exchangeInfo", &[])
            .await
            .map_err(Failed::into_error)?;
        self.learn(MarketType::Futures, &info);
        let mut listed = HashMap::new();
        for symbol in info.symbols {
            // The perpetual contracts only (EXC-001).
            if symbol.contract_type.as_deref() != Some("PERPETUAL") {
                continue;
            }
            let trading = symbol.status == "TRADING";
            let listing = symbol.listing(MarketType::Futures, trading)?;
            listed.insert(symbol.symbol, listing);
        }
        let listed = Arc::new(listed);
        *held = Some((Instant::now(), listed.clone()));
        Ok(listed)
    }

    /// Takes the weight that a host allows in a minute from what it
    /// publishes (EXC-009).
    fn learn(&self, market: MarketType, info: &ExchangeInfo) {
        let weight = info.rate_limits.iter().find(|limit| {
            limit.rate_limit_type == "REQUEST_WEIGHT"
                && limit.interval == "MINUTE"
                && limit.interval_num == 1
        });
        if let Some(weight) = weight {
            self.host(market).1.learn(weight.limit);
        }
    }
}

/// How Binance writes the length of a candle.
fn interval_name(interval: Interval) -> &'static str {
    match interval {
        Interval::M1 => "1m",
        Interval::M15 => "15m",
        Interval::H1 => "1h",
        Interval::H4 => "4h",
        Interval::D1 => "1d",
        Interval::W1 => "1w",
    }
}

/// A number as Binance writes one: decimal text. Nothing is rounded.
fn number(text: &str) -> Result<Decimal, ExchangeError> {
    Decimal::from_str_exact(text)
        .map_err(|_| ExchangeError::InvalidResponse("a number is not a decimal".to_owned()))
}

/// A time as Binance writes one: milliseconds since 1970.
fn instant(milliseconds: i64) -> Result<DateTime<Utc>, ExchangeError> {
    DateTime::from_timestamp_millis(milliseconds)
        .ok_or_else(|| ExchangeError::InvalidResponse("a time is out of range".to_owned()))
}

/// The state of an order as Binance names it, on both markets.
fn state(status: &str) -> Result<State, ExchangeError> {
    Ok(match status {
        // Not yet in the book, or being cancelled: it may still be filled.
        "NEW" | "PENDING_NEW" | "PENDING_CANCEL" => State::New,
        "PARTIALLY_FILLED" => State::PartiallyFilled,
        "FILLED" => State::Filled,
        "CANCELED" => State::Canceled,
        "REJECTED" => State::Rejected,
        "EXPIRED" | "EXPIRED_IN_MATCH" => State::Expired,
        _ => {
            return Err(ExchangeError::InvalidResponse(
                "an order is in a state that is not documented".to_owned(),
            ));
        }
    })
}

/// A candle and the last millisecond it covers, from a row of the candle
/// list: open time, open, high, low, close, volume, close time, and more
/// that the service does not read.
fn candle(row: &[serde_json::Value]) -> Option<(Candle, i64)> {
    let time = |at: usize| row.get(at)?.as_i64();
    let price = |at: usize| Decimal::from_str_exact(row.get(at)?.as_str()?).ok();
    let candle = Candle {
        open_time: DateTime::from_timestamp_millis(time(0)?)?,
        open: price(1)?,
        high: price(2)?,
        low: price(3)?,
        close: price(4)?,
        volume: price(5)?,
    };
    Some((candle, time(6)?))
}

#[derive(Deserialize)]
struct Price {
    price: String,
}

/// The last 24 hours of a pair, as a request tells them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Day {
    last_price: String,
    price_change: String,
    price_change_percent: String,
    high_price: String,
    low_price: String,
    volume: String,
    quote_volume: String,
}

/// What Spot lists, by the names of its pairs and what they are paid in.
#[derive(Deserialize)]
struct Names {
    symbols: Vec<Name>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Name {
    symbol: String,
    quote_asset: String,
    #[serde(default)]
    is_spot_trading_allowed: bool,
}

/// What `/fapi/v1/premiumIndex` tells of a perpetual contract, as far as
/// the service asks.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PremiumIndex {
    mark_price: String,
    last_funding_rate: String,
    next_funding_time: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerTime {
    server_time: i64,
}

/// What `/sapi/v1/account/apiRestrictions` tells, as far as the service
/// asks. A missing field fails the call: nothing is assumed about a key.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiRestrictions {
    ip_restrict: bool,
    enable_withdrawals: bool,
    enable_spot_and_margin_trading: bool,
    enable_futures: bool,
}

/// How Binance describes an error.
#[derive(Deserialize)]
struct ApiError {
    code: i64,
    #[serde(default)]
    msg: String,
}

/// What `exchangeInfo` tells on both markets, as far as the service asks.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExchangeInfo {
    #[serde(default)]
    rate_limits: Vec<RateLimit>,
    symbols: Vec<Symbol>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateLimit {
    rate_limit_type: String,
    interval: String,
    interval_num: u32,
    limit: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Symbol {
    symbol: String,
    status: String,
    base_asset: String,
    quote_asset: String,
    /// Futures only.
    #[serde(default)]
    contract_type: Option<String>,
    #[serde(default)]
    order_types: Vec<String>,
    /// Spot only: whether two orders may be placed of which one cancels the
    /// other.
    #[serde(default)]
    oco_allowed: bool,
    /// Spot only.
    #[serde(default)]
    is_spot_trading_allowed: bool,
    filters: Vec<serde_json::Value>,
}

impl Symbol {
    /// What the service keeps of a symbol (EXC-003).
    fn listing(&self, market: MarketType, trading: bool) -> Result<Listing, ExchangeError> {
        // A step as a filter gives it. Zero means that the filter has none.
        let step = |filter: &str, field: &str| -> Result<Option<Decimal>, ExchangeError> {
            let found = self
                .filters
                .iter()
                .find(|other| other["filterType"].as_str() == Some(filter));
            let Some(text) = found.and_then(|found| found[field].as_str()) else {
                return Ok(None);
            };
            let step = number(text)?.normalize();
            Ok((step > Decimal::ZERO).then_some(step))
        };
        let missing =
            |what: &str| ExchangeError::InvalidResponse(format!("a pair is listed with no {what}"));

        let price_step = step("PRICE_FILTER", "tickSize")?.ok_or_else(|| missing("price step"))?;
        // A market order has a step of its own on some pairs. An order of
        // either kind is on both steps if it is on the coarser.
        let quantity_step = step("LOT_SIZE", "stepSize")?
            .ok_or_else(|| missing("quantity step"))?
            .max(step("MARKET_LOT_SIZE", "stepSize")?.unwrap_or_default());
        let min_order_value = match market {
            MarketType::Futures => step("MIN_NOTIONAL", "notional")?,
            MarketType::Spot => {
                let current = step("NOTIONAL", "minNotional")?;
                let former = step("MIN_NOTIONAL", "minNotional")?;
                current.max(former)
            }
        };
        Ok(Listing {
            base_asset: self.base_asset.clone(),
            quote_asset: self.quote_asset.clone(),
            trading,
            rules: TradingRules {
                price_step,
                quantity_step,
                // No filter: the exchange names no least value.
                min_order_value: min_order_value.unwrap_or_default(),
            },
        })
    }
}

/// What Spot needs of a pair for the orders that the service sends: a
/// market and a limit order, and a stop-loss with a take-profit of which
/// one cancels the other (EXC-004).
const SPOT_ORDER_TYPES: [&str; 4] = ["LIMIT", "MARKET", "LIMIT_MAKER", "STOP_LOSS"];

/// What `/sapi/v1/system/status` tells: 0 is normal, 1 is maintenance.
#[derive(Deserialize)]
struct SystemStatus {
    status: i64,
}

/// One row of `/fapi/v1/fundingRate`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FundingRate {
    funding_rate: String,
    funding_time: i64,
    mark_price: String,
}

#[async_trait]
impl Exchange for Binance {
    async fn server_time(&self, market: MarketType) -> Result<DateTime<Utc>, ExchangeError> {
        let path = match market {
            MarketType::Spot => "/api/v3/time",
            MarketType::Futures => "/fapi/v1/time",
        };
        let read = self.public(market, 1, path, &[]).await;
        let body: ServerTime = read.map_err(Failed::into_error)?;
        DateTime::from_timestamp_millis(body.server_time)
            .ok_or_else(|| ExchangeError::InvalidResponse("server time out of range".into()))
    }

    async fn candles(
        &self,
        market: MarketType,
        pair: &str,
        interval: Interval,
        count: u32,
        until: DateTime<Utc>,
    ) -> Result<Vec<Candle>, ExchangeError> {
        let path = match market {
            MarketType::Spot => "/api/v3/klines",
            MarketType::Futures => "/fapi/v1/klines",
        };
        let count = count.min(MOST_CANDLES - 1);
        let until = until.timestamp_millis();
        // The candles that opened before `until`. The newest of them may
        // still be open, so one more is asked for and that one is dropped.
        let query = [
            ("symbol", pair.to_owned()),
            ("interval", interval_name(interval).to_owned()),
            ("endTime", (until - 1).to_string()),
            ("limit", (count + 1).to_string()),
        ];
        // Futures weighs a list by its length, Spot does not.
        let weight = match (market, count) {
            (MarketType::Spot, _) => 2,
            (MarketType::Futures, ..100) => 1,
            (MarketType::Futures, ..500) => 2,
            (MarketType::Futures, _) => 5,
        };
        let rows: Vec<Vec<serde_json::Value>> = self.of_pair(market, weight, path, &query).await?;
        let mut candles = Vec::with_capacity(rows.len());
        for row in &rows {
            let (candle, last_millisecond) = candle(row).ok_or_else(|| {
                ExchangeError::InvalidResponse("a candle is not as documented".to_owned())
            })?;
            if last_millisecond < until {
                candles.push(candle);
            }
        }
        candles.sort_by_key(|candle| candle.open_time);
        let surplus = candles.len().saturating_sub(count as usize);
        candles.drain(..surplus);
        Ok(candles)
    }

    async fn price(&self, market: MarketType, pair: &str) -> Result<Decimal, ExchangeError> {
        let (path, weight) = match market {
            MarketType::Spot => ("/api/v3/ticker/price", 2),
            MarketType::Futures => ("/fapi/v2/ticker/price", 1),
        };
        let query = [("symbol", pair.to_owned())];
        let latest: Price = self.of_pair(market, weight, path, &query).await?;
        number(&latest.price)
    }

    async fn ticker(&self, market: MarketType, pair: &str) -> Result<Ticker, ExchangeError> {
        let (path, weight) = match market {
            MarketType::Spot => ("/api/v3/ticker/24hr", 2),
            MarketType::Futures => ("/fapi/v1/ticker/24hr", 1),
        };
        let query = [("symbol", pair.to_owned())];
        let day: Day = self.of_pair(market, weight, path, &query).await?;
        Ok(Ticker {
            last: number(&day.last_price)?,
            change: number(&day.price_change)?,
            change_percent: number(&day.price_change_percent)?,
            high: number(&day.high_price)?,
            low: number(&day.low_price)?,
            volume: number(&day.volume)?,
            quote_volume: number(&day.quote_volume)?,
        })
    }

    async fn book(
        &self,
        market: MarketType,
        pair: &str,
        levels: u32,
    ) -> Result<OrderBook, ExchangeError> {
        // Futures gives a book of a few lengths only: the next one is asked
        // for, and what is over is dropped. The longer, the more it weighs.
        let lengths = [(20, 5, 2), (50, 5, 2), (100, 5, 5), (500, 25, 10)];
        let (length, spot, futures) = lengths
            .into_iter()
            .find(|(length, ..)| levels <= *length)
            .unwrap_or(lengths[lengths.len() - 1]);
        let (path, weight) = match market {
            MarketType::Spot => ("/api/v3/depth", spot),
            MarketType::Futures => ("/fapi/v1/depth", futures),
        };
        let query = [("symbol", pair.to_owned()), ("limit", length.to_string())];
        let depth: Depth = self.of_pair(market, weight, path, &query).await?;
        let mut book = depth.book()?;
        book.bids.truncate(levels as usize);
        book.asks.truncate(levels as usize);
        Ok(book)
    }

    async fn trades(
        &self,
        market: MarketType,
        pair: &str,
        count: u32,
    ) -> Result<Vec<MarketTrade>, ExchangeError> {
        // As the streams tell of them, and by the same numbers.
        let (path, weight) = match market {
            MarketType::Spot => ("/api/v3/aggTrades", 4),
            MarketType::Futures => ("/fapi/v1/aggTrades", 20),
        };
        let query = [
            ("symbol", pair.to_owned()),
            ("limit", count.min(1000).to_string()),
        ];
        let traded: Vec<Traded> = self.of_pair(market, weight, path, &query).await?;
        let mut trades = traded
            .iter()
            .map(Traded::trade)
            .collect::<Result<Vec<_>, _>>()?;
        trades.sort_by_key(|trade| trade.id);
        Ok(trades)
    }

    async fn pairs(&self, market: MarketType) -> Result<Vec<Pair>, ExchangeError> {
        let mut pairs: Vec<Pair> = match market {
            MarketType::Futures => {
                let listed = self.futures_listed().await?;
                let trading = listed.iter().filter(|(_, listing)| listing.trading);
                trading
                    .map(|(pair, listing)| Pair {
                        name: pair.clone(),
                        quote_asset: listing.quote_asset.clone(),
                    })
                    .collect()
            }
            MarketType::Spot => {
                let query = [
                    ("permissions", "SPOT".to_owned()),
                    ("symbolStatus", "TRADING".to_owned()),
                    ("showPermissionSets", "false".to_owned()),
                ];
                let read = self.public(market, 20, "/api/v3/exchangeInfo", &query);
                let names: Names = read.await.map_err(Failed::into_error)?;
                let trading = names.symbols.into_iter();
                trading
                    .filter(|name| name.is_spot_trading_allowed)
                    .map(|name| Pair {
                        name: name.symbol,
                        quote_asset: name.quote_asset,
                    })
                    .collect()
            }
        };
        pairs.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(pairs)
    }

    async fn follow(
        &self,
        wanted: watch::Receiver<HashSet<Feed>>,
        news: mpsc::Sender<(Feed, News)>,
    ) {
        self.streams.follow(wanted, news).await;
    }

    async fn funding(&self, pair: &str) -> Result<Funding, ExchangeError> {
        let query = [("symbol", pair.to_owned())];
        let index: PremiumIndex = self
            .of_pair(MarketType::Futures, 1, "/fapi/v1/premiumIndex", &query)
            .await?;
        Ok(Funding {
            mark_price: number(&index.mark_price)?,
            rate: number(&index.last_funding_rate)?,
            next_at: DateTime::from_timestamp_millis(index.next_funding_time).ok_or_else(|| {
                ExchangeError::InvalidResponse("funding time out of range".into())
            })?,
        })
    }

    async fn listing(
        &self,
        market: MarketType,
        pair: &str,
    ) -> Result<Option<Listing>, ExchangeError> {
        if market == MarketType::Futures {
            return Ok(self.futures_listed().await?.get(pair).cloned());
        }
        let query = [("symbol", pair.to_owned())];
        let read = self
            .public::<ExchangeInfo>(market, 20, "/api/v3/exchangeInfo", &query)
            .await;
        let info = match read {
            Ok(info) => info,
            // -1121: Spot has no such symbol.
            Err(failed) if failed.is(&[-1121]) => return Ok(None),
            Err(failed) => return Err(failed.into_error()),
        };
        self.learn(market, &info);
        let Some(symbol) = info.symbols.iter().find(|symbol| symbol.symbol == pair) else {
            return Ok(None);
        };
        let has = |order_type: &str| symbol.order_types.iter().any(|other| other == order_type);
        let trading = symbol.status == "TRADING"
            && symbol.is_spot_trading_allowed
            && symbol.oco_allowed
            && SPOT_ORDER_TYPES.into_iter().all(has);
        symbol.listing(market, trading).map(Some)
    }

    async fn funding_history(
        &self,
        pair: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<Vec<FundingEvent>, ExchangeError> {
        let mut events = Vec::new();
        let mut start = from.timestamp_millis();
        // Both ends count at Binance, and `until` does not here.
        let end = until.timestamp_millis() - 1;
        while start <= end {
            let query = [
                ("symbol", pair.to_owned()),
                ("startTime", start.to_string()),
                ("endTime", end.to_string()),
                ("limit", MOST_ROWS.to_string()),
            ];
            let rows: Vec<FundingRate> = self
                .of_pair(MarketType::Futures, 5, "/fapi/v1/fundingRate", &query)
                .await?;
            for row in &rows {
                events.push(FundingEvent {
                    at: instant(row.funding_time)?,
                    rate: number(&row.funding_rate)?,
                    mark_price: number(&row.mark_price)?,
                });
            }
            match rows.last() {
                Some(last) if rows.len() >= MOST_ROWS => start = last.funding_time + 1,
                _ => break,
            }
        }
        events.sort_by_key(|event| event.at);
        Ok(events)
    }

    async fn open(&self, market: MarketType) -> Result<bool, ExchangeError> {
        match market {
            // Binance tells of a maintenance on the Spot host, with no key.
            MarketType::Spot => {
                let read = self.public(market, 1, "/sapi/v1/system/status", &[]).await;
                let system: SystemStatus = read.map_err(Failed::into_error)?;
                Ok(system.status == 0)
            }
            // The Futures host tells of none: it answers or it does not.
            MarketType::Futures => self.server_time(market).await.map(|_| true),
        }
    }

    fn request_standing(&self, market: MarketType, now: DateTime<Utc>) -> RequestStanding {
        let (_, gate) = self.host(market);
        gate.standing(now)
    }

    async fn key_permissions(&self, keys: &ApiKeys) -> Result<KeyPermissions, ExchangeError> {
        // The Spot host tells the permissions of a key for both markets.
        let read = self.signed(
            keys,
            MarketType::Spot,
            Class::Read,
            1,
            Method::GET,
            "/sapi/v1/account/apiRestrictions",
            &[],
        );
        let body: ApiRestrictions = read.await.map_err(Failed::into_error)?;
        Ok(KeyPermissions {
            spot_trading: body.enable_spot_and_margin_trading,
            futures_trading: body.enable_futures,
            withdrawals: body.enable_withdrawals,
            ip_restricted: body.ip_restrict,
        })
    }

    async fn one_way_mode(&self, keys: &ApiKeys) -> Result<bool, ExchangeError> {
        self.futures_one_way_mode(keys).await
    }

    async fn prepare_futures(
        &self,
        keys: &ApiKeys,
        pair: &str,
        leverage: u32,
    ) -> Result<(), ExchangeError> {
        self.futures_prepare(keys, pair, leverage).await
    }

    async fn place(&self, keys: &ApiKeys, order: &NewOrder) -> Result<OrderState, ExchangeError> {
        match order.market {
            MarketType::Spot => self.spot_place(keys, order).await,
            MarketType::Futures => self.futures_place(keys, order).await,
        }
    }

    async fn protect(&self, keys: &ApiKeys, protection: &Protection) -> Protected {
        match protection.market {
            MarketType::Spot => self.spot_protect(keys, protection).await,
            MarketType::Futures => self.futures_protect(keys, protection).await,
        }
    }

    async fn order(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError> {
        match order.market {
            MarketType::Spot => self.spot_order(keys, order).await,
            MarketType::Futures => self.futures_order(keys, order).await,
        }
    }

    async fn cancel(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError> {
        match order.market {
            MarketType::Spot => self.spot_cancel(keys, order).await,
            MarketType::Futures => self.futures_cancel(keys, order).await,
        }
    }

    async fn resting(
        &self,
        keys: &ApiKeys,
        market: MarketType,
        pair: &str,
    ) -> Result<Vec<String>, ExchangeError> {
        match market {
            MarketType::Spot => self.spot_resting(keys, pair).await,
            MarketType::Futures => self.futures_resting(keys, pair).await,
        }
    }

    async fn fills(&self, keys: &ApiKeys, order: &OrderRef) -> Result<Vec<Fill>, ExchangeError> {
        match order.market {
            MarketType::Spot => self.spot_fills(keys, order).await,
            MarketType::Futures => self.futures_fills(keys, order).await,
        }
    }

    async fn holding(
        &self,
        keys: &ApiKeys,
        market: MarketType,
        pair: &str,
        base_asset: &str,
    ) -> Result<Holding, ExchangeError> {
        match market {
            MarketType::Spot => self.spot_holding(keys, base_asset).await,
            MarketType::Futures => self.futures_holding(keys, pair).await,
        }
    }

    async fn funding_paid(
        &self,
        keys: &ApiKeys,
        pair: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<Decimal, ExchangeError> {
        self.futures_funding_paid(keys, pair, from, until).await
    }
}

/// The signature of a signed request: the HMAC-SHA-256 of its query with
/// the secret, in hexadecimal.
fn sign(secret: &Secret, query: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.expose().as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(query.as_bytes());
    let code = mac.finalize().into_bytes();
    code.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The failure of a signed request. Binance says in the body what it
/// refused. Its own words are not passed on.
fn signed_failure(status: StatusCode, body: &str) -> Failed {
    let Ok(error) = serde_json::from_str::<ApiError>(body) else {
        return Failed::Error(if status == StatusCode::UNAUTHORIZED {
            ExchangeError::Auth
        } else {
            status_error(status)
        });
    };
    match error.code {
        // -2008: no such key, which is what Binance answers to a key it
        // does not know. -2014: the key has not the shape of a key. -2015:
        // the key is not valid, is used from an address it does not list, or
        // may not do this. -1022: the signature is wrong, so the secret is.
        // -1002: not authorized.
        -2008 | -2014 | -2015 | -1022 | -1002 => Failed::Error(ExchangeError::Auth),
        // -1021: the timestamp is outside the window. The key is not at
        // fault: the clock of this host is.
        -1021 => Failed::Error(ExchangeError::Unavailable(
            "the clock of this host differs from the exchange's".to_owned(),
        )),
        // -1007: Binance did not hear from its own backend in time. What
        // became of the request is not known.
        -1007 => Failed::Error(ExchangeError::Timeout),
        _ if status == StatusCode::UNAUTHORIZED => Failed::Error(ExchangeError::Auth),
        // A code of Binance's own on a request that it took and declined.
        code if status.is_client_error() && !limit_status(status) => Failed::Answered {
            code,
            message: error.msg,
        },
        _ => Failed::Error(status_error(status)),
    }
}

/// The failure of a signed request, where no code of Binance means anything
/// of its own.
#[cfg(test)]
fn signed_error(status: StatusCode, body: &str) -> ExchangeError {
    signed_failure(status, body).into_error()
}

fn transport_error(error: reqwest::Error) -> ExchangeError {
    let error = error.without_url();
    if error.is_timeout() {
        ExchangeError::Timeout
    } else if error.is_decode() {
        ExchangeError::InvalidResponse(error.to_string())
    } else {
        ExchangeError::Unavailable(error.to_string())
    }
}

/// Whether a status tells of a limit, not of the request.
fn limit_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 403 | 418 | 429)
}

fn status_error(status: StatusCode) -> ExchangeError {
    match status.as_u16() {
        // 418: banned for going on after a breach (EXC-009).
        418 => ExchangeError::Banned,
        // 429: a request limit was breached. 403: the limit of the firewall
        // in front of the API was.
        403 | 429 => ExchangeError::RateLimited,
        // 408: Binance did not hear from its own backend in time.
        408 => ExchangeError::Timeout,
        500..=599 => ExchangeError::Unavailable(format!("HTTP {status}")),
        _ => ExchangeError::InvalidResponse(format!("HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::{
        Json, Router,
        extract::RawQuery,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::{config::HttpSettings, testutil};

    const API_KEY: &str = "vmPUZE6mv9SD5VNHk4HlWFsOr6aKE2zvsw0MuIgwCIPy6utIco14y7Ju91duEh8A";
    const API_SECRET: &str = "NhqPtmdSJYdKjVHjA7PZj4Mge3R5YNiP1e3UZjInClVN65XAbvqqM6A7H5fATj0j";

    fn keys(key: &str, secret: &str) -> ApiKeys {
        ApiKeys {
            key: Secret::new(key),
            secret: Secret::new(secret),
        }
    }

    /// Binance as far as a signed request goes: it knows one key, checks the
    /// signature of what it is sent, and answers with `restrictions`.
    fn restrictions_of(restrictions: serde_json::Value) -> Router {
        let handler = move |headers: HeaderMap, RawQuery(query): RawQuery| async move {
            let refusal = |code: i64, message: &str| -> Response {
                let body = json!({ "code": code, "msg": message });
                (StatusCode::BAD_REQUEST, Json(body)).into_response()
            };
            let key = headers
                .get("x-mbx-apikey")
                .and_then(|key| key.to_str().ok());
            if key != Some(API_KEY) {
                let message = "Invalid API-key, IP, or permissions for action.";
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "code": -2015, "msg": message })),
                )
                    .into_response();
            }
            // The signature is the last parameter, over all before it.
            let query = query.unwrap_or_default();
            let Some((signed, signature)) = query.rsplit_once("&signature=") else {
                return refusal(-1102, "Mandatory parameter 'signature' was not sent.");
            };
            if signature != sign(&Secret::new(API_SECRET), signed) {
                return refusal(-1022, "Signature for this request is not valid.");
            }
            let parameters: Vec<&str> = signed.split('&').collect();
            let timestamp = parameters
                .iter()
                .find_map(|parameter| parameter.strip_prefix("timestamp="))
                .and_then(|timestamp| timestamp.parse::<i64>().ok());
            let age = timestamp.map(|timestamp| Utc::now().timestamp_millis() - timestamp);
            if !parameters.contains(&"recvWindow=5000") || age.is_none_or(|age| age >= 5_000) {
                return refusal(
                    -1021,
                    "Timestamp for this request is outside of the recvWindow.",
                );
            }
            Json(restrictions.clone()).into_response()
        };
        Router::new().route("/sapi/v1/account/apiRestrictions", get(handler))
    }

    /// The answer of Binance for a key that trades and cannot withdraw.
    fn trading_key() -> serde_json::Value {
        json!({
            "ipRestrict": true,
            "createTime": 1_623_840_271_000_i64,
            "enableReading": true,
            "enableWithdrawals": false,
            "enableInternalTransfer": false,
            "enableMargin": false,
            "enableFutures": true,
            "permitsUniversalTransfer": false,
            "enableVanillaOptions": false,
            "enableFixApiTrade": false,
            "enableFixReadOnly": true,
            "enableSpotAndMarginTrading": true,
            "enablePortfolioMarginTrading": false
        })
    }

    fn settings(base_url: &str) -> BinanceSettings {
        BinanceSettings {
            spot_url: base_url.to_owned(),
            futures_url: base_url.to_owned(),
            spot_stream_url: base_url.replacen("http", "ws", 1),
            futures_public_stream_url: format!("{}/public", base_url.replacen("http", "ws", 1)),
            futures_market_stream_url: format!("{}/market", base_url.replacen("http", "ws", 1)),
            ..testutil::settings().exchange.binance
        }
    }

    fn binance(base_url: &str) -> Binance {
        Binance::new(&settings(base_url), testutil::http_client())
    }

    #[tokio::test]
    async fn reads_the_clock_of_each_market() {
        let router = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": 1_797_870_103_286_i64 })) }),
            )
            .route(
                "/fapi/v1/time",
                get(|| async { Json(json!({ "serverTime": 1_797_870_999_000_i64 })) }),
            );
        let exchange = binance(&testutil::serve(router).await);

        let spot = exchange.server_time(MarketType::Spot).await.unwrap();
        let futures = exchange.server_time(MarketType::Futures).await.unwrap();

        assert_eq!(spot.timestamp_millis(), 1_797_870_103_286);
        assert_eq!(futures.timestamp_millis(), 1_797_870_999_000);
    }

    #[tokio::test]
    async fn maps_failures_onto_the_contract() {
        let router = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { StatusCode::TOO_MANY_REQUESTS }),
            )
            .route("/fapi/v1/time", get(|| async { StatusCode::BAD_GATEWAY }));
        let exchange = binance(&testutil::serve(router).await);

        assert!(matches!(
            exchange.server_time(MarketType::Spot).await,
            Err(ExchangeError::RateLimited)
        ));
        assert!(matches!(
            exchange.server_time(MarketType::Futures).await,
            Err(ExchangeError::Unavailable(_))
        ));
    }

    /// The limit for one call is `http.timeout_seconds` (DEC-010).
    #[tokio::test]
    async fn gives_up_after_the_configured_timeout() {
        let silent = get(std::future::pending::<()>);
        let base_url = testutil::serve(Router::new().route("/api/v3/time", silent)).await;
        let settings = settings(&base_url);
        let limits = HttpSettings {
            timeout: Duration::from_millis(50),
            connect_timeout: Duration::from_secs(5),
        };
        let exchange = Binance::new(&settings, crate::plain_http_client(&limits));

        let result = exchange.server_time(MarketType::Spot).await;
        assert!(matches!(result, Err(ExchangeError::Timeout)), "{result:?}");
    }

    /// The example of Binance's own documentation.
    #[test]
    fn a_request_is_signed_as_binance_documents_it() {
        let query = "symbol=LTCBTC&side=BUY&type=LIMIT&timeInForce=GTC&quantity=1&price=0.1\
                     &recvWindow=5000&timestamp=1499827319559";
        assert_eq!(
            sign(&Secret::new(API_SECRET), query),
            "c8db56825ae71d6d79447849e617115f4a920fa2acdcab2b053c4b2838bd6b71"
        );
    }

    /// KEY-006, KEY-007: a signed request that changes nothing tells what a
    /// key may do.
    #[tokio::test]
    async fn reads_the_permissions_of_a_key() {
        let exchange = binance(&testutil::serve(restrictions_of(trading_key())).await);
        let permissions = exchange.key_permissions(&keys(API_KEY, API_SECRET)).await;
        let expected = KeyPermissions {
            spot_trading: true,
            futures_trading: true,
            withdrawals: false,
            ip_restricted: true,
        };
        assert_eq!(permissions.unwrap(), expected);
        assert!(expected.trades(MarketType::Spot) && expected.trades(MarketType::Futures));

        // Each of the four answers is read from its own field.
        let mut other = trading_key();
        other["ipRestrict"] = json!(false);
        other["enableWithdrawals"] = json!(true);
        other["enableSpotAndMarginTrading"] = json!(false);
        let exchange = binance(&testutil::serve(restrictions_of(other)).await);
        let permissions = exchange.key_permissions(&keys(API_KEY, API_SECRET)).await;
        let expected = KeyPermissions {
            spot_trading: false,
            futures_trading: true,
            withdrawals: true,
            ip_restricted: false,
        };
        assert_eq!(permissions.unwrap(), expected);
        assert!(!expected.trades(MarketType::Spot) && expected.trades(MarketType::Futures));
    }

    /// KEY-006: a key or a secret that Binance does not accept is told from
    /// an exchange that cannot be asked.
    #[tokio::test]
    async fn reports_a_rejected_key_or_secret() {
        let exchange = binance(&testutil::serve(restrictions_of(trading_key())).await);
        for (key, secret) in [
            ("wrong-key", API_SECRET),
            (API_KEY, "wrong-secret"),
            ("", ""),
            // What no header can hold is no key.
            ("line\nbreak", API_SECRET),
        ] {
            let result = exchange.key_permissions(&keys(key, secret)).await;
            assert!(matches!(result, Err(ExchangeError::Auth)), "{result:?}");
        }
    }

    #[test]
    fn failures_of_a_signed_request_map_onto_the_contract() {
        let failure =
            |status: u16, body: &str| signed_error(StatusCode::from_u16(status).unwrap(), body);
        // The first is what Binance answers to a key it does not know.
        let unknown = r#"{"code":-2008,"msg":"Invalid Api-Key ID."}"#;
        assert!(matches!(failure(400, unknown), ExchangeError::Auth));
        for (status, code) in [
            (400, -2014),
            (401, -2015),
            (400, -1022),
            (403, -2015),
            (401, -1002),
        ] {
            let body = json!({ "code": code, "msg": "refused" }).to_string();
            let error = failure(status, &body);
            assert!(matches!(error, ExchangeError::Auth), "{code}: {error:?}");
        }
        // Not the key's fault: the clock, a limit, an outage, an edge that
        // answers in place of the API.
        let late = json!({ "code": -1021, "msg": "outside of the recvWindow" }).to_string();
        assert!(matches!(failure(400, &late), ExchangeError::Unavailable(_)));
        let busy = json!({ "code": -1003, "msg": "Too many requests" }).to_string();
        assert!(matches!(failure(429, &busy), ExchangeError::RateLimited));
        assert!(matches!(failure(418, &busy), ExchangeError::Banned));
        // Binance did not hear from its own backend: the outcome is unknown.
        let lost = json!({ "code": -1007, "msg": "Timeout waiting for response" }).to_string();
        assert!(matches!(failure(408, &lost), ExchangeError::Timeout));
        assert!(matches!(failure(408, ""), ExchangeError::Timeout));
        assert!(matches!(
            failure(403, "<html>forbidden</html>"),
            ExchangeError::RateLimited
        ));
        assert!(matches!(failure(502, ""), ExchangeError::Unavailable(_)));
        assert!(matches!(failure(401, ""), ExchangeError::Auth));
        assert!(matches!(
            failure(400, "{}"),
            ExchangeError::InvalidResponse(_)
        ));
    }

    /// KEY-007: where the exchange does not tell what a key may do, nothing
    /// is assumed.
    #[tokio::test]
    async fn rejects_an_answer_that_leaves_a_permission_out() {
        let mut partial = trading_key();
        partial.as_object_mut().unwrap().remove("enableWithdrawals");
        let exchange = binance(&testutil::serve(restrictions_of(partial)).await);
        let result = exchange.key_permissions(&keys(API_KEY, API_SECRET)).await;
        assert!(
            matches!(result, Err(ExchangeError::InvalidResponse(_))),
            "{result:?}"
        );
    }

    /// SEC-006, KEY-004: a signed request goes to the configured host and
    /// nowhere it is sent on to.
    #[tokio::test]
    async fn does_not_follow_a_redirect_with_a_key() {
        let (base_url, reached_elsewhere) = testutil::redirecting_server().await;
        let result = binance(&base_url)
            .key_permissions(&keys(API_KEY, API_SECRET))
            .await;
        assert!(result.is_err(), "{result:?}");
        assert!(!reached_elsewhere.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// KEY-004: an error tells neither the key nor the secret, and not the
    /// address that was signed.
    #[tokio::test]
    async fn an_error_names_no_key() {
        // Nothing listens there.
        let exchange = binance("http://127.0.0.1:9");
        let error = exchange
            .key_permissions(&keys(API_KEY, API_SECRET))
            .await
            .unwrap_err();
        let text = format!("{error} {error:?}");
        for hidden in [API_KEY, API_SECRET, "signature", "timestamp"] {
            assert!(!text.contains(hidden), "{text}");
        }
        assert_eq!(
            format!("{:?}", keys(API_KEY, API_SECRET)),
            "ApiKeys { key: Secret(***), secret: Secret(***) }"
        );
    }

    /// A row of Binance's candle list. `open` is in minutes of 2026-12-22,
    /// and the candle is `minutes` long.
    fn row(open: i64, minutes: i64, close: &str) -> serde_json::Value {
        let open_time = 1_797_897_600_000 + open * 60_000;
        json!([
            open_time,
            "88000.10",
            "88500.00",
            "87900.50",
            close,
            "12.34500",
            open_time + minutes * 60_000 - 1,
            "1086000.12",
            4321,
            "6.1",
            "540000.5",
            "0"
        ])
    }

    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(1_797_897_600_000 + minutes * 60_000).unwrap()
    }

    /// DEC-002, EXC-002: candles are read with no key, oldest first, and a
    /// candle that is still open is not among them.
    #[tokio::test]
    async fn reads_the_closed_candles_of_each_market() {
        type Asked = std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>;
        let asked = Asked::default();
        let klines = |path: &'static str, asked: Asked| {
            get(
                move |headers: HeaderMap, RawQuery(query): RawQuery| async move {
                    assert!(headers.get("x-mbx-apikey").is_none());
                    let query = query.unwrap_or_default();
                    asked.lock().unwrap().push((path.to_owned(), query.clone()));
                    // The 15m candles of 12:00 to 12:45, and the 1h candles of
                    // 11:00 and 12:00, as they are at 12:45.
                    if query.contains("interval=15m") {
                        Json(json!([
                            row(720, 15, "88100.00"),
                            row(735, 15, "88200.00"),
                            row(750, 15, "88300.00")
                        ]))
                    } else {
                        Json(json!([row(660, 60, "88050.00"), row(720, 60, "88300.00")]))
                    }
                },
            )
        };
        let router = Router::new()
            .route("/api/v3/klines", klines("spot", asked.clone()))
            .route("/fapi/v1/klines", klines("futures", asked.clone()));
        let exchange = binance(&testutil::serve(router).await);

        let candles = exchange
            .candles(MarketType::Spot, "BTCUSDT", Interval::M15, 2, at(765))
            .await
            .unwrap();
        // Three closed candles were listed, and two were asked for.
        let closes: Vec<String> = candles.iter().map(|c| c.close.to_string()).collect();
        assert_eq!(closes, ["88200.00", "88300.00"]);
        assert_eq!(candles[1].open_time, at(750));
        assert_eq!(candles[1].open.to_string(), "88000.10");
        assert_eq!(candles[1].high.to_string(), "88500.00");
        assert_eq!(candles[1].low.to_string(), "87900.50");
        assert_eq!(candles[1].volume.to_string(), "12.34500");

        // The 1h candle of 12:00 is open until 13:00.
        let context = exchange
            .candles(MarketType::Futures, "BTCUSDT", Interval::H1, 48, at(765))
            .await
            .unwrap();
        assert_eq!(context.len(), 1);
        assert_eq!(context[0].open_time, at(660));
        // At 13:00 it has closed.
        let context = exchange
            .candles(MarketType::Futures, "BTCUSDT", Interval::H1, 48, at(780))
            .await
            .unwrap();
        assert_eq!(context.len(), 2);

        let asked = asked.lock().unwrap().clone();
        let end = at(765).timestamp_millis() - 1;
        assert_eq!(
            asked[0],
            (
                "spot".to_owned(),
                format!("symbol=BTCUSDT&interval=15m&endTime={end}&limit=3")
            )
        );
        assert_eq!(
            asked[1],
            (
                "futures".to_owned(),
                format!("symbol=BTCUSDT&interval=1h&endTime={end}&limit=49")
            )
        );
        for (interval, name) in [
            (Interval::H4, "4h"),
            (Interval::D1, "1d"),
            (Interval::W1, "1w"),
        ] {
            assert_eq!(interval_name(interval), name);
        }
    }

    #[tokio::test]
    async fn reads_the_price_of_each_market() {
        let router = Router::new()
            .route(
                "/api/v3/ticker/price",
                get(|RawQuery(query): RawQuery| async move {
                    assert_eq!(query.as_deref(), Some("symbol=ETHUSDT"));
                    Json(json!({ "symbol": "ETHUSDT", "price": "4321.09000000" }))
                }),
            )
            .route(
                "/fapi/v2/ticker/price",
                get(|| async {
                    Json(json!({
                        "symbol": "ETHUSDT", "price": "4322.15", "time": 1_797_870_000_000_i64
                    }))
                }),
            );
        let exchange = binance(&testutil::serve(router).await);

        let spot = exchange.price(MarketType::Spot, "ETHUSDT").await.unwrap();
        let futures = exchange.price(MarketType::Futures, "ETHUSDT").await;
        assert_eq!(spot.to_string(), "4321.09000000");
        assert_eq!(futures.unwrap().to_string(), "4322.15");
    }

    #[tokio::test]
    async fn reads_the_mark_price_and_the_funding() {
        let router = Router::new().route(
            "/fapi/v1/premiumIndex",
            get(|RawQuery(query): RawQuery| async move {
                assert_eq!(query.as_deref(), Some("symbol=BTCUSDT"));
                Json(json!({
                    "symbol": "BTCUSDT",
                    "markPrice": "88123.45678901",
                    "indexPrice": "88120.00000000",
                    "estimatedSettlePrice": "88119.5",
                    "lastFundingRate": "0.00010000",
                    "interestRate": "0.00010000",
                    "nextFundingTime": 1_797_897_600_000_i64,
                    "time": 1_797_870_000_000_i64
                }))
            }),
        );
        let exchange = binance(&testutil::serve(router).await);

        let funding = exchange.funding("BTCUSDT").await.unwrap();
        assert_eq!(funding.mark_price.to_string(), "88123.45678901");
        assert_eq!(funding.rate.to_string(), "0.00010000");
        assert_eq!(funding.next_at, at(0));
    }

    /// Market data that is not as documented is refused, not guessed at.
    #[tokio::test]
    async fn rejects_market_data_that_is_not_as_documented() {
        let unknown = || async {
            let body = json!({ "code": -1121, "msg": "Invalid symbol." });
            (StatusCode::BAD_REQUEST, Json(body))
        };
        let router = Router::new()
            .route("/api/v3/klines", get(unknown))
            .route(
                "/fapi/v1/klines",
                get(|| async { Json(json!([[1_797_897_600_000_i64, "88000.10", "oops"]])) }),
            )
            .route(
                "/api/v3/ticker/price",
                get(|| async { Json(json!({ "symbol": "BTCUSDT", "price": "1e5" })) }),
            )
            .route(
                "/fapi/v2/ticker/price",
                get(|| async { StatusCode::TOO_MANY_REQUESTS }),
            )
            .route(
                "/fapi/v1/premiumIndex",
                get(|| async { Json(json!({ "markPrice": "88000.1", "lastFundingRate": "" })) }),
            );
        let exchange = binance(&testutil::serve(router).await);

        let candles = exchange
            .candles(MarketType::Spot, "NOSUCHPAIR", Interval::M15, 2, at(765))
            .await;
        let Err(ExchangeError::InvalidResponse(reason)) = candles else {
            panic!("{candles:?}");
        };
        assert!(reason.contains("no such pair"), "{reason}");
        let candles = exchange
            .candles(MarketType::Futures, "BTCUSDT", Interval::M15, 2, at(765))
            .await;
        assert!(
            matches!(candles, Err(ExchangeError::InvalidResponse(_))),
            "{candles:?}"
        );
        let price = exchange.price(MarketType::Spot, "BTCUSDT").await;
        assert!(
            matches!(price, Err(ExchangeError::InvalidResponse(_))),
            "{price:?}"
        );
        let funding = exchange.funding("BTCUSDT").await;
        assert!(
            matches!(funding, Err(ExchangeError::InvalidResponse(_))),
            "{funding:?}"
        );
        let price = exchange.price(MarketType::Futures, "BTCUSDT").await;
        assert!(
            matches!(price, Err(ExchangeError::RateLimited)),
            "{price:?}"
        );
    }

    #[tokio::test]
    async fn rejects_a_body_that_is_not_a_clock() {
        let router = Router::new().route("/api/v3/time", get(|| async { Json(json!({})) }));
        let exchange = binance(&testutil::serve(router).await);

        assert!(matches!(
            exchange.server_time(MarketType::Spot).await,
            Err(ExchangeError::InvalidResponse(_))
        ));
    }

    /// Every request that a pretended Binance got, oldest first: the method,
    /// the path and the parameters, less the two that every signed request
    /// ends with.
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    fn seen(seen: &Seen) -> Vec<String> {
        seen.lock().unwrap().clone()
    }

    fn answer(body: serde_json::Value) -> Response {
        Json(body).into_response()
    }

    /// How Binance declines a request.
    fn declined(code: i64, message: &str) -> Response {
        let body = json!({ "code": code, "msg": message });
        (StatusCode::BAD_REQUEST, Json(body)).into_response()
    }

    /// Binance as far as the service asks it: a request without a signature
    /// must carry no key (EXC-002), and one with a signature must carry the
    /// one key that Binance knows and be signed over exactly what was sent.
    /// `answers` is given the method with the path, and the parameters.
    fn binance_that<F>(seen: Seen, answers: F) -> Router
    where
        F: Fn(&str, &std::collections::HashMap<String, String>) -> Response
            + Clone
            + Send
            + Sync
            + 'static,
    {
        Router::new().fallback(
            move |method: axum::http::Method, uri: axum::http::Uri, headers: HeaderMap| {
                let (seen, answers) = (seen.clone(), answers.clone());
                async move {
                    let key = headers
                        .get("x-mbx-apikey")
                        .and_then(|key| key.to_str().ok());
                    let query = uri.query().unwrap_or_default();
                    let asked = match query.rsplit_once("signature=") {
                        Some((signed, signature)) => {
                            if key != Some(API_KEY) {
                                let body = json!({ "code": -2015, "msg": "Invalid API-key." });
                                return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
                            }
                            let signed = signed.strip_suffix('&').unwrap_or(signed);
                            if signature != sign(&Secret::new(API_SECRET), signed) {
                                return declined(-1022, "Signature for this request is not valid.");
                            }
                            let ours = signed.rsplit_once("recvWindow=5000&timestamp=");
                            let (ours, timestamp) = ours.expect("a signed request ends with both");
                            let age =
                                Utc::now().timestamp_millis() - timestamp.parse::<i64>().unwrap();
                            assert!((0..5_000).contains(&age), "{age}");
                            ours.strip_suffix('&').unwrap_or(ours)
                        }
                        None => {
                            assert!(key.is_none(), "a key on a public request");
                            query
                        }
                    };
                    let call = format!("{method} {}", uri.path());
                    let parameters = asked
                        .split('&')
                        .filter_map(|parameter| parameter.split_once('='))
                        .map(|(name, value)| (name.to_owned(), value.to_owned()))
                        .collect();
                    seen.lock()
                        .unwrap()
                        .push(format!("{call} {asked}").trim().to_owned());
                    answers(&call, &parameters)
                }
            },
        )
    }

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    fn order(market: MarketType, kind: crate::db::entity::order::Kind, id: &str) -> OrderRef {
        OrderRef {
            market,
            pair: "BTCUSDT".to_owned(),
            kind,
            client_order_id: id.to_owned(),
            exchange_order_id: None,
        }
    }

    use crate::db::entity::order::{Kind, Side};
    use crate::exchange::{Leg, NewOrder, Protection};

    const SPOT: MarketType = MarketType::Spot;
    const FUTURES: MarketType = MarketType::Futures;

    /// What Spot tells of a pair, as far as the service reads it.
    fn spot_symbol(status: &str) -> serde_json::Value {
        json!({
            "symbol": "BTCUSDT",
            "status": status,
            "baseAsset": "BTC",
            "quoteAsset": "USDT",
            "orderTypes": [
                "LIMIT", "LIMIT_MAKER", "MARKET", "STOP_LOSS", "STOP_LOSS_LIMIT",
                "TAKE_PROFIT", "TAKE_PROFIT_LIMIT"
            ],
            "ocoAllowed": true,
            "isSpotTradingAllowed": true,
            "filters": [
                { "filterType": "PRICE_FILTER", "minPrice": "0.01000000",
                  "maxPrice": "1000000.00000000", "tickSize": "0.01000000" },
                { "filterType": "LOT_SIZE", "minQty": "0.00001000",
                  "maxQty": "9000.00000000", "stepSize": "0.00001000" },
                { "filterType": "MARKET_LOT_SIZE", "minQty": "0.00000000",
                  "maxQty": "120.00000000", "stepSize": "0.00000000" },
                { "filterType": "NOTIONAL", "minNotional": "5.00000000",
                  "applyMinToMarket": true, "maxNotional": "9000000.00000000" }
            ]
        })
    }

    /// What Futures tells of a contract, as far as the service reads it.
    fn futures_symbol(symbol: &str, contract: &str, status: &str) -> serde_json::Value {
        json!({
            "symbol": symbol,
            "pair": "BTCUSDT",
            "contractType": contract,
            "status": status,
            "baseAsset": "BTC",
            "quoteAsset": "USDT",
            "marginAsset": "USDT",
            "pricePrecision": 2,
            "quantityPrecision": 3,
            "filters": [
                { "filterType": "PRICE_FILTER", "minPrice": "556.80",
                  "maxPrice": "4529764", "tickSize": "0.10" },
                { "filterType": "LOT_SIZE", "minQty": "0.001", "maxQty": "1000",
                  "stepSize": "0.001" },
                { "filterType": "MARKET_LOT_SIZE", "minQty": "0.001", "maxQty": "120",
                  "stepSize": "0.002" },
                { "filterType": "MIN_NOTIONAL", "notional": "100" }
            ]
        })
    }

    /// EXC-001, EXC-003: the trading rules of a pair are read from the
    /// exchange with no key, and so is whether the pair trades at all.
    #[tokio::test]
    async fn reads_what_each_market_lists() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "GET /api/v3/exchangeInfo" => match asked["symbol"].as_str() {
                "BTCUSDT" => answer(json!({
                    "rateLimits": [
                        { "rateLimitType": "REQUEST_WEIGHT", "interval": "MINUTE",
                          "intervalNum": 1, "limit": 6000 },
                        { "rateLimitType": "ORDERS", "interval": "SECOND",
                          "intervalNum": 10, "limit": 100 }
                    ],
                    "symbols": [spot_symbol("TRADING")]
                })),
                "ETHUSDT" => {
                    let mut halted = spot_symbol("BREAK");
                    halted["symbol"] = json!("ETHUSDT");
                    answer(json!({ "symbols": [halted] }))
                }
                "SOLUSDT" => {
                    // It trades, and not with a stop-loss that sells at the
                    // market.
                    let mut limited = spot_symbol("TRADING");
                    limited["symbol"] = json!("SOLUSDT");
                    limited["orderTypes"] = json!(["LIMIT", "LIMIT_MAKER", "MARKET"]);
                    answer(json!({ "symbols": [limited] }))
                }
                _ => declined(-1121, "Invalid symbol."),
            },
            "GET /fapi/v1/exchangeInfo" => answer(json!({
                "rateLimits": [
                    { "rateLimitType": "REQUEST_WEIGHT", "interval": "MINUTE",
                      "intervalNum": 1, "limit": 2400 }
                ],
                "symbols": [
                    futures_symbol("BTCUSDT", "PERPETUAL", "TRADING"),
                    futures_symbol("BTCUSDT_270326", "CURRENT_QUARTER", "TRADING"),
                    futures_symbol("ETHUSDT", "PERPETUAL", "SETTLING")
                ]
            })),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        assert_eq!(exchange.spot_gate.limit(), 1200);

        let spot = exchange.listing(SPOT, "BTCUSDT").await.unwrap().unwrap();
        assert_eq!(
            spot,
            Listing {
                base_asset: "BTC".to_owned(),
                quote_asset: "USDT".to_owned(),
                trading: true,
                rules: TradingRules {
                    price_step: decimal("0.01"),
                    // The market step of zero is no step.
                    quantity_step: decimal("0.00001"),
                    min_order_value: decimal("5"),
                },
            }
        );
        assert!(
            !exchange
                .listing(SPOT, "ETHUSDT")
                .await
                .unwrap()
                .unwrap()
                .trading
        );
        assert!(
            !exchange
                .listing(SPOT, "SOLUSDT")
                .await
                .unwrap()
                .unwrap()
                .trading
        );
        assert_eq!(exchange.listing(SPOT, "NOSUCHPAIR").await.unwrap(), None);

        let futures = exchange.listing(FUTURES, "BTCUSDT").await.unwrap().unwrap();
        assert!(futures.trading);
        assert_eq!(
            futures.rules,
            TradingRules {
                price_step: decimal("0.1"),
                // The coarser of the two steps: a market order is on both.
                quantity_step: decimal("0.002"),
                min_order_value: decimal("100"),
            }
        );
        // A contract that is being settled is listed and does not trade. One
        // that is delivered is no perpetual contract (EXC-001).
        let settling = exchange.listing(FUTURES, "ETHUSDT").await.unwrap().unwrap();
        assert!(!settling.trading);
        assert_eq!(
            exchange.listing(FUTURES, "BTCUSDT_270326").await.unwrap(),
            None
        );
        assert_eq!(exchange.listing(FUTURES, "NOSUCHPAIR").await.unwrap(), None);

        // EXC-009: what each host allows in a minute is learned from it.
        assert_eq!(exchange.spot_gate.limit(), 6000);
        assert_eq!(exchange.futures_gate.limit(), 2400);
        // One answer of Futures holds every pair, and was read once.
        assert_eq!(
            seen(&log),
            [
                "GET /api/v3/exchangeInfo symbol=BTCUSDT",
                "GET /api/v3/exchangeInfo symbol=ETHUSDT",
                "GET /api/v3/exchangeInfo symbol=SOLUSDT",
                "GET /api/v3/exchangeInfo symbol=NOSUCHPAIR",
                "GET /fapi/v1/exchangeInfo",
            ]
        );
    }

    /// UI-002: what a page shows of a market is read with no key: the last
    /// day, the order book, the last trades and the names of the pairs. The
    /// nearest price of a book comes first, and of the trades the oldest.
    #[tokio::test]
    async fn reads_what_a_page_shows_of_a_market() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "GET /api/v3/ticker/24hr" | "GET /fapi/v1/ticker/24hr" => answer(json!({
                "symbol": "BTCUSDT", "priceChange": "-120.50", "priceChangePercent": "-0.240",
                "lastPrice": "50001.50", "highPrice": "51000.00", "lowPrice": "49500.10",
                "volume": "1234.500", "quoteVolume": "61725000.00"
            })),
            "GET /api/v3/depth" | "GET /fapi/v1/depth" => {
                let length: u32 = asked["limit"].parse().unwrap();
                let side = |from: u32, step: i64| -> Vec<serde_json::Value> {
                    let price = |nth: u32| i64::from(from) + step * i64::from(nth);
                    let level = |nth| json!([format!("{}.00", price(nth)), "0.500"]);
                    (0..length).map(level).collect()
                };
                answer(json!({ "bids": side(50_000, -1), "asks": side(50_001, 1) }))
            }
            "GET /api/v3/aggTrades" | "GET /fapi/v1/aggTrades" => answer(json!([
                { "a": 12, "p": "50001.50", "q": "0.010", "f": 1, "l": 1,
                  "T": 1_766_404_801_000_i64, "m": false },
                { "a": 11, "p": "50001.40", "q": "0.200", "f": 0, "l": 0,
                  "T": 1_766_404_800_000_i64, "m": true }
            ])),
            "GET /api/v3/exchangeInfo" => answer(json!({ "symbols": [
                { "symbol": "ETHUSDT", "quoteAsset": "USDT", "isSpotTradingAllowed": true },
                { "symbol": "ETHBTC", "quoteAsset": "BTC", "isSpotTradingAllowed": true },
                { "symbol": "OLDUSDT", "quoteAsset": "USDT", "isSpotTradingAllowed": false }
            ] })),
            "GET /fapi/v1/exchangeInfo" => answer(json!({ "symbols": [
                futures_symbol("BTCUSDT", "PERPETUAL", "TRADING"),
                futures_symbol("ETHUSDT", "PERPETUAL", "SETTLING")
            ] })),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        for market in [SPOT, FUTURES] {
            let ticker = exchange.ticker(market, "BTCUSDT").await.unwrap();
            assert_eq!(ticker.last, decimal("50001.5"));
            assert_eq!(ticker.change, decimal("-120.5"));
            assert_eq!(ticker.change_percent, decimal("-0.24"));
            assert_eq!(
                (ticker.high, ticker.low),
                (decimal("51000"), decimal("49500.1"))
            );
            assert_eq!(ticker.volume, decimal("1234.5"));
            assert_eq!(ticker.quote_volume, decimal("61725000"));

            let book = exchange.book(market, "BTCUSDT", 20).await.unwrap();
            assert_eq!((book.bids.len(), book.asks.len()), (20, 20));
            assert_eq!(book.bids[0].price, decimal("50000"));
            assert_eq!(book.bids[19].price, decimal("49981"));
            assert_eq!(book.asks[0].price, decimal("50001"));
            assert_eq!(book.asks[0].quantity, decimal("0.5"));

            let trades = exchange.trades(market, "BTCUSDT", 40).await.unwrap();
            assert_eq!(trades.iter().map(|t| t.id).collect::<Vec<_>>(), [11, 12]);
            // Who bought is told by who waited: `m` is a buyer that did.
            assert_eq!(
                trades.iter().map(|t| t.bought).collect::<Vec<_>>(),
                [false, true]
            );
            assert_eq!(trades[1].quantity, decimal("0.01"));
            assert_eq!(trades[0].at.timestamp(), 1_766_404_800);
        }
        // What does not trade is not named. Each pair comes with the asset
        // that it is paid in.
        let pairs = async |market| {
            let pairs = exchange.pairs(market).await.unwrap().into_iter();
            pairs
                .map(|pair| (pair.name, pair.quote_asset))
                .collect::<Vec<_>>()
        };
        let named = |name: &str, paid_in: &str| (name.to_owned(), paid_in.to_owned());
        assert_eq!(
            pairs(SPOT).await,
            [named("ETHBTC", "BTC"), named("ETHUSDT", "USDT")]
        );
        assert_eq!(pairs(FUTURES).await, [named("BTCUSDT", "USDT")]);
        // The deep book is asked for in a length that the market gives, and
        // nothing of all this was signed.
        exchange.book(FUTURES, "BTCUSDT", 300).await.unwrap();
        let asked = seen(&log);
        assert_eq!(
            asked.last().unwrap(),
            "GET /fapi/v1/depth symbol=BTCUSDT&limit=500"
        );
        assert!(
            asked.iter().all(|call| !call.contains("signature")),
            "{asked:?}"
        );
    }

    /// A pair that is listed with no step cannot be traded by its rules.
    #[tokio::test]
    async fn rejects_a_listing_without_a_step() {
        let router = binance_that(Seen::default(), |_, _| {
            let mut symbol = spot_symbol("TRADING");
            symbol["filters"][0]["tickSize"] = json!("0.00000000");
            answer(json!({ "symbols": [symbol] }))
        });
        let exchange = binance(&testutil::serve(router).await);
        let listing = exchange.listing(SPOT, "BTCUSDT").await;
        assert!(
            matches!(listing, Err(ExchangeError::InvalidResponse(_))),
            "{listing:?}"
        );
    }

    /// An order of Spot as it answers one.
    fn spot_order(id: &str, status: &str, executed: &str, paid: &str) -> serde_json::Value {
        json!({
            "symbol": "BTCUSDT", "orderId": 28, "orderListId": -1, "clientOrderId": id,
            "transactTime": 1_797_897_600_000_i64, "price": "0.00000000",
            "origQty": "0.01000000", "executedQty": executed,
            "origQuoteOrderQty": "0.000000", "cummulativeQuoteQty": paid, "status": status,
            "timeInForce": "GTC", "type": "MARKET", "side": "BUY"
        })
    }

    /// EXC-004, EXC-005: a market and a limit order on Spot, each with the
    /// client identifier that the service gave it, with the keys of its
    /// user (EXC-002).
    #[tokio::test]
    async fn places_an_entry_on_spot() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "POST /api/v3/order" if asked["type"] == "MARKET" => answer(spot_order(
                &asked["newClientOrderId"],
                "FILLED",
                "0.01000000",
                "881.23450000",
            )),
            "POST /api/v3/order" => answer(spot_order(
                &asked["newClientOrderId"],
                "NEW",
                "0.00000000",
                "0.00000000",
            )),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        let market = NewOrder {
            market: SPOT,
            pair: "BTCUSDT".to_owned(),
            client_order_id: "ecn-1".to_owned(),
            side: Side::Buy,
            kind: Kind::Market,
            quantity: decimal("0.01000"),
            price: None,
            // Spot has no such order: it is not sent.
            reduce_only: true,
        };
        let filled = exchange.place(&keys, &market).await.unwrap();
        assert_eq!(
            filled,
            OrderState {
                exchange_order_id: "28".to_owned(),
                state: State::Filled,
                filled_quantity: decimal("0.01000000"),
                average_price: Some(decimal("88123.45")),
            }
        );

        let limit = NewOrder {
            client_order_id: "ecn-2".to_owned(),
            side: Side::Sell,
            kind: Kind::Limit,
            price: Some(decimal("90000.10")),
            ..market.clone()
        };
        let resting = exchange.place(&keys, &limit).await.unwrap();
        assert_eq!(resting.state, State::New);
        assert_eq!(resting.average_price, None);

        assert_eq!(
            seen(&log),
            [
                "POST /api/v3/order symbol=BTCUSDT&side=BUY&quantity=0.01\
                 &newClientOrderId=ecn-1&newOrderRespType=RESULT&type=MARKET",
                "POST /api/v3/order symbol=BTCUSDT&side=SELL&quantity=0.01\
                 &newClientOrderId=ecn-2&newOrderRespType=RESULT&type=LIMIT&timeInForce=GTC\
                 &price=90000.1",
            ]
        );

        // A protective order is not placed as an entry, and a limit order
        // has a price.
        for wrong in [
            NewOrder {
                kind: Kind::StopLoss,
                ..market.clone()
            },
            NewOrder {
                kind: Kind::Limit,
                ..market.clone()
            },
        ] {
            let refused = exchange.place(&keys, &wrong).await;
            assert!(
                matches!(refused, Err(ExchangeError::Refused(_))),
                "{refused:?}"
            );
        }
        // With another key Binance takes nothing.
        let refused = exchange
            .place(&super::tests::keys("other", API_SECRET), &market)
            .await;
        assert!(matches!(refused, Err(ExchangeError::Auth)), "{refused:?}");
        assert_eq!(seen(&log).len(), 2);
    }

    /// EXC-004, RSK-004: on Spot the stop-loss and the take-profit of a
    /// position are one order list, of which one order cancels the other.
    #[tokio::test]
    async fn protects_a_spot_position_with_one_order_list() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "POST /api/v3/orderList/oco" => {
                let report = |id: &str, order: i64, kind: &str| {
                    json!({
                        "symbol": "BTCUSDT", "orderId": order, "orderListId": 7,
                        "clientOrderId": id, "transactTime": 1_797_897_600_000_i64,
                        "price": "0.00000000", "origQty": "0.01000000",
                        "executedQty": "0.00000000", "origQuoteOrderQty": "0.000000",
                        "cummulativeQuoteQty": "0.00000000", "status": "NEW",
                        "timeInForce": "GTC", "type": kind, "side": "SELL"
                    })
                };
                answer(json!({
                    "orderListId": 7, "contingencyType": "OCO", "listStatusType": "EXEC_STARTED",
                    "listOrderStatus": "EXECUTING", "symbol": "BTCUSDT",
                    "orders": [],
                    "orderReports": [
                        report(&asked["belowClientOrderId"], 31, "STOP_LOSS"),
                        report(&asked["aboveClientOrderId"], 32, "LIMIT_MAKER")
                    ]
                }))
            }
            "POST /api/v3/order" => answer(spot_order(
                &asked["newClientOrderId"],
                "NEW",
                "0.00000000",
                "0.00000000",
            )),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);
        let leg = |id: &str, trigger: &str| Leg {
            client_order_id: id.to_owned(),
            trigger: decimal(trigger),
        };

        let both = Protection {
            market: SPOT,
            pair: "BTCUSDT".to_owned(),
            side: Side::Sell,
            quantity: decimal("0.01"),
            stop_loss: Some(leg("ecn-sl", "86000.00")),
            take_profit: Some(leg("ecn-tp", "92000.50")),
        };
        let placed = exchange.protect(&keys, &both).await;
        let stop_loss = placed.stop_loss.unwrap().unwrap();
        let take_profit = placed.take_profit.unwrap().unwrap();
        assert_eq!(
            (stop_loss.exchange_order_id.as_str(), stop_loss.state),
            ("31", State::New)
        );
        assert_eq!(
            (take_profit.exchange_order_id.as_str(), take_profit.state),
            ("32", State::New)
        );

        // A stop-loss by itself is one order.
        let alone = Protection {
            take_profit: None,
            ..both.clone()
        };
        let placed = exchange.protect(&keys, &alone).await;
        assert!(placed.take_profit.is_none());
        assert_eq!(placed.stop_loss.unwrap().unwrap().state, State::New);

        // A position that sells takes its profit above the price, where the
        // order rests in the book, and stops its loss below it, at the
        // market.
        assert_eq!(
            seen(&log),
            [
                "POST /api/v3/orderList/oco symbol=BTCUSDT&side=SELL&quantity=0.01\
                 &aboveType=LIMIT_MAKER&abovePrice=92000.5&aboveClientOrderId=ecn-tp\
                 &belowType=STOP_LOSS&belowStopPrice=86000&belowClientOrderId=ecn-sl\
                 &newOrderRespType=RESULT",
                "POST /api/v3/order symbol=BTCUSDT&side=SELL&quantity=0.01\
                 &newClientOrderId=ecn-sl&newOrderRespType=RESULT&type=STOP_LOSS&stopPrice=86000",
            ]
        );
    }

    /// An order of Futures as it answers one.
    fn futures_order(id: i64, status: &str, executed: &str, average: &str) -> serde_json::Value {
        json!({
            "orderId": id, "symbol": "BTCUSDT", "status": status, "clientOrderId": "ecn-1",
            "price": "0.00", "avgPrice": average, "origQty": "0.020", "executedQty": executed,
            "cumQty": executed, "cumQuote": "0", "timeInForce": "GTC", "type": "MARKET",
            "reduceOnly": false, "closePosition": false, "side": "BUY", "positionSide": "BOTH",
            "stopPrice": "0.00", "updateTime": 1_797_897_600_000_i64
        })
    }

    /// EXC-004, EXC-005: an entry on Futures, and an exit that can only
    /// reduce the position.
    #[tokio::test]
    async fn places_an_entry_and_an_exit_on_futures() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "POST /fapi/v1/order" if asked["type"] == "MARKET" => {
                answer(futures_order(501, "FILLED", "0.020", "88100.50000"))
            }
            "POST /fapi/v1/order" => answer(futures_order(502, "NEW", "0", "0.00000")),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        let entry = NewOrder {
            market: FUTURES,
            pair: "BTCUSDT".to_owned(),
            client_order_id: "ecn-1".to_owned(),
            side: Side::Buy,
            kind: Kind::Market,
            quantity: decimal("0.020"),
            price: None,
            reduce_only: false,
        };
        let filled = exchange.place(&keys, &entry).await.unwrap();
        assert_eq!(
            filled,
            OrderState {
                exchange_order_id: "501".to_owned(),
                state: State::Filled,
                filled_quantity: decimal("0.020"),
                average_price: Some(decimal("88100.50000")),
            }
        );
        let exit = NewOrder {
            client_order_id: "ecn-2".to_owned(),
            side: Side::Sell,
            kind: Kind::Limit,
            price: Some(decimal("90000")),
            reduce_only: true,
            ..entry.clone()
        };
        let resting = exchange.place(&keys, &exit).await.unwrap();
        assert_eq!((resting.state, resting.average_price), (State::New, None));

        assert_eq!(
            seen(&log),
            [
                "POST /fapi/v1/order symbol=BTCUSDT&side=BUY&quantity=0.02\
                 &newClientOrderId=ecn-1&newOrderRespType=RESULT&type=MARKET",
                "POST /fapi/v1/order symbol=BTCUSDT&side=SELL&quantity=0.02\
                 &newClientOrderId=ecn-2&newOrderRespType=RESULT&type=LIMIT&timeInForce=GTC\
                 &price=90000&reduceOnly=true",
            ]
        );
    }

    /// A conditional order of Futures as it answers one.
    fn algo_order(id: &str, status: &str, actual: &str) -> serde_json::Value {
        json!({
            "algoId": 2_146_760, "clientAlgoId": id, "algoType": "CONDITIONAL",
            "orderType": "STOP_MARKET", "symbol": "BTCUSDT", "side": "SELL",
            "positionSide": "BOTH", "quantity": "0.020", "algoStatus": status,
            "actualOrderId": actual, "actualPrice": "0", "triggerPrice": "86000.0",
            "workingType": "CONTRACT_PRICE", "reduceOnly": true, "closePosition": false,
            "createTime": 1_797_897_600_000_i64, "triggerTime": 0
        })
    }

    /// EXC-004, RSK-004: on Futures a stop-loss and a take-profit are
    /// conditional orders that can only reduce the position, and Binance
    /// takes them at its Algo Order endpoints only.
    #[tokio::test]
    async fn protects_a_futures_position_with_conditional_orders() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "POST /fapi/v1/algoOrder" if asked["type"] == "TAKE_PROFIT_MARKET" => {
                declined(-2021, "Order would immediately trigger.")
            }
            "POST /fapi/v1/algoOrder" => answer(algo_order(&asked["clientAlgoId"], "NEW", "")),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let protection = Protection {
            market: FUTURES,
            pair: "BTCUSDT".to_owned(),
            side: Side::Sell,
            quantity: decimal("0.020"),
            stop_loss: Some(Leg {
                client_order_id: "ecn-sl".to_owned(),
                trigger: decimal("86000.0"),
            }),
            take_profit: Some(Leg {
                client_order_id: "ecn-tp".to_owned(),
                trigger: decimal("92000.5"),
            }),
        };

        let placed = exchange
            .protect(&keys(API_KEY, API_SECRET), &protection)
            .await;
        // Each rests by itself: one is placed though the other is declined.
        let stop_loss = placed.stop_loss.unwrap().unwrap();
        assert_eq!(
            stop_loss,
            OrderState {
                exchange_order_id: "2146760".to_owned(),
                state: State::New,
                filled_quantity: Decimal::ZERO,
                average_price: None,
            }
        );
        let declined = placed.take_profit.unwrap().unwrap_err();
        assert_eq!(
            declined.to_string(),
            "exchange refused: the order would trigger at once"
        );
        assert!(!declined.outcome_unknown());

        assert_eq!(
            seen(&log),
            [
                "POST /fapi/v1/algoOrder algoType=CONDITIONAL&symbol=BTCUSDT&side=SELL\
                 &type=STOP_MARKET&quantity=0.02&triggerPrice=86000&workingType=CONTRACT_PRICE\
                 &reduceOnly=true&clientAlgoId=ecn-sl",
                "POST /fapi/v1/algoOrder algoType=CONDITIONAL&symbol=BTCUSDT&side=SELL\
                 &type=TAKE_PROFIT_MARKET&quantity=0.02&triggerPrice=92000.5\
                 &workingType=CONTRACT_PRICE&reduceOnly=true&clientAlgoId=ecn-tp",
            ]
        );
    }

    /// EXC-005, EXC-007: what became of an order is asked by the client
    /// identifier of the service, and Binance may not know it. A
    /// conditional order that it says it does not know is looked for among
    /// those that rest on the pair: Binance says so of one that rests.
    #[tokio::test]
    async fn asks_what_became_of_an_order() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "GET /api/v3/order" => match asked.get("origClientOrderId").map(String::as_str) {
                Some("ecn-1") => answer(spot_order(
                    "ecn-1",
                    "PARTIALLY_FILLED",
                    "0.00400000",
                    "352.40000000",
                )),
                Some(_) => declined(-2013, "Order does not exist."),
                // By the identifier of the exchange.
                None => answer(spot_order("other", "EXPIRED", "0.00000000", "0.00000000")),
            },
            "GET /fapi/v1/order" => match asked.get("origClientOrderId").map(String::as_str) {
                Some("ecn-1") => answer(futures_order(501, "CANCELED", "0", "0.00000")),
                Some(_) => declined(-2013, "Order does not exist."),
                // The order that a conditional order became.
                None => answer(futures_order(777, "FILLED", "0.020", "85990.10")),
            },
            "GET /fapi/v1/algoOrder" => match asked["clientAlgoId"].as_str() {
                "ecn-resting" => answer(algo_order("ecn-resting", "NEW", "")),
                "ecn-cancelled" => answer(algo_order("ecn-cancelled", "CANCELED", "")),
                "ecn-triggered" => answer(algo_order("ecn-triggered", "TRIGGERED", "777")),
                "ecn-odd" => answer(algo_order("ecn-odd", "SOMETHING_NEW", "")),
                _ => declined(-2013, "Order does not exist."),
            },
            // One rests that Binance says it does not know.
            "GET /fapi/v1/openAlgoOrders" => answer(json!([
                algo_order("ecn-other", "NEW", ""),
                algo_order("ecn-overlooked", "NEW", ""),
            ])),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        let spot = exchange
            .order(&keys, &order(SPOT, Kind::Limit, "ecn-1"))
            .await;
        let spot = spot.unwrap().unwrap();
        assert_eq!(spot.state, State::PartiallyFilled);
        assert_eq!(spot.filled_quantity, decimal("0.004"));
        assert_eq!(spot.average_price, Some(decimal("88100")));
        let unknown = exchange
            .order(&keys, &order(SPOT, Kind::Limit, "ecn-9"))
            .await;
        assert_eq!(unknown.unwrap(), None);
        // A cancellation gives an order of Spot another client identifier,
        // so it is asked by the exchange's where the service has it.
        let known = OrderRef {
            exchange_order_id: Some("28".to_owned()),
            ..order(SPOT, Kind::StopLoss, "ecn-sl")
        };
        let ended = exchange.order(&keys, &known).await.unwrap().unwrap();
        assert_eq!(ended.state, State::Expired);

        let futures = exchange
            .order(&keys, &order(FUTURES, Kind::Market, "ecn-1"))
            .await;
        assert_eq!(futures.unwrap().unwrap().state, State::Canceled);
        let unknown = exchange
            .order(&keys, &order(FUTURES, Kind::Market, "ecn-9"))
            .await;
        assert_eq!(unknown.unwrap(), None);

        // A conditional order is asked where it was placed. Once it has
        // triggered, its state is that of the order it became.
        let conditional = |id: &str| order(FUTURES, Kind::StopLoss, id);
        let resting = exchange.order(&keys, &conditional("ecn-resting")).await;
        assert_eq!(resting.unwrap().unwrap().state, State::New);
        let cancelled = exchange.order(&keys, &conditional("ecn-cancelled")).await;
        assert_eq!(cancelled.unwrap().unwrap().state, State::Canceled);
        let triggered = exchange.order(&keys, &conditional("ecn-triggered")).await;
        assert_eq!(
            triggered.unwrap().unwrap(),
            OrderState {
                exchange_order_id: "777".to_owned(),
                state: State::Filled,
                filled_quantity: decimal("0.020"),
                average_price: Some(decimal("85990.10")),
            }
        );
        // Binance knows none, and none rests on the pair.
        let unknown = exchange.order(&keys, &conditional("ecn-9")).await;
        assert_eq!(unknown.unwrap(), None);
        // Binance says that it knows none of an order that rests. It is not
        // taken at its word: the order is there, and is not placed again.
        let overlooked = exchange.order(&keys, &conditional("ecn-overlooked")).await;
        assert_eq!(
            overlooked.unwrap().unwrap(),
            OrderState {
                exchange_order_id: "2146760".to_owned(),
                state: State::New,
                filled_quantity: Decimal::ZERO,
                average_price: None,
            }
        );
        // A state that is not documented is not guessed at.
        let odd = exchange.order(&keys, &conditional("ecn-odd")).await;
        assert!(
            matches!(odd, Err(ExchangeError::InvalidResponse(_))),
            "{odd:?}"
        );

        assert_eq!(
            seen(&log),
            [
                "GET /api/v3/order symbol=BTCUSDT&origClientOrderId=ecn-1",
                "GET /api/v3/order symbol=BTCUSDT&origClientOrderId=ecn-9",
                "GET /api/v3/order symbol=BTCUSDT&orderId=28",
                "GET /fapi/v1/order symbol=BTCUSDT&origClientOrderId=ecn-1",
                "GET /fapi/v1/order symbol=BTCUSDT&origClientOrderId=ecn-9",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-resting",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-cancelled",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-triggered",
                "GET /fapi/v1/order symbol=BTCUSDT&orderId=777",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-9",
                "GET /fapi/v1/openAlgoOrders symbol=BTCUSDT",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-overlooked",
                "GET /fapi/v1/openAlgoOrders symbol=BTCUSDT",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-odd",
            ]
        );
    }

    /// EXC-007: the orders that rest on a pair are read from the exchange
    /// by their client identifiers, the conditional ones of Futures among
    /// them, whoever placed them.
    #[tokio::test]
    async fn reads_the_orders_that_rest_on_a_pair() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "GET /api/v3/openOrders" if asked["symbol"] == "BTCUSDT" => answer(json!([
                spot_order("ecn-sl", "NEW", "0.00000000", "0.00000000"),
                spot_order("ecn-tp", "NEW", "0.00000000", "0.00000000"),
            ])),
            "GET /fapi/v1/openAlgoOrders" if asked["symbol"] == "BTCUSDT" => answer(json!([
                algo_order("ecn-sl", "NEW", ""),
                algo_order("placed-by-hand", "NEW", ""),
            ])),
            "GET /fapi/v1/openOrders" if asked["symbol"] == "BTCUSDT" => answer(json!([{
                "orderId": 502, "clientOrderId": "ecn-entry", "symbol": "BTCUSDT",
                "status": "NEW", "executedQty": "0", "origQty": "0.020", "type": "LIMIT"
            }])),
            "GET /api/v3/openOrders"
            | "GET /fapi/v1/openAlgoOrders"
            | "GET /fapi/v1/openOrders" => answer(json!([])),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        let spot = exchange.resting(&keys, SPOT, "BTCUSDT").await.unwrap();
        assert_eq!(spot, ["ecn-sl", "ecn-tp"]);
        let futures = exchange.resting(&keys, FUTURES, "BTCUSDT").await.unwrap();
        assert_eq!(futures, ["ecn-sl", "placed-by-hand", "ecn-entry"]);
        let none = exchange.resting(&keys, SPOT, "ETHUSDT").await.unwrap();
        assert!(none.is_empty());
        let none = exchange.resting(&keys, FUTURES, "ETHUSDT").await.unwrap();
        assert!(none.is_empty());

        assert_eq!(
            seen(&log),
            [
                "GET /api/v3/openOrders symbol=BTCUSDT",
                "GET /fapi/v1/openAlgoOrders symbol=BTCUSDT",
                "GET /fapi/v1/openOrders symbol=BTCUSDT",
                "GET /api/v3/openOrders symbol=ETHUSDT",
                "GET /fapi/v1/openAlgoOrders symbol=ETHUSDT",
                "GET /fapi/v1/openOrders symbol=ETHUSDT",
            ]
        );
    }

    /// An order is cancelled, and the answer is the order as it is then:
    /// one that was filled first is told as filled.
    #[tokio::test]
    async fn cancels_an_order() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "DELETE /api/v3/order" => match asked["origClientOrderId"].as_str() {
                "ecn-1" => {
                    let mut cancelled = spot_order("cancel-1", "CANCELED", "0.00000000", "0.0");
                    cancelled["origClientOrderId"] = json!("ecn-1");
                    answer(cancelled)
                }
                // One order of a list: the list goes, and the answer is the
                // list.
                "ecn-sl" => {
                    let report = |id: &str, order: i64| {
                        let mut report = spot_order("cancel-2", "CANCELED", "0.00000000", "0.0");
                        report["origClientOrderId"] = json!(id);
                        report["orderId"] = json!(order);
                        report
                    };
                    answer(json!({
                        "orderListId": 7, "contingencyType": "OCO",
                        "listStatusType": "ALL_DONE", "listOrderStatus": "ALL_DONE",
                        "orders": [],
                        "orderReports": [report("ecn-tp", 32), report("ecn-sl", 31)]
                    }))
                }
                _ => declined(-2011, "Unknown order sent."),
            },
            "GET /api/v3/order" if asked["origClientOrderId"] == "ecn-filled" => answer(
                spot_order("ecn-filled", "FILLED", "0.01000000", "881.23450000"),
            ),
            "GET /api/v3/order" => declined(-2013, "Order does not exist."),
            "DELETE /fapi/v1/order" if asked["origClientOrderId"] == "ecn-1" => {
                answer(futures_order(501, "CANCELED", "0.008", "88000.0"))
            }
            "DELETE /fapi/v1/order" => declined(-2011, "Unknown order sent."),
            "GET /fapi/v1/order" => declined(-2013, "Order does not exist."),
            "DELETE /fapi/v1/algoOrder" if asked["clientAlgoId"] == "ecn-sl" => answer(json!({
                "algoId": 2_146_760, "clientAlgoId": "ecn-sl", "code": "200", "msg": "success"
            })),
            "DELETE /fapi/v1/algoOrder" => declined(-2011, "Unknown order sent."),
            "GET /fapi/v1/algoOrder" => answer(algo_order("ecn-tp", "FINISHED", "")),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);
        let cancel = async |order: OrderRef| exchange.cancel(&keys, &order).await.unwrap();

        let cancelled = cancel(order(SPOT, Kind::Limit, "ecn-1")).await.unwrap();
        assert_eq!(cancelled.state, State::Canceled);
        let of_a_list = cancel(order(SPOT, Kind::StopLoss, "ecn-sl")).await.unwrap();
        assert_eq!(
            (of_a_list.exchange_order_id.as_str(), of_a_list.state),
            ("31", State::Canceled)
        );
        // Filled before it could be cancelled.
        let filled = cancel(order(SPOT, Kind::Limit, "ecn-filled"))
            .await
            .unwrap();
        assert_eq!(filled.state, State::Filled);
        assert_eq!(cancel(order(SPOT, Kind::Limit, "ecn-9")).await, None);

        // What was filled of a cancelled order stays filled.
        let partly = cancel(order(FUTURES, Kind::Limit, "ecn-1")).await.unwrap();
        assert_eq!(
            (partly.state, partly.filled_quantity),
            (State::Canceled, decimal("0.008"))
        );
        assert_eq!(cancel(order(FUTURES, Kind::Limit, "ecn-9")).await, None);
        let conditional = cancel(order(FUTURES, Kind::StopLoss, "ecn-sl"))
            .await
            .unwrap();
        assert_eq!(
            (conditional.exchange_order_id.as_str(), conditional.state),
            ("2146760", State::Canceled)
        );
        let ended = cancel(order(FUTURES, Kind::TakeProfit, "ecn-tp"))
            .await
            .unwrap();
        assert_eq!(ended.state, State::Expired);

        let sent = seen(&log);
        assert_eq!(
            sent[0],
            "DELETE /api/v3/order symbol=BTCUSDT&origClientOrderId=ecn-1"
        );
        assert_eq!(
            sent[sent.len() - 3..],
            [
                "DELETE /fapi/v1/algoOrder clientAlgoId=ecn-sl",
                "DELETE /fapi/v1/algoOrder clientAlgoId=ecn-tp",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-tp",
            ]
        );
    }

    /// EXC-010: every execution of an order is read with its fee and the
    /// asset that the fee was charged in.
    #[tokio::test]
    async fn reads_the_fills_of_an_order_with_their_fees() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "GET /api/v3/order" => {
                answer(spot_order("ecn-1", "FILLED", "0.01000000", "881.23450000"))
            }
            "GET /api/v3/myTrades" => answer(json!([
                { "symbol": "BTCUSDT", "id": 9002, "orderId": 28, "price": "88124.00000000",
                  "qty": "0.00600000", "quoteQty": "528.744", "commission": "0.00000600",
                  "commissionAsset": "BTC", "time": 1_797_897_601_000_i64, "isBuyer": true,
                  "isMaker": false },
                { "symbol": "BTCUSDT", "id": 9001, "orderId": 28, "price": "88122.62500000",
                  "qty": "0.00400000", "quoteQty": "352.4905", "commission": "0.00011000",
                  "commissionAsset": "BNB", "time": 1_797_897_600_000_i64, "isBuyer": true,
                  "isMaker": false }
            ])),
            "GET /fapi/v1/algoOrder" if asked["clientAlgoId"] == "ecn-sl" => {
                answer(algo_order("ecn-sl", "FINISHED", "777"))
            }
            "GET /fapi/v1/algoOrder" => answer(algo_order("ecn-tp", "NEW", "")),
            "GET /fapi/v1/userTrades" => answer(json!([
                { "symbol": "BTCUSDT", "id": 698_759, "orderId": 777, "side": "SELL",
                  "price": "85990.10", "qty": "0.020", "realizedPnl": "-42.2",
                  "quoteQty": "1719.802", "commission": "0.85990100",
                  "commissionAsset": "USDT", "time": 1_797_897_660_000_i64, "buyer": false,
                  "maker": false }
            ])),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        // Oldest first, whatever the order of the answer.
        let fills = exchange
            .fills(&keys, &order(SPOT, Kind::Market, "ecn-1"))
            .await
            .unwrap();
        assert_eq!(
            fills,
            [
                Fill {
                    exchange_trade_id: "9001".to_owned(),
                    price: decimal("88122.62500000"),
                    quantity: decimal("0.00400000"),
                    fee: decimal("0.00011000"),
                    fee_asset: "BNB".to_owned(),
                    at: at(0),
                },
                Fill {
                    exchange_trade_id: "9002".to_owned(),
                    price: decimal("88124.00000000"),
                    quantity: decimal("0.00600000"),
                    fee: decimal("0.00000600"),
                    fee_asset: "BTC".to_owned(),
                    at: at(0) + chrono::TimeDelta::seconds(1),
                },
            ]
        );
        // The fills of a conditional order are those of the order it
        // became. One that has not triggered has none.
        let stopped = exchange
            .fills(&keys, &order(FUTURES, Kind::StopLoss, "ecn-sl"))
            .await;
        let stopped = stopped.unwrap();
        assert_eq!(stopped.len(), 1);
        assert_eq!(stopped[0].exchange_trade_id, "698759");
        assert_eq!(stopped[0].fee, decimal("0.85990100"));
        assert_eq!(stopped[0].fee_asset, "USDT");
        assert_eq!(stopped[0].at, at(1));
        let resting = exchange
            .fills(&keys, &order(FUTURES, Kind::TakeProfit, "ecn-tp"))
            .await;
        assert_eq!(resting.unwrap(), []);

        assert_eq!(
            seen(&log),
            [
                "GET /api/v3/order symbol=BTCUSDT&origClientOrderId=ecn-1",
                "GET /api/v3/myTrades symbol=BTCUSDT&orderId=28&limit=1000",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-sl",
                "GET /fapi/v1/userTrades symbol=BTCUSDT&orderId=777&limit=1000",
                "GET /fapi/v1/algoOrder clientAlgoId=ecn-tp",
            ]
        );
    }

    /// EXC-007, EXC-010: what an account holds, and what a position paid in
    /// funding, are read from the exchange.
    #[tokio::test]
    async fn reads_what_an_account_holds() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            "GET /api/v3/account" => answer(json!({
                "canTrade": true,
                "balances": [
                    { "asset": "BTC", "free": "0.00400000", "locked": "0.01000000" },
                    { "asset": "USDT", "free": "120.50000000", "locked": "0.00000000" }
                ]
            })),
            "GET /fapi/v3/positionRisk" if asked["symbol"] == "BTCUSDT" => answer(json!([
                { "symbol": "BTCUSDT", "positionSide": "BOTH", "positionAmt": "-0.020",
                  "entryPrice": "88100.5", "markPrice": "88000.1", "unRealizedProfit": "2.0",
                  "liquidationPrice": "104500.25", "isolatedMargin": "352.40",
                  "isolatedWallet": "350.4", "notional": "-1760.0", "marginAsset": "USDT" }
            ])),
            "GET /fapi/v3/positionRisk" => answer(json!([])),
            "GET /fapi/v1/income" => answer(json!([
                { "symbol": "BTCUSDT", "incomeType": "FUNDING_FEE", "income": "-0.17620000",
                  "asset": "USDT", "time": 1_797_897_600_000_i64, "tranId": 1 },
                { "symbol": "BTCUSDT", "incomeType": "FUNDING_FEE", "income": "0.05000000",
                  "asset": "USDT", "time": 1_797_926_400_000_i64, "tranId": 2 }
            ])),
            "GET /fapi/v1/positionSide/dual" => answer(json!({ "dualSidePosition": false })),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        // On Spot what the account has of the asset, free or locked in the
        // orders that protect a position.
        let spot = exchange
            .holding(&keys, SPOT, "BTCUSDT", "BTC")
            .await
            .unwrap();
        assert_eq!(spot.quantity, decimal("0.014"));
        assert_eq!((spot.margin, spot.liquidation_price), (None, None));
        let none = exchange
            .holding(&keys, SPOT, "ETHUSDT", "ETH")
            .await
            .unwrap();
        assert_eq!(none.quantity, Decimal::ZERO);

        // On Futures the position, short below zero, with the margin and
        // the liquidation price as Binance holds them.
        let short = exchange
            .holding(&keys, FUTURES, "BTCUSDT", "BTC")
            .await
            .unwrap();
        assert_eq!(
            short,
            Holding {
                quantity: decimal("-0.020"),
                margin: Some(decimal("352.40")),
                liquidation_price: Some(decimal("104500.25")),
            }
        );
        let none = exchange
            .holding(&keys, FUTURES, "ETHUSDT", "ETH")
            .await
            .unwrap();
        assert_eq!(
            none,
            Holding {
                quantity: Decimal::ZERO,
                margin: None,
                liquidation_price: None
            }
        );

        // Paid 0.1762 and received 0.05.
        let paid = exchange
            .funding_paid(&keys, "BTCUSDT", at(0), at(600))
            .await
            .unwrap();
        assert_eq!(paid, decimal("0.1262"));
        assert!(exchange.one_way_mode(&keys).await.unwrap());

        let end = at(600).timestamp_millis() - 1;
        let start = at(0).timestamp_millis();
        assert_eq!(
            seen(&log),
            [
                "GET /api/v3/account omitZeroBalances=true".to_owned(),
                "GET /api/v3/account omitZeroBalances=true".to_owned(),
                "GET /fapi/v3/positionRisk symbol=BTCUSDT".to_owned(),
                "GET /fapi/v3/positionRisk symbol=ETHUSDT".to_owned(),
                format!(
                    "GET /fapi/v1/income symbol=BTCUSDT&incomeType=FUNDING_FEE\
                     &startTime={start}&endTime={end}&limit=1000"
                ),
                "GET /fapi/v1/positionSide/dual".to_owned(),
            ]
        );
    }

    /// EXC-006: before an entry the margin of the pair is set to isolated
    /// and its leverage to the agent's. The position mode is read and never
    /// set.
    #[tokio::test]
    async fn sets_isolated_margin_and_the_leverage() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| match call {
            // It is isolated already.
            "POST /fapi/v1/marginType" if asked["symbol"] == "BTCUSDT" => {
                declined(-4046, "No need to change margin type.")
            }
            "POST /fapi/v1/marginType" if asked["symbol"] == "SOLUSDT" => declined(
                -4048,
                "Margin type cannot be changed if there exists position.",
            ),
            // A conditional order rests on the pair. Binance names the
            // position mode, which nothing asked it to change.
            "POST /fapi/v1/marginType" if asked["symbol"] == "ADAUSDT" => declined(
                -4067,
                "Position side cannot be changed if there exists open orders.",
            ),
            "POST /fapi/v1/marginType" => answer(json!({ "code": 200, "msg": "success" })),
            "POST /fapi/v1/leverage" if asked["symbol"] == "XRPUSDT" => answer(json!({
                "leverage": 3, "maxNotionalValue": "1000000", "symbol": "XRPUSDT"
            })),
            "POST /fapi/v1/leverage" => answer(json!({
                "leverage": 5, "maxNotionalValue": "1000000", "symbol": asked["symbol"]
            })),
            "GET /fapi/v1/positionSide/dual" => answer(json!({ "dualSidePosition": true })),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);

        exchange.prepare_futures(&keys, "BTCUSDT", 5).await.unwrap();
        exchange.prepare_futures(&keys, "ETHUSDT", 5).await.unwrap();
        // The pair has a position with shared margin: nothing is opened on
        // top of it.
        let held = exchange
            .prepare_futures(&keys, "SOLUSDT", 5)
            .await
            .unwrap_err();
        assert!(matches!(held, ExchangeError::Refused(_)), "{held:?}");
        // The pair has orders: the refusal says so, in words of the service.
        let resting = exchange
            .prepare_futures(&keys, "ADAUSDT", 5)
            .await
            .unwrap_err();
        assert_eq!(
            resting.to_string(),
            "exchange refused: the pair has orders on the exchange, and its margin and leverage \
             cannot be set while they rest"
        );
        // Binance set another leverage than was asked.
        let other = exchange
            .prepare_futures(&keys, "XRPUSDT", 5)
            .await
            .unwrap_err();
        assert!(matches!(other, ExchangeError::Refused(_)), "{other:?}");
        // Hedge mode is told, and nothing is sent to change it.
        assert!(!exchange.one_way_mode(&keys).await.unwrap());

        assert_eq!(
            seen(&log),
            [
                "POST /fapi/v1/marginType symbol=BTCUSDT&marginType=ISOLATED",
                "POST /fapi/v1/leverage symbol=BTCUSDT&leverage=5",
                "POST /fapi/v1/marginType symbol=ETHUSDT&marginType=ISOLATED",
                "POST /fapi/v1/leverage symbol=ETHUSDT&leverage=5",
                "POST /fapi/v1/marginType symbol=SOLUSDT&marginType=ISOLATED",
                "POST /fapi/v1/marginType symbol=ADAUSDT&marginType=ISOLATED",
                "POST /fapi/v1/marginType symbol=XRPUSDT&marginType=ISOLATED",
                "POST /fapi/v1/leverage symbol=XRPUSDT&leverage=5",
                "GET /fapi/v1/positionSide/dual",
            ]
        );
    }

    /// EXC-005: an order that Binance declines is told from one whose
    /// outcome is not known, and an order that Binance has already is that
    /// order and no second one.
    #[tokio::test]
    async fn tells_a_declined_order_from_an_unknown_outcome() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, asked| {
            let id = asked.get("newClientOrderId").map_or("", String::as_str);
            match (call, id) {
                ("POST /fapi/v1/order", "ecn-poor") => declined(-2019, "Margin is insufficient."),
                ("POST /fapi/v1/order", "ecn-small") => declined(
                    -4164,
                    "Order's notional must be no smaller than 100 (unless you choose reduce only).",
                ),
                ("POST /fapi/v1/order", "ecn-odd") => declined(-4999, "Something new."),
                ("POST /fapi/v1/order", "ecn-lost") => {
                    let body = json!({
                        "code": -1007,
                        "msg": "Timeout waiting for response from backend server."
                    });
                    (StatusCode::REQUEST_TIMEOUT, Json(body)).into_response()
                }
                ("POST /fapi/v1/order", "ecn-down") => {
                    let body = json!({ "code": -1000, "msg": "Unknown error." });
                    (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response()
                }
                ("POST /fapi/v1/order", "ecn-twice") => {
                    declined(-4116, "ClientOrderId is duplicated.")
                }
                ("POST /api/v3/order", "ecn-twice") => declined(-2010, "Duplicate order sent."),
                ("POST /api/v3/order", "ecn-poor") => declined(
                    -2010,
                    "Account has insufficient balance for requested action.",
                ),
                ("POST /api/v3/order", "ecn-small") => declined(-1013, "Filter failure: NOTIONAL"),
                ("POST /api/v3/order", _) => declined(-1013, "Filter failure: <b>not a rule</b>"),
                ("GET /fapi/v1/order", _) => {
                    answer(futures_order(501, "FILLED", "0.020", "88100.5"))
                }
                ("GET /api/v3/order", _) => {
                    answer(spot_order("ecn-twice", "NEW", "0.00000000", "0.00000000"))
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        });
        let exchange = binance(&testutil::serve(router).await);
        let keys = keys(API_KEY, API_SECRET);
        let place = async |market: MarketType, id: &str| {
            let order = NewOrder {
                market,
                pair: "BTCUSDT".to_owned(),
                client_order_id: id.to_owned(),
                side: Side::Buy,
                kind: Kind::Market,
                quantity: decimal("0.020"),
                price: None,
                reduce_only: false,
            };
            exchange.place(&keys, &order).await
        };

        // Declined: nothing was placed. The reason is in the service's own
        // words, and what Binance wrote is not passed on.
        for (market, id, reason) in [
            (
                FUTURES,
                "ecn-poor",
                "the account has not enough balance or margin",
            ),
            (
                FUTURES,
                "ecn-small",
                "the order is worth less than the exchange accepts",
            ),
            (FUTURES, "ecn-odd", "code -4999"),
            (SPOT, "ecn-poor", "the account has not enough balance"),
            (
                SPOT,
                "ecn-small",
                "the order breaks the exchange's rule NOTIONAL",
            ),
            (SPOT, "ecn-odd", "code -1013"),
        ] {
            let declined = place(market, id).await.unwrap_err();
            assert_eq!(declined.to_string(), format!("exchange refused: {reason}"));
            assert!(!declined.outcome_unknown(), "{id}");
        }

        // Not known: the order may have been placed all the same.
        let lost = place(FUTURES, "ecn-lost").await.unwrap_err();
        assert!(matches!(lost, ExchangeError::Timeout), "{lost:?}");
        let down = place(FUTURES, "ecn-down").await.unwrap_err();
        assert!(matches!(down, ExchangeError::Unavailable(_)), "{down:?}");
        assert!(lost.outcome_unknown() && down.outcome_unknown());

        // Binance has an order with this identifier: that is the order.
        let twice = place(FUTURES, "ecn-twice").await.unwrap();
        assert_eq!(
            (twice.exchange_order_id.as_str(), twice.state),
            ("501", State::Filled)
        );
        let twice = place(SPOT, "ecn-twice").await.unwrap();
        assert_eq!(twice.state, State::New);
        let sent = seen(&log);
        assert_eq!(
            sent[sent.len() - 3..],
            [
                "GET /fapi/v1/order symbol=BTCUSDT&origClientOrderId=ecn-twice".to_owned(),
                "POST /api/v3/order symbol=BTCUSDT&side=BUY&quantity=0.02\
                 &newClientOrderId=ecn-twice&newOrderRespType=RESULT&type=MARKET"
                    .to_owned(),
                "GET /api/v3/order symbol=BTCUSDT&origClientOrderId=ecn-twice".to_owned(),
            ]
        );
    }

    /// EXC-009: after Binance signals a breach nothing more is sent for the
    /// time it names, and after it signals a ban nothing at all.
    #[tokio::test]
    async fn sends_nothing_after_a_breach_or_a_ban() {
        for (status, expected_first, expected_then) in [
            (
                StatusCode::TOO_MANY_REQUESTS,
                ExchangeError::RateLimited,
                ExchangeError::RateLimited,
            ),
            (
                StatusCode::IM_A_TEAPOT,
                ExchangeError::Banned,
                ExchangeError::Banned,
            ),
        ] {
            let log = Seen::default();
            let router = binance_that(log.clone(), move |_, _| {
                let body = json!({ "code": -1003, "msg": "Too many requests." });
                (status, [("Retry-After", "30")], Json(body)).into_response()
            });
            let exchange = binance(&testutil::serve(router).await);
            let keys = keys(API_KEY, API_SECRET);

            let first = exchange.price(FUTURES, "BTCUSDT").await.unwrap_err();
            assert_eq!(first.to_string(), expected_first.to_string());
            // Neither a read nor an order goes out, with or without a key.
            let then = exchange.price(FUTURES, "BTCUSDT").await.unwrap_err();
            assert_eq!(then.to_string(), expected_then.to_string());
            let cancelled = exchange
                .cancel(&keys, &order(FUTURES, Kind::Limit, "ecn-1"))
                .await;
            assert_eq!(
                cancelled.unwrap_err().to_string(),
                expected_then.to_string()
            );
            assert_eq!(seen(&log).len(), 1, "{status}");
            // The other host has its own limit.
            assert!(exchange.price(SPOT, "BTCUSDT").await.is_err());
            assert_eq!(seen(&log).len(), 2, "{status}");
        }
    }

    /// EXC-012: whether a market is open. Binance tells of a maintenance of
    /// Spot. Futures answers or it does not.
    #[tokio::test]
    async fn tells_whether_a_market_is_open() {
        let maintenance = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let told = maintenance.clone();
        let router = binance_that(Seen::default(), move |call, _| match call {
            "GET /sapi/v1/system/status" => {
                let status = i64::from(told.load(std::sync::atomic::Ordering::SeqCst));
                answer(json!({ "status": status, "msg": "normal" }))
            }
            "GET /fapi/v1/time" if told.load(std::sync::atomic::Ordering::SeqCst) => {
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            }
            "GET /fapi/v1/time" => answer(json!({ "serverTime": 1_797_870_999_000_i64 })),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);

        assert!(exchange.open(SPOT).await.unwrap());
        assert!(exchange.open(FUTURES).await.unwrap());
        maintenance.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(!exchange.open(SPOT).await.unwrap());
        let down = exchange.open(FUTURES).await;
        assert!(
            matches!(down, Err(ExchangeError::Unavailable(_))),
            "{down:?}"
        );
    }

    /// EXC-011: the fundings that Binance published, for a simulated
    /// position, with no key.
    #[tokio::test]
    async fn reads_the_fundings_of_a_contract() {
        let log = Seen::default();
        let router = binance_that(log.clone(), |call, _| match call {
            "GET /fapi/v1/fundingRate" => answer(json!([
                { "symbol": "BTCUSDT", "fundingRate": "0.00010000",
                  "fundingTime": 1_797_897_600_000_i64, "markPrice": "88123.45678901" },
                { "symbol": "BTCUSDT", "fundingRate": "-0.00002500",
                  "fundingTime": 1_797_926_400_000_i64, "markPrice": "87900.00000000" }
            ])),
            _ => StatusCode::NOT_FOUND.into_response(),
        });
        let exchange = binance(&testutil::serve(router).await);

        let fundings = exchange
            .funding_history("BTCUSDT", at(0), at(600))
            .await
            .unwrap();
        assert_eq!(
            fundings,
            [
                FundingEvent {
                    at: at(0),
                    rate: decimal("0.00010000"),
                    mark_price: decimal("88123.45678901"),
                },
                FundingEvent {
                    at: at(480),
                    rate: decimal("-0.00002500"),
                    mark_price: decimal("87900.00000000"),
                },
            ]
        );
        // Nothing lies in an empty span, and nothing is asked.
        let none = exchange
            .funding_history("BTCUSDT", at(600), at(600))
            .await
            .unwrap();
        assert_eq!(none, []);
        let end = at(600).timestamp_millis() - 1;
        let start = at(0).timestamp_millis();
        assert_eq!(
            seen(&log),
            [format!(
                "GET /fapi/v1/fundingRate symbol=BTCUSDT&startTime={start}&endTime={end}&limit=1000"
            )]
        );
    }

    /// What is signed is what is sent: a value is percent-encoded first.
    #[test]
    fn a_value_is_encoded_before_it_is_signed() {
        assert_eq!(encoded("ecn-0f3a_B.9~"), "ecn-0f3a_B.9~");
        assert_eq!(encoded("a b/c:d&e=f"), "a%20b%2Fc%3Ad%26e%3Df");
        assert_eq!(encoded("é"), "%C3%A9");
        assert_eq!(written(decimal("0.00100000")), "0.001");
        assert_eq!(written(decimal("90000")), "90000");
        assert_eq!(written(decimal("0.000000010")), "0.00000001");
    }

    /// RSK-009: the service never withdraws or transfers funds, and holds no
    /// function that does. It calls these endpoints of Binance and no
    /// other, and none of them moves funds out of an account or between
    /// accounts.
    ///
    /// An endpoint is added to the list on purpose, with the code that
    /// calls it. One that withdraws or transfers is never added.
    #[test]
    fn no_function_withdraws_or_transfers_funds() {
        const CALLED: [&str; 33] = [
            "/api/v3/account",
            "/api/v3/aggTrades",
            "/api/v3/depth",
            "/api/v3/exchangeInfo",
            "/api/v3/klines",
            "/api/v3/myTrades",
            "/api/v3/openOrders",
            "/api/v3/order",
            "/api/v3/orderList/oco",
            "/api/v3/ticker/24hr",
            "/api/v3/ticker/price",
            "/api/v3/time",
            "/fapi/v1/aggTrades",
            "/fapi/v1/algoOrder",
            "/fapi/v1/depth",
            "/fapi/v1/exchangeInfo",
            "/fapi/v1/fundingRate",
            "/fapi/v1/income",
            "/fapi/v1/klines",
            "/fapi/v1/leverage",
            "/fapi/v1/marginType",
            "/fapi/v1/openAlgoOrders",
            "/fapi/v1/openOrders",
            "/fapi/v1/order",
            // Read, and never changed (EXC-006).
            "/fapi/v1/positionSide/dual",
            "/fapi/v1/premiumIndex",
            "/fapi/v1/ticker/24hr",
            "/fapi/v1/time",
            "/fapi/v1/userTrades",
            "/fapi/v2/ticker/price",
            "/fapi/v3/positionRisk",
            // Reads what a key may do, so that one that could withdraw is
            // refused (KEY-007).
            "/sapi/v1/account/apiRestrictions",
            "/sapi/v1/system/status",
        ];
        // What changes something at Binance: an order and its cancellation,
        // and the margin and the leverage of a pair before an entry. Every
        // other request is a GET.
        const CHANGES: [(&str, &str); 9] = [
            ("DELETE", "/api/v3/order"),
            ("DELETE", "/fapi/v1/algoOrder"),
            ("DELETE", "/fapi/v1/order"),
            ("POST", "/api/v3/order"),
            ("POST", "/api/v3/orderList/oco"),
            ("POST", "/fapi/v1/algoOrder"),
            ("POST", "/fapi/v1/leverage"),
            ("POST", "/fapi/v1/marginType"),
            ("POST", "/fapi/v1/order"),
        ];
        // What moves funds at Binance: withdrawals, transfers between
        // wallets and accounts, loans and their repayment, conversions,
        // and whatever else the wallet and the sub-accounts offer.
        const MOVES_FUNDS: [&str; 12] = [
            "withdraw",
            "transfer",
            "/capital/",
            "/asset/",
            "/sub-account/",
            "/margin/",
            "/loan",
            "/convert/",
            "/fiat/",
            "/pay/",
            "/giftcard/",
            "/broker/",
        ];
        let endpoint =
            regex::Regex::new(r"/(?:api|sapi|fapi|dapi|eapi|papi)/v\d+/[A-Za-z0-9/_-]+").unwrap();
        let named = regex::Regex::new(r"(?i)\bfn\s+\w*(?:withdraw|transfer)\w*").unwrap();
        let in_adapter = |file: &str| {
            file.ends_with("exchange/binance.rs") || file.contains("exchange/binance/")
        };

        let sources = testutil::sources();
        let mut called = std::collections::BTreeSet::new();
        for (file, code) in &sources {
            for found in endpoint.find_iter(code) {
                // Every call of Binance is in its adapter (EXC-001).
                assert!(in_adapter(file), "{file}: {}", found.as_str());
                called.insert(found.as_str().to_owned());
            }
            let moves: Vec<&str> = named.find_iter(code).map(|found| found.as_str()).collect();
            assert!(moves.is_empty(), "{file}: {moves:?}");
        }
        let called: Vec<&str> = called.iter().map(String::as_str).collect();
        assert_eq!(called, CALLED);
        for path in CALLED {
            let lower = path.to_lowercase();
            let moves = MOVES_FUNDS
                .iter()
                .find(|part| lower.contains(&part.to_lowercase()));
            assert_eq!(moves, None, "{path}");
        }

        // The adapter sends every request through one function, which is
        // told the method. So what is not a GET is found by its method, and
        // it goes to an order endpoint or to one of the two that an entry
        // needs, and nowhere else.
        let adapter: String = sources
            .iter()
            .filter(|(file, _)| in_adapter(file))
            .map(|(_, code)| code.as_str())
            .collect();
        assert!(sources.iter().filter(|(file, _)| in_adapter(file)).count() >= 4);
        for verb in [".post(", ".put(", ".delete(", ".patch("] {
            assert!(!adapter.contains(verb), "{verb}");
        }
        assert_eq!(adapter.matches(".request(").count(), 1);
        let change =
            regex::Regex::new(r#"Method::(POST|DELETE|PUT|PATCH)\s*,\s*"([^"]+)""#).unwrap();
        let mut changes = std::collections::BTreeSet::new();
        for found in change.captures_iter(&adapter) {
            let (_, [method, path]) = found.extract();
            changes.insert((method, path));
        }
        let changes: Vec<(&str, &str)> = changes.into_iter().collect();
        assert_eq!(changes, CHANGES);
        // No method is named in any other way.
        let methods = regex::Regex::new(r"Method::([A-Z]+)").unwrap();
        let not_reads = methods
            .captures_iter(&adapter)
            .filter(|found| &found[1] != "GET")
            .count();
        assert_eq!(not_reads, change.captures_iter(&adapter).count());
        // EXC-006: the margin of a pair is only ever set to isolated, and
        // the position mode of an account is never set.
        assert!(!adapter.contains("CROSSED"));
        assert!(
            CHANGES
                .iter()
                .all(|(_, path)| !path.contains("positionSide"))
        );

        // The contract that agent logic depends on has no such method
        // either.
        let contract = sources
            .iter()
            .find(|(file, _)| file.ends_with("src/exchange.rs"))
            .map(|(_, code)| code.to_lowercase())
            .unwrap();
        assert!(!contract.contains("fn withdraw") && !contract.contains("fn transfer"));
    }
}
