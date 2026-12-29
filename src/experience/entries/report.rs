//! The reports of entry experience (ENX-007 to ENX-010, ENX-012).
//!
//! [`report`] counts the proposals to open a position of one user, in one
//! mode, for one agent or for all of them, and for the role, the market
//! type, the timeframe, the pair, the direction, the entry type and the
//! period that a [`Filter`] names (ENX-010). A proposal counts by the candle
//! close that its cycle decided at.
//!
//! A proposal is attributed as a trade is (ENX-006, TXP-001): the stances of
//! its cycle say which model held which role. So it counts for the
//! Strategist that proposed it, for the Risk Reviewer that was asked to
//! review it, and for the two analysts whose stances it was proposed on.
//! Asked [`By::Provider`], the report has one line for each provider in each
//! role instead (ENX-012).
//!
//! # The Strategist and the Risk Reviewer (ENX-007, ENX-008)
//!
//! | Reported | Is | Of |
//! |---|---|---|
//! | Proposals | The proposals to open a position | |
//! | Opened | Those that opened a position | those that are settled |
//! | By cause | Those that opened none, for each cause | those that are settled |
//! | Entry slippage | How much worse than the price at the decision the entry was filled, on average. Below 0 where it was filled at a better price | the entries |
//! | 1R in favor first, 1R against first, neither | What the price did first after the entry | the entries that are measured and have an R |
//! | Median adverse excursion | The furthest that the price went against the position while it was open, for half of the entries at most | the entries that are measured, and those of them that ended in profit |
//! | Stopped out early | The positions that their stop-loss closed within `experience.early_stop_candles` candles of the agent's timeframe after the entry | the entries whose position has closed |
//! | Take-profit first, stop-loss first, neither | What a proposal that opened no position would have reached first in its follow-up window | those that are judged |
//! | Hypothetical result | What such a proposal would have come to, on average | those that are judged |
//! | Move without it | How far the price went in the proposed direction from the proposed entry, for half of the proposals at most | those that are judged |
//!
//! What a proposal that opened no position would have come to did not
//! occur: it is hypothetical, and a page says so (ENX-004). For the
//! proposals that the Risk Reviewer rejected, the figures are those of
//! DXP-004, which [`super::super::report`] counts from the same
//! measurements.
//!
//! # The analysts (ENX-009)
//!
//! The figures of the entries that opened a position, apart by whether the
//! stance of the analyst at entry agreed with the direction of the entry,
//! opposed it or was neutral.
//!
//! # Percent and R
//!
//! A distance is told in percent of the price that it is measured from, and
//! in R: the distance from the entry to the stop-loss that the position was
//! opened with, or that the proposal named (ENX-002). An entry without a
//! stop-loss on the losing side of its entry has no R, and counts in no
//! figure in R.
//!
//! A position ended in profit where its result after its fees and its
//! funding is above 0, as in [`trading`](super::super::trading).
//!
//! Every rate is a [`Rate`] and every other figure a [`Measure`]: each comes
//! with the size of its sample (DXP-006). Paper and Live are never counted
//! together (DXP-008): a filter names one mode. What is counted is the
//! user's own (ACC-004).

use std::{collections::BTreeMap, num::NonZeroU32};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, FromQueryResult, JoinType, QueryFilter,
    QueryOrder, QuerySelect, RelationDef, RelationTrait, Select,
    prelude::{Decimal, Expr},
};

use super::{
    super::{
        report::{self, By, Filter, Key, Rate, Subject},
        trading,
    },
    measuring,
};
use crate::{
    config::ExperienceSettings,
    db::entity::{
        entry_proposal::{self, Cause, EntryType, Reached},
        experience_score::{self, Stance},
        trade::{self, Direction, ExitReason},
        trade_measurement::{self, FirstR},
    },
    provider::{ProviderId, Role},
    scheduler::Timeframe,
};

/// A figure of several entries that is no rate, with how many it is of
/// (DXP-006): an average or a median.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    pub value: Decimal,
    pub of: u64,
}

impl Measure {
    /// Whether the sample is large enough to go by.
    pub fn is_reliable(&self, min_sample: NonZeroU32) -> bool {
        self.of >= u64::from(min_sample.get())
    }
}

/// What is measured of the entries that opened a position (ENX-007).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entered {
    /// The entries: the proposals that opened a position.
    pub entries: u64,
    /// How much worse than the price at the decision an entry was filled on
    /// average, in percent of that price. Below 0 where it was better.
    pub slippage_percent: Option<Measure>,
    /// The same in R, over the entries that have one.
    pub slippage_r: Option<Measure>,
    /// The entries after which the price moved 1R in favor first, 1R
    /// against first, or neither in the follow-up window: of those that are
    /// measured and have an R.
    pub favor_first: Rate,
    pub against_first: Rate,
    pub neither_first: Rate,
    /// How many of them the candles did not tell of, so that the move
    /// against the position counts as first (ENX-003).
    pub ambiguous: u64,
    /// The median adverse excursion of the entries that are measured, in
    /// percent of the fill price and in R.
    pub adverse_percent: Option<Measure>,
    pub adverse_r: Option<Measure>,
    /// The same of those whose position ended in profit.
    pub adverse_of_won_percent: Option<Measure>,
    pub adverse_of_won_r: Option<Measure>,
    /// The positions that their stop-loss closed early, of those that have
    /// closed.
    pub stopped_early: Rate,
}

