//! Entry proposal: one proposal to open a position, and what became of it
//! (ENX-001).
//!
//! A cycle whose Strategist proposes to open a position has one. It ends in
//! a position, which it then names with the average fill price and its time,
//! or in the cause for which none opened. Until the records tell which, it
//! is not settled. The rules are in [`crate::experience::entries`].
//!
//! What a proposal that opened no position would have come to is measured
//! once its follow-up window has passed, and kept here with the version of
//! the rule that measured it (ENX-004, ENX-005). What is measured of a
//! position is in [`trade_measurement`](super::trade_measurement).
//!
//! The stop-loss and the take-profit that a position was opened with are
//! those that its proposal holds as placed (SLX-001, TPX-001). Every later
//! move of one is a
//! [`protective_order_change`](super::protective_order_change).

use sea_orm::entity::prelude::*;

use super::trade::Direction;
use crate::{exchange::MarketType, scheduler::Timeframe};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "entry_proposals")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    /// The cycle that the proposal was made in: it has one at most. It links
    /// the proposal to the stances of the four roles (ENX-006).
    #[sea_orm(unique)]
    pub decision_id: i64,
    /// Paper and Live experience stay apart (DXP-008).
    pub mode: super::agent::Mode,
    pub market_type: MarketType,
    pub timeframe: Timeframe,
    pub pair: String,
    pub direction: Direction,
    pub entry_type: EntryType,
    /// The Strategist model that proposed the entry.
    pub strategist_model_id: i64,
    /// The Risk Reviewer model of the cycle: the one that reviewed the
    /// proposal, where the cycle got that far.
    pub risk_reviewer_model_id: i64,
    /// The candle close that the cycle decided at.
    pub decided_at: DateTimeUtc,
    /// The price at the decision.
    pub decision_price: Decimal,
    /// The volatility measure in the snapshot of the cycle (DEC-002): the
    /// average true range of the agent's timeframe, in the unit of the
    /// price. The distance of a stop-loss from its entry is told as a
    /// multiple of it (SLX-001). Null where the snapshot held none, and for
    /// a proposal from before it was recorded.
    pub volatility: Option<Decimal>,
    // As the Strategist wrote them. A market entry has no price of its own.
    pub proposed_entry: Option<Decimal>,
    pub proposed_stop_loss: Decimal,
    pub proposed_take_profit: Decimal,
    // As the entry order carried them, on the steps of the pair. Null where
    // no order was placed, and of the entry where it was at the market.
    pub placed_entry: Option<Decimal>,
    pub placed_stop_loss: Option<Decimal>,
    pub placed_take_profit: Option<Decimal>,
    /// The position that the entry opened. Null where it opened none.
    #[sea_orm(unique)]
    pub trade_id: Option<i64>,
    /// The average price that the entry was filled at, and when.
    pub fill_price: Option<Decimal>,
    pub filled_at: Option<DateTimeUtc>,
    /// Why no position opened. Null where one did, and until the proposal
    /// is settled.
    pub cause: Option<Cause>,
    /// Of a proposal that the Risk Guard refused: whether a rule that is
    /// checked on its stop-loss was among those that it broke (SLX-008).
    /// Null for every other proposal, and for one from before it was
    /// recorded.
    pub stop_loss_refused: Option<bool>,
    /// When the records told what became of the proposal. Null until then.
    pub settled_at: Option<DateTimeUtc>,
    // What a proposal that opened no position would have come to, had it
    // been entered as proposed: hypothetical, wherever it is shown
    // (ENX-004). Null where a position opened, and until it is measured.
    /// Which of its take-profit and its stop-loss the price reached first
    /// in the follow-up window. Null also where the levels of the proposal
    /// do not stand on their sides of its entry: then nothing is judged.
    pub first_reached: Option<Reached>,
    /// Whether one candle reached both, so that the stop-loss was counted
    /// as first (ENX-003).
    pub ambiguous: Option<bool>,
    /// How far the price moved in the proposed direction from the proposed
    /// entry, in the unit of the price. 0 if it never did.
    pub moved_in_favor: Option<Decimal>,
    /// The result for each unit of the base asset, in the quote asset, after
    /// the fees, the slippage and the funding that Paper mode assumes
    /// (EXC-011). A position that neither level closed is valued at the last
    /// price of the window.
    pub hypothetical_result: Option<Decimal>,
    /// The candles that it was measured from, as the interface writes them:
    /// `1m`.
    pub interval: Option<String>,
    /// The version of the rule that measured it.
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
        relation_enum = "StrategistModel",
        from = "strategist_model_id",
        to = "id"
    )]
    pub strategist_model: BelongsTo<super::provider_model::Entity>,
    #[sea_orm(
        belongs_to,
        relation_enum = "RiskReviewerModel",
        from = "risk_reviewer_model_id",
        to = "id"
    )]
    pub risk_reviewer_model: BelongsTo<super::provider_model::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// How a position is entered (DEC-007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum EntryType {
    Market,
    Limit,
}

