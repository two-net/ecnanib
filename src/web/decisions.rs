//! The decision pages (DEC-014): what an agent decided, and why.
//!
//! - **The decisions of an agent**, for its owner: every cycle, the newest
//!   first, each with what the agent did and why.
//! - **A decision**, for the owner of its agent: the decision record
//!   (DEC-013). What each role said, with its model and its prompt version,
//!   and how its stance was scored once the evaluation horizon had passed
//!   (DXP-002); what the system computed of the proposal; the Risk Guard's
//!   result; the orders that came of it; the calls with their tokens and
//!   their cost; and the snapshot that it was all decided on.
//!
//! Another user's agent does not exist here (ACC-004), for an Administrator
//! either (ADM-002).
//!
//! The page of an agent takes two views of a cycle from here: the team at
//! work on it ([`AtWork`], ANI-002), and the candles that it decided on as a
//! drawing ([`Chart`], ANI-001).
//!
//! What a provider wrote is shown as the text it is. A record keeps its
//! snapshot and its answers for the retention periods of the configuration
//! file (DB-005): a page says so where a part is gone.
//!
//! The rules are in [`decisions`].

use askama::Template;
use axum::{
    Router,
    extract::{FromRequestParts, Path, Query, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
    routing::get,
};
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveEnum, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder,
    prelude::Decimal,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    agents::owned,
    cycle::Assets,
    minute,
    orders::OrderRow,
    page, second,
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    agents::{self, settings::written},
    amounts::usd,
    db::entity::{
        agent::{self, Mode},
        ai_call,
        credential::Service,
        decision::{self, Action, Status},
        entry_proposal::{self, Cause, Reached},
        experience_score::{self, Outcome},
        order, provider_model,
    },
    decisions::{self, Call, Consultation, PAGE, Seated},
    prompts::output,
    provider::Role,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agents/{id}/decisions", get(decisions_page))
        .route("/agents/{id}/decisions/{decision}", get(decision_page))
}

/// The agent and the decision that the address of a request names. An
/// address that holds no two numbers names none, and does not exist.
struct Addressed {
    agent: i64,
    decision: i64,
}

/// A number as an address writes an identifier.
pub(super) fn identifier(text: &str) -> Option<i64> {
    let digits = !text.is_empty() && text.len() <= 18 && text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

impl<S: Send + Sync> FromRequestParts<S> for Addressed {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let named = Path::<(String, String)>::from_request_parts(parts, state).await;
        let numbers = named.ok().and_then(|Path((agent, decision))| {
            Some(Self {
                agent: identifier(&agent)?,
                decision: identifier(&decision)?,
            })
        });
        numbers.ok_or(StatusCode::NOT_FOUND)
    }
}

/// A decision as a list tells it: what the agent did, and why.
pub(super) struct Line {
    pub id: i64,
    /// The mode that the agent was in when the cycle ran (UI-004).
    pub mode: Mode,
    /// The candle close that it decided at, in UTC.
    pub close: String,
    /// The same in milliseconds, for whoever tells it in another time zone.
    pub at: i64,
    /// As a style names the status, and as a person reads it.
    pub status: (&'static str, &'static str),
    pub action: &'static str,
    pub why: String,
    /// What its AI calls cost.
    pub cost: String,
}

impl Line {
    pub(super) fn of(decision: &decision::Model) -> Self {
        let status = match decision.status {
            Status::Running => ("running", "Running"),
            Status::Completed => ("completed", "Decided"),
            Status::Skipped => ("skipped", "Skipped"),
            Status::Failed => ("failed", "Failed"),
        };
        let action = match (decision.status, decision.action) {
            (Status::Running, _) => "Deciding",
            (_, Some(Action::OpenLong)) => "Open long",
            (_, Some(Action::OpenShort)) => "Open short",
            (_, Some(Action::Close)) => "Close",
            (_, Some(Action::Adjust)) => "Adjust",
            (_, Some(Action::Hold)) => "Hold",
            (_, None) => "No decision",
        };
        let why = match (&decision.final_decision, decision.status) {
            (Some(decided), _) => decisions::why(decided),
            (None, Status::Running) => "The cycle is running.".to_owned(),
            (None, _) => "The record does not say why.".to_owned(),
        };
        Self {
            id: decision.id,
            mode: decision.mode,
            close: minute(decision.candle_close_at),
            at: decision.candle_close_at.timestamp_millis(),
            status,
            action,
            why,
            cost: match decision.status {
                Status::Running => String::new(),
                _ => dollars(decision.ai_cost),
            },
        }
    }

    /// The decision as the programming interface tells it (API-005). Its
    /// status is told as the styles name it, for the app to word.
    pub(super) fn told(&self) -> Value {
        json!({
            "id": self.id,
            "mode": self.mode.slug(),
            "at": self.at,
            "status": self.status.0,
            "action": self.action,
            "why": self.why,
            "cost": self.cost,
        })
    }
}

/// The team at work on one cycle, as the page of an agent shows it
/// (UI-005, ANI-002): each role with how far it is, and with what it came to
/// once it has finished. Every state is told in words, whatever else shows
/// it (ANI-005).
pub(super) struct AtWork {
    /// The cycle, as a list tells it.
    pub(super) line: Line,
    /// The four roles, in the order they are asked.
    pub(super) seats: Vec<Seat>,
}

/// A role of the team at work.
pub(super) struct Seat {
    pub(super) role: Role,
    /// The model that holds the role, and its provider.
    pub(super) model: Option<(String, Service)>,
    /// As a style names the state, and as a person reads it.
    pub(super) state: (&'static str, &'static str),
}

impl AtWork {
    /// `decision` with its roles as [`decisions::consulted`] read them.
    /// `holders` are the models that hold the roles of the agent now: a
    /// role that is still to be asked is asked with that one.
    pub(super) fn of(
        decision: &decision::Model,
        seated: &[Seated],
        holders: &HashMap<Role, (String, Service)>,
    ) -> Self {
        let running = decision.status == Status::Running;
        let finished = |role: Role| {
            let mut seats = seated.iter();
            seats.any(|seat| seat.role == role && seat.score.is_some())
        };
        let seat = |seated: &Seated| {
            let stance = seated.score.as_ref().and_then(|score| score.stance);
            let state = match &seated.score {
                Some(_) if stance.is_some() => ("completed", "Answered"),
                Some(_) => ("failed", "No valid answer"),
                None if !running => ("skipped", "Not asked"),
                None => {
                    // DEC-006: the two analysts together, then the
                    // Strategist, then the Risk Reviewer.
                    let asked = match seated.role {
                        Role::MarketAnalyst | Role::SentimentNewsAnalyst => true,
                        Role::Strategist => {
                            finished(Role::MarketAnalyst) && finished(Role::SentimentNewsAnalyst)
                        }
                        Role::RiskReviewer => finished(Role::Strategist),
                    };
                    match asked {
                        true => ("running", "Working"),
                        false => ("waiting", "Waiting"),
                    }
                }
            };
            let model = seated.model.as_ref();
            Seat {
                role: seated.role,
                // The model that was asked. For a role that is still to be
                // asked, the one that holds it.
                model: model
                    .map(|model| (model.display_name.clone(), model.provider.into()))
                    .or_else(|| holders.get(&seated.role).cloned()),
                state,
            }
        };
        Self {
            line: Line::of(decision),
            seats: seated.iter().map(seat).collect(),
        }
    }
}

/// The latest cycle of an agent that asked anybody, with everything that is
/// on record of it, and the models that hold the roles of the agent now.
pub(super) struct Working {
    pub(super) holders: HashMap<Role, (String, Service)>,
    pub(super) cycle: Option<OnRecord>,
}

pub(super) struct OnRecord {
    pub(super) decision: decision::Model,
    pub(super) seated: Vec<Seated>,
    pub(super) work: AtWork,
    pub(super) snapshot: Option<Value>,
    pub(super) orders: Vec<order::Model>,
}

impl Working {
    pub(super) async fn read(
        db: &impl ConnectionTrait,
        agent: &agent::Model,
    ) -> Result<Self, DbErr> {
        let team = agents::team(db, agent.id).await?;
        let holders: HashMap<_, _> = team
            .into_iter()
            .filter_map(|(role, model)| {
                let model = model?;
                Some((role, (model.display_name, model.provider.into())))
            })
            .collect();
        // A cycle that was skipped asked nobody.
        let latest = decision::Entity::find()
            .filter(decision::Column::AgentId.eq(agent.id))
            .filter(decision::Column::Status.ne(Status::Skipped))
            .order_by_desc(decision::Column::CandleCloseAt)
            .order_by_desc(decision::Column::Id)
            .one(db)
            .await?;
        let cycle = match latest {
            Some(decision) => {
                let seated = decisions::consulted(db, &decision).await?;
                Some(OnRecord {
                    snapshot: decisions::snapshot_of(db, &decision).await?,
                    orders: order::Entity::find()
                        .filter(order::Column::DecisionId.eq(decision.id))
                        .order_by_asc(order::Column::Id)
                        .all(db)
                        .await?,
                    work: AtWork::of(&decision, &seated, &holders),
                    seated,
                    decision,
                })
            }
            None => None,
        };
        Ok(Self { holders, cycle })
    }
}

/// The candles that a cycle decided on, as the page of an agent draws them
/// (ANI-001): the newest of the agent's own timeframe, from the snapshot of
/// the cycle (DEC-002). A cycle stores its snapshot before it asks anybody,
/// so the drawing takes its next candle at every candle close.
///
/// The drawing has units of its own: [`Chart::SLOT`] across for each candle,
/// and [`Chart::HEIGHT`] from its top to its bottom, whatever room the page
/// gives it. It is always [`Chart::WIDTH`] wide, with the newest candle at
/// its right: a candle is as wide whatever their number. What it shows is told beside it in figures too, and the record
/// of the decision lists every candle.
pub(super) struct Chart {
    /// The name of the timeframe.
    pub(super) interval: String,
    /// The oldest first.
    pub(super) sticks: Vec<Stick>,
    /// The close of the newest candle.
    pub(super) last: String,
    /// The highest and the lowest price of the candles: the top and the
    /// bottom line of the drawing.
    pub(super) high: String,
    pub(super) low: String,
}

/// One candle of a [`Chart`].
pub(super) struct Stick {
    /// What it holds, in words.
    pub(super) told: String,
    /// It closed no lower than it opened. Told by its shape, and by its
    /// color too.
    pub(super) up: bool,
    /// Where its room starts.
    pub(super) x: usize,
    /// Where its high and its low are.
    pub(super) wick: (String, String),
    /// Where its body starts, and how tall it is.
    pub(super) body: (String, String),
}

impl Chart {
    /// How many candles are drawn at most: the newest.
    pub(super) const DRAWN: usize = 60;
    /// The room of one candle across the drawing.
    pub(super) const SLOT: usize = 10;
    /// How wide the drawing is.
    pub(super) const WIDTH: usize = Self::DRAWN * Self::SLOT;
    /// How tall the drawing is.
    pub(super) const HEIGHT: u32 = 100;
    /// The room above the highest price and below the lowest.
    pub(super) const EDGE: u32 = 4;

