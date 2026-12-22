//! How a simulated order is filled (EXC-011). Pure: the prices come from the
//! exchange's public data, and nothing here asks for them.
//!
//! - A **market** order is filled at once at the latest price, worse by
//!   `paper.slippage_percent`, for the taker fee.
//! - A **limit** entry rests. It is filled at its price, for the maker fee,
//!   by the first 1-minute candle that trades at it or through it.
//! - A **stop-loss** is filled by the first candle that reaches its trigger:
//!   at the trigger, or at the candle's open if the price jumped past it,
//!   worse by the slippage, for the taker fee.
//! - A **take-profit** is filled by the first candle that reaches its
//!   trigger: at the trigger, worse by the slippage, for the taker fee.
//! - A candle that reaches both the stop-loss and the take-profit of a
//!   position fills the stop-loss: a candle does not tell which came first,
//!   and the simulation assumes the worse.
//! - A Futures position pays and receives **funding** at the rates that the
//!   exchange published while it was open, if `paper.funding` is on.
//!
//! An order is checked against the candles that open after it was placed.

use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use sea_orm::prelude::Decimal;

use super::ledger::Execution;
use crate::{
    config::FeeRates,
    db::entity::{
        order::{self, Kind, Side},
        trade::Direction,
    },
    exchange::{Candle, FundingEvent, Interval},
};

/// What a simulated fill assumes.
#[derive(Debug, Clone)]
pub struct Assumptions {
    pub slippage_percent: Decimal,
    /// As percentages of the value of a fill: 0.1 is 0.1%.
    pub fees: FeeRates,
    /// The asset that a fee is charged in: the pair's quote asset.
    pub fee_asset: String,
}

/// `price`, worse for the side `side` by `slippage_percent` of it.
pub fn slipped(price: Decimal, side: Side, slippage_percent: Decimal) -> Decimal {
    let by = price * slippage_percent / Decimal::ONE_HUNDRED;
    match side {
        Side::Buy => price + by,
        Side::Sell => price - by,
    }
}

fn execution(
    order: &order::Model,
    price: Decimal,
    rate: Decimal,
    assumed: &Assumptions,
    at: DateTime<Utc>,
) -> Execution {
    let quantity = order.quantity - order.filled_quantity;
    let fee = price * quantity * rate / Decimal::ONE_HUNDRED;
    Execution {
        exchange_trade_id: None,
        price,
        quantity,
        fee,
        fee_asset: assumed.fee_asset.clone(),
        fee_in_quote: Some(fee),
        at,
    }
}

/// The fill of the market order `order` at `at`, when the latest price is
/// `price`.
pub fn at_market(
    order: &order::Model,
    price: Decimal,
    assumed: &Assumptions,
    at: DateTime<Utc>,
) -> Execution {
    let price = slipped(price, order.side, assumed.slippage_percent);
    execution(order, price, assumed.fees.taker, assumed, at)
}

/// The fill of the resting order `order` by `candle`, if the candle fills
/// it. It is filled when the candle closes: that is when it is known.
pub fn touched(order: &order::Model, candle: &Candle, assumed: &Assumptions) -> Option<Execution> {
    let at = candle.open_time + Interval::M1.length();
    let (maker, taker) = (assumed.fees.maker, assumed.fees.taker);
    let slip = |price| slipped(price, order.side, assumed.slippage_percent);
    let (price, rate) = match (order.kind, order.side) {
        (Kind::Market, _) => return None,
        (Kind::Limit, Side::Buy) => {
            let limit = order.price?;
            (candle.low <= limit).then_some((limit, maker))?
        }
        (Kind::Limit, Side::Sell) => {
            let limit = order.price?;
            (candle.high >= limit).then_some((limit, maker))?
        }
        // The stop-loss of a long position sells as the price falls.
        (Kind::StopLoss, Side::Sell) => {
            let trigger = order.stop_price?;
            (candle.low <= trigger).then(|| (slip(trigger.min(candle.open)), taker))?
        }
        (Kind::StopLoss, Side::Buy) => {
            let trigger = order.stop_price?;
            (candle.high >= trigger).then(|| (slip(trigger.max(candle.open)), taker))?
        }
        (Kind::TakeProfit, side) => {
            let trigger = order.stop_price?;
            let reached = match side {
                Side::Sell => candle.high >= trigger,
                Side::Buy => candle.low <= trigger,
            };
            reached.then(|| (slip(trigger), taker))?
        }
    };
    Some(execution(order, price, rate, assumed, at))
}

/// The order in which the resting orders of an agent are checked against a
/// candle: an entry, then the stop-loss, then the take-profit.
pub fn rank(kind: Kind) -> u8 {
    match kind {
        Kind::Market | Kind::Limit => 0,
        Kind::StopLoss => 1,
        Kind::TakeProfit => 2,
    }
}

