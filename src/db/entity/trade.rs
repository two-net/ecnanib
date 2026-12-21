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