    /// The candles of the agent's own timeframe that the snapshot `content`
    /// holds. None where it holds none that can be read.
    pub(super) fn of(content: &Value) -> Option<Self> {
        let part = content.get("candles")?;
        let rows = candle_rows(part)?;
        // A candle: when it opened, as it is written, and its open, high,
        // low and close.
        let candles: Vec<(&str, [Decimal; 4])> = rows
            .iter()
            .filter_map(|row| {
                let [opened, prices @ ..] = row.get(..5)? else {
                    return None;
                };
                let mut read = prices.iter().map(|price| price.parse::<Decimal>().ok());
                let prices = [read.next()??, read.next()??, read.next()??, read.next()??];
                Some((opened.as_str(), prices))
            })
            .collect();
        let older = candles.len().saturating_sub(Self::DRAWN);
        let candles = &candles[older..];
        let (_, [.., last]) = candles.last()?;
        let high = candles.iter().map(|(_, [_, high, ..])| *high).max()?;
        let low = candles.iter().map(|(_, [_, _, low, _])| *low).min()?;
        // From the highest price at the top to the lowest at the bottom.
        // Where they are the same, everything is in the middle.
        let room = Decimal::from(Self::HEIGHT - 2 * Self::EDGE);
        let at = |price: Decimal| {
            let below = (high - price)
                .checked_div(high - low)
                .unwrap_or(Decimal::new(5, 1));
            (Decimal::from(Self::EDGE) + below * room).round_dp(2)
        };
        let sticks = candles
            .iter()
            .enumerate()
            .map(|(nth, (opened, [open, high, low, close]))| {
                let when = match DateTime::parse_from_rfc3339(opened) {
                    Ok(at) => minute(at.with_timezone(&Utc)),
                    Err(_) => (*opened).to_owned(),
                };
                let (top, bottom) = (at(*open.max(close)), at(*open.min(close)));
                // A candle that closed where it opened is still drawn.
                let tall = (bottom - top).max(Decimal::new(6, 1));
                Stick {
                    told: format!(
                        "{when}: open {}, high {}, low {}, close {}",
                        written(*open),
                        written(*high),
                        written(*low),
                        written(*close)
                    ),
                    up: close >= open,
                    x: (Self::DRAWN - candles.len() + nth) * Self::SLOT,
                    wick: (written(at(*high)), written(at(*low))),
                    body: (written(top), written(tall)),
                }
            })
            .collect();
        Some(Self {
            interval: or_dash(told(part, "interval")),
            sticks,
            last: written(*last),
            high: written(high),
            low: written(low),
        })
    }
}

/// The candles that a part of a snapshot holds, the oldest first, each as
/// its cells: when it opened, its open, high, low and close, and its volume.
fn candle_rows(part: &Value) -> Option<Vec<Vec<String>>> {
    let cells = |row: &Value| -> Option<Vec<String>> {
        let cells = row.as_array()?.iter();
        Some(
            cells
                .map(|cell| cell.as_str().unwrap_or_default().to_owned())
                .collect(),
        )
    };
    let rows = part.get("rows")?.as_array()?;
    Some(rows.iter().filter_map(cells).collect())
}

/// A cost in US dollars. One that is not known is said to be unknown, and
/// is never shown as nothing (COST-003). Neither is that of a call that cost
/// less than the hundredth of a cent: it is told to the millionth of a
/// dollar.
fn dollars(cost: Option<Decimal>) -> String {
    match cost {
        Some(cost) if cost.round_dp(4).is_zero() => match cost.round_dp(6) {
            small if small.is_zero() => usd(small),
            small => format!("${}", written(small)),
        },
        Some(cost) => usd(cost),
        None => "Unknown".to_owned(),
    }
}

/// A time that a snapshot holds, to the second, in UTC. A dash where it
/// holds none.
fn moment(text: Option<String>) -> String {
    let Some(text) = text else {
        return "—".to_owned();
    };
    match DateTime::parse_from_rfc3339(&text) {
        Ok(at) => second(at.with_timezone(&Utc)),
        Err(_) => text,
    }
}

/// A length of time in seconds, to a tenth.
pub(super) fn seconds(milliseconds: i64) -> String {
    let tenths = (milliseconds + 50) / 100;
    format!("{}.{} s", tenths / 10, tenths % 10)
}

#[derive(Template)]
#[template(path = "decisions.html")]
struct DecisionsPage<'a> {
    account: Option<Account<'a>>,
    agent_id: i64,
    agent_name: &'a str,
    /// The mode that the agent is in now. A line tells that of its cycle.
    mode: Mode,
    lines: Vec<Line>,
    /// Whether these are the latest decisions.
    latest: bool,
    /// The decision that the next page starts before, if there is one.
    older: Option<i64>,
}

#[derive(Template)]
#[template(path = "decision.html")]
struct DecisionPage<'a> {
    account: Option<Account<'a>>,
    agent_id: i64,
    agent_name: &'a str,
    mode: Mode,
    line: Line,
    started: String,
    /// How long the cycle took.
    took: Option<String>,
    roles: Vec<RoleView>,
    /// What the system computed of the proposal (DEC-003).
    plan: Vec<(&'static str, String)>,
    guard: Option<Guard>,
    /// The orders that came of the decision, oldest first.
    orders: Vec<OrderRow>,
    calls: Vec<CallRow>,
    snapshot: Option<Snapshot>,
    /// How long a record keeps its snapshot and its answers, in days.
    snapshot_days: u32,
    outputs_days: u32,
}

