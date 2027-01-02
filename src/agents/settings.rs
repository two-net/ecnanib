//! The settings of an agent (AGT-002): as a person enters them, and as they
//! are stored.
//!
//! [`Submitted`] is a form as it was typed. [`validate`] makes [`Settings`]
//! of it, or says what is wrong with it. The risk settings are held to the
//! limits of the configuration file (RSK-003).
//!
//! Nothing here reads the database. Whether a chosen model is in the catalog,
//! whether its provider holds another role too and whether the user holds a
//! key for it is for the caller to find out.

use std::num::NonZeroU32;

use sea_orm::{Set, prelude::Decimal};
use serde::Deserialize;

use crate::{
    catalog::plain_decimal,
    config::{AtLeast, AtMost, RiskSettings},
    db::entity::{
        agent::{self, Mode},
        credential::Service,
    },
    exchange::MarketType,
    provider::Role,
    scheduler::Timeframe,
};

/// The longest name of an agent, in characters.
pub const LONGEST_NAME: usize = 60;

/// A pair is written as the exchange writes it: its two assets, with nothing
/// between them. The shortest and the longest that is taken for one.
const SHORTEST_PAIR: usize = 5;
pub const LONGEST_PAIR: usize = 20;

/// How many digits the capital has at most before its decimal point, and
/// after it. Binance quotes no asset to more decimal places.
const CAPITAL_DIGITS: usize = 12;
const CAPITAL_SCALE: u32 = 8;

/// How many digits a risk setting has at most before its decimal point, and
/// after it.
const RISK_DIGITS: usize = 3;
const RISK_SCALE: u32 = 8;

/// An AI budget is in US dollars and cents (COST-006).
const BUDGET_DIGITS: usize = 7;
const BUDGET_SCALE: u32 = 2;

/// The timeframe that the form of a new agent proposes. The shortest one
/// decides, and costs, the most often.
const PROPOSED_TIMEFRAME: Timeframe = Timeframe::H1;

/// The pair that it proposes: one that Binance trades on both markets. Its
/// quote asset is what the two amounts below are counted in.
const PROPOSED_PAIR: &str = "BTCUSDT";

/// The capital that it proposes. On paper it is an amount to count with.
const PROPOSED_CAPITAL: &str = "2000";

/// The daily AI budget that it proposes, in US dollars (COST-006): the calls
/// of an agent are paid by its user, so a new one does not run without a
/// limit that nobody thought of.
const PROPOSED_DAILY_AI_BUDGET: &str = "10";

/// What is wrong with a setting. The text is for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Invalid {
    #[error("Give the agent a name of at most {LONGEST_NAME} characters.")]
    Name,
    #[error("Choose the market: Spot or Futures.")]
    MarketType,
    #[error(
        "Write the pair as Binance does: its two assets with nothing between them, such as \
         BTCUSDT."
    )]
    Pair,
    #[error("Choose the timeframe: 15m, 1H, 4H or 1D.")]
    Timeframe,
    #[error(
        "Enter the capital that the agent may commit: a number above 0, with at most \
         {CAPITAL_SCALE} decimal places."
    )]
    Capital,
    #[error("The risk per trade is a percentage above 0 and at most {0}.")]
    RiskPerTrade(Decimal),
    #[error("The leverage is a whole number from 1 to {0}.")]
    Leverage(u32),
    #[error("The daily loss limit is a percentage above 0 and at most {0}.")]
    DailyLoss(Decimal),
    #[error("The maximum drawdown is a percentage above 0 and at most {0}.")]
    MaxDrawdown(Decimal),
    #[error("The minimum reward-to-risk ratio is a number of at least {0}.")]
    RewardToRisk(Decimal),
    #[error("The minimum confidence is a number from {0} to 1.")]
    Confidence(Decimal),
    #[error(
        "An AI budget is an amount in US dollars above 0, with at most {BUDGET_SCALE} decimal \
         places. Leave it empty for no budget."
    )]
    Budget,
    #[error("Choose a model for the {0}.")]
    NoModel(Role),
    #[error(
        "The model chosen for the {0} is not in the catalog, or its provider no longer lists \
         it. Choose another."
    )]
    Model(Role),
    /// TEAM-005.
    #[error(
        "You hold no valid {service} key, so the {role} cannot take a {service} model. Store \
         your key on the API keys page, or choose a model of another provider."
    )]
    NoValidKey { role: Role, service: Service },
    /// TEAM-008.
    #[error(
        "{0} would hold more than one role, which reduces independent review. Tick the box \
         under Team to choose that, or give each role to another provider."
    )]
    SameProvider(Service),
}

