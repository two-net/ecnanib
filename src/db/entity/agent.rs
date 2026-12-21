//! Agent: the settings of AGT-002 and the current state.
//!
//! The provider and model of each role are in
//! [`role_assignment`](super::role_assignment).

use sea_orm::entity::prelude::*;

use crate::{exchange::MarketType, scheduler::Timeframe};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "agents")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub market_type: MarketType,
    /// The trading pair as the exchange writes it, such as `BTCUSDT`.
    pub pair: String,
    pub timeframe: Timeframe,
    pub mode: Mode,
    /// The most the agent may commit (AGT-010), in the pair's quote asset.
    pub allocated_capital: Decimal,
    // Risk settings, within the limits of Table 3. A percentage is stored as
    // a percentage: 2 is 2%.
    pub risk_per_trade_percent: Decimal,
    pub leverage: i32,
    pub daily_loss_percent: Decimal,
    pub max_drawdown_percent: Decimal,
    pub min_reward_to_risk: Decimal,
    pub min_confidence: Decimal,
    /// The optional AI budget, in US dollars (COST-006).
    pub daily_ai_budget: Option<Decimal>,
    pub monthly_ai_budget: Option<Decimal>,
    pub state: State,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// Simulated orders, or real orders on the user's account. Records made in
/// one mode stay apart from those of the other (DXP-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Mode {
    Paper,
    Live,
}

/// AGT-004.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum State {
    Draft,
    Running,
    Paused,
    Stopped,
    Error,
}
