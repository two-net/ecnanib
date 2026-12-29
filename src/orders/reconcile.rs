//! Reconciliation (EXC-007, EXC-008, REL-001): the records of an agent
//! against what the exchange holds.
//!
//! [`reconcile`] runs for every agent at start-up, before any new order of
//! it, and then at `exchange.binance.reconcile_interval_seconds`. It follows
//! the agent's orders, then compares what the account holds of the pair
//! with what the open position says it should:
//!
//! | Found | Recorded as | Records brought in line |
//! |---|---|---|
//! | A protective order was cancelled on the exchange | the order is external | it is placed again |
//! | A limit entry was cancelled on the exchange | the order is external | nothing to do |
//! | The account holds less of the position than the records | an external exit for the difference | the position is reduced, or closed as external |
//! | The account holds what no order of the agent explains | nothing: there is no telling whose it is | nothing |
//!
//! Each is a difference that the agent's own orders do not explain. It is
//! written to the audit trail, its user is notified, and the agent is
//! paused until its user resumes it.
//!
//! An order that the exchange took less than half a minute ago, and of
//! which it says that it knows none, is no difference either: it may not
//! know the order yet where it is asked, and is asked again.
//!
//! The other way round is no difference of that kind: an order that the
//! records hold as ended and that rests on the exchange all the same is the
//! service's own, ended on a wrong answer of the exchange. It is cancelled
//! there, here and before every entry (EXC-007).
//!
//! On Spot an account may hold more of an asset than the agent bought: that
//! is its owner's, and no difference. On Futures the position of the pair
//! is the agent's alone, as no other Live agent trades it (AGT-009).
//!
//! In Paper mode there is no account to compare with. The orders that rest
//! are checked against the candles since they were last checked, which
//! reconciles them with the market.

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, QueryFilter, TransactionTrait, prelude::Decimal,
};
use serde_json::json;

use super::{Error, desk::Desk, ledger};
use crate::{
    agents::{self, Pause},
    audit,
    db::entity::{
        agent, notification,
        order::Kind,
        trade::{self, Direction},
    },
    exchange::MarketType,
    notifications,
};

/// What the audit trail names the cause of the pause.
const CAUSE: &str = "reconciliation";

/// How often the holding is read again when an order changed while it was
/// read.
const TRIES: usize = 3;

/// A difference between the records and the exchange that nothing the
/// service did explains (EXC-008).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    /// A protective order of the position was cancelled on the exchange.
    ProtectionGone(Kind),
    /// A limit entry was cancelled on the exchange.
    EntryCancelled,
    /// The account holds less of the position than the records said, by
    /// this much.
    Reduced { by: Decimal, closed: bool },
    /// The account holds `held` of the pair, and the records explain
    /// `expected`.
    Foreign { held: Decimal, expected: Decimal },
}

impl Difference {
    /// The difference as the audit trail names it.
    pub fn slug(&self) -> &'static str {
        match self {
            Self::ProtectionGone(Kind::TakeProfit) => "take_profit_cancelled",
            Self::ProtectionGone(_) => "stop_loss_cancelled",
            Self::EntryCancelled => "entry_cancelled",
            Self::Reduced { closed: true, .. } => "position_closed",
            Self::Reduced { closed: false, .. } => "position_reduced",
            Self::Foreign { .. } => "foreign_position",
        }
    }

    /// For the user: what was found, and what was done about it.
    fn sentence(&self) -> String {
        match self {
            Self::ProtectionGone(kind) => format!(
                "Its {} order was cancelled on Binance. It is recorded as cancelled outside \
                 Ecnanib, and is placed again.",
                kind.name().to_lowercase()
            ),
            Self::EntryCancelled => "Its limit entry was cancelled on Binance. It is recorded as \
                                     cancelled outside Ecnanib."
                .to_owned(),
            Self::Reduced { by, closed: true } => format!(
                "Its position is no longer on Binance: {} of it was closed there. The trade is \
                 recorded as closed outside Ecnanib, at about the price of now.",
                by.normalize()
            ),
            Self::Reduced { by, closed: false } => format!(
                "Binance holds {} less of its position than the records said. The difference is \
                 recorded as closed outside Ecnanib, at about the price of now.",
                by.normalize()
            ),
            Self::Foreign { held, expected } => format!(
                "The account holds a position of {} on its pair, and the orders of the agent \
                 explain {}. Nothing was changed: bring the position on Binance in line \
                 yourself.",
                held.normalize(),
                expected.normalize()
            ),
        }
    }
}

