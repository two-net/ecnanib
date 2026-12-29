//! The records of orders, fills and trades, and how one follows from the
//! other. Nothing here asks the exchange: Paper and Live share it.
//!
//! - **An order is recorded before it is sent** ([`draft`]), as pending
//!   (REL-003). What the venue then says of it is written by [`record`]:
//!   its state, and each of its executions once, with its fee (EXC-010).
//! - **A trade follows from its orders** ([`settle`]). The entry of an agent
//!   that is done with something filled opens its position. The exits of a
//!   position are the orders on the other side that carry its trade: when
//!   they have sold what it holds, it is closed, with its result, its fees
//!   and what closed it.
//! - **What is filled is what the executions say.** An order that the
//!   exchange reports as filled further than its executions tell stays open
//!   in the records until they do, so that no fee is missed.
//! - **A level is moved with its change** ([`levels`]). The stop-loss and
//!   the take-profit in force are on the trade. A move of one is written
//!   there and as a protective order change in one transaction, with the
//!   old and the new price, the time and the models that proposed and
//!   approved it (SLX-001, SLX-002, TPX-001).

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder, Set, TransactionTrait, prelude::Decimal,
};

use super::forming;
use crate::{
    amounts::{grouped, places_of, signed_to, to_places},
    db::entity::{
        agent, ai_call, notification, order,
        order::{Kind, Side, State},
        order_fill,
        protective_order_change::{self, Cause, Level},
        trade::{self, Direction, ExitReason},
    },
    exchange::{Listing, MarketType},
    notifications,
    provider::Role,
};

/// One execution of an order, as the records hold it (EXC-010).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    /// The exchange's identifier. None for a simulated execution.
    pub exchange_trade_id: Option<String>,
    pub price: Decimal,
    pub quantity: Decimal,
    pub fee: Decimal,
    pub fee_asset: String,
    /// What the fee is worth in the pair's quote asset. None where a fee in
    /// a third asset could not be valued.
    pub fee_in_quote: Option<Decimal>,
    pub at: DateTime<Utc>,
}

/// What the venue says of an order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub exchange_order_id: Option<String>,
    pub state: State,
    /// How much of the order the venue says is filled.
    pub filled_quantity: Decimal,
    /// Its executions: all of them, or those that are new. One that is
    /// stored already is not stored again.
    pub executions: Vec<Execution>,
}

/// What [`record`] wrote.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub order: order::Model,
    /// Whether the executions account for all that the venue says is
    /// filled. If not, the order stays open and is asked after again.
    pub complete: bool,
    /// Whether the order is other than it was.
    pub changed: bool,
}

/// An order that is about to be sent.
#[derive(Debug, Clone)]
pub struct Draft {
    pub decision_id: Option<i64>,
    pub trade_id: Option<i64>,
    pub side: Side,
    pub kind: Kind,
    pub quantity: Decimal,
    /// The limit price.
    pub price: Option<Decimal>,
    /// The trigger of a protective order.
    pub stop_price: Option<Decimal>,
    pub reduce_only: bool,
    /// Of an entry: the levels of the position that it opens.
    pub stop_loss: Option<Decimal>,
    pub take_profit: Option<Decimal>,
}

/// What [`settle`] found to have happened.
#[derive(Debug, Clone)]
pub enum Event {
    Opened(trade::Model),
    Closed(trade::Model),
}

