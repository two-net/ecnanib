//! The reports of action experience (ACX-006 to ACX-014).
//!
//! [`report`] counts the action records of one user, in one mode, for one
//! agent or for all of them, and for the role, the market type, the
//! timeframe, the pair, the action, the situation and the period that a
//! [`Filter`] names (ACX-014). A cycle counts by the candle close that it
//! decided at.
//!
//! An action is attributed as an entry is (ENX-006): the stances of its
//! cycle say which model held which role. So it counts for the Strategist
//! that proposed it, for the Risk Reviewer that reviewed it, and for the two
//! analysts whose stances it was proposed on. Asked [`By::Provider`], the
//! report has one line for each provider in each role instead.
//!
//! Only a valid proposal is in a rate (ACX-002), and it is measured on the
//! action as it was proposed, whether or not that was carried out.
//!
//! # The Strategist (ACX-006 to ACX-009, ACX-012)
//!
//! | Reported | Is | Of |
//! |---|---|---|
//! | Decisions | The cycles in which it gave a valid proposal | |
//! | Did not fit | Its proposals that did not fit what the agent held: counted, and in no rate | |
//! | Share of an action | The proposals of each action | the decisions in the same situation: with no position, or with one |
//! | Carried out | The proposals other than hold that were carried out | those that are settled |
//! | By cause | Those that were not, for each cause | those that are settled |
//! | Correct, incorrect, neither | What each action was scored as, apart for those that were carried out and those that were not | those that are scored |
//! | Missed move | To hold with no position, scored as incorrect | such holds that are scored |
//! | Distance missed | How far the price went that way within the horizon, for half of them at most: in percent of the price at the decision, and in multiples of the volatility measure | the holds that missed a move |
//! | Held further | How far the price went in favor of the position from the decision to hold it to its exit, for half of them at most, in R | the holds of a position that has closed and has an R |
//! | Gave back | The holds after which the position closed at a worse price than that at the decision | the holds of a position that has closed |
//! | Against its own stance | Three kinds of decision ([`Contrary`]), each with its scores | the decisions |
//! | Closed early | The positions that its proposal to close closed within `experience.early_close_candles` candles of the agent's timeframe after their entry, with their average result in R | the positions that its proposal to close closed |
//! | References | What never holding a position, always being long and always being short would have been scored as on the same decisions ([`Reference`]) | the decisions that are scored |
//!
//! A hold is always carried out. A position that its user, a safeguard or
//! something outside the service closed is in neither figure of the holds:
//! that is no provider's action (ACX-013).
//!
//! # The Risk Reviewer (ACX-010)
//!
//! | Reported | Is | Of |
//! |---|---|---|
//! | Reviewed | The valid proposals other than hold that it gave a verdict on | |
//! | Approved, approved with reduced risk, rejected | Its verdicts, for each action | the proposals of that action that it reviewed |
//! | Correct, incorrect, neither | What the proposed actions were scored as, for each verdict | those of the verdict that are scored |
//! | Reduction | How much of the proposed risk per trade it took off, for half of them at most, in percent | the proposals that it approved with reduced risk |
//! | Removed part | What the part of the position that it took off would have come to, on average, in R of the position that opened | those whose position has closed and has an R |
//!
//! The removed part did not occur: it is hypothetical, and a page says so.
//! It is the result of the position after its fees and its funding, for the
//! quantity that was taken off.
//!
//! # The analysts (ACX-011)
//!
//! The scores of the proposed actions that leave the agent long or short,
//! apart by whether the stance of the analyst agreed with that direction,
//! opposed it or was neutral (ENX-009).
//!
//! # No provider's (ACX-002, ACX-013)
//!
//! [`Uncounted`] is of no model: the cycles that had no valid proposal, by
//! cause, and the positions that something other than a decision closed.
//! A stop-loss or a take-profit that closes a position is no action of a
//! cycle. The moves of protective orders that the service records are those
//! of a decision, so there is none by anyone else to count.
//!
//! Every rate is a [`Rate`] and every other figure a [`Measure`]: each comes
//! with the size of its sample (DXP-006). Paper and Live are never counted
//! together (DXP-008): a filter names one mode. What is counted is the
//! user's own (ACC-004).

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, ExprTrait, FromQueryResult, JoinType,
    QueryFilter, QueryOrder, QuerySelect, RelationDef, Select,
    prelude::{Decimal, Expr},
};

use super::{
    super::{
        entries::{
            measuring,
            report::{Agreement, Measure, average, median, percent, rate},
        },
        report::{self, By, Filter, Key, Rate, Subject},
        trading,
    },
    scoring::{self, Leaves},
};
use crate::{
    config::ExperienceSettings,
    db::entity::{
        Owned,
        action_record::{self, FirstMove, NoProposal, Situation, Verdict},
        decision::Action,
        entry_proposal::{self, Cause},
        experience_score::{self, Outcome, Stance},
        trade::{self, Direction, ExitReason},
    },
    exchange::MarketType,
    provider::{ProviderId, Role},
    scheduler::Timeframe,
};

/// What a set of actions was scored as (ACX-004, ACX-005): each a share of
/// those that are scored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scores {
    pub correct: Rate,
    pub incorrect: Rate,
    pub neutral: Rate,
    /// How many of them the candles did not tell of, so that the move that
    /// scores the action lower counts as first (ENX-003).
    pub ambiguous: u64,
}

impl Scores {
    /// How many actions are scored.
    pub fn scored(&self) -> u64 {
        self.correct.of
    }

    /// These scores and `other`, of two sets of actions that share none,
    /// counted together.
    pub fn with(&self, other: &Self) -> Self {
        let scored = self.scored() + other.scored();
        let both = |one: Rate, other: Rate| rate(one.part + other.part, scored);
        Self {
            correct: both(self.correct, other.correct),
            incorrect: both(self.incorrect, other.incorrect),
            neutral: both(self.neutral, other.neutral),
            ambiguous: self.ambiguous + other.ambiguous,
        }
    }
}

/// An action as a report tells it apart: to hold is one thing with a
/// position, and another without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    OpenLong,
    OpenShort,
    /// To hold with no position: to stay out.
    HoldWithout,
    Close,
    Adjust,
    /// To hold a position.
    HoldWith,
}

impl Kind {
    /// Every kind: those of an agent with no position, then those of one
    /// with a position.
    pub const ALL: [Self; 6] = [
        Self::OpenLong,
        Self::OpenShort,
        Self::HoldWithout,
        Self::Close,
        Self::Adjust,
        Self::HoldWith,
    ];

    /// The kind of `action`, proposed to an agent in `situation`. None where
    /// it does not fit the situation.
    pub fn of(action: Action, situation: Situation) -> Option<Self> {
        let holds = situation != Situation::NoPosition;
        match (action, holds) {
            (Action::OpenLong, false) => Some(Self::OpenLong),
            (Action::OpenShort, false) => Some(Self::OpenShort),
            (Action::Hold, false) => Some(Self::HoldWithout),
            (Action::Close, true) => Some(Self::Close),
            (Action::Adjust, true) => Some(Self::Adjust),
            (Action::Hold, true) => Some(Self::HoldWith),
            (Action::OpenLong | Action::OpenShort, true)
            | (Action::Close | Action::Adjust, false) => None,
        }
    }

    /// Whether it is proposed to an agent that holds a position.
    pub fn with_position(self) -> bool {
        matches!(self, Self::Close | Self::Adjust | Self::HoldWith)
    }

    /// As a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenLong => "Open long",
            Self::OpenShort => "Open short",
            Self::HoldWithout => "Hold, no position",
            Self::Close => "Close",
            Self::Adjust => "Adjust",
            Self::HoldWith => "Hold, with a position",
        }
    }

    fn place(self) -> usize {
        Self::ALL
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or_default()
    }
}

/// What is counted of the proposals of one kind (ACX-006).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfKind {
    pub kind: Kind,
    /// The proposals of this kind, of the decisions in the same situation.
    pub share: Rate,
    /// What those that were carried out were scored as, and those that were
    /// not. To hold is always carried out.
    pub carried_out: Scores,
    pub not_carried_out: Scores,
}

impl OfKind {
    /// What the proposals of this kind were scored as, carried out or not.
    pub fn scores(&self) -> Scores {
        self.carried_out.with(&self.not_carried_out)
    }
}

/// A decision whose action went against the stance that the Strategist gave
/// with it (ACX-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contrary {
    /// To hold with no position on a stance that named a way to go, with at
    /// least the confidence that the agent acts on: bullish, or on Futures
    /// bearish. The Strategist saw a setup and did not take it.
    HeldBack,
    /// To open a long position on a bearish stance, or a short one on a
    /// bullish stance.
    OpenedAgainst,
    /// To hold a position on a stance against it.
    HeldAgainst,
}

impl Contrary {
    pub const ALL: [Self; 3] = [Self::HeldBack, Self::OpenedAgainst, Self::HeldAgainst];

    /// As a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::HeldBack => "Saw a setup, stayed out",
            Self::OpenedAgainst => "Opened against its stance",
            Self::HeldAgainst => "Held against its stance",
        }
    }
}

/// The decisions of one kind that went against the Strategist's own stance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Against {
    pub contrary: Contrary,
    /// Of the decisions.
    pub share: Rate,
    pub scores: Scores,
}

/// What the same decisions are scored as for an agent that does one thing
/// at every decision (ACX-012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    /// It never holds a position.
    NeverHolding,
    /// It is always long.
    AlwaysLong,
    /// It is always short: on Futures alone, where an agent can be.
    AlwaysShort,
}

impl Reference {
    pub const ALL: [Self; 3] = [Self::NeverHolding, Self::AlwaysLong, Self::AlwaysShort];

    /// As a person reads it: it is a reference, and says so.
    pub fn name(self) -> &'static str {
        match self {
            Self::NeverHolding => "Reference: never holding a position",
            Self::AlwaysLong => "Reference: always long",
            Self::AlwaysShort => "Reference: always short",
        }
    }

    /// Where it leaves an agent on `market` at every decision. None where
    /// no agent can be there.
    fn leaves(self, market: MarketType) -> Option<Leaves> {
        match self {
            Self::NeverHolding => Some(Leaves::Flat),
            Self::AlwaysLong => Some(Leaves::Long),
            Self::AlwaysShort => (market == MarketType::Futures).then_some(Leaves::Short),
        }
    }
}

/// What is measured of one model as Strategist (ACX-006 to ACX-009,
/// ACX-012), or of one provider in the role (ACX-014).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub role: Role,
    pub subject: Subject,
    /// The cycles in which it gave a valid proposal.
    pub decisions: u64,
    /// Its proposals that did not fit what the agent held (ACX-002).
    pub unfit: u64,
    /// What all its actions were scored as.
    pub scores: Scores,
    /// Each kind of action: in the order of [`Kind::ALL`].
    pub kinds: [OfKind; 6],
    /// The proposals other than hold that were carried out, of those that
    /// are settled.
    pub carried_out: Rate,
    /// Those that were not, for each cause that there is one of: in the
    /// order of [`Cause::ALL`].
    pub not_carried_out: Vec<(Cause, Rate)>,
    /// How far the price went the way of a move that it missed by holding
    /// with no position, as a median: in percent of the price at the
    /// decision, and in multiples of the volatility measure (ACX-007).
    pub missed_percent: Option<Measure>,
    pub missed_volatility: Option<Measure>,
    /// How far the price went in favor of a position that it held from that
    /// decision to the exit of the position, as a median in R. Below 0
    /// where it went against it.
    pub held_r: Option<Measure>,
    /// The holds after which the position closed at a worse price than that
    /// at the decision, of those whose position has closed.
    pub gave_back: Rate,
    /// The decisions against its own stance: in the order of
    /// [`Contrary::ALL`] (ACX-008).
    pub against: [Against; 3],
    /// The positions that its proposal to close closed early, of those that
    /// one closed, and what they came to on average in R (ACX-009).
    pub closed_early: Rate,
    pub closed_early_r: Option<Measure>,
    /// The references on the same decisions: in the order of
    /// [`Reference::ALL`] (ACX-012).
    pub references: [(Reference, Scores); 3],
}

