//! One agent at its venue: how its orders are sent, followed and cancelled,
//! and how a position is opened, protected, adjusted and closed.
//!
//! Paper and Live share every rule here and the ledger. They differ in the
//! venue alone: a Live order goes to the exchange with the keys of the
//! agent's owner (EXC-002), and a Paper order is filled by [`paper`] from
//! public market data. A Paper desk has no keys, so it cannot reach the
//! exchange's trading interface (EXC-011).

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, prelude::Decimal};

use super::{
    Error,
    ledger::{self, Draft, Event, Execution, Report},
    paper,
    reconcile::Difference,
};
use crate::{
    AppState, agents,
    credentials::{self, Plain, Refusal},
    db::entity::{
        Owned, agent,
        credential::{self, Service, ValidationState},
        order::{self, Kind, State},
        trade::{self, ExitReason},
    },
    exchange::{
        ApiKeys, Exchange, ExchangeError, Fill, Interval, Leg, Listing, MarketType, NewOrder,
        OrderRef, OrderState, Protection,
    },
    risk::{self, Plan},
};

/// How long an entry or a close whose answer was lost may stay unknown to
/// the exchange before it is recorded as never arrived. The exchange may
/// know an order a moment after it took it.
const PENDING_GRACE: TimeDelta = TimeDelta::seconds(30);

/// How long after the exchange took an order, or last told of it, its word
/// that it knows no such order is not taken: where it is asked for an
/// order, it may not know yet what it took a moment ago. An order that was
/// ended there is known as ended, so nothing is missed meanwhile.
const TAKEN_GRACE: TimeDelta = TimeDelta::seconds(30);

/// How many 1-minute candles one call reads, and how many calls one pass
/// makes for one agent: a week of candles. What is left of a longer
/// absence is read in the passes after it.
const CANDLES: u32 = 1000;
const MOST_CALLS: u32 = 10;

/// An agent at its venue.
pub struct Desk<'a> {
    pub state: &'a AppState,
    pub agent: &'a agent::Model,
    pub listing: &'a Listing,
    /// The keys of the agent's owner. None in Paper mode: a simulated order
    /// reaches nothing that takes keys (EXC-011).
    keys: Option<&'a ApiKeys>,
    /// Whether the exchange refused the keys (KEY-009).
    key_refused: AtomicBool,
}

/// What became of an order that was sent.
enum Sent {
    /// The venue has it.
    Taken,
    /// The venue declined it. Nothing was placed.
    Refused(String),
    /// It could not be sent. Nothing was placed.
    Unavailable,
    /// Its answer was lost and the exchange could not say what became of it.
    /// It stays pending, and is asked after (REL-003).
    Unknown,
}

/// What became of the order to close a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closing {
    Closed,
    /// The order is with the venue, and is followed.
    OnItsWay,
    NoPosition,
    Refused(String),
    Unavailable,
}

/// What became of a plan (DEC-009).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Its orders are with the venue.
    Done,
    /// RSK-007: the price has moved too far from the decision price.
    PriceMoved,
    /// The exchange could not be asked, or not in time.
    Unavailable,
    /// The exchange declined the order. Holds why, in the service's words.
    Refused(String),
    /// REL-001: the records are not reconciled with the exchange.
    NotReconciled,
    /// The agent no longer runs: it opens nothing.
    NotRunning,
    /// The agent holds a position by now.
    PositionOpen,
    /// The agent holds no position any more.
    NoPosition,
}

/// What a pass over the orders of an agent found.
#[derive(Debug, Default)]
pub struct Followed {
    /// Whether a record changed.
    pub changed: bool,
    /// What nothing that the service did explains (EXC-008).
    pub differences: Vec<Difference>,
}

