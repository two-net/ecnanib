//! What the page of an agent shows of a decision cycle (UI-005, ANI-002):
//! its seven steps, each with how far it is, and the order that comes of it.
//!
//! Both are read from the records that a cycle leaves as it runs: its
//! snapshot, what each role answered, what the system computed of the
//! proposal, the Risk Guard's result and the orders. So a page that is
//! opened in the middle of a cycle shows the same as one that was open from
//! its start, and nothing here is kept beside the records.
//!
//! The order is the agent's, and nobody fills it in on the page: it is a
//! reading of what the agent does, in the form of an order at an exchange.
//! Every state of a step and of the order is told in words, whatever color
//! or movement shows it too (ANI-005).

use std::collections::HashMap;

use sea_orm::{ActiveEnum, prelude::Decimal};
use serde_json::{Value, json};

use super::decisions::AtWork;
use crate::{
    AppState,
    amounts::{grouped, grouped_to, money, places_of, signed_to, to_places},
    db::entity::{
        agent::{self, Mode},
        credential::Service,
        decision::{self, Action, Status},
        order,
        trade::Direction,
    },
    decisions::Seated,
    exchange::{Listing, MarketType},
    orders,
    prompts::output,
    provider::Role,
};

/// The assets of a pair, and how its prices and its quantities are told.
/// The assets are empty until the exchange has told them: an amount is then
/// shown without its unit, and never with a wrong one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Assets {
    pub base: String,
    pub quote: String,
    /// How many decimal places a price and a quantity have, from the steps
    /// that the exchange takes them in.
    pub places: Option<(u32, u32)>,
}

impl Assets {
    /// Those of the pair that `agent` trades.
    pub async fn read(state: &AppState, agent: &agent::Model) -> Self {
        Self::of_pair(state, agent.market_type, &agent.pair).await
    }

    pub async fn of_pair(state: &AppState, market: MarketType, pair: &str) -> Self {
        Self::of(orders::listing_for_a_page(state, market, pair).await)
    }

    fn of(listing: Option<Listing>) -> Self {
        let Some(listing) = listing else {
            return Self::default();
        };
        let places = |step: Decimal| step.normalize().scale();
        let rules = listing.rules;
        Self {
            base: listing.base_asset,
            quote: listing.quote_asset,
            places: Some((places(rules.price_step), places(rules.quantity_step))),
        }
    }

    /// A price of the pair.
    pub fn price(&self, price: Decimal) -> String {
        grouped_to(price.round_dp(8), self.places.map_or(0, |(price, _)| price))
    }

    /// What several fills came to on average, in the places of a price of the
    /// pair: the quotient of the two has no end.
    pub fn average(&self, price: Decimal) -> String {
        match self.places {
            Some((places, _)) => to_places(price, places),
            None => self.price(price),
        }
    }

    /// The same, with the asset that it is paid in.
    fn priced(&self, price: Decimal) -> String {
        in_units(self.price(price), &self.quote)
    }

    /// An amount of the asset that the pair is paid in.
    pub fn paid(&self, amount: Decimal) -> String {
        in_units(money(amount), &self.quote)
    }

    /// The same of an amount that was computed from `whole`, such as the
    /// margin of a position from its value: as finely as that asks for.
    pub fn part(&self, amount: Decimal, whole: Decimal) -> String {
        in_units(to_places(amount, places_of(whole)), &self.quote)
    }

    /// What was made of `whole`, or lost, with its sign.
    pub fn made(&self, amount: Decimal, whole: Decimal) -> String {
        in_units(signed_to(amount, places_of(whole)), &self.quote)
    }

    /// An amount of the asset that is bought and sold.
    pub fn bought(&self, quantity: Decimal) -> String {
        in_units(grouped(quantity), &self.base)
    }
}

/// A step of a cycle.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Station {
    /// What tells it from the others, and the part of the decision's record
    /// that holds all of it.
    pub slug: &'static str,
    pub name: String,
    /// The provider of the role, as the styles name its hue. None for a
    /// step that the system takes itself.
    pub provider: Option<&'static str>,
    /// The model that holds the role, or what the step does.
    pub holder: String,
    /// `waiting`, `running`, `completed`, `failed` or `skipped`.
    pub state: &'static str,
    /// The mark before what it came to, by its name in `signs.html`.
    pub mark: Option<&'static str>,
    pub came: String,
}

impl Station {
    /// The step as the programming interface tells it (API-005). How far it
    /// is is told as the styles name it, for the app to word.
    pub fn told(&self) -> Value {
        json!({
            "name": self.name,
            "holder": self.holder,
            "state": self.state,
            "came": self.came,
        })
    }
}

/// The order of an agent, as its cycle fills it in.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Ticket {
    /// How it stands, as the styles name it and as a person reads it.
    pub state: (&'static str, &'static str),
    /// What there is to say in place of an order.
    pub word: String,
    /// Whether the cycle is still coming to it.
    pub busy: bool,
    pub order: Option<Proposed>,
}

/// What the Strategist proposed to do, as an order.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Proposed {
    /// "Market", "Limit" or "Stop".
    pub kind: &'static str,
    /// The market and, on Futures, its leverage.
    pub tags: Vec<String>,
    pub buys: bool,
    /// The names of the two sides, the buying one first.
    pub sides: [&'static str; 2],
    pub price: String,
    pub size: Option<String>,
    /// How much of the allocated capital it ties up, in a hundred.
    pub used: Option<u32>,
    pub take_profit: Option<String>,
    pub stop_loss: Option<String>,
    /// It takes from a position and opens none.
    pub reduces: bool,
    /// What it does, in the words of a button.
    pub does: String,
    /// `off` once it is not sent, and `going` while it is on its way.
    pub sending: &'static str,
    /// More of it, each with the provider that it is about, if any.
    pub facts: Vec<(&'static str, Option<&'static str>, String)>,
    pub came_of_it: String,
}

/// What the steps do that no model takes.
const SNAPSHOT: &str = "Market data and indicators";
const GUARD: &str = "Fixed limits, no AI";

/// Where an order of `mode` goes (UI-004).
fn venue(mode: Mode) -> &'static str {
    match mode {
        Mode::Paper => "Paper, simulated fill",
        Mode::Live => "Live, on Binance",
    }
}

