//! Orders and the account on USDⓈ-margined perpetual Futures.
//!
//! - An entry and a close are a `MARKET` or a `LIMIT` order. A close can
//!   only reduce the position (EXC-004).
//! - A stop-loss and a take-profit are conditional orders, which Binance
//!   takes at its Algo Order endpoints and at no other. Each rests by
//!   itself, can only reduce the position, and becomes a market order once
//!   the last traded price reaches its trigger. That order has an
//!   identifier of its own, which the conditional order then names.
//! - Binance at times answers that it knows no such order of a conditional
//!   order that rests, and goes on doing so for minutes. Taken at its
//!   word, the order would be recorded as gone and placed again, and the
//!   first would rest on with nobody watching it. So a conditional order
//!   that Binance does not find is looked for among those that rest on the
//!   pair, which it lists as they are.
//! - Before an entry the margin of the pair is set to isolated and its
//!   leverage to the agent's (EXC-006). The position mode of the account is
//!   read and never changed.

use chrono::{DateTime, Utc};
use reqwest::Method;
use sea_orm::prelude::Decimal;
use serde::Deserialize;

use super::{Binance, Failed, MOST_ROWS, NO_SUCH_ORDER, instant, is_duplicate, number, written};
use crate::{
    db::entity::order::{Kind, Side, State},
    exchange::{
        ApiKeys, ExchangeError, Fill, Holding, Leg, MarketType, NewOrder, OrderRef, OrderState,
        Protected, Protection,
        binance::{limits::Class, state},
    },
};

const FUTURES: MarketType = MarketType::Futures;

/// An order as Futures describes it, as far as the service asks.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FuturesOrder {
    order_id: i64,
    status: String,
    executed_qty: String,
    /// Zero while nothing is filled.
    #[serde(default)]
    avg_price: Option<String>,
    #[serde(default)]
    cum_quote: Option<String>,
}

impl FuturesOrder {
    fn state(&self) -> Result<OrderState, ExchangeError> {
        let filled = number(&self.executed_qty)?;
        let positive = |text: &Option<String>| -> Result<Option<Decimal>, ExchangeError> {
            let Some(text) = text else { return Ok(None) };
            let value = number(text)?;
            Ok((value > Decimal::ZERO).then_some(value))
        };
        let average = match positive(&self.avg_price)? {
            Some(average) => Some(average),
            None => positive(&self.cum_quote)?.map(|paid| paid / filled.max(Decimal::ONE)),
        };
        Ok(OrderState {
            exchange_order_id: self.order_id.to_string(),
            state: state(&self.status)?,
            filled_quantity: filled,
            average_price: average.filter(|_| filled > Decimal::ZERO),
        })
    }
}

/// A conditional order as Futures describes it, as far as the service asks.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlgoOrder {
    algo_id: serde_json::Value,
    algo_status: String,
    /// The order that fills it: empty until it triggers.
    #[serde(default)]
    actual_order_id: serde_json::Value,
}

/// An identifier that Binance writes as a number in one answer and as text
/// in another. None for an empty one.
fn identifier(value: &serde_json::Value) -> Option<String> {
    let text = match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(number) => number.to_string(),
        _ => String::new(),
    };
    (!text.is_empty() && text != "0").then_some(text)
}

impl AlgoOrder {
    fn id(&self) -> Result<String, ExchangeError> {
        identifier(&self.algo_id).ok_or_else(|| {
            ExchangeError::InvalidResponse("a conditional order has no identifier".to_owned())
        })
    }

    /// The state of a conditional order that has not become an order.
    fn state(&self) -> Result<OrderState, ExchangeError> {
        let state = match self.algo_status.as_str() {
            // Triggered, and the order that fills it is on its way.
            "NEW" | "TRIGGERING" | "TRIGGERED" => State::New,
            "CANCELED" => State::Canceled,
            "REJECTED" => State::Rejected,
            "EXPIRED" | "FINISHED" => State::Expired,
            _ => {
                return Err(ExchangeError::InvalidResponse(
                    "a conditional order is in a state that is not documented".to_owned(),
                ));
            }
        };
        Ok(OrderState {
            exchange_order_id: self.id()?,
            state,
            filled_quantity: Decimal::ZERO,
            average_price: None,
        })
    }
}

