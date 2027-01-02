//! Entry experience (ENX-001 to ENX-012): each provider's measured record on
//! entries. Whether a proposed entry became a position, at what price, and
//! how the price moved after it.
//!
//! - **Recorded.** A decision cycle whose Strategist proposes to open a
//!   position writes an entry proposal ([`record`]): the proposal as the
//!   Strategist wrote it, the price at the decision, and the models that
//!   hold the Strategist and the Risk Reviewer roles (ENX-001, ENX-006). The
//!   stances of the cycle link it to the analysts. It keeps the volatility
//!   measure of the cycle too, which stop-loss experience tells the distance
//!   of a stop-loss by (SLX-001).
//! - **Settled.** [`settle`] says what became of the proposal, once the
//!   records tell: the position that it opened, with the average fill price
//!   and its time, or the cause for which it opened none. It reads the
//!   records and decides nothing, so that it gives the same answer when it
//!   is asked again, and after a restart. Of a proposal that the Risk Guard
//!   refused it says whether a rule on the stop-loss was among those broken
//!   (SLX-008).
//! - **Measured.** [`sweep`] measures every entry whose follow-up window has
//!   passed, by the rule of [`measuring`]: of a position how the price moved
//!   while it was open and after it closed, and of a proposal that opened
//!   none what it would have come to (ENX-002 to ENX-005). Of a position it
//!   measures as well what the price reached first after its exit, and what
//!   its first levels would have come to where one of them was moved: what
//!   [stop-loss experience](super::stop_losses) reports (SLX-002). Where its
//!   take-profit was moved, it measures how far the price went in its favor
//!   since, for [take-profit experience](super::take_profits) (TPX-002).
//! - **Reported.** [`report`] counts what is measured of each model in each
//!   role (ENX-007 to ENX-010), and by provider for the comparison
//!   (ENX-012).
//! - **Told.** [`summary`] says in a few lines what a model's own entries
//!   came to, for its prompt as Strategist or Risk Reviewer (ENX-011).
//!
//! # What became of a proposal
//!
//! A position whose trade names the cycle of the proposal was opened by it.
//! While the entry order of the cycle may still be filled, the proposal
//! waits. Otherwise it opened none, for one of these causes:
//!
//! | Cause | Where |
//! |---|---|
//! | Rejected | the Risk Reviewer rejected the proposal |
//! | Risk Guard | the Risk Guard refused the plan |
//! | Price moved | the market entry was abandoned under RSK-007 |
//! | Not filled | the limit entry was cancelled or expired with nothing filled: an entry lasts one candle |
//! | Cycle failed | a call failed, a role could not be asked, the AI budget was used up, or the cycle ended by its deadline, a stop of the service or an error |
//! | Unfit | the levels were on the wrong side of the entry, or the agent held a position already |
//! | Not placed | the exchange could not be asked or declined the order, the records were not reconciled, or the agent no longer ran |
//!
//! The first five are the causes that ENX-001 names. The last two are what
//! else the service does with a proposal.
//!
//! # When an entry is measured
//!
//! [`run`] sweeps once a minute. An entry is due once its follow-up window
//! has passed and the candles of it have closed: of a position after it
//! closed, of a proposal that opened none after its cycle decided. Entries
//! on the same market and pair whose times overlap share one read of the
//! candles, which are read as public market data within the request limits
//! of the exchange (EXC-002, EXC-009). Where the exchange cannot be read,
//! or holds no candle of the time, the entries wait for the next sweep. One
//! that could not be measured for thirty days after its window is left as
//! it is.
//!
//! Only a position that an entry proposal opened is measured: one that was
//! opened before the service recorded proposals has none.
//!
//! A sweep is given the time it happens at, so that a test decides it.

use std::collections::BTreeMap;

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, ExprTrait, FromQueryResult,
    JoinType, QueryFilter, QueryOrder, QuerySelect, QueryTrait, RelationTrait, Set,
    prelude::{Decimal, Expr},
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use crate::{
    AppState,
    config::ExperienceSettings,
    db::entity::{
        agent,
        decision::{self, Action, Status},
        entry_proposal::{self, Cause, EntryType},
        order,
        protective_order_change::{self, Level},
        trade::{self, Direction, ExitReason},
        trade_measurement,
    },
    decisions::Reason,
    exchange::{Candle, ExchangeError, Interval, MarketType},
    health::Job,
    logging,
    orders::paper,
    prompts::output::{Answer, name},
    risk::Verdict,
    scheduler::{self, Timeframe},
};

pub mod measuring;
pub mod report;
pub mod summary;

/// How long the service waits between two sweeps.
pub const EVERY: TimeDelta = TimeDelta::minutes(1);

/// How long after the last candle of a follow-up window has closed its
/// entry is measured: the exchange has the candle by then.
pub(super) const SETTLE: TimeDelta = TimeDelta::seconds(30);

/// How long after its follow-up window an entry is still measured, and how
/// long after its cycle a proposal is still settled. One that could not be
/// by then is left as it is.
pub(super) const GIVE_UP: TimeDelta = TimeDelta::days(30);

/// How many candles one read asks the exchange for: within what one request
/// returns.
const CHUNK: u32 = 900;

/// How many reads of candles a sweep makes before it leaves the rest to the
/// next one: the request limit of the exchange serves the decision cycles
/// and the orders first (EXC-009). The reads of entries that share them are
/// finished.
pub(super) const MOST_READS: u32 = 60;

/// What a Strategist proposes where it proposes to open a position, as it
/// wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    pub direction: Direction,
    pub entry_type: EntryType,
    /// The limit price. None of a market entry.
    pub entry: Option<Decimal>,
    pub stop_loss: Decimal,
    pub take_profit: Decimal,
}

impl Proposed {
    /// What `proposal` proposes to open. None where it opens nothing.
    ///
    /// A checked answer that opens a position holds both levels. One that
    /// is not a price is kept as 0, which nothing is measured by.
    pub fn of(proposal: &Answer) -> Option<Self> {
        let direction = match proposal.action()? {
            Action::OpenLong => Direction::Long,
            Action::OpenShort => Direction::Short,
            Action::Close | Action::Adjust | Action::Hold => return None,
        };
        let at_limit = proposal.enters_at_limit().unwrap_or(false);
        Some(Self {
            direction,
            entry_type: if at_limit {
                EntryType::Limit
            } else {
                EntryType::Market
            },
            entry: proposal.price(name::ENTRY_PRICE).filter(|_| at_limit),
            stop_loss: proposal.price(name::STOP_LOSS).unwrap_or_default(),
            take_profit: proposal.price(name::TAKE_PROFIT).unwrap_or_default(),
        })
    }
}

