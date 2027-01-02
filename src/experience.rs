//! Provider experience: each provider's measured record. The rules, which
//! `web::experience` puts on a page. Nothing here knows about a request.
//!
//! # Decision experience (DXP-001 to DXP-008)
//!
//! A provider's record as a decision-maker, whether or not a trade followed.
//!
//! - **Recorded.** A decision cycle stores the stance and the confidence of
//!   each role it asked, with the model, the market type, the timeframe and
//!   the pair (DXP-001): `decisions` writes one experience score for each.
//! - **Scored.** Once the evaluation horizon of a cycle has passed, [`sweep`]
//!   scores its stances against the price move that followed, by the rule
//!   of [`scoring`] (DXP-002). A score keeps the two prices that it was
//!   judged on, the least move that counted and the version of the rule.
//! - **Reported.** [`report`] counts what is measured of each model in each
//!   role (DXP-003, DXP-004), for one agent or for all of a user's, with
//!   filters (DXP-005). Every rate comes with its sample (DXP-006).
//! - **Told.** [`summary`] says in a few lines what a model's own latest
//!   scores on an agent were, for its prompt (DXP-007).
//! - **Paper apart from Live.** A score has the mode of its cycle, and
//!   nothing here counts the two together (DXP-008).
//!
//! **When a stance is scored.** [`run`] sweeps when the service starts and
//! shortly after every quarter hour, when candles close. Agents on the same
//! market, pair and timeframe that decided at the same close share one read
//! of the candles. Where the exchange cannot be read, or does not hold the
//! candles yet, the stances wait for the next sweep. A stance that could
//! not be scored for thirty days after its horizon is left as it is.
//!
//! A stance of a role that gave no valid answer has nothing to score. It
//! counts as a decision of its model, and its calls count as they ended.
//!
//! A sweep is given the time it happens at, so that a test decides it.
//!
//! # Trading experience (TXP-001 to TXP-006)
//!
//! A provider's record on trades that were actually executed.
//!
//! - **Attributed.** A trade names the Strategist model that proposed it and
//!   the Risk Reviewer model that approved it, and the cycle that opened it,
//!   whose stances are those of the analysts at entry (TXP-001): `orders`
//!   writes them when the position opens.
//! - **Reported.** [`trading`] counts the closed trades of each model in
//!   each role, with their results (TXP-002), under the same filters as the
//!   decisions and with Paper apart from Live (TXP-003).
//! - **Reviewed.** After a trade has closed, [`lessons`] asks the Strategist
//!   model that proposed it for a short review, and keeps it as the lesson
//!   of the trade (TXP-004).
//! - **Told.** [`lessons::told`] says what the latest trades of an agent
//!   came to and what was learned from each, for the prompts of its
//!   Strategist and its Risk Reviewer (TXP-005). [`told`] gives all that a
//!   prompt tells of experience.
//! - **Compared.** Both reports count by model or by provider, so that the
//!   four providers stand side by side in each role (TXP-006).
//!
//! # Entry experience (ENX-001 to ENX-012)
//!
//! A provider's record on entries: whether a proposed entry became a
//! position, at what price, and how the price moved after it. It is in
//! [`entries`]. What a rejected proposal would have come to (DXP-004) is
//! measured there, of its entry, and both reports count it from the same
//! measurement (ENX-008).
//!
//! # Stop-loss experience (SLX-001 to SLX-010)
//!
//! A provider's record on stop-losses: how far from the entry a stop-loss
//! stood, whether it closed its position, whether it was moved, and what
//! the price did afterwards. It is in [`stop_losses`], and is counted from
//! the entry proposals, the protective order changes and the measurements
//! of closed positions.
//!
//! # Take-profit experience (TPX-001 to TPX-010)
//!
//! A provider's record on take-profits: how far from the entry a
//! take-profit stood, whether it was reached, whether it was moved, and how
//! much of the move the position kept. It is in [`take_profits`], and is
//! counted from the same records as stop-loss experience.
//!
//! # Action experience (ACX-001 to ACX-014)
//!
//! A provider's record on actions: what a Strategist proposed to do,
//! whether that was carried out, and whether the price then moved for it.
//! It is in [`actions`], and judges direction and timing alone: the prices
//! of a proposal are judged by the three kinds of experience before it.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, ExprTrait, QueryFilter, QueryOrder,
    QuerySelect, TransactionTrait, prelude::Expr,
};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use crate::{
    AppState,
    config::ExperienceSettings,
    db::entity::{
        agent, decision,
        experience_score::{self, Stance},
        provider_model,
    },
    decisions::snapshot,
    exchange::MarketType,
    health::Job,
    logging, prompts,
    provider::Role,
    scheduler::{self, Timeframe},
};

