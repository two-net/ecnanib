//! Model price: the price of one token type of a model, with its effective
//! date (CAT-004).
//!
//! A price change is a new row. The price in force at a time is the row with
//! the latest `effective_from` that is not after it.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "model_prices")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique_key = "model_price")]
    pub provider_model_id: i64,
    /// As the provider names it, such as `input`, `output` or `cache_read`.
    #[sea_orm(unique_key = "model_price")]
    pub token_type: String,
    /// US dollars for one million tokens.
    pub usd_per_million: Decimal,
    pub source: Source,
    #[sea_orm(unique_key = "model_price")]
    pub effective_from: DateTimeUtc,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "provider_model_id", to = "id")]
    pub provider_model: BelongsTo<super::provider_model::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// Who gave the price (CAT-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Source {
    Provider,
    Administrator,
}
