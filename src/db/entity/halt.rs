//! Halt: one change of the service-wide halt of new positions (RSK-008).
//!
//! Every halt and every resume adds a row, and none is changed or removed.
//! The last row tells whether new positions are halted now.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "halts")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// Whether new positions are halted from this row on, or opened again.
    pub halted: bool,
    /// The Administrator who did it. Null for a deleted account.
    pub actor_user_id: Option<i64>,
    /// Why new positions are halted, for the users. Null if none was given,
    /// and for a resume.
    #[sea_orm(column_type = "Text", nullable)]
    pub reason: Option<String>,
    pub changed_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "actor_user_id", to = "id", on_delete = "SetNull")]
    pub actor: BelongsTo<Option<super::user::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}
