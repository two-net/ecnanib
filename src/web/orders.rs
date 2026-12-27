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
use serde_json::{Value, json};

use super::{cycle::Assets, minute};
use crate::{
    agents::settings::written,
    amounts::{Shown, grouped, in_risk_units, places_of, to_places},
    db::entity::{
        agent::{self, Mode},
        credential::Service,
        order, provider_model, trade,
    },
    decisions::{sizing, snapshot},
    exchange::MarketType,
    experience::trading,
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
    /// When it was recorded, in UTC, and in milliseconds.
    pub(super) placed: String,
    pub(super) at: i64,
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
                assets.average(average)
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
            at: order.created_at.timestamp_millis(),
            kind: order.kind.name(),
            side: order.side.name(),
            quantity: grouped(order.quantity),
            price,
            filled,
            state,
        }
    }

    /// The order as the programming interface tells it (API-005).
    pub(super) fn told(&self) -> Value {
        json!({
            "id": self.id,
            "at": self.at,
            "kind": self.kind,
            "side": self.side,
            "buys": self.side == order::Side::Buy.name(),
            "quantity": self.quantity,
            "price": self.price,
            "filled": self.filled,
            "state": self.state,
        })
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

/// A model that held a role as the programming interface tells it
/// (API-005): by its name, and by that of its provider.
pub(super) fn holder(holder: Option<&Holder>) -> Value {
    match holder {
        Some((model, provider)) => json!({ "model": model, "provider": provider.to_string() }),
        None => Value::Null,
    }
}

/// What tells when a position was opened, among what else is said of it.
const OPENED: &str = "Opened";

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
    /// The leverage of the agent, 1 on Spot.
    pub(super) leverage: u32,
    /// What the exchange holds for it, or its value at that leverage.
    pub(super) margin: String,
    /// Where it would be liquidated. None where that is nowhere.
    pub(super) liquidation: Option<String>,
    /// Whether that is an estimate: on paper, and until it was read.
    pub(super) estimated: bool,
    pub(super) take_profit: Level,
    pub(super) stop_loss: Level,
    /// The models that proposed and approved it.
    pub(super) proposed: Option<Holder>,
    pub(super) approved: Option<Holder>,
    /// When it was opened, in milliseconds. The facts tell the same in UTC.
    pub(super) opened: i64,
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
    /// `agent` that rest or are on their way. `first_stop` is the stop-loss
    /// that the position was opened with, and `models` tells the models that
    /// held the roles.
    pub(super) fn of(
        agent: &agent::Model,
        position: &trade::Model,
        held: Decimal,
        first_stop: Option<Decimal>,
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

        // As the snapshot of a cycle tells them: what the exchange has told
        // of the position, and until then what its leverage makes of it.
        let leverage = snapshot::leverage_of(agent);
        let tied = position
            .margin
            .unwrap_or_else(|| held * position.entry_price / Decimal::from(leverage));
        let told = position.liquidation_price;
        let estimate =
            || sizing::liquidation_estimate(position.direction, position.entry_price, leverage);
        let liquidation = told.or_else(estimate).filter(|_| futures);

        let fine = places_of(tied);
        let mut facts = Vec::new();
        let risked = first_stop.and_then(|stop| {
            trading::risked(
                position.direction,
                position.quantity,
                position.entry_price,
                stop,
            )
        });
        if let Some(risked) = risked {
            let value = position.quantity * position.entry_price;
            facts.push(("Risk at entry", assets.part(risked, value)));
        }
        facts.push(("Fees so far", to_places(position.fees, fine)));
        if futures {
            facts.push(("Funding so far", funding(position.funding, fine)));
        }
        facts.push((OPENED, minute(position.opened_at)));
        if held != position.quantity {
            facts.push(("Opened with", grouped(position.quantity)));
        }
        Self {
            mode: position.mode,
            futures,
            long: position.direction == trade::Direction::Long,
            quantity: grouped(held),
            exact_quantity: written(held),
            entry: assets.average(position.entry_price),
            exact_entry: written(position.entry_price),
            tied: written(tied),
            fine,
            leverage,
            margin: to_places(tied, fine),
            estimated: told.is_none() && liquidation.is_some(),
            liquidation: liquidation.map(|price| assets.average(price)),
            take_profit: level(position.take_profit, order::Kind::TakeProfit),
            stop_loss: level(position.stop_loss, order::Kind::StopLoss),
            proposed: holder(position.strategist_model_id),
            approved: holder(position.risk_reviewer_model_id),
            opened: position.opened_at.timestamp_millis(),
            facts,
            closing: is_closing(position, open),
            unprotected: risk::execution::resting_stop_loss(position, open).is_none(),
        }
    }

    /// The position as the programming interface tells it (API-005).
    ///
    /// What it makes is not told: that takes a price of now, which the
    /// script of a page knows and the service does not write. When it was
    /// opened is told in milliseconds and not among the facts, for the app
    /// to tell in the time zone of the device (UI-003). A margin and a
    /// liquidation price are those of Futures.
    pub(super) fn told(&self) -> Value {
        let level = |level: &Level| json!({ "price": level.price, "rests": level.rests });
        let facts = self.facts.iter().filter(|(name, _)| *name != OPENED);
        json!({
            "mode": self.mode.slug(),
            "long": self.long,
            "quantity": self.quantity,
            "entry": self.entry,
            "leverage": self.leverage,
            "margin": self.futures.then_some(&self.margin),
            "liquidation": self.liquidation,
            "estimated": self.estimated,
            "take_profit": level(&self.take_profit),
            "stop_loss": level(&self.stop_loss),
            "proposed": holder(self.proposed.as_ref()),
            "approved": holder(self.approved.as_ref()),
            "opened": self.opened,
            "facts": facts.map(|(name, fact)| json!([name, fact])).collect::<Vec<_>>(),
            "closing": self.closing,
            "unprotected": self.unprotected,
        })
    }
}

