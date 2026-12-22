//! Lesson: a post-trade review (TXP-004).

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "lessons")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    /// A trade has one lesson.
    #[sea_orm(unique)]
    pub trade_id: i64,
    /// The model that wrote the review.
    pub provider_model_id: i64,
    #[sea_orm(column_type = "Text")]
    pub text: String,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "trade_id", to = "id")]
    pub trade: BelongsTo<super::trade::Entity>,
    #[sea_orm(belongs_to, from = "provider_model_id", to = "id")]
    pub provider_model: BelongsTo<super::provider_model::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