impl Proposed {
    /// The kinds that an order can be of, and which one it is.
    pub fn kinds(&self) -> [(&'static str, bool); 3] {
        ["Limit", "Market", "Stop"].map(|kind| (kind, kind == self.kind))
    }
}

/// The parts of the scale that shows how much of the capital is used.
pub(super) const SCALE: [u32; 5] = [0, 25, 50, 75, 100];

/// A cycle with everything that is on record of it.
pub(super) struct Cycle<'a> {
    pub agent: &'a agent::Model,
    pub decision: &'a decision::Model,
    pub seated: &'a [Seated],
    pub work: &'a AtWork,
    /// None once it is no longer kept, and before it is taken.
    pub snapshot: Option<&'a Value>,
    /// The orders that came of it.
    pub orders: &'a [order::Model],
    /// The direction and the quantity of the position that the agent holds
    /// now.
    pub held: Option<(Direction, Decimal)>,
    pub assets: &'a Assets,
}

/// The number that `value` holds under `name`, which the service wrote.
fn number(value: &Value, name: &str) -> Option<Decimal> {
    match value.get(name)? {
        Value::String(text) => text.parse().ok(),
        Value::Number(number) => number.to_string().parse().ok(),
        _ => None,
    }
}

fn word<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    value.get(name).and_then(Value::as_str)
}

/// A proposal in as few words as a step has room for.
fn in_short(action: Action) -> &'static str {
    match action {
        Action::OpenLong => "Open long",
        Action::OpenShort => "Open short",
        Action::Close => "Close the position",
        Action::Adjust => "Move the protective orders",
        Action::Hold => "Hold",
    }
}

fn verdict(slug: &str) -> &'static str {
    match slug {
        output::APPROVE => "Approve",
        output::APPROVE_REDUCED => "Approve with less risk",
        output::REJECT => "Reject",
        _ => "Unknown",
    }
}

fn in_units(amount: String, unit: &str) -> String {
    match unit {
        "" => amount,
        unit => format!("{amount} {unit}"),
    }
}