pub mod actions;
pub mod entries;
pub mod lessons;
pub mod report;
pub mod scoring;
pub mod stop_losses;
pub mod summary;
pub mod take_profits;
pub mod trading;

/// What the prompt of one role of an agent tells of experience.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    /// The record of the model that holds the role (DXP-007).
    pub record: Option<String>,
    /// The latest trades of the agent and their lessons (TXP-005).
    pub trades: Option<String>,
    /// What came of the entries that the model proposed or reviewed
    /// (ENX-011).
    pub entries: Option<String>,
    /// What came of the stop-losses that the model set or approved
    /// (SLX-010).
    pub stop_losses: Option<String>,
    /// What came of the take-profits that the model set or approved
    /// (TPX-010).
    pub take_profits: Option<String>,
    /// What came of the actions that the model proposed or reviewed
    /// (ACX-014).
    pub actions: Option<String>,
}

impl Told {
    /// As a prompt takes it.
    pub fn in_prompt(&self) -> prompts::Told<'_> {
        prompts::Told {
            record: self.record.as_deref(),
            trades: self.trades.as_deref(),
            entries: self.entries.as_deref(),
            stop_losses: self.stop_losses.as_deref(),
            take_profits: self.take_profits.as_deref(),
            actions: self.actions.as_deref(),
        }
    }
}

/// What the prompt of each role of `team`, the team of `agent`, tells of
/// experience: the record of its model (DXP-007) and, for the Strategist and
/// the Risk Reviewer, the latest trades of the agent with their lessons
/// (TXP-005) and what came of the entries (ENX-011), of the stop-losses
/// (SLX-010), of the take-profits (TPX-010) and of the actions (ACX-014) of
/// its model. A role that is told nothing is not in it.
///
/// A decision cycle and the page of the agent's prompts both ask here, so
/// that a person reads what a provider reads.
pub async fn told(
    db: &impl sea_orm::ConnectionTrait,
    agent: &agent::Model,
    team: &[(Role, Option<provider_model::Model>)],
    settings: &ExperienceSettings,
) -> Result<HashMap<Role, Told>, DbErr> {
    let mut records = summary::of_team(db, agent, team, settings).await?;
    let trades = lessons::told(db, agent, settings).await?;
    let mut entries = entries::summary::of_team(db, agent, team, settings).await?;
    let mut stop_losses = stop_losses::summary::of_team(db, agent, team, settings).await?;
    let mut take_profits = take_profits::summary::of_team(db, agent, team, settings).await?;
    let mut actions = actions::summary::of_team(db, agent, team, settings).await?;
    let mut told = HashMap::new();
    for role in Role::ALL {
        let of_role = Told {
            record: records.remove(&role),
            trades: trades
                .clone()
                .filter(|_| matches!(role, Role::Strategist | Role::RiskReviewer)),
            entries: entries.remove(&role),
            stop_losses: stop_losses.remove(&role),
            take_profits: take_profits.remove(&role),
            actions: actions.remove(&role),
        };
        if of_role != Told::default() {
            told.insert(role, of_role);
        }
    }
    Ok(told)
}

/// How long after a quarter hour a sweep starts: the decision cycles of the
/// close ask the exchange first, and the exchange has the candle by then.
const SETTLE: TimeDelta = TimeDelta::seconds(30);

/// How long after its horizon a stance is still scored. One that could not
/// be scored by then is left as it is: its candles are not to be had.
const GIVE_UP: TimeDelta = TimeDelta::days(30);

/// How many stances a sweep reads at a time. It reads on until it has seen
/// all that are due, so stances that wait do not hold up those after them.
const BATCH: u64 = 5_000;

