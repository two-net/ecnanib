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

use std::collections::HashMap;

use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, prelude::Decimal};

use super::{cycle::Assets, grouped, minute, money, places_of, with_sign};
use crate::{
    agents::settings::written,
    db::entity::{agent::Mode, credential::Service, order, provider_model, trade},
    exchange::MarketType,
    risk,
};

/// The models that held the roles of `trades` when they were opened, by
/// their identifiers.
pub(super) async fn holders(
    db: &impl ConnectionTrait,
    trades: impl IntoIterator<Item = &trade::Model>,
) -> Result<HashMap<i64, Holder>, DbErr> {
    let ids: Vec<i64> = trades
        .into_iter()
        .flat_map(|trade| [trade.strategist_model_id, trade.risk_reviewer_model_id])
        .flatten()
        .collect();
    let models = provider_model::Entity::find()
        .filter(provider_model::Column::Id.is_in(ids))
        .all(db)
        .await?;
    Ok(models
        .into_iter()
        .map(|model| (model.id, (model.display_name, model.provider.into())))
        .collect())
}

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
    pub(super) fn of(order: &order::Model, assets: &Assets) -> Self {
        let price = match (order.price, order.stop_price) {
            (Some(limit), _) => assets.price(limit),
            (None, Some(trigger)) => format!("Triggers at {}", assets.price(trigger)),
            (None, None) => "Market".to_owned(),
        };
        let filled = match order.average_price {
            Some(average) if order.filled_quantity > Decimal::ZERO => format!(
                "{} at {}",
                grouped(order.filled_quantity),
                assets.price(average)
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
            quantity: grouped(order.quantity),
            price,
            filled,
            state,
        }
    }
}

/// Whether an order among `open` closes `position` and is on its way.
pub(super) fn is_closing(position: &trade::Model, open: &[order::Model]) -> bool {
    let exit = position.direction.entry_side().opposite();
    open.iter().any(|order| {
        order.trade_id == Some(position.id) && order.side == exit && !order.kind.protects()
    })
}

/// A model that held a role, and its provider.
pub(super) type Holder = (String, Service);

/// The open position of an agent.
pub(super) struct PositionView {
    /// Paper or Live (UI-004).
    pub(super) mode: Mode,
    pub(super) futures: bool,
    pub(super) long: bool,
    /// What is left of it, as it is read and as the script counts with it.
    pub(super) quantity: String,
    pub(super) exact_quantity: String,
    pub(super) entry: String,
    pub(super) exact_entry: String,
    /// What its return is a share of: its margin, or on Spot what was paid.
    pub(super) tied: String,
    /// How many decimal places what it makes takes, beside that.
    pub(super) fine: u32,
    pub(super) margin: Option<String>,
    pub(super) liquidation: Option<String>,
    pub(super) take_profit: Level,
    pub(super) stop_loss: Level,
    /// The models that proposed and approved it.
    pub(super) proposed: Option<Holder>,
    pub(super) approved: Option<Holder>,
    /// What else there is to say of it.
    pub(super) facts: Vec<(&'static str, String)>,
    /// Whether an order that closes it is on its way.
    pub(super) closing: bool,
    /// Whether no stop-loss order rests for it (RSK-004).
    pub(super) unprotected: bool,
}

/// A level that protects a position.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Level {
    /// None where the position has none.
    pub(super) price: Option<String>,
    /// Whether an order rests for it.
    pub(super) rests: bool,
}