impl Cycle<'_> {
    fn is_running(&self) -> bool {
        self.decision.status == Status::Running
    }

    /// What `role` answered, while it is kept.
    fn answer(&self, role: Role) -> Option<&Value> {
        let seat = self.seated.iter().find(|seat| seat.role == role)?;
        seat.output.as_ref()
    }

    /// Whether `role` gave a valid answer.
    fn answered(&self, role: Role) -> bool {
        self.state_of(role) == "completed"
    }

    fn state_of(&self, role: Role) -> &'static str {
        let mut seats = self.work.seats.iter();
        let seat = seats.find(|seat| seat.role == role);
        // Nobody is asked before the snapshot is taken (DEC-002).
        match seat.map_or("waiting", |seat| seat.state.0) {
            "running" if self.snapshot.is_none() => "waiting",
            state => state,
        }
    }

    /// Why the cycle ended as it did, by the word that its record holds.
    fn reason(&self) -> Option<&str> {
        word(self.decision.final_decision.as_ref()?, "reason")
    }

    /// What the Strategist proposed.
    fn proposal(&self) -> Option<Action> {
        let said = self
            .answer(Role::Strategist)
            .and_then(|answer| word(answer, output::name::ACTION));
        let decided = self.decision.final_decision.as_ref();
        let said = said.or_else(|| word(decided?, "proposed"));
        said.and_then(|slug| Action::try_from_value(&slug.to_owned()).ok())
            .or(self.decision.action.filter(|_| !self.is_running()))
    }

    /// The order that the cycle placed, and not the ones that protect the
    /// position it opened.
    fn placed(&self) -> Option<&order::Model> {
        let mut orders = self.orders.iter();
        orders
            .find(|order| !order.kind.protects())
            .or_else(|| self.orders.first())
    }

    /// Whether the Risk Guard passed what it was asked. None while it was
    /// not asked, or has not answered.
    fn guarded(&self) -> Option<bool> {
        match &self.decision.risk_guard {
            Some(result) => result.get("passed").and_then(Value::as_bool),
            // An order is only placed once it has (DEC-009).
            None => (!self.orders.is_empty()).then_some(true),
        }
    }

    /// The seven steps, in the order that they are taken.
    pub fn stations(&self) -> Vec<Station> {
        let mut stations = vec![self.taking()];
        stations.extend(self.work.seats.iter().map(|seat| {
            let state = self.state_of(seat.role);
            let (mark, came) = match state {
                "running" => (None, "Working\u{2026}".to_owned()),
                "waiting" => (None, "Waiting".to_owned()),
                "skipped" => (None, "Not asked".to_owned()),
                "failed" => (Some("no"), "No valid answer".to_owned()),
                _ => self.answer_in_short(seat.role),
            };
            Station {
                slug: seat.role.slug(),
                name: seat.role.to_string(),
                provider: seat.model.as_ref().map(|(_, provider)| provider.hue()),
                holder: seat
                    .model
                    .as_ref()
                    .map_or_else(|| "No model".to_owned(), |(name, _)| name.clone()),
                state,
                mark,
                came,
            }
        }));
        stations.push(self.guarding());
        stations.push(self.ordering());
        stations
    }

    fn taking(&self) -> Station {
        let (state, came) = match self.snapshot {
            Some(snapshot) => {
                let price = number(snapshot, "price").map(|price| self.assets.price(price));
                let timeframe = self.agent.timeframe.to_string();
                let indicators = snapshot.get("indicators");
                let rsi = indicators
                    .and_then(|indicators| number(indicators.get(&timeframe)?, "rsi_14"))
                    .map(|rsi| format!("RSI {}", rsi.round_dp(0).normalize()));
                let close = price.map(|price| format!("Price {price}"));
                let told: Vec<String> = close.into_iter().chain(rsi).collect();
                ("completed", told.join(", "))
            }
            None if self.seated.iter().any(|seat| seat.score.is_some()) => {
                ("completed", "No longer kept".to_owned())
            }
            None if self.is_running() => ("running", "Reading the market\u{2026}".to_owned()),
            None => ("failed", "Not taken".to_owned()),
        };
        Station {
            slug: "snapshot",
            name: "Snapshot".to_owned(),
            provider: None,
            holder: SNAPSHOT.to_owned(),
            state,
            mark: (state == "failed").then_some("no"),
            came,
        }
    }

    /// What a role came to, in as few words as tell it.
    fn answer_in_short(&self, role: Role) -> (Option<&'static str>, String) {
        let answer = self.answer(role);
        let said = |name: &str| answer.and_then(|answer| word(answer, name));
        match role {
            Role::Strategist => {
                let proposed = self.proposal().map_or("Answered", in_short);
                (None, proposed.to_owned())
            }
            Role::RiskReviewer => {
                let given = said(output::name::VERDICT).map_or("Answered", verdict);
                (None, given.to_owned())
            }
            Role::MarketAnalyst | Role::SentimentNewsAnalyst => {
                let mut seated = self.seated.iter();
                let score = seated
                    .find(|seat| seat.role == role)
                    .and_then(|seat| seat.score.as_ref());
                let stance = score
                    .and_then(|score| score.stance)
                    .map(|stance| ActiveEnum::to_value(&stance));
                let mark = match stance.as_deref() {
                    Some("bullish") => "up",
                    Some("bearish") => "down",
                    _ => "flat",
                };
                let stance = stance.map(|stance| super::decisions::capitalized(&stance));
                let confidence = score
                    .and_then(|score| score.confidence)
                    .map(|confidence| format!("{:.2}", confidence));
                let told: Vec<String> = stance.into_iter().chain(confidence).collect();
                (Some(mark), told.join(" "))
            }
        }
    }

    fn guarding(&self) -> Station {
        let (state, mark, came) = match self.guarded() {
            Some(true) => ("completed", Some("yes"), "Passed"),
            Some(false) => ("completed", Some("no"), "Blocked"),
            None if self.is_running() => match self.answered(Role::RiskReviewer) {
                true => ("running", None, "Checking\u{2026}"),
                false => ("waiting", None, "Waiting"),
            },
            None if self.reason() == Some("proposed_hold") => {
                ("completed", None, "Nothing to check")
            }
            None => ("skipped", None, "Not reached"),
        };
        Station {
            slug: "guard",
            name: "Risk Guard".to_owned(),
            provider: None,
            holder: GUARD.to_owned(),
            state,
            mark,
            came: came.to_owned(),
        }
    }

    fn ordering(&self) -> Station {
        let (state, mark, came) = match self.placed() {
            Some(order) => {
                let state = match (self.is_running(), order.state) {
                    (true, order::State::Pending) => "running",
                    _ => "completed",
                };
                let filled = order.state == order::State::Filled;
                (state, filled.then_some("yes"), self.order_in_short(order))
            }
            None if self.is_running() => ("waiting", None, "Waiting".to_owned()),
            None if self.decision.status == Status::Completed => {
                ("completed", None, "No order".to_owned())
            }
            None => ("skipped", None, "Not reached".to_owned()),
        };
        Station {
            slug: "order",
            name: "Order".to_owned(),
            provider: None,
            holder: venue(self.decision.mode).to_owned(),
            state,
            mark,
            came,
        }
    }

    fn order_in_short(&self, order: &order::Model) -> String {
        if order.kind.protects() {
            return "Protective orders moved".to_owned();
        }
        let done = match (self.decision.action, order.state) {
            (Some(Action::Close), order::State::Filled) => "Position closed".to_owned(),
            (Some(Action::Close), _) => "Closing the position".to_owned(),
            _ => format!(
                "{} {} {}",
                self.decision.mode,
                order.side.name().to_lowercase(),
                self.assets.bought(order.quantity)
            ),
        };
        match order.state {
            order::State::Filled => done,
            state => format!("{done}, {}", state.name().to_lowercase()),
        }
    }

    /// What there is to say of the order now.
    pub fn ticket(&self) -> Ticket {
        let said = |state, word: String, busy| Ticket {
            state,
            word,
            busy,
            order: None,
        };
        if !self.answered(Role::Strategist) {
            return match self.is_running() {
                true => said(
                    ("busy", "Preparing"),
                    "The analysts and the Strategist are working. The order appears here when \
                     the Strategist proposes one."
                        .to_owned(),
                    true,
                ),
                false => said(("failed", "No order"), self.work.line.why.clone(), false),
            };
        }
        let rationale = || {
            let answer = self.answer(Role::Strategist)?;
            word(answer, output::name::RATIONALE)
        };
        let action = match self.proposal() {
            Some(Action::Hold) | None => {
                let why = rationale().unwrap_or_default();
                let word = format!("No order: the Strategist chose to hold. {why}");
                return said(("", "Hold"), word.trim_end().to_owned(), false);
            }
            Some(action) => action,
        };
        let computed = self.decision.computed.as_ref();
        let problem = computed.and_then(|computed| word(computed, "problem"));
        if let Some(problem) = problem.filter(|_| self.is_running()) {
            let word = format!(
                "The Strategist proposed to {}, and that cannot be used: {problem}.",
                in_short(action).to_lowercase()
            );
            return said(("", "Not placed"), word, false);
        }
        let state = self.standing();
        // What was decided is what counts: the Risk Reviewer may have
        // lowered the risk of what was proposed.
        let plan = self
            .decision
            .final_decision
            .as_ref()
            .and_then(|decided| decided.get("plan"))
            .or_else(|| computed?.get("plan"))
            .filter(|plan| !plan.is_null());
        let Some(plan) = plan.cloned().or_else(|| self.plan_of_the_answer()) else {
            return said(state, self.work.line.why.clone(), false);
        };
        Ticket {
            state,
            word: String::new(),
            busy: false,
            order: Some(self.proposed(action, &plan, state.1)),
        }
    }

    /// What the Strategist named itself, where the system computed nothing
    /// of it: a proposal that it could not use.
    fn plan_of_the_answer(&self) -> Option<Value> {
        let answer = self.answer(Role::Strategist)?;
        word(answer, output::name::ACTION).map(|_| answer.clone())
    }

    /// How the order stands, once the Strategist has proposed one.
    fn standing(&self) -> (&'static str, &'static str) {
        match self.state_of(Role::RiskReviewer) {
            "waiting" | "running" => return ("busy", "Under review"),
            "failed" | "skipped" => return ("failed", "No order"),
            _ => {}
        }
        if self.is_running() {
            return match self.orders.is_empty() {
                true => ("busy", "Checking limits"),
                false => ("busy", "Placing"),
            };
        }
        match self.reason() {
            Some("rejected") => ("blocked", "Rejected"),
            Some("risk_guard") => ("blocked", "Blocked"),
            Some("approved") => match self.placed().map(|order| order.state) {
                None if self.decision.action == Some(Action::Adjust) => ("done", "Done"),
                None => ("", "Not placed"),
                Some(order::State::Filled) => ("filled", "Filled"),
                Some(order::State::PartiallyFilled) => ("busy", "Partly filled"),
                Some(order::State::New) => ("busy", "Resting"),
                Some(order::State::Pending) => ("busy", "Placing"),
                Some(order::State::Canceled) => ("", "Cancelled"),
                Some(order::State::Rejected) => ("failed", "Refused"),
                Some(order::State::Expired) => ("", "Expired"),
            },
            _ => ("", "Not placed"),
        }
    }

    fn proposed(&self, action: Action, plan: &Value, stands: &str) -> Proposed {
        let futures = self.agent.market_type == MarketType::Futures;
        let assets = self.assets;
        let base = match self.assets.base.as_str() {
            "" => &self.agent.pair,
            base => base,
        };
        let placed = self.placed().filter(|order| !order.kind.protects());
        let opens = matches!(action, Action::OpenLong | Action::OpenShort);
        // Which position it takes from: the one that it closed is gone.
        let from = match (placed, self.held) {
            (Some(order), _) if !opens => match order.side {
                order::Side::Sell => Direction::Long,
                order::Side::Buy => Direction::Short,
            },
            (_, Some((direction, _))) => direction,
            _ => Direction::Long,
        };
        let buys = match action {
            Action::OpenLong => true,
            Action::OpenShort => false,
            _ => from == Direction::Short,
        };
        let size = plan.get("size").filter(|size| !size.is_null());
        let quantity = placed
            .map(|order| order.quantity)
            .or_else(|| number(size?, "quantity"))
            .or_else(|| self.held.map(|(_, held)| held).filter(|_| !opens));
        let of_size = |name: &str| size.and_then(|size| number(size, name));
        let at_limit = word(plan, "entry_type") == Some("limit");
        let limit = number(plan, "entry_price").filter(|_| at_limit && opens);
        let allocated = self.agent.allocated_capital;
        let used = of_size("margin")
            .filter(|_| allocated > Decimal::ZERO)
            .and_then(|margin| {
                let share = (margin / allocated * Decimal::ONE_HUNDRED).round();
                u32::try_from(share).ok().map(|share| share.min(100))
            });

        let by = |role: Role| {
            let mut seats = self.work.seats.iter();
            let model = seats.find(|seat| seat.role == role)?.model.as_ref()?;
            Some((Some(model.1.hue()), model.0.clone()))
        };
        let unknown = || (None, "A model that is no longer listed".to_owned());
        let mut facts = vec![(
            "Candle close",
            None,
            super::minute(self.decision.candle_close_at),
        )];
        for (label, role) in [
            ("Proposed by", Role::Strategist),
            ("Reviewed by", Role::RiskReviewer),
        ] {
            let (provider, model) = by(role).unwrap_or_else(unknown);
            facts.push((label, provider, model));
        }
        let given = self
            .answer(Role::RiskReviewer)
            .and_then(|answer| word(answer, output::name::VERDICT))
            .map_or("Waiting", verdict);
        facts.push(("Verdict", None, given.to_owned()));
        facts.push(("Risk Guard", None, self.guarding().came));
        let value = of_size("notional");
        if let Some(value) = value {
            facts.push(("Value at entry", None, assets.part(value, value)));
            if let Some(margin) = of_size("margin").filter(|_| futures) {
                facts.push(("Margin", None, assets.part(margin, value)));
            }
            let fee = self
                .snapshot
                .and_then(|snapshot| number(snapshot.get("fees")?, "taker_percent"));
            if let Some(fee) = fee {
                let fee = value * fee / Decimal::ONE_HUNDRED;
                facts.push(("Estimated entry fee", None, assets.part(fee, value)));
            }
        }
        if let Some(risk) = of_size("risk_amount") {
            let lost = assets.part(risk, value.unwrap_or_default());
            facts.push(("Loss at the stop-loss", None, lost));
        }

        let sides = match futures {
            true => ["Buy / Long", "Sell / Short"],
            false => ["Buy", "Sell"],
        };
        Proposed {
            kind: match action {
                Action::Adjust => "Stop",
                _ if limit.is_some() => "Limit",
                _ => "Market",
            },
            tags: match futures {
                true => {
                    let leverage =
                        of_size("leverage").unwrap_or_else(|| self.agent.leverage.into());
                    let leverage = format!("{}x", leverage.normalize());
                    vec!["Isolated".to_owned(), leverage]
                }
                false => vec!["Spot".to_owned()],
            },
            buys,
            sides,
            price: limit.map_or_else(|| "Market price".to_owned(), |limit| assets.priced(limit)),
            size: quantity.map(|quantity| assets.bought(quantity)),
            used,
            take_profit: number(plan, "take_profit").map(|level| assets.priced(level)),
            stop_loss: number(plan, "stop_loss").map(|level| assets.priced(level)),
            reduces: !opens,
            does: match action {
                Action::Adjust => "Move the protective orders".to_owned(),
                Action::Close if futures => match from {
                    Direction::Long => "Close long".to_owned(),
                    Direction::Short => "Close short".to_owned(),
                },
                Action::Close => format!("Sell {base}"),
                _ => format!("{} {base}", sides[usize::from(!buys)]),
            },
            sending: match stands {
                "Placing" => "going",
                "Filled" | "Partly filled" | "Resting" | "Under review" | "Checking limits"
                | "Done" => "",
                _ => "off",
            },
            facts,
            came_of_it: self.came_of_it(stands, placed),
        }
    }

    fn came_of_it(&self, stands: &str, placed: Option<&order::Model>) -> String {
        let price = placed.and_then(|order| order.average_price);
        let at = |price: Decimal| self.assets.priced(price);
        match (stands, price) {
            ("Under review", _) => "Waiting for the Risk Reviewer.".to_owned(),
            ("Checking limits", _) => "The Risk Guard is checking the fixed limits.".to_owned(),
            ("Placing", _) => match self.decision.mode {
                Mode::Paper => "Filling the order on paper.".to_owned(),
                Mode::Live => "Sending the order to Binance.".to_owned(),
            },
            ("Filled", Some(price)) if self.decision.action == Some(Action::Close) => {
                format!("The position was closed at {}.", at(price))
            }
            ("Filled", Some(price)) => match self.decision.mode {
                Mode::Paper => format!("Filled on paper at {}.", at(price)),
                Mode::Live => format!("Filled on Binance at {}.", at(price)),
            },
            ("Resting", _) => "The order rests until the price reaches it.".to_owned(),
            ("Done", _) => "The protective orders were moved.".to_owned(),
            ("Blocked", _) => {
                let refusals = self.decision.risk_guard.as_ref();
                let refusals = refusals
                    .and_then(|result| result.get("refusals")?.as_array())
                    .map_or(&[][..], Vec::as_slice);
                let details = refusals
                    .iter()
                    .filter_map(|refusal| word(refusal, "detail"));
                let blocked = "Blocked by the Risk Guard.";
                std::iter::once(blocked)
                    .chain(details)
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            _ => self.work.line.why.clone(),
        }
    }
}