/// One of the conditional orders that rest on a pair, as far as the service
/// asks.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestingAlgo {
    #[serde(default)]
    algo_id: serde_json::Value,
    /// The identifier that it was placed under.
    #[serde(default)]
    client_algo_id: String,
}

/// One of the orders that rest on a pair and are not conditional.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestingOrder {
    #[serde(default)]
    client_order_id: String,
}

/// What Futures answers to the cancellation of a conditional order.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlgoCancelled {
    algo_id: serde_json::Value,
}

/// One row of `/fapi/v1/userTrades`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trade {
    id: i64,
    price: String,
    qty: String,
    commission: String,
    commission_asset: String,
    time: i64,
}

/// One row of `/fapi/v3/positionRisk`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    position_amt: String,
    #[serde(default)]
    liquidation_price: Option<String>,
    #[serde(default)]
    isolated_margin: Option<String>,
}

/// One row of `/fapi/v1/income`.
#[derive(Deserialize)]
struct Income {
    income: String,
    time: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PositionMode {
    /// True in hedge mode, where a pair has a long and a short position.
    dual_side_position: bool,
}

#[derive(Deserialize)]
struct Leverage {
    leverage: u32,
}

fn side(side: Side) -> &'static str {
    match side {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    }
}

impl Binance {
    pub(super) async fn futures_one_way_mode(&self, keys: &ApiKeys) -> Result<bool, ExchangeError> {
        let mode = self
            .signed::<PositionMode>(
                keys,
                FUTURES,
                Class::Read,
                30,
                Method::GET,
                "/fapi/v1/positionSide/dual",
                &[],
            )
            .await
            .map_err(Failed::into_error)?;
        Ok(!mode.dual_side_position)
    }

    pub(super) async fn futures_prepare(
        &self,
        keys: &ApiKeys,
        pair: &str,
        leverage: u32,
    ) -> Result<(), ExchangeError> {
        let parameters = [
            ("symbol", pair.to_owned()),
            ("marginType", "ISOLATED".to_owned()),
        ];
        let set = self
            .signed::<serde_json::Value>(
                keys,
                FUTURES,
                Class::Order,
                1,
                Method::POST,
                "/fapi/v1/marginType",
                &parameters,
            )
            .await;
        match set {
            Ok(_) => {}
            // -4046: no need to change the margin type. It is isolated.
            Err(failed) if failed.is(&[-4046]) => {}
            Err(failed) => return Err(failed.into_refusal()),
        }

        let parameters = [
            ("symbol", pair.to_owned()),
            ("leverage", leverage.to_string()),
        ];
        let set = self
            .signed::<Leverage>(
                keys,
                FUTURES,
                Class::Order,
                1,
                Method::POST,
                "/fapi/v1/leverage",
                &parameters,
            )
            .await
            .map_err(Failed::into_refusal)?;
        if set.leverage != leverage {
            return Err(ExchangeError::Refused(
                "the exchange set another leverage than the agent's".to_owned(),
            ));
        }
        Ok(())
    }

    pub(super) async fn futures_place(
        &self,
        keys: &ApiKeys,
        order: &NewOrder,
    ) -> Result<OrderState, ExchangeError> {
        let mut parameters = vec![
            ("symbol", order.pair.clone()),
            ("side", side(order.side).to_owned()),
            ("quantity", written(order.quantity)),
            ("newClientOrderId", order.client_order_id.clone()),
            // The answer tells what the order came to.
            ("newOrderRespType", "RESULT".to_owned()),
        ];
        match (order.kind, order.price) {
            (Kind::Market, _) => parameters.push(("type", "MARKET".to_owned())),
            (Kind::Limit, Some(price)) => parameters.extend([
                ("type", "LIMIT".to_owned()),
                // It rests until it is filled or cancelled.
                ("timeInForce", "GTC".to_owned()),
                ("price", written(price)),
            ]),
            _ => {
                return Err(ExchangeError::Refused(
                    "the order is neither a market nor a limit order".to_owned(),
                ));
            }
        }
        if order.reduce_only {
            parameters.push(("reduceOnly", "true".to_owned()));
        }
        let sent = self
            .signed::<FuturesOrder>(
                keys,
                FUTURES,
                Class::Order,
                1,
                Method::POST,
                "/fapi/v1/order",
                &parameters,
            )
            .await;
        match sent {
            Ok(placed) => placed.state(),
            // Binance has it already: that is the order (EXC-005).
            Err(failed) if is_duplicate(&failed) => {
                let held = self
                    .futures_plain(
                        keys,
                        &order.pair,
                        "origClientOrderId",
                        &order.client_order_id,
                    )
                    .await?;
                held.ok_or_else(|| failed.into_refusal())
            }
            Err(failed) => Err(failed.into_refusal()),
        }
    }

