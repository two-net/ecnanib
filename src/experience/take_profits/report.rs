//! The reports of take-profit experience (TPX-003 to TPX-010).
//!
//! [`report`] counts the take-profits of one user, in one mode, for one
//! agent or for all of them, and for the role, the market type, the
//! timeframe, the pair, the direction and the period that a [`Filter`] names
//! (TPX-010). A take-profit counts by the candle close that the cycle which
//! proposed its position decided at, as its entry and its stop-loss do: the
//! three reports count the same positions. The entry type narrows nothing
//! here.
//!
//! # Whose take-profit it is (TPX-002)
//!
//! A position has one take-profit, and it counts once in each of the two
//! roles: for the Strategist model that proposed it or moved it last, and
//! for the Risk Reviewer model that approved that proposal. Until a
//! take-profit is moved, those are the models of its entry proposal. Once it
//! is moved, they are the models of the cycle that moved it last, and all
//! that is counted of the position is theirs. A move of the stop-loss alone
//! changes nothing of that. Asked [`By::Provider`], the report has one line
//! for each provider in each role instead (TPX-010).
//!
//! # What is reported
//!
//! | Reported | Is | Of |
//! |---|---|---|
//! | Take-profits set | The positions that were opened | |
//! | Median distance | How far from the average fill price the take-profit stood that the position was opened with, for half of them at most: in percent of that price, and in R, which is the planned reward-to-risk ratio (TPX-001, TPX-003) | those with a take-profit on the winning side of the entry, and in R those with an R |
//! | Closed by the take-profit | The positions that their take-profit closed | the rated closes |
//! | Result beside planned | What the rated closes came to on average, after fees and funding, in R, beside the planned reward-to-risk ratio of the same positions on average | the rated closes with an R and a planned ratio |
//! | Moved | The positions whose take-profit was moved | |
//! | Further move, too near | How far beyond the take-profit that closed a position the price went in the follow-up window, in R and for half of them at most, and the positions of which it went at least 1R beyond it (TPX-004) | the positions that their take-profit closed, with an R and a candle of the window |
//! | Too far | The positions of which the price covered at least `experience.near_miss_percent` of the distance from the entry to the take-profit, and which then closed further from it (TPX-005) | the rated closes that their take-profit did not close and that are judged |
//! | Kept | The result for each unit, after fees and funding, as a share of the favorable excursion, for half of them at most (TPX-006) | the rated closes that ended in profit and are measured |
//! | Actual and unmoved result | What the positions whose take-profit was moved came to, beside what the stop-loss and the take-profit that they were opened with would have come to, on average and in R (TPX-007) | the rated closes of them that are judged |
//! | Closed early | The positions that a decision of the agent closed in profit before their take-profit was reached: how many, their average result in R, and which of the take-profit and the stop-loss then in force the price reached first afterwards (TPX-008) | those closes, and those of them that are judged |
//! | Not rated | The positions that the user closed, that something outside the service closed, and that the service closed for lack of a stop-loss (TPX-009) | |
//!
//! What the first levels of a position would have come to did not occur: it
//! is hypothetical, and a page says so (ENX-004).
//!
//! # A take-profit that was too far (TPX-005)
//!
//! The distance is from the average fill price to the take-profit that was
//! in force when the position closed. How far the price went is how far it
//! went in favor of the position while that take-profit stood: of a
//! take-profit that was never moved the favorable excursion, and of one that
//! was moved what version 3 of the measuring rule measures since its last
//! move. A position whose take-profit was moved and that an older version
//! measured is not judged. The position closed further from its take-profit
//! where its exit lies short of the furthest that the price went: one that a
//! decision closed at its best price did not.
//!
//! # Which closes are rated (TPX-009)
//!
//! As in [stop-loss experience](super::super::stop_losses::report): a
//! position that its stop-loss, its take-profit or a decision of the agent
//! closed. One that the user closed, that was closed outside the service or
//! for lack of a stop-loss tells nothing of the take-profit that a model
//! set: it is counted, shown, and left out of every rate, average and
//! median. The service closes no position at a loss limit.
//!
//! # R
//!
//! R is the distance from the average fill price to the stop-loss that the
//! position was opened with (ENX-002). A result in R is the result of the
//! trade after its fees and its funding, by what the position stood to lose
//! at that stop-loss. A position without a stop-loss on the losing side of
//! its entry has no R, and counts in no figure in R.
//!
//! Every rate is a [`Rate`] and every other figure a [`Measure`]: each comes
//! with the size of its sample (DXP-006). Paper and Live are never counted
//! together (DXP-008): a filter names one mode. What is counted is the
//! user's own (ACC-004).

use sea_orm::{
    ConnectionTrait, DbErr, EntityTrait, FromQueryResult, JoinType, QueryOrder, QuerySelect,
    RelationDef, RelationTrait,
    prelude::{Decimal, Expr},
};

pub use super::super::stop_losses::report::{ROLES, Unrated};
use super::super::{
    entries::{
        measuring,
        report::{Measure, average, median, percent, rate},
    },
    report::{self, By, Filter, Key, Rate, Subject},
    stop_losses::report::{Tally, last_moves},
    trading,
};
use crate::{
    config::ExperienceSettings,
    db::entity::{
        entry_proposal,
        protective_order_change::Level,
        trade::{self, Direction, ExitReason},
        trade_measurement::{self, AfterExit},
    },
    provider::Role,
};

/// What the price did after a take-profit closed a position (TPX-004): of
/// those that are judged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AfterTake {
    /// How far beyond the take-profit the price went in the follow-up
    /// window, in R and for half of them at most. 0 where it never did.
    pub further_r: Option<Measure>,
    /// It went at least 1R beyond the take-profit: the take-profit was too
    /// near.
    pub too_near: Rate,
}

