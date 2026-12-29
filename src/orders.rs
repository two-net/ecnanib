//! Orders (EXC-002 to EXC-012): from a plan that the three gates passed to
//! orders, fills and trades, in Paper mode and in Live mode.
//!
//! The rules, which `decisions` and `web::agents` call. Nothing here knows
//! about a request, and nothing here names a path of Binance: the exchange
//! is asked through [`crate::exchange::Exchange`].
//!
//! - **One ledger, two venues.** A Live order goes to the exchange with the
//!   key of the agent's owner (EXC-002). A Paper order is filled inside the
//!   service from public market data, with the fees of the configuration
//!   file, `paper.slippage_percent` and the published funding rates, and
//!   reaches nothing that takes a key (EXC-011). Everything else is the
//!   same code.
//! - **Recorded, then sent.** An order is stored as pending under a client
//!   identifier of its own before it is sent (EXC-005, REL-003). If the
//!   answer is lost, the exchange is asked for the order by that
//!   identifier. A limit order that it does not know is sent once more
//!   under the same identifier. A market order is not sent again: it stays
//!   pending and is asked after, and is recorded as never arrived when the
//!   exchange still knows none after half a minute.
//! - **Formed to the rules.** Quantities and prices are on the steps of the
//!   pair when the plan is made ([`forming`], EXC-003).
//! - **Protected.** As soon as an entry has filled anything, the position
//!   gets its stop-loss and its take-profit, resting on the exchange
//!   (RSK-004, REL-002): one list on Spot, two orders that can only reduce
//!   the position on Futures (EXC-004). A limit entry that is filled in
//!   part is cancelled for the rest. A stop-loss that does not rest is
//!   placed again at every pass, and after
//!   `risk.stop_loss_deadline_seconds` without one the position is closed.
//!   If it cannot be closed either, the agent enters Error.
//! - **Every move is on record.** A cycle that adjusts the protective
//!   orders moves the level on the trade and records the move as a
//!   protective order change, in one transaction: the old and the new
//!   price, the time, and the models that proposed and approved it
//!   (SLX-001, SLX-002, TPX-001). A move that the exchange declines is no
//!   change. An order that is placed again rests at the price it had.
//! - **An entry lasts one candle.** A limit entry belongs to the candle
//!   that it was decided at. The cycle of the next candle cancels it, and
//!   so does the follow loop where no such cycle came: the agent was
//!   paused, its cycle was skipped, or the service was down at the close
//!   (REL-001). What it has filled stays, as a position.
//! - **Nothing rests unwatched.** An entry gets its protective orders when
//!   the service sees it fill. So when the service stops, it cancels every
//!   limit entry that still rests ([`at_stop`], REL-002, REL-003): what is
//!   left on the exchange then is positions under their protective orders,
//!   which need no service.
//! - **Followed.** [`run`] reads the open Live orders every
//!   `exchange.binance.follow_interval_seconds`, with their fills and fees
//!   (EXC-007, EXC-010), and checks the resting Paper orders once a minute
//!   against every 1-minute candle since they were last checked, also the
//!   candles that closed while the service was down.
//! - **Reconciled.** At start-up, before any new order of an agent, and
//!   every `exchange.binance.reconcile_interval_seconds`, the records are
//!   compared with the account ([`reconcile`], REL-001). Whatever is done
//!   for a Live agent first after a start, a pass of the follow loop, its
//!   cycle or a close that its user asks for, reads the account before it
//!   sends anything ([`in_line`]). What the agent's
//!   own orders do not explain is recorded as external, the records are
//!   brought in line, the user is notified and the agent is paused
//!   (EXC-007, EXC-008). A position on the pair that its orders do not
//!   explain cannot be brought in line from here: while it stands, the
//!   agent opens nothing.
//! - **Not gone on the first word.** Where it is asked for an order, the
//!   exchange may not know yet what it took a moment ago. For half a minute
//!   after it took an order, its word that it knows none is not taken, and
//!   the order is asked after again (EXC-007): or a stop-loss that the
//!   service has just moved would be recorded as cancelled outside it
//!   (EXC-008), and placed a second time. An order that was ended on the
//!   exchange is known there as ended, and is told at once.
//! - **Nothing rests against the records.** The exchange may say of an
//!   order that rests that it knows none. An order that the records hold as
//!   ended and that rests all the same is cancelled, at every
//!   reconciliation and before every entry (EXC-007): it would close a
//!   later position at a level that is not its own.
//! - **Nothing new during an outage.** [`outage`] knows whether each market
//!   is open, and the Risk Guard opens no position on one that is not
//!   (EXC-012).
//!
//! **What comes of a plan**, as the decision record tells it:
//!
//! | Outcome | Reason of the cycle |
//! |---|---|
//! | Its orders are with the venue | `approved` |
//! | The price moved too far for a market entry (RSK-007) | `price_moved` |
//! | The exchange could not be asked | `exchange_unavailable` |
//! | The exchange declined the order | `order_refused` |
//! | The records could not be reconciled first (REL-001) | `not_reconciled` |
//! | The agent was paused or stopped while the cycle ran | `not_running` |
//! | The position changed while the cycle ran | `does_not_apply` |
//!
//! One agent's orders are worked on by one task at a time: a cycle, the
//! follow loop and a close that its user asks for wait for each other.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    prelude::Decimal,
};
use serde_json::json;
use tokio::{sync::OwnedMutexGuard, task::JoinSet, time::MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use crate::{
    AppState,
    accounts::suspension,
    agents, audit, credentials,
    db::entity::{Owned, agent, order, trade},
    exchange::{Exchange, ExchangeError, Listing, MarketType},
    health::Job,
    risk::Plan,
};

mod desk;
pub mod forming;
mod ledger;
pub mod outage;
pub mod paper;
mod reconcile;

pub use desk::{Closing, Outcome};
pub use ledger::{is_exit, remaining};

/// How long what the exchange lists of a pair is used outside a decision
/// cycle before it is read again. A cycle reads it anew.
const LISTED_FOR: Duration = Duration::from_secs(300);

/// How long a page waits at most for what the exchange lists of a pair.
const PAGE_WAITS: Duration = Duration::from_millis(400);

/// How many agents the follow loop attends to at a time.
const AT_ONCE: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Database(#[from] DbErr),
    #[error("exchange: {0}")]
    Exchange(ExchangeError),
    #[error("no valid Binance key is stored")]
    NoKey,
    #[error("credential: {0}")]
    Credential(#[from] credentials::Error),
    #[error("agent: {0}")]
    Agent(#[from] agents::Error),
    #[error("the exchange lists no such pair")]
    NotListed,
    #[error("the orders kept changing while the account was read")]
    Unsettled,
    #[error("{0}")]
    Internal(String),
}

/// What the orders of every agent share. One for the whole service.
#[derive(Default)]
pub struct Trading {
    /// One task at a time works on the orders of an agent.
    turns: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
    /// The Live agents whose records were compared with their account
    /// since the service started (REL-001), each with whether the two were
    /// in line then.
    reconciled: Mutex<HashMap<i64, bool>>,
    /// What each agent's user was told that could not be brought in line,
    /// so that it is told once.
    told: Mutex<HashMap<i64, String>>,
    /// What the exchange lists of a pair, and when that was read.
    listings: Mutex<HashMap<(MarketType, String), (Instant, Listing)>>,
    markets: outage::Markets,
}

fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Trading {
    /// Whether `market` is open, as far as the service knows: not down, and
    /// not under maintenance (EXC-012).
    pub fn is_open(&self, market: MarketType) -> bool {
        self.markets.is_open(market)
    }

    pub(crate) fn markets(&self) -> &outage::Markets {
        &self.markets
    }

    /// Waits for the turn to work on the orders of the agent `agent_id`,
    /// which lasts until what is returned is dropped.
    async fn turn(&self, agent_id: i64) -> OwnedMutexGuard<()> {
        let turn = held(&self.turns).entry(agent_id).or_default().clone();
        turn.lock_owned().await
    }

    /// Whether the records of the agent were found in line with its
    /// account, the last time the two were compared since the service
    /// started.
    fn is_reconciled(&self, agent_id: i64) -> bool {
        held(&self.reconciled).get(&agent_id) == Some(&true)
    }

    /// Whether the account of the agent was read since the service
    /// started, whatever was found: before that, nothing is sent for the
    /// agent (REL-001).
    fn was_read(&self, agent_id: i64) -> bool {
        held(&self.reconciled).contains_key(&agent_id)
    }

    /// Notes that the records of the agent were compared with its account,
    /// and whether they are in line with it.
    fn reconciled(&self, agent_id: i64, in_line: bool) {
        held(&self.reconciled).insert(agent_id, in_line);
    }

    fn was_told(&self, agent_id: i64, what: &str) -> bool {
        held(&self.told)
            .get(&agent_id)
            .is_some_and(|told| told == what)
    }

    fn tell(&self, agent_id: i64, what: String) {
        held(&self.told).insert(agent_id, what);
    }

    fn forget(&self, agent_id: i64) {
        held(&self.told).remove(&agent_id);
    }

    /// What the exchange lists of `pair` on `market`, for work outside a
    /// decision cycle: read at most every [`LISTED_FOR`]. While the
    /// exchange cannot be asked, what it listed last.
    async fn listing(
        &self,
        exchange: &dyn Exchange,
        market: MarketType,
        pair: &str,
    ) -> Result<Listing, Error> {
        let key = (market, pair.to_owned());
        let known = held(&self.listings).get(&key).cloned();
        if let Some((read, listing)) = &known
            && read.elapsed() < LISTED_FOR
        {
            return Ok(listing.clone());
        }
        match exchange.listing(market, pair).await {
            Ok(Some(listing)) => {
                held(&self.listings).insert(key, (Instant::now(), listing.clone()));
                Ok(listing)
            }
            Ok(None) => Err(Error::NotListed),
            Err(error) => match known {
                Some((_, listing)) => Ok(listing),
                None => Err(Error::Exchange(error)),
            },
        }
    }

    /// Takes in what a decision cycle read of the pair.
    fn listed(&self, market: MarketType, pair: &str, listing: &Listing) {
        let key = (market, pair.to_owned());
        held(&self.listings).insert(key, (Instant::now(), listing.clone()));
    }
}

/// Whether the agent at `desk` trades on an account that was not read since
/// the service started.
fn unread(desk: &desk::Desk<'_>) -> bool {
    desk.is_live() && !desk.state.orders.was_read(desk.agent.id)
}

/// Brings the records of the agent at `desk` in line with its venue, before
/// anything else is done for it. Returns whether it found what the agent's
/// own orders do not explain.
///
/// REL-001: a Live agent whose account was not read since the service
/// started is reconciled, whatever is to be done for it, so that no order
/// of it is sent before. Otherwise its orders are followed, or it is
/// reconciled because the pass is `thorough`.
///
/// Then an entry whose candle has closed is cancelled: the cycle that would
/// have cancelled it did not come, and a missed cycle is not replayed
/// (REL-001).
async fn in_line(desk: &desk::Desk<'_>, thorough: bool, now: DateTime<Utc>) -> Result<bool, Error> {
    let found = if thorough || unread(desk) {
        reconcile::reconcile(desk, now).await?
    } else {
        let followed = desk.follow(now).await?;
        reconcile::report(desk, &followed.differences, now).await?;
        !followed.differences.is_empty()
    };
    desk.expire_entries(now).await?;
    Ok(found)
}

/// Brings the records of `agent` in line with its venue before its cycle
/// decides, so that the cycle sees the position as it is (DEC-002), and
/// cancels a limit entry that still rests from an earlier candle. What it
/// has filled stays, as a position.
pub async fn before_cycle(
    state: &AppState,
    agent: &agent::Model,
    listing: &Listing,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let trading = &state.orders;
    trading.listed(agent.market_type, &agent.pair, listing);
    let _turn = trading.turn(agent.id).await;
    let work = async |desk: &desk::Desk<'_>| {
        in_line(desk, false, now).await?;
        desk.cancel_entries(now).await?;
        desk.watch(false, now).await
    };
    desk::at_desk(state, agent, listing, now, work).await
}

/// Carries out `plan`, which the Strategist proposed, the Risk Reviewer
/// approved and the Risk Guard passed (DEC-009), for the decision
/// `decision_id` of `agent`, made at the price `decided_at`.
///
/// REL-001: a Live agent whose records were not reconciled with the
/// exchange since the service started is reconciled first. If that fails,
/// or finds a difference, no position is opened.
pub async fn carry_out(
    state: &AppState,
    agent: &agent::Model,
    listing: &Listing,
    decision_id: i64,
    plan: &Plan,
    decided_at: Decimal,
    now: DateTime<Utc>,
) -> Outcome {
    let trading = &state.orders;
    let _turn = trading.turn(agent.id).await;
    let unreconciled = agent.mode == agent::Mode::Live && !trading.is_reconciled(agent.id);
    let work = async |desk: &desk::Desk<'_>| {
        let found = in_line(desk, unreconciled, now).await?;
        // A difference pauses the agent (EXC-007): it opens nothing now. A
        // position is still closed or adjusted, as decided.
        let opens = plan.direction.is_some() && plan.size.is_some();
        if opens && found {
            return Ok(Outcome::NotReconciled);
        }
        // An agent that was paused or stopped while its cycle ran opens
        // nothing either (AGT-004, RSK-006).
        let now_is = agent::Entity::find_by_id(agent.id).one(&state.db).await?;
        if opens && now_is.is_none_or(|agent| agent.state != agent::State::Running) {
            return Ok(Outcome::NotRunning);
        }
        desk.carry_out(decision_id, plan, decided_at, now).await
    };
    match desk::at_desk(state, agent, listing, now, work).await {
        Ok(outcome) => outcome,
        Err(error) => {
            let (user, agent) = (agent.user_id, agent.id);
            tracing::warn!(user, agent, %error, "a plan could not be carried out");
            if unreconciled && !trading.is_reconciled(agent) {
                Outcome::NotReconciled
            } else {
                Outcome::Unavailable
            }
        }
    }
}

/// Closes the position of the agent `agent_id` of the user `user_id` at
/// once, at the market, because its user asks for it (AGT-008). The agent
/// stays in the state it is in.
pub async fn close_position(
    state: &AppState,
    user_id: i64,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<Closing, Error> {
    let agent = agent::Entity::owned_by(user_id)
        .filter(agent::Column::Id.eq(agent_id))
        .one(&state.db)
        .await?
        .ok_or(agents::Error::Refused(agents::Refusal::NoAgent))?;
    // SEC-009: what a person does to a position by hand is in the audit
    // trail before anything is done. Where the trail cannot be written,
    // nothing is sent.
    let details = json!({ "user": user_id, "agent": agent_id });
    let requested = "position_close_requested";
    audit::record(&state.db, Some(user_id), requested, Some(details), now).await?;

    let closing = close_now(state, &agent, now).await;
    let outcome = match &closing {
        Ok(Closing::Closed) => "closed",
        Ok(Closing::OnItsWay) => "on_its_way",
        Ok(Closing::NoPosition) => "no_position",
        Ok(Closing::Refused(_)) => "refused",
        Ok(Closing::Unavailable) => "unavailable",
        // It is not known what became of the position: the next
        // reconciliation finds out (EXC-007).
        Err(_) => "failed",
    };
    let details = json!({ "user": user_id, "agent": agent_id, "outcome": outcome });
    // What became of the request. The position is as it is whether this is
    // written or not, so the answer is not changed by it: the request is in
    // the trail already.
    let ended = audit::record(
        &state.db,
        Some(user_id),
        "position_close_ended",
        Some(details),
        now,
    );
    if let Err(error) = ended.await {
        tracing::error!(
            user = user_id,
            agent = agent_id,
            outcome,
            %error,
            "what became of a request to close a position is not in the audit trail"
        );
    }
    closing
}

/// Closes the position of `agent` at the market, as its user asked.
async fn close_now(
    state: &AppState,
    agent: &agent::Model,
    now: DateTime<Utc>,
) -> Result<Closing, Error> {
    let (user, id) = (agent.user_id, agent.id);
    let trading = &state.orders;
    let exchange = state.exchange.as_ref();
    let listing = trading.listing(exchange, agent.market_type, &agent.pair);
    let listing = listing.await?;
    let _turn = trading.turn(agent.id).await;
    let work = async |desk: &desk::Desk<'_>| {
        // What the venue did meanwhile comes first: the position may be
        // closed already.
        if let Err(error) = in_line(desk, false, now).await {
            tracing::warn!(user, agent = id, %error, "the orders could not be followed before a close");
            // REL-001: after a start nothing is sent for an agent before
            // its account was read, a close neither. What the account holds
            // of the position is what the close would sell.
            if unread(desk) {
                return Ok(Closing::Unavailable);
            }
        }
        desk.close(trade::ExitReason::User, None, now).await
    };
    desk::at_desk(state, agent, &listing, now, work).await
}

/// What the exchange lists of `pair` on `market`, for a page: its assets and
/// the steps that its prices are told in. What was read last, however long
/// ago: these do not change while a pair trades. None if it was never read
/// and the exchange does not answer at once: no page waits for that.
pub async fn listing_for_a_page(
    state: &AppState,
    market: MarketType,
    pair: &str,
) -> Option<Listing> {
    let key = (market, pair.to_owned());
    let known = held(&state.orders.listings).get(&key).cloned();
    if let Some((_, listing)) = known {
        return Some(listing);
    }
    if !state.orders.is_open(market) {
        return None;
    }
    let read = state.orders.listing(&*state.exchange, market, pair);
    match tokio::time::timeout(PAGE_WAITS, read).await {
        Ok(Ok(listing)) => Some(listing),
        Ok(Err(error)) => {
            tracing::debug!(%error, pair, "a page is shown without what the exchange lists");
            None
        }
        Err(_) => None,
    }
}

/// The position of the agent `agent_id`, if it holds one.
pub async fn position(
    db: &impl ConnectionTrait,
    agent_id: i64,
) -> Result<Option<trade::Model>, DbErr> {
    ledger::position(db, agent_id).await
}

/// What is left of `position`: its quantity, less what its exits have
/// filled.
pub async fn left(db: &impl ConnectionTrait, position: &trade::Model) -> Result<Decimal, DbErr> {
    let orders = ledger::orders_of(db, position.id).await?;
    Ok(ledger::remaining(position, &orders))
}

/// The orders of the agent `agent_id` that rest or are on their way,
/// oldest first.
pub async fn open_orders(
    db: &impl ConnectionTrait,
    agent_id: i64,
) -> Result<Vec<order::Model>, DbErr> {
    ledger::open_orders(db, agent_id).await
}

/// The last `limit` closed trades of the agent `agent_id`, the newest
/// first.
pub async fn closed_trades(
    db: &impl ConnectionTrait,
    agent_id: i64,
    limit: u64,
) -> Result<Vec<trade::Model>, DbErr> {
    trade::Entity::find()
        .filter(trade::Column::AgentId.eq(agent_id))
        .filter(trade::Column::ClosedAt.is_not_null())
        .order_by_desc(trade::Column::ClosedAt)
        .order_by_desc(trade::Column::Id)
        .limit(limit)
        .all(db)
        .await
}

/// The stop-loss that each of `trades` was opened with, as its entry order
/// asked for it, by the identifier of the trade. The one in force may have
/// been moved since. A trade whose entry holds none is not in it.
pub async fn first_stops(
    db: &impl ConnectionTrait,
    trades: impl IntoIterator<Item = i64>,
) -> Result<HashMap<i64, Decimal>, DbErr> {
    let entries: Vec<(Option<i64>, Option<Decimal>)> = order::Entity::find()
        .select_only()
        .columns([order::Column::TradeId, order::Column::StopLoss])
        .filter(order::Column::TradeId.is_in(trades))
        .filter(order::Column::StopLoss.is_not_null())
        .into_tuple()
        .all(db)
        .await?;
    Ok(entries
        .into_iter()
        .filter_map(|(trade, stop)| trade.zip(stop))
        .collect())
}

/// Follows the orders and positions of every agent until `shutdown`
/// (EXC-007), and watches whether the exchange is open (EXC-012).
///
/// - Every `exchange.binance.follow_interval_seconds`: the open orders of
///   each Live agent, and what follows from them.
/// - Once a minute: the resting orders of each Paper agent, against the
///   1-minute candles since they were last checked (EXC-011).
/// - At the start and every `exchange.binance.reconcile_interval_seconds`:
///   every agent is reconciled with its venue (REL-001).
///
/// A pass that is being made when the service stops is finished for the
/// agents that it is attending to: every order of it is recorded before it
/// is sent (REL-003). Then [`at_stop`] cancels the entries that still rest.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    let settings = &state.settings.exchange.binance;
    let reconcile_every = settings.reconcile_interval;
    let mut follow = tokio::time::interval(settings.follow_interval);
    follow.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut probe = tokio::time::interval(outage::EVERY);
    probe.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut reconcile_due = Instant::now();
    let mut minute = None;
    loop {
        tokio::select! {
            biased;
            () = shutdown.cancelled() => break,
            _ = probe.tick() => outage::probe(&state, Utc::now()).await,
            _ = follow.tick() => {
                let now = Utc::now();
                let thorough = Instant::now() >= reconcile_due;
                let this_minute = paper::minute_of(now);
                let paper = thorough || minute != Some(this_minute);
                pass(&state, thorough, paper, now, &shutdown).await;
                if thorough {
                    reconcile_due = Instant::now() + reconcile_every;
                }
                minute = Some(this_minute);
            }
        }
    }
}

