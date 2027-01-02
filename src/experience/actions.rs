//! Action experience (ACX-001 to ACX-014): each provider's measured record on
//! actions. What a Strategist proposed to do, whether that was carried out,
//! and whether the price then moved for it.
//!
//! It judges direction and timing alone. The prices of a proposal are
//! judged by [entry](super::entries), [stop-loss](super::stop_losses) and
//! [take-profit](super::take_profits) experience (ACX-009).
//!
//! - **Recorded.** Every decision cycle has one action record, written with
//!   its decision record ([`open`]). The cycle fills it in as it goes: what
//!   it decided on, once the team can be asked ([`situate`]), and what the
//!   Strategist proposed, once it has answered ([`propose`]) (ACX-001).
//! - **Settled.** [`settle`] says what became of the proposal, once the
//!   records tell: the Risk Reviewer's verdict, the risk as proposed and as
//!   approved, the Risk Guard's result, the action that was carried out, and
//!   the cause where a proposal other than hold was not. It reads the
//!   records and decides nothing, so that it gives the same answer when it
//!   is asked again, and after a restart. A cycle whose Strategist returned
//!   no valid proposal gets its cause there, and counts in no rate
//!   (ACX-002).
//! - **Measured.** [`sweep`] classifies what the price did after every
//!   decision with a valid proposal whose evaluation horizon has passed, and
//!   scores the proposed action by it, by the rule of [`scoring`] (ACX-003
//!   to ACX-005).
//! - **Reported.** [`report`] counts what is recorded and scored of each
//!   model in each role (ACX-006 to ACX-013), and by provider for the
//!   comparison (ACX-014).
//! - **Told.** [`summary`] says in a few lines what a model's own actions
//!   came to, for its prompt as Strategist or Risk Reviewer (ACX-014).
//!
//! # A valid proposal
//!
//! A proposal is valid where the Strategist answered and its action fits
//! what the agent held: to open a position with none, to close or to adjust
//! one with one, and to hold with either. A cycle has none for one of these
//! causes:
//!
//! | Cause | Where |
//! |---|---|
//! | A call failed | a role gave no usable answer before the Strategist had answered |
//! | Missed its deadline | the cycle ended by its deadline before the Strategist had answered |
//! | Skipped | the cycle before it was still running |
//! | Did not fit the situation | the Strategist proposed to open a position while the agent held one, or to close or to adjust one while it held none |
//! | Broke off | the exchange could not be read, a role had no usable model, prompt or key, an AI budget was used up, or the service stopped or failed |
//!
//! The first four are the causes that ACX-002 names. The last is what else
//! ends a cycle before its Strategist has answered.
//!
//! A cycle that failed after its Strategist had answered has a valid
//! proposal, which was not carried out because the cycle failed.
//!
//! # Whether a proposal was carried out
//!
//! - To **hold** is carried out always.
//! - To **open** a position is carried out where a position opened. That is
//!   what its [entry proposal](super::entries) says once it is settled, with
//!   the cause where none opened: the two records agree. Until then the
//!   action record waits, as for a limit entry that rests.
//! - To **close** or to **adjust** is carried out where the cycle ended with
//!   that action. Otherwise the cause is told from how the cycle ended, as
//!   an entry proposal tells it ([`entries::cause`](super::entries::cause)).
//!
//! # When an action is scored
//!
//! [`run`] sweeps once a minute. An action is due once the evaluation
//! horizon of its cycle has passed and the candles of it have closed.
//! Actions on the same market and pair whose horizons overlap share one read
//! of the candles, which are read as public market data within the request
//! limits of the exchange (EXC-002, EXC-009). Where the exchange cannot be
//! read, or holds no candle of the time, the actions wait for the next
//! sweep. One that could not be scored for thirty days after its horizon is
//! left as it is.
//!
//! A sweep is given the time it happens at, so that a test decides it.

use std::collections::BTreeMap;

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder,
    Set,
    prelude::{Decimal, Expr},
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use super::entries::{self, GIVE_UP, MOST_READS, SETTLE};
use crate::{
    AppState,
    config::ExperienceSettings,
    db::entity::{
        action_record::{self, NoProposal, Situation, Verdict},
        agent,
        decision::{self, Action, Status},
        entry_proposal, trade,
    },
    decisions::Reason,
    exchange::{Candle, ExchangeError, Interval, MarketType},
    health::Job,
    logging,
    prompts::output::Answer,
    scheduler::{self, Timeframe},
};

pub mod report;
pub mod scoring;
pub mod summary;

/// How long the service waits between two sweeps.
pub const EVERY: TimeDelta = TimeDelta::minutes(1);

