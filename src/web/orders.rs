//! What the pages show of an agent's trading: its position, its orders and
//! its closed trades.
//!
//! The rules are in [`crate::orders`]. The page of an agent shows the
//! position with the levels of its protective orders and with what it has
//! cost (EXC-010), the orders that rest, and the last trades with what
//! closed each. The record of a decision shows the orders that came of it.
//! Whatever ended outside the service says so (EXC-008). A position and a
//! trade tell the mode that they are of (UI-004): one agent can have traded
//! on paper and with real funds.

use sea_orm::prelude::Decimal;

use super::minute;
use crate::{
    agents::settings::written,
    db::entity::{agent::Mode, order, trade},
    exchange::MarketType,
    orders::signed,
    risk,
};

/// An order as a table shows it.
pub(super) struct OrderRow {
    /// What tells it from the other lines of a list, so that the page knows
    /// a line that is new (ANI-001).
    pub(super) id: i64,
    /// When it was recorded, in UTC.
    pub(super) placed: String,
    pub(super) kind: &'static str,
    pub(super) side: &'static str,
    pub(super) quantity: String,
    /// Its limit, or the price that triggers it.
    pub(super) price: String,
    /// What of it is filled, and at what price.
    pub(super) filled: String,
    pub(super) state: String,
}

impl OrderRow {
    pub(super) fn of(order: &order::Model) -> Self {
        let price = match (order.price, order.stop_price) {
            (Some(limit), _) => written(limit),
            (None, Some(trigger)) => format!("Triggers at {}", written(trigger)),
            (None, None) => "Market".to_owned(),
        };
        let filled = match order.average_price {
            Some(average) if order.filled_quantity > Decimal::ZERO => format!(
                "{} at {}",
                written(order.filled_quantity),
                written(average.round_dp(8))
            ),
            _ => "Nothing".to_owned(),
        };
        // EXC-008: what the service did not do is told apart.
        let state = match order.external {
            true => format!("{} outside Ecnanib", order.state.name()),
            false => order.state.name().to_owned(),
        };
        Self {
            id: order.id,
            placed: minute(order.created_at),
            kind: order.kind.name(),
            side: order.side.name(),
            quantity: written(order.quantity),
            price,
            filled,
            state,
        }
    }
}

/// The open position of an agent.
pub(super) struct PositionView {
    /// Paper or Live (UI-004).
    pub(super) mode: Mode,
    pub(super) facts: Vec<(&'static str, String)>,
    /// Whether an order that closes it is on its way.
    pub(super) closing: bool,
    /// Whether no stop-loss order rests for it (RSK-004).
    pub(super) unprotected: bool,
}

impl PositionView {
    /// `held` is what is left of the position, and `open` are the orders of
    /// the agent that rest or are on their way.
    pub(super) fn of(position: &trade::Model, held: Decimal, open: &[order::Model]) -> Self {
        let of_position = |order: &&order::Model| order.trade_id == Some(position.id);
        let exit = position.direction.entry_side().opposite();
        let closing = open
            .iter()
            .filter(of_position)
            .any(|order| order.side == exit && !order.kind.protects());
        let resting = |kind: order::Kind| {
            let mut orders = open.iter().filter(of_position);
            orders.any(|order| order.kind == kind && order.state != order::State::Pending)
        };
        let level = |level: Option<Decimal>, kind: order::Kind| match level {
            Some(level) if resting(kind) => format!("{}, and its order rests", written(level)),
            Some(level) => format!("{}, and no order rests for it", written(level)),
            None => "None".to_owned(),
        };
        let unprotected = risk::execution::resting_stop_loss(position, open).is_none();

        let mut facts = vec![
            ("Direction", direction(position.direction).to_owned()),
            ("Quantity", written(held)),
        ];
        if held != position.quantity {
            facts.push(("Opened with", written(position.quantity)));
        }
        facts.extend([
            ("Entry price", written(position.entry_price)),
            ("Opened", minute(position.opened_at)),
            (
                "Stop-loss",
                level(position.stop_loss, order::Kind::StopLoss),
            ),
            (
                "Take-profit",
                level(position.take_profit, order::Kind::TakeProfit),
            ),
            ("Fees", written(position.fees)),
        ]);
        if position.market_type == MarketType::Futures {
            facts.push(("Funding", funding(position.funding)));
        }
        if let Some(margin) = position.margin {
            facts.push(("Margin", written(margin)));
        }
        if let Some(price) = position.liquidation_price {
            facts.push(("Liquidation price", written(price)));
        }
        Self {
            mode: position.mode,
            facts,
            closing,
            unprotected,
        }
    }
}

/// A closed trade as a table shows it.
pub(super) struct TradeRow {
    /// What tells it from the other lines of a list (ANI-001).
    pub(super) id: i64,
    /// Paper or Live (UI-004).
    pub(super) mode: Mode,
    /// When it closed, in UTC.
    pub(super) closed: String,
    /// The decision that opened it.
    pub(super) decision: Option<i64>,
    pub(super) direction: &'static str,
    pub(super) quantity: String,
    pub(super) entry: String,
    pub(super) exit: String,
    /// Before fees and funding.
    pub(super) result: String,
    pub(super) fees: String,
    pub(super) funding: String,
    /// After fees and funding.
    pub(super) net: String,
    /// What closed it.
    pub(super) why: &'static str,
    /// What the Strategist model drew from it when it reviewed the trade
    /// (TXP-004). None while it has no lesson.
    pub(super) lesson: Option<String>,
}

impl TradeRow {
    pub(super) fn of(closed: &trade::Model, lesson: Option<String>) -> Self {
        let amount = |amount: Option<Decimal>| amount.map_or_else(|| "Unknown".to_owned(), written);
        let net = closed
            .result
            .map(|result| result - closed.fees - closed.funding);
        Self {
            id: closed.id,
            mode: closed.mode,
            closed: closed.closed_at.map_or_else(|| "Open".to_owned(), minute),
            decision: closed.entry_decision_id,
            direction: direction(closed.direction),
            quantity: written(closed.quantity),
            entry: written(closed.entry_price),
            exit: amount(closed.exit_price.map(|price| price.round_dp(8))),
            result: closed.result.map_or_else(|| "Unknown".to_owned(), signed),
            fees: written(closed.fees),
            funding: match closed.market_type {
                MarketType::Futures => funding(closed.funding),
                MarketType::Spot => "None".to_owned(),
            },
            net: net.map_or_else(|| "Unknown".to_owned(), signed),
            why: closed
                .exit_reason
                .map_or("Unknown", trade::ExitReason::name),
            lesson,
        }
    }
}

fn direction(direction: trade::Direction) -> &'static str {
    match direction {
        trade::Direction::Long => "Long",
        trade::Direction::Short => "Short",
    }
}

