//! The exchange contract (ARC-004).
//!
//! Agent logic depends on [`Exchange`] and nothing else. Everything specific
//! to Binance stays in [`binance`]. Issue #14 adds market data, account data
//! and orders to the trait.

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::{DeriveActiveEnum, EnumIter};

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

#[async_trait]
pub trait Exchange: Send + Sync {
    /// The exchange's clock. Public market data: no credential (EXC-002).
    async fn server_time(&self, market: MarketType) -> Result<DateTime<Utc>, ExchangeError>;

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

    pub struct FakeExchange {
        pub time: DateTime<Utc>,
        answer: Mutex<Answer>,
        asked_with: Mutex<Vec<(String, String)>>,
    }

    impl FakeExchange {
        pub fn new(time: DateTime<Utc>) -> Self {
            Self {
                time,
                answer: Mutex::new(Answer::Permissions(TRADING)),
                asked_with: Mutex::new(Vec::new()),
            }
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
    }
}