/// What is measured of the proposals that opened no position for one cause
/// (ENX-008). All of it but the share is hypothetical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unopened {
    pub cause: Cause,
    /// The proposals that opened none for this cause, of those that are
    /// settled.
    pub share: Rate,
    /// Those that would have reached their take-profit first, their
    /// stop-loss first, or neither in the follow-up window: of those that
    /// are judged.
    pub take_profit_first: Rate,
    pub stop_loss_first: Rate,
    pub neither_first: Rate,
    /// How many of them the candles did not tell of, so that the stop-loss
    /// counts as first (ENX-003).
    pub ambiguous: u64,
    /// What a proposal would have come to on average, in R.
    pub result_r: Option<Measure>,
    /// How far the price went in the proposed direction from the proposed
    /// entry, as a median: in percent of that entry and in R.
    pub moved_percent: Option<Measure>,
    pub moved_r: Option<Measure>,
}

/// What is measured of one model as Strategist or as Risk Reviewer
/// (ENX-007, ENX-008), or of one provider in the role (ENX-012).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub role: Role,
    pub subject: Subject,
    /// The proposals to open a position.
    pub proposals: u64,
    /// Those that opened one, of those that are settled.
    pub opened: Rate,
    pub entered: Entered,
    /// Those that opened none, for each cause that there is one of: in the
    /// order of [`Cause::ALL`].
    pub unopened: Vec<Unopened>,
}

impl Line {
    /// What is measured of the proposals that opened no position for
    /// `cause`. None where there is none.
    pub fn unopened_for(&self, cause: Cause) -> Option<&Unopened> {
        self.unopened
            .iter()
            .find(|unopened| unopened.cause == cause)
    }
}

/// How the stance of an analyst at entry stood to the direction of the
/// entry (ENX-009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Agreement {
    /// Bullish and a long position, or bearish and a short one.
    Agreed,
    /// Bullish and a short position, or bearish and a long one.
    Opposed,
    Neutral,
}

impl Agreement {
    pub const ALL: [Self; 3] = [Self::Agreed, Self::Opposed, Self::Neutral];

    /// How `stance` stands to an entry in `direction`.
    pub fn of(stance: Stance, direction: Direction) -> Self {
        match (stance, direction) {
            (Stance::Neutral, _) => Self::Neutral,
            (Stance::Bullish, Direction::Long) | (Stance::Bearish, Direction::Short) => {
                Self::Agreed
            }
            (Stance::Bullish, Direction::Short) | (Stance::Bearish, Direction::Long) => {
                Self::Opposed
            }
        }
    }

    /// As a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Agreed => "Agreed",
            Self::Opposed => "Opposed",
            Self::Neutral => "Neutral",
        }
    }
}

/// What is measured of one model as an analyst (ENX-009), or of one
/// provider in the role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalystLine {
    pub role: Role,
    pub subject: Subject,
    /// The entries that opened a position, by how the stance of the analyst
    /// stood to them: in the order of [`Agreement::ALL`].
    pub by_stance: [(Agreement, Entered); 3],
}

/// The entry experience of a user, as a filter counts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The Strategist and the Risk Reviewer: in the order of the roles and
    /// then of the providers.
    pub lines: Vec<Line>,
    /// The two analysts, in the same order.
    pub analysts: Vec<AnalystLine>,
}

/// The stance of one role in a cycle that proposed to open a position, with
/// the proposal and what is measured of it.
#[derive(Debug, Clone, FromQueryResult)]
struct Row {
    role: Role,
    provider: ProviderId,
    provider_model_id: i64,
    stance: Option<Stance>,
    timeframe: Timeframe,
    direction: Direction,
    entry_type: EntryType,
    decision_price: Decimal,
    proposed_entry: Option<Decimal>,
    proposed_stop_loss: Decimal,
    placed_stop_loss: Option<Decimal>,
    settled_at: Option<DateTime<Utc>>,
    fill_price: Option<Decimal>,
    cause: Option<Cause>,
    first_reached: Option<Reached>,
    would_be_ambiguous: Option<bool>,
    moved_in_favor: Option<Decimal>,
    hypothetical_result: Option<Decimal>,
    // Of the position that it opened.
    result: Option<Decimal>,
    fees: Option<Decimal>,
    funding: Option<Decimal>,
    exit_reason: Option<ExitReason>,
    opened_at: Option<DateTime<Utc>>,
    closed_at: Option<DateTime<Utc>>,
    // Of its measurement.
    measured: Option<i64>,
    adverse_excursion: Option<Decimal>,
    first_r: Option<FirstR>,
    ambiguous: Option<bool>,
}

/// The value that half of `values` stay within: of an even number, the
/// lower of the two in the middle. None of no value.
pub(crate) fn median(mut values: Vec<Decimal>) -> Option<Measure> {
    values.sort();
    let middle = values.get(values.len().checked_sub(1)? / 2)?;
    Some(Measure {
        value: *middle,
        of: values.len() as u64,
    })
}

/// The average of `values`. None of no value.
pub(crate) fn average(values: &[Decimal]) -> Option<Measure> {
    let of = values.len() as u64;
    let sum: Decimal = values.iter().sum();
    (of > 0).then(|| Measure {
        value: sum / Decimal::from(of),
        of,
    })
}

/// `part` in percent of `whole`. None of a whole that is not above 0.
pub(crate) fn percent(part: Decimal, whole: Decimal) -> Option<Decimal> {
    (whole > Decimal::ZERO).then(|| part * Decimal::ONE_HUNDRED / whole)
}

