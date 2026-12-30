//! The reports of stop-loss experience (SLX-003 to SLX-010).
//!
//! [`report`] counts the stop-losses of one user, in one mode, for one agent
//! or for all of them, and for the role, the market type, the timeframe, the
//! pair, the direction and the period that a [`Filter`] names (SLX-010). A
//! stop-loss counts by the candle close that the cycle which proposed its
//! position decided at, as its entry does: the two reports count the same
//! positions.
//!
//! # Whose stop-loss it is (SLX-002)
//!
//! A position has one stop-loss, and it counts once in each of the two
//! roles: for the Strategist model that proposed it or moved it last, and
//! for the Risk Reviewer model that approved that proposal. Until a
//! stop-loss is moved, those are the models of its entry proposal. Once it
//! is moved, they are the models of the cycle that moved it last, and all
//! that is counted of the position is theirs.
//!
//! A proposal to open a position counts for the models of its own cycle,
//! whatever became of it. Asked [`By::Provider`], the report has one line
//! for each provider in each role instead (SLX-010).
//!
//! # What is reported
//!
//! | Reported | Is | Of |
//! |---|---|---|
//! | Stop-losses set | The positions that were opened | |
//! | Median distance | How far from the average fill price the stop-loss stood that the position was opened with, for half of them at most: in percent of that price, and as a multiple of the volatility measure of the cycle | those with a stop-loss on the losing side of the entry |
//! | Closed by the stop-loss, never moved | The positions that their stop-loss closed at its first price | the rated closes whose stop-loss was never moved |
//! | Closed by the stop-loss, moved | The positions that a stop-loss closed which had been moved | the rated closes whose stop-loss had been moved |
//! | Average result of each | What those positions came to, after fees and funding, in R | the positions that their stop-loss closed |
//! | Moved | The positions whose stop-loss was moved | |
//! | Too tight, protected, neither | What the price did first after a stop-loss closed a position: it reached the take-profit then in force, it went a further 1R against the position, or neither in the follow-up window (SLX-004) | those that are judged |
//! | Room used | The furthest that the price went against a position that its take-profit closed, as a share of R, for half of them at most (SLX-005) | those that are measured |
//! | Actual and unmoved result | What the positions whose stop-loss was moved came to, beside what the stop-loss and the take-profit that they were opened with would have come to, on average and in R (SLX-006) | the rated closes of them that are judged |
//! | Cut at a loss | The positions that a decision of the agent closed at a loss before their stop-loss was reached: how many, their average result in R, and which of the stop-loss and the take-profit then in force the price reached first afterwards (SLX-007) | those closes, and those of them that are judged |
//! | Refused by the Risk Guard | The proposals to open a position whose plan broke a rule that is checked on its stop-loss (SLX-008): see [`rule::ON_THE_STOP_LOSS`](crate::risk::rule::ON_THE_STOP_LOSS) | the proposals that are settled |
//! | Not rated | The positions that the user closed, that something outside the service closed, and that the service closed for lack of a stop-loss (SLX-009) | |
//!
//! What the first levels of a position would have come to did not occur: it
//! is hypothetical, and a page says so (ENX-004).
//!
//! # Which closes are rated (SLX-009)
//!
//! A position that its stop-loss, its take-profit or a decision of the agent
//! closed. One that the user closed, that was closed outside the service or
//! for lack of a stop-loss tells nothing of the stop-loss that a model set:
//! it is counted, shown, and left out of every rate and average. The
//! service closes no position at a loss limit, so there is no such close to
//! count: see [`super`].
//!
//! # R
//!
//! R is the distance from the average fill price to the stop-loss that the
//! position was opened with (ENX-002), whatever the stop-loss was moved to
//! later. A result in R is the result of the trade after its fees and its
//! funding, by what the position stood to lose at that stop-loss: as in
//! [`trading`](super::super::trading). A position without a stop-loss on the
//! losing side of its entry has no R, and counts in no figure in R.
//!
//! # Execution (SLX-008)
//!
//! [`Execution`] is no record of a provider, and is of no model: how much
//! worse than their trigger price the stop-loss orders of the counted
//! positions were filled, and how many positions the service closed for
//! lack of a stop-loss (RSK-004).
//!
//! # Since when
//!
//! A move of a stop-loss, the volatility measure, whether the Risk Guard
//! refused the stop-loss, and what follows an exit are recorded since
//! version 2 of the measuring rule. What is older holds none of them and
//! counts in no figure that needs one: nothing is filled in for the past.
//!
//! Every rate is a [`Rate`] and every other figure a [`Measure`]: each comes
//! with the size of its sample (DXP-006). Paper and Live are never counted
//! together (DXP-008): a filter names one mode. What is counted is the
//! user's own (ACC-004).

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, FromQueryResult, JoinType, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, RelationDef, RelationTrait,
    prelude::{Decimal, Expr},
    sea_query::SelectStatement,
};

use super::super::{
    entries::{
        measuring,
        report::{Measure, average, median, percent, rate},
    },
    report::{self, By, Filter, Key, Rate, Subject},
    trading,
};
use crate::{
    db::entity::{
        entry_proposal::{self, Cause},
        order::{self, Kind, Side},
        protective_order_change::{self, Level},
        provider_model,
        trade::{self, Direction, ExitReason},
        trade_measurement::{self, AfterExit},
    },
    provider::{ProviderId, Role},
};

/// The roles that a stop-loss is attributed to: the one that proposes it,
/// and the one that approves the proposal (SLX-002).
pub const ROLES: [Role; 2] = [Role::Strategist, Role::RiskReviewer];

/// The positions that their stop-loss closed, by whether it had been moved
/// (SLX-003).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stopped {
    /// Those that it closed, of the rated closes of the kind.
    pub share: Rate,
    /// What they came to on average, in R.
    pub result_r: Option<Measure>,
}

/// What the price did first after a stop-loss closed a position (SLX-004):
/// of those that are judged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AfterStop {
    /// It reached the take-profit then in force: the stop-loss was too
    /// tight.
    pub too_tight: Rate,
    /// It went a further 1R against the position: the stop-loss protected.
    pub protected: Rate,
    pub neither: Rate,
    /// How many of them the candles did not tell of, so that the further
    /// move against the position counts as first (ENX-003).
    pub ambiguous: u64,
}

/// The positions that a decision of the agent closed at a loss before their
/// stop-loss was reached (SLX-007).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cut {
    pub closes: u64,
    /// What they came to on average, in R.
    pub result_r: Option<Measure>,
    /// Which of the stop-loss and the take-profit then in force the price
    /// reached first in the follow-up window: of those that are judged.
    pub stop_loss_first: Rate,
    pub take_profit_first: Rate,
    pub neither_first: Rate,
    /// How many of them the candles did not tell of, so that the stop-loss
    /// counts as first (ENX-003).
    pub ambiguous: u64,
}