/// The settings of an agent as they were typed into its form. Every field is
/// text, and a field that the form did not send is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Submitted {
    pub name: String,
    pub market_type: String,
    pub pair: String,
    pub timeframe: String,
    /// What a new agent is meant to trade in. It is created on paper either
    /// way, and [`wants_live`](Self::wants_live) leads on from there.
    pub mode: String,
    pub allocated_capital: String,
    pub risk_per_trade_percent: String,
    pub leverage: String,
    pub daily_loss_percent: String,
    pub max_drawdown_percent: String,
    pub min_reward_to_risk: String,
    pub min_confidence: String,
    pub daily_ai_budget: String,
    pub monthly_ai_budget: String,
    // The model of each role, by its identifier in the catalog. The fields
    // are named as `Role::slug` names the roles.
    pub market_analyst: String,
    pub sentiment_news_analyst: String,
    pub strategist: String,
    pub risk_reviewer: String,
    // Eight boxes. One that is not ticked sends nothing.
    /// The explicit choice to let one provider hold more than one role
    /// (TEAM-008).
    pub same_provider: String,
    /// Automatic role assignment (TEAM-007).
    pub automatic_roles: String,
    /// Each role is told its model's own record (DXP-007).
    pub experience_in_prompts: String,
    /// The Strategist and the Risk Reviewer are told the latest trades of
    /// the agent and their lessons (TXP-005).
    pub lessons_in_prompts: String,
    /// The Strategist and the Risk Reviewer are told what came of the
    /// entries of their model (ENX-011).
    pub entries_in_prompts: String,
    /// The Strategist and the Risk Reviewer are told what came of the
    /// stop-losses of their model (SLX-010).
    pub stop_losses_in_prompts: String,
    /// The Strategist and the Risk Reviewer are told what came of the
    /// take-profits of their model (TPX-010).
    pub take_profits_in_prompts: String,
    /// The Strategist and the Risk Reviewer are told what came of the
    /// actions that their model proposed and reviewed (ACX-014).
    pub actions_in_prompts: String,
}

/// What a ticked box sends.
const TICKED: &str = "yes";

impl Submitted {
    /// What the form of a new agent holds before anything is typed: a pair,
    /// a capital and a daily AI budget to begin with, and the defaults of the
    /// Aggressive profile (RSK-003). The name is the user's to give, and the
    /// models are those of the team that it is proposed. Six boxes are
    /// ticked: the roles are told their record (DXP-007), and the Strategist
    /// and the Risk Reviewer the latest trades and lessons (TXP-005), their
    /// entry experience (ENX-011), their stop-loss experience (SLX-010),
    /// their take-profit experience (TPX-010) and their action experience
    /// (ACX-014), unless the user switches that off.
    /// Automatic role assignment is off unless the user switches it on
    /// (TEAM-007).
    pub fn new(risk: &RiskSettings) -> Self {
        Self {
            market_type: MarketType::Spot.slug().to_owned(),
            pair: PROPOSED_PAIR.to_owned(),
            timeframe: PROPOSED_TIMEFRAME.to_string(),
            allocated_capital: PROPOSED_CAPITAL.to_owned(),
            daily_ai_budget: PROPOSED_DAILY_AI_BUDGET.to_owned(),
            risk_per_trade_percent: risk.risk_per_trade_percent.default.to_string(),
            leverage: risk.leverage.default.to_string(),
            daily_loss_percent: risk.daily_loss_percent.default.to_string(),
            max_drawdown_percent: risk.max_drawdown_percent.default.to_string(),
            min_reward_to_risk: risk.min_reward_to_risk.default.to_string(),
            min_confidence: risk.min_confidence.default.to_string(),
            experience_in_prompts: TICKED.to_owned(),
            lessons_in_prompts: TICKED.to_owned(),
            entries_in_prompts: TICKED.to_owned(),
            stop_losses_in_prompts: TICKED.to_owned(),
            take_profits_in_prompts: TICKED.to_owned(),
            actions_in_prompts: TICKED.to_owned(),
            ..Default::default()
        }
    }

    /// The form of an agent that exists: what is stored, as it would be
    /// typed. `models` holds the model of each role that has one, and
    /// `same_provider` says whether one provider holds more than one of the
    /// roles: then the user has chosen that (TEAM-008).
    pub fn of(agent: &agent::Model, models: &[(Role, i64)], same_provider: bool) -> Self {
        let amount = |amount: Option<Decimal>| amount.map(written).unwrap_or_default();
        let ticked = |ticked: bool| if ticked { TICKED } else { "" }.to_owned();
        let mut submitted = Self {
            name: agent.name.clone(),
            market_type: agent.market_type.slug().to_owned(),
            pair: agent.pair.clone(),
            timeframe: agent.timeframe.to_string(),
            allocated_capital: written(agent.allocated_capital),
            risk_per_trade_percent: written(agent.risk_per_trade_percent),
            leverage: agent.leverage.to_string(),
            daily_loss_percent: written(agent.daily_loss_percent),
            max_drawdown_percent: written(agent.max_drawdown_percent),
            min_reward_to_risk: written(agent.min_reward_to_risk),
            min_confidence: written(agent.min_confidence),
            daily_ai_budget: amount(agent.daily_ai_budget),
            monthly_ai_budget: amount(agent.monthly_ai_budget),
            same_provider: ticked(same_provider),
            automatic_roles: ticked(agent.automatic_roles),
            experience_in_prompts: ticked(agent.experience_in_prompts),
            lessons_in_prompts: ticked(agent.lessons_in_prompts),
            entries_in_prompts: ticked(agent.entries_in_prompts),
            stop_losses_in_prompts: ticked(agent.stop_losses_in_prompts),
            take_profits_in_prompts: ticked(agent.take_profits_in_prompts),
            actions_in_prompts: ticked(agent.actions_in_prompts),
            ..Default::default()
        };
        for (role, model) in models {
            *submitted.model_mut(*role) = model.to_string();
        }
        submitted
    }

