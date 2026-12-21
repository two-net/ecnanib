//! Role assignment: agent, role, provider and model (TEAM-003).
//!
//! The model row names its provider.

use sea_orm::entity::prelude::*;

use crate::provider::Role;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "role_assignments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    #[sea_orm(unique_key = "agent_role")]
    pub agent_id: i64,
    #[sea_orm(unique_key = "agent_role")]
    pub role: Role,
    pub provider_model_id: i64,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id", on_delete = "Cascade")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "provider_model_id", to = "id")]
    pub provider_model: BelongsTo<super::provider_model::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