/// The positions that are counted and left out of every rate (SLX-009).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unrated {
    /// Closed by the user in the interface (AGT-008).
    pub by_user: u64,
    /// Closed by something outside the service (EXC-008).
    pub external: u64,
    /// Closed by the service for lack of a stop-loss (RSK-004).
    pub safeguard: u64,
}

impl Unrated {
    pub fn all(&self) -> u64 {
        self.by_user + self.external + self.safeguard
    }
}

/// What is measured of the stop-losses of one model as Strategist or as
/// Risk Reviewer (SLX-003 to SLX-009), or of one provider in the role
/// (SLX-010).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub role: Role,
    pub subject: Subject,
    /// The stop-losses set: the positions that were opened.
    pub set: u64,
    /// The median distance of the first stop-loss from the entry, in
    /// percent of the fill price and as a multiple of the volatility
    /// measure.
    pub distance_percent: Option<Measure>,
    pub distance_volatility: Option<Measure>,
    /// The positions that their stop-loss closed at its first price.
    pub stopped_unmoved: Stopped,
    /// Those that a stop-loss closed which had been moved.
    pub stopped_moved: Stopped,
    /// The positions whose stop-loss was moved.
    pub moved: u64,
    pub after_stop: AfterStop,
    /// The median adverse excursion of the positions that their take-profit
    /// closed, as a share of R: 0.5 is half of the room (SLX-005).
    pub room_used: Option<Measure>,
    /// Of the positions whose stop-loss was moved: what they came to on
    /// average in R, and what their first levels would have come to
    /// (SLX-006). Both are of the same positions. The second is
    /// hypothetical.
    pub moved_actual_r: Option<Measure>,
    pub moved_unmoved_r: Option<Measure>,
    pub cut: Cut,
    /// The proposals whose stop-loss the Risk Guard refused, of those that
    /// are settled (SLX-008).
    pub refused: Rate,
    pub unrated: Unrated,
}

/// How the stop-loss orders were carried out (SLX-008): no record of a
/// provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Execution {
    /// How much worse than its trigger price a stop-loss order was filled
    /// on average: in percent of that price, and in R. Below 0 where it was
    /// filled at a better price.
    pub slippage_percent: Option<Measure>,
    pub slippage_r: Option<Measure>,
    /// The positions that the service closed because no stop-loss could be
    /// placed in time (RSK-004).
    pub safeguard: u64,
}

/// The stop-loss experience of a user, as a filter counts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The Strategist and the Risk Reviewer: in the order of the roles and
    /// then of the providers.
    pub lines: Vec<Line>,
    pub execution: Execution,
}

/// A proposal to open a position, with the position that it opened and what
/// is measured of it.
#[derive(Debug, Clone, FromQueryResult)]
struct Row {
    strategist_model_id: i64,
    risk_reviewer_model_id: i64,
    direction: Direction,
    volatility: Option<Decimal>,
    placed_stop_loss: Option<Decimal>,
    settled_at: Option<DateTime<Utc>>,
    fill_price: Option<Decimal>,
    cause: Option<Cause>,
    stop_loss_refused: Option<bool>,
    // Of the position that it opened.
    trade_id: Option<i64>,
    quantity: Option<Decimal>,
    result: Option<Decimal>,
    fees: Option<Decimal>,
    funding: Option<Decimal>,
    exit_reason: Option<ExitReason>,
    // Of its measurement.
    adverse_excursion: Option<Decimal>,
    after_exit: Option<AfterExit>,
    after_exit_ambiguous: Option<bool>,
    unmoved_result: Option<Decimal>,
}

impl Row {
    /// R of the position: the distance from its fill price `fill` to the
    /// stop-loss that it was opened with.
    fn risk(&self, fill: Decimal) -> Option<Decimal> {
        self.placed_stop_loss
            .and_then(|stop_loss| measuring::risk(self.direction, fill, stop_loss))
    }

    /// The model of the proposal in `role`.
    fn model(&self, role: Role) -> i64 {
        match role {
            Role::RiskReviewer => self.risk_reviewer_model_id,
            _ => self.strategist_model_id,
        }
    }
}

/// A move of a stop-loss or of a take-profit, with the models of the cycle
/// that moved it.
#[derive(Debug, Clone, FromQueryResult)]
pub(in crate::experience) struct Move {
    trade_id: i64,
    strategist_model_id: Option<i64>,
    risk_reviewer_model_id: Option<i64>,
}

impl Move {
    /// The model of the cycle in `role`. None where its calls are no longer
    /// on record.
    pub(in crate::experience) fn model(&self, role: Role) -> Option<i64> {
        match role {
            Role::RiskReviewer => self.risk_reviewer_model_id,
            _ => self.strategist_model_id,
        }
    }
}

/// The trades of the positions of the user `user_id` that `filter` counts:
/// those that a counted proposal opened.
pub(in crate::experience) fn positions(filter: &Filter, user_id: i64) -> SelectStatement {
    filter
        .proposals(user_id)
        .select_only()
        .column(entry_proposal::Column::TradeId)
        .filter(entry_proposal::Column::TradeId.is_not_null())
        .into_query()
}

/// The last move of `level` of each of those positions, by its trade
/// (SLX-002, TPX-002): the time of a move decides, and then the order in
/// which the moves were recorded.
pub(in crate::experience) async fn last_moves(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    level: Level,
) -> Result<HashMap<i64, Move>, DbErr> {
    let moves: Vec<Move> = protective_order_change::Entity::find()
        .select_only()
        .column(protective_order_change::Column::TradeId)
        .column(protective_order_change::Column::StrategistModelId)
        .column(protective_order_change::Column::RiskReviewerModelId)
        .filter(protective_order_change::Column::UserId.eq(user_id))
        .filter(protective_order_change::Column::Level.eq(level))
        .filter(protective_order_change::Column::TradeId.in_subquery(positions(filter, user_id)))
        .order_by_asc(protective_order_change::Column::ChangedAt)
        .order_by_asc(protective_order_change::Column::Id)
        .into_model()
        .all(db)
        .await?;
    // A later move takes the place of an earlier one.
    Ok(moves
        .into_iter()
        .map(|moved| (moved.trade_id, moved))
        .collect())
}

/// A stop-loss order that was filled.
#[derive(Debug, Clone, FromQueryResult)]
struct StopOrder {
    trade_id: i64,
    side: Side,
    stop_price: Decimal,
    average_price: Decimal,
}

/// The positions that a stop-loss closed, as they are counted.
#[derive(Default)]
struct Stops {
    rated: u64,
    stopped: u64,
    result_r: Vec<Decimal>,
}

impl Stops {
    fn figures(self) -> Stopped {
        Stopped {
            share: rate(self.stopped, self.rated),
            result_r: average(&self.result_r),
        }
    }
}