/// The seven steps of an agent whose team was not asked yet. `holders` are
/// the models that hold its roles.
pub(super) fn idle(mode: Mode, holders: &HashMap<Role, (String, Service)>) -> Vec<Station> {
    let own = |slug, name: &str, holder: &str| Station {
        slug,
        name: name.to_owned(),
        provider: None,
        holder: holder.to_owned(),
        state: "waiting",
        mark: None,
        came: "Waiting".to_owned(),
    };
    let of_role = |role: Role| {
        let holder = holders.get(&role);
        Station {
            provider: holder.map(|(_, provider)| provider.hue()),
            ..own(
                role.slug(),
                &role.to_string(),
                holder.map_or("No model", |(name, _)| name),
            )
        }
    };
    let mut stations = vec![own("snapshot", "Snapshot", SNAPSHOT)];
    stations.extend(Role::ALL.map(of_role));
    stations.push(own("guard", "Risk Guard", GUARD));
    stations.push(own("order", "Order", venue(mode)));
    stations
}

/// `stations` in the steps that a cycle takes them in (DEC-006): the two
/// analysts are asked together, and everything else comes one by one.
pub(super) fn together(stations: Vec<Station>) -> Vec<Vec<Station>> {
    let analyst = |station: &Station| {
        [Role::MarketAnalyst, Role::SentimentNewsAnalyst]
            .map(Role::slug)
            .contains(&station.slug)
    };
    let mut steps: Vec<Vec<Station>> = Vec::new();
    for station in stations {
        match steps.last_mut() {
            Some(step) if analyst(&station) && step.iter().all(analyst) => step.push(station),
            _ => steps.push(vec![station]),
        }
    }
    steps
}

