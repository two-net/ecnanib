//! The market snapshot of a decision cycle (DEC-002).
//!
//! A snapshot is what the four roles are given to decide on, and what the
//! decision record keeps of the market (DEC-013). It is assembled once, at
//! the start of the cycle, from two sources:
//!
//! - [`MarketData`]: what the exchange tells of the pair without a
//!   credential (EXC-002). Agents that share a market and a pair share one
//!   read of it (PRF-003).
//! - [`Holdings`]: what the service's own records tell of the agent.
//!
//! Every number in it is computed here or passed on exactly, and written as
//! text, so that no provider does arithmetic and none reads a rounded value
//! (DEC-003, DB-006). Candles are rows under one list of columns, which
//! costs a provider fewer tokens than a name for every value.

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    prelude::{Decimal, Expr},
};
use serde_json::{Value, json};

use super::{indicators, sizing};
use crate::{
    agents::settings::written,
    config::FeeRates,
    db::entity::{
        agent, order,
        trade::{self, Direction},
    },
    exchange::{Candle, Exchange, ExchangeError, Funding, Interval, Listing, MarketType},
    prompts::{self, Context},
    scheduler::Timeframe,
};

/// How long the exchange is given, each time, to have the candle that just
/// closed before it is asked again. After the last, the snapshot is given
/// up.
pub const FRESH_PAUSES: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// How many candles of each timeframe are read beyond those that a snapshot
/// shows. The indicators are computed over all of them (DEC-003): an average
/// needs history behind the candles it is shown with, and the average over
/// 50 candles needs more than the 48 that a 15m snapshot shows of its
/// context.
pub const WARM_UP: u32 = 60;

/// What the snapshot says of the liquidation price it holds.
const LIQUIDATION_NOTE: &str = "An estimate from the entry price and the leverage, before the \
                                exchange's maintenance margin and fees. The real price is closer \
                                to the entry.";

/// What a snapshot says of a liquidation price that the exchange told.
const LIQUIDATION_TOLD: &str = "As the exchange holds it for the open position.";

/// The candles of an agent's timeframe.
pub const fn interval(timeframe: Timeframe) -> Interval {
    match timeframe {
        Timeframe::M15 => Interval::M15,
        Timeframe::H1 => Interval::H1,
        Timeframe::H4 => Interval::H4,
        Timeframe::D1 => Interval::D1,
    }
}

/// The candles of a context timeframe.
pub const fn context_interval(context: Context) -> Interval {
    match context {
        Context::H1 => Interval::H1,
        Context::H4 => Interval::H4,
        Context::D1 => Interval::D1,
        Context::W1 => Interval::W1,
    }
}

/// What the exchange tells of a pair at a candle close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketData {
    /// Of the timeframe, closed, oldest first. The last one closed at the
    /// candle close. There are [`WARM_UP`] more than a snapshot shows.
    pub candles: Vec<Candle>,
    /// Of the context timeframe, closed, oldest first, with as many more.
    pub context_candles: Vec<Candle>,
    pub price: Decimal,
    /// On Futures.
    pub funding: Option<Funding>,
    /// What the exchange lists of the pair: whether it trades now, and the
    /// rules that every order is formed to (EXC-003).
    pub listing: Listing,
}

impl MarketData {
    /// Reads the market data of `pair` on `market` for a cycle of
    /// `timeframe` whose candle closed at `close`. It reads as many candles
    /// as the prompts of the timeframe say (PRM-002), and [`WARM_UP`] more
    /// for the indicators.
    ///
    /// The exchange may be a moment behind the clock. If it does not have
    /// the candle that closed at `close` yet, it is asked again after each
    /// of `pauses`. A snapshot without that candle would be of the candle
    /// before, so none is made.
    pub async fn read(
        exchange: &dyn Exchange,
        market: MarketType,
        pair: &str,
        timeframe: Timeframe,
        close: DateTime<Utc>,
        pauses: &[Duration],
    ) -> Result<Self, ExchangeError> {
        let horizon = prompts::horizon(timeframe);
        let own = interval(timeframe);
        let mut pauses = pauses.iter();
        let candles = loop {
            let candles = exchange
                .candles(market, pair, own, horizon.candles + WARM_UP, close)
                .await?;
            let newest = candles.last().map(|candle| candle.open_time + own.length());
            if newest == Some(close) {
                break candles;
            }
            let Some(pause) = pauses.next() else {
                return Err(ExchangeError::InvalidResponse(
                    "the exchange does not have the candle that just closed".to_owned(),
                ));
            };
            tokio::time::sleep(*pause).await;
        };
        let context = context_interval(horizon.context);
        let wanted = horizon.context_candles + WARM_UP;
        let context_candles = exchange.candles(market, pair, context, wanted, close);
        let funding = async {
            match market {
                MarketType::Spot => Ok(None),
                MarketType::Futures => exchange.funding(pair).await.map(Some),
            }
        };
        let (context_candles, price, funding, listing) = tokio::try_join!(
            context_candles,
            exchange.price(market, pair),
            funding,
            exchange.listing(market, pair)
        )?;
        let listing = listing.ok_or_else(|| {
            ExchangeError::InvalidResponse(
                "the exchange lists no such pair on this market".to_owned(),
            )
        })?;
        Ok(Self {
            candles,
            context_candles,
            price,
            funding,
            listing,
        })
    }
}