/// How what the account holds differs from what the records explain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Less of the position than the records say, by this much.
    Less(Decimal),
    /// What the records do not explain at all: more than the position, the
    /// other direction, or a position where the agent holds none.
    Foreign,
}

/// Compares `held`, what the account holds of the pair, with `expected`,
/// what the open position of the agent says it holds. Both are above zero
/// for long, below zero for short and zero for none.
///
/// On Spot `held` is all that the account has of the base asset, so more
/// than expected is no difference, and less than a quantity `step` short
/// is none either: that much cannot be sold.
pub fn compare(
    market: MarketType,
    expected: Decimal,
    held: Decimal,
    step: Decimal,
) -> Option<Held> {
    match market {
        MarketType::Spot => {
            let short = expected - held.max(Decimal::ZERO);
            let counts = short > Decimal::ZERO && short >= step;
            counts.then(|| Held::Less(short.min(expected)))
        }
        MarketType::Futures if held == expected => None,
        MarketType::Futures => {
            let same_side =
                held.is_zero() || held.is_sign_positive() == expected.is_sign_positive();
            let less = !expected.is_zero() && same_side && held.abs() < expected.abs();
            Some(if less {
                Held::Less(expected.abs() - held.abs())
            } else {
                Held::Foreign
            })
        }
    }
}

/// What `position` says the account holds: above zero long, below zero
/// short.
fn expected_of(position: &trade::Model, left: Decimal) -> Decimal {
    match position.direction {
        Direction::Long => left,
        Direction::Short => -left,
    }
}

/// Reconciles the records of the agent at `desk` with its venue (EXC-007,
/// REL-001), and reports what the agent's own orders do not explain
/// (EXC-008). Returns whether it found any.
///
/// When it returns without an error, the agent is reconciled, unless the
/// account holds a position that its orders do not explain: that cannot be
/// brought in line from here, and while it stands the agent opens nothing
/// (REL-001), also after its user resumes it.
pub async fn reconcile(desk: &Desk<'_>, now: DateTime<Utc>) -> Result<bool, Error> {
    let db = &desk.state.db;
    let agent = desk.agent;
    let mut found = desk.follow(now).await?.differences;

    if desk.is_live() {
        // EXC-007: what rests there against the records is cancelled. What
        // cannot be now is by the next reconciliation, and no entry is sent
        // before it is.
        if let Err(error) = desk.sweep().await {
            let (user, agent) = (agent.user_id, agent.id);
            tracing::warn!(user, agent, %error, "the orders that rest on the exchange could not be read");
        }
        // What the account holds is compared with records that no order
        // changed while it was read.
        let mut holding = None;
        for _ in 0..TRIES {
            let read = desk.holding().await?;
            let again = desk.follow(now).await?;
            found.extend(again.differences);
            if !again.changed {
                holding = read;
                break;
            }
        }
        let Some(holding) = holding else {
            return Err(Error::Unsettled);
        };
        let position = ledger::position(db, agent.id).await?;
        let expected = match &position {
            Some(position) => {
                let orders = ledger::orders_of(db, position.id).await?;
                expected_of(position, ledger::remaining(position, &orders))
            }
            None => Decimal::ZERO,
        };
        let step = desk.listing.rules.quantity_step;
        match compare(agent.market_type, expected, holding.quantity, step) {
            None => {}
            Some(Held::Foreign) => found.push(Difference::Foreign {
                held: holding.quantity,
                expected,
            }),
            Some(Held::Less(by)) => {
                if let Some(position) = &position {
                    let price = desk.price().await?;
                    ledger::external_exit(db, agent, position, by, price, now).await?;
                    desk.after(now).await?;
                    let closed = ledger::position(db, agent.id).await?.is_none();
                    found.push(Difference::Reduced { by, closed });
                }
            }
        }
        // EXC-007: the exchange's own figures of the position.
        if let Some(position) = ledger::position(db, agent.id).await?
            && (holding.margin.is_some() || holding.liquidation_price.is_some())
        {
            let (margin, liquidation) = (holding.margin, holding.liquidation_price);
            ledger::figures(db, &position, margin, liquidation, None).await?;
        }
    }

    // EXC-010: the funding of the position, and of one that closed since
    // the last time, whose last funding may have been published late.
    let (user, id) = (agent.user_id, agent.id);
    let lately = now - TimeDelta::from_std(recent(desk)).unwrap_or(TimeDelta::MAX);
    let funded = trade::Entity::find()
        .filter(trade::Column::AgentId.eq(agent.id))
        .filter(
            Condition::any()
                .add(trade::Column::ClosedAt.is_null())
                .add(trade::Column::ClosedAt.gt(lately)),
        )
        .all(db)
        .await?;
    for position in funded {
        if let Err(error) = desk.funding(&position, now).await {
            tracing::warn!(user, agent = id, %error, "the funding of a position could not be read");
        }
    }

    desk.watch(true, now).await?;
    // What could not be brought in line is told once, and again only if it
    // was gone meanwhile.
    let trading = &desk.state.orders;
    let foreign = found
        .iter()
        .any(|difference| matches!(difference, Difference::Foreign { .. }));
    if !foreign {
        trading.forget(agent.id);
    }
    report(desk, &found, now).await?;
    trading.reconciled(agent.id, !foreign);
    Ok(!found.is_empty())
}