/// One pass over the agents that have something to follow: a position, or
/// an order that may still be filled, whatever state the agent is in.
/// `thorough` reconciles each, and takes in the Live agents that run
/// without either. `paper` takes in the Paper agents.
pub async fn pass(
    state: &AppState,
    thorough: bool,
    paper: bool,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
) {
    // A thorough pass is one of both jobs.
    let jobs = [Some(Job::Orders), thorough.then_some(Job::Reconciliation)];
    let read = async {
        let agents = due(state, thorough, paper).await?;
        let suspended = suspension::suspended(&state.db).await?;
        Ok::<_, DbErr>((agents, suspended))
    };
    let (agents, suspended) = match read.await {
        Ok(read) => read,
        Err(error) => {
            tracing::error!(%error, "reading the agents whose orders are followed");
            for job in jobs.into_iter().flatten() {
                state.work.failed(job, Utc::now());
            }
            return;
        }
    };
    for some in agents.chunks(AT_ONCE) {
        if shutdown.is_cancelled() {
            return;
        }
        let mut attended = JoinSet::new();
        for agent in some {
            let suspended = suspended.contains(&agent.user_id);
            let attending = attend(state.clone(), agent.clone(), thorough, suspended, now);
            attended.spawn(attending);
        }
        while let Some(done) = attended.join_next().await {
            if let Err(error) = done {
                tracing::error!(%error, "following the orders of an agent broke off");
            }
        }
    }
    // What went wrong for one agent is in the log, and in what the agent's
    // user was told.
    for job in jobs.into_iter().flatten() {
        state.work.done(job, Utc::now());
    }
}

/// The agents that a pass attends to.
async fn due(state: &AppState, thorough: bool, paper: bool) -> Result<Vec<agent::Model>, DbErr> {
    let db = &state.db;
    let mut ids: HashSet<i64> = trade::Entity::find()
        .select_only()
        .column(trade::Column::AgentId)
        .filter(trade::Column::ClosedAt.is_null())
        .into_tuple()
        .all(db)
        .await?
        .into_iter()
        .collect();
    let with_orders: Vec<i64> = order::Entity::find()
        .select_only()
        .column(order::Column::AgentId)
        .filter(order::Column::State.is_in(order::State::OPEN))
        .into_tuple()
        .all(db)
        .await?;
    ids.extend(with_orders);
    if thorough {
        // A Live agent that may trade is reconciled though it holds
        // nothing: its account may hold what it does not explain.
        let active = [
            agent::State::Running,
            agent::State::Paused,
            agent::State::Error,
        ];
        let live: Vec<i64> = agent::Entity::find()
            .select_only()
            .column(agent::Column::Id)
            .filter(agent::Column::Mode.eq(agent::Mode::Live))
            .filter(agent::Column::State.is_in(active))
            .filter(agent::Column::ArchivedAt.is_null())
            .into_tuple()
            .all(db)
            .await?;
        ids.extend(live);
    }
    let agents = agent::Entity::find()
        .filter(agent::Column::Id.is_in(ids))
        .order_by_asc(agent::Column::Id)
        .all(db)
        .await?;
    let wanted = |agent: &agent::Model| paper || agent.mode == agent::Mode::Live;
    Ok(agents.into_iter().filter(wanted).collect())
}

/// Follows the orders of one agent, or reconciles it. `suspended` says that
/// its account is suspended.
async fn attend(
    state: AppState,
    agent: agent::Model,
    thorough: bool,
    suspended: bool,
    now: DateTime<Utc>,
) {
    let trading = &state.orders;
    let (user, id, market) = (agent.user_id, agent.id, agent.market_type);
    let exchange = state.exchange.as_ref();
    let listing = match trading.listing(exchange, market, &agent.pair).await {
        Ok(listing) => listing,
        Err(error) => {
            tracing::warn!(user, agent = id, %error, "the trading rules of a pair could not be read");
            return;
        }
    };
    let _turn = trading.turn(agent.id).await;
    let work = async |desk: &desk::Desk<'_>| {
        // REL-001: the first pass after a start reconciles, whichever it is.
        let thorough = thorough || unread(desk);
        in_line(desk, thorough, now).await?;
        // ADM-001: nothing opens for a suspended account. Its agents are
        // paused, so no cycle of theirs cancels a limit entry that still
        // rests: it is cancelled here. What it has filled stays, as a
        // position under its protective orders.
        if suspended {
            desk.cancel_entries(now).await?;
        }
        if thorough {
            return Ok(());
        }
        desk.watch(false, now).await
    };
    match desk::at_desk(&state, &agent, &listing, now, work).await {
        Ok(()) => {}
        // Its owner was told when the key became invalid or was deleted.
        Err(Error::NoKey) => {
            tracing::debug!(
                user,
                agent = id,
                "no valid Binance key to follow the orders with"
            );
        }
        // Told once, by the outage watch.
        Err(Error::Exchange(error)) if !trading.is_open(market) => {
            tracing::debug!(user, agent = id, %error, "the orders are not followed while the exchange is down");
        }
        Err(error) => {
            tracing::warn!(user, agent = id, %error, "the orders of an agent could not be followed");
        }
    }
}

/// What a stop of the service did for the limit entries that rested.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stopped {
    /// How many limit entries rested or were on their way when the service
    /// stopped.
    pub entries: u64,
    /// How many of them still do: they could not be cancelled.
    pub left: u64,
}

/// The limit entries of the agent `agent_id` that rest or are on their way.
async fn resting_entries(
    db: &impl ConnectionTrait,
    agent_id: i64,
) -> Result<Vec<order::Model>, DbErr> {
    let open = ledger::open_orders(db, agent_id).await?;
    let entry = |order: &order::Model| order.trade_id.is_none() && order.kind == order::Kind::Limit;
    Ok(open.into_iter().filter(entry).collect())
}

/// What the service does for the orders when it stops (REL-002, REL-003):
/// it cancels every limit entry that still rests, in Paper and in Live
/// mode.
///
/// A position gets its protective orders when the service sees its entry
/// fill. An entry that rested on while the service is down could fill with
/// nobody to protect it. So none rests on: what an entry has filled by now
/// stays, as a position under its protective orders, and the rest of it is
/// cancelled. What is left on the exchange needs no service (REL-002).
///
/// A market entry does not rest. One whose answer was lost is left as it is
/// recorded, on its way, and the next start asks after it (EXC-005).
///
/// The cycles have ended when this is called, so no entry is sent after it.
/// An entry that cannot be cancelled now, because the exchange cannot be
/// asked, is logged. Its cancellation is recorded, and is asked for again
/// when the service starts.
pub async fn at_stop(state: &AppState, now: DateTime<Utc>) -> Stopped {
    let db = &state.db;
    let read = async {
        let ids: Vec<i64> = order::Entity::find()
            .select_only()
            .column(order::Column::AgentId)
            .filter(order::Column::State.is_in(order::State::OPEN))
            .filter(order::Column::TradeId.is_null())
            .filter(order::Column::Kind.eq(order::Kind::Limit))
            .into_tuple()
            .all(db)
            .await?;
        let ids: HashSet<i64> = ids.into_iter().collect();
        agent::Entity::find()
            .filter(agent::Column::Id.is_in(ids))
            .order_by_asc(agent::Column::Id)
            .all(db)
            .await
    };
    let agents = match read.await {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, "reading the entries that rest at the stop of the service");
            return Stopped::default();
        }
    };
    let mut stopped = Stopped::default();
    for some in agents.chunks(AT_ONCE) {
        let mut attended = JoinSet::new();
        for agent in some {
            attended.spawn(stop_entries(state.clone(), agent.clone(), now));
        }
        while let Some(done) = attended.join_next().await {
            match done {
                Ok(of_agent) => {
                    stopped.entries += of_agent.entries;
                    stopped.left += of_agent.left;
                }
                Err(error) => {
                    tracing::error!(%error, "cancelling the entries of an agent broke off");
                }
            }
        }
    }
    if stopped.entries > 0 {
        let (entries, left) = (stopped.entries, stopped.left);
        // LOG-005.
        tracing::info!(
            entries,
            left,
            "entries cancelled at the stop of the service"
        );
    }
    stopped
}