    /// Whether the settings that most agents leave as they are proposed hold
    /// what they hold in `proposed`.
    pub fn leaves_the_rest_as(&self, proposed: &Self) -> bool {
        let rest = |form: &Self| {
            [
                &form.max_drawdown_percent,
                &form.min_reward_to_risk,
                &form.min_confidence,
                &form.monthly_ai_budget,
                &form.automatic_roles,
                &form.experience_in_prompts,
                &form.lessons_in_prompts,
                &form.entries_in_prompts,
                &form.stop_losses_in_prompts,
                &form.take_profits_in_prompts,
                &form.actions_in_prompts,
            ]
            .map(|typed| typed.trim().to_owned())
        };
        rest(self) == rest(proposed)
    }

    /// Whether the user wants the new agent to trade in Live mode. The form
    /// alone never brings that about: a new agent starts in Paper mode, and
    /// is switched with a confirmation of its own (AGT-006).
    pub fn wants_live(&self) -> bool {
        self.mode == Mode::Live.slug()
    }

    /// The model that was chosen for `role`, as the form sent it.
    pub fn model(&self, role: Role) -> &str {
        match role {
            Role::MarketAnalyst => &self.market_analyst,
            Role::SentimentNewsAnalyst => &self.sentiment_news_analyst,
            Role::Strategist => &self.strategist,
            Role::RiskReviewer => &self.risk_reviewer,
        }
    }

    pub fn model_mut(&mut self, role: Role) -> &mut String {
        match role {
            Role::MarketAnalyst => &mut self.market_analyst,
            Role::SentimentNewsAnalyst => &mut self.sentiment_news_analyst,
            Role::Strategist => &mut self.strategist,
            Role::RiskReviewer => &mut self.risk_reviewer,
        }
    }
}

/// A stored number as a person would type it: without the zeros that end a
/// fraction.
pub fn written(number: Decimal) -> String {
    number.normalize().to_string()
}

/// The settings of an agent that are the user's to choose (AGT-002), valid
/// and within the limits. Its mode and its state are not among them: they
/// change by actions of their own (AGT-004, AGT-006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub name: String,
    pub market_type: MarketType,
    pub pair: String,
    pub timeframe: Timeframe,
    pub allocated_capital: Decimal,
    pub risk_per_trade_percent: Decimal,
    pub leverage: i32,
    pub daily_loss_percent: Decimal,
    pub max_drawdown_percent: Decimal,
    pub min_reward_to_risk: Decimal,
    pub min_confidence: Decimal,
    pub daily_ai_budget: Option<Decimal>,
    pub monthly_ai_budget: Option<Decimal>,
    /// The model of each role, by its identifier in the catalog (TEAM-003).
    pub models: [(Role, i64); 4],
    /// The user chose to let one provider hold more than one role
    /// (TEAM-008). It is not stored: the team says it.
    pub same_provider: bool,
    /// Whether a recommended reassignment is applied without the user's
    /// confirmation (TEAM-007).
    pub automatic_roles: bool,
    /// Whether the prompt of each role tells its model's own record
    /// (DXP-007).
    pub experience_in_prompts: bool,
    /// Whether the prompts of the Strategist and the Risk Reviewer tell the
    /// latest trades of the agent and their lessons (TXP-005).
    pub lessons_in_prompts: bool,
    /// Whether the prompts of the Strategist and the Risk Reviewer tell
    /// what came of the entries of their model (ENX-011).
    pub entries_in_prompts: bool,
    /// Whether the prompts of the Strategist and the Risk Reviewer tell
    /// what came of the stop-losses of their model (SLX-010).
    pub stop_losses_in_prompts: bool,
    /// Whether the prompts of the Strategist and the Risk Reviewer tell
    /// what came of the take-profits of their model (TPX-010).
    pub take_profits_in_prompts: bool,
    /// Whether the prompts of the Strategist and the Risk Reviewer tell
    /// what came of the actions of their model (ACX-014).
    pub actions_in_prompts: bool,
}

impl Settings {
    /// Puts the settings into the row of an agent. Its owner, mode, state
    /// and times are left as they are.
    pub fn apply(&self, row: &mut agent::ActiveModel) {
        row.name = Set(self.name.clone());
        row.market_type = Set(self.market_type);
        row.pair = Set(self.pair.clone());
        row.timeframe = Set(self.timeframe);
        row.allocated_capital = Set(self.allocated_capital);
        row.risk_per_trade_percent = Set(self.risk_per_trade_percent);
        row.leverage = Set(self.leverage);
        row.daily_loss_percent = Set(self.daily_loss_percent);
        row.max_drawdown_percent = Set(self.max_drawdown_percent);
        row.min_reward_to_risk = Set(self.min_reward_to_risk);
        row.min_confidence = Set(self.min_confidence);
        row.daily_ai_budget = Set(self.daily_ai_budget);
        row.monthly_ai_budget = Set(self.monthly_ai_budget);
        row.automatic_roles = Set(self.automatic_roles);
        row.experience_in_prompts = Set(self.experience_in_prompts);
        row.lessons_in_prompts = Set(self.lessons_in_prompts);
        row.entries_in_prompts = Set(self.entries_in_prompts);
        row.stop_losses_in_prompts = Set(self.stop_losses_in_prompts);
        row.take_profits_in_prompts = Set(self.take_profits_in_prompts);
        row.actions_in_prompts = Set(self.actions_in_prompts);
    }
}

