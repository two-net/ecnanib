//! What remains of the AI calls of one UTC day after their retention period
//! (DB-005), so that lifetime cost stays exact (COST-004).
//!
//! The retention job writes one row for each combination of the columns up
//! to `mode`, in the transaction that removes the calls.

use sea_orm::entity::prelude::*;

use crate::provider::{ProviderId, Role};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_call_summaries")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: Option<i64>,
    /// The UTC day of the calls.
    pub day: Date,
    pub purpose: super::ai_call::Purpose,
    pub role: Option<Role>,
    pub provider: ProviderId,
    pub provider_model_id: Option<i64>,
    /// The mode of the cycles that the calls belong to, so that what an
    /// agent spent on paper and with real funds stays apart (COST-005,
    /// DXP-008). Null for calls that belong to no cycle.
    pub mode: Option<super::agent::Mode>,
    pub calls: i64,
    /// How many of the calls had no known cost. `cost` leaves them out, so a
    /// report must not show it as complete (COST-003).
    pub unpriced_calls: i64,
    /// Tokens of every type together.
    pub tokens: i64,
    /// The cost of the priced calls, in US dollars. Null if none was priced.
    pub cost: Option<Decimal>,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<Option<super::agent::Entity>>,
    #[sea_orm(belongs_to, from = "provider_model_id", to = "id")]
    pub provider_model: BelongsTo<Option<super::provider_model::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}
