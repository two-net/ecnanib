//! The market snapshot of a decision record (DEC-002).
//!
//! High volume: removed after `retention.snapshots_days` (DB-005).

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "snapshots")]
pub struct Model {
    /// A decision has at most one snapshot.
    #[sea_orm(primary_key, auto_increment = false)]
    pub decision_id: i64,
    pub user_id: i64,
    #[sea_orm(column_type = "JsonBinary")]
    pub content: Json,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "decision_id", to = "id", on_delete = "Cascade")]
    pub decision: BelongsTo<super::decision::Entity>,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