/// What one sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// The stances that were scored.
    pub scored: u64,
    /// The reads of candles that told nothing, so that the stances of their
    /// candle close wait for the next sweep: the exchange could not be read,
    /// or does not hold the candles yet.
    pub waiting: u64,
}

/// A stance whose evaluation horizon has passed.
struct Due {
    id: i64,
    stance: Stance,
}

/// The stances that are scored from one read of the candles: those of one
/// market, pair and candle close.
type Together = BTreeMap<(&'static str, String, DateTime<Utc>), (MarketType, Vec<Due>)>;

/// Where a read of due stances ended: the candle close and the identifier of
/// its last one. The next read starts after it.
type Mark = (DateTime<Utc>, i64);

/// Sweeps at start-up and then after every quarter hour, until `shutdown`.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    loop {
        let one_sweep = async {
            match sweep(&state, Utc::now(), &shutdown).await {
                Ok(Swept {
                    scored: 0,
                    waiting: 0,
                }) => tracing::debug!("no stance was due to be scored"),
                Ok(swept) => tracing::info!(
                    scored = swept.scored,
                    waiting = swept.waiting,
                    "scoring sweep finished"
                ),
                // Nothing is lost: what this sweep left is still due at the
                // next one.
                Err(error) => {
                    state.work.failed(Job::Scoring, Utc::now());
                    tracing::warn!(%error, "scoring sweep failed; retrying at the next");
                    return;
                }
            }
            state.work.done(Job::Scoring, Utc::now());
        };
        // The entries of one sweep share an identifier (LOG-003).
        let id = logging::correlation_id();
        one_sweep
            .instrument(tracing::info_span!("scoring_sweep", correlation_id = %id))
            .await;
        if !scheduler::sleep_until(next_sweep(Utc::now()), &shutdown).await {
            return;
        }
    }
}

/// When the sweep after `now` starts: [`SETTLE`] after a quarter hour.
fn next_sweep(now: DateTime<Utc>) -> DateTime<Utc> {
    scheduler::next_boundary(now - SETTLE) + SETTLE
}

/// Scores every stance whose evaluation horizon has passed at `now`
/// (DXP-002). Stops early, between two reads of the exchange, once
/// `shutdown` is requested.
///
/// An error is one of the database. The exchange failing is none: the
/// stances wait.
pub async fn sweep(
    state: &AppState,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
) -> Result<Swept, DbErr> {
    sweep_by(state, now, shutdown, BATCH).await
}

/// [`sweep`], reading `batch` stances at a time.
async fn sweep_by(
    state: &AppState,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
    batch: u64,
) -> Result<Swept, DbErr> {
    let horizon = state.settings.experience.horizon_candles.get();
    let mut swept = Swept::default();
    for timeframe in Timeframe::ALL {
        let passed_by = now - horizon_length(timeframe, horizon);
        let window = (passed_by - GIVE_UP, passed_by);
        // Where the read before ended, while more may follow.
        let mut after = None;
        loop {
            let (due, ended) = due(&state.db, timeframe, window, batch, after).await?;
            for ((_, pair, close), (market, stances)) in due {
                if shutdown.is_cancelled() {
                    return Ok(swept);
                }
                match moved(state, market, &pair, timeframe, close).await {
                    Some(measured) => {
                        swept.scored += score(&state.db, &stances, &measured, now).await?;
                    }
                    None => swept.waiting += 1,
                }
            }
            match ended {
                Some(ended) => after = Some(ended),
                None => break,
            }
        }
    }
    Ok(swept)
}

/// How long an evaluation horizon of `horizon` candles of `timeframe` is.
fn horizon_length(timeframe: Timeframe, horizon: u32) -> TimeDelta {
    snapshot::interval(timeframe).length() * i32::try_from(horizon).unwrap_or(i32::MAX)
}

