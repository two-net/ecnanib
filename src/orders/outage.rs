//! Outage and maintenance (EXC-012): whether each market of the exchange is
//! open, and who is told when that changes.
//!
//! [`probe`] asks the exchange about each market, every [`EVERY`]. A market
//! is down when the exchange says that it is under maintenance, or when it
//! could not be asked [`FAILURES`] times in a row. It is open again as soon
//! as the exchange says so.
//!
//! While a market is down the Risk Guard passes no plan to open a position
//! on it (`risk::rule::EXCHANGE`). Positions stay under their protective
//! orders, which rest on the exchange (REL-002), and are managed as far as
//! the exchange answers. Every user with a running agent or an open
//! position on the market is notified when it goes down and when it is
//! back, once each.
//!
//! [`Markets::standing`] tells an Administrator how each market stands
//! (ADM-001): open, or down, why and since when, and when it was last asked.

use std::{sync::Mutex, time::Duration};

use chrono::{DateTime, Utc};
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, QuerySelect};

use crate::{
    AppState,
    db::entity::{agent, notification, trade},
    exchange::{ExchangeError, MarketType},
    notifications,
};

/// How often each market is asked whether it is open.
pub const EVERY: Duration = Duration::from_secs(15);

/// After how many failures in a row a market that cannot be asked is down.
pub const FAILURES: u32 = 3;

const MARKETS: [MarketType; 2] = [MarketType::Spot, MarketType::Futures];

/// What changed for a market.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    WentDown,
    CameBack,
}

/// Why a market is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Down {
    /// The exchange says that it is under maintenance.
    Maintenance,
    /// The exchange could not be asked, [`FAILURES`] times in a row.
    Unreachable,
}

/// How a market stands, as the probes found it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    /// Why the market is down, and since when. None while it is open.
    pub down: Option<(Down, DateTime<Utc>)>,
    /// How many probes in a row got no answer.
    pub failures: u32,
    /// When the market was last asked. None before the first probe.
    pub probed_at: Option<DateTime<Utc>>,
}

/// Whether each market is open, as the probes found it. Every market is
/// open until a probe finds otherwise.
#[derive(Debug, Default)]
pub struct Markets {
    watched: Mutex<[Standing; 2]>,
}

impl Markets {
    fn index(market: MarketType) -> usize {
        match market {
            MarketType::Spot => 0,
            MarketType::Futures => 1,
        }
    }

    /// Whether `market` is open, as far as the probes know.
    pub fn is_open(&self, market: MarketType) -> bool {
        self.standing(market).down.is_none()
    }

    /// How `market` stands, as far as the probes know.
    pub fn standing(&self, market: MarketType) -> Standing {
        let watched = self.watched.lock().unwrap_or_else(|held| held.into_inner());
        watched[Self::index(market)]
    }

    /// Takes in `answer`, what the exchange said at `now` when it was asked
    /// whether `market` is open, and returns what that changes.
    pub fn probed(
        &self,
        market: MarketType,
        answer: &Result<bool, ExchangeError>,
        now: DateTime<Utc>,
    ) -> Option<Turn> {
        let mut watched = self.watched.lock().unwrap_or_else(|held| held.into_inner());
        let watch = &mut watched[Self::index(market)];
        watch.probed_at = Some(now);
        // A market that is down already has been since then, whatever it
        // is down for now.
        let since = watch.down.map_or(now, |(_, since)| since);
        let down = match answer {
            Ok(true) => {
                watch.failures = 0;
                None
            }
            // Under maintenance, as the exchange says itself.
            Ok(false) => {
                watch.failures = 0;
                Some((Down::Maintenance, since))
            }
            Err(_) => {
                watch.failures = watch.failures.saturating_add(1);
                let unreachable = watch.failures >= FAILURES;
                // What it was down for holds until the exchange answers.
                watch
                    .down
                    .or(unreachable.then_some((Down::Unreachable, since)))
            }
        };
        let turn = match (watch.down, down) {
            (None, Some(_)) => Some(Turn::WentDown),
            (Some(_), None) => Some(Turn::CameBack),
            _ => None,
        };
        watch.down = down;
        turn
    }
}

/// Asks the exchange whether each market is open, and notifies the users
/// that a change concerns (EXC-012).
pub async fn probe(state: &AppState, now: DateTime<Utc>) {
    for market in MARKETS {
        let answer = state.exchange.open(market).await;
        let Some(turn) = state.orders.markets().probed(market, &answer, now) else {
            continue;
        };
        match turn {
            Turn::WentDown => {
                let why = match &answer {
                    Ok(_) => "maintenance".to_owned(),
                    Err(error) => error.to_string(),
                };
                tracing::warn!(
                    market = market.slug(),
                    why,
                    "the exchange is down: no position is opened"
                );
            }
            Turn::CameBack => tracing::info!(market = market.slug(), "the exchange is back"),
        }
        match notify(state, market, turn, now).await {
            Ok(told) => tracing::info!(
                market = market.slug(),
                told,
                "users notified of the exchange"
            ),
            Err(error) => {
                tracing::error!(market = market.slug(), %error, "notifying of the exchange failed");
            }
        }
    }
}

/// What a user is told.
pub fn message(market: MarketType, turn: Turn) -> String {
    match turn {
        Turn::WentDown => format!(
            "Binance {market} is down or under maintenance. Your agents open no position there \
             until it is back. Open positions stay under their protective orders, which rest on \
             Binance."
        ),
        Turn::CameBack => {
            format!("Binance {market} is back. Your agents open positions there again.")
        }
    }
}

