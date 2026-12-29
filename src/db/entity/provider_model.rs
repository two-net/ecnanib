//! Provider model: a catalog entry and its status (CAT-001).
//!
//! Catalog rows are never deleted: a model its provider no longer lists is
//! marked removed (CAT-003). The rules are in [`crate::catalog`].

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
    // What matters to a role. Null where the provider's list does not say.
    pub structured_output: Option<bool>,
    pub live_search: Option<bool>,
    /// Whether the model can be told how much effort to put into an answer
    /// ([`Effort`](crate::provider::Effort)).
    pub effort: Option<bool>,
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
    /// Its provider still serves it, and has said that it will stop.
    Deprecated,
    /// Its provider no longer lists it.
    Removed,
}

impl Status {
    /// Whether an agent can decide with the model (AGT-005).
    pub fn is_usable(self) -> bool {
        self != Self::Removed
    }
}