/// Records `draft` as an order of `agent` that is pending, with a client
/// identifier of its own (EXC-005). It is stored before it is sent, so that
/// no order exists that the records do not know (REL-003).
pub async fn draft(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    draft: Draft,
    now: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    order::ActiveModel {
        user_id: Set(agent.user_id),
        agent_id: Set(agent.id),
        decision_id: Set(draft.decision_id),
        trade_id: Set(draft.trade_id),
        mode: Set(agent.mode),
        market_type: Set(agent.market_type),
        pair: Set(agent.pair.clone()),
        client_order_id: Set(forming::client_order_id()),
        exchange_order_id: Set(None),
        side: Set(draft.side),
        kind: Set(draft.kind),
        reduce_only: Set(draft.reduce_only),
        quantity: Set(draft.quantity),
        price: Set(draft.price),
        stop_price: Set(draft.stop_price),
        state: Set(State::Pending),
        filled_quantity: Set(Decimal::ZERO),
        average_price: Set(None),
        external: Set(false),
        cancel_requested_at: Set(None),
        followed_until: Set(None),
        stop_loss: Set(draft.stop_loss),
        take_profit: Set(draft.take_profit),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// Writes what the venue says of `order`: its state, and each execution that
/// is not stored yet (EXC-007, EXC-010).
pub async fn record(
    db: &DatabaseConnection,
    order: &order::Model,
    report: &Report,
    now: DateTime<Utc>,
) -> Result<Recorded, DbErr> {
    let transaction = db.begin().await?;
    let stored = fills_of(&transaction, &[order.id]).await?;
    let mut known: HashSet<String> = stored
        .iter()
        .filter_map(|fill| fill.exchange_trade_id.clone())
        .collect();
    let mut filled: Decimal = stored.iter().map(|fill| fill.quantity).sum();
    let mut value: Decimal = stored.iter().map(|fill| fill.quantity * fill.price).sum();
    let mut added = false;
    for execution in &report.executions {
        if let Some(id) = &execution.exchange_trade_id
            && !known.insert(id.clone())
        {
            continue;
        }
        order_fill::ActiveModel {
            user_id: Set(order.user_id),
            order_id: Set(order.id),
            exchange_trade_id: Set(execution.exchange_trade_id.clone()),
            price: Set(execution.price),
            quantity: Set(execution.quantity),
            fee: Set(execution.fee),
            fee_asset: Set(execution.fee_asset.clone()),
            fee_in_quote: Set(execution.fee_in_quote),
            filled_at: Set(execution.at),
            ..Default::default()
        }
        .insert(&transaction)
        .await?;
        filled += execution.quantity;
        value += execution.quantity * execution.price;
        added = true;
    }
    let complete = filled >= report.filled_quantity;
    let state = match report.state {
        state if complete && !(state == State::New && filled > Decimal::ZERO) => state,
        _ if filled > Decimal::ZERO => State::PartiallyFilled,
        _ => State::New,
    };
    let average = (filled > Decimal::ZERO).then(|| value / filled);
    let exchange_order_id = report
        .exchange_order_id
        .clone()
        .or_else(|| order.exchange_order_id.clone());
    let changed = added || state != order.state || exchange_order_id != order.exchange_order_id;
    let mut row: order::ActiveModel = order.clone().into();
    row.exchange_order_id = Set(exchange_order_id);
    row.state = Set(state);
    row.filled_quantity = Set(filled);
    row.average_price = Set(average);
    row.updated_at = Set(now);
    let order = row.update(&transaction).await?;
    transaction.commit().await?;
    Ok(Recorded {
        order,
        complete,
        changed,
    })
}

/// Records that `order` never came to rest on the venue: it was refused, or
/// it never arrived.
pub async fn reject(
    db: &impl ConnectionTrait,
    order: &order::Model,
    now: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    let mut row: order::ActiveModel = order.clone().into();
    row.state = Set(State::Rejected);
    row.updated_at = Set(now);
    row.update(db).await
}

/// Records that the service asks for `order` to be cancelled. A
/// cancellation that it did not ask for is external (EXC-008).
pub async fn cancel_requested(
    db: &impl ConnectionTrait,
    order: &order::Model,
    now: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    let mut row: order::ActiveModel = order.clone().into();
    row.cancel_requested_at = Set(Some(now));
    row.updated_at = Set(now);
    row.update(db).await
}

/// Records that `order` is cancelled, with what it had filled.
pub async fn cancelled(
    db: &impl ConnectionTrait,
    order: &order::Model,
    now: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    let mut row: order::ActiveModel = order.clone().into();
    row.state = Set(State::Canceled);
    row.updated_at = Set(now);
    row.update(db).await
}

/// Records that something other than the service ended `order` (EXC-008).
pub async fn external(
    db: &impl ConnectionTrait,
    order: &order::Model,
    now: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    let mut row: order::ActiveModel = order.clone().into();
    row.external = Set(true);
    row.updated_at = Set(now);
    row.update(db).await
}

/// Records up to when the resting Paper order `order` was checked against
/// the candles of its pair (EXC-011).
pub async fn followed(
    db: &impl ConnectionTrait,
    order: &order::Model,
    until: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    let mut row: order::ActiveModel = order.clone().into();
    row.followed_until = Set(Some(until));
    row.update(db).await
}

/// Records that `quantity` of the position `position` left it at about
/// `price` by something other than the service, such as its user selling on
/// the exchange itself (EXC-008): an exit that is filled, and external. The
/// position is then as the exchange holds it.
pub async fn external_exit(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    position: &trade::Model,
    quantity: Decimal,
    price: Decimal,
    now: DateTime<Utc>,
) -> Result<order::Model, DbErr> {
    let exit = Draft {
        decision_id: None,
        trade_id: Some(position.id),
        side: position.direction.entry_side().opposite(),
        kind: Kind::Market,
        quantity,
        price: None,
        stop_price: None,
        reduce_only: false,
        stop_loss: None,
        take_profit: None,
    };
    let mut row: order::ActiveModel = draft(db, agent, exit, now).await?.into();
    row.state = Set(State::Filled);
    row.filled_quantity = Set(quantity);
    row.average_price = Set(Some(price));
    row.external = Set(true);
    row.update(db).await
}

/// The position of the agent `agent_id`: its trade that is not closed.
pub async fn position(
    db: &impl ConnectionTrait,
    agent_id: i64,
) -> Result<Option<trade::Model>, DbErr> {
    trade::Entity::find()
        .filter(trade::Column::AgentId.eq(agent_id))
        .filter(trade::Column::ClosedAt.is_null())
        .order_by_desc(trade::Column::Id)
        .one(db)
        .await
}

/// The orders of the agent `agent_id` that may still be filled, oldest
/// first.
pub async fn open_orders(
    db: &impl ConnectionTrait,
    agent_id: i64,
) -> Result<Vec<order::Model>, DbErr> {
    order::Entity::find()
        .filter(order::Column::AgentId.eq(agent_id))
        .filter(order::Column::State.is_in(State::OPEN))
        .order_by_asc(order::Column::Id)
        .all(db)
        .await
}

/// Every order of the position `trade_id`, oldest first.
pub async fn orders_of(
    db: &impl ConnectionTrait,
    trade_id: i64,
) -> Result<Vec<order::Model>, DbErr> {
    order::Entity::find()
        .filter(order::Column::TradeId.eq(trade_id))
        .order_by_asc(order::Column::Id)
        .all(db)
        .await
}

async fn fills_of(
    db: &impl ConnectionTrait,
    orders: &[i64],
) -> Result<Vec<order_fill::Model>, DbErr> {
    order_fill::Entity::find()
        .filter(order_fill::Column::OrderId.is_in(orders.iter().copied()))
        .order_by_asc(order_fill::Column::FilledAt)
        .order_by_asc(order_fill::Column::Id)
        .all(db)
        .await
}

/// Whether `order` closes `position`, in whole or in part: its stop-loss,
/// its take-profit or a close.
pub fn is_exit(order: &order::Model, position: &trade::Model) -> bool {
    order.trade_id == Some(position.id) && order.side != position.direction.entry_side()
}

/// How much of `position` its exits have not sold, as `orders` tell it.
pub fn remaining(position: &trade::Model, orders: &[order::Model]) -> Decimal {
    let exited: Decimal = orders
        .iter()
        .filter(|order| is_exit(order, position))
        .map(|order| order.filled_quantity)
        .sum();
    position.quantity - exited
}

/// What an order for `quantity` can ask for: whole quantity steps. What is
/// less than one step is asked for as it is, and the exchange refuses it.
pub fn sellable(quantity: Decimal, listing: &Listing) -> Decimal {
    let whole = forming::down(quantity, listing.rules.quantity_step);
    if whole > Decimal::ZERO {
        whole
    } else {
        quantity
    }
}

/// Brings the trades of `agent` in line with its orders, and returns what
/// happened, oldest first.
///
/// - The agent holds no position, and an entry of it is done with something
///   filled: its position is opened, with the levels that the entry carries
///   and the models that proposed and approved it (TXP-001), and the asset
///   that its amounts are in (TXP-002).
/// - The exits of its position have sold all that can be sold of it: the
///   position is closed, with its exit price, its result before fees and
///   funding, its fees and what closed it.
///
/// The user is notified of each (NTF-001), in the same transaction.
pub async fn settle(
    db: &DatabaseConnection,
    agent: &agent::Model,
    listing: &Listing,
    now: DateTime<Utc>,
) -> Result<Vec<Event>, DbErr> {
    let mut events = Vec::new();
    let transaction = db.begin().await?;
    let mut held = position(&transaction, agent.id).await?;
    if held.is_none() {
        let done = [
            State::Filled,
            State::Canceled,
            State::Expired,
            State::Rejected,
        ];
        let entry = order::Entity::find()
            .filter(order::Column::AgentId.eq(agent.id))
            .filter(order::Column::TradeId.is_null())
            .filter(order::Column::Kind.is_in([Kind::Market, Kind::Limit]))
            .filter(order::Column::State.is_in(done))
            .filter(order::Column::FilledQuantity.gt(Decimal::ZERO))
            .order_by_asc(order::Column::Id)
            .one(&transaction)
            .await?;
        if let Some(entry) = entry {
            let opened = open(&transaction, agent, listing, &entry, now).await?;
            events.push(Event::Opened(opened.clone()));
            held = Some(opened);
        }
    }
    if let Some(held) = held
        && let Some(closed) = close_when_sold(&transaction, agent, listing, held, now).await?
    {
        events.push(Event::Closed(closed));
    }
    transaction.commit().await?;
    Ok(events)
}

/// The model that answered as `role` in the cycle `decision_id`: that of its
/// call that succeeded. None where no such call is on record.
async fn model_of(
    db: &impl ConnectionTrait,
    decision_id: i64,
    role: Role,
) -> Result<Option<i64>, DbErr> {
    let call = ai_call::Entity::find()
        .filter(ai_call::Column::DecisionId.eq(decision_id))
        .filter(ai_call::Column::Purpose.eq(ai_call::Purpose::Decision))
        .filter(ai_call::Column::Role.eq(role))
        .filter(ai_call::Column::Outcome.eq(ai_call::Outcome::Succeeded))
        .order_by_desc(ai_call::Column::Id)
        .one(db)
        .await?;
    Ok(call.and_then(|call| call.provider_model_id))
}

/// Opens the position that the entry `entry` bought or sold.
async fn open(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    listing: &Listing,
    entry: &order::Model,
    now: DateTime<Utc>,
) -> Result<trade::Model, DbErr> {
    let fills = fills_of(db, &[entry.id]).await?;
    // On Spot a fee that is charged in the asset that was bought is taken
    // from it: the account holds that much less, and less still that can be
    // sold in whole steps.
    let quantity = match agent.market_type {
        MarketType::Futures => entry.filled_quantity,
        MarketType::Spot => {
            let taken: Decimal = fills
                .iter()
                .filter(|fill| entry.side == Side::Buy && fill.fee_asset == listing.base_asset)
                .map(|fill| fill.fee)
                .sum();
            sellable(entry.filled_quantity - taken, listing)
        }
    };
    let direction = match entry.side {
        Side::Buy => Direction::Long,
        Side::Sell => Direction::Short,
    };
    let opened_at = fills.iter().map(|fill| fill.filled_at).max().unwrap_or(now);
    let fees: Decimal = fills.iter().filter_map(|fill| fill.fee_in_quote).sum();
    let entry_price = entry.average_price.unwrap_or_default();
    let model_of = async |role: Role| -> Result<Option<i64>, DbErr> {
        match entry.decision_id {
            Some(decision) => model_of(db, decision, role).await,
            None => Ok(None),
        }
    };
    let opened = trade::ActiveModel {
        user_id: Set(agent.user_id),
        agent_id: Set(agent.id),
        mode: Set(entry.mode),
        market_type: Set(entry.market_type),
        pair: Set(entry.pair.clone()),
        // What its result, its fees and its funding are amounts of
        // (TXP-002).
        quote_asset: Set(Some(listing.quote_asset.clone())),
        direction: Set(direction),
        entry_decision_id: Set(entry.decision_id),
        strategist_model_id: Set(model_of(Role::Strategist).await?),
        risk_reviewer_model_id: Set(model_of(Role::RiskReviewer).await?),
        quantity: Set(quantity),
        entry_price: Set(entry_price),
        exit_price: Set(None),
        result: Set(None),
        fees: Set(fees),
        funding: Set(Decimal::ZERO),
        stop_loss: Set(entry.stop_loss),
        take_profit: Set(entry.take_profit),
        margin: Set(None),
        liquidation_price: Set(None),
        exit_reason: Set(None),
        opened_at: Set(opened_at),
        closed_at: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await?;
    let mut row: order::ActiveModel = entry.clone().into();
    row.trade_id = Set(Some(opened.id));
    row.update(db).await?;

    let message = format!(
        "{} opened a {} position on {}: {} at {}.",
        agent.name,
        direction.word(),
        opened.pair,
        grouped(quantity),
        average(entry_price),
    );
    let event = notification::Event::PositionOpened;
    // UI-004: the mode of the position, which is the agent's while it holds one.
    let about = Some((agent.id, opened.mode));
    notifications::notify(db, agent.user_id, about, event, message, now).await?;
    tracing::info!(
        user = agent.user_id,
        agent = agent.id,
        trade = opened.id,
        "position opened"
    );
    Ok(opened)
}

/// Closes `held` if its exits have sold all of it that can be sold, and
/// returns it as it is then. Until then its fees are kept up to date.
async fn close_when_sold(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    listing: &Listing,
    held: trade::Model,
    now: DateTime<Utc>,
) -> Result<Option<trade::Model>, DbErr> {
    let orders = orders_of(db, held.id).await?;
    let ids: Vec<i64> = orders.iter().map(|order| order.id).collect();
    let fills = fills_of(db, &ids).await?;
    let fees: Decimal = fills.iter().filter_map(|fill| fill.fee_in_quote).sum();
    let exits: Vec<&order::Model> = orders
        .iter()
        .filter(|order| is_exit(order, &held) && order.filled_quantity > Decimal::ZERO)
        .collect();
    let exited: Decimal = exits.iter().map(|order| order.filled_quantity).sum();
    let left = held.quantity - exited;
    // What is less than one quantity step cannot be sold.
    let step = listing.rules.quantity_step;
    let open = left > Decimal::ZERO && (left >= step || exited.is_zero());
    if open {
        if fees == held.fees {
            return Ok(None);
        }
        let mut row: trade::ActiveModel = held.into();
        row.fees = Set(fees);
        row.update(db).await?;
        return Ok(None);
    }

    let value: Decimal = exits
        .iter()
        .map(|order| order.filled_quantity * order.average_price.unwrap_or_default())
        .sum();
    let exit_price = if exited > Decimal::ZERO {
        value / exited
    } else {
        held.entry_price
    };
    let gained = match held.direction {
        Direction::Long => exit_price - held.entry_price,
        Direction::Short => held.entry_price - exit_price,
    };
    let result = gained * exited;
    // The exit that was filled last closed it.
    let last_fill = |order: &order::Model| {
        let of_order = fills.iter().filter(|fill| fill.order_id == order.id);
        of_order.map(|fill| fill.filled_at).max()
    };
    let closing = exits
        .iter()
        .max_by_key(|order| (last_fill(order), order.id))
        .copied();
    let closed_at = closing.and_then(last_fill).unwrap_or(now);
    let exit_reason = if exits.iter().any(|order| order.external) {
        ExitReason::External
    } else {
        match closing.map(|order| order.kind) {
            Some(Kind::StopLoss) => ExitReason::StopLoss,
            Some(Kind::TakeProfit) => ExitReason::TakeProfit,
            _ => held.exit_reason.unwrap_or(ExitReason::Decision),
        }
    };
    let (direction, pair) = (held.direction, held.pair.clone());
    // A position that was opened before the asset was recorded.
    let quote_asset = held.quote_asset.clone();
    let mut row: trade::ActiveModel = held.into();
    if quote_asset.is_none() {
        row.quote_asset = Set(Some(listing.quote_asset.clone()));
    }
    row.exit_price = Set(Some(exit_price));
    row.result = Set(Some(result));
    row.fees = Set(fees);
    row.exit_reason = Set(Some(exit_reason));
    row.closed_at = Set(Some(closed_at));
    let closed = row.update(db).await?;

    let message = format!(
        "{} closed its {} position on {} at {}: {} {} before fees and funding. {}.",
        agent.name,
        direction.word(),
        pair,
        average(exit_price),
        signed_to(result, places_of(closed.quantity * closed.entry_price)),
        listing.quote_asset,
        exit_reason.name(),
    );
    let event = notification::Event::PositionClosed;
    let about = Some((agent.id, closed.mode));
    notifications::notify(db, agent.user_id, about, event, message, now).await?;
    tracing::info!(
        user = agent.user_id,
        agent = agent.id,
        trade = closed.id,
        reason = exit_reason.name(),
        "position closed"
    );
    Ok(Some(closed))
}

/// The average price of what was filled, as a message tells it: as finely as
/// it matters.
fn average(price: Decimal) -> String {
    to_places(price, places_of(price))
}

/// Records what closes `position` while the order that does is on its way,
/// or that nothing closes it after all.
pub async fn closing(
    db: &impl ConnectionTrait,
    position: &trade::Model,
    reason: Option<ExitReason>,
) -> Result<trade::Model, DbErr> {
    let mut row: trade::ActiveModel = position.clone().into();
    row.exit_reason = Set(reason);
    row.update(db).await
}

/// Records the levels that the cycle `decision_id` moves the protective
/// orders of `position` to (RSK-004), and each level that it moves as a
/// protective order change (SLX-001, TPX-001): the price that the level
/// stood at, which is the one of `position`, the new one, the time, and the
/// Strategist and the Risk Reviewer models of the cycle (SLX-002). A level
/// that stays where it stood is no change.
pub async fn levels(
    db: &DatabaseConnection,
    position: &trade::Model,
    (stop_loss, take_profit): (Option<Decimal>, Option<Decimal>),
    decision_id: i64,
    now: DateTime<Utc>,
) -> Result<trade::Model, DbErr> {
    let moved: Vec<(Level, Option<Decimal>, Decimal)> = [
        (Level::StopLoss, position.stop_loss, stop_loss),
        (Level::TakeProfit, position.take_profit, take_profit),
    ]
    .into_iter()
    .filter_map(|(level, old, new)| Some((level, old, new.filter(|new| old != Some(*new))?)))
    .collect();

    let transaction = db.begin().await?;
    if !moved.is_empty() {
        let strategist = model_of(&transaction, decision_id, Role::Strategist).await?;
        let risk_reviewer = model_of(&transaction, decision_id, Role::RiskReviewer).await?;
        for (level, old_price, new_price) in moved {
            protective_order_change::ActiveModel {
                user_id: Set(position.user_id),
                agent_id: Set(position.agent_id),
                trade_id: Set(position.id),
                level: Set(level),
                old_price: Set(old_price),
                new_price: Set(new_price),
                cause: Set(Cause::Decision),
                decision_id: Set(Some(decision_id)),
                strategist_model_id: Set(strategist),
                risk_reviewer_model_id: Set(risk_reviewer),
                changed_at: Set(now),
                ..Default::default()
            }
            .insert(&transaction)
            .await?;
        }
    }
    let mut row: trade::ActiveModel = position.clone().into();
    row.stop_loss = Set(stop_loss);
    row.take_profit = Set(take_profit);
    let written = row.update(&transaction).await?;
    transaction.commit().await?;
    Ok(written)
}

/// Records that the protective orders of `position` rest where they did
/// before the cycle `decision_id` moved them, because the exchange did not
/// take the new ones: the levels go back to `stop_loss` and `take_profit`,
/// and the changes that the cycle recorded go with them. A level that did
/// not come to rest was not moved.
pub async fn levels_back(
    db: &DatabaseConnection,
    position: &trade::Model,
    (stop_loss, take_profit): (Option<Decimal>, Option<Decimal>),
    decision_id: i64,
) -> Result<trade::Model, DbErr> {
    let transaction = db.begin().await?;
    protective_order_change::Entity::delete_many()
        .filter(protective_order_change::Column::TradeId.eq(position.id))
        .filter(protective_order_change::Column::DecisionId.eq(decision_id))
        .exec(&transaction)
        .await?;
    let mut row: trade::ActiveModel = position.clone().into();
    row.stop_loss = Set(stop_loss);
    row.take_profit = Set(take_profit);
    let written = row.update(&transaction).await?;
    transaction.commit().await?;
    Ok(written)
}

/// Records what the exchange holds of `position` (EXC-007, EXC-010): its
/// margin, where it would be liquidated and the funding it has paid, less
/// what it received. None leaves a figure as it is.
pub async fn figures(
    db: &impl ConnectionTrait,
    position: &trade::Model,
    margin: Option<Decimal>,
    liquidation_price: Option<Decimal>,
    funding: Option<Decimal>,
) -> Result<trade::Model, DbErr> {
    let mut row: trade::ActiveModel = position.clone().into();
    if margin.is_some() {
        row.margin = Set(margin);
    }
    if liquidation_price.is_some() {
        row.liquidation_price = Set(liquidation_price);
    }
    if let Some(funding) = funding {
        row.funding = Set(funding);
    }
    row.update(db).await
}
