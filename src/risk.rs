//! The Aggressive profile's safeguards (RSK-001 to RSK-009), and first of
//! them the Risk Guard (RSK-002): fixed program logic that every proposed
//! order passes before it is sent (DEC-009).
//!
//! No provider output reaches [`guard`]. It is given [`Facts`], which the
//! system read or computed, and the [`Plan`] that the system computed, and it
//! answers with a [`Verdict`] that names every rule the plan broke. The
//! decision record keeps the verdict (DEC-013). Nothing an AI role says can
//! make it pass: of a role's answer only the Strategist's confidence is
//! given, as a number.
//!
//! **The posture (RSK-001).** One profile, Aggressive, for every agent: an
//! agent acts on a confidence of 0.55 by default, risks a larger share of
//! its capital on a trade than a cautious profile would, opens long and
//! short on Futures and long only on Spot, and may open again right after a
//! stop-loss was hit: nothing here makes it wait. The limits of Table 3 are
//! in the configuration file (RSK-003), and `agents::settings` holds every
//! agent to them.
//!
//! **The rules**, each by the name that a refusal carries:
//!
//! | Rule | Asked of | Refuses |
//! |---|---|---|
//! | `halted` | open | while new positions are halted for the service (RSK-008) |
//! | `exchange` | open | while the exchange is down or under maintenance, or does not trade the pair (EXC-012) |
//! | `daily_loss`, `max_drawdown` | open | once the agent has reached the limit (RSK-006) |
//! | `settings` | open, adjust | a setting of the agent outside the limits in force (RSK-003) |
//! | `confidence` | open, adjust | a Strategist less confident than the agent's minimum |
//! | `position` | open, adjust | a second position, or orders for a position that is not there |
//! | `spot_short` | open | a short on Spot (RSK-001) |
//! | `stop_loss`, `take_profit` | open, adjust | one that is missing or on the wrong side (RSK-004) |
//! | `reward_to_risk` | open | a ratio below the agent's minimum |
//! | `risk_per_trade` | open, adjust | a loss at the stop-loss above the agent's risk per trade |
//! | `leverage` | open | any on Spot, and more than the agent's on Futures |
//! | `capital` | open | a margin above the capital that is free (AGT-010) |
//! | `liquidation` | open, adjust | on Futures, a stop-loss too close to the liquidation price (RSK-005) |
//! | `trading_rules` | open, adjust | a price or quantity off its step, an order below the least value, or rules that are not known (RSK-002) |
//! | `plan` | open, adjust | a plan that lacks what the rules are checked on |
//!
//! A close is never refused: it takes risk away, whatever the limits, the
//! halt and the confidence are. An adjust that moves the stop-loss no
//! further from the entry than it rests now is not held to `risk_per_trade`
//! and `liquidation`: tightening a stop-loss is always allowed.
//!
//! What is unknown fails closed. Without the exchange's trading rules no
//! plan to open or adjust passes. A cycle reads them with its market data
//! (EXC-003), and `decisions` forms the plan to them before the guard sees
//! it.
//!
//! Beside the guard:
//!
//! - [`limits`]: where an agent stands against its daily loss limit and its
//!   maximum drawdown (RSK-006). `agents` pauses and stops by it.
//! - [`halt`]: the halt of new positions for the whole service (RSK-008).
//! - [`execution`]: the stop-loss deadline and the bound of a market order
//!   (RSK-004, RSK-007), which `orders` applies where an order is sent.
//!
//! No function of this service withdraws or transfers funds (RSK-009): the
//! exchange contract has none, and a test of the Binance adapter holds it to
//! the endpoints it may call.

pub mod execution;
pub mod halt;
pub mod limits;

use sea_orm::prelude::Decimal;
use serde_json::{Value, json};

use self::limits::Standing;
use crate::{
    agents::settings::{self, written},
    config::RiskSettings,
    db::entity::{
        agent,
        decision::Action,
        trade::{self, Direction},
    },
    decisions::{sizing::Size, snapshot::leverage_of},
    exchange::{MarketType, TradingRules},
};

/// What a cycle would do, as the system computed it from a proposal that
/// the Risk Reviewer approved: the action, its levels and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Never hold: a cycle that holds orders nothing.
    pub action: Action,
    /// Of the position that is opened. None for a close or an adjust.
    pub direction: Option<Direction>,
    /// Whether an entry rests in the book at `entry_price`. None where
    /// nothing is opened.
    pub entry_at_limit: Option<bool>,
    /// The price of a limit entry, or the price at the decision for a market
    /// entry.
    pub entry_price: Option<Decimal>,
    pub stop_loss: Option<Decimal>,
    pub take_profit: Option<Decimal>,
    /// Of the position that is opened.
    pub size: Option<Size>,
}

impl Plan {
    /// The plan as a decision record holds it. Prices are text, so that
    /// they stay exact (DB-006).
    pub fn to_json(&self) -> Value {
        json!({
            "direction": self.direction.map(|direction| match direction {
                Direction::Long => "long",
                Direction::Short => "short",
            }),
            "entry_type": self.entry_at_limit.map(|limit| if limit { "limit" } else { "market" }),
            "entry_price": self.entry_price.map(written),
            "stop_loss": self.stop_loss.map(written),
            "take_profit": self.take_profit.map(written),
            "size": self.size.as_ref().map(Size::to_json),
        })
    }
}

/// One reason why the Risk Guard did not pass a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The rule, by a name that does not change.
    pub rule: &'static str,
    /// For the user.
    pub detail: String,
}

/// The Risk Guard's result for one plan (RSK-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub passed: bool,
    /// Every rule that the plan broke. Empty if it passed.
    pub refusals: Vec<Refusal>,
}

impl Verdict {
    /// The verdict as a decision record holds it.
    pub fn to_json(&self) -> Value {
        let refusals: Vec<Value> = self
            .refusals
            .iter()
            .map(|refusal| json!({ "rule": refusal.rule, "detail": refusal.detail }))
            .collect();
        json!({ "passed": self.passed, "refusals": refusals })
    }

    /// Whether `stored`, a verdict as a decision record holds it, names a
    /// rule that is checked on the stop-loss of the plan: see
    /// [`rule::ON_THE_STOP_LOSS`] (SLX-008).
    pub fn refused_the_stop_loss(stored: &Value) -> bool {
        let named = |refusal: &Value| {
            let rule = refusal.get("rule").and_then(Value::as_str);
            rule.is_some_and(|rule| rule::ON_THE_STOP_LOSS.contains(&rule))
        };
        let refusals = stored.get("refusals").and_then(Value::as_array);
        refusals.is_some_and(|refusals| refusals.iter().any(named))
    }
}

/// The rules of the Risk Guard, by the names that a refusal carries and a
/// decision record keeps. A name never changes what it means.
pub mod rule {
    /// New positions are halted for the whole service (RSK-008).
    pub const HALTED: &str = "halted";
    /// The exchange is down or under maintenance, or does not trade the
    /// pair now (EXC-012).
    pub const EXCHANGE: &str = "exchange";
    /// The agent has reached its daily loss limit (RSK-006).
    pub const DAILY_LOSS: &str = "daily_loss";
    /// The agent has reached its maximum drawdown (RSK-006).
    pub const MAX_DRAWDOWN: &str = "max_drawdown";
    /// A setting of the agent is outside the limits in force (RSK-003).
    pub const SETTINGS: &str = "settings";
    /// The Strategist is less confident than the agent's minimum.
    pub const CONFIDENCE: &str = "confidence";
    /// A second position, or orders for a position that is not there.
    pub const POSITION: &str = "position";
    /// A short on Spot (RSK-001).
    pub const SPOT_SHORT: &str = "spot_short";
    /// No stop-loss, or one on the wrong side (RSK-004).
    pub const STOP_LOSS: &str = "stop_loss";
    /// No take-profit, or one on the wrong side.
    pub const TAKE_PROFIT: &str = "take_profit";
    /// The reward-to-risk ratio is below the agent's minimum.
    pub const REWARD_TO_RISK: &str = "reward_to_risk";
    /// The loss at the stop-loss is above the agent's risk per trade.
    pub const RISK_PER_TRADE: &str = "risk_per_trade";
    /// Leverage on Spot, or more than the agent's on Futures.
    pub const LEVERAGE: &str = "leverage";
    /// The margin is above the capital that is free (AGT-010).
    pub const CAPITAL: &str = "capital";
    /// The stop-loss is too close to the liquidation price (RSK-005).
    pub const LIQUIDATION: &str = "liquidation";
    /// The exchange's trading rules are broken or not known (RSK-002).
    pub const TRADING_RULES: &str = "trading_rules";
    /// The plan lacks what the rules are checked on.
    pub const PLAN: &str = "plan";

    /// The rules that are checked on the stop-loss of a plan: one that is
    /// missing, on the wrong side or beyond the price, one that would lose
    /// more than the agent's risk per trade, and one too close to the
    /// liquidation price (RSK-002, RSK-005). A plan that breaks one of them
    /// counts as a stop-loss that the Risk Guard refused (SLX-008). Every
    /// other rule refuses a plan whatever its stop-loss is.
    pub const ON_THE_STOP_LOSS: [&str; 3] = [STOP_LOSS, RISK_PER_TRADE, LIQUIDATION];
}

/// What the Risk Guard is told beside the plan. The system read all of it
/// from its own records, the configuration file and the exchange, or
/// computed it. No text of a provider is among it (RSK-002).
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    pub agent: &'a agent::Model,
    /// The limits in force (RSK-003).
    pub limits: &'a RiskSettings,
    /// The Strategist's confidence in its proposal, from 0 to 1.
    pub confidence: Decimal,
    /// The agent's open position.
    pub position: Option<&'a trade::Model>,
    /// The price at which the stop-loss order of the open position rests.
    pub resting_stop_loss: Option<Decimal>,
    /// What the open position ties up of the agent's capital.
    pub committed: Decimal,
    /// The current price of the pair.
    pub price: Decimal,
    /// Where the agent stands against its two loss limits (RSK-006).
    pub standing: Standing,
    /// Whether new positions are halted for the whole service (RSK-008).
    pub halted: bool,
    /// Whether the exchange trades the pair now: its market is up, not
    /// under maintenance, and lists the pair as trading (EXC-012).
    pub exchange_open: bool,
    /// The exchange's trading rules for the pair. None while they are not
    /// known: then nothing is opened or adjusted.
    pub rules: Option<&'a TradingRules>,
}