/// What a decision record holds of one role.
struct RoleView {
    role: Role,
    asked: bool,
    /// The model that held the role, and its provider.
    model: Option<(String, Service)>,
    /// The address and the number of the prompt version.
    version: Option<(String, i32)>,
    stance: Option<String>,
    confidence: Option<String>,
    /// How the stance was scored (DXP-002). None while it is not.
    scored: Option<Scored>,
    rationale: Option<String>,
    /// What else the role answered: the proposal, or the verdict.
    said: Vec<(&'static str, String)>,
    reasons: Vec<String>,
    /// How its calls ended, where none gave a valid answer.
    failed: Option<String>,
    /// The prompt as it was sent.
    prompt: Option<String>,
    /// Whether what it was asked and what it answered is no longer kept.
    removed: bool,
}

/// How a stance was scored against the price move that followed
/// (DXP-002).
struct Scored {
    outcome: &'static str,
    /// The prices that it was judged on, and the rule.
    how: String,
    /// What the proposal that the role rejected would have come to
    /// (DXP-004): hypothetical, and said to be (ENX-004).
    rejected: Option<&'static str>,
}

impl Scored {
    /// How `score` was scored. `proposal` is the proposal to open a
    /// position of its cycle, if the cycle made one.
    fn of(
        score: &experience_score::Model,
        proposal: Option<&entry_proposal::Model>,
    ) -> Option<Self> {
        let outcome = match score.outcome? {
            Outcome::Correct => "Correct",
            Outcome::Incorrect => "Incorrect",
            Outcome::Neutral => "Neither",
        };
        let price = |price: Option<Decimal>| or_dash(price.map(written));
        let rule = score
            .rule_version
            .map_or_else(String::new, |version| format!(" Rule version {version}."));
        Some(Self {
            outcome,
            how: format!(
                "The price went from {} to {} over the evaluation horizon, and a move counted \
                 from {}.{rule}",
                price(score.reference_price),
                price(score.horizon_price),
                price(score.min_move),
            ),
            // Measured of the entry, once its follow-up window has passed.
            rejected: proposal
                .filter(|proposal| proposal.cause == Some(Cause::Rejected))
                .filter(|_| score.role == Role::RiskReviewer)
                .and_then(|proposal| proposal.first_reached)
                .map(|reached| match reached {
                    Reached::TakeProfit => {
                        "Hypothetical: the proposal that it rejected would have reached its \
                         take-profit before its stop-loss."
                    }
                    Reached::StopLoss => {
                        "Hypothetical: the proposal that it rejected would have reached its \
                         stop-loss before its take-profit."
                    }
                    Reached::Neither => {
                        "Hypothetical: the proposal that it rejected would have reached neither \
                         its take-profit nor its stop-loss in the follow-up window."
                    }
                }),
        })
    }
}

/// The Risk Guard's result (RSK-002).
struct Guard {
    passed: bool,
    refusals: Vec<String>,
}

struct CallRow {
    role: String,
    model: String,
    at: String,
    took: String,
    outcome: (&'static str, &'static str),
    tokens: String,
    cost: String,
}

/// The snapshot of a decision record, as a person reads it.
struct Snapshot {
    facts: Vec<(&'static str, String)>,
    /// The names of the two timeframes.
    timeframes: (String, String),
    /// An indicator, and its value on each of the two.
    indicators: Vec<(&'static str, String, String)>,
    candles: Vec<Candles>,
}

struct Candles {
    interval: String,
    rows: Vec<Vec<String>>,
}

/// What a snapshot or an answer holds under `name`, as text. Nothing where
/// it holds nothing.
fn told(value: &Value, name: &str) -> Option<String> {
    match value.get(name)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// A number that a record holds under `name`, as `write` writes it. What is
/// no number is told as it is.
fn told_as(value: &Value, name: &str, write: impl Fn(Decimal) -> String) -> Option<String> {
    let held = told(value, name)?;
    Some(held.parse().map(write).unwrap_or(held))
}

fn or_dash(text: Option<String>) -> String {
    text.unwrap_or_else(|| "—".to_owned())
}

/// A word that the service wrote, with a capital.
pub(super) fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// What a role answered beside its stance: the Strategist's proposal
/// (DEC-007), or the Risk Reviewer's verdict (DEC-008).
fn said(answer: &Value, assets: &Assets) -> Vec<(&'static str, String)> {
    let mut said = Vec::new();
    let named = |name: &str| told(answer, name);
    let priced = |name: &str| told_as(answer, name, |price| assets.price(price));
    if let Some(action) = named(output::name::ACTION) {
        let action = match action.as_str() {
            "open_long" => "Open a long position",
            "open_short" => "Open a short position",
            "close" => "Close the position",
            "adjust" => "Adjust the protective orders",
            "hold" => "Hold",
            _ => "Something that this build does not know",
        };
        said.push(("Proposal", action.to_owned()));
    }
    if let Some(entry) = named(output::name::ENTRY_TYPE) {
        let entry = match priced(output::name::ENTRY_PRICE) {
            Some(price) => format!("{} at {price}", capitalized(&entry)),
            None => capitalized(&entry),
        };
        said.push(("Entry", entry));
    }
    for (label, name) in [
        ("Stop-loss", output::name::STOP_LOSS),
        ("Take-profit", output::name::TAKE_PROFIT),
    ] {
        if let Some(price) = priced(name) {
            said.push((label, price));
        }
    }
    if let Some(leverage) = named(output::name::LEVERAGE) {
        said.push(("Leverage", format!("{leverage}x")));
    }
    if let Some(verdict) = named(output::name::VERDICT) {
        let verdict = match verdict.as_str() {
            output::APPROVE => "Approve",
            output::APPROVE_REDUCED => "Approve with reduced risk",
            output::REJECT => "Reject",
            _ => "Something that this build does not know",
        };
        said.push(("Verdict", verdict.to_owned()));
    }
    if let Some(risk) = named(output::name::RISK_PER_TRADE_PERCENT) {
        said.push(("Reduced risk per trade", format!("{risk}%")));
    }
    said
}

fn outcome(outcome: ai_call::Outcome) -> (&'static str, &'static str) {
    match outcome {
        ai_call::Outcome::Succeeded => ("valid", "Answered"),
        ai_call::Outcome::InvalidOutput => ("invalid", "Invalid answer"),
        ai_call::Outcome::TimedOut => ("invalid", "Timed out"),
        ai_call::Outcome::Failed => ("invalid", "Failed"),
    }
}

fn role_view(
    consulted: &Consultation,
    proposal: Option<&entry_proposal::Model>,
    assets: &Assets,
) -> RoleView {
    let Consultation {
        role,
        score,
        model,
        version,
        output: kept,
        calls,
    } = consulted;
    let asked = score.is_some() || !calls.is_empty();
    let answer = kept.as_ref().and_then(|kept| kept.output.as_ref());
    // The stance outlives the answer (DB-005).
    let stance = score.as_ref().and_then(|score| score.stance);
    let confidence = score.as_ref().and_then(|score| score.confidence);
    let reasons = answer
        .and_then(|answer| answer.get(output::name::REASONS)?.as_array())
        .map(|reasons| {
            reasons
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
    let answered = calls
        .iter()
        .any(|call| call.call.outcome == ai_call::Outcome::Succeeded);
    let ended: Vec<&str> = calls
        .iter()
        .map(|call| outcome(call.call.outcome).1)
        .collect();
    RoleView {
        role: *role,
        asked,
        model: model
            .as_ref()
            .map(|model| (model.display_name.clone(), model.provider.into())),
        version: version.as_ref().map(|version| {
            let address = format!(
                "/prompts/{}/{}/{}?version={}",
                version.market_type.slug(),
                version.timeframe,
                version.role.slug(),
                version.version
            );
            (address, version.version)
        }),
        stance: stance.map(|stance| capitalized(&ActiveEnum::to_value(&stance))),
        confidence: confidence.map(written),
        scored: score.as_ref().and_then(|score| Scored::of(score, proposal)),
        rationale: answer.and_then(|answer| told(answer, output::name::RATIONALE)),
        said: answer
            .map(|answer| said(answer, assets))
            .unwrap_or_default(),
        reasons: reasons.unwrap_or_default(),
        failed: (asked && !answered && !ended.is_empty())
            .then(|| ended.join(", then ").to_lowercase()),
        prompt: kept.as_ref().map(|kept| kept.prompt.clone()),
        removed: asked && kept.is_none(),
    }
}

/// The plan of a final decision, as the system computed it.
fn plan(decided: &Value, assets: &Assets) -> Vec<(&'static str, String)> {
    let Some(plan) = decided.get("plan") else {
        return Vec::new();
    };
    let word = |name: &str| told(plan, name).map(|word| capitalized(&word));
    let price = |name: &str| told_as(plan, name, |price| assets.price(price));
    let mut rows = vec![
        ("Direction", word("direction")),
        ("Entry", word("entry_type")),
        ("Entry price", price("entry_price")),
        ("Stop-loss", price("stop_loss")),
        ("Take-profit", price("take_profit")),
    ];
    if let Some(size) = plan.get("size").filter(|size| !size.is_null()) {
        // What it comes to is told as finely as its value asks for.
        let value = told(size, "notional").and_then(|value| value.parse().ok());
        let value = value.unwrap_or_default();
        let paid = |name: &str| told_as(size, name, |amount| assets.part(amount, value));
        let quantity = told_as(size, "quantity", |quantity| assets.bought(quantity));
        let risk = told(size, "risk_per_trade_percent").map(|risk| format!("{risk}%"));
        let leverage = told(size, "leverage").map(|leverage| format!("{leverage}x"));
        // AGT-010: why the position loses less than the risk per trade.
        let capped = size.get("capped_by_capital").and_then(Value::as_bool) == Some(true);
        let held = "By the allocated capital, which carries less than the risk per trade";
        rows.extend([
            ("Quantity", quantity),
            ("Value at entry", paid("notional")),
            ("Margin", paid("margin")),
            ("Risk per trade", risk),
            ("Loss at the stop-loss", paid("risk_amount")),
            ("Reward to risk", told(size, "reward_to_risk")),
            ("Leverage", leverage),
            ("Sized", capped.then(|| held.to_owned())),
        ]);
    }
    rows.into_iter()
        .filter_map(|(label, told)| Some((label, told?)))
        .collect()
}

fn guard(result: &Value) -> Guard {
    let refusals = result.get("refusals").and_then(Value::as_array);
    Guard {
        passed: result
            .get("passed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        refusals: refusals
            .into_iter()
            .flatten()
            .filter_map(|refusal| told(refusal, "detail"))
            .collect(),
    }
}

fn call_row(role: Role, call: &Call, models: &[&provider_model::Model]) -> CallRow {
    let model = models
        .iter()
        .find(|model| Some(model.id) == call.call.provider_model_id)
        .map_or_else(
            || Service::from(call.call.provider).to_string(),
            |model| model.display_name.clone(),
        );
    let tokens: Vec<String> = call
        .tokens
        .iter()
        .map(|used| format!("{} {}", used.token_type.replace('_', " "), used.tokens))
        .collect();
    CallRow {
        role: role.to_string(),
        model,
        at: second(call.call.called_at),
        took: seconds(call.call.response_ms.into()),
        outcome: outcome(call.call.outcome),
        tokens: if tokens.is_empty() {
            "None reported".to_owned()
        } else {
            tokens.join(", ")
        },
        cost: dollars(call.call.cost),
    }
}

const INDICATORS: [(&str, &str); 9] = [
    ("EMA 20", "ema_20"),
    ("EMA 50", "ema_50"),
    ("RSI 14", "rsi_14"),
    ("ATR 14", "atr_14"),
    ("ATR 14, % of price", "atr_14_percent_of_price"),
    ("Highest high of 20", "highest_high_20"),
    ("Lowest low of 20", "lowest_low_20"),
    ("Volume against its average of 20", "volume_vs_average_20"),
    ("MACD 12/26/9 histogram", "macd_12_26_9"),
];

fn snapshot(content: &Value, assets: &Assets) -> Snapshot {
    let named = |name: &str| told(content, name);
    let within = |part: &str, name: &str| content.get(part).and_then(|part| told(part, name));
    let price = |price: Decimal| assets.price(price);
    let nothing = Value::Null;
    let capital = content.get("capital").unwrap_or(&nothing);
    let allocated = told(capital, "allocated").and_then(|allocated| allocated.parse().ok());
    let allocated: Decimal = allocated.unwrap_or_default();
    let paid = |amount: Decimal| assets.part(amount, allocated);
    let made = |amount: Decimal| assets.made(amount, allocated);
    let mut facts = vec![
        ("Taken", moment(named("taken_at"))),
        ("Price", or_dash(told_as(content, "price", price))),
    ];
    let position = content
        .get("position")
        .filter(|position| !position.is_null());
    facts.push((
        "Position",
        match position {
            None => "None".to_owned(),
            Some(position) => format!(
                "{} {} at {}, unrealized result {}",
                capitalized(&or_dash(told(position, "direction"))),
                or_dash(told_as(position, "quantity", |held| assets.bought(held))),
                or_dash(told_as(position, "entry_price", price)),
                or_dash(told_as(position, "unrealized_result", made)),
            ),
        },
    ));
    let orders = content.get("orders").and_then(Value::as_array);
    facts.push(("Resting orders", orders.map_or(0, Vec::len).to_string()));
    for (label, name) in [
        ("Allocated capital", "allocated"),
        ("Committed", "committed"),
        ("Available", "available"),
    ] {
        facts.push((label, or_dash(told_as(capital, name, paid))));
    }
    let so_far = told_as(capital, "realized_result", made);
    facts.push(("Result so far", or_dash(so_far)));
    let fee = |name: &str| or_dash(within("fees", name));
    facts.push((
        "Fees",
        format!(
            "{}% maker, {}% taker",
            fee("maker_percent"),
            fee("taker_percent")
        ),
    ));
    if let Some(of_futures) = content.get("futures") {
        let futures = |name: &str| or_dash(within("futures", name));
        let mark = told_as(of_futures, "mark_price", price);
        facts.push(("Mark price", or_dash(mark)));
        facts.push((
            "Funding rate",
            format!("{}%", futures("funding_rate_percent")),
        ));
        facts.push(("Next funding", moment(within("futures", "next_funding_at"))));
        facts.push(("Leverage", format!("{}x", futures("leverage"))));
        let liquidation = told_as(of_futures, "liquidation_price", price);
        facts.push((
            "Liquidation price",
            liquidation.map_or_else(
                || "None: no position".to_owned(),
                |price| format!("{price} (estimate)"),
            ),
        ));
    }

    let timeframes = (
        or_dash(named("timeframe")),
        or_dash(named("context_timeframe")),
    );
    let indicator = |timeframe: &str, name: &str| {
        let of = content.get("indicators")?.get(timeframe)?;
        match name {
            "macd_12_26_9" => told_as(of.get(name)?, "histogram", price),
            "ema_20" | "ema_50" | "atr_14" | "highest_high_20" | "lowest_low_20" => {
                told_as(of, name, price)
            }
            // A ratio, which is of no asset.
            name => told(of, name),
        }
    };
    let indicators = INDICATORS
        .into_iter()
        .map(|(label, name)| {
            (
                label,
                or_dash(indicator(&timeframes.0, name)),
                or_dash(indicator(&timeframes.1, name)),
            )
        })
        .collect();
    let candles = ["candles", "context_candles"]
        .into_iter()
        .filter_map(|part| {
            let part = content.get(part)?;
            let mut rows = candle_rows(part)?;
            // The newest first, as the rest of the page is.
            rows.reverse();
            Some(Candles {
                interval: or_dash(told(part, "interval")),
                rows,
            })
        })
        .collect();
    Snapshot {
        facts,
        timeframes,
        indicators,
        candles,
    }
}

/// What the address of the list asks for.
#[derive(Deserialize)]
struct Asked {
    /// The decision that the page starts before.
    before: Option<String>,
}

async fn decisions_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Query(asked): Query<Asked>,
) -> Response {
    let Some(id) = identifier(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let before = match asked.before.as_deref().map(identifier) {
        None => None,
        Some(Some(before)) => Some(before),
        Some(None) => return StatusCode::NOT_FOUND.into_response(),
    };
    let read = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(None);
        };
        // One more than a page holds tells whether another follows.
        let decided = decisions::timeline(&state.db, agent.id, before, PAGE + 1).await?;
        Ok::<_, DbErr>(Some((agent, decided)))
    };
    match read.await {
        Ok(Some((agent, mut decided))) => {
            let more = decided.len() as u64 > PAGE;
            decided.truncate(PAGE as usize);
            let view = DecisionsPage {
                account: Some(current.account()),
                agent_id: agent.id,
                agent_name: &agent.name,
                mode: agent.mode,
                older: decided.last().filter(|_| more).map(|last| last.id),
                lines: decided.iter().map(Line::of).collect(),
                latest: before.is_none(),
            };
            page(StatusCode::OK, &view)
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "reading the decisions of an agent");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn decision_page(
    State(state): State<AppState>,
    current: CurrentUser,
    addressed: Addressed,
) -> Response {
    let read = async {
        let Some(agent) = owned(&state, &current, addressed.agent).await? else {
            return Ok(None);
        };
        // Through the owner, and of this agent: no other record is found.
        let decided = current
            .find::<decision::Entity>()
            .filter(decision::Column::Id.eq(addressed.decision))
            .filter(decision::Column::AgentId.eq(agent.id))
            .one(&state.db)
            .await?;
        let Some(decided) = decided else {
            return Ok(None);
        };
        let record = decisions::record(&state.db, &decided).await?;
        let assets = Assets::read(&state, &agent).await;
        Ok::<_, DbErr>(Some((agent, decided, record, assets)))
    };
    match read.await {
        Ok(Some((agent, decided, record, assets))) => {
            let models: Vec<&provider_model::Model> = record
                .roles
                .iter()
                .filter_map(|role| role.model.as_ref())
                .collect();
            let calls = record.roles.iter().flat_map(|consulted| {
                let models = &models;
                consulted
                    .calls
                    .iter()
                    .map(move |call| call_row(consulted.role, call, models))
            });
            let took = decided
                .finished_at
                .map(|finished| seconds((finished - decided.started_at).num_milliseconds()));
            let retention = &state.settings.retention;
            let view = DecisionPage {
                account: Some(current.account()),
                agent_id: agent.id,
                agent_name: &agent.name,
                mode: decided.mode,
                line: Line::of(&decided),
                started: second(decided.started_at),
                took,
                roles: record
                    .roles
                    .iter()
                    .map(|consulted| role_view(consulted, record.proposal.as_ref(), &assets))
                    .collect(),
                plan: decided
                    .final_decision
                    .as_ref()
                    .map(|decided| plan(decided, &assets))
                    .unwrap_or_default(),
                guard: decided.risk_guard.as_ref().map(guard),
                orders: record
                    .orders
                    .iter()
                    .map(|order| OrderRow::of(order, &assets))
                    .collect(),
                calls: calls.collect(),
                snapshot: record
                    .snapshot
                    .as_ref()
                    .map(|kept| snapshot(&kept.content, &assets)),
                snapshot_days: retention.snapshots_days.get(),
                outputs_days: retention.provider_outputs_days.get(),
            };
            page(StatusCode::OK, &view)
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "reading a decision record");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use axum::http::{HeaderMap, header};
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, EntityTrait, Set};
    use serde_json::json;

    use super::*;
    use crate::{
        agents::{
            self, Submitted,
            tests::{form, now, service, set_state},
        },
        db::{
            entity::{agent, provider_output, snapshot as snapshot_row, user},
            testing,
        },
        decisions::tests::{Desk, close, desk_for, running},
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// The part of a page under the heading with `id`: a section, or the
    /// article of a role.
    fn section<'a>(page: &'a str, id: &str) -> &'a str {
        // A section that is kept current names that after its heading.
        let labelled = format!(r#" aria-labelledby="{id}""#);
        let at = page.find(&labelled).unwrap_or_else(|| panic!("{page}"));
        let from = page[..at].rfind('<').expect("the part opens");
        let tag = page[from + 1..at].split(' ').next().unwrap_or_default();
        let end = format!("</{tag}>");
        let length = page[from..].find(&end).expect("the part ends");
        &page[from..from + length]
    }

    /// The record of a cycle that ended in `status`, or is under way.
    pub fn decided(status: Status, action: Option<Action>, said: Option<Value>) -> decision::Model {
        decision::Model {
            id: 41,
            user_id: 7,
            agent_id: 12,
            mode: Mode::Paper,
            candle_close_at: close(),
            status,
            action,
            final_decision: said,
            computed: None,
            made: None,
            risk_guard: None,
            ai_cost: Some("0.0160000000".parse().unwrap()),
            started_at: close(),
            finished_at: Some(close() + TimeDelta::seconds(9)),
        }
    }

    /// DEC-014: a list tells what the agent did and why, in words.
    #[test]
    fn a_line_tells_what_the_agent_did_and_why() {
        let held = decided(
            Status::Completed,
            Some(Action::Hold),
            Some(json!({ "action": "hold", "reason": "rejected", "proposed": "open_short" })),
        );
        let line = Line::of(&held);
        assert_eq!((line.id, line.close.as_str()), (41, "2026-12-22 12:00 UTC"));
        assert_eq!(line.status, ("completed", "Decided"));
        assert_eq!(line.action, "Hold");
        assert_eq!(
            line.why,
            "The Strategist proposed to open a short position, and the Risk Reviewer rejected it."
        );
        assert_eq!(line.cost, "$0.0160");

        let skipped = decision::Model {
            ai_cost: Some(Decimal::ZERO),
            ..decided(
                Status::Skipped,
                None,
                Some(json!({ "reason": "previous_running" })),
            )
        };
        let line = Line::of(&skipped);
        assert_eq!(
            (line.status.1, line.action, line.cost.as_str()),
            ("Skipped", "No decision", "$0.00")
        );
        assert!(line.why.contains("was skipped"), "{}", line.why);

        // COST-003: a cost that is not known is never shown as nothing.
        let failed = decision::Model {
            ai_cost: None,
            ..decided(
                Status::Failed,
                Some(Action::Hold),
                Some(
                    json!({ "reason": "call_failed", "role": "strategist", "failure": "timed_out" }),
                ),
            )
        };
        let line = Line::of(&failed);
        assert_eq!((line.status, line.action), (("failed", "Failed"), "Hold"));
        assert_eq!(line.cost, "Unknown");
        assert_eq!(dollars(None), "Unknown");
        for (cost, told) in [
            ("0.055", "$0.0550"),
            ("12.3456789", "$12.3457"),
            ("0.000042", "$0.000042"),
            ("0.00000049", "$0.00"),
            ("0", "$0.00"),
        ] {
            assert_eq!(dollars(Some(cost.parse().unwrap())), told, "{cost}");
        }

        // A cycle that runs has decided nothing, and cost nothing yet.
        let running = decision::Model {
            ai_cost: None,
            finished_at: None,
            ..decided(Status::Running, None, None)
        };
        let line = Line::of(&running);
        assert_eq!((line.status.1, line.action), ("Running", "Deciding"));
        assert_eq!(
            (line.why.as_str(), line.cost.as_str()),
            ("The cycle is running.", "")
        );
        for (action, word) in [
            (Action::OpenLong, "Open long"),
            (Action::OpenShort, "Open short"),
            (Action::Close, "Close"),
            (Action::Adjust, "Adjust"),
        ] {
            let acted = decided(
                Status::Completed,
                Some(action),
                Some(json!({ "reason": "approved" })),
            );
            assert_eq!(Line::of(&acted).action, word);
        }

        assert_eq!(seconds(0), "0.0 s");
        assert_eq!(seconds(1_234), "1.2 s");
        assert_eq!(seconds(8_960), "9.0 s");
        // UI-003: with its day, so that it can be told in another zone.
        assert_eq!(second(close()), "2026-12-22 12:00:00 UTC");
        assert_eq!(
            moment(Some("2026-12-22T12:00:02Z".to_owned())),
            "2026-12-22 12:00:02 UTC"
        );
        assert_eq!(moment(Some("soon".to_owned())), "soon");
        assert_eq!(moment(None), "—");
    }

    /// An address names a decision by two numbers, and by nothing else.
    #[test]
    fn an_address_names_numbers_only() {
        assert_eq!(identifier("41"), Some(41));
        assert_eq!(identifier("0"), Some(0));
        for other in [
            "",
            "x",
            "-1",
            "+1",
            "4 1",
            "1e3",
            "4.0",
            "９",
            "9999999999999999999",
        ] {
            assert_eq!(identifier(other), None, "{other}");
        }
    }

    /// DEC-007, DEC-008: the proposal and the verdict are told in words. A
    /// word that this build does not know is not repeated.
    #[test]
    fn a_proposal_and_a_verdict_are_told_in_words() {
        let proposal = json!({
            "stance": "bearish", "confidence": 0.7, "rationale": "A lower high.",
            "action": "open_short", "entry_type": "limit", "entry_price": "50100",
            "stop_loss": "50600", "take_profit": "48900", "leverage": 3
        });
        // The prices are written as those of the pair are.
        let assets = Assets {
            base: "BTC".to_owned(),
            quote: "USDT".to_owned(),
            places: Some((2, 5)),
        };
        let said = |answer: &Value| said(answer, &assets);
        let plan = |decided: &Value| plan(decided, &assets);
        assert_eq!(
            said(&proposal),
            [
                ("Proposal", "Open a short position".to_owned()),
                ("Entry", "Limit at 50,100.00".to_owned()),
                ("Stop-loss", "50,600.00".to_owned()),
                ("Take-profit", "48,900.00".to_owned()),
                ("Leverage", "3x".to_owned()),
            ]
        );
        let market = json!({ "action": "open_long", "entry_type": "market", "stop_loss": "1" });
        assert_eq!(said(&market)[1], ("Entry", "Market".to_owned()));
        let verdict = json!({ "verdict": "approve_reduced", "risk_per_trade_percent": 0.5 });
        assert_eq!(
            said(&verdict),
            [
                ("Verdict", "Approve with reduced risk".to_owned()),
                ("Reduced risk per trade", "0.5%".to_owned()),
            ]
        );
        let unknown = json!({ "action": "<b>buy</b>", "verdict": "maybe" });
        let told: Vec<String> = said(&unknown).into_iter().map(|row| row.1).collect();
        assert_eq!(told, ["Something that this build does not know"; 2]);
        assert!(said(&json!({ "stance": "neutral" })).is_empty());

        // AGT-010: a position that the allocated capital held smaller is
        // told as one.
        let sized = |capped: bool| {
            let decided = json!({ "plan": { "size": {
                "quantity": "0.02", "leverage": 1, "capped_by_capital": capped
            } } });
            let rows = plan(&decided);
            rows.iter().any(|(label, _)| *label == "Sized")
        };
        assert!(sized(true));
        assert!(!sized(false));
        assert!(plan(&json!({ "plan": { "size": { "quantity": "0.02" } } })).len() == 1);
        let decided = json!({ "plan": {
            "direction": "long", "entry_type": "market", "entry_price": null,
            "stop_loss": "49145.0", "take_profit": "51035.2", "size": {
                "quantity": "0.08230", "notional": "4111.4856", "margin": "822.29712",
                "risk_per_trade_percent": "2", "risk_amount": "40.0189",
                "reward_to_risk": "2.1", "leverage": 5, "capped_by_capital": false
            }
        } });
        assert_eq!(
            plan(&decided),
            [
                ("Direction", "Long".to_owned()),
                ("Entry", "Market".to_owned()),
                ("Stop-loss", "49,145.00".to_owned()),
                ("Take-profit", "51,035.20".to_owned()),
                ("Quantity", "0.0823 BTC".to_owned()),
                ("Value at entry", "4,111.49 USDT".to_owned()),
                ("Margin", "822.30 USDT".to_owned()),
                ("Risk per trade", "2%".to_owned()),
                ("Loss at the stop-loss", "40.02 USDT".to_owned()),
                ("Reward to risk", "2.1".to_owned()),
                ("Leverage", "5x".to_owned()),
            ]
        );

        // RSK-002: the Risk Guard's result, as it was recorded.
        let result = json!({
            "passed": false,
            "refusals": [
                { "rule": "halted", "detail": "New positions are halted." },
                { "rule": "leverage", "detail": "A position on Spot has no leverage." },
            ]
        });
        let view = guard(&result);
        assert!(!view.passed);
        let details = [
            "New positions are halted.",
            "A position on Spot has no leverage.",
        ];
        assert_eq!(view.refusals, details);
        assert!(guard(&json!({ "passed": true, "refusals": [] })).passed);
        assert!(!guard(&json!({})).passed);
    }

    /// The proposal of the cycle 3 to open a long position, which opened
    /// none for `cause`, and what the price reached first afterwards.
    fn unopened(cause: Cause, reached: Option<Reached>) -> entry_proposal::Model {
        let decimal = |text: &str| text.parse::<Decimal>().unwrap();
        let at = chrono::DateTime::UNIX_EPOCH;
        entry_proposal::Model {
            id: 1,
            user_id: 7,
            agent_id: 12,
            decision_id: 3,
            mode: Mode::Paper,
            market_type: crate::exchange::MarketType::Spot,
            timeframe: crate::scheduler::Timeframe::H1,
            pair: "BTCUSDT".to_owned(),
            direction: crate::db::entity::trade::Direction::Long,
            entry_type: entry_proposal::EntryType::Market,
            strategist_model_id: 3,
            risk_reviewer_model_id: 4,
            decided_at: at,
            decision_price: decimal("50000"),
            volatility: None,
            proposed_entry: None,
            proposed_stop_loss: decimal("49000"),
            proposed_take_profit: decimal("52000"),
            placed_entry: None,
            placed_stop_loss: None,
            placed_take_profit: None,
            trade_id: None,
            fill_price: None,
            filled_at: None,
            cause: Some(cause),
            stop_loss_refused: None,
            settled_at: Some(at),
            first_reached: reached,
            ambiguous: reached.map(|_| false),
            moved_in_favor: reached.map(|_| decimal("120")),
            hypothetical_result: reached.map(|_| decimal("-80.5")),
            interval: reached.map(|_| "1m".to_owned()),
            rule_version: reached.map(|_| 1),
            measured_at: reached.map(|_| at),
            created_at: at,
        }
    }

    /// DXP-002: a score is told with what it was judged on. A stance that
    /// is not scored has none. DXP-004, ENX-004: what the proposal that the
    /// Risk Reviewer rejected would have reached is told with its score,
    /// and said to be hypothetical.
    #[test]
    fn a_score_is_told_with_the_prices_it_was_judged_on() {
        use sea_orm::IntoActiveModel;

        let decimal = |text: &str| text.parse::<Decimal>().ok();
        let recorded = experience_score::Model {
            id: 1,
            user_id: 7,
            agent_id: 12,
            decision_id: 3,
            role: Role::RiskReviewer,
            provider: crate::provider::ProviderId::Claude,
            provider_model_id: 4,
            prompt_version_id: 5,
            mode: Mode::Paper,
            market_type: crate::exchange::MarketType::Spot,
            timeframe: crate::scheduler::Timeframe::H1,
            pair: "BTCUSDT".to_owned(),
            stance: Some(experience_score::Stance::Neutral),
            confidence: decimal("0.5"),
            outcome: None,
            rule_version: None,
            scored_at: None,
            reference_price: None,
            horizon_price: None,
            min_move: None,
        };
        let rejected = |reached| unopened(Cause::Rejected, reached);
        assert!(Scored::of(&recorded, None).is_none());
        let neither = rejected(Some(Reached::Neither));
        assert!(Scored::of(&recorded, Some(&neither)).is_none());
        // The stored values carry the zeros of their column.
        let scored = experience_score::Model {
            outcome: Some(Outcome::Correct),
            rule_version: Some(1),
            reference_price: decimal("50000.00"),
            horizon_price: decimal("50049.50"),
            min_move: decimal("50.0"),
            ..recorded.clone()
        };
        let told = Scored::of(&scored, Some(&neither)).unwrap();
        assert_eq!(told.outcome, "Correct");
        assert_eq!(
            told.how,
            "The price went from 50000 to 50049.5 over the evaluation horizon, and a move \
             counted from 50. Rule version 1."
        );
        assert_eq!(
            told.rejected,
            Some(
                "Hypothetical: the proposal that it rejected would have reached neither its \
                 take-profit nor its stop-loss in the follow-up window."
            )
        );
        let said = |proposal: Option<&entry_proposal::Model>| {
            Scored::of(&scored, proposal).unwrap().rejected
        };
        assert_eq!(
            said(Some(&rejected(Some(Reached::TakeProfit)))),
            Some(
                "Hypothetical: the proposal that it rejected would have reached its \
                 take-profit before its stop-loss."
            )
        );
        assert_eq!(
            said(Some(&rejected(Some(Reached::StopLoss)))),
            Some(
                "Hypothetical: the proposal that it rejected would have reached its stop-loss \
                 before its take-profit."
            )
        );
        // Nothing is said until the proposal is measured, of a cycle that
        // proposed no entry, or of a proposal that the Risk Reviewer did
        // not reject.
        assert_eq!(said(Some(&rejected(None))), None);
        assert_eq!(said(None), None);
        let refused = unopened(Cause::RiskGuard, Some(Reached::TakeProfit));
        assert_eq!(said(Some(&refused)), None);
        // It is said of the Risk Reviewer, and of no other role.
        let strategist = experience_score::Model {
            role: Role::Strategist,
            ..scored.clone()
        };
        let told_of = Scored::of(&strategist, Some(&neither)).unwrap();
        assert_eq!(told_of.rejected, None);
        let outcomes = [
            (Outcome::Correct, "Correct"),
            (Outcome::Incorrect, "Incorrect"),
            (Outcome::Neutral, "Neither"),
        ];
        for (outcome, word) in outcomes {
            let scored = experience_score::Model {
                outcome: Some(outcome),
                ..scored.clone()
            };
            assert_eq!(Scored::of(&scored, None).unwrap().outcome, word);
        }
        // The entity is the row: nothing of it is left out here.
        let _ = recorded.into_active_model();
    }

    /// What `role` of the cycle 41 came to: the `stance` of the model 4,
    /// or no valid answer.
    pub fn score(role: Role, stance: Option<experience_score::Stance>) -> experience_score::Model {
        experience_score::Model {
            id: 1,
            user_id: 7,
            agent_id: 12,
            decision_id: 41,
            role,
            provider: crate::provider::ProviderId::Claude,
            provider_model_id: 4,
            prompt_version_id: 5,
            mode: Mode::Paper,
            market_type: crate::exchange::MarketType::Spot,
            timeframe: crate::scheduler::Timeframe::H1,
            pair: "BTCUSDT".to_owned(),
            stance,
            confidence: stance.map(|_| "0.70".parse().unwrap()),
            outcome: None,
            rule_version: None,
            scored_at: None,
            reference_price: None,
            horizon_price: None,
            min_move: None,
        }
    }

    /// UI-005: the team at work. Each role tells in a word how far it is,
    /// in the order that a cycle asks the roles in (DEC-006), and what it
    /// came to once it has finished.
    #[test]
    fn the_team_at_work_tells_how_far_each_role_is() {
        use experience_score::Stance::{Bearish, Bullish};

        let asked = provider_model::Model {
            id: 4,
            provider: crate::provider::ProviderId::Claude,
            model_id: "claude-asked".to_owned(),
            display_name: "Claude <Asked>".to_owned(),
            status: provider_model::Status::Active,
            structured_output: None,
            live_search: None,
            effort: None,
            context_tokens: None,
            first_seen_at: close(),
            last_seen_at: close(),
        };
        // The models that hold the roles now. The Risk Reviewer has none.
        let holders: HashMap<Role, (String, Service)> = [
            (Role::MarketAnalyst, ("Gemini Holder", Service::Gemini)),
            (Role::SentimentNewsAnalyst, ("Grok Holder", Service::Grok)),
            (Role::Strategist, ("GPT Holder", Service::Gpt)),
        ]
        .into_iter()
        .map(|(role, (name, service))| (role, (name.to_owned(), service)))
        .collect();
        // What a role came to, or nothing yet.
        let seat = |role: Role, came_to: Option<(Option<experience_score::Stance>, Value)>| {
            let (score, output) = match came_to {
                Some((stance, output)) => (Some(score(role, stance)), Some(output)),
                None => (None, None),
            };
            Seated {
                role,
                model: score.as_ref().map(|_| asked.clone()),
                score,
                // No valid answer keeps no answer.
                output: output.filter(|output| !output.is_null()),
            }
        };
        let states = |work: &AtWork| -> Vec<&'static str> {
            work.seats.iter().map(|seat| seat.state.1).collect()
        };
        let running = decision::Model {
            finished_at: None,
            ..decided(Status::Running, None, None)
        };
        let [market, news, strategist, reviewer] = Role::ALL;

        // The cycle has begun: the two analysts are asked together.
        let nothing: Vec<Seated> = Role::ALL.into_iter().map(|role| seat(role, None)).collect();
        let work = AtWork::of(&running, &nothing, &holders);
        assert_eq!(work.line.id, 41);
        assert_eq!(work.line.mode, Mode::Paper);
        assert_eq!(states(&work), ["Working", "Working", "Waiting", "Waiting"]);
        let classes: Vec<&str> = work.seats.iter().map(|seat| seat.state.0).collect();
        assert_eq!(classes, ["running", "running", "waiting", "waiting"]);
        // A role that is still to be asked is asked with the model that
        // holds it.
        let models: Vec<Option<&str>> = work
            .seats
            .iter()
            .map(|seat| seat.model.as_ref().map(|model| model.0.as_str()))
            .collect();
        assert_eq!(
            models,
            [
                Some("Gemini Holder"),
                Some("Grok Holder"),
                Some("GPT Holder"),
                None
            ]
        );

        // One analyst has answered: the Strategist waits for the other.
        let one = [
            seat(
                market,
                Some((Some(Bullish), json!({ "stance": "bullish" }))),
            ),
            seat(news, None),
            seat(strategist, None),
            seat(reviewer, None),
        ];
        let work = AtWork::of(&running, &one, &holders);
        assert_eq!(states(&work), ["Answered", "Working", "Waiting", "Waiting"]);
        assert_eq!(work.seats[0].state.0, "completed");
        // The model that was asked, whatever holds the role now.
        let by = work.seats[0].model.as_ref().unwrap();
        assert_eq!((by.0.as_str(), by.1), ("Claude <Asked>", Service::Claude));

        // Both have finished, one of them with no valid answer: the
        // Strategist is asked, and the Risk Reviewer waits for it.
        let both = [
            seat(
                market,
                Some((Some(Bullish), json!({ "stance": "bullish" }))),
            ),
            seat(news, Some((None, Value::Null))),
            seat(strategist, None),
            seat(reviewer, None),
        ];
        let work = AtWork::of(&running, &both, &holders);
        assert_eq!(
            states(&work),
            ["Answered", "No valid answer", "Working", "Waiting"]
        );
        assert_eq!(work.seats[1].state.0, "failed");

        // The Strategist has proposed: the Risk Reviewer is asked.
        let proposal = json!({
            "stance": "bullish", "action": "open_long", "entry_type": "market",
            "stop_loss": "49500", "take_profit": "51200",
        });
        let proposed = [
            seat(
                market,
                Some((Some(Bullish), json!({ "stance": "bullish" }))),
            ),
            seat(news, Some((Some(Bearish), json!({ "stance": "bearish" })))),
            seat(strategist, Some((Some(Bullish), proposal.clone()))),
            seat(reviewer, None),
        ];
        let work = AtWork::of(&running, &proposed, &holders);
        assert_eq!(
            states(&work),
            ["Answered", "Answered", "Answered", "Working"]
        );

        // The cycle has ended with every role.
        let verdict = json!({ "stance": "bullish", "verdict": "approve" });
        let whole = [
            seat(
                market,
                Some((Some(Bullish), json!({ "stance": "bullish" }))),
            ),
            seat(news, Some((Some(Bearish), json!({ "stance": "bearish" })))),
            seat(strategist, Some((Some(Bullish), proposal))),
            seat(reviewer, Some((Some(Bullish), verdict))),
        ];
        let ended = decided(
            Status::Completed,
            Some(Action::OpenLong),
            Some(json!({ "action": "open_long" })),
        );
        let work = AtWork::of(&ended, &whole, &holders);
        assert_eq!(work.line.status, ("completed", "Decided"));
        assert_eq!(states(&work), ["Answered"; 4]);

        // A cycle that broke off: who was not asked is told so, and is
        // not said to wait.
        let failed = decided(
            Status::Failed,
            Some(Action::Hold),
            Some(json!({ "reason": "call_failed", "role": "strategist", "failure": "timed_out" })),
        );
        let broke_off = [
            seat(
                market,
                Some((Some(Bullish), json!({ "stance": "bullish" }))),
            ),
            seat(news, Some((Some(Bearish), json!({ "stance": "bearish" })))),
            seat(strategist, Some((None, Value::Null))),
            seat(reviewer, None),
        ];
        let work = AtWork::of(&failed, &broke_off, &holders);
        assert_eq!(
            states(&work),
            ["Answered", "Answered", "No valid answer", "Not asked"]
        );
        assert_eq!(work.seats[3].state.0, "skipped");
    }

    /// A snapshot that holds `rows` as the candles of the agent's own
    /// timeframe: each when it opened, its open, high, low and close, and
    /// its volume.
    fn candles(rows: &[[&str; 6]]) -> Value {
        json!({
            "candles": {
                "interval": "1H",
                "columns": ["open_time", "open", "high", "low", "close", "volume"],
                "rows": rows,
            },
        })
    }

    /// ANI-001: the candles that a cycle decided on are drawn from its
    /// snapshot. The highest price is at the top line of the drawing and the
    /// lowest at the bottom one, and each candle is told from the others by
    /// when it opened. ANI-005: what a candle holds is said in words, and
    /// whether it rose is told apart from its color.
    #[test]
    fn the_candles_of_a_snapshot_are_drawn_to_scale() {
        let snapshot = candles(&[
            ["2026-12-22T09:00:00Z", "100", "110", "95", "105", "12"],
            ["2026-12-22T10:00:00Z", "105", "120", "100", "101", "9.5"],
            ["2026-12-22T11:00:00Z", "101", "101", "80", "80", "30"],
        ]);
        let chart = Chart::of(&snapshot).unwrap();
        assert_eq!(chart.interval, "1H");
        assert_eq!(
            (chart.last.as_str(), chart.high.as_str(), chart.low.as_str()),
            ("80", "120", "80")
        );

        // From 120 at the upper edge to 80 at the lower one: 2.3 for each
        // unit of the price.
        let (top, bottom) = (Chart::EDGE, Chart::HEIGHT - Chart::EDGE);
        assert_eq!((top, bottom), (4, 96));
        let [first, second, third] = &chart.sticks[..] else {
            panic!("three candles");
        };
        assert_eq!(
            first.told,
            "2026-12-22 09:00 UTC: open 100, high 110, low 95, close 105"
        );
        assert!(first.up);
        assert_eq!(first.wick, ("27".to_owned(), "61.5".to_owned()));
        // Its body: from its close of 105 down to its open of 100.
        assert_eq!(first.body, ("38.5".to_owned(), "11.5".to_owned()));
        assert!(!second.up);
        assert_eq!(second.wick, ("4".to_owned(), "50".to_owned()));
        // From its open of 105 down to its close of 101.
        assert_eq!(second.body, ("38.5".to_owned(), "9.2".to_owned()));
        assert!(!third.up);
        assert_eq!(third.wick, ("47.7".to_owned(), "96".to_owned()));
        assert_eq!(third.body, ("47.7".to_owned(), "48.3".to_owned()));
        // The newest candle is at the right of the drawing, whatever their
        // number, and each has the same room.
        let places: Vec<usize> = chart.sticks.iter().map(|stick| stick.x).collect();
        assert_eq!(places, [570, 580, 590]);
        assert_eq!(Chart::WIDTH, 600);
    }

    /// The drawing holds the newest candles, and leaves out a row that it
    /// cannot read. A snapshot without candles has no drawing.
    #[test]
    fn a_drawing_holds_the_newest_candles_that_can_be_read() {
        // More than are drawn: the oldest are left out.
        let opened = |nth: usize| format!("2026-12-{:02}T{:02}:00:00Z", 1 + nth / 24, nth % 24);
        let times: Vec<String> = (0..Chart::DRAWN + 5).map(opened).collect();
        let rows: Vec<[&str; 6]> = times
            .iter()
            .map(|opened| [opened.as_str(), "100", "101", "99", "100", "1"])
            .collect();
        let chart = Chart::of(&candles(&rows)).unwrap();
        assert_eq!(chart.sticks.len(), Chart::DRAWN);
        assert!(chart.sticks[0].told.starts_with("2026-12-01 05:00 UTC: "));
        assert_eq!(chart.sticks[0].x, 0);
        assert!(
            chart.sticks[Chart::DRAWN - 1]
                .told
                .starts_with("2026-12-03 16:00 UTC: ")
        );
        assert_eq!(chart.sticks[Chart::DRAWN - 1].x, Chart::WIDTH - Chart::SLOT);
        // A candle that closed where it opened rose no less, and is still
        // drawn.
        assert!(chart.sticks.iter().all(|stick| stick.up));
        assert!(chart.sticks.iter().all(|stick| stick.body.1 == "0.6"));

        // Every price is the same: the candles are in the middle.
        let flat = candles(&[["2026-12-22T09:00:00Z", "7", "7", "7", "7", "0"]]);
        let chart = Chart::of(&flat).unwrap();
        assert_eq!(chart.sticks[0].wick, ("50".to_owned(), "50".to_owned()));

        // A row that cannot be read is left out, and the others are drawn.
        let part = candles(&[
            ["2026-12-22T09:00:00Z", "100", "110", "95", "105", "12"],
            ["2026-12-22T10:00:00Z", "105", "high", "100", "101", "9.5"],
            ["2026-12-22T11:00:00Z", "", "", "", "", ""],
        ]);
        let chart = Chart::of(&part).unwrap();
        assert_eq!(chart.sticks.len(), 1);
        assert_eq!(chart.sticks[0].x, Chart::WIDTH - Chart::SLOT);
        // A time that is not one is told as it is written.
        let odd = candles(&[["then", "1", "2", "1", "2", "0"]]);
        let chart = Chart::of(&odd).unwrap();
        assert!(chart.sticks[0].told.starts_with("then: open 1, "));

        // Nothing to draw.
        for nothing in [
            json!({}),
            json!({ "candles": {} }),
            json!({ "candles": { "interval": "1H", "rows": [] } }),
            json!({ "candles": { "rows": [["2026-12-22T09:00:00Z", "100"]] } }),
            json!({ "candles": { "rows": "none" } }),
        ] {
            assert!(Chart::of(&nothing).is_none(), "{nothing}");
        }
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    async fn get(
        state: &AppState,
        path: &str,
        token: Option<&str>,
    ) -> (StatusCode, HeaderMap, String) {
        testutil::send(state.clone(), testutil::page(path, token)).await
    }

    /// Signs up at the page, with the sign-up code if `administrator`.
    /// Returns the session token and the account.
    async fn signed_up(
        state: &AppState,
        email: &str,
        administrator: bool,
    ) -> (String, user::Model) {
        let code = if administrator {
            testutil::SIGN_UP_CODE
        } else {
            ""
        };
        let fields = [
            ("email", email),
            ("password", PASSWORD),
            ("sign_up_code", code),
            testutil::ACCEPTED,
        ];
        let request = testutil::form("/sign-up", None, &fields);
        let (status, headers, body) = testutil::send(state.clone(), request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap()
            .expect("the account exists");
        (testutil::session_token(&headers).unwrap(), user)
    }

    /// A service where Ada has signed up and her one agent runs.
    async fn desk() -> (Desk, String) {
        let (state, fakes) = service().await;
        let (token, user) = signed_up(&state, "ada@example.com", false).await;
        (desk_for(state, fakes, user).await, token)
    }

    /// DXP-002, DXP-004: the record of a decision says how each stance was
    /// scored once the evaluation horizon has passed, with the prices that
    /// it was judged on, and what a rejected proposal would have come to.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_record_says_how_each_stance_was_scored() {
        use crate::{
            decisions::tests::{ANALYSIS, PROPOSAL, SENTIMENT},
            experience::{
                entries,
                tests::{REJECTION, due, hold_candles, swept},
            },
        };

        let _turn = testing::TURN.lock().await;
        let (desk, ada) = desk().await;
        let state = &desk.state;
        for (role, said) in Role::ALL
            .into_iter()
            .zip([ANALYSIS, SENTIMENT, PROPOSAL, REJECTION])
        {
            desk.role(role).always(said);
        }
        desk.run(close(), TimeDelta::seconds(2)).await;
        let decision = desk.decisions().await.remove(0);
        let address = format!("/agents/{}/decisions/{}", desk.ready.agent.id, decision.id);

        // Before the horizon has passed.
        let (status, _, page) = get(state, &address, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let waiting = "<div><dt>Scored</dt><dd>Not yet</dd></div>";
        assert_eq!(count(&page, waiting), 4, "{page}");
        let when = "A stance is scored against the price move that follows, once its evaluation \
                    horizon has passed.";
        assert_eq!(count(&page, when), 4, "{page}");

        // The price went down by 600: the Risk Reviewer was right to reject.
        hold_candles(&desk, close(), &["50010", "49990", "50020", "49400"]);
        swept(&desk, due(close())).await;
        let (_, _, page) = get(state, &address, Some(&ada)).await;
        assert!(!page.contains("Not yet"), "{page}");
        assert!(!page.contains(when), "{page}");
        let how = "The price went from 50000 to 49400 over the evaluation horizon, and a move \
                   counted from 50. Rule version 1.";
        for (role, outcome) in [
            (Role::MarketAnalyst, "Incorrect"),
            (Role::SentimentNewsAnalyst, "Incorrect"),
            (Role::Strategist, "Incorrect"),
            (Role::RiskReviewer, "Correct"),
        ] {
            let said = section(&page, role.slug());
            let scored = format!("<div><dt>Scored</dt><dd>{outcome}</dd></div>");
            assert_eq!(count(said, &scored), 1, "{role}: {said}");
            assert_eq!(count(said, how), 1, "{role}: {said}");
        }
        // DXP-004: what the rejected proposal would have reached is measured
        // of the entry, once its follow-up window has passed.
        assert!(!page.contains("Hypothetical"), "{page}");

        // In its second minute the price went through the stop-loss of
        // 49000, and never to the take-profit of 52000.
        entries::tests::hold(
            &desk,
            close(),
            vec![
                entries::tests::minute(0, ["50000", "50020", "49990", "50010"]),
                entries::tests::minute(1, ["50010", "50010", "48900", "49400"]),
            ],
        );
        let measured = entries::tests::swept(&desk, close() + TimeDelta::hours(13)).await;
        assert_eq!(measured.measured, 1);
        let (_, _, page) = get(state, &address, Some(&ada)).await;
        let rejected = "Hypothetical: the proposal that it rejected would have reached its \
                        stop-loss before its take-profit.";
        for role in Role::ALL {
            let said = section(&page, role.slug());
            let judged = usize::from(role == Role::RiskReviewer);
            assert_eq!(count(said, rejected), judged, "{role}: {said}");
        }
    }

    /// DEC-013, DEC-014: the record of a decision shows what each role
    /// said, what the system computed and why the agent acted or held. The
    /// page of the agent and the list lead to it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_record_shows_what_each_role_said_and_why() {
        let _turn = testing::TURN.lock().await;
        let (desk, ada) = desk().await;
        let (state, db) = (&desk.state, &desk.state.db);
        let agent = &desk.ready.agent;
        desk.agree();
        // What a provider writes is shown as text, whatever it is.
        desk.role(Role::MarketAnalyst).always(
            r#"{"stance": "bullish", "confidence": 0.7, "rationale": "Higher <b>lows</b> & <script>alert(1)</script>."}"#,
        );
        for role in Role::ALL {
            desk.priced(role, "2", "10", close() - TimeDelta::hours(1))
                .await;
        }
        desk.run(close(), TimeDelta::seconds(2)).await;
        let decision = desk.decisions().await.remove(0);
        let address = format!("/agents/{}/decisions/{}", agent.id, decision.id);

        let (status, headers, page) = get(state, &address, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains("<h1>Decision of <time>2026-12-22 12:00 UTC</time></h1>"),
            "{page}"
        );
        let back = format!(
            r#"<a href="/agents/{}/decisions">Decisions of Scalper</a>"#,
            agent.id
        );
        assert!(page.contains(&back), "{page}");
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<span class="state completed">Decided</span>"#),
            "{page}"
        );
        // What the agent did and why, in a sentence.
        let why = "<strong>Open long.</strong> The Strategist proposed to open a long position, \
                   the Risk Reviewer approved it and the Risk Guard passed it.";
        assert_eq!(count(&page, why), 2, "{page}");
        assert!(
            page.contains("<dt>Started</dt><dd>2026-12-22 12:00:02 UTC</dd>"),
            "{page}"
        );
        assert!(
            page.contains("<dt>AI cost, estimated</dt><dd>$0.0160</dd>"),
            "{page}"
        );

        // Each role: its model, its prompt version, and what it said.
        assert_eq!(count(&page, r#"<article class="role""#), 4, "{page}");
        let analyst = section(&page, "market_analyst");
        assert!(
            analyst.contains("<h3 id=\"market_analyst\">Market Analyst</h3>"),
            "{analyst}"
        );
        assert!(
            analyst.contains("gemini-test-1 (test) <small>Gemini</small>"),
            "{analyst}"
        );
        assert!(
            analyst.contains(
                r#"<a href="/prompts/spot/1H/market_analyst?version=1">Prompt version 1</a>"#
            ),
            "{analyst}"
        );
        assert!(
            analyst.contains("<dt>Stance</dt><dd>Bullish</dd>"),
            "{analyst}"
        );
        assert!(
            analyst.contains("<dt>Confidence, from 0 to 1</dt><dd>0.7</dd>"),
            "{analyst}"
        );
        assert!(
            analyst.contains(
                r#"<p class="said">Higher &#60;b&#62;lows&#60;/b&#62; &#38; &#60;script&#62;alert(1)&#60;/script&#62;.</p>"#
            ),
            "{analyst}"
        );
        assert!(!page.contains("<script>alert"), "{page}");
        assert!(
            analyst.contains("<summary>The prompt as it was sent</summary>"),
            "{analyst}"
        );
        assert!(
            analyst.contains("<pre class=\"prompt\"># Market Analyst, Spot 1H\n"),
            "{analyst}"
        );
        let sentiment = section(&page, "sentiment_news_analyst");
        assert!(
            sentiment.contains(">Sentiment &#38; News Analyst</h3>"),
            "{sentiment}"
        );
        assert!(sentiment.contains("<dd>Neutral</dd>"), "{sentiment}");
        assert!(
            sentiment.contains(r#"<p class="said">Nothing new is reported.</p>"#),
            "{sentiment}"
        );
        let strategist = section(&page, "strategist");
        assert!(
            strategist.contains("gpt-test-1 (test) <small>GPT</small>"),
            "{strategist}"
        );
        for told in [
            "<dt>Proposal</dt><dd>Open a long position</dd>",
            "<dt>Entry</dt><dd>Market</dd>",
            "<dt>Stop-loss</dt><dd>49,000.0</dd>",
            "<dt>Take-profit</dt><dd>52,000.0</dd>",
            r#"<p class="said">A pullback to support.</p>"#,
        ] {
            assert!(strategist.contains(told), "{told}: {strategist}");
        }
        let reviewer = section(&page, "risk_reviewer");
        assert!(
            reviewer.contains("<dt>Verdict</dt><dd>Approve</dd>"),
            "{reviewer}"
        );
        assert!(
            reviewer.contains("<li>The stop-loss is where the idea fails.</li>"),
            "{reviewer}"
        );
        assert!(!page.contains("No valid answer"), "{page}");
        assert!(!page.contains("Not asked: the cycle ended"), "{page}");

        // DEC-003: what the system computed, and the Risk Guard's result.
        let page = testutil::unlabelled(&page);
        let decided = section(&page, "final");
        for told in [
            "<dt>Direction</dt><dd>Long</dd>",
            "<dt>Entry price</dt><dd>50,001.5</dd>",
            // EXC-003: in whole steps of the quantity that Binance trades.
            "<dt>Quantity</dt><dd>0.019 BTC</dd>",
            "<dt>Risk per trade</dt><dd>2%</dd>",
            "<dt>Loss at the stop-loss</dt><dd>19.03 USDT</dd>",
            "<dt>Leverage</dt><dd>1x</dd>",
            r#"<span class="state valid">Passed</span>"#,
            // The orders that came of it: the entry, filled on paper, and
            // the two that protect the position (RSK-004).
            "<td>Market</td>\n                <td>Buy</td>",
            "<td>0.019 at 50,026.5</td>\n                <td>Filled</td>",
            "<td>Stop-loss</td>\n                <td>Sell</td>",
            "<td>Triggers at 49,000.0</td>\n                <td>Nothing</td>\n                \
             <td>Resting</td>",
            "<td>Take-profit</td>\n                <td>Sell</td>",
            "<td>Triggers at 52,000.0</td>",
            "In Paper mode an order is simulated, and none reaches the exchange.",
        ] {
            assert!(decided.contains(told), "{told}: {decided}");
        }
        assert_eq!(count(decided, "<li>"), 0, "{decided}");
        assert_eq!(count(decided, "<tr>"), 4, "{decided}");
        assert!(
            !decided.contains("No order came of this decision."),
            "{decided}"
        );

        // COST-001: every call, with its tokens and its cost.
        let calls = section(&page, "calls");
        assert_eq!(count(calls, "<tr>"), 5, "{calls}");
        assert_eq!(
            count(calls, r#"<span class="state valid">Answered</span>"#),
            4,
            "{calls}"
        );
        assert_eq!(
            count(calls, "<td>input 1000, output 200</td>"),
            4,
            "{calls}"
        );
        assert_eq!(
            count(calls, r#"<td class="number">$0.0040</td>"#),
            4,
            "{calls}"
        );
        assert!(calls.contains("<td>claude-test-1 (test)</td>"), "{calls}");
        assert!(
            calls.contains("Unknown means that a price was missing"),
            "{calls}"
        );

        // DEC-002: the snapshot that it was all decided on.
        let snapshot = section(&page, "snapshot");
        for told in [
            "<dt>Taken</dt>\n          <dd>2026-12-22 12:00:02 UTC</dd>",
            "<dt>Price</dt>\n          <dd>50,001.5</dd>",
            "<dt>Position</dt>\n          <dd>None</dd>",
            "<dt>Available</dt>\n          <dd>1,000.00 USDT</dd>",
            "<dt>Fees</dt>\n          <dd>0.1% maker, 0.1% taker</dd>",
            r#"<th scope="col" class="number">1H</th>"#,
            r#"<th scope="col" class="number">4H</th>"#,
            "<summary>120 candles of 1H</summary>",
            "<summary>60 candles of 4H</summary>",
        ] {
            assert!(snapshot.contains(told), "{told}");
        }
        assert!(!snapshot.contains("Mark price"));
        let ema =
            "<th scope=\"row\">EMA 20</th>\n                <td class=\"number\">49,990.5</td>";
        assert!(snapshot.contains(ema));

        // The page of the agent tells the decision, and leads to it. The
        // order that came of it stands beside the team.
        let page_of = format!("/agents/{}", agent.id);
        let tab = async |tab: &str| {
            let (status, _, page) = get(state, &format!("{page_of}?tab={tab}"), Some(&ada)).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            testutil::unlabelled(testutil::records(&page))
        };
        let listed = tab("decisions").await;
        let link = format!(r#"<a href="{address}" data-dialog>Open long</a>"#);
        assert_eq!(count(&listed, &link), 1, "{listed}");
        assert!(
            listed.contains("<time>2026-12-22 12:00 UTC</time>"),
            "{listed}"
        );
        assert!(
            listed.contains("and the Risk Guard passed it.</span>"),
            "{listed}"
        );
        assert!(
            listed.contains(r#"<span class="end">$0.0160</span>"#),
            "{listed}"
        );
        // And the position that came of it, with its levels and the orders
        // that rest for them (RSK-004, EXC-010).
        let held = tab("positions").await;
        for told in [
            r#"<span class="way long"></span><span translate="no">BTCUSDT</span> <span class="sub">Spot</span></th>"#,
            r#"<td><span class="rise">Buy</span></td>"#,
            r#"<td class="number">0.019 BTC</td>"#,
            r#"<td class="number">50,026.5</td>"#,
            r#"<td class="number">52,000.0 / 49,000.0</td>"#,
            "gpt-test-1 (test)</span>",
            "claude-test-1 (test)</span>",
            "Risk at entry 19.50 USDT. Fees so far 0.95. Opened ",
            r#"<button type="submit" class="quiet small">Close at market</button>"#,
            "Closing at market sells or buys it back at once. The agent stays in the state it is in.",
        ] {
            assert!(held.contains(told), "{told}: {held}");
        }
        // Spot has no funding, and Paper has no margin at the exchange.
        for untold in ["Funding", "Liq. price", "liquidat", "Margin", "real funds"] {
            assert!(!held.contains(untold), "{untold}: {held}");
        }
        // A line for each of the two orders, told from the other by its key
        // (ANI-001).
        let resting = tab("orders").await;
        for told in [
            "<td>Triggers at 49,000.0</td>",
            "<td>Triggers at 52,000.0</td>",
            r#"<td><span class="fall">Sell</span></td>"#,
        ] {
            assert!(resting.contains(told), "{told}: {resting}");
        }
        assert_eq!(count(&resting, r#"<tr data-key=""#), 2, "{resting}");
        let all = format!(
            r#"<a href="/agents/{}/decisions">All decisions</a>"#,
            agent.id
        );
        assert!(listed.contains(&all), "{listed}");
        // So does the list.
        let (status, headers, list) = get(
            state,
            &format!("/agents/{}/decisions", agent.id),
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(list.contains("<h1>Decisions of Scalper</h1>"), "{list}");
        let list = testutil::unlabelled(&list);
        let link =
            format!(r#"<a href="{address}" data-dialog><time>2026-12-22 12:00 UTC</time></a>"#);
        assert_eq!(count(&list, &link), 1, "{list}");
        assert!(list.contains("<td>Open long</td>"), "{list}");
        assert!(
            list.contains(r#"<td class="number">$0.0160</td>"#),
            "{list}"
        );
        assert!(!list.contains(r#"<p class="pages">"#), "{list}");

        // DB-005: a record outlives its snapshot and its answers. The page
        // says what is gone, and keeps what stays: the stances.
        provider_output::Entity::delete_many()
            .exec(db)
            .await
            .unwrap();
        snapshot_row::Entity::delete_many().exec(db).await.unwrap();
        let (status, _, page) = get(state, &address, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        let gone = "is no longer kept: a record keeps them for 90 days.";
        assert_eq!(count(&page, gone), 4, "{page}");
        assert!(!page.contains("The prompt as it was sent"), "{page}");
        assert!(
            section(&page, "strategist").contains("<dd>Bullish</dd>"),
            "{page}"
        );
        assert!(!page.contains("A pullback to support."), "{page}");
        let none = "This record holds no snapshot. The cycle ended before it made one, or the \
                    snapshot was removed: a record keeps it for 30 days.";
        assert!(section(&page, "snapshot").contains(none), "{page}");
    }

    /// DEC-011, DEC-012, COST-003: a record says how a cycle failed, which
    /// roles were not asked, and that a cost is not known.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_record_of_a_failed_cycle_says_what_failed() {
        let _turn = testing::TURN.lock().await;
        let (desk, ada) = desk().await;
        let state = &desk.state;
        let agent = &desk.ready.agent;
        desk.agree();
        let sentiment = desk.role(Role::SentimentNewsAnalyst);
        sentiment.say("I cannot answer that.");
        sentiment.say(r#"{"stance": "sideways", "confidence": 0.4, "rationale": "Quiet."}"#);
        desk.run(close(), TimeDelta::seconds(1)).await;
        // The next close finds a cycle in its way.
        let blocking = running(&desk, close() + TimeDelta::minutes(59)).await;
        desk.candle(close() + TimeDelta::hours(1));
        desk.run(close() + TimeDelta::hours(1), TimeDelta::seconds(1))
            .await;
        let decided = desk.decisions().await;
        assert_eq!(decided.len(), 3);
        let address =
            |decision: &decision::Model| format!("/agents/{}/decisions/{}", agent.id, decision.id);

        let (status, _, page) = get(state, &address(&decided[0]), Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains(r#"<span class="state failed">Failed</span>"#),
            "{page}"
        );
        let why = "<strong>Hold.</strong> The Sentiment &#38; News Analyst gave no answer to \
                   decide with: its answer was not in the format that its prompt demands. Nothing was \
                   opened.";
        assert_eq!(count(&page, why), 2, "{page}");
        let failed = section(&page, "sentiment_news_analyst");
        let ended = "No valid answer. Its calls ended: invalid answer, then invalid answer.";
        assert!(failed.contains(ended), "{failed}");
        assert!(!failed.contains("<dt>Stance</dt>"), "{failed}");
        // What it was asked is kept, with what it was told the second time.
        assert!(
            failed.contains("Your last answer was not used: the answer is not one JSON object."),
            "{failed}"
        );
        assert!(!failed.contains("sideways"), "{failed}");
        assert!(
            section(&page, "market_analyst").contains("<dd>Bullish</dd>"),
            "{page}"
        );
        for unasked in ["strategist", "risk_reviewer"] {
            let part = section(&page, unasked);
            assert!(
                part.contains("Not asked: the cycle ended before its turn."),
                "{part}"
            );
            assert!(!part.contains("Prompt version"), "{part}");
        }
        let decided_part = section(&page, "final");
        assert!(
            decided_part.contains("<p>Not asked: no plan reached it.</p>"),
            "{decided_part}"
        );
        assert!(
            !decided_part.contains("What the system computed"),
            "{decided_part}"
        );
        let page = testutil::unlabelled(&page);
        let calls = section(&page, "calls");
        assert_eq!(
            count(
                calls,
                r#"<span class="state invalid">Invalid answer</span>"#
            ),
            2,
            "{calls}"
        );
        assert_eq!(
            count(calls, r#"<span class="state valid">Answered</span>"#),
            1,
            "{calls}"
        );
        // No model of the test catalog has a price.
        assert_eq!(
            count(calls, r#"<td class="number">Unknown</td>"#),
            3,
            "{calls}"
        );
        assert!(
            page.contains("<dt>AI cost, estimated</dt><dd>Unknown</dd>"),
            "{page}"
        );
        assert!(section(&page, "snapshot").contains("<summary>120 candles of 1H</summary>"));

        // A cycle that runs.
        let (status, _, page) = get(state, &address(&blocking), Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains(r#"<span class="state running">Running</span>"#),
            "{page}"
        );
        assert!(
            page.contains("<strong>Deciding.</strong> The cycle is running."),
            "{page}"
        );
        assert!(
            page.contains("<dt>Took</dt><dd>Still running</dd>"),
            "{page}"
        );
        assert!(
            page.contains("<dt>AI cost, estimated</dt><dd>Not known yet</dd>"),
            "{page}"
        );

        // A cycle that was skipped.
        let (status, _, page) = get(state, &address(&decided[2]), Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains(r#"<span class="state skipped">Skipped</span>"#),
            "{page}"
        );
        let why = "<strong>No decision.</strong> The cycle before this one was still running, so \
                   this one was skipped.";
        assert_eq!(count(&page, why), 2, "{page}");
        assert_eq!(
            count(&page, "Not asked: the cycle ended before its turn."),
            4,
            "{page}"
        );
        assert!(
            section(&page, "calls").contains("<p>No provider was called.</p>"),
            "{page}"
        );
        assert!(
            section(&page, "snapshot").contains("This record holds no snapshot."),
            "{page}"
        );
        assert!(page.contains("<dd>$0.00</dd>"), "{page}");

        // The list tells all three, the newest first.
        let (_, _, list) = get(
            state,
            &format!("/agents/{}/decisions", agent.id),
            Some(&ada),
        )
        .await;
        let at = |decision: &decision::Model| {
            let link = format!(r#"<a href="{}" data-dialog>"#, address(decision));
            list.find(&link).unwrap_or_else(|| panic!("{list}"))
        };
        assert!(at(&decided[2]) < at(&decided[1]) && at(&decided[1]) < at(&decided[0]));
        for status in ["failed\">Failed", "running\">Running", "skipped\">Skipped"] {
            assert_eq!(count(&list, status), 1, "{status}: {list}");
        }
    }

    /// ACC-004, ADM-002: a decision is its owner's. For anyone else it does
    /// not exist, and nothing tells that it does.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_decision_of_another_user_does_not_exist() {
        let _turn = testing::TURN.lock().await;
        let (desk, ada) = desk().await;
        let state = &desk.state;
        let agent = &desk.ready.agent;
        desk.agree();
        desk.run(close(), TimeDelta::seconds(1)).await;
        let decision = desk.decisions().await.remove(0);
        let (grace, grace_account) = signed_up(state, "grace@example.com", false).await;
        let (admin, _) = signed_up(state, "admin@example.com", true).await;
        // Another agent of Ada, and an agent of Grace.
        let second = Submitted {
            name: "Swing".to_owned(),
            ..form(state, &desk.ready.team)
        };
        let other = agents::create(state, &desk.ready.user, &second, now())
            .await
            .unwrap();
        agents::tests::keys(state, &grace_account, &agents::tests::PROVIDERS).await;
        let of_grace = agents::create(state, &grace_account, &second, now())
            .await
            .unwrap();

        let record = format!("/agents/{}/decisions/{}", agent.id, decision.id);
        let list = format!("/agents/{}/decisions", agent.id);
        for page in [&record, &list] {
            let (status, ..) = get(state, page, Some(&ada)).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            for other in [&grace, &admin] {
                let (status, _, body) = get(state, page, Some(other)).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{page}");
                assert!(!body.contains("Scalper"), "{body}");
            }
            // Without a session a page leads to the sign-in page.
            let (status, headers, _) = get(state, page, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }
        // A decision is found under its own agent only.
        for elsewhere in [other.id, of_grace.id] {
            let page = format!("/agents/{elsewhere}/decisions/{}", decision.id);
            for anyone in [&ada, &grace] {
                let (status, ..) = get(state, &page, Some(anyone)).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{page}");
            }
        }
        // The list of an agent that has decided nothing.
        let (status, _, empty) = get(
            state,
            &format!("/agents/{}/decisions", other.id),
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            empty.contains("<p>The agent has decided nothing yet.</p>"),
            "{empty}"
        );
        let of_other = format!("/agents/{}?tab=decisions", other.id);
        let (_, _, of_other) = get(state, &of_other, Some(&ada)).await;
        assert!(testutil::records(&of_other).contains("<b>No decisions yet</b>"));

        for missing in [
            format!("/agents/{}/decisions/999999", agent.id),
            format!("/agents/{}/decisions/x", agent.id),
            format!("/agents/{}/decisions/-1", agent.id),
            format!("/agents/x/decisions/{}", decision.id),
            "/agents/999999/decisions".to_owned(),
            "/agents/x/decisions".to_owned(),
            format!("/agents/{}/decisions?before=x", agent.id),
            format!("/agents/{}/decisions?before=-3", agent.id),
        ] {
            let (status, ..) = get(state, &missing, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
        }
        // The pages are read, never sent to.
        for page in [&record, &list] {
            let request = testutil::form(page, Some(&ada), &[]);
            let (status, ..) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{page}");
        }
    }

    /// DEC-014: the list holds every decision, a page at a time, and the
    /// page of the agent the latest twelve.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_list_holds_every_decision_a_page_at_a_time() {
        let _turn = testing::TURN.lock().await;
        let (desk, ada) = desk().await;
        let (state, db) = (&desk.state, &desk.state.db);
        let agent = &desk.ready.agent;
        set_state(db, agent, agent::State::Paused).await;
        // One more decision than a page holds, an hour apart.
        let mut stored = Vec::new();
        for hour in 0..=PAGE as i64 {
            let at = close() + TimeDelta::hours(hour);
            let mut ended: decision::ActiveModel = running(&desk, at).await.into();
            ended.status = Set(Status::Completed);
            ended.action = Set(Some(Action::Hold));
            ended.final_decision =
                Set(Some(json!({ "action": "hold", "reason": "proposed_hold" })));
            ended.ai_cost = Set(Some(Decimal::ZERO));
            ended.finished_at = Set(Some(at));
            stored.push(ended.update(db).await.unwrap());
        }
        let list = format!("/agents/{}/decisions", agent.id);
        let row = r#"<th scope="row"><a href="/agents/"#;
        let link = |decision: &decision::Model| {
            format!(r#"<a href="{list}/{}" data-dialog>"#, decision.id)
        };

        let (status, _, first) = get(state, &list, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&first, row), PAGE as usize, "{first}");
        assert_eq!(
            count(&first, "The Strategist proposed to hold."),
            PAGE as usize
        );
        // The newest first. The oldest is on the next page.
        assert!(first.find(&link(&stored[50])).unwrap() < first.find(&link(&stored[49])).unwrap());
        assert!(!first.contains(&link(&stored[0])), "{first}");
        let older = format!(r#"<a href="{list}?before={}">Older</a>"#, stored[1].id);
        assert_eq!(count(&first, &older), 1, "{first}");
        assert!(!first.contains(">Latest</a>"), "{first}");

        let (status, _, second) = get(
            state,
            &format!("{list}?before={}", stored[1].id),
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&second, row), 1, "{second}");
        assert!(second.contains(&link(&stored[0])), "{second}");
        assert!(
            second.contains(&format!(r#"<a href="{list}">Latest</a>"#)),
            "{second}"
        );
        assert!(!second.contains(">Older</a>"), "{second}");

        // Before the first there is none.
        let (status, _, none) = get(
            state,
            &format!("{list}?before={}", stored[0].id),
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            none.contains("<p>There is no earlier decision.</p>"),
            "{none}"
        );
        assert!(none.contains(">Latest</a>"), "{none}");

        // The page of the agent holds the latest twelve.
        let of_agent = format!("/agents/{}?tab=decisions", agent.id);
        let (_, _, of_agent) = get(state, &of_agent, Some(&ada)).await;
        let latest = testutil::records(&of_agent);
        assert_eq!(count(latest, "<li data-key="), 12, "{latest}");
        assert!(latest.contains(&link(&stored[50])), "{latest}");
        assert!(latest.contains(&link(&stored[39])), "{latest}");
        assert!(!latest.contains(&link(&stored[38])), "{latest}");
    }
}