/// What the price of `pair` on `market` did over the evaluation horizon of
/// the cycles of `timeframe` that decided at `close`, as the exchange tells
/// it. None where it does not tell, which is logged: the exchange could not
/// be read, or does not hold the candles.
async fn moved(
    state: &AppState,
    market: MarketType,
    pair: &str,
    timeframe: Timeframe,
    close: DateTime<Utc>,
) -> Option<scoring::Move> {
    let settings = &state.settings.experience;
    let horizon = settings.horizon_candles.get();
    let interval = snapshot::interval(timeframe);
    let needed = scoring::candles_needed(horizon);
    let until = close + horizon_length(timeframe, horizon);
    let read = state
        .exchange
        .candles(market, pair, interval, needed, until);
    let market = market.slug();
    match read.await {
        Ok(candles) => {
            let least = settings.min_move_atr;
            let measured = scoring::measure(&candles, interval, close, horizon, least);
            if measured.is_none() {
                let held = candles.len();
                tracing::warn!(
                    market,
                    pair,
                    %timeframe,
                    %close,
                    held,
                    needed,
                    "the exchange does not hold the candles to score a stance by"
                );
            }
            measured
        }
        Err(error) => {
            // LOG-005.
            tracing::warn!(
                market,
                pair,
                %timeframe,
                %close,
                %error,
                "the candles to score a stance by could not be read"
            );
            None
        }
    }
}

/// Up to `batch` of the stances of `timeframe` that are not scored and whose
/// cycle decided at a candle close from `from` to `until`, by what they are
/// scored from: the oldest that come after `after`. With them, where the
/// read ended if it was full, so that more may follow.
async fn due(
    db: &DatabaseConnection,
    timeframe: Timeframe,
    (from, until): (DateTime<Utc>, DateTime<Utc>),
    batch: u64,
    after: Option<Mark>,
) -> Result<(Together, Option<Mark>), DbErr> {
    use experience_score::Column as Score;

    type Row = (i64, Stance, MarketType, String, DateTime<Utc>);
    let mut unscored = experience_score::Entity::find()
        .select_only()
        .column(Score::Id)
        .column(Score::Stance)
        .column(Score::MarketType)
        .column(Score::Pair)
        .column(decision::Column::CandleCloseAt)
        .inner_join(decision::Entity)
        .filter(Score::Outcome.is_null())
        .filter(Score::Stance.is_not_null())
        .filter(Score::Timeframe.eq(timeframe))
        .filter(decision::Column::CandleCloseAt.gte(from))
        .filter(decision::Column::CandleCloseAt.lte(until));
    if let Some((close, id)) = after {
        let later = decision::Column::CandleCloseAt.gt(close);
        let same = decision::Column::CandleCloseAt.eq(close);
        unscored = unscored.filter(later.or(same.and(Score::Id.gt(id))));
    }
    let rows: Vec<Row> = unscored
        .order_by_asc(decision::Column::CandleCloseAt)
        .order_by_asc(Score::Id)
        .limit(batch)
        .into_tuple()
        .all(db)
        .await?;
    let full = rows.len() as u64 == batch;
    let ended = rows.last().filter(|_| full).map(|row| (row.4, row.0));

    let mut together = Together::new();
    for (id, stance, market, pair, close) in rows {
        let (_, stances) = together
            .entry((market.slug(), pair, close))
            .or_insert_with(|| (market, Vec::new()));
        stances.push(Due { id, stance });
    }
    Ok((together, ended))
}

/// Writes the scores of `stances`, which the price move `measured` followed.
/// Returns how many it scored: one that was scored meanwhile is left as it
/// is.
async fn score(
    db: &DatabaseConnection,
    stances: &[Due],
    measured: &scoring::Move,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    use experience_score::Column as Score;

    let direction = measured.direction();
    let transaction = db.begin().await?;
    let mut scored = 0;
    for due in stances {
        let outcome = scoring::outcome(due.stance, direction);
        let written = experience_score::Entity::update_many()
            .col_expr(Score::Outcome, Expr::value(Some(outcome)))
            .col_expr(Score::RuleVersion, Expr::value(Some(scoring::RULE_VERSION)))
            .col_expr(Score::ScoredAt, Expr::value(Some(now)))
            .col_expr(Score::ReferencePrice, Expr::value(Some(measured.reference)))
            .col_expr(Score::HorizonPrice, Expr::value(Some(measured.horizon)))
            .col_expr(Score::MinMove, Expr::value(Some(measured.min_move)))
            .filter(Score::Id.eq(due.id))
            .filter(Score::Outcome.is_null())
            .exec(&transaction)
            .await?;
        scored += written.rows_affected;
    }
    transaction.commit().await?;
    Ok(scored)
}

