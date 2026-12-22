//! The exchange contract (ARC-004).
//!
//! Agent logic depends on [`Exchange`] and nothing else. Everything specific
//! to Binance stays in [`binance`]. The trait reads the public market data
//! that a decision needs (DEC-002). Issue #14 adds trading rules, account
//! data and orders to it.
//!
//! The contract has no method that withdraws or transfers funds, and none is
//! added to it (RSK-009). A key that could withdraw is not accepted either
//! (KEY-007).

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{DeriveActiveEnum, EnumIter, prelude::Decimal};

use crate::config::Secret;

pub mod binance;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
pub enum MarketType {
    Spot,
    Futures,
}

impl MarketType {
    pub const ALL: [Self; 2] = [Self::Spot, Self::Futures];

    /// The market as the database and a form write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Futures => "futures",
        }
    }

    /// The market that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|market| market.slug() == slug)
    }
}

/// The market as a person reads it.
impl fmt::Display for MarketType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Spot => "Spot",
            Self::Futures => "Futures",
        })
    }
}

/// A user's API key for the exchange, and its secret (KEY-001). The adapter
/// holds neither: each call gets the keys it needs (KEY-005).
#[derive(Debug)]
pub struct ApiKeys {
    pub key: Secret,
    pub secret: Secret,
}

/// What the exchange allows a key to do (KEY-007), and whether the key works
/// from listed addresses only (KEY-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPermissions {
    pub spot_trading: bool,
    pub futures_trading: bool,
    pub withdrawals: bool,
    pub ip_restricted: bool,
}

impl KeyPermissions {
    /// Whether the key may trade on `market`.
    pub fn trades(self, market: MarketType) -> bool {
        match market {
            MarketType::Spot => self.spot_trading,
            MarketType::Futures => self.futures_trading,
        }
    }
}

/// The length of a candle: an agent's timeframe, or the context timeframe
/// above it (Table 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Interval {
    M15,
    H1,
    H4,
    D1,
    W1,
}

/// One candle of a pair. Every number is exact, as the exchange writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candle {
    pub open_time: DateTime<Utc>,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    /// In the pair's base asset.
    pub volume: Decimal,
}

/// What a perpetual Futures contract adds to a price (DEC-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Funding {
    /// The price that margin and liquidation are computed from.
    pub mark_price: Decimal,
    /// The rate of the next funding, as a fraction: 0.0001 is 0.01%.
    pub rate: Decimal,
    pub next_at: DateTime<Utc>,
}

/// The exchange's trading rules for one pair on one market (EXC-003). The
/// Risk Guard checks a plan against them (RSK-002). Issue #14 reads them
/// from the exchange and forms every order to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradingRules {
    /// A price is a multiple of this.
    pub price_step: Decimal,
    /// A quantity is a multiple of this.
    pub quantity_step: Decimal,
    /// The least that an order is worth: its quantity times its price, in
    /// the quote asset.
    pub min_order_value: Decimal,
}

impl Interval {
    pub const fn seconds(self) -> i64 {
        match self {
            Self::M15 => 15 * 60,
            Self::H1 => 60 * 60,
            Self::H4 => 4 * 60 * 60,
            Self::D1 => 24 * 60 * 60,
            Self::W1 => 7 * 24 * 60 * 60,
        }
    }

    pub fn length(self) -> TimeDelta {
        TimeDelta::seconds(self.seconds())
    }
}

/// As the interface writes a timeframe.
impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::M15 => "15m",
            Self::H1 => "1H",
            Self::H4 => "4H",
            Self::D1 => "1D",
            Self::W1 => "1W",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExchangeError {
    #[error("exchange rejected the credential")]
    Auth,
    #[error("exchange request limit reached")]
    RateLimited,
    #[error("exchange call timed out")]
    Timeout,
    #[error("exchange unavailable: {0}")]
    Unavailable(String),
    #[error("unexpected exchange response: {0}")]
    InvalidResponse(String),
}

/// What the service asks of the exchange. Nothing here moves funds out of
/// an account or between accounts (RSK-009).
#[async_trait]
pub trait Exchange: Send + Sync {
    /// The exchange's clock. Public market data: no credential (EXC-002).
    async fn server_time(&self, market: MarketType) -> Result<DateTime<Utc>, ExchangeError>;

    /// The last `count` candles of `pair` that had closed by `until`, oldest
    /// first. Fewer if the pair has not traded that long. A candle that is
    /// still open at `until` is not among them. Public market data.
    async fn candles(
        &self,
        market: MarketType,
        pair: &str,
        interval: Interval,
        count: u32,
        until: DateTime<Utc>,
    ) -> Result<Vec<Candle>, ExchangeError>;

    /// The latest price of `pair`. Public market data.
    async fn price(&self, market: MarketType, pair: &str) -> Result<Decimal, ExchangeError>;