/// Opens the action record of the cycle `decision` of `agent`, which was
/// just stored (ACX-001). A cycle that was skipped has no proposal, and its
/// record is settled at once (ACX-002).
pub async fn open(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    decision: &decision::Model,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    let skipped = decision.status == Status::Skipped;
    action_record::ActiveModel {
        user_id: Set(agent.user_id),
        agent_id: Set(agent.id),
        decision_id: Set(decision.id),
        mode: Set(agent.mode),
        market_type: Set(agent.market_type),
        timeframe: Set(agent.timeframe),
        pair: Set(agent.pair.clone()),
        decided_at: Set(decision.candle_close_at),
        market_analyst_model_id: Set(None),
        sentiment_news_analyst_model_id: Set(None),
        strategist_model_id: Set(None),
        risk_reviewer_model_id: Set(None),
        situation: Set(None),
        trade_id: Set(None),
        decision_price: Set(None),
        volatility: Set(None),
        min_confidence: Set(None),
        proposed_action: Set(None),
        stance: Set(None),
        confidence: Set(None),
        no_proposal: Set(skipped.then_some(NoProposal::Skipped)),
        verdict: Set(None),
        risk_proposed: Set(None),
        risk_approved: Set(None),
        quantity_proposed: Set(None),
        quantity_approved: Set(None),
        risk_guard_passed: Set(None),
        carried_out: Set(None),
        cause: Set(None),
        settled_at: Set(skipped.then_some(now)),
        first_move: Set(None),
        ambiguous: Set(None),
        furthest_up: Set(None),
        furthest_down: Set(None),
        outcome: Set(None),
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

/// What a cycle decides on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decided {
    /// The position that the agent holds, if it holds one.
    pub position: Option<(i64, trade::Direction)>,
    /// The price at the decision.
    pub price: Decimal,
    /// The volatility measure in the snapshot of the cycle.
    pub volatility: Option<Decimal>,
    /// The model in each role, in the order of the roles: the two analysts,
    /// the Strategist and the Risk Reviewer.
    pub models: [i64; 4],
}

impl Decided {
    /// What the agent holds.
    pub fn situation(&self) -> Situation {
        Situation::of(self.position.map(|(_, direction)| direction))
    }
}

/// Records what the cycle `decision_id` of `agent` decides on, before
/// anyone is asked (ACX-001).
pub async fn situate(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    decision_id: i64,
    decided: &Decided,
) -> Result<(), DbErr> {
    use action_record::Column as Record;

    let [
        market_analyst,
        sentiment_news_analyst,
        strategist,
        risk_reviewer,
    ] = decided.models;
    action_record::Entity::update_many()
        .col_expr(
            Record::MarketAnalystModelId,
            Expr::value(Some(market_analyst)),
        )
        .col_expr(
            Record::SentimentNewsAnalystModelId,
            Expr::value(Some(sentiment_news_analyst)),
        )
        .col_expr(Record::StrategistModelId, Expr::value(Some(strategist)))
        .col_expr(
            Record::RiskReviewerModelId,
            Expr::value(Some(risk_reviewer)),
        )
        .col_expr(Record::Situation, Expr::value(Some(decided.situation())))
        .col_expr(
            Record::TradeId,
            Expr::value(decided.position.map(|(trade, _)| trade)),
        )
        .col_expr(Record::DecisionPrice, Expr::value(Some(decided.price)))
        .col_expr(Record::Volatility, Expr::value(decided.volatility))
        .col_expr(
            Record::MinConfidence,
            Expr::value(Some(agent.min_confidence)),
        )
        .filter(Record::DecisionId.eq(decision_id))
        .filter(Record::SettledAt.is_null())
        .exec(db)
        .await?;
    Ok(())
}

/// Records what the Strategist of the cycle `decision_id` proposed, as it
/// wrote it: `proposal`, to an agent in `situation` (ACX-001). An action
/// that does not fit the situation is no valid proposal (ACX-002).
pub async fn propose(
    db: &impl ConnectionTrait,
    decision_id: i64,
    situation: Situation,
    proposal: &Answer,
) -> Result<(), DbErr> {
    use action_record::Column as Record;

    // A checked answer of a Strategist names an action. The cycle holds
    // where one does not.
    let action = proposal.action().unwrap_or(Action::Hold);
    let unfit = (!situation.fits(action)).then_some(NoProposal::DoesNotFit);
    action_record::Entity::update_many()
        .col_expr(Record::ProposedAction, Expr::value(Some(action)))
        .col_expr(Record::Stance, Expr::value(Some(proposal.stance())))
        .col_expr(Record::Confidence, Expr::value(Some(proposal.confidence())))
        .col_expr(Record::NoProposal, Expr::value(unfit))
        .filter(Record::DecisionId.eq(decision_id))
        .filter(Record::SettledAt.is_null())
        .exec(db)
        .await?;
    Ok(())
}

/// Why a cycle that ended as `status` for `reason` has no proposal of its
/// Strategist, where the Strategist did not answer (ACX-002).
pub fn unproposed(status: Status, reason: Option<Reason>) -> NoProposal {
    match (status, reason) {
        (Status::Skipped, _) | (_, Some(Reason::PreviousRunning)) => NoProposal::Skipped,
        (_, Some(Reason::CallFailed)) => NoProposal::CallFailed,
        (_, Some(Reason::Deadline)) => NoProposal::Deadline,
        (
            _,
            Some(
                Reason::NoSnapshot
                | Reason::CannotDecide
                | Reason::AiBudget
                | Reason::Shutdown
                | Reason::Restart
                | Reason::Internal
                // None of these is the ending of a cycle whose Strategist
                // did not answer.
                | Reason::ProposedHold
                | Reason::DoesNotApply
                | Reason::Rejected
                | Reason::Levels
                | Reason::RiskGuard
                | Reason::Approved
                | Reason::PriceMoved
                | Reason::ExchangeUnavailable
                | Reason::OrderRefused
                | Reason::NotReconciled
                | Reason::NotRunning,
            )
            | None,
        ) => NoProposal::BrokeOff,
    }
}

/// Says what became of the proposal of the cycle `decision_id`, if its
/// action record is not settled and the records tell (ACX-001). Returns
/// whether it settled one.
pub async fn settle(
    db: &impl ConnectionTrait,
    decision_id: i64,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    let record = action_record::Entity::find()
        .filter(action_record::Column::DecisionId.eq(decision_id))
        .filter(action_record::Column::SettledAt.is_null())
        .one(db)
        .await?;
    match record {
        Some(record) => became(db, &record, now).await,
        None => Ok(false),
    }
}

/// A number that a decision record holds as text, so that it stays exact.
fn number(held: &Value, name: &str) -> Option<Decimal> {
    held.get(name)?.as_str()?.parse().ok()
}

/// The risk per trade and the quantity of the position that `held` plans:
/// what a decision record computed of a proposal, or its final decision.
/// None where it plans no position that was sized.
fn sized(held: Option<&Value>) -> Option<(Option<Decimal>, Option<Decimal>)> {
    let size = held?.get("plan")?.get("size")?;
    size.is_object().then(|| {
        (
            number(size, "risk_per_trade_percent"),
            number(size, "quantity"),
        )
    })
}

/// Writes what became of the proposal of `record`, which is not settled, if
/// the records tell. Returns whether they did.
async fn became(
    db: &impl ConnectionTrait,
    record: &action_record::Model,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    use action_record::Column as Record;

    let ended = decision::Entity::find_by_id(record.decision_id)
        .one(db)
        .await?
        .filter(|decision| decision.status != Status::Running);
    let Some(ended) = ended else {
        return Ok(false);
    };
    let decided = ended.final_decision.as_ref();
    let word = |name: &str| decided.and_then(|decided| decided.get(name)?.as_str());
    let reason = word("reason").and_then(Reason::named);
    // The action that the cycle ended with, or else why it did not.
    let by_ending = |action: Action| {
        if ended.action == Some(action) {
            (Some(action), None)
        } else {
            (Some(Action::Hold), Some(entries::cause(reason, None)))
        }
    };

    let valid = record
        .proposed_action
        .filter(|_| record.no_proposal.is_none());
    let (no_proposal, carried_out, cause) = match valid {
        // ACX-002: the cause that is known already, or how the cycle ended.
        None => {
            let why = record
                .no_proposal
                .unwrap_or_else(|| unproposed(ended.status, reason));
            (Some(why), ended.action, None)
        }
        Some(Action::Hold) => (None, Some(Action::Hold), None),
        Some(action @ (Action::OpenLong | Action::OpenShort)) => {
            // What its entry proposal says, so that the two agree.
            let entry = entry_proposal::Entity::find()
                .filter(entry_proposal::Column::DecisionId.eq(record.decision_id))
                .one(db)
                .await?;
            let (carried_out, cause) = match entry {
                // It may still open a position.
                Some(entry) if entry.settled_at.is_none() => return Ok(false),
                Some(entry) => match entry.cause {
                    None => (Some(action), None),
                    Some(cause) => (Some(Action::Hold), Some(cause)),
                },
                None => by_ending(action),
            };
            (None, carried_out, cause)
        }
        Some(action @ (Action::Close | Action::Adjust)) => {
            let (carried_out, cause) = by_ending(action);
            (None, carried_out, cause)
        }
    };

    let verdict = word("verdict").and_then(Verdict::named);
    let (risk_proposed, quantity_proposed) = sized(ended.computed.as_ref()).unwrap_or_default();
    let (risk_approved, quantity_approved) = sized(decided).unwrap_or_default();
    let passed = ended.risk_guard.as_ref();
    let risk_guard_passed = passed.and_then(|guard| guard.get("passed")?.as_bool());
    let written = action_record::Entity::update_many()
        .col_expr(Record::NoProposal, Expr::value(no_proposal))
        .col_expr(Record::Verdict, Expr::value(verdict))
        .col_expr(Record::RiskProposed, Expr::value(risk_proposed))
        .col_expr(Record::RiskApproved, Expr::value(risk_approved))
        .col_expr(Record::QuantityProposed, Expr::value(quantity_proposed))
        .col_expr(Record::QuantityApproved, Expr::value(quantity_approved))
        .col_expr(Record::RiskGuardPassed, Expr::value(risk_guard_passed))
        .col_expr(Record::CarriedOut, Expr::value(carried_out))
        .col_expr(Record::Cause, Expr::value(cause))
        .col_expr(Record::SettledAt, Expr::value(Some(now)))
        .filter(Record::Id.eq(record.id))
        .filter(Record::SettledAt.is_null())
        .exec(db)
        .await?;
    Ok(written.rows_affected == 1)
}

/// What one sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// The action records that were settled.
    pub settled: u64,
    /// The actions that were looked at: classified and scored, or found to
    /// have nothing to be judged by.
    pub measured: u64,
    /// The actions that are due and wait for the next sweep: the exchange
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
                }) => tracing::debug!("no action was due to be scored"),
                Ok(swept) => tracing::info!(
                    settled = swept.settled,
                    measured = swept.measured,
                    waiting = swept.waiting,
                    "action sweep finished"
                ),
                // Nothing is lost: what this sweep left is still due at the
                // next one.
                Err(error) => {
                    state.work.failed(Job::Actions, Utc::now());
                    tracing::warn!(%error, "action sweep failed; retrying at the next");
                    return;
                }
            }
            state.work.done(Job::Actions, Utc::now());
        };
        // The entries of one sweep share an identifier (LOG-003).
        let id = logging::correlation_id();
        one_sweep
            .instrument(tracing::info_span!("action_sweep", correlation_id = %id))
            .await;
        if !scheduler::sleep_until(Utc::now() + EVERY, &shutdown).await {
            return;
        }
    }
}