/// A closed trade as a table shows it.
pub(super) struct TradeRow {
    /// What tells it from the other lines of a list (ANI-001).
    pub(super) id: i64,
    /// Paper or Live (UI-004).
    pub(super) mode: Mode,
    /// When it closed, in UTC, and in milliseconds.
    pub(super) closed: String,
    pub(super) at: Option<i64>,
    /// The decision that opened it.
    pub(super) decision: Option<i64>,
    pub(super) long: bool,
    pub(super) direction: &'static str,
    pub(super) quantity: String,
    pub(super) entry: String,
    pub(super) exit: String,
    /// Before fees and funding.
    pub(super) result: Shown,
    pub(super) fees: String,
    pub(super) funding: String,
    /// After fees and funding.
    pub(super) net: Shown,
    /// The same against what it stood to lose at its first stop-loss. None
    /// where that is not known.
    pub(super) in_risk_units: Option<String>,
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
    /// `first_stop` is the stop-loss that the position was opened with.
    pub(super) fn of(
        closed: &trade::Model,
        first_stop: Option<Decimal>,
        lesson: Option<String>,
        models: &HashMap<i64, Holder>,
        assets: &Assets,
    ) -> Self {
        let unknown = || "Unknown".to_owned();
        let holder = |model: Option<i64>| models.get(&model?).cloned();
        let net = closed
            .result
            .map(|result| trading::net(result, closed.fees, closed.funding));
        let fine = places_of(closed.quantity * closed.entry_price);
        let made = |amount: Option<Decimal>| match amount {
            Some(amount) => Shown::made(amount, fine),
            None => unknown().into(),
        };
        let risked = first_stop.and_then(|stop| {
            trading::risked(closed.direction, closed.quantity, closed.entry_price, stop)
        });
        Self {
            id: closed.id,
            mode: closed.mode,
            closed: closed.closed_at.map_or_else(|| "Open".to_owned(), minute),
            at: closed.closed_at.map(|at| at.timestamp_millis()),
            decision: closed.entry_decision_id,
            long: closed.direction == trade::Direction::Long,
            direction: direction(closed.direction),
            quantity: grouped(closed.quantity),
            entry: assets.average(closed.entry_price),
            exit: closed
                .exit_price
                .map_or_else(unknown, |price| assets.average(price)),
            result: made(closed.result),
            fees: to_places(closed.fees, fine),
            funding: match closed.market_type {
                MarketType::Futures => funding(closed.funding, fine),
                MarketType::Spot => "None".to_owned(),
            },
            net: made(net),
            in_risk_units: net
                .zip(risked)
                .map(|(net, risked)| in_risk_units(net / risked)),
            proposed: holder(closed.strategist_model_id),
            approved: holder(closed.risk_reviewer_model_id),
            why: closed
                .exit_reason
                .map_or("Unknown", trade::ExitReason::name),
            lesson,
        }
    }