/// The positions that a decision of the agent closed in profit before their
/// take-profit was reached (TPX-008).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Early {
    pub closes: u64,
    /// What they came to on average, in R.
    pub result_r: Option<Measure>,
    /// Which of the take-profit and the stop-loss then in force the price
    /// reached first in the follow-up window: of those that are judged.
    pub take_profit_first: Rate,
    pub stop_loss_first: Rate,
    pub neither_first: Rate,
    /// How many of them the candles did not tell of, so that the stop-loss
    /// counts as first (ENX-003).
    pub ambiguous: u64,
}

/// What is measured of the take-profits of one model as Strategist or as
/// Risk Reviewer (TPX-003 to TPX-009), or of one provider in the role
/// (TPX-010).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub role: Role,
    pub subject: Subject,
    /// The take-profits set: the positions that were opened.
    pub set: u64,
    /// The median distance of the first take-profit from the entry, in
    /// percent of the fill price.
    pub distance_percent: Option<Measure>,
    /// The same in R: the median planned reward-to-risk ratio.
    pub planned_r: Option<Measure>,
    /// The positions that their take-profit closed, of the rated closes.
    pub taken: Rate,
    /// What the rated closes came to on average in R, and the planned
    /// reward-to-risk ratio of the same positions on average.
    pub result_r: Option<Measure>,
    pub planned_of_closed_r: Option<Measure>,
    /// The positions whose take-profit was moved.
    pub moved: u64,
    pub after_take: AfterTake,
    /// The positions of which the price nearly reached the take-profit and
    /// which then closed further from it, of those that did not reach it
    /// and are judged: the take-profit was too far (TPX-005).
    pub too_far: Rate,
    /// The median result of the positions that ended in profit, as a share
    /// of their favorable excursion: 0.5 is half of the best move
    /// (TPX-006).
    pub kept: Option<Measure>,
    /// Of the positions whose take-profit was moved: what they came to on
    /// average in R, and what their first levels would have come to
    /// (TPX-007). Both are of the same positions. The second is
    /// hypothetical.
    pub moved_actual_r: Option<Measure>,
    pub moved_unmoved_r: Option<Measure>,
    pub early: Early,
    pub unrated: Unrated,
}

/// A position that a proposal opened, with what is measured of it.
#[derive(Debug, Clone, FromQueryResult)]
struct Row {
    strategist_model_id: i64,
    risk_reviewer_model_id: i64,
    direction: Direction,
    /// The levels that the position was opened with.
    placed_stop_loss: Option<Decimal>,
    placed_take_profit: Option<Decimal>,
    fill_price: Option<Decimal>,
    // Of the position.
    trade_id: i64,
    quantity: Decimal,
    result: Option<Decimal>,
    fees: Decimal,
    funding: Decimal,
    exit_reason: Option<ExitReason>,
    exit_price: Option<Decimal>,
    /// The take-profit in force: of a closed position, when it closed.
    take_profit: Option<Decimal>,
    // Of its measurement.
    favorable_excursion: Option<Decimal>,
    favorable_since_move: Option<Decimal>,
    follow_up_low: Option<Decimal>,
    follow_up_high: Option<Decimal>,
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

    /// How far from `fill` the take-profit `take_profit` stands in favor of
    /// the position. None where there is none, or where it is not on the
    /// winning side of the entry.
    fn distance(&self, fill: Decimal, take_profit: Option<Decimal>) -> Option<Decimal> {
        take_profit
            .map(|take_profit| measuring::in_favor(self.direction, fill, take_profit))
            .filter(|distance| *distance > Decimal::ZERO)
    }

    /// How far beyond the take-profit that closed the position the price
    /// went in its follow-up window: 0 where it never did. None where no
    /// candle of the window is held.
    fn further(&self) -> Option<Decimal> {
        let best = match self.direction {
            Direction::Long => self.follow_up_high,
            Direction::Short => self.follow_up_low,
        };
        let beyond = measuring::in_favor(self.direction, self.take_profit?, best?);
        Some(beyond.max(Decimal::ZERO))
    }

    /// The model of the proposal in `role`.
    fn model(&self, role: Role) -> i64 {
        match role {
            Role::RiskReviewer => self.risk_reviewer_model_id,
            _ => self.strategist_model_id,
        }
    }
}

/// The take-profits of one model in one role, as they are counted.
#[derive(Default)]
struct Counted {
    set: u64,
    moved: u64,
    distance_percent: Vec<Decimal>,
    planned_r: Vec<Decimal>,
    rated: u64,
    taken: u64,
    result_r: Vec<Decimal>,
    planned_of_closed_r: Vec<Decimal>,
    further_r: Vec<Decimal>,
    too_near: u64,
    /// The closes without the take-profit that are judged (TPX-005).
    missed: u64,
    too_far: u64,
    kept: Vec<Decimal>,
    moved_actual_r: Vec<Decimal>,
    moved_unmoved_r: Vec<Decimal>,
    early: u64,
    early_r: Vec<Decimal>,
    early_take_profit: u64,
    early_stop_loss: u64,
    early_neither: u64,
    early_ambiguous: u64,
    unrated: Unrated,
}

