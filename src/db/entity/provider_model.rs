//! Provider model: a catalog entry and its status (CAT-001).
//!
//! Catalog rows are never deleted: a model its provider no longer lists is
//! marked removed (CAT-003).

use sea_orm::entity::prelude::*;

use crate::provider::ProviderId;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "provider_models")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique_key = "provider_model")]
    pub provider: ProviderId,
    /// The identifier the provider gives the model.
    #[sea_orm(unique_key = "provider_model")]
    pub model_id: String,
    pub display_name: String,
    pub status: Status,
    pub structured_output: bool,
    pub live_search: bool,
    /// The context size in tokens, where the provider tells it.
    pub context_tokens: Option<i64>,
    pub first_seen_at: DateTimeUtc,
    pub last_seen_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Status {
    Active,
    Deprecated,
    Removed,
}
