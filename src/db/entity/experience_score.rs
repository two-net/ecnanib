//! Experience score: the stance of one provider in one cycle, and its score
//! once the evaluation horizon has passed (DXP-001, DXP-002).
//!
//! It also records, for the life of the decision record, which model and
//! which prompt version held the role (PRM-006).

use sea_orm::entity::prelude::*;

use crate::{
    exchange::MarketType,
    provider::{ProviderId, Role},
    scheduler::Timeframe,
};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "experience_scores")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    #[sea_orm(unique_key = "decision_role")]
    pub decision_id: i64,
    #[sea_orm(unique_key = "decision_role")]
    pub role: Role,
    pub provider: ProviderId,
    pub provider_model_id: i64,
    pub prompt_version_id: i64,
    /// Paper and Live experience stay apart (DXP-008).
    pub mode: super::agent::Mode,
    pub market_type: MarketType,
    pub timeframe: Timeframe,
    pub pair: String,
    /// Null if the provider gave no valid output.
    pub stance: Option<Stance>,
    /// From 0 to 1.
    pub confidence: Option<Decimal>,
    /// Null until the stance is scored.
    pub outcome: Option<Outcome>,
    /// The version of the scoring rule that gave `outcome`.
    pub rule_version: Option<i32>,
    pub scored_at: Option<DateTimeUtc>,
    // What the stance was scored against, so that a score can be checked.
    // Null until the stance is scored.
    /// The close of the candle that the cycle decided at.
    pub reference_price: Option<Decimal>,
    /// The close of the candle that ended the evaluation horizon.
    pub horizon_price: Option<Decimal>,
    /// The least difference of the two that counts as a move, in the unit
    /// of the price.
    pub min_move: Option<Decimal>,
    /// What the proposal that the role rejected would have come to
    /// (DXP-004). Null unless the Risk Reviewer rejected a proposal to open
    /// a position, and until the stance is scored.
    pub rejected_would_have: Option<WouldHave>,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "decision_id", to = "id")]
    pub decision: BelongsTo<super::decision::Entity>,
    #[sea_orm(belongs_to, from = "provider_model_id", to = "id")]
    pub provider_model: BelongsTo<super::provider_model::Entity>,
    #[sea_orm(belongs_to, from = "prompt_version_id", to = "id")]
    pub prompt_version: BelongsTo<super::prompt_version::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// DEC-005.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Stance {
    Bullish,
    Bearish,
    Neutral,
}

/// DXP-002.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Outcome {
    Correct,
    Incorrect,
    Neutral,
}

/// DXP-004: what a rejected proposal to open a position would have come to,
/// by the price move that followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum WouldHave {
    Won,
    Lost,
    /// The price did not move enough to tell.
    Neither,
}
