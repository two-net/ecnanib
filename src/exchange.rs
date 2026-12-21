//! The exchange contract (ARC-004).
//!
//! Agent logic depends on [`Exchange`] and nothing else. Everything specific
//! to Binance stays in [`binance`]. Issue #14 adds market data, account data
//! and orders to the trait.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::{DeriveActiveEnum, EnumIter};

pub mod binance;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
pub enum MarketType {
    Spot,
    Futures,
}

#[derive(Debug, thiserror::Error)]
pub enum ExchangeError {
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
}

/// A test double, so that agent logic runs with no external call (MNT-002).
#[cfg(test)]
pub mod fake {
    use super::*;

    pub struct FakeExchange {
        pub time: DateTime<Utc>,
    }

    #[async_trait]
    impl Exchange for FakeExchange {
        async fn server_time(&self, _market: MarketType) -> Result<DateTime<Utc>, ExchangeError> {
            Ok(self.time)
        }
    }
}