/// How long the evaluation horizon of an agent of `timeframe` is (DXP-002).
pub fn horizon(timeframe: Timeframe, settings: &ExperienceSettings) -> TimeDelta {
    super::horizon_length(timeframe, settings.horizon_candles.get())
}

/// The actions that may share a read of the candles: those of one market,
/// pair and candle length.
type Together =
    BTreeMap<(&'static str, String, i64), (MarketType, Interval, Vec<action_record::Model>)>;

/// Settles every action record that the records tell of, and scores every
/// action whose evaluation horizon has passed at `now` (ACX-001 to ACX-005).
/// Stops early, between two reads of the exchange, once `shutdown` is
/// requested.
///
/// An error is one of the database. The exchange failing is none: the
/// actions wait.
pub async fn sweep(
    state: &AppState,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
) -> Result<Swept, DbErr> {
    let db = &state.db;
    let settings = &state.settings.experience;
    let mut swept = Swept::default();

    // A proposal to open a position is settled once its entry is, and a
    // cycle that a stop of the service ended once it is ended.
    let unsettled = action_record::Entity::find()
        .filter(action_record::Column::SettledAt.is_null())
        .filter(action_record::Column::DecidedAt.gte(now - GIVE_UP))
        .order_by_asc(action_record::Column::Id)
        .all(db)
        .await?;
    for record in &unsettled {
        if became(db, record, now).await? {
            swept.settled += 1;
        }
    }

    let mut together = Together::new();
    for timeframe in Timeframe::ALL {
        let interval = settings.measure_interval.get(timeframe);
        // The horizon has passed, and so has the candle that it ends in.
        let passed_by = now - horizon(timeframe, settings) - interval.length() - SETTLE;
        let between = (passed_by - GIVE_UP, passed_by);
        for record in due(db, timeframe, between).await? {
            // One with nothing to be judged by needs no candle.
            if judged_by(&record, settings).is_none() {
                swept.measured += unjudged(db, &record, interval, now).await?;
                continue;
            }
            let key = (
                record.market_type.slug(),
                record.pair.clone(),
                interval.seconds(),
            );
            let (_, _, records) = together
                .entry(key)
                .or_insert_with(|| (record.market_type, interval, Vec::new()));
            records.push(record);
        }
    }

    let mut reads = 0;
    // Once the exchange holds requests back, it is not asked again by this
    // sweep.
    let mut held_back = false;
    for ((_, pair, _), (market, interval, records)) in together {
        let times = |record: &action_record::Model| {
            let until = record.decided_at + horizon(record.timeframe, settings);
            (record.decided_at, until)
        };
        for cluster in entries::clusters(records, interval, times) {
            let waits = cluster.len() as u64;
            if held_back || reads >= MOST_READS || shutdown.is_cancelled() {
                swept.waiting += waits;
                continue;
            }
            let from = cluster.iter().map(|record| times(record).0).min();
            let until = cluster.iter().map(|record| times(record).1).max();
            let (Some(from), Some(until)) = (from, until) else {
                continue;
            };
            // The candle that a horizon ends in has closed by then.
            let until = until + interval.length();
            let read = entries::candles(state, market, &pair, interval, (from, until), &mut reads);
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
                        "the exchange holds no candle to score an action by"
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
                        "the candles to score an action by could not be read"
                    );
                    held_back = matches!(error, ExchangeError::RateLimited | ExchangeError::Banned);
                    swept.waiting += waits;
                    continue;
                }
            };
            for record in &cluster {
                if measure(db, record, (&candles, interval), settings, now).await? {
                    swept.measured += 1;
                } else {
                    swept.waiting += 1;
                }
            }
        }
    }
    Ok(swept)
}

/// The action records of agents of `timeframe` with a valid proposal that
/// are not measured, and whose cycle decided from `from` to `until`: the
/// oldest first.
async fn due(
    db: &impl ConnectionTrait,
    timeframe: Timeframe,
    (from, until): (DateTime<Utc>, DateTime<Utc>),
) -> Result<Vec<action_record::Model>, DbErr> {
    use action_record::Column as Record;

    action_record::Entity::find()
        .filter(Record::ProposedAction.is_not_null())
        .filter(Record::NoProposal.is_null())
        .filter(Record::MeasuredAt.is_null())
        .filter(Record::Timeframe.eq(timeframe))
        .filter(Record::DecidedAt.gte(from))
        .filter(Record::DecidedAt.lte(until))
        .order_by_asc(Record::DecidedAt)
        .order_by_asc(Record::Id)
        .all(db)
        .await
}

/// What the action of `record` is judged by: where it leaves the agent, the
/// price at its decision, and how far a decisive move is from it. None
/// where there is nothing to judge it by: its snapshot held no volatility
/// measure above 0 or no price above 0.
fn judged_by(
    record: &action_record::Model,
    settings: &ExperienceSettings,
) -> Option<(scoring::Leaves, Decimal, Decimal)> {
    let leaves = scoring::Leaves::of(record.proposed_action?, record.situation?)?;
    let price = record
        .decision_price
        .filter(|price| *price > Decimal::ZERO)?;
    let decisive = scoring::decisive(record.volatility, settings)?;
    Some((leaves, price, decisive))
}

