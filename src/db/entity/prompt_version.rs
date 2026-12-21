//! Prompt version: market type, timeframe, role, text and version (PRM-001,
//! PRM-006).
//!
//! A version is never changed. An edit is a new row with the next version.

use sea_orm::entity::prelude::*;

use crate::{exchange::MarketType, provider::Role, scheduler::Timeframe};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "prompt_versions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique_key = "prompt_version")]
    pub market_type: MarketType,
    #[sea_orm(unique_key = "prompt_version")]
    pub timeframe: Timeframe,
    #[sea_orm(unique_key = "prompt_version")]
    pub role: Role,
    #[sea_orm(unique_key = "prompt_version")]
    pub version: i32,
    #[sea_orm(column_type = "Text")]
    pub text: String,
    /// The Administrator who wrote this version (PRM-007).
    pub created_by: Option<i64>,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "created_by", to = "id", on_delete = "SetNull")]
    pub author: BelongsTo<Option<super::user::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}
