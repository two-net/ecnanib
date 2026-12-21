//! AI call: one call to a provider (COST-001).
//!
//! Token counts and the unit prices applied are in
//! [`ai_call_token`](super::ai_call_token).
//!
//! High volume: after `retention.ai_calls_days` a call is summarized into
//! [`ai_call_summary`](super::ai_call_summary) and removed (DB-005).

use sea_orm::entity::prelude::*;

use crate::provider::{ProviderId, Role};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_calls")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: Option<i64>,
    /// The cycle the call belongs to, if any.
    pub decision_id: Option<i64>,
    pub purpose: Purpose,
    pub role: Option<Role>,
    pub provider: ProviderId,
    pub provider_model_id: Option<i64>,
    /// In US dollars, from the prices in force at the time of the call
    /// (COST-002). Null means unknown, never zero (COST-003).
    pub cost: Option<Decimal>,
    pub outcome: Outcome,
    pub called_at: DateTimeUtc,
    pub response_ms: i32,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<Option<super::agent::Entity>>,
    #[sea_orm(belongs_to, from = "decision_id", to = "id")]
    pub decision: BelongsTo<Option<super::decision::Entity>>,
    #[sea_orm(belongs_to, from = "provider_model_id", to = "id")]
    pub provider_model: BelongsTo<Option<super::provider_model::Entity>>,
    #[sea_orm(has_many)]
    pub tokens: HasMany<super::ai_call_token::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Purpose {
    Decision,
    PostTradeReview,
    Validation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    /// The output did not follow the structured format (DEC-004).
    InvalidOutput,
    TimedOut,
    Failed,
}
