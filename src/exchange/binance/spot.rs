//! Orders and the account on Spot.
//!
//! - An entry and a close are a `MARKET` or a `LIMIT` order (EXC-004).
//! - The stop-loss and the take-profit of a position are one order list of
//!   which one order cancels the other: what a position sells can be
//!   promised once. The take-profit rests in the book at its price, the
//!   stop-loss sells at the market once its price is reached.
//! - Spot has no order that can only reduce a position. What an exit sells
//!   is what the position holds.

use reqwest::Method;
use sea_orm::prelude::Decimal;
use serde::Deserialize;

use super::{Binance, Failed, MOST_ROWS, NO_SUCH_ORDER, instant, is_duplicate, number, written};
use crate::{
    db::entity::order::{Kind, Side},
    exchange::{
        ApiKeys, ExchangeError, Fill, Holding, Leg, MarketType, NewOrder, OrderRef, OrderState,
        Protected, Protection,
        binance::{limits::Class, state},
    },
};

const SPOT: MarketType = MarketType::Spot;

/// An order as Spot describes it, as far as the service asks.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpotOrder {
    order_id: i64,
    /// The identifier that the order has now. A cancellation gives it
    /// another.
    #[serde(default)]
    client_order_id: String,
    /// The identifier that the order was placed with, where the answer is
    /// to a cancellation.
    #[serde(default)]
    orig_client_order_id: String,
    status: String,
    executed_qty: String,
    cummulative_quote_qty: String,
}

impl SpotOrder {
    fn state(&self) -> Result<OrderState, ExchangeError> {
        let filled = number(&self.executed_qty)?;
        // Below zero where Binance no longer has it.
        let paid = number(&self.cummulative_quote_qty)?;
        let known = filled > Decimal::ZERO && paid > Decimal::ZERO;
        Ok(OrderState {
            exchange_order_id: self.order_id.to_string(),
            state: state(&self.status)?,
            filled_quantity: filled,
            average_price: known.then(|| paid / filled),
        })
    }

    /// Whether this is the order that the service placed as `order`.
    fn is(&self, client_order_id: &str) -> bool {
        self.orig_client_order_id == client_order_id
            || (self.orig_client_order_id.is_empty() && self.client_order_id == client_order_id)
    }
}

/// What Spot answers to an order list: one report for each of its orders.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrderList {
    order_reports: Vec<SpotOrder>,
}

/// One of the orders that rest on a pair.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestingOrder {
    #[serde(default)]
    client_order_id: String,
}

/// One row of `/api/v3/myTrades`.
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

#[derive(Deserialize)]
struct Account {
    balances: Vec<Balance>,
}

#[derive(Deserialize)]
struct Balance {
    asset: String,
    free: String,
    locked: String,
}

fn side(side: Side) -> &'static str {
    match side {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    }
}

/// How an order is named in a request: by the exchange's identifier where
/// the service has it, as a cancellation changes the other.
fn named(order: &OrderRef) -> (&'static str, String) {
    match &order.exchange_order_id {
        Some(id) => ("orderId", id.clone()),
        None => ("origClientOrderId", order.client_order_id.clone()),
    }
}

impl Binance {
    pub(super) async fn spot_place(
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
        let sent = self
            .signed::<SpotOrder>(
                keys,
                SPOT,
                Class::Order,
                1,
                Method::POST,
                "/api/v3/order",
                &parameters,
            )
            .await;
        match sent {
            Ok(placed) => placed.state(),
            Err(failed) => {
                self.spot_known(keys, &order.pair, &order.client_order_id, failed)
                    .await
            }
        }
    }

    /// What became of an order that Binance declined. One that it declined
    /// because it has it already is the order (EXC-005).
    async fn spot_known(
        &self,
        keys: &ApiKeys,
        pair: &str,
        client_order_id: &str,
        failed: Failed,
    ) -> Result<OrderState, ExchangeError> {
        if !is_duplicate(&failed) {
            return Err(failed.into_refusal());
        }
        let order = OrderRef {
            market: SPOT,
            pair: pair.to_owned(),
            kind: Kind::Limit,
            client_order_id: client_order_id.to_owned(),
            exchange_order_id: None,
        };
        let held = self.spot_order(keys, &order).await?;
        held.ok_or_else(|| failed.into_refusal())
    }