    pub(super) async fn futures_protect(
        &self,
        keys: &ApiKeys,
        protection: &Protection,
    ) -> Protected {
        // The stop-loss first: it is the one a position must not be without.
        let stop_loss = match &protection.stop_loss {
            Some(leg) => Some(
                self.futures_conditional(keys, protection, leg, "STOP_MARKET")
                    .await,
            ),
            None => None,
        };
        let take_profit = match &protection.take_profit {
            Some(leg) => {
                let placed = self.futures_conditional(keys, protection, leg, "TAKE_PROFIT_MARKET");
                Some(placed.await)
            }
            None => None,
        };
        Protected {
            stop_loss,
            take_profit,
        }
    }

    /// One conditional order that can only reduce the position.
    async fn futures_conditional(
        &self,
        keys: &ApiKeys,
        protection: &Protection,
        leg: &Leg,
        order_type: &str,
    ) -> Result<OrderState, ExchangeError> {
        let parameters = [
            ("algoType", "CONDITIONAL".to_owned()),
            ("symbol", protection.pair.clone()),
            ("side", side(protection.side).to_owned()),
            ("type", order_type.to_owned()),
            ("quantity", written(protection.quantity)),
            ("triggerPrice", written(leg.trigger)),
            // The price that the candles of the pair show.
            ("workingType", "CONTRACT_PRICE".to_owned()),
            ("reduceOnly", "true".to_owned()),
            ("clientAlgoId", leg.client_order_id.clone()),
        ];
        let sent = self
            .signed::<AlgoOrder>(
                keys,
                FUTURES,
                Class::Order,
                1,
                Method::POST,
                "/fapi/v1/algoOrder",
                &parameters,
            )
            .await;
        match sent {
            Ok(placed) => placed.state(),
            Err(failed) if is_duplicate(&failed) => {
                let held = self.futures_algo(keys, &protection.pair, &leg.client_order_id);
                let held = held.await?;
                match held {
                    Some(held) => self.futures_algo_state(keys, &protection.pair, &held).await,
                    None => Err(failed.into_refusal()),
                }
            }
            Err(failed) => Err(failed.into_refusal()),
        }
    }

    /// The conditional order that the service placed on `pair` as
    /// `client_order_id`.
    ///
    /// One that Binance says it does not know may rest all the same, so it
    /// is looked for among the conditional orders that rest on the pair.
    /// None only if it is not there either: it never arrived, or it has
    /// ended.
    async fn futures_algo(
        &self,
        keys: &ApiKeys,
        pair: &str,
        client_order_id: &str,
    ) -> Result<Option<AlgoOrder>, ExchangeError> {
        let parameters = [("clientAlgoId", client_order_id.to_owned())];
        let read = self
            .signed::<AlgoOrder>(
                keys,
                FUTURES,
                Class::Read,
                1,
                Method::GET,
                "/fapi/v1/algoOrder",
                &parameters,
            )
            .await;
        match read {
            Ok(held) => Ok(Some(held)),
            Err(failed) if failed.is(&NO_SUCH_ORDER) => {
                let resting = self.futures_algos_resting(keys, pair).await?;
                let mut resting = resting.into_iter();
                let found = resting.find(|held| held.client_algo_id == client_order_id);
                // It rests, and has not triggered.
                Ok(found.map(|held| AlgoOrder {
                    algo_id: held.algo_id,
                    algo_status: "NEW".to_owned(),
                    actual_order_id: serde_json::Value::Null,
                }))
            }
            Err(failed) => Err(failed.into_error()),
        }
    }