/// The stop-losses of one model in one role, as they are counted.
#[derive(Default)]
struct Counted {
    settled: u64,
    refused: u64,
    set: u64,
    distance_percent: Vec<Decimal>,
    distance_volatility: Vec<Decimal>,
    moved: u64,
    unmoved_stops: Stops,
    moved_stops: Stops,
    too_tight: u64,
    protected: u64,
    neither_after_stop: u64,
    ambiguous_after_stop: u64,
    room_used: Vec<Decimal>,
    moved_actual_r: Vec<Decimal>,
    moved_unmoved_r: Vec<Decimal>,
    cut: u64,
    cut_r: Vec<Decimal>,
    cut_stop_loss: u64,
    cut_take_profit: u64,
    cut_neither: u64,
    cut_ambiguous: u64,
    unrated: Unrated,
}

impl Counted {
    /// Counts the proposal `row`, whatever became of it (SLX-008).
    fn proposal(&mut self, row: &Row) {
        if row.settled_at.is_none() {
            return;
        }
        // Of a proposal that the Risk Guard refused before the service
        // recorded for which rule, nothing is known.
        match (row.cause, row.stop_loss_refused) {
            (Some(Cause::RiskGuard), None) => {}
            (_, refused) => {
                self.settled += 1;
                self.refused += u64::from(refused == Some(true));
            }
        }
    }

    /// Counts the position that `row` opened at the price `fill`. `moved`
    /// says whether its stop-loss was moved.
    fn position(&mut self, row: &Row, fill: Decimal, moved: bool) {
        self.set += 1;
        self.moved += u64::from(moved);
        let risk = row.risk(fill);
        if let Some(risk) = risk {
            self.distance_percent.extend(percent(risk, fill));
            let volatility = row.volatility.filter(|range| *range > Decimal::ZERO);
            self.distance_volatility
                .extend(volatility.map(|range| risk / range));
        }

        let (Some(reason), Some(result)) = (row.exit_reason, row.result) else {
            // Still open.
            return;
        };
        // SLX-009: counted, and left out of every rate.
        match reason {
            ExitReason::User => self.unrated.by_user += 1,
            ExitReason::External => self.unrated.external += 1,
            ExitReason::Safeguard => self.unrated.safeguard += 1,
            ExitReason::StopLoss | ExitReason::TakeProfit | ExitReason::Decision => {}
        }
        if matches!(
            reason,
            ExitReason::User | ExitReason::External | ExitReason::Safeguard
        ) {
            return;
        }

        let net = trading::net(
            result,
            row.fees.unwrap_or_default(),
            row.funding.unwrap_or_default(),
        );
        let risked = row
            .placed_stop_loss
            .and_then(|stop_loss| trading::risked(row.direction, row.quantity?, fill, stop_loss));
        let result_r = risked.map(|risked| net / risked);

        let stops = match moved {
            true => &mut self.moved_stops,
            false => &mut self.unmoved_stops,
        };
        stops.rated += 1;
        match reason {
            ExitReason::StopLoss => {
                stops.stopped += 1;
                stops.result_r.extend(result_r);
                // SLX-004.
                let judged = match row.after_exit {
                    Some(AfterExit::TakeProfit) => Some(&mut self.too_tight),
                    Some(AfterExit::FurtherRisk) => Some(&mut self.protected),
                    Some(AfterExit::Neither) => Some(&mut self.neither_after_stop),
                    Some(AfterExit::StopLoss) | None => None,
                };
                if let Some(judged) = judged {
                    *judged += 1;
                    self.ambiguous_after_stop += u64::from(row.after_exit_ambiguous == Some(true));
                }
            }
            // SLX-005: how much of the room that the stop-loss gave was
            // used.
            ExitReason::TakeProfit => {
                let used = row.adverse_excursion.zip(risk);
                self.room_used
                    .extend(used.map(|(adverse, risk)| adverse / risk));
            }
            // SLX-007: closed at a loss before the stop-loss was reached.
            ExitReason::Decision if net < Decimal::ZERO => {
                self.cut += 1;
                self.cut_r.extend(result_r);
                let judged = match row.after_exit {
                    Some(AfterExit::StopLoss) => Some(&mut self.cut_stop_loss),
                    Some(AfterExit::TakeProfit) => Some(&mut self.cut_take_profit),
                    Some(AfterExit::Neither) => Some(&mut self.cut_neither),
                    Some(AfterExit::FurtherRisk) | None => None,
                };
                if let Some(judged) = judged {
                    *judged += 1;
                    self.cut_ambiguous += u64::from(row.after_exit_ambiguous == Some(true));
                }
            }
            ExitReason::Decision
            | ExitReason::User
            | ExitReason::External
            | ExitReason::Safeguard => {}
        }

        // SLX-006: beside what its first levels would have come to.
        if let (true, Some(actual), Some(unmoved), Some(risk)) =
            (moved, result_r, row.unmoved_result, risk)
        {
            self.moved_actual_r.push(actual);
            self.moved_unmoved_r.push(unmoved / risk);
        }
    }

    fn line(self, role: Role, subject: Subject) -> Line {
        let after_stop = self.too_tight + self.protected + self.neither_after_stop;
        let after_cut = self.cut_stop_loss + self.cut_take_profit + self.cut_neither;
        Line {
            role,
            subject,
            set: self.set,
            distance_percent: median(self.distance_percent),
            distance_volatility: median(self.distance_volatility),
            stopped_unmoved: self.unmoved_stops.figures(),
            stopped_moved: self.moved_stops.figures(),
            moved: self.moved,
            after_stop: AfterStop {
                too_tight: rate(self.too_tight, after_stop),
                protected: rate(self.protected, after_stop),
                neither: rate(self.neither_after_stop, after_stop),
                ambiguous: self.ambiguous_after_stop,
            },
            room_used: median(self.room_used),
            moved_actual_r: average(&self.moved_actual_r),
            moved_unmoved_r: average(&self.moved_unmoved_r),
            cut: Cut {
                closes: self.cut,
                result_r: average(&self.cut_r),
                stop_loss_first: rate(self.cut_stop_loss, after_cut),
                take_profit_first: rate(self.cut_take_profit, after_cut),
                neither_first: rate(self.cut_neither, after_cut),
                ambiguous: self.cut_ambiguous,
            },
            refused: rate(self.refused, self.settled),
            unrated: self.unrated,
        }
    }
}

/// Where a line stands among the others: its role and its provider, each by
/// its place among those that are known, and its model.
type Place = (Option<usize>, Option<usize>, i64);

/// What is counted for each line of a report by `by`: in the order of the
/// roles and of the providers. `Counted` is what a report counts of a line.
pub(in crate::experience) struct Tally<Counted> {
    by: By,
    /// The provider of each model.
    providers: HashMap<i64, ProviderId>,
    counted: BTreeMap<Place, (Key, Counted)>,
}

impl<Counted: Default> Tally<Counted> {
    /// Nothing counted yet, for a report by `by`.
    pub(in crate::experience) async fn new(
        db: &impl ConnectionTrait,
        by: By,
    ) -> Result<Self, DbErr> {
        let providers: HashMap<i64, ProviderId> = provider_model::Entity::find()
            .select_only()
            .column(provider_model::Column::Id)
            .column(provider_model::Column::Provider)
            .into_tuple()
            .all(db)
            .await?
            .into_iter()
            .collect();
        Ok(Self {
            by,
            providers,
            counted: BTreeMap::new(),
        })
    }