impl Line {
    /// What is counted of the proposals of `kind`.
    pub fn kind(&self, kind: Kind) -> &OfKind {
        &self.kinds[kind.place()]
    }

    /// The decisions with no position, and those with one.
    pub fn decisions_without(&self) -> u64 {
        self.kind(Kind::HoldWithout).share.of
    }

    pub fn decisions_with(&self) -> u64 {
        self.kind(Kind::HoldWith).share.of
    }
}

/// The verdicts of a Risk Reviewer on the proposals of one action
/// (ACX-010): each a share of those that it reviewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reviewed {
    pub action: Action,
    pub approved: Rate,
    pub reduced: Rate,
    pub rejected: Rate,
}

/// The actions that a Risk Reviewer gives a verdict on that counts: every
/// one but to hold.
pub const REVIEWED: [Action; 4] = [
    Action::OpenLong,
    Action::OpenShort,
    Action::Close,
    Action::Adjust,
];

/// What is measured of one model as Risk Reviewer (ACX-010), or of one
/// provider in the role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLine {
    pub role: Role,
    pub subject: Subject,
    /// The valid proposals other than hold that it gave a verdict on.
    pub reviewed: u64,
    /// Its verdicts on all of them.
    pub verdicts: Reviewed,
    /// Its verdicts for each action: in the order of [`REVIEWED`].
    pub by_action: [Reviewed; 4],
    /// What the proposed actions were scored as for each verdict: in the
    /// order of [`Verdict::ALL`].
    pub by_verdict: [(Verdict, Scores); 3],
    /// How much of the proposed risk per trade it took off where it
    /// approved with reduced risk, as a median in percent.
    pub reduction_percent: Option<Measure>,
    /// What the part of a position that it took off would have come to on
    /// average, in R of the position. Hypothetical.
    pub removed_r: Option<Measure>,
    /// What the proposals to open that it rejected were scored as: they
    /// stand beside what those proposals would have come to (DXP-004,
    /// ENX-008).
    pub rejected_opens: Scores,
}

impl ReviewLine {
    /// Its verdicts on the proposals of `action`. None for a hold, which
    /// is none of [`REVIEWED`].
    pub fn verdicts_on(&self, action: Action) -> Option<&Reviewed> {
        self.by_action.iter().find(|of| of.action == action)
    }

    /// How many proposals to open it rejected.
    pub fn opens_rejected(&self) -> u64 {
        let rejected = |action| self.verdicts_on(action).map(|of| of.rejected.part);
        [Action::OpenLong, Action::OpenShort]
            .into_iter()
            .filter_map(rejected)
            .sum()
    }
}

/// What is measured of one model as an analyst (ACX-011), or of one
/// provider in the role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalystLine {
    pub role: Role,
    pub subject: Subject,
    /// The scores of the actions that leave the agent long or short, by how
    /// the stance of the analyst stood to that direction: in the order of
    /// [`Agreement::ALL`].
    pub by_stance: [(Agreement, Scores); 3],
}

/// What is no provider's action, and is counted beside the report (ACX-002,
/// ACX-013).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uncounted {
    /// The cycles that have an action record.
    pub cycles: u64,
    /// Those without a valid proposal, for each cause that there is one of:
    /// in the order of [`NoProposal::ALL`].
    pub no_proposal: Vec<(NoProposal, u64)>,
    /// The positions that something other than a decision closed, by what
    /// closed them: in the order of [`CLOSED_OTHERWISE`].
    pub closed: Vec<(ExitReason, u64)>,
}

/// What closes a position and is no action of a cycle (ACX-013).
pub const CLOSED_OTHERWISE: [ExitReason; 5] = [
    ExitReason::StopLoss,
    ExitReason::TakeProfit,
    ExitReason::User,
    ExitReason::Safeguard,
    ExitReason::External,
];

/// The action experience of a user, as a filter counts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The Strategist: in the order of the providers.
    pub lines: Vec<Line>,
    /// The Risk Reviewer, in the same order.
    pub reviews: Vec<ReviewLine>,
    /// The two analysts: in the order of the roles and then of the
    /// providers.
    pub analysts: Vec<AnalystLine>,
    pub uncounted: Uncounted,
}

/// The stance of one role in a cycle, with the action record of the cycle.
#[derive(Debug, Clone, FromQueryResult)]
struct Row {
    role: Role,
    provider: ProviderId,
    provider_model_id: i64,
    /// The stance of the role.
    stance: Option<Stance>,
    decision_id: i64,
    market_type: MarketType,
    timeframe: Timeframe,
    situation: Option<Situation>,
    /// The position that the agent held.
    trade_id: Option<i64>,
    decision_price: Option<Decimal>,
    volatility: Option<Decimal>,
    min_confidence: Option<Decimal>,
    proposed_action: Option<Action>,
    /// The stance and the confidence of the Strategist.
    proposed_on: Option<Stance>,
    stated: Option<Decimal>,
    no_proposal: Option<NoProposal>,
    verdict: Option<Verdict>,
    risk_proposed: Option<Decimal>,
    risk_approved: Option<Decimal>,
    quantity_proposed: Option<Decimal>,
    quantity_approved: Option<Decimal>,
    carried_out: Option<Action>,
    cause: Option<Cause>,
    settled_at: Option<DateTime<Utc>>,
    first_move: Option<FirstMove>,
    ambiguous: Option<bool>,
    furthest_up: Option<Decimal>,
    furthest_down: Option<Decimal>,
    scored_as: Option<Outcome>,
}

/// A position, with the stop-loss that it was opened with.
#[derive(Debug, Clone, FromQueryResult)]
struct Position {
    id: i64,
    entry_decision_id: Option<i64>,
    direction: Direction,
    quantity: Decimal,
    entry_price: Decimal,
    exit_price: Option<Decimal>,
    result: Option<Decimal>,
    fees: Decimal,
    funding: Decimal,
    exit_reason: Option<ExitReason>,
    opened_at: DateTime<Utc>,
    closed_at: Option<DateTime<Utc>>,
    placed_stop_loss: Option<Decimal>,
}

impl Position {
    /// What it came to after its fees and its funding. None while it is
    /// open.
    fn net(&self) -> Option<Decimal> {
        Some(trading::net(self.result?, self.fees, self.funding))
    }

    /// R, in the unit of the price.
    fn risk(&self) -> Option<Decimal> {
        measuring::risk(self.direction, self.entry_price, self.placed_stop_loss?)
    }

    /// What it came to in R.
    fn result_r(&self) -> Option<Decimal> {
        let stop_loss = self.placed_stop_loss?;
        let risked = trading::risked(self.direction, self.quantity, self.entry_price, stop_loss)?;
        Some(self.net()? / risked)
    }
}

/// The positions of a user, by their identifier and by the cycle that
/// opened them.
#[derive(Default)]
struct Positions {
    held: HashMap<i64, Position>,
    opened_by: HashMap<i64, i64>,
}

impl Positions {
    fn opened_by(&self, decision_id: i64) -> Option<&Position> {
        self.held.get(self.opened_by.get(&decision_id)?)
    }
}

/// Scores, as they are counted.
#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    correct: u64,
    incorrect: u64,
    neutral: u64,
    ambiguous: u64,
}

impl Tally {
    fn count(&mut self, outcome: Outcome, ambiguous: bool) {
        match outcome {
            Outcome::Correct => self.correct += 1,
            Outcome::Incorrect => self.incorrect += 1,
            Outcome::Neutral => self.neutral += 1,
        }
        if ambiguous {
            self.ambiguous += 1;
        }
    }

    /// Counts what `row` was scored as, if it is scored.
    fn count_row(&mut self, row: &Row) {
        if let Some(outcome) = row.scored_as {
            self.count(outcome, row.ambiguous == Some(true));
        }
    }

    fn figures(self) -> Scores {
        let scored = self.correct + self.incorrect + self.neutral;
        Scores {
            correct: rate(self.correct, scored),
            incorrect: rate(self.incorrect, scored),
            neutral: rate(self.neutral, scored),
            ambiguous: self.ambiguous,
        }
    }
}

/// The proposals of one kind, as they are counted.
#[derive(Debug, Clone, Copy, Default)]
struct Proposed {
    proposals: u64,
    carried_out: Tally,
    not_carried_out: Tally,
}

/// The proposals of one Strategist, as they are counted.
#[derive(Default)]
struct Strategist {
    decisions: u64,
    unfit: u64,
    scores: Tally,
    kinds: [Proposed; 6],
    settled: u64,
    carried_out: u64,
    causes: BTreeMap<Cause, u64>,
    missed_percent: Vec<Decimal>,
    missed_volatility: Vec<Decimal>,
    held_r: Vec<Decimal>,
    held: u64,
    gave_back: u64,
    against: [(u64, Tally); 3],
    closes: u64,
    closed_early: u64,
    closed_early_r: Vec<Decimal>,
    references: [Tally; 3],
}

/// Whether `stance` is against a position in `direction`.
fn opposes(stance: Stance, direction: Direction) -> bool {
    Agreement::of(stance, direction) == Agreement::Opposed
}

impl Strategist {
    /// Counts `row`, the stance of a Strategist with the action record of
    /// its cycle. A close is early within `early` candles of the timeframe.
    fn count(&mut self, row: &Row, positions: &Positions, early: u32) {
        let (Some(action), Some(situation)) = (row.proposed_action, row.situation) else {
            return;
        };
        if row.no_proposal.is_some() {
            // ACX-002: counted, and in no rate.
            if row.no_proposal == Some(NoProposal::DoesNotFit) {
                self.unfit += 1;
            }
            return;
        }
        let Some(kind) = Kind::of(action, situation) else {
            return;
        };
        self.decisions += 1;
        self.scores.count_row(row);
        let of_kind = &mut self.kinds[kind.place()];
        of_kind.proposals += 1;

        // ACX-006: whether it was carried out. To hold always is.
        let carried_out = if action == Action::Hold {
            Some(true)
        } else {
            row.settled_at.map(|_| row.carried_out == Some(action))
        };
        match carried_out {
            Some(true) => of_kind.carried_out.count_row(row),
            Some(false) => of_kind.not_carried_out.count_row(row),
            None => {}
        }
        if let (Some(carried_out), false) = (carried_out, action == Action::Hold) {
            self.settled += 1;
            if carried_out {
                self.carried_out += 1;
            } else if let Some(cause) = row.cause {
                *self.causes.entry(cause).or_default() += 1;
            }
        }

        let held = row.trade_id.and_then(|trade| positions.held.get(&trade));
        match kind {
            Kind::HoldWithout => self.count_missed(row),
            Kind::HoldWith => {
                if let (Some(position), Some(price)) = (held, row.decision_price) {
                    self.count_held(position, price);
                }
            }
            Kind::Close => {
                if let (Some(position), true) = (held, carried_out == Some(true)) {
                    self.count_close(row, position, early);
                }
            }
            Kind::OpenLong | Kind::OpenShort | Kind::Adjust => {}
        }

        // ACX-008: against the stance that it gave with the proposal.
        if let Some(contrary) = contrary(row, kind, situation) {
            let at = Contrary::ALL.iter().position(|known| *known == contrary);
            let (decisions, scores) = &mut self.against[at.unwrap_or_default()];
            *decisions += 1;
            scores.count_row(row);
        }

        // ACX-012: the references, on the decisions that are scored.
        if let (Some(first_move), Some(ambiguous)) = (row.first_move, row.ambiguous) {
            for (reference, scores) in Reference::ALL.into_iter().zip(&mut self.references) {
                if let Some(leaves) = reference.leaves(row.market_type) {
                    let outcome =
                        scoring::reference(leaves, row.market_type, first_move, ambiguous);
                    // A reference is not told apart by its ambiguous ones.
                    scores.count(outcome, false);
                }
            }
        }
    }

