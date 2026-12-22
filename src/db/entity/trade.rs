//! Trade: a position from entry to exit, with its result, fees, funding and
//! attribution (TXP-001).

use sea_orm::entity::prelude::*;

use crate::exchange::MarketType;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "trades")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    pub mode: super::agent::Mode,
    pub market_type: MarketType,
    pub pair: String,
    /// The asset that the pair is priced in, such as `USDT`: what the
    /// result, the fees and the funding are amounts of. Null for a trade
    /// that was opened before the service recorded it.
    pub quote_asset: Option<String>,
    pub direction: Direction,
    /// The cycle that opened the position. It links the trade to the
    /// analysts' stances at entry.
    pub entry_decision_id: Option<i64>,
    /// The Strategist model that proposed the trade.
    pub strategist_model_id: Option<i64>,
    /// The Risk Reviewer model that approved it.
    pub risk_reviewer_model_id: Option<i64>,
    pub quantity: Decimal,
    pub entry_price: Decimal,
    pub exit_price: Option<Decimal>,
    /// The result of the closed trade before fees and funding, in the
    /// pair's quote asset.
    pub result: Option<Decimal>,
    pub fees: Decimal,
    /// Funding paid (positive) or received (negative) on Futures.
    pub funding: Decimal,
    /// The stop-loss and the take-profit in force. Their orders rest on the
    /// exchange (RSK-004): if one is gone, it is placed again at this price.
    pub stop_loss: Option<Decimal>,
    pub take_profit: Option<Decimal>,
    /// What the exchange holds as the margin of the position, and where it
    /// would liquidate it. Null on Spot, in Paper mode and until read.
    pub margin: Option<Decimal>,
    pub liquidation_price: Option<Decimal>,
    /// What closed the position, or what ordered it closed while the order
    /// is on its way. Null while it is open and nothing closes it.
    pub exit_reason: Option<ExitReason>,
    pub opened_at: DateTimeUtc,
    pub closed_at: Option<DateTimeUtc>,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "entry_decision_id", to = "id")]
    pub entry_decision: BelongsTo<Option<super::decision::Entity>>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Direction {
    Long,
    Short,
}

impl Direction {
    /// The direction as a person reads it, in a sentence.
    pub fn word(self) -> &'static str {
        match self {
            Self::Long => "long",
            Self::Short => "short",
        }
    }

    /// The side of the order that opens a position of this direction. The
    /// other side closes it.
    pub fn entry_side(self) -> super::order::Side {
        match self {
            Self::Long => super::order::Side::Buy,
            Self::Short => super::order::Side::Sell,
        }
    }
}

/// What closed a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum ExitReason {
    StopLoss,
    TakeProfit,
    /// A decision cycle closed it.
    Decision,
    /// Its user closed it in the interface (AGT-008).
    User,
    /// The service closed it because no stop-loss could be placed in time
    /// (RSK-004).
    Safeguard,
    /// Something other than the service closed it, such as its user on the
    /// exchange itself (EXC-008). It tells nothing about the team that
    /// opened it.
    External,
}

impl ExitReason {
    /// The reason as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::StopLoss => "Stop-loss",
            Self::TakeProfit => "Take-profit",
            Self::Decision => "Closed by a decision",
            Self::User => "Closed by you",
            Self::Safeguard => "Closed for lack of a stop-loss",
            Self::External => "Closed outside Ecnanib",
        }
    }
}