pub(crate) fn rate(part: u64, of: u64) -> Rate {
    Rate { part, of }
}

/// The entries that opened a position, as they are counted.
#[derive(Default)]
struct Entries {
    entries: u64,
    slippage_percent: Vec<Decimal>,
    slippage_r: Vec<Decimal>,
    favor: u64,
    against: u64,
    neither: u64,
    ambiguous: u64,
    adverse_percent: Vec<Decimal>,
    adverse_r: Vec<Decimal>,
    adverse_of_won_percent: Vec<Decimal>,
    adverse_of_won_r: Vec<Decimal>,
    closed: u64,
    stopped_early: u64,
}

impl Entries {
    /// Counts `row`, whose proposal opened a position that was filled at
    /// `fill`. A stop-out is early within `early` candles of the timeframe.
    fn count(&mut self, row: &Row, fill: Decimal, early: u32) {
        self.entries += 1;
        let risk = row
            .placed_stop_loss
            .and_then(|stop_loss| measuring::risk(row.direction, fill, stop_loss));
        let in_r = |distance: Decimal| risk.map(|risk| distance / risk);

        // ENX-007: the difference between the price at the decision and the
        // average fill price, as what the entry was worse by.
        let worse_by = match row.direction {
            Direction::Long => fill - row.decision_price,
            Direction::Short => row.decision_price - fill,
        };
        if let Some(slipped) = percent(worse_by, row.decision_price) {
            self.slippage_percent.push(slipped);
        }
        self.slippage_r.extend(in_r(worse_by));

        let net = row.result.map(|result| {
            trading::net(
                result,
                row.fees.unwrap_or_default(),
                row.funding.unwrap_or_default(),
            )
        });
        let won = net.is_some_and(|net| net > Decimal::ZERO);
        if let (Some(_), Some(adverse)) = (row.measured, row.adverse_excursion) {
            if let Some(adverse) = percent(adverse, fill) {
                self.adverse_percent.push(adverse);
                if won {
                    self.adverse_of_won_percent.push(adverse);
                }
            }
            if let Some(adverse) = in_r(adverse) {
                self.adverse_r.push(adverse);
                if won {
                    self.adverse_of_won_r.push(adverse);
                }
            }
        }
        match row.first_r {
            Some(FirstR::Favor) => self.favor += 1,
            Some(FirstR::Against) => self.against += 1,
            Some(FirstR::Neither) => self.neither += 1,
            None => {}
        }
        if row.first_r.is_some() && row.ambiguous == Some(true) {
            self.ambiguous += 1;
        }

        if let (Some(opened), Some(closed)) = (row.opened_at, row.closed_at) {
            self.closed += 1;
            let within = TimeDelta::seconds(row.timeframe.seconds())
                * i32::try_from(early).unwrap_or(i32::MAX);
            if row.exit_reason == Some(ExitReason::StopLoss) && closed - opened <= within {
                self.stopped_early += 1;
            }
        }
    }

    fn figures(self) -> Entered {
        let first = self.favor + self.against + self.neither;
        Entered {
            entries: self.entries,
            slippage_percent: average(&self.slippage_percent),
            slippage_r: average(&self.slippage_r),
            favor_first: rate(self.favor, first),
            against_first: rate(self.against, first),
            neither_first: rate(self.neither, first),
            ambiguous: self.ambiguous,
            adverse_percent: median(self.adverse_percent),
            adverse_r: median(self.adverse_r),
            adverse_of_won_percent: median(self.adverse_of_won_percent),
            adverse_of_won_r: median(self.adverse_of_won_r),
            stopped_early: rate(self.stopped_early, self.closed),
        }
    }
}

/// The proposals that opened no position for one cause, as they are counted.
#[derive(Default)]
struct Missed {
    proposals: u64,
    take_profit: u64,
    stop_loss: u64,
    neither: u64,
    ambiguous: u64,
    result_r: Vec<Decimal>,
    moved_percent: Vec<Decimal>,
    moved_r: Vec<Decimal>,
}

impl Missed {
    fn count(&mut self, row: &Row) {
        self.proposals += 1;
        // Not judged, or not yet.
        let Some(first_reached) = row.first_reached else {
            return;
        };
        match first_reached {
            Reached::TakeProfit => self.take_profit += 1,
            Reached::StopLoss => self.stop_loss += 1,
            Reached::Neither => self.neither += 1,
        }
        if row.would_be_ambiguous == Some(true) {
            self.ambiguous += 1;
        }
        let entry = super::reference(row.entry_type, row.proposed_entry, row.decision_price);
        let risk = measuring::risk(row.direction, entry, row.proposed_stop_loss);
        if let (Some(result), Some(risk)) = (row.hypothetical_result, risk) {
            self.result_r.push(result / risk);
        }
        if let Some(moved) = row.moved_in_favor {
            self.moved_percent.extend(percent(moved, entry));
            self.moved_r.extend(risk.map(|risk| moved / risk));
        }
    }

    fn figures(self, cause: Cause, settled: u64) -> Unopened {
        let judged = self.take_profit + self.stop_loss + self.neither;
        Unopened {
            cause,
            share: rate(self.proposals, settled),
            take_profit_first: rate(self.take_profit, judged),
            stop_loss_first: rate(self.stop_loss, judged),
            neither_first: rate(self.neither, judged),
            ambiguous: self.ambiguous,
            result_r: average(&self.result_r),
            moved_percent: median(self.moved_percent),
            moved_r: median(self.moved_r),
        }
    }
}