    /// ACX-007: a hold with no position that missed a move.
    fn count_missed(&mut self, row: &Row) {
        if row.scored_as != Some(Outcome::Incorrect) {
            return;
        }
        let distance = match row.first_move {
            Some(FirstMove::Up) => row.furthest_up,
            Some(FirstMove::Down) => row.furthest_down,
            Some(FirstMove::Neither) | None => None,
        };
        let Some(distance) = distance else {
            return;
        };
        if let Some(price) = row.decision_price {
            self.missed_percent.extend(percent(distance, price));
        }
        let volatility = row.volatility.filter(|measure| *measure > Decimal::ZERO);
        self.missed_volatility
            .extend(volatility.map(|measure| distance / measure));
    }

    /// ACX-007: a hold of `position`, decided at `price`.
    fn count_held(&mut self, position: &Position, price: Decimal) {
        // ACX-013: what its user, a safeguard or something outside the
        // service closed tells nothing of the decision to hold it.
        let closed_by_the_team = matches!(
            position.exit_reason,
            Some(ExitReason::StopLoss | ExitReason::TakeProfit | ExitReason::Decision)
        );
        let Some(exit) = position.exit_price.filter(|_| closed_by_the_team) else {
            return;
        };
        let further = measuring::in_favor(position.direction, price, exit);
        self.held += 1;
        if further < Decimal::ZERO {
            self.gave_back += 1;
        }
        self.held_r
            .extend(position.risk().map(|risk| further / risk));
    }

    /// ACX-009: a proposal to close `position` that was carried out.
    fn count_close(&mut self, row: &Row, position: &Position, early: u32) {
        let Some(closed_at) = position
            .closed_at
            .filter(|_| position.exit_reason == Some(ExitReason::Decision))
        else {
            return;
        };
        self.closes += 1;
        let within =
            TimeDelta::seconds(row.timeframe.seconds()) * i32::try_from(early).unwrap_or(i32::MAX);
        if closed_at - position.opened_at <= within {
            self.closed_early += 1;
            self.closed_early_r.extend(position.result_r());
        }
    }

    fn figures(self, role: Role, subject: Subject) -> Line {
        let without: u64 = Kind::ALL
            .iter()
            .zip(&self.kinds)
            .filter(|(kind, _)| !kind.with_position())
            .map(|(_, proposed)| proposed.proposals)
            .sum();
        let with = self.decisions - without;
        let kinds = Kind::ALL.map(|kind| {
            let proposed = self.kinds[kind.place()];
            let of = if kind.with_position() { with } else { without };
            OfKind {
                kind,
                share: rate(proposed.proposals, of),
                carried_out: proposed.carried_out.figures(),
                not_carried_out: proposed.not_carried_out.figures(),
            }
        });
        let (decisions, settled) = (self.decisions, self.settled);
        Line {
            role,
            subject,
            decisions,
            unfit: self.unfit,
            scores: self.scores.figures(),
            kinds,
            carried_out: rate(self.carried_out, settled),
            not_carried_out: self
                .causes
                .into_iter()
                .map(|(cause, proposals)| (cause, rate(proposals, settled)))
                .collect(),
            missed_percent: median(self.missed_percent),
            missed_volatility: median(self.missed_volatility),
            held_r: median(self.held_r),
            gave_back: rate(self.gave_back, self.held),
            against: std::array::from_fn(|at| {
                let (part, scores) = self.against[at];
                Against {
                    contrary: Contrary::ALL[at],
                    share: rate(part, decisions),
                    scores: scores.figures(),
                }
            }),
            closed_early: rate(self.closed_early, self.closes),
            closed_early_r: average(&self.closed_early_r),
            references: std::array::from_fn(|at| {
                (Reference::ALL[at], self.references[at].figures())
            }),
        }
    }
}

/// How the action of `row`, of `kind`, went against the stance that its
/// Strategist gave with it, if it did (ACX-008).
fn contrary(row: &Row, kind: Kind, situation: Situation) -> Option<Contrary> {
    let stance = row.proposed_on?;
    match kind {
        Kind::HoldWithout => {
            // A way that the agent could have gone.
            let named = match stance {
                Stance::Bullish => true,
                Stance::Bearish => row.market_type == MarketType::Futures,
                Stance::Neutral => false,
            };
            // Table 3: the least confidence that the agent acts on.
            let confident = row.stated.zip(row.min_confidence);
            let confident = confident.is_some_and(|(stated, least)| stated >= least);
            (named && confident).then_some(Contrary::HeldBack)
        }
        Kind::OpenLong => opposes(stance, Direction::Long).then_some(Contrary::OpenedAgainst),
        Kind::OpenShort => opposes(stance, Direction::Short).then_some(Contrary::OpenedAgainst),
        Kind::HoldWith => {
            let held = situation.held()?;
            opposes(stance, held).then_some(Contrary::HeldAgainst)
        }
        Kind::Close | Kind::Adjust => None,
    }
}

/// Verdicts, as they are counted.
#[derive(Debug, Clone, Copy, Default)]
struct Verdicts {
    approved: u64,
    reduced: u64,
    rejected: u64,
}

impl Verdicts {
    fn count(&mut self, verdict: Verdict) {
        match verdict {
            Verdict::Approve => self.approved += 1,
            Verdict::ApproveReduced => self.reduced += 1,
            Verdict::Reject => self.rejected += 1,
        }
    }

    fn figures(self, action: Action) -> Reviewed {
        let reviewed = self.approved + self.reduced + self.rejected;
        Reviewed {
            action,
            approved: rate(self.approved, reviewed),
            reduced: rate(self.reduced, reviewed),
            rejected: rate(self.rejected, reviewed),
        }
    }
}

/// The reviews of one Risk Reviewer, as they are counted.
#[derive(Default)]
struct Reviewer {
    reviewed: u64,
    verdicts: Verdicts,
    by_action: [Verdicts; 4],
    by_verdict: [Tally; 3],
    reduction_percent: Vec<Decimal>,
    removed_r: Vec<Decimal>,
    rejected_opens: Tally,
}

impl Reviewer {
    /// Counts `row`, the stance of a Risk Reviewer with the action record
    /// of its cycle.
    fn count(&mut self, row: &Row, positions: &Positions) {
        let (Some(action), Some(verdict)) = (row.proposed_action, row.verdict) else {
            return;
        };
        // What does not fit is not the Risk Reviewer's to approve, and to
        // hold needs no approval.
        let at = REVIEWED.iter().position(|known| *known == action);
        let (Some(at), None) = (at, row.no_proposal) else {
            return;
        };
        self.reviewed += 1;
        self.verdicts.count(verdict);
        self.by_action[at].count(verdict);
        let of_verdict = Verdict::ALL.iter().position(|known| *known == verdict);
        self.by_verdict[of_verdict.unwrap_or_default()].count_row(row);
        let opens = matches!(action, Action::OpenLong | Action::OpenShort);
        if verdict == Verdict::Reject && opens {
            self.rejected_opens.count_row(row);
        }
        if verdict != Verdict::ApproveReduced {
            return;
        }

        // How much of the proposed risk it took off.
        let risk = row.risk_proposed.zip(row.risk_approved);
        if let Some((proposed, approved)) = risk {
            self.reduction_percent
                .extend(percent(proposed - approved, proposed));
        }
        // What the part of the position that it took off would have come
        // to: the result of the position, for that quantity.
        let quantity = row.quantity_proposed.zip(row.quantity_approved);
        let opened = positions.opened_by(row.decision_id);
        if let (Some((proposed, approved)), Some(position)) = (quantity, opened) {
            let removed = proposed - approved;
            if approved > Decimal::ZERO && removed > Decimal::ZERO {
                let result_r = position.result_r();
                self.removed_r
                    .extend(result_r.map(|result| result * removed / approved));
            }
        }
    }

    fn figures(self, role: Role, subject: Subject) -> ReviewLine {
        ReviewLine {
            role,
            subject,
            reviewed: self.reviewed,
            // No action in particular: the proposals to hold are not among
            // them.
            verdicts: self.verdicts.figures(Action::Hold),
            by_action: std::array::from_fn(|at| self.by_action[at].figures(REVIEWED[at])),
            by_verdict: std::array::from_fn(|at| (Verdict::ALL[at], self.by_verdict[at].figures())),
            reduction_percent: median(self.reduction_percent),
            removed_r: average(&self.removed_r),
            rejected_opens: self.rejected_opens.figures(),
        }
    }
}

/// The stances of one analyst, as they are counted.
#[derive(Default)]
struct Analyst {
    by_stance: [Tally; 3],
}

impl Analyst {
    /// Counts `row`, the stance of an analyst with the action record of its
    /// cycle (ACX-011).
    fn count(&mut self, row: &Row) {
        let (Some(action), Some(situation)) = (row.proposed_action, row.situation) else {
            return;
        };
        if row.no_proposal.is_some() {
            return;
        }
        let direction = match Leaves::of(action, situation) {
            Some(Leaves::Long) => Direction::Long,
            Some(Leaves::Short) => Direction::Short,
            Some(Leaves::OutOfLong | Leaves::OutOfShort | Leaves::Flat) | None => return,
        };
        // A role that gave no valid answer has no stance.
        let Some(stance) = row.stance else {
            return;
        };
        let agreement = Agreement::of(stance, direction);
        let at = Agreement::ALL.iter().position(|known| *known == agreement);
        self.by_stance[at.unwrap_or_default()].count_row(row);
    }

    fn figures(self, role: Role, subject: Subject) -> AnalystLine {
        AnalystLine {
            role,
            subject,
            by_stance: std::array::from_fn(|at| (Agreement::ALL[at], self.by_stance[at].figures())),
        }
    }
}

/// The actions of one model in one role, as they are counted.
#[derive(Default)]
struct Counted {
    strategist: Strategist,
    reviewer: Reviewer,
    analyst: Analyst,
}

/// What is measured of the actions that the models of the user `user_id`
/// proposed, reviewed and gave their stances on, as `filter` counts them.
/// `settings` say when a close is early.
pub async fn report(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    by: By,
    settings: &ExperienceSettings,
) -> Result<Report, DbErr> {
    let mut report = report_of(db, user_id, filter, filter.acted(user_id), by, settings).await?;
    report.uncounted = uncounted(db, user_id, filter).await?;
    Ok(report)
}

/// What is measured of the actions of the model `model_id` in the role that
/// `filter` names, for the user `user_id`: the report holds the one line of
/// the model, if it has any action there.
pub async fn of_model(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    model_id: i64,
    settings: &ExperienceSettings,
) -> Result<Report, DbErr> {
    let its_own = experience_score::Column::ProviderModelId.eq(model_id);
    let acted = filter.acted(user_id).filter(its_own);
    report_of(db, user_id, filter, acted, By::Model, settings).await
}