/// Stores that `record` was looked at and is not judged. Returns how many
/// it wrote.
async fn unjudged(
    db: &impl ConnectionTrait,
    record: &action_record::Model,
    interval: Interval,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    use action_record::Column as Record;

    let written = action_record::Entity::update_many()
        .col_expr(Record::Interval, Expr::value(Some(interval.to_string())))
        .col_expr(
            Record::RuleVersion,
            Expr::value(Some(scoring::RULE_VERSION)),
        )
        .col_expr(Record::MeasuredAt, Expr::value(Some(now)))
        .filter(Record::Id.eq(record.id))
        .filter(Record::MeasuredAt.is_null())
        .exec(db)
        .await?;
    Ok(written.rows_affected)
}

/// Classifies what the price did after the decision of `record` by the
/// candles `held`, scores its action, and stores both with the version of
/// the rule (ACX-003 to ACX-005). Returns whether it did: where no candle of
/// its horizon is among those of the read, the action waits.
async fn measure(
    db: &impl ConnectionTrait,
    record: &action_record::Model,
    (candles, interval): (&[Candle], Interval),
    settings: &ExperienceSettings,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    use action_record::Column as Record;

    let Some((leaves, price, decisive)) = judged_by(record, settings) else {
        return Ok(unjudged(db, record, interval, now).await? == 1);
    };
    let over = (
        record.decided_at,
        record.decided_at + horizon(record.timeframe, settings),
    );
    let Some(seen) = scoring::seen(candles, over, price, decisive) else {
        return Ok(false);
    };
    let judged = scoring::judge(leaves, record.market_type, seen.first);
    let written = action_record::Entity::update_many()
        .col_expr(Record::FirstMove, Expr::value(Some(judged.first_move)))
        .col_expr(Record::Ambiguous, Expr::value(Some(judged.ambiguous)))
        .col_expr(Record::FurthestUp, Expr::value(Some(seen.furthest_up)))
        .col_expr(Record::FurthestDown, Expr::value(Some(seen.furthest_down)))
        .col_expr(Record::Outcome, Expr::value(Some(judged.outcome)))
        .col_expr(Record::Interval, Expr::value(Some(interval.to_string())))
        .col_expr(
            Record::RuleVersion,
            Expr::value(Some(scoring::RULE_VERSION)),
        )
        .col_expr(Record::MeasuredAt, Expr::value(Some(now)))
        .filter(Record::Id.eq(record.id))
        .filter(Record::MeasuredAt.is_null())
        .exec(db)
        .await?;
    Ok(written.rows_affected == 1)
}

#[cfg(test)]
mod tests {
    use sea_orm::IntoActiveModel;

    use super::*;
    use crate::{
        agents::tests::Ready,
        db::{
            entity::{
                action_record::FirstMove,
                agent::Mode,
                entry_proposal::Cause,
                experience_score::{Outcome, Stance},
            },
            testing,
        },
        decisions::{
            self, snapshot,
            tests::{ANALYSIS, APPROVAL, Desk, PROPOSAL, SENTIMENT, close, desk, running},
        },
        experience::{
            entries::tests::{hold, minute},
            tests::REJECTION,
        },
        orders,
        prompts::output,
        provider::{Role, fake::Fault},
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn seconds(count: i64) -> TimeDelta {
        TimeDelta::seconds(count)
    }

    fn minutes(count: i64) -> TimeDelta {
        TimeDelta::minutes(count)
    }

    fn hours(count: i64) -> TimeDelta {
        TimeDelta::hours(count)
    }

    /// What a Strategist answers where it proposes nothing.
    const HOLD: &str = r#"{"stance": "neutral", "confidence": 0.5, "rationale": "Nothing stands out.", "action": "hold"}"#;

    /// Where it proposes to move the stop-loss of the position up.
    const ADJUST: &str = r#"{"stance": "bullish", "confidence": 0.6, "rationale": "The trend holds.", "action": "adjust", "stop_loss": "49500", "take_profit": "52000"}"#;

    /// Where it proposes to close the position.
    const CLOSE: &str = r#"{"stance": "bearish", "confidence": 0.7, "rationale": "The trend has turned.", "action": "close"}"#;

    /// Where it proposes to go long at a limit of 49900, below the price.
    const LIMIT: &str = r#"{"stance": "bullish", "confidence": 0.65, "rationale": "A pullback to support.", "action": "open_long", "entry_type": "limit", "entry_price": "49900", "stop_loss": "49000", "take_profit": "52000"}"#;

    /// What a Risk Reviewer answers where it approves half of the agent's
    /// risk per trade of 2%.
    const REDUCED: &str = r#"{"stance": "bullish", "confidence": 0.6, "rationale": "The setup stands, for less.", "verdict": "approve_reduced", "reasons": ["The market is thin."], "risk_per_trade_percent": 1}"#;

    /// The price at every decision of a desk.
    const PRICE: &str = "50001.5";

    /// The four roles answer `said` from now on, in their order.
    fn answer(desk: &Desk, said: [&str; 4]) {
        for (role, said) in Role::ALL.into_iter().zip(said) {
            desk.role(role).always(said);
        }
    }

    /// The candle of the hour `hour` after the first closes, and the agent
    /// decides.
    async fn cycle(desk: &Desk, hour: i64) {
        desk.candle(close() + hours(hour));
        desk.run(close() + hours(hour), seconds(2)).await;
    }

    /// Every action record, oldest first.
    async fn records(desk: &Desk) -> Vec<action_record::Model> {
        action_record::Entity::find()
            .order_by_asc(action_record::Column::Id)
            .all(&desk.state.db)
            .await
            .unwrap()
    }

    /// The one action record.
    async fn record(desk: &Desk) -> action_record::Model {
        let mut recorded = records(desk).await;
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        recorded.remove(0)
    }

    async fn swept(desk: &Desk, at: DateTime<Utc>) -> Swept {
        sweep(&desk.state, at, &CancellationToken::new())
            .await
            .unwrap()
    }

    fn reads(desk: &Desk) -> Vec<String> {
        desk.fakes.exchange.market_reads()
    }

    fn reason(decision: &decision::Model) -> &str {
        let decided = decision.final_decision.as_ref().expect("the cycle ended");
        decided["reason"].as_str().unwrap()
    }

    /// The 1-minute candle that opens so many minutes after the first
    /// candle close of a desk, and goes `up` above the price at a decision
    /// and `down` below it.
    fn candle(after: i64, up: Decimal, down: Decimal) -> Candle {
        let price = decimal(PRICE);
        Candle {
            open_time: close() + minutes(after),
            open: price,
            high: price + up,
            low: price - down,
            close: price,
            volume: Decimal::TEN,
        }
    }

    /// When the action of a cycle at the hour `hour` is due to be scored:
    /// its horizon of 4 candles and the 1-minute candle that it ends in
    /// have passed.
    fn due(hour: i64) -> DateTime<Utc> {
        close() + hours(hour + 4) + minutes(1) + SETTLE
    }

    /// ACX-002: a cycle whose Strategist did not answer has no proposal for
    /// the cause that its ending tells.
    #[test]
    fn every_ending_without_an_answer_is_a_cause() {
        use Status::{Completed, Failed, Running, Skipped};

        for reason in Reason::ALL {
            let cause = match reason {
                Reason::PreviousRunning => NoProposal::Skipped,
                Reason::CallFailed => NoProposal::CallFailed,
                Reason::Deadline => NoProposal::Deadline,
                _ => NoProposal::BrokeOff,
            };
            for status in [Completed, Failed, Running] {
                assert_eq!(unproposed(status, Some(reason)), cause, "{reason:?}");
            }
            // A skipped cycle was skipped, whatever its record says.
            assert_eq!(unproposed(Skipped, Some(reason)), NoProposal::Skipped);
        }
        assert_eq!(unproposed(Skipped, None), NoProposal::Skipped);
        assert_eq!(unproposed(Failed, None), NoProposal::BrokeOff);
        // What a cycle cannot say for itself: the exchange, a role that
        // cannot be asked, a budget, and the service.
        for reason in [
            Reason::NoSnapshot,
            Reason::CannotDecide,
            Reason::AiBudget,
            Reason::Shutdown,
            Reason::Restart,
            Reason::Internal,
        ] {
            assert_eq!(unproposed(Failed, Some(reason)), NoProposal::BrokeOff);
        }
        // Each cause has a name of its own for a report.
        let mut names: Vec<&str> = NoProposal::ALL.into_iter().map(NoProposal::name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), NoProposal::ALL.len());
    }