impl Counted {
    /// Counts the position of `row`, which was opened at the price `fill`.
    /// `moved` says whether its take-profit was moved, and `near_miss` is
    /// the part of the distance to a take-profit that makes a near miss, in
    /// percent.
    fn position(&mut self, row: &Row, fill: Decimal, moved: bool, near_miss: Decimal) {
        self.set += 1;
        self.moved += u64::from(moved);
        let risk = row.risk(fill);
        // TPX-001: the distance of the take-profit that it was opened with.
        let planned = row.distance(fill, row.placed_take_profit);
        let planned_r = planned.zip(risk).map(|(planned, risk)| planned / risk);
        self.distance_percent
            .extend(planned.and_then(|planned| percent(planned, fill)));
        self.planned_r.extend(planned_r);

        let (Some(reason), Some(result)) = (row.exit_reason, row.result) else {
            // Still open.
            return;
        };
        // TPX-009: counted, and left out of every rate.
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

        let net = trading::net(result, row.fees, row.funding);
        let risked = row
            .placed_stop_loss
            .and_then(|stop_loss| trading::risked(row.direction, row.quantity, fill, stop_loss));
        let result_r = risked.map(|risked| net / risked);

        self.rated += 1;
        // TPX-003: beside what the same positions planned.
        if let Some((came_to, planned)) = result_r.zip(planned_r) {
            self.result_r.push(came_to);
            self.planned_of_closed_r.push(planned);
        }

        if reason == ExitReason::TakeProfit {
            self.taken += 1;
            // TPX-004: how far the price went on beyond the take-profit.
            if let Some((further, risk)) = row.further().zip(risk) {
                self.further_r.push(further / risk);
                self.too_near += u64::from(further >= risk);
            }
        } else {
            // TPX-005: whether the price nearly reached the take-profit
            // that was in force, while that one stood.
            let distance = row.distance(fill, row.take_profit);
            let reached = match moved {
                true => row.favorable_since_move,
                false => row.favorable_excursion,
            };
            let exit = row
                .exit_price
                .map(|exit| measuring::in_favor(row.direction, fill, exit));
            if let (Some(distance), Some(reached), Some(exit)) = (distance, reached, exit) {
                self.missed += 1;
                let near = reached * Decimal::ONE_HUNDRED >= near_miss * distance;
                self.too_far += u64::from(near && exit < reached);
            }
        }

        // TPX-006: how much of the best move a position that ended in
        // profit kept.
        if net > Decimal::ZERO {
            let best = row.favorable_excursion.filter(|best| *best > Decimal::ZERO);
            let a_unit = (row.quantity > Decimal::ZERO).then(|| net / row.quantity);
            self.kept
                .extend(a_unit.zip(best).map(|(a_unit, best)| a_unit / best));
        }

        // TPX-008: closed in profit before the take-profit was reached.
        if reason == ExitReason::Decision && net > Decimal::ZERO {
            self.early += 1;
            self.early_r.extend(result_r);
            let judged = match row.after_exit {
                Some(AfterExit::TakeProfit) => Some(&mut self.early_take_profit),
                Some(AfterExit::StopLoss) => Some(&mut self.early_stop_loss),
                Some(AfterExit::Neither) => Some(&mut self.early_neither),
                Some(AfterExit::FurtherRisk) | None => None,
            };
            if let Some(judged) = judged {
                *judged += 1;
                self.early_ambiguous += u64::from(row.after_exit_ambiguous == Some(true));
            }
        }

        // TPX-007: beside what its first levels would have come to.
        if let (true, Some(actual), Some(unmoved), Some(risk)) =
            (moved, result_r, row.unmoved_result, risk)
        {
            self.moved_actual_r.push(actual);
            self.moved_unmoved_r.push(unmoved / risk);
        }
    }

    fn line(self, role: Role, subject: Subject) -> Line {
        let after_take = self.further_r.len() as u64;
        let after_early = self.early_take_profit + self.early_stop_loss + self.early_neither;
        Line {
            role,
            subject,
            set: self.set,
            distance_percent: median(self.distance_percent),
            planned_r: median(self.planned_r),
            taken: rate(self.taken, self.rated),
            result_r: average(&self.result_r),
            planned_of_closed_r: average(&self.planned_of_closed_r),
            moved: self.moved,
            after_take: AfterTake {
                further_r: median(self.further_r),
                too_near: rate(self.too_near, after_take),
            },
            too_far: rate(self.too_far, self.missed),
            kept: median(self.kept),
            moved_actual_r: average(&self.moved_actual_r),
            moved_unmoved_r: average(&self.moved_unmoved_r),
            early: Early {
                closes: self.early,
                result_r: average(&self.early_r),
                take_profit_first: rate(self.early_take_profit, after_early),
                stop_loss_first: rate(self.early_stop_loss, after_early),
                neither_first: rate(self.early_neither, after_early),
                ambiguous: self.early_ambiguous,
            },
            unrated: self.unrated,
        }
    }
}