    /// What is counted, each with the group of the report that it is of.
    pub(in crate::experience) fn counted(self) -> impl Iterator<Item = (Key, Counted)> {
        self.counted.into_values()
    }

    /// What is counted of the model `model` in `role`, or of its provider.
    /// None of a model that is no longer stored.
    pub(in crate::experience) fn of(&mut self, role: Role, model: i64) -> Option<&mut Counted> {
        let provider = *self.providers.get(&model)?;
        let model = match self.by {
            By::Model => model,
            By::Provider => 0,
        };
        let place = (
            Role::ALL.iter().position(|known| *known == role),
            ProviderId::ALL.iter().position(|known| *known == provider),
            model,
        );
        let (_, counted) = self
            .counted
            .entry(place)
            .or_insert_with(|| ((role, provider, model), Counted::default()));
        Some(counted)
    }
}

/// How the stop-loss orders `orders` were filled, for positions whose R
/// `risks` holds by their trade, of which the service closed `safeguard`
/// for lack of a stop-loss.
fn execution(orders: &[StopOrder], risks: &HashMap<i64, Decimal>, safeguard: u64) -> Execution {
    let mut slippage_percent = Vec::new();
    let mut slippage_r = Vec::new();
    for order in orders {
        // A stop-loss that sells is worse the lower it is filled.
        let worse_by = match order.side {
            Side::Sell => order.stop_price - order.average_price,
            Side::Buy => order.average_price - order.stop_price,
        };
        slippage_percent.extend(percent(worse_by, order.stop_price));
        slippage_r.extend(risks.get(&order.trade_id).map(|risk| worse_by / *risk));
    }
    Execution {
        slippage_percent: average(&slippage_percent),
        slippage_r: average(&slippage_r),
        safeguard,
    }
}

/// What is measured of the stop-losses that the models of the user
/// `user_id` set and approved, as `filter` counts them. A model has a line
/// once a stop-loss of its own was set, or once a proposal of its own is
/// settled that tells whether its stop-loss was refused.
pub async fn report(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    by: By,
) -> Result<Report, DbErr> {
    use entry_proposal::Column as Proposal;
    use trade::Column as Trade;
    use trade_measurement::Column as Measurement;

    let of_proposal = |column: Proposal| Expr::col((entry_proposal::Entity, column));
    let of_trade = |column: Trade| Expr::col((trade::Entity, column));
    let of_measurement = |column: Measurement| Expr::col((trade_measurement::Entity, column));
    let measured_by: RelationDef = entry_proposal::Entity::belongs_to(trade_measurement::Entity)
        .from(Proposal::TradeId)
        .to(Measurement::TradeId)
        .into();
    let rows: Vec<Row> = filter
        .proposals(user_id)
        .join(JoinType::LeftJoin, entry_proposal::Relation::Trade.def())
        .join(JoinType::LeftJoin, measured_by)
        .select_only()
        .column(Proposal::StrategistModelId)
        .column(Proposal::RiskReviewerModelId)
        .column(Proposal::Direction)
        .column(Proposal::Volatility)
        .column(Proposal::PlacedStopLoss)
        .column(Proposal::SettledAt)
        .column(Proposal::FillPrice)
        .column(Proposal::Cause)
        .column(Proposal::StopLossRefused)
        .column(Proposal::TradeId)
        .column_as(of_trade(Trade::Quantity), "quantity")
        .column_as(of_trade(Trade::Result), "result")
        .column_as(of_trade(Trade::Fees), "fees")
        .column_as(of_trade(Trade::Funding), "funding")
        .column_as(of_trade(Trade::ExitReason), "exit_reason")
        .column_as(
            of_measurement(Measurement::AdverseExcursion),
            "adverse_excursion",
        )
        .column_as(of_measurement(Measurement::AfterExit), "after_exit")
        .column_as(
            of_measurement(Measurement::AfterExitAmbiguous),
            "after_exit_ambiguous",
        )
        .column_as(of_measurement(Measurement::UnmovedResult), "unmoved_result")
        .order_by_asc(of_proposal(Proposal::Id))
        .into_model()
        .all(db)
        .await?;

    // SLX-002: the models of the cycle that moved a stop-loss last.
    let last_moves = last_moves(db, user_id, filter, Level::StopLoss).await?;
    let stop_orders: Vec<StopOrder> = order::Entity::find()
        .select_only()
        .column(order::Column::TradeId)
        .column(order::Column::Side)
        .column(order::Column::StopPrice)
        .column(order::Column::AveragePrice)
        .filter(order::Column::UserId.eq(user_id))
        .filter(order::Column::Kind.eq(Kind::StopLoss))
        .filter(order::Column::FilledQuantity.gt(Decimal::ZERO))
        .filter(order::Column::StopPrice.is_not_null())
        .filter(order::Column::AveragePrice.is_not_null())
        .filter(order::Column::TradeId.in_subquery(positions(filter, user_id)))
        .order_by_asc(order::Column::Id)
        .into_model()
        .all(db)
        .await?;

    let asked = |role: &Role| filter.role.is_none_or(|asked| asked == *role);
    let mut tally: Tally<Counted> = Tally::new(db, by).await?;
    let mut risks = HashMap::new();
    let mut safeguard = 0;
    for row in &rows {
        let position = row.trade_id.zip(row.fill_price);
        let last_move = position.and_then(|(trade, _)| last_moves.get(&trade));
        if let Some((trade, fill)) = position {
            risks.extend(row.risk(fill).map(|risk| (trade, risk)));
            safeguard += u64::from(row.exit_reason == Some(ExitReason::Safeguard));
        }
        for role in ROLES.into_iter().filter(asked) {
            let proposer = row.model(role);
            if let Some(of_proposer) = tally.of(role, proposer) {
                of_proposer.proposal(row);
            }
            let Some((_, fill)) = position else {
                continue;
            };
            // SLX-002: of the model that moved it last, where one did.
            let its = last_move.and_then(|moved| moved.model(role));
            if let Some(of_its) = tally.of(role, its.unwrap_or(proposer)) {
                of_its.position(row, fill, last_move.is_some());
            }
        }
    }

    let counted: Vec<(Key, Counted)> = tally.counted().collect();
    let keys = counted.iter().map(|(key, _)| *key);
    let mut subjects = report::subjects(db, by, keys).await?;
    let mut lines: Vec<Line> = counted
        .into_iter()
        .filter_map(|(key, counted)| Some(counted.line(key.0, subjects.remove(&key)?)))
        // A proposal that is not settled, or that the Risk Guard refused
        // before the rule was recorded, tells nothing yet.
        .filter(|line| line.set > 0 || line.refused.of > 0)
        .collect();
    lines.sort_by_key(|line| report::place(line.role, &line.subject));
    Ok(Report {
        lines,
        execution: execution(&stop_orders, &risks, safeguard),
    })
}