/// Checks `plan` against `facts` (RSK-002). Every rule that the plan breaks
/// is in the verdict, in the order that the rules are checked in. That is
/// the order of the table above, but for two things: a stop-loss or a
/// take-profit that is missing is found before one on the wrong side, and
/// `plan` between the two, before the rules that are checked on the levels
/// and the size.
///
/// Fixed program logic: the same facts and the same plan give the same
/// verdict, and nothing else is read.
pub fn guard(facts: &Facts, plan: &Plan) -> Verdict {
    let mut found = Found(Vec::new());
    match plan.action {
        // To hold orders nothing, and a close takes risk away.
        Action::Hold | Action::Close => {}
        Action::OpenLong => opening(facts, plan, Direction::Long, &mut found),
        Action::OpenShort => opening(facts, plan, Direction::Short, &mut found),
        Action::Adjust => adjusting(facts, plan, &mut found),
    }
    Verdict {
        passed: found.0.is_empty(),
        refusals: found.0,
    }
}

/// The refusals so far.
struct Found(Vec<Refusal>);

impl Found {
    fn refuse(&mut self, rule: &'static str, detail: impl Into<String>) {
        let detail = detail.into();
        self.0.push(Refusal { rule, detail });
    }
}

/// A price or a quantity that is one: above zero.
fn positive(number: Option<Decimal>) -> Option<Decimal> {
    number.filter(|number| *number > Decimal::ZERO)
}

/// How far `price` is from `entry` on the side where a position of
/// `direction` loses. Negative on the side where it wins.
fn adverse(direction: Direction, entry: Decimal, price: Decimal) -> Decimal {
    match direction {
        Direction::Long => entry - price,
        Direction::Short => price - entry,
    }
}

/// An amount as a refusal shows it.
fn amount(value: Decimal) -> String {
    written(value.round_dp(8))
}

/// The risk per trade that holds for the agent, as a percentage: its own,
/// and no more than the limit of the service.
fn risk_per_trade(facts: &Facts) -> Decimal {
    let limit = facts.limits.risk_per_trade_percent.max;
    facts.agent.risk_per_trade_percent.min(limit)
}

/// The rules that an open and an adjust share: the agent's settings are
/// within the limits, and the Strategist is confident enough.
fn settings_and_confidence(facts: &Facts, found: &mut Found) {
    let Facts { agent, limits, .. } = *facts;
    for outside in settings::outside_limits(agent, limits) {
        let detail = format!("A setting of the agent is outside the limits in force. {outside}");
        found.refuse(rule::SETTINGS, detail);
    }
    let least = agent.min_confidence.max(limits.min_confidence.min);
    if facts.confidence < least {
        let detail = format!(
            "The Strategist's confidence is {}, below the agent's minimum of {}.",
            written(facts.confidence),
            written(least)
        );
        found.refuse(rule::CONFIDENCE, detail);
    }
}

/// The loss at `stop_loss` of `quantity` entered at `entry` is no more than
/// the agent's risk per trade allows.
fn within_risk(
    facts: &Facts,
    direction: Direction,
    quantity: Decimal,
    entry: Decimal,
    stop_loss: Decimal,
    found: &mut Found,
) {
    let percent = risk_per_trade(facts);
    let loss = quantity * adverse(direction, entry, stop_loss);
    // Compared as amounts, so that nothing is rounded.
    if loss * Decimal::ONE_HUNDRED > facts.agent.allocated_capital * percent {
        let allowed = facts.agent.allocated_capital * percent / Decimal::ONE_HUNDRED;
        let detail = format!(
            "The position would lose {} at its stop-loss. The agent's risk per trade is {}% of \
             its allocated capital, which is {}.",
            amount(loss),
            written(percent),
            amount(allowed)
        );
        found.refuse(rule::RISK_PER_TRADE, detail);
    }
}

/// RSK-005: on Futures, the stop-loss of a position entered at `entry` with
/// `leverage` is closer to the entry than the liquidation price, by the
/// safety margin.
///
/// The liquidation price is estimated as `decisions::sizing` does: where the
/// loss has used up the margin. The exchange's maintenance margin and fees
/// bring the real price closer to the entry, which the safety margin is
/// for.
fn clear_of_liquidation(
    facts: &Facts,
    direction: Direction,
    leverage: u32,
    entry: Decimal,
    stop_loss: Decimal,
    found: &mut Found,
) {
    if facts.agent.market_type != MarketType::Futures {
        return;
    }
    let to_liquidation = entry / Decimal::from(leverage.max(1));
    let usable = Decimal::ONE_HUNDRED - facts.limits.liquidation_safety_percent;
    let allowed = to_liquidation * usable / Decimal::ONE_HUNDRED;
    let distance = adverse(direction, entry, stop_loss);
    if distance > allowed {
        let detail = format!(
            "The stop-loss is {} from the entry price. At {leverage}x the position is liquidated \
             about {} from it, and a stop-loss may use {}% of that distance, which is {}.",
            amount(distance),
            amount(to_liquidation),
            written(usable),
            amount(allowed)
        );
        found.refuse(rule::LIQUIDATION, detail);
    }
}

/// RSK-002: the orders of the plan are ones that the exchange takes. Their
/// `prices`, each with its name, are on the price step. `quantity` is on the
/// quantity step, and at the lowest of `valued_at` it is worth the least
/// that an order may be.
fn within_trading_rules(
    facts: &Facts,
    prices: &[(&str, Option<Decimal>)],
    quantity: Option<Decimal>,
    valued_at: &[Option<Decimal>],
    found: &mut Found,
) {
    let Some(rules) = facts.rules else {
        let detail = "The exchange's trading rules for the pair are not known, and no order is \
                      formed without them.";
        return found.refuse(rule::TRADING_RULES, detail);
    };
    let steps = [rules.price_step, rules.quantity_step];
    if steps.iter().any(|step| *step <= Decimal::ZERO) || rules.min_order_value < Decimal::ZERO {
        let detail = "The exchange's trading rules for the pair cannot be used: a step is not \
                      above zero, or the least value of an order is below zero.";
        return found.refuse(rule::TRADING_RULES, detail);
    }
    for (name, price) in prices {
        if let Some(price) = price.filter(|price| !(price % rules.price_step).is_zero()) {
            let detail = format!(
                "The {name} of {} is not a multiple of the price step of the pair, which is {}.",
                written(price),
                written(rules.price_step)
            );
            found.refuse(rule::TRADING_RULES, detail);
        }
    }
    let Some(quantity) = quantity else {
        return;
    };
    if !(quantity % rules.quantity_step).is_zero() {
        let detail = format!(
            "The quantity of {} is not a multiple of the quantity step of the pair, which is {}.",
            written(quantity),
            written(rules.quantity_step)
        );
        found.refuse(rule::TRADING_RULES, detail);
    }
    let lowest = valued_at.iter().flatten().min();
    if let Some(value) = lowest.map(|lowest| quantity * lowest)
        && value < rules.min_order_value
    {
        let detail = format!(
            "An order of the plan would be worth {}. The least that the exchange takes for the \
             pair is {}.",
            amount(value),
            written(rules.min_order_value)
        );
        found.refuse(rule::TRADING_RULES, detail);
    }
}

/// The rules for a plan that opens a position of `direction`.
fn opening(facts: &Facts, plan: &Plan, direction: Direction, found: &mut Found) {
    let Facts {
        agent,
        limits,
        standing,
        ..
    } = *facts;
    if facts.halted {
        let detail = "New positions are halted for the whole service. Open positions are managed \
                      as before.";
        found.refuse(rule::HALTED, detail);
    }
    if !facts.exchange_open {
        let detail = "The exchange is down or under maintenance, or does not trade the pair \
                      now. No position is opened until it does. Open positions are managed as \
                      far as the exchange allows.";
        found.refuse(rule::EXCHANGE, detail);
    }
    if standing.daily_loss_reached(agent, limits) {
        let detail = format!(
            "The agent has lost {}% of its allocated capital in this UTC day, and its daily loss \
             limit is {}%.",
            written(standing.loss_today_percent(agent)),
            written(limits::daily_loss_limit(agent, limits))
        );
        found.refuse(rule::DAILY_LOSS, detail);
    }
    if standing.max_drawdown_reached(agent, limits) {
        let detail = format!(
            "The agent's drawdown is {}% of its allocated capital, and its maximum drawdown is \
             {}%.",
            written(standing.drawdown_percent(agent)),
            written(limits::max_drawdown_limit(agent, limits))
        );
        found.refuse(rule::MAX_DRAWDOWN, detail);
    }
    settings_and_confidence(facts, found);
    if facts.position.is_some() {
        let detail = "The agent holds a position already, and it holds one at most.";
        found.refuse(rule::POSITION, detail);
    }
    if agent.market_type == MarketType::Spot && direction == Direction::Short {
        let detail = "A position on Spot is long. Short positions are for Futures.";
        found.refuse(rule::SPOT_SHORT, detail);
    }

    // RSK-004: no position without a stop-loss.
    let stop_loss = positive(plan.stop_loss);
    if stop_loss.is_none() {
        let detail = "The plan has no stop-loss, and no position is opened without one.";
        found.refuse(rule::STOP_LOSS, detail);
    }
    let take_profit = positive(plan.take_profit);
    if take_profit.is_none() {
        found.refuse(rule::TAKE_PROFIT, "The plan has no take-profit.");
    }
    let entry = positive(plan.entry_price);
    let size = plan.size.as_ref();
    let quantity = positive(size.map(|size| size.quantity));
    let price = positive(Some(facts.price));
    if plan.direction != Some(direction) {
        let detail = "The direction of the plan is not that of its action.";
        found.refuse(rule::PLAN, detail);
    }
    if entry.is_none() {
        found.refuse(rule::PLAN, "The plan has no entry price.");
    }
    if price.is_none() {
        found.refuse(rule::PLAN, "The current price of the pair is not known.");
    }
    if quantity.is_none() {
        let detail = "The plan has no quantity: at its prices, the agent's capital carries no \
                      position.";
        found.refuse(rule::PLAN, detail);
    }

    // The levels are on their sides of the entry. A stop-loss beyond the
    // current price would be hit as soon as a limit order is filled there.
    let mut stop_loses = false;
    if let (Some(entry), Some(stop_loss)) = (entry, stop_loss) {
        let hit_at_once =
            price.is_some_and(|price| adverse(direction, price, stop_loss) <= Decimal::ZERO);
        if adverse(direction, entry, stop_loss) <= Decimal::ZERO {
            let detail = match direction {
                Direction::Long => "The stop-loss of a long position is below its entry price.",
                Direction::Short => "The stop-loss of a short position is above its entry price.",
            };
            found.refuse(rule::STOP_LOSS, detail);
        } else if hit_at_once {
            let detail = match direction {
                Direction::Long => {
                    "The stop-loss of a long position is below the current price. Above it, it \
                     would be hit at once."
                }
                Direction::Short => {
                    "The stop-loss of a short position is above the current price. Below it, it \
                     would be hit at once."
                }
            };
            found.refuse(rule::STOP_LOSS, detail);
        } else {
            stop_loses = true;
        }
    }
    let mut target_wins = false;
    if let (Some(entry), Some(take_profit)) = (entry, take_profit) {
        if adverse(direction, entry, take_profit) >= Decimal::ZERO {
            let detail = match direction {
                Direction::Long => "The take-profit of a long position is above its entry price.",
                Direction::Short => "The take-profit of a short position is below its entry price.",
            };
            found.refuse(rule::TAKE_PROFIT, detail);
        } else {
            target_wins = true;
        }
    }

    if let (Some(entry), Some(stop_loss), Some(take_profit), true, true) =
        (entry, stop_loss, take_profit, stop_loses, target_wins)
    {
        // Computed again here, whatever the plan says of it.
        let ratio = adverse(direction, take_profit, entry) / adverse(direction, entry, stop_loss);
        let least = agent.min_reward_to_risk.max(limits.min_reward_to_risk.min);
        if ratio < least {
            let detail = format!(
                "The reward-to-risk ratio is {}, below the agent's minimum of {}.",
                written(ratio.round_dp(4)),
                written(least)
            );
            found.refuse(rule::REWARD_TO_RISK, detail);
        }
    }
    if let (Some(entry), Some(stop_loss), Some(quantity), true) =
        (entry, stop_loss, quantity, stop_loses)
    {
        within_risk(facts, direction, quantity, entry, stop_loss, found);
    }

    if let Some(size) = size {
        let most = match agent.market_type {
            MarketType::Spot => 1,
            MarketType::Futures => leverage_of(agent).min(limits.leverage.max.get()),
        };
        if size.leverage < 1 || size.leverage > most {
            let detail = match agent.market_type {
                MarketType::Spot => "A position on Spot has no leverage.".to_owned(),
                MarketType::Futures => format!(
                    "The plan has a leverage of {}x. The agent's leverage is {most}x.",
                    size.leverage
                ),
            };
            found.refuse(rule::LEVERAGE, detail);
        }
        if let (Some(entry), Some(quantity)) = (entry, quantity) {
            // AGT-010: no more than the allocated capital, whatever else
            // the account holds.
            let margin = quantity * entry / Decimal::from(size.leverage.max(1));
            let free = (agent.allocated_capital - facts.committed).max(Decimal::ZERO);
            if margin > free {
                let detail = format!(
                    "The position would tie up {}, and {} of the agent's allocated capital is \
                     free.",
                    amount(margin),
                    amount(free)
                );
                found.refuse(rule::CAPITAL, detail);
            }
        }
        if let (Some(entry), Some(stop_loss), true) = (entry, stop_loss, stop_loses) {
            clear_of_liquidation(facts, direction, size.leverage, entry, stop_loss, found);
        }
    }

    // A market order has no price of its own.
    let limit = entry.filter(|_| plan.entry_at_limit == Some(true));
    let prices = [
        ("entry price", limit),
        ("stop-loss", stop_loss),
        ("take-profit", take_profit),
    ];
    let valued_at = [entry, stop_loss, take_profit];
    within_trading_rules(facts, &prices, quantity, &valued_at, found);
}