impl PositionView {
    /// `held` is what is left of the position, and `open` are the orders of
    /// the agent that rest or are on their way. `models` tells the models
    /// that held the roles.
    pub(super) fn of(
        position: &trade::Model,
        held: Decimal,
        open: &[order::Model],
        models: &HashMap<i64, Holder>,
        assets: &Assets,
    ) -> Self {
        let of_position = |order: &&order::Model| order.trade_id == Some(position.id);
        let resting = |kind: order::Kind| {
            let mut orders = open.iter().filter(of_position);
            orders.any(|order| order.kind == kind && order.state != order::State::Pending)
        };
        let level = |level: Option<Decimal>, kind: order::Kind| Level {
            price: level.map(|level| assets.price(level)),
            rests: resting(kind),
        };
        let holder = |model: Option<i64>| models.get(&model?).cloned();
        let futures = position.market_type == MarketType::Futures;

        let tied = position.margin.unwrap_or(held * position.entry_price);

        let mut facts = vec![("Opened", minute(position.opened_at))];
        if held != position.quantity {
            facts.push(("Opened with", grouped(position.quantity)));
        }
        facts.push(("Fees", money(position.fees)));
        if futures {
            facts.push(("Funding", funding(position.funding)));
        }
        Self {
            mode: position.mode,
            futures,
            long: position.direction == trade::Direction::Long,
            quantity: grouped(held),
            exact_quantity: written(held),
            entry: assets.price(position.entry_price),
            exact_entry: written(position.entry_price),
            tied: written(tied),
            fine: places_of(tied),
            margin: position.margin.map(money),
            liquidation: position.liquidation_price.map(|price| assets.price(price)),
            take_profit: level(position.take_profit, order::Kind::TakeProfit),
            stop_loss: level(position.stop_loss, order::Kind::StopLoss),
            proposed: holder(position.strategist_model_id),
            approved: holder(position.risk_reviewer_model_id),
            facts,
            closing: is_closing(position, open),
            unprotected: risk::execution::resting_stop_loss(position, open).is_none(),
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
    /// Whether it made something or lost it, as the styles name it.
    pub(super) tone: &'static str,
    /// The models that proposed and approved it.
    pub(super) proposed: Option<Holder>,
    pub(super) approved: Option<Holder>,
    /// What closed it.
    pub(super) why: &'static str,
    /// What the Strategist model drew from it when it reviewed the trade
    /// (TXP-004). None while it has no lesson.
    pub(super) lesson: Option<String>,
}

impl TradeRow {
    pub(super) fn of(
        closed: &trade::Model,
        lesson: Option<String>,
        models: &HashMap<i64, Holder>,
        assets: &Assets,
    ) -> Self {
        let unknown = || "Unknown".to_owned();
        let holder = |model: Option<i64>| models.get(&model?).cloned();
        let net = closed
            .result
            .map(|result| result - closed.fees - closed.funding);
        Self {
            id: closed.id,
            mode: closed.mode,
            closed: closed.closed_at.map_or_else(|| "Open".to_owned(), minute),
            decision: closed.entry_decision_id,
            direction: direction(closed.direction),
            quantity: grouped(closed.quantity),
            entry: assets.price(closed.entry_price),
            exit: closed
                .exit_price
                .map_or_else(unknown, |price| assets.price(price)),
            result: closed.result.map_or_else(unknown, with_sign),
            fees: money(closed.fees),
            funding: match closed.market_type {
                MarketType::Futures => funding(closed.funding),
                MarketType::Spot => "None".to_owned(),
            },
            net: net.map_or_else(unknown, with_sign),
            tone: match net {
                Some(net) if net > Decimal::ZERO => "rise",
                Some(net) if net < Decimal::ZERO => "fall",
                _ => "",
            },
            proposed: holder(closed.strategist_model_id),
            approved: holder(closed.risk_reviewer_model_id),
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
    let amount = money(funding.abs());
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

    /// The pair of the agents: prices in tenths, quantities in thousandths.
    fn assets() -> Assets {
        Assets {
            base: "BTC".to_owned(),
            quote: "USDT".to_owned(),
            places: Some((1, 3)),
        }
    }

    /// The models that held the roles of the position.
    fn models() -> HashMap<i64, Holder> {
        HashMap::from([
            (3, ("Claude Opus".to_owned(), Service::Claude)),
            (4, ("Gemini Pro".to_owned(), Service::Gemini)),
        ])
    }

    fn level(price: &str, rests: bool) -> Level {
        Level {
            price: Some(price.to_owned()),
            rests,
        }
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
        held.strategist_model_id = Some(3);
        held.risk_reviewer_model_id = Some(5);
        let mut stop = stop_loss(&agent);
        stop.trade_id = Some(held.id);

        let view = PositionView::of(
            &held,
            held.quantity,
            std::slice::from_ref(&stop),
            &models(),
            &assets(),
        );
        assert!(view.long && view.futures);
        assert_eq!(view.quantity, "0.02");
        assert_eq!(fact(&view, "Opened with"), None);
        assert_eq!(view.entry, "50,001.5");
        // The script counts with the exact numbers, and the page shows them
        // as they are read.
        assert_eq!(view.exact_entry, "50001.5");
        assert_eq!(view.exact_quantity, "0.02");
        assert_eq!(view.stop_loss, level("49,000.0", true));
        assert_eq!(view.take_profit, level("52,000.0", false));
        // What was paid for it, while its margin is not known.
        assert_eq!((view.tied.as_str(), view.fine), ("1000.03", 2));
        assert_eq!(fact(&view, "Fees"), Some("0.500015"));
        // Who proposed it, and that who approved it is not in the catalog.
        assert_eq!(view.proposed, models().remove(&3));
        assert_eq!(view.approved, None);
        assert_eq!(fact(&view, "Funding"), Some("0.03 received"));
        // What the exchange has not told is not shown.
        assert_eq!((view.margin, view.liquidation), (None, None));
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
        let view = PositionView::of(
            &held,
            decimal("0.005"),
            &[stop, closing],
            &models(),
            &assets(),
        );
        assert_eq!(view.stop_loss, level("49,000.0", false));
        assert_eq!(view.quantity, "0.005");
        assert_eq!(fact(&view, "Opened with"), Some("0.02"));
        assert_eq!(fact(&view, "Funding"), Some("0.07 paid"));
        assert_eq!(view.margin.as_deref(), Some("200.50"));
        assert_eq!(view.tied, "200.5");
        assert_eq!(view.liquidation.as_deref(), Some("40,123.4"));
        assert!(view.unprotected && view.closing);

        // Spot has no funding.
        let on_spot = crate::decisions::snapshot::tests::agent(MarketType::Spot, Timeframe::H1);
        let mut held = position(&on_spot, Direction::Long);
        held.take_profit = None;
        let view = PositionView::of(&held, held.quantity, &[], &models(), &assets());
        assert_eq!(fact(&view, "Funding"), None);
        assert_eq!(view.take_profit, Level::default());
        assert!(!view.futures);
    }

    /// EXC-008: an order tells its limit or its trigger, what of it is
    /// filled, and whether it ended outside the service.
    #[test]
    fn an_order_is_shown_with_what_became_of_it() {
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let mut order = stop_loss(&agent);
        order.created_at = close() + TimeDelta::seconds(59);
        let row = OrderRow::of(&order, &assets());
        assert_eq!(row.placed, "2026-12-22 12:00 UTC");
        assert_eq!((row.kind, row.side), ("Stop-loss", "Sell"));
        assert_eq!(
            row.price,
            format!("Triggers at {}", assets().price(order.stop_price.unwrap()))
        );
        assert_eq!(row.filled, "Nothing");
        assert_eq!(row.state, "Resting");

        order.state = State::Canceled;
        order.external = true;
        assert_eq!(
            OrderRow::of(&order, &assets()).state,
            "Cancelled outside Ecnanib"
        );

        order.kind = Kind::Limit;
        order.side = Side::Buy;
        order.external = false;
        order.state = State::PartiallyFilled;
        order.price = Some(decimal("49900.0"));
        order.stop_price = None;
        order.quantity = decimal("0.020");
        order.filled_quantity = decimal("0.008");
        order.average_price = Some(decimal("49899.123456789"));
        let row = OrderRow::of(&order, &assets());
        assert_eq!((row.kind, row.side), ("Limit", "Buy"));
        assert_eq!(row.quantity, "0.02");
        assert_eq!(row.price, "49,900.0");
        assert_eq!(row.filled, "0.008 at 49,899.12345679");
        assert_eq!(row.state, "Partially filled");

        order.kind = Kind::Market;
        order.price = None;
        assert_eq!(OrderRow::of(&order, &assets()).price, "Market");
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
        let row = TradeRow::of(
            &closed,
            Some("The stop was too tight.".to_owned()),
            &models(),
            &assets(),
        );
        assert_eq!(row.lesson.as_deref(), Some("The stop was too tight."));
        assert_eq!(row.closed, "2026-12-22 12:00 UTC");
        assert_eq!(row.decision, Some(31));
        assert_eq!(row.direction, "Short");
        assert_eq!(
            (row.entry.as_str(), row.exit.as_str()),
            ("50,500.0", "51,025.5")
        );
        assert_eq!(row.result, "−10.51");
        assert_eq!(row.fees, "0.712255");
        assert_eq!(row.funding, "0.10 received");
        // -10.51 - 0.712255 + 0.1.
        assert_eq!(row.net, "−11.122255");
        assert_eq!(row.why, "Stop-loss");

        closed.result = Some(decimal("12.5"));
        closed.fees = Decimal::ZERO;
        closed.funding = Decimal::ZERO;
        closed.exit_reason = Some(ExitReason::External);
        let row = TradeRow::of(&closed, None, &models(), &assets());
        assert_eq!(row.lesson, None);
        assert_eq!(
            (row.result.as_str(), row.net.as_str()),
            ("+12.50", "+12.50")
        );
        assert_eq!(row.funding, "None");
        assert_eq!(row.why, "Closed outside Ecnanib");
    }
}