/// How long after it closed a position is still asked for its funding.
fn recent(desk: &Desk<'_>) -> std::time::Duration {
    desk.state.settings.exchange.binance.reconcile_interval * 2
}

/// Reports `found`, what the orders of the agent do not explain, if it is
/// anything (EXC-007, EXC-008): to the audit trail and to the agent's user,
/// and the agent is paused until its user resumes it.
///
/// What cannot be brought in line is found again at every reconciliation,
/// and is reported once.
pub async fn report(
    desk: &Desk<'_>,
    found: &[Difference],
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let agent = desk.agent;
    let trading = &desk.state.orders;
    let standing: Vec<&Difference> = found
        .iter()
        .filter(|difference| matches!(difference, Difference::Foreign { .. }))
        .collect();
    let told = format!("{standing:?}");
    let news = found.len() > standing.len() || !trading.was_told(agent.id, &told);
    if found.is_empty() || !news {
        return Ok(());
    }

    let slugs: Vec<&str> = found.iter().map(Difference::slug).collect();
    let mut message = format!(
        "The records of {} differed from Binance, by something that Ecnanib did not do.",
        agent.name
    );
    for difference in found {
        message.push(' ');
        message.push_str(&difference.sentence());
    }
    let transaction = desk.state.db.begin().await?;
    let details = json!({ "user": agent.user_id, "agent": agent.id, "differences": slugs });
    audit::record(
        &transaction,
        None,
        "reconciliation_difference",
        Some(details),
        now,
    )
    .await?;
    let pause = Pause {
        cause: CAUSE,
        about: Some(("differences", json!(slugs))),
        actor: None,
    };
    let this = Condition::all().add(agent::Column::Id.eq(agent.id));
    let why = |_: &agent::Model| {
        "its records differed from Binance, by something that Ecnanib did not do. Resume it \
         when you have looked at its position"
            .to_owned()
    };
    let paused = agents::pause_running(&transaction, this, &pause, why, now).await?;
    if !paused.is_empty() {
        message.push_str(" The agent is paused until you resume it.");
    }
    let event = notification::Event::ReconciliationDifference;
    let about = Some((agent.id, agent.mode));
    notifications::notify(&transaction, agent.user_id, about, event, message, now).await?;
    transaction.commit().await?;
    trading.tell(agent.id, told);
    tracing::warn!(
        user = agent.user_id,
        agent = agent.id,
        differences = ?slugs,
        "reconciliation found a difference"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// EXC-007: on Futures the position of the pair is the agent's alone.
    /// Less of it is a part that was closed elsewhere, and anything else
    /// is a position that the records do not explain.
    #[test]
    fn a_futures_position_is_compared_exactly() {
        let compare = |expected: &str, held: &str| {
            let step = decimal("0.001");
            super::compare(MarketType::Futures, decimal(expected), decimal(held), step)
        };
        assert_eq!(compare("0", "0"), None);
        assert_eq!(compare("0.05", "0.05"), None);
        assert_eq!(compare("-0.05", "-0.05"), None);
        // Reduced, or closed.
        assert_eq!(compare("0.05", "0.02"), Some(Held::Less(decimal("0.03"))));
        assert_eq!(compare("0.05", "0"), Some(Held::Less(decimal("0.05"))));
        assert_eq!(compare("-0.05", "-0.01"), Some(Held::Less(decimal("0.04"))));
        assert_eq!(compare("-0.05", "0"), Some(Held::Less(decimal("0.05"))));
        // More, the other direction, or a position without a trade.
        assert_eq!(compare("0.05", "0.06"), Some(Held::Foreign));
        assert_eq!(compare("0.05", "-0.05"), Some(Held::Foreign));
        assert_eq!(compare("-0.05", "0.01"), Some(Held::Foreign));
        assert_eq!(compare("0", "0.01"), Some(Held::Foreign));
        assert_eq!(compare("0", "-0.01"), Some(Held::Foreign));
    }

    /// EXC-007: on Spot the account may hold more of the asset than the
    /// agent bought. Less than the position, by a quantity step or more, is
    /// a part that was sold elsewhere.
    #[test]
    fn a_spot_balance_may_be_more_than_the_position() {
        let compare = |expected: &str, held: &str| {
            let step = decimal("0.001");
            super::compare(MarketType::Spot, decimal(expected), decimal(held), step)
        };
        assert_eq!(compare("0", "0"), None);
        assert_eq!(compare("0", "3"), None);
        assert_eq!(compare("0.05", "0.05"), None);
        assert_eq!(compare("0.05", "1.2"), None);
        // What cannot be sold is no difference.
        assert_eq!(compare("0.05", "0.0495"), None);
        assert_eq!(compare("0.05", "0.049"), Some(Held::Less(decimal("0.001"))));
        assert_eq!(compare("0.05", "0.02"), Some(Held::Less(decimal("0.03"))));
        assert_eq!(compare("0.05", "0"), Some(Held::Less(decimal("0.05"))));
    }

    /// EXC-008, NTF-001: each difference has a name for the audit trail,
    /// and tells its user what was found and what was done.
    #[test]
    fn every_difference_is_named_and_told() {
        let differences = [
            Difference::ProtectionGone(Kind::StopLoss),
            Difference::ProtectionGone(Kind::TakeProfit),
            Difference::EntryCancelled,
            Difference::Reduced {
                by: decimal("0.0300"),
                closed: false,
            },
            Difference::Reduced {
                by: decimal("0.05"),
                closed: true,
            },
            Difference::Foreign {
                held: decimal("0.06"),
                expected: decimal("0.05"),
            },
        ];
        let slugs: Vec<&str> = differences.iter().map(Difference::slug).collect();
        assert_eq!(
            slugs,
            [
                "stop_loss_cancelled",
                "take_profit_cancelled",
                "entry_cancelled",
                "position_reduced",
                "position_closed",
                "foreign_position",
            ]
        );
        let told: Vec<String> = differences.iter().map(Difference::sentence).collect();
        assert!(told[0].contains("stop-loss order was cancelled on Binance"));
        assert!(told[1].contains("take-profit order was cancelled on Binance"));
        assert!(told[3].contains("holds 0.03 less"));
        assert!(told[4].contains("no longer on Binance"));
        assert!(told[5].contains("a position of 0.06"));
        for sentence in told {
            assert!(sentence.ends_with('.'), "{sentence}");
        }
    }
}