/// What the service's records tell of an agent at the start of a cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holdings {
    /// The open position. An agent has one at most.
    pub position: Option<trade::Model>,
    /// The orders that still rest, oldest first.
    pub orders: Vec<order::Model>,
    /// The result of every trade so far, after fees and funding, in the
    /// pair's quote asset.
    pub realized: Decimal,
}

impl Holdings {
    pub async fn read(db: &impl ConnectionTrait, agent: &agent::Model) -> Result<Self, DbErr> {
        let position = trade::Entity::find()
            .filter(trade::Column::AgentId.eq(agent.id))
            .filter(trade::Column::ClosedAt.is_null())
            .order_by_desc(trade::Column::Id)
            .one(db)
            .await?;
        let orders = order::Entity::find()
            .filter(order::Column::AgentId.eq(agent.id))
            .filter(order::Column::State.is_in(order::State::OPEN))
            .order_by_asc(order::Column::Id)
            .all(db)
            .await?;
        // Summed by the database, exactly. The fees of an open position are
        // paid already, so they count.
        let realized: Option<Decimal> = trade::Entity::find()
            .select_only()
            .column_as(
                Expr::cust("COALESCE(SUM(COALESCE(result, 0) - fees - funding), 0)"),
                "realized",
            )
            .filter(trade::Column::AgentId.eq(agent.id))
            .into_tuple()
            .one(db)
            .await?;
        Ok(Self {
            position,
            orders,
            realized: realized.unwrap_or_default(),
        })
    }

    /// What the open position ties up of the agent's capital: its value at
    /// entry on Spot, and its margin on Futures. The margin is what the
    /// exchange holds for the position, where the service has read it
    /// (EXC-007), and otherwise the value at the agent's leverage.
    pub fn committed(&self, agent: &agent::Model) -> Decimal {
        let Some(position) = &self.position else {
            return Decimal::ZERO;
        };
        if let Some(margin) = position.margin {
            return margin;
        }
        let value = position.quantity * position.entry_price;
        value / Decimal::from(leverage_of(agent))
    }
}

/// The leverage that the agent trades with: its setting on Futures, and
/// none on Spot.
pub fn leverage_of(agent: &agent::Model) -> u32 {
    match agent.market_type {
        MarketType::Spot => 1,
        MarketType::Futures => u32::try_from(agent.leverage).unwrap_or(1).max(1),
    }
}

fn time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// A percentage, to four decimal places.
fn percent(value: Decimal) -> String {
    written(value.round_dp(4))
}

/// The newest `count` of `candles`, as a snapshot shows them.
fn candles_of(interval: Interval, candles: &[Candle], count: u32) -> Value {
    let older = candles.len().saturating_sub(count as usize);
    let rows: Vec<Value> = candles[older..]
        .iter()
        .map(|candle| {
            json!([
                time(candle.open_time),
                written(candle.open),
                written(candle.high),
                written(candle.low),
                written(candle.close),
                written(candle.volume),
            ])
        })
        .collect();
    json!({
        "interval": interval.to_string(),
        "columns": ["open_time", "open", "high", "low", "close", "volume"],
        "rows": rows,
    })
}