    /// The conditional orders that rest on `pair`.
    async fn futures_algos_resting(
        &self,
        keys: &ApiKeys,
        pair: &str,
    ) -> Result<Vec<RestingAlgo>, ExchangeError> {
        let parameters = [("symbol", pair.to_owned())];
        self.signed::<Vec<RestingAlgo>>(
            keys,
            FUTURES,
            Class::Read,
            1,
            Method::GET,
            "/fapi/v1/openAlgoOrders",
            &parameters,
        )
        .await
        .map_err(Failed::into_error)
    }

    /// The client identifiers of the orders that rest on `pair`: the
    /// conditional orders, and those that are not.
    pub(super) async fn futures_resting(
        &self,
        keys: &ApiKeys,
        pair: &str,
    ) -> Result<Vec<String>, ExchangeError> {
        let conditional = self.futures_algos_resting(keys, pair).await?;
        let parameters = [("symbol", pair.to_owned())];
        let plain = self
            .signed::<Vec<RestingOrder>>(
                keys,
                FUTURES,
                Class::Read,
                1,
                Method::GET,
                "/fapi/v1/openOrders",
                &parameters,
            )
            .await
            .map_err(Failed::into_error)?;
        let conditional = conditional.into_iter().map(|held| held.client_algo_id);
        let plain = plain.into_iter().map(|held| held.client_order_id);
        let named = conditional.chain(plain).filter(|id| !id.is_empty());
        Ok(named.collect())
    }

    /// The state of a conditional order: that of the order it became, once
    /// it has triggered.
    async fn futures_algo_state(
        &self,
        keys: &ApiKeys,
        pair: &str,
        held: &AlgoOrder,
    ) -> Result<OrderState, ExchangeError> {
        let Some(actual) = identifier(&held.actual_order_id) else {
            return held.state();
        };
        let became = self.futures_plain(keys, pair, "orderId", &actual).await?;
        became.ok_or_else(|| {
            ExchangeError::InvalidResponse(
                "a conditional order names an order that the exchange does not know".to_owned(),
            )
        })
    }

    /// An order that is not conditional, by one of its identifiers.
    async fn futures_plain(
        &self,
        keys: &ApiKeys,
        pair: &str,
        name: &'static str,
        id: &str,
    ) -> Result<Option<OrderState>, ExchangeError> {
        let parameters = [("symbol", pair.to_owned()), (name, id.to_owned())];
        let read = self
            .signed::<FuturesOrder>(
                keys,
                FUTURES,
                Class::Read,
                1,
                Method::GET,
                "/fapi/v1/order",
                &parameters,
            )
            .await;
        match read {
            Ok(held) => held.state().map(Some),
            Err(failed) if failed.is(&NO_SUCH_ORDER) => Ok(None),
            Err(failed) => Err(failed.into_error()),
        }
    }