/// The proposals of one model in one role, as they are counted.
#[derive(Default)]
struct Proposals {
    proposals: u64,
    settled: u64,
    entered: Entries,
    missed: BTreeMap<Cause, Missed>,
    by_stance: [Entries; 3],
}

/// What is measured of the entries that the models of the user `user_id`
/// proposed, reviewed and gave their stances on, as `filter` counts them.
/// `settings` say when a stop-out is early.
pub async fn report(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    by: By,
    settings: &ExperienceSettings,
) -> Result<Report, DbErr> {
    report_of(db, filter.proposed(user_id), by, settings).await
}

/// What is measured of the entries of the model `model_id` in the role that
/// `filter` names, for the user `user_id`. None where it has none there.
pub async fn of_model(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    model_id: i64,
    settings: &ExperienceSettings,
) -> Result<Option<Line>, DbErr> {
    let its_own = experience_score::Column::ProviderModelId.eq(model_id);
    let proposed = filter.proposed(user_id).filter(its_own);
    let report = report_of(db, proposed, By::Model, settings).await?;
    Ok(report.lines.into_iter().next())
}

/// The report of the stances `proposed`, each with the proposal of its
/// cycle: see [`Filter::proposed`].
async fn report_of(
    db: &impl ConnectionTrait,
    proposed: Select<experience_score::Entity>,
    by: By,
    settings: &ExperienceSettings,
) -> Result<Report, DbErr> {
    use entry_proposal::Column as Proposal;
    use experience_score::Column as Score;
    use trade::Column as Trade;
    use trade_measurement::Column as Measurement;

    let of_proposal = |column: Proposal| Expr::col((entry_proposal::Entity, column));
    let of_trade = |column: Trade| Expr::col((trade::Entity, column));
    let of_measurement = |column: Measurement| Expr::col((trade_measurement::Entity, column));
    let measured_by: RelationDef = entry_proposal::Entity::belongs_to(trade_measurement::Entity)
        .from(Proposal::TradeId)
        .to(Measurement::TradeId)
        .into();
    let rows: Vec<Row> = proposed
        .join(JoinType::LeftJoin, entry_proposal::Relation::Trade.def())
        .join(JoinType::LeftJoin, measured_by)
        .select_only()
        .column(Score::Role)
        .column(Score::Provider)
        .column(Score::ProviderModelId)
        .column(Score::Stance)
        .column_as(of_proposal(Proposal::Timeframe), "timeframe")
        .column_as(of_proposal(Proposal::Direction), "direction")
        .column_as(of_proposal(Proposal::EntryType), "entry_type")
        .column_as(of_proposal(Proposal::DecisionPrice), "decision_price")
        .column_as(of_proposal(Proposal::ProposedEntry), "proposed_entry")
        .column_as(
            of_proposal(Proposal::ProposedStopLoss),
            "proposed_stop_loss",
        )
        .column_as(of_proposal(Proposal::PlacedStopLoss), "placed_stop_loss")
        .column_as(of_proposal(Proposal::SettledAt), "settled_at")
        .column_as(of_proposal(Proposal::FillPrice), "fill_price")
        .column_as(of_proposal(Proposal::Cause), "cause")
        .column_as(of_proposal(Proposal::FirstReached), "first_reached")
        .column_as(of_proposal(Proposal::Ambiguous), "would_be_ambiguous")
        .column_as(of_proposal(Proposal::MovedInFavor), "moved_in_favor")
        .column_as(
            of_proposal(Proposal::HypotheticalResult),
            "hypothetical_result",
        )
        .column_as(of_trade(Trade::Result), "result")
        .column_as(of_trade(Trade::Fees), "fees")
        .column_as(of_trade(Trade::Funding), "funding")
        .column_as(of_trade(Trade::ExitReason), "exit_reason")
        .column_as(of_trade(Trade::OpenedAt), "opened_at")
        .column_as(of_trade(Trade::ClosedAt), "closed_at")
        .column_as(of_measurement(Measurement::Id), "measured")
        .column_as(
            of_measurement(Measurement::AdverseExcursion),
            "adverse_excursion",
        )
        .column_as(of_measurement(Measurement::FirstR), "first_r")
        .column_as(of_measurement(Measurement::Ambiguous), "ambiguous")
        .order_by_asc(of_proposal(Proposal::Id))
        .into_model()
        .all(db)
        .await?;

    let early = settings.early_stop_candles.get();
    // In the order of the roles and of the providers.
    let place = |role: Role, provider: ProviderId| {
        let role = Role::ALL.iter().position(|known| *known == role);
        let provider = ProviderId::ALL.iter().position(|known| *known == provider);
        (role, provider)
    };
    let mut counted: BTreeMap<_, (Key, Proposals)> = BTreeMap::new();
    for row in &rows {
        let model = match by {
            By::Model => row.provider_model_id,
            By::Provider => 0,
        };
        let key: Key = (row.role, row.provider, model);
        let (_, of_key) = counted
            .entry((place(row.role, row.provider), model))
            .or_insert_with(|| (key, Proposals::default()));
        of_key.proposals += 1;
        if row.settled_at.is_none() {
            continue;
        }
        of_key.settled += 1;
        match (row.cause, row.fill_price) {
            (Some(cause), _) => of_key.missed.entry(cause).or_default().count(row),
            (None, Some(fill)) => {
                of_key.entered.count(row, fill, early);
                // ENX-009: by the stance that the role gave on the entry.
                if let Some(stance) = row.stance {
                    let agreement = Agreement::of(stance, row.direction);
                    let at = Agreement::ALL.iter().position(|known| *known == agreement);
                    if let Some(of_stance) = at.and_then(|at| of_key.by_stance.get_mut(at)) {
                        of_stance.count(row, fill, early);
                    }
                }
            }
            // Settled as neither: no such row is written.
            (None, None) => {}
        }
    }

    let keys = counted.values().map(|(key, _)| *key);
    let mut subjects = report::subjects(db, by, keys).await?;
    let mut report = Report::default();
    for (key, proposals) in counted.into_values() {
        let Some(subject) = subjects.remove(&key) else {
            continue;
        };
        let role = key.0;
        if matches!(role, Role::Strategist | Role::RiskReviewer) {
            let settled = proposals.settled;
            report.lines.push(Line {
                role,
                subject,
                proposals: proposals.proposals,
                opened: rate(proposals.entered.entries, settled),
                entered: proposals.entered.figures(),
                unopened: proposals
                    .missed
                    .into_iter()
                    .map(|(cause, missed)| missed.figures(cause, settled))
                    .collect(),
            });
        } else {
            let [agreed, opposed, neutral] = proposals.by_stance;
            report.analysts.push(AnalystLine {
                role,
                subject,
                by_stance: [
                    (Agreement::Agreed, agreed.figures()),
                    (Agreement::Opposed, opposed.figures()),
                    (Agreement::Neutral, neutral.figures()),
                ],
            });
        }
    }
    report
        .lines
        .sort_by_key(|line| report::place(line.role, &line.subject));
    report
        .analysts
        .sort_by_key(|line| report::place(line.role, &line.subject));
    Ok(report)
}