/// What a position of `quantity` in `direction` paid in the fundings
/// `events`, less what it received. A long position pays a rate above zero,
/// and a short one receives it.
pub fn funding(direction: Direction, quantity: Decimal, events: &[FundingEvent]) -> Decimal {
    let paid: Decimal = events
        .iter()
        .map(|event| event.rate * event.mark_price * quantity)
        .sum();
    match direction {
        Direction::Long => paid,
        Direction::Short => -paid,
    }
}

/// The start of the minute that `at` is in.
pub fn minute_of(at: DateTime<Utc>) -> DateTime<Utc> {
    at.duration_trunc(TimeDelta::minutes(1)).unwrap_or(at)
}

/// The start of the first minute that begins at `at` or after it: the first
/// candle that an order placed at `at` is checked against.
pub fn minute_from(at: DateTime<Utc>) -> DateTime<Utc> {
    let start = minute_of(at);
    if start == at {
        start
    } else {
        start + TimeDelta::minutes(1)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::{
        db::entity::agent::Mode,
        decisions::snapshot::tests::{agent, stop_loss},
        exchange::MarketType,
        scheduler::Timeframe,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, minute, 0).unwrap()
    }

    fn assumed() -> Assumptions {
        Assumptions {
            slippage_percent: decimal("0.1"),
            // 0.02% and 0.05%.
            fees: FeeRates {
                maker: decimal("0.02"),
                taker: decimal("0.05"),
            },
            fee_asset: "USDT".to_owned(),
        }
    }

    fn candle(open: &str, high: &str, low: &str, close: &str) -> Candle {
        Candle {
            open_time: at(5),
            open: decimal(open),
            high: decimal(high),
            low: decimal(low),
            close: decimal(close),
            volume: decimal("12"),
        }
    }

    /// An order of 0.01 that rests on `market`.
    fn resting(market: MarketType, side: Side, kind: Kind, level: &str) -> order::Model {
        let mut order = stop_loss(&agent(market, Timeframe::H1));
        order.mode = Mode::Paper;
        order.quantity = decimal("0.01");
        order.side = side;
        order.kind = kind;
        order.price = (kind == Kind::Limit).then(|| decimal(level));
        order.stop_price = kind.protects().then(|| decimal(level));
        order
    }

    /// EXC-011: a market order is filled at the latest price, worse by the
    /// slippage, for the taker fee, charged in the quote asset.
    #[test]
    fn a_market_order_is_filled_at_the_price_less_the_slippage() {
        let mut buy = resting(MarketType::Spot, Side::Buy, Kind::Market, "0");
        buy.quantity = decimal("0.02");
        let bought = at_market(&buy, decimal("50000"), &assumed(), at(7));
        // 0.1% of 50000 is 50.
        assert_eq!(bought.price, decimal("50050"));
        assert_eq!(bought.quantity, decimal("0.02"));
        // 50050 × 0.02 × 0.0005.
        assert_eq!(bought.fee, decimal("0.5005"));
        assert_eq!(bought.fee_in_quote, Some(decimal("0.5005")));
        assert_eq!(bought.fee_asset, "USDT");
        assert_eq!(bought.exchange_trade_id, None);
        assert_eq!(bought.at, at(7));

        let sell = resting(MarketType::Futures, Side::Sell, Kind::Market, "0");
        let sold = at_market(&sell, decimal("50000"), &assumed(), at(7));
        assert_eq!(sold.price, decimal("49950"));
    }

    /// EXC-011: a limit entry is filled at its price, for the maker fee, by
    /// a candle that trades at it or through it, and by no other.
    #[test]
    fn a_limit_entry_is_filled_by_a_candle_that_reaches_it() {
        let buy = resting(MarketType::Spot, Side::Buy, Kind::Limit, "49500");
        let above = candle("50000", "50200", "49500.1", "50100");
        assert_eq!(touched(&buy, &above, &assumed()), None);
        for reaching in [
            candle("50000", "50200", "49500", "50100"),
            candle("49800", "49900", "49000", "49100"),
        ] {
            let filled = touched(&buy, &reaching, &assumed()).unwrap();
            assert_eq!(filled.price, decimal("49500"));
            // 49500 × 0.01 × 0.0002.
            assert_eq!(filled.fee, decimal("0.099"));
            // When the candle closes.
            assert_eq!(filled.at, at(6));
        }

        let sell = resting(MarketType::Futures, Side::Sell, Kind::Limit, "50500");
        let below = candle("50000", "50499.9", "49900", "50100");
        assert_eq!(touched(&sell, &below, &assumed()), None);
        let reaching = candle("50000", "50500", "49900", "50100");
        let filled = touched(&sell, &reaching, &assumed()).unwrap();
        assert_eq!(filled.price, decimal("50500"));
    }

    /// EXC-011: a stop-loss is filled by a wick that reaches its trigger, at
    /// the trigger less the slippage. If the price jumped past the trigger,
    /// it is filled at the candle's open: no better price was there.
    #[test]
    fn a_stop_loss_is_filled_at_its_trigger_or_at_the_open_past_it() {
        let long = resting(MarketType::Spot, Side::Sell, Kind::StopLoss, "49000");
        let above = candle("50000", "50200", "49000.1", "50100");
        assert_eq!(touched(&long, &above, &assumed()), None);
        // The wick reaches it, though the candle closes above it.
        let wick = candle("50000", "50200", "48990", "50100");
        let filled = touched(&long, &wick, &assumed()).unwrap();
        // 49000 less 0.1%.
        assert_eq!(filled.price, decimal("48951"));
        // 48951 × 0.01 × 0.0005.
        assert_eq!(filled.fee, decimal("0.244755"));
        // A jump: the candle opens below the trigger.
        let jump = candle("48000", "48100", "47900", "48050");
        let filled = touched(&long, &jump, &assumed()).unwrap();
        assert_eq!(filled.price, decimal("47952"));

        // A short position: its stop-loss buys as the price rises.
        let short = resting(MarketType::Futures, Side::Buy, Kind::StopLoss, "51000");
        let below = candle("50000", "50999.9", "49900", "50100");
        assert_eq!(touched(&short, &below, &assumed()), None);
        let wick = candle("50000", "51010", "49900", "50100");
        assert_eq!(
            touched(&short, &wick, &assumed()).unwrap().price,
            decimal("51051")
        );
        let jump = candle("52000", "52100", "51900", "52050");
        assert_eq!(
            touched(&short, &jump, &assumed()).unwrap().price,
            decimal("52052")
        );
    }

    /// EXC-011: a take-profit is filled by a candle that reaches its
    /// trigger, at the trigger less the slippage.
    #[test]
    fn a_take_profit_is_filled_by_a_candle_that_reaches_it() {
        let below = candle("50000", "50999.9", "49900", "50100");
        let reaching = candle("50000", "51000", "49900", "50100");
        let long = resting(MarketType::Spot, Side::Sell, Kind::TakeProfit, "51000");
        assert_eq!(touched(&long, &below, &assumed()), None);
        let filled = touched(&long, &reaching, &assumed()).unwrap();
        assert_eq!(filled.price, decimal("50949"));
        // The taker fee: 50949 × 0.01 × 0.0005.
        assert_eq!(filled.fee, decimal("0.254745"));

        let short = resting(MarketType::Futures, Side::Buy, Kind::TakeProfit, "49000");
        assert_eq!(touched(&short, &below, &assumed()), None);
        let falling = candle("50000", "50100", "49000", "49500");
        assert_eq!(
            touched(&short, &falling, &assumed()).unwrap().price,
            decimal("49049")
        );
    }

    /// EXC-011: the stop-loss is checked before the take-profit, so that a
    /// candle that reaches both fills the stop-loss.
    #[test]
    fn the_stop_loss_is_checked_before_the_take_profit() {
        let stop = resting(MarketType::Spot, Side::Sell, Kind::StopLoss, "49000");
        let profit = resting(MarketType::Spot, Side::Sell, Kind::TakeProfit, "51000");
        let entry = resting(MarketType::Spot, Side::Buy, Kind::Limit, "49500");
        let both = candle("50000", "51500", "48500", "50100");
        assert!(touched(&stop, &both, &assumed()).is_some());
        assert!(touched(&profit, &both, &assumed()).is_some());
        let mut orders = [&profit, &stop, &entry];
        orders.sort_by_key(|order| rank(order.kind));
        assert_eq!(
            orders.map(|order| order.kind),
            [Kind::Limit, Kind::StopLoss, Kind::TakeProfit]
        );
    }

    /// EXC-011: a long position pays the fundings above zero and receives
    /// those below, on its quantity at the mark price. A short one mirrors
    /// it.
    #[test]
    fn funding_is_paid_on_the_quantity_at_the_mark_price() {
        let event = |rate: &str, mark: &str| FundingEvent {
            at: at(0),
            rate: decimal(rate),
            mark_price: decimal(mark),
        };
        let events = [event("0.0001", "50000"), event("-0.0003", "51000")];
        // 0.0001 × 50000 × 0.2 = 1, and -0.0003 × 51000 × 0.2 = -3.06.
        let paid = funding(Direction::Long, decimal("0.2"), &events);
        assert_eq!(paid, decimal("-2.06"));
        let paid = funding(Direction::Short, decimal("0.2"), &events);
        assert_eq!(paid, decimal("2.06"));
        assert_eq!(funding(Direction::Long, decimal("0.2"), &[]), Decimal::ZERO);
    }

    /// EXC-011: an order is checked against the candles that open after it
    /// was placed.
    #[test]
    fn an_order_is_checked_from_the_next_minute() {
        let placed = at(7) + TimeDelta::seconds(12);
        assert_eq!(minute_of(placed), at(7));
        assert_eq!(minute_from(placed), at(8));
        assert_eq!(minute_from(at(7)), at(7));
    }
}
