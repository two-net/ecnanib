//! Audit event: actor, action and time (SEC-009, ADM-003).
//!
//! The trail belongs to the service, not to a user. When an account is
//! deleted its events stay, and so does the number of their actor: it is
//! all that is left of the account, and names nobody (ACC-007). So the
//! actor is a number and no reference to a user.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "audit_events")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// The user who did it, by the number of their account, whether the
    /// account still exists or not. Null for the service itself.
    pub actor_user_id: Option<i64>,
    pub action: String,
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub details: Option<Json>,
    pub occurred_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