/// What is measured of the stop-losses of the model `model_id` in the role
/// that `filter` names, for the user `user_id`. None where it has none
/// there, and where the filter names no role.
pub async fn of_model(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    model_id: i64,
) -> Result<Option<Line>, DbErr> {
    let Some(role) = filter.role else {
        return Ok(None);
    };
    let report = report(db, user_id, filter, By::Model).await?;
    let its_own = |line: &Line| {
        line.role == role
            && line
                .subject
                .model()
                .is_some_and(|model| model.id == model_id)
    };
    Ok(report.lines.into_iter().find(its_own))
}

#[cfg(test)]
pub mod tests {
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};

    use super::*;
    use crate::{
        db::{
            entity::{agent::Mode, decision, protective_order_change::Cause as MovedBy},
            testing,
        },
        experience::{
            entries::report::tests::seeded_entries, report::tests::Seeded, trading::tests::cycle,
        },
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn measure(value: &str, of: u64) -> Option<Measure> {
        Some(Measure {
            value: decimal(value),
            of,
        })
    }

    fn rated(part: u64, of: u64) -> Rate {
        Rate { part, of }
    }

    /// A proposal to go long that opened a position of 5 at 100, with its
    /// stop-loss at 98: R is 2, and it stood to lose 10. The volatility
    /// measure was 4. The position is still open.
    fn open() -> Row {
        Row {
            strategist_model_id: 3,
            risk_reviewer_model_id: 4,
            direction: Direction::Long,
            volatility: Some(decimal("4")),
            placed_stop_loss: Some(decimal("98")),
            settled_at: Some(chrono::DateTime::UNIX_EPOCH),
            fill_price: Some(decimal("100")),
            cause: None,
            stop_loss_refused: None,
            trade_id: Some(1),
            quantity: Some(decimal("5")),
            result: None,
            fees: None,
            funding: None,
            exit_reason: None,
            adverse_excursion: None,
            after_exit: None,
            after_exit_ambiguous: None,
            unmoved_result: None,
        }
    }

    /// The same, closed by `reason` with the net result `net`: its result
    /// was 1.5 higher, before fees of 1 and funding of 0.5.
    fn closed(reason: ExitReason, net: &str) -> Row {
        Row {
            result: Some(decimal(net) + decimal("1.5")),
            fees: Some(decimal("1")),
            funding: Some(decimal("0.5")),
            exit_reason: Some(reason),
            adverse_excursion: Some(decimal("0.5")),
            ..open()
        }
    }

    /// A proposal that opened no position for `cause`.
    fn unopened(cause: Cause, stop_loss_refused: Option<bool>) -> Row {
        Row {
            placed_stop_loss: None,
            fill_price: None,
            cause: Some(cause),
            stop_loss_refused,
            trade_id: None,
            quantity: None,
            ..open()
        }
    }

    fn line_of(counted: Counted) -> Line {
        counted.line(Role::Strategist, Subject::Provider(ProviderId::Gpt))
    }

    /// The positions `rows`, counted: each with whether its stop-loss was
    /// moved.
    fn positions(rows: &[(Row, bool)]) -> Line {
        let mut counted = Counted::default();
        for (row, moved) in rows {
            counted.position(row, row.fill_price.unwrap(), *moved);
        }
        line_of(counted)
    }

    /// SLX-003: the stop-losses set, how far from the entry they stood, how
    /// many were moved, and how many closed their position: apart for a
    /// stop-loss at its first price and for one that had been moved, each
    /// with what those positions came to.
    #[test]
    fn a_stop_loss_counts_by_whether_it_was_moved_and_whether_it_closed_its_position() {
        use ExitReason::{Decision, StopLoss, TakeProfit};

        // A wider one: 3 away from an entry at 100, with a measure of 2.
        let wide = Row {
            placed_stop_loss: Some(decimal("97")),
            volatility: Some(decimal("2")),
            ..closed(StopLoss, "-16")
        };
        // No volatility measure was recorded for one, and one has no R.
        let unmeasured = Row {
            volatility: None,
            ..closed(TakeProfit, "20")
        };
        let without = Row {
            placed_stop_loss: Some(decimal("100")),
            ..closed(StopLoss, "-1.5")
        };
        let line = positions(&[
            (open(), false),
            (closed(StopLoss, "-10.5"), false),
            (wide, false),
            (unmeasured, false),
            (closed(Decision, "4"), false),
            (without, false),
            // Moved, and closed by where it was moved to: in profit.
            (closed(StopLoss, "5"), true),
            (closed(TakeProfit, "20"), true),
            (open(), true),
        ]);
        assert_eq!(line.set, 9);
        assert_eq!(line.moved, 3);
        // 2% of 100 for seven of them, and 3% for one: the one without an
        // R has no distance.
        assert_eq!(line.distance_percent, measure("2", 8));
        // 2 of a measure of 4 for six, and 3 of 2 for one.
        assert_eq!(line.distance_volatility, measure("0.5", 7));
        // Of the five rated closes whose stop-loss was never moved, it
        // closed three: at -1.05R and at -16 of 15, and one without an R.
        assert_eq!(line.stopped_unmoved.share, rated(3, 5));
        let average = (decimal("-1.05") + decimal("-16") / decimal("15")) / decimal("2");
        assert_eq!(
            line.stopped_unmoved.result_r,
            Some(Measure {
                value: average,
                of: 2
            })
        );
        // Of the two whose stop-loss had been moved, it closed one.
        assert_eq!(line.stopped_moved.share, rated(1, 2));
        assert_eq!(line.stopped_moved.result_r, measure("0.5", 1));
        // SLX-005: how much of the room the two used that their take-profit
        // closed: 0.5 of an R of 2.
        assert_eq!(line.room_used, measure("0.25", 2));
        assert_eq!(line.unrated, Unrated::default());
        assert_eq!(line.cut, Cut::default());

        // Nothing yet.
        let nothing = line_of(Counted::default());
        assert_eq!(nothing.set, 0);
        assert_eq!(nothing.distance_percent, None);
        assert_eq!(nothing.stopped_unmoved, Stopped::default());
        assert_eq!(nothing.refused, rated(0, 0));
    }

    /// SLX-004: the positions that their stop-loss closed, by what the
    /// price did first afterwards. One that is not judged, or not yet,
    /// counts in none of the three.
    #[test]
    fn a_stop_out_counts_by_what_the_price_did_afterwards() {
        let stopped = |after: Option<AfterExit>, ambiguous: bool| Row {
            after_exit: after,
            after_exit_ambiguous: after.map(|_| ambiguous),
            ..closed(ExitReason::StopLoss, "-10.5")
        };
        // What follows a close by the take-profit is not judged.
        let taken = Row {
            after_exit: Some(AfterExit::Neither),
            ..closed(ExitReason::TakeProfit, "20")
        };
        let line = positions(&[
            (stopped(Some(AfterExit::TakeProfit), false), false),
            (stopped(Some(AfterExit::FurtherRisk), false), false),
            (stopped(Some(AfterExit::FurtherRisk), true), true),
            (stopped(Some(AfterExit::Neither), false), false),
            // Measured by the first version of the rule.
            (stopped(None, false), false),
            (taken, false),
        ]);
        assert_eq!(
            line.after_stop,
            AfterStop {
                too_tight: rated(1, 4),
                protected: rated(2, 4),
                neither: rated(1, 4),
                ambiguous: 1,
            }
        );
        assert_eq!(line.stopped_unmoved.share, rated(4, 5));
        assert_eq!(line.stopped_moved.share, rated(1, 1));
    }

    /// SLX-007: a position that a decision closed at a loss counts, with
    /// what the price reached first afterwards. One that a decision closed
    /// in profit is a rated close and no more.
    #[test]
    fn a_position_cut_at_a_loss_counts_with_what_followed() {
        let cut = |net: &str, after: Option<AfterExit>, ambiguous: bool| Row {
            after_exit: after,
            after_exit_ambiguous: after.map(|_| ambiguous),
            ..closed(ExitReason::Decision, net)
        };
        let line = positions(&[
            (cut("-4", Some(AfterExit::StopLoss), true), false),
            (cut("-6", Some(AfterExit::TakeProfit), false), false),
            (cut("-2", Some(AfterExit::Neither), false), true),
            (cut("-8", None, false), false),
            // In profit, and at nothing: not cut at a loss.
            (cut("3", Some(AfterExit::StopLoss), false), false),
            (cut("0", Some(AfterExit::StopLoss), false), false),
        ]);
        assert_eq!(
            line.cut,
            Cut {
                closes: 4,
                // -0.4R, -0.6R, -0.2R and -0.8R.
                result_r: measure("-0.5", 4),
                stop_loss_first: rated(1, 3),
                take_profit_first: rated(1, 3),
                neither_first: rated(1, 3),
                ambiguous: 1,
            }
        );
        // They are rated closes that no stop-loss closed.
        assert_eq!(line.stopped_unmoved.share, rated(0, 5));
        assert_eq!(line.stopped_moved.share, rated(0, 1));
    }

    /// SLX-006: of a position whose stop-loss was moved, the result beside
    /// what its first levels would have come to. One whose stop-loss was
    /// not moved, or that is not judged, is in neither.
    #[test]
    fn a_moved_stop_loss_is_set_beside_its_first_levels() {
        let judged = |reason, net: &str, unmoved: Option<&str>| Row {
            unmoved_result: unmoved.map(decimal),
            ..closed(reason, net)
        };
        let line = positions(&[
            // 0.5R, where its first levels would have lost 2.1 a unit.
            (judged(ExitReason::StopLoss, "5", Some("-2.1")), true),
            // 2R, where they would have made 3.9 a unit.
            (judged(ExitReason::TakeProfit, "20", Some("3.9")), true),
            (judged(ExitReason::Decision, "7", None), true),
            // Its take-profit was moved, and its stop-loss was not.
            (judged(ExitReason::TakeProfit, "20", Some("1")), false),
        ]);
        assert_eq!(line.moved, 3);
        assert_eq!(line.moved_actual_r, measure("1.25", 2));
        assert_eq!(line.moved_unmoved_r, measure("0.45", 2));
    }

    /// SLX-009: a position that its user closed, that was closed outside
    /// the service or for lack of a stop-loss is counted, and is in no rate
    /// and no average.
    #[test]
    fn a_close_that_tells_nothing_of_the_stop_loss_is_counted_and_not_rated() {
        let left_out = |reason| Row {
            after_exit: Some(AfterExit::Neither),
            unmoved_result: Some(decimal("1")),
            ..closed(reason, "-12")
        };
        let line = positions(&[
            (left_out(ExitReason::User), false),
            (left_out(ExitReason::User), true),
            (left_out(ExitReason::External), true),
            (left_out(ExitReason::Safeguard), false),
            (closed(ExitReason::TakeProfit, "20"), false),
        ]);
        assert_eq!(
            line.unrated,
            Unrated {
                by_user: 2,
                external: 1,
                safeguard: 1,
            }
        );
        assert_eq!(line.unrated.all(), 4);
        // They are stop-losses that were set, and two were moved.
        assert_eq!((line.set, line.moved), (5, 2));
        assert_eq!(line.distance_percent, measure("2", 5));
        // No rate and no average knows them.
        assert_eq!(line.stopped_unmoved.share, rated(0, 1));
        assert_eq!(line.stopped_moved, Stopped::default());
        assert_eq!(line.after_stop, AfterStop::default());
        assert_eq!(line.cut, Cut::default());
        assert_eq!(line.moved_actual_r, None);
        assert_eq!(line.moved_unmoved_r, None);
    }

    /// SLX-008: the proposals whose stop-loss the Risk Guard refused, of
    /// those that are settled. One that it refused before the service
    /// recorded for which rule is left out, and so is one that is not
    /// settled.
    #[test]
    fn a_refused_stop_loss_is_a_share_of_the_settled_proposals() {
        let unsettled = Row {
            settled_at: None,
            ..unopened(Cause::RiskGuard, Some(true))
        };
        let mut counted = Counted::default();
        for row in [
            open(),
            closed(ExitReason::StopLoss, "-10.5"),
            unopened(Cause::Rejected, None),
            unopened(Cause::RiskGuard, Some(true)),
            unopened(Cause::RiskGuard, Some(true)),
            // For a rule that its stop-loss is not checked on.
            unopened(Cause::RiskGuard, Some(false)),
            unopened(Cause::RiskGuard, None),
            unsettled,
        ] {
            counted.proposal(&row);
        }
        let line = line_of(counted);
        assert_eq!(line.refused, rated(2, 6));
        // A proposal is no stop-loss that was set.
        assert_eq!(line.set, 0);
    }

    /// SLX-008: how much worse than its trigger a stop-loss order was
    /// filled is told apart, in percent and in R, with the positions that
    /// were closed for lack of a stop-loss.
    #[test]
    fn execution_is_told_apart_from_the_record_of_a_provider() {
        let order = |trade_id, side, stop: &str, filled: &str| StopOrder {
            trade_id,
            side,
            stop_price: decimal(stop),
            average_price: decimal(filled),
        };
        let orders = [
            // Sold 0.2 below its trigger, of an R of 2.
            order(1, Side::Sell, "100", "99.8"),
            // Bought 0.5 above it, of an R of 2.5.
            order(2, Side::Buy, "100", "100.5"),
            // Sold at a better price, for a position without an R.
            order(3, Side::Sell, "100", "100.1"),
        ];
        let risks = HashMap::from([(1, decimal("2")), (2, decimal("2.5"))]);
        let told = execution(&orders, &risks, 2);
        // 0.2%, 0.5% and -0.1%.
        assert_eq!(told.slippage_percent, measure("0.2", 3));
        // 0.1R and 0.2R.
        assert_eq!(told.slippage_r, measure("0.15", 2));
        assert_eq!(told.safeguard, 2);
        assert_eq!(execution(&[], &risks, 0), Execution::default());
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// Records what stop-loss experience counts beside the entries that
    /// `seeded` holds, for the two positions of Ada's first agent on paper.
    /// Grok is the model that no cycle of the seed asked as Strategist.
    ///
    /// | Position | Recorded here |
    /// |---|---|
    /// | long of hour 0, filled at 100 with its stop-loss at 98, closed by its take-profit at 28.5 net | a quantity of 10 and a volatility measure of 4. Its stop-loss was moved to 99 by a cycle of GPT and Claude, and then to 99.5 by one of Grok and Claude. Its first levels would have come to 3 a unit |
    /// | short of hour 4, filled at 99.5 with its stop-loss at 102, closed by its stop-loss at -11 net | a quantity of 4 and a volatility measure of 5. Its take-profit was moved. Afterwards the price went a further 1R against it, in a candle that reached its take-profit too. Its stop-loss order was filled at 102.2 |
    ///
    /// The proposal of hour 5, which the Risk Reviewer rejected, becomes one
    /// that the Risk Guard refused for its stop-loss.
    pub async fn seed_stop_losses(seeded: &Seeded) {
        use entry_proposal::Column as Proposal;
        use sea_orm::sea_query::Expr;

        let db = &seeded.state.db;
        let [_, grok, gpt, claude] = &seeded.team;
        let opened_by = async |cycle: &decision::Model| {
            trade::Entity::find()
                .filter(trade::Column::EntryDecisionId.eq(cycle.id))
                .one(db)
                .await
                .unwrap()
                .expect("the cycle opened a trade")
        };
        let of_quantity = async |opened: trade::Model, quantity: &str| {
            let mut row: trade::ActiveModel = opened.into();
            row.quantity = Set(decimal(quantity));
            row.update(db).await.unwrap()
        };
        let volatile = async |cycle: &decision::Model, range: &str| {
            entry_proposal::Entity::update_many()
                .col_expr(Proposal::Volatility, Expr::value(Some(decimal(range))))
                .filter(Proposal::DecisionId.eq(cycle.id))
                .exec(db)
                .await
                .unwrap();
        };
        let moved = async |position: &trade::Model,
                           level: Level,
                           (old, new): (&str, &str),
                           strategist: &provider_model::Model,
                           minutes: i64| {
            protective_order_change::ActiveModel {
                user_id: Set(position.user_id),
                agent_id: Set(position.agent_id),
                trade_id: Set(position.id),
                level: Set(level),
                old_price: Set(Some(decimal(old))),
                new_price: Set(decimal(new)),
                cause: Set(MovedBy::Decision),
                decision_id: Set(None),
                strategist_model_id: Set(Some(strategist.id)),
                risk_reviewer_model_id: Set(Some(claude.id)),
                changed_at: Set(position.opened_at + TimeDelta::minutes(minutes)),
                ..Default::default()
            }
            .insert(db)
            .await
            .unwrap();
        };
        let measured = async |position: &trade::Model| {
            trade_measurement::Entity::find()
                .filter(trade_measurement::Column::TradeId.eq(position.id))
                .one(db)
                .await
                .unwrap()
                .expect("the position is measured")
        };
        let paper = Mode::Paper;

        let first = cycle(db, &seeded.agent, paper, 0).await;
        let long = of_quantity(opened_by(&first).await, "10").await;
        volatile(&first, "4").await;
        // The later move is told first: the time of a move decides.
        moved(&long, Level::StopLoss, ("99", "99.5"), grok, 40).await;
        moved(&long, Level::StopLoss, ("98", "99"), gpt, 20).await;
        let mut measurement: trade_measurement::ActiveModel = measured(&long).await.into();
        measurement.unmoved_first = Set(Some(entry_proposal::Reached::TakeProfit));
        measurement.unmoved_ambiguous = Set(Some(false));
        measurement.unmoved_result = Set(Some(decimal("3")));
        measurement.update(db).await.unwrap();

        let fifth = cycle(db, &seeded.agent, paper, 4).await;
        let short = of_quantity(opened_by(&fifth).await, "4").await;
        volatile(&fifth, "5").await;
        moved(&short, Level::TakeProfit, ("96", "95"), grok, 10).await;
        let mut measurement: trade_measurement::ActiveModel = measured(&short).await.into();
        measurement.after_exit = Set(Some(AfterExit::FurtherRisk));
        measurement.after_exit_ambiguous = Set(Some(true));
        measurement.update(db).await.unwrap();
        order::ActiveModel {
            user_id: Set(short.user_id),
            agent_id: Set(short.agent_id),
            decision_id: Set(None),
            trade_id: Set(Some(short.id)),
            mode: Set(short.mode),
            market_type: Set(short.market_type),
            pair: Set(short.pair.clone()),
            client_order_id: Set(format!("stop-of-{}", short.id)),
            side: Set(Side::Buy),
            kind: Set(Kind::StopLoss),
            reduce_only: Set(false),
            quantity: Set(short.quantity),
            stop_price: Set(Some(decimal("102"))),
            state: Set(order::State::Filled),
            filled_quantity: Set(short.quantity),
            average_price: Set(Some(decimal("102.2"))),
            external: Set(false),
            created_at: Set(short.opened_at),
            updated_at: Set(short.opened_at),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();

        let sixth = cycle(db, &seeded.agent, paper, 5).await;
        entry_proposal::Entity::update_many()
            .col_expr(Proposal::Cause, Expr::value(Some(Cause::RiskGuard)))
            .col_expr(Proposal::StopLossRefused, Expr::value(Some(true)))
            .filter(Proposal::DecisionId.eq(sixth.id))
            .exec(db)
            .await
            .unwrap();
    }

    /// The experience of [`seeded_entries`], with what [`seed_stop_losses`]
    /// records.
    pub async fn seeded_stop_losses() -> Seeded {
        let seeded = seeded_entries().await;
        seed_stop_losses(&seeded).await;
        seeded
    }

    async fn told(db: &DatabaseConnection, user: i64, filter: &Filter, by: By) -> Report {
        report(db, user, filter, by).await.unwrap()
    }

    /// SLX-002 to SLX-010: a stop-loss counts for the Strategist that
    /// proposed it or moved it last, and for the Risk Reviewer that approved
    /// that proposal. Paper and Live stay apart (DXP-008), another user's
    /// stop-losses are not counted (ACC-004), and a report is narrowed by
    /// direction.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_measures_the_stop_losses_of_each_model_in_each_role() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_stop_losses().await;
        let db = &seeded.state.db;
        let [_, grok, gpt, claude] = &seeded.team;
        let of_model = |model: &provider_model::Model| Subject::Model(Box::new(model.clone()));
        let ada = seeded.ada.id;

        let paper = Filter::of(Mode::Paper);
        let report = told(db, ada, &paper, By::Model).await;
        let [of_gpt, of_grok, of_claude] = report.lines.as_slice() else {
            panic!("three lines: {:?}", report.lines);
        };
        // The Strategist that proposed both positions has the one whose
        // stop-loss nobody moved: the short of hour 4, whose take-profit
        // was moved.
        assert_eq!(
            (of_gpt.role, &of_gpt.subject),
            (Role::Strategist, &of_model(gpt))
        );
        let short_percent = decimal("250") / decimal("99.5");
        let stopped = Stopped {
            share: rated(1, 1),
            // -11 of the 10 that it stood to lose.
            result_r: measure("-1.1", 1),
        };
        let protected = AfterStop {
            too_tight: rated(0, 1),
            protected: rated(1, 1),
            neither: rated(0, 1),
            ambiguous: 1,
        };
        // Five of its six proposals are settled, and the Risk Guard refused
        // the stop-loss of one.
        let refused = rated(1, 5);
        assert_eq!(
            *of_gpt,
            Line {
                role: Role::Strategist,
                subject: of_model(gpt),
                set: 1,
                distance_percent: Some(Measure {
                    value: short_percent,
                    of: 1
                }),
                distance_volatility: measure("0.5", 1),
                stopped_unmoved: stopped.clone(),
                stopped_moved: Stopped::default(),
                moved: 0,
                after_stop: protected.clone(),
                room_used: None,
                moved_actual_r: None,
                moved_unmoved_r: None,
                cut: Cut::default(),
                refused,
                unrated: Unrated::default(),
            }
        );
        // The Strategist that moved the stop-loss of the long last has all
        // of that position, and proposed nothing.
        let long = Line {
            role: Role::Strategist,
            subject: of_model(grok),
            set: 1,
            distance_percent: measure("2", 1),
            distance_volatility: measure("0.5", 1),
            stopped_unmoved: Stopped::default(),
            stopped_moved: Stopped {
                share: rated(0, 1),
                result_r: None,
            },
            moved: 1,
            after_stop: AfterStop::default(),
            // 0.5 of an R of 2.
            room_used: measure("0.25", 1),
            // 28.5 of the 20 that it stood to lose, and 3 of an R of 2.
            moved_actual_r: measure("1.425", 1),
            moved_unmoved_r: measure("1.5", 1),
            cut: Cut::default(),
            refused: rated(0, 0),
            unrated: Unrated::default(),
        };
        assert_eq!(*of_grok, long);
        // The Risk Reviewer approved every one of them.
        assert_eq!(
            *of_claude,
            Line {
                role: Role::RiskReviewer,
                subject: of_model(claude),
                set: 2,
                // The lower of the two.
                distance_percent: measure("2", 2),
                distance_volatility: measure("0.5", 2),
                stopped_unmoved: stopped.clone(),
                moved: 1,
                after_stop: protected.clone(),
                refused,
                ..long.clone()
            }
        );
        // SLX-008: the stop-loss order was filled 0.2 above its trigger at
        // 102, of an R of 2.5. No position was closed for lack of one.
        assert_eq!(
            report.execution,
            Execution {
                slippage_percent: Some(Measure {
                    value: decimal("20") / decimal("102"),
                    of: 1
                }),
                slippage_r: measure("0.08", 1),
                safeguard: 0,
            }
        );

        // SLX-010: by provider, and narrowed by role and by direction.
        let by_provider = told(db, ada, &paper, By::Provider).await;
        let subjects: Vec<_> = by_provider
            .lines
            .iter()
            .map(|line| (line.role, line.subject.clone(), line.set))
            .collect();
        assert_eq!(
            subjects,
            [
                (Role::Strategist, Subject::Provider(ProviderId::Gpt), 1),
                (Role::Strategist, Subject::Provider(ProviderId::Grok), 1),
                (Role::RiskReviewer, Subject::Provider(ProviderId::Claude), 2),
            ]
        );
        let reviewed = Filter {
            role: Some(Role::RiskReviewer),
            ..paper.clone()
        };
        let lines = told(db, ada, &reviewed, By::Model).await.lines;
        assert_eq!(lines, std::slice::from_ref(of_claude));
        let of_analyst = Filter {
            role: Some(Role::MarketAnalyst),
            ..paper.clone()
        };
        assert!(told(db, ada, &of_analyst, By::Model).await.lines.is_empty());
        let short = Filter {
            direction: Some(Direction::Short),
            ..paper.clone()
        };
        let shorts = told(db, ada, &short, By::Model).await;
        let sets: Vec<_> = shorts
            .lines
            .iter()
            .map(|line| (line.role, line.subject.provider(), line.set, line.refused))
            .collect();
        // The short of hour 4 and the proposal of hour 5.
        assert_eq!(
            sets,
            [
                (Role::Strategist, ProviderId::Gpt, 1, rated(1, 2)),
                (Role::RiskReviewer, ProviderId::Claude, 1, rated(1, 2)),
            ]
        );
        assert_eq!(shorts.execution, report.execution);
        let long_only = Filter {
            direction: Some(Direction::Long),
            ..paper.clone()
        };
        let longs = told(db, ada, &long_only, By::Model).await;
        assert_eq!(longs.execution, Execution::default());
        // The entry type narrows nothing here.
        let at_limit = Filter {
            entry: Some(entry_proposal::EntryType::Limit),
            ..paper.clone()
        };
        assert_eq!(told(db, ada, &at_limit, By::Model).await, report);
        // The second agent has a proposal that is not settled, and no
        // stop-loss that was set: nothing is told of it yet.
        let of_second = Filter {
            agent: Some(seeded.second.id),
            ..paper.clone()
        };
        let lines = told(db, ada, &of_second, By::Model).await.lines;
        assert!(lines.is_empty(), "{lines:?}");

        // DXP-008: the position that was opened with real funds, of which
        // nothing more is recorded.
        let live = told(db, ada, &Filter::of(Mode::Live), By::Model).await;
        let sets: Vec<_> = live
            .lines
            .iter()
            .map(|line| (line.subject.provider(), line.set, line.moved, line.refused))
            .collect();
        assert_eq!(
            sets,
            [
                (ProviderId::Gpt, 1, 0, rated(0, 1)),
                (ProviderId::Claude, 1, 0, rated(0, 1)),
            ]
        );
        // ACC-004: Grace has her own proposal, which the Risk Guard refused
        // before the service recorded for which rule, and nothing of Ada's.
        let hers = told(db, seeded.grace.id, &paper, By::Model).await;
        assert_eq!(hers, Report::default());

        // The line of one model in one role, as its prompt is told it.
        let as_strategist = Filter {
            role: Some(Role::Strategist),
            ..paper.clone()
        };
        let its_own = of_model_line(db, ada, &as_strategist, grok.id).await;
        assert_eq!(its_own, Some(long));
        assert_eq!(
            of_model_line(db, ada, &as_strategist, claude.id).await,
            None
        );
        assert_eq!(of_model_line(db, ada, &paper, grok.id).await, None);
    }

    async fn of_model_line(
        db: &DatabaseConnection,
        user: i64,
        filter: &Filter,
        model: i64,
    ) -> Option<Line> {
        of_model(db, user, filter, model).await.unwrap()
    }
}