impl EntryType {
    pub const ALL: [Self; 2] = [Self::Market, Self::Limit];

    /// The entry type as the database and an address write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::Limit => "limit",
        }
    }

    /// The entry type as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Limit => "Limit",
        }
    }
}

/// Why a proposal to open a position opened none (ENX-001).
///
/// The first five are the causes that ENX-001 names. The other two are what
/// else the service does with a proposal: neither says anything of the price
/// that followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Cause {
    /// The Risk Reviewer rejected it (DEC-008).
    Rejected,
    /// The Risk Guard refused it (RSK-002).
    RiskGuard,
    /// The price left the decision price too far for a market entry
    /// (RSK-007).
    PriceMoved,
    /// Its limit entry rested for its candle and was not filled.
    NotFilled,
    /// The cycle failed or missed its deadline after the proposal (DEC-010,
    /// DEC-011).
    CycleFailed,
    /// It could not be carried out as it stood: a level on the wrong side of
    /// its entry, or a position that the agent held already.
    Unfit,
    /// Its order was not placed, or came to nothing: the exchange could not
    /// be asked or declined it, the records were not reconciled, or the
    /// agent no longer ran.
    NotPlaced,
}

impl Cause {
    /// Every cause, in the order a report shows them.
    pub const ALL: [Self; 7] = [
        Self::Rejected,
        Self::RiskGuard,
        Self::PriceMoved,
        Self::NotFilled,
        Self::CycleFailed,
        Self::Unfit,
        Self::NotPlaced,
    ];

    /// The cause as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Rejected => "Rejected by the Risk Reviewer",
            Self::RiskGuard => "Refused by the Risk Guard",
            Self::PriceMoved => "Abandoned: the price had moved",
            Self::NotFilled => "Limit entry not filled",
            Self::CycleFailed => "Cycle failed or missed its deadline",
            Self::Unfit => "Could not be carried out",
            Self::NotPlaced => "Order not placed",
        }
    }

    /// The proposals that opened no position for the cause, as a sentence
    /// begins with them.
    pub fn those(self) -> &'static str {
        match self {
            Self::Rejected => "Proposals that the Risk Reviewer rejected",
            Self::RiskGuard => "Proposals that the Risk Guard refused",
            Self::PriceMoved => "Market entries that were abandoned because the price had moved",
            Self::NotFilled => "Limit entries that were not filled",
            Self::CycleFailed => "Proposals whose cycle failed or missed its deadline",
            Self::Unfit => "Proposals that could not be carried out as they stood",
            Self::NotPlaced => "Proposals whose order was not placed",
        }
    }
}

/// Which of the take-profit and the stop-loss of a proposal the price
/// reached first in its follow-up window (ENX-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Reached {
    TakeProfit,
    StopLoss,
    /// The window passed before either.
    Neither,
}
