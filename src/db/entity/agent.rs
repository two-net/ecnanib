//! Agent: the settings of AGT-002 and the current state.
//!
//! The provider and model of each role are in
//! [`role_assignment`](super::role_assignment).

use std::fmt;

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
    /// When the user was last told that the agent had reached 80% of its
    /// daily budget, and of its monthly one (COST-006): they are told once
    /// in a UTC day, and once in a UTC month. Null: not told, or not since
    /// the budget changed.
    pub daily_budget_warned_at: Option<DateTimeUtc>,
    pub monthly_budget_warned_at: Option<DateTimeUtc>,
    /// Whether a recommended reassignment of its roles is applied without
    /// the user's confirmation (TEAM-007). Off unless the user switches it
    /// on.
    pub automatic_roles: bool,
    /// Whether each role is told a short summary of its model's own recent
    /// decision experience in its prompt (DXP-007). On unless the user
    /// switches it off.
    pub experience_in_prompts: bool,
    /// Whether the Strategist and the Risk Reviewer are told the latest
    /// closed trades of the agent, with their results and their lessons, in
    /// their prompts (TXP-005). On unless the user switches it off.
    pub lessons_in_prompts: bool,
    /// Whether the Strategist and the Risk Reviewer are told a short summary
    /// of their model's own entry experience in their prompts (ENX-011). On
    /// unless the user switches it off.
    pub entries_in_prompts: bool,
    /// Whether the Strategist and the Risk Reviewer are told a short summary
    /// of their model's own stop-loss experience in their prompts (SLX-010).
    /// On unless the user switches it off.
    pub stop_losses_in_prompts: bool,
    /// Whether the Strategist and the Risk Reviewer are told a short summary
    /// of their model's own take-profit experience in their prompts
    /// (TPX-010). On unless the user switches it off.
    pub take_profits_in_prompts: bool,
    /// Whether the Strategist and the Risk Reviewer are told a short summary
    /// of their model's own action experience in their prompts (ACX-014). On
    /// unless the user switches it off.
    pub actions_in_prompts: bool,
    pub state: State,
    /// When the user archived the agent (AGT-001). An archived agent keeps
    /// its records, is shown apart and takes no further action. Archiving is
    /// not a state: an agent is archived in the state it rests in (AGT-004).
    pub archived_at: Option<DateTimeUtc>,
    /// Until when the daily loss limit keeps the agent paused (RSK-006).
    /// Null unless that limit paused it: the service resumes it then.
    pub paused_until: Option<DateTimeUtc>,
    /// Since when the drawdown of the agent is measured (RSK-006). Null:
    /// since its first trade. A start after the maximum drawdown was reached
    /// sets it, so that the agent is measured anew.
    pub drawdown_from: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

/// Simulated orders, or real orders on the user's account. Records made in
/// one mode stay apart from those of the other (DXP-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Mode {
    Paper,
    Live,
}

impl Mode {
    /// The mode as the database and the audit trail write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Paper => "paper",
            Self::Live => "live",
        }
    }
}

/// The mode as a person reads it.
impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Paper => "Paper",
            Self::Live => "Live",
        })
    }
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

impl State {
    /// The state as the database and the audit trail write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
            Self::Error => "error",
        }
    }

    /// Whether an agent in this state is stopped, as AGT-007 means it: it
    /// was stopped, or it has never been started. No cycle runs for it, and
    /// none is waiting to.
    pub fn is_at_rest(self) -> bool {
        matches!(self, Self::Draft | Self::Stopped)
    }
}

/// The state as a person reads it.
impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Draft => "Draft",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
            Self::Error => "Error",
        })
    }
}

#[cfg(test)]
mod tests {
    use sea_orm::{ActiveEnum, Iterable};

    use super::*;

    /// A state and a mode have one name in the database and in the audit
    /// trail.
    #[test]
    fn a_state_and_a_mode_are_written_one_way() {
        for state in State::iter() {
            assert_eq!(state.to_value(), state.slug());
        }
        for mode in Mode::iter() {
            assert_eq!(mode.to_value(), mode.slug());
        }
        // AGT-004: these five, and no other.
        let states: Vec<String> = State::iter().map(|state| state.to_string()).collect();
        assert_eq!(states, ["Draft", "Running", "Paused", "Stopped", "Error"]);
        let at_rest: Vec<State> = State::iter().filter(|state| state.is_at_rest()).collect();
        assert_eq!(at_rest, [State::Draft, State::Stopped]);
    }
}
