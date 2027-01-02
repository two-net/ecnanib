//! Action record: the action of one decision cycle, whether it was carried
//! out, and what the price did next (ACX-001 to ACX-005).
//!
//! Every cycle has one, written with its decision record. It is filled in as
//! the cycle goes: what the cycle decided on, once it has read it, what the
//! Strategist proposed, once it has answered, and what became of the
//! proposal, once the records tell. Until they do, it is not settled. The
//! rules are in [`crate::experience::actions`].
//!
//! A cycle whose Strategist returned no valid proposal holds why, and counts
//! in no rate (ACX-002).
//!
//! What the price did after the decision is classified once the evaluation
//! horizon has passed, and the proposed action is scored against it. Both are
//! kept here with the version of the rule that made them, and none of the
//! candles that they came from (ENX-005, DB-005). The prices of a proposal
//! are judged elsewhere: in its [`entry_proposal`](super::entry_proposal) and
//! in the [`trade_measurement`](super::trade_measurement) of its position.

use sea_orm::entity::prelude::*;

use super::{
    decision::Action,
    entry_proposal::Cause,
    experience_score::{Outcome, Stance},
    trade::Direction,
};
use crate::{exchange::MarketType, scheduler::Timeframe};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "action_records")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    /// The cycle: it has one action record. It links the record to the
    /// stances of the four roles.
    #[sea_orm(unique)]
    pub decision_id: i64,
    /// Paper and Live experience stay apart (DXP-008).
    pub mode: super::agent::Mode,
    pub market_type: MarketType,
    pub timeframe: Timeframe,
    pub pair: String,
    /// The candle close that the cycle decided at.
    pub decided_at: DateTimeUtc,
    // What the cycle decided on. Null until it has read it, and of a cycle
    // that ended before.
    /// The model in each role when the cycle ran.
    pub market_analyst_model_id: Option<i64>,
    pub sentiment_news_analyst_model_id: Option<i64>,
    pub strategist_model_id: Option<i64>,
    pub risk_reviewer_model_id: Option<i64>,
    /// What the agent held.
    pub situation: Option<Situation>,
    /// The position that it held. Null where it held none.
    pub trade_id: Option<i64>,
    /// The price at the decision.
    pub decision_price: Option<Decimal>,
    /// The volatility measure in the snapshot of the cycle (DEC-002): the
    /// average true range of the agent's timeframe, in the unit of the
    /// price. A decisive move is a multiple of it (ACX-003). Null also where
    /// the snapshot held none: then nothing is classified.
    pub volatility: Option<Decimal>,
    /// The least confidence of the Strategist that the agent acted on when
    /// the cycle ran, from 0 to 1. It tells a setup that the Strategist saw
    /// and did not take (ACX-008).
    pub min_confidence: Option<Decimal>,
    // What the Strategist proposed, as it wrote it. Null until it has
    // answered, and where it gave no valid answer.
    pub proposed_action: Option<Action>,
    pub stance: Option<Stance>,
    /// From 0 to 1.
    pub confidence: Option<Decimal>,
    /// Why the cycle has no valid proposal (ACX-002). Null where it has one,
    /// and until the record is settled. A proposal that did not fit the
    /// situation stays on record beside it, and is no valid one.
    pub no_proposal: Option<NoProposal>,
    // What became of the proposal. Null until the record is settled.
    /// The Risk Reviewer's verdict. Null where it gave none.
    pub verdict: Option<Verdict>,
    /// The risk per trade that the position was sized with as proposed, and
    /// as the Risk Reviewer approved it, as percentages: 2 is 2%. Null of
    /// anything but a proposal to open a position that was sized.
    pub risk_proposed: Option<Decimal>,
    pub risk_approved: Option<Decimal>,
    /// The quantity of the position at each of the two, in the base asset.
    /// What the Risk Reviewer removed of a position is told by them
    /// (ACX-010).
    pub quantity_proposed: Option<Decimal>,
    pub quantity_approved: Option<Decimal>,
    /// Whether the Risk Guard passed what was proposed (RSK-002). Null where
    /// it was not asked. Its result in full is on the decision record.
    pub risk_guard_passed: Option<bool>,
    /// The action that was carried out: the one proposed, or a hold.
    pub carried_out: Option<Action>,
    /// Why a proposal other than hold was not carried out, as an entry
    /// proposal names the causes (ENX-001). Null where it was, of a hold,
    /// and of a cycle without a valid proposal.
    pub cause: Option<Cause>,
    /// When the records told what became of the proposal. Null until then.
    pub settled_at: Option<DateTimeUtc>,
    // What the price did over the evaluation horizon, from the price at the
    // decision (ACX-003). Null until the record is measured, of a cycle
    // without a valid proposal, and where there is no volatility measure to
    // tell a decisive move by.
    /// Which decisive move came first.
    pub first_move: Option<FirstMove>,
    /// Whether one candle reached both, so that the move that scores the
    /// proposed action lower was counted as first (ENX-003).
    pub ambiguous: Option<bool>,
    /// The furthest that the price went above the price at the decision in
    /// the horizon, and below it, in the unit of the price. 0 if it never
    /// did.
    pub furthest_up: Option<Decimal>,
    pub furthest_down: Option<Decimal>,
    /// What the proposed action is scored as (ACX-004, ACX-005).
    pub outcome: Option<Outcome>,
    /// The candles that it was measured from, as the interface writes them:
    /// `1m`.
    pub interval: Option<String>,
    /// The version of the rule that classified and scored it.
    pub rule_version: Option<i32>,
    pub measured_at: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "decision_id", to = "id")]
    pub decision: BelongsTo<super::decision::Entity>,
    #[sea_orm(belongs_to, from = "trade_id", to = "id")]
    pub trade: BelongsTo<Option<super::trade::Entity>>,
    #[sea_orm(
        belongs_to,
        relation_enum = "MarketAnalystModel",
        from = "market_analyst_model_id",
        to = "id"
    )]
    pub market_analyst_model: BelongsTo<Option<super::provider_model::Entity>>,
    #[sea_orm(
        belongs_to,
        relation_enum = "SentimentNewsAnalystModel",
        from = "sentiment_news_analyst_model_id",
        to = "id"
    )]
    pub sentiment_news_analyst_model: BelongsTo<Option<super::provider_model::Entity>>,
    #[sea_orm(
        belongs_to,
        relation_enum = "StrategistModel",
        from = "strategist_model_id",
        to = "id"
    )]
    pub strategist_model: BelongsTo<Option<super::provider_model::Entity>>,
    #[sea_orm(
        belongs_to,
        relation_enum = "RiskReviewerModel",
        from = "risk_reviewer_model_id",
        to = "id"
    )]
    pub risk_reviewer_model: BelongsTo<Option<super::provider_model::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}