/// Funding as a person reads it: what the position paid, or what it
/// received.
fn funding(funding: Decimal) -> String {
    let amount = written(funding.abs().round_dp(8));
    match funding {
        funding if funding > Decimal::ZERO => format!("{amount} paid"),
        funding if funding < Decimal::ZERO => format!("{amount} received"),
        _ => "None".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;
    use crate::{
        db::entity::{
            order::{Kind, Side, State},
            trade::{Direction, ExitReason},
        },
        decisions::snapshot::tests::{agent, close, position, stop_loss},
        scheduler::Timeframe,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn fact<'a>(view: &'a PositionView, name: &str) -> Option<&'a str> {
        let mut facts = view.facts.iter();
        let found = facts.find(|(label, _)| *label == name)?;
        Some(found.1.as_str())
    }

    /// RSK-004, EXC-010: the position is shown with its levels, with
    /// whether an order rests for each, and with what it has cost.
    #[test]
    fn a_position_is_shown_with_its_levels_and_costs() {
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let mut held = position(&agent, Direction::Long);
        held.quantity = decimal("0.020");
        held.entry_price = decimal("50001.50");
        held.stop_loss = Some(decimal("49000"));
        held.take_profit = Some(decimal("52000"));
        held.fees = decimal("0.500015");
        held.funding = decimal("-0.03");
        let mut stop = stop_loss(&agent);
        stop.trade_id = Some(held.id);

        let view = PositionView::of(&held, held.quantity, std::slice::from_ref(&stop));
        assert_eq!(fact(&view, "Direction"), Some("Long"));
        assert_eq!(fact(&view, "Quantity"), Some("0.02"));
        assert_eq!(fact(&view, "Opened with"), None);
        assert_eq!(fact(&view, "Entry price"), Some("50001.5"));
        assert_eq!(fact(&view, "Stop-loss"), Some("49000, and its order rests"));
        assert_eq!(
            fact(&view, "Take-profit"),
            Some("52000, and no order rests for it")
        );
        assert_eq!(fact(&view, "Fees"), Some("0.500015"));
        assert_eq!(fact(&view, "Funding"), Some("0.03 received"));
        // What the exchange has not told is not shown.
        assert_eq!(fact(&view, "Margin"), None);
        assert_eq!(fact(&view, "Liquidation price"), None);
        assert!(!view.unprotected && !view.closing);

        // A stop-loss that is on its way does not rest yet. An order that
        // closes the position is on its way as well, and a part of the
        // position is gone already.
        stop.state = State::Pending;
        let mut closing = stop.clone();
        closing.kind = Kind::Market;
        closing.stop_price = None;
        held.margin = Some(decimal("200.5"));
        held.liquidation_price = Some(decimal("40123.4"));
        held.funding = decimal("0.07");
        let view = PositionView::of(&held, decimal("0.005"), &[stop, closing]);
        assert_eq!(
            fact(&view, "Stop-loss"),
            Some("49000, and no order rests for it")
        );
        assert_eq!(fact(&view, "Quantity"), Some("0.005"));
        assert_eq!(fact(&view, "Opened with"), Some("0.02"));
        assert_eq!(fact(&view, "Funding"), Some("0.07 paid"));
        assert_eq!(fact(&view, "Margin"), Some("200.5"));
        assert_eq!(fact(&view, "Liquidation price"), Some("40123.4"));
        assert!(view.unprotected && view.closing);

        // Spot has no funding.
        let on_spot = crate::decisions::snapshot::tests::agent(MarketType::Spot, Timeframe::H1);
        let mut held = position(&on_spot, Direction::Long);
        held.take_profit = None;
        let view = PositionView::of(&held, held.quantity, &[]);
        assert_eq!(fact(&view, "Funding"), None);
        assert_eq!(fact(&view, "Take-profit"), Some("None"));
    }

    /// EXC-008: an order tells its limit or its trigger, what of it is
    /// filled, and whether it ended outside the service.
    #[test]
    fn an_order_is_shown_with_what_became_of_it() {
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let mut order = stop_loss(&agent);
        order.created_at = close() + TimeDelta::seconds(59);
        let row = OrderRow::of(&order);
        assert_eq!(row.placed, "2026-12-22 12:00 UTC");
        assert_eq!((row.kind, row.side), ("Stop-loss", "Sell"));
        assert_eq!(
            row.price,
            format!("Triggers at {}", written(order.stop_price.unwrap()))
        );
        assert_eq!(row.filled, "Nothing");
        assert_eq!(row.state, "Resting");

        order.state = State::Canceled;
        order.external = true;
        assert_eq!(OrderRow::of(&order).state, "Cancelled outside Ecnanib");

        order.kind = Kind::Limit;
        order.side = Side::Buy;
        order.external = false;
        order.state = State::PartiallyFilled;
        order.price = Some(decimal("49900.0"));
        order.stop_price = None;
        order.quantity = decimal("0.020");
        order.filled_quantity = decimal("0.008");
        order.average_price = Some(decimal("49899.123456789"));
        let row = OrderRow::of(&order);
        assert_eq!((row.kind, row.side), ("Limit", "Buy"));
        assert_eq!(row.quantity, "0.02");
        assert_eq!(row.price, "49900");
        assert_eq!(row.filled, "0.008 at 49899.12345679");
        assert_eq!(row.state, "Partially filled");

        order.kind = Kind::Market;
        order.price = None;
        assert_eq!(OrderRow::of(&order).price, "Market");
    }

    /// EXC-010: a closed trade tells its result before and after what it
    /// cost, and what closed it.
    #[test]
    fn a_closed_trade_is_shown_with_its_result() {
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let mut closed = position(&agent, Direction::Short);
        closed.quantity = decimal("0.02");
        closed.entry_price = decimal("50500");
        closed.exit_price = Some(decimal("51025.5"));
        closed.result = Some(decimal("-10.51"));
        closed.fees = decimal("0.712255");
        closed.funding = decimal("-0.1");
        closed.exit_reason = Some(ExitReason::StopLoss);
        closed.closed_at = Some(close());
        closed.entry_decision_id = Some(31);
        let row = TradeRow::of(&closed, Some("The stop was too tight.".to_owned()));
        assert_eq!(row.lesson.as_deref(), Some("The stop was too tight."));
        assert_eq!(row.closed, "2026-12-22 12:00 UTC");
        assert_eq!(row.decision, Some(31));
        assert_eq!(row.direction, "Short");
        assert_eq!(
            (row.entry.as_str(), row.exit.as_str()),
            ("50500", "51025.5")
        );
        assert_eq!(row.result, "-10.51");
        assert_eq!(row.fees, "0.712255");
        assert_eq!(row.funding, "0.1 received");
        // -10.51 - 0.712255 + 0.1.
        assert_eq!(row.net, "-11.122255");
        assert_eq!(row.why, "Stop-loss");

        closed.result = Some(decimal("12.5"));
        closed.fees = Decimal::ZERO;
        closed.funding = Decimal::ZERO;
        closed.exit_reason = Some(ExitReason::External);
        let row = TradeRow::of(&closed, None);
        assert_eq!(row.lesson, None);
        assert_eq!((row.result.as_str(), row.net.as_str()), ("+12.5", "+12.5"));
        assert_eq!(row.funding, "None");
        assert_eq!(row.why, "Closed outside Ecnanib");
    }
}