/// The ticket of an agent that has decided nothing yet.
pub(super) fn no_ticket(running: bool) -> Ticket {
    Ticket {
        state: ("", "Waiting"),
        word: match running {
            true => "Waiting for the first cycle at the next candle close.",
            false => {
                "The agent is not running. Once it is, the order that a cycle comes to is \
                      filled in here."
            }
        }
        .to_owned(),
        busy: false,
        order: None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        db::entity::{
            experience_score::Stance::{self, Bearish, Bullish, Neutral},
            order::{Kind, Side, State},
            provider_model,
        },
        decisions::snapshot::tests::{agent as agent_on, stop_loss},
        scheduler::Timeframe,
        web::decisions::tests::{decided, score},
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// A pair with prices in tenths and quantities in thousandths.
    fn assets() -> Assets {
        Assets {
            base: "BTC".to_owned(),
            quote: "USDT".to_owned(),
            places: Some((1, 3)),
        }
    }

    /// What is on record of a cycle at one moment of it.
    struct Moment {
        agent: agent::Model,
        decision: decision::Model,
        /// What each role came to so far: its stance and its answer.
        answers: Vec<(Role, Option<Stance>, Value)>,
        snapshot: Option<Value>,
        orders: Vec<order::Model>,
        held: Option<(Direction, Decimal)>,
    }

    impl Moment {
        /// A cycle on `market` that has just begun.
        fn begun(market: MarketType) -> Self {
            Self {
                agent: agent_on(market, Timeframe::H1),
                decision: decision::Model {
                    finished_at: None,
                    ..decided(Status::Running, None, None)
                },
                answers: Vec::new(),
                snapshot: None,
                orders: Vec::new(),
                held: None,
            }
        }

        fn measured(mut self) -> Self {
            self.snapshot = Some(json!({
                "price": "50123.45",
                "fees": { "taker_percent": "0.05" },
                "indicators": { "1H": { "rsi_14": "61.7" } },
            }));
            self
        }

        fn answers(mut self, role: Role, stance: Option<Stance>, answer: Value) -> Self {
            self.answers.push((role, stance, answer));
            self
        }

        fn analysed(self) -> Self {
            self.measured()
                .answers(
                    Role::MarketAnalyst,
                    Some(Bullish),
                    json!({ "stance": "bullish" }),
                )
                .answers(
                    Role::SentimentNewsAnalyst,
                    Some(Bearish),
                    json!({ "stance": "bearish" }),
                )
        }

        /// The Strategist has answered `action`, and the system computed
        /// `computed` of it.
        fn proposes(mut self, action: &str, computed: Value) -> Self {
            let answer = json!({
                "stance": "bullish", "action": action, "rationale": "The trend holds.",
            });
            self.decision.computed = Some(computed);
            self.analysed()
                .answers(Role::Strategist, Some(Bullish), answer)
        }

        fn reviewed(self, verdict: &str) -> Self {
            let answer = json!({ "stance": "bullish", "verdict": verdict });
            self.answers(Role::RiskReviewer, Some(Bullish), answer)
        }

        /// The cycle ends as `status`, having decided `said`.
        fn ends(mut self, status: Status, action: Action, said: Value) -> Self {
            self.decision = decision::Model {
                computed: self.decision.computed.take(),
                risk_guard: self.decision.risk_guard.take(),
                mode: self.decision.mode,
                ..decided(status, Some(action), Some(said))
            };
            self
        }

        fn guarded(mut self, result: Value) -> Self {
            self.decision.risk_guard = Some(result);
            self
        }

        fn orders(mut self, side: Side, kind: Kind, state: State) -> Self {
            self.orders.push(order::Model {
                decision_id: Some(self.decision.id),
                side,
                kind,
                state,
                quantity: decimal("0.040"),
                average_price: (state == State::Filled).then(|| decimal("50130")),
                ..stop_loss(&self.agent)
            });
            self
        }

        fn read<T>(&self, read: impl FnOnce(&Cycle) -> T) -> T {
            let asked = |role: Role| provider_model::Model {
                id: 4,
                provider: crate::provider::ProviderId::Claude,
                model_id: "asked".to_owned(),
                display_name: format!("{role} model"),
                status: provider_model::Status::Active,
                structured_output: None,
                live_search: None,
                effort: None,
                context_tokens: None,
                first_seen_at: self.agent.created_at,
                last_seen_at: self.agent.created_at,
            };
            let seated: Vec<Seated> = Role::ALL
                .into_iter()
                .map(|role| {
                    let mut answers = self.answers.iter();
                    let came = answers.find(|(answered, ..)| *answered == role);
                    Seated {
                        role,
                        score: came.map(|(_, stance, _)| score(role, *stance)),
                        model: came.map(|_| asked(role)),
                        output: came
                            .map(|(.., answer)| answer.clone())
                            .filter(|answer| !answer.is_null()),
                    }
                })
                .collect();
            let work = AtWork::of(&self.decision, &seated, &HashMap::new());
            read(&Cycle {
                agent: &self.agent,
                decision: &self.decision,
                seated: &seated,
                work: &work,
                snapshot: self.snapshot.as_ref(),
                orders: &self.orders,
                held: self.held,
                assets: &assets(),
            })
        }

        /// The state of each step, and what it came to.
        fn steps(&self) -> Vec<(&'static str, String)> {
            let stations = self.read(|cycle| cycle.stations());
            let slugs: Vec<&str> = stations.iter().map(|station| station.slug).collect();
            let expected = [
                "snapshot",
                "market_analyst",
                "sentiment_news_analyst",
                "strategist",
                "risk_reviewer",
                "guard",
                "order",
            ];
            assert_eq!(slugs, expected);
            stations
                .into_iter()
                .map(|station| (station.state, station.came))
                .collect()
        }

        fn ticket(&self) -> Ticket {
            self.read(|cycle| cycle.ticket())
        }

        /// How the order stands, and what the page says came of it.
        fn stands(&self) -> (&'static str, String) {
            let ticket = self.ticket();
            let order = ticket.order.unwrap_or_else(|| panic!("{}", ticket.word));
            (ticket.state.1, order.came_of_it)
        }
    }

    /// What the system computes of a proposal to open a long position.
    fn long() -> Value {
        json!({
            "direction": "long",
            "entry_type": "limit",
            "entry_price": "50000",
            "stop_loss": "49500",
            "take_profit": "51500",
            "size": {
                "quantity": "0.04", "notional": "2000", "margin": "400",
                "risk_amount": "20", "risk_per_trade_percent": "2", "leverage": 5,
                "reward_to_risk": "3", "capped_by_capital": false,
            },
        })
    }

    fn carried_out(plan: Value) -> Value {
        json!({ "can_be_carried_out": true, "plan": plan })
    }

    fn told<'a>(steps: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
        steps
            .iter()
            .map(|(state, came)| (*state, came.as_str()))
            .collect()
    }

    /// UI-005, ANI-005: each of the seven steps tells in words how far it
    /// is, from the start of a cycle to its order.
    #[test]
    fn the_steps_follow_a_cycle_to_its_order() {
        const WAITS: (&str, &str) = ("waiting", "Waiting");
        const WORKS: (&str, &str) = ("running", "Working\u{2026}");
        const MEASURED: (&str, &str) = ("completed", "Price 50,123.45, RSI 62");
        const RISES: (&str, &str) = ("completed", "Bullish 0.70");
        const FALLS: (&str, &str) = ("completed", "Bearish 0.70");
        let begun = || Moment::begun(MarketType::Futures);

        // Nobody is asked before the snapshot is taken.
        let steps = begun().steps();
        let mut expected = [WAITS; 7];
        expected[0] = ("running", "Reading the market\u{2026}");
        assert_eq!(told(&steps), expected);

        // Then the two analysts together.
        let steps = begun().measured().steps();
        assert_eq!(
            told(&steps),
            [MEASURED, WORKS, WORKS, WAITS, WAITS, WAITS, WAITS]
        );

        // One that has no view of the market says so too.
        let answer = json!({ "stance": "neutral" });
        let one = begun()
            .measured()
            .answers(Role::MarketAnalyst, Some(Neutral), answer);
        assert_eq!(one.steps()[1], ("completed", "Neutral 0.70".to_owned()));
        let marks = |moment: &Moment| -> Vec<Option<&'static str>> {
            let stations = moment.read(|cycle| cycle.stations());
            stations.into_iter().map(|station| station.mark).collect()
        };
        assert_eq!(marks(&one)[1], Some("flat"));

        let analysed = begun().analysed();
        assert_eq!(
            told(&analysed.steps()),
            [MEASURED, RISES, FALLS, WORKS, WAITS, WAITS, WAITS]
        );
        assert_eq!(marks(&analysed)[1..3], [Some("up"), Some("down")]);

        let proposed = begun().proposes("open_long", carried_out(long()));
        let opens = ("completed", "Open long");
        assert_eq!(
            told(&proposed.steps()),
            [MEASURED, RISES, FALLS, opens, WORKS, WAITS, WAITS]
        );

        let reviewed = proposed.reviewed("approve_reduced");
        let approves = ("completed", "Approve with less risk");
        let checks = ("running", "Checking\u{2026}");
        assert_eq!(
            told(&reviewed.steps()),
            [MEASURED, RISES, FALLS, opens, approves, checks, WAITS]
        );

        // An order is there once the Risk Guard has passed it (DEC-009).
        let placed = reviewed.orders(Side::Buy, Kind::Limit, State::Pending);
        let steps = placed.steps();
        assert_eq!(told(&steps[5..6]), [("completed", "Passed")]);
        assert_eq!(
            told(&steps[6..]),
            [("running", "Paper buy 0.04 BTC, pending")]
        );

        let said = json!({ "action": "open_long", "reason": "approved", "plan": long() });
        let mut ended = placed.ends(Status::Completed, Action::OpenLong, said);
        ended.orders[0].state = State::Filled;
        let ended = ended
            .guarded(json!({ "passed": true, "refusals": [] }))
            .orders(Side::Sell, Kind::StopLoss, State::New);
        let steps = ended.steps();
        assert_eq!(
            told(&steps[5..]),
            [("completed", "Passed"), ("completed", "Paper buy 0.04 BTC"),]
        );
        assert_eq!(marks(&ended)[5..], [Some("yes"), Some("yes")]);
        // Who takes a step is named: a model of a provider, or the system.
        let stations = ended.read(|cycle| cycle.stations());
        assert_eq!(stations[1].holder, "Market Analyst model");
        assert_eq!(stations[1].provider, Some(Service::Claude.hue()));
        assert_eq!(stations[5].holder, GUARD);
        assert_eq!(stations[6].holder, "Paper, simulated fill");
        assert_eq!((stations[0].provider, stations[6].provider), (None, None));
        // UI-004: where the order went is told of the mode of its cycle.
        let mut live = ended;
        live.decision.mode = Mode::Live;
        let stations = live.read(|cycle| cycle.stations());
        assert_eq!(stations[6].holder, "Live, on Binance");
        assert_eq!(stations[6].came, "Live buy 0.04 BTC");
    }

    /// ANI-005: a cycle that broke off says where, and what came after it is
    /// not said to wait.
    #[test]
    fn the_steps_of_a_cycle_that_broke_off_say_so() {
        // The market could not be read.
        let said = json!({ "reason": "no_snapshot" });
        let blind = Moment::begun(MarketType::Spot).ends(Status::Failed, Action::Hold, said);
        let steps = blind.steps();
        assert_eq!(steps[0], ("failed", "Not taken".to_owned()));
        assert_eq!(told(&steps[1..5]), [("skipped", "Not asked"); 4]);
        assert_eq!(told(&steps[5..]), [("skipped", "Not reached"); 2]);

        // The Strategist gave no valid answer.
        let said = json!({
            "reason": "call_failed", "role": "strategist", "failure": "timed_out",
        });
        let failed = Moment::begun(MarketType::Spot)
            .analysed()
            .answers(Role::Strategist, None, Value::Null)
            .ends(Status::Failed, Action::Hold, said);
        let steps = failed.steps();
        assert_eq!(steps[3], ("failed", "No valid answer".to_owned()));
        assert_eq!(steps[4], ("skipped", "Not asked".to_owned()));
        assert_eq!(told(&steps[5..]), [("skipped", "Not reached"); 2]);
        // There is no order, and why.
        let ticket = failed.ticket();
        assert_eq!(ticket.state, ("failed", "No order"));
        assert!(
            ticket.word.starts_with("The Strategist gave no answer"),
            "{}",
            ticket.word
        );
        assert!(!ticket.busy && ticket.order.is_none());

        // DB-005: a snapshot that is no longer kept was still taken.
        let mut old = Moment::begun(MarketType::Spot)
            .proposes("hold", carried_out(Value::Null))
            .reviewed("approve")
            .ends(
                Status::Completed,
                Action::Hold,
                json!({ "action": "hold", "reason": "proposed_hold" }),
            );
        old.snapshot = None;
        let steps = old.steps();
        assert_eq!(steps[0], ("completed", "No longer kept".to_owned()));
        // Whoever holds sends nothing, and there is nothing to check.
        assert_eq!(
            told(&steps[3..]),
            [
                ("completed", "Hold"),
                ("completed", "Approve"),
                ("completed", "Nothing to check"),
                ("completed", "No order"),
            ]
        );
    }

    /// UI-005: the order of an agent is filled in as its cycle comes to it.
    /// Until then the ticket says what it waits for, and never shows an
    /// order that nobody proposed.
    #[test]
    fn the_ticket_waits_for_a_proposal() {
        let ticket = Moment::begun(MarketType::Futures).analysed().ticket();
        assert_eq!(ticket.state, ("busy", "Preparing"));
        assert!(ticket.busy && ticket.order.is_none());

        // The Strategist holds, with its reason.
        let holds = Moment::begun(MarketType::Futures).proposes("hold", carried_out(Value::Null));
        let ticket = holds.ticket();
        assert_eq!(ticket.state, ("", "Hold"));
        assert_eq!(
            ticket.word,
            "No order: the Strategist chose to hold. The trend holds."
        );
        assert!(!ticket.busy && ticket.order.is_none());

        // What it proposes does not apply.
        let problem = json!({ "can_be_carried_out": false, "problem": "no position is open" });
        let ticket = Moment::begun(MarketType::Futures)
            .proposes("close", problem)
            .ticket();
        assert_eq!(ticket.state, ("", "Not placed"));
        assert_eq!(
            ticket.word,
            "The Strategist proposed to close the position, and that cannot be used: no position \
             is open."
        );

        // An agent that has decided nothing.
        let waits = no_ticket(true);
        assert_eq!(waits.state, ("", "Waiting"));
        assert!(waits.word.contains("the next candle close"));
        assert!(
            no_ticket(false)
                .word
                .starts_with("The agent is not running.")
        );
    }

    /// UI-005: the order tells what the system computed of the proposal, in
    /// the assets of the pair, and how it stands at every step.
    #[test]
    fn the_ticket_shows_the_order_and_how_it_stands() {
        let opens =
            || Moment::begun(MarketType::Futures).proposes("open_long", carried_out(long()));
        let under_review = opens().ticket();
        assert_eq!(under_review.state, ("busy", "Under review"));
        let order = under_review.order.unwrap();
        assert_eq!(
            order.kinds(),
            [("Limit", true), ("Market", false), ("Stop", false)]
        );
        assert_eq!(order.tags, ["Isolated", "5x"]);
        assert!(order.buys && !order.reduces);
        assert_eq!(order.sides, ["Buy / Long", "Sell / Short"]);
        assert_eq!(order.price, "50,000.0 USDT");
        assert_eq!(order.size.as_deref(), Some("0.04 BTC"));
        // 400 of the 1000 that are allocated.
        assert_eq!(order.used, Some(40));
        assert_eq!(order.take_profit.as_deref(), Some("51,500.0 USDT"));
        assert_eq!(order.stop_loss.as_deref(), Some("49,500.0 USDT"));
        assert_eq!(order.does, "Buy / Long BTC");
        assert_eq!(order.sending, "");
        assert_eq!(order.came_of_it, "Waiting for the Risk Reviewer.");
        let hue = Some(Service::Claude.hue());
        let facts = |order: &Proposed| -> Vec<(&'static str, Option<&'static str>, String)> {
            order.facts.clone()
        };
        let fact = |label, provider, told: &str| (label, provider, told.to_owned());
        assert_eq!(
            facts(&order),
            [
                fact("Candle close", None, "2026-12-22 12:00 UTC"),
                fact("Proposed by", hue, "Strategist model"),
                fact("Reviewed by", None, "A model that is no longer listed"),
                fact("Verdict", None, "Waiting"),
                fact("Risk Guard", None, "Waiting"),
                fact("Value at entry", None, "2,000.00 USDT"),
                fact("Margin", None, "400.00 USDT"),
                // 0.05% of 2000.
                fact("Estimated entry fee", None, "1.00 USDT"),
                fact("Loss at the stop-loss", None, "20.00 USDT"),
            ]
        );

        // Under way.
        let reviewed = || opens().reviewed("approve");
        let checked = "The Risk Guard is checking the fixed limits.";
        assert_eq!(reviewed().stands(), ("Checking limits", checked.to_owned()));
        let sent = || reviewed().orders(Side::Buy, Kind::Limit, State::Pending);
        let paper = "Filling the order on paper.";
        assert_eq!(sent().stands(), ("Placing", paper.to_owned()));
        let mut live = sent();
        live.decision.mode = Mode::Live;
        let to_binance = "Sending the order to Binance.";
        assert_eq!(live.stands(), ("Placing", to_binance.to_owned()));
        assert_eq!(live.ticket().order.unwrap().sending, "going");

        // Over, with each state that an order can have.
        let approved = json!({ "action": "open_long", "reason": "approved", "plan": long() });
        let ended = |state: State| {
            let mut ended = reviewed().orders(Side::Buy, Kind::Limit, state);
            ended = ended.ends(Status::Completed, Action::OpenLong, approved.clone());
            ended.guarded(json!({ "passed": true, "refusals": [] }))
        };
        let filled = ended(State::Filled);
        let at = "Filled on paper at 50,130.0 USDT.";
        assert_eq!(filled.stands(), ("Filled", at.to_owned()));
        assert_eq!(ended(State::New).stands().0, "Resting");
        assert_eq!(ended(State::PartiallyFilled).stands().0, "Partly filled");
        for (state, stands) in [
            (State::Canceled, "Cancelled"),
            (State::Rejected, "Refused"),
            (State::Expired, "Expired"),
        ] {
            let ticket = ended(state).ticket();
            assert_eq!(ticket.state.1, stands);
            // Its button is not lit: nothing is sent.
            assert_eq!(ticket.order.unwrap().sending, "off", "{state:?}");
        }
        let mut live = filled;
        live.decision.mode = Mode::Live;
        assert_eq!(live.stands().1, "Filled on Binance at 50,130.0 USDT.");

        // Stopped at one of the gates, with why.
        let held =
            |reason: &str| json!({ "action": "hold", "reason": reason, "proposed": "open_long" });
        let rejected =
            opens()
                .reviewed("reject")
                .ends(Status::Completed, Action::Hold, held("rejected"));
        let ticket = rejected.ticket();
        assert_eq!(ticket.state, ("blocked", "Rejected"));
        let order = ticket.order.unwrap();
        assert_eq!(order.sending, "off");
        assert!(
            order.came_of_it.contains("the Risk Reviewer rejected it"),
            "{}",
            order.came_of_it
        );
        assert!(order.facts.contains(&fact("Verdict", None, "Reject")));
        let refusals = json!([
            { "rule": "daily_loss", "detail": "The agent lost 6.2% today." },
            { "rule": "min_confidence", "detail": "The confidence is 0.5." },
        ]);
        let blocked = reviewed()
            .guarded(json!({ "passed": false, "refusals": refusals }))
            .ends(Status::Completed, Action::Hold, held("risk_guard"));
        let why = "Blocked by the Risk Guard. The agent lost 6.2% today. The confidence is 0.5.";
        assert_eq!(blocked.stands(), ("Blocked", why.to_owned()));
        assert_eq!(blocked.steps()[5], ("completed", "Blocked".to_owned()));
        let moved = reviewed().ends(Status::Completed, Action::Hold, held("price_moved"));
        assert_eq!(moved.stands().0, "Not placed");
        // The Risk Reviewer gave no valid answer.
        let said = json!({
            "reason": "call_failed", "role": "risk_reviewer", "failure": "timed_out",
        });
        let unreviewed = opens().answers(Role::RiskReviewer, None, Value::Null).ends(
            Status::Failed,
            Action::Hold,
            said,
        );
        assert_eq!(unreviewed.ticket().state, ("failed", "No order"));
    }

    /// UI-005: an order that closes a position takes from it, on the side
    /// that it takes, and one that protects a position is a stop order.
    #[test]
    fn the_ticket_tells_an_order_that_takes_from_a_position() {
        let closes = |market: MarketType, direction: Direction| {
            let mut moment = Moment::begun(market).proposes("close", carried_out(json!({})));
            moment.held = Some((direction, decimal("0.025")));
            moment.ticket().order.unwrap()
        };
        let order = closes(MarketType::Futures, Direction::Long);
        assert!(order.reduces && !order.buys);
        assert_eq!(order.does, "Close long");
        assert_eq!(
            (order.kind, order.price.as_str()),
            ("Market", "Market price")
        );
        assert_eq!(order.size.as_deref(), Some("0.025 BTC"));
        assert_eq!((order.stop_loss, order.used), (None, None));
        let order = closes(MarketType::Futures, Direction::Short);
        assert!(order.buys);
        assert_eq!(order.does, "Close short");
        let order = closes(MarketType::Spot, Direction::Long);
        assert_eq!(order.does, "Sell BTC");
        assert_eq!(order.sides, ["Buy", "Sell"]);
        assert_eq!(order.tags, ["Spot"]);

        // Once it is filled the position is gone, and the order still says
        // which one it closed.
        let said = json!({ "action": "close", "reason": "approved", "plan": {} });
        let closed = Moment::begun(MarketType::Futures)
            .proposes("close", carried_out(json!({})))
            .reviewed("approve")
            .orders(Side::Buy, Kind::Market, State::Filled)
            .ends(Status::Completed, Action::Close, said);
        assert_eq!(closed.ticket().order.unwrap().does, "Close short");
        assert_eq!(
            closed.stands(),
            (
                "Filled",
                "The position was closed at 50,130.0 USDT.".to_owned()
            )
        );
        assert_eq!(closed.steps()[6].1, "Position closed");

        // The protective orders are moved.
        let plan = json!({ "stop_loss": "49900", "take_profit": "52000" });
        let said = json!({ "action": "adjust", "reason": "approved", "plan": plan.clone() });
        let mut moved = Moment::begun(MarketType::Futures)
            .proposes("adjust", carried_out(plan))
            .reviewed("approve")
            .orders(Side::Sell, Kind::StopLoss, State::New)
            .ends(Status::Completed, Action::Adjust, said);
        moved.held = Some((Direction::Long, decimal("0.04")));
        assert_eq!(moved.steps()[6].1, "Protective orders moved");
        let order = moved.ticket().order.unwrap();
        assert_eq!((order.kind, order.reduces), ("Stop", true));
        assert_eq!(order.does, "Move the protective orders");
        assert_eq!(order.stop_loss.as_deref(), Some("49,900.0 USDT"));
    }

    /// EXC-012: while the exchange has not told the assets of a pair, an
    /// amount has no unit, and never a wrong one.
    #[test]
    fn an_amount_without_a_known_asset_has_no_unit() {
        let unknown = Assets::of(None);
        assert_eq!(unknown.priced(decimal("50000.5")), "50,000.5");
        assert_eq!(unknown.bought(decimal("0.040")), "0.04");
        assert_eq!(unknown.paid(decimal("20")), "20.00");
        assert_eq!(assets().priced(decimal("50000")), "50,000.0 USDT");
    }

    /// DEC-006, ANI-002: the two analysts are asked together, and everything
    /// else comes one by one. A team that was not asked yet waits.
    #[test]
    fn the_two_analysts_share_a_step() {
        let holders = HashMap::from([(
            Role::Strategist,
            ("Claude Opus".to_owned(), Service::Claude),
        )]);
        let steps = together(idle(Mode::Live, &holders));
        let slugs: Vec<Vec<&str>> = steps
            .iter()
            .map(|step| step.iter().map(|station| station.slug).collect())
            .collect();
        assert_eq!(
            slugs,
            [
                vec!["snapshot"],
                vec!["market_analyst", "sentiment_news_analyst"],
                vec!["strategist"],
                vec!["risk_reviewer"],
                vec!["guard"],
                vec!["order"],
            ]
        );
        let stations: Vec<&Station> = steps.iter().flatten().collect();
        assert!(stations.iter().all(|station| station.state == "waiting"));
        assert_eq!(stations[1].holder, "No model");
        assert_eq!(stations[3].holder, "Claude Opus");
        assert_eq!(stations[3].provider, Some(Service::Claude.hue()));
        assert_eq!(stations[6].holder, "Live, on Binance");
    }
}
