//! Notification: event and read state (NTF-001, NTF-002).

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "notifications")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    /// The agent the event concerns, if any.
    pub agent_id: Option<i64>,
    /// The mode that the agent was in when the event happened (UI-004). Null
    /// for an event that concerns no agent, and for a notification that was
    /// written before the mode was recorded.
    pub mode: Option<super::agent::Mode>,
    pub event: Event,
    #[sea_orm(column_type = "Text")]
    pub message: String,
    /// Null while unread.
    pub read_at: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<Option<super::agent::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}

/// NTF-001, and the outage of the exchange (EXC-012).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Event {
    PositionOpened,
    PositionClosed,
    AgentPaused,
    AgentStopped,
    AgentError,
    CredentialInvalid,
    ModelDeprecated,
    ModelRemoved,
    BudgetThreshold,
    RiskLimit,
    ReconciliationDifference,
    ExchangeOutage,
}