/// Runs `work` for `agent` at its venue.
///
/// A Live agent works with the key of its owner, which is open while `work`
/// runs and at no other time (KEY-005). A key that the exchange refuses
/// meanwhile is recorded as invalid (KEY-009). A Paper agent opens no
/// credential at all (EXC-011).
pub async fn at_desk<T>(
    state: &AppState,
    agent: &agent::Model,
    listing: &Listing,
    now: DateTime<Utc>,
    work: impl AsyncFnOnce(&Desk<'_>) -> Result<T, Error>,
) -> Result<T, Error> {
    if agent.mode == agent::Mode::Paper {
        let desk = Desk {
            state,
            agent,
            listing,
            keys: None,
            key_refused: AtomicBool::new(false),
        };
        return work(&desk).await;
    }
    let stored = credential::Entity::owned_by(agent.user_id)
        .filter(credential::Column::Service.eq(Service::Binance))
        .one(&state.db)
        .await?;
    let valid = |stored: &credential::Model| stored.validation_state == ValidationState::Valid;
    let Some(stored) = stored.filter(valid) else {
        return Err(Error::NoKey);
    };
    let opened = credentials::with_keys(state, &stored, async |plain| {
        let Plain::Exchange(keys) = plain else {
            let wrong = "the stored Binance key has not the form of one";
            return (Err(Error::Internal(wrong.to_owned())), false);
        };
        let desk = Desk {
            state,
            agent,
            listing,
            keys: Some(keys),
            key_refused: AtomicBool::new(false),
        };
        let done = work(&desk).await;
        (done, desk.key_refused.load(Ordering::Relaxed))
    });
    let (done, key_refused) = opened.await.map_err(Error::Credential)?;
    if key_refused {
        let reason = Refusal::Rejected(Service::Binance);
        match credentials::found_invalid(state, &stored, reason, None, now).await {
            Ok(_) | Err(credentials::Error::Refused(_)) => {}
            Err(error) => {
                let (user, agent) = (agent.user_id, agent.id);
                tracing::error!(user, agent, %error, "recording a refused Binance key failed");
            }
        }
    }
    done
}

impl Desk<'_> {
    fn db(&self) -> &DatabaseConnection {
        &self.state.db
    }

    /// Tells the pages that the agent's owner has open that an order or a
    /// position of theirs changed (UI-002).
    fn tell(&self) {
        self.state.changes.of(self.agent.user_id);
    }

    fn exchange(&self) -> &dyn Exchange {
        self.state.exchange.as_ref()
    }

    /// Whether the agent trades on the exchange itself.
    pub fn is_live(&self) -> bool {
        self.keys.is_some()
    }

    fn futures(&self) -> bool {
        self.agent.market_type == MarketType::Futures
    }

    /// Notes a refusal of the keys, and passes `said` on.
    fn noted<T>(&self, said: Result<T, ExchangeError>) -> Result<T, ExchangeError> {
        if matches!(said, Err(ExchangeError::Auth)) {
            self.key_refused.store(true, Ordering::Relaxed);
        }
        said
    }

    fn reference(&self, order: &order::Model) -> OrderRef {
        OrderRef {
            market: order.market_type,
            pair: order.pair.clone(),
            kind: order.kind,
            client_order_id: order.client_order_id.clone(),
            exchange_order_id: order.exchange_order_id.clone(),
        }
    }

    fn assumed(&self) -> paper::Assumptions {
        let settings = &self.state.settings;
        paper::Assumptions {
            slippage_percent: settings.paper.slippage_percent,
            fees: settings.exchange.binance.fees.get(self.agent.market_type),
            fee_asset: self.listing.quote_asset.clone(),
        }
    }

    /// The executions `fills` as the records hold them, each with what its
    /// fee is worth in the quote asset (EXC-010): a fee in the base asset at
    /// the price of its fill, and one in a third asset at that asset's
    /// price now.
    async fn executions(&self, fills: Vec<Fill>) -> Vec<Execution> {
        let (base, quote) = (&self.listing.base_asset, &self.listing.quote_asset);
        let mut other: Option<(String, Option<Decimal>)> = None;
        let mut executions = Vec::with_capacity(fills.len());
        for fill in fills {
            let fee_in_quote = if fill.fee.is_zero() || fill.fee_asset == *quote {
                Some(fill.fee)
            } else if fill.fee_asset == *base {
                Some(fill.fee * fill.price)
            } else {
                if other
                    .as_ref()
                    .is_none_or(|(asset, _)| *asset != fill.fee_asset)
                {
                    let pair = format!("{}{quote}", fill.fee_asset);
                    let price = self.exchange().price(MarketType::Spot, &pair).await;
                    if let Err(error) = &price {
                        let (user, agent) = (self.agent.user_id, self.agent.id);
                        tracing::warn!(
                            user,
                            agent,
                            %error,
                            "a fee in a third asset could not be valued, and is left out of \
                             the fees of its trade"
                        );
                    }
                    other = Some((fill.fee_asset.clone(), price.ok()));
                }
                let price = other.as_ref().and_then(|(_, price)| *price);
                price.map(|price| fill.fee * price)
            };
            executions.push(Execution {
                exchange_trade_id: Some(fill.exchange_trade_id),
                price: fill.price,
                quantity: fill.quantity,
                fee: fill.fee,
                fee_asset: fill.fee_asset,
                fee_in_quote,
                at: fill.at,
            });
        }
        executions
    }

    /// Writes `said`, what the exchange says of `order`, with the
    /// executions that are new (EXC-007, EXC-010).
    async fn write(
        &self,
        keys: &ApiKeys,
        order: &order::Model,
        said: OrderState,
        now: DateTime<Utc>,
    ) -> Result<ledger::Recorded, Error> {
        let mut executions = Vec::new();
        if said.filled_quantity > order.filled_quantity {
            let mut reference = self.reference(order);
            reference.exchange_order_id = Some(said.exchange_order_id.clone());
            match self.noted(self.exchange().fills(keys, &reference).await) {
                Ok(fills) => executions = self.executions(fills).await,
                // The order stays open in the records, and is asked after
                // again.
                Err(error) => {
                    let (user, agent, order) = (order.user_id, order.agent_id, order.id);
                    tracing::warn!(user, agent, order, %error, "the fills of an order could not be read");
                }
            }
        }
        let report = Report {
            exchange_order_id: Some(said.exchange_order_id),
            state: said.state,
            filled_quantity: said.filled_quantity,
            executions,
        };
        let recorded = ledger::record(self.db(), order, &report, now).await?;
        if recorded.changed {
            self.tell();
        }
        Ok(recorded)
    }

    /// Sends the pending order `order` to the venue (EXC-004).
    ///
    /// EXC-005: an answer that is lost may have placed the order all the
    /// same, so the exchange is asked for it by its client identifier. If
    /// it knows none, a limit order is sent once more under the same
    /// identifier: while the first rests, the exchange takes no second. A
    /// market order is not sent again, as one that was filled would be
    /// filled twice: it stays pending, and is asked after.
    async fn send(&self, order: &order::Model, now: DateTime<Utc>) -> Result<Sent, Error> {
        // It is recorded, and on its way.
        self.tell();
        let Some(keys) = self.keys else {
            return self.simulate(order, now).await;
        };
        let new = NewOrder {
            market: order.market_type,
            pair: order.pair.clone(),
            client_order_id: order.client_order_id.clone(),
            side: order.side,
            kind: order.kind,
            quantity: order.quantity,
            price: order.price,
            reduce_only: order.reduce_only,
        };
        let (user, agent, id) = (order.user_id, order.agent_id, order.id);
        let mut said = self.noted(self.exchange().place(keys, &new).await);
        if let Err(error) = &said
            && error.outcome_unknown()
        {
            tracing::warn!(user, agent, order = id, %error, "the answer to an order was lost");
            let asked = self.exchange().order(keys, &self.reference(order)).await;
            said = match self.noted(asked) {
                Ok(Some(held)) => Ok(held),
                Ok(None) if order.kind == Kind::Limit => {
                    self.noted(self.exchange().place(keys, &new).await)
                }
                Ok(None) | Err(_) => return Ok(Sent::Unknown),
            };
        }
        match said {
            Ok(held) => {
                self.write(keys, order, held, now).await?;
                Ok(Sent::Taken)
            }
            Err(error) if error.outcome_unknown() => Ok(Sent::Unknown),
            Err(error) => {
                ledger::reject(self.db(), order, now).await?;
                tracing::warn!(user, agent, order = id, %error, "an order was not placed");
                Ok(match error {
                    ExchangeError::Refused(why) => Sent::Refused(why),
                    _ => Sent::Unavailable,
                })
            }
        }
    }

    /// Sends the pending order `order` to the simulation (EXC-011): a
    /// market order is filled at once at the latest price, and any other
    /// rests until a candle fills it.
    async fn simulate(&self, order: &order::Model, now: DateTime<Utc>) -> Result<Sent, Error> {
        let mut report = Report {
            exchange_order_id: None,
            state: State::New,
            filled_quantity: Decimal::ZERO,
            executions: Vec::new(),
        };
        if order.kind != Kind::Market {
            let resting = ledger::record(self.db(), order, &report, now).await?;
            ledger::followed(self.db(), &resting.order, paper::minute_from(now)).await?;
            self.tell();
            return Ok(Sent::Taken);
        }
        let price = self.exchange().price(order.market_type, &order.pair).await;
        let price = match price {
            Ok(price) => price,
            Err(error) => {
                let (user, agent) = (order.user_id, order.agent_id);
                tracing::warn!(user, agent, %error, "no price to fill a simulated order at");
                ledger::reject(self.db(), order, now).await?;
                return Ok(Sent::Unavailable);
            }
        };
        report.state = State::Filled;
        report.filled_quantity = order.quantity;
        report.executions = vec![paper::at_market(order, price, &self.assumed(), now)];
        ledger::record(self.db(), order, &report, now).await?;
        Ok(Sent::Taken)
    }

    /// Cancels `order` and returns it as it is then: cancelled, or filled
    /// before it could be. An error if the exchange could not be asked: the
    /// order is then cancelled by a later pass.
    async fn cancel(
        &self,
        order: &order::Model,
        now: DateTime<Utc>,
    ) -> Result<order::Model, Error> {
        let order = ledger::cancel_requested(self.db(), order, now).await?;
        let Some(keys) = self.keys else {
            let cancelled = ledger::cancelled(self.db(), &order, now).await?;
            self.tell();
            return Ok(cancelled);
        };
        let asked = self.exchange().cancel(keys, &self.reference(&order)).await;
        match self.noted(asked) {
            Ok(Some(held)) => Ok(self.write(keys, &order, held, now).await?.order),
            // The exchange knows no such order: it never arrived, or it
            // ended so long ago that the exchange has forgotten it.
            Ok(None) if order.state == State::Pending => {
                Ok(ledger::reject(self.db(), &order, now).await?)
            }
            Ok(None) => Ok(ledger::cancelled(self.db(), &order, now).await?),
            Err(error) => Err(Error::Exchange(error)),
        }
    }

    /// Asks the exchange for the open order `order` and writes what it says
    /// (EXC-007). Returns whether the record changed, and whether all that
    /// is filled is accounted for.
    async fn look(
        &self,
        keys: &ApiKeys,
        order: &order::Model,
        now: DateTime<Utc>,
    ) -> Result<(bool, bool), Error> {
        let asked = self.exchange().order(keys, &self.reference(order)).await;
        match self.noted(asked).map_err(Error::Exchange)? {
            Some(held) => {
                let same = held.state == order.state
                    && held.filled_quantity == order.filled_quantity
                    && order.exchange_order_id.is_some();
                if same {
                    return Ok((false, true));
                }
                let written = self.write(keys, order, held, now).await?;
                Ok((written.changed, written.complete))
            }
            // The exchange knows no such order.
            None if order.state == State::Pending => {
                // It never arrived. A protective order is given up at once,
                // so that another is placed in its stead (RSK-004).
                let waited = now - order.created_at > PENDING_GRACE;
                if order.kind.protects() || waited {
                    ledger::reject(self.db(), order, now).await?;
                    self.tell();
                    return Ok((true, true));
                }
                Ok((false, true))
            }
            // It took the order a moment ago, and may not know it yet where
            // it is asked. Taken at its word, the service's own order would
            // be recorded as cancelled outside it (EXC-008), and placed a
            // second time. Nothing is concluded: it is asked again.
            None if now - order.updated_at <= TAKEN_GRACE => {
                let (user, agent, order) = (order.user_id, order.agent_id, order.id);
                tracing::warn!(
                    user,
                    agent,
                    order,
                    "the exchange does not know an order that it took a moment ago, and is asked again"
                );
                Ok((false, true))
            }
            // It rested, and is gone.
            None => {
                ledger::cancelled(self.db(), order, now).await?;
                self.tell();
                Ok((true, true))
            }
        }
    }

    /// Reads every open order of the agent from the venue (EXC-007).
    /// Returns whether a record changed, and whether all that is filled is
    /// accounted for.
    async fn read(&self, now: DateTime<Utc>) -> Result<(bool, bool), Error> {
        let Some(keys) = self.keys else {
            return Ok((self.read_candles(now).await?, true));
        };
        let (mut changed, mut complete) = (false, true);
        for order in ledger::open_orders(self.db(), self.agent.id).await? {
            // A cancellation that did not get through is asked for again.
            if order.cancel_requested_at.is_some() {
                changed |= self.cancel(&order, now).await?.state != order.state;
                continue;
            }
            let (now_changed, now_complete) = self.look(keys, &order, now).await?;
            changed |= now_changed;
            complete &= now_complete;
        }
        // A limit entry that is filled in part: the rest of it is cancelled,
        // and what is filled is the position, protected at once (RSK-004).
        for order in ledger::open_orders(self.db(), self.agent.id).await? {
            let entry = order.trade_id.is_none() && order.kind == Kind::Limit;
            if entry && order.state == State::PartiallyFilled {
                self.cancel(&order, now).await?;
                changed = true;
            }
        }
        Ok((changed, complete))
    }

    /// The 1-minute candles of the pair that opened at `from` or after it
    /// and had closed by `now`, oldest first: at most [`CANDLES`] of them,
    /// the oldest.
    async fn minutes(
        &self,
        from: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<Vec<crate::exchange::Candle>, Error> {
        let minute = Interval::M1.length();
        let last_close = paper::minute_of(now);
        let due = (last_close - from).num_minutes();
        if due <= 0 {
            return Ok(Vec::new());
        }
        let count = u32::try_from(due).unwrap_or(u32::MAX).min(CANDLES);
        let until = from + minute * count.cast_signed();
        let (market, pair) = (self.agent.market_type, self.agent.pair.as_str());
        let read = self
            .exchange()
            .candles(market, pair, Interval::M1, count, until);
        let candles = read.await.map_err(Error::Exchange)?;
        let wanted = |candle: &crate::exchange::Candle| candle.open_time >= from;
        Ok(candles.into_iter().filter(wanted).collect())
    }

    /// Checks the resting orders of a Paper agent against every 1-minute
    /// candle that has closed since they were last checked, also those
    /// that closed while the service was down (EXC-011). Returns whether an
    /// order was filled.
    async fn read_candles(&self, now: DateTime<Utc>) -> Result<bool, Error> {
        let assumed = self.assumed();
        let minute = Interval::M1.length();
        let last_close = paper::minute_of(now);
        let mut filled = false;
        for _ in 0..MOST_CALLS {
            let resting = ledger::open_orders(self.db(), self.agent.id).await?;
            let from = resting
                .iter()
                .filter_map(|order| order.followed_until)
                .min();
            let Some(from) = from.filter(|from| *from < last_close) else {
                break;
            };
            let candles = self.minutes(from, now).await?;
            // Checked up to here, whatever the exchange has of it: a minute
            // without a trade has no candle.
            let asked = (last_close - from).num_minutes().min(i64::from(CANDLES));
            let checked_until = from + minute * i32::try_from(asked).unwrap_or(i32::MAX);
            for candle in candles {
                let close = candle.open_time + minute;
                // One fill changes what rests: a filled entry is protected,
                // and a filled exit takes the other with it. So the orders
                // are read again after each.
                loop {
                    let mut resting = ledger::open_orders(self.db(), self.agent.id).await?;
                    resting.sort_by_key(|order| (paper::rank(order.kind), order.id));
                    let due = resting.into_iter().find_map(|order| {
                        let due = order
                            .followed_until
                            .is_some_and(|from| from <= candle.open_time);
                        let execution = due.then(|| paper::touched(&order, &candle, &assumed))?;
                        execution.map(|execution| (order, execution))
                    });
                    let Some((order, execution)) = due else {
                        break;
                    };
                    let report = Report {
                        exchange_order_id: None,
                        state: State::Filled,
                        filled_quantity: order.quantity,
                        executions: vec![execution],
                    };
                    ledger::record(self.db(), &order, &report, now).await?;
                    self.after(now).await?;
                    filled = true;
                }
                for order in ledger::open_orders(self.db(), self.agent.id).await? {
                    if order.followed_until.is_some_and(|from| from < close) {
                        ledger::followed(self.db(), &order, close).await?;
                    }
                }
            }
            for order in ledger::open_orders(self.db(), self.agent.id).await? {
                if order
                    .followed_until
                    .is_some_and(|from| from < checked_until)
                {
                    ledger::followed(self.db(), &order, checked_until).await?;
                }
            }
        }
        Ok(filled)
    }

    /// Acts on what the orders have come to: a position that an entry
    /// opened is protected (RSK-004), and of one that is closed the orders
    /// that still rest are cancelled, the funding is read a last time
    /// (EXC-010) and the agent is held to its loss limits (RSK-006).
    pub async fn after(&self, now: DateTime<Utc>) -> Result<(), Error> {
        // An entry may open a position that an exit closes at once.
        for _ in 0..4 {
            let events = ledger::settle(self.db(), self.agent, self.listing, now).await?;
            if events.is_empty() {
                break;
            }
            self.tell();
            for event in events {
                match event {
                    Event::Opened(position) => {
                        let since = position.opened_at;
                        let decision = position.entry_decision_id;
                        let placed = self.protect_missing(&position, true, decision, since, now);
                        // What is not placed now is placed by the next
                        // pass, until the deadline of RSK-004.
                        if let Err(error) = placed.await {
                            let (user, agent) = (self.agent.user_id, self.agent.id);
                            tracing::warn!(user, agent, %error, "the protective orders of a new position are not placed yet");
                        }
                    }
                    Event::Closed(closed) => self.wind_up(&closed, now).await?,
                }
            }
        }
        Ok(())
    }

    /// What is left to do for the position `closed`.
    async fn wind_up(&self, closed: &trade::Model, now: DateTime<Utc>) -> Result<(), Error> {
        let (user, agent) = (self.agent.user_id, self.agent.id);
        for order in ledger::orders_of(self.db(), closed.id).await? {
            if !order.state.is_open() {
                continue;
            }
            // One that cannot be cancelled now is cancelled by the next
            // pass: its request is recorded.
            if let Err(error) = self.cancel(&order, now).await {
                tracing::warn!(user, agent, order = order.id, %error, "an order of a closed position is not cancelled yet");
            }
        }
        if let Err(error) = self.funding(closed, now).await {
            tracing::warn!(user, agent, trade = closed.id, %error, "the funding of a closed position could not be read");
        }
        if let Err(error) = agents::apply_loss_limits(self.state, user, agent, now).await {
            tracing::warn!(user, agent, %error, "applying the loss limits after a close failed");
        }
        Ok(())
    }

    /// Brings the funding of `position` up to date (EXC-010): on the
    /// exchange what the account paid for the pair while the position was
    /// open, less what it received, and in Paper mode the same from the
    /// rates that the exchange published (EXC-011).
    pub async fn funding(&self, position: &trade::Model, now: DateTime<Utc>) -> Result<(), Error> {
        if position.market_type != MarketType::Futures {
            return Ok(());
        }
        let (from, until) = (position.opened_at, position.closed_at.unwrap_or(now));
        let pair = position.pair.as_str();
        let paid = match self.keys {
            Some(keys) => {
                let read = self.exchange().funding_paid(keys, pair, from, until).await;
                self.noted(read).map_err(Error::Exchange)?
            }
            None if self.state.settings.paper.funding => {
                let read = self.exchange().funding_history(pair, from, until).await;
                let events = read.map_err(Error::Exchange)?;
                paper::funding(position.direction, position.quantity, &events)
            }
            None => return Ok(()),
        };
        if paid != position.funding {
            ledger::figures(self.db(), position, None, None, Some(paid)).await?;
        }
        Ok(())
    }

    /// Places the protective orders of `position` at the triggers given:
    /// its stop-loss, its take-profit or both, for `quantity` (RSK-004,
    /// EXC-004). In Paper mode they rest from `since`.
    async fn protect(
        &self,
        position: &trade::Model,
        quantity: Decimal,
        (stop_loss, take_profit): (Option<Decimal>, Option<Decimal>),
        decision_id: Option<i64>,
        since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        let side = position.direction.entry_side().opposite();
        let quantity = ledger::sellable(quantity, self.listing);
        let drafted = async |kind: Kind, trigger: Option<Decimal>| match trigger {
            None => Ok::<_, Error>(None),
            Some(trigger) => {
                let draft = Draft {
                    decision_id,
                    trade_id: Some(position.id),
                    side,
                    kind,
                    quantity,
                    price: None,
                    stop_price: Some(trigger),
                    reduce_only: self.futures(),
                    stop_loss: None,
                    take_profit: None,
                };
                Ok(Some(
                    ledger::draft(self.db(), self.agent, draft, now).await?,
                ))
            }
        };
        let stop = drafted(Kind::StopLoss, stop_loss).await?;
        let mut profit = drafted(Kind::TakeProfit, take_profit).await?;

        let Some(keys) = self.keys else {
            let resting = Report {
                exchange_order_id: None,
                state: State::New,
                filled_quantity: Decimal::ZERO,
                executions: Vec::new(),
            };
            for order in [stop, profit].into_iter().flatten() {
                let rests = ledger::record(self.db(), &order, &resting, now).await?;
                ledger::followed(self.db(), &rests.order, paper::minute_from(since)).await?;
            }
            return Ok(());
        };
        let leg = |order: &Option<order::Model>| {
            let order = order.as_ref()?;
            Some(Leg {
                client_order_id: order.client_order_id.clone(),
                trigger: order.stop_price?,
            })
        };
        let mut protection = Protection {
            market: position.market_type,
            pair: position.pair.clone(),
            side,
            quantity,
            stop_loss: leg(&stop),
            take_profit: leg(&profit),
        };
        let mut placed = self.exchange().protect(keys, &protection).await;
        // On Spot the two are one list, taken or declined together. A list
        // that is declined leaves the position with nothing, so the
        // stop-loss is placed by itself: the take-profit may lie where the
        // price is already, and the stop-loss is what RSK-004 demands.
        let together = protection.stop_loss.is_some() && protection.take_profit.is_some();
        let declined = matches!(placed.stop_loss, Some(Err(ExchangeError::Refused(_))));
        if !self.futures() && together && declined {
            if let Some(profit) = profit.take() {
                ledger::reject(self.db(), &profit, now).await?;
                let (user, agent) = (self.agent.user_id, self.agent.id);
                tracing::warn!(
                    user,
                    agent,
                    "the take-profit was declined, so the stop-loss is placed alone"
                );
            }
            protection.take_profit = None;
            placed = self.exchange().protect(keys, &protection).await;
        }
        for (order, said) in [(stop, placed.stop_loss), (profit, placed.take_profit)] {
            let Some(order) = order else {
                continue;
            };
            let said = said.unwrap_or_else(|| {
                Err(ExchangeError::InvalidResponse(
                    "no answer for the order".to_owned(),
                ))
            });
            let said = match self.noted(said) {
                // EXC-005: the exchange is asked what became of it.
                Err(error) if error.outcome_unknown() => {
                    let asked = self.exchange().order(keys, &self.reference(&order)).await;
                    match self.noted(asked) {
                        Ok(Some(held)) => Ok(held),
                        // It stays pending, and the next pass asks again.
                        Ok(None) | Err(_) => continue,
                    }
                }
                said => said,
            };
            match said {
                Ok(held) => {
                    self.write(keys, &order, held, now).await?;
                }
                Err(error) => {
                    ledger::reject(self.db(), &order, now).await?;
                    let (user, agent, kind) = (order.user_id, order.agent_id, order.kind.name());
                    tracing::warn!(user, agent, kind, %error, "a protective order was not placed");
                }
            }
        }
        Ok(())
    }

    /// Places what is missing of the protective orders of `position`
    /// (RSK-004, REL-002).
    ///
    /// A stop-loss that does not rest is placed, whenever this is asked. A
    /// take-profit that is missing beside a resting stop-loss is placed
    /// only when `thorough`, and only on Futures: on Spot the two are one
    /// list, and the stop-loss would have to leave the book for it.
    async fn protect_missing(
        &self,
        position: &trade::Model,
        thorough: bool,
        decision_id: Option<i64>,
        since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        let Some(stop_loss) = position.stop_loss else {
            return Ok(());
        };
        let orders = ledger::orders_of(self.db(), position.id).await?;
        let left = ledger::remaining(position, &orders);
        let exits = || {
            orders
                .iter()
                .filter(|order| ledger::is_exit(order, position))
        };
        // What a close has sold, or is selling, needs no protection.
        let closing = exits().any(|order| !order.kind.protects() && order.state.is_open());
        if left <= Decimal::ZERO || closing {
            return Ok(());
        }
        let open = |kind: Kind| exits().find(|order| order.kind == kind && order.state.is_open());
        let (stop, profit) = (open(Kind::StopLoss), open(Kind::TakeProfit));
        let no_stop = stop.is_none();
        let no_profit = position.take_profit.is_some() && profit.is_none();
        let levels = if self.futures() {
            let stop_loss = no_stop.then_some(stop_loss);
            let take_profit = no_profit && (thorough || no_stop);
            (stop_loss, position.take_profit.filter(|_| take_profit))
        } else if no_stop {
            // What a Spot position sells is locked by its protective orders.
            if let Some(profit) = profit {
                self.cancel(profit, now).await?;
            }
            (Some(stop_loss), position.take_profit)
        } else {
            (None, None)
        };
        if levels == (None, None) {
            return Ok(());
        }
        self.protect(position, left, levels, decision_id, since, now)
            .await
    }

    /// Looks after the position of the agent: places what is missing of
    /// its protective orders, and closes it if it has had no stop-loss
    /// resting for longer than `risk.stop_loss_deadline_seconds` (RSK-004).
    /// If it cannot be closed either, the agent enters Error and its user
    /// is told.
    pub async fn watch(&self, thorough: bool, now: DateTime<Utc>) -> Result<(), Error> {
        let Some(mut position) = ledger::position(self.db(), self.agent.id).await? else {
            return Ok(());
        };
        let orders = ledger::orders_of(self.db(), position.id).await?;
        let closing = orders.iter().any(|order| {
            ledger::is_exit(order, &position) && !order.kind.protects() && order.state.is_open()
        });
        // A close that did not go through closes nothing.
        if position.exit_reason.is_some() && !closing {
            position = ledger::closing(self.db(), &position, None).await?;
        }
        let (user, agent) = (self.agent.user_id, self.agent.id);
        // The deadline holds whether or not the orders could be placed.
        let placed = self.protect_missing(&position, thorough, None, now, now);
        if let Err(error) = placed.await {
            tracing::warn!(user, agent, trade = position.id, %error, "the protective orders of a position are not placed yet");
        }
        let orders = ledger::orders_of(self.db(), position.id).await?;
        let limits = &self.state.settings.risk;
        if !risk::execution::stop_loss_overdue(&position, &orders, now, limits) {
            return Ok(());
        }
        tracing::warn!(
            user,
            agent,
            trade = position.id,
            "no stop-loss rests in time: the position is closed"
        );
        let failed = match self.close(ExitReason::Safeguard, None, now).await? {
            Closing::Closed | Closing::OnItsWay | Closing::NoPosition => return Ok(()),
            Closing::Refused(why) => why,
            Closing::Unavailable => "the exchange could not be asked".to_owned(),
        };
        // The close placed what it could of the protective orders again: a
        // stop-loss that rests now protects the position after all.
        let orders = ledger::orders_of(self.db(), position.id).await?;
        if !risk::execution::stop_loss_overdue(&position, &orders, now, limits) {
            tracing::warn!(
                user,
                agent,
                trade = position.id,
                failed,
                "the position could not be closed, and its stop-loss rests again"
            );
            return Ok(());
        }
        tracing::error!(
            user,
            agent,
            trade = position.id,
            failed,
            "a position without a stop-loss could not be closed"
        );
        let why = "its position has no stop-loss on the exchange, and could not be closed \
                   either. Close it on Binance yourself, then start the agent again";
        agents::enter_error(self.state, self.agent, "unprotected_position", why, now).await?;
        Ok(())
    }

    /// Brings the records of the agent in line with its venue (EXC-007):
    /// every open order with its state and its fills, and what follows from
    /// them for its position. Returns what changed, and what nothing that
    /// the service did explains (EXC-008).
    pub async fn follow(&self, now: DateTime<Utc>) -> Result<Followed, Error> {
        let (mut changed, complete) = self.read(now).await?;
        self.after(now).await?;
        let mut differences = Vec::new();
        // While a fill is not accounted for, what it explains is not known.
        if complete && self.is_live() {
            let mut unexplained = self.unexplained().await?;
            if !unexplained.is_empty() {
                // The order that explains it may have been filled since it
                // was read: an exit takes the other with it.
                let (again, _) = self.read(now).await?;
                self.after(now).await?;
                changed |= again;
                unexplained = self.unexplained().await?;
            }
            for (order, difference) in unexplained {
                ledger::external(self.db(), &order, now).await?;
                differences.push(difference);
                changed = true;
            }
        }
        Ok(Followed {
            changed,
            differences,
        })
    }

    /// The orders of the agent that ended without the service asking for
    /// it, and that nothing explains: a protective order of the open
    /// position, or a limit entry (EXC-008).
    async fn unexplained(&self) -> Result<Vec<(order::Model, Difference)>, Error> {
        let position = ledger::position(self.db(), self.agent.id).await?;
        let ended = order::Entity::find()
            .filter(order::Column::AgentId.eq(self.agent.id))
            .filter(order::Column::State.is_in([State::Canceled, State::Expired]))
            .filter(order::Column::External.eq(false))
            .filter(order::Column::CancelRequestedAt.is_null())
            .all(self.db())
            .await?;
        let mut found = Vec::new();
        for order in ended {
            let of_position = position
                .as_ref()
                .is_some_and(|position| ledger::is_exit(&order, position));
            let difference = if order.kind.protects() && of_position {
                Difference::ProtectionGone(order.kind)
            } else if order.kind == Kind::Limit && order.state == State::Canceled {
                Difference::EntryCancelled
            } else {
                continue;
            };
            found.push((order, difference));
        }
        Ok(found)
    }

    /// Cancels the orders that rest on the pair though the records hold them
    /// as ended (EXC-007). Returns whether none of them rests on.
    ///
    /// The records end an order on the word of the exchange, and the
    /// exchange has been wrong about it: it says of an order that rests
    /// that it knows none. What rests on with nobody watching it would
    /// close a later position at a level that is not its own, and on
    /// Futures the exchange sets no margin for a pair while it rests.
    ///
    /// They are the orders of the agent's owner by their client
    /// identifiers, whichever agent placed them. An order that the records
    /// do not hold is not the service's, and is left alone.
    pub async fn sweep(&self) -> Result<bool, Error> {
        let Some(keys) = self.keys else {
            return Ok(true);
        };
        let (market, pair) = (self.agent.market_type, self.agent.pair.as_str());
        let resting = self.exchange().resting(keys, market, pair).await;
        let resting = self.noted(resting).map_err(Error::Exchange)?;
        if resting.is_empty() {
            return Ok(true);
        }
        let ended = order::Entity::owned_by(self.agent.user_id)
            .filter(order::Column::ClientOrderId.is_in(resting))
            .filter(order::Column::State.is_not_in(State::OPEN))
            .all(self.db())
            .await?;
        let mut swept = true;
        for order in ended {
            let (user, agent, id) = (order.user_id, order.agent_id, order.id);
            let asked = self.exchange().cancel(keys, &self.reference(&order)).await;
            match self.noted(asked) {
                Ok(Some(held)) if held.state.is_open() => {
                    swept = false;
                    tracing::warn!(
                        user,
                        agent,
                        order = id,
                        "an order that the records hold as ended rests on the exchange, and is not cancelled yet"
                    );
                }
                Ok(_) => {
                    tracing::warn!(
                        user,
                        agent,
                        order = id,
                        "an order that the records hold as ended rested on the exchange, and is cancelled"
                    );
                }
                Err(error) => {
                    swept = false;
                    tracing::warn!(user, agent, order = id, %error, "an order that the records hold as ended rests on the exchange, and could not be cancelled");
                }
            }
        }
        Ok(swept)
    }

    /// Cancels the entries of the agent that still rest: a limit entry
    /// belongs to the candle that it was decided at. What it has filled
    /// stays, as a position.
    pub async fn cancel_entries(&self, now: DateTime<Utc>) -> Result<(), Error> {
        self.cancel_entries_that(|_| true, now).await
    }

    /// Cancels the limit entries of the agent, as the service stops
    /// (REL-002): what rests is not left to fill with nobody there to
    /// protect it. What an entry has filled stays, as a position.
    ///
    /// A market entry does not rest. One whose answer was lost is left as
    /// it is recorded, on its way: the next start asks after it (EXC-005).
    pub async fn cancel_resting_entries(&self, now: DateTime<Utc>) -> Result<(), Error> {
        let rests = |order: &order::Model| order.kind == Kind::Limit;
        self.cancel_entries_that(rests, now).await
    }

    /// Cancels the entries of the agent whose candle has closed by `now`.
    ///
    /// The cycle of the next candle cancels an entry
    /// ([`Desk::cancel_entries`]). This cancels it where no such cycle
    /// came: the agent was paused, its cycle was skipped, or the service
    /// was down at the close, and a missed cycle is not replayed (REL-001).
    /// What it has filled stays, as a position.
    pub async fn expire_entries(&self, now: DateTime<Utc>) -> Result<(), Error> {
        let timeframe = self.agent.timeframe;
        // An entry is sent within the deadline of its cycle, which is
        // shorter than the candle: the next close after it is the close of
        // the candle that it was decided at.
        let closed = |order: &order::Model| timeframe.next_close(order.created_at) <= now;
        self.cancel_entries_that(closed, now).await
    }

    /// Cancels the entries of the agent that rest or are on their way and
    /// that `due` says yes to, and acts on what they had filled.
    async fn cancel_entries_that(
        &self,
        due: impl Fn(&order::Model) -> bool,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        let mut cancelled = false;
        for order in ledger::open_orders(self.db(), self.agent.id).await? {
            if order.trade_id.is_none() && !order.kind.protects() && due(&order) {
                self.cancel(&order, now).await?;
                cancelled = true;
            }
        }
        if cancelled {
            self.after(now).await?;
        }
        Ok(())
    }

    /// Carries out `plan`, which the three gates passed (DEC-009), for the
    /// decision `decision_id` that was made at the price `decided_at`.
    pub async fn carry_out(
        &self,
        decision_id: i64,
        plan: &Plan,
        decided_at: Decimal,
        now: DateTime<Utc>,
    ) -> Result<Outcome, Error> {
        use crate::db::entity::decision::Action;
        match plan.action {
            Action::OpenLong | Action::OpenShort => {
                self.open(decision_id, plan, decided_at, now).await
            }
            Action::Close => {
                let closing = self.close(ExitReason::Decision, Some(decision_id), now);
                Ok(match closing.await? {
                    Closing::Closed | Closing::OnItsWay => Outcome::Done,
                    Closing::NoPosition => Outcome::NoPosition,
                    Closing::Refused(why) => Outcome::Refused(why),
                    Closing::Unavailable => Outcome::Unavailable,
                })
            }
            Action::Adjust => self.adjust(decision_id, plan, now).await,
            Action::Hold => Ok(Outcome::Done),
        }
    }

    /// Opens the position of `plan`: sends its entry, and protects what it
    /// fills (EXC-004, RSK-004).
    async fn open(
        &self,
        decision_id: i64,
        plan: &Plan,
        decided_at: Decimal,
        now: DateTime<Utc>,
    ) -> Result<Outcome, Error> {
        let (Some(direction), Some(size)) = (plan.direction, plan.size.as_ref()) else {
            return Err(Error::Internal("a plan to open has no size".to_owned()));
        };
        // An agent holds one position at most, and one entry at a time.
        if ledger::position(self.db(), self.agent.id).await?.is_some() {
            return Ok(Outcome::PositionOpen);
        }
        let resting = ledger::open_orders(self.db(), self.agent.id).await?;
        if !resting.is_empty() {
            return Ok(Outcome::Unavailable);
        }
        let (market, pair) = (self.agent.market_type, self.agent.pair.as_str());
        let at_limit = plan.entry_at_limit == Some(true);
        if !at_limit {
            // RSK-007: the plan was sized and judged at the decision price.
            let Ok(price) = self.exchange().price(market, pair).await else {
                return Ok(Outcome::Unavailable);
            };
            if risk::execution::entry_abandoned(decided_at, price, &self.state.settings.risk) {
                return Ok(Outcome::PriceMoved);
            }
        }
        // EXC-007: nothing rests on the pair that the records hold as ended.
        // It would close the position at a level that is not its own.
        match self.sweep().await {
            Ok(true) => {}
            Ok(false) | Err(Error::Exchange(_)) => return Ok(Outcome::Unavailable),
            Err(error) => return Err(error),
        }
        if let Some(keys) = self.keys
            && self.futures()
        {
            // EXC-006: one-way mode, or no order. The service reads the
            // mode and does not change it.
            match self.noted(self.exchange().one_way_mode(keys).await) {
                Ok(true) => {}
                Ok(false) => {
                    credentials::found_hedge_mode(self.state, self.agent.user_id, now).await?;
                    let why = "the Futures account is in hedge mode, not in one-way mode";
                    return Ok(Outcome::Refused(why.to_owned()));
                }
                Err(_) => return Ok(Outcome::Unavailable),
            }
            // EXC-006, RSK-005: isolated margin, and the leverage that the
            // position was sized with.
            let prepared = self.exchange().prepare_futures(keys, pair, size.leverage);
            match self.noted(prepared.await) {
                Ok(()) => {}
                Err(ExchangeError::Refused(why)) => return Ok(Outcome::Refused(why)),
                Err(_) => return Ok(Outcome::Unavailable),
            }
        }
        let entry = Draft {
            decision_id: Some(decision_id),
            trade_id: None,
            side: direction.entry_side(),
            kind: if at_limit { Kind::Limit } else { Kind::Market },
            quantity: size.quantity,
            price: plan.entry_price.filter(|_| at_limit),
            stop_price: None,
            reduce_only: false,
            stop_loss: plan.stop_loss,
            take_profit: plan.take_profit,
        };
        // REL-003: recorded, then sent.
        let entry = ledger::draft(self.db(), self.agent, entry, now).await?;
        let sent = self.send(&entry, now).await?;
        self.after(now).await?;
        Ok(match sent {
            Sent::Taken | Sent::Unknown => Outcome::Done,
            Sent::Refused(why) => Outcome::Refused(why),
            Sent::Unavailable => Outcome::Unavailable,
        })
    }

    /// Closes the position of the agent at the market, because of `reason`
    /// (EXC-004, AGT-008).
    ///
    /// On Futures the close can only reduce the position, and the
    /// protective orders are cancelled when it is filled. On Spot they lock
    /// what the close sells, so they are cancelled first, and placed again
    /// if the close does not go through.
    pub async fn close(
        &self,
        reason: ExitReason,
        decision_id: Option<i64>,
        now: DateTime<Utc>,
    ) -> Result<Closing, Error> {
        let Some(position) = ledger::position(self.db(), self.agent.id).await? else {
            return Ok(Closing::NoPosition);
        };
        let orders = ledger::orders_of(self.db(), position.id).await?;
        let exits = || {
            let exits = orders.iter();
            exits.filter(|order| ledger::is_exit(order, &position) && order.state.is_open())
        };
        if exits().any(|order| !order.kind.protects()) {
            return Ok(Closing::OnItsWay);
        }
        let mut position = ledger::closing(self.db(), &position, Some(reason)).await?;
        if !self.futures() {
            for order in exits() {
                if let Err(error) = self.cancel(order, now).await {
                    let (user, agent) = (self.agent.user_id, self.agent.id);
                    tracing::warn!(user, agent, %error, "a protective order could not be cancelled to close");
                    self.keep_open(now).await?;
                    return Ok(Closing::Unavailable);
                }
            }
            // One of them may have been filled before it was cancelled.
            self.after(now).await?;
            position = match ledger::position(self.db(), self.agent.id).await? {
                Some(position) => position,
                None => return Ok(Closing::Closed),
            };
        }
        let orders = ledger::orders_of(self.db(), position.id).await?;
        let left = ledger::remaining(&position, &orders);
        let close = Draft {
            decision_id,
            trade_id: Some(position.id),
            side: position.direction.entry_side().opposite(),
            kind: Kind::Market,
            quantity: ledger::sellable(left, self.listing),
            price: None,
            stop_price: None,
            reduce_only: self.futures(),
            stop_loss: None,
            take_profit: None,
        };
        let close = ledger::draft(self.db(), self.agent, close, now).await?;
        let sent = self.send(&close, now).await?;
        self.after(now).await?;
        let failed = match sent {
            Sent::Taken | Sent::Unknown => {
                let held = ledger::position(self.db(), self.agent.id).await?;
                return Ok(match held {
                    None => Closing::Closed,
                    Some(_) => Closing::OnItsWay,
                });
            }
            Sent::Refused(why) => Closing::Refused(why),
            Sent::Unavailable => Closing::Unavailable,
        };
        self.keep_open(now).await?;
        Ok(failed)
    }

    /// After a close that did not go through: nothing closes the position,
    /// and its protective orders rest again.
    async fn keep_open(&self, now: DateTime<Utc>) -> Result<(), Error> {
        let Some(position) = ledger::position(self.db(), self.agent.id).await? else {
            return Ok(());
        };
        let position = ledger::closing(self.db(), &position, None).await?;
        if let Err(error) = self.protect_missing(&position, true, None, now, now).await {
            let (user, agent) = (self.agent.user_id, self.agent.id);
            tracing::warn!(user, agent, %error, "the protective orders are not placed again yet");
        }
        Ok(())
    }

    /// Moves the protective orders of the position to the levels of `plan`
    /// (DEC-007). A level that the plan does not name stays. A level that
    /// is moved is recorded as a change, with the cycle that decided it
    /// (SLX-001, TPX-001).
    ///
    /// On Futures the new order is placed before the one it replaces is
    /// cancelled, so that the position is never without. On Spot the two
    /// lock what the position sells, so they are cancelled first. An order
    /// that the exchange declines leaves the level as it was.
    async fn adjust(
        &self,
        decision_id: i64,
        plan: &Plan,
        now: DateTime<Utc>,
    ) -> Result<Outcome, Error> {
        let Some(position) = ledger::position(self.db(), self.agent.id).await? else {
            return Ok(Outcome::NoPosition);
        };
        let before = (position.stop_loss, position.take_profit);
        let wanted = (plan.stop_loss.or(before.0), plan.take_profit.or(before.1));
        if wanted == before {
            return Ok(Outcome::Done);
        }
        let orders = ledger::orders_of(self.db(), position.id).await?;
        let old: Vec<&order::Model> = orders
            .iter()
            .filter(|order| ledger::is_exit(order, &position) && order.state.is_open())
            .collect();
        if old.iter().any(|order| !order.kind.protects()) {
            // A close is on its way.
            return Ok(Outcome::Unavailable);
        }
        let left = ledger::remaining(&position, &orders);
        let decision = Some(decision_id);
        let rests = async |kind: Kind, trigger: Option<Decimal>| -> Result<bool, Error> {
            let orders = ledger::orders_of(self.db(), position.id).await?;
            Ok(orders.iter().any(|order| {
                order.kind == kind
                    && order.stop_price == trigger
                    && matches!(order.state, State::New | State::PartiallyFilled)
            }))
        };

        if !self.futures() {
            for order in &old {
                if self.cancel(order, now).await.is_err() {
                    self.protect_missing(&position, true, None, now, now)
                        .await?;
                    return Ok(Outcome::Unavailable);
                }
            }
            self.after(now).await?;
            let Some(position) = ledger::position(self.db(), self.agent.id).await? else {
                return Ok(Outcome::NoPosition);
            };
            // SLX-001: each level that moves, with its change.
            let position = ledger::levels(self.db(), &position, wanted, decision_id, now).await?;
            self.protect(&position, left, wanted, decision, now, now)
                .await?;
            if rests(Kind::StopLoss, wanted.0).await? {
                return Ok(Outcome::Done);
            }
            // Declined: the levels are as they were, and rest again.
            for order in ledger::open_orders(self.db(), self.agent.id).await? {
                self.cancel(&order, now).await?;
            }
            let position = ledger::levels_back(self.db(), &position, before, decision_id).await?;
            self.protect_missing(&position, true, None, now, now)
                .await?;
            let why = "the exchange did not take the new protective orders";
            return Ok(Outcome::Refused(why.to_owned()));
        }

        let moved = (wanted.0 != before.0, wanted.1 != before.1);
        let new = (wanted.0.filter(|_| moved.0), wanted.1.filter(|_| moved.1));
        self.protect(&position, left, new, decision, now, now)
            .await?;
        let placed = (
            !moved.0 || rests(Kind::StopLoss, wanted.0).await?,
            !moved.1 || rests(Kind::TakeProfit, wanted.1).await?,
        );
        let kept = (
            if placed.0 { wanted.0 } else { before.0 },
            if placed.1 { wanted.1 } else { before.1 },
        );
        // SLX-001: each level whose new order rests, with its change.
        ledger::levels(self.db(), &position, kept, decision_id, now).await?;
        let old: Vec<i64> = old.iter().map(|order| order.id).collect();
        for order in ledger::open_orders(self.db(), self.agent.id).await? {
            let replaced = match order.kind {
                Kind::StopLoss => moved.0 && placed.0,
                Kind::TakeProfit => moved.1 && placed.1,
                Kind::Market | Kind::Limit => continue,
            };
            // The order that was replaced, and a new one that did not come
            // to rest, such as one whose answer was lost.
            let stale = if old.contains(&order.id) {
                replaced
            } else {
                order.state == State::Pending
            };
            if stale && let Err(error) = self.cancel(&order, now).await {
                let (user, agent) = (self.agent.user_id, self.agent.id);
                tracing::warn!(user, agent, order = order.id, %error, "a replaced protective order is not cancelled yet");
            }
        }
        Ok(if placed == (true, true) {
            Outcome::Done
        } else {
            let why = "the exchange did not take the new protective orders";
            Outcome::Refused(why.to_owned())
        })
    }

    /// What the account of the agent's owner holds of the pair (EXC-007).
    pub async fn holding(&self) -> Result<Option<crate::exchange::Holding>, Error> {
        let Some(keys) = self.keys else {
            return Ok(None);
        };
        let (market, pair) = (self.agent.market_type, self.agent.pair.as_str());
        let base = self.listing.base_asset.as_str();
        let read = self.exchange().holding(keys, market, pair, base).await;
        Ok(Some(self.noted(read).map_err(Error::Exchange)?))
    }

    /// The latest price of the pair.
    pub async fn price(&self) -> Result<Decimal, Error> {
        let (market, pair) = (self.agent.market_type, self.agent.pair.as_str());
        let read = self.exchange().price(market, pair).await;
        read.map_err(Error::Exchange)
    }
}