    /// The mark price and the funding of `pair` on Futures. Public market
    /// data.
    async fn funding(&self, pair: &str) -> Result<Funding, ExchangeError>;

    /// What `keys` are allowed to do, on both markets. The request is
    /// authenticated and changes nothing (KEY-006).
    async fn key_permissions(&self, keys: &ApiKeys) -> Result<KeyPermissions, ExchangeError>;
}

/// A test double, so that agent logic runs with no external call (MNT-002).
#[cfg(test)]
pub mod fake {
    use std::sync::Mutex;

    use super::*;

    /// What the exchange says about a key.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Answer {
        Permissions(KeyPermissions),
        Rejected,
        Unreachable,
    }

    /// A key that trades on both markets, cannot withdraw and works from
    /// listed addresses only.
    pub const TRADING: KeyPermissions = KeyPermissions {
        spot_trading: true,
        futures_trading: true,
        withdrawals: false,
        ip_restricted: true,
    };

    /// The market data of a test: what the exchange holds of every pair.
    #[derive(Debug, Clone)]
    pub struct Market {
        /// By interval, oldest first.
        pub candles: Vec<(Interval, Vec<Candle>)>,
        pub price: Decimal,
        pub funding: Funding,
    }

    pub struct FakeExchange {
        pub time: DateTime<Utc>,
        answer: Mutex<Answer>,
        asked_with: Mutex<Vec<(String, String)>>,
        /// `None` while the market data cannot be read.
        market: Mutex<Option<Market>>,
        market_reads: Mutex<Vec<String>>,
    }

    impl FakeExchange {
        pub fn new(time: DateTime<Utc>) -> Self {
            Self {
                time,
                answer: Mutex::new(Answer::Permissions(TRADING)),
                asked_with: Mutex::new(Vec::new()),
                market: Mutex::new(None),
                market_reads: Mutex::new(Vec::new()),
            }
        }

        /// What the exchange holds of every pair from now on. `None`: its
        /// market data cannot be read.
        pub fn market(&self, market: Option<Market>) {
            *self.market.lock().unwrap() = market;
        }

        /// Every read of market data so far, oldest first: what was read,
        /// the market and the pair.
        pub fn market_reads(&self) -> Vec<String> {
            self.market_reads.lock().unwrap().clone()
        }

        fn read(
            &self,
            what: &str,
            market: MarketType,
            pair: &str,
        ) -> Result<Market, ExchangeError> {
            let read = format!("{what} {} {pair}", market.slug());
            self.market_reads.lock().unwrap().push(read);
            let market = self.market.lock().unwrap().clone();
            market.ok_or_else(|| ExchangeError::Unavailable("HTTP 503".to_owned()))
        }

        /// What the exchange says about a key from now on.
        pub fn answer(&self, answer: Answer) {
            *self.answer.lock().unwrap() = answer;
        }

        /// The key and secret of every call so far, oldest first.
        pub fn asked_with(&self) -> Vec<(String, String)> {
            self.asked_with.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl Exchange for FakeExchange {
        async fn server_time(&self, _market: MarketType) -> Result<DateTime<Utc>, ExchangeError> {
            Ok(self.time)
        }

        async fn key_permissions(&self, keys: &ApiKeys) -> Result<KeyPermissions, ExchangeError> {
            let given = (
                keys.key.expose().to_owned(),
                keys.secret.expose().to_owned(),
            );
            self.asked_with.lock().unwrap().push(given);
            match *self.answer.lock().unwrap() {
                Answer::Permissions(permissions) => Ok(permissions),
                Answer::Rejected => Err(ExchangeError::Auth),
                Answer::Unreachable => Err(ExchangeError::Unavailable("HTTP 503".to_owned())),
            }
        }

        async fn candles(
            &self,
            market: MarketType,
            pair: &str,
            interval: Interval,
            count: u32,
            until: DateTime<Utc>,
        ) -> Result<Vec<Candle>, ExchangeError> {
            let held = self.read(&format!("candles {interval}"), market, pair)?;
            let closed: Vec<Candle> = held
                .candles
                .into_iter()
                .filter(|(of, _)| *of == interval)
                .flat_map(|(_, candles)| candles)
                .filter(|candle| candle.open_time + interval.length() <= until)
                .collect();
            let skipped = closed.len().saturating_sub(count as usize);
            Ok(closed.into_iter().skip(skipped).collect())
        }

        async fn price(&self, market: MarketType, pair: &str) -> Result<Decimal, ExchangeError> {
            Ok(self.read("price", market, pair)?.price)
        }

        async fn funding(&self, pair: &str) -> Result<Funding, ExchangeError> {
            Ok(self.read("funding", MarketType::Futures, pair)?.funding)
        }
    }
}