fn position_of(agent: &agent::Model, position: &trade::Model, price: Decimal) -> Value {
    let moved = match position.direction {
        Direction::Long => price - position.entry_price,
        Direction::Short => position.entry_price - price,
    };
    let unrealized = moved * position.quantity;
    let value = position.quantity * position.entry_price;
    let unrealized_percent =
        (!value.is_zero()).then(|| percent(Decimal::ONE_HUNDRED * unrealized / value));
    let mut held = json!({
        "direction": match position.direction {
            Direction::Long => "long",
            Direction::Short => "short",
        },
        "quantity": written(position.quantity),
        "entry_price": written(position.entry_price),
        "opened_at": time(position.opened_at),
        "value_at_entry": written(value),
        "unrealized_result": written(unrealized.round_dp(8)),
        "unrealized_result_percent": unrealized_percent,
        "fees_paid": written(position.fees),
    });
    if agent.market_type == MarketType::Futures {
        held["funding_paid"] = json!(written(position.funding));
    }
    held
}

fn order_of(order: &order::Model) -> Value {
    json!({
        "side": match order.side {
            order::Side::Buy => "buy",
            order::Side::Sell => "sell",
        },
        "kind": match order.kind {
            order::Kind::Market => "market",
            order::Kind::Limit => "limit",
            order::Kind::StopLoss => "stop_loss",
            order::Kind::TakeProfit => "take_profit",
        },
        "quantity": written(order.quantity),
        "filled_quantity": written(order.filled_quantity),
        "price": order.price.map(written),
        "stop_price": order.stop_price.map(written),
        "reduce_only": order.reduce_only,
        "created_at": time(order.created_at),
    })
}

fn futures_of(agent: &agent::Model, funding: &Funding, position: Option<&trade::Model>) -> Value {
    let leverage = leverage_of(agent);
    // Where the exchange would liquidate the position, as it tells it
    // (EXC-007). Until the service has read that, an estimate.
    let told = position.and_then(|position| position.liquidation_price);
    let liquidation = told.or_else(|| {
        let position = position?;
        sizing::liquidation_estimate(position.direction, position.entry_price, leverage)
    });
    // Where a new position at this leverage would be liquidated, as a
    // distance from its entry.
    let distance = (leverage > 1).then(|| Decimal::ONE_HUNDRED / Decimal::from(leverage));
    json!({
        "mark_price": written(funding.mark_price),
        "funding_rate_percent": percent(funding.rate * Decimal::ONE_HUNDRED),
        "next_funding_at": time(funding.next_at),
        "leverage": leverage,
        "margin": "isolated",
        "liquidation_price": liquidation.map(written),
        "liquidation_distance_percent": distance.map(percent),
        "liquidation_note": if told.is_some() { LIQUIDATION_TOLD } else { LIQUIDATION_NOTE },
    })
}

/// The volatility measure in `snapshot` (DEC-002): the average true range of
/// the agent's own timeframe, in the unit of the price. None where the
/// candles were too few for one.
///
/// The distance of a stop-loss from its entry is told as a multiple of it
/// (SLX-001). A snapshot is removed after its retention period (DB-005), so
/// the proposal of the cycle keeps the measure.
pub fn volatility(snapshot: &Value) -> Option<Decimal> {
    let timeframe = snapshot.get("timeframe")?.as_str()?;
    let range = snapshot.get("indicators")?.get(timeframe)?.get("atr_14")?;
    let range: Decimal = range.as_str()?.parse().ok()?;
    Some(range).filter(|range| *range > Decimal::ZERO)
}

/// The snapshot of `agent` for the candle that closed at `close`, as the
/// decision record holds it and as every role is given it.
///
/// `fees` are what the configuration file says the exchange charges on the
/// agent's market.
pub fn assemble(
    agent: &agent::Model,
    market: &MarketData,
    holdings: &Holdings,
    fees: FeeRates,
    close: DateTime<Utc>,
    taken_at: DateTime<Utc>,
) -> Value {
    let horizon = prompts::horizon(agent.timeframe);
    let own = interval(agent.timeframe);
    let context = context_interval(horizon.context);
    let position = holdings.position.as_ref();
    let committed = holdings.committed(agent).round_dp(8);
    let available = (agent.allocated_capital - committed).max(Decimal::ZERO);

    let mut snapshot = json!({
        "taken_at": time(taken_at),
        "candle_close_at": time(close),
        "market": agent.market_type.slug(),
        "pair": agent.pair,
        "timeframe": own.to_string(),
        "context_timeframe": context.to_string(),
        "price": written(market.price),
        "indicators": {
            own.to_string(): indicators::of(&market.candles),
            context.to_string(): indicators::of(&market.context_candles),
        },
        "position": position.map(|position| position_of(agent, position, market.price)),
        "orders": holdings.orders.iter().map(order_of).collect::<Vec<_>>(),
        "capital": {
            "allocated": written(agent.allocated_capital),
            "committed": written(committed),
            "available": written(available),
            "realized_result": written(holdings.realized),
        },
        "fees": {
            "maker_percent": written(fees.maker),
            "taker_percent": written(fees.taker),
        },
        "trading_rules": {
            "price_step": written(market.listing.rules.price_step),
            "quantity_step": written(market.listing.rules.quantity_step),
            "min_order_value": written(market.listing.rules.min_order_value),
        },
        "candles": candles_of(own, &market.candles, horizon.candles),
        "context_candles": candles_of(context, &market.context_candles, horizon.context_candles),
    });
    if let Some(funding) = &market.funding {
        snapshot["futures"] = futures_of(agent, funding, position);
    }
    snapshot
}