/// Cancels the limit entries of `agent` that rest, as the service stops.
async fn stop_entries(state: AppState, agent: agent::Model, now: DateTime<Utc>) -> Stopped {
    let trading = &state.orders;
    let (user, id, market) = (agent.user_id, agent.id, agent.market_type);
    let _turn = trading.turn(id).await;
    let entries = match resting_entries(&state.db, id).await {
        Ok(entries) => entries.len() as u64,
        Err(error) => {
            tracing::error!(user, agent = id, %error, "reading the entries of an agent");
            return Stopped::default();
        }
    };
    if entries == 0 {
        // A cycle or a pass that ended meanwhile has dealt with them.
        return Stopped::default();
    }
    let exchange = state.exchange.as_ref();
    let cancelled = async {
        let listing = trading.listing(exchange, market, &agent.pair).await?;
        let work = async |desk: &desk::Desk<'_>| {
            // What an entry has filled by now is found first, and protected.
            if let Err(error) = in_line(desk, false, now).await {
                tracing::warn!(user, agent = id, %error, "the orders could not be followed before the stop");
            }
            desk.cancel_resting_entries(now).await?;
            desk.watch(false, now).await
        };
        desk::at_desk(&state, &agent, &listing, now, work).await
    };
    if let Err(error) = cancelled.await {
        tracing::warn!(user, agent = id, %error, "the entries of an agent could not be cancelled at the stop");
    }
    let left = resting_entries(&state.db, id).await.unwrap_or_default();
    for order in &left {
        // LOG-005: if it fills, its position has no stop-loss until the
        // service is back.
        tracing::warn!(
            user,
            agent = id,
            order = order.id,
            mode = ?agent.mode,
            "an entry still rests at the stop of the service"
        );
    }
    Stopped {
        entries,
        left: left.len() as u64,
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, DatabaseConnection, PaginatorTrait, Set};

    use super::*;
    use crate::{
        agents::tests::{keys, ready, service, set_state},
        db::{
            entity::{
                audit_event,
                credential::{self, Service},
                decision::{self, Action},
                notification,
                order::{Kind, Side, State},
                protective_order_change::{self, Level},
                trade::{Direction, ExitReason},
                user,
            },
            testing,
        },
        decisions::{sizing::Size, snapshot},
        exchange::{Candle, FundingEvent, Holding, Interval, fake},
        scheduler::Timeframe,
        testutil::Fakes,
    };

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn seconds(count: i64) -> TimeDelta {
        TimeDelta::seconds(count)
    }

    /// PRF-004: a page is told what the exchange lists of a pair from what
    /// was read last, and reads it once where nothing was. An exchange that
    /// does not answer costs the page nothing but what it would have told.
    #[tokio::test]
    async fn a_page_waits_for_no_exchange() {
        let (state, fakes) = crate::testutil::state_with_fakes();
        let of = async |pair| listing_for_a_page(&state, MarketType::Spot, pair).await;
        fakes.exchange.listing_unreachable();
        assert_eq!(of("BTCUSDT").await, None);
        fakes.exchange.listed(Some(fake::listing("BTCUSDT")));
        assert_eq!(of("BTCUSDT").await, Some(fake::listing("BTCUSDT")));
        let reads = fakes.exchange.market_reads().len();
        assert_eq!(of("BTCUSDT").await, Some(fake::listing("BTCUSDT")));
        assert_eq!(fakes.exchange.market_reads().len(), reads);
    }

    /// A service with one user, whose one agent runs on BTCUSDT at a price
    /// of 50001.5.
    struct Floor {
        state: AppState,
        fakes: Fakes,
        user: user::Model,
        agent: agent::Model,
        listing: Listing,
        /// The time of the exchange, which a fill there is made at.
        start: DateTime<Utc>,
    }

    async fn floor(market: MarketType, mode: agent::Mode) -> Floor {
        let (state, fakes) = service().await;
        let ready = ready(&state).await;
        if mode == agent::Mode::Live {
            keys(&state, &ready.user, &[Service::Binance]).await;
        }
        let mut row: agent::ActiveModel = ready.agent.into();
        row.market_type = Set(market);
        row.mode = Set(mode);
        row.state = Set(agent::State::Running);
        let agent = row.update(&state.db).await.unwrap();
        let start = fakes.exchange.time;
        fakes
            .exchange
            .market(Some(snapshot::tests::market(Timeframe::H1, start)));
        Floor {
            state,
            fakes,
            user: ready.user,
            agent,
            listing: fake::listing("BTCUSDT"),
            start,
        }
    }

    /// A plan to open a position of `quantity`, at the market or at the
    /// limit `limit`, as the three gates would pass it.
    fn open(
        direction: Direction,
        limit: Option<&str>,
        levels: (&str, &str),
        quantity: &str,
    ) -> Plan {
        let entry = decimal(limit.unwrap_or("50001.5"));
        let quantity = decimal(quantity);
        let (stop_loss, take_profit) = (decimal(levels.0), decimal(levels.1));
        Plan {
            action: match direction {
                Direction::Long => Action::OpenLong,
                Direction::Short => Action::OpenShort,
            },
            direction: Some(direction),
            entry_at_limit: Some(limit.is_some()),
            entry_price: Some(entry),
            stop_loss: Some(stop_loss),
            take_profit: Some(take_profit),
            size: Some(Size {
                quantity,
                notional: quantity * entry,
                margin: quantity * entry / Decimal::from(5),
                risk_amount: quantity * (entry - stop_loss).abs(),
                risk_percent: Decimal::TWO,
                leverage: 5,
                reward_to_risk: Decimal::TWO,
                capped_by_capital: false,
                quantity_step: fake::rules().quantity_step,
            }),
        }
    }

    fn plan(action: Action, stop_loss: Option<&str>, take_profit: Option<&str>) -> Plan {
        Plan {
            action,
            direction: None,
            entry_at_limit: None,
            entry_price: None,
            stop_loss: stop_loss.map(decimal),
            take_profit: take_profit.map(decimal),
            size: None,
        }
    }

    fn minute(open_time: DateTime<Utc>, prices: [&str; 4]) -> Candle {
        let [open, high, low, close] = prices.map(decimal);
        Candle {
            open_time,
            open,
            high,
            low,
            close,
            volume: Decimal::TEN,
        }
    }

    fn nothing() -> Holding {
        Holding {
            quantity: Decimal::ZERO,
            margin: None,
            liquidation_price: None,
        }
    }

    impl Floor {
        fn db(&self) -> &DatabaseConnection {
            &self.state.db
        }

        /// Carries out `plan` as the decision of a cycle at `now`, which
        /// decided at the price of 50001.5.
        async fn carry_out(&self, plan: &Plan, now: DateTime<Utc>) -> Outcome {
            let decided = decision::ActiveModel {
                user_id: Set(self.agent.user_id),
                agent_id: Set(self.agent.id),
                mode: Set(self.agent.mode),
                candle_close_at: Set(now),
                status: Set(decision::Status::Running),
                action: Set(None),
                final_decision: Set(None),
                computed: Set(None),
                made: Set(None),
                risk_guard: Set(None),
                ai_cost: Set(None),
                started_at: Set(now),
                finished_at: Set(None),
                ..Default::default()
            };
            let decided = decided.insert(self.db()).await.unwrap();
            let (state, agent, listing) = (&self.state, &self.agent, &self.listing);
            let decided_at = decimal("50001.5");
            carry_out(state, agent, listing, decided.id, plan, decided_at, now).await
        }

        /// One pass of the follow loop at `now`.
        async fn follow(&self, now: DateTime<Utc>) {
            pass(&self.state, false, true, now, &CancellationToken::new()).await;
        }

        /// One pass that reconciles, as at start-up and at the interval.
        async fn reconcile(&self, now: DateTime<Utc>) {
            pass(&self.state, true, true, now, &CancellationToken::new()).await;
        }

        /// The service stops and starts again: it has reconciled nothing.
        fn restart(&mut self) {
            self.state.orders = Arc::default();
        }

        /// The 1-minute candles that the exchange holds from now on.
        fn minutes(&self, candles: Vec<Candle>) {
            let mut market = snapshot::tests::market(Timeframe::H1, self.start);
            market.candles.push((Interval::M1, candles));
            self.fakes.exchange.market(Some(market));
        }

        /// Every order of the agent, oldest first.
        async fn orders(&self) -> Vec<order::Model> {
            order::Entity::find()
                .filter(order::Column::AgentId.eq(self.agent.id))
                .order_by_asc(order::Column::Id)
                .all(self.db())
                .await
                .unwrap()
        }

        /// The kind, the state and the quantity of every order of the
        /// agent, oldest first.
        async fn told_of_orders(&self) -> Vec<(Kind, State, Decimal)> {
            let orders = self.orders().await.into_iter();
            orders
                .map(|order| (order.kind, order.state, order.quantity))
                .collect()
        }

        async fn position(&self) -> Option<trade::Model> {
            position(self.db(), self.agent.id).await.unwrap()
        }

        /// The one trade of the agent.
        async fn trade(&self) -> trade::Model {
            let mut trades = trade::Entity::find()
                .filter(trade::Column::AgentId.eq(self.agent.id))
                .all(self.db())
                .await
                .unwrap();
            assert_eq!(trades.len(), 1, "{trades:?}");
            trades.remove(0)
        }

        /// The notifications so far, oldest first.
        async fn notified(&self) -> Vec<(notification::Event, String)> {
            notification::Entity::find()
                .order_by_asc(notification::Column::Id)
                .all(self.db())
                .await
                .unwrap()
                .into_iter()
                .map(|told| (told.event, told.message))
                .collect()
        }

        async fn events(&self) -> Vec<notification::Event> {
            let notified = self.notified().await.into_iter();
            notified.map(|(event, _)| event).collect()
        }

        async fn agent_state(&self) -> agent::State {
            let agent = agent::Entity::find_by_id(self.agent.id)
                .one(self.db())
                .await;
            agent.unwrap().unwrap().state
        }

        /// The audit events named `action`.
        async fn audited(&self, action: &str) -> Vec<audit_event::Model> {
            audit_event::Entity::find()
                .filter(audit_event::Column::Action.eq(action))
                .order_by_asc(audit_event::Column::Id)
                .all(self.db())
                .await
                .unwrap()
        }

        /// The moves of a protective order that are on record, oldest
        /// first (SLX-001).
        async fn moves(&self) -> Vec<protective_order_change::Model> {
            protective_order_change::Entity::find()
                .order_by_asc(protective_order_change::Column::Id)
                .all(self.db())
                .await
                .unwrap()
        }

        /// The moves on record as the level, the price that it stood at
        /// and the one that it was moved to.
        async fn moved(&self) -> Vec<(Level, Option<Decimal>, Decimal)> {
            let moves = self.moves().await.into_iter();
            moves
                .map(|moved| (moved.level, moved.old_price, moved.new_price))
                .collect()
        }

        /// How often the exchange was called for `call` with keys.
        fn called(&self, call: &str) -> usize {
            let calls = self.fakes.exchange.calls();
            calls.iter().filter(|made| made.starts_with(call)).count()
        }

        /// The orders that rest on the exchange, as kind, trigger or limit,
        /// and quantity.
        fn resting(&self) -> Vec<(Kind, Option<Decimal>, Decimal)> {
            let resting = self.fakes.exchange.resting().into_iter();
            resting
                .map(|held| (held.kind, held.price, held.quantity))
                .collect()
        }
    }

    /// EXC-011, EXC-004, RSK-004, RSK-007: a Paper position is opened at
    /// the price less the slippage, protected at once, and closed by the
    /// first 1-minute candle that reaches its stop-loss, also one that
    /// closed while nobody looked. Nothing that takes a key is called.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_paper_position_is_opened_and_closed_by_the_candles() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Spot, agent::Mode::Paper).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");

        // RSK-007: 0.5% of the decision price of 50001.5 is 250.0075.
        exchange.price_is(decimal("50252"));
        assert_eq!(floor.carry_out(&long, start).await, Outcome::PriceMoved);
        assert!(floor.orders().await.is_empty());
        exchange.price_is(decimal("50001.5"));

        let opened = start + seconds(62);
        assert_eq!(floor.carry_out(&long, opened).await, Outcome::Done);
        let quantity = decimal("0.02");
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Market, State::Filled, quantity),
                (Kind::StopLoss, State::New, quantity),
                (Kind::TakeProfit, State::New, quantity),
            ]
        );
        let position = floor.position().await.unwrap();
        assert_eq!(position.mode, agent::Mode::Paper);
        assert_eq!(position.direction, Direction::Long);
        // The price, worse by 0.05%.
        assert_eq!(position.entry_price, decimal("50026.50075"));
        assert_eq!(position.opened_at, opened);
        // The taker fee of 0.1% of 0.02 × 50026.50075, in the quote asset.
        assert_eq!(position.fees, decimal("1.000530015"));
        let orders = floor.orders().await;
        assert_eq!(orders[1].stop_price, Some(decimal("49000")));
        assert_eq!(orders[2].stop_price, Some(decimal("52000")));
        assert!(orders.iter().all(|order| order.exchange_order_id.is_none()));
        // They are checked from the next minute.
        let next_minute = start + seconds(120);
        assert_eq!(orders[1].followed_until, Some(next_minute));

        // The candle of the minute in which the position was opened fell
        // through the stop-loss before it rested. Then a quiet minute, then
        // a wick to the stop-loss, then a rise to the take-profit.
        let at = |minutes: i64| start + TimeDelta::minutes(minutes);
        floor.minutes(vec![
            minute(at(1), ["50000", "50100", "48000", "50050"]),
            minute(at(2), ["50050", "50100", "49500", "49600"]),
            minute(at(3), ["49600", "49700", "48900", "49100"]),
            minute(at(4), ["49100", "52500", "49100", "52400"]),
        ]);
        // The service looks five minutes later: it missed them all.
        floor.follow(at(6) + seconds(30)).await;

        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::StopLoss));
        // The trigger of 49000, worse by 0.05%.
        assert_eq!(closed.exit_price, Some(decimal("48975.5")));
        // When its candle closed.
        assert_eq!(closed.closed_at, Some(at(4)));
        // (48975.5 - 50026.50075) × 0.02.
        assert_eq!(closed.result, Some(decimal("-21.020015")));
        // The fee of the entry, and 0.1% of 0.02 × 48975.5.
        assert_eq!(closed.fees, decimal("1.980040015"));
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Market, State::Filled, quantity),
                (Kind::StopLoss, State::Filled, quantity),
                (Kind::TakeProfit, State::Canceled, quantity),
            ]
        );
        let orders = floor.orders().await;
        assert!(orders[2].cancel_requested_at.is_some());
        assert!(!orders[2].external);

        // NTF-001.
        let notified = floor.notified().await;
        assert_eq!(notified.len(), 2, "{notified:?}");
        assert_eq!(
            notified[0],
            (
                notification::Event::PositionOpened,
                "Scalper opened a long position on BTCUSDT: 0.02 at 50,026.50.".to_owned()
            )
        );
        assert_eq!(
            notified[1],
            (
                notification::Event::PositionClosed,
                "Scalper closed its long position on BTCUSDT at 48,975.50: \u{2212}21.02 USDT before \
                 fees and funding. Stop-loss."
                    .to_owned()
            )
        );
        assert_eq!(floor.agent_state().await, agent::State::Running);

        // EXC-011: no order reached the exchange, and no key was opened.
        assert!(exchange.orders().is_empty());
        assert!(exchange.calls().is_empty());
        assert!(exchange.asked_with().is_empty());
        // Nothing is left to follow.
        let reads = exchange.market_reads().len();
        floor.follow(at(9)).await;
        assert_eq!(exchange.market_reads().len(), reads);
    }

    /// EXC-011, EXC-004: a Paper limit entry rests until a candle reaches
    /// its price, and is then protected from the candle after. A candle
    /// that reaches both the stop-loss and the take-profit fills the
    /// stop-loss. A short position on Futures receives the funding of a
    /// rate above zero.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_paper_limit_entry_is_filled_at_its_price() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Paper).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let at = |minutes: i64| start + TimeDelta::minutes(minutes);
        let short = open(Direction::Short, Some("50500"), ("51000", "49000"), "0.02");

        assert_eq!(
            floor.carry_out(&short, start + seconds(2)).await,
            Outcome::Done
        );
        let quantity = decimal("0.02");
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Limit, State::New, quantity)]
        );
        assert_eq!(floor.position().await, None);
        let entry = floor.orders().await.remove(0);
        assert_eq!(
            (entry.side, entry.price),
            (Side::Sell, Some(decimal("50500")))
        );
        assert_eq!(entry.followed_until, Some(at(1)));

        // Not reached, then reached.
        floor.minutes(vec![
            minute(at(1), ["50000", "50499.9", "49900", "50400"]),
            minute(at(2), ["50400", "50600", "50300", "50550"]),
        ]);
        floor.follow(at(3) + seconds(5)).await;
        let position = floor.position().await.unwrap();
        assert_eq!(position.direction, Direction::Short);
        assert_eq!(position.entry_price, decimal("50500"));
        assert_eq!(position.opened_at, at(3));
        // The maker fee of 0.02% of 0.02 × 50500.
        assert_eq!(position.fees, decimal("0.202"));
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Limit, State::Filled, quantity),
                (Kind::StopLoss, State::New, quantity),
                (Kind::TakeProfit, State::New, quantity),
            ]
        );
        let orders = floor.orders().await;
        assert!(orders[1..].iter().all(|order| order.side == Side::Buy));
        assert!(orders[1..].iter().all(|order| order.reduce_only));
        assert_eq!(orders[1].followed_until, Some(at(3)));

        // One candle reaches both: the stop-loss is filled, at its trigger
        // of 51000, worse by 0.05%.
        exchange.fundings(vec![
            // Before the position was opened: not its funding.
            FundingEvent {
                at: at(2),
                rate: decimal("0.0005"),
                mark_price: decimal("50000"),
            },
            FundingEvent {
                at: at(3) + seconds(30),
                rate: decimal("0.0001"),
                mark_price: decimal("50000"),
            },
        ]);
        floor.minutes(vec![minute(at(3), ["50550", "51100", "48900", "50000"])]);
        floor.follow(at(4) + seconds(5)).await;
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::StopLoss));
        assert_eq!(closed.exit_price, Some(decimal("51025.5")));
        // (50500 - 51025.5) × 0.02.
        assert_eq!(closed.result, Some(decimal("-10.51")));
        // 0.202, and the taker fee of 0.05% of 0.02 × 51025.5.
        assert_eq!(closed.fees, decimal("0.712255"));
        // A short position receives 0.0001 × 50000 × 0.02.
        assert_eq!(closed.funding, decimal("-0.1"));
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Limit, State::Filled, quantity),
                (Kind::StopLoss, State::Filled, quantity),
                (Kind::TakeProfit, State::Canceled, quantity),
            ]
        );
        assert!(exchange.calls().is_empty());

        // A limit entry belongs to its candle: the next cycle cancels one
        // that still rests.
        let again = start + TimeDelta::hours(1);
        assert_eq!(floor.carry_out(&short, again).await, Outcome::Done);
        let later = again + TimeDelta::hours(1);
        before_cycle(&floor.state, &floor.agent, &floor.listing, later)
            .await
            .unwrap();
        let entry = floor.orders().await.pop().unwrap();
        assert_eq!((entry.kind, entry.state), (Kind::Limit, State::Canceled));
        assert!(entry.cancel_requested_at.is_some());
        assert_eq!(floor.position().await, None);
    }

    /// EXC-002, EXC-004, EXC-006, EXC-010, RSK-004: a Live position on
    /// Futures is opened with the key of its owner, after isolated margin
    /// and the leverage are set, and protected by two orders that can only
    /// reduce it. Its fills, fees and funding are those of the exchange.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_live_position_on_futures_is_opened_protected_and_followed() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");

        // Storing the key asked for the position mode.
        let stored = exchange.calls().len();
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        // EXC-006: the mode is read, and the margin and leverage are set,
        // before the entry is sent.
        assert_eq!(exchange.prepared(), [("BTCUSDT".to_owned(), 5)]);
        let calls = exchange.calls()[stored..].to_vec();
        let index = |call: &str| calls.iter().position(|made| made.starts_with(call));
        assert!(
            index("one_way_mode") < index("prepare_futures"),
            "{calls:?}"
        );
        assert!(index("prepare_futures") < index("place"), "{calls:?}");
        assert!(index("place") < index("protect"), "{calls:?}");
        // REL-001: and the account was read before all of it.
        assert!(index("holding") < index("one_way_mode"), "{calls:?}");

        let quantity = decimal("0.02");
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Market, State::Filled, quantity),
                (Kind::StopLoss, State::New, quantity),
                (Kind::TakeProfit, State::New, quantity),
            ]
        );
        let orders = floor.orders().await;
        // EXC-005: each under an identifier of its own, which the exchange
        // holds it by.
        for order in &orders {
            assert!(order.client_order_id.starts_with("ecn-"), "{order:?}");
            assert_eq!(order.client_order_id.len(), 36);
            let held = exchange.held(&order.client_order_id);
            assert_eq!(order.exchange_order_id, Some(held.state.exchange_order_id));
            assert_eq!(order.mode, agent::Mode::Live);
        }
        // EXC-004: the exits can only reduce the position.
        assert!(!exchange.held(&orders[0].client_order_id).reduce_only);
        assert!(orders[1..].iter().all(|order| order.reduce_only));
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), quantity),
                (Kind::TakeProfit, Some(decimal("52000")), quantity),
            ]
        );
        let position = floor.position().await.unwrap();
        assert_eq!(position.mode, agent::Mode::Live);
        assert_eq!(position.entry_price, decimal("50001.5"));
        assert_eq!(position.quantity, quantity);
        assert_eq!(position.opened_at, start);
        // EXC-010: the fee of the fill, 0.05% of 0.02 × 50001.5.
        assert_eq!(position.fees, decimal("0.500015"));
        assert_eq!(
            exchange.held_quantity(MarketType::Futures, "BTCUSDT"),
            quantity
        );

        // EXC-007: at the interval the exchange's own figures are read.
        exchange.holds(
            MarketType::Futures,
            "BTCUSDT",
            Holding {
                quantity,
                margin: Some(decimal("200.5")),
                liquidation_price: Some(decimal("40123.4")),
            },
        );
        exchange.funding_paid_is(decimal("0.03"));
        floor.reconcile(start + seconds(30)).await;
        let position = floor.position().await.unwrap();
        assert_eq!(position.margin, Some(decimal("200.5")));
        assert_eq!(position.liquidation_price, Some(decimal("40123.4")));
        assert_eq!(position.funding, decimal("0.03"));
        assert!(floor.notified().await.len() == 1);

        // The stop-loss is filled on the exchange, and the next pass sees
        // it: the trade is closed and the take-profit is cancelled.
        let filled = start + seconds(60);
        exchange.fill(&orders[1].client_order_id, decimal("48990"), filled);
        exchange.funding_paid_is(decimal("0.07"));
        floor.follow(start + seconds(65)).await;
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::StopLoss));
        assert_eq!(closed.exit_price, Some(decimal("48990")));
        assert_eq!(closed.closed_at, Some(filled));
        // (48990 - 50001.5) × 0.02.
        assert_eq!(closed.result, Some(decimal("-20.23")));
        // 0.500015, and 0.05% of 0.02 × 48990.
        assert_eq!(closed.fees, decimal("0.989915"));
        // EXC-010: the funding to the end.
        assert_eq!(closed.funding, decimal("0.07"));
        assert!(floor.resting().is_empty());
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Market, State::Filled, quantity),
                (Kind::StopLoss, State::Filled, quantity),
                (Kind::TakeProfit, State::Canceled, quantity),
            ]
        );
        assert_eq!(
            floor.events().await,
            [
                notification::Event::PositionOpened,
                notification::Event::PositionClosed
            ]
        );

        // Nothing differs, so the agent runs on.
        floor.reconcile(start + seconds(300)).await;
        assert_eq!(floor.agent_state().await, agent::State::Running);
        assert!(floor.audited("reconciliation_difference").await.is_empty());
        // EXC-002: every call was made with the key of the agent's owner.
        let asked = exchange.asked_with();
        assert!(asked.len() > 10);
        assert!(asked.iter().all(|keys| *keys == asked[0]), "another key");
    }

    /// EXC-005, REL-003: an order whose answer is lost is asked for by its
    /// identifier, and is not placed twice. A limit order that never
    /// arrived is sent once more. A market order is not: it is recorded as
    /// never arrived once the exchange still knows none.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_lost_answer_places_no_second_order() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Spot, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let lost = || ExchangeError::Timeout;
        let quantity = decimal("0.02");
        let market = open(Direction::Long, None, ("49000", "52000"), "0.02");

        // The order never arrived.
        exchange.fail("place", lost());
        assert_eq!(floor.carry_out(&market, start).await, Outcome::Done);
        assert_eq!(floor.called("place"), 1);
        assert!(exchange.orders().is_empty());
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Market, State::Pending, quantity)]
        );
        assert_eq!(floor.position().await, None);
        // It is asked after, and nothing else is opened meanwhile.
        floor.follow(start + seconds(10)).await;
        let asked = floor.called("order");
        assert!(asked >= 2, "{asked}");
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Market, State::Pending, quantity)]
        );
        assert_eq!(
            floor.carry_out(&market, start + seconds(11)).await,
            Outcome::Unavailable
        );
        // After half a minute it never arrived.
        floor.follow(start + seconds(31)).await;
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Market, State::Rejected, quantity)]
        );
        assert_eq!(floor.called("place"), 1);
        assert_eq!(floor.position().await, None);

        // The order arrived, and its answer was lost: it is found by its
        // identifier, and is the one order.
        exchange.lose_answer("place", lost());
        let second = start + seconds(40);
        assert_eq!(floor.carry_out(&market, second).await, Outcome::Done);
        assert_eq!(floor.called("place"), 2);
        let entries = || {
            let orders = exchange.orders().into_iter();
            orders.filter(|held| !held.kind.protects()).count()
        };
        assert_eq!(entries(), 1);
        let position = floor.position().await.unwrap();
        assert_eq!(position.quantity, quantity);
        assert_eq!(
            exchange.held_quantity(MarketType::Spot, "BTCUSDT"),
            quantity
        );
        // EXC-004: on Spot the two protective orders are one list.
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), quantity),
                (Kind::TakeProfit, Some(decimal("52000")), quantity),
            ]
        );

        // The user closes it (AGT-008): what the position sells is locked
        // by its protective orders, so they are cancelled first.
        let closing = close_position(&floor.state, floor.user.id, floor.agent.id, second);
        assert_eq!(closing.await.unwrap(), Closing::Closed);
        assert!(floor.resting().is_empty());
        assert_eq!(
            exchange.held_quantity(MarketType::Spot, "BTCUSDT"),
            Decimal::ZERO
        );
        assert_eq!(floor.trade().await.exit_reason, Some(ExitReason::User));

        // A limit order that never arrived is sent once more, under the
        // same identifier.
        let limit = open(Direction::Long, Some("49900"), ("49000", "52000"), "0.02");
        let placed = floor.called("place");
        exchange.fail("place", lost());
        let third = start + seconds(50);
        assert_eq!(floor.carry_out(&limit, third).await, Outcome::Done);
        assert_eq!(floor.called("place"), placed + 2);
        assert_eq!(
            floor.resting(),
            [(Kind::Limit, Some(decimal("49900")), quantity)]
        );
        let entry = floor.orders().await.pop().unwrap();
        assert_eq!((entry.kind, entry.state), (Kind::Limit, State::New));
        assert_eq!(exchange.resting()[0].client_order_id, entry.client_order_id);

        // One that arrived is not: the exchange holds it already.
        before_cycle(&floor.state, &floor.agent, &floor.listing, third)
            .await
            .unwrap();
        assert!(floor.resting().is_empty());
        let placed = floor.called("place");
        exchange.lose_answer("place", lost());
        let fourth = start + seconds(60);
        assert_eq!(floor.carry_out(&limit, fourth).await, Outcome::Done);
        assert_eq!(floor.called("place"), placed + 1);
        assert_eq!(floor.resting().len(), 1);
        let entry = floor.orders().await.pop().unwrap();
        assert_eq!((entry.kind, entry.state), (Kind::Limit, State::New));

        // EXC-004: what a limit entry fills in part is the position: the
        // rest is cancelled, and what is held is protected.
        let part = decimal("0.008");
        exchange.fill_part(&entry.client_order_id, part, decimal("49900"), fourth);
        floor.follow(fourth + seconds(5)).await;
        let position = floor.position().await.unwrap();
        assert_eq!(
            (position.quantity, position.entry_price),
            (part, decimal("49900"))
        );
        let entry = floor
            .orders()
            .await
            .into_iter()
            .find(|order| order.id == entry.id);
        let entry = entry.unwrap();
        assert_eq!(
            (entry.state, entry.filled_quantity),
            (State::Canceled, part)
        );
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), part),
                (Kind::TakeProfit, Some(decimal("52000")), part),
            ]
        );
    }

    /// REL-003, EXC-005, EXC-007: an order that was recorded and not yet
    /// answered when the service stopped is asked for by its identifier
    /// after the restart, and what it came to is acted on. A protective
    /// order that never arrived is placed again, and one that the exchange
    /// no longer knows is recorded as cancelled there.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_restart_finds_what_became_of_a_pending_order() {
        let _turn = testing::TURN.lock().await;
        let mut floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let start = floor.start;
        let quantity = decimal("0.02");
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let unreachable = || ExchangeError::Unavailable("HTTP 503".to_owned());

        // The entry arrives and is filled. Its answer is lost, and the
        // exchange cannot be asked after it either. Then the service stops.
        floor
            .fakes
            .exchange
            .lose_answer("place", ExchangeError::Timeout);
        floor.fakes.exchange.fail("order", unreachable());
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Market, State::Pending, quantity)]
        );
        assert_eq!(floor.position().await, None);
        floor.restart();

        // It starts again and finds the order filled: the position is
        // recorded. Its protective orders do not arrive, and the exchange
        // knows neither when it is asked: they are placed again, under
        // identifiers of their own.
        floor.fakes.exchange.fail("protect", ExchangeError::Timeout);
        floor.reconcile(start + seconds(5)).await;
        let position = floor.position().await.unwrap();
        assert_eq!(position.quantity, quantity);
        assert_eq!(position.entry_price, decimal("50001.5"));
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Market, State::Filled, quantity),
                (Kind::StopLoss, State::Rejected, quantity),
                (Kind::TakeProfit, State::Rejected, quantity),
                (Kind::StopLoss, State::New, quantity),
                (Kind::TakeProfit, State::New, quantity),
            ]
        );
        // The entry was sent once.
        assert_eq!(floor.called("place"), 1);
        assert_eq!(floor.called("protect"), 2);
        assert_eq!(floor.resting().len(), 2);
        // Nothing of it is a difference.
        assert_eq!(floor.agent_state().await, agent::State::Running);
        assert!(floor.audited("reconciliation_difference").await.is_empty());
        assert_eq!(floor.events().await, [notification::Event::PositionOpened]);

        // An order that rested and that the exchange no longer knows was
        // ended there (EXC-008). On Futures the take-profit is placed again
        // at the next reconciliation.
        let profit = floor.orders().await.pop().unwrap();
        floor.fakes.exchange.forget(&profit.client_order_id);
        floor.follow(start + seconds(60)).await;
        let gone = floor.orders().await.pop().unwrap();
        assert_eq!((gone.state, gone.external), (State::Canceled, true));
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        let audited = floor.audited("reconciliation_difference").await;
        assert_eq!(audited.len(), 1);
        assert_eq!(
            audited[0].details.as_ref().unwrap()["differences"],
            json!(["take_profit_cancelled"])
        );
        assert_eq!(floor.resting().len(), 1);
        floor.reconcile(start + seconds(300)).await;
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), quantity),
                (Kind::TakeProfit, Some(decimal("52000")), quantity),
            ]
        );
        assert_eq!(floor.audited("reconciliation_difference").await.len(), 1);
    }

    /// REL-001, EXC-007: after a restart no order of an agent is sent
    /// before its records are reconciled with the exchange. If they cannot
    /// be, or the account holds what the agent's orders do not explain,
    /// nothing is opened.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn no_order_is_sent_before_the_records_are_reconciled() {
        let _turn = testing::TURN.lock().await;
        let mut floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let unreachable = || ExchangeError::Unavailable("HTTP 503".to_owned());

        // The account cannot be read: nothing is sent.
        floor.fakes.exchange.fail("holding", unreachable());
        assert_eq!(floor.carry_out(&long, start).await, Outcome::NotReconciled);
        assert_eq!(floor.called("holding"), 1);
        assert_eq!(floor.called("place"), 0);
        assert!(floor.orders().await.is_empty());

        // It can: the records are reconciled, and then the order is sent.
        let second = start + seconds(10);
        assert_eq!(floor.carry_out(&long, second).await, Outcome::Done);
        assert_eq!(floor.called("holding"), 2);
        assert_eq!(floor.called("place"), 1);
        // Reconciled once: the next plan reads the account no more.
        let close = plan(Action::Close, None, None);
        let third = start + seconds(20);
        assert_eq!(floor.carry_out(&close, third).await, Outcome::Done);
        assert_eq!(floor.called("holding"), 2);
        assert_eq!(floor.trade().await.exit_reason, Some(ExitReason::Decision));
        assert!(floor.resting().is_empty());
        // No position is left to close.
        assert_eq!(
            floor.carry_out(&close, third + seconds(1)).await,
            Outcome::NoPosition
        );

        // The service starts again. Meanwhile its user opened a position on
        // the pair on Binance itself.
        floor.restart();
        let exchange = &floor.fakes.exchange;
        let foreign = Holding {
            quantity: decimal("0.05"),
            ..nothing()
        };
        exchange.holds(MarketType::Futures, "BTCUSDT", foreign);
        let placed = floor.called("place");
        let fourth = start + seconds(3600);
        assert_eq!(floor.carry_out(&long, fourth).await, Outcome::NotReconciled);
        assert_eq!(floor.called("place"), placed);
        // EXC-007: its user is told, and the agent is paused.
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        let notified = floor.notified().await;
        let (event, message) = notified.last().unwrap();
        assert_eq!(*event, notification::Event::ReconciliationDifference);
        assert_eq!(
            message,
            "The records of Scalper differed from Binance, by something that Ecnanib did not do. \
             The account holds a position of 0.05 on its pair, and the orders of the agent \
             explain 0. Nothing was changed: bring the position on Binance in line yourself. The \
             agent is paused until you resume it."
        );
        let audited = floor.audited("reconciliation_difference").await;
        assert_eq!(audited.len(), 1);
        assert_eq!(
            audited[0].details.as_ref().unwrap()["differences"],
            json!(["foreign_position"])
        );
        // What cannot be brought in line is found at every reconciliation,
        // and told once.
        let told = notified.len();
        floor.reconcile(fourth + seconds(300)).await;
        floor.reconcile(fourth + seconds(600)).await;
        assert_eq!(floor.notified().await.len(), told);
        // Its user resumes the agent, and the position is still there: the
        // agent opens nothing, and nothing is told again.
        set_state(floor.db(), &floor.agent, agent::State::Running).await;
        assert_eq!(
            floor.carry_out(&long, fourth + seconds(700)).await,
            Outcome::NotReconciled
        );
        assert_eq!(floor.called("place"), placed);
        assert_eq!(floor.notified().await.len(), told);
        assert_eq!(floor.agent_state().await, agent::State::Running);
        set_state(floor.db(), &floor.agent, agent::State::Paused).await;
        // Once it is gone, a paused agent is still not one that opens.
        exchange.holds(MarketType::Futures, "BTCUSDT", nothing());
        floor.reconcile(fourth + seconds(900)).await;
        assert_eq!(
            floor.carry_out(&long, fourth + seconds(901)).await,
            Outcome::NotRunning
        );
        set_state(floor.db(), &floor.agent, agent::State::Running).await;
        assert_eq!(
            floor.carry_out(&long, fourth + seconds(902)).await,
            Outcome::Done
        );
    }

    /// RSK-004: a position whose stop-loss cannot be placed is closed once
    /// `risk.stop_loss_deadline_seconds` have passed since its entry. If it
    /// cannot be closed either, the agent enters Error and its user is
    /// told.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_position_without_a_stop_loss_is_closed() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let declined = || ExchangeError::Refused("the order would trigger at once".to_owned());
        let quantity = decimal("0.02");

        exchange.fail("protect", declined());
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        assert!(floor.position().await.is_some());
        assert!(floor.resting().is_empty());
        // Placed again at every pass, until the deadline of ten seconds.
        exchange.fail("protect", declined());
        floor.follow(start + seconds(5)).await;
        assert_eq!(floor.called("protect"), 2);
        assert!(floor.position().await.is_some());
        assert_eq!(floor.called("place"), 1);

        // Past the deadline, and the close is declined as well. Then the
        // stop-loss is tried once more.
        exchange.fail("protect", declined());
        exchange.fail("protect", declined());
        exchange.fail("place", declined());
        floor.follow(start + seconds(11)).await;
        assert_eq!(floor.called("protect"), 4);
        assert_eq!(floor.called("place"), 2);
        assert!(floor.position().await.is_some());
        assert_eq!(floor.agent_state().await, agent::State::Error);
        let notified = floor.notified().await;
        let (event, message) = notified.last().unwrap();
        assert_eq!(*event, notification::Event::AgentError);
        assert_eq!(
            message,
            "Scalper is in error: its position has no stop-loss on the exchange, and could not \
             be closed either. Close it on Binance yourself, then start the agent again."
        );
        let audited = floor.audited("agent_error").await;
        assert_eq!(audited.len(), 1);
        let details = audited[0].details.as_ref().unwrap();
        assert_eq!(details["cause"], "unprotected_position");
        assert_eq!(details["from"], "running");
        assert_eq!(audited[0].actor_user_id, None);

        // The next pass tries again, and closes the position.
        exchange.fail("protect", declined());
        floor.follow(start + seconds(16)).await;
        assert_eq!(floor.position().await, None);
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::Safeguard));
        assert_eq!(
            exchange.held_quantity(MarketType::Futures, "BTCUSDT"),
            Decimal::ZERO
        );
        let orders = floor.told_of_orders().await;
        assert_eq!(
            orders.first(),
            Some(&(Kind::Market, State::Filled, quantity))
        );
        assert_eq!(
            orders.last(),
            Some(&(Kind::Market, State::Filled, quantity))
        );
        let last = floor.orders().await.pop().unwrap();
        assert!(last.reduce_only);
        let notified = floor.notified().await;
        assert!(
            notified
                .last()
                .unwrap()
                .1
                .ends_with("Closed for lack of a stop-loss."),
            "{notified:?}"
        );
        // It runs again only when its user starts it.
        assert_eq!(floor.agent_state().await, agent::State::Error);
    }

    /// EXC-007, EXC-008: what its user changes on the exchange itself is
    /// recorded as external, the records are brought in line, a missing
    /// stop-loss is placed again, and the agent is paused and its user
    /// told.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_change_on_the_exchange_is_recorded_as_external() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let quantity = decimal("0.02");
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        let stop = floor.orders().await.remove(1);

        // The stop-loss is cancelled on Binance.
        exchange.cancel_outside(&stop.client_order_id);
        floor.follow(start + seconds(5)).await;
        let orders = floor.orders().await;
        assert_eq!(
            (orders[1].state, orders[1].external),
            (State::Canceled, true)
        );
        assert_eq!(orders[1].cancel_requested_at, None);
        // REL-002: and rests again.
        assert_eq!(
            floor.told_of_orders().await[2..],
            [
                (Kind::TakeProfit, State::New, quantity),
                (Kind::StopLoss, State::New, quantity),
            ]
        );
        assert_eq!(floor.resting().len(), 2);
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        let notified = floor.notified().await;
        assert_eq!(
            notified.last().unwrap(),
            &(
                notification::Event::ReconciliationDifference,
                "The records of Scalper differed from Binance, by something that Ecnanib did \
                 not do. Its stop-loss order was cancelled on Binance. It is recorded as \
                 cancelled outside Ecnanib, and is placed again. The agent is paused until you \
                 resume it."
                    .to_owned()
            )
        );
        let paused = floor.audited("agent_paused").await;
        assert_eq!(paused.len(), 1);
        assert_eq!(
            paused[0].details.as_ref().unwrap()["cause"],
            "reconciliation"
        );
        // Once.
        floor.follow(start + seconds(10)).await;
        assert_eq!(floor.notified().await.len(), notified.len());
        assert_eq!(floor.audited("reconciliation_difference").await.len(), 1);

        // A part of the position is closed on Binance.
        set_state(floor.db(), &floor.agent, agent::State::Running).await;
        let less = Holding {
            quantity: decimal("0.005"),
            ..nothing()
        };
        exchange.holds(MarketType::Futures, "BTCUSDT", less);
        floor.reconcile(start + seconds(300)).await;
        let orders = floor.orders().await;
        let exit = orders.last().unwrap();
        assert!(exit.external);
        assert_eq!(
            (exit.kind, exit.side, exit.state),
            (Kind::Market, Side::Sell, State::Filled)
        );
        assert_eq!(exit.filled_quantity, decimal("0.015"));
        assert_eq!(exit.average_price, Some(decimal("50001.5")));
        assert!(floor.position().await.is_some());
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        let (_, message) = floor.notified().await.pop().unwrap();
        assert!(
            message.contains("Binance holds 0.015 less of its position than the records said."),
            "{message}"
        );

        // The rest of it is closed there as well: the trade is closed, as
        // external, and what rests of it is cancelled.
        exchange.holds(MarketType::Futures, "BTCUSDT", nothing());
        floor.reconcile(start + seconds(600)).await;
        assert_eq!(floor.position().await, None);
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::External));
        assert_eq!(closed.exit_price, Some(decimal("50001.5")));
        assert!(floor.resting().is_empty());
        let (_, message) = floor.notified().await.pop().unwrap();
        assert!(
            message.contains("Its position is no longer on Binance"),
            "{message}"
        );
        let differences: Vec<_> = floor
            .audited("reconciliation_difference")
            .await
            .into_iter()
            .map(|event| event.details.unwrap()["differences"].clone())
            .collect();
        assert_eq!(
            differences,
            [
                json!(["stop_loss_cancelled"]),
                json!(["position_reduced"]),
                json!(["position_closed"]),
            ]
        );
    }

    /// EXC-006: an account in hedge mode gets no Futures entry. The mode is
    /// read and never changed: the agents on Futures are paused, and their
    /// user is told what to do.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_account_in_hedge_mode_gets_no_entry() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let stored = async || {
            let stored = credential::Entity::find()
                .filter(credential::Column::Service.eq(Service::Binance))
                .one(floor.db())
                .await;
            stored.unwrap().unwrap()
        };
        assert_eq!(stored().await.one_way, Some(true));

        exchange.one_way(false);
        let outcome = floor.carry_out(&long, floor.start).await;
        let why = "the Futures account is in hedge mode, not in one-way mode";
        assert_eq!(outcome, Outcome::Refused(why.to_owned()));
        assert_eq!(floor.called("place"), 0);
        assert_eq!(floor.called("prepare_futures"), 0);
        assert!(floor.orders().await.is_empty());
        assert_eq!(stored().await.one_way, Some(false));
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        assert_eq!(
            floor.notified().await,
            [(
                notification::Event::AgentPaused,
                "Scalper is paused: your Binance Futures account is in hedge mode. Set it to \
                 one-way mode on Binance, then check the key again."
                    .to_owned()
            )]
        );
    }

    /// DEC-007, EXC-004: to adjust moves the protective orders. On Futures
    /// the new one rests before the old one is cancelled, and an order that
    /// the exchange declines leaves the level as it was. SLX-001: each
    /// level that is moved is on record as a change, and one that stays is
    /// not.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_protective_orders_are_moved() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let quantity = decimal("0.02");
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);

        // Only the stop-loss moves.
        let trail = plan(Action::Adjust, Some("49500"), None);
        let before = exchange.calls().len();
        assert_eq!(
            floor.carry_out(&trail, start + seconds(60)).await,
            Outcome::Done
        );
        let position = floor.position().await.unwrap();
        assert_eq!(
            (position.stop_loss, position.take_profit),
            (Some(decimal("49500")), Some(decimal("52000")))
        );
        assert_eq!(
            floor.resting(),
            [
                (Kind::TakeProfit, Some(decimal("52000")), quantity),
                (Kind::StopLoss, Some(decimal("49500")), quantity),
            ]
        );
        let calls = exchange.calls()[before..].to_vec();
        let index = |call: &str| calls.iter().position(|made| made.starts_with(call));
        assert!(index("protect") < index("cancel"), "{calls:?}");
        let orders = floor.orders().await;
        assert_eq!(
            (orders[1].kind, orders[1].state),
            (Kind::StopLoss, State::Canceled)
        );
        assert!(orders[1].cancel_requested_at.is_some());
        // SLX-001: the move is on record, with the cycle that decided it
        // and its time. The take-profit stayed, and is no change.
        let moves = floor.moves().await;
        assert_eq!(moves.len(), 1, "{moves:?}");
        let trailed = &moves[0];
        assert_eq!(
            (trailed.user_id, trailed.agent_id, trailed.trade_id),
            (floor.user.id, floor.agent.id, position.id)
        );
        assert_eq!(
            (trailed.level, trailed.old_price, trailed.new_price),
            (Level::StopLoss, Some(decimal("49000")), decimal("49500"))
        );
        assert_eq!(trailed.cause, protective_order_change::Cause::Decision);
        assert_eq!(trailed.changed_at, start + seconds(60));
        let cycles = decision::Entity::find()
            .order_by_asc(decision::Column::Id)
            .all(floor.db())
            .await
            .unwrap();
        assert_eq!(trailed.decision_id, Some(cycles[1].id));
        // No model answered in the cycles of this test: see
        // `a_cycle_moves_the_orders_of_a_position_within_the_rules`.
        assert_eq!(
            (trailed.strategist_model_id, trailed.risk_reviewer_model_id),
            (None, None)
        );

        // Declined: the levels and the orders stay.
        exchange.fail(
            "protect",
            ExchangeError::Refused("the order would trigger at once".to_owned()),
        );
        let wider = plan(Action::Adjust, Some("49800"), Some("53000"));
        let outcome = floor.carry_out(&wider, start + seconds(120)).await;
        let why = "the exchange did not take the new protective orders";
        assert_eq!(outcome, Outcome::Refused(why.to_owned()));
        let position = floor.position().await.unwrap();
        assert_eq!(
            (position.stop_loss, position.take_profit),
            (Some(decimal("49500")), Some(decimal("52000")))
        );
        assert_eq!(
            floor.resting(),
            [
                (Kind::TakeProfit, Some(decimal("52000")), quantity),
                (Kind::StopLoss, Some(decimal("49500")), quantity),
            ]
        );
        // A level whose order did not come to rest was not moved.
        assert_eq!(floor.moves().await, moves);
        // Nothing of it reads as a change that somebody else made.
        floor.reconcile(start + seconds(300)).await;
        assert_eq!(floor.agent_state().await, agent::State::Running);
        assert_eq!(floor.events().await, [notification::Event::PositionOpened]);

        // Both levels move: each is a change of its own, from where it
        // stood.
        let outcome = floor.carry_out(&wider, start + seconds(360)).await;
        assert_eq!(outcome, Outcome::Done);
        let all = [
            (Level::StopLoss, Some(decimal("49000")), decimal("49500")),
            (Level::StopLoss, Some(decimal("49500")), decimal("49800")),
            (Level::TakeProfit, Some(decimal("52000")), decimal("53000")),
        ];
        assert_eq!(floor.moved().await, all);
        // A plan that names the levels as they are moves nothing.
        let outcome = floor.carry_out(&wider, start + seconds(420)).await;
        assert_eq!(outcome, Outcome::Done);
        assert_eq!(floor.moved().await, all);
    }

    /// DEC-007, SLX-001: on Spot the two protective orders lock what the
    /// position sells, so they are cancelled before the new ones are
    /// placed. A move that the exchange declines leaves the levels as they
    /// were, with their orders resting again, and no change on record. One
    /// that it takes is recorded level by level.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_move_on_spot_is_on_record_once_the_exchange_took_it() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Spot, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let quantity = decimal("0.02");
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        // To open a position moves nothing.
        assert!(floor.moves().await.is_empty());
        let first = [
            (Kind::StopLoss, Some(decimal("49000")), quantity),
            (Kind::TakeProfit, Some(decimal("52000")), quantity),
        ];
        assert_eq!(floor.resting(), first);

        // Declined: the two as one list, and then the stop-loss by itself.
        let declined = || ExchangeError::Refused("the order would trigger at once".to_owned());
        exchange.fail("protect", declined());
        exchange.fail("protect", declined());
        let wider = plan(Action::Adjust, Some("49500"), Some("53000"));
        let outcome = floor.carry_out(&wider, start + seconds(60)).await;
        let why = "the exchange did not take the new protective orders";
        assert_eq!(outcome, Outcome::Refused(why.to_owned()));
        let position = floor.position().await.unwrap();
        assert_eq!(
            (position.stop_loss, position.take_profit),
            (Some(decimal("49000")), Some(decimal("52000")))
        );
        assert_eq!(floor.resting(), first);
        assert!(floor.moves().await.is_empty());

        // Taken.
        let outcome = floor.carry_out(&wider, start + seconds(120)).await;
        assert_eq!(outcome, Outcome::Done);
        let position = floor.position().await.unwrap();
        assert_eq!(
            (position.stop_loss, position.take_profit),
            (Some(decimal("49500")), Some(decimal("53000")))
        );
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49500")), quantity),
                (Kind::TakeProfit, Some(decimal("53000")), quantity),
            ]
        );
        assert_eq!(
            floor.moved().await,
            [
                (Level::StopLoss, Some(decimal("49000")), decimal("49500")),
                (Level::TakeProfit, Some(decimal("52000")), decimal("53000")),
            ]
        );
        let moves = floor.moves().await;
        let at = start + seconds(120);
        assert!(moves.iter().all(|moved| moved.changed_at == at));
        assert!(moves.iter().all(|moved| moved.trade_id == position.id));
        // One cycle moved the two.
        assert!(moves[0].decision_id.is_some());
        assert_eq!(moves[0].decision_id, moves[1].decision_id);
    }

    /// EXC-007, EXC-008: where it is asked for an order, the exchange may
    /// not know yet what it took a moment ago. A stop-loss that the service
    /// has just moved is no order that was cancelled outside it: nothing is
    /// recorded of it, no second one is placed, and the agent runs on. The
    /// order is asked after again. One that the exchange still does not
    /// know half a minute after it took it is gone.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_order_that_was_just_taken_is_not_held_as_cancelled() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let quantity = decimal("0.02");
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);

        // A cycle moves the stop-loss, and the follow loop asks for the new
        // order within the same second: the exchange knows none.
        let moved_at = start + seconds(60);
        let trail = plan(Action::Adjust, Some("49500"), None);
        assert_eq!(floor.carry_out(&trail, moved_at).await, Outcome::Done);
        let orders = floor.orders().await;
        let moved = orders.last().unwrap();
        assert_eq!((moved.kind, moved.state), (Kind::StopLoss, State::New));
        let placed = floor.called("protect");
        let asked_for_it = format!("order {}", moved.client_order_id);
        assert_eq!(floor.called(&asked_for_it), 0);
        exchange.overlook(&moved.client_order_id);
        floor.follow(moved_at + TimeDelta::milliseconds(431)).await;
        assert_eq!(floor.called(&asked_for_it), 1);

        // Nothing is made of it: the order rests in the records as it does
        // on the exchange, alone, and nobody is told of a difference.
        let nothing_changed = async || {
            assert_eq!(floor.orders().await, orders);
            assert_eq!(floor.called("protect"), placed);
            let stop = (Kind::StopLoss, Some(decimal("49500")), quantity);
            let profit = (Kind::TakeProfit, Some(decimal("52000")), quantity);
            assert_eq!(floor.resting(), [profit, stop]);
            assert_eq!(floor.agent_state().await, agent::State::Running);
            assert!(floor.audited("reconciliation_difference").await.is_empty());
            assert_eq!(floor.events().await, [notification::Event::PositionOpened]);
        };
        nothing_changed().await;
        // Nor at a reconciliation, nor before the next cycle decides.
        exchange.overlook(&moved.client_order_id);
        floor.reconcile(moved_at + seconds(1)).await;
        nothing_changed().await;
        exchange.overlook(&moved.client_order_id);
        let (state, agent, listing) = (&floor.state, &floor.agent, &floor.listing);
        let before = before_cycle(state, agent, listing, moved_at + seconds(2)).await;
        assert!(before.is_ok(), "{before:?}");
        nothing_changed().await;
        // The next pass finds it where it rests.
        floor.follow(moved_at + seconds(5)).await;
        nothing_changed().await;

        // An order that is cancelled on the exchange is known there as
        // cancelled, and is told at once, however new it is: see
        // `a_change_on_the_exchange_is_recorded_as_external`. One that the
        // exchange does not know at all is given half a minute, and no
        // longer.
        exchange.forget(&moved.client_order_id);
        floor.follow(moved_at + seconds(30)).await;
        assert_eq!(floor.orders().await, orders);
        assert_eq!(floor.agent_state().await, agent::State::Running);
        floor.follow(moved_at + seconds(35)).await;
        let orders = floor.orders().await;
        let (gone, again) = (&orders[orders.len() - 2], &orders[orders.len() - 1]);
        assert_eq!(gone.id, moved.id);
        assert_eq!((gone.state, gone.external), (State::Canceled, true));
        assert_eq!((again.kind, again.state), (Kind::StopLoss, State::New));
        assert_eq!(again.stop_price, Some(decimal("49500")));
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        let audited = floor.audited("reconciliation_difference").await;
        assert_eq!(audited.len(), 1);
        assert_eq!(
            audited[0].details.as_ref().unwrap()["differences"],
            json!(["stop_loss_cancelled"])
        );
    }

    /// EXC-007: the exchange may say of an order that rests that it knows
    /// none, also long after it took it. The records then hold as ended
    /// what rests on with nobody watching it, and what would close a later
    /// position at a level that is not its own. It is cancelled at the next
    /// reconciliation, and before any entry. An order that the service did
    /// not place is left alone.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_order_that_rests_against_the_records_is_cancelled() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let quantity = decimal("0.02");
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        let trail = plan(Action::Adjust, Some("49500"), None);
        assert_eq!(
            floor.carry_out(&trail, start + seconds(60)).await,
            Outcome::Done
        );

        // The exchange says that it knows no such stop-loss, a minute after
        // it took it. On its word the order is recorded as cancelled
        // there, and another is placed: now two rest.
        let moved = floor.orders().await.pop().unwrap();
        assert_eq!((moved.kind, moved.state), (Kind::StopLoss, State::New));
        exchange.overlook(&moved.client_order_id);
        floor.follow(start + seconds(120)).await;
        let orders = floor.orders().await;
        let (overlooked, again) = (&orders[3], &orders[4]);
        assert_eq!(overlooked.id, moved.id);
        assert_eq!(
            (overlooked.state, overlooked.external),
            (State::Canceled, true)
        );
        assert_eq!((again.kind, again.state), (Kind::StopLoss, State::New));
        let stop = (Kind::StopLoss, Some(decimal("49500")), quantity);
        let profit = (Kind::TakeProfit, Some(decimal("52000")), quantity);
        assert_eq!(floor.resting(), [profit, stop, stop]);

        // The reconciliation cancels the one that the records hold as
        // ended, and leaves the one that protects the position.
        floor.reconcile(start + seconds(300)).await;
        assert_eq!(floor.resting(), [profit, stop]);
        let held = |order: &order::Model| exchange.held(&order.client_order_id).state.state;
        assert_eq!(
            (held(overlooked), held(again)),
            (State::Canceled, State::New)
        );
        // In the records nothing changed: it had ended there already.
        assert_eq!(floor.orders().await, orders);

        // An order that its user placed on Binance is none of the
        // service's, and rests on.
        exchange.rests_outside(MarketType::Futures, "BTCUSDT", "placed-by-hand");
        let by_hand = (Kind::StopLoss, None, Decimal::ONE);
        floor.reconcile(start + seconds(600)).await;
        assert_eq!(floor.resting(), [profit, stop, by_hand]);

        // The same again, and this time the position is closed before the
        // next reconciliation: its take-profit is filled, and the stop-loss
        // that the records hold is cancelled. The other rests on.
        exchange.overlook(&again.client_order_id);
        floor.follow(start + seconds(610)).await;
        assert_eq!(floor.resting(), [profit, stop, by_hand, stop]);
        let take_profit = &orders[2];
        let closed = start + seconds(620);
        exchange.fill(&take_profit.client_order_id, decimal("52000"), closed);
        floor.follow(closed).await;
        assert_eq!(floor.position().await, None);
        assert_eq!(floor.resting(), [stop, by_hand]);
        assert_eq!(held(again), State::New);

        // No entry is sent while the orders that rest cannot be read, or
        // while the one of the service cannot be cancelled.
        set_state(floor.db(), &floor.agent, agent::State::Running).await;
        let unreachable = || ExchangeError::Unavailable("HTTP 503".to_owned());
        let placed = floor.called("place");
        exchange.fail("resting", unreachable());
        let next = closed + seconds(60);
        assert_eq!(floor.carry_out(&long, next).await, Outcome::Unavailable);
        exchange.fail("cancel", unreachable());
        let next = next + seconds(60);
        assert_eq!(floor.carry_out(&long, next).await, Outcome::Unavailable);
        assert_eq!(floor.called("place"), placed);
        assert_eq!(floor.resting(), [stop, by_hand]);

        // It is cancelled before the margin of the pair is set, which the
        // exchange refuses while an order rests, and before the entry.
        let before = exchange.calls().len();
        let next = next + seconds(60);
        assert_eq!(floor.carry_out(&long, next).await, Outcome::Done);
        let calls = exchange.calls()[before..].to_vec();
        let index = |call: &str| calls.iter().position(|made| made.starts_with(call));
        let cancelled = format!("cancel {}", again.client_order_id);
        assert!(index("resting") < index(&cancelled), "{calls:?}");
        assert!(index(&cancelled) < index("prepare_futures"), "{calls:?}");
        assert!(index("prepare_futures") < index("place"), "{calls:?}");
        assert_eq!(held(again), State::Canceled);
        let stop = (Kind::StopLoss, Some(decimal("49000")), quantity);
        assert_eq!(floor.resting(), [by_hand, stop, profit]);
    }

    /// EXC-010: a fee is recorded in the asset that it was charged in, and
    /// the fees of a trade are their worth in the quote asset. On Spot a
    /// fee in the asset that was bought is taken from the position, which
    /// holds what can be sold in whole steps.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_fee_is_recorded_as_it_was_charged() {
        use crate::db::entity::order_fill;

        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Spot, agent::Mode::Live).await;
        let exchange = &floor.fakes.exchange;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");

        // 0.1% of what is bought, charged in BTC: 0.00002 of the 0.02.
        exchange.fees(decimal("0.001"), Some("BTC"));
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        let position = floor.position().await.unwrap();
        // 0.01998 are held, and 0.019 can be sold in steps of 0.001.
        assert_eq!(position.quantity, decimal("0.019"));
        // At the price of the fill: 0.00002 × 50001.5.
        assert_eq!(position.fees, decimal("1.00003"));
        let fills = order_fill::Entity::find().all(floor.db()).await.unwrap();
        assert_eq!(fills.len(), 1);
        assert_eq!(
            (fills[0].fee, fills[0].fee_asset.as_str()),
            (decimal("0.00002"), "BTC")
        );
        assert_eq!(fills[0].fee_in_quote, Some(decimal("1.00003")));
        assert!(fills[0].exchange_trade_id.is_some());
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), decimal("0.019")),
                (Kind::TakeProfit, Some(decimal("52000")), decimal("0.019")),
            ]
        );
        // What is left over is the account's, and no difference.
        floor.reconcile(start + seconds(30)).await;
        assert_eq!(floor.agent_state().await, agent::State::Running);

        // The close is charged in a third asset, which is valued at its
        // price now: every pair of the fake costs 50001.5.
        exchange.fees(decimal("0.001"), Some("BNB"));
        let close = plan(Action::Close, None, None);
        assert_eq!(
            floor.carry_out(&close, start + seconds(60)).await,
            Outcome::Done
        );
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::Decision));
        assert_eq!(closed.result, Some(Decimal::ZERO));
        let fills = order_fill::Entity::find()
            .order_by_asc(order_fill::Column::Id)
            .all(floor.db())
            .await
            .unwrap();
        // 0.1% of 0.019 × 50001.5, in BNB.
        assert_eq!(
            (fills[1].fee, fills[1].fee_asset.as_str()),
            (decimal("0.9500285"), "BNB")
        );
        let worth = decimal("0.9500285") * decimal("50001.5");
        assert_eq!(fills[1].fee_in_quote, Some(worth));
        assert_eq!(closed.fees, decimal("1.00003") + worth);
        // A fill is stored once, however often its order is read.
        floor.follow(start + seconds(65)).await;
        floor.reconcile(start + seconds(300)).await;
        assert_eq!(
            order_fill::Entity::find().count(floor.db()).await.unwrap(),
            2
        );
    }

    /// EXC-012, NTF-001: while the exchange is down or under maintenance no
    /// position is opened, and every user with a running agent there is
    /// told, once when it goes down and once when it is back.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_outage_opens_nothing_and_is_told_once() {
        use crate::decisions::tests::{close, desk};

        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let (state, db) = (&desk.state, &desk.state.db);
        let exchange = &desk.fakes.exchange;
        desk.agree();
        let told = async || {
            let told = notification::Entity::find()
                .filter(notification::Column::Event.eq(notification::Event::ExchangeOutage))
                .order_by_asc(notification::Column::Id)
                .all(db)
                .await;
            let told = told.unwrap().into_iter();
            told.map(|told| told.message).collect::<Vec<_>>()
        };

        // Two answers are lost: no outage yet.
        exchange.reachable(false);
        outage::probe(state, close()).await;
        outage::probe(state, close()).await;
        assert!(state.orders.is_open(MarketType::Spot));
        assert!(told().await.is_empty());
        outage::probe(state, close()).await;
        assert!(!state.orders.is_open(MarketType::Spot));
        assert!(!state.orders.is_open(MarketType::Futures));
        // The agent runs on Spot: its user is told of Spot, once.
        outage::probe(state, close()).await;
        assert_eq!(
            told().await,
            [outage::message(MarketType::Spot, outage::Turn::WentDown)]
        );

        // All four roles agree, and the Risk Guard opens nothing.
        desk.run(close(), TimeDelta::seconds(2)).await;
        let decided = desk.decisions().await.remove(0);
        let reason = &decided.final_decision.as_ref().unwrap()["reason"];
        assert_eq!(reason, "risk_guard");
        let guard = decided.risk_guard.as_ref().unwrap();
        assert_eq!(guard["refusals"].as_array().unwrap().len(), 1, "{guard}");
        assert_eq!(guard["refusals"][0]["rule"], "exchange");
        assert_eq!(order::Entity::find().count(db).await.unwrap(), 0);

        // It is back with the first answer.
        exchange.reachable(true);
        outage::probe(state, close()).await;
        assert!(state.orders.is_open(MarketType::Spot));
        assert_eq!(told().await.len(), 2);
        assert_eq!(
            told().await[1],
            outage::message(MarketType::Spot, outage::Turn::CameBack)
        );
        // A maintenance that Binance announces closes the market at once.
        exchange.open_is(MarketType::Spot, false);
        outage::probe(state, close()).await;
        assert!(!state.orders.is_open(MarketType::Spot));
        assert!(state.orders.is_open(MarketType::Futures));
        assert_eq!(told().await.len(), 3);
        exchange.open_is(MarketType::Spot, true);
        outage::probe(state, close()).await;

        // And the next cycle opens.
        let next = close() + TimeDelta::hours(1);
        desk.candle(next);
        desk.run(next, TimeDelta::seconds(2)).await;
        let decided = desk.decisions().await.remove(1);
        assert_eq!(
            decided.final_decision.as_ref().unwrap()["reason"],
            "approved"
        );
        assert_eq!(trade::Entity::find().count(db).await.unwrap(), 1);
    }

    /// AGT-008, ACC-004: a user closes the position of their own agent at
    /// once, in whatever state the agent is, and it stays in that state.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_closes_the_position_of_their_agent() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Spot, agent::Mode::Paper).await;
        let start = floor.start;
        let (user, agent) = (floor.user.id, floor.agent.id);
        let close = async |user: i64, now: DateTime<Utc>| {
            close_position(&floor.state, user, agent, now).await
        };

        assert_eq!(close(user, start).await.unwrap(), Closing::NoPosition);
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        set_state(floor.db(), &floor.agent, agent::State::Stopped).await;

        // Another user's agent is no agent.
        let other = testing::account(floor.db(), "bob", start).await;
        let refused = close(other.id, start + seconds(30)).await;
        assert!(
            matches!(
                refused,
                Err(Error::Agent(agents::Error::Refused(
                    agents::Refusal::NoAgent
                )))
            ),
            "{refused:?}"
        );
        assert!(floor.position().await.is_some());

        assert_eq!(
            close(user, start + seconds(60)).await.unwrap(),
            Closing::Closed
        );
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::User));
        // The price, worse by 0.05%.
        assert_eq!(closed.exit_price, Some(decimal("49976.49925")));
        assert_eq!(closed.closed_at, Some(start + seconds(60)));
        let quantity = decimal("0.02");
        assert_eq!(
            floor.told_of_orders().await,
            [
                (Kind::Market, State::Filled, quantity),
                (Kind::StopLoss, State::Canceled, quantity),
                (Kind::TakeProfit, State::Canceled, quantity),
                (Kind::Market, State::Filled, quantity),
            ]
        );
        assert_eq!(floor.agent_state().await, agent::State::Stopped);
        // SEC-009: each request is in the audit trail, with who made it,
        // and so is what became of it. What another user asked for of this
        // agent is no request.
        let requested = floor.audited("position_close_requested").await;
        let asked: Vec<_> = requested
            .iter()
            .map(|event| (event.actor_user_id, event.details.clone().unwrap()))
            .collect();
        let request = json!({ "user": user, "agent": agent });
        assert_eq!(
            asked,
            [(Some(user), request.clone()), (Some(user), request)]
        );
        let audited = floor.audited("position_close_ended").await;
        let outcomes: Vec<_> = audited
            .iter()
            .map(|event| {
                (
                    event.actor_user_id,
                    event.details.as_ref().unwrap()["outcome"].clone(),
                )
            })
            .collect();
        assert_eq!(
            outcomes,
            [
                (Some(user), json!("no_position")),
                (Some(user), json!("closed"))
            ]
        );
        // The request is written before anything is done, and its end after.
        let order: Vec<i64> = requested
            .iter()
            .chain(&audited)
            .map(|event| event.id)
            .collect();
        assert!(
            order[0] < order[2] && order[2] < order[1] && order[1] < order[3],
            "{order:?}"
        );
        let (_, message) = floor.notified().await.pop().unwrap();
        assert!(message.ends_with("Closed by you."), "{message}");
    }

    /// ADM-001: nothing opens for a suspended account. A limit entry of it
    /// that still rests is cancelled at the next pass, whether the pass
    /// follows or reconciles, and the price that reaches it later opens no
    /// position.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_resting_entry_of_a_suspended_account_is_cancelled() {
        let _turn = testing::TURN.lock().await;
        for (mode, thorough) in [(agent::Mode::Paper, false), (agent::Mode::Live, true)] {
            let floor = floor(MarketType::Futures, mode).await;
            let start = floor.start;
            let at = |minutes: i64| start + TimeDelta::minutes(minutes);
            let states = async || {
                let orders = floor.orders().await.into_iter();
                orders
                    .map(|order| (order.kind, order.state))
                    .collect::<Vec<_>>()
            };
            let pass = async |now| {
                if thorough {
                    floor.reconcile(now).await;
                } else {
                    floor.follow(now).await;
                }
            };
            let short = open(Direction::Short, Some("50500"), ("51000", "49000"), "0.02");
            let carried_out = floor.carry_out(&short, start + seconds(2)).await;
            assert_eq!(carried_out, Outcome::Done, "{mode:?}");
            // It rests while the account is active.
            pass(start + seconds(5)).await;
            assert_eq!(states().await, [(Kind::Limit, State::New)], "{mode:?}");

            let admin = testing::account(floor.db(), "grace", start).await;
            let id = floor.user.id;
            let suspended = suspension::suspend(&floor.state, &admin, id, "", start + seconds(10));
            assert_eq!(suspended.await.unwrap().agents_paused, 1, "{mode:?}");
            assert_eq!(states().await, [(Kind::Limit, State::New)], "{mode:?}");
            pass(start + seconds(15)).await;
            assert_eq!(states().await, [(Kind::Limit, State::Canceled)], "{mode:?}");
            if mode == agent::Mode::Live {
                assert!(floor.fakes.exchange.resting().is_empty());
            }

            // The price reaches it afterwards.
            floor.minutes(vec![
                minute(at(1), ["50000", "50499.9", "49900", "50400"]),
                minute(at(2), ["50400", "50600", "50300", "50550"]),
            ]);
            pass(at(3) + seconds(5)).await;
            assert_eq!(floor.position().await, None, "{mode:?}");
            assert_eq!(states().await, [(Kind::Limit, State::Canceled)], "{mode:?}");
        }
    }

    /// REL-002, REL-003: when the service stops, no entry rests on. What an
    /// entry has filled by then is a position under its protective orders,
    /// and the rest of it is cancelled. An entry that cannot be cancelled
    /// is cancelled when the service starts again, and what it filled
    /// meanwhile is protected then.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_stop_of_the_service_cancels_the_entries_that_rest() {
        let _turn = testing::TURN.lock().await;
        let mut floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let start = floor.start;
        let quantity = decimal("0.02");
        let limit = open(Direction::Long, Some("49900"), ("49000", "52000"), "0.02");
        let rests = [(Kind::Limit, Some(decimal("49900")), quantity)];
        let unreachable = || ExchangeError::Unavailable("HTTP 503".to_owned());

        // Nothing rests: a stop finds nothing to do, and asks nobody.
        let calls = floor.fakes.exchange.calls().len();
        assert_eq!(at_stop(&floor.state, start).await, Stopped::default());
        assert_eq!(floor.fakes.exchange.calls().len(), calls);

        // An entry rests when the service stops: it is cancelled.
        assert_eq!(floor.carry_out(&limit, start).await, Outcome::Done);
        assert_eq!(floor.resting(), rests);
        let stopped = at_stop(&floor.state, start + seconds(30)).await;
        assert_eq!(
            stopped,
            Stopped {
                entries: 1,
                left: 0
            }
        );
        assert!(floor.resting().is_empty());
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Limit, State::Canceled, quantity)]
        );
        assert_eq!(floor.position().await, None);
        // The service cancelled it itself: when it starts again, that is no
        // difference from the exchange.
        floor.restart();
        floor.reconcile(start + seconds(60)).await;
        assert_eq!(floor.agent_state().await, agent::State::Running);
        assert!(floor.audited("reconciliation_difference").await.is_empty());

        // The exchange cannot be asked to cancel the next one: it rests on,
        // and its cancellation is recorded as asked for.
        let second = start + seconds(120);
        assert_eq!(floor.carry_out(&limit, second).await, Outcome::Done);
        floor.fakes.exchange.fail("cancel", unreachable());
        let stopped = at_stop(&floor.state, second + seconds(30)).await;
        assert_eq!(
            stopped,
            Stopped {
                entries: 1,
                left: 1
            }
        );
        assert_eq!(floor.resting(), rests);
        let entry = floor.orders().await.pop().unwrap();
        assert_eq!(entry.state, State::New);
        assert_eq!(entry.cancel_requested_at, Some(second + seconds(30)));
        // While the service is down, the price reaches it in part. The
        // first pass after the start cancels the rest, and protects what
        // was filled (RSK-004).
        floor.restart();
        let part = decimal("0.008");
        let exchange = &floor.fakes.exchange;
        exchange.fill_part(&entry.client_order_id, part, decimal("49900"), second);
        let cancels = floor.called("cancel");
        floor.follow(second + seconds(300)).await;
        assert_eq!(floor.called("cancel"), cancels + 1);
        let position = floor.position().await.unwrap();
        assert_eq!(
            (position.quantity, position.entry_price),
            (part, decimal("49900"))
        );
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), part),
                (Kind::TakeProfit, Some(decimal("52000")), part),
            ]
        );
        let entry = floor.orders().await.remove(1);
        assert_eq!(
            (entry.state, entry.filled_quantity),
            (State::Canceled, part)
        );
        assert_eq!(floor.agent_state().await, agent::State::Running);
        assert!(floor.audited("reconciliation_difference").await.is_empty());

        // A stop leaves a position and its protective orders as they are:
        // they need no service (REL-002).
        let calls = floor.fakes.exchange.calls().len();
        let third = second + seconds(600);
        assert_eq!(at_stop(&floor.state, third).await, Stopped::default());
        assert_eq!(floor.fakes.exchange.calls().len(), calls);
        assert_eq!(floor.resting().len(), 2);

        // An entry that is filled in part when the service stops, and that
        // the service has not seen filled: the rest is cancelled, and what
        // is filled is protected before the service is gone.
        let floor = self::floor(MarketType::Futures, agent::Mode::Live).await;
        let start = floor.start;
        assert_eq!(floor.carry_out(&limit, start).await, Outcome::Done);
        let entry = floor.orders().await.remove(0);
        let exchange = &floor.fakes.exchange;
        exchange.fill_part(&entry.client_order_id, part, decimal("49900"), start);
        let stopped = at_stop(&floor.state, start + seconds(30)).await;
        assert_eq!(
            stopped,
            Stopped {
                entries: 1,
                left: 0
            }
        );
        assert_eq!(floor.position().await.unwrap().quantity, part);
        assert_eq!(
            floor.resting(),
            [
                (Kind::StopLoss, Some(decimal("49000")), part),
                (Kind::TakeProfit, Some(decimal("52000")), part),
            ]
        );

        // A market entry does not rest. One whose answer was lost when the
        // service stops stays as it is recorded, on its way: the next start
        // asks after it (EXC-005).
        let floor = self::floor(MarketType::Futures, agent::Mode::Live).await;
        let start = floor.start;
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let exchange = &floor.fakes.exchange;
        exchange.lose_answer("place", ExchangeError::Timeout);
        exchange.fail("order", unreachable());
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        let on_its_way = [(Kind::Market, State::Pending, quantity)];
        assert_eq!(floor.told_of_orders().await, on_its_way);
        let calls = exchange.calls().len();
        let stopped = at_stop(&floor.state, start + seconds(5)).await;
        assert_eq!(stopped, Stopped::default());
        assert_eq!(exchange.calls().len(), calls);
        assert_eq!(floor.told_of_orders().await, on_its_way);

        // EXC-011: a Paper entry is cancelled as well. The price that
        // reaches it while the service is down opens no position.
        let floor = self::floor(MarketType::Futures, agent::Mode::Paper).await;
        let start = floor.start;
        let at = |minutes: i64| start + TimeDelta::minutes(minutes);
        let short = open(Direction::Short, Some("50500"), ("51000", "49000"), "0.02");
        assert_eq!(
            floor.carry_out(&short, start + seconds(2)).await,
            Outcome::Done
        );
        let stopped = at_stop(&floor.state, start + seconds(30)).await;
        assert_eq!(
            stopped,
            Stopped {
                entries: 1,
                left: 0
            }
        );
        assert_eq!(
            floor.told_of_orders().await,
            [(Kind::Limit, State::Canceled, quantity)]
        );
        floor.minutes(vec![minute(at(1), ["50400", "50600", "50300", "50550"])]);
        floor.follow(at(3)).await;
        assert_eq!(floor.position().await, None);
        assert!(floor.fakes.exchange.calls().is_empty());
    }

    /// REL-001: a limit entry belongs to the candle that it was decided
    /// at. Where no cycle of the next candle cancels it, because the
    /// service was down at the close or the cycle did not come, the follow
    /// loop does. A missed cycle is not replayed, and its entry does not
    /// rest on either.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_entry_does_not_outlive_its_candle() {
        let _turn = testing::TURN.lock().await;
        let limit = open(Direction::Long, Some("49900"), ("49000", "52000"), "0.02");
        let quantity = decimal("0.02");
        for mode in [agent::Mode::Live, agent::Mode::Paper] {
            let mut floor = floor(MarketType::Futures, mode).await;
            let start = floor.start;
            let live = mode == agent::Mode::Live;
            // The candle of the agent closes 40 minutes after the start.
            let close = Timeframe::H1.next_close(start);
            assert_eq!(close, start + TimeDelta::minutes(40));
            let states = async |floor: &Floor| {
                let orders = floor.orders().await.into_iter();
                orders
                    .map(|order| (order.kind, order.state))
                    .collect::<Vec<_>>()
            };

            // Within its candle the entry rests.
            let decided = start + seconds(2);
            assert_eq!(floor.carry_out(&limit, decided).await, Outcome::Done);
            floor.follow(close - seconds(1)).await;
            assert_eq!(
                states(&floor).await,
                [(Kind::Limit, State::New)],
                "{mode:?}"
            );
            // The candle closes, and no cycle comes: the next pass cancels
            // the entry.
            floor.follow(close).await;
            assert_eq!(
                states(&floor).await,
                [(Kind::Limit, State::Canceled)],
                "{mode:?}"
            );
            assert!(floor.resting().is_empty(), "{mode:?}");
            assert_eq!(floor.position().await, None, "{mode:?}");
            // That is nothing that its user must be told.
            assert_eq!(floor.agent_state().await, agent::State::Running);
            assert!(floor.audited("reconciliation_difference").await.is_empty());
            assert!(floor.notified().await.is_empty(), "{mode:?}");

            // The service breaks off with an entry resting, and is down
            // when its candle closes. The first pass after the start
            // cancels the entry, whichever pass it is.
            let second = close + seconds(2);
            assert_eq!(floor.carry_out(&limit, second).await, Outcome::Done);
            floor.restart();
            let back = Timeframe::H1.next_close(second) + TimeDelta::minutes(7);
            floor.follow(back).await;
            assert_eq!(
                states(&floor).await[1..],
                [(Kind::Limit, State::Canceled)],
                "{mode:?}"
            );
            assert!(floor.resting().is_empty(), "{mode:?}");
            assert_eq!(floor.agent_state().await, agent::State::Running);
            assert!(floor.audited("reconciliation_difference").await.is_empty());
            // One of the candle that has not closed rests on after a
            // restart.
            let third = back + seconds(2);
            assert_eq!(floor.carry_out(&limit, third).await, Outcome::Done);
            floor.restart();
            floor.follow(third + seconds(5)).await;
            floor.reconcile(third + seconds(10)).await;
            assert_eq!(
                states(&floor).await[2..],
                [(Kind::Limit, State::New)],
                "{mode:?}"
            );
            assert_eq!(floor.resting().len(), usize::from(live), "{mode:?}");
            let entry = floor.orders().await.pop().unwrap();
            assert_eq!(entry.quantity, quantity);
        }
    }

    /// REL-001: after a restart the account of an agent is read before
    /// anything is sent for it, whatever comes first: a pass of the follow
    /// loop, its cycle, or its user who closes the position. While the
    /// account cannot be read, nothing is sent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn after_a_restart_the_account_is_read_before_anything_is_sent() {
        let _turn = testing::TURN.lock().await;
        let mut floor = floor(MarketType::Futures, agent::Mode::Live).await;
        let start = floor.start;
        let quantity = decimal("0.02");
        let long = open(Direction::Long, None, ("49000", "52000"), "0.02");
        let unreachable = || ExchangeError::Unavailable("HTTP 503".to_owned());
        assert_eq!(floor.carry_out(&long, start).await, Outcome::Done);
        assert_eq!(floor.resting().len(), 2);
        assert_eq!(floor.called("holding"), 1);
        // The account was read: a pass follows the orders, and reads it no
        // more.
        floor.follow(start + seconds(5)).await;
        assert_eq!(floor.called("holding"), 1);

        // The service starts again. Meanwhile the stop-loss of the position
        // was cancelled on Binance, and the position was closed there.
        floor.restart();
        let exchange = &floor.fakes.exchange;
        for order in exchange.resting() {
            exchange.cancel_outside(&order.client_order_id);
        }
        exchange.holds(MarketType::Futures, "BTCUSDT", nothing());
        // What was sent so far: orders, protective orders, cancellations.
        let sent = |floor: &Floor| ["place", "protect", "cancel"].map(|call| floor.called(call));
        let before = sent(&floor);

        // The account cannot be read. A pass of the follow loop finds the
        // stop-loss gone, and places none for a position that it has not
        // seen on the account.
        let second = start + seconds(600);
        exchange.fail("holding", unreachable());
        floor.follow(second).await;
        assert_eq!(floor.called("holding"), 2);
        assert_eq!(sent(&floor), before);
        assert!(floor.position().await.is_some());
        // The cycle of the agent: nothing either.
        exchange.fail("holding", unreachable());
        let (state, agent, listing) = (&floor.state, &floor.agent, &floor.listing);
        let followed = before_cycle(state, agent, listing, second + seconds(5)).await;
        assert!(matches!(followed, Err(Error::Exchange(_))), "{followed:?}");
        assert_eq!(floor.called("holding"), 3);
        assert_eq!(sent(&floor), before);
        // Its user closes the position: it is not closed now, and no order
        // is sent that would sell what the account may not hold.
        exchange.fail("holding", unreachable());
        let third = second + seconds(10);
        let closing = close_position(state, floor.user.id, agent.id, third);
        assert_eq!(closing.await.unwrap(), Closing::Unavailable);
        assert_eq!(floor.called("holding"), 4);
        assert_eq!(sent(&floor), before);
        assert!(floor.position().await.is_some());

        // The account can be read: the position is found closed, and is
        // recorded so. Nothing is placed for it.
        let fourth = second + seconds(15);
        let closing = close_position(state, floor.user.id, agent.id, fourth);
        assert_eq!(closing.await.unwrap(), Closing::NoPosition);
        assert_eq!(floor.called("holding"), 5);
        assert_eq!(sent(&floor), before);
        assert_eq!(floor.position().await, None);
        let closed = floor.trade().await;
        assert_eq!(closed.exit_reason, Some(ExitReason::External));
        assert_eq!(closed.quantity, quantity);
        // EXC-007, EXC-008: its user is told, and the agent is paused.
        assert_eq!(floor.agent_state().await, agent::State::Paused);
        let audited = floor.audited("reconciliation_difference").await;
        assert_eq!(audited.len(), 1);
        let differences = &audited[0].details.as_ref().unwrap()["differences"];
        let differences = differences.as_array().unwrap();
        assert!(
            differences.contains(&json!("position_closed")),
            "{differences:?}"
        );
        // Read once: the next pass follows the orders.
        floor.follow(fourth + seconds(5)).await;
        assert_eq!(floor.called("holding"), 5);
    }

    /// Service health is told of every pass: of order following, and of
    /// reconciliation too when the pass reconciles.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_pass_is_told_to_service_health() {
        let _turn = testing::TURN.lock().await;
        let floor = floor(MarketType::Futures, agent::Mode::Paper).await;
        let work = &floor.state.work;
        let none = crate::health::Passes {
            last: None,
            failed_at: None,
        };
        assert_eq!(work.of(Job::Orders), none);
        assert_eq!(work.of(Job::Reconciliation), none);

        floor.follow(floor.start + seconds(5)).await;
        let followed = work.of(Job::Orders);
        assert!(matches!(followed.last, Some((_, false))), "{followed:?}");
        assert_eq!(followed.failed_at, None);
        assert_eq!(work.of(Job::Reconciliation), none);

        floor.reconcile(floor.start + seconds(10)).await;
        let reconciled = work.of(Job::Reconciliation);
        assert!(
            matches!(reconciled.last, Some((_, false))),
            "{reconciled:?}"
        );
        assert!(work.of(Job::Orders).last >= followed.last);
    }
}