/// What an agent holds when a decision is made. It holds one position at
/// most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Situation {
    NoPosition,
    Long,
    Short,
}

impl Situation {
    pub const ALL: [Self; 3] = [Self::NoPosition, Self::Long, Self::Short];

    /// The situation of an agent that holds a position in `held`, or none.
    pub fn of(held: Option<Direction>) -> Self {
        match held {
            None => Self::NoPosition,
            Some(Direction::Long) => Self::Long,
            Some(Direction::Short) => Self::Short,
        }
    }

    /// The direction of the position that is held. None where none is.
    pub fn held(self) -> Option<Direction> {
        match self {
            Self::NoPosition => None,
            Self::Long => Some(Direction::Long),
            Self::Short => Some(Direction::Short),
        }
    }

    /// The situation as the database and an address write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::NoPosition => "no_position",
            Self::Long => "long",
            Self::Short => "short",
        }
    }

    /// The situation as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::NoPosition => "No position",
            Self::Long => "Long position",
            Self::Short => "Short position",
        }
    }

    /// Whether a proposal of `action` fits the situation: to open with no
    /// position, to close or to adjust with one, and to hold with either. One
    /// that does not is no valid proposal (ACX-002).
    pub fn fits(self, action: Action) -> bool {
        match action {
            Action::OpenLong | Action::OpenShort => self == Self::NoPosition,
            Action::Close | Action::Adjust => self != Self::NoPosition,
            Action::Hold => true,
        }
    }
}

/// Why a cycle has no valid proposal of its Strategist (ACX-002).
///
/// The first four are the causes that ACX-002 names. The last is what else
/// ends a cycle before its Strategist has answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum NoProposal {
    /// A role gave no usable answer (DEC-011).
    CallFailed,
    /// The cycle missed its deadline (DEC-010).
    Deadline,
    /// The cycle before it was still running (DEC-012).
    Skipped,
    /// The Strategist proposed to open while the agent held a position, or
    /// to close or to adjust while it held none.
    DoesNotFit,
    /// The cycle broke off for a reason of the service: the exchange could
    /// not be read, a role had no usable model, prompt or key, an AI budget
    /// was used up, or the service stopped or failed.
    BrokeOff,
}

impl NoProposal {
    /// Every cause, in the order a report shows them.
    pub const ALL: [Self; 5] = [
        Self::CallFailed,
        Self::Deadline,
        Self::Skipped,
        Self::DoesNotFit,
        Self::BrokeOff,
    ];

    /// The cause as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::CallFailed => "A call failed",
            Self::Deadline => "Missed its deadline",
            Self::Skipped => "Skipped",
            Self::DoesNotFit => "Did not fit the situation",
            Self::BrokeOff => "Broke off",
        }
    }
}

/// The Risk Reviewer's answer to a proposal (DEC-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Verdict {
    Approve,
    ApproveReduced,
    Reject,
}

impl Verdict {
    /// Every verdict, in the order a report shows them.
    pub const ALL: [Self; 3] = [Self::Approve, Self::ApproveReduced, Self::Reject];

    /// The verdict as the database and an answer write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::ApproveReduced => "approve_reduced",
            Self::Reject => "reject",
        }
    }

    /// The verdict that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|verdict| verdict.slug() == slug)
    }

    /// The verdict as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Approve => "Approved",
            Self::ApproveReduced => "Approved with reduced risk",
            Self::Reject => "Rejected",
        }
    }
}

/// Which decisive move of the price came first after a decision (ACX-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum FirstMove {
    Up,
    Down,
    /// The evaluation horizon passed before either.
    Neither,
}