/// The settings that `submitted` holds, or the first thing that is wrong
/// with them. `risk` holds the limits (RSK-003).
pub fn validate(submitted: &Submitted, risk: &RiskSettings) -> Result<Settings, Invalid> {
    let name = name(&submitted.name).ok_or(Invalid::Name)?;
    let market_type = MarketType::named(submitted.market_type.trim()).ok_or(Invalid::MarketType)?;
    let pair = pair(&submitted.pair).ok_or(Invalid::Pair)?;
    let timeframe = Timeframe::named(submitted.timeframe.trim()).ok_or(Invalid::Timeframe)?;

    let allocated_capital =
        plain_decimal(&submitted.allocated_capital, CAPITAL_DIGITS, CAPITAL_SCALE)
            .filter(|capital| *capital > Decimal::ZERO)
            .ok_or(Invalid::Capital)?;

    let number = |text: &str| plain_decimal(text, RISK_DIGITS, RISK_SCALE);
    let risk_per_trade_percent = number(&submitted.risk_per_trade_percent)
        .filter(|value| is_share(*value, &risk.risk_per_trade_percent))
        .ok_or(Invalid::RiskPerTrade(risk.risk_per_trade_percent.max))?;
    let leverage = plain_decimal(&submitted.leverage, RISK_DIGITS, 0)
        .and_then(|value| i32::try_from(value).ok())
        .filter(|value| is_leverage(*value, &risk.leverage))
        .ok_or(Invalid::Leverage(risk.leverage.max.get()))?;
    let daily_loss_percent = number(&submitted.daily_loss_percent)
        .filter(|value| is_share(*value, &risk.daily_loss_percent))
        .ok_or(Invalid::DailyLoss(risk.daily_loss_percent.max))?;
    let max_drawdown_percent = number(&submitted.max_drawdown_percent)
        .filter(|value| is_share(*value, &risk.max_drawdown_percent))
        .ok_or(Invalid::MaxDrawdown(risk.max_drawdown_percent.max))?;
    let min_reward_to_risk = number(&submitted.min_reward_to_risk)
        .filter(|value| is_ratio(*value, &risk.min_reward_to_risk))
        .ok_or(Invalid::RewardToRisk(risk.min_reward_to_risk.min))?;
    let min_confidence = number(&submitted.min_confidence)
        .filter(|value| is_confidence(*value, &risk.min_confidence))
        .ok_or(Invalid::Confidence(risk.min_confidence.min))?;

    let daily_ai_budget = budget(&submitted.daily_ai_budget)?;
    let monthly_ai_budget = budget(&submitted.monthly_ai_budget)?;

    let mut models = Role::ALL.map(|role| (role, 0));
    for (role, model) in &mut models {
        let chosen = submitted.model(*role).trim();
        if chosen.is_empty() {
            return Err(Invalid::NoModel(*role));
        }
        // An identifier is a number that the page was given. What is not one
        // names no model.
        let is_number = chosen.len() <= 18 && chosen.bytes().all(|byte| byte.is_ascii_digit());
        *model = chosen
            .parse()
            .ok()
            .filter(|_| is_number)
            .ok_or(Invalid::Model(*role))?;
    }

    Ok(Settings {
        name,
        market_type,
        pair,
        timeframe,
        allocated_capital,
        risk_per_trade_percent,
        leverage,
        daily_loss_percent,
        max_drawdown_percent,
        min_reward_to_risk,
        min_confidence,
        daily_ai_budget,
        monthly_ai_budget,
        models,
        same_provider: is_ticked(&submitted.same_provider),
        automatic_roles: is_ticked(&submitted.automatic_roles),
        experience_in_prompts: is_ticked(&submitted.experience_in_prompts),
        lessons_in_prompts: is_ticked(&submitted.lessons_in_prompts),
        entries_in_prompts: is_ticked(&submitted.entries_in_prompts),
        stop_losses_in_prompts: is_ticked(&submitted.stop_losses_in_prompts),
        take_profits_in_prompts: is_ticked(&submitted.take_profits_in_prompts),
        actions_in_prompts: is_ticked(&submitted.actions_in_prompts),
    })
}

/// Whether a box was ticked: it sent something.
fn is_ticked(sent: &str) -> bool {
    !sent.trim().is_empty()
}