/// Records that the cycle `decision` of `agent` proposed to open a position
/// (ENX-001): `proposed`, at the price `price`, by the Strategist model
/// `strategist`, for the Risk Reviewer model `risk_reviewer` to review.
/// `volatility` is the volatility measure in the snapshot of the cycle,
/// which the distance of the stop-loss is told by (SLX-001).
pub async fn record(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    decision: &decision::Model,
    proposed: &Proposed,
    (price, volatility): (Decimal, Option<Decimal>),
    (strategist, risk_reviewer): (i64, i64),
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    entry_proposal::ActiveModel {
        user_id: Set(agent.user_id),
        agent_id: Set(agent.id),
        decision_id: Set(decision.id),
        mode: Set(agent.mode),
        market_type: Set(agent.market_type),
        timeframe: Set(agent.timeframe),
        pair: Set(agent.pair.clone()),
        direction: Set(proposed.direction),
        entry_type: Set(proposed.entry_type),
        strategist_model_id: Set(strategist),
        risk_reviewer_model_id: Set(risk_reviewer),
        decided_at: Set(decision.candle_close_at),
        decision_price: Set(price),
        volatility: Set(volatility),
        proposed_entry: Set(proposed.entry),
        proposed_stop_loss: Set(proposed.stop_loss),
        proposed_take_profit: Set(proposed.take_profit),
        placed_entry: Set(None),
        placed_stop_loss: Set(None),
        placed_take_profit: Set(None),
        trade_id: Set(None),
        fill_price: Set(None),
        filled_at: Set(None),
        cause: Set(None),
        stop_loss_refused: Set(None),
        settled_at: Set(None),
        first_reached: Set(None),
        ambiguous: Set(None),
        moved_in_favor: Set(None),
        hypothetical_result: Set(None),
        interval: Set(None),
        rule_version: Set(None),
        measured_at: Set(None),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}

/// Why a proposal opened no position, where its cycle ended for `reason`
/// and `entry` is the order that the cycle placed for it, if it placed one
/// (ENX-001).
///
/// The order tells first: a cycle may end for a reason of its own after its
/// order has gone out (REL-003).
pub fn cause(reason: Option<Reason>, entry: Option<&order::Model>) -> Cause {
    use order::{Kind, State};

    if let Some(order) = entry {
        // An entry lasts one candle: the cycle after it cancels what rests.
        let rested =
            order.kind == Kind::Limit && matches!(order.state, State::Canceled | State::Expired);
        return if rested {
            Cause::NotFilled
        } else {
            Cause::NotPlaced
        };
    }
    match reason {
        Some(Reason::Rejected) => Cause::Rejected,
        Some(Reason::RiskGuard) => Cause::RiskGuard,
        Some(Reason::PriceMoved) => Cause::PriceMoved,
        Some(Reason::Levels | Reason::DoesNotApply) => Cause::Unfit,
        Some(
            Reason::ExchangeUnavailable
            | Reason::OrderRefused
            | Reason::NotReconciled
            | Reason::NotRunning
            // Approved, and no order of it is on record.
            | Reason::Approved,
        ) => Cause::NotPlaced,
        Some(
            Reason::CallFailed
            | Reason::CannotDecide
            | Reason::AiBudget
            | Reason::NoSnapshot
            | Reason::Deadline
            | Reason::Shutdown
            | Reason::Restart
            | Reason::Internal
            // Neither is the ending of a cycle whose Strategist proposed to
            // open a position.
            | Reason::ProposedHold
            | Reason::PreviousRunning,
        )
        | None => Cause::CycleFailed,
    }
}

/// Says what became of the proposal of the cycle `decision_id`, if it has
/// one that is not settled and the records tell (ENX-001). Returns whether
/// it settled one.
pub async fn settle(
    db: &impl ConnectionTrait,
    decision_id: i64,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    let proposal = entry_proposal::Entity::find()
        .filter(entry_proposal::Column::DecisionId.eq(decision_id))
        .filter(entry_proposal::Column::SettledAt.is_null())
        .one(db)
        .await?;
    match proposal {
        Some(proposal) => became(db, &proposal, now).await,
        None => Ok(false),
    }
}

/// Writes what became of `proposal`, which is not settled, if the records
/// tell. Returns whether they did.
async fn became(
    db: &impl ConnectionTrait,
    proposal: &entry_proposal::Model,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    use entry_proposal::Column as Proposal;

    // The order that the cycle placed to enter with. Its protective orders
    // are of other kinds.
    let entry = order::Entity::find()
        .filter(order::Column::DecisionId.eq(proposal.decision_id))
        .filter(order::Column::Kind.is_in([order::Kind::Market, order::Kind::Limit]))
        .filter(order::Column::Side.eq(proposal.direction.entry_side()))
        .order_by_asc(order::Column::Id)
        .one(db)
        .await?;
    // It may still be filled, or filled further: the average fill price is
    // not final.
    if entry.as_ref().is_some_and(|order| order.state.is_open()) {
        return Ok(false);
    }
    let opened = trade::Entity::find()
        .filter(trade::Column::EntryDecisionId.eq(proposal.decision_id))
        .order_by_asc(trade::Column::Id)
        .one(db)
        .await?;
    let (cause, stop_loss_refused) = match &opened {
        Some(_) => (None, None),
        None => {
            // What is filled is a position: its trade is being written.
            let filled = |order: &order::Model| order.filled_quantity > Decimal::ZERO;
            if entry.as_ref().is_some_and(filled) {
                return Ok(false);
            }
            let ended = decision::Entity::find_by_id(proposal.decision_id)
                .one(db)
                .await?
                .filter(|decision| decision.status != Status::Running);
            let Some(ended) = ended else {
                return Ok(false);
            };
            let reason = ended
                .final_decision
                .as_ref()
                .and_then(|decided| decided.get("reason"))
                .and_then(Value::as_str)
                .and_then(Reason::named);
            let cause = cause(reason, entry.as_ref());
            // SLX-008: whether the Risk Guard refused the stop-loss, or
            // the plan for a rule that its stop-loss is not checked on.
            let verdict = ended.risk_guard.as_ref();
            let refused = (cause == Cause::RiskGuard)
                .then(|| verdict.is_some_and(Verdict::refused_the_stop_loss));
            (Some(cause), refused)
        }
    };
    let placed = entry.as_ref();
    let written = entry_proposal::Entity::update_many()
        .col_expr(
            Proposal::PlacedEntry,
            Expr::value(placed.and_then(|order| order.price)),
        )
        .col_expr(
            Proposal::PlacedStopLoss,
            Expr::value(placed.and_then(|order| order.stop_loss)),
        )
        .col_expr(
            Proposal::PlacedTakeProfit,
            Expr::value(placed.and_then(|order| order.take_profit)),
        )
        .col_expr(
            Proposal::TradeId,
            Expr::value(opened.as_ref().map(|trade| trade.id)),
        )
        .col_expr(
            Proposal::FillPrice,
            Expr::value(opened.as_ref().map(|trade| trade.entry_price)),
        )
        .col_expr(
            Proposal::FilledAt,
            Expr::value(opened.as_ref().map(|trade| trade.opened_at)),
        )
        .col_expr(Proposal::Cause, Expr::value(cause))
        .col_expr(Proposal::StopLossRefused, Expr::value(stop_loss_refused))
        .col_expr(Proposal::SettledAt, Expr::value(Some(now)))
        .filter(Proposal::Id.eq(proposal.id))
        .filter(Proposal::SettledAt.is_null())
        .exec(db)
        .await?;
    Ok(written.rows_affected == 1)
}

/// What one sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// The proposals that were settled.
    pub settled: u64,
    /// The entries that were measured: positions, and proposals that opened
    /// none.
    pub measured: u64,
    /// The entries that are due and wait for the next sweep: the exchange
    /// could not be read, holds no candle of their time, or was asked often
    /// enough by this sweep.
    pub waiting: u64,
}

/// Sweeps at start-up and then once a minute, until `shutdown`.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    loop {
        let one_sweep = async {
            match sweep(&state, Utc::now(), &shutdown).await {
                Ok(Swept {
                    settled: 0,
                    measured: 0,
                    waiting: 0,
                }) => tracing::debug!("no entry was due to be measured"),
                Ok(swept) => tracing::info!(
                    settled = swept.settled,
                    measured = swept.measured,
                    waiting = swept.waiting,
                    "entry sweep finished"
                ),
                // Nothing is lost: what this sweep left is still due at the
                // next one.
                Err(error) => {
                    state.work.failed(Job::Measuring, Utc::now());
                    tracing::warn!(%error, "entry sweep failed; retrying at the next");
                    return;
                }
            }
            state.work.done(Job::Measuring, Utc::now());
        };
        // The entries of one sweep share an identifier (LOG-003).
        let id = logging::correlation_id();
        one_sweep
            .instrument(tracing::info_span!("entry_sweep", correlation_id = %id))
            .await;
        if !scheduler::sleep_until(Utc::now() + EVERY, &shutdown).await {
            return;
        }
    }
}

/// How long the follow-up window of an agent of `timeframe` is (ENX-004).
pub fn window(timeframe: Timeframe, settings: &ExperienceSettings) -> TimeDelta {
    let candles = settings.follow_up_candles.get();
    TimeDelta::seconds(timeframe.seconds()) * i32::try_from(candles).unwrap_or(i32::MAX)
}

/// A position that an entry proposal opened, closed and not yet measured.
#[derive(Debug, FromQueryResult)]
struct Position {
    trade_id: i64,
    user_id: i64,
    market_type: MarketType,
    pair: String,
    direction: Direction,
    entry_type: EntryType,
    entry_price: Decimal,
    /// The stop-loss and the take-profit that its entry order carried.
    placed_stop_loss: Option<Decimal>,
    placed_take_profit: Option<Decimal>,
    opened_at: DateTime<Utc>,
    exit_price: Decimal,
    closed_at: DateTime<Utc>,
    /// What closed it.
    exit_reason: Option<ExitReason>,
    /// The stop-loss and the take-profit that were in force when it closed.
    stop_loss: Option<Decimal>,
    take_profit: Option<Decimal>,
}

/// What is measured of an entry.
#[derive(Debug)]
enum Subject {
    Position(Position),
    Proposal(Box<entry_proposal::Model>),
}

/// An entry that is due to be measured, with the time whose candles it is
/// measured from.
#[derive(Debug)]
struct Due {
    timeframe: Timeframe,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    subject: Subject,
}

