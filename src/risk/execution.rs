//! The two safeguards that act where an order is sent (RSK-004, RSK-007).
//!
//! The Risk Guard checks a plan when a cycle has decided. Between then and
//! the order, the price moves, and after an entry the stop-loss has to be
//! placed. These are the rules for both, as fixed program logic with the
//! bounds of the configuration file. `orders` sends the orders, and asks
//! here before a market order and after an entry.

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::prelude::Decimal;

use crate::{
    config::RiskSettings,
    db::entity::{order, trade},
};

/// Whether a market order that was decided at `decision_price` is abandoned
/// now that the price is `price` (RSK-007): the price has moved by more than
/// `risk.market_entry_max_move_percent` of the decision price, either way.
///
/// The position was sized, and its stop-loss and take-profit were judged,
/// at the decision price. Too far from it, the order is no longer the one
/// that was decided.
pub fn entry_abandoned(decision_price: Decimal, price: Decimal, limits: &RiskSettings) -> bool {
    if decision_price <= Decimal::ZERO || price <= Decimal::ZERO {
        return true;
    }
    let moved = (price - decision_price).abs() * Decimal::ONE_HUNDRED;
    moved > decision_price * limits.market_entry_max_move_percent
}

/// Whether `position` is to be closed at `now` because it has no stop-loss
/// order resting on the exchange, and `risk.stop_loss_deadline_seconds`
/// have passed since its entry (RSK-004).
///
/// `orders` are the orders of the agent. A stop-loss rests while it is new
/// or partially filled.
pub fn stop_loss_overdue(
    position: &trade::Model,
    orders: &[order::Model],
    now: DateTime<Utc>,
    limits: &RiskSettings,
) -> bool {
    if position.closed_at.is_some() {
        return false;
    }
    let protected = resting_stop_loss(position, orders).is_some();
    let deadline = TimeDelta::from_std(limits.stop_loss_deadline).unwrap_or(TimeDelta::MAX);
    !protected && now - position.opened_at > deadline
}