    pub(super) async fn futures_order(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError> {
        if !order.kind.protects() {
            let id = &order.client_order_id;
            return self
                .futures_plain(keys, &order.pair, "origClientOrderId", id)
                .await;
        }
        let held = self.futures_algo(keys, &order.pair, &order.client_order_id);
        match held.await? {
            Some(held) => {
                let state = self.futures_algo_state(keys, &order.pair, &held).await;
                state.map(Some)
            }
            None => Ok(None),
        }
    }

    pub(super) async fn futures_cancel(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError> {
        if order.kind.protects() {
            let parameters = [("clientAlgoId", order.client_order_id.clone())];
            let sent = self
                .signed::<AlgoCancelled>(
                    keys,
                    FUTURES,
                    Class::Order,
                    1,
                    Method::DELETE,
                    "/fapi/v1/algoOrder",
                    &parameters,
                )
                .await;
            return match sent {
                Ok(cancelled) => Ok(Some(OrderState {
                    exchange_order_id: identifier(&cancelled.algo_id).unwrap_or_default(),
                    state: State::Canceled,
                    filled_quantity: Decimal::ZERO,
                    average_price: None,
                })),
                // It has triggered or ended, or Binance does not know it:
                // it tells which.
                Err(Failed::Answered { .. }) => self.futures_order(keys, order).await,
                Err(failed) => Err(failed.into_error()),
            };
        }
        let parameters = [
            ("symbol", order.pair.clone()),
            ("origClientOrderId", order.client_order_id.clone()),
        ];
        let sent = self
            .signed::<FuturesOrder>(
                keys,
                FUTURES,
                Class::Order,
                1,
                Method::DELETE,
                "/fapi/v1/order",
                &parameters,
            )
            .await;
        match sent {
            Ok(cancelled) => cancelled.state().map(Some),
            Err(failed) if failed.is(&NO_SUCH_ORDER) => self.futures_order(keys, order).await,
            Err(failed) => Err(failed.into_refusal()),
        }
    }

    pub(super) async fn futures_fills(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Vec<Fill>, ExchangeError> {
        // The fills of a conditional order are those of the order it became.
        let id = if order.kind.protects() {
            let held = self.futures_algo(keys, &order.pair, &order.client_order_id);
            held.await?
                .and_then(|held| identifier(&held.actual_order_id))
        } else {
            match &order.exchange_order_id {
                Some(id) => Some(id.clone()),
                None => self
                    .futures_order(keys, order)
                    .await?
                    .map(|held| held.exchange_order_id),
            }
        };
        let Some(id) = id else {
            return Ok(Vec::new());
        };
        let parameters = [
            ("symbol", order.pair.clone()),
            ("orderId", id),
            ("limit", MOST_ROWS.to_string()),
        ];
        let rows = self
            .signed::<Vec<Trade>>(
                keys,
                FUTURES,
                Class::Read,
                5,
                Method::GET,
                "/fapi/v1/userTrades",
                &parameters,
            )
            .await
            .map_err(Failed::into_error)?;
        let mut fills = Vec::with_capacity(rows.len());
        for row in rows {
            fills.push(Fill {
                exchange_trade_id: row.id.to_string(),
                price: number(&row.price)?,
                quantity: number(&row.qty)?,
                fee: number(&row.commission)?,
                fee_asset: row.commission_asset,
                at: instant(row.time)?,
            });
        }
        fills.sort_by_key(|fill| fill.at);
        Ok(fills)
    }

    /// The position of the account on `pair`, with its margin and the price
    /// at which Binance would liquidate it.
    pub(super) async fn futures_holding(
        &self,
        keys: &ApiKeys,
        pair: &str,
    ) -> Result<Holding, ExchangeError> {
        let parameters = [("symbol", pair.to_owned())];
        let positions = self
            .signed::<Vec<Position>>(
                keys,
                FUTURES,
                Class::Read,
                5,
                Method::GET,
                "/fapi/v3/positionRisk",
                &parameters,
            )
            .await
            .map_err(Failed::into_error)?;
        // No row: no position. In one-way mode there is one row at most.
        let mut holding = Holding {
            quantity: Decimal::ZERO,
            margin: None,
            liquidation_price: None,
        };
        let positive = |text: &Option<String>| -> Result<Option<Decimal>, ExchangeError> {
            let Some(text) = text else { return Ok(None) };
            let value = number(text)?;
            Ok((value > Decimal::ZERO).then_some(value))
        };
        for position in &positions {
            holding.quantity += number(&position.position_amt)?;
            holding.margin = positive(&position.isolated_margin)?.or(holding.margin);
            holding.liquidation_price =
                positive(&position.liquidation_price)?.or(holding.liquidation_price);
        }
        Ok(holding)
    }

    /// What the account paid in funding for `pair`, less what it received.
    pub(super) async fn futures_funding_paid(
        &self,
        keys: &ApiKeys,
        pair: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<Decimal, ExchangeError> {
        let mut paid = Decimal::ZERO;
        let mut start = from.timestamp_millis();
        // Both ends count at Binance, and `until` does not here.
        let end = until.timestamp_millis() - 1;
        while start <= end {
            let parameters = [
                ("symbol", pair.to_owned()),
                ("incomeType", "FUNDING_FEE".to_owned()),
                ("startTime", start.to_string()),
                ("endTime", end.to_string()),
                ("limit", MOST_ROWS.to_string()),
            ];
            let rows = self
                .signed::<Vec<Income>>(
                    keys,
                    FUTURES,
                    Class::Read,
                    30,
                    Method::GET,
                    "/fapi/v1/income",
                    &parameters,
                )
                .await
                .map_err(Failed::into_error)?;
            // Binance writes what the account received above zero.
            for row in &rows {
                paid -= number(&row.income)?;
            }
            match rows.iter().map(|row| row.time).max() {
                Some(last) if rows.len() >= MOST_ROWS => start = last + 1,
                _ => break,
            }
        }
        Ok(paid)
    }
}