/// The entries that may share a read of the candles: those of one market,
/// pair and candle length.
type Together = BTreeMap<(&'static str, String, i64), (MarketType, Interval, Vec<Due>)>;

/// Settles every proposal that the records tell of, and measures every
/// entry whose follow-up window has passed at `now` (ENX-001 to ENX-005).
/// Stops early, between two reads of the exchange, once `shutdown` is
/// requested.
///
/// An error is one of the database. The exchange failing is none: the
/// entries wait.
pub async fn sweep(
    state: &AppState,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
) -> Result<Swept, DbErr> {
    let db = &state.db;
    let settings = &state.settings.experience;
    let mut swept = Swept::default();

    // A limit entry is settled once it is filled or its candle has passed,
    // and a cycle that a stop of the service ended once it is ended.
    let unsettled = entry_proposal::Entity::find()
        .filter(entry_proposal::Column::SettledAt.is_null())
        .filter(entry_proposal::Column::DecidedAt.gte(now - GIVE_UP))
        .order_by_asc(entry_proposal::Column::Id)
        .all(db)
        .await?;
    for proposal in &unsettled {
        if became(db, proposal, now).await? {
            swept.settled += 1;
        }
    }

    let mut together = Together::new();
    for timeframe in Timeframe::ALL {
        let interval = settings.measure_interval.get(timeframe);
        let window = window(timeframe, settings);
        // The window has passed, and so has the candle that it ends in.
        let passed_by = now - window - interval.length() - SETTLE;
        let between = (passed_by - GIVE_UP, passed_by);
        let mut due = Vec::new();
        for position in positions(db, timeframe, between).await? {
            due.push(Due {
                timeframe,
                from: position.opened_at,
                until: position.closed_at + window,
                subject: Subject::Position(position),
            });
        }
        for proposal in proposals(db, timeframe, between).await? {
            // One that is not sound is not judged, and needs no candle.
            if !judged_as(&proposal).is_sound() {
                swept.measured += unjudged(db, &proposal, interval, now).await?;
                continue;
            }
            due.push(Due {
                timeframe,
                from: proposal.decided_at,
                until: proposal.decided_at + window,
                subject: Subject::Proposal(Box::new(proposal)),
            });
        }
        for entry in due {
            let (market, pair) = match &entry.subject {
                Subject::Position(position) => (position.market_type, position.pair.clone()),
                Subject::Proposal(proposal) => (proposal.market_type, proposal.pair.clone()),
            };
            let key = (market.slug(), pair, interval.seconds());
            let (_, _, entries) = together
                .entry(key)
                .or_insert_with(|| (market, interval, Vec::new()));
            entries.push(entry);
        }
    }

    let mut reads = 0;
    // Once the exchange holds requests back, it is not asked again by this
    // sweep.
    let mut held_back = false;
    for ((_, pair, _), (market, interval, entries)) in together {
        for cluster in clusters(entries, interval, |entry| (entry.from, entry.until)) {
            let waits = cluster.len() as u64;
            if held_back || reads >= MOST_READS || shutdown.is_cancelled() {
                swept.waiting += waits;
                continue;
            }
            let from = cluster.iter().map(|entry| entry.from).min();
            let until = cluster.iter().map(|entry| entry.until).max();
            let (Some(from), Some(until)) = (from, until) else {
                continue;
            };
            // The candle that a window ends in has closed by then.
            let until = until + interval.length();
            let read = candles(state, market, &pair, interval, (from, until), &mut reads);
            let candles = match read.await {
                Ok(candles) if !candles.is_empty() => candles,
                Ok(_) => {
                    let market = market.slug();
                    tracing::warn!(
                        market,
                        pair,
                        %interval,
                        %from,
                        %until,
                        "the exchange holds no candle to measure an entry by"
                    );
                    swept.waiting += waits;
                    continue;
                }
                Err(error) => {
                    // LOG-005.
                    let market = market.slug();
                    tracing::warn!(
                        market,
                        pair,
                        %interval,
                        %from,
                        %until,
                        %error,
                        "the candles to measure an entry by could not be read"
                    );
                    held_back = matches!(error, ExchangeError::RateLimited | ExchangeError::Banned);
                    swept.waiting += waits;
                    continue;
                }
            };
            for entry in &cluster {
                let window = window(entry.timeframe, settings);
                let measured = match &entry.subject {
                    Subject::Position(position) => {
                        let held = (candles.as_slice(), interval, window);
                        measure_position(state, position, held, now).await?
                    }
                    Subject::Proposal(proposal) => {
                        let held = (candles.as_slice(), interval, window);
                        measure_proposal(state, proposal, held, now).await?
                    }
                };
                if measured {
                    swept.measured += 1;
                } else {
                    swept.waiting += 1;
                }
            }
        }
    }
    Ok(swept)
}

/// `entries` in groups whose times overlap or follow each other within one
/// candle, so that one read of the candles serves each group: in the order
/// of their times. `times` tells from when until when the candles of an
/// entry are needed.
pub(super) fn clusters<T>(
    mut entries: Vec<T>,
    interval: Interval,
    times: impl Fn(&T) -> (DateTime<Utc>, DateTime<Utc>),
) -> Vec<Vec<T>> {
    entries.sort_by_key(&times);
    let mut clusters: Vec<(DateTime<Utc>, Vec<T>)> = Vec::new();
    for entry in entries {
        let (from, entry_until) = times(&entry);
        match clusters.last_mut() {
            Some((until, cluster)) if from <= *until + interval.length() => {
                *until = std::cmp::max(*until, entry_until);
                cluster.push(entry);
            }
            _ => clusters.push((entry_until, vec![entry])),
        }
    }
    clusters.into_iter().map(|(_, cluster)| cluster).collect()
}

/// The candles of `interval` of `pair` on `market` that open at `from` or
/// after it and have closed by `until`, as the exchange holds them: the
/// oldest first. It is asked for [`CHUNK`] candles at a time, from the
/// latest back, and `reads` counts the answers.
pub(super) async fn candles(
    state: &AppState,
    market: MarketType,
    pair: &str,
    interval: Interval,
    (from, until): (DateTime<Utc>, DateTime<Utc>),
    reads: &mut u32,
) -> Result<Vec<Candle>, ExchangeError> {
    let mut held: Vec<Candle> = Vec::new();
    let mut until = until;
    while until > from {
        let left = (until - from).num_seconds() / interval.seconds() + 1;
        let count = std::cmp::min(u32::try_from(left).unwrap_or(u32::MAX), CHUNK);
        let read = state.exchange.candles(market, pair, interval, count, until);
        let mut chunk = read.await?;
        *reads += 1;
        let full = chunk.len() as u64 >= u64::from(count);
        let Some(oldest) = chunk.first().map(|candle| candle.open_time) else {
            break;
        };
        chunk.retain(|candle| candle.open_time >= from);
        chunk.append(&mut held);
        held = chunk;
        // The exchange holds nothing older, or the rest is before the time.
        if !full || oldest <= from {
            break;
        }
        // The candles that had closed by the time the oldest one opened.
        until = oldest;
    }
    Ok(held)
}

/// The closed positions of agents of `timeframe` that an entry proposal
/// opened, that are not measured, and that closed from `from` to `until`:
/// the oldest first.
async fn positions(
    db: &impl ConnectionTrait,
    timeframe: Timeframe,
    (from, until): (DateTime<Utc>, DateTime<Utc>),
) -> Result<Vec<Position>, DbErr> {
    use entry_proposal::Column as Proposal;
    use trade::Column as Trade;

    let of_trade = |column: Trade| Expr::col((trade::Entity, column));
    let measured = trade_measurement::Entity::find()
        .select_only()
        .column(trade_measurement::Column::TradeId)
        .into_query();
    entry_proposal::Entity::find()
        .join(JoinType::InnerJoin, entry_proposal::Relation::Trade.def())
        .select_only()
        .column_as(of_trade(Trade::Id), "trade_id")
        .column(Proposal::UserId)
        .column(Proposal::MarketType)
        .column(Proposal::Pair)
        .column(Proposal::Direction)
        .column(Proposal::EntryType)
        .column_as(of_trade(Trade::EntryPrice), "entry_price")
        .column(Proposal::PlacedStopLoss)
        .column(Proposal::PlacedTakeProfit)
        .column_as(of_trade(Trade::OpenedAt), "opened_at")
        .column_as(of_trade(Trade::ExitPrice), "exit_price")
        .column_as(of_trade(Trade::ClosedAt), "closed_at")
        .column_as(of_trade(Trade::ExitReason), "exit_reason")
        .column_as(of_trade(Trade::StopLoss), "stop_loss")
        .column_as(of_trade(Trade::TakeProfit), "take_profit")
        .filter(Proposal::Timeframe.eq(timeframe))
        .filter(Trade::ExitPrice.is_not_null())
        .filter(Trade::ClosedAt.gte(from))
        .filter(Trade::ClosedAt.lte(until))
        .filter(of_trade(Trade::Id).not_in_subquery(measured))
        .order_by_asc(of_trade(Trade::ClosedAt))
        .order_by_asc(of_trade(Trade::Id))
        .into_model()
        .all(db)
        .await
}

/// The proposals of agents of `timeframe` that opened no position, that are
/// not measured, and whose cycle decided from `from` to `until`: the oldest
/// first.
async fn proposals(
    db: &impl ConnectionTrait,
    timeframe: Timeframe,
    (from, until): (DateTime<Utc>, DateTime<Utc>),
) -> Result<Vec<entry_proposal::Model>, DbErr> {
    use entry_proposal::Column as Proposal;

    entry_proposal::Entity::find()
        .filter(Proposal::Cause.is_not_null())
        .filter(Proposal::MeasuredAt.is_null())
        .filter(Proposal::Timeframe.eq(timeframe))
        .filter(Proposal::DecidedAt.gte(from))
        .filter(Proposal::DecidedAt.lte(until))
        .order_by_asc(Proposal::DecidedAt)
        .order_by_asc(Proposal::Id)
        .all(db)
        .await
}

/// What a Futures position of one unit of the base asset in `direction` on
/// `pair` pays in funding from `from` to `until`, less what it receives, as
/// Paper mode assumes it (EXC-011): nothing on Spot, and nothing where Paper
/// mode charges none. None where the funding cannot be read.
async fn assumed_funding(
    state: &AppState,
    (market, pair): (MarketType, &str),
    direction: Direction,
    (from, until): (DateTime<Utc>, DateTime<Utc>),
) -> Option<Decimal> {
    if market != MarketType::Futures || !state.settings.paper.funding {
        return Some(Decimal::ZERO);
    }
    match state.exchange.funding_history(pair, from, until).await {
        Ok(events) => Some(paper::funding(direction, Decimal::ONE, &events)),
        Err(error) => {
            tracing::warn!(
                pair,
                %error,
                "the funding to judge an entry by could not be read"
            );
            None
        }
    }
}

/// Measures `position` from the candles `held` and stores what is measured,
/// with the version of the rule (ENX-005). Returns whether it did: a
/// position that was measured meanwhile is left as it is, and one whose
/// first levels are judged waits where the funding of a Futures position
/// cannot be read.
async fn measure_position(
    state: &AppState,
    position: &Position,
    (candles, interval, window): (&[Candle], Interval, TimeDelta),
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    let db = &state.db;
    let judged = measuring::Position {
        direction: position.direction,
        entry: position.entry_price,
        stop_loss: position.placed_stop_loss,
        opened_at: position.opened_at,
        exit: position.exit_price,
        closed_at: position.closed_at,
    };
    let measured = measuring::of_position(&judged, candles, interval, window);
    // No candle of its time is among those of the read: it waits.
    let (from, until) = (position.opened_at, position.closed_at + window);
    let of_its_time = |candle: &Candle| candle.open_time >= from && candle.open_time < until;
    if !candles.iter().any(of_its_time) {
        return Ok(false);
    }
    let already = trade_measurement::Entity::find()
        .filter(trade_measurement::Column::TradeId.eq(position.trade_id))
        .one(db)
        .await?;
    if already.is_some() {
        return Ok(false);
    }

    // SLX-004, SLX-007: what the price reached first after the exit.
    let in_force = (position.stop_loss, position.take_profit);
    let after_exit = position
        .exit_reason
        .and_then(|reason| measuring::after_exit(&judged, reason, in_force, candles, window));

    // The moves of its levels, the oldest first.
    let changes = protective_order_change::Entity::find()
        .filter(protective_order_change::Column::TradeId.eq(position.trade_id))
        .order_by_asc(protective_order_change::Column::ChangedAt)
        .order_by_asc(protective_order_change::Column::Id)
        .all(db)
        .await?;
    // TPX-005: how far the price went in its favor while the take-profit
    // stood that was in force at its close, where that one was moved.
    let take_profit_moved_at = changes
        .iter()
        .rfind(|change| change.level == Level::TakeProfit)
        .map(|change| change.changed_at);
    let favorable_since_move = take_profit_moved_at
        .map(|since| measuring::favorable_since(&judged, since, candles, interval));

    // SLX-006: what the levels that it was opened with would have come to,
    // where one of them was moved.
    let moved = !changes.is_empty();
    let mut unmoved = None;
    if moved {
        let settings = &state.settings;
        let assumed = measuring::Assumed {
            slippage_percent: settings.paper.slippage_percent,
            fees: settings.exchange.binance.fees.get(position.market_type),
        };
        let opened_with = position.placed_take_profit;
        let at_limit = position.entry_type == EntryType::Limit;
        let held = (candles, interval, window);
        if let Some(came_to) = measuring::unmoved(&judged, opened_with, at_limit, held, &assumed) {
            let market = (position.market_type, position.pair.as_str());
            let held = (position.opened_at, came_to.held_until);
            let Some(funding) = assumed_funding(state, market, position.direction, held).await
            else {
                return Ok(false);
            };
            unmoved = Some((
                came_to.first_reached,
                came_to.ambiguous,
                came_to.result - funding,
            ));
        }
    }

    trade_measurement::ActiveModel {
        user_id: Set(position.user_id),
        trade_id: Set(position.trade_id),
        interval: Set(interval.to_string()),
        risk: Set(measured.risk),
        adverse_excursion: Set(measured.adverse_excursion),
        favorable_excursion: Set(measured.favorable_excursion),
        first_r: Set(measured.first_r),
        ambiguous: Set(measured.ambiguous),
        follow_up_low: Set(measured.follow_up.map(|(low, _)| low)),
        follow_up_high: Set(measured.follow_up.map(|(_, high)| high)),
        after_exit: Set(after_exit.map(|(first, _)| first)),
        after_exit_ambiguous: Set(after_exit.map(|(_, ambiguous)| ambiguous)),
        unmoved_first: Set(unmoved.map(|(first, _, _)| first)),
        unmoved_ambiguous: Set(unmoved.map(|(_, ambiguous, _)| ambiguous)),
        unmoved_result: Set(unmoved.map(|(_, _, result)| result)),
        favorable_since_move: Set(favorable_since_move),
        rule_version: Set(measuring::RULE_VERSION),
        measured_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(true)
}

/// The entry that a proposal which opened no position is judged at: its
/// limit price, or for a market entry the price at the decision. A limit
/// entry without a price is judged at 0, which is at nothing.
pub fn reference(
    entry_type: EntryType,
    proposed_entry: Option<Decimal>,
    decision_price: Decimal,
) -> Decimal {
    match entry_type {
        EntryType::Limit => proposed_entry.unwrap_or_default(),
        EntryType::Market => decision_price,
    }
}

/// `proposal`, which opened no position, as the rule judges it.
fn judged_as(proposal: &entry_proposal::Model) -> measuring::Proposal {
    let (entry_type, price) = (proposal.entry_type, proposal.decision_price);
    measuring::Proposal {
        direction: proposal.direction,
        at_limit: entry_type == EntryType::Limit,
        entry: reference(entry_type, proposal.proposed_entry, price),
        stop_loss: proposal.proposed_stop_loss,
        take_profit: proposal.proposed_take_profit,
        decided_at: proposal.decided_at,
    }
}

/// Stores that `proposal` was looked at and is not judged: its levels do
/// not stand on their sides of its entry. Returns how many it wrote.
async fn unjudged(
    db: &impl ConnectionTrait,
    proposal: &entry_proposal::Model,
    interval: Interval,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    use entry_proposal::Column as Proposal;

    let written = entry_proposal::Entity::update_many()
        .col_expr(Proposal::Interval, Expr::value(Some(interval.to_string())))
        .col_expr(
            Proposal::RuleVersion,
            Expr::value(Some(measuring::RULE_VERSION)),
        )
        .col_expr(Proposal::MeasuredAt, Expr::value(Some(now)))
        .filter(Proposal::Id.eq(proposal.id))
        .filter(Proposal::MeasuredAt.is_null())
        .exec(db)
        .await?;
    Ok(written.rows_affected)
}

/// Judges `proposal`, which opened no position, by the candles `held` and
/// stores what it would have come to, with the version of the rule
/// (ENX-004, ENX-005). Returns whether it did: where the funding of a
/// Futures position cannot be read, the proposal waits.
async fn measure_proposal(
    state: &AppState,
    proposal: &entry_proposal::Model,
    (candles, interval, window): (&[Candle], Interval, TimeDelta),
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    use entry_proposal::Column as Proposal;

    let settings = &state.settings;
    let assumed = measuring::Assumed {
        slippage_percent: settings.paper.slippage_percent,
        fees: settings.exchange.binance.fees.get(proposal.market_type),
    };
    let judged = judged_as(proposal);
    let Some(came_to) = measuring::of_proposal(&judged, candles, interval, window, &assumed) else {
        // No candle of its window is among those of the read.
        return Ok(false);
    };
    // EXC-011: a Futures position pays and receives funding while it is
    // held.
    let market = (proposal.market_type, proposal.pair.as_str());
    let held = (proposal.decided_at, came_to.held_until);
    let Some(funding) = assumed_funding(state, market, proposal.direction, held).await else {
        return Ok(false);
    };
    let written = entry_proposal::Entity::update_many()
        .col_expr(
            Proposal::FirstReached,
            Expr::value(Some(came_to.first_reached)),
        )
        .col_expr(Proposal::Ambiguous, Expr::value(Some(came_to.ambiguous)))
        .col_expr(
            Proposal::MovedInFavor,
            Expr::value(Some(came_to.moved_in_favor)),
        )
        .col_expr(
            Proposal::HypotheticalResult,
            Expr::value(Some(came_to.result - funding)),
        )
        .col_expr(Proposal::Interval, Expr::value(Some(interval.to_string())))
        .col_expr(
            Proposal::RuleVersion,
            Expr::value(Some(measuring::RULE_VERSION)),
        )
        .col_expr(Proposal::MeasuredAt, Expr::value(Some(now)))
        .filter(Proposal::Id.eq(proposal.id))
        .filter(Proposal::MeasuredAt.is_null())
        .exec(&state.db)
        .await?;
    Ok(written.rows_affected == 1)
}

#[cfg(test)]
pub mod tests {
    use sea_orm::PaginatorTrait;

    use super::*;
    use crate::{
        agents::tests::Ready,
        db::{
            entity::{
                agent::Mode, entry_proposal::Reached, experience_score, trade::ExitReason,
                trade_measurement::FirstR,
            },
            testing,
        },
        decisions::{
            snapshot,
            tests::{ANALYSIS, APPROVAL, Desk, PROPOSAL, SENTIMENT, close, desk},
        },
        exchange::{FundingEvent, Listing},
        experience::{
            report::{By, Filter, Rate},
            tests::REJECTION,
        },
        orders,
        prompts::output,
        provider::Role,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn minutes(count: i64) -> TimeDelta {
        TimeDelta::minutes(count)
    }

    fn hours(count: i64) -> TimeDelta {
        TimeDelta::hours(count)
    }

    /// What a Strategist answers where it proposes to go long at a limit of
    /// 49900, below the price.
    const LIMIT: &str = r#"{"stance": "bullish", "confidence": 0.65, "rationale": "A pullback to support.", "action": "open_long", "entry_type": "limit", "entry_price": "49900", "stop_loss": "49000", "take_profit": "52000"}"#;

    /// What a Strategist answers where it proposes nothing.
    const HOLD: &str = r#"{"stance": "neutral", "confidence": 0.5, "rationale": "Nothing stands out.", "action": "hold"}"#;

    /// The 1-minute candle that opens so many minutes after the first
    /// candle close of a desk, with its open, high, low and close.
    pub fn minute(after: i64, prices: [&str; 4]) -> Candle {
        let [open, high, low, last] = prices.map(decimal);
        Candle {
            open_time: close() + minutes(after),
            open,
            high,
            low,
            close: last,
            volume: Decimal::TEN,
        }
    }

    /// From now on the exchange holds the 1-minute candles `candles`,
    /// beside what a cycle at `at` reads.
    pub fn hold(desk: &Desk, at: DateTime<Utc>, candles: Vec<Candle>) {
        let mut market = snapshot::tests::market(Timeframe::H1, at);
        market.candles.push((Interval::M1, candles));
        desk.fakes.exchange.market(Some(market));
    }

    pub async fn swept(desk: &Desk, at: DateTime<Utc>) -> Swept {
        let shutdown = CancellationToken::new();
        sweep(&desk.state, at, &shutdown).await.unwrap()
    }

    /// One pass of the service over the orders that it follows.
    async fn followed(desk: &Desk, at: DateTime<Utc>) {
        orders::pass(&desk.state, false, true, at, &CancellationToken::new()).await;
    }

    /// Every proposal that is recorded, oldest first.
    async fn proposals(desk: &Desk) -> Vec<entry_proposal::Model> {
        entry_proposal::Entity::find()
            .order_by_asc(entry_proposal::Column::Id)
            .all(&desk.state.db)
            .await
            .unwrap()
    }

    /// The one proposal that is recorded.
    async fn proposal(desk: &Desk) -> entry_proposal::Model {
        let mut recorded = proposals(desk).await;
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        recorded.remove(0)
    }

    fn reads(desk: &Desk) -> Vec<String> {
        desk.fakes.exchange.market_reads()
    }

    /// The four roles answer `said` from now on, in their order.
    fn answer(desk: &Desk, said: [&str; 4]) {
        for (role, said) in Role::ALL.into_iter().zip(said) {
            desk.role(role).always(said);
        }
    }

    /// ENX-001: a proposal is one to open a position, long or short, at the
    /// market or at a limit. Whatever else a Strategist proposes is none.
    #[test]
    fn only_a_proposal_to_open_a_position_is_one() {
        let said = |more: Value| {
            let mut said = serde_json::json!({
                "stance": "bullish", "confidence": 0.7, "rationale": "A setup."
            });
            let more = more.as_object().unwrap().clone();
            said.as_object_mut().unwrap().extend(more);
            output::checked(Role::Strategist, MarketType::Futures, &said.to_string()).unwrap()
        };
        let long = said(serde_json::json!({
            "action": "open_long", "entry_type": "market", "stop_loss": "49000",
            "take_profit": "52000", "leverage": 3
        }));
        assert_eq!(
            Proposed::of(&long),
            Some(Proposed {
                direction: Direction::Long,
                entry_type: EntryType::Market,
                entry: None,
                stop_loss: decimal("49000"),
                take_profit: decimal("52000"),
            })
        );
        let short = said(serde_json::json!({
            "action": "open_short", "entry_type": "limit", "entry_price": "50500",
            "stop_loss": "51000", "take_profit": "49000", "leverage": 3
        }));
        assert_eq!(
            Proposed::of(&short),
            Some(Proposed {
                direction: Direction::Short,
                entry_type: EntryType::Limit,
                entry: Some(decimal("50500")),
                stop_loss: decimal("51000"),
                take_profit: decimal("49000"),
            })
        );
        assert_eq!(
            Proposed::of(&said(serde_json::json!({ "action": "hold" }))),
            None
        );
        assert_eq!(
            Proposed::of(&said(serde_json::json!({ "action": "close" }))),
            None
        );
    }

    /// ENX-001: every way that a cycle ends is one cause for which its
    /// proposal opened no position. An order that the cycle placed tells
    /// first.
    #[test]
    fn every_ending_of_a_cycle_is_a_cause() {
        use Cause::{CycleFailed, NotFilled, NotPlaced, PriceMoved, Rejected, RiskGuard, Unfit};

        let by_reason: Vec<(&str, Cause)> = Reason::ALL
            .into_iter()
            .map(|reason| (reason.slug(), cause(Some(reason), None)))
            .collect();
        let of = |cause: Cause| -> Vec<&str> {
            let caused = by_reason.iter().filter(|(_, known)| *known == cause);
            let mut slugs: Vec<&str> = caused.map(|(slug, _)| *slug).collect();
            slugs.sort_unstable();
            slugs
        };
        // The five that ENX-001 names.
        assert_eq!(of(Rejected), ["rejected"]);
        assert_eq!(of(RiskGuard), ["risk_guard"]);
        assert_eq!(of(PriceMoved), ["price_moved"]);
        for failed in [
            "call_failed",
            "deadline",
            "ai_budget",
            "shutdown",
            "restart",
            "internal",
        ] {
            assert!(of(CycleFailed).contains(&failed), "{failed}");
        }
        // And what else the service does with a proposal.
        assert_eq!(of(Unfit), ["does_not_apply", "levels"]);
        assert_eq!(
            of(NotPlaced),
            [
                "approved",
                "exchange_unavailable",
                "not_reconciled",
                "not_running",
                "order_refused"
            ]
        );
        assert_eq!(of(NotFilled), [""; 0]);
        assert_eq!(by_reason.len(), 20);
        // A cycle whose record names no reason did not get to one.
        assert_eq!(cause(None, None), CycleFailed);
    }

    /// ENX-004: the follow-up window is so many candles of the agent's own
    /// timeframe, and a proposal that opened no position is judged at its
    /// limit price, or at the price at the decision.
    #[test]
    fn the_follow_up_window_is_in_candles_of_the_timeframe() {
        let settings = crate::testutil::settings().experience;
        assert_eq!(settings.follow_up_candles.get(), 12);
        assert_eq!(window(Timeframe::M15, &settings), hours(3));
        assert_eq!(window(Timeframe::H1, &settings), hours(12));
        assert_eq!(window(Timeframe::H4, &settings), hours(48));
        assert_eq!(window(Timeframe::D1, &settings), TimeDelta::days(12));

        let (limit, price) = (Some(decimal("49900")), decimal("50001.5"));
        assert_eq!(reference(EntryType::Limit, limit, price), decimal("49900"));
        assert_eq!(reference(EntryType::Market, None, price), price);
        // A market entry has no price of its own, whatever was written.
        assert_eq!(reference(EntryType::Market, limit, price), price);
    }

    /// EXC-009: entries whose times overlap, or follow each other within one
    /// candle, are measured from one read of the candles. Those further
    /// apart are read apart, so that no read spans the time between them.
    #[test]
    fn entries_close_in_time_share_a_read_of_the_candles() {
        // A position that was open from `from` to `until`, in minutes after
        // the first candle close.
        let due = |trade_id, from, until| Due {
            timeframe: Timeframe::H1,
            from: close() + minutes(from),
            until: close() + minutes(until),
            subject: Subject::Position(Position {
                trade_id,
                user_id: 1,
                market_type: MarketType::Spot,
                pair: "BTCUSDT".to_owned(),
                direction: Direction::Long,
                entry_type: EntryType::Market,
                entry_price: Decimal::ONE_HUNDRED,
                placed_stop_loss: None,
                placed_take_profit: None,
                opened_at: close() + minutes(from),
                exit_price: Decimal::ONE_HUNDRED,
                closed_at: close() + minutes(until),
                exit_reason: None,
                stop_loss: None,
                take_profit: None,
            }),
        };
        let grouped = |entries: Vec<Due>| -> Vec<Vec<i64>> {
            let trade = |entry: &Due| match &entry.subject {
                Subject::Position(position) => position.trade_id,
                Subject::Proposal(proposal) => proposal.id,
            };
            clusters(entries, Interval::M1, |entry| (entry.from, entry.until))
                .iter()
                .map(|cluster| cluster.iter().map(trade).collect())
                .collect()
        };

        assert_eq!(grouped(Vec::new()), Vec::<Vec<i64>>::new());
        // In the order of their times, however they came.
        let entries = vec![
            // Long after the others.
            due(5, 500, 560),
            // Within the first.
            due(2, 10, 20),
            due(1, 0, 60),
            // One candle after the first ends, and no more.
            due(3, 61, 90),
            // Two candles after the third ends.
            due(4, 92, 100),
        ];
        assert_eq!(grouped(entries), [vec![1, 2, 3], vec![4], vec![5]]);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// ENX-001, ENX-006: a cycle whose Strategist proposes to open a
    /// position records the proposal as it was written, with the price at
    /// the decision and the models of the Strategist and the Risk Reviewer.
    /// Once the position is open, the proposal names it, with the average
    /// fill price and its time and with the levels that the order carried.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_proposal_is_recorded_with_the_position_that_it_opened() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        let Ready { user, team, agent } = &desk.ready;
        desk.agree();
        desk.run(close(), TimeDelta::seconds(2)).await;
        let decided = desk.decisions().await;
        assert_eq!(decided.len(), 1);

        let recorded = proposal(&desk).await;
        assert_eq!(
            (recorded.user_id, recorded.agent_id, recorded.decision_id),
            (user.id, agent.id, decided[0].id)
        );
        assert_eq!(
            (recorded.mode, recorded.market_type, recorded.timeframe),
            (Mode::Paper, MarketType::Spot, Timeframe::H1)
        );
        assert_eq!(recorded.pair, "BTCUSDT");
        assert_eq!(
            (recorded.direction, recorded.entry_type),
            (Direction::Long, EntryType::Market)
        );
        // ENX-006: the models of the two roles, and through the cycle the
        // stances of all four.
        assert_eq!(
            (
                recorded.strategist_model_id,
                recorded.risk_reviewer_model_id
            ),
            (team[2].id, team[3].id)
        );
        let stances = experience_score::Entity::find()
            .filter(experience_score::Column::DecisionId.eq(recorded.decision_id))
            .count(db)
            .await
            .unwrap();
        assert_eq!(stances, 4);
        assert_eq!(recorded.decided_at, close());
        assert_eq!(recorded.decision_price, decimal("50001.5"));
        // SLX-001: the volatility measure that the roles were given, kept
        // beyond the snapshot of the cycle.
        let given = crate::db::entity::snapshot::Entity::find()
            .filter(crate::db::entity::snapshot::Column::DecisionId.eq(decided[0].id))
            .one(db)
            .await
            .unwrap()
            .expect("the snapshot of the cycle");
        let range = snapshot::volatility(&given.content);
        assert!(
            range.is_some_and(|range| range > Decimal::ZERO),
            "{range:?}"
        );
        assert_eq!(recorded.volatility, range);
        // SLX-008: the Risk Guard refused nothing of it.
        assert_eq!(recorded.stop_loss_refused, None);
        // As the Strategist wrote it: a market entry has no price.
        assert_eq!(recorded.proposed_entry, None);
        assert_eq!(
            (recorded.proposed_stop_loss, recorded.proposed_take_profit),
            (decimal("49000"), decimal("52000"))
        );
        // As the entry order carried them.
        assert_eq!(recorded.placed_entry, None);
        assert_eq!(
            (recorded.placed_stop_loss, recorded.placed_take_profit),
            (Some(decimal("49000")), Some(decimal("52000")))
        );
        // The position, filled at the price worse by the slippage of 0.05%.
        let position = orders::position(db, agent.id).await.unwrap().unwrap();
        assert_eq!(recorded.trade_id, Some(position.id));
        assert_eq!(recorded.fill_price, Some(decimal("50026.50075")));
        assert_eq!(recorded.filled_at, Some(position.opened_at));
        assert_eq!(recorded.cause, None);
        assert!(recorded.settled_at.is_some());
        // Nothing of it is measured yet.
        assert_eq!((recorded.first_reached, recorded.measured_at), (None, None));

        // What became of it is said once.
        assert!(!settle(db, decided[0].id, close() + hours(1)).await.unwrap());
        assert_eq!(proposal(&desk).await, recorded);
        let none = Swept::default();
        assert_eq!(swept(&desk, close() + hours(1)).await, none);
    }

    /// ENX-001: a proposal that opens no position is recorded with the
    /// cause: the Risk Reviewer rejected it, the Risk Guard refused it, or
    /// its cycle failed. A cycle that proposes to hold records none.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_proposal_that_opened_no_position_is_recorded_with_its_cause() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;

        // The Risk Reviewer rejects it.
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REJECTION]);
        desk.run(close(), TimeDelta::seconds(2)).await;
        // The Risk Guard refuses it: the exchange does not trade the pair.
        desk.agree();
        let suspended = Listing {
            trading: false,
            ..crate::exchange::fake::listing("BTCUSDT")
        };
        desk.fakes.exchange.listed(Some(suspended));
        desk.candle(close() + hours(1));
        desk.run(close() + hours(1), TimeDelta::seconds(2)).await;
        let listed = crate::exchange::fake::listing("BTCUSDT");
        desk.fakes.exchange.listed(Some(listed));
        // The Risk Reviewer gives no valid answer: the cycle fails.
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, "Approve. Trust me."]);
        desk.candle(close() + hours(2));
        desk.run(close() + hours(2), TimeDelta::seconds(2)).await;
        // The Strategist proposes nothing.
        answer(&desk, [ANALYSIS, SENTIMENT, HOLD, APPROVAL]);
        desk.candle(close() + hours(3));
        desk.run(close() + hours(3), TimeDelta::seconds(2)).await;

        let decided = desk.decisions().await;
        let reasons: Vec<&str> = decided
            .iter()
            .map(|decision| {
                decision.final_decision.as_ref().unwrap()["reason"]
                    .as_str()
                    .unwrap()
            })
            .collect();
        assert_eq!(
            reasons,
            ["rejected", "risk_guard", "call_failed", "proposed_hold"]
        );
        let recorded = proposals(&desk).await;
        let causes: Vec<_> = recorded
            .iter()
            .map(|proposal| (proposal.decision_id, proposal.cause))
            .collect();
        assert_eq!(
            causes,
            [
                (decided[0].id, Some(Cause::Rejected)),
                (decided[1].id, Some(Cause::RiskGuard)),
                (decided[2].id, Some(Cause::CycleFailed)),
            ]
        );
        for proposal in &recorded {
            assert!(proposal.settled_at.is_some(), "{proposal:?}");
            assert_eq!((proposal.trade_id, proposal.fill_price), (None, None));
            assert_eq!(proposal.filled_at, None);
            // No order was placed.
            assert_eq!(
                (proposal.placed_stop_loss, proposal.placed_take_profit),
                (None, None)
            );
            assert_eq!(proposal.proposed_stop_loss, decimal("49000"));
            // SLX-001: each keeps the volatility measure of its cycle.
            assert!(proposal.volatility.is_some(), "{proposal:?}");
        }
        assert_eq!(
            orders::position(db, desk.ready.agent.id).await.unwrap(),
            None
        );
        // SLX-008: a proposal that the Risk Guard refused says whether it
        // was for its stop-loss. Here it was for the exchange, which does
        // not trade the pair. Another cause says nothing of it.
        let refused = |proposal: &entry_proposal::Model| proposal.stop_loss_refused;
        let flags: Vec<_> = recorded.iter().map(refused).collect();
        assert_eq!(flags, [None, Some(false), None]);
        assert_eq!(decided[1].risk_guard.as_ref().unwrap()["passed"], false);

        // The cause is that of the reason that the cycle ended for: an
        // entry that was abandoned because the price had moved (RSK-007).
        let moved = serde_json::json!({ "action": "hold", "reason": "price_moved" });
        let mut unsettled: entry_proposal::ActiveModel = recorded[0].clone().into();
        unsettled.cause = Set(None);
        unsettled.settled_at = Set(None);
        unsettled.update(db).await.unwrap();
        decision::Entity::update_many()
            .col_expr(decision::Column::FinalDecision, Expr::value(Some(moved)))
            .filter(decision::Column::Id.eq(decided[0].id))
            .exec(db)
            .await
            .unwrap();
        let at = close() + hours(4);
        assert!(settle(db, decided[0].id, at).await.unwrap());
        let abandoned = &proposals(&desk).await[0];
        assert_eq!(
            (abandoned.cause, abandoned.settled_at),
            (Some(Cause::PriceMoved), Some(at))
        );
        assert_eq!(abandoned.stop_loss_refused, None);

        // SLX-008: the Risk Guard refuses a plan for what it would lose at
        // its stop-loss, beside another rule: its stop-loss was refused.
        let verdict = serde_json::json!({
            "passed": false,
            "refusals": [
                { "rule": "settings", "detail": "The settings are outside the limits." },
                { "rule": "risk_per_trade", "detail": "The position would lose too much." },
            ],
        });
        let mut unsettled: entry_proposal::ActiveModel = recorded[1].clone().into();
        unsettled.cause = Set(None);
        unsettled.stop_loss_refused = Set(None);
        unsettled.settled_at = Set(None);
        unsettled.update(db).await.unwrap();
        decision::Entity::update_many()
            .col_expr(decision::Column::RiskGuard, Expr::value(Some(verdict)))
            .filter(decision::Column::Id.eq(decided[1].id))
            .exec(db)
            .await
            .unwrap();
        assert!(settle(db, decided[1].id, at).await.unwrap());
        let refused = &proposals(&desk).await[1];
        assert_eq!(
            (refused.cause, refused.stop_loss_refused),
            (Some(Cause::RiskGuard), Some(true))
        );
    }

    /// ENX-001: a limit entry that rests is neither a position nor a cause
    /// yet. Once its candle has passed with nothing filled, the proposal
    /// was not filled, with the price that its order carried.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_limit_entry_that_was_not_filled_is_a_cause_of_its_own() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        answer(&desk, [ANALYSIS, SENTIMENT, LIMIT, APPROVAL]);
        desk.run(close(), TimeDelta::seconds(2)).await;
        let resting = proposal(&desk).await;
        assert_eq!(resting.entry_type, EntryType::Limit);
        assert_eq!(resting.proposed_entry, Some(decimal("49900")));
        assert_eq!((resting.settled_at, resting.cause), (None, None));
        // While the order rests, a sweep says nothing of it.
        assert_eq!(swept(&desk, close() + minutes(10)).await, Swept::default());
        assert_eq!(proposal(&desk).await.settled_at, None);

        // The price stays above the limit until the candle has passed.
        hold(
            &desk,
            close(),
            vec![
                minute(1, ["50000", "50400", "49950", "50300"]),
                minute(2, ["50300", "51000", "50200", "50900"]),
            ],
        );
        followed(&desk, close() + hours(1)).await;
        let at = close() + hours(1) + minutes(1);
        let settled = Swept {
            settled: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, at).await, settled);
        let missed = proposal(&desk).await;
        assert_eq!(
            (missed.cause, missed.settled_at),
            (Some(Cause::NotFilled), Some(at))
        );
        assert_eq!((missed.trade_id, missed.fill_price), (None, None));
        assert_eq!(missed.placed_entry, Some(decimal("49900")));
        assert_eq!(
            (missed.placed_stop_loss, missed.placed_take_profit),
            (Some(decimal("49000")), Some(decimal("52000")))
        );

        // ENX-008: how far the price moved in the proposed direction
        // without it, from its own price: 51000 less 49900. Neither level
        // was reached, so it is valued at the last price of the window:
        // 50900 less 49900, less the maker fee of 0.1% of 49900.
        let due = close() + hours(12) + minutes(1) + SETTLE;
        let waits = Swept::default();
        assert_eq!(swept(&desk, due - TimeDelta::seconds(1)).await, waits);
        let measured = Swept {
            measured: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due).await, measured);
        let judged = proposal(&desk).await;
        assert_eq!(judged.first_reached, Some(Reached::Neither));
        assert_eq!(judged.ambiguous, Some(false));
        assert_eq!(judged.moved_in_favor, Some(decimal("1100")));
        assert_eq!(judged.hypothetical_result, Some(decimal("950.1")));
        assert_eq!(judged.interval.as_deref(), Some("1m"));
        assert_eq!(judged.rule_version, Some(measuring::RULE_VERSION));
        assert_eq!(judged.measured_at, Some(due));
    }

    /// ENX-001: a limit entry that is filled later opens the position of
    /// its proposal, at the price of its fill.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_limit_entry_that_is_filled_later_opens_the_position_of_its_proposal() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        answer(&desk, [ANALYSIS, SENTIMENT, LIMIT, APPROVAL]);
        desk.run(close(), TimeDelta::seconds(2)).await;
        assert_eq!(proposal(&desk).await.settled_at, None);

        // The second candle reaches the limit.
        hold(
            &desk,
            close(),
            vec![
                minute(1, ["50000", "50100", "49950", "50000"]),
                minute(2, ["50000", "50050", "49850", "49950"]),
            ],
        );
        followed(&desk, close() + minutes(3) + TimeDelta::seconds(5)).await;
        let position = orders::position(db, desk.ready.agent.id)
            .await
            .unwrap()
            .unwrap();
        let at = close() + minutes(4);
        let settled = Swept {
            settled: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, at).await, settled);
        let filled = proposal(&desk).await;
        assert_eq!(filled.trade_id, Some(position.id));
        assert_eq!(filled.fill_price, Some(decimal("49900")));
        assert_eq!(filled.filled_at, Some(close() + minutes(3)));
        assert_eq!((filled.cause, filled.settled_at), (None, Some(at)));
        assert_eq!(filled.placed_entry, Some(decimal("49900")));
    }

    /// ENX-002 to ENX-005: once a position has closed and its follow-up
    /// window has passed, it is measured from the 1-minute candles of the
    /// exchange, in one read: its excursions from the average fill price,
    /// what the price reached first, and the low and the high of the
    /// follow-up window. The measured values are stored with the version
    /// of the rule, once.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_position_is_measured_once_its_follow_up_window_has_passed() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        desk.agree();
        desk.run(close(), TimeDelta::seconds(2)).await;
        let opened = orders::position(db, desk.ready.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.entry_price, decimal("50026.50075"));

        // The third candle reaches the take-profit of 52000, and the
        // position is closed when that candle closes.
        let candles = vec![
            minute(1, ["50030", "50100", "49950", "50050"]),
            minute(2, ["50050", "50600", "50040", "50500"]),
            minute(3, ["50500", "52100", "50400", "52050"]),
            // After the exit, within the window.
            minute(4, ["52050", "52300", "51800", "52000"]),
            minute(360, ["51000", "51200", "50900", "51100"]),
            // The window is 12 hours from the exit: this one is after it.
            minute(4 + 12 * 60, ["51100", "60000", "40000", "51100"]),
        ];
        hold(&desk, close(), candles);
        followed(&desk, close() + minutes(4) + TimeDelta::seconds(5)).await;
        let closed = trade::Entity::find_by_id(opened.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed.exit_reason, Some(ExitReason::TakeProfit));
        assert_eq!(closed.closed_at, Some(close() + minutes(4)));
        assert_eq!(closed.exit_price, Some(decimal("51974")));

        // Until the window and its last candle have passed, nothing is due
        // and the exchange is not asked.
        let before = reads(&desk).len();
        let due = close() + minutes(4) + hours(12) + minutes(1) + SETTLE;
        let nothing = Swept::default();
        assert_eq!(swept(&desk, due - TimeDelta::seconds(1)).await, nothing);
        assert_eq!(reads(&desk).len(), before);

        let measured = Swept {
            measured: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due).await, measured);
        // ENX-002: as public market data, in one read.
        assert_eq!(reads(&desk)[before..], ["candles 1m spot BTCUSDT"]);
        let stored = trade_measurement::Entity::find().all(db).await.unwrap();
        assert_eq!(stored.len(), 1);
        let stored = &stored[0];
        assert_eq!(
            (stored.user_id, stored.trade_id),
            (opened.user_id, opened.id)
        );
        assert_eq!(stored.interval, "1m");
        // R: from the fill at 50026.50075 to the stop-loss at 49000.
        assert_eq!(stored.risk, Some(decimal("1026.50075")));
        // The low of 49950 and the high of 52100 while it was open.
        assert_eq!(stored.adverse_excursion, decimal("76.50075"));
        assert_eq!(stored.favorable_excursion, decimal("2073.49925"));
        // The third candle went 1R in favor, and never 1R against.
        assert_eq!(stored.first_r, Some(FirstR::Favor));
        assert!(!stored.ambiguous);
        assert_eq!(
            (stored.follow_up_low, stored.follow_up_high),
            (Some(decimal("50900")), Some(decimal("52300")))
        );
        // ENX-005.
        assert_eq!(stored.rule_version, measuring::RULE_VERSION);
        assert_eq!(stored.measured_at, due);
        // SLX-004, SLX-006: its take-profit closed it, and neither level
        // was moved. Nothing more is judged of it.
        assert_eq!(
            (stored.after_exit, stored.after_exit_ambiguous),
            (None, None)
        );
        assert_eq!(
            (stored.unmoved_first, stored.unmoved_ambiguous),
            (None, None)
        );
        assert_eq!(stored.unmoved_result, None);
        // TPX-005: its take-profit stood where it was set.
        assert_eq!(stored.favorable_since_move, None);

        // A position is measured once.
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, due + minutes(1)).await, nothing);
        assert_eq!(reads(&desk).len(), before);
        assert_eq!(
            trade_measurement::Entity::find().count(db).await.unwrap(),
            1
        );
    }

    /// SLX-004, SLX-006: a position whose stop-loss a cycle moved, and that
    /// the moved stop-loss closed, is measured by what the price reached
    /// first after the exit, and by what the stop-loss and the take-profit
    /// that it was opened with would have come to, with the fees and the
    /// slippage of Paper mode.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_stop_out_is_measured_by_what_followed_and_by_its_first_levels() {
        use trade_measurement::AfterExit;

        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        desk.agree();
        // Long from 50026.50075, with the stop-loss at 49000 and the
        // take-profit at 52000: R is 1026.50075.
        desk.run(close(), TimeDelta::seconds(2)).await;
        let opened = orders::position(db, desk.ready.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.entry_price, decimal("50026.50075"));
        // The next cycle moves the stop-loss up to 49500.
        let trail = r#"{"stance": "bullish", "confidence": 0.65, "rationale": "The trend holds.", "action": "adjust", "stop_loss": "49500", "take_profit": "52000"}"#;
        desk.role(Role::Strategist).always(trail);
        desk.candle(close() + hours(1));
        desk.run(close() + hours(1), TimeDelta::seconds(2)).await;
        let moved = orders::position(db, opened.agent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(moved.stop_loss, Some(decimal("49500")));
        let changes = protective_order_change::Entity::find()
            .filter(protective_order_change::Column::TradeId.eq(opened.id))
            .count(db)
            .await
            .unwrap();
        assert_eq!(changes, 1);

        let candles = vec![
            minute(1, ["50030", "50100", "49950", "50050"]),
            // Reaches the stop-loss where it was moved to, and not where it
            // was first: the position is closed when this candle closes.
            minute(62, ["50000", "50050", "49400", "49450"]),
            // After the exit: neither the take-profit nor a further 1R.
            minute(63, ["49450", "49600", "49300", "49400"]),
            // 1R below the stop-loss that closed it is 48473.49925. Here
            // the first stop-loss at 49000 would have been reached too.
            minute(70, ["49400", "49600", "48400", "48500"]),
            minute(360, ["48500", "52500", "48450", "52400"]),
        ];
        hold(&desk, close() + hours(1), candles);
        followed(&desk, close() + minutes(63) + TimeDelta::seconds(5)).await;
        let closed = trade::Entity::find_by_id(opened.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed.exit_reason, Some(ExitReason::StopLoss));
        assert_eq!(closed.closed_at, Some(close() + minutes(63)));
        // The level stays as it was when the position closed.
        assert_eq!(closed.stop_loss, Some(decimal("49500")));

        let due = close() + minutes(63) + hours(12) + minutes(1) + SETTLE;
        let measured = Swept {
            measured: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due).await, measured);
        let stored = trade_measurement::Entity::find().all(db).await.unwrap();
        assert_eq!(stored.len(), 1);
        let stored = &stored[0];
        assert_eq!(stored.trade_id, opened.id);
        // R is measured to the stop-loss that the position was opened with.
        assert_eq!(stored.risk, Some(decimal("1026.50075")));
        // SLX-004: the price went a further 1R against the position before
        // it reached the take-profit.
        assert_eq!(
            (stored.after_exit, stored.after_exit_ambiguous),
            (Some(AfterExit::FurtherRisk), Some(false))
        );
        // SLX-006: the first stop-loss would have closed it later, at
        // 49000 worse by the slippage of 0.05%, which is 48975.5. Bought at
        // 50026.50075, that is 1051.00075 lost on each unit, and the two
        // fees of 0.1%: 50.02650075 and 48.9755.
        assert_eq!(
            (stored.unmoved_first, stored.unmoved_ambiguous),
            (Some(Reached::StopLoss), Some(false))
        );
        assert_eq!(stored.unmoved_result, Some(decimal("-1150.00275075")));
        // TPX-005: its take-profit was not moved, so the favorable
        // excursion is of the take-profit that was in force.
        assert_eq!(stored.favorable_since_move, None);
        assert_eq!(stored.rule_version, 3);
    }

    /// TPX-005, TPX-007: a position whose take-profit a cycle moved is
    /// measured by how far the price went in its favor since that move,
    /// apart from how far it went while the position was open, and by what
    /// the levels that it was opened with would have come to.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_moved_take_profit_is_measured_by_the_move_in_favor_since() {
        use trade_measurement::AfterExit;

        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        desk.agree();
        // Long from 50026.50075, with the stop-loss at 49000 and the
        // take-profit at 52000.
        desk.run(close(), TimeDelta::seconds(2)).await;
        let opened = orders::position(db, desk.ready.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.entry_price, decimal("50026.50075"));
        // The next cycle moves the take-profit out to 53000, and leaves the
        // stop-loss where it is.
        let further = r#"{"stance": "bullish", "confidence": 0.65, "rationale": "The trend holds.", "action": "adjust", "stop_loss": "49000", "take_profit": "53000"}"#;
        desk.role(Role::Strategist).always(further);
        desk.candle(close() + hours(1));
        desk.run(close() + hours(1), TimeDelta::seconds(2)).await;
        let moved = orders::position(db, opened.agent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (moved.stop_loss, moved.take_profit),
            (Some(decimal("49000")), Some(decimal("53000")))
        );
        let changes = protective_order_change::Entity::find()
            .filter(protective_order_change::Column::TradeId.eq(opened.id))
            .all(db)
            .await
            .unwrap();
        // The stop-loss stayed where it stood, which is no change.
        let [change] = changes.as_slice() else {
            panic!("one change: {changes:?}");
        };
        assert_eq!(change.level, Level::TakeProfit);
        assert_eq!(
            (change.old_price, change.new_price),
            (Some(decimal("52000")), decimal("53000"))
        );
        assert!(change.changed_at >= close() + hours(1));
        assert!(change.changed_at < close() + minutes(62));

        let candles = vec![
            minute(1, ["50030", "50100", "49950", "50050"]),
            // Before the move: the highest that the price went, short of
            // the take-profit that stood then.
            minute(30, ["50050", "51800", "50040", "51700"]),
            // After the move: short of that high, and far from 53000.
            minute(62, ["51700", "51750", "51000", "51100"]),
            // Reaches the stop-loss: the position is closed when this
            // candle closes.
            minute(63, ["51100", "51200", "48900", "48950"]),
            // After the exit: neither the take-profit nor a further 1R.
            minute(64, ["48950", "49100", "48800", "49000"]),
            minute(360, ["49000", "49200", "48900", "49100"]),
        ];
        hold(&desk, close() + hours(1), candles);
        followed(&desk, close() + minutes(64) + TimeDelta::seconds(5)).await;
        let closed = trade::Entity::find_by_id(opened.id)
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed.exit_reason, Some(ExitReason::StopLoss));
        assert_eq!(closed.closed_at, Some(close() + minutes(64)));
        // The level stays as it was when the position closed.
        assert_eq!(closed.take_profit, Some(decimal("53000")));

        let due = close() + minutes(64) + hours(12) + minutes(1) + SETTLE;
        let measured = Swept {
            measured: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due).await, measured);
        let stored = trade_measurement::Entity::find().all(db).await.unwrap();
        assert_eq!(stored.len(), 1);
        let stored = &stored[0];
        assert_eq!(stored.trade_id, opened.id);
        // While it was open the price went to 51800, from 50026.50075.
        assert_eq!(stored.favorable_excursion, decimal("1773.49925"));
        // Since the take-profit stood at 53000 it went to 51750.
        assert_eq!(stored.favorable_since_move, Some(decimal("1723.49925")));
        assert_eq!(
            (stored.after_exit, stored.after_exit_ambiguous),
            (Some(AfterExit::Neither), Some(false))
        );
        // TPX-007: the take-profit that it was opened with was not reached
        // either, and its stop-loss stood where it was set. It would have
        // come to what it came to: sold at 49000 worse by the slippage of
        // 0.05%, with the two fees of 0.1%.
        assert_eq!(
            (stored.unmoved_first, stored.unmoved_ambiguous),
            (Some(Reached::StopLoss), Some(false))
        );
        assert_eq!(stored.unmoved_result, Some(decimal("-1150.00275075")));
        // ENX-005.
        assert_eq!(stored.rule_version, 3);
        assert_eq!(measuring::RULE_VERSION, 3);
    }

    /// ENX-004, ENX-008, DXP-004: a proposal that the Risk Reviewer
    /// rejected is judged once its follow-up window has passed, as if it
    /// had been entered: which of its levels the price reached first, how
    /// far the price went its way, and what it would have come to with the
    /// fees and the slippage of Paper mode. The report of the decisions and
    /// that of the entries count the same judgment.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_rejected_proposal_is_judged_by_what_followed() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        let Ready { user, team, .. } = &desk.ready;
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REJECTION]);
        desk.run(close(), TimeDelta::seconds(2)).await;
        assert_eq!(proposal(&desk).await.cause, Some(Cause::Rejected));

        // The second candle reaches the take-profit of 52000 and not the
        // stop-loss of 49000. The price goes on to 52500 in the window.
        hold(
            &desk,
            close(),
            vec![
                minute(0, ["50000", "50100", "49950", "50050"]),
                minute(1, ["50050", "52100", "50000", "52000"]),
                minute(60, ["52000", "52500", "51900", "52400"]),
                // After the window of 12 hours.
                minute(12 * 60, ["52400", "70000", "30000", "52400"]),
            ],
        );
        let due = close() + hours(12) + minutes(1) + SETTLE;
        let before = reads(&desk).len();
        assert_eq!(
            swept(&desk, due - TimeDelta::seconds(1)).await,
            Swept::default()
        );
        assert_eq!(reads(&desk).len(), before);

        // The exchange cannot be read: the proposal waits.
        desk.fakes.exchange.hold_back(1);
        let waits = Swept {
            waiting: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due).await, waits);
        assert_eq!(proposal(&desk).await.measured_at, None);

        let measured = Swept {
            measured: 1,
            ..Swept::default()
        };
        let at = due + minutes(1);
        assert_eq!(swept(&desk, at).await, measured);
        let judged = proposal(&desk).await;
        assert_eq!(judged.first_reached, Some(Reached::TakeProfit));
        assert_eq!(judged.ambiguous, Some(false));
        // From the price at the decision of 50001.5 to 52500.
        assert_eq!(judged.moved_in_favor, Some(decimal("2498.5")));
        // Bought at 50001.5 worse by 0.05%, sold at 52000 worse by 0.05%,
        // for the taker fee of 0.1% of each: 51974 - 50026.50075
        // - 50.02650075 - 51.974.
        assert_eq!(judged.hypothetical_result, Some(decimal("1845.49874925")));
        assert_eq!(judged.interval.as_deref(), Some("1m"));
        assert_eq!(judged.rule_version, Some(measuring::RULE_VERSION));
        assert_eq!(judged.measured_at, Some(at));
        // Nothing of it occurred: no order and no position.
        assert_eq!(
            crate::db::entity::order::Entity::find()
                .count(db)
                .await
                .unwrap(),
            0
        );
        assert_eq!(trade::Entity::find().count(db).await.unwrap(), 0);
        // It is judged once.
        assert_eq!(swept(&desk, at + minutes(1)).await, Swept::default());

        // DXP-004 and ENX-008 agree: the one rejection would have won.
        let filter = Filter::of(Mode::Paper);
        let settings = &desk.state.settings.experience;
        let decided = crate::experience::report::report(db, user.id, &filter, By::Model);
        let decided = decided.await.unwrap();
        let reviewer = decided
            .iter()
            .find(|line| line.role == Role::RiskReviewer)
            .unwrap();
        let one = Rate { part: 1, of: 1 };
        let none = Rate { part: 0, of: 1 };
        assert_eq!((reviewer.rejected_won, reviewer.rejected_lost), (one, none));
        let entered = report::report(db, user.id, &filter, By::Model, settings);
        let entered = entered.await.unwrap();
        let roles: Vec<Role> = entered.lines.iter().map(|line| line.role).collect();
        assert_eq!(roles, [Role::Strategist, Role::RiskReviewer]);
        for line in &entered.lines {
            let model = line.subject.model().map(|model| model.id);
            let held = if line.role == Role::Strategist {
                &team[2]
            } else {
                &team[3]
            };
            assert_eq!(model, Some(held.id), "{:?}", line.role);
            assert_eq!((line.proposals, line.opened), (1, none), "{:?}", line.role);
            let rejected = line.unopened_for(Cause::Rejected).unwrap();
            assert_eq!(rejected.share, one);
            assert_eq!(
                (rejected.take_profit_first, rejected.stop_loss_first),
                (one, none)
            );
            assert_eq!(line.unopened.len(), 1);
        }
    }

    /// ENX-003, ENX-004: one candle that reaches both levels of a proposal
    /// counts as its stop-loss, and is flagged. On Futures the result that
    /// did not occur takes the funding of Paper mode as well, for as long
    /// as the position would have been held.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_judgment_takes_the_less_favorable_price_and_the_funding() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REJECTION]);
        desk.run(close(), TimeDelta::seconds(2)).await;
        // As a proposal on Futures would be recorded.
        let mut on_futures: entry_proposal::ActiveModel = proposal(&desk).await.into();
        on_futures.market_type = Set(MarketType::Futures);
        on_futures.update(db).await.unwrap();

        hold(
            &desk,
            close(),
            vec![
                minute(0, ["50000", "50100", "49950", "50050"]),
                // Both the take-profit of 52000 and the stop-loss of 49000.
                minute(1, ["50050", "52100", "48900", "50000"]),
            ],
        );
        let funding = |after: TimeDelta, rate: &str| FundingEvent {
            at: close() + after,
            rate: decimal(rate),
            mark_price: decimal("50000"),
        };
        desk.fakes.exchange.fundings(vec![
            // While the position would have been held: to 12:02.
            funding(TimeDelta::seconds(90), "0.0001"),
            // After its stop-loss would have closed it.
            funding(minutes(5), "0.01"),
        ]);
        let due = close() + hours(12) + minutes(1) + SETTLE;
        let before = reads(&desk).len();
        let measured = Swept {
            measured: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due).await, measured);
        assert_eq!(
            reads(&desk)[before..],
            [
                "candles 1m futures BTCUSDT",
                "funding history futures BTCUSDT"
            ]
        );
        let judged = proposal(&desk).await;
        assert_eq!(judged.first_reached, Some(Reached::StopLoss));
        assert_eq!(judged.ambiguous, Some(true));
        assert_eq!(judged.moved_in_favor, Some(decimal("2098.5")));
        // Bought at 50026.50075 and sold at 49000 worse by 0.05%, which is
        // 48975.5, for the taker fee of 0.05% of each, and a long position
        // pays the funding of 0.0001 of 50000: -1051.00075 - 25.013250375
        // - 24.48775 - 5.
        assert_eq!(judged.hypothetical_result, Some(decimal("-1105.501750375")));
    }

    /// ENX-002: where the exchange cannot be read, or holds no candle of
    /// the time, an entry waits for the next sweep. One that could not be
    /// measured for thirty days is left as it is. A proposal whose levels
    /// do not stand on their sides of its entry is never judged.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_entry_that_cannot_be_measured_waits_and_is_given_up() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REJECTION]);
        desk.run(close(), TimeDelta::seconds(2)).await;
        let due = close() + hours(12) + minutes(1) + SETTLE;
        let waits = Swept {
            waiting: 1,
            ..Swept::default()
        };

        // The exchange holds no 1-minute candle.
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, due).await, waits);
        assert_eq!(reads(&desk)[before..], ["candles 1m spot BTCUSDT"]);
        // It holds none of the window.
        hold(
            &desk,
            close(),
            vec![minute(-5, ["50000", "50100", "49950", "50050"])],
        );
        assert_eq!(swept(&desk, due + minutes(1)).await, waits);
        // It cannot be read at all.
        desk.fakes.exchange.market(None);
        assert_eq!(swept(&desk, due + minutes(2)).await, waits);
        // A stop of the service ends a sweep before it reads the exchange.
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        let before = reads(&desk).len();
        let stopped = sweep(&desk.state, due + minutes(3), &shutdown)
            .await
            .unwrap();
        assert_eq!(stopped, waits);
        assert_eq!(reads(&desk).len(), before);
        assert_eq!(proposal(&desk).await.measured_at, None);

        // Thirty days after its window, it is no longer asked about.
        let late = due + GIVE_UP;
        assert_eq!(swept(&desk, late - minutes(2)).await, waits);
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, late + minutes(2)).await, Swept::default());
        assert_eq!(reads(&desk).len(), before);
        assert_eq!(proposal(&desk).await.measured_at, None);

        // A stop-loss above the entry of a long position: looked at once,
        // without a candle, and not judged.
        let mut unsound: entry_proposal::ActiveModel = proposal(&desk).await.into();
        unsound.proposed_stop_loss = Set(decimal("50500"));
        unsound.update(db).await.unwrap();
        let looked_at = Swept {
            measured: 1,
            ..Swept::default()
        };
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, due + minutes(4)).await, looked_at);
        assert_eq!(reads(&desk).len(), before);
        let unjudged = proposal(&desk).await;
        assert_eq!(unjudged.measured_at, Some(due + minutes(4)));
        assert_eq!(unjudged.rule_version, Some(measuring::RULE_VERSION));
        assert_eq!(
            (unjudged.first_reached, unjudged.hypothetical_result),
            (None, None)
        );
        assert_eq!(swept(&desk, due + minutes(5)).await, Swept::default());
    }
}