#[cfg(test)]
pub mod tests {
    use chrono::{TimeDelta, TimeZone};

    use super::*;
    use crate::{
        db::entity::agent::{Mode, State},
        exchange::fake::{FakeExchange, Market},
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    pub fn close() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// `count` candles of `interval`, the last of which closes at `close`.
    /// The price climbs by one a candle and ends at `last`.
    fn series(interval: Interval, count: u32, close: DateTime<Utc>, last: i64) -> Vec<Candle> {
        (0..i64::from(count))
            .map(|index| {
                let behind = i64::from(count) - index;
                let price = Decimal::from(last - behind + 1);
                Candle {
                    open_time: close - interval.length() * i32::try_from(behind).unwrap(),
                    open: price - Decimal::ONE,
                    high: price + Decimal::TWO,
                    low: price - Decimal::TWO,
                    close: price,
                    volume: Decimal::TEN,
                }
            })
            .collect()
    }

    /// What the exchange holds for a cycle of `timeframe` at `close`: the
    /// candles of both timeframes, more than a cycle reads, a price and the
    /// funding.
    pub fn market(timeframe: Timeframe, close: DateTime<Utc>) -> Market {
        let horizon = prompts::horizon(timeframe);
        let own = interval(timeframe);
        let context = context_interval(horizon.context);
        // The context candle that holds `close` is open, unless it ends there.
        let step = context.seconds();
        let context_close = close.timestamp().div_euclid(step) * step;
        let context_close = DateTime::from_timestamp(context_close, 0).unwrap();
        Market {
            candles: vec![
                (
                    own,
                    series(own, horizon.candles + WARM_UP + 10, close, 50_000),
                ),
                (
                    context,
                    series(
                        context,
                        horizon.context_candles + WARM_UP + 10,
                        context_close,
                        49_990,
                    ),
                ),
            ],
            price: decimal("50001.5"),
            funding: Funding {
                mark_price: decimal("50002.25"),
                rate: decimal("0.0001"),
                next_at: close + TimeDelta::hours(4),
            },
        }
    }

    pub fn agent(market: MarketType, timeframe: Timeframe) -> agent::Model {
        agent::Model {
            id: 12,
            user_id: 7,
            name: "Test".to_owned(),
            market_type: market,
            pair: "BTCUSDT".to_owned(),
            timeframe,
            mode: Mode::Paper,
            allocated_capital: decimal("1000"),
            risk_per_trade_percent: decimal("2"),
            leverage: 5,
            daily_loss_percent: decimal("6"),
            max_drawdown_percent: decimal("25"),
            min_reward_to_risk: decimal("1.2"),
            min_confidence: decimal("0.55"),
            daily_ai_budget: None,
            monthly_ai_budget: None,
            daily_budget_warned_at: None,
            monthly_budget_warned_at: None,
            automatic_roles: false,
            experience_in_prompts: true,
            lessons_in_prompts: true,
            entries_in_prompts: true,
            stop_losses_in_prompts: true,
            take_profits_in_prompts: true,
            actions_in_prompts: true,
            state: State::Running,
            archived_at: None,
            paused_until: None,
            drawdown_from: None,
            created_at: close(),
            updated_at: close(),
        }
    }

    pub fn position(agent: &agent::Model, direction: Direction) -> trade::Model {
        trade::Model {
            id: 3,
            user_id: agent.user_id,
            agent_id: agent.id,
            mode: agent.mode,
            market_type: agent.market_type,
            pair: agent.pair.clone(),
            quote_asset: Some("USDT".to_owned()),
            direction,
            entry_decision_id: None,
            strategist_model_id: None,
            risk_reviewer_model_id: None,
            quantity: decimal("0.04"),
            entry_price: decimal("49000"),
            exit_price: None,
            result: None,
            fees: decimal("0.98"),
            funding: decimal("0.12"),
            stop_loss: Some(decimal("48500")),
            take_profit: Some(decimal("51000")),
            margin: None,
            liquidation_price: None,
            exit_reason: None,
            opened_at: close() - TimeDelta::hours(3),
            closed_at: None,
        }
    }

    pub fn stop_loss(agent: &agent::Model) -> order::Model {
        order::Model {
            id: 9,
            user_id: agent.user_id,
            agent_id: agent.id,
            decision_id: None,
            trade_id: Some(3),
            mode: agent.mode,
            market_type: agent.market_type,
            pair: agent.pair.clone(),
            client_order_id: "ecn-9".to_owned(),
            exchange_order_id: None,
            side: order::Side::Sell,
            kind: order::Kind::StopLoss,
            reduce_only: true,
            quantity: decimal("0.04"),
            price: None,
            stop_price: Some(decimal("48500")),
            state: order::State::New,
            filled_quantity: decimal("0"),
            average_price: None,
            external: false,
            cancel_requested_at: None,
            followed_until: None,
            stop_loss: None,
            take_profit: None,
            created_at: close() - TimeDelta::hours(3),
            updated_at: close() - TimeDelta::hours(3),
        }
    }

    async fn read(exchange: &FakeExchange, market: MarketType, timeframe: Timeframe) -> MarketData {
        MarketData::read(exchange, market, "BTCUSDT", timeframe, close(), &[])
            .await
            .unwrap()
    }

    fn nothing_held() -> Holdings {
        Holdings {
            position: None,
            orders: Vec::new(),
            realized: Decimal::ZERO,
        }
    }

    /// DEC-002, PRM-002: as many candles of each timeframe are read as the
    /// prompts of the timeframe say, and those that the indicators are
    /// computed with. Every one of them is closed.
    #[tokio::test]
    async fn market_data_is_read_as_the_timeframe_needs_it() {
        for (timeframe, own, context, candles, context_candles) in [
            (Timeframe::M15, "15m", "1H", 96, 48),
            (Timeframe::H1, "1H", "4H", 120, 60),
            (Timeframe::H4, "4H", "1D", 120, 60),
            (Timeframe::D1, "1D", "1W", 120, 52),
        ] {
            let exchange = FakeExchange::new(testutil::exchange_time());
            exchange.market(Some(market(timeframe, close())));
            let spot = read(&exchange, MarketType::Spot, timeframe).await;
            let warm_up = WARM_UP as usize;
            assert_eq!(spot.candles.len(), candles + warm_up, "{timeframe}");
            assert_eq!(
                spot.context_candles.len(),
                context_candles + warm_up,
                "{timeframe}"
            );
            // The snapshot shows what the prompts say, the newest of them.
            let agent = agent(MarketType::Spot, timeframe);
            let fees = testutil::settings().exchange.binance.fees;
            let fees = fees.get(MarketType::Spot);
            let shown = assemble(&agent, &spot, &nothing_held(), fees, close(), close());
            let rows = |part: &str| shown[part]["rows"].as_array().unwrap().clone();
            assert_eq!(rows("candles").len(), candles, "{timeframe}");
            assert_eq!(
                rows("context_candles").len(),
                context_candles,
                "{timeframe}"
            );
            let newest = time(spot.candles.last().unwrap().open_time);
            assert_eq!(rows("candles")[candles - 1][0], newest, "{timeframe}");
            // DEC-003: every indicator has the history it needs, on both
            // timeframes.
            for (of, indicators) in shown["indicators"].as_object().unwrap() {
                for (name, value) in indicators.as_object().unwrap() {
                    assert!(!value.is_null(), "{timeframe}: {name} of {of}");
                }
            }
            assert_eq!(spot.price, decimal("50001.5"));
            assert_eq!(spot.funding, None);
            // The last candle is the one that just closed.
            let last = spot.candles.last().unwrap();
            assert_eq!(last.open_time + interval(timeframe).length(), close());
            assert_eq!(last.close, decimal("50000"));
            let last = spot.context_candles.last().unwrap();
            let length = context_interval(prompts::horizon(timeframe).context).length();
            assert!(last.open_time + length <= close(), "{timeframe}");
            // EXC-003: with the trading rules of the pair.
            assert_eq!(spot.listing, crate::exchange::fake::listing("BTCUSDT"));
            // EXC-002: public market data, and nothing of Futures on Spot.
            assert_eq!(
                exchange.market_reads(),
                [
                    format!("candles {own} spot BTCUSDT"),
                    format!("candles {context} spot BTCUSDT"),
                    "price spot BTCUSDT".to_owned(),
                    "listing spot BTCUSDT".to_owned(),
                ]
            );

            let futures = read(&exchange, MarketType::Futures, timeframe).await;
            let funding = futures.funding.unwrap();
            assert_eq!(funding.mark_price, decimal("50002.25"));
            assert_eq!(
                exchange.market_reads()[4..],
                [
                    format!("candles {own} futures BTCUSDT"),
                    format!("candles {context} futures BTCUSDT"),
                    "price futures BTCUSDT".to_owned(),
                    "funding futures BTCUSDT".to_owned(),
                    "listing futures BTCUSDT".to_owned(),
                ]
            );
        }
    }

    /// A snapshot is of the candle that just closed, or there is none.
    #[tokio::test]
    async fn no_snapshot_is_made_of_an_older_candle() {
        let exchange = FakeExchange::new(testutil::exchange_time());
        // The exchange holds the candles of a quarter of an hour before.
        exchange.market(Some(market(
            Timeframe::M15,
            close() - TimeDelta::minutes(15),
        )));
        let pauses = [Duration::from_millis(5), Duration::from_millis(5)];
        let read = |pauses: &'static [Duration]| {
            MarketData::read(
                &exchange,
                MarketType::Spot,
                "BTCUSDT",
                Timeframe::M15,
                close(),
                pauses,
            )
        };
        let error = read(&[]).await.unwrap_err();
        assert!(
            matches!(error, ExchangeError::InvalidResponse(_)),
            "{error}"
        );
        assert_eq!(exchange.market_reads().len(), 1);
        // It is asked again after each pause, and for nothing else.
        let pauses: &'static [Duration] = Box::leak(Box::new(pauses));
        let error = read(pauses).await.unwrap_err();
        assert!(
            error.to_string().contains("the candle that just closed"),
            "{error}"
        );
        assert_eq!(
            exchange.market_reads()[1..],
            ["candles 15m spot BTCUSDT"; 3]
        );

        // A pair that the exchange has no candle of, and an exchange that
        // cannot be read.
        exchange.market(Some(Market {
            candles: Vec::new(),
            ..market(Timeframe::M15, close())
        }));
        let error = read(&[]).await.unwrap_err();
        assert!(
            matches!(error, ExchangeError::InvalidResponse(_)),
            "{error}"
        );
        exchange.market(None);
        let error = read(&[]).await.unwrap_err();
        assert!(matches!(error, ExchangeError::Unavailable(_)), "{error}");
    }