/// What is measured of the take-profits that the models of the user
/// `user_id` set and approved, as `filter` counts them: in the order of the
/// roles and then of the providers. A model has a line once a take-profit of
/// its own was set. `settings` says what makes a near miss.
pub async fn report(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    by: By,
    settings: &ExperienceSettings,
) -> Result<Vec<Line>, DbErr> {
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
        .join(JoinType::InnerJoin, entry_proposal::Relation::Trade.def())
        .join(JoinType::LeftJoin, measured_by)
        .select_only()
        .column(Proposal::StrategistModelId)
        .column(Proposal::RiskReviewerModelId)
        .column(Proposal::Direction)
        .column(Proposal::PlacedStopLoss)
        .column(Proposal::PlacedTakeProfit)
        .column(Proposal::FillPrice)
        .column_as(of_trade(Trade::Id), "trade_id")
        .column_as(of_trade(Trade::Quantity), "quantity")
        .column_as(of_trade(Trade::Result), "result")
        .column_as(of_trade(Trade::Fees), "fees")
        .column_as(of_trade(Trade::Funding), "funding")
        .column_as(of_trade(Trade::ExitReason), "exit_reason")
        .column_as(of_trade(Trade::ExitPrice), "exit_price")
        .column_as(of_trade(Trade::TakeProfit), "take_profit")
        .column_as(
            of_measurement(Measurement::FavorableExcursion),
            "favorable_excursion",
        )
        .column_as(
            of_measurement(Measurement::FavorableSinceMove),
            "favorable_since_move",
        )
        .column_as(of_measurement(Measurement::FollowUpLow), "follow_up_low")
        .column_as(of_measurement(Measurement::FollowUpHigh), "follow_up_high")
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
    // TPX-002: the models of the cycle that moved a take-profit last.
    let last_moves = last_moves(db, user_id, filter, Level::TakeProfit).await?;

    let asked = |role: &Role| filter.role.is_none_or(|asked| asked == *role);
    let near_miss = settings.near_miss_percent;
    let mut tally: Tally<Counted> = Tally::new(db, by).await?;
    for row in &rows {
        // A proposal names its position with the price that it was filled
        // at.
        let Some(fill) = row.fill_price else {
            continue;
        };
        let last_move = last_moves.get(&row.trade_id);
        for role in ROLES.into_iter().filter(asked) {
            // Of the model that moved it last, where one did.
            let its = last_move.and_then(|moved| moved.model(role));
            if let Some(of_its) = tally.of(role, its.unwrap_or(row.model(role))) {
                of_its.position(row, fill, last_move.is_some(), near_miss);
            }
        }
    }

    let counted: Vec<(Key, Counted)> = tally.counted().collect();
    let keys = counted.iter().map(|(key, _)| *key);
    let mut subjects = report::subjects(db, by, keys).await?;
    let mut lines: Vec<Line> = counted
        .into_iter()
        .filter_map(|(key, counted)| Some(counted.line(key.0, subjects.remove(&key)?)))
        .collect();
    lines.sort_by_key(|line| report::place(line.role, &line.subject));
    Ok(lines)
}

/// What is measured of the take-profits of the model `model_id` in the role
/// that `filter` names, for the user `user_id`. None where it has none
/// there, and where the filter names no role.
pub async fn of_model(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    model_id: i64,
    settings: &ExperienceSettings,
) -> Result<Option<Line>, DbErr> {
    let Some(role) = filter.role else {
        return Ok(None);
    };
    let lines = report(db, user_id, filter, By::Model, settings).await?;
    let its_own = |line: &Line| {
        line.role == role
            && line
                .subject
                .model()
                .is_some_and(|model| model.id == model_id)
    };
    Ok(lines.into_iter().find(its_own))
}

#[cfg(test)]
pub mod tests {
    use sea_orm::{
        ActiveModelTrait, ColumnTrait, DatabaseConnection, QueryFilter, Set, sea_query::Expr,
    };