/// Notifies every user with a running agent or an open position on
/// `market`, once, and returns how many.
async fn notify(
    state: &AppState,
    market: MarketType,
    turn: Turn,
    now: DateTime<Utc>,
) -> Result<usize, DbErr> {
    let db = &state.db;
    let mut users: Vec<i64> = agent::Entity::find()
        .select_only()
        .column(agent::Column::UserId)
        .filter(agent::Column::State.eq(agent::State::Running))
        .filter(agent::Column::MarketType.eq(market))
        .filter(agent::Column::ArchivedAt.is_null())
        .into_tuple()
        .all(db)
        .await?;
    let holding: Vec<i64> = trade::Entity::find()
        .select_only()
        .column(trade::Column::UserId)
        .filter(trade::Column::MarketType.eq(market))
        .filter(trade::Column::ClosedAt.is_null())
        .into_tuple()
        .all(db)
        .await?;
    users.extend(holding);
    users.sort_unstable();
    users.dedup();
    let event = notification::Event::ExchangeOutage;
    for user in &users {
        notifications::notify(db, *user, None, event, message(market, turn), now).await?;
    }
    Ok(users.len())
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};

    use super::*;

    fn unreachable() -> Result<bool, ExchangeError> {
        Err(ExchangeError::Timeout)
    }

    /// So many probes after the first.
    fn at(probes: i64) -> DateTime<Utc> {
        let first = Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap();
        first + TimeDelta::seconds(15 * probes)
    }

    /// EXC-012: a market that cannot be asked is down after three failures
    /// in a row, and not before: one lost answer is no outage. It is back
    /// with the first answer.
    #[test]
    fn a_market_is_down_after_three_failures_in_a_row() {
        let markets = Markets::default();
        let spot = MarketType::Spot;
        assert!(markets.is_open(spot));
        // Nothing is known before the first probe.
        assert_eq!(markets.standing(spot), Standing::default());
        assert_eq!(markets.probed(spot, &unreachable(), at(0)), None);
        assert_eq!(markets.probed(spot, &unreachable(), at(1)), None);
        assert!(markets.is_open(spot));
        let failing = Standing {
            down: None,
            failures: 2,
            probed_at: Some(at(1)),
        };
        assert_eq!(markets.standing(spot), failing);
        // An answer between them: the count starts again.
        assert_eq!(markets.probed(spot, &Ok(true), at(2)), None);
        assert_eq!(markets.probed(spot, &unreachable(), at(3)), None);
        assert_eq!(markets.probed(spot, &unreachable(), at(4)), None);
        let went_down = markets.probed(spot, &unreachable(), at(5));
        assert_eq!(went_down, Some(Turn::WentDown));
        assert!(!markets.is_open(spot));
        // Told once. It is down since the probe that found it so.
        assert_eq!(markets.probed(spot, &unreachable(), at(6)), None);
        assert!(!markets.is_open(spot));
        let down = Standing {
            down: Some((Down::Unreachable, at(5))),
            failures: 4,
            probed_at: Some(at(6)),
        };
        assert_eq!(markets.standing(spot), down);
        // The other market is its own.
        assert!(markets.is_open(MarketType::Futures));
        assert_eq!(markets.standing(MarketType::Futures), Standing::default());

        let came_back = markets.probed(spot, &Ok(true), at(7));
        assert_eq!(came_back, Some(Turn::CameBack));
        assert!(markets.is_open(spot));
        assert_eq!(markets.probed(spot, &Ok(true), at(8)), None);
        let open = Standing {
            down: None,
            failures: 0,
            probed_at: Some(at(8)),
        };
        assert_eq!(markets.standing(spot), open);
    }

    /// EXC-012: a maintenance that the exchange announces closes the market
    /// at once.
    #[test]
    fn a_maintenance_closes_a_market_at_once() {
        let markets = Markets::default();
        let futures = MarketType::Futures;
        let went_down = markets.probed(futures, &Ok(false), at(0));
        assert_eq!(went_down, Some(Turn::WentDown));
        assert!(!markets.is_open(futures));
        assert_eq!(markets.probed(futures, &Ok(false), at(1)), None);
        // It stays down while it cannot be asked, for what it was down for
        // and since then.
        for probe in 2..6 {
            assert_eq!(markets.probed(futures, &unreachable(), at(probe)), None);
        }
        assert!(!markets.is_open(futures));
        let down = Standing {
            down: Some((Down::Maintenance, at(0))),
            failures: 4,
            probed_at: Some(at(5)),
        };
        assert_eq!(markets.standing(futures), down);
        let came_back = markets.probed(futures, &Ok(true), at(6));
        assert_eq!(came_back, Some(Turn::CameBack));
        assert!(markets.is_open(futures));
    }

    /// A market that could not be asked, and then answers that it is under
    /// maintenance, has been down since it could not be asked.
    #[test]
    fn a_market_is_down_since_it_first_was() {
        let markets = Markets::default();
        let spot = MarketType::Spot;
        for probe in 0..3 {
            markets.probed(spot, &unreachable(), at(probe));
        }
        assert_eq!(markets.probed(spot, &Ok(false), at(3)), None);
        let down = Standing {
            down: Some((Down::Maintenance, at(2))),
            failures: 0,
            probed_at: Some(at(3)),
        };
        assert_eq!(markets.standing(spot), down);
    }

    /// EXC-012, NTF-001: the user is told what it means for their agents
    /// and their positions.
    #[test]
    fn the_user_is_told_what_an_outage_means() {
        let down = message(MarketType::Futures, Turn::WentDown);
        assert!(down.starts_with("Binance Futures is down or under maintenance."));
        assert!(down.contains("open no position"));
        assert!(down.contains("protective orders"));
        let back = message(MarketType::Spot, Turn::CameBack);
        assert!(back.starts_with("Binance Spot is back."));
    }
}