/// The positions of the user `user_id` that `filter` may count an action
/// on, each with the stop-loss that it was opened with.
async fn positions(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
) -> Result<Positions, DbErr> {
    use entry_proposal::Column as Proposal;
    use trade::Column as Trade;

    let opened_with: RelationDef = trade::Entity::belongs_to(entry_proposal::Entity)
        .from(Trade::Id)
        .to(Proposal::TradeId)
        .into();
    let of_trade = |column: Trade| Expr::col((trade::Entity, column));
    let mut held = trade::Entity::owned_by(user_id)
        .filter(of_trade(Trade::Mode).eq(filter.mode))
        .join(JoinType::LeftJoin, opened_with)
        .select_only()
        .column_as(of_trade(Trade::Id), "id")
        .column(Trade::EntryDecisionId)
        .column_as(of_trade(Trade::Direction), "direction")
        .column(Trade::Quantity)
        .column(Trade::EntryPrice)
        .column(Trade::ExitPrice)
        .column(Trade::Result)
        .column(Trade::Fees)
        .column(Trade::Funding)
        .column(Trade::ExitReason)
        .column(Trade::OpenedAt)
        .column(Trade::ClosedAt)
        .column_as(
            Expr::col((entry_proposal::Entity, Proposal::PlacedStopLoss)),
            "placed_stop_loss",
        );
    if let Some(agent) = filter.agent {
        held = held.filter(of_trade(Trade::AgentId).eq(agent));
    }
    let held: Vec<Position> = held
        .order_by_asc(of_trade(Trade::Id))
        .into_model()
        .all(db)
        .await?;
    let mut positions = Positions::default();
    for position in held {
        if let Some(decision) = position.entry_decision_id {
            positions.opened_by.insert(decision, position.id);
        }
        positions.held.insert(position.id, position);
    }
    Ok(positions)
}

/// The report of the stances `acted`, each with the action record of its
/// cycle: see [`Filter::acted`].
async fn report_of(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    acted: Select<experience_score::Entity>,
    by: By,
    settings: &ExperienceSettings,
) -> Result<Report, DbErr> {
    use action_record::Column as Record;
    use experience_score::Column as Score;

    let of_score = |column: Score| Expr::col((experience_score::Entity, column));
    let of_record = |column: Record| Expr::col((action_record::Entity, column));
    let rows: Vec<Row> = acted
        .select_only()
        .column_as(of_score(Score::Role), "role")
        .column_as(of_score(Score::Provider), "provider")
        .column_as(of_score(Score::ProviderModelId), "provider_model_id")
        .column_as(of_score(Score::Stance), "stance")
        .column_as(of_record(Record::DecisionId), "decision_id")
        .column_as(of_record(Record::MarketType), "market_type")
        .column_as(of_record(Record::Timeframe), "timeframe")
        .column_as(of_record(Record::Situation), "situation")
        .column_as(of_record(Record::TradeId), "trade_id")
        .column_as(of_record(Record::DecisionPrice), "decision_price")
        .column_as(of_record(Record::Volatility), "volatility")
        .column_as(of_record(Record::MinConfidence), "min_confidence")
        .column_as(of_record(Record::ProposedAction), "proposed_action")
        .column_as(of_record(Record::Stance), "proposed_on")
        .column_as(of_record(Record::Confidence), "stated")
        .column_as(of_record(Record::NoProposal), "no_proposal")
        .column_as(of_record(Record::Verdict), "verdict")
        .column_as(of_record(Record::RiskProposed), "risk_proposed")
        .column_as(of_record(Record::RiskApproved), "risk_approved")
        .column_as(of_record(Record::QuantityProposed), "quantity_proposed")
        .column_as(of_record(Record::QuantityApproved), "quantity_approved")
        .column_as(of_record(Record::CarriedOut), "carried_out")
        .column_as(of_record(Record::Cause), "cause")
        .column_as(of_record(Record::SettledAt), "settled_at")
        .column_as(of_record(Record::FirstMove), "first_move")
        .column_as(of_record(Record::Ambiguous), "ambiguous")
        .column_as(of_record(Record::FurthestUp), "furthest_up")
        .column_as(of_record(Record::FurthestDown), "furthest_down")
        .column_as(of_record(Record::Outcome), "scored_as")
        .order_by_asc(of_record(Record::Id))
        .into_model()
        .all(db)
        .await?;
    // Nothing is counted on a position where nothing is counted.
    let positions = if rows.is_empty() {
        Positions::default()
    } else {
        positions(db, user_id, filter).await?
    };

    let early = settings.early_close_candles.get();
    // In the order of the roles and of the providers.
    let place = |role: Role, provider: ProviderId| {
        let role = Role::ALL.iter().position(|known| *known == role);
        let provider = ProviderId::ALL.iter().position(|known| *known == provider);
        (role, provider)
    };
    let mut counted: BTreeMap<_, (Key, Counted)> = BTreeMap::new();
    for row in &rows {
        let model = match by {
            By::Model => row.provider_model_id,
            By::Provider => 0,
        };
        let key: Key = (row.role, row.provider, model);
        let (_, of_key) = counted
            .entry((place(row.role, row.provider), model))
            .or_insert_with(|| (key, Counted::default()));
        match row.role {
            Role::Strategist => of_key.strategist.count(row, &positions, early),
            Role::RiskReviewer => of_key.reviewer.count(row, &positions),
            Role::MarketAnalyst | Role::SentimentNewsAnalyst => of_key.analyst.count(row),
        }
    }

    let keys = counted.values().map(|(key, _)| *key);
    let mut subjects = report::subjects(db, by, keys).await?;
    let mut report = Report::default();
    for (key, counted) in counted.into_values() {
        let Some(subject) = subjects.remove(&key) else {
            continue;
        };
        match key.0 {
            role @ Role::Strategist => {
                // One whose every proposal went unanswered has no line.
                let strategist = counted.strategist;
                if strategist.decisions + strategist.unfit > 0 {
                    report.lines.push(strategist.figures(role, subject));
                }
            }
            role @ Role::RiskReviewer => {
                if counted.reviewer.reviewed > 0 {
                    report.reviews.push(counted.reviewer.figures(role, subject));
                }
            }
            role @ (Role::MarketAnalyst | Role::SentimentNewsAnalyst) => {
                let analyst = counted.analyst.figures(role, subject);
                if analyst
                    .by_stance
                    .iter()
                    .any(|(_, scores)| scores.scored() > 0)
                {
                    report.analysts.push(analyst);
                }
            }
        }
    }
    // By name among the models of one provider, as every report is.
    report
        .lines
        .sort_by_key(|line| report::place(line.role, &line.subject));
    report
        .reviews
        .sort_by_key(|line| report::place(line.role, &line.subject));
    report
        .analysts
        .sort_by_key(|line| report::place(line.role, &line.subject));
    Ok(report)
}

/// The cycles of one cause for which they have no valid proposal.
#[derive(FromQueryResult)]
struct Unproposed {
    no_proposal: Option<NoProposal>,
    cycles: i64,
}

/// The positions that one thing closed.
#[derive(FromQueryResult)]
struct Closed {
    exit_reason: Option<ExitReason>,
    positions: i64,
}

/// What is no provider's action among what `filter` counts of the user
/// `user_id` (ACX-002, ACX-013): whatever role, action and situation it
/// names.
async fn uncounted(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
) -> Result<Uncounted, DbErr> {
    use action_record::Column as Record;
    use trade::Column as Trade;

    let unproposed: Vec<Unproposed> = filter
        .cycles(user_id)
        .select_only()
        .column(Record::NoProposal)
        .column_as(Record::Id.count(), "cycles")
        .group_by(Record::NoProposal)
        .into_model()
        .all(db)
        .await?;
    let count = |cycles: i64| u64::try_from(cycles).unwrap_or_default();
    let of_cause = |cause: NoProposal| {
        let cycles = unproposed.iter().find(|of| of.no_proposal == Some(cause));
        cycles.map(|of| (cause, count(of.cycles)))
    };

    // The positions that a cycle with an action record opened: by the time
    // that they closed at, as every report counts trades.
    let opened: RelationDef = action_record::Entity::belongs_to(trade::Entity)
        .from(Record::DecisionId)
        .to(Trade::EntryDecisionId)
        .into();
    let of_trade = |column: Trade| Expr::col((trade::Entity, column));
    let mut closed = filter
        .cycles_of_any_time(user_id)
        .join(JoinType::InnerJoin, opened)
        .filter(of_trade(Trade::UserId).eq(user_id))
        .filter(of_trade(Trade::ClosedAt).is_not_null())
        .filter(of_trade(Trade::ExitReason).is_not_null());
    if let Some(since) = filter.since {
        closed = closed.filter(of_trade(Trade::ClosedAt).gte(since));
    }
    let closed: Vec<Closed> = closed
        .select_only()
        .column_as(of_trade(Trade::ExitReason), "exit_reason")
        .column_as(of_trade(Trade::Id).count(), "positions")
        .group_by(of_trade(Trade::ExitReason))
        .into_model()
        .all(db)
        .await?;
    let closed_by = |reason: ExitReason| {
        let positions = closed.iter().find(|of| of.exit_reason == Some(reason));
        positions.map(|of| (reason, count(of.positions)))
    };

    Ok(Uncounted {
        cycles: unproposed.iter().map(|of| count(of.cycles)).sum(),
        no_proposal: NoProposal::ALL.into_iter().filter_map(of_cause).collect(),
        closed: CLOSED_OTHERWISE.into_iter().filter_map(closed_by).collect(),
    })
}