    /// The trade as the programming interface tells it (API-005).
    pub(super) fn told(&self) -> Value {
        json!({
            "id": self.id,
            "mode": self.mode.slug(),
            "at": self.at,
            "long": self.long,
            "quantity": self.quantity,
            "entry": self.entry,
            "exit": self.exit,
            "result": self.result.told(),
            "fees": self.fees,
            "funding": self.funding,
            "net": self.net.told(),
            "in_risk_units": self.in_risk_units,
            "why": self.why,
            "proposed": holder(self.proposed.as_ref()),
            "approved": holder(self.approved.as_ref()),
            "lesson": self.lesson,
        })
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
fn funding(funding: Decimal, places: u32) -> String {
    let amount = to_places(funding.abs(), places);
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
            &agent,
            &held,
            held.quantity,
            Some(decimal("49500")),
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
        // Its margin and its liquidation price are those of its leverage
        // while the exchange has told none, and the page says so.
        assert_eq!((view.tied.as_str(), view.fine), ("200.006", 2));
        assert_eq!((view.leverage, view.margin.as_str()), (5, "200.01"));
        assert_eq!(view.liquidation.as_deref(), Some("40,001.2"));
        assert!(view.estimated);
        // What it stood to lose at the stop-loss that it was opened with,
        // and not at the one that is in force.
        assert_eq!(fact(&view, "Risk at entry"), Some("10.03 USDT"));
        assert_eq!(fact(&view, "Fees so far"), Some("0.50"));
        // Who proposed it, and that who approved it is not in the catalog.
        assert_eq!(view.proposed, models().remove(&3));
        assert_eq!(view.approved, None);
        assert_eq!(fact(&view, "Funding so far"), Some("0.03 received"));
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
            &agent,
            &held,
            decimal("0.005"),
            None,
            &[stop, closing],
            &models(),
            &assets(),
        );
        assert_eq!(view.stop_loss, level("49,000.0", false));
        assert_eq!(view.quantity, "0.005");
        assert_eq!(fact(&view, "Opened with"), Some("0.02"));
        assert_eq!(fact(&view, "Funding so far"), Some("0.07 paid"));
        // Where it is not known what it was opened with, that is not told.
        assert_eq!(fact(&view, "Risk at entry"), None);
        assert_eq!(view.margin, "200.50");
        assert_eq!(view.tied, "200.5");
        assert_eq!(view.liquidation.as_deref(), Some("40,123.4"));
        assert!(!view.estimated);
        assert!(view.unprotected && view.closing);

        // Spot has no funding, no leverage and no liquidation.
        let on_spot = crate::decisions::snapshot::tests::agent(MarketType::Spot, Timeframe::H1);
        let mut held = position(&on_spot, Direction::Long);
        held.take_profit = None;
        let view = PositionView::of(
            &on_spot,
            &held,
            held.quantity,
            None,
            &[],
            &models(),
            &assets(),
        );
        assert_eq!(fact(&view, "Funding so far"), None);
        assert_eq!((view.liquidation, view.estimated), (None, false));
        assert_eq!(view.leverage, 1);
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
        // An average, in the places of a price of the pair.
        assert_eq!(row.filled, "0.008 at 49,899.1");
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
        let made = |text: &str, tone| Shown {
            text: text.to_owned(),
            tone,
        };
        let row = TradeRow::of(
            &closed,
            Some(decimal("51000")),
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
        assert_eq!(row.result, made("−10.51", "fall"));
        assert_eq!(row.fees, "0.71");
        assert_eq!(row.funding, "0.10 received");
        // -10.51 - 0.712255 + 0.1.
        assert_eq!(row.net, made("−11.12", "fall"));
        // It stood to lose 0.02 times 500.
        assert_eq!(row.in_risk_units.as_deref(), Some("−1.11R"));
        assert_eq!(row.why, "Stop-loss");

        closed.result = Some(decimal("12.5"));
        closed.fees = Decimal::ZERO;
        closed.funding = Decimal::ZERO;
        closed.exit_reason = Some(ExitReason::External);
        let row = TradeRow::of(&closed, Some(decimal("51000")), None, &models(), &assets());
        assert_eq!(row.lesson, None);
        assert_eq!(row.result, made("+12.50", "rise"));
        assert_eq!(row.net, made("+12.50", "rise"));
        assert_eq!(row.in_risk_units.as_deref(), Some("+1.25R"));
        assert_eq!(row.funding, "None");
        assert_eq!(row.why, "Closed outside Ecnanib");

        // What it risked is not told where its first stop-loss is not known,
        // or was no risk. The last one in force is not taken for it.
        assert!(closed.stop_loss.is_some());
        for first_stop in [None, Some(decimal("50500"))] {
            let row = TradeRow::of(&closed, first_stop, None, &models(), &assets());
            assert_eq!(row.in_risk_units, None);
        }

        // Nothing is known of a trade without a result.
        closed.result = None;
        let row = TradeRow::of(&closed, Some(decimal("51000")), None, &models(), &assets());
        assert_eq!(row.net, made("Unknown", ""));
        assert_eq!(row.in_risk_units, None);
    }

    /// API-005: the interface tells a position, an order and a trade as the
    /// page shows them, with every time in milliseconds and with nothing
    /// that the script of the page counts with.
    #[test]
    fn the_interface_tells_what_the_page_shows() {
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let mut held = position(&agent, Direction::Long);
        held.quantity = decimal("0.020");
        held.entry_price = decimal("50001.50");
        held.stop_loss = Some(decimal("49000"));
        held.strategist_model_id = Some(3);
        let mut stop = stop_loss(&agent);
        stop.trade_id = Some(held.id);
        let opened = held.opened_at.timestamp_millis();
        let resting = std::slice::from_ref(&stop);
        let view = PositionView::of(
            &agent,
            &held,
            held.quantity,
            None,
            resting,
            &models(),
            &assets(),
        );
        let told = view.told();
        assert_eq!(told["mode"], agent.mode.slug());
        assert_eq!(told["long"], true);
        assert_eq!(told["quantity"], "0.02");
        assert_eq!(told["entry"], "50,001.5");
        assert_eq!(
            (&told["leverage"], &told["margin"]),
            (&json!(5), &json!("200.01"))
        );
        assert_eq!(
            (&told["liquidation"], &told["estimated"]),
            (&json!("40,001.2"), &json!(true))
        );
        assert_eq!(
            told["stop_loss"],
            json!({ "price": "49,000.0", "rests": true })
        );
        assert_eq!(told["take_profit"]["rests"], false);
        let proposed = json!({ "model": "Claude Opus", "provider": "Claude" });
        assert_eq!(
            (&told["proposed"], &told["approved"]),
            (&proposed, &Value::Null)
        );
        // When it was opened is a number, and the facts say it no second
        // time in UTC.
        assert_eq!(told["opened"], opened);
        assert_eq!(fact(&view, OPENED), Some("2026-12-22 09:00 UTC"));
        let facts = told["facts"].as_array().unwrap();
        assert_eq!(facts.len(), view.facts.len() - 1);
        assert!(facts.contains(&json!(["Fees so far", "0.98"])), "{facts:?}");
        assert_eq!(
            (&told["closing"], &told["unprotected"]),
            (&json!(false), &json!(false))
        );
        // The exact numbers are for the script of the page alone.
        assert!(told.get("exact_entry").is_none() && told.get("tied").is_none());

        // Spot has no margin to tell.
        let on_spot = crate::decisions::snapshot::tests::agent(MarketType::Spot, Timeframe::H1);
        let bought = position(&on_spot, Direction::Long);
        let view = PositionView::of(
            &on_spot,
            &bought,
            bought.quantity,
            None,
            &[],
            &models(),
            &assets(),
        );
        let told = view.told();
        assert_eq!(
            (&told["margin"], &told["liquidation"]),
            (&Value::Null, &Value::Null)
        );

        let told = OrderRow::of(&stop, &assets()).told();
        assert_eq!(told["id"], stop.id);
        assert_eq!(told["at"], stop.created_at.timestamp_millis());
        assert_eq!(
            (&told["kind"], &told["side"]),
            (&json!("Stop-loss"), &json!("Sell"))
        );
        assert_eq!(told["buys"], false);
        assert_eq!(told["state"], "Resting");

        let mut closed = position(&agent, Direction::Short);
        closed.quantity = decimal("0.02");
        closed.entry_price = decimal("50500");
        closed.exit_price = Some(decimal("51025.5"));
        closed.result = Some(decimal("-10.51"));
        closed.exit_reason = Some(ExitReason::StopLoss);
        closed.closed_at = Some(close());
        let lesson = Some("The stop was too tight.".to_owned());
        let row = TradeRow::of(
            &closed,
            Some(decimal("51000")),
            lesson,
            &models(),
            &assets(),
        );
        let told = row.told();
        assert_eq!(told["at"], close().timestamp_millis());
        assert_eq!(
            (&told["mode"], &told["long"]),
            (&json!(agent.mode.slug()), &json!(false))
        );
        assert_eq!(told["result"], json!({ "text": "−10.51", "tone": "fall" }));
        assert_eq!(told["net"]["tone"], "fall");
        assert_eq!(told["in_risk_units"], row.in_risk_units.as_deref().unwrap());
        assert_eq!(told["why"], "Stop-loss");
        assert_eq!(told["lesson"], "The stop was too tight.");
        // A trade that is still open has closed at no time.
        closed.closed_at = None;
        let row = TradeRow::of(&closed, None, None, &models(), &assets());
        assert_eq!(row.told()["at"], Value::Null);
    }
}
