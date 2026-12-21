//! Audit event: actor, action and time (SEC-009, ADM-003).
//!
//! The trail belongs to the service, not to a user. When an account is
//! deleted its events stay, without their actor (ACC-007).

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "audit_events")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// Null for the service itself, and for a deleted account.
    pub actor_user_id: Option<i64>,
    pub action: String,
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub details: Option<Json>,
    pub occurred_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "actor_user_id", to = "id", on_delete = "SetNull")]
    pub actor: BelongsTo<Option<super::user::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}