/// Which risk settings of `agent` are outside the limits as they are now
/// (AGT-005). The operator may have lowered a limit since the agent was
/// saved.
pub fn outside_limits(agent: &agent::Model, risk: &RiskSettings) -> Vec<Invalid> {
    let mut outside = Vec::new();
    if agent.allocated_capital <= Decimal::ZERO {
        outside.push(Invalid::Capital);
    }
    if !is_share(agent.risk_per_trade_percent, &risk.risk_per_trade_percent) {
        outside.push(Invalid::RiskPerTrade(risk.risk_per_trade_percent.max));
    }
    if !is_leverage(agent.leverage, &risk.leverage) {
        outside.push(Invalid::Leverage(risk.leverage.max.get()));
    }
    if !is_share(agent.daily_loss_percent, &risk.daily_loss_percent) {
        outside.push(Invalid::DailyLoss(risk.daily_loss_percent.max));
    }
    if !is_share(agent.max_drawdown_percent, &risk.max_drawdown_percent) {
        outside.push(Invalid::MaxDrawdown(risk.max_drawdown_percent.max));
    }
    if !is_ratio(agent.min_reward_to_risk, &risk.min_reward_to_risk) {
        outside.push(Invalid::RewardToRisk(risk.min_reward_to_risk.min));
    }
    if !is_confidence(agent.min_confidence, &risk.min_confidence) {
        outside.push(Invalid::Confidence(risk.min_confidence.min));
    }
    outside
}

/// A name as it was typed, without the white space around it.
fn name(typed: &str) -> Option<String> {
    let name = typed.trim();
    let length = name.chars().count();
    let named = (1..=LONGEST_NAME).contains(&length) && !name.chars().any(char::is_control);
    named.then(|| name.to_owned())
}

/// A pair as the exchange writes it, such as `BTCUSDT`: letters and digits,
/// in upper case. Whether the exchange lists it is asked when the agent is
/// stored (EXC-003).
pub fn pair(typed: &str) -> Option<String> {
    let pair = typed.trim().to_ascii_uppercase();
    let shaped = (SHORTEST_PAIR..=LONGEST_PAIR).contains(&pair.len())
        && pair.bytes().all(|byte| byte.is_ascii_alphanumeric());
    shaped.then_some(pair)
}

/// An optional amount in US dollars. An empty field is no budget.
fn budget(typed: &str) -> Result<Option<Decimal>, Invalid> {
    if typed.trim().is_empty() {
        return Ok(None);
    }
    plain_decimal(typed, BUDGET_DIGITS, BUDGET_SCALE)
        .filter(|budget| *budget > Decimal::ZERO)
        .map(Some)
        .ok_or(Invalid::Budget)
}

/// A percentage above 0 and within its limit.
fn is_share(value: Decimal, limit: &AtMost<Decimal>) -> bool {
    value > Decimal::ZERO && value <= limit.max
}

fn is_leverage(value: i32, limit: &AtMost<NonZeroU32>) -> bool {
    value >= 1 && i64::from(value) <= i64::from(limit.max.get())
}

fn is_ratio(value: Decimal, limit: &AtLeast<Decimal>) -> bool {
    value >= limit.min
}