    pub(super) async fn spot_protect(&self, keys: &ApiKeys, protection: &Protection) -> Protected {
        match (&protection.stop_loss, &protection.take_profit) {
            (Some(stop_loss), Some(take_profit)) => {
                let placed = self.spot_pair(keys, protection, stop_loss, take_profit);
                match placed.await {
                    Ok((stop_loss, take_profit)) => Protected {
                        stop_loss: Some(Ok(stop_loss)),
                        take_profit: Some(Ok(take_profit)),
                    },
                    Err(error) => Protected {
                        stop_loss: Some(Err(error.clone())),
                        take_profit: Some(Err(error)),
                    },
                }
            }
            (stop_loss, take_profit) => {
                let stop_loss = match stop_loss {
                    Some(leg) => Some(self.spot_one(keys, protection, leg, Kind::StopLoss).await),
                    None => None,
                };
                let take_profit = match take_profit {
                    Some(leg) => Some(self.spot_one(keys, protection, leg, Kind::TakeProfit).await),
                    None => None,
                };
                Protected {
                    stop_loss,
                    take_profit,
                }
            }
        }
    }

    /// The stop-loss and the take-profit of a position, of which one cancels
    /// the other.
    async fn spot_pair(
        &self,
        keys: &ApiKeys,
        protection: &Protection,
        stop_loss: &Leg,
        take_profit: &Leg,
    ) -> Result<(OrderState, OrderState), ExchangeError> {
        // The order above the price and the one below it. A position that
        // sells takes its profit above and stops its loss below.
        let (stop, limit) = match protection.side {
            Side::Sell => ("below", "above"),
            Side::Buy => ("above", "below"),
        };
        let parameter = |part: &str, name: &'static str| -> &'static str {
            match (part, name) {
                ("above", "Type") => "aboveType",
                ("above", "Price") => "abovePrice",
                ("above", "StopPrice") => "aboveStopPrice",
                ("above", _) => "aboveClientOrderId",
                (_, "Type") => "belowType",
                (_, "Price") => "belowPrice",
                (_, "StopPrice") => "belowStopPrice",
                _ => "belowClientOrderId",
            }
        };
        let parameters = [
            ("symbol", protection.pair.clone()),
            ("side", side(protection.side).to_owned()),
            ("quantity", written(protection.quantity)),
            (parameter(limit, "Type"), "LIMIT_MAKER".to_owned()),
            (parameter(limit, "Price"), written(take_profit.trigger)),
            (
                parameter(limit, "ClientOrderId"),
                take_profit.client_order_id.clone(),
            ),
            (parameter(stop, "Type"), "STOP_LOSS".to_owned()),
            (parameter(stop, "StopPrice"), written(stop_loss.trigger)),
            (
                parameter(stop, "ClientOrderId"),
                stop_loss.client_order_id.clone(),
            ),
            ("newOrderRespType", "RESULT".to_owned()),
        ];
        let sent = self
            .signed::<OrderList>(
                keys,
                SPOT,
                Class::Order,
                1,
                Method::POST,
                "/api/v3/orderList/oco",
                &parameters,
            )
            .await;
        match sent {
            Ok(list) => {
                let of = |leg: &Leg| {
                    let mut reports = list.order_reports.iter();
                    let report = reports.find(|report| report.is(&leg.client_order_id));
                    report.map(SpotOrder::state).unwrap_or_else(|| {
                        Err(ExchangeError::InvalidResponse(
                            "an order list came back without one of its orders".to_owned(),
                        ))
                    })
                };
                Ok((of(stop_loss)?, of(take_profit)?))
            }
            Err(failed) if is_duplicate(&failed) => {
                let mut held = Vec::new();
                for leg in [stop_loss, take_profit] {
                    let order = OrderRef {
                        market: SPOT,
                        pair: protection.pair.clone(),
                        kind: Kind::StopLoss,
                        client_order_id: leg.client_order_id.clone(),
                        exchange_order_id: None,
                    };
                    let state = self.spot_order(keys, &order).await?;
                    held.push(state.ok_or_else(|| {
                        ExchangeError::Refused(
                            "the exchange has an order with this identifier".to_owned(),
                        )
                    })?);
                }
                let take_profit = held.pop().expect("two were asked");
                Ok((held.pop().expect("two were asked"), take_profit))
            }
            Err(failed) => Err(failed.into_refusal()),
        }
    }

    /// One protective order by itself.
    async fn spot_one(
        &self,
        keys: &ApiKeys,
        protection: &Protection,
        leg: &Leg,
        kind: Kind,
    ) -> Result<OrderState, ExchangeError> {
        let mut parameters = vec![
            ("symbol", protection.pair.clone()),
            ("side", side(protection.side).to_owned()),
            ("quantity", written(protection.quantity)),
            ("newClientOrderId", leg.client_order_id.clone()),
            ("newOrderRespType", "RESULT".to_owned()),
        ];
        if kind == Kind::StopLoss {
            parameters.extend([
                ("type", "STOP_LOSS".to_owned()),
                ("stopPrice", written(leg.trigger)),
            ]);
        } else {
            parameters.extend([
                ("type", "LIMIT_MAKER".to_owned()),
                ("price", written(leg.trigger)),
            ]);
        }
        let sent = self
            .signed::<SpotOrder>(
                keys,
                SPOT,
                Class::Order,
                1,
                Method::POST,
                "/api/v3/order",
                &parameters,
            )
            .await;
        match sent {
            Ok(placed) => placed.state(),
            Err(failed) => {
                self.spot_known(keys, &protection.pair, &leg.client_order_id, failed)
                    .await
            }
        }
    }

