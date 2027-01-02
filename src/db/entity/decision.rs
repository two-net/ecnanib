//! Decision record: one decision cycle of an agent (DEC-013).
//!
//! The rest of the record is in the tables that refer to this one: the
//! snapshot, each provider's output, each provider's stance with its prompt
//! version ([`experience_score`](super::experience_score)), the AI calls with
//! their token usage, and the resulting orders.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "decisions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    /// An agent has one cycle for each candle (DEC-001, DEC-012).
    #[sea_orm(unique_key = "agent_candle")]
    pub agent_id: i64,
    /// The agent's mode when the cycle ran.
    pub mode: super::agent::Mode,
    #[sea_orm(unique_key = "agent_candle")]
    pub candle_close_at: DateTimeUtc,
    pub status: Status,
    /// The final decision. Null until the cycle has decided.
    pub action: Option<Action>,
    /// The final decision in full.
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub final_decision: Option<Json>,
    /// What the system computed of the Strategist's proposal: its plan with
    /// the size, or why it cannot be carried out (DEC-003). Null until the
    /// Strategist has answered.
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub computed: Option<Json>,
    /// What the agent had made in its mode when the cycle took its snapshot,
    /// at the price of that moment, after fees and funding: see
    /// [`equity`](crate::equity). In the quote asset of its pair.
    pub made: Option<Decimal>,
    /// The Risk Guard's result (RSK-002).
    #[sea_orm(column_type = "JsonBinary", nullable)]
    pub risk_guard: Option<Json>,
    /// What the cycle's AI calls cost, in US dollars. Null while unknown
    /// (COST-003). It outlives the AI call records.
    pub ai_cost: Option<Decimal>,
    pub started_at: DateTimeUtc,
    pub finished_at: Option<DateTimeUtc>,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// How the cycle went. A cycle that could not start because the one before
/// it was still running is recorded as skipped (DEC-012).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Status {
    Running,
    Completed,
    Skipped,
    Failed,
}

/// DEC-007.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Action {
    OpenLong,
    OpenShort,
    Close,
    Adjust,
    Hold,
}

impl Action {
    /// Every action, in the order a report shows them.
    pub const ALL: [Self; 5] = [
        Self::OpenLong,
        Self::OpenShort,
        Self::Close,
        Self::Adjust,
        Self::Hold,
    ];

    /// The action as the database and an address write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::OpenLong => "open_long",
            Self::OpenShort => "open_short",
            Self::Close => "close",
            Self::Adjust => "adjust",
            Self::Hold => "hold",
        }
    }

    /// The action as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenLong => "Open long",
            Self::OpenShort => "Open short",
            Self::Close => "Close",
            Self::Adjust => "Adjust",
            Self::Hold => "Hold",
        }
    }
}