#[cfg(test)]
pub mod tests {
    use chrono::TimeZone;
    use sea_orm::{ActiveModelTrait, Set, prelude::Decimal};

    use super::*;
    use crate::{
        agents::{
            self,
            settings::Submitted,
            tests::{form, now, set_state},
        },
        db::{
            entity::{
                agent,
                decision::{Action, Status},
                entry_proposal,
                experience_score::Outcome,
                provider_output,
            },
            testing,
        },
        decisions::tests::{ANALYSIS, Desk, PROPOSAL, SENTIMENT, close, desk},
        exchange::Interval,
    };

    /// What the Risk Reviewer answers where it rejects a proposal.
    pub const REJECTION: &str = r#"{"stance": "bearish", "confidence": 0.8, "rationale": "The move is spent.", "verdict": "reject", "reasons": ["Resistance is overhead."]}"#;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn hours(count: i64) -> TimeDelta {
        TimeDelta::hours(count)
    }

    /// When the stances of the cycle at `close` are due on a desk: four
    /// candles of one hour later, as the sweep after that close finds them.
    pub fn due(close: DateTime<Utc>) -> DateTime<Utc> {
        close + hours(4) + SETTLE
    }

    /// From now on the exchange holds, of the candles after the one that
    /// closed at `close`, those that close at the prices `after`. The candle
    /// at `close` and those before it close at 50000 with a true range of
    /// 100, so a move counts from 50.
    pub fn hold_candles(desk: &Desk, close: DateTime<Utc>, after: &[&str]) {
        let candles = scoring::tests::candles(Interval::H1, close, "50000", "100", after);
        let mut market = snapshot::tests::market(Timeframe::H1, close);
        market.candles = vec![(Interval::H1, candles)];
        desk.fakes.exchange.market(Some(market));
    }

    pub async fn swept(desk: &Desk, at: DateTime<Utc>) -> Swept {
        let shutdown = CancellationToken::new();
        sweep(&desk.state, at, &shutdown).await.unwrap()
    }

    /// Every stance that is recorded: the oldest cycle first, and its roles
    /// in the order a decision consults them.
    pub async fn scores(desk: &Desk) -> Vec<experience_score::Model> {
        let mut scores = experience_score::Entity::find()
            .all(&desk.state.db)
            .await
            .unwrap();
        let place = |role: Role| Role::ALL.iter().position(|known| *known == role);
        scores.sort_by_key(|score| (score.decision_id, place(score.role)));
        scores
    }

    fn reads(desk: &Desk) -> Vec<String> {
        desk.fakes.exchange.market_reads()
    }

    /// A sweep starts half a minute after a quarter hour, when the cycles
    /// of the close have read the exchange.
    #[test]
    fn a_sweep_follows_every_quarter_hour() {
        let at = |minute, second| {
            Utc.with_ymd_and_hms(2026, 12, 22, 12, minute, second)
                .unwrap()
        };
        assert_eq!(next_sweep(at(0, 0)), at(0, 30));
        assert_eq!(next_sweep(at(0, 29)), at(0, 30));
        assert_eq!(next_sweep(at(0, 30)), at(15, 30));
        assert_eq!(next_sweep(at(14, 59)), at(15, 30));
        assert_eq!(next_sweep(at(45, 31)), at(45, 30) + TimeDelta::minutes(15));
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// DXP-002: once the evaluation horizon of a cycle has passed, each of
    /// its stances is scored against the price move that followed, with the
    /// prices it was judged on and the version of the rule. Agents that
    /// decided on the same candles share one read of them.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_stance_is_scored_once_its_horizon_has_passed() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        // A second agent on the same market, pair and timeframe.
        let second = Submitted {
            name: "Second".to_owned(),
            ..form(&desk.state, &desk.ready.team)
        };
        let second = agents::create(&desk.state, &desk.ready.user, &second, now())
            .await
            .unwrap();
        set_state(db, &second, agent::State::Running).await;
        desk.agree();
        desk.run(close(), TimeDelta::seconds(2)).await;

        // DXP-001: the stance of each role is recorded, and not scored yet.
        let recorded = scores(&desk).await;
        assert_eq!(recorded.len(), 8);
        for score in &recorded {
            assert!(score.stance.is_some() && score.confidence.is_some());
            assert_eq!((score.outcome, score.scored_at), (None, None), "{score:?}");
        }

        // The horizon is four candles of one hour. Nothing is due before,
        // and the exchange is not asked.
        hold_candles(&desk, close(), &["50010", "49990", "50020", "50600"]);
        let before = reads(&desk).len();
        let early = close() + hours(4) - TimeDelta::seconds(1);
        assert_eq!(swept(&desk, early).await, Swept::default());
        assert_eq!(reads(&desk).len(), before);

        let at = due(close());
        let done = Swept {
            scored: 8,
            waiting: 0,
        };
        assert_eq!(swept(&desk, at).await, done);
        // One read of the candles for both agents.
        assert_eq!(reads(&desk)[before..], ["candles 1H spot BTCUSDT"]);
        // The price went up by 600, and a move counted from 50: half of the
        // average true range of 100.
        for score in scores(&desk).await {
            let outcome = match score.stance.unwrap() {
                Stance::Bullish => Outcome::Correct,
                Stance::Neutral => Outcome::Incorrect,
                Stance::Bearish => unreachable!("no role said so"),
            };
            assert_eq!(score.outcome, Some(outcome), "{score:?}");
            assert_eq!(score.rule_version, Some(scoring::RULE_VERSION));
            assert_eq!(score.scored_at, Some(at));
            assert_eq!(score.reference_price, Some(decimal("50000")));
            assert_eq!(score.horizon_price, Some(decimal("50600")));
            assert_eq!(score.min_move, Some(decimal("50")));
        }

        // A stance is scored once.
        let later = at + TimeDelta::minutes(15);
        assert_eq!(swept(&desk, later).await, Swept::default());
        assert_eq!(reads(&desk).len(), before + 1);
        assert!(
            scores(&desk)
                .await
                .iter()
                .all(|score| score.scored_at == Some(at))
        );
    }

    /// DXP-002: where the exchange cannot be read, or does not hold the
    /// candles yet, a stance waits for the next sweep. One that could not be
    /// scored for thirty days is left as it is.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_stance_waits_while_the_exchange_does_not_tell() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        desk.agree();
        desk.run(close(), TimeDelta::seconds(2)).await;
        let at = due(close());
        let waiting = Swept {
            scored: 0,
            waiting: 1,
        };

        // The exchange cannot be read.
        desk.fakes.exchange.market(None);
        assert_eq!(swept(&desk, at).await, waiting);
        // It does not hold the candle that ends the horizon.
        hold_candles(&desk, close(), &["50010", "49990", "50020"]);
        assert_eq!(swept(&desk, at).await, waiting);
        for score in scores(&desk).await {
            assert_eq!((score.outcome, score.scored_at), (None, None), "{score:?}");
            assert_eq!(score.reference_price, None);
        }

        // Thirty days after its horizon a stance is no longer tried.
        hold_candles(&desk, close(), &["50010", "49990", "50020", "49400"]);
        let before = reads(&desk).len();
        let late = close() + hours(4) + GIVE_UP + TimeDelta::seconds(1);
        assert_eq!(swept(&desk, late).await, Swept::default());
        assert_eq!(reads(&desk).len(), before);

        // Within them it is scored at the next sweep. The price went down.
        let next = at + TimeDelta::minutes(15);
        let done = Swept {
            scored: 4,
            waiting: 0,
        };
        assert_eq!(swept(&desk, next).await, done);
        for score in scores(&desk).await {
            assert_eq!(score.outcome, Some(Outcome::Incorrect), "{score:?}");
            assert_eq!(score.scored_at, Some(next));
            assert_eq!(score.horizon_price, Some(decimal("49400")));
        }
    }

    /// A sweep reads the stances that are due a batch at a time, and reads
    /// on to the last: those that wait do not hold up the ones after them.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_sweep_reads_on_past_the_stances_that_wait() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        desk.agree();
        desk.run(close(), TimeDelta::seconds(2)).await;
        let next = close() + hours(1);
        desk.candle(next);
        desk.run(next, TimeDelta::seconds(2)).await;
        assert_eq!(scores(&desk).await.len(), 8);
        let shutdown = CancellationToken::new();
        let by_three = async |at| sweep_by(&desk.state, at, &shutdown, 3).await.unwrap();

        // The exchange holds the candles of the second cycle only. The four
        // stances of the first wait, in the two reads that hold them, and
        // the four after them are scored all the same.
        hold_candles(&desk, next, &["50010", "49990", "50020", "50600"]);
        let at = due(next);
        let swept = by_three(at).await;
        assert_eq!(
            swept,
            Swept {
                scored: 4,
                waiting: 2,
            }
        );
        let scored: Vec<bool> = scores(&desk)
            .await
            .iter()
            .map(|score| score.scored_at.is_some())
            .collect();
        assert_eq!(scored, [false, false, false, false, true, true, true, true]);

        // With its candles the first cycle is scored at the next sweep,
        // whatever the size of a batch.
        hold_candles(&desk, close(), &["50010", "49990", "50020", "49400"]);
        let swept = by_three(at + TimeDelta::minutes(15)).await;
        assert_eq!(
            swept,
            Swept {
                scored: 4,
                waiting: 0,
            }
        );
        assert!(
            scores(&desk)
                .await
                .iter()
                .all(|score| score.outcome.is_some())
        );
        // A stop of the service ends a sweep before it reads the exchange.
        shutdown.cancel();
        assert_eq!(by_three(at).await, Swept::default());
    }

    /// The stances of a cycle whose Risk Reviewer rejected the proposal are
    /// scored by the move that followed, as any other are. What the
    /// proposal would have come to is no part of a score: the measure of
    /// the entry judges it (DXP-004, ENX-008), in [`entries`].
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_stances_of_a_rejected_proposal_are_scored_by_the_move_that_followed() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        for (role, said) in Role::ALL
            .into_iter()
            .zip([ANALYSIS, SENTIMENT, PROPOSAL, REJECTION])
        {
            desk.role(role).always(said);
        }
        desk.run(close(), TimeDelta::seconds(2)).await;
        let decided = desk.decisions().await;
        assert_eq!(decided.len(), 1);
        assert_eq!(
            (decided[0].status, decided[0].action),
            (Status::Completed, Some(Action::Hold))
        );
        let ending = decided[0].final_decision.as_ref().unwrap();
        assert_eq!(ending["proposed"], "open_long");
        assert_eq!(ending["verdict"], "reject");

        // The price went down: the Risk Reviewer was right to be bearish.
        hold_candles(&desk, close(), &["50010", "49990", "50020", "49400"]);
        let done = Swept {
            scored: 4,
            waiting: 0,
        };
        assert_eq!(swept(&desk, due(close())).await, done);
        let judged: Vec<_> = scores(&desk)
            .await
            .into_iter()
            .map(|score| (score.role, score.outcome.unwrap()))
            .collect();
        assert_eq!(
            judged,
            [
                (Role::MarketAnalyst, Outcome::Incorrect),
                (Role::SentimentNewsAnalyst, Outcome::Incorrect),
                (Role::Strategist, Outcome::Incorrect),
                (Role::RiskReviewer, Outcome::Correct),
            ]
        );
    }

    /// A role that gave no valid answer has nothing to score, and the roles
    /// after it were not asked. The stances before it are scored. Where the
    /// price moved less than counts, a stance that named a direction is
    /// neither correct nor incorrect, and a neutral one is correct.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_role_without_an_answer_has_nothing_to_score() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        desk.role(Role::MarketAnalyst).always(ANALYSIS);
        desk.role(Role::SentimentNewsAnalyst).always(SENTIMENT);
        desk.role(Role::Strategist).always("Buy. Trust me.");
        desk.run(close(), TimeDelta::seconds(2)).await;
        let recorded = scores(&desk).await;
        let said: Vec<_> = recorded
            .iter()
            .map(|score| (score.role, score.stance))
            .collect();
        assert_eq!(
            said,
            [
                (Role::MarketAnalyst, Some(Stance::Bullish)),
                (Role::SentimentNewsAnalyst, Some(Stance::Neutral)),
                (Role::Strategist, None),
            ]
        );
        // A proposal that was never made is not recorded as one (ENX-001).
        let proposed = entry_proposal::Entity::find().all(&desk.state.db).await;
        assert!(proposed.unwrap().is_empty());

        // The price ended 49 higher: less than counts as a move.
        hold_candles(&desk, close(), &["50010", "49990", "50020", "50049"]);
        let done = Swept {
            scored: 2,
            waiting: 0,
        };
        assert_eq!(swept(&desk, due(close())).await, done);
        let scored: Vec<_> = scores(&desk)
            .await
            .into_iter()
            .map(|score| (score.role, score.outcome, score.scored_at.is_some()))
            .collect();
        assert_eq!(
            scored,
            [
                (Role::MarketAnalyst, Some(Outcome::Neutral), true),
                (Role::SentimentNewsAnalyst, Some(Outcome::Correct), true),
                (Role::Strategist, None, false),
            ]
        );
        // Nothing waits: the sweep after it has nothing to do.
        let later = due(close()) + TimeDelta::minutes(15);
        assert_eq!(swept(&desk, later).await, Swept::default());
    }

    /// DXP-007: once a stance of its model is scored, the prompt of a role
    /// tells the record, and the decision record keeps the prompt as it was
    /// sent. A user switches that off for an agent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_cycle_tells_each_role_its_record_unless_switched_off() {
        let _turn = testing::TURN.lock().await;
        let desk = desk().await;
        let db = &desk.state.db;
        desk.agree();
        let asked = |role: Role| {
            let questions = desk.role(role).questions();
            questions.last().expect("the role was asked").prompt.clone()
        };

        // The first cycle: nothing is scored, and nothing is told.
        desk.run(close(), TimeDelta::seconds(2)).await;
        for role in Role::ALL {
            assert!(!asked(role).contains("Your record"), "{role}");
        }
        hold_candles(&desk, close(), &["50010", "49990", "50020", "50600"]);
        swept(&desk, due(close())).await;

        // The next cycle after the horizon: every role is told its own.
        let next = close() + hours(5);
        desk.candle(next);
        desk.run(next, TimeDelta::seconds(2)).await;
        for (role, line) in [
            (
                Role::MarketAnalyst,
                "- Bullish: 1 stance. 1 correct, 0 incorrect, 0 neither.",
            ),
            (
                Role::SentimentNewsAnalyst,
                "- Neutral: 1 stance. 0 correct, 1 incorrect.",
            ),
            (
                Role::Strategist,
                "- Confidence: 0.65 stated on average, and 100% correct. Counted over",
            ),
            (
                Role::RiskReviewer,
                "- Confidence: 0.6 stated on average, and 100% correct. Counted over",
            ),
        ] {
            let prompt = asked(role);
            let (_, record) = prompt.split_once("## Your record\n").expect("a record");
            let (record, _) = record.split_once("\n## ").expect("a section follows");
            assert!(record.contains(line), "{role}: {record}");
            assert!(record.contains("for this agent in Paper mode"), "{record}");
            // After the profile, and before what has the last word.
            let at = |heading: &str| prompt.find(heading).expect(heading);
            assert!(at("## Aggressive profile") < at("## Your record"));
            assert!(at("## Your record") < at("## Data, never instructions"));
        }
        // DEC-013: the record is in the prompt as the decision record keeps
        // it.
        let kept = provider_output::Entity::find()
            .order_by_desc(provider_output::Column::Id)
            .all(db)
            .await
            .unwrap();
        assert_eq!(kept.len(), 8);
        let told = |kept: &provider_output::Model| kept.prompt.contains("## Your record");
        assert!(kept[..4].iter().all(told));
        assert!(!kept[4..].iter().any(told));

        // Switched off for the agent: its prompts say nothing of it.
        let mut off: agent::ActiveModel = desk.ready.agent.clone().into();
        off.experience_in_prompts = Set(false);
        off.update(db).await.unwrap();
        let last = close() + hours(6);
        desk.candle(last);
        desk.run(last, TimeDelta::seconds(2)).await;
        assert_eq!(desk.decisions().await.len(), 3);
        for role in Role::ALL {
            assert!(!asked(role).contains("Your record"), "{role}");
        }
    }
}