    use super::*;
    use crate::{
        db::{
            entity::{agent::Mode, decision, provider_model},
            testing,
        },
        experience::{
            report::tests::Seeded, stop_losses::report::tests::seeded_stop_losses,
            trading::tests::cycle,
        },
        provider::ProviderId,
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

    /// A long position of 5 that was opened at 100, with its stop-loss at 98
    /// and its take-profit at 104: R is 2, it stood to lose 10, and it
    /// planned 2R. It is still open.
    fn open() -> Row {
        Row {
            strategist_model_id: 3,
            risk_reviewer_model_id: 4,
            direction: Direction::Long,
            placed_stop_loss: Some(decimal("98")),
            placed_take_profit: Some(decimal("104")),
            fill_price: Some(decimal("100")),
            trade_id: 1,
            quantity: decimal("5"),
            result: None,
            fees: decimal("1"),
            funding: decimal("0.5"),
            exit_reason: None,
            exit_price: None,
            take_profit: Some(decimal("104")),
            favorable_excursion: None,
            favorable_since_move: None,
            follow_up_low: None,
            follow_up_high: None,
            after_exit: None,
            after_exit_ambiguous: None,
            unmoved_result: None,
        }
    }

    /// The same, closed by `reason` at the price `exit` with the net result
    /// `net`: its result was 1.5 higher, before fees of 1 and funding of
    /// 0.5. The furthest that the price went in its favor was `best`.
    fn closed(reason: ExitReason, net: &str, exit: &str, best: &str) -> Row {
        Row {
            result: Some(decimal(net) + decimal("1.5")),
            exit_reason: Some(reason),
            exit_price: Some(decimal(exit)),
            favorable_excursion: Some(decimal(best)),
            ..open()
        }
    }

    /// Closed by its take-profit at 104 at 2R, after which the price went
    /// as high as `high`.
    fn taken(high: Option<&str>) -> Row {
        Row {
            follow_up_low: high.map(|_| decimal("101")),
            follow_up_high: high.map(decimal),
            ..closed(ExitReason::TakeProfit, "20", "104", "4")
        }
    }

    /// Closed by its stop-loss at 98 at -1.05R, after the price had gone
    /// `best` in its favor.
    fn stopped(best: &str) -> Row {
        closed(ExitReason::StopLoss, "-10.5", "98", best)
    }

    fn line_of(counted: Counted) -> Line {
        counted.line(Role::Strategist, Subject::Provider(ProviderId::Gpt))
    }

    /// The positions `rows`, counted with a near miss at 80% of the way:
    /// each with whether its take-profit was moved.
    fn positions(rows: &[(Row, bool)]) -> Line {
        let mut counted = Counted::default();
        for (row, moved) in rows {
            counted.position(row, row.fill_price.unwrap(), *moved, decimal("80"));
        }
        line_of(counted)
    }

    /// TPX-001, TPX-003: the take-profits set, how far from the entry they
    /// stood in percent and in R, how many were moved, how many closed their
    /// position, and what the closed positions came to beside what they
    /// planned.
    #[test]
    fn a_take_profit_counts_by_its_distance_and_by_whether_it_closed_its_position() {
        use ExitReason::{Decision, StopLoss, TakeProfit};

        // A nearer one: 3 away from an entry at 100, of an R of 2.
        let near = Row {
            placed_take_profit: Some(decimal("103")),
            ..closed(TakeProfit, "14", "103", "3")
        };
        // One without an R, and one whose take-profit was on the wrong
        // side of where it was filled.
        let without = Row {
            placed_stop_loss: Some(decimal("100")),
            ..closed(StopLoss, "-1.5", "100", "1")
        };
        let wrong = Row {
            placed_take_profit: Some(decimal("99.5")),
            ..closed(Decision, "4", "101", "1.5")
        };
        let line = positions(&[
            (open(), false),
            (taken(None), false),
            (near, false),
            (stopped("1"), false),
            (closed(Decision, "5", "101.3", "2"), true),
            (without, false),
            (wrong, false),
            (open(), true),
        ]);
        assert_eq!(line.set, 8);
        assert_eq!(line.moved, 2);
        // 4% of 100 for six of them and 3% for one: the one on the wrong
        // side has no distance.
        assert_eq!(line.distance_percent, measure("4", 7));
        // 2R for five of them and 1.5R for one: one more has no R.
        assert_eq!(line.planned_r, measure("2", 6));
        // Of the six rated closes, their take-profit closed two.
        assert_eq!(line.taken, rated(2, 6));
        // 2R, 1.4R, -1.05R and 0.5R, of which 2R, 1.5R, 2R and 2R were
        // planned: the two without an R or without a distance have neither.
        assert_eq!(line.result_r, measure("0.7125", 4));
        assert_eq!(line.planned_of_closed_r, measure("1.875", 4));
        assert_eq!(line.unrated, Unrated::default());
        assert_eq!(line.early.closes, 2);

        // Nothing yet.
        let nothing = line_of(Counted::default());
        assert_eq!(nothing.set, 0);
        assert_eq!(nothing.distance_percent, None);
        assert_eq!(nothing.planned_r, None);
        assert_eq!(nothing.taken, rated(0, 0));
        assert_eq!(nothing.after_take, AfterTake::default());
        assert_eq!(nothing.early, Early::default());
    }

    /// TPX-004: after a take-profit closed a position, how far beyond it
    /// the price went in the follow-up window, and whether that was 1R or
    /// more. A short position looks at the low of the window.
    #[test]
    fn a_take_profit_that_closed_its_position_counts_by_how_far_the_price_went_on() {
        // Its take-profit at 96 closed it, of an R of 2.
        let short = |low: &str| Row {
            direction: Direction::Short,
            placed_stop_loss: Some(decimal("102")),
            placed_take_profit: Some(decimal("96")),
            take_profit: Some(decimal("96")),
            follow_up_low: Some(decimal(low)),
            follow_up_high: Some(decimal("99")),
            ..closed(ExitReason::TakeProfit, "20", "96", "4")
        };
        // Its take-profit was moved up to 105 before it closed the
        // position: the price is measured from there.
        let moved = Row {
            take_profit: Some(decimal("105")),
            ..taken(Some("106"))
        };
        // No R, and what follows another close is not looked at.
        let without = Row {
            placed_stop_loss: None,
            ..taken(Some("110"))
        };
        let stopped = Row {
            follow_up_high: Some(decimal("110")),
            ..stopped("1")
        };
        let line = positions(&[
            // 0.5 beyond, and exactly 1R beyond.
            (taken(Some("104.5")), false),
            (taken(Some("106")), false),
            // The price never came back to it.
            (taken(Some("103")), false),
            (short("93.5"), false),
            (moved, true),
            // Not measured yet, or by no candle of the window.
            (taken(None), false),
            (without, false),
            (stopped, false),
        ]);
        // 0.25R, 1R, 0R, 1.25R and 0.5R.
        assert_eq!(
            line.after_take,
            AfterTake {
                further_r: measure("0.5", 5),
                too_near: rated(2, 5),
            }
        );
        assert_eq!(line.taken, rated(7, 8));
    }

    /// TPX-005: a position that closed without reaching its take-profit
    /// counts as a near miss where the price covered the configured part of
    /// the way to it and the position then closed further from it.
    #[test]
    fn a_take_profit_that_was_nearly_reached_counts_as_too_far() {
        use ExitReason::{Decision, StopLoss};

        // The take-profit stands 4 from the entry: 80% of the way is 3.2.
        let at_its_best = closed(Decision, "15", "103.5", "3.5");
        let gave_back = closed(Decision, "10", "102.4", "3.5");
        // No take-profit was in force, and one on the wrong side.
        let without = Row {
            take_profit: None,
            ..stopped("3.5")
        };
        let wrong = Row {
            take_profit: Some(decimal("100")),
            ..stopped("3.5")
        };
        let unmeasured = Row {
            favorable_excursion: None,
            ..stopped("3.5")
        };
        let line = positions(&[
            (stopped("3.2"), false),
            (stopped("3.19"), false),
            (stopped("0"), false),
            // A decision closed it at the furthest that the price went:
            // it did not close further from its take-profit.
            (at_its_best, false),
            (gave_back, false),
            (without, false),
            (wrong, false),
            (unmeasured, false),
            // Its take-profit closed it.
            (taken(Some("110")), false),
        ]);
        assert_eq!(line.too_far, rated(2, 5));

        // With another part of the way, the same positions count otherwise.
        let mut counted = Counted::default();
        for best in ["3.2", "3.19", "2", "1.99"] {
            counted.position(&stopped(best), decimal("100"), false, decimal("50"));
        }
        assert_eq!(line_of(counted).too_far, rated(3, 4));
        let mut counted = Counted::default();
        for best in ["4", "3.99"] {
            counted.position(&stopped(best), decimal("100"), false, decimal("100"));
        }
        assert_eq!(line_of(counted).too_far, rated(1, 2));

        // A take-profit that was moved is judged by the take-profit that
        // was in force at the close, and by how far the price went since it
        // stood there.
        let moved = |since: Option<&str>| Row {
            // Moved out to 110: 80% of the way is 8.
            take_profit: Some(decimal("110")),
            favorable_since_move: since.map(decimal),
            ..closed(StopLoss, "-10.5", "98", "9")
        };
        let line = positions(&[
            (moved(Some("8.5")), true),
            // The 9 that it had gone were from before the move.
            (moved(Some("2")), true),
            // Measured before the service measured that: not judged.
            (moved(None), true),
        ]);
        assert_eq!(line.too_far, rated(1, 2));
        // Unmoved, the favorable excursion says the same.
        let unmoved = Row {
            favorable_since_move: None,
            ..moved(None)
        };
        assert_eq!(positions(&[(unmoved, false)]).too_far, rated(1, 1));

        // A short position is measured the other way.
        let short = |exit: &str, best: &str| Row {
            direction: Direction::Short,
            placed_stop_loss: Some(decimal("102")),
            placed_take_profit: Some(decimal("96")),
            take_profit: Some(decimal("96")),
            ..closed(StopLoss, "-10.5", exit, best)
        };
        let line = positions(&[(short("102", "3.6"), false), (short("102", "3"), false)]);
        assert_eq!(line.too_far, rated(1, 2));
    }

    /// TPX-006: of a position that ended in profit, the result for each
    /// unit as a share of the furthest that the price went in its favor.
    #[test]
    fn a_position_in_profit_counts_by_how_much_of_the_best_move_it_kept() {
        use ExitReason::{Decision, StopLoss, TakeProfit};

        let unmeasured = Row {
            favorable_excursion: None,
            ..closed(TakeProfit, "20", "104", "4")
        };
        let line = positions(&[
            // 20 for 5 units is 4 a unit, of a move of 4, and of 5.
            (closed(TakeProfit, "20", "104", "4"), false),
            (closed(TakeProfit, "20", "104", "5"), false),
            // 5 is 1 a unit, of 4: a stop-loss that was moved into profit.
            (closed(StopLoss, "5", "101.3", "4"), false),
            (closed(Decision, "10", "102.4", "2.5"), true),
            // At a loss, at nothing, and never in favor.
            (stopped("3"), false),
            (closed(Decision, "0", "100.3", "2"), false),
            (closed(Decision, "2", "100.7", "0"), false),
            (unmeasured, false),
        ]);
        // 1, 0.8, 0.25 and 0.8: the lower of the two in the middle.
        assert_eq!(line.kept, measure("0.8", 4));
    }

    /// TPX-007: of a position whose take-profit was moved, the result
    /// beside what its first levels would have come to. One whose
    /// take-profit was not moved, or that is not judged, is in neither.
    #[test]
    fn a_moved_take_profit_is_set_beside_its_first_levels() {
        let judged = |reason, net: &str, unmoved: Option<&str>| Row {
            unmoved_result: unmoved.map(decimal),
            ..closed(reason, net, "101", "4")
        };
        let line = positions(&[
            // -1.05R, where its first levels would have made 3.9 a unit.
            (judged(ExitReason::StopLoss, "-10.5", Some("3.9")), true),
            // 3R, where they would have made 3.8 a unit.
            (judged(ExitReason::TakeProfit, "30", Some("3.8")), true),
            (judged(ExitReason::Decision, "7", None), true),
            // Its stop-loss was moved, and its take-profit was not.
            (judged(ExitReason::TakeProfit, "20", Some("1")), false),
        ]);
        assert_eq!(line.moved, 3);
        assert_eq!(line.moved_actual_r, measure("0.975", 2));
        assert_eq!(line.moved_unmoved_r, measure("1.925", 2));
    }

    /// TPX-008: a position that a decision closed in profit counts, with
    /// what the price reached first afterwards. One that a decision closed
    /// at a loss is a rated close and no more.
    #[test]
    fn a_position_closed_early_in_profit_counts_with_what_followed() {
        let early = |net: &str, after: Option<AfterExit>, ambiguous: bool| Row {
            after_exit: after,
            after_exit_ambiguous: after.map(|_| ambiguous),
            ..closed(ExitReason::Decision, net, "101", "1")
        };
        let line = positions(&[
            (early("4", Some(AfterExit::TakeProfit), false), false),
            (early("6", Some(AfterExit::StopLoss), true), false),
            (early("2", Some(AfterExit::Neither), false), true),
            (early("8", None, false), false),
            // At a loss, and at nothing: not closed in profit.
            (early("-3", Some(AfterExit::TakeProfit), false), false),
            (early("0", Some(AfterExit::TakeProfit), false), false),
        ]);
        assert_eq!(
            line.early,
            Early {
                closes: 4,
                // 0.4R, 0.6R, 0.2R and 0.8R.
                result_r: measure("0.5", 4),
                take_profit_first: rated(1, 3),
                stop_loss_first: rated(1, 3),
                neither_first: rated(1, 3),
                ambiguous: 1,
            }
        );
        // They are rated closes that no take-profit closed.
        assert_eq!(line.taken, rated(0, 6));
    }

    /// TPX-009: a position that its user closed, that was closed outside
    /// the service or for lack of a stop-loss is counted, and is in no
    /// rate, no average and no median.
    #[test]
    fn a_close_that_tells_nothing_of_the_take_profit_is_counted_and_not_rated() {
        let left_out = |reason| Row {
            after_exit: Some(AfterExit::Neither),
            unmoved_result: Some(decimal("1")),
            follow_up_high: Some(decimal("110")),
            follow_up_low: Some(decimal("90")),
            ..closed(reason, "12", "102.7", "3.9")
        };
        let line = positions(&[
            (left_out(ExitReason::User), false),
            (left_out(ExitReason::User), true),
            (left_out(ExitReason::External), true),
            (left_out(ExitReason::Safeguard), false),
            (taken(None), false),
        ]);
        assert_eq!(
            line.unrated,
            Unrated {
                by_user: 2,
                external: 1,
                safeguard: 1,
            }
        );
        // They are take-profits that were set, and two were moved.
        assert_eq!((line.set, line.moved), (5, 2));
        assert_eq!(line.distance_percent, measure("4", 5));
        assert_eq!(line.planned_r, measure("2", 5));
        // No rate, no average and no median knows them.
        assert_eq!(line.taken, rated(1, 1));
        assert_eq!(line.result_r, measure("2", 1));
        assert_eq!(line.planned_of_closed_r, measure("2", 1));
        assert_eq!(line.after_take, AfterTake::default());
        assert_eq!(line.too_far, rated(0, 0));
        assert_eq!(line.kept, measure("1", 1));
        assert_eq!(line.early, Early::default());
        assert_eq!(line.moved_actual_r, None);
        assert_eq!(line.moved_unmoved_r, None);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// Records what take-profit experience counts beside what `seeded`
    /// holds of its entries and its stop-losses, for the two positions of
    /// Ada's first agent on paper.
    ///
    /// | Position | Recorded here |
    /// |---|---|
    /// | long of hour 0, filled at 100 with its stop-loss at 98, closed by its take-profit at 28.5 net, of a quantity of 10 | its take-profit at 104, which closed it there. The price had gone 4 in its favor, and went as high as 106.5 afterwards |
    /// | short of hour 4, filled at 99.5 with its stop-loss at 102, closed by its stop-loss at -11 net, of a quantity of 4 | its take-profit at 96, which a cycle of Grok and Claude moved to 95. It was closed at 102.2. Since that move the price had gone 3.8 in its favor, and 4.2 before. Its first levels would have come to 3.25 a unit |
    pub async fn seed_take_profits(seeded: &Seeded) {
        use entry_proposal::Column as Proposal;

        let db = &seeded.state.db;
        let opened_by = async |cycle: &decision::Model| {
            trade::Entity::find()
                .filter(trade::Column::EntryDecisionId.eq(cycle.id))
                .one(db)
                .await
                .unwrap()
                .expect("the cycle opened a trade")
        };
        let placed = async |cycle: &decision::Model, take_profit: &str| {
            entry_proposal::Entity::update_many()
                .col_expr(
                    Proposal::PlacedTakeProfit,
                    Expr::value(Some(decimal(take_profit))),
                )
                .filter(Proposal::DecisionId.eq(cycle.id))
                .exec(db)
                .await
                .unwrap();
        };
        let closed_at = async |position: trade::Model, (in_force, exit): (&str, &str)| {
            let mut row: trade::ActiveModel = position.into();
            row.take_profit = Set(Some(decimal(in_force)));
            row.exit_price = Set(Some(decimal(exit)));
            row.update(db).await.unwrap()
        };
        let measured = async |position: &trade::Model| {
            let measurement = trade_measurement::Entity::find()
                .filter(trade_measurement::Column::TradeId.eq(position.id))
                .one(db)
                .await
                .unwrap()
                .expect("the position is measured");
            trade_measurement::ActiveModel::from(measurement)
        };
        let paper = Mode::Paper;

        let first = cycle(db, &seeded.agent, paper, 0).await;
        placed(&first, "104").await;
        let long = closed_at(opened_by(&first).await, ("104", "104")).await;
        let mut measurement = measured(&long).await;
        measurement.favorable_excursion = Set(decimal("4"));
        measurement.follow_up_high = Set(Some(decimal("106.5")));
        measurement.update(db).await.unwrap();

        let fifth = cycle(db, &seeded.agent, paper, 4).await;
        placed(&fifth, "96").await;
        let short = closed_at(opened_by(&fifth).await, ("95", "102.2")).await;
        let mut measurement = measured(&short).await;
        measurement.favorable_excursion = Set(decimal("4.2"));
        measurement.favorable_since_move = Set(Some(decimal("3.8")));
        measurement.unmoved_first = Set(Some(entry_proposal::Reached::TakeProfit));
        measurement.unmoved_ambiguous = Set(Some(false));
        measurement.unmoved_result = Set(Some(decimal("3.25")));
        measurement.update(db).await.unwrap();
    }

    /// The experience of [`seeded_stop_losses`], with what
    /// [`seed_take_profits`] records.
    pub async fn seeded_take_profits() -> Seeded {
        let seeded = seeded_stop_losses().await;
        seed_take_profits(&seeded).await;
        seeded
    }

    async fn told(seeded: &Seeded, user: i64, filter: &Filter, by: By) -> Vec<Line> {
        let settings = &seeded.state.settings.experience;
        report(&seeded.state.db, user, filter, by, settings)
            .await
            .unwrap()
    }

    async fn of_model_line(
        seeded: &Seeded,
        user: i64,
        filter: &Filter,
        model: i64,
    ) -> Option<Line> {
        let db: &DatabaseConnection = &seeded.state.db;
        let settings = &seeded.state.settings.experience;
        of_model(db, user, filter, model, settings).await.unwrap()
    }

    /// TPX-002 to TPX-010: a take-profit counts for the Strategist that
    /// proposed it or moved it last, and for the Risk Reviewer that approved
    /// that proposal. Paper and Live stay apart (DXP-008), another user's
    /// take-profits are not counted (ACC-004), and a report is narrowed by
    /// direction and not by entry type.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_measures_the_take_profits_of_each_model_in_each_role() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_take_profits().await;
        let [_, grok, gpt, claude] = &seeded.team;
        let of_model = |model: &provider_model::Model| Subject::Model(Box::new(model.clone()));
        let ada = seeded.ada.id;

        let paper = Filter::of(Mode::Paper);
        let lines = told(&seeded, ada, &paper, By::Model).await;
        let [of_gpt, of_grok, of_claude] = lines.as_slice() else {
            panic!("three lines: {lines:?}");
        };
        // The Strategist that proposed both positions has the one whose
        // take-profit nobody moved: the long of hour 0, whose stop-loss
        // was moved by another model.
        let long = Line {
            role: Role::Strategist,
            subject: of_model(gpt),
            set: 1,
            // 4 of 100, of an R of 2.
            distance_percent: measure("4", 1),
            planned_r: measure("2", 1),
            taken: rated(1, 1),
            // 28.5 of the 20 that it stood to lose.
            result_r: measure("1.425", 1),
            planned_of_closed_r: measure("2", 1),
            moved: 0,
            // TPX-004: 2.5 beyond its take-profit, of an R of 2.
            after_take: AfterTake {
                further_r: measure("1.25", 1),
                too_near: rated(1, 1),
            },
            too_far: rated(0, 0),
            // TPX-006: 2.85 a unit, of a move of 4.
            kept: measure("0.7125", 1),
            moved_actual_r: None,
            moved_unmoved_r: None,
            early: Early::default(),
            unrated: Unrated::default(),
        };
        assert_eq!(*of_gpt, long);
        // The Strategist that moved the take-profit of the short has all
        // of that position, and proposed nothing.
        let short_percent = decimal("350") / decimal("99.5");
        let short = Line {
            role: Role::Strategist,
            subject: of_model(grok),
            set: 1,
            // 3.5 of 99.5, of an R of 2.5: where it stood first.
            distance_percent: Some(Measure {
                value: short_percent,
                of: 1,
            }),
            planned_r: measure("1.4", 1),
            taken: rated(0, 1),
            // -11 of the 10 that it stood to lose.
            result_r: measure("-1.1", 1),
            planned_of_closed_r: measure("1.4", 1),
            moved: 1,
            after_take: AfterTake::default(),
            // TPX-005: 3.8 of the 4.5 to the take-profit at 95, and closed
            // 2.7 against its entry.
            too_far: rated(1, 1),
            kept: None,
            // TPX-007: 3.25 a unit, of an R of 2.5.
            moved_actual_r: measure("-1.1", 1),
            moved_unmoved_r: measure("1.3", 1),
            early: Early::default(),
            unrated: Unrated::default(),
        };
        assert_eq!(*of_grok, short);
        // The Risk Reviewer approved both.
        assert_eq!(
            *of_claude,
            Line {
                role: Role::RiskReviewer,
                subject: of_model(claude),
                set: 2,
                // The lower of the two.
                distance_percent: Some(Measure {
                    value: short_percent,
                    of: 2,
                }),
                planned_r: measure("1.4", 2),
                taken: rated(1, 2),
                result_r: measure("0.1625", 2),
                planned_of_closed_r: measure("1.7", 2),
                moved: 1,
                after_take: long.after_take.clone(),
                too_far: rated(1, 1),
                kept: long.kept,
                ..short.clone()
            }
        );

        // TPX-010: by provider, and narrowed by role and by direction.
        let by_provider = told(&seeded, ada, &paper, By::Provider).await;
        let subjects: Vec<_> = by_provider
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
        let of_reviewer = told(&seeded, ada, &reviewed, By::Model).await;
        assert_eq!(of_reviewer, std::slice::from_ref(of_claude));
        let of_analyst = Filter {
            role: Some(Role::MarketAnalyst),
            ..paper.clone()
        };
        assert!(told(&seeded, ada, &of_analyst, By::Model).await.is_empty());
        let short_only = Filter {
            direction: Some(Direction::Short),
            ..paper.clone()
        };
        let shorts = told(&seeded, ada, &short_only, By::Model).await;
        let sets: Vec<_> = shorts
            .iter()
            .map(|line| (line.role, line.subject.provider(), line.set, line.too_far))
            .collect();
        assert_eq!(
            sets,
            [
                (Role::Strategist, ProviderId::Grok, 1, rated(1, 1)),
                (Role::RiskReviewer, ProviderId::Claude, 1, rated(1, 1)),
            ]
        );
        // The entry type narrows nothing here.
        let at_limit = Filter {
            entry: Some(entry_proposal::EntryType::Limit),
            ..paper.clone()
        };
        assert_eq!(told(&seeded, ada, &at_limit, By::Model).await, lines);
        // The second agent has a proposal that is not settled, and no
        // take-profit that was set.
        let of_second = Filter {
            agent: Some(seeded.second.id),
            ..paper.clone()
        };
        let none = told(&seeded, ada, &of_second, By::Model).await;
        assert!(none.is_empty(), "{none:?}");

        // DXP-008: the position that was opened with real funds, of which
        // nothing more is recorded.
        let live = told(&seeded, ada, &Filter::of(Mode::Live), By::Model).await;
        let sets: Vec<_> = live
            .iter()
            .map(|line| (line.subject.provider(), line.set, line.moved, line.taken))
            .collect();
        assert_eq!(
            sets,
            [
                (ProviderId::Gpt, 1, 0, rated(0, 0)),
                (ProviderId::Claude, 1, 0, rated(0, 0)),
            ]
        );
        // ACC-004: Grace has a proposal that opened no position, and
        // nothing of Ada's.
        let hers = told(&seeded, seeded.grace.id, &paper, By::Model).await;
        assert!(hers.is_empty(), "{hers:?}");

        // The line of one model in one role, as its prompt is told it.
        let as_strategist = Filter {
            role: Some(Role::Strategist),
            ..paper.clone()
        };
        let its_own = of_model_line(&seeded, ada, &as_strategist, grok.id).await;
        assert_eq!(its_own, Some(short));
        let none = of_model_line(&seeded, ada, &as_strategist, claude.id).await;
        assert_eq!(none, None);
        assert_eq!(of_model_line(&seeded, ada, &paper, grok.id).await, None);
    }
}
