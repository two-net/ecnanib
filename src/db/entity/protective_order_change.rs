//! Protective order change: one change of the stop-loss or of the
//! take-profit of a position (SLX-001, TPX-001).
//!
//! A position is opened with the levels that its entry order carried: they
//! are in its [`entry_proposal`](super::entry_proposal). Every later move of
//! one of them is one row here: the old and the new price, the time, the
//! cause, and the models that proposed and approved the move (SLX-002). The
//! level in force is on the [`trade`](super::trade). `orders` writes a
//! change with the level that it moves, in one transaction.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "protective_order_changes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    /// The position whose level was moved.
    pub trade_id: i64,
    pub level: Level,
    /// The price that the level stood at. Null where the position had none.
    pub old_price: Option<Decimal>,
    pub new_price: Decimal,
    pub cause: Cause,
    /// The cycle that decided the move. Null where no cycle did.
    pub decision_id: Option<i64>,
    /// The Strategist model that proposed the move, and the Risk Reviewer
    /// model that approved it (SLX-002). Null where no cycle decided it, and
    /// where its calls are no longer on record.
    pub strategist_model_id: Option<i64>,
    pub risk_reviewer_model_id: Option<i64>,
    pub changed_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "trade_id", to = "id")]
    pub trade: BelongsTo<super::trade::Entity>,
    #[sea_orm(belongs_to, from = "decision_id", to = "id")]
    pub decision: BelongsTo<Option<super::decision::Entity>>,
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

/// Which of the two protective levels of a position a change moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Level {
    StopLoss,
    TakeProfit,
}

/// Why a protective level was moved (SLX-001).
///
/// One thing moves a level: a decision cycle whose Strategist proposed to
/// adjust the protective orders, which the Risk Reviewer approved and the
/// Risk Guard passed (DEC-007). A protective order that is gone is placed
/// again at the price that it had, which is no change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Cause {
    /// A decision of the agent.
    Decision,
}