    /// What a decision record plans is read as it is written.
    #[test]
    fn the_size_of_a_plan_is_read_from_its_record() {
        let planned = serde_json::json!({
            "action": "open_long",
            "plan": { "size": { "quantity": "0.019", "risk_per_trade_percent": "2" } },
        });
        assert_eq!(
            sized(Some(&planned)),
            Some((Some(decimal("2")), Some(decimal("0.019"))))
        );
        // To close and to adjust size nothing, and a hold plans nothing.
        let unsized_plan = serde_json::json!({ "action": "close", "plan": { "size": null } });
        assert_eq!(sized(Some(&unsized_plan)), None);
        let hold = serde_json::json!({ "action": "hold", "reason": "proposed_hold" });
        assert_eq!(sized(Some(&hold)), None);
        assert_eq!(sized(None), None);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// ACX-001: every cycle has one action record, with what it decided on,
    /// what its Strategist proposed and what became of that.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_action_of_every_cycle_is_recorded_with_what_became_of_it() {
        use Action::{Adjust, Close, Hold, OpenLong};
        use Situation::{Long, NoPosition};

        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        let Ready { user, team, agent } = &desk.ready;

        // Hour 0: it opens a long position.
        desk.agree();
        desk.run(close(), seconds(2)).await;
        let position = orders::position(db, agent.id).await.unwrap().unwrap();
        // Hour 1: the same proposal, which does not fit an agent that
        // holds a position.
        cycle(&desk, 1).await;
        // Hour 2: to hold it.
        answer(&desk, [ANALYSIS, SENTIMENT, HOLD, APPROVAL]);
        cycle(&desk, 2).await;
        // Hour 3: to move its stop-loss.
        answer(&desk, [ANALYSIS, SENTIMENT, ADJUST, APPROVAL]);
        cycle(&desk, 3).await;
        // Hour 4: to close it.
        answer(&desk, [ANALYSIS, SENTIMENT, CLOSE, APPROVAL]);
        cycle(&desk, 4).await;
        assert_eq!(orders::position(db, agent.id).await.unwrap(), None);
        // Hour 5: to open another, which the Risk Reviewer rejects.
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REJECTION]);
        cycle(&desk, 5).await;
        // Hour 6: to hold with no position.
        answer(&desk, [ANALYSIS, SENTIMENT, HOLD, APPROVAL]);
        cycle(&desk, 6).await;

        let decided = desk.decisions().await;
        let endings: Vec<(Option<Action>, &str)> = decided
            .iter()
            .map(|decision| (decision.action, reason(decision)))
            .collect();
        assert_eq!(
            endings,
            [
                (Some(OpenLong), "approved"),
                (Some(Hold), "does_not_apply"),
                (Some(Hold), "proposed_hold"),
                (Some(Adjust), "approved"),
                (Some(Close), "approved"),
                (Some(Hold), "rejected"),
                (Some(Hold), "proposed_hold"),
            ]
        );

        let recorded = records(&desk).await;
        assert_eq!(recorded.len(), decided.len());
        let models = [0, 1, 2, 3].map(|role: usize| Some(team[role].id));
        for (record, decision) in recorded.iter().zip(&decided) {
            assert_eq!(
                (record.user_id, record.agent_id, record.decision_id),
                (user.id, agent.id, decision.id)
            );
            assert_eq!(
                (record.mode, record.market_type, record.timeframe),
                (Mode::Paper, MarketType::Spot, Timeframe::H1)
            );
            assert_eq!(record.pair, "BTCUSDT");
            assert_eq!(record.decided_at, decision.candle_close_at);
            // The model in each role, in the order of the roles.
            assert_eq!(
                [
                    record.market_analyst_model_id,
                    record.sentiment_news_analyst_model_id,
                    record.strategist_model_id,
                    record.risk_reviewer_model_id,
                ],
                models
            );
            // The price at the decision, the volatility measure that the
            // roles were given, and what the agent acts on.
            assert_eq!(record.decision_price, Some(decimal(PRICE)));
            let given = crate::db::entity::snapshot::Entity::find()
                .filter(crate::db::entity::snapshot::Column::DecisionId.eq(decision.id))
                .one(db)
                .await
                .unwrap()
                .expect("the snapshot of the cycle");
            let range = snapshot::volatility(&given.content);
            assert!(range.is_some_and(|range| range > Decimal::ZERO));
            assert_eq!(record.volatility, range);
            assert_eq!(record.min_confidence, Some(agent.min_confidence));
            // Every one of them is settled by the end of its cycle, and
            // none is scored yet.
            assert!(record.settled_at.is_some(), "{record:?}");
            assert_eq!((record.outcome, record.measured_at), (None, None));
        }

        let told: Vec<_> = recorded
            .iter()
            .map(|record| {
                (
                    (record.situation, record.trade_id),
                    (record.proposed_action, record.no_proposal),
                    (record.carried_out, record.cause),
                )
            })
            .collect();
        let held = (Some(Long), Some(position.id));
        let none = (Some(NoPosition), None);
        assert_eq!(
            told,
            [
                (none, (Some(OpenLong), None), (Some(OpenLong), None)),
                // ACX-002: no valid proposal. The cycle held.
                (
                    held,
                    (Some(OpenLong), Some(NoProposal::DoesNotFit)),
                    (Some(Hold), None)
                ),
                (held, (Some(Hold), None), (Some(Hold), None)),
                (held, (Some(Adjust), None), (Some(Adjust), None)),
                (held, (Some(Close), None), (Some(Close), None)),
                (
                    none,
                    (Some(OpenLong), None),
                    (Some(Hold), Some(Cause::Rejected))
                ),
                (none, (Some(Hold), None), (Some(Hold), None)),
            ]
        );
        // The stance and the confidence that the Strategist gave with it.
        let given: Vec<_> = recorded
            .iter()
            .map(|record| (record.stance, record.confidence))
            .collect();
        let with = |stance, confidence: &str| (Some(stance), Some(decimal(confidence)));
        assert_eq!(
            given,
            [
                with(Stance::Bullish, "0.65"),
                with(Stance::Bullish, "0.65"),
                with(Stance::Neutral, "0.5"),
                with(Stance::Bullish, "0.6"),
                with(Stance::Bearish, "0.7"),
                with(Stance::Bullish, "0.65"),
                with(Stance::Neutral, "0.5"),
            ]
        );
        // The verdict of the Risk Reviewer, which is asked of a hold too.
        let verdicts: Vec<_> = recorded.iter().map(|record| record.verdict).collect();
        assert_eq!(
            verdicts,
            [
                Some(Verdict::Approve),
                Some(Verdict::Approve),
                Some(Verdict::Approve),
                Some(Verdict::Approve),
                Some(Verdict::Approve),
                Some(Verdict::Reject),
                Some(Verdict::Approve),
            ]
        );
        // The risk and the quantity, as proposed and as approved, of the
        // position that was sized: 2% of 1000, at 1026.50075 from the entry.
        let opened = &recorded[0];
        assert_eq!(
            (opened.risk_proposed, opened.risk_approved),
            (Some(decimal("2")), Some(decimal("2")))
        );
        assert_eq!(
            (opened.quantity_proposed, opened.quantity_approved),
            (Some(decimal("0.019")), Some(decimal("0.019")))
        );
        assert_eq!(opened.risk_guard_passed, Some(true));
        // What was rejected was sized as proposed, and the Risk Guard was
        // not asked.
        let rejected = &recorded[5];
        assert_eq!(rejected.risk_proposed, Some(decimal("2")));
        assert_eq!(
            (rejected.risk_approved, rejected.quantity_approved),
            (None, None)
        );
        assert_eq!(rejected.risk_guard_passed, None);
        // To close and to hold size nothing.
        for at in [2, 4, 6] {
            let unsized_one = &recorded[at];
            assert_eq!(
                (unsized_one.risk_proposed, unsized_one.quantity_proposed),
                (None, None),
                "{unsized_one:?}"
            );
        }

        // The entry proposal of a cycle agrees with its action record. One
        // that did not fit is a proposal to open all the same (ENX-001).
        let entries = entry_proposal::Entity::find()
            .order_by_asc(entry_proposal::Column::Id)
            .all(db)
            .await
            .unwrap();
        let agreed: Vec<_> = entries
            .iter()
            .map(|entry| (entry.decision_id, entry.trade_id.is_some(), entry.cause))
            .collect();
        assert_eq!(
            agreed,
            [
                (decided[0].id, true, None),
                (decided[1].id, false, Some(Cause::Unfit)),
                (decided[5].id, false, Some(Cause::Rejected)),
            ]
        );

        // What became of a proposal is said once.
        let later = close() + hours(7);
        for decision in &decided {
            assert!(!settle(db, decision.id, later).await.unwrap());
        }
        assert_eq!(records(&desk).await, recorded);
        assert_eq!(swept(&desk, later).await.settled, 0);
    }

    /// ACX-001, DEC-008: the risk per trade and the quantity are recorded as
    /// proposed and as the Risk Reviewer approved them.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_reduced_risk_is_recorded_beside_the_proposed_one() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REDUCED]);
        desk.run(close(), seconds(2)).await;
        let reduced = record(&desk).await;
        assert_eq!(reduced.verdict, Some(Verdict::ApproveReduced));
        assert_eq!(
            (reduced.proposed_action, reduced.carried_out, reduced.cause),
            (Some(Action::OpenLong), Some(Action::OpenLong), None)
        );
        assert_eq!(
            (reduced.risk_proposed, reduced.risk_approved),
            (Some(decimal("2")), Some(decimal("1")))
        );
        assert_eq!(
            (reduced.quantity_proposed, reduced.quantity_approved),
            (Some(decimal("0.019")), Some(decimal("0.009")))
        );
        assert_eq!(reduced.risk_guard_passed, Some(true));
    }

    /// ACX-002: a cycle whose Strategist returned no valid proposal keeps
    /// the cause, and the action that it ended with. A cycle that failed
    /// after its Strategist had answered has a valid proposal, which was not
    /// carried out.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_cycle_without_a_valid_proposal_keeps_its_cause() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        let agent = &desk.ready.agent;
        desk.agree();

        // Hour 0: the Strategist cannot be reached, at the retry either.
        let strategist = desk.role(Role::Strategist);
        strategist.fail(Fault::Unreachable);
        strategist.fail(Fault::Unreachable);
        desk.run(close(), seconds(1)).await;
        // Hour 1: the Risk Reviewer gives no valid answer.
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, "Approve. Trust me."]);
        cycle(&desk, 1).await;
        desk.agree();
        // Hour 2: the exchange cannot be read.
        desk.fakes.exchange.market(None);
        desk.run(close() + hours(2), seconds(2)).await;
        // Hour 3: the close is noticed after the deadline of the cycle.
        let deadline = &desk.state.settings.decision.deadline_seconds;
        let deadline = TimeDelta::from_std(deadline.get(Timeframe::H1)).unwrap();
        desk.candle(close() + hours(3));
        desk.run(close() + hours(3), deadline + seconds(1)).await;
        // Hour 4: a cycle that started a moment before is still running.
        let before = running(&desk, close() + hours(4) - seconds(60)).await;
        open(db, agent, &before, before.started_at).await.unwrap();
        desk.candle(close() + hours(4));
        desk.run(close() + hours(4), seconds(1)).await;

        let decided = desk.decisions().await;
        let endings: Vec<(Status, &str)> = decided
            .iter()
            .filter(|decision| decision.id != before.id)
            .map(|decision| (decision.status, reason(decision)))
            .collect();
        assert_eq!(
            endings,
            [
                (Status::Failed, "call_failed"),
                (Status::Failed, "call_failed"),
                (Status::Failed, "no_snapshot"),
                (Status::Failed, "deadline"),
                (Status::Skipped, "previous_running"),
            ]
        );
        let recorded = records(&desk).await;
        let of = |decision: &decision::Model| {
            let found = recorded
                .iter()
                .find(|record| record.decision_id == decision.id);
            found.expect("the action record of the cycle").clone()
        };
        let ran: Vec<&decision::Model> = decided
            .iter()
            .filter(|decision| decision.id != before.id)
            .collect();
        let told = |record: &action_record::Model| {
            (
                (record.proposed_action, record.no_proposal),
                (record.carried_out, record.cause),
            )
        };

        // The Strategist did not answer: the cycle had been told what it
        // decides on, and held.
        let unanswered = of(ran[0]);
        assert_eq!(
            told(&unanswered),
            (
                (None, Some(NoProposal::CallFailed)),
                (Some(Action::Hold), None)
            )
        );
        assert_eq!(unanswered.situation, Some(Situation::NoPosition));
        assert_eq!(unanswered.decision_price, Some(decimal(PRICE)));
        assert!(unanswered.strategist_model_id.is_some());
        assert_eq!((unanswered.stance, unanswered.confidence), (None, None));
        // The Strategist answered, and the cycle failed after it.
        let failed = of(ran[1]);
        assert_eq!(
            told(&failed),
            (
                (Some(Action::OpenLong), None),
                (Some(Action::Hold), Some(Cause::CycleFailed))
            )
        );
        assert_eq!(failed.verdict, None);
        // The exchange could not be read: nothing is known of what the
        // cycle would have decided on.
        let unread = of(ran[2]);
        assert_eq!(
            told(&unread),
            (
                (None, Some(NoProposal::BrokeOff)),
                (Some(Action::Hold), None)
            )
        );
        assert_eq!((unread.situation, unread.decision_price), (None, None));
        assert_eq!(unread.strategist_model_id, None);
        let late = of(ran[3]);
        assert_eq!(
            told(&late),
            (
                (None, Some(NoProposal::Deadline)),
                (Some(Action::Hold), None)
            )
        );
        // A skipped cycle ends with no action, and is settled as it is
        // recorded.
        let skipped = of(ran[4]);
        assert_eq!(
            told(&skipped),
            ((None, Some(NoProposal::Skipped)), (None, None))
        );
        assert_eq!(skipped.settled_at, Some(skipped.created_at));
        for record in [&unanswered, &failed, &unread, &late, &skipped] {
            assert!(record.settled_at.is_some(), "{record:?}");
        }
        // The cycle that runs still is not settled.
        let runs = of(&before);
        assert_eq!((runs.no_proposal, runs.settled_at), (None, None));
        assert!(!settle(db, before.id, close() + hours(4)).await.unwrap());

        // At the next close it is long past its deadline, and is ended.
        desk.candle(close() + hours(5));
        desk.run(close() + hours(5), seconds(1)).await;
        let ended = records(&desk).await;
        let overdue = ended
            .iter()
            .find(|record| record.decision_id == before.id)
            .unwrap();
        assert_eq!(
            told(overdue),
            (
                (None, Some(NoProposal::Deadline)),
                (Some(Action::Hold), None)
            )
        );
        assert!(overdue.settled_at.is_some());

        // A cycle that a stop of the service interrupted is ended at the
        // next start, whether its Strategist had answered or not.
        let unasked = running(&desk, close() + hours(6)).await;
        open(db, agent, &unasked, unasked.started_at).await.unwrap();
        let asked = running(&desk, close() + hours(7)).await;
        open(db, agent, &asked, asked.started_at).await.unwrap();
        let decided_on = Decided {
            position: None,
            price: decimal(PRICE),
            volatility: Some(decimal("250")),
            models: [0, 1, 2, 3].map(|role: usize| desk.ready.team[role].id),
        };
        situate(db, agent, asked.id, &decided_on).await.unwrap();
        let proposal = output::checked(Role::Strategist, agent.market_type, HOLD)
            .expect("a valid answer of a Strategist");
        propose(db, asked.id, decided_on.situation(), &proposal)
            .await
            .unwrap();
        let restarted = close() + hours(8);
        assert_eq!(decisions::abandon_running(db, restarted).await.unwrap(), 2);
        let ended = records(&desk).await;
        let of = |decision: &decision::Model| {
            let found = ended
                .iter()
                .find(|record| record.decision_id == decision.id);
            found.unwrap()
        };
        assert_eq!(
            told(of(&unasked)),
            (
                (None, Some(NoProposal::BrokeOff)),
                (Some(Action::Hold), None)
            )
        );
        // To hold is carried out always.
        assert_eq!(
            told(of(&asked)),
            ((Some(Action::Hold), None), (Some(Action::Hold), None))
        );
        assert_eq!(of(&asked).volatility, Some(decimal("250")));
        for record in [of(&unasked), of(&asked)] {
            assert_eq!(record.settled_at, Some(restarted));
        }
    }

    /// ACX-001: a proposal to open a position is carried out where a
    /// position opened, which its entry proposal tells. While a limit entry
    /// rests, its action record waits.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_proposal_to_open_waits_for_what_its_entry_comes_to() {
        use crate::experience::entries;

        let _turn = testing::TURN.lock().await;
        let follow = async |desk: &Desk, at: DateTime<Utc>| {
            orders::pass(&desk.state, false, true, at, &CancellationToken::new()).await;
        };
        let one = Swept {
            settled: 1,
            ..Swept::default()
        };

        // The price stays above the limit until the candle has passed.
        let desk = desk().await;
        answer(&desk, [ANALYSIS, SENTIMENT, LIMIT, APPROVAL]);
        desk.run(close(), seconds(2)).await;
        let resting = record(&desk).await;
        assert_eq!(resting.proposed_action, Some(Action::OpenLong));
        assert_eq!(
            (resting.carried_out, resting.cause, resting.settled_at),
            (None, None, None)
        );
        assert_eq!(swept(&desk, close() + minutes(10)).await, Swept::default());
        hold(
            &desk,
            close(),
            vec![
                minute(1, ["50000", "50400", "49950", "50300"]),
                minute(2, ["50300", "51000", "50200", "50900"]),
            ],
        );
        follow(&desk, close() + hours(1)).await;
        let at = close() + hours(1) + minutes(1);
        // Its entry proposal says nothing yet.
        assert_eq!(swept(&desk, at).await, Swept::default());
        assert_eq!(entries::tests::swept(&desk, at).await.settled, 1);
        assert_eq!(swept(&desk, at + minutes(1)).await, one);
        let missed = record(&desk).await;
        assert_eq!(
            (missed.carried_out, missed.cause, missed.settled_at),
            (
                Some(Action::Hold),
                Some(Cause::NotFilled),
                Some(at + minutes(1))
            )
        );
        // Its cycle had approved it.
        assert_eq!(missed.verdict, Some(Verdict::Approve));
        assert_eq!(missed.risk_guard_passed, Some(true));
        assert_eq!(swept(&desk, at + minutes(2)).await, Swept::default());

        // The second candle reaches the limit.
        let desk = crate::decisions::tests::desk().await;
        answer(&desk, [ANALYSIS, SENTIMENT, LIMIT, APPROVAL]);
        desk.run(close(), seconds(2)).await;
        assert_eq!(record(&desk).await.settled_at, None);
        hold(
            &desk,
            close(),
            vec![
                minute(1, ["50000", "50100", "49950", "50000"]),
                minute(2, ["50000", "50050", "49850", "49950"]),
            ],
        );
        follow(&desk, close() + minutes(3) + seconds(5)).await;
        let at = close() + minutes(4);
        assert_eq!(entries::tests::swept(&desk, at).await.settled, 1);
        assert_eq!(swept(&desk, at).await, one);
        let filled = record(&desk).await;
        assert_eq!(
            (filled.carried_out, filled.cause, filled.settled_at),
            (Some(Action::OpenLong), None, Some(at))
        );
    }

    /// ACX-003 to ACX-005: once the evaluation horizon of a decision has
    /// passed, what the price did is classified from the 1-minute candles
    /// of the exchange and the proposed action is scored by it, whether it
    /// was carried out or not. Actions whose horizons overlap share one
    /// read. What is stored names the version of the rule, and is stored
    /// once.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_action_is_scored_once_its_horizon_has_passed() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        // Hour 0: to hold with no position.
        answer(&desk, [ANALYSIS, SENTIMENT, HOLD, APPROVAL]);
        desk.run(close(), seconds(2)).await;
        // Hour 1: to open a long position, which is rejected.
        answer(&desk, [ANALYSIS, SENTIMENT, PROPOSAL, REJECTION]);
        cycle(&desk, 1).await;
        // Hour 2: to hold with no position.
        answer(&desk, [ANALYSIS, SENTIMENT, HOLD, APPROVAL]);
        cycle(&desk, 2).await;
        let recorded = records(&desk).await;
        assert_eq!(recorded.len(), 3);
        let range = recorded[0].volatility.unwrap();
        assert!(
            recorded
                .iter()
                .all(|record| record.volatility == Some(range))
        );

        // A decisive move is 1 times the volatility measure. `far` is more
        // than that, and `near` less.
        let far = range.round_dp(2) + Decimal::ONE;
        let near = (range / Decimal::TWO).round_dp(2);
        assert!(near > Decimal::ZERO && near < range);
        let two = Decimal::TWO;
        let (three, ten) = (Decimal::from(3), Decimal::TEN);
        hold(
            &desk,
            close() + hours(2),
            vec![
                // Before the first decision: none of any horizon.
                candle(-1, ten * far, ten * far),
                candle(1, near, near),
                // Down first, for the decision of hour 0.
                candle(30, near, far),
                // Up first, for that of hour 1.
                candle(90, two * far, near),
                // After the horizon of hour 0, which ends at 240 minutes.
                // Both ways in one candle, for the decision of hour 2.
                candle(250, three * far, three * far),
                // After the horizon of hour 1, which ends at 300 minutes.
                candle(301, ten * far, ten * far),
                // After that of hour 2.
                candle(360, ten * ten * far, ten * ten * far),
            ],
        );

        // Until the horizon and its last candle have passed, nothing is
        // due and the exchange is not asked.
        let before = reads(&desk).len();
        let nothing = Swept::default();
        assert_eq!(swept(&desk, due(0) - seconds(1)).await, nothing);
        assert_eq!(reads(&desk).len(), before);
        let one = Swept {
            measured: 1,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due(0)).await, one);
        // As public market data, in one read.
        assert_eq!(reads(&desk)[before..], ["candles 1m spot BTCUSDT"]);
        let scored = records(&desk).await;
        let first = &scored[0];
        // The agent could not have been short on Spot: to stay out was
        // correct.
        assert_eq!(
            (first.first_move, first.ambiguous, first.outcome),
            (Some(FirstMove::Down), Some(false), Some(Outcome::Correct))
        );
        // The furthest that the price went within the horizon.
        assert_eq!(
            (first.furthest_up, first.furthest_down),
            (Some(two * far), Some(far))
        );
        assert_eq!(first.interval.as_deref(), Some("1m"));
        assert_eq!(first.rule_version, Some(scoring::RULE_VERSION));
        assert_eq!(first.measured_at, Some(due(0)));
        assert_eq!((scored[1].measured_at, scored[2].measured_at), (None, None));

        // The next two are due together, and share one read.
        let before = reads(&desk).len();
        let both = Swept {
            measured: 2,
            ..Swept::default()
        };
        assert_eq!(swept(&desk, due(2)).await, both);
        assert_eq!(reads(&desk)[before..], ["candles 1m spot BTCUSDT"]);
        let scored = records(&desk).await;
        // ACX-004: a proposal that was not carried out is scored as well.
        let rejected = &scored[1];
        assert_eq!(rejected.cause, Some(Cause::Rejected));
        assert_eq!(
            (rejected.first_move, rejected.ambiguous, rejected.outcome),
            (Some(FirstMove::Up), Some(false), Some(Outcome::Correct))
        );
        assert_eq!(
            (rejected.furthest_up, rejected.furthest_down),
            (Some(three * far), Some(three * far))
        );
        // One candle reached both: the move that scores the action lower
        // counts as first, and the record says so (ENX-003).
        let unclear = &scored[2];
        assert_eq!(
            (unclear.first_move, unclear.ambiguous, unclear.outcome),
            (Some(FirstMove::Up), Some(true), Some(Outcome::Incorrect))
        );
        assert_eq!(
            (unclear.furthest_up, unclear.furthest_down),
            (Some(ten * far), Some(ten * far))
        );
        assert_eq!(unclear.measured_at, Some(due(2)));
        // The first is as it was.
        assert_eq!(scored[0], *first);

        // An action is scored once.
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, due(2) + minutes(1)).await, nothing);
        assert_eq!(reads(&desk).len(), before);
        assert_eq!(records(&desk).await, scored);
    }

    /// ACX-003: an action whose candles cannot be read waits for the next
    /// sweep, and one that could not be scored for thirty days is left as
    /// it is. One whose decision has no volatility measure is looked at
    /// once, and not judged.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_action_that_cannot_be_scored_waits_and_is_given_up() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        answer(&desk, [ANALYSIS, SENTIMENT, HOLD, APPROVAL]);
        desk.run(close(), seconds(2)).await;
        let due = due(0);
        let waits = Swept {
            waiting: 1,
            ..Swept::default()
        };

        // The exchange holds no 1-minute candle.
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, due).await, waits);
        assert_eq!(reads(&desk)[before..], ["candles 1m spot BTCUSDT"]);
        // It holds none of the horizon.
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
        assert_eq!(record(&desk).await.measured_at, None);

        // Thirty days after its horizon, it is no longer asked about.
        let late = due + GIVE_UP;
        assert_eq!(swept(&desk, late - minutes(2)).await, waits);
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, late + minutes(2)).await, Swept::default());
        assert_eq!(reads(&desk).len(), before);
        assert_eq!(record(&desk).await.measured_at, None);

        // No volatility measure: looked at once, without a candle, and not
        // judged.
        let mut blind = record(&desk).await.into_active_model();
        blind.volatility = Set(None);
        blind.update(db).await.unwrap();
        let looked_at = Swept {
            measured: 1,
            ..Swept::default()
        };
        let before = reads(&desk).len();
        assert_eq!(swept(&desk, due + minutes(4)).await, looked_at);
        assert_eq!(reads(&desk).len(), before);
        let unjudged = record(&desk).await;
        assert_eq!(unjudged.measured_at, Some(due + minutes(4)));
        assert_eq!(unjudged.rule_version, Some(scoring::RULE_VERSION));
        assert_eq!(unjudged.interval.as_deref(), Some("1m"));
        assert_eq!(
            (unjudged.first_move, unjudged.ambiguous, unjudged.outcome),
            (None, None, None)
        );
        assert_eq!(swept(&desk, due + minutes(5)).await, Swept::default());
    }
}