    /// SLX-001: the volatility measure of a snapshot is the average true
    /// range of the agent's own timeframe, and none where the candles were
    /// too few for one.
    #[tokio::test]
    async fn the_volatility_measure_is_that_of_the_agents_timeframe() {
        let of = |range: Value| {
            volatility(&json!({
                "timeframe": "1H",
                "indicators": { "1H": { "atr_14": range }, "4H": { "atr_14": "910.5" } },
            }))
        };
        assert_eq!(of(json!("123.45")), Some(decimal("123.45")));
        // Too few candles for one, and a market that did not move.
        assert_eq!(of(Value::Null), None);
        assert_eq!(of(json!("0")), None);
        assert_eq!(of(json!("many")), None);
        assert_eq!(volatility(&json!({ "timeframe": "1H" })), None);
        assert_eq!(volatility(&json!({ "indicators": {} })), None);

        // Of a snapshot as a cycle assembles it.
        let exchange = FakeExchange::new(testutil::exchange_time());
        exchange.market(Some(market(Timeframe::M15, close())));
        let data = read(&exchange, MarketType::Spot, Timeframe::M15).await;
        let agent = agent(MarketType::Spot, Timeframe::M15);
        let fees = testutil::settings()
            .exchange
            .binance
            .fees
            .get(MarketType::Spot);
        let snapshot = assemble(&agent, &data, &nothing_held(), fees, close(), close());
        let written = snapshot["indicators"]["15m"]["atr_14"].as_str();
        let range: Decimal = written.expect("an average true range").parse().unwrap();
        assert!(range > Decimal::ZERO, "{range}");
        assert_eq!(volatility(&snapshot), Some(range));
    }