#[cfg(test)]
pub mod tests {
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};

    use super::{super::scoring::First, *};
    use crate::{
        agents::tests::now,
        db::{
            entity::{
                agent::{self, Mode},
                decision::{self, Status},
                provider_model,
            },
            testing,
        },
        experience::report::tests::{Book, Seeded, TRADED, proposed, seeded},
        prompts, testutil,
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

    /// Scores of `correct`, `incorrect` and `neutral` actions, of which
    /// `ambiguous` were not told by their candles.
    pub fn scores(correct: u64, incorrect: u64, neutral: u64, ambiguous: u64) -> Scores {
        let scored = correct + incorrect + neutral;
        Scores {
            correct: rate(correct, scored),
            incorrect: rate(incorrect, scored),
            neutral: rate(neutral, scored),
            ambiguous,
        }
    }

    const NONE: Scores = Scores {
        correct: Rate { part: 0, of: 0 },
        incorrect: Rate { part: 0, of: 0 },
        neutral: Rate { part: 0, of: 0 },
        ambiguous: 0,
    };

    /// The stance of a model in `role` in the cycle `cycle`, with the action
    /// record of that cycle: `action` was proposed to an agent on Spot 1H
    /// in `situation`, at a price of 100 with a volatility measure of 2,
    /// by a Strategist that was neutral. Nothing became of it yet.
    fn row(role: Role, cycle: i64, action: Action, situation: Situation) -> Row {
        Row {
            role,
            provider: ProviderId::Gpt,
            provider_model_id: 1,
            stance: None,
            decision_id: cycle,
            market_type: MarketType::Spot,
            timeframe: Timeframe::H1,
            situation: Some(situation),
            trade_id: None,
            decision_price: Some(decimal("100")),
            volatility: Some(decimal("2")),
            min_confidence: Some(decimal("0.6")),
            proposed_action: Some(action),
            proposed_on: Some(Stance::Neutral),
            stated: Some(decimal("0.5")),
            no_proposal: None,
            verdict: None,
            risk_proposed: None,
            risk_approved: None,
            quantity_proposed: None,
            quantity_approved: None,
            carried_out: None,
            cause: None,
            settled_at: None,
            first_move: None,
            ambiguous: None,
            furthest_up: None,
            furthest_down: None,
            scored_as: None,
        }
    }

    impl Row {
        /// The Strategist proposed it on `stance`, as sure as `confidence`.
        fn on(mut self, stance: Stance, confidence: &str) -> Self {
            self.proposed_on = Some(stance);
            self.stated = Some(decimal(confidence));
            self
        }

        /// The agent held the position `trade`, and the price stood at
        /// `price`.
        fn holding(mut self, trade: i64, price: &str) -> Self {
            self.trade_id = Some(trade);
            self.decision_price = Some(decimal(price));
            self
        }

        /// It was carried out, or was not for a cause.
        fn became(mut self, carried_out: Result<(), Cause>) -> Self {
            self.carried_out = match carried_out {
                Ok(()) => self.proposed_action,
                Err(_) => Some(Action::Hold),
            };
            self.cause = carried_out.err();
            self.settled_at = Some(now());
            self
        }

        /// The price then went `first`, 3 up and 1 down at the furthest: the
        /// action is scored as the rule scores it.
        fn moved(mut self, first: First) -> Self {
            let (action, situation) = (self.proposed_action.unwrap(), self.situation.unwrap());
            let leaves = Leaves::of(action, situation).unwrap();
            let judged = scoring::judge(leaves, self.market_type, first);
            self.first_move = Some(judged.first_move);
            self.ambiguous = Some(judged.ambiguous);
            self.scored_as = Some(judged.outcome);
            self.furthest_up = Some(decimal("3"));
            self.furthest_down = Some(decimal("1"));
            self
        }

        /// The Risk Reviewer gave `verdict`.
        fn reviewed(mut self, verdict: Verdict) -> Self {
            self.verdict = Some(verdict);
            self
        }

        /// The same cycle, as the model in `role` that gave `stance` has
        /// it.
        fn seen_by(&self, role: Role, stance: Option<Stance>) -> Self {
            Self {
                role,
                stance,
                ..self.clone()
            }
        }
    }

    /// A long position of 1 that the cycle `opened_by` opened at 100 with
    /// its stop-loss at 98, `opened` hours after [`now`]. It closed at
    /// `closed`: after so many hours, at this price, for this reason and
    /// with this result before fees of 0.5 and funding of 0.5.
    fn position(
        id: i64,
        opened_by: i64,
        opened: i64,
        closed: Option<(i64, &str, ExitReason, &str)>,
    ) -> Position {
        Position {
            id,
            entry_decision_id: Some(opened_by),
            direction: Direction::Long,
            quantity: Decimal::ONE,
            entry_price: decimal("100"),
            exit_price: closed.map(|(_, price, _, _)| decimal(price)),
            result: closed.map(|(_, _, _, result)| decimal(result)),
            fees: decimal("0.5"),
            funding: decimal("0.5"),
            exit_reason: closed.map(|(_, _, reason, _)| reason),
            opened_at: now() + TimeDelta::hours(opened),
            closed_at: closed.map(|(hour, _, _, _)| now() + TimeDelta::hours(hour)),
            placed_stop_loss: Some(decimal("98")),
        }
    }

    fn held(positions: impl IntoIterator<Item = Position>) -> Positions {
        let mut held = Positions::default();
        for position in positions {
            if let Some(decision) = position.entry_decision_id {
                held.opened_by.insert(decision, position.id);
            }
            held.held.insert(position.id, position);
        }
        held
    }

    /// The cycles of one agent on Spot 1H, as its Strategist has them. The
    /// number of a cycle is the hour that it decided at.
    ///
    /// | Cycle | Held | Proposed | On | Verdict | Became | The price went |
    /// |---|---|---|---|---|---|---|
    /// | 20 | nothing | open long | bullish 0.8 | approved | position 1 | up |
    /// | 21 | position 1, at 102 | hold | bullish 0.7 | | | neither way |
    /// | 22 | position 1, at 104 | hold | bearish 0.6 | | | down |
    /// | 23 | position 1 | close | bearish 0.7 | approved | closed it at 103 | down |
    /// | 24 | nothing | hold | bullish 0.9 | | | up |
    /// | 25 | nothing | hold | bullish 0.5 | | | neither way |
    /// | 26 | nothing | open long | bearish 0.7 | rejected | nothing | down |
    /// | 27 | nothing | open long | bullish 0.8 | approved with half the risk | position 2 | both ways in one candle |
    /// | 28 | position 2 | close | bullish 0.6 | approved | closed it at 99 | up |
    /// | 29 | nothing | open long | bullish 0.8 | approved | position 3 | not scored yet |
    /// | 30 | nothing | close | | | did not fit | |
    /// | 31 | nothing | nothing: its call failed | | | | |
    /// | 33 | nothing | open long | bullish 0.8 | | not settled yet | |
    fn cycles() -> Vec<Row> {
        use Action::{Close, Hold, OpenLong};
        use Situation::{Long, NoPosition};
        use Stance::{Bearish, Bullish};

        let strategist = Role::Strategist;
        let row = |cycle, action, situation| row(strategist, cycle, action, situation);
        let reduced = Row {
            risk_proposed: Some(decimal("1")),
            risk_approved: Some(decimal("0.5")),
            quantity_proposed: Some(decimal("2")),
            quantity_approved: Some(decimal("1")),
            ..row(27, OpenLong, NoPosition)
        };
        // The cycle held.
        let unfit = Row {
            no_proposal: Some(NoProposal::DoesNotFit),
            carried_out: Some(Hold),
            settled_at: Some(now()),
            ..row(30, Close, NoPosition)
        };
        let failed = Row {
            proposed_action: None,
            proposed_on: None,
            stated: None,
            no_proposal: Some(NoProposal::CallFailed),
            ..row(31, Hold, NoPosition).became(Ok(()))
        };
        vec![
            row(20, OpenLong, NoPosition)
                .on(Bullish, "0.8")
                .reviewed(Verdict::Approve)
                .became(Ok(()))
                .moved(First::Up),
            row(21, Hold, Long)
                .holding(1, "102")
                .on(Bullish, "0.7")
                .became(Ok(()))
                .moved(First::Neither),
            row(22, Hold, Long)
                .holding(1, "104")
                .on(Bearish, "0.6")
                .became(Ok(()))
                .moved(First::Down),
            row(23, Close, Long)
                .holding(1, "103")
                .on(Bearish, "0.7")
                .reviewed(Verdict::Approve)
                .became(Ok(()))
                .moved(First::Down),
            row(24, Hold, NoPosition)
                .on(Bullish, "0.9")
                .became(Ok(()))
                .moved(First::Up),
            // Below the confidence that the agent acts on.
            row(25, Hold, NoPosition)
                .on(Bullish, "0.5")
                .became(Ok(()))
                .moved(First::Neither),
            row(26, OpenLong, NoPosition)
                .on(Bearish, "0.7")
                .reviewed(Verdict::Reject)
                .became(Err(Cause::Rejected))
                .moved(First::Down),
            reduced
                .on(Bullish, "0.8")
                .reviewed(Verdict::ApproveReduced)
                .became(Ok(()))
                .moved(First::Both),
            row(28, Close, Long)
                .holding(2, "99")
                .on(Bullish, "0.6")
                .reviewed(Verdict::Approve)
                .became(Ok(()))
                .moved(First::Up),
            row(29, OpenLong, NoPosition)
                .on(Bullish, "0.8")
                .reviewed(Verdict::Approve)
                .became(Ok(())),
            unfit,
            failed,
            row(33, OpenLong, NoPosition).on(Bullish, "0.8"),
        ]
    }

    /// The positions of those cycles. The first was closed three candles
    /// after its entry, the second one candle after it at a loss of 1R
    /// after fees and funding, and the third by its stop-loss.
    fn positions_of_cycles() -> Positions {
        held([
            position(1, 20, 20, Some((23, "103", ExitReason::Decision, "3"))),
            position(2, 27, 27, Some((28, "99", ExitReason::Decision, "-1"))),
            position(3, 29, 29, Some((30, "98", ExitReason::StopLoss, "-2"))),
        ])
    }

    fn subject() -> Subject {
        Subject::Provider(ProviderId::Gpt)
    }

    /// An action is told apart by what the agent held: to hold is one thing
    /// with a position, and another without one. What does not fit the
    /// situation is no kind (ACX-002).
    #[test]
    fn a_kind_is_an_action_in_a_situation() {
        use Situation::{Long, NoPosition, Short};

        assert_eq!(Kind::of(Action::OpenLong, NoPosition), Some(Kind::OpenLong));
        assert_eq!(
            Kind::of(Action::OpenShort, NoPosition),
            Some(Kind::OpenShort)
        );
        assert_eq!(Kind::of(Action::Hold, NoPosition), Some(Kind::HoldWithout));
        for held in [Long, Short] {
            assert_eq!(Kind::of(Action::Close, held), Some(Kind::Close));
            assert_eq!(Kind::of(Action::Adjust, held), Some(Kind::Adjust));
            assert_eq!(Kind::of(Action::Hold, held), Some(Kind::HoldWith));
            assert_eq!(Kind::of(Action::OpenLong, held), None);
            assert_eq!(Kind::of(Action::OpenShort, held), None);
        }
        assert_eq!(Kind::of(Action::Close, NoPosition), None);
        assert_eq!(Kind::of(Action::Adjust, NoPosition), None);
        // Each is a kind of its own, in the order of a report.
        for (place, kind) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(kind.place(), place);
            assert_eq!(kind.with_position(), place >= 3, "{kind:?}");
        }
        // A kind is one where the rule scores the action, and only there.
        for action in Action::ALL {
            for situation in Situation::ALL {
                assert_eq!(
                    Kind::of(action, situation).is_some(),
                    Leaves::of(action, situation).is_some(),
                    "{action:?} {situation:?}"
                );
                assert_eq!(
                    Kind::of(action, situation).is_some(),
                    situation.fits(action)
                );
            }
        }
    }

    /// Two sets of actions that share none are counted together.
    #[test]
    fn the_scores_of_two_sets_are_counted_together() {
        let both = scores(3, 1, 1, 0).with(&scores(1, 2, 0, 1));
        assert_eq!(both, scores(4, 3, 1, 1));
        assert_eq!(both.scored(), 8);
        assert_eq!(NONE.with(&NONE), NONE);
        assert_eq!(NONE, Scores::default());
        let of_kind = OfKind {
            kind: Kind::OpenLong,
            share: rate(8, 24),
            carried_out: scores(3, 1, 1, 0),
            not_carried_out: scores(1, 2, 0, 1),
        };
        assert_eq!(of_kind.scores(), both);
    }

    /// ACX-006 to ACX-009, ACX-012: what is counted of a Strategist.
    #[test]
    fn the_proposals_of_a_strategist_are_counted() {
        let positions = positions_of_cycles();
        let mut counted = Strategist::default();
        for row in cycles() {
            counted.count(&row, &positions, 2);
        }
        let line = counted.figures(Role::Strategist, subject());

        // ACX-002: what did not fit is counted, and is in no rate. A cycle
        // whose call failed is none of its decisions.
        assert_eq!((line.decisions, line.unfit), (11, 1));
        assert_eq!((line.decisions_without(), line.decisions_with()), (7, 4));
        // ACX-004, ACX-005: nine are scored. The candles did not tell of
        // one, which counts as incorrect (ENX-003).
        assert_eq!(line.scores, scores(3, 5, 1, 1));
        // ACX-006: each action, of the decisions in its situation, apart by
        // whether it was carried out.
        let kind = |kind, share, carried_out, not_carried_out| OfKind {
            kind,
            share,
            carried_out,
            not_carried_out,
        };
        assert_eq!(
            line.kinds,
            [
                // One is not scored yet, and one not settled.
                kind(
                    Kind::OpenLong,
                    rate(5, 7),
                    scores(1, 1, 0, 1),
                    scores(0, 1, 0, 0)
                ),
                kind(Kind::OpenShort, rate(0, 7), NONE, NONE),
                // A hold is always carried out.
                kind(Kind::HoldWithout, rate(2, 7), scores(1, 1, 0, 0), NONE),
                kind(Kind::Close, rate(2, 4), scores(1, 1, 0, 0), NONE),
                kind(Kind::Adjust, rate(0, 4), NONE, NONE),
                kind(Kind::HoldWith, rate(2, 4), scores(0, 1, 1, 0), NONE),
            ]
        );
        // Of the six proposals other than hold that are settled.
        assert_eq!(line.carried_out, rate(5, 6));
        assert_eq!(line.not_carried_out, [(Cause::Rejected, rate(1, 6))]);
        // ACX-007: the hold at cycle 24 missed a move of 3, which is 3% of
        // the price and 1.5 times the volatility measure.
        assert_eq!(line.kind(Kind::HoldWithout).scores().incorrect, rate(1, 2));
        assert_eq!(line.missed_percent, measure("3", 1));
        assert_eq!(line.missed_volatility, measure("1.5", 1));
        // The position closed at 103: 1 above the price at cycle 21, and 1
        // below that at cycle 22. Its R is 2.
        assert_eq!(line.held_r, measure("-0.5", 2));
        assert_eq!(line.gave_back, rate(1, 2));
        // ACX-008: cycle 24 saw a setup and stayed out, cycle 26 opened
        // against its stance and cycle 22 held against it. Cycle 25 was not
        // sure enough to have seen a setup.
        let against = |contrary, scores| Against {
            contrary,
            share: rate(1, 11),
            scores,
        };
        assert_eq!(
            line.against,
            [
                against(Contrary::HeldBack, scores(0, 1, 0, 0)),
                against(Contrary::OpenedAgainst, scores(0, 1, 0, 0)),
                against(Contrary::HeldAgainst, scores(0, 1, 0, 0)),
            ]
        );
        // ACX-009: of the two positions that a proposal to close closed,
        // the second was closed one candle after its entry. It lost 2 after
        // fees and funding, with 2 at risk.
        assert_eq!(line.closed_early, rate(1, 2));
        assert_eq!(line.closed_early_r, measure("-1", 1));
        // ACX-012: on the same nine decisions. Nobody is short on Spot.
        assert_eq!(
            line.references,
            [
                (Reference::NeverHolding, scores(5, 4, 0, 0)),
                (Reference::AlwaysLong, scores(3, 4, 2, 0)),
                (Reference::AlwaysShort, NONE),
            ]
        );

        // A close is early within the candles that the settings say.
        let mut counted = Strategist::default();
        for row in cycles() {
            counted.count(&row, &positions, 3);
        }
        let line = counted.figures(Role::Strategist, subject());
        assert_eq!(line.closed_early, rate(2, 2));
        // The first made 3 and kept 2 of it: 1R. The second lost 1R.
        assert_eq!(line.closed_early_r, measure("0", 2));
    }

    /// ACX-005, ACX-008, ACX-012, ACX-013: on Futures an agent can go either
    /// way, so a hold with no position on a bearish stance is a setup that
    /// was not taken, and always being short is a reference. A position
    /// that its user closed tells nothing of the decision to hold it.
    #[test]
    fn futures_count_the_short_side_too() {
        let on_futures = |row: Row| Row {
            market_type: MarketType::Futures,
            ..row
        };
        let stayed_out = row(Role::Strategist, 1, Action::Hold, Situation::NoPosition);
        let stayed_out = stayed_out.on(Stance::Bearish, "0.7").became(Ok(()));
        let held = row(Role::Strategist, 2, Action::Hold, Situation::Short);
        let held = held
            .holding(4, "100")
            .on(Stance::Bullish, "0.7")
            .became(Ok(()));
        let by_user = Position {
            direction: Direction::Short,
            placed_stop_loss: Some(decimal("102")),
            ..position(4, 1, 0, Some((3, "97", ExitReason::User, "3")))
        };
        let positions = super::tests::held([by_user]);

        let mut counted = Strategist::default();
        counted.count(
            &on_futures(stayed_out.clone()).moved(First::Down),
            &positions,
            2,
        );
        counted.count(&on_futures(held.clone()).moved(First::Up), &positions, 2);
        let line = counted.figures(Role::Strategist, subject());
        assert_eq!(line.decisions, 2);
        // The price went down by 1 at the furthest: a short was there to
        // open.
        assert_eq!(line.kind(Kind::HoldWithout).scores(), scores(0, 1, 0, 0));
        assert_eq!(line.missed_percent, measure("1", 1));
        assert_eq!(line.missed_volatility, measure("0.5", 1));
        let shares: Vec<Rate> = line.against.iter().map(|of| of.share).collect();
        assert_eq!(shares, [rate(1, 2), rate(0, 2), rate(1, 2)]);
        // ACX-013: closed by its user.
        assert_eq!((line.held_r, line.gave_back), (None, rate(0, 0)));
        assert_eq!(
            line.references,
            [
                (Reference::NeverHolding, scores(0, 2, 0, 0)),
                (Reference::AlwaysLong, scores(1, 1, 0, 0)),
                (Reference::AlwaysShort, scores(1, 1, 0, 0)),
            ]
        );

        // On Spot nobody can be short: the same hold is no setup that was
        // not taken, and is correct after a move down.
        let mut counted = Strategist::default();
        counted.count(&stayed_out.moved(First::Down), &positions, 2);
        let line = counted.figures(Role::Strategist, subject());
        assert_eq!(line.against[0].share, rate(0, 1));
        assert_eq!(line.scores, scores(1, 0, 0, 0));
        assert_eq!(line.missed_percent, None);
        assert_eq!(line.references[2], (Reference::AlwaysShort, NONE));
    }

    /// ACX-010: what is counted of a Risk Reviewer. A hold needs no
    /// approval, and what is not settled has no verdict yet.
    #[test]
    fn the_verdicts_of_a_risk_reviewer_are_counted() {
        let positions = positions_of_cycles();
        let mut counted = Reviewer::default();
        for row in cycles() {
            // It is asked of a hold too, and its answer is not counted.
            let verdict = row.verdict.or(row
                .settled_at
                .filter(|_| row.proposed_action == Some(Action::Hold))
                .map(|_| Verdict::Approve));
            let asked = Row {
                verdict,
                ..row.seen_by(Role::RiskReviewer, Some(Stance::Neutral))
            };
            counted.count(&asked, &positions);
        }
        let line = counted.figures(Role::RiskReviewer, subject());
        let verdicts = |action, approved, reduced, rejected| {
            let reviewed = approved + reduced + rejected;
            Reviewed {
                action,
                approved: rate(approved, reviewed),
                reduced: rate(reduced, reviewed),
                rejected: rate(rejected, reviewed),
            }
        };
        assert_eq!(line.reviewed, 6);
        assert_eq!(line.verdicts, verdicts(Action::Hold, 4, 1, 1));
        assert_eq!(
            line.by_action,
            [
                verdicts(Action::OpenLong, 2, 1, 1),
                verdicts(Action::OpenShort, 0, 0, 0),
                verdicts(Action::Close, 2, 0, 0),
                verdicts(Action::Adjust, 0, 0, 0),
            ]
        );
        assert_eq!(
            line.verdicts_on(Action::Close),
            Some(&verdicts(Action::Close, 2, 0, 0))
        );
        assert_eq!(line.verdicts_on(Action::Hold), None);
        // One that it approved is not scored yet.
        assert_eq!(
            line.by_verdict,
            [
                (Verdict::Approve, scores(2, 1, 0, 0)),
                (Verdict::ApproveReduced, scores(0, 1, 0, 1)),
                (Verdict::Reject, scores(0, 1, 0, 0)),
            ]
        );
        // It took off half of the proposed risk, and a quantity of 1 of 2.
        // The position that opened lost 1R, so the part that it took off
        // would have lost as much again.
        assert_eq!(line.reduction_percent, measure("50", 1));
        assert_eq!(line.removed_r, measure("-1", 1));
        assert_eq!(line.opens_rejected(), 1);
        assert_eq!(line.rejected_opens, scores(0, 1, 0, 0));
    }

    /// ACX-011: the actions that leave the agent long or short, by how the
    /// stance of an analyst stood to that direction. A close and a hold
    /// with no position leave it neither.
    #[test]
    fn the_stances_of_an_analyst_are_counted() {
        use Stance::{Bearish, Bullish, Neutral};

        let analyst = Role::MarketAnalyst;
        let cycles = cycles();
        let stood = [
            // An open long.
            (0, Some(Bullish)),
            // A hold of a long position.
            (1, Some(Bearish)),
            // A close.
            (3, Some(Bullish)),
            // A hold with no position.
            (4, Some(Bullish)),
            // An open long that was rejected.
            (6, Some(Neutral)),
            // It gave no valid answer.
            (7, None),
            // What did not fit, and the cycle whose Strategist failed.
            (10, Some(Bullish)),
            (11, Some(Bullish)),
        ];
        let mut counted = Analyst::default();
        for (cycle, stance) in stood {
            counted.count(&cycles[cycle].seen_by(analyst, stance));
        }
        let line = counted.figures(analyst, subject());
        assert_eq!(
            line.by_stance,
            [
                (Agreement::Agreed, scores(1, 0, 0, 0)),
                (Agreement::Opposed, scores(0, 0, 1, 0)),
                (Agreement::Neutral, scores(0, 1, 0, 0)),
            ]
        );
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// The action record of `cycle`, whose team is `team`: its Strategist
    /// proposed `action` to an agent in `situation`, at a price of 100 with
    /// a volatility measure of 2. A hold is settled. Of another action a
    /// test says what became of it.
    fn recorded(
        cycle: &decision::Model,
        team: &[provider_model::Model; 4],
        (market, timeframe, pair): (MarketType, Timeframe, &str),
        (action, situation): (Action, Situation),
        (stance, confidence): (Stance, &str),
    ) -> action_record::ActiveModel {
        let [
            market_analyst,
            sentiment_news_analyst,
            strategist,
            risk_reviewer,
        ] = team;
        let held = action == Action::Hold;
        action_record::ActiveModel {
            user_id: Set(cycle.user_id),
            agent_id: Set(cycle.agent_id),
            decision_id: Set(cycle.id),
            mode: Set(cycle.mode),
            market_type: Set(market),
            timeframe: Set(timeframe),
            pair: Set(pair.to_owned()),
            decided_at: Set(cycle.candle_close_at),
            market_analyst_model_id: Set(Some(market_analyst.id)),
            sentiment_news_analyst_model_id: Set(Some(sentiment_news_analyst.id)),
            strategist_model_id: Set(Some(strategist.id)),
            risk_reviewer_model_id: Set(Some(risk_reviewer.id)),
            situation: Set(Some(situation)),
            trade_id: Set(None),
            decision_price: Set(Some(decimal("100"))),
            volatility: Set(Some(decimal("2"))),
            min_confidence: Set(Some(decimal("0.6"))),
            proposed_action: Set(Some(action)),
            stance: Set(Some(stance)),
            confidence: Set(Some(decimal(confidence))),
            no_proposal: Set(None),
            verdict: Set(None),
            risk_proposed: Set(None),
            risk_approved: Set(None),
            quantity_proposed: Set(None),
            quantity_approved: Set(None),
            risk_guard_passed: Set(None),
            carried_out: Set(held.then_some(Action::Hold)),
            cause: Set(None),
            settled_at: Set(held.then_some(cycle.candle_close_at)),
            first_move: Set(None),
            ambiguous: Set(None),
            furthest_up: Set(None),
            furthest_down: Set(None),
            outcome: Set(None),
            interval: Set(None),
            rule_version: Set(None),
            measured_at: Set(None),
            created_at: Set(cycle.candle_close_at),
            ..Default::default()
        }
    }

    /// `record`, with `verdict` of the Risk Reviewer, was carried out or
    /// was not for a cause.
    fn settled(
        mut record: action_record::ActiveModel,
        verdict: Verdict,
        carried_out: Result<(), Cause>,
    ) -> action_record::ActiveModel {
        let proposed = record.proposed_action.clone().unwrap();
        record.verdict = Set(Some(verdict));
        record.risk_guard_passed = Set(Some(carried_out.is_ok()));
        record.carried_out = Set(match carried_out {
            Ok(()) => proposed,
            Err(_) => Some(Action::Hold),
        });
        record.cause = Set(carried_out.err());
        record.settled_at = Set(Some(record.decided_at.clone().unwrap()));
        record
    }

    /// `record` is scored: the price went `first`, 3 up and 1 down at the
    /// furthest.
    fn scored(mut record: action_record::ActiveModel, first: First) -> action_record::ActiveModel {
        let action = record.proposed_action.clone().unwrap().unwrap();
        let situation = record.situation.clone().unwrap().unwrap();
        let market = record.market_type.clone().unwrap();
        let judged = scoring::judge(Leaves::of(action, situation).unwrap(), market, first);
        let at = record.decided_at.clone().unwrap();
        record.first_move = Set(Some(judged.first_move));
        record.ambiguous = Set(Some(judged.ambiguous));
        record.outcome = Set(Some(judged.outcome));
        record.furthest_up = Set(Some(decimal("3")));
        record.furthest_down = Set(Some(decimal("1")));
        record.interval = Set(Some("1m".to_owned()));
        record.rule_version = Set(Some(scoring::RULE_VERSION));
        record.measured_at = Set(Some(at + TimeDelta::hours(13)));
        record
    }

    /// The position of 1 that `cycle` opened in `direction` at 100 with its
    /// stop-loss 2 away, and that closed `closed` hours after [`now`] at
    /// this price and for this reason, at a loss of 2 before fees and
    /// funding of 0.5 each.
    async fn opened(
        db: &DatabaseConnection,
        cycle: &decision::Model,
        team: &[provider_model::Model; 4],
        (market, timeframe, pair): (MarketType, Timeframe, &str),
        direction: Direction,
        (closed, exit, reason): (i64, &str, ExitReason),
    ) -> trade::Model {
        let position = trade::ActiveModel {
            user_id: Set(cycle.user_id),
            agent_id: Set(cycle.agent_id),
            mode: Set(cycle.mode),
            market_type: Set(market),
            pair: Set(pair.to_owned()),
            quote_asset: Set(Some("USDT".to_owned())),
            direction: Set(direction),
            entry_decision_id: Set(Some(cycle.id)),
            strategist_model_id: Set(None),
            risk_reviewer_model_id: Set(None),
            quantity: Set(Decimal::ONE),
            entry_price: Set(decimal("100")),
            exit_price: Set(Some(decimal(exit))),
            result: Set(Some(decimal("-2"))),
            fees: Set(decimal("0.5")),
            funding: Set(decimal("0.5")),
            exit_reason: Set(Some(reason)),
            opened_at: Set(cycle.candle_close_at),
            closed_at: Set(Some(now() + TimeDelta::hours(closed))),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
        // Its entry proposal tells the stop-loss that it was opened with.
        let [_, _, strategist, reviewer] = team;
        let on = (market, timeframe, pair);
        let mut entry = proposed(cycle, (strategist, reviewer), direction, on);
        entry.trade_id = Set(Some(position.id));
        entry.fill_price = Set(Some(position.entry_price));
        entry.filled_at = Set(Some(position.opened_at));
        entry.placed_stop_loss = Set(Some(decimal(match direction {
            Direction::Long => "98",
            Direction::Short => "102",
        })));
        entry.settled_at = Set(Some(position.opened_at));
        entry.insert(db).await.unwrap();
        position
    }

    /// Records the actions of cycles beside the experience that `seeded`
    /// holds, whose own cycles have no action record. Hours count from
    /// [`now`]. GPT is Strategist, Claude Risk Reviewer and Gemini Market
    /// Analyst. Every price at a decision is 100 unless it says otherwise,
    /// and every volatility measure 2.
    ///
    /// Of Ada's first agent, on paper, on Spot 1H BTCUSDT:
    ///
    /// | Hour | Held | Proposed | On | Verdict | Became | The price went |
    /// |---|---|---|---|---|---|---|
    /// | 20 | nothing | open long | bullish 0.8 | approved | a position, which its stop-loss closed at 98 at hour 22 | up |
    /// | 21 | that position, at 101 | hold | bearish 0.6 | | | down |
    /// | 22 | nothing | hold | bullish 0.9 | | | up |
    /// | 23 | nothing | open long | bearish 0.7 | rejected | nothing | down |
    /// | 24 | nothing | close | | | did not fit | |
    /// | 25 | | nothing: the call failed | | | | |
    /// | 26 | | nothing: the cycle was skipped | | | | |
    ///
    /// The Market Analyst was bullish at hour 20. At hour 27 the agent held
    /// with no position with real funds, which is not scored yet. Ada's
    /// second agent opened a short position on Futures 4H ETHUSDT at hour
    /// 20, on a bearish stance, which she closed herself at hour 21: the
    /// price had gone down. Grace's agent held with no position at hour 20.
    pub async fn seed_actions(seeded: &Seeded) {
        use Action::{Close, Hold, OpenLong, OpenShort};
        use Situation::NoPosition;
        use Stance::{Bearish, Bullish};

        let db = &seeded.state.db;
        let team = &seeded.team;
        let [gemini, _, gpt, claude] = team;
        let version = prompts::in_force(db, MarketType::Spot, Timeframe::H1)
            .await
            .unwrap()[0]
            .id;
        let book = Book { db, version };
        let (analyst, strategist, reviewer) =
            (Role::MarketAnalyst, Role::Strategist, Role::RiskReviewer);
        let (paper, live) = (Mode::Paper, Mode::Live);
        let done = Status::Completed;
        let agent = &seeded.agent;
        let stance = async |cycle: &decision::Model, role, model, said: Stance, on| {
            book.stance(cycle, role, model, Some((said, "0.7")), None, on)
                .await;
        };

        // Hour 20: a long position is opened.
        let first = book.cycle(agent, paper, 20, done, Some(OpenLong)).await;
        stance(&first, analyst, gemini, Bullish, TRADED).await;
        stance(&first, strategist, gpt, Bullish, TRADED).await;
        stance(&first, reviewer, claude, Bullish, TRADED).await;
        let record = recorded(
            &first,
            team,
            TRADED,
            (OpenLong, NoPosition),
            (Bullish, "0.8"),
        );
        let record = settled(record, Verdict::Approve, Ok(()));
        scored(record, First::Up).insert(db).await.unwrap();
        let closed = (22, "98", ExitReason::StopLoss);
        let long = opened(db, &first, team, TRADED, Direction::Long, closed).await;

        // Hour 21: it is held, against the stance of the Strategist.
        let cycle = book.cycle(agent, paper, 21, done, Some(Hold)).await;
        stance(&cycle, strategist, gpt, Bearish, TRADED).await;
        let mut record = recorded(
            &cycle,
            team,
            TRADED,
            (Hold, Situation::Long),
            (Bearish, "0.6"),
        );
        record.trade_id = Set(Some(long.id));
        record.decision_price = Set(Some(decimal("101")));
        scored(record, First::Down).insert(db).await.unwrap();

        // Hour 22: a setup that was seen and not taken.
        let cycle = book.cycle(agent, paper, 22, done, Some(Hold)).await;
        stance(&cycle, strategist, gpt, Bullish, TRADED).await;
        let record = recorded(&cycle, team, TRADED, (Hold, NoPosition), (Bullish, "0.9"));
        scored(record, First::Up).insert(db).await.unwrap();

        // Hour 23: an open against its stance, which is rejected.
        let cycle = book.cycle(agent, paper, 23, done, Some(Hold)).await;
        stance(&cycle, strategist, gpt, Bearish, TRADED).await;
        stance(&cycle, reviewer, claude, Bearish, TRADED).await;
        let record = recorded(
            &cycle,
            team,
            TRADED,
            (OpenLong, NoPosition),
            (Bearish, "0.7"),
        );
        let record = settled(record, Verdict::Reject, Err(Cause::Rejected));
        scored(record, First::Down).insert(db).await.unwrap();

        // Hour 24: a proposal that does not fit what the agent holds.
        let cycle = book.cycle(agent, paper, 24, done, Some(Hold)).await;
        stance(&cycle, strategist, gpt, Bearish, TRADED).await;
        let mut record = recorded(&cycle, team, TRADED, (Close, NoPosition), (Bearish, "0.7"));
        record.no_proposal = Set(Some(NoProposal::DoesNotFit));
        record.carried_out = Set(Some(Hold));
        record.settled_at = Set(Some(cycle.candle_close_at));
        record.insert(db).await.unwrap();

        // Hour 25: the Strategist gives no answer. Hour 26: the cycle is
        // skipped, and nobody is asked.
        let failed = book.cycle(agent, paper, 25, Status::Failed, None).await;
        book.stance(&failed, strategist, gpt, None, None, TRADED)
            .await;
        let skipped = book.cycle(agent, paper, 26, Status::Skipped, None).await;
        for (cycle, cause) in [
            (&failed, NoProposal::CallFailed),
            (&skipped, NoProposal::Skipped),
        ] {
            let mut record = recorded(cycle, team, TRADED, (Hold, NoPosition), (Bullish, "0.5"));
            record.proposed_action = Set(None);
            record.stance = Set(None);
            record.confidence = Set(None);
            record.carried_out = Set(None);
            record.no_proposal = Set(Some(cause));
            record.insert(db).await.unwrap();
        }

        // Hour 27: with real funds.
        let cycle = book.cycle(agent, live, 27, done, Some(Hold)).await;
        stance(&cycle, strategist, gpt, Bullish, TRADED).await;
        recorded(&cycle, team, TRADED, (Hold, NoPosition), (Bullish, "0.5"))
            .insert(db)
            .await
            .unwrap();

        // Ada's second agent, on another market.
        let elsewhere = (MarketType::Futures, Timeframe::H4, "ETHUSDT");
        let second = &seeded.second;
        let cycle = book.cycle(second, paper, 20, done, Some(OpenShort)).await;
        stance(&cycle, strategist, gpt, Bearish, elsewhere).await;
        stance(&cycle, reviewer, claude, Bearish, elsewhere).await;
        let record = recorded(
            &cycle,
            team,
            elsewhere,
            (OpenShort, NoPosition),
            (Bearish, "0.8"),
        );
        let record = settled(record, Verdict::Approve, Ok(()));
        scored(record, First::Down).insert(db).await.unwrap();
        let closed = (21, "97", ExitReason::User);
        opened(db, &cycle, team, elsewhere, Direction::Short, closed).await;

        // Grace's agent: none of it is Ada's.
        let hers = (TRADED.0, TRADED.1, "SOLUSDT");
        let cycle = book
            .cycle(&seeded.graces, paper, 20, done, Some(Hold))
            .await;
        stance(&cycle, strategist, gpt, Bullish, hers).await;
        recorded(&cycle, team, hers, (Hold, NoPosition), (Bullish, "0.5"))
            .insert(db)
            .await
            .unwrap();
    }

    /// The experience of [`seeded`], with what [`seed_actions`] records.
    pub async fn seeded_actions() -> Seeded {
        let seeded = seeded().await;
        seed_actions(&seeded).await;
        seeded
    }

    fn of_agent(agent: &agent::Model) -> Filter {
        Filter {
            agent: Some(agent.id),
            ..Filter::of(Mode::Paper)
        }
    }

    /// ACX-006 to ACX-013: a report counts the actions of each model in
    /// each role from the records, with the positions that they held and
    /// opened, and counts apart what is no provider's action.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_measures_the_actions_of_each_model_in_each_role() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_actions().await;
        let db = &seeded.state.db;
        let settings = &testutil::settings().experience;
        let [gemini, _, gpt, claude] = &seeded.team;
        let of_model = |model: &provider_model::Model| Subject::Model(Box::new(model.clone()));
        let filter = of_agent(&seeded.agent);
        let report = report(db, seeded.ada.id, &filter, By::Model, settings)
            .await
            .unwrap();

        // The Strategist: four decisions, and one proposal that did not
        // fit. The cycles of before action records were kept have none.
        let [line] = report.lines.as_slice() else {
            panic!("one Strategist: {:?}", report.lines);
        };
        assert_eq!(
            (line.role, &line.subject),
            (Role::Strategist, &of_model(gpt))
        );
        assert_eq!((line.decisions, line.unfit), (4, 1));
        assert_eq!(line.scores, scores(1, 3, 0, 0));
        let told: Vec<(Kind, Rate, Scores, Scores)> = line
            .kinds
            .iter()
            .map(|of| (of.kind, of.share, of.carried_out, of.not_carried_out))
            .collect();
        assert_eq!(
            told,
            [
                (
                    Kind::OpenLong,
                    rate(2, 3),
                    scores(1, 0, 0, 0),
                    scores(0, 1, 0, 0)
                ),
                (Kind::OpenShort, rate(0, 3), NONE, NONE),
                (Kind::HoldWithout, rate(1, 3), scores(0, 1, 0, 0), NONE),
                (Kind::Close, rate(0, 1), NONE, NONE),
                (Kind::Adjust, rate(0, 1), NONE, NONE),
                (Kind::HoldWith, rate(1, 1), scores(0, 1, 0, 0), NONE),
            ]
        );
        assert_eq!(line.carried_out, rate(1, 2));
        assert_eq!(line.not_carried_out, [(Cause::Rejected, rate(1, 2))]);
        assert_eq!(line.missed_percent, measure("3", 1));
        assert_eq!(line.missed_volatility, measure("1.5", 1));
        // The position that it held at 101 closed at 98, with an R of 2.
        assert_eq!(line.held_r, measure("-1.5", 1));
        assert_eq!(line.gave_back, rate(1, 1));
        let against: Vec<(Contrary, Rate, Scores)> = line
            .against
            .iter()
            .map(|of| (of.contrary, of.share, of.scores))
            .collect();
        assert_eq!(
            against,
            [
                (Contrary::HeldBack, rate(1, 4), scores(0, 1, 0, 0)),
                (Contrary::OpenedAgainst, rate(1, 4), scores(0, 1, 0, 0)),
                (Contrary::HeldAgainst, rate(1, 4), scores(0, 1, 0, 0)),
            ]
        );
        // No proposal to close closed a position.
        assert_eq!((line.closed_early, line.closed_early_r), (rate(0, 0), None));
        assert_eq!(
            line.references,
            [
                (Reference::NeverHolding, scores(2, 2, 0, 0)),
                (Reference::AlwaysLong, scores(2, 2, 0, 0)),
                (Reference::AlwaysShort, NONE),
            ]
        );

        // ACX-010: the Risk Reviewer gave a verdict on the two proposals to
        // open.
        let [review] = report.reviews.as_slice() else {
            panic!("one Risk Reviewer: {:?}", report.reviews);
        };
        assert_eq!(
            (review.role, &review.subject),
            (Role::RiskReviewer, &of_model(claude))
        );
        assert_eq!(review.reviewed, 2);
        assert_eq!(
            (
                review.verdicts.approved,
                review.verdicts.reduced,
                review.verdicts.rejected
            ),
            (rate(1, 2), rate(0, 2), rate(1, 2))
        );
        let on_opens = review.verdicts_on(Action::OpenLong).unwrap();
        assert_eq!(
            (on_opens.approved, on_opens.rejected),
            (rate(1, 2), rate(1, 2))
        );
        assert_eq!(
            review.by_verdict,
            [
                (Verdict::Approve, scores(1, 0, 0, 0)),
                (Verdict::ApproveReduced, NONE),
                (Verdict::Reject, scores(0, 1, 0, 0)),
            ]
        );
        assert_eq!((review.reduction_percent, review.removed_r), (None, None));
        assert_eq!(review.opens_rejected(), 1);
        assert_eq!(review.rejected_opens, scores(0, 1, 0, 0));

        // ACX-011: the Market Analyst agreed with the open long.
        let [analyst] = report.analysts.as_slice() else {
            panic!("one analyst: {:?}", report.analysts);
        };
        assert_eq!(
            (analyst.role, &analyst.subject),
            (Role::MarketAnalyst, &of_model(gemini))
        );
        assert_eq!(
            analyst.by_stance,
            [
                (Agreement::Agreed, scores(1, 0, 0, 0)),
                (Agreement::Opposed, NONE),
                (Agreement::Neutral, NONE),
            ]
        );

        // ACX-002, ACX-013: of no model.
        assert_eq!(
            report.uncounted,
            Uncounted {
                cycles: 7,
                no_proposal: vec![
                    (NoProposal::CallFailed, 1),
                    (NoProposal::Skipped, 1),
                    (NoProposal::DoesNotFit, 1),
                ],
                closed: vec![(ExitReason::StopLoss, 1)],
            }
        );
    }

    /// ACX-014, DXP-008, ACC-004: a report is of one mode and of one user,
    /// by model or by provider, and is narrowed by agent, role, market,
    /// timeframe, pair, period, action and situation.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_of_actions_is_narrowed_as_its_filter_says() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_actions().await;
        let db = &seeded.state.db;
        let settings = &testutil::settings().experience;
        let [_, _, gpt, _] = &seeded.team;
        let ada = seeded.ada.id;
        let counted = async |user: i64, filter: Filter, by: By| {
            report(db, user, &filter, by, settings).await.unwrap()
        };
        let decisions = |report: &Report| -> Vec<u64> {
            report.lines.iter().map(|line| line.decisions).collect()
        };
        let paper = Filter::of(Mode::Paper);

        // All of Ada's agents: the second opened a short position.
        let all = counted(ada, paper.clone(), By::Model).await;
        assert_eq!(decisions(&all), [5]);
        assert_eq!(all.lines[0].kind(Kind::OpenShort).share, rate(1, 4));
        assert_eq!(all.reviews[0].reviewed, 3);
        // She closed that position herself.
        assert_eq!(all.uncounted.cycles, 8);
        assert_eq!(
            all.uncounted.closed,
            [(ExitReason::StopLoss, 1), (ExitReason::User, 1)]
        );
        // By provider, a line is of the provider.
        let by_provider = counted(ada, paper.clone(), By::Provider).await;
        assert_eq!(decisions(&by_provider), [5]);
        assert_eq!(
            by_provider.lines[0].subject,
            Subject::Provider(ProviderId::Gpt)
        );
        assert_eq!(by_provider.lines[0].scores, all.lines[0].scores);

        // On Futures an agent can be short: the price went down, so that
        // always being short is correct there, and never holding is not.
        let futures = Filter {
            market: Some(MarketType::Futures),
            ..paper.clone()
        };
        let on_futures = counted(ada, futures, By::Model).await;
        assert_eq!(decisions(&on_futures), [1]);
        assert_eq!(on_futures.lines[0].scores, scores(1, 0, 0, 0));
        assert_eq!(
            on_futures.lines[0].references,
            [
                (Reference::NeverHolding, scores(0, 1, 0, 0)),
                (Reference::AlwaysLong, scores(0, 1, 0, 0)),
                (Reference::AlwaysShort, scores(1, 0, 0, 0)),
            ]
        );
        assert_eq!(on_futures.uncounted.cycles, 1);
        assert_eq!(on_futures.uncounted.closed, [(ExitReason::User, 1)]);
        for (filter, counts) in [
            (
                Filter {
                    timeframe: Some(Timeframe::H4),
                    ..paper.clone()
                },
                vec![1],
            ),
            (
                Filter {
                    pair: Some("ETHUSDT".to_owned()),
                    ..paper.clone()
                },
                vec![1],
            ),
            (
                Filter {
                    pair: Some("BTCUSDT".to_owned()),
                    ..paper.clone()
                },
                vec![4],
            ),
            (
                Filter {
                    pair: Some("SOLUSDT".to_owned()),
                    ..paper.clone()
                },
                vec![],
            ),
        ] {
            let narrowed = counted(ada, filter.clone(), By::Model).await;
            assert_eq!(decisions(&narrowed), counts, "{filter:?}");
        }

        // ACX-014: by action and by situation. What is no provider's action
        // has neither, and is counted whatever they are.
        let first = of_agent(&seeded.agent);
        let holds = Filter {
            action: Some(Action::Hold),
            ..first.clone()
        };
        let holds = counted(ada, holds, By::Model).await;
        assert_eq!(decisions(&holds), [2]);
        assert_eq!(holds.lines[0].unfit, 0);
        assert!(holds.reviews.is_empty() && holds.analysts.is_empty());
        assert_eq!(holds.uncounted.cycles, 7);
        let opens = Filter {
            action: Some(Action::OpenLong),
            ..first.clone()
        };
        let opens = counted(ada, opens, By::Model).await;
        assert_eq!(decisions(&opens), [2]);
        assert_eq!(opens.reviews[0].reviewed, 2);
        assert_eq!(opens.analysts.len(), 1);
        let with_long = Filter {
            situation: Some(Situation::Long),
            ..first.clone()
        };
        let with_long = counted(ada, with_long, By::Model).await;
        assert_eq!(decisions(&with_long), [1]);
        assert_eq!(with_long.lines[0].kind(Kind::HoldWith).share, rate(1, 1));
        let without = Filter {
            situation: Some(Situation::NoPosition),
            ..first.clone()
        };
        let without = counted(ada, without, By::Model).await;
        assert_eq!(decisions(&without), [3]);
        // The proposal to close did not fit that situation.
        assert_eq!(without.lines[0].unfit, 1);
        let with_short = Filter {
            situation: Some(Situation::Short),
            ..first.clone()
        };
        assert!(counted(ada, with_short, By::Model).await.lines.is_empty());

        // By role: the lines of that role alone.
        let of_strategist = Filter {
            role: Some(Role::Strategist),
            ..first.clone()
        };
        let of_strategist = counted(ada, of_strategist, By::Model).await;
        assert_eq!(decisions(&of_strategist), [4]);
        assert!(of_strategist.reviews.is_empty() && of_strategist.analysts.is_empty());
        let of_reviewer = Filter {
            role: Some(Role::RiskReviewer),
            ..first.clone()
        };
        let of_reviewer = counted(ada, of_reviewer, By::Model).await;
        assert!(of_reviewer.lines.is_empty());
        assert_eq!(of_reviewer.reviews.len(), 1);

        // By period: a cycle counts by the candle close that it decided
        // at, and a position that no decision closed by when it closed.
        let since = |hour: i64| Filter {
            since: Some(now() + TimeDelta::hours(hour)),
            ..first.clone()
        };
        let later = counted(ada, since(22), By::Model).await;
        assert_eq!(decisions(&later), [2]);
        assert_eq!(later.uncounted.cycles, 5);
        assert_eq!(later.uncounted.closed, [(ExitReason::StopLoss, 1)]);
        let latest = counted(ada, since(23), By::Model).await;
        assert_eq!(decisions(&latest), [1]);
        assert!(latest.uncounted.closed.is_empty());

        // DXP-008: with real funds, one hold that is not scored yet.
        let live = counted(ada, Filter::of(Mode::Live), By::Model).await;
        assert_eq!(decisions(&live), [1]);
        assert_eq!(live.lines[0].scores, NONE);
        assert_eq!(
            live.uncounted,
            Uncounted {
                cycles: 1,
                ..Uncounted::default()
            }
        );

        // ACC-004: Grace has her own, and nothing of Ada's.
        let hers = counted(seeded.grace.id, paper.clone(), By::Model).await;
        assert_eq!(decisions(&hers), [1]);
        assert_eq!(hers.uncounted.cycles, 1);
        let not_hers = counted(seeded.grace.id, first.clone(), By::Model).await;
        assert_eq!(not_hers, Report::default());

        // The line of one model in one role, as a prompt tells it.
        let as_strategist = Filter {
            role: Some(Role::Strategist),
            market: Some(TRADED.0),
            timeframe: Some(TRADED.1),
            ..paper.clone()
        };
        let its_own = of_model(db, ada, &as_strategist, gpt.id, settings)
            .await
            .unwrap();
        assert_eq!(decisions(&its_own), [4]);
        assert_eq!(its_own.uncounted, Uncounted::default());
        let as_reviewer = Filter {
            role: Some(Role::RiskReviewer),
            ..as_strategist.clone()
        };
        let none = of_model(db, ada, &as_reviewer, gpt.id, settings)
            .await
            .unwrap();
        assert_eq!(none, Report::default());
    }
}