/// The rules for a plan that moves the stop-loss and the take-profit of the
/// open position.
fn adjusting(facts: &Facts, plan: &Plan, found: &mut Found) {
    settings_and_confidence(facts, found);
    if facts.position.is_none() {
        let detail = "The agent holds no position whose orders could be moved.";
        found.refuse(rule::POSITION, detail);
    }
    // RSK-004: a position is not left without a stop-loss.
    let stop_loss = positive(plan.stop_loss);
    if stop_loss.is_none() {
        let detail = "The plan has no stop-loss, and a position is not left without one.";
        found.refuse(rule::STOP_LOSS, detail);
    }
    let take_profit = positive(plan.take_profit);
    if take_profit.is_none() {
        found.refuse(rule::TAKE_PROFIT, "The plan has no take-profit.");
    }
    let price = positive(Some(facts.price));
    if price.is_none() {
        found.refuse(rule::PLAN, "The current price of the pair is not known.");
    }

    if let Some(position) = facts.position {
        let direction = position.direction;
        // A protective order on the wrong side of the price is filled at
        // once.
        if let (Some(price), Some(stop_loss)) = (price, stop_loss)
            && adverse(direction, price, stop_loss) <= Decimal::ZERO
        {
            let detail = match direction {
                Direction::Long => "The stop-loss of a long position is below the current price.",
                Direction::Short => "The stop-loss of a short position is above the current price.",
            };
            found.refuse(rule::STOP_LOSS, detail);
        }
        if let (Some(price), Some(take_profit)) = (price, take_profit)
            && adverse(direction, price, take_profit) >= Decimal::ZERO
        {
            let detail = match direction {
                Direction::Long => "The take-profit of a long position is above the current price.",
                Direction::Short => {
                    "The take-profit of a short position is below the current price."
                }
            };
            found.refuse(rule::TAKE_PROFIT, detail);
        }
        // A stop-loss that moves no further from the entry than it rests
        // now adds no risk. Any other is held to what an entry is held to.
        let entry = position.entry_price;
        let tightens = stop_loss
            .zip(facts.resting_stop_loss)
            .is_some_and(|(to, from)| {
                adverse(direction, entry, to) <= adverse(direction, entry, from)
            });
        if let Some(stop_loss) = stop_loss.filter(|_| !tightens) {
            within_risk(facts, direction, position.quantity, entry, stop_loss, found);
            let leverage = leverage_of(facts.agent);
            clear_of_liquidation(facts, direction, leverage, entry, stop_loss, found);
        }
    }

    let prices = [("stop-loss", stop_loss), ("take-profit", take_profit)];
    let quantity = facts.position.map(|position| position.quantity);
    within_trading_rules(facts, &prices, quantity, &[stop_loss, take_profit], found);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Settings,
        decisions::{
            sizing::{self, Levels},
            snapshot::tests::{agent, position},
        },
        scheduler::Timeframe,
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// Everything that a check is given, as a test owns it. As it is made,
    /// a sound plan passes: an agent with 1000 of capital that risks 2% a
    /// trade at up to 5x, a confident Strategist, no position, a price of
    /// 50000 and no loss so far.
    struct Case {
        agent: agent::Model,
        settings: Settings,
        confidence: Decimal,
        position: Option<trade::Model>,
        resting_stop_loss: Option<Decimal>,
        committed: Decimal,
        price: Decimal,
        standing: Standing,
        halted: bool,
        exchange_open: bool,
        rules: Option<TradingRules>,
    }

    impl Case {
        fn of(market: MarketType) -> Self {
            Self {
                agent: agent(market, Timeframe::H1),
                settings: testutil::settings(),
                confidence: decimal("0.7"),
                position: None,
                resting_stop_loss: None,
                committed: Decimal::ZERO,
                price: decimal("50000"),
                standing: Standing::default(),
                halted: false,
                exchange_open: true,
                rules: Some(TradingRules {
                    price_step: decimal("0.1"),
                    quantity_step: decimal("0.00000001"),
                    min_order_value: decimal("100"),
                }),
            }
        }

        fn futures() -> Self {
            Self::of(MarketType::Futures)
        }

        /// A Futures agent that holds the position of the snapshot tests:
        /// 0.04 entered at 49000, with its stop-loss resting at 48500.
        fn holding(direction: Direction) -> Self {
            let case = Self::futures();
            let position = position(&case.agent, direction);
            let resting = match direction {
                Direction::Long => "48500",
                Direction::Short => "49500",
            };
            Self {
                committed: position.quantity * position.entry_price / Decimal::from(5),
                position: Some(position),
                resting_stop_loss: Some(decimal(resting)),
                price: decimal("49000"),
                ..case
            }
        }

        fn facts(&self) -> Facts<'_> {
            Facts {
                agent: &self.agent,
                limits: &self.settings.risk,
                confidence: self.confidence,
                position: self.position.as_ref(),
                resting_stop_loss: self.resting_stop_loss,
                committed: self.committed,
                price: self.price,
                standing: self.standing,
                halted: self.halted,
                exchange_open: self.exchange_open,
                rules: self.rules.as_ref(),
            }
        }

        /// The plan to open at the market that the system computes for
        /// these levels, as `decisions::plan_of` does.
        fn open(&self, direction: Direction, stop_loss: &str, take_profit: &str) -> Plan {
            let leverage = leverage_of(&self.agent);
            self.open_at(direction, None, stop_loss, take_profit, leverage)
        }

        fn open_at(
            &self,
            direction: Direction,
            limit: Option<&str>,
            stop_loss: &str,
            take_profit: &str,
            leverage: u32,
        ) -> Plan {
            let levels = Levels {
                direction,
                entry: limit.map_or(self.price, decimal),
                stop_loss: decimal(stop_loss),
                take_profit: decimal(take_profit),
            };
            let risk = self.agent.risk_per_trade_percent;
            let step = self
                .rules
                .as_ref()
                .map_or(decimal("0.00000001"), |rules| rules.quantity_step);
            let size = sizing::size(self.agent.allocated_capital, risk, leverage, &levels, step);
            Plan {
                action: match direction {
                    Direction::Long => Action::OpenLong,
                    Direction::Short => Action::OpenShort,
                },
                direction: Some(direction),
                entry_at_limit: Some(limit.is_some()),
                entry_price: Some(levels.entry),
                stop_loss: Some(levels.stop_loss),
                take_profit: Some(levels.take_profit),
                size: Some(size.unwrap()),
            }
        }

        /// The rules that the plan breaks, in the order of the verdict.
        fn broken(&self, plan: &Plan) -> Vec<&'static str> {
            let verdict = guard(&self.facts(), plan);
            assert_eq!(verdict.passed, verdict.refusals.is_empty());
            for refusal in &verdict.refusals {
                assert!(refusal.detail.ends_with('.'), "{}", refusal.detail);
            }
            verdict
                .refusals
                .iter()
                .map(|refusal| refusal.rule)
                .collect()
        }

        fn detail(&self, plan: &Plan) -> String {
            let verdict = guard(&self.facts(), plan);
            assert_eq!(verdict.refusals.len(), 1, "{:?}", verdict.refusals);
            verdict.refusals[0].detail.clone()
        }
    }

    fn adjust(stop_loss: &str, take_profit: &str) -> Plan {
        Plan {
            action: Action::Adjust,
            direction: None,
            entry_at_limit: None,
            entry_price: None,
            stop_loss: Some(decimal(stop_loss)),
            take_profit: Some(decimal(take_profit)),
            size: None,
        }
    }

    fn close() -> Plan {
        Plan {
            action: Action::Close,
            direction: None,
            entry_at_limit: None,
            entry_price: None,
            stop_loss: None,
            take_profit: None,
            size: None,
        }
    }

    /// The service with `setting` in place of what the template holds.
    fn settings_with(template: &str, setting: &str) -> Settings {
        let text = testutil::config_text();
        assert!(text.contains(template), "{template}");
        Settings::parse(&text.replace(template, setting)).unwrap()
    }

    const NONE: [&str; 0] = [];

    /// RSK-001, RSK-002: a sound plan passes: long and short on Futures,
    /// long on Spot, at the market and at a limit.
    #[test]
    fn a_sound_plan_passes() {
        let futures = Case::futures();
        let long = futures.open(Direction::Long, "49500", "51500");
        let verdict = guard(&futures.facts(), &long);
        assert!(verdict.passed);
        assert_eq!(verdict.to_json(), json!({ "passed": true, "refusals": [] }));
        // Sized by the risk: 0.04 at 5x ties up 400 of the 1000.
        let size = long.size.as_ref().unwrap();
        assert_eq!(
            (size.quantity, size.margin),
            (decimal("0.04"), decimal("400"))
        );

        let short = futures.open(Direction::Short, "50500", "48500");
        assert_eq!(futures.broken(&short), NONE);
        // At a limit, below and above the current price.
        let dip = futures.open_at(Direction::Long, Some("49800"), "49300", "51000", 5);
        assert_eq!(futures.broken(&dip), NONE);
        let rally = futures.open_at(Direction::Short, Some("50200"), "50700", "49000", 5);
        assert_eq!(futures.broken(&rally), NONE);

        // On Spot, the capital buys less than the risk asks for.
        let spot = Case::of(MarketType::Spot);
        let long = spot.open(Direction::Long, "49500", "51500");
        let size = long.size.as_ref().unwrap();
        assert!(size.capped_by_capital);
        assert_eq!((size.leverage, size.margin), (1, decimal("1000")));
        assert_eq!(spot.broken(&long), NONE);

        // As a decision record holds a plan.
        assert_eq!(
            close().to_json(),
            json!({
                "direction": null,
                "entry_type": null,
                "entry_price": null,
                "stop_loss": null,
                "take_profit": null,
                "size": null,
            })
        );
    }

    /// RSK-006, RSK-008: a close takes risk away, and nothing refuses it:
    /// not the halt, a limit that is reached, a low confidence, settings
    /// outside the limits or trading rules that are not known.
    #[test]
    fn a_close_is_never_refused() {
        let worst = Case {
            settings: settings_with(
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 2, max = 3 }",
            ),
            confidence: Decimal::ZERO,
            standing: Standing {
                loss_today: decimal("900"),
                drawdown: decimal("900"),
            },
            halted: true,
            exchange_open: false,
            rules: None,
            price: Decimal::ZERO,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(worst.broken(&close()), NONE);
        // Also where the records show no position: there is nothing to
        // refuse.
        let none = Case {
            position: None,
            ..worst
        };
        assert_eq!(none.broken(&close()), NONE);
        let hold = Plan {
            action: Action::Hold,
            ..close()
        };
        assert_eq!(none.broken(&hold), NONE);
    }

    /// RSK-008: while new positions are halted, none is opened. A position
    /// that is open is managed as before.
    #[test]
    fn no_position_is_opened_while_new_positions_are_halted() {
        let halted = Case {
            halted: true,
            ..Case::futures()
        };
        for direction in [Direction::Long, Direction::Short] {
            let (stop_loss, take_profit) = match direction {
                Direction::Long => ("49500", "51500"),
                Direction::Short => ("50500", "48500"),
            };
            let plan = halted.open(direction, stop_loss, take_profit);
            assert_eq!(halted.broken(&plan), [rule::HALTED]);
            assert!(
                halted
                    .detail(&plan)
                    .contains("halted for the whole service")
            );
        }
        let holding = Case {
            halted: true,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(holding.broken(&adjust("48700", "51000")), NONE);
        assert_eq!(holding.broken(&close()), NONE);
    }

    /// EXC-012: during an outage or a maintenance of the exchange, and while
    /// it does not trade the pair, no position is opened. A position that
    /// is open is managed as far as the exchange allows.
    #[test]
    fn no_position_is_opened_while_the_exchange_is_not_open() {
        let down = Case {
            exchange_open: false,
            ..Case::futures()
        };
        for direction in [Direction::Long, Direction::Short] {
            let (stop_loss, take_profit) = match direction {
                Direction::Long => ("49500", "51500"),
                Direction::Short => ("50500", "48500"),
            };
            let plan = down.open(direction, stop_loss, take_profit);
            assert_eq!(down.broken(&plan), [rule::EXCHANGE]);
            assert!(down.detail(&plan).contains("down or under maintenance"));
        }
        let holding = Case {
            exchange_open: false,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(holding.broken(&adjust("48700", "51000")), NONE);
        assert_eq!(holding.broken(&close()), NONE);
    }

    /// RSK-006: an agent that has reached its daily loss limit or its
    /// maximum drawdown opens nothing. It still protects what it holds.
    #[test]
    fn no_position_is_opened_past_a_loss_limit() {
        let lost = |loss_today: &str, drawdown: &str| Standing {
            loss_today: decimal(loss_today),
            drawdown: decimal(drawdown),
        };
        // 6% and 25% of 1000.
        for (standing, broken) in [
            (lost("59.99", "249.99"), vec![]),
            (lost("60", "60"), vec![rule::DAILY_LOSS]),
            (lost("0", "250"), vec![rule::MAX_DRAWDOWN]),
            (
                lost("75.5", "300"),
                vec![rule::DAILY_LOSS, rule::MAX_DRAWDOWN],
            ),
        ] {
            let case = Case {
                standing,
                ..Case::futures()
            };
            let plan = case.open(Direction::Long, "49500", "51500");
            assert_eq!(case.broken(&plan), broken, "{standing:?}");
            let holding = Case {
                standing,
                ..Case::holding(Direction::Long)
            };
            assert_eq!(holding.broken(&adjust("48700", "51000")), NONE);
        }
        let case = Case {
            standing: lost("75.5", "0"),
            ..Case::futures()
        };
        let plan = case.open(Direction::Long, "49500", "51500");
        assert_eq!(
            case.detail(&plan),
            "The agent has lost 7.55% of its allocated capital in this UTC day, and its daily \
             loss limit is 6%."
        );
        let case = Case {
            standing: lost("0", "300"),
            ..Case::futures()
        };
        assert_eq!(
            case.detail(&plan),
            "The agent's drawdown is 30% of its allocated capital, and its maximum drawdown is \
             25%."
        );
    }

    /// RSK-003: an agent whose settings are outside the limits in force
    /// opens and adjusts nothing. The operator may have lowered a limit
    /// since the agent was saved.
    #[test]
    fn settings_outside_the_limits_refuse_every_order_but_a_close() {
        let lowered = settings_with(
            "risk_per_trade_percent = { default = 2.0, max = 5.0 }",
            "risk_per_trade_percent = { default = 1.0, max = 1.5 }",
        );
        let case = Case {
            settings: lowered,
            ..Case::futures()
        };
        // Sized by the agent's 2%, which is more than the 1.5% in force.
        let plan = case.open(Direction::Long, "49500", "51500");
        assert_eq!(case.broken(&plan), [rule::SETTINGS, rule::RISK_PER_TRADE]);
        let verdict = guard(&case.facts(), &plan);
        assert_eq!(
            verdict.refusals[0].detail,
            "A setting of the agent is outside the limits in force. The risk per trade is a \
             percentage above 0 and at most 1.5."
        );

        // Each setting that is outside is named.
        let lowered = settings_with(
            "leverage = { default = 5, max = 10 }",
            "leverage = { default = 2, max = 3 }",
        );
        let raised = lowered.risk.min_confidence.min;
        let case = Case {
            settings: lowered,
            agent: agent::Model {
                min_confidence: raised - decimal("0.1"),
                ..Case::futures().agent
            },
            ..Case::holding(Direction::Long)
        };
        let adjusted = adjust("48700", "51000");
        assert_eq!(case.broken(&adjusted), [rule::SETTINGS, rule::SETTINGS]);
        assert_eq!(case.broken(&close()), NONE);
    }

    /// The Strategist's confidence is at least the agent's minimum, to open
    /// and to adjust. A close needs none.
    #[test]
    fn a_low_confidence_opens_and_adjusts_nothing() {
        for (confidence, passes) in [("0.55", true), ("0.5499", false), ("1", true), ("0", false)] {
            let case = Case {
                confidence: decimal(confidence),
                ..Case::futures()
            };
            let plan = case.open(Direction::Short, "50500", "48500");
            let broken = if passes {
                vec![]
            } else {
                vec![rule::CONFIDENCE]
            };
            assert_eq!(case.broken(&plan), broken, "{confidence}");
            let holding = Case {
                confidence: decimal(confidence),
                ..Case::holding(Direction::Short)
            };
            assert_eq!(holding.broken(&adjust("49300", "47000")), broken);
            assert_eq!(holding.broken(&close()), NONE);
        }
        let case = Case {
            confidence: decimal("0.50"),
            ..Case::futures()
        };
        let plan = case.open(Direction::Long, "49500", "51500");
        assert_eq!(
            case.detail(&plan),
            "The Strategist's confidence is 0.5, below the agent's minimum of 0.55."
        );
        // The agent's own minimum, where it asks for more.
        let careful = Case {
            agent: agent::Model {
                min_confidence: decimal("0.8"),
                ..Case::futures().agent
            },
            ..Case::futures()
        };
        assert_eq!(careful.broken(&plan), [rule::CONFIDENCE]);
    }

    /// AGT-010: an agent holds one position at most, and orders are moved
    /// only for a position that is there.
    #[test]
    fn a_plan_fits_the_position_that_is_held() {
        let holding = Case::holding(Direction::Long);
        let second = holding.open(Direction::Long, "48500", "50500");
        assert_eq!(holding.broken(&second), [rule::POSITION]);
        // The capital that the position ties up is not free either: 392 of
        // the 1000, and at 2x a second one would take 980.
        let second = holding.open_at(Direction::Long, None, "48500", "50500", 2);
        assert_eq!(holding.broken(&second), [rule::POSITION, rule::CAPITAL]);

        let none = Case {
            price: decimal("49000"),
            ..Case::futures()
        };
        assert_eq!(none.broken(&adjust("48700", "51000")), [rule::POSITION]);
        assert_eq!(
            none.detail(&adjust("48700", "51000")),
            "The agent holds no position whose orders could be moved."
        );
    }

    /// RSK-001: both directions on Futures, long only on Spot.
    #[test]
    fn a_short_is_for_futures() {
        let spot = Case::of(MarketType::Spot);
        let short = spot.open(Direction::Short, "50500", "48500");
        assert_eq!(spot.broken(&short), [rule::SPOT_SHORT]);
        assert_eq!(
            spot.detail(&short),
            "A position on Spot is long. Short positions are for Futures."
        );
        let futures = Case::futures();
        let short = futures.open(Direction::Short, "50500", "48500");
        assert_eq!(futures.broken(&short), NONE);
    }

    /// RSK-004: no position is opened without a stop-loss and a take-profit
    /// on their sides of the entry.
    #[test]
    fn a_position_is_opened_with_a_stop_loss_and_a_take_profit() {
        let case = Case::futures();
        let sound = case.open(Direction::Long, "49500", "51500");
        let without = |stop_loss: Option<&str>, take_profit: Option<&str>| Plan {
            stop_loss: stop_loss.map(decimal),
            take_profit: take_profit.map(decimal),
            ..sound.clone()
        };
        assert_eq!(
            case.broken(&without(None, Some("51500"))),
            [rule::STOP_LOSS]
        );
        assert_eq!(
            case.broken(&without(Some("0"), Some("51500"))),
            [rule::STOP_LOSS]
        );
        assert_eq!(
            case.broken(&without(Some("-49500"), Some("51500"))),
            [rule::STOP_LOSS]
        );
        assert_eq!(
            case.broken(&without(Some("49500"), None)),
            [rule::TAKE_PROFIT]
        );
        assert_eq!(
            case.broken(&without(Some("49500"), Some("0"))),
            [rule::TAKE_PROFIT]
        );
        assert_eq!(
            case.broken(&without(None, None)),
            [rule::STOP_LOSS, rule::TAKE_PROFIT]
        );
        assert_eq!(
            case.detail(&without(None, Some("51500"))),
            "The plan has no stop-loss, and no position is opened without one."
        );

        // On the wrong side of the entry, and at it.
        for stop_loss in ["50000", "50500"] {
            let plan = without(Some(stop_loss), Some("51500"));
            assert_eq!(case.broken(&plan), [rule::STOP_LOSS], "{stop_loss}");
        }
        for take_profit in ["50000", "49800"] {
            let plan = without(Some("49500"), Some(take_profit));
            assert_eq!(case.broken(&plan), [rule::TAKE_PROFIT], "{take_profit}");
        }
        let short = case.open(Direction::Short, "50500", "48500");
        let wrong = Plan {
            stop_loss: Some(decimal("49500")),
            take_profit: Some(decimal("50500")),
            ..short
        };
        assert_eq!(case.broken(&wrong), [rule::STOP_LOSS, rule::TAKE_PROFIT]);
        let verdict = guard(&case.facts(), &wrong);
        assert_eq!(
            verdict.refusals[0].detail,
            "The stop-loss of a short position is above its entry price."
        );
        assert_eq!(
            verdict.refusals[1].detail,
            "The take-profit of a short position is below its entry price."
        );

        // A limit order above the price is filled at the price: a stop-loss
        // between the two would be hit at once.
        let above = case.open_at(Direction::Long, Some("50800"), "50300", "52500", 5);
        assert_eq!(case.broken(&above), [rule::STOP_LOSS]);
        assert!(case.detail(&above).contains("hit at once"));
        let below = case.open_at(Direction::Short, Some("49200"), "49700", "47500", 5);
        assert_eq!(case.broken(&below), [rule::STOP_LOSS]);
    }

    /// The reward-to-risk ratio is computed again here, and is at least the
    /// agent's minimum.
    #[test]
    fn a_position_is_opened_at_the_minimum_reward_to_risk() {
        let case = Case::futures();
        // The stop-loss is 500 away, and the minimum is 1.2.
        for (take_profit, passes) in [("50600", true), ("50599.9", false), ("50100", false)] {
            let plan = case.open(Direction::Long, "49500", take_profit);
            let broken = if passes {
                vec![]
            } else {
                vec![rule::REWARD_TO_RISK]
            };
            assert_eq!(case.broken(&plan), broken, "{take_profit}");
        }
        for (take_profit, passes) in [("49400", true), ("49400.1", false)] {
            let plan = case.open(Direction::Short, "50500", take_profit);
            let broken = if passes {
                vec![]
            } else {
                vec![rule::REWARD_TO_RISK]
            };
            assert_eq!(case.broken(&plan), broken, "{take_profit}");
        }
        let plan = case.open(Direction::Long, "49500", "50599.9");
        assert_eq!(
            case.detail(&plan),
            "The reward-to-risk ratio is 1.1998, below the agent's minimum of 1.2."
        );
        // What the plan says of its ratio is not what is checked.
        let mut claimed = plan;
        claimed.size.as_mut().unwrap().reward_to_risk = decimal("3");
        assert_eq!(case.broken(&claimed), [rule::REWARD_TO_RISK]);
    }

    /// RSK-003: a position loses no more at its stop-loss than the agent's
    /// risk per trade, whatever the plan says of its risk.
    #[test]
    fn a_position_risks_no_more_than_the_risk_per_trade() {
        let case = Case::futures();
        let sound = case.open(Direction::Long, "49500", "51500");
        // 2% of 1000 is 20, and the stop-loss is 500 away: 0.04.
        let sized = |quantity: &str| {
            let mut plan = sound.clone();
            plan.size.as_mut().unwrap().quantity = decimal(quantity);
            plan
        };
        assert_eq!(case.broken(&sized("0.04")), NONE);
        assert_eq!(case.broken(&sized("0.01")), NONE);
        assert_eq!(case.broken(&sized("0.04000001")), [rule::RISK_PER_TRADE]);
        assert_eq!(
            case.detail(&sized("0.05")),
            "The position would lose 25 at its stop-loss. The agent's risk per trade is 2% of \
             its allocated capital, which is 20."
        );
        let short = case.open(Direction::Short, "50500", "48500");
        let mut larger = short;
        larger.size.as_mut().unwrap().quantity = decimal("0.041");
        assert_eq!(case.broken(&larger), [rule::RISK_PER_TRADE]);
    }

    /// RSK-003: no leverage on Spot, and no more than the agent's on
    /// Futures. A plan above it is refused, not brought down.
    #[test]
    fn a_position_is_opened_within_the_leverage_of_the_agent() {
        let futures = Case::futures();
        for (leverage, passes) in [(1, true), (5, true), (6, false), (10, false), (20, false)] {
            let plan = futures.open_at(Direction::Long, None, "49500", "51500", leverage);
            let broken = if passes { vec![] } else { vec![rule::LEVERAGE] };
            assert_eq!(futures.broken(&plan), broken, "{leverage}");
        }
        let plan = futures.open_at(Direction::Long, None, "49500", "51500", 6);
        assert_eq!(
            futures.detail(&plan),
            "The plan has a leverage of 6x. The agent's leverage is 5x."
        );
        let mut none = futures.open(Direction::Long, "49500", "51500");
        none.size.as_mut().unwrap().leverage = 0;
        assert!(futures.broken(&none).contains(&rule::LEVERAGE));

        // The limit of the service holds where the agent's setting is above
        // it.
        let lowered = Case {
            settings: settings_with(
                "leverage = { default = 5, max = 10 }",
                "leverage = { default = 2, max = 3 }",
            ),
            ..Case::futures()
        };
        let plan = lowered.open_at(Direction::Long, None, "49500", "51500", 4);
        assert_eq!(lowered.broken(&plan), [rule::SETTINGS, rule::LEVERAGE]);

        let spot = Case::of(MarketType::Spot);
        let mut leveraged = spot.open(Direction::Long, "49500", "51500");
        leveraged.size.as_mut().unwrap().leverage = 2;
        assert_eq!(spot.broken(&leveraged), [rule::LEVERAGE]);
        assert_eq!(
            spot.detail(&leveraged),
            "A position on Spot has no leverage."
        );
    }

    /// AGT-010: a position ties up no more than the capital of the agent
    /// that is free, whatever else the account holds.
    #[test]
    fn a_position_ties_up_no_more_than_the_free_capital() {
        let case = Case::futures();
        let sound = case.open(Direction::Long, "49500", "51500");
        let with = |quantity: &str, leverage: u32| {
            let mut plan = sound.clone();
            let size = plan.size.as_mut().unwrap();
            size.quantity = decimal(quantity);
            size.leverage = leverage;
            plan
        };
        // At 1x, 0.02 is worth the 1000 that the agent has.
        assert_eq!(case.broken(&with("0.02", 1)), NONE);
        assert_eq!(case.broken(&with("0.02000001", 1)), [rule::CAPITAL]);
        assert_eq!(case.broken(&with("0.04", 2)), NONE);
        assert_eq!(
            case.detail(&with("0.03", 1)),
            "The position would tie up 1500, and 1000 of the agent's allocated capital is free."
        );

        // What is committed already is not free.
        let committed = Case {
            committed: decimal("700"),
            ..Case::futures()
        };
        assert_eq!(committed.broken(&with("0.03", 5)), NONE);
        assert_eq!(committed.broken(&with("0.04", 5)), [rule::CAPITAL]);
        let all = Case {
            committed: decimal("1200"),
            ..Case::futures()
        };
        assert!(
            all.detail(&with("0.01", 5))
                .contains("and 0 of the agent's")
        );
    }

    /// RSK-005: on Futures, the stop-loss is closer to the entry than the
    /// liquidation price by the safety margin.
    #[test]
    fn a_stop_loss_keeps_clear_of_the_liquidation_price() {
        // At 10x a position entered at 50000 is liquidated about 5000 away.
        // With a margin of 25%, a stop-loss uses 3750 of that.
        let agent = agent::Model {
            leverage: 10,
            ..Case::futures().agent
        };
        let case = Case {
            agent: agent.clone(),
            ..Case::futures()
        };
        for (stop_loss, take_profit, passes) in [
            ("46250", "55000", true),
            ("46249.9", "55000", false),
            ("45100", "56000", false),
        ] {
            let plan = case.open(Direction::Long, stop_loss, take_profit);
            let broken = if passes {
                vec![]
            } else {
                vec![rule::LIQUIDATION]
            };
            assert_eq!(case.broken(&plan), broken, "{stop_loss}");
        }
        for (stop_loss, passes) in [("53750", true), ("53750.1", false)] {
            let plan = case.open(Direction::Short, stop_loss, "45000");
            let broken = if passes {
                vec![]
            } else {
                vec![rule::LIQUIDATION]
            };
            assert_eq!(case.broken(&plan), broken, "{stop_loss}");
        }
        let plan = case.open(Direction::Long, "46000", "55000");
        assert_eq!(
            case.detail(&plan),
            "The stop-loss is 4000 from the entry price. At 10x the position is liquidated about \
             5000 from it, and a stop-loss may use 75% of that distance, which is 3750."
        );
        // The same stop-loss at a lower leverage is far enough: at 5x the
        // position is liquidated about 10000 away.
        let lower = case.open_at(Direction::Long, None, "46000", "55000", 5);
        assert_eq!(case.broken(&lower), NONE);

        // The margin is the one of the configuration file.
        let wider = Case {
            agent: agent.clone(),
            settings: settings_with(
                "liquidation_safety_percent = 25.0",
                "liquidation_safety_percent = 50",
            ),
            ..Case::futures()
        };
        let plan = wider.open(Direction::Long, "47500", "55000");
        assert_eq!(wider.broken(&plan), NONE);
        let plan = wider.open(Direction::Long, "47499.9", "55000");
        assert_eq!(wider.broken(&plan), [rule::LIQUIDATION]);

        // On Spot nothing is liquidated.
        let spot = Case::of(MarketType::Spot);
        let plan = spot.open(Direction::Long, "45000", "60000");
        assert_eq!(spot.broken(&plan), NONE);
    }

    /// RSK-002: every order of a plan is one that the exchange takes: its
    /// prices and its quantity on their steps, and worth the least that an
    /// order may be.
    #[test]
    fn a_plan_keeps_the_trading_rules_of_the_exchange() {
        let stepped = |quantity_step: &str, min_order_value: &str| Case {
            rules: Some(TradingRules {
                price_step: decimal("0.1"),
                quantity_step: decimal(quantity_step),
                min_order_value: decimal(min_order_value),
            }),
            ..Case::futures()
        };
        let case = stepped("0.001", "100");
        let sound = case.open(Direction::Long, "49500", "51500");
        assert_eq!(case.broken(&sound), NONE);

        // Prices off the step of 0.1. A market order has no price of its
        // own, and a limit order has.
        let off = Plan {
            stop_loss: Some(decimal("49500.05")),
            ..sound.clone()
        };
        assert_eq!(case.broken(&off), [rule::TRADING_RULES]);
        assert_eq!(
            case.detail(&off),
            "The stop-loss of 49500.05 is not a multiple of the price step of the pair, which \
             is 0.1."
        );
        let off = Plan {
            take_profit: Some(decimal("51500.01")),
            ..sound.clone()
        };
        assert!(case.detail(&off).starts_with("The take-profit of 51500.01"));
        let moved = Case {
            price: decimal("50000.123"),
            ..stepped("0.00000001", "100")
        };
        let market = moved.open(Direction::Long, "49500", "51500");
        assert_eq!(moved.broken(&market), NONE);
        let limit = moved.open_at(Direction::Long, Some("49800.123"), "49300", "51500", 5);
        assert_eq!(moved.broken(&limit), [rule::TRADING_RULES]);
        assert!(
            moved
                .detail(&limit)
                .starts_with("The entry price of 49800.123")
        );

        // A position is sized in whole quantity steps: 20 / 300 in steps of
        // 0.001. A quantity off the step is not passed.
        let mut odd = case.open(Direction::Long, "49700", "51500");
        assert_eq!(odd.size.as_ref().unwrap().quantity, decimal("0.066"));
        assert_eq!(case.broken(&odd), NONE);
        odd.size.as_mut().unwrap().quantity = decimal("0.06666666");
        assert_eq!(case.broken(&odd), [rule::TRADING_RULES]);
        assert_eq!(
            case.detail(&odd),
            "The quantity of 0.06666666 is not a multiple of the quantity step of the pair, \
             which is 0.001."
        );

        // The order that is worth least is the stop-loss of a long and the
        // take-profit of a short: 0.04 at 49500 is 1980.
        assert_eq!(stepped("0.001", "1980").broken(&sound), NONE);
        let least = stepped("0.001", "1980.01");
        assert_eq!(least.broken(&sound), [rule::TRADING_RULES]);
        assert_eq!(
            least.detail(&sound),
            "An order of the plan would be worth 1980. The least that the exchange takes for \
             the pair is 1980.01."
        );
        let short = case.open(Direction::Short, "50500", "48500");
        assert_eq!(stepped("0.001", "1940").broken(&short), NONE);
        assert_eq!(
            stepped("0.001", "1940.01").broken(&short),
            [rule::TRADING_RULES]
        );

        // Rules that are not known, or cannot be used, pass nothing.
        let unknown = Case {
            rules: None,
            ..Case::futures()
        };
        assert_eq!(unknown.broken(&sound), [rule::TRADING_RULES]);
        assert_eq!(
            unknown.detail(&sound),
            "The exchange's trading rules for the pair are not known, and no order is formed \
             without them."
        );
        let holding = Case {
            rules: None,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(
            holding.broken(&adjust("48700", "51000")),
            [rule::TRADING_RULES]
        );
        for (price_step, quantity_step) in [("0", "0.001"), ("0.1", "0"), ("-0.1", "0.001")] {
            let broken = Case {
                rules: Some(TradingRules {
                    price_step: decimal(price_step),
                    quantity_step: decimal(quantity_step),
                    min_order_value: decimal("100"),
                }),
                ..Case::futures()
            };
            assert_eq!(broken.broken(&sound), [rule::TRADING_RULES]);
            assert!(broken.detail(&sound).contains("cannot be used"));
        }
    }

    /// RSK-004, RSK-005: the stop-loss and the take-profit of an open
    /// position are moved to their sides of the current price. A stop-loss
    /// that moves away from the entry is held to what an entry is held to,
    /// and one that moves no further away is always allowed.
    #[test]
    fn protective_orders_are_moved_within_the_rules() {
        // Long 0.04 from 49000, with the price at 49000 and the stop-loss
        // resting at 48500: it loses 20, the agent's 2%.
        let long = Case::holding(Direction::Long);
        assert_eq!(long.broken(&adjust("48700", "51000")), NONE);
        assert_eq!(long.broken(&adjust("48500", "50000")), NONE);
        // Further away, it would lose more than the risk per trade.
        assert_eq!(
            long.broken(&adjust("48499.9", "51000")),
            [rule::RISK_PER_TRADE]
        );
        assert_eq!(
            long.detail(&adjust("48000", "51000")),
            "The position would lose 40 at its stop-loss. The agent's risk per trade is 2% of \
             its allocated capital, which is 20."
        );
        // Both are on their sides of the current price.
        assert_eq!(long.broken(&adjust("49000", "51000")), [rule::STOP_LOSS]);
        assert_eq!(long.broken(&adjust("49100", "51000")), [rule::STOP_LOSS]);
        assert_eq!(long.broken(&adjust("48700", "49000")), [rule::TAKE_PROFIT]);
        assert_eq!(long.broken(&adjust("48700", "48900")), [rule::TAKE_PROFIT]);
        // And both are there.
        let mut bare = adjust("48700", "51000");
        bare.stop_loss = None;
        assert_eq!(long.broken(&bare), [rule::STOP_LOSS]);
        assert_eq!(
            long.detail(&bare),
            "The plan has no stop-loss, and a position is not left without one."
        );
        let mut bare = adjust("48700", "51000");
        bare.take_profit = None;
        assert_eq!(long.broken(&bare), [rule::TAKE_PROFIT]);

        // Once the price has risen, the stop-loss follows it past the
        // entry, where it loses nothing.
        let risen = Case {
            price: decimal("50400"),
            ..Case::holding(Direction::Long)
        };
        assert_eq!(risen.broken(&adjust("49800", "52000")), NONE);

        // A short, the other way around.
        let short = Case::holding(Direction::Short);
        assert_eq!(short.broken(&adjust("49300", "47000")), NONE);
        assert_eq!(
            short.broken(&adjust("49500.1", "47000")),
            [rule::RISK_PER_TRADE]
        );
        assert_eq!(short.broken(&adjust("48900", "47000")), [rule::STOP_LOSS]);
        assert_eq!(short.broken(&adjust("49300", "49100")), [rule::TAKE_PROFIT]);

        // Without a stop-loss that rests, the new one is held to the risk
        // per trade: at 48500 it loses the 20 exactly.
        let unprotected = Case {
            resting_stop_loss: None,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(unprotected.broken(&adjust("48500", "51000")), NONE);
        assert_eq!(
            unprotected.broken(&adjust("48499.9", "51000")),
            [rule::RISK_PER_TRADE]
        );

        // A stop-loss that rests too far away may always come closer, and
        // may not go further.
        let far = Case {
            resting_stop_loss: Some(decimal("41000")),
            ..Case::holding(Direction::Long)
        };
        assert_eq!(far.broken(&adjust("41000", "51000")), NONE);
        assert_eq!(far.broken(&adjust("44000", "51000")), NONE);
        assert_eq!(
            far.broken(&adjust("40999.9", "51000")),
            [rule::RISK_PER_TRADE, rule::LIQUIDATION]
        );

        // RSK-005: at the agent's 5x a position entered at 49000 is
        // liquidated about 9800 away, and a stop-loss may use 7350 of it.
        let small = |stop_loss: &str| {
            let mut case = Case::holding(Direction::Long);
            case.position.as_mut().unwrap().quantity = decimal("0.0025");
            case.resting_stop_loss = None;
            case.broken(&adjust(stop_loss, "51000"))
        };
        assert_eq!(small("41650"), NONE);
        assert_eq!(small("41649.9"), [rule::LIQUIDATION]);

        // RSK-002: the orders that replace the ones that rest are orders
        // that the exchange takes.
        assert_eq!(
            long.broken(&adjust("48700.05", "51000")),
            [rule::TRADING_RULES]
        );
        assert_eq!(
            long.broken(&adjust("48700", "51000.01")),
            [rule::TRADING_RULES]
        );
        let least = Case {
            rules: Some(TradingRules {
                price_step: decimal("0.1"),
                quantity_step: decimal("0.001"),
                min_order_value: decimal("1948.01"),
            }),
            ..Case::holding(Direction::Long)
        };
        // 0.04 at 48700 is 1948.
        assert_eq!(
            least.broken(&adjust("48700", "51000")),
            [rule::TRADING_RULES]
        );
        assert_eq!(least.broken(&adjust("48800", "51000")), NONE);
    }

    /// RSK-002: a plan that lacks what the rules are checked on passes
    /// nothing.
    #[test]
    fn a_plan_that_lacks_a_part_is_refused() {
        let case = Case::futures();
        let sound = case.open(Direction::Long, "49500", "51500");
        let no_direction = Plan {
            direction: None,
            ..sound.clone()
        };
        assert_eq!(case.broken(&no_direction), [rule::PLAN]);
        let other_direction = Plan {
            direction: Some(Direction::Short),
            ..sound.clone()
        };
        assert_eq!(
            case.detail(&other_direction),
            "The direction of the plan is not that of its action."
        );
        let no_entry = Plan {
            entry_price: None,
            ..sound.clone()
        };
        assert_eq!(case.detail(&no_entry), "The plan has no entry price.");
        let no_size = Plan {
            size: None,
            ..sound.clone()
        };
        assert_eq!(case.broken(&no_size), [rule::PLAN]);
        let mut nothing = sound.clone();
        nothing.size.as_mut().unwrap().quantity = Decimal::ZERO;
        assert!(
            case.detail(&nothing)
                .starts_with("The plan has no quantity")
        );

        // Without a current price, nothing is opened or moved.
        let priceless = Case {
            price: Decimal::ZERO,
            ..Case::futures()
        };
        assert_eq!(
            priceless.detail(&sound),
            "The current price of the pair is not known."
        );
        let holding = Case {
            price: Decimal::ZERO,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(holding.broken(&adjust("48700", "51000")), [rule::PLAN]);
    }

    /// RSK-002, DEC-013: every rule that a plan breaks is in the verdict,
    /// and the verdict is kept as it is.
    #[test]
    fn every_broken_rule_is_named() {
        let case = Case {
            confidence: decimal("0.4"),
            standing: Standing {
                loss_today: decimal("80"),
                drawdown: decimal("260"),
            },
            halted: true,
            exchange_open: false,
            rules: None,
            ..Case::of(MarketType::Spot)
        };
        let mut plan = case.open(Direction::Short, "50500", "49900");
        plan.size.as_mut().unwrap().leverage = 3;
        plan.size.as_mut().unwrap().quantity = decimal("0.5");
        let verdict = guard(&case.facts(), &plan);
        assert!(!verdict.passed);
        let rules: Vec<&str> = verdict
            .refusals
            .iter()
            .map(|refusal| refusal.rule)
            .collect();
        assert_eq!(
            rules,
            [
                rule::HALTED,
                rule::EXCHANGE,
                rule::DAILY_LOSS,
                rule::MAX_DRAWDOWN,
                rule::CONFIDENCE,
                rule::SPOT_SHORT,
                rule::REWARD_TO_RISK,
                rule::RISK_PER_TRADE,
                rule::LEVERAGE,
                rule::CAPITAL,
                rule::TRADING_RULES,
            ]
        );
        let stored = verdict.to_json();
        assert_eq!(stored["passed"], false);
        assert_eq!(stored["refusals"].as_array().unwrap().len(), 11);
        assert_eq!(stored["refusals"][0]["rule"], "halted");
        assert_eq!(stored["refusals"][1]["rule"], "exchange");
        assert_eq!(
            stored["refusals"][5]["detail"],
            "A position on Spot is long. Short positions are for Futures."
        );
        // The same facts and the same plan give the same verdict.
        assert_eq!(guard(&case.facts(), &plan), verdict);
    }

    /// The rules as this file declares them, in their order: each by its
    /// name in the code and by the name that a refusal carries.
    fn declared() -> Vec<(String, String)> {
        let source = include_str!("risk.rs");
        let from = source
            .find("pub mod rule {")
            .expect("the rules are declared");
        let to = from + source[from..].find("\n}\n").expect("their module ends");
        let rule = regex::Regex::new(r#"pub const (\w+): &str = "(\w+)";"#).unwrap();
        rule.captures_iter(&source[from..to])
            .map(|found| (found[1].to_owned(), found[2].to_owned()))
            .collect()
    }

    /// MNT-001, RSK-002: every rule of the Risk Guard refuses a plan of its
    /// own. For each rule that is declared there is a plan here that breaks
    /// it and no other, so a rule that is added without its case fails.
    #[test]
    fn every_rule_refuses_a_plan_of_its_own() {
        let futures = Case::futures;
        let spot = || Case::of(MarketType::Spot);
        let sound = futures().open(Direction::Long, "49500", "51500");
        assert_eq!(futures().broken(&sound), NONE);
        let lost = |loss_today: &str, drawdown: &str| Standing {
            loss_today: decimal(loss_today),
            drawdown: decimal(drawdown),
        };
        let with = |change: fn(&mut Plan)| {
            let mut plan = sound.clone();
            change(&mut plan);
            plan
        };
        let over_limit = agent::Model {
            daily_loss_percent: decimal("20"),
            ..futures().agent
        };

        let cases: Vec<(&str, Case, Plan)> = vec![
            (
                rule::HALTED,
                Case {
                    halted: true,
                    ..futures()
                },
                sound.clone(),
            ),
            (
                rule::EXCHANGE,
                Case {
                    exchange_open: false,
                    ..futures()
                },
                sound.clone(),
            ),
            // 6% and 25% of the 1000 that the agent was allocated.
            (
                rule::DAILY_LOSS,
                Case {
                    standing: lost("60", "0"),
                    ..futures()
                },
                sound.clone(),
            ),
            (
                rule::MAX_DRAWDOWN,
                Case {
                    standing: lost("0", "250"),
                    ..futures()
                },
                sound.clone(),
            ),
            // A daily loss limit of 20%, where the service allows 15% at
            // most.
            (
                rule::SETTINGS,
                Case {
                    agent: over_limit,
                    ..futures()
                },
                sound.clone(),
            ),
            (
                rule::CONFIDENCE,
                Case {
                    confidence: decimal("0.5"),
                    ..futures()
                },
                sound.clone(),
            ),
            // Orders to move, and no position that has any.
            (rule::POSITION, futures(), adjust("48700", "51000")),
            (
                rule::SPOT_SHORT,
                spot(),
                spot().open(Direction::Short, "50500", "48500"),
            ),
            (
                rule::STOP_LOSS,
                futures(),
                with(|plan| plan.stop_loss = None),
            ),
            (
                rule::TAKE_PROFIT,
                futures(),
                with(|plan| plan.take_profit = None),
            ),
            // 500 to win for 500 to lose, below the agent's 1.2.
            (
                rule::REWARD_TO_RISK,
                futures(),
                futures().open(Direction::Long, "49500", "50500"),
            ),
            // Twice the quantity that the risk carries: 40 at the stop-loss.
            (
                rule::RISK_PER_TRADE,
                futures(),
                with(|plan| plan.size.as_mut().unwrap().quantity = decimal("0.08")),
            ),
            (
                rule::LEVERAGE,
                futures(),
                futures().open_at(Direction::Long, None, "49500", "51500", 6),
            ),
            // 300 is free, and the position ties up 400.
            (
                rule::CAPITAL,
                Case {
                    committed: decimal("700"),
                    ..futures()
                },
                sound.clone(),
            ),
            // At 5x the position is liquidated about 10000 away, and its
            // stop-loss is 8000 away: more than 75% of that.
            (
                rule::LIQUIDATION,
                futures(),
                futures().open(Direction::Long, "42000", "60000"),
            ),
            (
                rule::TRADING_RULES,
                Case {
                    rules: None,
                    ..futures()
                },
                sound.clone(),
            ),
            (rule::PLAN, futures(), with(|plan| plan.entry_price = None)),
        ];
        for (rule, case, plan) in &cases {
            assert_eq!(case.broken(plan), [*rule], "{rule}");
        }
        // Every rule that is declared has its case, in the order of the
        // rules.
        let tested: Vec<&str> = cases.iter().map(|(rule, ..)| *rule).collect();
        let declared: Vec<String> = declared().into_iter().map(|(_, name)| name).collect();
        assert_eq!(tested, declared);
    }

    /// RSK-003: the least confidence and the least reward-to-risk ratio of
    /// the service hold for an agent that is set below them. Its setting is
    /// refused, and the plan is held to the limit of the service.
    #[test]
    fn the_floors_of_the_service_hold_for_an_agent_set_below_them() {
        let sound = Case::futures().open(Direction::Long, "49500", "51500");
        // The service lets no agent act on less than 0.5.
        let trusting = |confidence: &str| Case {
            agent: agent::Model {
                min_confidence: decimal("0.4"),
                ..Case::futures().agent
            },
            confidence: decimal(confidence),
            ..Case::futures()
        };
        let below = trusting("0.45");
        assert_eq!(below.broken(&sound), [rule::SETTINGS, rule::CONFIDENCE]);
        assert_eq!(
            guard(&below.facts(), &sound).refusals[1].detail,
            "The Strategist's confidence is 0.45, below the agent's minimum of 0.5."
        );
        assert_eq!(trusting("0.5").broken(&sound), [rule::SETTINGS]);

        // And none open for less than it risks.
        let eager = Case {
            agent: agent::Model {
                min_reward_to_risk: decimal("0.5"),
                ..Case::futures().agent
            },
            ..Case::futures()
        };
        let thin = eager.open(Direction::Long, "49500", "50400");
        assert_eq!(eager.broken(&thin), [rule::SETTINGS, rule::REWARD_TO_RISK]);
        assert_eq!(
            guard(&eager.facts(), &thin).refusals[1].detail,
            "The reward-to-risk ratio is 0.8, below the agent's minimum of 1."
        );
        let even = eager.open(Direction::Long, "49500", "50500");
        assert_eq!(eager.broken(&even), [rule::SETTINGS]);
    }

    /// RSK-003: each setting of an agent that is outside the limits in
    /// force refuses an order, whichever it is. A close is not refused.
    #[test]
    fn every_setting_outside_the_limits_refuses() {
        let sound = Case::futures().open(Direction::Long, "49500", "51500");
        let set = |change: fn(&mut agent::Model)| {
            let mut case = Case::futures();
            change(&mut case.agent);
            case
        };
        let (settings, risk, capital) = (rule::SETTINGS, rule::RISK_PER_TRADE, rule::CAPITAL);
        for (name, case, broken) in [
            // Without capital the plan risks more than nothing, and ties up
            // more than is free.
            (
                "capital",
                set(|agent| agent.allocated_capital = Decimal::ZERO),
                vec![settings, risk, capital],
            ),
            (
                "risk per trade",
                set(|agent| agent.risk_per_trade_percent = Decimal::ZERO),
                vec![settings, risk],
            ),
            // No leverage is read as 1x, and the plan has 5x.
            (
                "leverage",
                set(|agent| agent.leverage = 0),
                vec![settings, rule::LEVERAGE],
            ),
            (
                "daily loss",
                set(|agent| agent.daily_loss_percent = decimal("20")),
                vec![settings],
            ),
            (
                "maximum drawdown",
                set(|agent| agent.max_drawdown_percent = decimal("60")),
                vec![settings],
            ),
            (
                "reward to risk",
                set(|agent| agent.min_reward_to_risk = decimal("0.9")),
                vec![settings],
            ),
            (
                "confidence",
                set(|agent| agent.min_confidence = decimal("1.5")),
                vec![settings, rule::CONFIDENCE],
            ),
        ] {
            assert_eq!(case.broken(&sound), broken, "{name}");
            assert_eq!(case.broken(&close()), NONE, "{name}");
        }
    }

    /// RSK-004: a stop-loss at the current price would be hit as soon as a
    /// limit entry is filled. It is refused at the price, and passes a step
    /// away from it.
    #[test]
    fn a_stop_loss_at_the_current_price_is_hit_at_once() {
        let case = Case::futures();
        let long = |stop_loss| case.open_at(Direction::Long, Some("50800"), stop_loss, "52500", 5);
        assert_eq!(case.broken(&long("50000")), [rule::STOP_LOSS]);
        assert!(case.detail(&long("50000")).contains("hit at once"));
        assert_eq!(case.broken(&long("49999.9")), NONE);
        let short =
            |stop_loss| case.open_at(Direction::Short, Some("49200"), stop_loss, "47500", 5);
        assert_eq!(case.broken(&short("50000")), [rule::STOP_LOSS]);
        assert!(case.detail(&short("50000")).contains("hit at once"));
        assert_eq!(case.broken(&short("50000.1")), NONE);
    }

    /// RSK-005: only a Futures position is held to its liquidation price.
    /// The same levels pass on Spot, where nothing is liquidated, and are
    /// refused on Futures, with no leverage too.
    #[test]
    fn only_a_futures_position_is_held_to_its_liquidation_price() {
        // An order of 5 is taken, so that the small position is one.
        let rules = TradingRules {
            min_order_value: decimal("1"),
            ..Case::futures().rules.unwrap()
        };
        let spot = Case {
            rules: Some(rules.clone()),
            ..Case::of(MarketType::Spot)
        };
        // A stop-loss 40000 below an entry at 50000: 80% of the way to
        // nothing, where 75% is allowed.
        let far = spot.open(Direction::Long, "10000", "100000");
        assert_eq!(spot.broken(&far), NONE);
        let futures = Case {
            rules: Some(rules),
            ..Case::futures()
        };
        let far = futures.open_at(Direction::Long, None, "10000", "100000", 1);
        assert_eq!(futures.broken(&far), [rule::LIQUIDATION]);

        // And so for a stop-loss that is moved away from the entry.
        let agent = Case::of(MarketType::Spot).agent;
        let on_spot = Case {
            position: Some(position(&agent, Direction::Long)),
            price: decimal("49000"),
            ..Case::of(MarketType::Spot)
        };
        let away = adjust("10000", "51000");
        assert_eq!(on_spot.broken(&away), [rule::RISK_PER_TRADE]);
        let on_futures = Case {
            resting_stop_loss: None,
            ..Case::holding(Direction::Long)
        };
        assert_eq!(
            on_futures.broken(&away),
            [rule::RISK_PER_TRADE, rule::LIQUIDATION]
        );
    }

    /// RSK-004: a short may always tighten its stop-loss, as a long may:
    /// one that moves no further above the entry than it rests now adds no
    /// risk, however much the position risks already.
    #[test]
    fn a_short_tightens_its_stop_loss_whatever_it_risks() {
        // Short 0.04 from 49000, with a stop-loss resting 8000 above: it
        // loses 320, far more than the agent's 2%, and lies beyond what the
        // liquidation price allows.
        let case = Case {
            resting_stop_loss: Some(decimal("57000")),
            ..Case::holding(Direction::Short)
        };
        assert_eq!(case.broken(&adjust("57000", "47000")), NONE);
        assert_eq!(case.broken(&adjust("53000", "47000")), NONE);
        // A step further away, it is held to what an entry is held to.
        assert_eq!(
            case.broken(&adjust("57000.1", "47000")),
            [rule::RISK_PER_TRADE, rule::LIQUIDATION]
        );
        // And so is the same stop-loss where none rests.
        let unprotected = Case {
            resting_stop_loss: None,
            ..Case::holding(Direction::Short)
        };
        assert_eq!(
            unprotected.broken(&adjust("57000", "47000")),
            [rule::RISK_PER_TRADE, rule::LIQUIDATION]
        );
    }

    /// RSK-002: trading rules with a least order value below zero cannot be
    /// used, and a position whose quantity is off the quantity step has no
    /// order moved.
    #[test]
    fn trading_rules_are_checked_at_their_edges() {
        let valued = |min_order_value: &str| Case {
            rules: Some(TradingRules {
                min_order_value: decimal(min_order_value),
                ..Case::futures().rules.unwrap()
            }),
            ..Case::futures()
        };
        let sound = Case::futures().open(Direction::Long, "49500", "51500");
        assert_eq!(valued("0").broken(&sound), NONE);
        assert_eq!(valued("-1").broken(&sound), [rule::TRADING_RULES]);
        assert_eq!(
            valued("-1").detail(&sound),
            "The exchange's trading rules for the pair cannot be used: a step is not above zero, \
             or the least value of an order is below zero."
        );

        // 0.04 is held, and the pair now trades in steps of 0.03.
        let holding = Case {
            rules: Some(TradingRules {
                quantity_step: decimal("0.03"),
                ..Case::futures().rules.unwrap()
            }),
            ..Case::holding(Direction::Long)
        };
        let moved = adjust("48700", "51000");
        assert_eq!(holding.broken(&moved), [rule::TRADING_RULES]);
        assert_eq!(
            holding.detail(&moved),
            "The quantity of 0.04 is not a multiple of the quantity step of the pair, which is \
             0.03."
        );
        assert_eq!(holding.broken(&close()), NONE);
    }

    /// RSK-002, DEC-013: the refusals of a verdict come in the order that
    /// the rules are checked in. A part that the plan lacks is named before
    /// the rules that are checked on the levels and the size, and after a
    /// stop-loss that is missing.
    #[test]
    fn refusals_come_in_the_order_the_rules_are_checked_in() {
        let case = Case {
            halted: true,
            rules: None,
            ..Case::futures()
        };
        // No direction, 500 to win for 500 to lose, and 6x.
        let mut plan = case.open_at(Direction::Long, None, "49500", "50500", 6);
        plan.direction = None;
        assert_eq!(
            case.broken(&plan),
            [
                rule::HALTED,
                rule::PLAN,
                rule::REWARD_TO_RISK,
                rule::LEVERAGE,
                rule::TRADING_RULES,
            ]
        );
        plan.stop_loss = None;
        assert_eq!(
            case.broken(&plan),
            [
                rule::HALTED,
                rule::STOP_LOSS,
                rule::PLAN,
                rule::LEVERAGE,
                rule::TRADING_RULES,
            ]
        );
    }

    /// DEC-013: a short at the market, as a decision record holds its plan.
    #[test]
    fn a_short_is_recorded_as_one() {
        let short = Case::futures().open(Direction::Short, "50500", "48500");
        let recorded = short.to_json();
        assert_eq!(recorded["direction"], "short");
        assert_eq!(recorded["entry_type"], "market");
        assert_eq!(recorded["entry_price"], "50000");
        assert_eq!(recorded["stop_loss"], "50500");
        assert_eq!(recorded["take_profit"], "48500");
        assert_eq!(recorded["size"]["quantity"], "0.04");
        let limit = Case::futures().open_at(Direction::Short, Some("50200"), "50700", "49000", 5);
        assert_eq!(limit.to_json()["entry_type"], "limit");
    }

    /// The names of the rules are kept in decision records, and stay as
    /// they are.
    #[test]
    fn the_rules_keep_their_names() {
        let names = [
            rule::HALTED,
            rule::EXCHANGE,
            rule::DAILY_LOSS,
            rule::MAX_DRAWDOWN,
            rule::SETTINGS,
            rule::CONFIDENCE,
            rule::POSITION,
            rule::SPOT_SHORT,
            rule::STOP_LOSS,
            rule::TAKE_PROFIT,
            rule::REWARD_TO_RISK,
            rule::RISK_PER_TRADE,
            rule::LEVERAGE,
            rule::CAPITAL,
            rule::LIQUIDATION,
            rule::TRADING_RULES,
            rule::PLAN,
        ];
        assert_eq!(
            names,
            [
                "halted",
                "exchange",
                "daily_loss",
                "max_drawdown",
                "settings",
                "confidence",
                "position",
                "spot_short",
                "stop_loss",
                "take_profit",
                "reward_to_risk",
                "risk_per_trade",
                "leverage",
                "capital",
                "liquidation",
                "trading_rules",
                "plan",
            ]
        );
        // Every rule that is declared is among them, by the name of its
        // constant: a new rule is added here, and its name is kept.
        let declared = declared();
        assert_eq!(declared.len(), names.len());
        for ((constant, name), kept) in declared.iter().zip(names) {
            assert_eq!(name, kept);
            assert_eq!(constant.to_lowercase(), kept);
        }
    }

    /// SLX-008: a verdict, as a decision record holds it, refused the
    /// stop-loss where it names a rule that is checked on the stop-loss of
    /// the plan: that there is one on its side of the price, what the
    /// position loses at it, and how far it is from the liquidation price.
    /// A plan that breaks another rule was refused whatever its stop-loss.
    #[test]
    fn a_verdict_tells_whether_it_refused_the_stop_loss() {
        let stored = |rules: &[&str]| {
            let refusals: Vec<Value> = rules
                .iter()
                .map(|rule| json!({ "rule": rule, "detail": "Why." }))
                .collect();
            json!({ "passed": refusals.is_empty(), "refusals": refusals })
        };
        let refused = |rules: &[&str]| Verdict::refused_the_stop_loss(&stored(rules));
        assert!(!refused(&[]));
        let on_it = [rule::STOP_LOSS, rule::RISK_PER_TRADE, rule::LIQUIDATION];
        assert_eq!(rule::ON_THE_STOP_LOSS, on_it);
        for rule in on_it {
            assert!(refused(&[rule]), "{rule}");
            // Also beside a rule that is checked on something else.
            assert!(refused(&[rule::HALTED, rule, rule::PLAN]), "{rule}");
        }
        let declared = declared();
        let others: Vec<&str> = declared
            .iter()
            .map(|(_, name)| name.as_str())
            .filter(|name| !on_it.contains(name))
            .collect();
        assert_eq!(others.len(), declared.len() - 3);
        for rule in &others {
            assert!(!refused(&[rule]), "{rule}");
        }
        assert!(!refused(&others));
        // A record that holds no verdict of this form says nothing of it.
        assert!(!Verdict::refused_the_stop_loss(&Value::Null));
        assert!(!Verdict::refused_the_stop_loss(&json!({ "passed": false })));

        // As the Risk Guard writes it.
        let case = Case::futures();
        let said = |plan: &Plan| guard(&case.facts(), plan).to_json();
        let sound = case.open(Direction::Long, "49500", "51500");
        assert!(!Verdict::refused_the_stop_loss(&said(&sound)));
        let mut unprotected = sound.clone();
        unprotected.stop_loss = None;
        assert!(Verdict::refused_the_stop_loss(&said(&unprotected)));
        // Refused for the direction that it lacks, and for nothing of its
        // stop-loss.
        let mut undirected = sound;
        undirected.direction = None;
        let written = said(&undirected);
        assert_eq!(written["passed"], false);
        assert!(!Verdict::refused_the_stop_loss(&written));
    }
}