/// The stop-loss order of `position` that rests on the exchange, among
/// `orders`: one that is new or partially filled.
pub fn resting_stop_loss<'a>(
    position: &trade::Model,
    orders: &'a [order::Model],
) -> Option<&'a order::Model> {
    orders.iter().find(|order| {
        order.trade_id == Some(position.id)
            && order.kind == order::Kind::StopLoss
            && matches!(
                order.state,
                order::State::New | order::State::PartiallyFilled
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::entity::trade::Direction,
        decisions::snapshot::tests::{agent, position, stop_loss},
        exchange::MarketType,
        scheduler::Timeframe,
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// RSK-007, MNT-001: a market order is abandoned once the price has
    /// moved from the decision price by more than the bound, either way.
    #[test]
    fn a_market_order_is_abandoned_when_the_price_has_moved_too_far() {
        // 0.5% in the template: 250 of 50000.
        let limits = testutil::settings().risk;
        let decided = decimal("50000");
        for (price, abandoned) in [
            ("50000", false),
            ("50249.99", false),
            ("50250", false),
            ("50250.01", true),
            ("49750", false),
            ("49749.99", true),
            ("60000", true),
            ("0", true),
            ("-1", true),
        ] {
            assert_eq!(
                entry_abandoned(decided, decimal(price), &limits),
                abandoned,
                "{price}"
            );
        }
        // Without a decision price there is nothing to hold the order to.
        assert!(entry_abandoned(Decimal::ZERO, decided, &limits));

        // The bound is the one of the configuration file.
        let text = testutil::config_text().replace(
            "market_entry_max_move_percent = 0.5",
            "market_entry_max_move_percent = 2",
        );
        let wider = crate::config::Settings::parse(&text).unwrap().risk;
        assert!(!entry_abandoned(decided, decimal("51000"), &wider));
        assert!(entry_abandoned(decided, decimal("51000.01"), &wider));
    }

    /// RSK-004, MNT-001: a position without a resting stop-loss is closed
    /// once the configured time has passed since its entry.
    #[test]
    fn a_position_without_a_stop_loss_is_closed_after_the_deadline() {
        // 10 seconds in the template.
        let limits = testutil::settings().risk;
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let position = position(&agent, Direction::Long);
        let after = |seconds: i64| position.opened_at + TimeDelta::seconds(seconds);

        assert!(!stop_loss_overdue(&position, &[], after(0), &limits));
        assert!(!stop_loss_overdue(&position, &[], after(10), &limits));
        assert!(stop_loss_overdue(&position, &[], after(11), &limits));

        // One that rests protects the position, however long ago the entry.
        let resting = stop_loss(&agent);
        let orders = std::slice::from_ref(&resting);
        assert!(!stop_loss_overdue(&position, orders, after(3600), &limits));
        let partly = order::Model {
            state: order::State::PartiallyFilled,
            ..resting.clone()
        };
        assert!(!stop_loss_overdue(
            &position,
            &[partly],
            after(3600),
            &limits
        ));

        // One that no longer rests does not, nor one of another position,
        // nor a take-profit.
        for state in [
            order::State::Canceled,
            order::State::Rejected,
            order::State::Expired,
            order::State::Filled,
        ] {
            let gone = order::Model {
                state,
                ..resting.clone()
            };
            assert!(stop_loss_overdue(&position, &[gone], after(11), &limits));
        }
        let of_another = order::Model {
            trade_id: Some(position.id + 1),
            ..resting.clone()
        };
        let take_profit = order::Model {
            kind: order::Kind::TakeProfit,
            ..resting.clone()
        };
        let orders = [of_another, take_profit];
        assert!(stop_loss_overdue(&position, &orders, after(11), &limits));

        // A position that is closed needs none.
        let closed = trade::Model {
            closed_at: Some(after(5)),
            ..position
        };
        assert!(!stop_loss_overdue(&closed, &[], after(3600), &limits));
    }

    /// RSK-004, MNT-001: a stop-loss that is recorded and not yet known to
    /// be accepted protects nothing. The one that rests is found among the
    /// other orders of the agent, whatever their order.
    #[test]
    fn only_a_stop_loss_that_rests_protects_a_position() {
        let limits = testutil::settings().risk;
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let position = position(&agent, Direction::Long);
        let after = |seconds: i64| position.opened_at + TimeDelta::seconds(seconds);
        let resting = stop_loss(&agent);

        // It is being sent, or its answer was lost (REL-003).
        let pending = order::Model {
            state: order::State::Pending,
            ..resting.clone()
        };
        let sent = std::slice::from_ref(&pending);
        assert_eq!(resting_stop_loss(&position, sent), None);
        assert!(!stop_loss_overdue(&position, sent, after(10), &limits));
        assert!(stop_loss_overdue(&position, sent, after(11), &limits));

        // The entry, a stop-loss that was moved, the take-profit and the
        // stop-loss of another position are not it.
        let other = |id: i64, change: fn(&mut order::Model)| {
            let mut order = order::Model {
                id,
                client_order_id: format!("ecn-{id}"),
                ..resting.clone()
            };
            change(&mut order);
            order
        };
        let mut orders = vec![
            other(4, |order| {
                order.kind = order::Kind::Market;
                order.state = order::State::Filled;
            }),
            other(5, |order| order.state = order::State::Canceled),
            other(6, |order| order.kind = order::Kind::TakeProfit),
            other(7, |order| order.trade_id = Some(4)),
            other(8, |order| order.trade_id = None),
            pending,
        ];
        assert_eq!(resting_stop_loss(&position, &orders), None);
        assert!(stop_loss_overdue(&position, &orders, after(11), &limits));
        orders.push(resting.clone());
        for _ in 0..orders.len() {
            orders.rotate_left(1);
            assert_eq!(resting_stop_loss(&position, &orders), Some(&resting));
            assert!(!stop_loss_overdue(&position, &orders, after(3600), &limits));
        }
    }
}