/// A confidence is at most 1 (DEC-005).
fn is_confidence(value: Decimal, limit: &AtLeast<Decimal>) -> bool {
    value >= limit.min && value <= Decimal::ONE
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{config::Settings as Configuration, testutil};

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// A form that is valid: the proposals of a new agent, with what the
    /// user has to give and without an AI budget. The models are `1` to `4`,
    /// in the order of the roles.
    pub fn filled(risk: &RiskSettings) -> Submitted {
        let mut submitted = Submitted {
            name: "Scalper".to_owned(),
            pair: "BTCUSDT".to_owned(),
            allocated_capital: "1000".to_owned(),
            daily_ai_budget: String::new(),
            ..Submitted::new(risk)
        };
        for (number, role) in Role::ALL.into_iter().enumerate() {
            *submitted.model_mut(role) = (number + 1).to_string();
        }
        submitted
    }

    /// Why `submitted` is refused.
    fn invalid(submitted: &Submitted) -> Invalid {
        validate(submitted, &testutil::settings().risk).unwrap_err()
    }

    /// RSK-003: a new agent gets the defaults of the configuration file.
    #[test]
    fn a_new_agent_is_proposed_the_defaults_of_the_profile() {
        let risk = testutil::settings().risk;
        let proposed = Submitted::new(&risk);
        assert_eq!(proposed.risk_per_trade_percent, "2");
        assert_eq!(proposed.leverage, "5");
        assert_eq!(proposed.daily_loss_percent, "6");
        assert_eq!(proposed.max_drawdown_percent, "25");
        assert_eq!(proposed.min_reward_to_risk, "1.2");
        assert_eq!(proposed.min_confidence, "0.55");
        assert_eq!(proposed.market_type, "spot");
        assert_eq!(proposed.timeframe, "1H");
        // USE-001: a pair and a capital to begin with, and a limit to what
        // its calls may cost (COST-006).
        assert_eq!(proposed.pair, "BTCUSDT");
        assert_eq!(proposed.allocated_capital, "2000");
        assert_eq!(proposed.daily_ai_budget, "10");
        // The rest is the user's to give, and the models are proposed where
        // the catalog and the keys are known.
        assert_eq!(invalid(&proposed), Invalid::Name);
        for empty in [
            &proposed.name,
            &proposed.monthly_ai_budget,
            &proposed.strategist,
            &proposed.same_provider,
            &proposed.automatic_roles,
        ] {
            assert_eq!(empty, "");
        }
        // DXP-007: the roles are told their record unless the user switches
        // that off. TXP-005: so are the latest trades and lessons. ENX-011,
        // SLX-010, TPX-010, ACX-014: and the entry, the stop-loss, the
        // take-profit and the action experience.
        assert_eq!(proposed.experience_in_prompts, "yes");
        assert_eq!(proposed.lessons_in_prompts, "yes");
        assert_eq!(proposed.entries_in_prompts, "yes");
        assert_eq!(proposed.stop_losses_in_prompts, "yes");
        assert_eq!(proposed.take_profits_in_prompts, "yes");
        assert_eq!(proposed.actions_in_prompts, "yes");

        // What most leave as it is proposed differs once any of it does, and
        // not by the settings that everybody sees.
        let mut typed = proposed.clone();
        typed.name = "BTC breakout".to_owned();
        typed.pair = "ETHUSDT".to_owned();
        typed.leverage = "3".to_owned();
        typed.min_confidence = " 0.55 ".to_owned();
        assert!(typed.leaves_the_rest_as(&proposed));
        for change in [
            (|form| form.max_drawdown_percent = "20".to_owned()) as fn(&mut Submitted),
            |form| form.min_reward_to_risk = "2".to_owned(),
            |form| form.min_confidence = String::new(),
            |form| form.monthly_ai_budget = "100".to_owned(),
            |form| form.automatic_roles = TICKED.to_owned(),
            |form| form.experience_in_prompts = String::new(),
            |form| form.lessons_in_prompts = String::new(),
            |form| form.entries_in_prompts = String::new(),
            |form| form.stop_losses_in_prompts = String::new(),
            |form| form.take_profits_in_prompts = String::new(),
            |form| form.actions_in_prompts = String::new(),
        ] {
            let mut typed = proposed.clone();
            change(&mut typed);
            assert!(!typed.leaves_the_rest_as(&proposed), "{typed:?}");
        }

        // Other defaults in the file, other proposals: none is fixed here.
        let text = testutil::config_text().replace(
            "risk_per_trade_percent = { default = 2.0, max = 5.0 }",
            "risk_per_trade_percent = { default = 1.25, max = 5.0 }",
        );
        let other = Configuration::parse(&text).unwrap().risk;
        assert_eq!(Submitted::new(&other).risk_per_trade_percent, "1.25");
    }

    /// AGT-002: a form that is filled in is the settings of an agent.
    #[test]
    fn a_filled_form_is_the_settings_of_an_agent() {
        let risk = testutil::settings().risk;
        let submitted = Submitted {
            name: "  Swing trader \n".to_owned(),
            market_type: "futures".to_owned(),
            pair: " ethusdt ".to_owned(),
            timeframe: "4H".to_owned(),
            mode: "live".to_owned(),
            allocated_capital: "2500.50".to_owned(),
            risk_per_trade_percent: "2.50".to_owned(),
            leverage: "10".to_owned(),
            daily_loss_percent: "15".to_owned(),
            max_drawdown_percent: "50.0".to_owned(),
            min_reward_to_risk: "1".to_owned(),
            min_confidence: "0.5".to_owned(),
            daily_ai_budget: "3.50".to_owned(),
            monthly_ai_budget: " ".to_owned(),
            market_analyst: "11".to_owned(),
            sentiment_news_analyst: "12".to_owned(),
            strategist: " 13 ".to_owned(),
            risk_reviewer: "11".to_owned(),
            same_provider: "yes".to_owned(),
            automatic_roles: String::new(),
            experience_in_prompts: String::new(),
            lessons_in_prompts: String::new(),
            entries_in_prompts: String::new(),
            stop_losses_in_prompts: String::new(),
            take_profits_in_prompts: String::new(),
            actions_in_prompts: String::new(),
        };
        // AGT-006: what it is meant to trade in is no setting of it.
        assert!(submitted.wants_live());
        assert!(!Submitted::new(&risk).wants_live());
        let settings = validate(&submitted, &risk).unwrap();
        assert_eq!(settings.name, "Swing trader");
        assert_eq!(settings.market_type, MarketType::Futures);
        assert_eq!(settings.pair, "ETHUSDT");
        assert_eq!(settings.timeframe, Timeframe::H4);
        // Exact, and without the zeros that end a fraction.
        assert_eq!(settings.allocated_capital.to_string(), "2500.5");
        assert_eq!(settings.risk_per_trade_percent.to_string(), "2.5");
        assert_eq!(settings.leverage, 10);
        assert_eq!(settings.daily_loss_percent, decimal("15"));
        assert_eq!(settings.max_drawdown_percent.to_string(), "50");
        assert_eq!(settings.min_reward_to_risk, decimal("1"));
        assert_eq!(settings.min_confidence, decimal("0.5"));
        assert_eq!(settings.daily_ai_budget, Some(decimal("3.5")));
        assert_eq!(settings.monthly_ai_budget, None);
        // One provider's model may hold more than one role, by the user's
        // explicit choice (TEAM-008). Whether it does is for the caller to
        // find out.
        assert_eq!(
            settings.models,
            [
                (Role::MarketAnalyst, 11),
                (Role::SentimentNewsAnalyst, 12),
                (Role::Strategist, 13),
                (Role::RiskReviewer, 11),
            ]
        );
        assert!(settings.same_provider);
        // TEAM-007: automatic role assignment is off unless it is ticked.
        assert!(!settings.automatic_roles);
        let automatic = Submitted {
            same_provider: " ".to_owned(),
            automatic_roles: "yes".to_owned(),
            ..submitted.clone()
        };
        let settings = validate(&automatic, &risk).unwrap();
        assert!(settings.automatic_roles && !settings.same_provider);
        let proposed = validate(&filled(&risk), &risk).unwrap();
        assert!(!proposed.automatic_roles && !proposed.same_provider);
        // DXP-007: the roles are told their record while the box is ticked,
        // as it is in the form of a new agent. A box that is not ticked
        // sends nothing.
        assert!(proposed.experience_in_prompts);
        assert!(!settings.experience_in_prompts);
        // TXP-005: the same for the trades and the lessons, apart from it.
        assert!(proposed.lessons_in_prompts);
        assert!(!settings.lessons_in_prompts);
        let lessons = Submitted {
            lessons_in_prompts: "yes".to_owned(),
            ..submitted.clone()
        };
        let settings = validate(&lessons, &risk).unwrap();
        assert!(settings.lessons_in_prompts && !settings.experience_in_prompts);
        // ENX-011: and for the entry experience, apart from both.
        assert!(proposed.entries_in_prompts);
        assert!(!settings.entries_in_prompts);
        let entries = Submitted {
            entries_in_prompts: "yes".to_owned(),
            ..submitted.clone()
        };
        let settings = validate(&entries, &risk).unwrap();
        assert!(settings.entries_in_prompts && !settings.lessons_in_prompts);
        // SLX-010: and for the stop-loss experience, apart from the three.
        assert!(proposed.stop_losses_in_prompts);
        assert!(!settings.stop_losses_in_prompts);
        let stop_losses = Submitted {
            stop_losses_in_prompts: "yes".to_owned(),
            ..submitted.clone()
        };
        let settings = validate(&stop_losses, &risk).unwrap();
        assert!(settings.stop_losses_in_prompts && !settings.entries_in_prompts);
        // TPX-010: and for the take-profit experience, apart from the four.
        assert!(proposed.take_profits_in_prompts);
        assert!(!settings.take_profits_in_prompts);
        let take_profits = Submitted {
            take_profits_in_prompts: "yes".to_owned(),
            ..submitted.clone()
        };
        let settings = validate(&take_profits, &risk).unwrap();
        assert!(settings.take_profits_in_prompts && !settings.stop_losses_in_prompts);
        // ACX-014: and for the action experience, apart from the five.
        assert!(proposed.actions_in_prompts);
        assert!(!settings.actions_in_prompts);
        let actions = Submitted {
            actions_in_prompts: "yes".to_owned(),
            ..submitted.clone()
        };
        let settings = validate(&actions, &risk).unwrap();
        assert!(settings.actions_in_prompts && !settings.take_profits_in_prompts);

        // Every timeframe is selectable (AGT-003).
        for timeframe in Timeframe::ALL {
            let submitted = Submitted {
                timeframe: timeframe.to_string(),
                ..filled(&risk)
            };
            assert_eq!(validate(&submitted, &risk).unwrap().timeframe, timeframe);
        }
    }

    #[test]
    fn what_is_not_a_setting_is_refused_with_the_reason() {
        let risk = testutil::settings().risk;
        let valid = filled(&risk);
        validate(&valid, &risk).unwrap();
        let with = |change: fn(&mut Submitted, String), value: &str| {
            let mut submitted = valid.clone();
            change(&mut submitted, value.to_owned());
            invalid(&submitted)
        };

        let long = "n".repeat(LONGEST_NAME + 1);
        for name in ["", "  ", "line\nbreak", long.as_str()] {
            assert_eq!(with(|form, value| form.name = value, name), Invalid::Name);
        }
        let longest = "é".repeat(LONGEST_NAME);
        let named = Submitted {
            name: longest.clone(),
            ..valid.clone()
        };
        assert_eq!(validate(&named, &risk).unwrap().name, longest);

        for market in ["", "Spot", "margin", "spot futures"] {
            let refused = with(|form, value| form.market_type = value, market);
            assert_eq!(refused, Invalid::MarketType, "{market}");
        }
        for pair in [
            "",
            "BTC",
            "BTC/USDT",
            "BTC-USDT",
            "BTC USDT",
            "BTCUSDT;",
            "ΒTCUSDT",
            "ABCDEFGHIJKLMNOPQRSTU",
        ] {
            let refused = with(|form, value| form.pair = value, pair);
            assert_eq!(refused, Invalid::Pair, "{pair}");
        }
        for timeframe in ["", "15M", "1h", "5m", "1W"] {
            let refused = with(|form, value| form.timeframe = value, timeframe);
            assert_eq!(refused, Invalid::Timeframe, "{timeframe}");
        }
        for capital in [
            "",
            "0",
            "0.00",
            "-100",
            "+100",
            "1e3",
            "1,000",
            "1000.",
            ".5",
            "1000 USDT",
            "0.123456789",
            "1234567890123",
        ] {
            let refused = with(|form, value| form.allocated_capital = value, capital);
            assert_eq!(refused, Invalid::Capital, "{capital}");
        }
        for budget in ["0", "0.00", "-1", "3.505", "ten", "12345678"] {
            let refused = with(|form, value| form.daily_ai_budget = value, budget);
            assert_eq!(refused, Invalid::Budget, "{budget}");
            let refused = with(|form, value| form.monthly_ai_budget = value, budget);
            assert_eq!(refused, Invalid::Budget, "{budget}");
        }
        for model in ["x", "1.5", "-1", "1 2", "12345678901234567890"] {
            let refused = with(|form, value| form.strategist = value, model);
            assert_eq!(refused, Invalid::Model(Role::Strategist), "{model}");
        }
        assert_eq!(
            with(|form, value| form.risk_reviewer = value, " "),
            Invalid::NoModel(Role::RiskReviewer)
        );
        assert_eq!(
            with(|form, value| form.market_analyst = value, ""),
            Invalid::NoModel(Role::MarketAnalyst)
        );
    }

    /// RSK-003: a user sets an agent's values anywhere within the limits of
    /// Table 3, and nowhere beyond them.
    #[test]
    fn risk_settings_stay_within_the_limits_of_the_profile() {
        let risk = testutil::settings().risk;
        let valid = filled(&risk);
        type Field = fn(&mut Submitted) -> &mut String;
        let check = |field: Field, value: &str| {
            let mut submitted = valid.clone();
            *field(&mut submitted) = value.to_owned();
            validate(&submitted, &risk).map(|_| ())
        };
        let five = Invalid::RiskPerTrade(decimal("5"));
        let cases: [(Field, &[&str], &[&str], Invalid); 6] = [
            (
                |form| &mut form.risk_per_trade_percent,
                &["0.01", "2", "5", "5.0000", "1.23456789"],
                &["", "0", "5.01", "-2", "2%", "2.000000001", "1000"],
                five,
            ),
            (
                |form| &mut form.leverage,
                &["1", "5", "10"],
                &["", "0", "11", "2.5", "5x", "-1"],
                Invalid::Leverage(10),
            ),
            (
                |form| &mut form.daily_loss_percent,
                &["0.5", "6", "15"],
                &["", "0", "15.5", "100"],
                Invalid::DailyLoss(decimal("15")),
            ),
            (
                |form| &mut form.max_drawdown_percent,
                &["1", "25", "50"],
                &["", "0", "50.1", "75"],
                Invalid::MaxDrawdown(decimal("50")),
            ),
            (
                |form| &mut form.min_reward_to_risk,
                &["1", "1.0", "1.2", "3", "10"],
                &["", "0", "0.99", "-1.2"],
                Invalid::RewardToRisk(decimal("1")),
            ),
            (
                |form| &mut form.min_confidence,
                &["0.5", "0.50", "0.55", "0.9", "1"],
                &["", "0", "0.49", "1.01", "55"],
                Invalid::Confidence(decimal("0.5")),
            ),
        ];
        for (field, within, beyond, refusal) in cases {
            for value in within {
                assert_eq!(check(field, value), Ok(()), "{value}");
            }
            for value in beyond {
                assert_eq!(check(field, value), Err(refusal.clone()), "{value}");
            }
        }

        // The limits are the ones of the configuration file.
        let text = testutil::config_text()
            .replace(
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 2, max = 3 }",
            )
            .replace(
                "min_confidence = { default = 0.55, min = 0.50 }",
                "min_confidence = { default = 0.7, min = 0.65 }",
            );
        let stricter = Configuration::parse(&text).unwrap().risk;
        let refused = validate(&valid, &stricter).unwrap_err();
        assert_eq!(refused, Invalid::Leverage(3));
        let lower = Submitted {
            leverage: "3".to_owned(),
            ..valid.clone()
        };
        let refused = validate(&lower, &stricter).unwrap_err();
        assert_eq!(refused, Invalid::Confidence(decimal("0.65")));
    }

    #[test]
    fn a_refusal_says_what_a_setting_may_be() {
        assert_eq!(
            Invalid::RiskPerTrade(decimal("5")).to_string(),
            "The risk per trade is a percentage above 0 and at most 5."
        );
        assert_eq!(
            Invalid::Leverage(10).to_string(),
            "The leverage is a whole number from 1 to 10."
        );
        assert_eq!(
            Invalid::Confidence(decimal("0.5")).to_string(),
            "The minimum confidence is a number from 0.5 to 1."
        );
        assert_eq!(
            Invalid::NoModel(Role::SentimentNewsAnalyst).to_string(),
            "Choose a model for the Sentiment & News Analyst."
        );
        assert_eq!(
            Invalid::NoValidKey {
                role: Role::Strategist,
                service: Service::Gpt,
            }
            .to_string(),
            "You hold no valid GPT key, so the Strategist cannot take a GPT model. Store your \
             key on the API keys page, or choose a model of another provider."
        );
        assert_eq!(
            Invalid::SameProvider(Service::Claude).to_string(),
            "Claude would hold more than one role, which reduces independent review. Tick the \
             box under Team to choose that, or give each role to another provider."
        );
        assert!(Invalid::Pair.to_string().contains("BTCUSDT"));
        assert!(Invalid::Name.to_string().contains("at most 60 characters"));
    }
}