#[cfg(test)]
pub mod tests {
    use sea_orm::{ActiveModelTrait, Set};

    use super::*;
    use crate::{
        db::{
            entity::{agent::Mode, decision},
            testing,
        },
        experience::{
            report::tests::{Seeded, TRADED, proposed, seeded},
            trading::tests::{cycle, seed_trades},
        },
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn decimals(texts: &[&str]) -> Vec<Decimal> {
        texts.iter().map(|text| decimal(text)).collect()
    }

    /// A median is a value that was measured: of an even number, the lower
    /// of the two in the middle. Every figure tells how many it is of.
    #[test]
    fn a_median_and_an_average_come_with_their_sample() {
        assert_eq!(median(Vec::new()), None);
        assert_eq!(average(&[]), None);
        let of = |value: &str, of| {
            Some(Measure {
                value: decimal(value),
                of,
            })
        };
        assert_eq!(median(decimals(&["3"])), of("3", 1));
        assert_eq!(median(decimals(&["3", "1"])), of("1", 2));
        assert_eq!(median(decimals(&["3", "1", "2"])), of("2", 3));
        assert_eq!(median(decimals(&["9", "3", "1", "2"])), of("2", 4));
        assert_eq!(average(&decimals(&["1", "2", "6"])), of("3", 3));
        assert_eq!(average(&decimals(&["-1", "0.5"])), of("-0.25", 2));

        let min_sample = NonZeroU32::new(30).unwrap();
        let measure = |of| Measure {
            value: Decimal::ONE,
            of,
        };
        assert!(!measure(29).is_reliable(min_sample));
        assert!(measure(30).is_reliable(min_sample));
    }

    /// ENX-009: a stance agrees with an entry in its direction, opposes one
    /// against it, and a neutral one does neither.
    #[test]
    fn a_stance_agrees_with_an_entry_in_its_direction() {
        use Direction::{Long, Short};
        use Stance::{Bearish, Bullish, Neutral};

        assert_eq!(Agreement::of(Bullish, Long), Agreement::Agreed);
        assert_eq!(Agreement::of(Bearish, Short), Agreement::Agreed);
        assert_eq!(Agreement::of(Bullish, Short), Agreement::Opposed);
        assert_eq!(Agreement::of(Bearish, Long), Agreement::Opposed);
        assert_eq!(Agreement::of(Neutral, Long), Agreement::Neutral);
        assert_eq!(Agreement::of(Neutral, Short), Agreement::Neutral);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    fn measure(value: &str, of: u64) -> Option<Measure> {
        Some(Measure {
            value: decimal(value),
            of,
        })
    }

    /// Records what became of the proposals of the cycles that opened a
    /// trade in the experience that `seeded` holds with its trades, beside
    /// the three that its Risk Reviewer rejected. Hours count from the
    /// first cycle. Every proposal is from a price of 100 at the market,
    /// with its stop-loss 2 away.
    ///
    /// | Cycle | Proposal | Became | Measured |
    /// |---|---|---|---|
    /// | Ada's first agent at hour 0 | long | filled at 100, its position closed by its take-profit after 2 hours, in profit | adverse 0.5, 1R in favor first |
    /// | the same at hour 1 | long | rejected | stop-loss first: -2.2 |
    /// | the same at hour 2 | long | rejected | take-profit first: 3.8 |
    /// | the same at hour 4 | short | filled at 99.5 with its stop-loss at 102, its position closed by its stop-loss after 1 hour, at a loss | adverse 0.995, 1R against first, ambiguous |
    /// | the same at hour 5 | short | rejected | neither: 0.2 |
    /// | the same at hour 6, with real funds | long | filled at 101, closed | not measured |
    /// | Ada's second agent at hour 8 | long | not settled | |
    /// | Grace's agent at hour 0 | long | refused by the Risk Guard | not judged |
    pub async fn seed_entries(seeded: &Seeded) {
        let db = &seeded.state.db;
        let [_, _, gpt, claude] = &seeded.team;
        let models = (gpt, claude);
        let opened_by = async |cycle: &decision::Model| {
            trade::Entity::find()
                .filter(trade::Column::EntryDecisionId.eq(cycle.id))
                .one(db)
                .await
                .unwrap()
                .expect("the cycle opened a trade")
        };
        // What closed a trade is told by the entries only.
        let closed_by = async |opened: trade::Model, reason: ExitReason| {
            let mut closed: trade::ActiveModel = opened.into();
            closed.exit_reason = Set(Some(reason));
            closed.update(db).await.unwrap()
        };
        let filled = |cycle: &decision::Model,
                      direction: Direction,
                      opened: &trade::Model,
                      (fill, stop_loss): (&str, &str)| {
            let mut proposal = proposed(cycle, models, direction, TRADED);
            proposal.trade_id = Set(Some(opened.id));
            proposal.fill_price = Set(Some(decimal(fill)));
            proposal.filled_at = Set(Some(opened.opened_at));
            proposal.placed_stop_loss = Set(Some(decimal(stop_loss)));
            proposal.settled_at = Set(Some(opened.opened_at));
            proposal
        };
        let measured = async |opened: &trade::Model,
                              (risk, adverse): (&str, &str),
                              first: FirstR,
                              ambiguous: bool| {
            trade_measurement::ActiveModel {
                user_id: Set(opened.user_id),
                trade_id: Set(opened.id),
                interval: Set("1m".to_owned()),
                risk: Set(Some(decimal(risk))),
                adverse_excursion: Set(decimal(adverse)),
                favorable_excursion: Set(decimal("3")),
                first_r: Set(Some(first)),
                ambiguous: Set(ambiguous),
                follow_up_low: Set(Some(decimal("97"))),
                follow_up_high: Set(Some(decimal("105"))),
                rule_version: Set(measuring::RULE_VERSION),
                measured_at: Set(opened.opened_at + TimeDelta::hours(20)),
                ..Default::default()
            }
            .insert(db)
            .await
            .unwrap();
        };
        let (paper, live) = (Mode::Paper, Mode::Live);

        let first = cycle(db, &seeded.agent, paper, 0).await;
        let opened = closed_by(opened_by(&first).await, ExitReason::TakeProfit).await;
        let long = filled(&first, Direction::Long, &opened, ("100", "98"));
        long.insert(db).await.unwrap();
        measured(&opened, ("2", "0.5"), FirstR::Favor, false).await;

        let fifth = cycle(db, &seeded.agent, paper, 4).await;
        let opened = closed_by(opened_by(&fifth).await, ExitReason::StopLoss).await;
        let short = filled(&fifth, Direction::Short, &opened, ("99.5", "102"));
        short.insert(db).await.unwrap();
        measured(&opened, ("2.5", "0.995"), FirstR::Against, true).await;

        let with_funds = cycle(db, &seeded.agent, live, 6).await;
        let opened = opened_by(&with_funds).await;
        let long = filled(&with_funds, Direction::Long, &opened, ("101", "98"));
        long.insert(db).await.unwrap();

        let of_second = cycle(db, &seeded.second, paper, 8).await;
        let unsettled = proposed(&of_second, models, Direction::Long, TRADED);
        unsettled.insert(db).await.unwrap();

        let hers = cycle(db, &seeded.graces, paper, 0).await;
        let on = (TRADED.0, TRADED.1, "SOLUSDT");
        let mut refused = proposed(&hers, models, Direction::Long, on);
        refused.cause = Set(Some(Cause::RiskGuard));
        refused.settled_at = Set(Some(hers.candle_close_at));
        refused.insert(db).await.unwrap();
    }

    /// The experience of [`seeded`], with its trades and with what
    /// [`seed_entries`] records.
    pub async fn seeded_entries() -> Seeded {
        let seeded = seeded().await;
        seed_trades(&seeded).await;
        seed_entries(&seeded).await;
        seeded
    }

    fn rated(part: u64, of: u64) -> Rate {
        Rate { part, of }
    }

    /// What is measured of the two entries of Ada's first agent on paper.
    fn both_entries() -> Entered {
        Entered {
            entries: 2,
            // Filled at the price of the decision, and 0.5 worse of 100:
            // 0.2 of an R of 2.5.
            slippage_percent: measure("0.25", 2),
            slippage_r: measure("0.1", 2),
            favor_first: rated(1, 2),
            against_first: rated(1, 2),
            neither_first: rated(0, 2),
            ambiguous: 1,
            // 0.5 of 100 and 0.995 of 99.5: the lower of the two.
            adverse_percent: measure("0.5", 2),
            adverse_r: measure("0.25", 2),
            adverse_of_won_percent: measure("0.5", 1),
            adverse_of_won_r: measure("0.25", 1),
            // The stop-loss closed one of the two within two candles.
            stopped_early: rated(1, 2),
        }
    }

    /// What is measured of the three proposals that the Risk Reviewer
    /// rejected, of `settled` that are settled.
    fn the_rejected(settled: u64) -> Unopened {
        Unopened {
            cause: Cause::Rejected,
            share: rated(3, settled),
            take_profit_first: rated(1, 3),
            stop_loss_first: rated(1, 3),
            neither_first: rated(1, 3),
            ambiguous: 0,
            // -1.1R, 1.9R and 0.1R.
            result_r: measure("0.3", 3),
            // 0.5, 4 and 1 of 100, and of an R of 2.
            moved_percent: measure("1", 3),
            moved_r: measure("0.5", 3),
        }
    }

    /// ENX-006 to ENX-009: a proposal counts for the Strategist that made
    /// it, for the Risk Reviewer that was asked to review it, and for the
    /// analysts by their stance at entry: what became of it, and what is
    /// measured of the entry. Paper and Live stay apart (DXP-008), and
    /// another user's proposals are not counted (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_measures_the_entries_of_each_model_in_each_role() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_entries().await;
        let db = &seeded.state.db;
        let settings = &seeded.state.settings.experience;
        let [gemini, _, gpt, claude] = &seeded.team;
        let of_model = |model: &crate::db::entity::provider_model::Model| {
            Subject::Model(Box::new(model.clone()))
        };

        let paper = Filter::of(Mode::Paper);
        let told = report(db, seeded.ada.id, &paper, By::Model, settings);
        let told = told.await.unwrap();
        let [strategist, reviewer] = told.lines.as_slice() else {
            panic!("two lines: {:?}", told.lines);
        };
        // The Strategist: six proposals, of which the one of the second
        // agent is not settled.
        assert_eq!(
            (strategist.role, &strategist.subject),
            (Role::Strategist, &of_model(gpt))
        );
        assert_eq!(strategist.proposals, 6);
        assert_eq!(strategist.opened, rated(2, 5));
        assert_eq!(strategist.entered, both_entries());
        assert_eq!(strategist.unopened, [the_rejected(5)]);
        // The Risk Reviewer was asked about the five of the first agent.
        assert_eq!(
            (reviewer.role, &reviewer.subject),
            (Role::RiskReviewer, &of_model(claude))
        );
        assert_eq!(reviewer.proposals, 5);
        assert_eq!(reviewer.opened, rated(2, 5));
        assert_eq!(reviewer.entered, both_entries());
        assert_eq!(reviewer.unopened, [the_rejected(5)]);
        // ENX-008: the figures of the rejected proposals are those of
        // DXP-004.
        let decided = report::report(db, seeded.ada.id, &paper, By::Model);
        let decided = decided.await.unwrap();
        let judged = decided
            .iter()
            .find(|line| line.role == Role::RiskReviewer)
            .unwrap();
        let rejected = reviewer.unopened_for(Cause::Rejected).unwrap();
        assert_eq!(judged.rejected_won, rejected.take_profit_first);
        assert_eq!(judged.rejected_lost, rejected.stop_loss_first);

        // ENX-009: the Market Analyst was bullish at hour 0, where the
        // entry was long. It gave no stance on the other entry.
        let [analyst] = told.analysts.as_slice() else {
            panic!("one analyst: {:?}", told.analysts);
        };
        assert_eq!(
            (analyst.role, &analyst.subject),
            (Role::MarketAnalyst, &of_model(gemini))
        );
        let [(agreed, with), (opposed, against), (neutral, neither)] = &analyst.by_stance;
        assert_eq!(
            (*agreed, *opposed, *neutral),
            (Agreement::Agreed, Agreement::Opposed, Agreement::Neutral)
        );
        assert_eq!(
            *with,
            Entered {
                entries: 1,
                slippage_percent: measure("0", 1),
                slippage_r: measure("0", 1),
                favor_first: rated(1, 1),
                against_first: rated(0, 1),
                neither_first: rated(0, 1),
                ambiguous: 0,
                adverse_percent: measure("0.5", 1),
                adverse_r: measure("0.25", 1),
                adverse_of_won_percent: measure("0.5", 1),
                adverse_of_won_r: measure("0.25", 1),
                stopped_early: rated(0, 1),
            }
        );
        assert_eq!(
            (against, neither),
            (&Entered::default(), &Entered::default())
        );

        // ENX-012: by provider, whatever model of it held the role.
        let by_provider = report(db, seeded.ada.id, &paper, By::Provider, settings);
        let by_provider = by_provider.await.unwrap();
        let subjects: Vec<_> = by_provider
            .lines
            .iter()
            .map(|line| (line.role, line.subject.clone(), line.proposals))
            .collect();
        assert_eq!(
            subjects,
            [
                (Role::Strategist, Subject::Provider(ProviderId::Gpt), 6),
                (Role::RiskReviewer, Subject::Provider(ProviderId::Claude), 5),
            ]
        );
        assert_eq!(by_provider.lines[0].entered, both_entries());
        assert_eq!(
            by_provider.analysts[0].subject,
            Subject::Provider(ProviderId::Gemini)
        );

        // DXP-008: with real funds, one entry that is not measured: filled
        // 1 worse than the price of 100, with an R of 3.
        let with_funds = Filter::of(Mode::Live);
        let live = report(db, seeded.ada.id, &with_funds, By::Model, settings);
        let live = live.await.unwrap();
        let [line] = live.lines.as_slice() else {
            panic!("one line: {:?}", live.lines);
        };
        assert_eq!(
            (line.role, line.proposals, line.opened),
            (Role::Strategist, 1, rated(1, 1))
        );
        assert_eq!(
            line.entered,
            Entered {
                entries: 1,
                slippage_percent: measure("1", 1),
                slippage_r: Some(Measure {
                    value: Decimal::ONE / Decimal::from(3),
                    of: 1,
                }),
                stopped_early: rated(0, 1),
                ..Entered::default()
            }
        );
        assert!(line.unopened.is_empty() && live.analysts.is_empty());

        // ACC-004: Grace's proposal is hers alone.
        let hers = report(db, seeded.grace.id, &paper, By::Model, settings);
        let hers = hers.await.unwrap();
        let [line] = hers.lines.as_slice() else {
            panic!("one line: {:?}", hers.lines);
        };
        assert_eq!((line.proposals, line.opened), (1, rated(0, 1)));
        let refused = line.unopened_for(Cause::RiskGuard).unwrap();
        assert_eq!(refused.share, rated(1, 1));
        // It is not judged yet.
        assert_eq!(refused.take_profit_first, rated(0, 0));
        assert_eq!((refused.result_r, refused.moved_percent), (None, None));

        // ENX-011: the entries of one model in one role.
        let as_strategist = Filter {
            role: Some(Role::Strategist),
            ..paper.clone()
        };
        let own = of_model_in(db, seeded.ada.id, &as_strategist, gpt.id, settings).await;
        assert_eq!(own.as_ref(), Some(strategist));
        let none = of_model_in(db, seeded.ada.id, &as_strategist, gemini.id, settings).await;
        assert_eq!(none, None);
    }

    async fn of_model_in(
        db: &impl ConnectionTrait,
        user_id: i64,
        filter: &Filter,
        model_id: i64,
        settings: &ExperienceSettings,
    ) -> Option<Line> {
        of_model(db, user_id, filter, model_id, settings)
            .await
            .unwrap()
    }

    /// ENX-010: a report is of one agent or of all, and narrowed by role,
    /// market type, timeframe, pair, direction, entry type and period.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_of_entries_counts_what_its_filter_names() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_entries().await;
        let db = &seeded.state.db;
        let settings = &seeded.state.settings.experience;
        let paper = Filter::of(Mode::Paper);
        // The proposals of each line, and those that opened a position.
        let counted = async |filter: Filter| {
            let told = report(db, seeded.ada.id, &filter, By::Model, settings);
            let told = told.await.unwrap();
            let lines: Vec<_> = told
                .lines
                .iter()
                .map(|line| (line.role, line.proposals, line.opened))
                .collect();
            (lines, told.analysts.len())
        };
        let (strategist, reviewer) = (Role::Strategist, Role::RiskReviewer);

        // All of it.
        assert_eq!(
            counted(paper.clone()).await,
            (
                vec![(strategist, 6, rated(2, 5)), (reviewer, 5, rated(2, 5))],
                1
            )
        );
        // One agent.
        let of_second = Filter {
            agent: Some(seeded.second.id),
            ..paper.clone()
        };
        assert_eq!(
            counted(of_second).await,
            (vec![(strategist, 1, rated(0, 0))], 0)
        );
        // One role: the analysts are left out with the other.
        let reviewed = Filter {
            role: Some(reviewer),
            ..paper.clone()
        };
        assert_eq!(
            counted(reviewed).await,
            (vec![(reviewer, 5, rated(2, 5))], 0)
        );
        let analysed = Filter {
            role: Some(Role::MarketAnalyst),
            ..paper.clone()
        };
        assert_eq!(counted(analysed).await, (Vec::new(), 1));
        // ENX-010: the short proposals, one of which opened a position.
        let short = Filter {
            direction: Some(Direction::Short),
            ..paper.clone()
        };
        assert_eq!(
            counted(short).await,
            (
                vec![(strategist, 2, rated(1, 2)), (reviewer, 2, rated(1, 2))],
                0
            )
        );
        let long = Filter {
            direction: Some(Direction::Long),
            ..paper.clone()
        };
        assert_eq!(
            counted(long).await,
            (
                vec![(strategist, 4, rated(1, 3)), (reviewer, 3, rated(1, 3))],
                1
            )
        );
        // Every proposal was at the market.
        let at_market = Filter {
            entry: Some(EntryType::Market),
            ..paper.clone()
        };
        assert_eq!(counted(at_market).await, counted(paper.clone()).await);
        let at_limit = Filter {
            entry: Some(EntryType::Limit),
            ..paper.clone()
        };
        assert_eq!(counted(at_limit).await, (Vec::new(), 0));
        // The market, the timeframe and the pair of the proposals.
        let here = Filter {
            market: Some(TRADED.0),
            timeframe: Some(TRADED.1),
            pair: Some(TRADED.2.to_owned()),
            ..paper.clone()
        };
        assert_eq!(counted(here).await, counted(paper.clone()).await);
        for elsewhere in [
            Filter {
                market: Some(crate::exchange::MarketType::Futures),
                ..paper.clone()
            },
            Filter {
                timeframe: Some(Timeframe::H4),
                ..paper.clone()
            },
            Filter {
                pair: Some("ETHUSDT".to_owned()),
                ..paper.clone()
            },
        ] {
            assert_eq!(
                counted(elsewhere.clone()).await,
                (Vec::new(), 0),
                "{elsewhere:?}"
            );
        }
        // A period, by the candle close of the cycle: from hour 4 on.
        let first = cycle(db, &seeded.agent, Mode::Paper, 4).await;
        let lately = Filter {
            since: Some(first.candle_close_at),
            ..paper.clone()
        };
        assert_eq!(
            counted(lately).await,
            (
                vec![(strategist, 3, rated(1, 2)), (reviewer, 2, rated(1, 2))],
                0
            )
        );
    }
}
