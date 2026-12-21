//! What one provider was asked and what it answered in a decision cycle
//! (DEC-013, LOG-006).
//!
//! High volume: removed after `retention.provider_outputs_days` (DB-005). The
//! stance, the confidence and the prompt version stay in
//! [`experience_score`](super::experience_score).

use sea_orm::entity::prelude::*;

use crate::provider::Role;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "provider_outputs")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub decision_id: i64,
    pub role: Role,
    /// The prompt as it was sent.
    #[sea_orm(column_type = "Text")]
    pub prompt: String,
    /// The structured output (DEC-004). Null if the provider gave none.
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub output: Option<Json>,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "decision_id", to = "id", on_delete = "Cascade")]
    pub decision: BelongsTo<super::decision::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