    pub(super) async fn spot_order(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError> {
        let parameters = [("symbol", order.pair.clone()), named(order)];
        let read = self
            .signed::<SpotOrder>(
                keys,
                SPOT,
                Class::Read,
                4,
                Method::GET,
                "/api/v3/order",
                &parameters,
            )
            .await;
        match read {
            Ok(held) => held.state().map(Some),
            Err(failed) if failed.is(&NO_SUCH_ORDER) => Ok(None),
            Err(failed) => Err(failed.into_error()),
        }
    }

    /// The client identifiers of the orders that rest on `pair`.
    pub(super) async fn spot_resting(
        &self,
        keys: &ApiKeys,
        pair: &str,
    ) -> Result<Vec<String>, ExchangeError> {
        let parameters = [("symbol", pair.to_owned())];
        let resting = self
            .signed::<Vec<RestingOrder>>(
                keys,
                SPOT,
                Class::Read,
                6,
                Method::GET,
                "/api/v3/openOrders",
                &parameters,
            )
            .await
            .map_err(Failed::into_error)?;
        let named = resting.into_iter().map(|held| held.client_order_id);
        Ok(named.filter(|id| !id.is_empty()).collect())
    }

    pub(super) async fn spot_cancel(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError> {
        let parameters = [("symbol", order.pair.clone()), named(order)];
        let sent = self
            .signed::<serde_json::Value>(
                keys,
                SPOT,
                Class::Order,
                1,
                Method::DELETE,
                "/api/v3/order",
                &parameters,
            )
            .await;
        let answer = match sent {
            Ok(answer) => answer,
            // It has ended already, or Binance does not know it: it tells
            // which.
            Err(failed) if failed.is(&NO_SUCH_ORDER) => return self.spot_order(keys, order).await,
            Err(failed) => return Err(failed.into_refusal()),
        };
        // An order of a list takes the list with it, and the answer is the
        // list.
        let not_documented =
            || ExchangeError::InvalidResponse("a cancellation is not as documented".to_owned());
        let cancelled: SpotOrder = match answer.get("orderReports") {
            Some(reports) => {
                let reports: Vec<SpotOrder> =
                    serde_json::from_value(reports.clone()).map_err(|_| not_documented())?;
                let ours = reports.into_iter().find(|report| {
                    report.is(&order.client_order_id)
                        || order.exchange_order_id == Some(report.order_id.to_string())
                });
                ours.ok_or_else(not_documented)?
            }
            None => serde_json::from_value(answer).map_err(|_| not_documented())?,
        };
        cancelled.state().map(Some)
    }

    pub(super) async fn spot_fills(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Vec<Fill>, ExchangeError> {
        let id = match &order.exchange_order_id {
            Some(id) => id.clone(),
            None => match self.spot_order(keys, order).await? {
                Some(held) => held.exchange_order_id,
                None => return Ok(Vec::new()),
            },
        };
        let parameters = [
            ("symbol", order.pair.clone()),
            ("orderId", id),
            ("limit", MOST_ROWS.to_string()),
        ];
        let rows = self
            .signed::<Vec<Trade>>(
                keys,
                SPOT,
                Class::Read,
                5,
                Method::GET,
                "/api/v3/myTrades",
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

    /// What the account has of `asset`, free or locked in orders.
    pub(super) async fn spot_holding(
        &self,
        keys: &ApiKeys,
        asset: &str,
    ) -> Result<Holding, ExchangeError> {
        let parameters = [("omitZeroBalances", "true".to_owned())];
        let account = self
            .signed::<Account>(
                keys,
                SPOT,
                Class::Read,
                20,
                Method::GET,
                "/api/v3/account",
                &parameters,
            )
            .await
            .map_err(Failed::into_error)?;
        let mut quantity = Decimal::ZERO;
        for balance in account.balances.iter().filter(|held| held.asset == asset) {
            quantity += number(&balance.free)? + number(&balance.locked)?;
        }
        Ok(Holding {
            quantity,
            margin: None,
            liquidation_price: None,
        })
    }
}
