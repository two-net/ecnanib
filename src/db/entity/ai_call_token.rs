//! The tokens of one type that an AI call used, as the provider reported
//! them, and the unit price applied (COST-001, COST-002).

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_call_tokens")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub ai_call_id: i64,
    /// As the provider names it, such as `input`, `output` or `cache_read`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub token_type: String,
    pub user_id: i64,
    pub tokens: i64,
    /// US dollars for one million tokens, copied from the catalog so that a
    /// later price change does not alter history. Null for an unpriced model.
    pub unit_price: Option<Decimal>,
    #[sea_orm(belongs_to, from = "ai_call_id", to = "id", on_delete = "Cascade")]
    pub ai_call: BelongsTo<super::ai_call::Entity>,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