    /// DEC-002: what a snapshot holds on Spot, for an agent without a
    /// position.
    #[tokio::test]
    async fn a_spot_snapshot_holds_what_a_decision_needs() {
        let exchange = FakeExchange::new(testutil::exchange_time());
        exchange.market(Some(market(Timeframe::M15, close())));
        let data = read(&exchange, MarketType::Spot, Timeframe::M15).await;
        let agent = agent(MarketType::Spot, Timeframe::M15);
        let fees = testutil::settings()
            .exchange
            .binance
            .fees
            .get(MarketType::Spot);
        let taken_at = close() + TimeDelta::seconds(2);
        let snapshot = assemble(&agent, &data, &nothing_held(), fees, close(), taken_at);

        let mut names: Vec<&str> = snapshot
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        let mut expected = vec![
            "taken_at",
            "candle_close_at",
            "market",
            "pair",
            "timeframe",
            "context_timeframe",
            "price",
            "indicators",
            "position",
            "orders",
            "capital",
            "fees",
            "trading_rules",
            "candles",
            "context_candles",
        ];
        expected.sort_unstable();
        assert_eq!(names, expected);
        // EXC-003: what every order is formed to.
        assert_eq!(
            snapshot["trading_rules"],
            json!({ "price_step": "0.1", "quantity_step": "0.001", "min_order_value": "5" })
        );
        assert_eq!(snapshot["taken_at"], "2026-12-22T12:00:02Z");
        assert_eq!(snapshot["candle_close_at"], "2026-12-22T12:00:00Z");
        assert_eq!(snapshot["market"], "spot");
        assert_eq!(snapshot["pair"], "BTCUSDT");
        assert_eq!(snapshot["timeframe"], "15m");
        assert_eq!(snapshot["context_timeframe"], "1H");
        assert_eq!(snapshot["price"], "50001.5");
        assert_eq!(snapshot["position"], Value::Null);
        assert_eq!(snapshot["orders"], json!([]));
        assert_eq!(
            snapshot["capital"],
            json!({
                "allocated": "1000",
                "committed": "0",
                "available": "1000",
                "realized_result": "0",
            })
        );
        assert_eq!(
            snapshot["fees"],
            json!({ "maker_percent": "0.1", "taker_percent": "0.1" })
        );

        // Candles are rows under one list of columns, exact and oldest first.
        let candles = &snapshot["candles"];
        assert_eq!(candles["interval"], "15m");
        assert_eq!(
            candles["columns"],
            json!(["open_time", "open", "high", "low", "close", "volume"])
        );
        let rows = candles["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 96);
        assert_eq!(
            rows[95],
            json!([
                "2026-12-22T11:45:00Z",
                "49999",
                "50002",
                "49998",
                "50000",
                "10"
            ])
        );
        assert_eq!(rows[0][0], "2026-12-21T12:00:00Z");
        let context = &snapshot["context_candles"];
        assert_eq!(context["interval"], "1H");
        assert_eq!(context["rows"].as_array().unwrap().len(), 48);
        assert_eq!(context["rows"][47][0], "2026-12-22T11:00:00Z");

        // DEC-003: the indicators of both timeframes, computed here.
        let indicators = snapshot["indicators"].as_object().unwrap();
        assert_eq!(indicators.len(), 2);
        assert_eq!(indicators["15m"], indicators::of(&data.candles));
        assert_eq!(indicators["1H"], indicators::of(&data.context_candles));
        // The price climbs by one a candle: every move is a gain.
        assert_eq!(indicators["15m"]["rsi_14"], "100");
        assert_eq!(indicators["15m"]["highest_high_20"], "50002");
        assert_eq!(indicators["15m"]["lowest_low_20"], "49979");
        assert_eq!(indicators["15m"]["volume_vs_average_20"], "1");
        // The snapshot shows 48 candles of the context. The slow average is
        // computed all the same, over the candles that were read with them:
        // the last of them closed at 49990, 24.5 above it.
        assert_eq!(data.context_candles.len(), 48 + WARM_UP as usize);
        assert_eq!(indicators["1H"]["ema_20"], "49980.5");
        assert_eq!(indicators["1H"]["ema_50"], "49965.5");
        // Without that history there is no slow average, and the snapshot
        // says so.
        let short = MarketData {
            context_candles: data.context_candles[WARM_UP as usize..].to_vec(),
            ..data.clone()
        };
        let snapshot = assemble(&agent, &short, &nothing_held(), fees, close(), taken_at);
        assert_eq!(snapshot["indicators"]["1H"]["ema_20"], "49980.5");
        assert_eq!(snapshot["indicators"]["1H"]["ema_50"], Value::Null);
        assert_eq!(
            snapshot["context_candles"]["rows"]
                .as_array()
                .unwrap()
                .len(),
            48
        );
    }

    /// DEC-002: on Futures a snapshot adds the mark price, the funding
    /// rate, the leverage and the liquidation price, and it tells of the
    /// open position and its orders.
    #[tokio::test]
    async fn a_futures_snapshot_adds_funding_leverage_and_liquidation() {
        let exchange = FakeExchange::new(testutil::exchange_time());
        exchange.market(Some(market(Timeframe::H1, close())));
        let data = read(&exchange, MarketType::Futures, Timeframe::H1).await;
        let agent = agent(MarketType::Futures, Timeframe::H1);
        let fees = testutil::settings()
            .exchange
            .binance
            .fees
            .get(MarketType::Futures);

        let flat = assemble(&agent, &data, &nothing_held(), fees, close(), close());
        assert_eq!(flat["market"], "futures");
        assert_eq!(flat["timeframe"], "1H");
        assert_eq!(flat["context_timeframe"], "4H");
        assert_eq!(
            flat["fees"],
            json!({ "maker_percent": "0.02", "taker_percent": "0.05" })
        );
        assert_eq!(
            flat["futures"],
            json!({
                "mark_price": "50002.25",
                "funding_rate_percent": "0.01",
                "next_funding_at": "2026-12-22T16:00:00Z",
                "leverage": 5,
                "margin": "isolated",
                "liquidation_price": null,
                "liquidation_distance_percent": "20",
                "liquidation_note": LIQUIDATION_NOTE,
            })
        );

        // A long of 0.04 at 49000 is worth 1960, on a margin of a fifth.
        let held = Holdings {
            position: Some(position(&agent, Direction::Long)),
            orders: vec![stop_loss(&agent)],
            realized: decimal("-12.5"),
        };
        let long = assemble(&agent, &data, &held, fees, close(), close());
        assert_eq!(
            long["position"],
            json!({
                "direction": "long",
                "quantity": "0.04",
                "entry_price": "49000",
                "opened_at": "2026-12-22T09:00:00Z",
                "value_at_entry": "1960",
                // (50001.5 - 49000) × 0.04, and that of 1960.
                "unrealized_result": "40.06",
                "unrealized_result_percent": "2.0439",
                "fees_paid": "0.98",
                "funding_paid": "0.12",
            })
        );
        assert_eq!(
            long["orders"],
            json!([{
                "side": "sell",
                "kind": "stop_loss",
                "quantity": "0.04",
                "filled_quantity": "0",
                "price": null,
                "stop_price": "48500",
                "reduce_only": true,
                "created_at": "2026-12-22T09:00:00Z",
            }])
        );
        assert_eq!(
            long["capital"],
            json!({
                "allocated": "1000",
                "committed": "392",
                "available": "608",
                "realized_result": "-12.5",
            })
        );
        // A fifth below the entry.
        assert_eq!(long["futures"]["liquidation_price"], "39200");

        let held = Holdings {
            position: Some(position(&agent, Direction::Short)),
            ..held
        };
        let short = assemble(&agent, &data, &held, fees, close(), close());
        assert_eq!(short["position"]["direction"], "short");
        assert_eq!(short["position"]["unrealized_result"], "-40.06");
        assert_eq!(short["position"]["unrealized_result_percent"], "-2.0439");
        assert_eq!(short["futures"]["liquidation_price"], "58800");

        // On Spot the same position ties up its whole value, and more than
        // is allocated leaves nothing available.
        let spot = self::agent(MarketType::Spot, Timeframe::H1);
        let on_spot = assemble(&spot, &data, &held, fees, close(), close());
        assert_eq!(on_spot["capital"]["committed"], "1960");
        assert_eq!(on_spot["capital"]["available"], "0");
        assert_eq!(on_spot["position"].get("funding_paid"), None);
    }
}
