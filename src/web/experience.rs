//! The provider experience pages (DXP-003 to DXP-006, DXP-008, TXP-002,
//! TXP-003, TXP-006, ENX-007 to ENX-010, ENX-012, SLX-003 to SLX-010,
//! TPX-003 to TPX-010, ACX-006 to ACX-014): how the models that decide for a
//! user's agents have done in their roles.
//!
//! Seven reports, each on a page of its own:
//!
//! - **Decisions**: how the stances of each model were scored, whether or
//!   not a trade followed (DXP-003, DXP-004).
//! - **Actions**: what each model proposed to do, reviewed or gave its
//!   stance on, whether that was carried out, and which way the price went
//!   first afterwards (ACX-006 to ACX-013).
//! - **Trading**: what the trades came to that each model held a role for
//!   when they were opened (TXP-002).
//! - **Entries**: what became of the entries that each model proposed,
//!   reviewed or gave its stance on, and how the price moved after them
//!   (ENX-007 to ENX-009).
//! - **Stop-losses**: how far from the entry the stop-losses stood that
//!   each model set or approved, whether they closed their positions, and
//!   what the price did afterwards (SLX-003 to SLX-009).
//! - **Take-profits**: how far from the entry the take-profits stood that
//!   each model set or approved, whether they were reached, and how much of
//!   the move their positions kept (TPX-003 to TPX-009).
//! - **Comparison**: the four providers side by side in each role, on all
//!   six (TXP-006, ENX-012, SLX-010, TPX-010, ACX-014).
//!
//! Each is there for every signed-in user, across all of their agents, and
//! for the owner of an agent, of that agent alone. Another user's agent
//! does not exist here (ACC-004), for an Administrator either (ADM-002).
//!
//! A report is of Paper or of Live, and never of both (DXP-008, TXP-003):
//! the two are tabs, told apart by word and color (UI-004). The
//! address narrows it by role, market type, timeframe, pair and period
//! (DXP-005, TXP-003), and the seven reports of one choice lead to each
//! other. The report of the entries is narrowed by direction and entry type
//! too (ENX-010), those of the stop-losses and of the take-profits by
//! direction (SLX-010, TPX-010), and that of the actions by action and by
//! situation (ACX-014). A stop-loss and a take-profit count for the
//! Strategist and for the Risk Reviewer, so their reports are of those two
//! roles. An address that names a report, a mode, a
//! role, a market type, a timeframe, a pair, a period, a direction, an
//! entry type, an action or a situation that there is none of does not
//! exist.
//!
//! What a proposal that opened no position would have come to did not
//! occur, and neither did what the first levels of a position would have
//! come to: wherever either is shown, it is labeled hypothetical (ENX-004).
//! So is what the part of a position that a Risk Reviewer took off would
//! have come to (ACX-010). What a fixed behavior would have been scored as
//! is labeled a reference (ACX-012).
//!
//! Every rate is shown with the sample that it is taken from, and marked as
//! not yet reliable below `experience.min_sample` (DXP-006). An average is
//! too.
//!
//! The rules are in [`experience`].

use std::{collections::HashMap, fmt::Write as _, num::NonZeroU32};

use askama::Template;
use axum::{
    Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{DbErr, prelude::Decimal, sea_query::prelude::rust_decimal::RoundingStrategy};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    agents::owned,
    decisions::{identifier, seconds},
    page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    agents::team,
    amounts::{Shown, in_risk_units, places_of, signed_to, to_places, tone, usd},
    config::Settings,
    db::entity::{
        action_record::{Situation, Verdict},
        agent::{self, Mode},
        credential::Service,
        decision::Action,
        entry_proposal::{Cause, EntryType},
        trade::Direction,
    },
    exchange::MarketType,
    experience::{
        self,
        actions::{
            self,
            report::{Kind, ReviewLine, Scores},
        },
        entries::{
            self,
            report::{AnalystLine, Entered, Unopened},
        },
        lessons::held_for,
        report::{self, By, Calibration, Cost, Filter, Line, Rate},
        stop_losses, take_profits,
        trading::{self, Money, Unit},
    },
    provider::{ProviderId, Role},
    scheduler::Timeframe,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/experience", get(experience_page))
        .route("/experience/{report}", get(experience_report_page))
        .route("/agents/{id}/experience", get(agent_experience_page))
        .route(
            "/agents/{id}/experience/{report}",
            get(agent_experience_report_page),
        )
}

/// The periods that a report can be narrowed to, in days.
const PERIODS: [u32; 3] = [7, 30, 90];

/// The seven reports of provider experience.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Decisions,
    Actions,
    Trading,
    Entries,
    StopLosses,
    TakeProfits,
    Comparison,
}

impl View {
    const ALL: [Self; 7] = [
        Self::Decisions,
        Self::Actions,
        Self::Trading,
        Self::Entries,
        Self::StopLosses,
        Self::TakeProfits,
        Self::Comparison,
    ];

    /// What the address of the report ends in. That of the decisions is the
    /// address of provider experience itself.
    fn path(self) -> &'static str {
        match self {
            Self::Decisions => "",
            Self::Actions => "/actions",
            Self::Trading => "/trading",
            Self::Entries => "/entries",
            Self::StopLosses => "/stop-losses",
            Self::TakeProfits => "/take-profits",
            Self::Comparison => "/comparison",
        }
    }

    /// The report that an address names after that of provider experience.
    fn named(name: &str) -> Option<Self> {
        match name {
            "actions" => Some(Self::Actions),
            "trading" => Some(Self::Trading),
            "entries" => Some(Self::Entries),
            "stop-losses" => Some(Self::StopLosses),
            "take-profits" => Some(Self::TakeProfits),
            "comparison" => Some(Self::Comparison),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Decisions => "Decisions",
            Self::Actions => "Actions",
            Self::Trading => "Trading",
            Self::Entries => "Entries",
            Self::StopLosses => "Stop-losses",
            Self::TakeProfits => "Take-profits",
            Self::Comparison => "Comparison",
        }
    }

    /// Whether the report is narrowed by direction too (ENX-010, SLX-010,
    /// TPX-010).
    fn tells_directions_apart(self) -> bool {
        matches!(self, Self::Entries | Self::StopLosses | Self::TakeProfits)
    }

    /// Whether the report is narrowed by entry type too (ENX-010). Those of
    /// the stop-losses and of the take-profits are not (SLX-010, TPX-010).
    fn tells_entry_types_apart(self) -> bool {
        self == Self::Entries
    }

    /// Whether the report is narrowed by action and by situation, in place
    /// of direction and entry type (ACX-014).
    fn tells_actions_apart(self) -> bool {
        self == Self::Actions
    }

    /// Whether the report is of the two roles that set and approve the
    /// levels of a position (SLX-002, TPX-002).
    fn of_two_roles(self) -> bool {
        matches!(self, Self::StopLosses | Self::TakeProfits)
    }

    /// Whether the report has anything of `role`: a stop-loss and a
    /// take-profit count for the Strategist and the Risk Reviewer alone
    /// (SLX-002, TPX-002).
    fn tells_of(self, role: Role) -> bool {
        !self.of_two_roles() || stop_losses::report::ROLES.contains(&role)
    }
}

/// What the address of a report asks for. What the form left open is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Asked {
    mode: String,
    role: String,
    market: String,
    timeframe: String,
    pair: String,
    period: String,
    direction: String,
    entry: String,
    action: String,
    situation: String,
}

/// What a report counts, as its address chose it. All of them where it
/// chose none.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Chosen {
    mode: Option<Mode>,
    role: Option<Role>,
    market: Option<MarketType>,
    timeframe: Option<Timeframe>,
    pair: Option<String>,
    /// The cycles that decided in the last so many days, and the trades
    /// that closed in them.
    days: Option<u32>,
    /// Of the entries, of the stop-losses and of the take-profits: those in
    /// this direction (ENX-010, SLX-010, TPX-010). Of the entries: those of
    /// this entry type. The other reports are not narrowed by them.
    direction: Option<Direction>,
    entry: Option<EntryType>,
    /// Of the actions: those of this action, and those that were proposed
    /// in this situation (ACX-014). The other reports are not narrowed by
    /// them.
    action: Option<Action>,
    situation: Option<Situation>,
}

impl Chosen {
    /// What `asked` chose. None where a field names nothing: such a page
    /// does not exist.
    fn of(asked: &Asked) -> Option<Self> {
        fn chosen<T>(text: &str, named: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
            match text {
                "" => Some(None),
                text => named(text).map(Some),
            }
        }
        let mode = |text: &str| {
            [Mode::Paper, Mode::Live]
                .into_iter()
                .find(|mode| mode.slug() == text)
        };
        // A pair as the exchange writes it. Whether there is experience of
        // it is for the page to find out.
        let pair = |text: &str| {
            let shaped = text.len() <= 30 && text.bytes().all(|byte| byte.is_ascii_alphanumeric());
            shaped.then(|| text.to_owned())
        };
        let days = |text: &str| PERIODS.into_iter().find(|days| days.to_string() == text);
        let direction = |text: &str| {
            [Direction::Long, Direction::Short]
                .into_iter()
                .find(|direction| direction.word() == text)
        };
        let entry = |text: &str| {
            EntryType::ALL
                .into_iter()
                .find(|entry| entry.slug() == text)
        };
        let action = |text: &str| Action::ALL.into_iter().find(|action| action.slug() == text);
        let situation = |text: &str| {
            Situation::ALL
                .into_iter()
                .find(|situation| situation.slug() == text)
        };
        Some(Self {
            mode: chosen(&asked.mode, mode)?,
            role: chosen(&asked.role, Role::named)?,
            market: chosen(&asked.market, MarketType::named)?,
            timeframe: chosen(&asked.timeframe, Timeframe::named)?,
            pair: chosen(&asked.pair, pair)?,
            days: chosen(&asked.period, days)?,
            direction: chosen(&asked.direction, direction)?,
            entry: chosen(&asked.entry, entry)?,
            action: chosen(&asked.action, action)?,
            situation: chosen(&asked.situation, situation)?,
        })
    }

    /// The choice as the report `view` takes it: only those of the entries,
    /// of the stop-losses and of the take-profits are narrowed by direction,
    /// only that of the entries by entry type, only that of the actions by
    /// action and by situation, and those of the stop-losses and of the
    /// take-profits are of no analyst.
    fn seen_by(&self, view: View) -> Self {
        Self {
            role: self.role.filter(|role| view.tells_of(*role)),
            direction: self.direction.filter(|_| view.tells_directions_apart()),
            entry: self.entry.filter(|_| view.tells_entry_types_apart()),
            action: self.action.filter(|_| view.tells_actions_apart()),
            situation: self.situation.filter(|_| view.tells_actions_apart()),
            ..self.clone()
        }
    }

    /// Whether the report is narrowed by anything but its mode.
    fn narrows(&self) -> bool {
        let Self {
            mode: _,
            role,
            market,
            timeframe,
            pair,
            days,
            direction,
            entry,
            action,
            situation,
        } = self;
        role.is_some()
            || market.is_some()
            || timeframe.is_some()
            || pair.is_some()
            || days.is_some()
            || direction.is_some()
            || entry.is_some()
            || action.is_some()
            || situation.is_some()
    }

    /// What the report of `mode` counts at `now`: of the agent `agent`, or
    /// of all.
    fn filter(&self, agent: Option<i64>, mode: Mode, now: DateTime<Utc>) -> Filter {
        Filter {
            agent,
            role: self.role,
            market: self.market,
            timeframe: self.timeframe,
            pair: self.pair.clone(),
            since: self.days.map(|days| now - TimeDelta::days(days.into())),
            direction: self.direction,
            entry: self.entry,
            action: self.action,
            situation: self.situation,
            ..Filter::of(mode)
        }
    }

    /// The address of the same report in `mode`, at the page `base`. Every
    /// value is one that an address holds as it is written.
    fn address(&self, base: &str, mode: Mode) -> String {
        let mut address = format!("{base}?mode={}", mode.slug());
        let mut add = |name: &str, value: Option<String>| {
            if let Some(value) = value {
                let _ = write!(address, "&{name}={value}");
            }
        };
        add("role", self.role.map(|role| role.slug().to_owned()));
        add("market", self.market.map(|market| market.slug().to_owned()));
        add(
            "timeframe",
            self.timeframe.map(|timeframe| timeframe.to_string()),
        );
        add("pair", self.pair.clone());
        add("period", self.days.map(|days| days.to_string()));
        add(
            "direction",
            self.direction.map(|direction| direction.word().to_owned()),
        );
        add("entry", self.entry.map(|entry| entry.slug().to_owned()));
        add("action", self.action.map(|action| action.slug().to_owned()));
        add(
            "situation",
            self.situation.map(|situation| situation.slug().to_owned()),
        );
        address
    }
}

/// What the pages of the seven reports share: whose experience it is, which
/// report and which mode is shown, and the form that narrows it.
struct Head<'a> {
    /// The agent that the report is of, where it is of one: its identifier
    /// and its name.
    agent: Option<(i64, &'a str)>,
    /// Where the form is sent.
    address: String,
    /// The seven reports of the same choice.
    views: Vec<Link>,
    mode: Mode,
    tabs: Vec<Tab>,
    selects: Vec<Select>,
    /// Whether the report is narrowed by anything but its mode.
    narrowed: bool,
}

/// One of the seven reports, of the same choice.
struct Link {
    label: &'static str,
    address: String,
    current: bool,
}

/// Paper or Live: the same report of the other mode.
struct Tab {
    mode: Mode,
    address: String,
    current: bool,
}

/// One thing that the form narrows a report by.
struct Select {
    name: &'static str,
    label: &'static str,
    options: Vec<Choice>,
}

struct Choice {
    value: String,
    label: String,
    selected: bool,
}

#[derive(Template)]
#[template(path = "experience.html")]
struct ExperiencePage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    tables: Vec<Table>,
    /// The scoring rule, as the settings make it.
    rule: String,
    rule_version: i32,
    min_sample: u32,
    /// How long a call is kept, in days.
    calls_days: u32,
    /// The team that is recommended by what is measured, on the page of all
    /// agents (TEAM-006). Empty on that of one: its own page tells its team.
    recommended: Vec<Recommended>,
    /// How many scored decisions make a model one to recommend.
    min_scored: u32,
}

/// The model that is recommended for a role.
struct Recommended {
    role: Role,
    /// None while no model is measured well enough.
    model: Option<Strongest>,
}

struct Strongest {
    name: String,
    provider: Service,
    /// What it is measured on, in words.
    measured: String,
}

impl Recommended {
    fn of((role, found): (Role, Option<(team::Recommended, team::Strength)>)) -> Self {
        let model = found.map(|(to, strength)| Strongest {
            measured: format!(
                "Strength {}%, from {} and {}",
                points(to.score),
                counted(strength.scored, "scored decision"),
                counted(strength.trades, "closed trade")
            ),
            provider: to.model.provider.into(),
            name: to.model.display_name,
        });
        Self { role, model }
    }
}

#[derive(Template)]
#[template(path = "experience_trading.html")]
struct TradingPage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    tables: Vec<Table>,
    min_sample: u32,
    /// The assets that count as US dollars, in words.
    dollars: String,
    /// How long a call is kept, in days.
    calls_days: u32,
}

#[derive(Template)]
#[template(path = "experience_comparison.html")]
struct ComparisonPage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    tables: Vec<Compared>,
    /// The scoring rule, as the settings make it.
    rule: String,
    /// The rule that scores an action, as they make it.
    action_rule: String,
    min_sample: u32,
    /// The assets that count as US dollars, in words.
    dollars: String,
    /// How long a call is kept, in days.
    calls_days: u32,
}

#[derive(Template)]
#[template(path = "experience_entries.html")]
struct EntriesPage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    /// What is measured in each role that a proposal counts for.
    sections: Vec<Section>,
    min_sample: u32,
    /// The follow-up window, in candles of the agent's timeframe.
    follow_up: u32,
    /// Within how many candles after its entry a stop-out is early.
    early: u32,
    /// The candles that an entry is measured from, in words.
    measured_from: String,
    rule_version: i32,
}

#[derive(Template)]
#[template(path = "experience_stop_losses.html")]
struct StopLossesPage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    /// What is measured in each of the two roles that a stop-loss counts
    /// for.
    sections: Vec<Section>,
    /// How the stop-loss orders were carried out (SLX-008). None where
    /// there is nothing to tell of it.
    execution: Option<Carried>,
    min_sample: u32,
    /// The follow-up window, in candles of the agent's timeframe.
    follow_up: u32,
    /// The candles that a position is measured from, in words.
    measured_from: String,
    rule_version: i32,
}

#[derive(Template)]
#[template(path = "experience_take_profits.html")]
struct TakeProfitsPage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    /// What is measured in each of the two roles that a take-profit counts
    /// for.
    sections: Vec<Section>,
    min_sample: u32,
    /// The follow-up window, in candles of the agent's timeframe.
    follow_up: u32,
    /// The part of the way to a take-profit that makes a near miss, in
    /// percent (TPX-005).
    near_miss: String,
    /// The candles that a position is measured from, in words.
    measured_from: String,
    rule_version: i32,
}

#[derive(Template)]
#[template(path = "experience_actions.html")]
struct ActionsPage<'a> {
    account: Option<Account<'a>>,
    head: Head<'a>,
    /// What is measured in each role that an action counts for.
    sections: Vec<Section>,
    /// What is no provider's action (ACX-002, ACX-013). None where there
    /// is nothing to tell of it.
    apart: Option<Apart>,
    min_sample: u32,
    /// The rule, as the settings make it.
    rule: String,
    rule_version: i32,
    /// Within how many candles after its entry a close is early.
    early: u32,
    /// The candles that an action is measured from, in words.
    measured_from: String,
}

/// What is counted beside the report of the actions, and for no model
/// (ACX-002, ACX-013).
struct Apart {
    /// The decision cycles that an action record is kept of.
    cycles: u64,
    /// Those without a valid proposal, by cause.
    unproposed: Option<Carried>,
    /// The positions that something other than a decision closed, by what
    /// closed them.
    closed: Option<Carried>,
}

/// How the stop-loss orders were carried out: no record of a provider
/// (SLX-008). Or what else is counted for no model.
struct Carried {
    columns: Vec<&'static str>,
    cells: Vec<Cell>,
}

/// What is measured of the entries of the models in one role, of their
/// stop-losses or of their take-profits.
struct Section {
    role: Role,
    /// What the role has to do with an entry.
    hint: &'static str,
    tables: Vec<Told>,
}

/// One table of a role in the report of the entries, in that of the
/// stop-losses or in that of the take-profits.
struct Told {
    /// The part of an identifier that names the table, and its heading.
    /// None for the table that the heading of the role stands over.
    heading: Option<(&'static str, &'static str)>,
    /// Whether what it tells did not occur (ENX-004).
    hypothetical: bool,
    /// What the rows of one model are told apart by: the cause for which no
    /// position opened, or the stance of the model at entry. Empty where a
    /// model has one row.
    by: &'static str,
    /// What a row counts.
    counts: &'static str,
    columns: Vec<&'static str>,
    rows: Vec<ToldRow>,
}

struct ToldRow {
    model: String,
    provider: Service,
    /// The cause or the stance, where the table tells its rows apart.
    of: &'static str,
    counted: u64,
    cells: Vec<Cell>,
}

/// What is measured of the models that held one role.
struct Table {
    role: Role,
    /// What the cells of a row tell, after the model and what is counted.
    columns: Vec<&'static str>,
    rows: Vec<Row>,
}

struct Row {
    model: String,
    provider: Service,
    /// The decisions, the trades, or the proposals.
    counted: u64,
    cells: Vec<Cell>,
}

/// The four providers in one role, side by side (TXP-006).
struct Compared {
    role: Role,
    /// The providers, in the order of the columns.
    providers: Vec<Service>,
    /// What they are measured by: on their decisions, on their trades, on
    /// their entries and, where the role sets or approves them, on their
    /// stop-losses and their take-profits.
    groups: Vec<Group>,
}

struct Group {
    title: &'static str,
    /// The part of an identifier that names the group.
    slug: &'static str,
    measures: Vec<Measure>,
}

/// One thing that the providers are measured by.
struct Measure {
    name: &'static str,
    /// One for each provider, in the order of the columns.
    cells: Vec<Cell>,
}

/// One figure of a model, with what it is taken from.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) figure: Shown,
    /// More of the same figure, each on a line of its own: that of each
    /// further asset, where the trades are in more than one.
    pub(super) others: Vec<Shown>,
    /// The sample: how many of how many.
    pub(super) sample: Option<String>,
    /// What else there is to say of it.
    pub(super) note: Option<String>,
    /// Whether the sample is below the minimum (DXP-006).
    pub(super) unreliable: bool,
    /// The bar beside the figure, where the figure is drawn too.
    pub(super) bar: Option<Share>,
}

/// A share as a bar draws it: how long it is, in a hundred, and the hue of
/// the provider that it is of, as the styles name it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Share {
    pub(super) share: Decimal,
    pub(super) hue: &'static str,
}

impl Cell {
    /// Nothing is measured.
    fn none() -> Self {
        Self::of("—".to_owned())
    }

    /// A figure that there is nothing to say of.
    fn of(figure: impl Into<Shown>) -> Self {
        Self {
            figure: figure.into(),
            others: Vec::new(),
            sample: None,
            note: None,
            unreliable: false,
            bar: None,
        }
    }

    /// The figure of `name` as the programming interface tells it
    /// (API-005).
    pub(super) fn told(&self, name: &str) -> Value {
        json!({
            "name": name,
            "figure": self.figure.told(),
            "others": self.others.iter().map(Shown::told).collect::<Vec<_>>(),
            "sample": self.sample,
            "note": self.note,
            "unreliable": self.unreliable,
        })
    }
}

/// A share, which is from 0 to 1, in whole points of a hundred.
fn points(share: Decimal) -> Decimal {
    (share * Decimal::ONE_HUNDRED)
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .normalize()
}

/// "1 call", "5 calls".
pub(super) fn counted(count: u64, what: &str) -> String {
    match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    }
}

/// Whether a figure that is taken from `sample` is one to go by.
fn reliable(sample: u64, min_sample: NonZeroU32) -> bool {
    sample >= u64::from(min_sample.get())
}

/// A rate with its sample (DXP-006).
fn rate(rate: Rate, min_sample: NonZeroU32) -> Cell {
    let Some(share) = rate.share() else {
        return Cell::none();
    };
    Cell {
        sample: Some(format!("{} of {}", rate.part, rate.of)),
        unreliable: !rate.is_reliable(min_sample),
        ..Cell::of(format!("{}%", points(share)))
    }
}

/// How well stated confidence matched outcomes (DXP-003).
fn confidence(calibration: Option<Calibration>, min_sample: NonZeroU32) -> Cell {
    let measured = calibration.and_then(|calibration| {
        Some((calibration, calibration.right.share()?, calibration.gap()?))
    });
    let Some((calibration, right, gap)) = measured else {
        return Cell::none();
    };
    let apart = points(gap);
    let unit = if apart.abs() == Decimal::ONE {
        "point"
    } else {
        "points"
    };
    let note = if apart > Decimal::ZERO {
        format!("{apart} {unit} too sure")
    } else if apart < Decimal::ZERO {
        format!("{} {unit} too cautious", apart.abs())
    } else {
        "As sure as it was right".to_owned()
    };
    Cell {
        sample: Some(format!(
            "{} of {}",
            calibration.right.part, calibration.right.of
        )),
        note: Some(note),
        unreliable: !calibration.right.is_reliable(min_sample),
        ..Cell::of(format!(
            "{}% stated, {}% correct",
            points(calibration.stated),
            points(right)
        ))
    }
}

/// The response time that half of the calls stayed within. `calls` is how
/// many there are.
fn median(milliseconds: Option<i32>, calls: u64) -> Cell {
    let Some(milliseconds) = milliseconds else {
        return Cell::none();
    };
    Cell {
        sample: Some(counted(calls, "call")),
        ..Cell::of(seconds(milliseconds.into()))
    }
}

/// What a decision cost. A cost that is not known is said to be unknown,
/// and is never shown as nothing (COST-003).
fn cost(cost: &Cost) -> Cell {
    if cost.decisions == 0 {
        return Cell::none();
    }
    let left_out = (cost.unpriced_calls > 0).then(|| {
        format!(
            "{} of unknown cost left out",
            counted(cost.unpriced_calls, "call")
        )
    });
    Cell {
        sample: Some(counted(cost.decisions, "decision")),
        note: left_out,
        ..Cell::of(match cost.per_decision() {
            Some(each) => usd(each),
            None => "Unknown".to_owned(),
        })
    }
}

/// What every role is measured by on its decisions (DXP-003).
const COLUMNS: [&str; 7] = [
    "Correct",
    "Confidence",
    "Agreement",
    "Failures",
    "Timeouts",
    "Median response",
    "Cost per decision",
];

/// What the Risk Reviewer is measured by beside (DXP-004).
const REJECTED: [&str; 2] = ["Rejected, would have lost", "Rejected, would have won"];

/// What a line of the decisions tells, under [`COLUMNS`] and, of the Risk
/// Reviewer, [`REJECTED`].
fn cells(line: &Line, min_sample: NonZeroU32) -> Vec<Cell> {
    let mut cells = vec![
        drawn(line.correct, line.subject.provider(), min_sample),
        confidence(line.calibration, min_sample),
        rate(line.agreement, min_sample),
        rate(line.failures, min_sample),
        rate(line.timeouts, min_sample),
        median(line.median_response_ms, line.failures.of),
        cost(&line.cost),
    ];
    if line.role == Role::RiskReviewer {
        cells.push(rate(line.rejected_lost, min_sample));
        cells.push(rate(line.rejected_won, min_sample));
    }
    cells
}

/// [`rate`], drawn as a bar of `provider` too.
fn drawn(share: Rate, provider: ProviderId, min_sample: NonZeroU32) -> Cell {
    let hue = provider.hue();
    Cell {
        bar: share.share().map(points).map(|share| Share { share, hue }),
        ..rate(share, min_sample)
    }
}

/// The model of a line and its provider, as a row names them.
fn named(subject: &report::Subject) -> (String, Service) {
    let name = match subject.model() {
        Some(model) => model.display_name.clone(),
        None => Service::from(subject.provider()).to_string(),
    };
    (name, subject.provider().into())
}

/// The tables of a report: one for each role that a line is of, in the
/// order a decision consults them.
fn tables(lines: &[Line], min_sample: NonZeroU32) -> Vec<Table> {
    Role::ALL
        .into_iter()
        .filter_map(|role| {
            let rows: Vec<Row> = lines
                .iter()
                .filter(|line| line.role == role)
                .map(|line| {
                    let (model, provider) = named(&line.subject);
                    Row {
                        model,
                        provider,
                        counted: line.decisions,
                        cells: cells(line, min_sample),
                    }
                })
                .collect();
            let mut columns = COLUMNS.to_vec();
            if role == Role::RiskReviewer {
                columns.extend(REJECTED);
            }
            (!rows.is_empty()).then_some(Table {
                role,
                columns,
                rows,
            })
        })
        .collect()
}

/// What every role is measured by on its trades (TXP-002).
const TRADED: [&str; 9] = [
    "Won",
    "Net result",
    "Average win",
    "Average loss",
    "In risk units",
    "Profit factor",
    "Maximum drawdown",
    "Average holding time",
    "After AI cost",
];

/// `amount` of what the trades of `money` made or lost, with its unit: as
/// finely as those trades ask for.
pub(super) fn made(money: &Money, amount: Decimal) -> Shown {
    Shown::made(amount, places_of(money.worth)).of(&in_words(&money.unit))
}

/// What is left in US dollars of what the trades of `money` made, as finely
/// as the smallest of them asks for.
pub(super) fn in_dollars(money: &[Money], left: Decimal) -> Shown {
    let places = money.iter().map(|money| places_of(money.worth)).max();
    Shown::made_in_dollars(left, places.unwrap_or(2))
}

/// What an amount of `unit` says that it is of.
fn in_words(unit: &Unit) -> String {
    match unit {
        Unit::Asset(asset) => asset.clone(),
        Unit::QuoteOf(pair) => format!("in the quote asset of {pair}"),
    }
}

/// A figure of the trades of one unit: what it is, and what it is taken
/// from where that is to be told.
struct Figure {
    figure: Shown,
    of: Option<(u64, &'static str)>,
}

/// A figure for each unit of `money` that has one. The trades of an agent
/// are mostly in one asset: then the cell holds the one figure, with its
/// sample under it. Where they are in more, each unit has a line of its
/// own, with its sample beside it.
///
/// With `min_sample`, the figure is one that is marked while its sample is
/// below it (DXP-006).
fn figures(
    money: &[Money],
    figure: impl Fn(&Money) -> Option<Figure>,
    min_sample: Option<NonZeroU32>,
) -> Cell {
    let mut told: Vec<Figure> = money.iter().filter_map(figure).collect();
    let below = |figure: &Figure| match (figure.of, min_sample) {
        (Some((sample, _)), Some(min_sample)) => !reliable(sample, min_sample),
        _ => false,
    };
    let unreliable = told.iter().any(below);
    let sample = |figure: &Figure| figure.of.map(|(count, what)| counted(count, what));
    if told.len() == 1 {
        let only = told.remove(0);
        return Cell {
            sample: sample(&only),
            unreliable,
            ..Cell::of(only.figure)
        };
    }
    let mut lines = told.iter().map(|figure| match sample(figure) {
        Some(sample) => figure.figure.clone().of(&format!("({sample})")),
        None => figure.figure.clone(),
    });
    let Some(first) = lines.next() else {
        return Cell::none();
    };
    Cell {
        others: lines.collect(),
        unreliable,
        ..Cell::of(first)
    }
}

/// The net result after AI cost (TXP-002). A cost that is not known is said
/// to be unknown, and is never taken as nothing (COST-003). Where a trade
/// is in an asset that does not count as US dollars, the cost is told and
/// taken from nothing: it is of every cycle of the line, and the results
/// add up to no amount of US dollars.
fn after_ai_cost(line: &trading::Line) -> Cell {
    let unpriced = (line.ai_cost.unpriced_calls > 0).then(|| {
        format!(
            "{} of unknown cost left out",
            counted(line.ai_cost.unpriced_calls, "call")
        )
    });
    let unknown = || "The cost of its calls is not known".to_owned();
    let elsewhere = line.in_other_assets();
    if elsewhere > 0 {
        let cost = line.ai_cost.known.map_or_else(unknown, |cost| {
            format!("{} of AI cost not taken off", usd(cost))
        });
        let notes: Vec<String> = [Some(cost), unpriced].into_iter().flatten().collect();
        return Cell {
            sample: Some(format!("{} not in US dollars", counted(elsewhere, "trade"))),
            note: Some(notes.join(". ")),
            ..Cell::none()
        };
    }
    let (figure, sample) = match (line.after_ai_cost(), line.ai_cost.known) {
        (Some(after), Some(cost)) => (
            in_dollars(&line.figures.money, after),
            format!("{} of AI cost taken off", usd(cost)),
        ),
        _ => ("Unknown".to_owned().into(), unknown()),
    };
    Cell {
        sample: Some(sample),
        note: unpriced,
        ..Cell::of(figure)
    }
}

/// What a line of the trades tells, under [`TRADED`].
fn traded(line: &trading::Line, min_sample: NonZeroU32) -> Vec<Cell> {
    let money = &line.figures.money;
    let alone = money.len() == 1;
    let marked = Some(min_sample);
    let of_unit = |money: &Money, value: Option<Decimal>, of: Option<(u64, &'static str)>| {
        Some(Figure {
            figure: made(money, value?),
            of,
        })
    };
    let factor = |money: &Money| {
        let factor = to_places(money.profit_factor?, 2);
        Some(Figure {
            // A ratio has no unit: where there are several, it says which
            // trades it is of.
            figure: match (&money.unit, alone) {
                (_, true) => factor,
                (Unit::Asset(asset), false) => format!("{factor} in {asset}"),
                (unit, false) => format!("{factor} {}", in_words(unit)),
            }
            .into(),
            of: Some((money.trades, "trade")),
        })
    };
    // It has no unit: one figure is of the trades in every asset.
    let of_risked = match line.figures.in_risk_units {
        Some((average, known)) => {
            let unknown = line.figures.trades - known;
            Cell {
                sample: Some(counted(known, "trade")),
                note: (unknown > 0).then(|| format!("{unknown} of unknown risk left out")),
                unreliable: !reliable(known, min_sample),
                ..Cell::of(in_risk_units(average))
            }
        }
        None => Cell::none(),
    };
    let holding = match line.figures.average_holding {
        Some(held) => Cell {
            sample: Some(counted(line.figures.trades, "trade")),
            unreliable: !reliable(line.figures.trades, min_sample),
            ..Cell::of(held_for(held))
        },
        None => Cell::none(),
    };
    let mut profit_factor = figures(money, factor, marked);
    // Nothing is said of a ratio to nothing: the page says why.
    if profit_factor == Cell::none() && line.figures.trades > 0 {
        profit_factor.note = Some("No trade has lost".to_owned());
    }
    vec![
        rate(line.figures.wins, min_sample),
        figures(
            money,
            |money| {
                of_unit(
                    money,
                    Some(money.net),
                    (!alone).then_some((money.trades, "trade")),
                )
            },
            None,
        ),
        figures(
            money,
            |money| of_unit(money, money.average_win, Some((money.won, "winning trade"))),
            marked,
        ),
        figures(
            money,
            |money| {
                of_unit(
                    money,
                    money.average_loss,
                    Some((money.lost, "losing trade")),
                )
            },
            marked,
        ),
        of_risked,
        profit_factor,
        // How far it fell is no loss of its own: it has no sign.
        figures(
            money,
            |money| {
                let fell = to_places(money.max_drawdown, places_of(money.worth));
                Some(Figure {
                    figure: Shown::from(fell).of(&in_words(&money.unit)),
                    of: None,
                })
            },
            None,
        ),
        holding,
        after_ai_cost(line),
    ]
}

/// What the page of an agent tells of each model of its team.
pub(super) const OF_TEAM: [&str; 6] = [
    "Correct",
    "Confidence",
    "Failures",
    "Median response",
    "Trades",
    "Net result",
];

/// What is measured of the models `held`, each in the role that it holds in
/// `agent`, in the mode that the agent is in: a cell for each of
/// [`OF_TEAM`].
pub(super) async fn of_team(
    state: &AppState,
    agent: &agent::Model,
    held: &[(Role, i64)],
) -> Result<HashMap<Role, Vec<Cell>>, DbErr> {
    let settings = &state.settings.experience;
    let min_sample = settings.min_sample;
    let filter = Filter {
        agent: Some(agent.id),
        ..Filter::of(agent.mode)
    };
    let decided = report::report(&state.db, agent.user_id, &filter, By::Model).await?;
    let traded = trading::report(&state.db, agent.user_id, &filter, By::Model, settings).await?;
    let is = |subject: &report::Subject, id: i64| subject.model().is_some_and(|it| it.id == id);
    let mut told = HashMap::new();
    for &(role, id) in held {
        let mut lines = decided.iter();
        let line = lines.find(|line| line.role == role && is(&line.subject, id));
        let mut cells = match line {
            Some(line) => vec![
                drawn(line.correct, line.subject.provider(), min_sample),
                confidence(line.calibration, min_sample),
                rate(line.failures, min_sample),
                median(line.median_response_ms, line.failures.of),
            ],
            None => (0..4).map(|_| Cell::none()).collect(),
        };
        let mut lines = traded.iter();
        let line = lines.find(|line| line.role == role && is(&line.subject, id));
        cells.extend(match line {
            Some(line) => {
                let net = |money: &Money| {
                    Some(Figure {
                        figure: made(money, money.net),
                        of: None,
                    })
                };
                vec![
                    Cell::of(line.figures.trades.to_string()),
                    figures(&line.figures.money, net, None),
                ]
            }
            None => vec![Cell::none(), Cell::none()],
        });
        told.insert(role, cells);
    }
    Ok(told)
}

/// The tables of the trading report: one for each role that a line is of.
fn trading_tables(lines: &[trading::Line], min_sample: NonZeroU32) -> Vec<Table> {
    Role::ALL
        .into_iter()
        .filter_map(|role| {
            let rows: Vec<Row> = lines
                .iter()
                .filter(|line| line.role == role)
                .map(|line| {
                    let (model, provider) = named(&line.subject);
                    Row {
                        model,
                        provider,
                        counted: line.figures.trades,
                        cells: traded(line, min_sample),
                    }
                })
                .collect();
            (!rows.is_empty()).then_some(Table {
                role,
                columns: TRADED.to_vec(),
                rows,
            })
        })
        .collect()
}

/// What a model is measured by on the entries that opened a position
/// (ENX-007).
const ENTERED: [&str; 7] = [
    "Entry slippage",
    "1R in favor first",
    "1R against first",
    "Neither first",
    "Median adverse excursion",
    "Median adverse, ended in profit",
    "Stopped out early",
];

/// What the Strategist and the Risk Reviewer are measured by on their
/// proposals before that.
const OPENED: &str = "Opened";

/// What the proposals that opened no position for a cause are measured by
/// (ENX-008). All but the first did not occur, and says so (ENX-004).
const UNOPENED: [&str; 6] = [
    "Of the proposals",
    "Would reach take-profit first",
    "Would reach stop-loss first",
    "Would reach neither",
    "Hypothetical result",
    "Hypothetical move in favor",
];

/// What the comparison tells of an analyst on entries, for each way that
/// its stance stood to them (ENX-009, ENX-012).
const BY_STANCE: [&str; 9] = [
    "Agreed: entries",
    "Agreed: 1R in favor first",
    "Agreed: 1R against first",
    "Opposed: entries",
    "Opposed: 1R in favor first",
    "Opposed: 1R against first",
    "Neutral: entries",
    "Neutral: 1R in favor first",
    "Neutral: 1R against first",
];

/// "1 entry", "5 entries".
fn entries_counted(count: u64) -> String {
    match count {
        1 => "1 entry".to_owned(),
        count => format!("{count} entries"),
    }
}

/// A distance in percent, with the same in R under it (ENX-002) and its
/// sample. `signed` for one that may lie either way. `sample` says what
/// `count` of them are.
fn distance(
    percent: Option<entries::report::Measure>,
    in_r: Option<entries::report::Measure>,
    signed: bool,
    sample: impl Fn(u64) -> String,
    min_sample: NonZeroU32,
) -> Cell {
    let Some(percent) = percent else {
        return Cell::none();
    };
    let written = |value: Decimal| match signed {
        true => signed_to(value, 2),
        false => to_places(value, 2),
    };
    let in_r = in_r.map(|in_r| {
        let told = format!("{}R", written(in_r.value));
        // Fewer have an R than have a price.
        match in_r.of == percent.of {
            true => told,
            false => format!("{told} ({})", sample(in_r.of)),
        }
    });
    Cell {
        others: in_r.into_iter().map(Shown::from).collect(),
        sample: Some(sample(percent.of)),
        unreliable: !percent.is_reliable(min_sample),
        ..Cell::of(format!("{}%", written(percent.value)))
    }
}

/// A rate of which `ambiguous` are counted so because one candle reached
/// two prices (ENX-003).
fn rate_of_two(counted: Rate, ambiguous: u64, min_sample: NonZeroU32) -> Cell {
    Cell {
        note: (ambiguous > 0).then(|| format!("{ambiguous} ambiguous")),
        ..rate(counted, min_sample)
    }
}

/// What is told of the entries that opened a position, under [`ENTERED`].
fn entered(figures: &Entered, min_sample: NonZeroU32) -> Vec<Cell> {
    let slippage = (figures.slippage_percent, figures.slippage_r);
    let adverse = (figures.adverse_percent, figures.adverse_r);
    let of_won = (figures.adverse_of_won_percent, figures.adverse_of_won_r);
    let measured =
        |(percent, in_r), signed| distance(percent, in_r, signed, entries_counted, min_sample);
    vec![
        measured(slippage, true),
        rate(figures.favor_first, min_sample),
        rate_of_two(figures.against_first, figures.ambiguous, min_sample),
        rate(figures.neither_first, min_sample),
        measured(adverse, false),
        measured(of_won, false),
        rate(figures.stopped_early, min_sample),
    ]
}

/// What is told of the proposals that opened no position for one cause,
/// under [`UNOPENED`].
fn unopened(figures: &Unopened, min_sample: NonZeroU32) -> Vec<Cell> {
    let proposals = |count: u64| counted(count, "proposal");
    let result = match figures.result_r {
        Some(result) => Cell {
            sample: Some(proposals(result.of)),
            unreliable: !result.is_reliable(min_sample),
            ..Cell::of(Shown {
                text: in_risk_units(result.value),
                tone: tone(result.value.round_dp(2)),
            })
        },
        None => Cell::none(),
    };
    vec![
        rate(figures.share, min_sample),
        rate(figures.take_profit_first, min_sample),
        rate_of_two(figures.stop_loss_first, figures.ambiguous, min_sample),
        rate(figures.neither_first, min_sample),
        result,
        distance(
            figures.moved_percent,
            figures.moved_r,
            false,
            proposals,
            min_sample,
        ),
    ]
}

/// What the comparison tells of the proposals that opened no position for
/// one cause: their share, and under it how many of those that are judged
/// would have reached their take-profit first. That did not occur, and
/// says so (ENX-004).
fn missed(figures: &Unopened, min_sample: NonZeroU32) -> Cell {
    let would = figures.take_profit_first;
    Cell {
        note: (would.of > 0).then(|| {
            format!(
                "Hypothetical: take-profit first in {} of {}",
                would.part, would.of
            )
        }),
        ..rate(figures.share, min_sample)
    }
}

/// What a line of the entries tells of the Strategist or the Risk Reviewer:
/// under [`OPENED`] and [`ENTERED`].
fn proposed_cells(line: &entries::report::Line, min_sample: NonZeroU32) -> Vec<Cell> {
    let mut cells = vec![drawn(line.opened, line.subject.provider(), min_sample)];
    cells.extend(entered(&line.entered, min_sample));
    cells
}

/// What the Strategist and the Risk Reviewer have to do with an entry, and
/// the analysts.
fn part_in_entries(role: Role) -> &'static str {
    match role {
        Role::Strategist => {
            "The proposals to open a position that the model made as Strategist, and what \
             became of them."
        }
        Role::RiskReviewer => {
            "The proposals to open a position that the model was asked to review as Risk \
             Reviewer, whether it approved them or not."
        }
        _ => {
            "The entries that opened a position after the model gave its stance in this role, \
             apart by how that stance stood to the direction of the entry."
        }
    }
}

/// The tables of the Strategist or of the Risk Reviewer in the report of
/// the entries (ENX-007, ENX-008): what became of the proposals of each
/// model, and those that opened no position by cause.
fn proposed_tables(lines: &[&entries::report::Line], min_sample: NonZeroU32) -> Vec<Told> {
    let rows: Vec<ToldRow> = lines
        .iter()
        .map(|line| {
            let (model, provider) = named(&line.subject);
            ToldRow {
                model,
                provider,
                of: "",
                counted: line.proposals,
                cells: proposed_cells(line, min_sample),
            }
        })
        .collect();
    let missed: Vec<ToldRow> = lines
        .iter()
        .flat_map(|line| {
            line.unopened.iter().map(|unopened| {
                let (model, provider) = named(&line.subject);
                ToldRow {
                    model,
                    provider,
                    of: unopened.cause.name(),
                    counted: unopened.share.part,
                    cells: self::unopened(unopened, min_sample),
                }
            })
        })
        .collect();
    let mut columns = vec![OPENED];
    columns.extend(ENTERED);
    let mut tables = vec![Told {
        heading: None,
        hypothetical: false,
        by: "",
        counts: "Proposals",
        columns,
        rows,
    }];
    if !missed.is_empty() {
        tables.push(Told {
            heading: Some(("unopened", "Proposals that opened no position")),
            hypothetical: true,
            by: "Cause",
            counts: "Proposals",
            columns: UNOPENED.to_vec(),
            rows: missed,
        });
    }
    tables
}

/// The table of an analyst role in the report of the entries (ENX-009): a
/// row for each way that the stance of a model stood to the entries that it
/// has any of. None where there is no such entry.
fn analyst_table(lines: &[&AnalystLine], min_sample: NonZeroU32) -> Option<Told> {
    let rows: Vec<ToldRow> = lines
        .iter()
        .flat_map(|line| {
            let stood = line.by_stance.iter();
            stood
                .filter(|(_, figures)| figures.entries > 0)
                .map(|(agreement, figures)| {
                    let (model, provider) = named(&line.subject);
                    ToldRow {
                        model,
                        provider,
                        of: agreement.name(),
                        counted: figures.entries,
                        cells: entered(figures, min_sample),
                    }
                })
        })
        .collect();
    (!rows.is_empty()).then(|| Told {
        heading: None,
        hypothetical: false,
        by: "Stance at entry",
        counts: "Entries",
        columns: ENTERED.to_vec(),
        rows,
    })
}

/// The report of the entries, role by role in the order a decision consults
/// them: each role that there is anything to tell of.
fn entry_sections(report: &entries::report::Report, min_sample: NonZeroU32) -> Vec<Section> {
    Role::ALL
        .into_iter()
        .filter_map(|role| {
            let lines: Vec<_> = report
                .lines
                .iter()
                .filter(|line| line.role == role)
                .collect();
            let analysts: Vec<_> = report
                .analysts
                .iter()
                .filter(|line| line.role == role)
                .collect();
            let mut tables = Vec::new();
            if !lines.is_empty() {
                tables.extend(proposed_tables(&lines, min_sample));
            }
            tables.extend(analyst_table(&analysts, min_sample));
            (!tables.is_empty()).then(|| Section {
                role,
                hint: part_in_entries(role),
                tables,
            })
        })
        .collect()
}

/// What the Strategist and the Risk Reviewer are measured by on their
/// stop-losses (SLX-003, SLX-005, SLX-008).
const STOP_LOSSES: [&str; 8] = [
    "Median distance",
    // Apart from the proposals that the Risk Guard refused for any rule,
    // which the entries tell beside it in the comparison.
    "Stop-loss refused",
    "Moved",
    "Stopped out, never moved",
    "Result, never moved",
    "Stopped out, moved",
    "Result, moved",
    "Room used before take-profit",
];

/// What the price did first after a stop-loss closed a position (SLX-004).
const AFTER_STOP: [&str; 3] = ["Too tight", "Protected", "Neither"];

/// What the positions that a decision closed at a loss are measured by
/// (SLX-007).
const CUT: [&str; 4] = [
    "Average result",
    "Stop-loss first",
    "Take-profit first",
    "Neither first",
];

/// What the positions whose stop-loss was moved came to, and what their
/// first levels would have come to (SLX-006). The same of those whose
/// take-profit was moved (TPX-007). The second did not occur.
const MOVED: [&str; 2] = ["Actual result", "Hypothetical unmoved result"];

/// The positions that are counted and left out of the rates (SLX-009,
/// TPX-009).
const UNRATED: [&str; 3] = [
    "Closed by you",
    "Closed outside Ecnanib",
    "Closed for lack of a stop-loss",
];

/// How the stop-loss orders were carried out (SLX-008).
const EXECUTION: [&str; 2] = ["Stop-out slippage", "Closed for lack of a stop-loss"];

/// What the comparison tells of the stop-losses of a provider after
/// [`STOP_LOSSES`] (SLX-010).
const STOPS_COMPARED: [&str; 7] = [
    "Stopped out: too tight",
    "Stopped out: protected",
    "Stopped out: neither",
    "Cut at a loss",
    "Cut at a loss: average result",
    "Moved: actual result",
    "Moved: hypothetical unmoved result",
];

/// A result in R on average, with how many positions it is of.
fn average_r(result: Option<entries::report::Measure>, min_sample: NonZeroU32) -> Cell {
    match result {
        Some(result) => Cell {
            sample: Some(counted(result.of, "position")),
            unreliable: !result.is_reliable(min_sample),
            ..Cell::of(Shown {
                text: in_risk_units(result.value),
                tone: tone(result.value.round_dp(2)),
            })
        },
        None => Cell::none(),
    }
}

/// How far from the entry a stop-loss stood, as a median: in percent of the
/// fill price, with the same as a multiple of the volatility measure under
/// it (SLX-001).
fn stop_distance(
    percent: Option<entries::report::Measure>,
    ranges: Option<entries::report::Measure>,
    min_sample: NonZeroU32,
) -> Cell {
    let Some(percent) = percent else {
        return Cell::none();
    };
    let ranges = ranges.map(|ranges| {
        let told = format!("{} × ATR", to_places(ranges.value, 2));
        // Fewer have a volatility measure than have a price.
        match ranges.of == percent.of {
            true => told,
            false => format!("{told} ({})", counted(ranges.of, "position")),
        }
    });
    Cell {
        others: ranges.into_iter().map(Shown::from).collect(),
        sample: Some(counted(percent.of, "position")),
        unreliable: !percent.is_reliable(min_sample),
        ..Cell::of(format!("{}%", to_places(percent.value, 2)))
    }
}

/// A share as a median, in whole percent, with how many positions it is
/// of: how much of the room that the stop-loss gave the positions used that
/// their take-profit closed (SLX-005), or how much of the furthest move in
/// their favor the positions kept that ended in profit (TPX-006).
fn median_share(share: Option<entries::report::Measure>, min_sample: NonZeroU32) -> Cell {
    match share {
        Some(share) => Cell {
            sample: Some(counted(share.of, "position")),
            unreliable: !share.is_reliable(min_sample),
            ..Cell::of(format!("{}%", points(share.value)))
        },
        None => Cell::none(),
    }
}

/// What a line of the stop-losses tells under [`STOP_LOSSES`].
fn stop_loss_cells(line: &stop_losses::report::Line, min_sample: NonZeroU32) -> Vec<Cell> {
    let (unmoved, moved) = (&line.stopped_unmoved, &line.stopped_moved);
    vec![
        stop_distance(line.distance_percent, line.distance_volatility, min_sample),
        rate(line.refused, min_sample),
        Cell::of(line.moved.to_string()),
        rate(unmoved.share, min_sample),
        average_r(unmoved.result_r, min_sample),
        rate(moved.share, min_sample),
        average_r(moved.result_r, min_sample),
        median_share(line.room_used, min_sample),
    ]
}

/// What it tells under [`AFTER_STOP`].
fn after_stop_cells(after: &stop_losses::report::AfterStop, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        rate(after.too_tight, min_sample),
        rate_of_two(after.protected, after.ambiguous, min_sample),
        rate(after.neither, min_sample),
    ]
}

/// What it tells under [`CUT`].
fn cut_cells(cut: &stop_losses::report::Cut, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        average_r(cut.result_r, min_sample),
        rate_of_two(cut.stop_loss_first, cut.ambiguous, min_sample),
        rate(cut.take_profit_first, min_sample),
        rate(cut.neither_first, min_sample),
    ]
}

/// What it tells under [`MOVED`].
fn moved_cells(line: &stop_losses::report::Line, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        average_r(line.moved_actual_r, min_sample),
        average_r(line.moved_unmoved_r, min_sample),
    ]
}

/// What the Strategist and the Risk Reviewer have to do with a stop-loss
/// (SLX-002).
fn part_in_stop_losses(role: Role) -> &'static str {
    match role {
        Role::RiskReviewer => {
            "The stop-losses that the model approved as Risk Reviewer: that of each position \
             whose opening it approved, unless the stop-loss was moved later, and each that it \
             approved the last move of."
        }
        _ => {
            "The stop-losses that the model set as Strategist: that of each position that it \
             proposed, unless the stop-loss was moved later, and each that it moved last."
        }
    }
}

/// The report of the stop-losses, for the Strategist and for the Risk
/// Reviewer: each role that there is anything to tell of (SLX-003 to
/// SLX-009).
fn stop_loss_sections(
    report: &stop_losses::report::Report,
    min_sample: NonZeroU32,
) -> Vec<Section> {
    let row = |line: &stop_losses::report::Line, counted: u64, cells: Vec<Cell>| {
        let (model, provider) = named(&line.subject);
        ToldRow {
            model,
            provider,
            of: "",
            counted,
            cells,
        }
    };
    let stopped = |line: &stop_losses::report::Line| {
        line.stopped_unmoved.share.part + line.stopped_moved.share.part
    };
    stop_losses::report::ROLES
        .into_iter()
        .filter_map(|role| {
            let lines: Vec<_> = report
                .lines
                .iter()
                .filter(|line| line.role == role)
                .collect();
            if lines.is_empty() {
                return None;
            }
            let mut tables = vec![Told {
                heading: None,
                hypothetical: false,
                by: "",
                counts: "Stop-losses set",
                columns: STOP_LOSSES.to_vec(),
                rows: lines
                    .iter()
                    .map(|line| row(line, line.set, stop_loss_cells(line, min_sample)))
                    .collect(),
            }];
            // A table for each of the rest that a model has anything of.
            let mut further =
                |heading, hypothetical, counts, columns: &[&'static str], rows: Vec<ToldRow>| {
                    if !rows.is_empty() {
                        tables.push(Told {
                            heading: Some(heading),
                            hypothetical,
                            by: "",
                            counts,
                            columns: columns.to_vec(),
                            rows,
                        });
                    }
                };
            let of =
                |counted: fn(&stop_losses::report::Line) -> u64,
                 cells: &dyn Fn(&stop_losses::report::Line) -> Vec<Cell>| {
                    lines
                        .iter()
                        .filter(|line| counted(line) > 0)
                        .map(|line| row(line, counted(line), cells(line)))
                        .collect::<Vec<_>>()
                };
            further(
                ("stopped", "After a stop-loss closed the position"),
                false,
                "Closed by stop-loss",
                &AFTER_STOP,
                of(stopped, &|line| {
                    after_stop_cells(&line.after_stop, min_sample)
                }),
            );
            further(
                ("cut", "Closed at a loss by a decision"),
                false,
                "Closes",
                &CUT,
                of(|line| line.cut.closes, &|line| {
                    cut_cells(&line.cut, min_sample)
                }),
            );
            further(
                ("moved", "Stop-losses that were moved"),
                true,
                "Moved",
                &MOVED,
                of(|line| line.moved, &|line| moved_cells(line, min_sample)),
            );
            further(
                ("unrated", "Left out of the rates"),
                false,
                "Positions",
                &UNRATED,
                of(|line| line.unrated.all(), &|line| {
                    let unrated = line.unrated;
                    [unrated.by_user, unrated.external, unrated.safeguard]
                        .map(|count| Cell::of(count.to_string()))
                        .into()
                }),
            );
            Some(Section {
                role,
                hint: part_in_stop_losses(role),
                tables,
            })
        })
        .collect()
}

/// What the Strategist and the Risk Reviewer are measured by on their
/// take-profits (TPX-003, TPX-005, TPX-006).
const TAKE_PROFITS: [&str; 7] = [
    "Median distance",
    "Moved",
    "Closed by take-profit",
    "Average result",
    "Planned reward-to-risk",
    "Too far",
    "Kept of the best move",
];

/// What the price did after a take-profit closed a position (TPX-004).
const AFTER_TAKE: [&str; 2] = ["Further move", "Too near"];

/// What the positions that a decision closed in profit are measured by
/// (TPX-008).
const EARLY: [&str; 4] = [
    "Average result",
    "Take-profit first",
    "Stop-loss first",
    "Neither first",
];

/// What the comparison tells of the take-profits of a provider after
/// [`TAKE_PROFITS`] (TPX-010).
const TAKES_COMPARED: [&str; 6] = [
    "Closed by take-profit: further move",
    "Closed by take-profit: too near",
    "Closed early in profit",
    "Closed early in profit: average result",
    "Moved: actual result",
    "Moved: hypothetical unmoved result",
];

/// A distance in R that lies one way, with how many positions it is of: a
/// planned reward-to-risk ratio, or how far the price went on.
fn in_r(distance: Option<entries::report::Measure>, min_sample: NonZeroU32) -> Cell {
    match distance {
        Some(distance) => Cell {
            sample: Some(counted(distance.of, "position")),
            unreliable: !distance.is_reliable(min_sample),
            ..Cell::of(format!("{}R", to_places(distance.value, 2)))
        },
        None => Cell::none(),
    }
}

/// What a line of the take-profits tells under [`TAKE_PROFITS`].
fn take_profit_cells(line: &take_profits::report::Line, min_sample: NonZeroU32) -> Vec<Cell> {
    let positions = |count| counted(count, "position");
    vec![
        // TPX-001: with the planned reward-to-risk ratio under it.
        distance(
            line.distance_percent,
            line.planned_r,
            false,
            positions,
            min_sample,
        ),
        Cell::of(line.moved.to_string()),
        rate(line.taken, min_sample),
        average_r(line.result_r, min_sample),
        in_r(line.planned_of_closed_r, min_sample),
        rate(line.too_far, min_sample),
        median_share(line.kept, min_sample),
    ]
}

/// What it tells under [`AFTER_TAKE`].
fn after_take_cells(after: &take_profits::report::AfterTake, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        in_r(after.further_r, min_sample),
        rate(after.too_near, min_sample),
    ]
}

/// What it tells under [`EARLY`].
fn early_cells(early: &take_profits::report::Early, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        average_r(early.result_r, min_sample),
        rate(early.take_profit_first, min_sample),
        rate_of_two(early.stop_loss_first, early.ambiguous, min_sample),
        rate(early.neither_first, min_sample),
    ]
}

/// What it tells under [`MOVED`].
fn moved_take_cells(line: &take_profits::report::Line, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        average_r(line.moved_actual_r, min_sample),
        average_r(line.moved_unmoved_r, min_sample),
    ]
}

/// What the Strategist and the Risk Reviewer have to do with a take-profit
/// (TPX-002).
fn part_in_take_profits(role: Role) -> &'static str {
    match role {
        Role::RiskReviewer => {
            "The take-profits that the model approved as Risk Reviewer: that of each position \
             whose opening it approved, unless the take-profit was moved later, and each that \
             it approved the last move of."
        }
        _ => {
            "The take-profits that the model set as Strategist: that of each position that it \
             proposed, unless the take-profit was moved later, and each that it moved last."
        }
    }
}

/// The report of the take-profits, for the Strategist and for the Risk
/// Reviewer: each role that there is anything to tell of (TPX-003 to
/// TPX-009).
fn take_profit_sections(
    report: &[take_profits::report::Line],
    min_sample: NonZeroU32,
) -> Vec<Section> {
    type Line = take_profits::report::Line;
    let row = |line: &Line, counted: u64, cells: Vec<Cell>| {
        let (model, provider) = named(&line.subject);
        ToldRow {
            model,
            provider,
            of: "",
            counted,
            cells,
        }
    };
    take_profits::report::ROLES
        .into_iter()
        .filter_map(|role| {
            let lines: Vec<_> = report.iter().filter(|line| line.role == role).collect();
            if lines.is_empty() {
                return None;
            }
            let mut tables = vec![Told {
                heading: None,
                hypothetical: false,
                by: "",
                counts: "Take-profits set",
                columns: TAKE_PROFITS.to_vec(),
                rows: lines
                    .iter()
                    .map(|line| row(line, line.set, take_profit_cells(line, min_sample)))
                    .collect(),
            }];
            // A table for each of the rest that a model has anything of.
            let mut further =
                |heading, hypothetical, counts, columns: &[&'static str], rows: Vec<ToldRow>| {
                    if !rows.is_empty() {
                        tables.push(Told {
                            heading: Some(heading),
                            hypothetical,
                            by: "",
                            counts,
                            columns: columns.to_vec(),
                            rows,
                        });
                    }
                };
            let of = |counted: fn(&Line) -> u64, cells: &dyn Fn(&Line) -> Vec<Cell>| {
                lines
                    .iter()
                    .filter(|line| counted(line) > 0)
                    .map(|line| row(line, counted(line), cells(line)))
                    .collect::<Vec<_>>()
            };
            further(
                ("taken", "After a take-profit closed the position"),
                false,
                "Closed by take-profit",
                &AFTER_TAKE,
                of(|line| line.taken.part, &|line| {
                    after_take_cells(&line.after_take, min_sample)
                }),
            );
            further(
                ("early", "Closed in profit by a decision"),
                false,
                "Closes",
                &EARLY,
                of(|line| line.early.closes, &|line| {
                    early_cells(&line.early, min_sample)
                }),
            );
            further(
                ("moved", "Take-profits that were moved"),
                true,
                "Moved",
                &MOVED,
                of(|line| line.moved, &|line| {
                    moved_take_cells(line, min_sample)
                }),
            );
            further(
                ("unrated", "Left out of the rates"),
                false,
                "Positions",
                &UNRATED,
                of(|line| line.unrated.all(), &|line| {
                    let unrated = line.unrated;
                    [unrated.by_user, unrated.external, unrated.safeguard]
                        .map(|count| Cell::of(count.to_string()))
                        .into()
                }),
            );
            Some(Section {
                role,
                hint: part_in_take_profits(role),
                tables,
            })
        })
        .collect()
}

/// What a set of actions was scored as (ACX-004, ACX-005).
const SCORED: [&str; 3] = ["Correct", "Incorrect", "Neither"];

/// What the Strategist is measured by on its actions after [`SCORED`]
/// (ACX-006, ACX-009).
const ACTED: [&str; 3] = ["Carried out", "Did not fit", "Closed early"];

/// What the proposals of one action are measured by (ACX-006).
const BY_ACTION: [&str; 7] = [
    "Of its decisions",
    "Carried out: correct",
    "Carried out: incorrect",
    "Carried out: neither",
    "Not carried out: correct",
    "Not carried out: incorrect",
    "Not carried out: neither",
];

/// What the proposals that were not carried out for one cause are measured
/// by (ACX-006).
const NOT_CARRIED_OUT: [&str; 1] = ["Of the proposals"];

/// What the holds of a Strategist are measured by (ACX-007).
const HELD: [&str; 4] = [
    "Missed a move",
    "Distance missed",
    "Held further",
    "Gave back",
];

/// What the decisions against the Strategist's own stance are measured by
/// (ACX-008).
const AGAINST: [&str; 4] = ["Of the decisions", "Correct", "Incorrect", "Neither"];

/// The verdicts of a Risk Reviewer (ACX-010).
const VERDICTS: [&str; 3] = ["Approved", "Approved with reduced risk", "Rejected"];

/// What the approvals with reduced risk are measured by (ACX-010). The
/// second did not occur.
const REDUCED: [&str; 2] = [
    "Median reduction",
    "Hypothetical result of the removed part",
];

/// What the comparison tells of a Strategist on its actions (ACX-014).
const ACTIONS_PROPOSED: [&str; 14] = [
    "Valid proposals",
    "Correct",
    "Incorrect",
    "Neither",
    "Carried out",
    "Missed a move",
    "Gave back",
    "Saw a setup, stayed out",
    "Opened against its stance",
    "Held against its stance",
    "Closed early",
    "Reference, never holding: correct",
    "Reference, always long: correct",
    "Reference, always short: correct",
];

/// What it tells of a Risk Reviewer.
const ACTIONS_REVIEWED: [&str; 8] = [
    "Proposals reviewed",
    "Approved",
    "Approved with reduced risk",
    "Rejected",
    "Approved: correct",
    "Approved with reduced risk: correct",
    "Rejected: correct",
    "Median reduction",
];

/// What it tells of an analyst, for each way that its stance stood to the
/// actions (ACX-011).
const ACTIONS_BY_STANCE: [&str; 6] = [
    "Agreed: correct",
    "Agreed: incorrect",
    "Opposed: correct",
    "Opposed: incorrect",
    "Neutral: correct",
    "Neutral: incorrect",
];

/// What `scores` tell under [`SCORED`]. An action that one candle did not
/// tell of counts as incorrect, and says so (ENX-003).
fn scored_cells(scores: &Scores, min_sample: NonZeroU32) -> Vec<Cell> {
    vec![
        rate(scores.correct, min_sample),
        rate_of_two(scores.incorrect, scores.ambiguous, min_sample),
        rate(scores.neutral, min_sample),
    ]
}

/// The positions that a proposal to close closed early, with what they
/// came to on average under it (ACX-009).
fn closed_early(line: &actions::report::Line, min_sample: NonZeroU32) -> Cell {
    let result = line.closed_early_r.map(|result| Shown {
        text: format!("{} on average", in_risk_units(result.value)),
        tone: tone(result.value.round_dp(2)),
    });
    Cell {
        others: result.into_iter().collect(),
        ..rate(line.closed_early, min_sample)
    }
}

/// How far the price went the way of a move that a hold missed, as a
/// median: in percent of the price at the decision, with the same as a
/// multiple of the volatility measure under it (ACX-007).
fn missed_distance(line: &actions::report::Line, min_sample: NonZeroU32) -> Cell {
    let Some(percent) = line.missed_percent else {
        return Cell::none();
    };
    let ranges = line.missed_volatility.map(|ranges| {
        let told = format!("{} × ATR", to_places(ranges.value, 2));
        // Fewer have a volatility measure than have a price.
        match ranges.of == percent.of {
            true => told,
            false => format!("{told} ({})", counted(ranges.of, "hold")),
        }
    });
    Cell {
        others: ranges.into_iter().map(Shown::from).collect(),
        sample: Some(counted(percent.of, "hold")),
        unreliable: !percent.is_reliable(min_sample),
        ..Cell::of(format!("{}%", to_places(percent.value, 2)))
    }
}

/// How far the price went in favor of a position after a decision to hold
/// it, as a median in R: below 0 where it went against it (ACX-007).
fn held_further(held: Option<entries::report::Measure>, min_sample: NonZeroU32) -> Cell {
    match held {
        Some(held) => Cell {
            sample: Some(counted(held.of, "hold")),
            unreliable: !held.is_reliable(min_sample),
            ..Cell::of(Shown {
                text: in_risk_units(held.value),
                tone: tone(held.value.round_dp(2)),
            })
        },
        None => Cell::none(),
    }
}

/// How much of the proposed risk a Risk Reviewer took off, as a median in
/// percent (ACX-010).
fn reduction(share: Option<entries::report::Measure>, min_sample: NonZeroU32) -> Cell {
    match share {
        Some(share) => Cell {
            sample: Some(counted(share.of, "proposal")),
            unreliable: !share.is_reliable(min_sample),
            ..Cell::of(format!("{}%", to_places(share.value, 0)))
        },
        None => Cell::none(),
    }
}

/// The holds that missed a move, of those with no position that are scored
/// (ACX-007).
fn missed_a_move(line: &actions::report::Line, min_sample: NonZeroU32) -> Cell {
    let scores = line.kind(Kind::HoldWithout).scores();
    rate_of_two(scores.incorrect, scores.ambiguous, min_sample)
}

/// What a role has to do with an action.
fn part_in_actions(role: Role) -> &'static str {
    match role {
        Role::Strategist => {
            "The actions that the model proposed as Strategist, whether or not they were \
             carried out, and which way the price went first afterwards."
        }
        Role::RiskReviewer => {
            "The proposals other than hold that the model gave its verdict on as Risk Reviewer, \
             and which way the price went first after them."
        }
        _ => {
            "The proposed actions that leave the agent long or short after the model gave its \
             stance in this role, apart by how that stance stood to that direction."
        }
    }
}

/// The tables of the Strategist in the report of the actions (ACX-006 to
/// ACX-009, ACX-012).
fn strategist_tables(lines: &[&actions::report::Line], min_sample: NonZeroU32) -> Vec<Told> {
    type Line = actions::report::Line;
    let row = |line: &Line, of: &'static str, counted: u64, cells: Vec<Cell>| {
        let (model, provider) = named(&line.subject);
        ToldRow {
            model,
            provider,
            of,
            counted,
            cells,
        }
    };
    let mut columns = SCORED.to_vec();
    columns.extend(ACTED);
    let mut tables = vec![Told {
        heading: None,
        hypothetical: false,
        by: "",
        counts: "Decisions",
        columns,
        rows: lines
            .iter()
            .map(|line| {
                let mut cells = scored_cells(&line.scores, min_sample);
                cells[0] = drawn(line.scores.correct, line.subject.provider(), min_sample);
                cells.push(rate(line.carried_out, min_sample));
                cells.push(Cell::of(line.unfit.to_string()));
                cells.push(closed_early(line, min_sample));
                row(line, "", line.decisions, cells)
            })
            .collect(),
    }];
    // A table for each of the rest that a model has anything of.
    let mut further = |heading, by, counts, columns: &[&'static str], rows: Vec<ToldRow>| {
        if !rows.is_empty() {
            tables.push(Told {
                heading: Some(heading),
                hypothetical: false,
                by,
                counts,
                columns: columns.to_vec(),
                rows,
            });
        }
    };

    // ACX-006: each action, by the situation that it was proposed in.
    let by_action = lines.iter().flat_map(|line| {
        let proposed = line.kinds.iter().filter(|of| of.share.part > 0);
        proposed.map(|of| {
            let mut cells = vec![rate(of.share, min_sample)];
            cells.extend(scored_cells(&of.carried_out, min_sample));
            cells.extend(scored_cells(&of.not_carried_out, min_sample));
            row(line, of.kind.name(), of.share.part, cells)
        })
    });
    further(
        ("actions", "By action"),
        "Action",
        "Proposals",
        &BY_ACTION,
        by_action.collect(),
    );
    let by_cause = lines.iter().flat_map(|line| {
        line.not_carried_out.iter().map(|(cause, share)| {
            let cells = vec![rate(*share, min_sample)];
            row(line, cause.name(), share.part, cells)
        })
    });
    further(
        ("causes", "Proposals that were not carried out"),
        "Cause",
        "Proposals",
        &NOT_CARRIED_OUT,
        by_cause.collect(),
    );

    // ACX-007.
    let holds = |line: &Line| {
        line.kind(Kind::HoldWithout).share.part + line.kind(Kind::HoldWith).share.part
    };
    let held = lines.iter().filter(|line| holds(line) > 0).map(|line| {
        let cells = vec![
            missed_a_move(line, min_sample),
            missed_distance(line, min_sample),
            held_further(line.held_r, min_sample),
            rate(line.gave_back, min_sample),
        ];
        row(line, "", holds(line), cells)
    });
    further(("holds", "Holds"), "", "Holds", &HELD, held.collect());

    // ACX-008.
    let against = lines.iter().flat_map(|line| {
        let contrary = line.against.iter().filter(|of| of.share.part > 0);
        contrary.map(|of| {
            let mut cells = vec![rate(of.share, min_sample)];
            cells.extend(scored_cells(&of.scores, min_sample));
            row(line, of.contrary.name(), of.share.part, cells)
        })
    });
    further(
        ("against", "Against its own stance"),
        "Decision",
        "Decisions",
        &AGAINST,
        against.collect(),
    );

    // ACX-012: the model, and under it what each fixed behavior would have
    // been scored as on the same decisions.
    let references = lines
        .iter()
        .filter(|line| line.scores.scored() > 0)
        .flat_map(|line| {
            let own = row(
                line,
                "The model",
                line.scores.scored(),
                scored_cells(&line.scores, min_sample),
            );
            let fixed = line.references.iter();
            let fixed = fixed.filter(|(_, scores)| scores.scored() > 0);
            let fixed = fixed.map(|(reference, scores)| {
                row(
                    line,
                    reference.name(),
                    scores.scored(),
                    scored_cells(scores, min_sample),
                )
            });
            std::iter::once(own).chain(fixed).collect::<Vec<_>>()
        });
    further(
        ("references", "Beside fixed behaviors"),
        "Behavior",
        "Scored decisions",
        &SCORED,
        references.collect(),
    );
    tables
}

/// The tables of the Risk Reviewer in the report of the actions (ACX-010).
/// `decisions` and `entered` are the reports that tell what the proposals
/// to open that it rejected would have come to (DXP-004, ENX-008).
fn review_tables(
    lines: &[&ReviewLine],
    decisions: &[Line],
    entered: &entries::report::Report,
    min_sample: NonZeroU32,
) -> Vec<Told> {
    let row = |line: &ReviewLine, of: &'static str, counted: u64, cells: Vec<Cell>| {
        let (model, provider) = named(&line.subject);
        ToldRow {
            model,
            provider,
            of,
            counted,
            cells,
        }
    };
    let verdicts = |of: &actions::report::Reviewed| {
        vec![
            rate(of.approved, min_sample),
            rate(of.reduced, min_sample),
            rate(of.rejected, min_sample),
        ]
    };
    let mut tables = vec![Told {
        heading: None,
        hypothetical: false,
        by: "",
        counts: "Reviewed",
        columns: VERDICTS.to_vec(),
        rows: lines
            .iter()
            .map(|line| row(line, "", line.reviewed, verdicts(&line.verdicts)))
            .collect(),
    }];
    let mut further =
        |heading, hypothetical, by, counts, columns: Vec<&'static str>, rows: Vec<ToldRow>| {
            if !rows.is_empty() {
                tables.push(Told {
                    heading: Some(heading),
                    hypothetical,
                    by,
                    counts,
                    columns,
                    rows,
                });
            }
        };

    let by_action = lines.iter().flat_map(|line| {
        let reviewed = line.by_action.iter().filter(|of| of.approved.of > 0);
        reviewed.map(|of| row(line, of.action.name(), of.approved.of, verdicts(of)))
    });
    further(
        ("actions", "By action"),
        false,
        "Action",
        "Reviewed",
        VERDICTS.to_vec(),
        by_action.collect(),
    );
    let given = |line: &ReviewLine, verdict: Verdict| match verdict {
        Verdict::Approve => line.verdicts.approved.part,
        Verdict::ApproveReduced => line.verdicts.reduced.part,
        Verdict::Reject => line.verdicts.rejected.part,
    };
    let by_verdict = lines.iter().flat_map(|line| {
        let with_any = line.by_verdict.iter();
        let with_any = with_any.filter(|(verdict, _)| given(line, *verdict) > 0);
        with_any.map(|(verdict, scores)| {
            let cells = scored_cells(scores, min_sample);
            row(line, verdict.name(), given(line, *verdict), cells)
        })
    });
    further(
        ("verdicts", "By verdict"),
        false,
        "Verdict",
        "Proposals",
        SCORED.to_vec(),
        by_verdict.collect(),
    );
    let reduced = lines
        .iter()
        .filter(|line| given(line, Verdict::ApproveReduced) > 0)
        .map(|line| {
            let cells = vec![
                reduction(line.reduction_percent, min_sample),
                average_r(line.removed_r, min_sample),
            ];
            row(line, "", given(line, Verdict::ApproveReduced), cells)
        });
    further(
        ("reduced", "Approved with reduced risk"),
        true,
        "",
        "Proposals",
        REDUCED.to_vec(),
        reduced.collect(),
    );

    // The proposals to open that it rejected, beside what they would have
    // come to: as the Decisions and the Entries reports tell it.
    let mut columns = SCORED.to_vec();
    columns.extend(REJECTED);
    columns.extend(&UNOPENED[1..]);
    let rejected = lines
        .iter()
        .filter(|line| line.opens_rejected() > 0)
        .map(|line| {
            let decided = decisions
                .iter()
                .find(|other| other.role == line.role && other.subject == line.subject);
            let proposed = entered
                .lines
                .iter()
                .find(|other| other.role == line.role && other.subject == line.subject);
            let unopened = proposed.and_then(|other| other.unopened_for(Cause::Rejected));
            let mut cells = scored_cells(&line.rejected_opens, min_sample);
            cells.extend(match decided {
                Some(decided) => vec![
                    rate(decided.rejected_lost, min_sample),
                    rate(decided.rejected_won, min_sample),
                ],
                None => REJECTED.iter().map(|_| Cell::none()).collect(),
            });
            cells.extend(match unopened {
                Some(unopened) => self::unopened(unopened, min_sample).split_off(1),
                None => UNOPENED[1..].iter().map(|_| Cell::none()).collect(),
            });
            row(line, "", line.opens_rejected(), cells)
        });
    further(
        ("rejected", "Rejected proposals to open"),
        true,
        "",
        "Rejected",
        columns,
        rejected.collect(),
    );
    tables
}

/// The table of an analyst role in the report of the actions (ACX-011): a
/// row for each way that the stance of a model stood to the actions that it
/// has any of that are scored. None where there is no such action.
fn stance_table(lines: &[&actions::report::AnalystLine], min_sample: NonZeroU32) -> Option<Told> {
    let rows: Vec<ToldRow> = lines
        .iter()
        .flat_map(|line| {
            let stood = line.by_stance.iter();
            stood
                .filter(|(_, scores)| scores.scored() > 0)
                .map(|(agreement, scores)| {
                    let (model, provider) = named(&line.subject);
                    ToldRow {
                        model,
                        provider,
                        of: agreement.name(),
                        counted: scores.scored(),
                        cells: scored_cells(scores, min_sample),
                    }
                })
        })
        .collect();
    (!rows.is_empty()).then(|| Told {
        heading: None,
        hypothetical: false,
        by: "Stance at the decision",
        counts: "Scored actions",
        columns: SCORED.to_vec(),
        rows,
    })
}

/// Which of the prices that go with an action the report of the actions
/// shows (ACX-009): those of the actions and of the situations that it is
/// narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Priced {
    /// With a proposal to open: what became of the entries.
    opens: bool,
    /// With a close: what the positions that a decision closed came to.
    closes: bool,
    /// With an adjustment: what the positions whose levels were moved came
    /// to.
    adjustments: bool,
}

impl Priced {
    fn of(action: Option<Action>, situation: Option<Situation>) -> Self {
        let proposed = |one: Action| action.is_none_or(|action| action == one);
        let holds = situation != Some(Situation::NoPosition);
        Self {
            opens: matches!(action, None | Some(Action::OpenLong | Action::OpenShort))
                && matches!(situation, None | Some(Situation::NoPosition)),
            closes: proposed(Action::Close) && holds,
            adjustments: proposed(Action::Adjust) && holds,
        }
    }

    /// The direction of the entries that go with `action`, where it names
    /// one.
    fn opened(action: Option<Action>) -> Option<Direction> {
        match action {
            Some(Action::OpenLong) => Some(Direction::Long),
            Some(Action::OpenShort) => Some(Direction::Short),
            Some(Action::Close | Action::Adjust | Action::Hold) | None => None,
        }
    }
}

/// What the report of the actions is made of: the actions, and the reports
/// that judge the prices that go with them, which are not measured a second
/// time (ACX-009, ACX-010).
struct Acted {
    actions: actions::report::Report,
    /// DXP-004.
    decisions: Vec<Line>,
    /// ENX-007, ENX-008.
    entered: entries::report::Report,
    /// SLX-006, SLX-007.
    stops: stop_losses::report::Report,
    /// TPX-007, TPX-008.
    takes: Vec<take_profits::report::Line>,
    priced: Priced,
}

/// The tables that show the prices that go with the actions of `role`, for
/// the models that `acted` in it (ACX-009): as the reports of the entries,
/// of the stop-losses and of the take-profits tell them.
fn priced_tables(
    role: Role,
    acted: &dyn Fn(&report::Subject) -> bool,
    report: &Acted,
    min_sample: NonZeroU32,
) -> Vec<Told> {
    let mut tables = Vec::new();
    if report.priced.opens {
        let entered = report.entered.lines.iter();
        let lines: Vec<_> = entered
            .filter(|line| line.role == role && acted(&line.subject))
            .collect();
        if !lines.is_empty() {
            let headings = [
                ("open", "With a proposal to open"),
                ("unopened", "Proposals to open that opened no position"),
            ];
            let told = proposed_tables(&lines, min_sample);
            tables.extend(told.into_iter().zip(headings).map(|(table, heading)| Told {
                heading: Some(heading),
                ..table
            }));
        }
    }
    let stops: Vec<_> = report
        .stops
        .lines
        .iter()
        .filter(|line| line.role == role && acted(&line.subject))
        .collect();
    let takes: Vec<_> = report
        .takes
        .iter()
        .filter(|line| line.role == role && acted(&line.subject))
        .collect();
    let row = |subject: &report::Subject, counted: u64, cells: Vec<Cell>| {
        let (model, provider) = named(subject);
        ToldRow {
            model,
            provider,
            of: "",
            counted,
            cells,
        }
    };
    let mut further =
        |heading, hypothetical, counts, columns: &[&'static str], rows: Vec<ToldRow>| {
            if !rows.is_empty() {
                tables.push(Told {
                    heading: Some(heading),
                    hypothetical,
                    by: "",
                    counts,
                    columns: columns.to_vec(),
                    rows,
                });
            }
        };
    if report.priced.closes {
        let at_a_loss = stops.iter().filter(|line| line.cut.closes > 0);
        let at_a_loss = at_a_loss.map(|line| {
            let cells = cut_cells(&line.cut, min_sample);
            row(&line.subject, line.cut.closes, cells)
        });
        further(
            ("cut", "With a close: closed at a loss"),
            false,
            "Closes",
            &CUT,
            at_a_loss.collect(),
        );
        let in_profit = takes.iter().filter(|line| line.early.closes > 0);
        let in_profit = in_profit.map(|line| {
            let cells = early_cells(&line.early, min_sample);
            row(&line.subject, line.early.closes, cells)
        });
        further(
            ("early", "With a close: closed in profit"),
            false,
            "Closes",
            &EARLY,
            in_profit.collect(),
        );
    }
    if report.priced.adjustments {
        let moved = stops.iter().filter(|line| line.moved > 0);
        let moved = moved.map(|line| {
            let cells = moved_cells(line, min_sample);
            row(&line.subject, line.moved, cells)
        });
        further(
            (
                "stops-moved",
                "With an adjustment: stop-losses that were moved",
            ),
            true,
            "Moved",
            &MOVED,
            moved.collect(),
        );
        let moved = takes.iter().filter(|line| line.moved > 0);
        let moved = moved.map(|line| {
            let cells = moved_take_cells(line, min_sample);
            row(&line.subject, line.moved, cells)
        });
        further(
            (
                "takes-moved",
                "With an adjustment: take-profits that were moved",
            ),
            true,
            "Moved",
            &MOVED,
            moved.collect(),
        );
    }
    tables
}

/// The report of the actions, role by role in the order a decision consults
/// them: each role that there is anything to tell of (ACX-006 to ACX-012).
fn action_sections(report: &Acted, min_sample: NonZeroU32) -> Vec<Section> {
    let acted = &report.actions;
    Role::ALL
        .into_iter()
        .filter_map(|role| {
            let mut tables = Vec::new();
            match role {
                Role::Strategist => {
                    let lines: Vec<_> = acted.lines.iter().collect();
                    if !lines.is_empty() {
                        tables.extend(strategist_tables(&lines, min_sample));
                        let known = |subject: &report::Subject| {
                            lines.iter().any(|line| line.subject == *subject)
                        };
                        tables.extend(priced_tables(role, &known, report, min_sample));
                    }
                }
                Role::RiskReviewer => {
                    let lines: Vec<_> = acted.reviews.iter().collect();
                    if !lines.is_empty() {
                        let (decisions, entered) = (&report.decisions, &report.entered);
                        tables.extend(review_tables(&lines, decisions, entered, min_sample));
                        let known = |subject: &report::Subject| {
                            lines.iter().any(|line| line.subject == *subject)
                        };
                        tables.extend(priced_tables(role, &known, report, min_sample));
                    }
                }
                Role::MarketAnalyst | Role::SentimentNewsAnalyst => {
                    let analysts = acted.analysts.iter();
                    let lines: Vec<_> = analysts.filter(|line| line.role == role).collect();
                    tables.extend(stance_table(&lines, min_sample));
                }
            }
            (!tables.is_empty()).then(|| Section {
                role,
                hint: part_in_actions(role),
                tables,
            })
        })
        .collect()
}

/// What is no provider's action, beside the report of the actions
/// (ACX-002, ACX-013). None where every cycle had a valid proposal and no
/// position was closed by anything but a decision.
fn apart(uncounted: &actions::report::Uncounted) -> Option<Apart> {
    let carried = |counted: Vec<(&'static str, u64)>| {
        (!counted.is_empty()).then(|| Carried {
            columns: counted.iter().map(|(name, _)| *name).collect(),
            cells: counted
                .iter()
                .map(|(_, count)| Cell::of(count.to_string()))
                .collect(),
        })
    };
    let unproposed = uncounted.no_proposal.iter();
    let unproposed = carried(
        unproposed
            .map(|(cause, count)| (cause.name(), *count))
            .collect(),
    );
    let closed = uncounted.closed.iter();
    let closed = carried(
        closed
            .map(|(reason, count)| (reason.name(), *count))
            .collect(),
    );
    (unproposed.is_some() || closed.is_some()).then_some(Apart {
        cycles: uncounted.cycles,
        unproposed,
        closed,
    })
}

/// How the stop-loss orders were carried out (SLX-008). None where no
/// stop-loss order was filled and no position was closed for lack of one.
fn carried(execution: &stop_losses::report::Execution, min_sample: NonZeroU32) -> Option<Carried> {
    let slippage = (execution.slippage_percent, execution.slippage_r);
    let orders = |count: u64| counted(count, "stop-loss order");
    let any = slippage.0.is_some() || execution.safeguard > 0;
    any.then(|| Carried {
        columns: EXECUTION.to_vec(),
        cells: vec![
            distance(slippage.0, slippage.1, true, orders, min_sample),
            Cell::of(execution.safeguard.to_string()),
        ],
    })
}

/// The four providers side by side in each role that one of them held
/// (TXP-006, ENX-012, SLX-010, TPX-010, ACX-014): on their decisions, on
/// their actions, on their trades, on their entries, on their stop-losses
/// and on their take-profits. `decisions`, `trades`, `entered`, `stops`,
/// `takes` and `acted` are the six reports by provider.
fn compared(
    decisions: &[Line],
    trades: &[trading::Line],
    entered: &entries::report::Report,
    stops: &stop_losses::report::Report,
    takes: &[take_profits::report::Line],
    acted: &actions::report::Report,
    min_sample: NonZeroU32,
) -> Vec<Compared> {
    Role::ALL
        .into_iter()
        .filter_map(|role| {
            let decided = |provider: ProviderId| {
                decisions
                    .iter()
                    .find(|line| line.role == role && line.subject.provider() == provider)
            };
            let traded_by = |provider: ProviderId| {
                trades
                    .iter()
                    .find(|line| line.role == role && line.subject.provider() == provider)
            };
            let proposed_by = |provider: ProviderId| {
                let of_it = |line: &&entries::report::Line| {
                    line.role == role && line.subject.provider() == provider
                };
                entered.lines.iter().find(of_it)
            };
            let stood_by = |provider: ProviderId| {
                let of_it =
                    |line: &&AnalystLine| line.role == role && line.subject.provider() == provider;
                entered.analysts.iter().find(of_it)
            };
            let stopped_by = |provider: ProviderId| {
                let of_it = |line: &&stop_losses::report::Line| {
                    line.role == role && line.subject.provider() == provider
                };
                stops.lines.iter().find(of_it)
            };
            let taken_by = |provider: ProviderId| {
                let of_it = |line: &&take_profits::report::Line| {
                    line.role == role && line.subject.provider() == provider
                };
                takes.iter().find(of_it)
            };
            let acted_by = |provider: ProviderId| {
                let of_it = |line: &&actions::report::Line| {
                    line.role == role && line.subject.provider() == provider
                };
                acted.lines.iter().find(of_it)
            };
            let reviewed_by = |provider: ProviderId| {
                let of_it =
                    |line: &&ReviewLine| line.role == role && line.subject.provider() == provider;
                acted.reviews.iter().find(of_it)
            };
            let stance_of = |provider: ProviderId| {
                let of_it = |line: &&actions::report::AnalystLine| {
                    line.role == role && line.subject.provider() == provider
                };
                acted.analysts.iter().find(of_it)
            };
            let held = |provider: &ProviderId| {
                decided(*provider).is_some()
                    || acted_by(*provider).is_some()
                    || reviewed_by(*provider).is_some()
                    || stance_of(*provider).is_some()
                    || traded_by(*provider).is_some()
                    || proposed_by(*provider).is_some()
                    || stood_by(*provider).is_some()
                    || stopped_by(*provider).is_some()
                    || taken_by(*provider).is_some()
            };
            if !ProviderId::ALL.iter().any(held) {
                return None;
            }
            // The figures of each provider, and nothing where it has none.
            let mut decision_names = vec!["Decisions"];
            decision_names.extend(COLUMNS);
            if role == Role::RiskReviewer {
                decision_names.extend(REJECTED);
            }
            let mut trading_names = vec!["Trades"];
            trading_names.extend(TRADED);
            // ENX-012: the Strategist and the Risk Reviewer by what became
            // of their proposals, the analysts by how their stance stood to
            // the entries.
            let proposes = entries::summary::ROLES.contains(&role);
            // The causes for which a proposal of any of them opened no
            // position (ENX-008).
            let causes: Vec<Cause> = Cause::ALL
                .into_iter()
                .filter(|cause| {
                    let of_role = entered.lines.iter().filter(|line| line.role == role);
                    of_role
                        .into_iter()
                        .any(|line| line.unopened_for(*cause).is_some())
                })
                .collect();
            let entry_names = match proposes {
                true => {
                    let mut names = vec!["Proposals", OPENED];
                    names.extend(ENTERED);
                    names.extend(causes.iter().map(|cause| cause.name()));
                    names
                }
                false => BY_STANCE.to_vec(),
            };
            let of_decisions = |provider: ProviderId| match decided(provider) {
                Some(line) => {
                    let mut told = vec![Cell::of(line.decisions.to_string())];
                    told.extend(cells(line, min_sample));
                    told
                }
                None => decision_names.iter().map(|_| Cell::none()).collect(),
            };
            // ACX-014: the Strategist by what it proposed, the Risk
            // Reviewer by its verdicts, the analysts by how their stance
            // stood to the actions.
            let action_names: &[&'static str] = match role {
                Role::Strategist => &ACTIONS_PROPOSED,
                Role::RiskReviewer => &ACTIONS_REVIEWED,
                Role::MarketAnalyst | Role::SentimentNewsAnalyst => &ACTIONS_BY_STANCE,
            };
            let of_actions = |provider: ProviderId| {
                let told = match role {
                    Role::Strategist => acted_by(provider).map(|line| {
                        let mut told = vec![Cell::of(line.decisions.to_string())];
                        told.extend(scored_cells(&line.scores, min_sample));
                        told.push(rate(line.carried_out, min_sample));
                        told.push(missed_a_move(line, min_sample));
                        told.push(rate(line.gave_back, min_sample));
                        let against = line.against.iter();
                        told.extend(against.map(|of| rate(of.share, min_sample)));
                        told.push(closed_early(line, min_sample));
                        let references = line.references.iter();
                        told.extend(references.map(|(_, scores)| rate(scores.correct, min_sample)));
                        told
                    }),
                    Role::RiskReviewer => reviewed_by(provider).map(|line| {
                        let mut told = vec![
                            Cell::of(line.reviewed.to_string()),
                            rate(line.verdicts.approved, min_sample),
                            rate(line.verdicts.reduced, min_sample),
                            rate(line.verdicts.rejected, min_sample),
                        ];
                        let by_verdict = line.by_verdict.iter();
                        told.extend(by_verdict.map(|(_, scores)| rate(scores.correct, min_sample)));
                        told.push(reduction(line.reduction_percent, min_sample));
                        told
                    }),
                    Role::MarketAnalyst | Role::SentimentNewsAnalyst => {
                        stance_of(provider).map(|line| {
                            let stood = line.by_stance.iter();
                            let told = stood.flat_map(|(_, scores)| {
                                [
                                    rate(scores.correct, min_sample),
                                    rate_of_two(scores.incorrect, scores.ambiguous, min_sample),
                                ]
                            });
                            told.collect()
                        })
                    }
                };
                told.unwrap_or_else(|| action_names.iter().map(|_| Cell::none()).collect())
            };
            let of_trades = |provider: ProviderId| match traded_by(provider) {
                Some(line) => {
                    let mut told = vec![Cell::of(line.figures.trades.to_string())];
                    told.extend(traded(line, min_sample));
                    told
                }
                None => trading_names.iter().map(|_| Cell::none()).collect(),
            };
            let of_entries = |provider: ProviderId| {
                let told = match (proposed_by(provider), stood_by(provider)) {
                    (Some(line), _) if proposes => {
                        let mut told = vec![Cell::of(line.proposals.to_string())];
                        told.extend(proposed_cells(line, min_sample));
                        told.extend(causes.iter().map(|cause| {
                            line.unopened_for(*cause)
                                .map_or_else(Cell::none, |unopened| missed(unopened, min_sample))
                        }));
                        Some(told)
                    }
                    (_, Some(line)) if !proposes => {
                        let stood = line.by_stance.iter();
                        let told = stood.flat_map(|(_, figures)| {
                            [
                                Cell::of(figures.entries.to_string()),
                                rate(figures.favor_first, min_sample),
                                rate_of_two(figures.against_first, figures.ambiguous, min_sample),
                            ]
                        });
                        Some(told.collect())
                    }
                    _ => None,
                };
                told.unwrap_or_else(|| entry_names.iter().map(|_| Cell::none()).collect())
            };
            // SLX-010: of the two roles that a stop-loss counts for.
            let mut stop_names = vec!["Stop-losses set"];
            stop_names.extend(STOP_LOSSES);
            stop_names.extend(STOPS_COMPARED);
            let of_stops = |provider: ProviderId| match stopped_by(provider) {
                Some(line) => {
                    let mut told = vec![Cell::of(line.set.to_string())];
                    told.extend(stop_loss_cells(line, min_sample));
                    told.extend(after_stop_cells(&line.after_stop, min_sample));
                    told.push(Cell::of(line.cut.closes.to_string()));
                    told.push(average_r(line.cut.result_r, min_sample));
                    told.extend(moved_cells(line, min_sample));
                    told
                }
                None => stop_names.iter().map(|_| Cell::none()).collect(),
            };
            // TPX-010: of the same two roles.
            let mut take_names = vec!["Take-profits set"];
            take_names.extend(TAKE_PROFITS);
            take_names.extend(TAKES_COMPARED);
            let of_takes = |provider: ProviderId| match taken_by(provider) {
                Some(line) => {
                    let mut told = vec![Cell::of(line.set.to_string())];
                    told.extend(take_profit_cells(line, min_sample));
                    told.extend(after_take_cells(&line.after_take, min_sample));
                    told.push(Cell::of(line.early.closes.to_string()));
                    told.push(average_r(line.early.result_r, min_sample));
                    told.extend(moved_take_cells(line, min_sample));
                    told
                }
                None => take_names.iter().map(|_| Cell::none()).collect(),
            };
            let group = |title, slug, names: &[&'static str], columns: Vec<Vec<Cell>>| {
                // A column for each provider is turned into a row for each
                // measure.
                let mut columns: Vec<_> = columns.into_iter().map(Vec::into_iter).collect();
                let measures = names
                    .iter()
                    .map(|name| Measure {
                        name,
                        cells: columns.iter_mut().filter_map(Iterator::next).collect(),
                    })
                    .collect();
                Group {
                    title,
                    slug,
                    measures,
                }
            };
            let mut groups = vec![
                group(
                    "Decision experience",
                    "decisions",
                    &decision_names,
                    ProviderId::ALL.map(of_decisions).into(),
                ),
                group(
                    "Action experience",
                    "actions",
                    action_names,
                    ProviderId::ALL.map(of_actions).into(),
                ),
                group(
                    "Trading experience",
                    "trading",
                    &trading_names,
                    ProviderId::ALL.map(of_trades).into(),
                ),
                group(
                    "Entry experience",
                    "entries",
                    &entry_names,
                    ProviderId::ALL.map(of_entries).into(),
                ),
            ];
            if stop_losses::report::ROLES.contains(&role) {
                groups.push(group(
                    "Stop-loss experience",
                    "stop-losses",
                    &stop_names,
                    ProviderId::ALL.map(of_stops).into(),
                ));
                groups.push(group(
                    "Take-profit experience",
                    "take-profits",
                    &take_names,
                    ProviderId::ALL.map(of_takes).into(),
                ));
            }
            Some(Compared {
                role,
                providers: ProviderId::ALL.map(Service::from).to_vec(),
                groups,
            })
        })
        .collect()
}

/// What the form narrows the report `view` by, with what `chosen` holds
/// selected. `pairs` are the pairs that there is experience of.
fn selects(chosen: &Chosen, pairs: &[String], view: View) -> Vec<Select> {
    fn select<T: PartialEq>(
        name: &'static str,
        label: &'static str,
        all: &str,
        chosen: Option<&T>,
        options: impl IntoIterator<Item = (T, String, String)>,
    ) -> Select {
        let mut choices = vec![Choice {
            value: String::new(),
            label: all.to_owned(),
            selected: chosen.is_none(),
        }];
        choices.extend(options.into_iter().map(|(option, value, label)| Choice {
            value,
            label,
            selected: chosen == Some(&option),
        }));
        Select {
            name,
            label,
            options: choices,
        }
    }
    // SLX-002, TPX-002: a stop-loss and a take-profit count for two of the
    // roles.
    let roles = Role::ALL
        .into_iter()
        .filter(|role| view.tells_of(*role))
        .map(|role| (role, role.slug().to_owned(), role.to_string()));
    let all_roles = match view.of_two_roles() {
        true => "Both roles",
        false => "All roles",
    };
    let markets =
        MarketType::ALL.map(|market| (market, market.slug().to_owned(), market.to_string()));
    let timeframes =
        Timeframe::ALL.map(|timeframe| (timeframe, timeframe.to_string(), timeframe.to_string()));
    let pairs = pairs
        .iter()
        .map(|pair| (pair.clone(), pair.clone(), pair.clone()));
    let periods = PERIODS.map(|days| (days, days.to_string(), format!("Last {days} days")));
    let directions = [(Direction::Long, "Long"), (Direction::Short, "Short")]
        .map(|(direction, name)| (direction, direction.word().to_owned(), name.to_owned()));
    let entry_types =
        EntryType::ALL.map(|entry| (entry, entry.slug().to_owned(), entry.name().to_owned()));
    let mut selects = vec![
        select("role", "Role", all_roles, chosen.role.as_ref(), roles),
        select(
            "market",
            "Market",
            "Spot and Futures",
            chosen.market.as_ref(),
            markets,
        ),
        select(
            "timeframe",
            "Timeframe",
            "All timeframes",
            chosen.timeframe.as_ref(),
            timeframes,
        ),
        select("pair", "Pair", "All pairs", chosen.pair.as_ref(), pairs),
        select(
            "period",
            "Period",
            "All time",
            chosen.days.as_ref(),
            periods,
        ),
    ];
    // ENX-010, SLX-010, TPX-010.
    if view.tells_directions_apart() {
        selects.push(select(
            "direction",
            "Direction",
            "Long and short",
            chosen.direction.as_ref(),
            directions,
        ));
    }
    if view.tells_entry_types_apart() {
        selects.push(select(
            "entry",
            "Entry type",
            "Market and limit",
            chosen.entry.as_ref(),
            entry_types,
        ));
    }
    // ACX-014: in place of the two before.
    if view.tells_actions_apart() {
        let actions =
            Action::ALL.map(|action| (action, action.slug().to_owned(), action.name().to_owned()));
        let situations = Situation::ALL.map(|situation| {
            let name = situation.name().to_owned();
            (situation, situation.slug().to_owned(), name)
        });
        selects.push(select(
            "action",
            "Action",
            "All actions",
            chosen.action.as_ref(),
            actions,
        ));
        selects.push(select(
            "situation",
            "Situation",
            "With and without a position",
            chosen.situation.as_ref(),
            situations,
        ));
    }
    selects
}

/// What the page of the report `view` in `mode` holds before its figures.
fn head<'a>(
    agent: Option<(i64, &'a str)>,
    view: View,
    mode: Mode,
    chosen: &Chosen,
    pairs: &[String],
) -> Head<'a> {
    let base = match agent {
        Some((id, _)) => format!("/agents/{id}/experience"),
        None => "/experience".to_owned(),
    };
    let address = format!("{base}{}", view.path());
    let views = View::ALL
        .into_iter()
        .map(|other| {
            let base = format!("{base}{}", other.path());
            Link {
                label: other.label(),
                address: chosen.seen_by(other).address(&base, mode),
                current: other == view,
            }
        })
        .collect();
    let tabs = [Mode::Live, Mode::Paper]
        .into_iter()
        .map(|tab| Tab {
            mode: tab,
            address: chosen.address(&address, tab),
            current: tab == mode,
        })
        .collect();
    Head {
        agent,
        address,
        views,
        mode,
        tabs,
        selects: selects(chosen, pairs, view),
        narrowed: chosen.narrows(),
    }
}

/// The assets that count as US dollars, in words: "USDT, USDC and FDUSD".
pub(super) fn dollars_in_words(settings: &Settings) -> String {
    match settings.experience.usd_quote_assets.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What a report page shows.
enum Report {
    Decisions(Vec<Line>),
    Actions(Box<Acted>),
    Trading(Vec<trading::Line>),
    Entries(entries::report::Report),
    StopLosses(stop_losses::report::Report),
    TakeProfits(Vec<take_profits::report::Line>),
    /// All six, by provider.
    Comparison(
        Vec<Line>,
        Vec<trading::Line>,
        entries::report::Report,
        stop_losses::report::Report,
        Vec<take_profits::report::Line>,
        Box<actions::report::Report>,
    ),
}

/// The page of the decisions.
fn decisions_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    lines: &[Line],
    recommended: Vec<Recommended>,
) -> ExperiencePage<'a> {
    let min_sample = settings.experience.min_sample;
    ExperiencePage {
        account: Some(account),
        head,
        tables: tables(lines, min_sample),
        rule: experience::scoring::in_words(&settings.experience),
        rule_version: experience::scoring::RULE_VERSION,
        min_sample: min_sample.get(),
        calls_days: settings.retention.ai_calls_days.get(),
        recommended,
        min_scored: settings.team.min_scored_decisions.get(),
    }
}

/// The page of the actions.
fn actions_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    report: &Acted,
) -> ActionsPage<'a> {
    let min_sample = settings.experience.min_sample;
    ActionsPage {
        account: Some(account),
        head,
        sections: action_sections(report, min_sample),
        apart: apart(&report.actions.uncounted),
        min_sample: min_sample.get(),
        rule: actions::scoring::in_words(&settings.experience),
        rule_version: actions::scoring::RULE_VERSION,
        early: settings.experience.early_close_candles.get(),
        measured_from: measured_from(settings),
    }
}

/// The page of the trades.
fn trading_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    lines: &[trading::Line],
) -> TradingPage<'a> {
    let min_sample = settings.experience.min_sample;
    TradingPage {
        account: Some(account),
        head,
        tables: trading_tables(lines, min_sample),
        min_sample: min_sample.get(),
        dollars: dollars_in_words(settings),
        calls_days: settings.retention.ai_calls_days.get(),
    }
}

/// The candles that an entry is measured from, in words: "1m candles for
/// 15m and 1H agents, and 15m candles for 4H and 1D agents".
fn measured_from(settings: &Settings) -> String {
    let measured = &settings.experience.measure_interval;
    // The timeframes that are measured from candles of one length, in the
    // order of the timeframes.
    let mut by_length: Vec<(String, Vec<String>)> = Vec::new();
    for timeframe in Timeframe::ALL {
        let length = measured.get(timeframe).to_string();
        match by_length.iter_mut().find(|(known, _)| *known == length) {
            Some((_, timeframes)) => timeframes.push(timeframe.to_string()),
            None => by_length.push((length, vec![timeframe.to_string()])),
        }
    }
    let listed = |words: &[String]| match words {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    let told: Vec<String> = by_length
        .iter()
        .map(|(length, timeframes)| format!("{length} candles for {} agents", listed(timeframes)))
        .collect();
    match told.as_slice() {
        [first @ .., last] if !first.is_empty() => format!("{}, and {last}", first.join(", ")),
        told => told.join(""),
    }
}

/// The page of the entries.
fn entries_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    report: &entries::report::Report,
) -> EntriesPage<'a> {
    let min_sample = settings.experience.min_sample;
    EntriesPage {
        account: Some(account),
        head,
        sections: entry_sections(report, min_sample),
        min_sample: min_sample.get(),
        follow_up: settings.experience.follow_up_candles.get(),
        early: settings.experience.early_stop_candles.get(),
        measured_from: measured_from(settings),
        rule_version: entries::measuring::RULE_VERSION,
    }
}

/// The page of the stop-losses.
fn stop_losses_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    report: &stop_losses::report::Report,
) -> StopLossesPage<'a> {
    let min_sample = settings.experience.min_sample;
    StopLossesPage {
        account: Some(account),
        head,
        sections: stop_loss_sections(report, min_sample),
        execution: carried(&report.execution, min_sample),
        min_sample: min_sample.get(),
        follow_up: settings.experience.follow_up_candles.get(),
        measured_from: measured_from(settings),
        rule_version: entries::measuring::RULE_VERSION,
    }
}

/// The page of the take-profits.
fn take_profits_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    report: &[take_profits::report::Line],
) -> TakeProfitsPage<'a> {
    let min_sample = settings.experience.min_sample;
    TakeProfitsPage {
        account: Some(account),
        head,
        sections: take_profit_sections(report, min_sample),
        min_sample: min_sample.get(),
        follow_up: settings.experience.follow_up_candles.get(),
        near_miss: settings
            .experience
            .near_miss_percent
            .normalize()
            .to_string(),
        measured_from: measured_from(settings),
        rule_version: entries::measuring::RULE_VERSION,
    }
}

/// The page that sets the four providers side by side. `decisions`,
/// `trades`, `entered`, `stops`, `takes` and `acted` are the six reports by
/// provider.
fn comparison_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    (decisions, trades): (&[Line], &[trading::Line]),
    entered: &entries::report::Report,
    (stops, takes): (&stop_losses::report::Report, &[take_profits::report::Line]),
    acted: &actions::report::Report,
) -> ComparisonPage<'a> {
    let min_sample = settings.experience.min_sample;
    ComparisonPage {
        account: Some(account),
        head,
        tables: compared(decisions, trades, entered, stops, takes, acted, min_sample),
        rule: experience::scoring::in_words(&settings.experience),
        action_rule: actions::scoring::in_words(&settings.experience),
        min_sample: min_sample.get(),
        dollars: dollars_in_words(settings),
        calls_days: settings.retention.ai_calls_days.get(),
    }
}

async fn experience_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(asked): Query<Asked>,
) -> Response {
    show(&state, &current, None, View::Decisions, &asked).await
}

async fn experience_report_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(report): Path<String>,
    Query(asked): Query<Asked>,
) -> Response {
    match View::named(&report) {
        Some(view) => show(&state, &current, None, view, &asked).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn agent_experience_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Query(asked): Query<Asked>,
) -> Response {
    match identifier(&id) {
        Some(id) => show(&state, &current, Some(id), View::Decisions, &asked).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn agent_experience_report_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, report)): Path<(String, String)>,
    Query(asked): Query<Asked>,
) -> Response {
    match (identifier(&id), View::named(&report)) {
        (Some(id), Some(view)) => show(&state, &current, Some(id), view, &asked).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The report `view` of the agent `agent_id` of `current`, or of all their
/// agents.
async fn show(
    state: &AppState,
    current: &CurrentUser,
    agent_id: Option<i64>,
    view_asked: View,
    asked: &Asked,
) -> Response {
    let Some(chosen) = Chosen::of(asked) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let chosen = chosen.seen_by(view_asked);
    let now = Utc::now();
    let user = current.user.id;
    let db = &state.db;
    let read = async {
        let agent = match agent_id {
            Some(id) => match owned(state, current, id).await? {
                Some(agent) => Some(agent),
                None => return Ok(None),
            },
            None => None,
        };
        let pairs = report::pairs(db, user, agent_id).await?;
        // Where the address names no mode: the one that the agent is in, or
        // Live.
        let mode = chosen
            .mode
            .or(agent.as_ref().map(|agent| agent.mode))
            .unwrap_or(Mode::Live);
        let filter = chosen.filter(agent_id, mode, now);
        let settings = &state.settings.experience;
        let report = match view_asked {
            View::Decisions => {
                Report::Decisions(report::report(db, user, &filter, By::Model).await?)
            }
            View::Actions => {
                let acted = actions::report::report(db, user, &filter, By::Model, settings);
                let acted = acted.await?;
                // ACX-009: the prices that go with an action are those of
                // the other reports: of the entries in the direction that
                // the action opens, and of the levels of the positions that
                // the situation names.
                let priced = Priced::of(chosen.action, chosen.situation);
                let opened = Filter {
                    direction: Priced::opened(chosen.action),
                    ..filter.clone()
                };
                let held = Filter {
                    direction: chosen.situation.and_then(Situation::held),
                    ..filter.clone()
                };
                Report::Actions(Box::new(Acted {
                    actions: acted,
                    decisions: report::report(db, user, &filter, By::Model).await?,
                    entered: entries::report::report(db, user, &opened, By::Model, settings)
                        .await?,
                    stops: stop_losses::report::report(db, user, &held, By::Model).await?,
                    takes: take_profits::report::report(db, user, &held, By::Model, settings)
                        .await?,
                    priced,
                }))
            }
            View::Trading => {
                let lines = trading::report(db, user, &filter, By::Model, settings).await?;
                Report::Trading(lines)
            }
            View::Entries => {
                let report = entries::report::report(db, user, &filter, By::Model, settings);
                Report::Entries(report.await?)
            }
            View::StopLosses => {
                let report = stop_losses::report::report(db, user, &filter, By::Model);
                Report::StopLosses(report.await?)
            }
            View::TakeProfits => {
                let lines =
                    take_profits::report::report(db, user, &filter, By::Model, settings).await?;
                Report::TakeProfits(lines)
            }
            View::Comparison => Report::Comparison(
                report::report(db, user, &filter, By::Provider).await?,
                trading::report(db, user, &filter, By::Provider, settings).await?,
                entries::report::report(db, user, &filter, By::Provider, settings).await?,
                stop_losses::report::report(db, user, &filter, By::Provider).await?,
                take_profits::report::report(db, user, &filter, By::Provider, settings).await?,
                Box::new(actions::report::report(db, user, &filter, By::Provider, settings).await?),
            ),
        };
        // What the filters narrow is a report. A recommendation is by all
        // that is measured in the mode.
        let recommended = match (view_asked, &agent) {
            (View::Decisions, None) => team::strongest(db, &state.settings, user, mode).await?,
            _ => Vec::new(),
        };
        let recommended = recommended.into_iter().map(Recommended::of).collect();
        Ok::<_, DbErr>(Some((agent, pairs, mode, report, recommended)))
    };
    match read.await {
        Ok(Some((agent, pairs, mode, report, recommended))) => {
            // A pair that there is no experience of names nothing.
            if chosen
                .pair
                .as_ref()
                .is_some_and(|pair| !pairs.contains(pair))
            {
                return StatusCode::NOT_FOUND.into_response();
            }
            let agent = agent.as_ref().map(|agent| (agent.id, agent.name.as_str()));
            let head = head(agent, view_asked, mode, &chosen, &pairs);
            let (settings, account) = (&state.settings, current.account());
            let ok = StatusCode::OK;
            match &report {
                Report::Decisions(lines) => page(
                    ok,
                    &decisions_page(settings, account, head, lines, recommended),
                ),
                Report::Actions(report) => page(ok, &actions_page(settings, account, head, report)),
                Report::Trading(lines) => page(ok, &trading_page(settings, account, head, lines)),
                Report::Entries(report) => page(ok, &entries_page(settings, account, head, report)),
                Report::StopLosses(report) => {
                    page(ok, &stop_losses_page(settings, account, head, report))
                }
                Report::TakeProfits(lines) => {
                    page(ok, &take_profits_page(settings, account, head, lines))
                }
                Report::Comparison(decisions, trades, entered, stops, takes, acted) => {
                    let lines = (decisions.as_slice(), trades.as_slice());
                    let levels = (stops, takes.as_slice());
                    let view =
                        comparison_page(settings, account, head, lines, entered, levels, acted);
                    page(ok, &view)
                }
            }
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "reading the experience of an account");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use chrono::TimeZone;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    use super::*;
    use crate::{
        agents::tests::service,
        db::{entity::user, testing},
        experience::{
            actions::report::tests::seed_actions,
            entries::report::tests::seed_entries,
            report::{
                Subject,
                tests::{Seeded, seeded_for},
            },
            stop_losses::report::tests::seed_stop_losses,
            take_profits::report::tests::seed_take_profits,
            trading::{AiCost, Closed, Dollars, tests::seed_trades},
        },
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";

    /// The user whose pages are rendered, as their header shows them.
    const ADA: Account<'static> = Account {
        email: "ada@example.com",
        unread: 0,
        administrator: false,
        theme: None,
        still: false,
        utc: false,
        markets: &[],
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    fn asked(fields: &[(&str, &str)]) -> Asked {
        let mut asked = Asked::default();
        for (name, value) in fields {
            let field = match *name {
                "mode" => &mut asked.mode,
                "role" => &mut asked.role,
                "market" => &mut asked.market,
                "timeframe" => &mut asked.timeframe,
                "pair" => &mut asked.pair,
                "period" => &mut asked.period,
                "direction" => &mut asked.direction,
                "entry" => &mut asked.entry,
                "action" => &mut asked.action,
                "situation" => &mut asked.situation,
                other => panic!("no field `{other}`"),
            };
            *field = (*value).to_owned();
        }
        asked
    }

    fn min_sample() -> NonZeroU32 {
        testutil::settings().experience.min_sample
    }

    impl Cell {
        /// The same without a color, whatever its sign.
        fn plain(mut self) -> Self {
            self.figure.tone = "";
            self
        }
    }

    /// What a page shows as `text`, in the color that its sign asks for: a
    /// figure without a sign has none.
    fn shown(text: &str) -> Shown {
        Shown {
            text: text.to_owned(),
            tone: match text.chars().next() {
                Some('+') => "rise",
                Some('\u{2212}') => "fall",
                _ => "",
            },
        }
    }

    /// What marks a figure from too few.
    const UNRELIABLE: &str = r#"<span class="unreliable">Not yet reliable</span>"#;

    /// The cell of a page that shows `text`, with what stands under it.
    fn figure(text: &str, under: &[&str], unreliable: bool) -> String {
        let figure = match shown(text).tone {
            "" => text.to_owned(),
            tone => format!(r#"<span class="{tone}">{text}</span>"#),
        };
        let under: String = under
            .iter()
            .map(|line| format!(r#"<span class="measured">{line}</span>"#))
            .collect();
        let mark = if unreliable { UNRELIABLE } else { "" };
        format!(r#"<td class="number">{figure}{under}{mark}</td>"#)
    }

    fn cell(figure: &str, sample: Option<&str>, note: Option<&str>, unreliable: bool) -> Cell {
        Cell {
            figure: shown(figure),
            others: Vec::new(),
            sample: sample.map(str::to_owned),
            note: note.map(str::to_owned),
            unreliable,
            bar: None,
        }
    }

    /// DXP-005, ENX-010, ACX-014: the address of a report narrows it by
    /// role, market type, timeframe, pair and period, in one mode, that of
    /// the entries by direction and entry type too, and that of the actions
    /// by action and by situation. What names nothing does not exist.
    #[test]
    fn an_address_narrows_a_report_by_what_it_names() {
        // Nothing is named, or the form left everything open.
        let open = Chosen::of(&Asked::default()).unwrap();
        assert_eq!(open, Chosen::default());
        assert!(!open.narrows());
        assert_eq!(
            open.address("/experience", Mode::Paper),
            "/experience?mode=paper"
        );
        let only_mode = Chosen::of(&asked(&[("mode", "live")])).unwrap();
        assert_eq!(only_mode.mode, Some(Mode::Live));
        assert!(!only_mode.narrows());

        let all = [
            ("mode", "paper"),
            ("role", "risk_reviewer"),
            ("market", "futures"),
            ("timeframe", "4H"),
            ("pair", "ETHUSDT"),
            ("period", "30"),
            ("direction", "short"),
            ("entry", "limit"),
            ("action", "close"),
            ("situation", "long"),
        ];
        let chosen = Chosen::of(&asked(&all)).unwrap();
        assert_eq!(
            chosen,
            Chosen {
                mode: Some(Mode::Paper),
                role: Some(Role::RiskReviewer),
                market: Some(MarketType::Futures),
                timeframe: Some(Timeframe::H4),
                pair: Some("ETHUSDT".to_owned()),
                days: Some(30),
                direction: Some(Direction::Short),
                entry: Some(EntryType::Limit),
                action: Some(Action::Close),
                situation: Some(Situation::Long),
            }
        );
        assert!(chosen.narrows());
        // The other tab is the same report of the other mode.
        assert_eq!(
            chosen.address("/agents/12/experience", Mode::Live),
            "/agents/12/experience?mode=live&role=risk_reviewer&market=futures&timeframe=4H\
             &pair=ETHUSDT&period=30&direction=short&entry=limit&action=close&situation=long"
        );
        // A period counts back from now, by the candle close of a cycle.
        let now = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let filter = chosen.filter(Some(12), Mode::Live, now);
        assert_eq!(
            filter,
            Filter {
                agent: Some(12),
                mode: Mode::Live,
                role: Some(Role::RiskReviewer),
                market: Some(MarketType::Futures),
                timeframe: Some(Timeframe::H4),
                pair: Some("ETHUSDT".to_owned()),
                since: Some(Utc.with_ymd_and_hms(2026, 11, 23, 9, 0, 0).unwrap()),
                direction: Some(Direction::Short),
                entry: Some(EntryType::Limit),
                action: Some(Action::Close),
                situation: Some(Situation::Long),
            }
        );
        assert_eq!(open.filter(None, Mode::Paper, now), Filter::of(Mode::Paper));
        // ENX-010: the report of the entries alone tells the directions
        // and the entry types apart. Another report takes the rest of the
        // choice.
        let of_entries = Chosen {
            action: None,
            situation: None,
            ..chosen.clone()
        };
        assert_eq!(chosen.seen_by(View::Entries), of_entries);
        for view in [View::StopLosses, View::TakeProfits] {
            let seen = chosen.seen_by(view);
            assert_eq!((seen.direction, seen.entry), (chosen.direction, None));
            assert_eq!((seen.action, seen.situation), (None, None), "{view:?}");
        }
        // ACX-014: the report of the actions alone tells the actions and
        // the situations apart, in place of the directions and the entry
        // types.
        let of_actions = chosen.seen_by(View::Actions);
        assert_eq!((of_actions.direction, of_actions.entry), (None, None));
        assert_eq!(
            (of_actions.action, of_actions.situation),
            (Some(Action::Close), Some(Situation::Long))
        );
        assert_eq!(
            of_actions.address("/experience/actions", Mode::Paper),
            "/experience/actions?mode=paper&role=risk_reviewer&market=futures&timeframe=4H\
             &pair=ETHUSDT&period=30&action=close&situation=long"
        );
        for view in [View::Decisions, View::Trading, View::Comparison] {
            let seen = chosen.seen_by(view);
            assert_eq!((seen.direction, seen.entry), (None, None), "{view:?}");
            assert_eq!((seen.action, seen.situation), (None, None), "{view:?}");
            assert_eq!(
                seen.address("/experience", Mode::Paper),
                "/experience?mode=paper&role=risk_reviewer&market=futures&timeframe=4H\
                 &pair=ETHUSDT&period=30"
            );
        }
        let only_long = Chosen::of(&asked(&[("direction", "long")])).unwrap();
        assert_eq!(only_long.direction, Some(Direction::Long));
        assert!(only_long.narrows());
        let only_market = Chosen::of(&asked(&[("entry", "market")])).unwrap();
        assert_eq!(only_market.entry, Some(EntryType::Market));
        assert!(only_market.narrows());
        for action in Action::ALL {
            let only = Chosen::of(&asked(&[("action", action.slug())])).unwrap();
            assert_eq!(only.action, Some(action));
            assert!(only.narrows());
        }
        for situation in Situation::ALL {
            let only = Chosen::of(&asked(&[("situation", situation.slug())])).unwrap();
            assert_eq!(only.situation, Some(situation));
            assert!(only.narrows());
        }
        for days in ["7", "30", "90"] {
            assert!(Chosen::of(&asked(&[("period", days)])).is_some(), "{days}");
        }

        for named_nothing in [
            ("mode", "both"),
            ("mode", "Paper"),
            ("role", "trader"),
            ("market", "margin"),
            ("timeframe", "2H"),
            ("timeframe", "1h"),
            ("pair", "BTC-USDT"),
            ("pair", "BTC USDT"),
            ("pair", "ABCDEFGHIJKLMNOPQRSTUVWXYZ01234"),
            ("period", "14"),
            ("period", "0"),
            ("period", "all"),
            ("period", "-7"),
            ("direction", "up"),
            ("direction", "Long"),
            ("direction", "open_long"),
            ("entry", "stop"),
            ("entry", "Market"),
            ("action", "open"),
            ("action", "Close"),
            ("action", "long"),
            ("situation", "flat"),
            ("situation", "none"),
            ("situation", "Long"),
        ] {
            assert_eq!(
                Chosen::of(&asked(&[named_nothing])),
                None,
                "{named_nothing:?}"
            );
        }
    }

    /// DXP-006: a rate is shown with the sample that it is taken from, and
    /// marked while the sample is below the minimum.
    #[test]
    fn a_rate_is_shown_with_its_sample_and_marked_below_the_minimum() {
        let shown = |part, of| rate(Rate { part, of }, min_sample());
        assert_eq!(shown(28, 45), cell("62%", Some("28 of 45"), None, false));
        assert_eq!(shown(0, 30), cell("0%", Some("0 of 30"), None, false));
        assert_eq!(shown(2, 3), cell("67%", Some("2 of 3"), None, true));
        assert_eq!(shown(29, 29), cell("100%", Some("29 of 29"), None, true));
        // A half is rounded up.
        assert_eq!(shown(1, 8).figure.text, "13%");
        // Nothing is said of an empty sample: it is not a rate of 0.
        assert_eq!(shown(0, 0), cell("—", None, None, false));
    }

    /// DXP-003: stated confidence is set against outcomes.
    #[test]
    fn confidence_is_set_against_what_was_right() {
        let shown = |stated: &str, part, of| {
            let calibration = Calibration {
                stated: decimal(stated),
                right: Rate { part, of },
            };
            confidence(Some(calibration), min_sample())
        };
        assert_eq!(
            shown("0.8", 2, 3),
            cell(
                "80% stated, 67% correct",
                Some("2 of 3"),
                Some("13 points too sure"),
                true
            )
        );
        assert_eq!(
            shown("0.65", 30, 40),
            cell(
                "65% stated, 75% correct",
                Some("30 of 40"),
                Some("10 points too cautious"),
                false
            )
        );
        let note = |stated: &str, part, of| shown(stated, part, of).note.unwrap();
        assert_eq!(note("0.75", 3, 4), "As sure as it was right");
        assert_eq!(note("0.76", 3, 4), "1 point too sure");
        assert_eq!(note("0.74", 3, 4), "1 point too cautious");
        assert_eq!(confidence(None, min_sample()), Cell::none());
    }

    /// DXP-003: a response time and a cost come with what they are of. A
    /// cost that is not known is never shown as nothing (COST-003).
    #[test]
    fn a_response_time_and_a_cost_tell_what_they_are_of() {
        assert_eq!(
            median(Some(1500), 9),
            cell("1.5 s", Some("9 calls"), None, false)
        );
        assert_eq!(median(Some(800), 1).sample.unwrap(), "1 call");
        assert_eq!(median(None, 0), Cell::none());

        let priced = Cost {
            known: Some(decimal("0.12")),
            unpriced_calls: 3,
            decisions: 6,
        };
        assert_eq!(
            cost(&priced),
            cell(
                "$0.02",
                Some("6 decisions"),
                Some("3 calls of unknown cost left out"),
                false
            )
        );
        let unpriced = Cost {
            known: None,
            unpriced_calls: 1,
            decisions: 1,
        };
        assert_eq!(
            cost(&unpriced),
            cell(
                "Unknown",
                Some("1 decision"),
                Some("1 call of unknown cost left out"),
                false
            )
        );
        let whole = Cost {
            known: Some(decimal("0.123456")),
            unpriced_calls: 0,
            decisions: 2,
        };
        assert_eq!(
            cost(&whole),
            cell("$0.0617", Some("2 decisions"), None, false)
        );
        assert_eq!(cost(&Cost::default()), Cell::none());
    }

    /// DXP-008, UI-004: a report without a record says so, in the mode that
    /// it is of. Live and Paper are two tabs, Live first.
    #[test]
    fn a_report_without_a_record_says_so() {
        let settings = testutil::settings();
        let open = Chosen::default();
        let decisions = View::Decisions;
        let nothing = head(None, decisions, Mode::Paper, &open, &[]);
        let empty = decisions_page(&settings, ADA, nothing, &[], Vec::new());
        let page = empty.render().unwrap();
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        let live = page.find(r#"<a href="/experience?mode=live">Live</a>"#);
        let paper = page.find(r#"<a href="/experience?mode=paper" aria-current="page">Paper</a>"#);
        assert!(live.is_some() && live < paper, "{page}");
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        assert!(
            page.contains("Nothing is recorded in Paper mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        // The form keeps the mode, and leaves everything else open.
        assert!(page.contains(r#"<form method="get" action="/experience" class="filters">"#));
        assert!(page.contains(r#"<input type="hidden" name="mode" value="paper">"#));
        for all in [
            "All roles",
            "Spot and Futures",
            "All timeframes",
            "All pairs",
            "All time",
        ] {
            let option = format!(r#"<option value="" selected>{all}</option>"#);
            assert_eq!(count(&page, &option), 1, "{all}: {page}");
        }
        assert_eq!(count(&page, " selected>"), 5, "{page}");
        // The rule, with the settings that make it.
        let rule = experience::scoring::in_words(&settings.experience);
        assert!(page.contains(&format!("<p>{rule} This is version 1 of the rule")));
        assert!(page.contains("A rate from fewer than 30 is marked as not yet reliable."));
        assert!(
            page.contains("the calls that are still kept: 365 days."),
            "{page}"
        );

        // Narrowed, and of an agent with real funds.
        let chosen = Chosen {
            role: Some(Role::Strategist),
            days: Some(7),
            ..Chosen::default()
        };
        let agent = Some((12, "Scalper <1>"));
        let pairs = ["BTCUSDT".to_owned()];
        let of_agent = head(agent, decisions, Mode::Live, &chosen, &pairs);
        let narrowed = decisions_page(&settings, ADA, of_agent, &[], Vec::new());
        let page = narrowed.render().unwrap();
        assert!(page.contains("<h1>Provider experience of Scalper &#60;1&#62;</h1>"));
        assert!(
            page.contains(r#"<p class="back"><a href="/agents/12">Scalper &#60;1&#62;</a></p>"#)
        );
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience?mode=live&#38;role=strategist&#38;period=7" aria-current="page">Live</a>"#
            ),
            "{page}"
        );
        assert!(page.contains("Nothing is recorded in Live mode for this choice."));
        assert!(page.contains(r#"<a href="/agents/12/experience?mode=live">Show everything</a>"#));
        assert!(page.contains(r#"<option value="strategist" selected>Strategist</option>"#));
        assert!(page.contains(r#"<option value="7" selected>Last 7 days</option>"#));
        assert!(page.contains(r#"<option value="BTCUSDT">BTCUSDT</option>"#));
    }

    /// The seven reports of one choice lead to each other, in the same mode
    /// and narrowed alike. An address names a report, or nothing.
    #[test]
    fn the_seven_reports_of_one_choice_lead_to_each_other() {
        assert_eq!(View::ALL.len(), 7);
        assert_eq!(View::named("actions"), Some(View::Actions));
        assert_eq!(View::named("trading"), Some(View::Trading));
        assert_eq!(View::named("entries"), Some(View::Entries));
        assert_eq!(View::named("stop-losses"), Some(View::StopLosses));
        assert_eq!(View::named("take-profits"), Some(View::TakeProfits));
        assert_eq!(View::named("comparison"), Some(View::Comparison));
        for nothing in [
            "",
            "decisions",
            "action",
            "Actions",
            "Trading",
            "trades",
            "trading/",
            "entry",
            "stop_losses",
            "stops",
            "take_profits",
            "take-profit",
            "targets",
        ] {
            assert_eq!(View::named(nothing), None, "{nothing}");
        }
        // Each is found again by what its address ends in.
        for view in View::ALL {
            let name = view.path().trim_start_matches('/');
            let found = View::named(name).unwrap_or(View::Decisions);
            assert_eq!(found, view, "{name}");
        }

        let chosen = Chosen {
            role: Some(Role::Strategist),
            days: Some(7),
            ..Chosen::default()
        };
        let head = head(None, View::Trading, Mode::Live, &chosen, &[]);
        assert_eq!(head.address, "/experience/trading");
        let views: Vec<_> = head
            .views
            .iter()
            .map(|view| (view.label, view.address.as_str(), view.current))
            .collect();
        assert_eq!(
            views,
            [
                (
                    "Decisions",
                    "/experience?mode=live&role=strategist&period=7",
                    false
                ),
                (
                    "Actions",
                    "/experience/actions?mode=live&role=strategist&period=7",
                    false
                ),
                (
                    "Trading",
                    "/experience/trading?mode=live&role=strategist&period=7",
                    true
                ),
                (
                    "Entries",
                    "/experience/entries?mode=live&role=strategist&period=7",
                    false
                ),
                (
                    "Stop-losses",
                    "/experience/stop-losses?mode=live&role=strategist&period=7",
                    false
                ),
                (
                    "Take-profits",
                    "/experience/take-profits?mode=live&role=strategist&period=7",
                    false
                ),
                (
                    "Comparison",
                    "/experience/comparison?mode=live&role=strategist&period=7",
                    false
                ),
            ]
        );
        // ENX-010: the form of the entries narrows by direction and entry
        // type too, and no other form does.
        let names = |head: &Head<'_>| -> Vec<&str> {
            head.selects.iter().map(|select| select.name).collect()
        };
        let shared = ["role", "market", "timeframe", "pair", "period"];
        assert_eq!(names(&head), shared);
        let long = Chosen {
            direction: Some(Direction::Long),
            entry: Some(EntryType::Limit),
            ..chosen.clone()
        };
        let of_entries = super::head(None, View::Entries, Mode::Live, &long, &[]);
        assert_eq!(of_entries.address, "/experience/entries");
        let mut with_two = shared.to_vec();
        with_two.extend(["direction", "entry"]);
        assert_eq!(names(&of_entries), with_two);
        let options = |select: &Select| -> Vec<(String, String, bool)> {
            let told =
                |choice: &Choice| (choice.value.clone(), choice.label.clone(), choice.selected);
            select.options.iter().map(told).collect()
        };
        let owned = |options: &[(&str, &str, bool)]| -> Vec<(String, String, bool)> {
            let own = |(value, label, selected): &(&str, &str, bool)| {
                ((*value).to_owned(), (*label).to_owned(), *selected)
            };
            options.iter().map(own).collect()
        };
        assert_eq!(
            options(&of_entries.selects[5]),
            owned(&[
                ("", "Long and short", false),
                ("long", "Long", true),
                ("short", "Short", false),
            ])
        );
        assert_eq!(
            options(&of_entries.selects[6]),
            owned(&[
                ("", "Market and limit", false),
                ("market", "Market", false),
                ("limit", "Limit", true),
            ])
        );
        // The other mode keeps them, and the other reports leave them out.
        assert_eq!(
            of_entries.tabs[1].address,
            "/experience/entries?mode=paper&role=strategist&period=7&direction=long&entry=limit"
        );
        assert_eq!(
            of_entries.views[3].address,
            "/experience/entries?mode=live&role=strategist&period=7&direction=long&entry=limit"
        );
        assert!(of_entries.views[3].current);
        assert_eq!(
            of_entries.views[2].address,
            "/experience/trading?mode=live&role=strategist&period=7"
        );
        assert_eq!(
            of_entries.views[1].address,
            "/experience/actions?mode=live&role=strategist&period=7"
        );
        // SLX-010: the report of the stop-losses is narrowed by direction,
        // and not by entry type. TPX-010: so is that of the take-profits.
        assert_eq!(
            of_entries.views[4].address,
            "/experience/stop-losses?mode=live&role=strategist&period=7&direction=long"
        );
        assert_eq!(
            of_entries.views[5].address,
            "/experience/take-profits?mode=live&role=strategist&period=7&direction=long"
        );
        // ACX-014: the form of the actions narrows by action and by
        // situation in their place, and no other form does.
        let held = Chosen {
            action: Some(Action::Hold),
            situation: Some(Situation::Short),
            direction: Some(Direction::Long),
            ..chosen.clone()
        };
        let held = held.seen_by(View::Actions);
        assert_eq!(held.direction, None);
        let of_actions = super::head(None, View::Actions, Mode::Live, &held, &[]);
        assert_eq!(of_actions.address, "/experience/actions");
        let mut with_actions = shared.to_vec();
        with_actions.extend(["action", "situation"]);
        assert_eq!(names(&of_actions), with_actions);
        assert_eq!(
            options(&of_actions.selects[5]),
            owned(&[
                ("", "All actions", false),
                ("open_long", "Open long", false),
                ("open_short", "Open short", false),
                ("close", "Close", false),
                ("adjust", "Adjust", false),
                ("hold", "Hold", true),
            ])
        );
        assert_eq!(
            options(&of_actions.selects[6]),
            owned(&[
                ("", "With and without a position", false),
                ("no_position", "No position", false),
                ("long", "Long position", false),
                ("short", "Short position", true),
            ])
        );
        assert_eq!(
            of_actions.tabs[1].address,
            "/experience/actions?mode=paper&role=strategist&period=7&action=hold&situation=short"
        );
        assert!(of_actions.views[1].current);
        assert_eq!(
            of_actions.views[3].address,
            "/experience/entries?mode=live&role=strategist&period=7"
        );
        let short = Chosen {
            direction: Some(Direction::Short),
            entry: Some(EntryType::Limit),
            ..chosen.clone()
        };
        let short = short.seen_by(View::StopLosses);
        assert_eq!(short.entry, None);
        let of_stops = super::head(None, View::StopLosses, Mode::Live, &short, &[]);
        assert_eq!(of_stops.address, "/experience/stop-losses");
        let mut with_one = shared.to_vec();
        with_one.push("direction");
        assert_eq!(names(&of_stops), with_one);
        assert_eq!(
            options(&of_stops.selects[5]),
            owned(&[
                ("", "Long and short", false),
                ("long", "Long", false),
                ("short", "Short", true),
            ])
        );
        // SLX-002: a stop-loss counts for two roles, and its report is of
        // no other. A choice of an analyst is no choice there.
        assert_eq!(
            options(&of_stops.selects[0]),
            owned(&[
                ("", "Both roles", false),
                ("strategist", "Strategist", true),
                ("risk_reviewer", "Risk Reviewer", false),
            ])
        );
        // TPX-010, TPX-002: the same of the take-profits.
        let short = Chosen {
            direction: Some(Direction::Short),
            entry: Some(EntryType::Limit),
            role: Some(Role::RiskReviewer),
            ..chosen.clone()
        };
        let short = short.seen_by(View::TakeProfits);
        assert_eq!(short.entry, None);
        let of_takes = super::head(None, View::TakeProfits, Mode::Live, &short, &[]);
        assert_eq!(of_takes.address, "/experience/take-profits");
        assert_eq!(names(&of_takes), with_one);
        assert_eq!(
            options(&of_takes.selects[5]),
            owned(&[
                ("", "Long and short", false),
                ("long", "Long", false),
                ("short", "Short", true),
            ])
        );
        assert_eq!(
            options(&of_takes.selects[0]),
            owned(&[
                ("", "Both roles", false),
                ("strategist", "Strategist", false),
                ("risk_reviewer", "Risk Reviewer", true),
            ])
        );
        assert!(of_takes.views[5].current);
        let of_analyst = Chosen {
            role: Some(Role::MarketAnalyst),
            ..Chosen::default()
        };
        assert_eq!(of_analyst.seen_by(View::StopLosses).role, None);
        assert_eq!(of_analyst.seen_by(View::TakeProfits).role, None);
        assert_eq!(
            of_analyst.seen_by(View::Entries).role,
            Some(Role::MarketAnalyst)
        );
        let of_analyst = super::head(None, View::Decisions, Mode::Paper, &of_analyst, &[]);
        assert_eq!(
            of_analyst.views[4].address,
            "/experience/stop-losses?mode=paper"
        );
        assert_eq!(
            of_analyst.views[5].address,
            "/experience/take-profits?mode=paper"
        );
        assert_eq!(
            of_analyst.views[6].address,
            "/experience/comparison?mode=paper&role=market_analyst"
        );
        // ACX-011: an action counts for an analyst too.
        assert_eq!(
            of_analyst.views[1].address,
            "/experience/actions?mode=paper&role=market_analyst"
        );
        // The other mode is the same report.
        let tabs: Vec<_> = head
            .tabs
            .iter()
            .map(|tab| (tab.mode, tab.address.as_str(), tab.current))
            .collect();
        assert_eq!(
            tabs,
            [
                (
                    Mode::Live,
                    "/experience/trading?mode=live&role=strategist&period=7",
                    true
                ),
                (
                    Mode::Paper,
                    "/experience/trading?mode=paper&role=strategist&period=7",
                    false
                ),
            ]
        );
        let of_agent = super::head(
            Some((12, "Scalper")),
            View::Comparison,
            Mode::Paper,
            &Chosen::default(),
            &[],
        );
        assert_eq!(of_agent.address, "/agents/12/experience/comparison");
        assert_eq!(
            of_agent.views[0].address,
            "/agents/12/experience?mode=paper"
        );
        assert_eq!(
            of_agent.views[1].address,
            "/agents/12/experience/actions?mode=paper"
        );
        assert_eq!(
            of_agent.views[2].address,
            "/agents/12/experience/trading?mode=paper"
        );
        assert_eq!(
            of_agent.views[3].address,
            "/agents/12/experience/entries?mode=paper"
        );
        assert_eq!(
            of_agent.views[4].address,
            "/agents/12/experience/stop-losses?mode=paper"
        );
        assert_eq!(
            of_agent.views[5].address,
            "/agents/12/experience/take-profits?mode=paper"
        );
        assert!(of_agent.views[6].current);
    }

    fn usdt() -> Unit {
        Unit::Asset("USDT".to_owned())
    }

    /// A trade of `unit` that came to `net` and was held for so many
    /// minutes. Its position was worth 1,000 of the unit, or 0.02 BTC, and
    /// it is not known what it risked.
    fn closed(unit: &Unit, net: &str, minutes: i64) -> Closed {
        let worth = match unit {
            Unit::Asset(asset) if asset == "BTC" => "0.02",
            _ => "1000",
        };
        Closed {
            unit: unit.clone(),
            net: decimal(net),
            worth: decimal(worth),
            risked: None,
            held: TimeDelta::minutes(minutes),
        }
    }

    /// The line of GPT as Strategist that `trades` make, with what it cost.
    fn traded_line(
        trades: &[Closed],
        dollars: Option<(&str, u64)>,
        cost: Option<&str>,
        unpriced_calls: u64,
    ) -> trading::Line {
        trading::Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            figures: trading::figures(trades),
            ai_cost: AiCost {
                known: cost.map(decimal),
                unpriced_calls,
            },
            dollars: dollars.map(|(net, trades)| Dollars {
                net: decimal(net),
                trades,
            }),
        }
    }

    /// TXP-002, DXP-006: what the trades came to, each rate and each average
    /// with its sample, and marked while the sample is below the minimum.
    #[test]
    fn what_the_trades_came_to_is_shown_with_its_samples() {
        let mut few = [closed(&usdt(), "28.5", 120), closed(&usdt(), "-11", 60)];
        few[0].risked = Some(decimal("15"));
        let line = traded_line(&few, Some(("17.5", 2)), Some("9.12"), 3);
        assert_eq!(
            traded(&line, min_sample()),
            [
                cell("50%", Some("1 of 2"), None, true),
                cell("+17.50 USDT", None, None, false),
                cell("+28.50 USDT", Some("1 winning trade"), None, true),
                cell("−11.00 USDT", Some("1 losing trade"), None, true),
                cell(
                    "+1.90R",
                    Some("1 trade"),
                    Some("1 of unknown risk left out"),
                    true
                )
                .plain(),
                cell("2.59", Some("2 trades"), None, true),
                cell("11.00 USDT", None, None, false),
                cell("1 h 30 min", Some("2 trades"), None, true),
                cell(
                    "+$8.38",
                    Some("$9.12 of AI cost taken off"),
                    Some("3 calls of unknown cost left out"),
                    false
                ),
            ]
        );
        assert_eq!(TRADED.len(), 9);

        // From the minimum on, a figure is one to go by. An average is of
        // the trades that it is taken from: thirty that won, ten that lost.
        let mut many = vec![closed(&usdt(), "2", 45); 30];
        many.extend(vec![closed(&usdt(), "-3", 45); 10]);
        for trade in &mut many {
            trade.risked = Some(decimal("4"));
        }
        let line = traded_line(&many, Some(("30", 40)), Some("40.5"), 0);
        assert_eq!(
            traded(&line, min_sample()),
            [
                cell("75%", Some("30 of 40"), None, false),
                cell("+30.00 USDT", None, None, false),
                cell("+2.00 USDT", Some("30 winning trades"), None, false),
                cell("−3.00 USDT", Some("10 losing trades"), None, true),
                cell("+0.19R", Some("40 trades"), None, false).plain(),
                cell("2.00", Some("40 trades"), None, false),
                cell("30.00 USDT", None, None, false),
                cell("45 min", Some("40 trades"), None, false),
                // What the model cost was more than its trades made.
                cell("−$10.50", Some("$40.50 of AI cost taken off"), None, false),
            ]
        );

        // Nothing is said of a ratio to nothing, and the page says why.
        let won = traded_line(&[closed(&usdt(), "3", 10)], Some(("3", 1)), None, 2);
        let cells = traded(&won, min_sample());
        assert_eq!(cells[3], Cell::none());
        // Nor of what is not known: here of what the trade risked.
        assert_eq!(cells[4], Cell::none());
        assert_eq!(cells[5], cell("—", None, Some("No trade has lost"), false));
        // COST-003: a cost that is not known is never taken as nothing.
        assert_eq!(
            cells[8],
            cell(
                "Unknown",
                Some("The cost of its calls is not known"),
                Some("2 calls of unknown cost left out"),
                false
            )
        );
    }

    /// TXP-002: amounts of different assets are never added up. Each asset
    /// has a line of its own, and AI cost is taken off only where every
    /// trade is in US dollars.
    #[test]
    fn the_trades_of_each_asset_are_shown_apart() {
        let (btc, unrecorded) = (
            Unit::Asset("BTC".to_owned()),
            Unit::QuoteOf("ETHUSDT".to_owned()),
        );
        let mixed = [
            closed(&usdt(), "10", 60),
            closed(&btc, "0.001", 60),
            closed(&usdt(), "-4", 60),
        ];
        let line = traded_line(&mixed, Some(("6", 2)), Some("1"), 0);
        let also = |figure: &str, others: &[&str], unreliable: bool| Cell {
            others: others.iter().copied().map(shown).collect(),
            ..cell(figure, None, None, unreliable)
        };
        assert_eq!(
            traded(&line, min_sample()),
            [
                cell("67%", Some("2 of 3"), None, true),
                // Each to the places that its trades ask for.
                also("+0.001000 BTC (1 trade)", &["+6.00 USDT (2 trades)"], false),
                also(
                    "+0.001000 BTC (1 winning trade)",
                    &["+10.00 USDT (1 winning trade)"],
                    true
                ),
                // Only the trades in USDT lost.
                cell("−4.00 USDT", Some("1 losing trade"), None, true),
                Cell::none(),
                cell("2.50 in USDT", Some("2 trades"), None, true),
                also("0.000000 BTC", &["4.00 USDT"], false),
                cell("1 h", Some("3 trades"), None, true),
                // The cost is of the cycles behind all three trades: it is
                // told, and not taken from the two in USDT.
                cell(
                    "—",
                    Some("1 trade not in US dollars"),
                    Some("$1.00 of AI cost not taken off"),
                    false
                ),
            ]
        );

        // A trade that recorded no asset is set against no cost. What is
        // not known of the cost is said here too.
        let line = traded_line(&[closed(&unrecorded, "7", 5)], None, Some("1"), 2);
        let cells = traded(&line, min_sample());
        assert_eq!(
            cells[1].figure,
            shown("+7.00 in the quote asset of ETHUSDT")
        );
        assert_eq!(
            cells[8],
            cell(
                "—",
                Some("1 trade not in US dollars"),
                Some("$1.00 of AI cost not taken off. 2 calls of unknown cost left out"),
                false
            )
        );
        let line = traded_line(&[closed(&unrecorded, "7", 5)], None, None, 2);
        assert_eq!(
            traded(&line, min_sample())[8],
            cell(
                "—",
                Some("1 trade not in US dollars"),
                Some("The cost of its calls is not known. 2 calls of unknown cost left out"),
                false
            )
        );
        assert_eq!(
            dollars_in_words(&testutil::settings()),
            "USDT, USDC and FDUSD"
        );
    }

    /// TXP-002, TXP-003: the page of the trades says what it measures, and
    /// says so when no trade has closed.
    #[test]
    fn the_trading_page_tells_the_trades_of_each_role() {
        let settings = testutil::settings();
        let open = Chosen::default();
        let of = |mode: Mode, chosen: &Chosen| head(None, View::Trading, mode, chosen, &[]);
        let empty = trading_page(&settings, ADA, of(Mode::Paper, &open), &[]);
        let page = empty.render().unwrap();
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        assert!(
            page.contains(
                r#"<a href="/experience/trading?mode=paper" aria-current="page">Trading</a>"#
            ),
            "{page}"
        );
        assert!(page.contains(r#"<a href="/experience?mode=paper">Decisions</a>"#));
        assert!(
            page.contains(r#"<form method="get" action="/experience/trading" class="filters">"#)
        );
        assert!(
            page.contains("No trade has closed in Paper mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        assert!(
            page.contains("one for one: USDT, USDC and FDUSD."),
            "{page}"
        );
        assert!(page.contains("One from fewer than 30 is marked as not yet reliable."));
        assert!(page.contains("the calls that are still kept: 365 days."));
        let narrowed = Chosen {
            days: Some(30),
            ..Chosen::default()
        };
        let none = trading_page(&settings, ADA, of(Mode::Live, &narrowed), &[]);
        let page = none.render().unwrap();
        assert!(page.contains("No trade has closed in Live mode for this choice."));
        assert!(page.contains(r#"<a href="/experience/trading?mode=live">Show everything</a>"#));

        let (btc, usdt) = (Unit::Asset("BTC".to_owned()), usdt());
        let trades = [closed(&usdt, "10", 60), closed(&btc, "0.001", 60)];
        let lines = [traded_line(&trades, Some(("10", 1)), Some("1"), 0)];
        let told = trading_page(&settings, ADA, of(Mode::Paper, &open), &lines);
        let page = told.render().unwrap();
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        assert!(page.contains(r#"<h2 id="strategist">Strategist</h2>"#));
        assert!(page.contains(r#"<th scope="col" class="number">Trades</th>"#));
        for column in TRADED {
            let heading = format!(r#"<th scope="col" class="number">{column}</th>"#);
            assert_eq!(count(&page, &heading), 1, "{column}: {page}");
        }
        assert!(
            page.contains("</span>GPT</span> <small>GPT</small></th>"),
            "{page}"
        );
        let page = testutil::unlabelled(&page);
        // Each asset on a line of its own.
        assert!(
            page.contains(
                r#"<td class="number"><span class="rise">+0.001000 BTC (1 trade)</span><span class="also rise">+10.00 USDT (1 trade)</span></td>"#
            ),
            "{page}"
        );
        assert!(page.contains(r#"<span class="unreliable">Not yet reliable</span>"#));
    }

    /// What is measured of the entries of a model: `of` of them, of which
    /// 20 are measured.
    fn entries_of(of: u64) -> Entered {
        let measure = |value: &str, of| {
            Some(entries::report::Measure {
                value: decimal(value),
                of,
            })
        };
        Entered {
            entries: of,
            slippage_percent: measure("0.0512", of),
            slippage_r: measure("0.031", of - 2),
            favor_first: Rate { part: 12, of: 20 },
            against_first: Rate { part: 6, of: 20 },
            neither_first: Rate { part: 2, of: 20 },
            ambiguous: 1,
            adverse_percent: measure("0.8", 20),
            adverse_r: measure("0.45", 20),
            adverse_of_won_percent: measure("0.3", 9),
            adverse_of_won_r: measure("0.2", 9),
            stopped_early: Rate { part: 3, of: 21 },
        }
    }

    /// The entry experience of GPT as Strategist: 40 proposals, of which 38
    /// are settled. 24 opened a position, the Risk Reviewer rejected 10 and
    /// the limit entry of 4 was not filled.
    fn proposed_line() -> entries::report::Line {
        let none = Rate::default();
        entries::report::Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            proposals: 40,
            opened: Rate { part: 24, of: 38 },
            entered: entries_of(24),
            unopened: vec![
                Unopened {
                    cause: Cause::Rejected,
                    share: Rate { part: 10, of: 38 },
                    take_profit_first: Rate { part: 3, of: 8 },
                    stop_loss_first: Rate { part: 4, of: 8 },
                    neither_first: Rate { part: 1, of: 8 },
                    ambiguous: 1,
                    result_r: Some(entries::report::Measure {
                        value: decimal("-0.25"),
                        of: 8,
                    }),
                    moved_percent: Some(entries::report::Measure {
                        value: decimal("1.2"),
                        of: 8,
                    }),
                    moved_r: Some(entries::report::Measure {
                        value: decimal("0.6"),
                        of: 8,
                    }),
                },
                // None of them is judged yet.
                Unopened {
                    cause: Cause::NotFilled,
                    share: Rate { part: 4, of: 38 },
                    take_profit_first: none,
                    stop_loss_first: none,
                    neither_first: none,
                    ambiguous: 0,
                    result_r: None,
                    moved_percent: None,
                    moved_r: None,
                },
            ],
        }
    }

    /// ENX-007 to ENX-009, DXP-006: what became of the proposals of each
    /// model and how the price moved after its entries, role by role, each
    /// figure with its sample. What did not occur is labeled hypothetical
    /// (ENX-004). The form narrows by direction and entry type (ENX-010).
    #[test]
    fn the_entries_of_each_model_are_told_role_by_role() {
        use entries::report::Agreement::{Agreed, Neutral, Opposed};

        let settings = testutil::settings();
        let line = proposed_line();
        // The figures of the entries, under their names.
        let unreliable = true;
        let told = proposed_cells(&line, min_sample());
        let also = |cell: Cell, others: &[&str]| Cell {
            others: others
                .iter()
                .map(|other| Shown::from((*other).to_owned()))
                .collect(),
            ..cell
        };
        assert_eq!(
            told,
            [
                Cell {
                    bar: Some(Share {
                        share: decimal("63"),
                        hue: ProviderId::Gpt.hue(),
                    }),
                    ..cell("63%", Some("24 of 38"), None, false)
                },
                // Fewer entries have an R than have a price.
                also(
                    cell("+0.05%", Some("24 entries"), None, unreliable).plain(),
                    &["+0.03R (22 entries)"]
                ),
                cell("60%", Some("12 of 20"), None, unreliable),
                // ENX-003.
                cell("30%", Some("6 of 20"), Some("1 ambiguous"), unreliable),
                cell("10%", Some("2 of 20"), None, unreliable),
                also(
                    cell("0.80%", Some("20 entries"), None, unreliable),
                    &["0.45R"]
                ),
                also(
                    cell("0.30%", Some("9 entries"), None, unreliable),
                    &["0.20R"]
                ),
                cell("14%", Some("3 of 21"), None, unreliable),
            ]
        );
        assert_eq!(told.len(), 1 + ENTERED.len());
        // ENX-008: the proposals that the Risk Reviewer rejected.
        assert_eq!(
            unopened(&line.unopened[0], min_sample()),
            [
                cell("26%", Some("10 of 38"), None, false),
                cell("38%", Some("3 of 8"), None, unreliable),
                cell("50%", Some("4 of 8"), Some("1 ambiguous"), unreliable),
                cell("13%", Some("1 of 8"), None, unreliable),
                cell("\u{2212}0.25R", Some("8 proposals"), None, unreliable),
                also(
                    cell("1.20%", Some("8 proposals"), None, unreliable),
                    &["0.60R"]
                ),
            ]
        );
        // Nothing is said of what is not judged yet.
        let waiting = unopened(&line.unopened[1], min_sample());
        assert_eq!(waiting[0], cell("11%", Some("4 of 38"), None, false));
        assert!(waiting[1..].iter().all(|cell| *cell == Cell::none()));
        assert_eq!(waiting.len(), UNOPENED.len());

        // ENX-009: an analyst, by how its stance stood to the entries. A
        // way that it never stood has no line.
        let analyst = AnalystLine {
            role: Role::MarketAnalyst,
            subject: Subject::Provider(ProviderId::Gemini),
            by_stance: [
                (Agreed, entries_of(20)),
                (Opposed, Entered::default()),
                (Neutral, entries_of(4)),
            ],
        };
        let report = entries::report::Report {
            lines: vec![line],
            analysts: vec![analyst],
        };
        let sections = entry_sections(&report, min_sample());
        let roles: Vec<Role> = sections.iter().map(|section| section.role).collect();
        assert_eq!(roles, [Role::MarketAnalyst, Role::Strategist]);
        let stood: Vec<_> = sections[0].tables[0]
            .rows
            .iter()
            .map(|row| (row.of, row.counted, row.cells.len()))
            .collect();
        assert_eq!(stood, [("Agreed", 20, 7), ("Neutral", 4, 7)]);
        let tables: Vec<_> = sections[1]
            .tables
            .iter()
            .map(|table| {
                (
                    table.heading,
                    table.hypothetical,
                    table.by,
                    table.rows.len(),
                )
            })
            .collect();
        assert_eq!(
            tables,
            [
                (None, false, "", 1),
                (
                    Some(("unopened", "Proposals that opened no position")),
                    true,
                    "Cause",
                    2
                ),
            ]
        );

        let chosen = Chosen {
            direction: Some(Direction::Short),
            ..Chosen::default()
        };
        let head = head(
            Some((12, "Scalper")),
            View::Entries,
            Mode::Paper,
            &chosen,
            &[],
        );
        let view = entries_page(&settings, ADA, head, &report);
        let page = view.render().unwrap();
        assert!(page.contains("<title>Entry experience of Scalper · Ecnanib</title>"));
        assert!(page.contains("<h1>Provider experience of Scalper</h1>"));
        let current = "<a href=\"/agents/12/experience/entries?mode=paper&#38;direction=short\" \
                       aria-current=\"page\">Entries</a>";
        assert!(page.contains(current), "{page}");
        // The other reports are not narrowed by a direction.
        assert!(page.contains(r#"<a href="/agents/12/experience/trading?mode=paper">Trading</a>"#));
        assert!(page.contains(r#"<option value="short" selected>Short</option>"#));
        assert!(page.contains(r#"<option value="" selected>Market and limit</option>"#));
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            3,
            "{page}"
        );
        let at = |part: &str| page.find(part).unwrap_or_else(|| panic!("{part}: {page}"));
        assert!(at(r#"<h2 id="market_analyst">"#) < at(r#"<h2 id="strategist">"#));
        assert!(
            at(r#"<h2 id="strategist">"#)
                < at(r#"<h3 id="strategist-unopened">Proposals that opened no position</h3>"#)
        );
        // ENX-004: what did not occur is said to be hypothetical, over its
        // table and in the name of each of its figures.
        assert_eq!(count(&page, "<strong>Hypothetical.</strong>"), 1, "{page}");
        for column in [
            "Would reach take-profit first",
            "Would reach stop-loss first",
            "Would reach neither",
            "Hypothetical result",
            "Hypothetical move in favor",
        ] {
            let header = format!(r#"<th scope="col" class="number">{column}</th>"#);
            assert_eq!(count(&page, &header), 1, "{column}: {page}");
        }
        // In a narrow window each cell tells what it is of.
        assert!(
            page.contains(
                r#"<td class="number" data-label="Hypothetical result"><span class="fall">−0.25R</span><span class="measured">8 proposals</span><span class="unreliable">Not yet reliable</span></td>"#
            ),
            "{page}"
        );
        assert!(page.contains(r#"<td data-label="Cause">Rejected by the Risk Reviewer</td>"#));
        assert!(page.contains(r#"<td data-label="Cause">Limit entry not filled</td>"#));
        assert!(page.contains(r#"<td data-label="Stance at entry">Agreed</td>"#));
        assert!(page.contains(r#"<td class="number" data-label="Proposals">40</td>"#));
        assert!(page.contains(r#"<td class="number" data-label="Entries">4</td>"#));
        assert!(
            page.contains(
                r#"<td class="number" data-label="Entry slippage">+0.05%<span class="also ">+0.03R (22 entries)</span><span class="measured">24 entries</span><span class="unreliable">Not yet reliable</span></td>"#
            ),
            "{page}"
        );
        assert!(
            page.contains(
                r#"<td class="number" data-label="1R against first">30%<span class="measured">6 of 20</span><span class="measured">1 ambiguous</span><span class="unreliable">Not yet reliable</span></td>"#
            ),
            "{page}"
        );
        // The rule, with the settings that make it (ENX-005).
        assert!(
            page.contains(
                "shorter than the agent's timeframe: 1m candles for 15m and 1H agents, and 15m \
                 candles for 4H and 1D agents."
            ),
            "{page}"
        );
        assert!(page.contains("This is version 3 of the rule"), "{page}");
        assert!(
            page.contains("until 12 candles of the agent's timeframe after the position closed")
        );
        assert!(page.contains("within 2 candles of the agent's timeframe after the entry"));
        assert!(page.contains("One from fewer than 30 is marked as not yet reliable."));

        // ENX-012: the comparison tells an analyst by its stance.
        let no_stops = stop_losses::report::Report::default();
        let unacted = actions::report::Report::default();
        let compared = compared(&[], &[], &report, &no_stops, &[], &unacted, min_sample());
        let roles: Vec<Role> = compared.iter().map(|table| table.role).collect();
        assert_eq!(roles, [Role::MarketAnalyst, Role::Strategist]);
        let by_stance = &compared[0].groups[3];
        assert_eq!(by_stance.title, "Entry experience");
        let names: Vec<&str> = by_stance
            .measures
            .iter()
            .map(|measure| measure.name)
            .collect();
        assert_eq!(names, BY_STANCE);
        // Gemini stands second.
        let of_gemini: Vec<&Cell> = by_stance
            .measures
            .iter()
            .map(|measure| &measure.cells[1])
            .collect();
        assert_eq!(*of_gemini[0], Cell::of("20".to_owned()));
        assert_eq!(
            *of_gemini[1],
            cell("60%", Some("12 of 20"), None, unreliable)
        );
        assert_eq!(
            *of_gemini[2],
            cell("30%", Some("6 of 20"), Some("1 ambiguous"), unreliable)
        );
        assert_eq!(*of_gemini[3], Cell::of("0".to_owned()));
        assert_eq!((of_gemini[4], of_gemini[5]), (&Cell::none(), &Cell::none()));
        assert_eq!(*of_gemini[6], Cell::of("4".to_owned()));
        assert!(
            by_stance
                .measures
                .iter()
                .all(|measure| { measure.cells.len() == 4 && measure.cells[0] == Cell::none() })
        );

        // Without a proposal the page says so, in the mode that it is of.
        let nothing = entries::report::Report::default();
        let open = Chosen::default();
        let head = super::head(None, View::Entries, Mode::Live, &open, &[]);
        let page = entries_page(&settings, ADA, head, &nothing)
            .render()
            .unwrap();
        assert!(page.contains("<title>Entry experience · Ecnanib</title>"));
        assert!(
            page.contains("No proposal to open a position is recorded in Live mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        assert_eq!(count(&page, " selected>"), 7, "{page}");
        let head = super::head(None, View::Entries, Mode::Paper, &chosen, &[]);
        let page = entries_page(&settings, ADA, head, &nothing)
            .render()
            .unwrap();
        assert!(
            page.contains(
                "No proposal to open a position is recorded in Paper mode for this choice."
            ),
            "{page}"
        );
    }

    /// The stop-loss experience of GPT as Strategist: 24 stop-losses set,
    /// of which 6 were moved. Of the 15 rated closes whose stop-loss was
    /// never moved it closed 6, and of the 5 whose stop-loss was moved 2.
    fn stop_line() -> stop_losses::report::Line {
        use stop_losses::report::{AfterStop, Cut, Stopped, Unrated};

        let measure = |value: &str, of| {
            Some(entries::report::Measure {
                value: decimal(value),
                of,
            })
        };
        stop_losses::report::Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            set: 24,
            distance_percent: measure("1.25", 24),
            distance_volatility: measure("0.9", 22),
            stopped_unmoved: Stopped {
                share: Rate { part: 6, of: 15 },
                result_r: measure("-1.04", 6),
            },
            stopped_moved: Stopped {
                share: Rate { part: 2, of: 5 },
                result_r: measure("0.35", 2),
            },
            moved: 6,
            after_stop: AfterStop {
                too_tight: Rate { part: 2, of: 8 },
                protected: Rate { part: 5, of: 8 },
                neither: Rate { part: 1, of: 8 },
                ambiguous: 1,
            },
            room_used: measure("0.42", 9),
            moved_actual_r: measure("0.6", 5),
            moved_unmoved_r: measure("0.2", 5),
            cut: Cut {
                closes: 3,
                result_r: measure("-0.4", 3),
                stop_loss_first: Rate { part: 2, of: 3 },
                take_profit_first: Rate { part: 1, of: 3 },
                neither_first: Rate { part: 0, of: 3 },
                ambiguous: 0,
            },
            refused: Rate { part: 3, of: 38 },
            unrated: Unrated {
                by_user: 1,
                external: 0,
                safeguard: 1,
            },
        }
    }

    /// SLX-003 to SLX-009: the page of the stop-losses tells what is
    /// measured of each model in the two roles that a stop-loss counts for,
    /// a table for each thing that there is something of. What did not
    /// occur says so, and how the orders were carried out stands apart.
    #[test]
    fn the_stop_losses_of_each_model_are_told_role_by_role() {
        use stop_losses::report::{Cut, Execution, Unrated};

        let settings = testutil::settings();
        // A model as Risk Reviewer that approved stop-losses, none of which
        // was moved, cut or closed by anything that is not rated.
        let quiet = stop_losses::report::Line {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            moved: 0,
            moved_actual_r: None,
            moved_unmoved_r: None,
            cut: Cut::default(),
            unrated: Unrated::default(),
            ..stop_line()
        };
        let report = stop_losses::report::Report {
            lines: vec![stop_line(), quiet],
            execution: Execution {
                slippage_percent: Some(entries::report::Measure {
                    value: decimal("0.05"),
                    of: 8,
                }),
                slippage_r: Some(entries::report::Measure {
                    value: decimal("0.04"),
                    of: 8,
                }),
                safeguard: 1,
            },
        };
        let sections = stop_loss_sections(&report, min_sample());
        let roles: Vec<Role> = sections.iter().map(|section| section.role).collect();
        assert_eq!(roles, [Role::Strategist, Role::RiskReviewer]);
        let headings = |section: &Section| -> Vec<(&str, bool, &str, usize)> {
            let told = |table: &Told| {
                let heading = table.heading.map_or("", |(slug, _)| slug);
                (
                    heading,
                    table.hypothetical,
                    table.counts,
                    table.columns.len(),
                )
            };
            section.tables.iter().map(told).collect()
        };
        assert_eq!(
            headings(&sections[0]),
            [
                ("", false, "Stop-losses set", 8),
                ("stopped", false, "Closed by stop-loss", 3),
                ("cut", false, "Closes", 4),
                ("moved", true, "Moved", 2),
                ("unrated", false, "Positions", 3),
            ]
        );
        // Only what there is something of.
        assert_eq!(
            headings(&sections[1]),
            [
                ("", false, "Stop-losses set", 8),
                ("stopped", false, "Closed by stop-loss", 3),
            ]
        );
        let [main, stopped, cut, moved, unrated] = sections[0].tables.as_slice() else {
            panic!("five tables");
        };
        let row = &main.rows[0];
        assert_eq!((row.model.as_str(), row.counted), ("GPT", 24));
        assert_eq!(
            row.cells,
            [
                Cell {
                    // Two have no volatility measure on record.
                    others: vec![shown("0.90 × ATR (22 positions)")],
                    ..cell("1.25%", Some("24 positions"), None, true)
                },
                cell("8%", Some("3 of 38"), None, false),
                Cell::of("6".to_owned()),
                cell("40%", Some("6 of 15"), None, true),
                cell("\u{2212}1.04R", Some("6 positions"), None, true),
                cell("40%", Some("2 of 5"), None, true),
                cell("+0.35R", Some("2 positions"), None, true),
                cell("42%", Some("9 positions"), None, true),
            ]
        );
        // SLX-004: of the 8 that their stop-loss closed.
        assert_eq!(stopped.rows[0].counted, 8);
        assert_eq!(
            stopped.rows[0].cells,
            [
                cell("25%", Some("2 of 8"), None, true),
                cell("63%", Some("5 of 8"), Some("1 ambiguous"), true),
                cell("13%", Some("1 of 8"), None, true),
            ]
        );
        // SLX-007.
        assert_eq!(cut.rows[0].counted, 3);
        assert_eq!(
            cut.rows[0].cells,
            [
                cell("\u{2212}0.40R", Some("3 positions"), None, true),
                cell("67%", Some("2 of 3"), None, true),
                cell("33%", Some("1 of 3"), None, true),
                cell("0%", Some("0 of 3"), None, true),
            ]
        );
        // SLX-006: what occurred beside what did not.
        assert_eq!(moved.rows[0].counted, 6);
        assert_eq!(
            moved.rows[0].cells,
            [
                cell("+0.60R", Some("5 positions"), None, true),
                cell("+0.20R", Some("5 positions"), None, true),
            ]
        );
        // SLX-009: counted, and in no rate.
        assert_eq!(unrated.rows[0].counted, 2);
        assert_eq!(
            unrated.rows[0].cells,
            [
                Cell::of("1".to_owned()),
                Cell::of("0".to_owned()),
                Cell::of("1".to_owned()),
            ]
        );
        // SLX-008: how the orders were carried out is of no model.
        let execution = carried(&report.execution, min_sample()).expect("something to tell");
        assert_eq!(execution.columns, EXECUTION);
        assert_eq!(
            execution.cells,
            [
                // A distance has its sign, and no color.
                Cell {
                    others: vec![Shown::from("+0.04R".to_owned())],
                    ..cell("+0.05%", Some("8 stop-loss orders"), None, true).plain()
                },
                Cell::of("1".to_owned()),
            ]
        );
        assert!(carried(&Execution::default(), min_sample()).is_none());

        let chosen = Chosen {
            direction: Some(Direction::Short),
            ..Chosen::default()
        };
        let head = head(
            Some((12, "Scalper")),
            View::StopLosses,
            Mode::Paper,
            &chosen,
            &[],
        );
        let view = stop_losses_page(&settings, ADA, head, &report);
        let page = view.render().unwrap();
        assert!(page.contains("<title>Stop-loss experience of Scalper · Ecnanib</title>"));
        assert!(page.contains("<h1>Provider experience of Scalper</h1>"));
        let current = "<a href=\"/agents/12/experience/stop-losses?mode=paper&#38;direction=short\" \
                       aria-current=\"page\">Stop-losses</a>";
        assert!(page.contains(current), "{page}");
        // The form narrows by direction, and not by entry type.
        assert!(page.contains(r#"<select name="direction">"#), "{page}");
        assert!(!page.contains(r#"<select name="entry">"#), "{page}");
        assert!(!page.contains("Market Analyst</option>"), "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            5 + 2 + 1,
            "{page}"
        );
        for (id, heading) in [
            (
                "strategist-stopped",
                "After a stop-loss closed the position",
            ),
            ("strategist-cut", "Closed at a loss by a decision"),
            ("strategist-moved", "Stop-losses that were moved"),
            ("strategist-unrated", "Left out of the rates"),
            (
                "risk_reviewer-stopped",
                "After a stop-loss closed the position",
            ),
        ] {
            let heading = format!(r#"<h3 id="{id}">{heading}</h3>"#);
            assert_eq!(count(&page, &heading), 1, "{id}: {page}");
        }
        assert!(!page.contains(r#"id="risk_reviewer-moved""#), "{page}");
        // ENX-004: what did not occur says so, once.
        assert_eq!(count(&page, "<strong>Hypothetical.</strong>"), 1, "{page}");
        assert!(
            page.contains(r#"<th scope="col" class="number">Hypothetical unmoved result</th>"#),
            "{page}"
        );
        // SLX-008, SLX-009: apart from the record of a provider.
        assert!(
            page.contains(r#"<h2 id="execution">Execution</h2>"#),
            "{page}"
        );
        assert!(
            page.contains("This is no record of a provider: it counts for no model"),
            "{page}"
        );
        assert!(
            page.contains("No position is closed at a loss limit"),
            "{page}"
        );
        assert!(page.contains("version 3 of the rule"), "{page}");

        // Nothing yet, and nothing for a choice.
        let nothing = stop_losses::report::Report::default();
        let head = super::head(None, View::StopLosses, Mode::Live, &Chosen::default(), &[]);
        let page = stop_losses_page(&settings, ADA, head, &nothing)
            .render()
            .unwrap();
        assert!(page.contains("<title>Stop-loss experience · Ecnanib</title>"));
        assert!(
            page.contains("No stop-loss is recorded in Live mode yet."),
            "{page}"
        );
        assert!(!page.contains(r#"<h2 id="execution">"#), "{page}");
        let head = super::head(None, View::StopLosses, Mode::Live, &chosen, &[]);
        let page = stop_losses_page(&settings, ADA, head, &nothing)
            .render()
            .unwrap();
        assert!(
            page.contains("No stop-loss is recorded in Live mode for this choice."),
            "{page}"
        );
    }

    /// A line of the take-profits of a provider as Strategist.
    fn take_line() -> take_profits::report::Line {
        use take_profits::report::{AfterTake, Early, Unrated};

        let measure = |value: &str, of| {
            Some(entries::report::Measure {
                value: decimal(value),
                of,
            })
        };
        take_profits::report::Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            set: 24,
            distance_percent: measure("3.8", 24),
            planned_r: measure("1.9", 22),
            taken: Rate { part: 7, of: 20 },
            result_r: measure("0.31", 18),
            planned_of_closed_r: measure("1.85", 18),
            moved: 6,
            after_take: AfterTake {
                further_r: measure("0.45", 7),
                too_near: Rate { part: 2, of: 7 },
            },
            too_far: Rate { part: 3, of: 12 },
            kept: measure("0.62", 11),
            moved_actual_r: measure("0.6", 5),
            moved_unmoved_r: measure("0.85", 5),
            early: Early {
                closes: 4,
                result_r: measure("0.4", 4),
                take_profit_first: Rate { part: 1, of: 3 },
                stop_loss_first: Rate { part: 2, of: 3 },
                neither_first: Rate { part: 0, of: 3 },
                ambiguous: 1,
            },
            unrated: Unrated {
                by_user: 1,
                external: 1,
                safeguard: 0,
            },
        }
    }

    /// TPX-003 to TPX-009: the page of the take-profits tells what is
    /// measured of each model in the two roles that a take-profit counts
    /// for, a table for each thing that there is something of. What did not
    /// occur says so.
    #[test]
    fn the_take_profits_of_each_model_are_told_role_by_role() {
        use take_profits::report::{AfterTake, Early, Unrated};

        let settings = testutil::settings();
        // A model as Risk Reviewer that approved take-profits, none of
        // which was reached, moved, or closed early or by anything that is
        // not rated.
        let quiet = take_profits::report::Line {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            taken: Rate { part: 0, of: 20 },
            after_take: AfterTake::default(),
            moved: 0,
            moved_actual_r: None,
            moved_unmoved_r: None,
            early: Early::default(),
            unrated: Unrated::default(),
            ..take_line()
        };
        let report = [take_line(), quiet];
        let sections = take_profit_sections(&report, min_sample());
        let roles: Vec<Role> = sections.iter().map(|section| section.role).collect();
        assert_eq!(roles, [Role::Strategist, Role::RiskReviewer]);
        let headings = |section: &Section| -> Vec<(&str, bool, &str, usize)> {
            let told = |table: &Told| {
                let heading = table.heading.map_or("", |(slug, _)| slug);
                (
                    heading,
                    table.hypothetical,
                    table.counts,
                    table.columns.len(),
                )
            };
            section.tables.iter().map(told).collect()
        };
        assert_eq!(
            headings(&sections[0]),
            [
                ("", false, "Take-profits set", 7),
                ("taken", false, "Closed by take-profit", 2),
                ("early", false, "Closes", 4),
                ("moved", true, "Moved", 2),
                ("unrated", false, "Positions", 3),
            ]
        );
        // Only what there is something of.
        assert_eq!(headings(&sections[1]), [("", false, "Take-profits set", 7)]);
        let [main, taken, early, moved, unrated] = sections[0].tables.as_slice() else {
            panic!("five tables");
        };
        assert_eq!(main.columns, TAKE_PROFITS);
        let row = &main.rows[0];
        assert_eq!((row.model.as_str(), row.counted), ("GPT", 24));
        assert_eq!(
            row.cells,
            [
                // TPX-001: two have no R, and so no planned ratio.
                Cell {
                    others: vec![shown("1.90R (22 positions)")],
                    ..cell("3.80%", Some("24 positions"), None, true)
                },
                Cell::of("6".to_owned()),
                // TPX-003.
                cell("35%", Some("7 of 20"), None, true),
                cell("+0.31R", Some("18 positions"), None, true),
                // What was planned has no sign and no color.
                cell("1.85R", Some("18 positions"), None, true),
                // TPX-005, TPX-006.
                cell("25%", Some("3 of 12"), None, true),
                cell("62%", Some("11 positions"), None, true),
            ]
        );
        // TPX-004: of the 7 that their take-profit closed.
        assert_eq!(taken.rows[0].counted, 7);
        assert_eq!(
            taken.rows[0].cells,
            [
                cell("0.45R", Some("7 positions"), None, true),
                cell("29%", Some("2 of 7"), None, true),
            ]
        );
        // TPX-008.
        assert_eq!(early.rows[0].counted, 4);
        assert_eq!(
            early.rows[0].cells,
            [
                cell("+0.40R", Some("4 positions"), None, true),
                cell("33%", Some("1 of 3"), None, true),
                cell("67%", Some("2 of 3"), Some("1 ambiguous"), true),
                cell("0%", Some("0 of 3"), None, true),
            ]
        );
        // TPX-007: what occurred beside what did not.
        assert_eq!(moved.rows[0].counted, 6);
        assert_eq!(
            moved.rows[0].cells,
            [
                cell("+0.60R", Some("5 positions"), None, true),
                cell("+0.85R", Some("5 positions"), None, true),
            ]
        );
        // TPX-009: counted, and in no rate.
        assert_eq!(unrated.rows[0].counted, 2);
        assert_eq!(
            unrated.rows[0].cells,
            [
                Cell::of("1".to_owned()),
                Cell::of("1".to_owned()),
                Cell::of("0".to_owned()),
            ]
        );
        // DXP-006: from the minimum sample on, a figure is one to go by.
        let many = take_profits::report::Line {
            taken: Rate { part: 12, of: 30 },
            kept: Some(entries::report::Measure {
                value: decimal("0.625"),
                of: 30,
            }),
            ..take_line()
        };
        let cells = take_profit_cells(&many, min_sample());
        assert_eq!(cells[2], cell("40%", Some("12 of 30"), None, false));
        assert_eq!(cells[6], cell("63%", Some("30 positions"), None, false));
        // Nothing is measured of a line without a closed position.
        let open = take_profits::report::Line {
            distance_percent: None,
            planned_r: None,
            taken: Rate::default(),
            result_r: None,
            planned_of_closed_r: None,
            moved: 0,
            too_far: Rate::default(),
            kept: None,
            ..take_line()
        };
        let cells = take_profit_cells(&open, min_sample());
        assert_eq!(cells[1], Cell::of("0".to_owned()));
        for measured in [0, 2, 3, 4, 5, 6] {
            assert_eq!(cells[measured], Cell::none(), "{measured}");
        }

        let chosen = Chosen {
            direction: Some(Direction::Short),
            ..Chosen::default()
        };
        let head = head(
            Some((12, "Scalper")),
            View::TakeProfits,
            Mode::Paper,
            &chosen,
            &[],
        );
        let view = take_profits_page(&settings, ADA, head, &report);
        let page = view.render().unwrap();
        assert!(page.contains("<title>Take-profit experience of Scalper · Ecnanib</title>"));
        assert!(page.contains("<h1>Provider experience of Scalper</h1>"));
        let current = "<a href=\"/agents/12/experience/take-profits?mode=paper&#38;direction=short\" \
                       aria-current=\"page\">Take-profits</a>";
        assert!(page.contains(current), "{page}");
        assert!(page.contains(
            r#"<a href="/experience/take-profits">The take-profits of all your agents</a>"#
        ));
        // The form narrows by direction, and not by entry type.
        assert!(page.contains(r#"<select name="direction">"#), "{page}");
        assert!(!page.contains(r#"<select name="entry">"#), "{page}");
        assert!(!page.contains("Market Analyst</option>"), "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            5 + 1,
            "{page}"
        );
        for (id, heading) in [
            (
                "strategist-taken",
                "After a take-profit closed the position",
            ),
            ("strategist-early", "Closed in profit by a decision"),
            ("strategist-moved", "Take-profits that were moved"),
            ("strategist-unrated", "Left out of the rates"),
        ] {
            let heading = format!(r#"<h3 id="{id}">{heading}</h3>"#);
            assert_eq!(count(&page, &heading), 1, "{id}: {page}");
        }
        assert!(!page.contains(r#"id="risk_reviewer-taken""#), "{page}");
        assert!(!page.contains(r#"id="risk_reviewer-moved""#), "{page}");
        // ENX-004: what did not occur says so, once.
        assert_eq!(count(&page, "<strong>Hypothetical.</strong>"), 1, "{page}");
        assert!(
            page.contains(r#"<th scope="col" class="number">Hypothetical unmoved result</th>"#),
            "{page}"
        );
        // No order was carried out for a provider: that is of the
        // stop-losses.
        assert!(!page.contains(r#"<h2 id="execution">"#), "{page}");
        // The rules, with the settings that make them.
        assert!(
            page.contains(
                "shorter than the agent's timeframe: 1m candles for 15m and 1H agents, and 15m \
                 candles for 4H and 1D agents."
            ),
            "{page}"
        );
        assert!(page.contains("This is version 3 of the rule"), "{page}");
        assert!(
            page.contains(
                "it covered at least 80% of the way from the entry to the take-profit that was \
                 in force"
            ),
            "{page}"
        );
        assert!(
            page.contains(
                "in the 12 candles of the agent's timeframe after a take-profit closed a position"
            ),
            "{page}"
        );
        assert!(
            page.contains("No position is closed at a loss limit"),
            "{page}"
        );
        assert!(page.contains("One from fewer than 30 is marked as not yet reliable."));
        // Another part of the way, as it is set.
        let text =
            testutil::config_text().replace("near_miss_percent = 80", "near_miss_percent = 62.50");
        let other = crate::config::Settings::parse(&text).unwrap();
        let head = super::head(None, View::TakeProfits, Mode::Paper, &chosen, &[]);
        let page = take_profits_page(&other, ADA, head, &report)
            .render()
            .unwrap();
        assert!(
            page.contains("it covered at least 62.5% of the way"),
            "{page}"
        );

        // Nothing yet, and nothing for a choice.
        let head = super::head(None, View::TakeProfits, Mode::Live, &Chosen::default(), &[]);
        let page = take_profits_page(&settings, ADA, head, &[])
            .render()
            .unwrap();
        assert!(page.contains("<title>Take-profit experience · Ecnanib</title>"));
        assert!(
            page.contains("No take-profit is recorded in Live mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        let head = super::head(None, View::TakeProfits, Mode::Live, &chosen, &[]);
        let page = take_profits_page(&settings, ADA, head, &[])
            .render()
            .unwrap();
        assert!(
            page.contains("No take-profit is recorded in Live mode for this choice."),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/experience/take-profits?mode=live">Show everything</a>"#),
            "{page}"
        );
    }

    /// Scores of `correct`, `incorrect` and `neutral` actions, of which
    /// `ambiguous` are counted as incorrect for a candle that went both
    /// ways.
    fn scores(correct: u64, incorrect: u64, neutral: u64, ambiguous: u64) -> Scores {
        let of = correct + incorrect + neutral;
        Scores {
            correct: Rate { part: correct, of },
            incorrect: Rate {
                part: incorrect,
                of,
            },
            neutral: Rate { part: neutral, of },
            ambiguous,
        }
    }

    fn measured(value: &str, of: u64) -> Option<entries::report::Measure> {
        Some(entries::report::Measure {
            value: decimal(value),
            of,
        })
    }

    /// The action experience of GPT as Strategist: 40 decisions, 24 of them
    /// with no position and 16 with one, of which 36 are scored. Of its 14
    /// proposals other than hold, the Risk Reviewer rejected 3.
    fn acted_line() -> actions::report::Line {
        use actions::report::{Against, Contrary, OfKind, Reference};

        let none = Scores::default();
        let kind = |kind, (part, of), carried_out, not_carried_out| OfKind {
            kind,
            share: Rate { part, of },
            carried_out,
            not_carried_out,
        };
        let against = |contrary, part, scores| Against {
            contrary,
            share: Rate { part, of: 40 },
            scores,
        };
        actions::report::Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            decisions: 40,
            unfit: 2,
            scores: scores(18, 12, 6, 1),
            kinds: [
                kind(
                    Kind::OpenLong,
                    (8, 24),
                    scores(3, 1, 1, 0),
                    scores(1, 2, 0, 0),
                ),
                kind(Kind::OpenShort, (0, 24), none, none),
                kind(Kind::HoldWithout, (16, 24), scores(6, 6, 2, 1), none),
                kind(Kind::Close, (4, 16), scores(2, 1, 0, 0), none),
                kind(Kind::Adjust, (2, 16), scores(1, 0, 1, 0), none),
                kind(Kind::HoldWith, (10, 16), scores(5, 2, 2, 0), none),
            ],
            carried_out: Rate { part: 11, of: 14 },
            not_carried_out: vec![(Cause::Rejected, Rate { part: 3, of: 14 })],
            missed_percent: measured("1.25", 6),
            missed_volatility: measured("1.8", 5),
            held_r: measured("0.4", 8),
            gave_back: Rate { part: 2, of: 8 },
            against: [
                against(Contrary::HeldBack, 4, scores(1, 3, 0, 0)),
                against(Contrary::OpenedAgainst, 0, none),
                against(Contrary::HeldAgainst, 1, scores(0, 1, 0, 0)),
            ],
            closed_early: Rate { part: 1, of: 4 },
            closed_early_r: measured("-0.3", 1),
            references: [
                (Reference::NeverHolding, scores(20, 10, 6, 0)),
                (Reference::AlwaysLong, scores(15, 15, 6, 0)),
                // The decisions are on Spot: no agent can be short there.
                (Reference::AlwaysShort, none),
            ],
        }
    }

    /// The action experience of Claude as Risk Reviewer: its verdicts on
    /// those 14 proposals.
    fn review_line() -> ReviewLine {
        use actions::report::Reviewed;

        let verdicts = |action, approved, reduced, rejected| {
            let of = approved + reduced + rejected;
            Reviewed {
                action,
                approved: Rate { part: approved, of },
                reduced: Rate { part: reduced, of },
                rejected: Rate { part: rejected, of },
            }
        };
        ReviewLine {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            reviewed: 14,
            verdicts: verdicts(Action::Hold, 8, 3, 3),
            by_action: [
                verdicts(Action::OpenLong, 4, 1, 3),
                verdicts(Action::OpenShort, 0, 0, 0),
                verdicts(Action::Close, 4, 0, 0),
                verdicts(Action::Adjust, 0, 2, 0),
            ],
            by_verdict: [
                (Verdict::Approve, scores(5, 2, 1, 0)),
                (Verdict::ApproveReduced, scores(1, 1, 1, 0)),
                (Verdict::Reject, scores(1, 2, 0, 0)),
            ],
            reduction_percent: measured("50", 3),
            removed_r: measured("0.75", 1),
            rejected_opens: scores(1, 2, 0, 0),
        }
    }

    /// The action experience of those two, of Gemini as Market Analyst, and
    /// what is no provider's action beside them.
    fn acted_report() -> actions::report::Report {
        use crate::db::entity::{action_record::NoProposal, trade::ExitReason};
        use entries::report::Agreement::{Agreed, Neutral, Opposed};

        actions::report::Report {
            lines: vec![acted_line()],
            reviews: vec![review_line()],
            analysts: vec![actions::report::AnalystLine {
                role: Role::MarketAnalyst,
                subject: Subject::Provider(ProviderId::Gemini),
                by_stance: [
                    (Agreed, scores(6, 2, 1, 0)),
                    (Opposed, scores(0, 3, 0, 1)),
                    (Neutral, Scores::default()),
                ],
            }],
            uncounted: actions::report::Uncounted {
                cycles: 50,
                no_proposal: vec![(NoProposal::CallFailed, 3), (NoProposal::DoesNotFit, 2)],
                closed: vec![(ExitReason::StopLoss, 5), (ExitReason::User, 1)],
            },
        }
    }

    /// ACX-006 to ACX-013, DXP-006: what each model proposed, reviewed and
    /// gave its stance on is told role by role, each figure with its
    /// sample. What did not occur is labeled hypothetical, and what a fixed
    /// behavior would have been scored as a reference. The prices that go
    /// with an action are those of the other reports (ACX-009).
    #[test]
    fn the_actions_of_each_model_are_told_role_by_role() {
        let settings = testutil::settings();
        let unreliable = true;
        let line = acted_line();
        let lines = [&line];
        let tables = strategist_tables(&lines, min_sample());
        let headings: Vec<Option<&str>> = tables
            .iter()
            .map(|table| table.heading.map(|(slug, _)| slug))
            .collect();
        assert_eq!(
            headings,
            [
                None,
                Some("actions"),
                Some("causes"),
                Some("holds"),
                Some("against"),
                Some("references")
            ]
        );
        let [main, by_action, causes, holds, against, references] = tables.as_slice() else {
            panic!("six tables");
        };
        // ACX-006: the decisions, what they were scored as, and how many of
        // the proposals other than hold were carried out.
        assert_eq!(main.counts, "Decisions");
        assert_eq!(
            main.columns,
            [
                "Correct",
                "Incorrect",
                "Neither",
                "Carried out",
                "Did not fit",
                "Closed early"
            ]
        );
        assert_eq!(main.rows.len(), 1);
        assert_eq!(main.rows[0].counted, 40);
        assert_eq!(
            main.rows[0].cells,
            [
                Cell {
                    bar: Some(Share {
                        share: decimal("50"),
                        hue: ProviderId::Gpt.hue(),
                    }),
                    ..cell("50%", Some("18 of 36"), None, false)
                },
                // ENX-003.
                cell("33%", Some("12 of 36"), Some("1 ambiguous"), false),
                cell("17%", Some("6 of 36"), None, false),
                cell("79%", Some("11 of 14"), None, unreliable),
                // ACX-002: counted, and in no rate.
                cell("2", None, None, false),
                // ACX-009.
                Cell {
                    others: vec![Shown {
                        text: "\u{2212}0.30R on average".to_owned(),
                        tone: "fall",
                    }],
                    ..cell("25%", Some("1 of 4"), None, unreliable)
                },
            ]
        );
        // Each action that it proposed, of the decisions in its situation:
        // apart for those that were carried out and those that were not.
        let told: Vec<(&str, u64, &str)> = by_action
            .rows
            .iter()
            .map(|row| (row.of, row.counted, row.cells[0].figure.text.as_str()))
            .collect();
        assert_eq!(
            told,
            [
                ("Open long", 8, "33%"),
                ("Hold, no position", 16, "67%"),
                ("Close", 4, "25%"),
                ("Adjust", 2, "13%"),
                ("Hold, with a position", 10, "63%"),
            ]
        );
        assert_eq!(by_action.columns, BY_ACTION);
        let open_long = &by_action.rows[0].cells;
        assert_eq!(open_long[0], cell("33%", Some("8 of 24"), None, unreliable));
        assert_eq!(open_long[1], cell("60%", Some("3 of 5"), None, unreliable));
        assert_eq!(open_long[4], cell("33%", Some("1 of 3"), None, unreliable));
        assert_eq!(open_long[5], cell("67%", Some("2 of 3"), None, unreliable));
        // A hold is always carried out.
        let hold = &by_action.rows[1].cells;
        assert_eq!(
            hold[2],
            cell("43%", Some("6 of 14"), Some("1 ambiguous"), unreliable)
        );
        assert!(hold[4..].iter().all(|cell| *cell == Cell::none()));
        assert_eq!(causes.by, "Cause");
        assert_eq!(causes.rows[0].of, "Rejected by the Risk Reviewer");
        assert_eq!(
            causes.rows[0].cells,
            [cell("21%", Some("3 of 14"), None, unreliable)]
        );
        // ACX-007: the holds of both kinds.
        assert_eq!(holds.columns, HELD);
        assert_eq!(holds.rows[0].counted, 26);
        assert_eq!(
            holds.rows[0].cells,
            [
                cell("43%", Some("6 of 14"), Some("1 ambiguous"), unreliable),
                // Fewer holds have a volatility measure than have a price.
                Cell {
                    others: vec![Shown::from("1.80 × ATR (5 holds)".to_owned())],
                    ..cell("1.25%", Some("6 holds"), None, unreliable)
                },
                cell("+0.40R", Some("8 holds"), None, unreliable),
                cell("25%", Some("2 of 8"), None, unreliable),
            ]
        );
        // ACX-008: the two kinds that it has any of.
        let told: Vec<(&str, u64)> = against
            .rows
            .iter()
            .map(|row| (row.of, row.counted))
            .collect();
        assert_eq!(
            told,
            [
                ("Saw a setup, stayed out", 4),
                ("Held against its stance", 1)
            ]
        );
        assert_eq!(
            against.rows[0].cells,
            [
                cell("10%", Some("4 of 40"), None, false),
                cell("25%", Some("1 of 4"), None, unreliable),
                cell("75%", Some("3 of 4"), None, unreliable),
                cell("0%", Some("0 of 4"), None, unreliable),
            ]
        );
        // ACX-012: the model, and the references that can be scored.
        let told: Vec<(&str, u64, &str)> = references
            .rows
            .iter()
            .map(|row| (row.of, row.counted, row.cells[0].figure.text.as_str()))
            .collect();
        assert_eq!(
            told,
            [
                ("The model", 36, "50%"),
                ("Reference: never holding a position", 36, "56%"),
                ("Reference: always long", 36, "42%"),
            ]
        );

        // ACX-010: the verdicts of the Risk Reviewer, and beside the
        // proposals to open that it rejected what they would have come to.
        let review = review_line();
        let decided = Line {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            decisions: 14,
            correct: Rate { part: 9, of: 14 },
            calibration: None,
            agreement: Rate::default(),
            failures: Rate::default(),
            timeouts: Rate::default(),
            median_response_ms: None,
            cost: Cost::default(),
            rejected_lost: Rate { part: 2, of: 3 },
            rejected_won: Rate { part: 1, of: 3 },
        };
        let asked = entries::report::Line {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            ..proposed_line()
        };
        let entered = entries::report::Report {
            lines: vec![proposed_line(), asked],
            analysts: Vec::new(),
        };
        let decisions = [decided];
        let tables = review_tables(&[&review], &decisions, &entered, min_sample());
        let [main, by_action, by_verdict, reduced, rejected] = tables.as_slice() else {
            panic!("five tables");
        };
        assert_eq!(main.counts, "Reviewed");
        assert_eq!(main.rows[0].counted, 14);
        assert_eq!(
            main.rows[0].cells,
            [
                cell("57%", Some("8 of 14"), None, unreliable),
                cell("21%", Some("3 of 14"), None, unreliable),
                cell("21%", Some("3 of 14"), None, unreliable),
            ]
        );
        let told: Vec<(&str, u64)> = by_action
            .rows
            .iter()
            .map(|row| (row.of, row.counted))
            .collect();
        assert_eq!(told, [("Open long", 8), ("Close", 4), ("Adjust", 2)]);
        assert_eq!(
            by_action.rows[0].cells[2],
            cell("38%", Some("3 of 8"), None, unreliable)
        );
        let told: Vec<(&str, u64, &str)> = by_verdict
            .rows
            .iter()
            .map(|row| (row.of, row.counted, row.cells[0].figure.text.as_str()))
            .collect();
        assert_eq!(
            told,
            [
                ("Approved", 8, "63%"),
                ("Approved with reduced risk", 3, "33%"),
                ("Rejected", 3, "33%"),
            ]
        );
        // What the removed part would have come to did not occur.
        assert!(reduced.hypothetical && rejected.hypothetical);
        assert!(!main.hypothetical && !by_action.hypothetical && !by_verdict.hypothetical);
        assert_eq!(reduced.rows[0].counted, 3);
        assert_eq!(
            reduced.rows[0].cells,
            [
                cell("50%", Some("3 proposals"), None, unreliable),
                cell("+0.75R", Some("1 position"), None, unreliable),
            ]
        );
        assert_eq!(rejected.rows[0].counted, 3);
        let mut beside = SCORED.to_vec();
        beside.extend(REJECTED);
        beside.extend(&UNOPENED[1..]);
        assert_eq!(rejected.columns, beside);
        let cells = &rejected.rows[0].cells;
        assert_eq!(cells.len(), beside.len());
        assert_eq!(cells[0], cell("33%", Some("1 of 3"), None, unreliable));
        assert_eq!(cells[1], cell("67%", Some("2 of 3"), None, unreliable));
        // DXP-004, then ENX-008.
        assert_eq!(cells[3], cell("67%", Some("2 of 3"), None, unreliable));
        assert_eq!(cells[4], cell("33%", Some("1 of 3"), None, unreliable));
        assert_eq!(cells[5], cell("38%", Some("3 of 8"), None, unreliable));
        assert_eq!(
            cells[8],
            cell("\u{2212}0.25R", Some("8 proposals"), None, unreliable)
        );

        // The page.
        let report = Acted {
            actions: acted_report(),
            decisions: decisions.to_vec(),
            entered,
            stops: stop_losses::report::Report {
                lines: vec![stop_line()],
                execution: stop_losses::report::Execution::default(),
            },
            takes: vec![take_line()],
            priced: Priced::of(None, None),
        };
        let sections = action_sections(&report, min_sample());
        let roles: Vec<Role> = sections.iter().map(|section| section.role).collect();
        assert_eq!(
            roles,
            [Role::MarketAnalyst, Role::Strategist, Role::RiskReviewer]
        );
        // ACX-011: the analyst, by how its stance stood to the actions that
        // it has any of.
        let stood = &sections[0].tables[0];
        assert_eq!(stood.by, "Stance at the decision");
        let told: Vec<(&str, u64)> = stood.rows.iter().map(|row| (row.of, row.counted)).collect();
        assert_eq!(told, [("Agreed", 9), ("Opposed", 3)]);
        assert_eq!(
            stood.rows[1].cells[1],
            cell("100%", Some("3 of 3"), Some("1 ambiguous"), unreliable)
        );
        // ACX-009: the prices that go with the actions of the Strategist.
        let slugs = |section: &Section| -> Vec<&str> {
            let headed = section.tables.iter().filter_map(|table| table.heading);
            headed.map(|(slug, _)| slug).collect()
        };
        assert_eq!(
            slugs(&sections[1]),
            [
                "actions",
                "causes",
                "holds",
                "against",
                "references",
                "open",
                "unopened",
                "cut",
                "early",
                "stops-moved",
                "takes-moved"
            ]
        );
        // The Risk Reviewer has no stop-loss of its own here.
        assert_eq!(
            slugs(&sections[2]),
            [
                "actions", "verdicts", "reduced", "rejected", "open", "unopened"
            ]
        );
        let head = head(None, View::Actions, Mode::Paper, &Chosen::default(), &[]);
        let page = actions_page(&settings, ADA, head, &report)
            .render()
            .unwrap();
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        let current = r#"<a href="/experience/actions?mode=paper" aria-current="page">Actions</a>"#;
        assert!(page.contains(current), "{page}");
        assert!(page.contains("<title>Action experience · Ecnanib</title>"));
        for heading in [
            r#"<h2 id="strategist">Strategist</h2>"#,
            r#"<h3 id="strategist-actions">By action</h3>"#,
            r#"<h3 id="strategist-causes">Proposals that were not carried out</h3>"#,
            r#"<h3 id="strategist-holds">Holds</h3>"#,
            r#"<h3 id="strategist-against">Against its own stance</h3>"#,
            r#"<h3 id="strategist-references">Beside fixed behaviors</h3>"#,
            r#"<h3 id="strategist-open">With a proposal to open</h3>"#,
            r#"<h3 id="strategist-cut">With a close: closed at a loss</h3>"#,
            r#"<h3 id="strategist-early">With a close: closed in profit</h3>"#,
            r#"<h3 id="strategist-stops-moved">With an adjustment: stop-losses that were moved</h3>"#,
            r#"<h3 id="risk_reviewer-verdicts">By verdict</h3>"#,
            r#"<h3 id="risk_reviewer-reduced">Approved with reduced risk</h3>"#,
            r#"<h3 id="risk_reviewer-rejected">Rejected proposals to open</h3>"#,
            r#"<h2 id="apart">No provider's action</h2>"#,
            r#"<h3 id="apart-unproposed">Cycles without a valid proposal</h3>"#,
            r#"<h3 id="apart-closed">Positions that no decision closed</h3>"#,
        ] {
            assert_eq!(count(&page, heading), 1, "{heading}: {page}");
        }
        // 1 table of the analyst, 12 of the Strategist, 7 of the Risk
        // Reviewer, and 2 of no provider.
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            22,
            "{page}"
        );
        // ACX-012, ENX-004: what is a reference and what did not occur say
        // so.
        assert_eq!(count(&page, "<strong>References.</strong>"), 1, "{page}");
        assert_eq!(count(&page, "<strong>Hypothetical.</strong>"), 6, "{page}");
        assert!(page.contains("<td data-label=\"Behavior\">Reference: always long</td>"));
        assert!(
            page.contains(
                r#"These are the figures of the <a href="/experience/entries?mode=paper">Entries</a> report"#
            ),
            "{page}"
        );
        // ACX-002, ACX-013: counted, and of no model.
        let plain = testutil::unlabelled(&page);
        let apart = section(&plain, "apart");
        assert!(apart.contains("Of the 50 decision cycles"), "{apart}");
        for column in [
            "A call failed",
            "Did not fit the situation",
            "Stop-loss",
            "Closed by you",
        ] {
            let head = format!(r#"<th scope="col" class="number">{column}</th>"#);
            assert_eq!(count(apart, &head), 1, "{column}: {apart}");
        }
        for figure in ["3", "2", "5", "1"] {
            let cell = format!(r#"<td class="number">{figure}</td>"#);
            assert_eq!(count(apart, &cell), 1, "{figure}: {apart}");
        }
        // The rule, with the settings that make it. A page writes an
        // apostrophe of what it is given as a reference.
        let rule = actions::scoring::in_words(&settings.experience).replace('\'', "&#39;");
        assert!(
            page.contains(&format!("<p>{rule} This is version 1 of the rule")),
            "{page}"
        );
        assert!(page.contains("within 2 candles of the agent's timeframe after their entry"));
        assert!(page.contains("One from fewer than 30 is marked as not yet reliable."));

        // ACX-014: narrowed to one action or one situation, the page shows
        // the prices that go with it alone.
        let opens = Priced::of(Some(Action::OpenLong), None);
        assert_eq!(
            opens,
            Priced {
                opens: true,
                closes: false,
                adjustments: false
            }
        );
        assert_eq!(
            Priced::opened(Some(Action::OpenLong)),
            Some(Direction::Long)
        );
        assert_eq!(
            Priced::opened(Some(Action::OpenShort)),
            Some(Direction::Short)
        );
        assert_eq!(Priced::opened(Some(Action::Hold)), None);
        assert_eq!(Priced::opened(None), None);
        let with_position = Priced::of(None, Some(Situation::Long));
        assert_eq!(
            with_position,
            Priced {
                opens: false,
                closes: true,
                adjustments: true
            }
        );
        let without = Priced::of(None, Some(Situation::NoPosition));
        assert!(without.opens && !without.closes && !without.adjustments);
        let closes = Priced::of(Some(Action::Close), Some(Situation::Short));
        assert!(!closes.opens && closes.closes && !closes.adjustments);
        // No price goes with a hold, and none with what does not fit.
        for none in [
            Priced::of(Some(Action::Hold), None),
            Priced::of(Some(Action::OpenLong), Some(Situation::Long)),
            Priced::of(Some(Action::Close), Some(Situation::NoPosition)),
        ] {
            assert!(!none.opens && !none.closes && !none.adjustments);
        }
        let report = Acted {
            priced: closes,
            ..report
        };
        let sections = action_sections(&report, min_sample());
        assert_eq!(
            slugs(&sections[1]),
            [
                "actions",
                "causes",
                "holds",
                "against",
                "references",
                "cut",
                "early"
            ]
        );

        // Nothing is recorded: the page says so, and how it is measured.
        let nothing = Acted {
            actions: actions::report::Report::default(),
            decisions: Vec::new(),
            entered: entries::report::Report::default(),
            stops: stop_losses::report::Report::default(),
            // An older position has no action: it makes no table here.
            takes: vec![take_line()],
            priced: Priced::of(None, None),
        };
        let open = Chosen::default();
        let head = super::head(None, View::Actions, Mode::Live, &open, &[]);
        let page = actions_page(&settings, ADA, head, &nothing)
            .render()
            .unwrap();
        assert!(
            page.contains("No action is recorded in Live mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        assert!(!page.contains(r#"id="apart""#), "{page}");
        for all in ["All actions", "With and without a position"] {
            let option = format!(r#"<option value="" selected>{all}</option>"#);
            assert_eq!(count(&page, &option), 1, "{all}: {page}");
        }
        let narrowed = Chosen {
            action: Some(Action::Adjust),
            ..Chosen::default()
        };
        let agent = Some((12, "Scalper"));
        let head = super::head(agent, View::Actions, Mode::Live, &narrowed, &[]);
        let page = actions_page(&settings, ADA, head, &nothing)
            .render()
            .unwrap();
        assert!(page.contains("No action is recorded in Live mode for this choice."));
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience/actions?mode=live">Show everything</a>"#
            )
        );
        assert!(
            page.contains(r#"<a href="/experience/actions">The actions of all your agents</a>"#)
        );
        assert!(page.contains(r#"<option value="adjust" selected>Adjust</option>"#));
    }

    /// TXP-006, ENX-012, SLX-010, TPX-010, ACX-014: the four providers stand
    /// side by side in each role, on their decisions, on their actions, on
    /// their trades, on their entries, on their stop-losses and on their
    /// take-profits. Where a provider has nothing to measure, the page says
    /// nothing of it.
    #[test]
    fn the_four_providers_stand_side_by_side_in_each_role() {
        let settings = testutil::settings();
        let none = Rate::default();
        let decided = Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            decisions: 45,
            correct: Rate { part: 28, of: 45 },
            calibration: None,
            agreement: Rate { part: 9, of: 30 },
            failures: Rate { part: 1, of: 50 },
            timeouts: Rate { part: 0, of: 50 },
            median_response_ms: Some(1500),
            cost: Cost {
                known: Some(decimal("0.9")),
                unpriced_calls: 0,
                decisions: 45,
            },
            rejected_lost: none,
            rejected_won: none,
        };
        let reviewed = Line {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            rejected_lost: Rate { part: 2, of: 3 },
            ..decided.clone()
        };
        let trades = [closed(&usdt(), "28.5", 120), closed(&usdt(), "-11", 60)];
        let traded = traded_line(&trades, Some(("17.5", 2)), Some("9.12"), 0);
        let entered = entries::report::Report {
            lines: vec![proposed_line()],
            analysts: Vec::new(),
        };
        let stops = stop_losses::report::Report {
            lines: vec![stop_line()],
            execution: stop_losses::report::Execution::default(),
        };
        let takes = [take_line()];
        let lines = [decided, reviewed];
        // No analyst is measured here.
        let acted = actions::report::Report {
            analysts: Vec::new(),
            ..acted_report()
        };
        let tables = compared(
            &lines,
            &[traded],
            &entered,
            &stops,
            &takes,
            &acted,
            min_sample(),
        );
        let roles: Vec<Role> = tables.iter().map(|table| table.role).collect();
        assert_eq!(roles, [Role::Strategist, Role::RiskReviewer]);

        let strategist = &tables[0];
        let providers: Vec<String> = strategist
            .providers
            .iter()
            .map(Service::to_string)
            .collect();
        assert_eq!(providers, ["Claude", "Gemini", "GPT", "Grok"]);
        let [decisions, actions, trading, entries, stopped, taken] = strategist.groups.as_slice()
        else {
            panic!("six groups");
        };
        let names = |group: &Group| -> Vec<&str> {
            group.measures.iter().map(|measure| measure.name).collect()
        };
        assert_eq!(
            names(decisions),
            [
                "Decisions",
                "Correct",
                "Confidence",
                "Agreement",
                "Failures",
                "Timeouts",
                "Median response",
                "Cost per decision"
            ]
        );
        assert_eq!(
            names(trading),
            [
                "Trades",
                "Won",
                "Net result",
                "Average win",
                "Average loss",
                "In risk units",
                "Profit factor",
                "Maximum drawdown",
                "Average holding time",
                "After AI cost"
            ]
        );
        // A cell for each provider, in the order of the columns: GPT is the
        // third.
        for measure in decisions.measures.iter().chain(&trading.measures) {
            assert_eq!(measure.cells.len(), 4, "{}", measure.name);
            for other in [0, 1, 3] {
                assert_eq!(measure.cells[other], Cell::none(), "{}", measure.name);
            }
        }
        assert_eq!(decisions.measures[0].cells[2], Cell::of("45".to_owned()));
        assert_eq!(
            decisions.measures[1].cells[2],
            Cell {
                // In the hue of its provider.
                bar: Some(Share {
                    share: decimal("62"),
                    hue: ProviderId::Gpt.hue(),
                }),
                ..cell("62%", Some("28 of 45"), None, false)
            }
        );
        assert_eq!(trading.measures[0].cells[2], Cell::of("2".to_owned()));
        assert_eq!(
            trading.measures[9].cells[2],
            cell("+$8.38", Some("$9.12 of AI cost taken off"), None, false)
        );
        // ACX-014: the Strategist by what it proposed.
        assert_eq!(actions.title, "Action experience");
        assert_eq!(names(actions), ACTIONS_PROPOSED);
        for measure in &actions.measures {
            assert_eq!(measure.cells.len(), 4, "{}", measure.name);
            for other in [0, 1, 3] {
                assert_eq!(measure.cells[other], Cell::none(), "{}", measure.name);
            }
        }
        let of_gpt: Vec<&Cell> = actions
            .measures
            .iter()
            .map(|measure| &measure.cells[2])
            .collect();
        assert_eq!(*of_gpt[0], Cell::of("40".to_owned()));
        assert_eq!(*of_gpt[1], cell("50%", Some("18 of 36"), None, false));
        assert_eq!(
            *of_gpt[2],
            cell("33%", Some("12 of 36"), Some("1 ambiguous"), false)
        );
        assert_eq!(*of_gpt[4], cell("79%", Some("11 of 14"), None, true));
        assert_eq!(
            *of_gpt[5],
            cell("43%", Some("6 of 14"), Some("1 ambiguous"), true)
        );
        assert_eq!(*of_gpt[6], cell("25%", Some("2 of 8"), None, true));
        assert_eq!(*of_gpt[7], cell("10%", Some("4 of 40"), None, false));
        assert_eq!(*of_gpt[8], cell("0%", Some("0 of 40"), None, false));
        assert_eq!(*of_gpt[9], cell("3%", Some("1 of 40"), None, false));
        // ACX-012: the references. Nobody can be short on Spot.
        assert_eq!(*of_gpt[11], cell("56%", Some("20 of 36"), None, false));
        assert_eq!(*of_gpt[12], cell("42%", Some("15 of 36"), None, false));
        assert_eq!(*of_gpt[13], Cell::none());
        // DXP-004: the Risk Reviewer is measured by what it rejected too,
        // and none of its trades has closed.
        let reviewer = &tables[1];
        // ACX-010: and by its verdicts.
        let verdicts = &reviewer.groups[1];
        assert_eq!(names(verdicts), ACTIONS_REVIEWED);
        let of_claude: Vec<&Cell> = verdicts
            .measures
            .iter()
            .map(|measure| &measure.cells[0])
            .collect();
        assert_eq!(*of_claude[0], Cell::of("14".to_owned()));
        assert_eq!(*of_claude[1], cell("57%", Some("8 of 14"), None, true));
        assert_eq!(*of_claude[3], cell("21%", Some("3 of 14"), None, true));
        assert_eq!(*of_claude[4], cell("63%", Some("5 of 8"), None, true));
        assert_eq!(*of_claude[6], cell("33%", Some("1 of 3"), None, true));
        assert_eq!(*of_claude[7], cell("50%", Some("3 proposals"), None, true));
        let measures = &reviewer.groups[0].measures;
        assert_eq!(measures.len(), 10);
        assert_eq!(measures[8].name, "Rejected, would have lost");
        assert_eq!(
            measures[8].cells[0],
            cell("67%", Some("2 of 3"), None, true)
        );
        let traded = &reviewer.groups[2].measures;
        assert!(traded.iter().all(|measure| {
            measure.cells.len() == 4 && measure.cells.iter().all(|cell| *cell == Cell::none())
        }));
        // ENX-012: the Strategist by what became of its proposals, with
        // each cause for which a proposal of a provider opened no position.
        assert_eq!(entries.title, "Entry experience");
        let mut named = vec!["Proposals", "Opened"];
        named.extend(ENTERED);
        named.extend(["Rejected by the Risk Reviewer", "Limit entry not filled"]);
        assert_eq!(names(entries), named);
        assert_eq!(entries.measures[0].cells[2], Cell::of("40".to_owned()));
        assert_eq!(entries.measures[1].cells[2].figure.text, "63%");
        // ENX-004: what a rejected proposal would have reached is labeled
        // hypothetical.
        assert_eq!(
            entries.measures[9].cells[2],
            cell(
                "26%",
                Some("10 of 38"),
                Some("Hypothetical: take-profit first in 3 of 8"),
                false
            )
        );
        assert_eq!(
            entries.measures[10].cells[2],
            cell("11%", Some("4 of 38"), None, false)
        );
        assert!(
            entries
                .measures
                .iter()
                .all(|measure| { measure.cells.len() == 4 && measure.cells[0] == Cell::none() })
        );
        // No proposal counts for a provider as Risk Reviewer here.
        let reviewed = &reviewer.groups[3].measures;
        assert_eq!(reviewed.len(), 2 + ENTERED.len());
        assert!(reviewed.iter().all(|measure| {
            measure.cells.len() == 4 && measure.cells.iter().all(|cell| *cell == Cell::none())
        }));
        // SLX-010: the stop-losses of a provider, in the two roles that a
        // stop-loss counts for.
        let mut stop_names = vec!["Stop-losses set"];
        stop_names.extend(STOP_LOSSES);
        stop_names.extend(STOPS_COMPARED);
        assert_eq!(names(stopped), stop_names);
        assert_eq!(
            (stopped.title, stopped.slug),
            ("Stop-loss experience", "stop-losses")
        );
        let of_gpt: Vec<&Cell> = stopped
            .measures
            .iter()
            .map(|measure| &measure.cells[2])
            .collect();
        assert_eq!(*of_gpt[0], Cell::of("24".to_owned()));
        assert_eq!(
            *of_gpt[1],
            Cell {
                others: vec![shown("0.90 × ATR (22 positions)")],
                ..cell("1.25%", Some("24 positions"), None, true)
            }
        );
        assert_eq!(*of_gpt[2], cell("8%", Some("3 of 38"), None, false));
        assert_eq!(*of_gpt[3], Cell::of("6".to_owned()));
        assert_eq!(*of_gpt[4], cell("40%", Some("6 of 15"), None, true));
        assert_eq!(*of_gpt[9], cell("25%", Some("2 of 8"), None, true));
        assert_eq!(
            *of_gpt[10],
            cell("63%", Some("5 of 8"), Some("1 ambiguous"), true)
        );
        assert_eq!(*of_gpt[12], Cell::of("3".to_owned()));
        assert_eq!(
            *of_gpt[13],
            cell("\u{2212}0.40R", Some("3 positions"), None, true)
        );
        assert!(
            stopped
                .measures
                .iter()
                .all(|measure| { measure.cells.len() == 4 && measure.cells[0] == Cell::none() })
        );
        let stopped = &reviewer.groups[4].measures;
        assert_eq!(stopped.len(), stop_names.len());
        assert!(stopped.iter().all(|measure| {
            measure.cells.len() == 4 && measure.cells.iter().all(|cell| *cell == Cell::none())
        }));
        // TPX-010: the take-profits of a provider, in the same two roles.
        let mut take_names = vec!["Take-profits set"];
        take_names.extend(TAKE_PROFITS);
        take_names.extend(TAKES_COMPARED);
        assert_eq!(names(taken), take_names);
        assert_eq!(
            (taken.title, taken.slug),
            ("Take-profit experience", "take-profits")
        );
        let of_gpt: Vec<&Cell> = taken
            .measures
            .iter()
            .map(|measure| &measure.cells[2])
            .collect();
        assert_eq!(*of_gpt[0], Cell::of("24".to_owned()));
        assert_eq!(
            *of_gpt[1],
            Cell {
                others: vec![shown("1.90R (22 positions)")],
                ..cell("3.80%", Some("24 positions"), None, true)
            }
        );
        assert_eq!(*of_gpt[2], Cell::of("6".to_owned()));
        assert_eq!(*of_gpt[3], cell("35%", Some("7 of 20"), None, true));
        assert_eq!(*of_gpt[8], cell("0.45R", Some("7 positions"), None, true));
        assert_eq!(*of_gpt[9], cell("29%", Some("2 of 7"), None, true));
        assert_eq!(*of_gpt[10], Cell::of("4".to_owned()));
        assert_eq!(*of_gpt[11], cell("+0.40R", Some("4 positions"), None, true));
        assert_eq!(*of_gpt[13], cell("+0.85R", Some("5 positions"), None, true));
        assert!(
            taken
                .measures
                .iter()
                .all(|measure| { measure.cells.len() == 4 && measure.cells[0] == Cell::none() })
        );
        let taken = &reviewer.groups[5].measures;
        assert_eq!(taken.len(), take_names.len());
        assert!(taken.iter().all(|measure| {
            measure.cells.len() == 4 && measure.cells.iter().all(|cell| *cell == Cell::none())
        }));
        // A role that nobody held has no table.
        let nothing = entries::report::Report::default();
        let no_stops = stop_losses::report::Report::default();
        let unacted = actions::report::Report::default();
        let none = compared(&[], &[], &nothing, &no_stops, &[], &unacted, min_sample());
        assert!(none.is_empty());
        // A take-profit alone makes a role one that was held.
        let of_takes = compared(
            &[],
            &[],
            &nothing,
            &no_stops,
            &takes,
            &unacted,
            min_sample(),
        );
        let roles: Vec<Role> = of_takes.iter().map(|table| table.role).collect();
        assert_eq!(roles, [Role::Strategist]);
        // An analyst sets no stop-loss and no take-profit: its table has
        // no such group.
        let analyst = Line {
            role: Role::MarketAnalyst,
            ..lines[0].clone()
        };
        let of_analyst = compared(
            &[analyst],
            &[],
            &nothing,
            &stops,
            &takes,
            &unacted,
            min_sample(),
        );
        let slugs: Vec<&str> = of_analyst[0]
            .groups
            .iter()
            .map(|group| group.slug)
            .collect();
        assert_eq!(slugs, ["decisions", "actions", "trading", "entries"]);

        let head = head(
            Some((12, "Scalper")),
            View::Comparison,
            Mode::Paper,
            &Chosen::default(),
            &[],
        );
        let view = ComparisonPage {
            account: Some(ADA),
            head,
            tables,
            rule: experience::scoring::in_words(&settings.experience),
            action_rule: actions::scoring::in_words(&settings.experience),
            min_sample: 30,
            dollars: dollars_in_words(&settings),
            calls_days: 365,
        };
        let page = view.render().unwrap();
        assert!(page.contains("<h1>Provider experience of Scalper</h1>"));
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience/comparison?mode=paper" aria-current="page">Comparison</a>"#
            ),
            "{page}"
        );
        assert_eq!(
            count(&page, r#"<table class="experience compared cards">"#),
            2,
            "{page}"
        );
        for provider in ProviderId::ALL {
            let column = format!(
                r#"<th scope="col" class="number"><span class="holder"><span class="key {}"></span>{}</span></th>"#,
                provider.hue(),
                provider.name()
            );
            assert_eq!(count(&page, &column), 2, "{provider}: {page}");
            // In a narrow window each cell tells whose it is.
            let cells = format!(r#"<td class="number" data-label="{}">"#, provider.name());
            let stops = 1 + STOP_LOSSES.len() + STOPS_COMPARED.len();
            let takes = 1 + TAKE_PROFITS.len() + TAKES_COMPARED.len();
            let levels = stops + takes;
            let acted = (ACTIONS_PROPOSED.len(), ACTIONS_REVIEWED.len());
            let (strategist, reviewer) = (
                8 + acted.0 + 10 + 11 + levels,
                10 + acted.1 + 10 + 9 + levels,
            );
            assert_eq!(
                count(&page, &cells),
                strategist + reviewer,
                "{provider}: {page}"
            );
        }
        let page = testutil::unlabelled(&page);
        for (id, title) in [
            ("strategist-decisions", "Decision experience"),
            ("strategist-trading", "Trading experience"),
            ("risk_reviewer-decisions", "Decision experience"),
            ("risk_reviewer-trading", "Trading experience"),
            ("strategist-entries", "Entry experience"),
            ("risk_reviewer-entries", "Entry experience"),
            ("strategist-stop-losses", "Stop-loss experience"),
            ("risk_reviewer-stop-losses", "Stop-loss experience"),
        ] {
            let group = format!(r#"<th scope="rowgroup" colspan="5" id="{id}">{title}</th>"#);
            assert_eq!(count(&page, &group), 1, "{id}: {page}");
        }
        assert!(page.contains(r#"<th scope="row">Profit factor</th>"#));
        assert!(
            page.contains(
                r#"<td class="number"><svg class="share" aria-hidden="true"><rect class="teal" width="62%" height="8" rx="2"/></svg>62%<span class="measured">28 of 45</span></td>"#
            ),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/agents/12/experience?mode=paper">Decisions</a> report"#)
        );
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience/entries?mode=paper">Entries</a> report"#
            ),
            "{page}"
        );
        assert!(
            page.contains("Hypothetical: take-profit first in 3 of 8"),
            "{page}"
        );
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience/stop-losses?mode=paper">Stop-losses</a> report"#
            ),
            "{page}"
        );
        assert!(
            page.contains(r#"<th scope="row">Moved: hypothetical unmoved result</th>"#),
            "{page}"
        );
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience/take-profits?mode=paper">Take-profits</a> report"#
            ),
            "{page}"
        );
        assert!(
            page.contains(r#"<th scope="row">Closed by take-profit: too near</th>"#),
            "{page}"
        );
        let group = r#"<th scope="rowgroup" colspan="5" id="strategist-take-profits">Take-profit experience</th>"#;
        assert_eq!(count(&page, group), 1, "{page}");
        let empty = comparison_page(
            &settings,
            ADA,
            super::head(None, View::Comparison, Mode::Live, &Chosen::default(), &[]),
            (&[], &[]),
            &nothing,
            (&no_stops, &[]),
            &unacted,
        );
        let page = empty.render().unwrap();
        assert!(
            page.contains("Nothing is recorded in Live mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    async fn get(
        state: &AppState,
        path: &str,
        token: Option<&str>,
    ) -> (StatusCode, HeaderMap, String) {
        let request = testutil::page(path, token);
        let (status, headers, page) = testutil::send(state.clone(), request).await;
        (status, headers, plain(&page))
    }

    /// `page` without what its cells show beside their figures: the names of
    /// their columns, and the bars that are drawn of the shares.
    fn plain(page: &str) -> String {
        let bar = regex::Regex::new(r#"<svg class="share".*?</svg>"#).unwrap();
        bar.replace_all(&testutil::unlabelled(page), "")
            .into_owned()
    }

    /// Signs up at the page. Returns the session token and the account.
    async fn signed_up(state: &AppState, email: &str) -> (String, user::Model) {
        let fields = [("email", email), ("password", PASSWORD), testutil::ACCEPTED];
        let request = testutil::form("/sign-up", None, &fields);
        let (status, headers, body) = testutil::send(state.clone(), request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap();
        (
            testutil::session_token(&headers).unwrap(),
            user.expect("the account exists"),
        )
    }

    /// The part of a page under the heading with `id`.
    fn section<'a>(page: &'a str, id: &str) -> &'a str {
        let labelled = format!(r#"<section aria-labelledby="{id}">"#);
        let from = page
            .find(&labelled)
            .unwrap_or_else(|| panic!("{id}: {page}"));
        let length = page[from..].find("</section>").expect("the section ends");
        &page[from..from + length]
    }

    /// The row of the model named `model` in `section`.
    fn row<'a>(section: &'a str, model: &str) -> &'a str {
        let head = format!("</span>{model}</span> <small>");
        let from = section
            .find(&head)
            .unwrap_or_else(|| panic!("{model}: {section}"));
        let length = section[from..].find("</tr>").expect("the row ends");
        &section[from..from + length]
    }

    /// DXP-003 to DXP-006, DXP-008: a user reads the report of all their
    /// agents and of one, in Paper and in Live, narrowed as the address
    /// says. Another user's experience is not theirs (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_experience_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let Seeded {
            state,
            agent,
            second,
            graces,
            team,
            ..
        } = seeded_for(state, account, other).await;
        let [gemini, _, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience", agent.id);

        // Nobody reads it without a session.
        for path in ["/experience", of_agent.as_str()] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // An address that names no mode is of Live, the first of the two
        // tabs.
        let (status, _, page) = get(&state, "/experience", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        let live = page.find(r#"<a href="/experience?mode=live" aria-current="page">Live</a>"#);
        let paper = page.find(r#"<a href="/experience?mode=paper">Paper</a>"#);
        assert!(live.is_some() && live < paper, "{page}");

        // All of Ada's agents, on paper.
        let (status, headers, page) = get(&state, "/experience?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<a href="/experience">Providers</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        // A table for each role that was asked, in the order of the roles.
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("market_analyst") < at("strategist"));
        assert!(at("strategist") < at("risk_reviewer"));
        assert_eq!(at("sentiment_news_analyst"), None);
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            3,
            "{page}"
        );
        // The Strategist was held by two models. DXP-004: only the Risk
        // Reviewer is measured by what it rejected.
        let strategist = section(&page, "strategist");
        assert_eq!(count(strategist, r#"<th scope="row">"#), 2, "{strategist}");
        assert!(strategist.find(&claude.display_name) < strategist.find(&gpt.display_name));
        assert!(!strategist.contains("would have"), "{strategist}");
        let shared = row(strategist, &gpt.display_name);
        assert!(shared.contains("<small>GPT</small>"), "{shared}");
        assert!(shared.contains(r#"<td class="number">8</td>"#), "{shared}");
        assert!(
            shared.contains(&figure("60%", &["3 of 5"], true)),
            "{shared}"
        );
        // Nothing of Grace's agent is in it.
        assert!(!page.contains("SOLUSDT"), "{page}");
        for pair in ["BTCUSDT", "ETHUSDT"] {
            let option = format!(r#"<option value="{pair}">{pair}</option>"#);
            assert_eq!(count(&page, &option), 1, "{page}");
        }

        // One agent. The page of the agent leads here.
        let (status, _, page) = get(&state, &of_agent, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let tab = format!(r#"<a href="{of_agent}?mode=paper" aria-current="page">Paper</a>"#);
        assert!(page.contains(&tab), "{page}");
        let strategist = section(&page, "strategist");
        assert_eq!(count(strategist, r#"<th scope="row">"#), 1, "{strategist}");
        let measured = row(strategist, &gpt.display_name);
        for cell in [
            r#"<td class="number">7</td>"#.to_owned(),
            figure("50%", &["2 of 4"], true),
            figure(
                "80% stated, 67% correct",
                &["2 of 3", "13 points too sure"],
                true,
            ),
            figure("40%", &["2 of 5"], true),
            figure("33%", &["3 of 9"], true),
            figure("11%", &["1 of 9"], true),
            figure("1.5 s", &["9 calls"], false),
            figure(
                "$0.02",
                &["6 decisions", "3 calls of unknown cost left out"],
                false,
            ),
        ] {
            assert_eq!(count(measured, &cell), 1, "{cell}: {measured}");
        }
        assert_eq!(count(measured, "<td"), 8, "{measured}");
        // A model whose calls are no longer kept.
        let analyst = row(section(&page, "market_analyst"), &gemini.display_name);
        assert!(
            analyst.contains(&figure("100%", &["1 of 1"], true)),
            "{analyst}"
        );
        assert_eq!(
            count(analyst, r#"<td class="number">—</td>"#),
            4,
            "{analyst}"
        );
        // DXP-004: what the Risk Reviewer rejected.
        let reviewer = section(&page, "risk_reviewer");
        for column in ["Rejected, would have lost", "Rejected, would have won"] {
            let heading = format!(r#"<th scope="col" class="number">{column}</th>"#);
            assert_eq!(count(reviewer, &heading), 1, "{reviewer}");
        }
        let judged = row(reviewer, &claude.display_name);
        assert_eq!(count(judged, "<td"), 10, "{judged}");
        assert_eq!(
            count(judged, &figure("33%", &["1 of 3"], true)),
            2,
            "{judged}"
        );
        assert!(
            judged.contains(&figure("75%", &["3 of 4"], true)),
            "{judged}"
        );
        assert!(judged.contains("10 points too cautious"), "{judged}");

        // DXP-008: Live is another report.
        let live = format!("{of_agent}?mode=live");
        let (status, _, page) = get(&state, &live, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        let tab = format!(r#"<a href="{live}" aria-current="page">Live</a>"#);
        assert!(page.contains(&tab), "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">1</td>"#),
            "{measured}"
        );
        assert!(measured.contains(&figure("$0.50", &["1 decision"], false)));
        let (_, _, page) = get(&state, "/experience?mode=live", Some(&grace)).await;
        assert!(
            page.contains("Nothing is recorded in Live mode yet."),
            "{page}"
        );

        // DXP-005: narrowed by what the address names.
        let narrowed = "/experience?mode=paper&role=risk_reviewer&market=spot&timeframe=1H\
                        &pair=BTCUSDT&period=";
        let (status, _, page) = get(&state, narrowed, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        assert!(page.contains(r#"<h2 id="risk_reviewer">Risk Reviewer</h2>"#));
        for option in [
            r#"<option value="risk_reviewer" selected>Risk Reviewer</option>"#,
            r#"<option value="spot" selected>Spot</option>"#,
            r#"<option value="1H" selected>1H</option>"#,
            r#"<option value="BTCUSDT" selected>BTCUSDT</option>"#,
            r#"<option value="" selected>All time</option>"#,
        ] {
            assert_eq!(count(&page, option), 1, "{option}: {page}");
        }
        // The other tab is the same choice in the other mode.
        let other_tab = "<a href=\"/experience?mode=live&#38;role=risk_reviewer&#38;market=spot\
                         &#38;timeframe=1H&#38;pair=BTCUSDT\">Live</a>";
        assert!(page.contains(other_tab), "{page}");
        let elsewhere = "/experience?mode=paper&market=futures&timeframe=4H&pair=ETHUSDT";
        let (_, _, page) = get(&state, elsewhere, Some(&ada)).await;
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        let moved = row(section(&page, "strategist"), &gpt.display_name);
        assert!(moved.contains(r#"<td class="number">1</td>"#), "{moved}");
        let (status, _, page) = get(&state, "/experience?period=90", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains(r#"<option value="90" selected>Last 90 days</option>"#));
        let of_second = format!("/agents/{}/experience?pair=ETHUSDT", second.id);

        // What names nothing does not exist: a value that is none, a pair
        // that there is no experience of, and an agent that is not theirs.
        let of_graces = format!("/agents/{}/experience", graces.id);
        for path in [
            "/experience?mode=both",
            "/experience?role=trader",
            "/experience?market=margin",
            "/experience?timeframe=2H",
            "/experience?period=14",
            "/experience?pair=BTC-USDT",
            "/experience?pair=SOLUSDT",
            of_second.as_str(),
            of_graces.as_str(),
            "/agents/0/experience",
            "/agents/first/experience",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's.
        let (status, _, page) = get(&state, &of_graces, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Hers</h1>"),
            "{page}"
        );
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        assert!(page.contains(r#"<option value="SOLUSDT">SOLUSDT</option>"#));
        // The strip above it names the pair of her own agent.
        let report = crate::web::tests::main_of(&page);
        assert!(!report.contains("BTCUSDT"), "{report}");
        let (status, _, _) = get(&state, &of_agent, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// TXP-002, TXP-003, TXP-006: a user reads what the trades of their
    /// agents came to for each model, and the four providers side by side,
    /// of all their agents and of one, in Paper and in Live, narrowed as the
    /// address says. Another user's trades are not theirs (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_trades_and_the_comparison_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let seeded = seeded_for(state, account, other).await;
        seed_trades(&seeded).await;
        let Seeded {
            state,
            agent,
            graces,
            team,
            ..
        } = seeded;
        let [gemini, _, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience", agent.id);
        let (trading, comparison) = (
            format!("{of_agent}/trading"),
            format!("{of_agent}/comparison"),
        );

        // Nobody reads them without a session.
        for path in [
            "/experience/trading",
            "/experience/comparison",
            trading.as_str(),
            comparison.as_str(),
        ] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // The trades of one agent, on paper: the mode that it is in.
        let (status, headers, page) = get(&state, &trading, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let current = format!(r#"<a href="{trading}?mode=paper" aria-current="page">Trading</a>"#);
        assert!(page.contains(&current), "{page}");
        assert!(page.contains(&format!(r#"<a href="{of_agent}?mode=paper">Decisions</a>"#)));
        assert!(page.contains(&format!(
            r#"<a href="{comparison}?mode=paper">Comparison</a>"#
        )));
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        // TXP-001: a table for each role of the cycles that opened a trade.
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("market_analyst") < at("strategist"));
        assert!(at("strategist") < at("risk_reviewer"));
        assert_eq!(at("sentiment_news_analyst"), None);
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            3,
            "{page}"
        );
        // TXP-002: the two trades that the Strategist proposed and that
        // closed. The one that is still open is not counted.
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        for cell in [
            r#"<td class="number">2</td>"#.to_owned(),
            figure("50%", &["1 of 2"], true),
            figure("+17.50 USDT", &[], false),
            figure("+28.50 USDT", &["1 winning trade"], true),
            figure("−11.00 USDT", &["1 losing trade"], true),
            figure("2.59", &["2 trades"], true),
            figure("11.00 USDT", &[], false),
            figure("1 h 30 min", &["2 trades"], true),
            figure(
                "+$8.38",
                &[
                    "$9.12 of AI cost taken off",
                    "3 calls of unknown cost left out",
                ],
                false,
            ),
        ] {
            assert_eq!(count(measured, &cell), 1, "{cell}: {measured}");
        }
        assert_eq!(count(measured, "<td"), 10, "{measured}");
        // The Risk Reviewer approved the same two, and cost less.
        let approved = row(section(&page, "risk_reviewer"), &claude.display_name);
        assert!(
            approved.contains(&figure("+$17.48", &["$0.0250 of AI cost taken off"], false)),
            "{approved}"
        );
        // COST-003: a model none of whose calls is kept has no known cost.
        let analyst = row(section(&page, "market_analyst"), &gemini.display_name);
        assert!(
            analyst.contains(&figure(
                "Unknown",
                &["The cost of its calls is not known"],
                false
            )),
            "{analyst}"
        );
        assert!(
            analyst.contains(&figure("—", &["No trade has lost"], false)),
            "{analyst}"
        );

        // All of Ada's agents. The trade of the second agent recorded no
        // asset: it has a line of its own, and is set against no cost.
        let (status, _, page) = get(&state, "/experience/trading?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">3</td>"#),
            "{measured}"
        );
        assert!(
            measured.contains(&figure("67%", &["2 of 3"], true)),
            "{measured}"
        );
        assert!(
            measured.contains(
                r#"<td class="number"><span class="rise">+17.50 USDT (2 trades)</span><span class="also rise">+6.00 in the quote asset of BTCUSDT (1 trade)</span></td>"#
            ),
            "{measured}"
        );
        assert!(
            measured.contains(&figure(
                "—",
                &[
                    "1 trade not in US dollars",
                    "$9.14 of AI cost not taken off. 3 calls of unknown cost left out"
                ],
                false
            )),
            "{measured}"
        );
        // Nothing of Grace's agent is in it.
        assert!(!page.contains("−100 USDT"), "{page}");
        assert!(!page.contains("SOLUSDT"), "{page}");

        // TXP-003: Live is another report.
        let live = format!("{trading}?mode=live");
        let (status, _, page) = get(&state, &live, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(&figure("+4.00 USDT", &[], false)),
            "{measured}"
        );
        assert!(
            measured.contains(&figure("+$3.50", &["$0.50 of AI cost taken off"], false)),
            "{measured}"
        );

        // Narrowed by what the address names: a role, and a period that no
        // trade closed in.
        let narrowed = format!("{trading}?mode=paper&role=risk_reviewer&pair=BTCUSDT");
        let (status, _, page) = get(&state, &narrowed, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        assert!(page.contains(r#"<h2 id="risk_reviewer">Risk Reviewer</h2>"#));
        assert!(page.contains(r#"<option value="risk_reviewer" selected>Risk Reviewer</option>"#));
        let elsewhere = "/experience/trading?mode=paper&market=futures";
        let (status, _, page) = get(&state, elsewhere, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("No trade has closed in Paper mode for this choice."),
            "{page}"
        );

        // TXP-006: the four providers side by side, on both.
        let (status, _, page) = get(&state, &comparison, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience compared cards">"#),
            3,
            "{page}"
        );
        let strategist = section(&page, "strategist");
        let columns: Vec<usize> = ["Claude", "Gemini", "GPT", "Grok"]
            .iter()
            .map(|provider| {
                let column = format!("</span>{provider}</span></th>");
                strategist
                    .find(&column)
                    .unwrap_or_else(|| panic!("{provider}: {strategist}"))
            })
            .collect();
        assert!(columns.is_sorted(), "{strategist}");
        // The row of what is measured, as the cells of the four providers.
        let measure = |section: &str, name: &str| -> Vec<String> {
            let head = format!(r#"<th scope="row">{name}</th>"#);
            let from = section
                .find(&head)
                .unwrap_or_else(|| panic!("{name}: {section}"));
            let length = section[from..].find("</tr>").expect("the row ends");
            section[from..from + length]
                .split("<td")
                .skip(1)
                .map(|cell| format!("<td{}", cell.trim_end()))
                .collect()
        };
        let nothing = figure("—", &[], false);
        let decisions = measure(strategist, "Decisions");
        assert_eq!(
            decisions,
            [
                nothing.clone(),
                nothing.clone(),
                r#"<td class="number">7</td>"#.to_owned(),
                nothing.clone()
            ]
        );
        assert_eq!(
            measure(strategist, "Correct")[2],
            figure("50%", &["2 of 4"], true)
        );
        assert_eq!(
            measure(strategist, "Trades")[2],
            r#"<td class="number">2</td>"#
        );
        assert_eq!(
            measure(strategist, "Net result"),
            [
                nothing.clone(),
                nothing.clone(),
                figure("+17.50 USDT", &[], false),
                nothing.clone()
            ]
        );
        assert_eq!(
            measure(strategist, "Profit factor")[2],
            figure("2.59", &["2 trades"], true)
        );
        // Claude held the Risk Reviewer, and Gemini the Market Analyst.
        let reviewer = section(&page, "risk_reviewer");
        assert_eq!(
            measure(reviewer, "Rejected, would have lost")[0],
            figure("33%", &["1 of 3"], true)
        );
        assert_eq!(
            measure(reviewer, "After AI cost")[0],
            figure("+$17.48", &["$0.0250 of AI cost taken off"], false)
        );
        let analyst = section(&page, "market_analyst");
        assert_eq!(
            measure(analyst, "Won")[1],
            figure("100%", &["1 of 1"], true)
        );
        assert!(!strategist.contains("Rejected, would have"), "{strategist}");
        // Across all agents Claude was Strategist once, beside GPT.
        let (status, _, page) = get(&state, "/experience/comparison?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let strategist = section(&page, "strategist");
        let decisions = measure(strategist, "Decisions");
        assert_eq!(decisions[0], r#"<td class="number">1</td>"#);
        assert_eq!(decisions[2], r#"<td class="number">8</td>"#);
        assert_eq!(measure(strategist, "Trades")[0], nothing);
        assert_eq!(
            measure(strategist, "Trades")[2],
            r#"<td class="number">3</td>"#
        );

        // What names nothing does not exist: a report that is none, a value
        // that is none, and an agent that is not theirs.
        let of_graces = format!("/agents/{}/experience", graces.id);
        let (hers, compared) = (
            format!("{of_graces}/trading"),
            format!("{of_graces}/comparison"),
        );
        let no_report = format!("{of_agent}/trades");
        for path in [
            "/experience/trades",
            "/experience/decisions",
            "/experience/trading?mode=both",
            "/experience/comparison?period=14",
            "/experience/trading?pair=SOLUSDT",
            no_report.as_str(),
            hers.as_str(),
            compared.as_str(),
            "/agents/0/experience/trading",
            "/agents/first/experience/comparison",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's.
        let (status, _, page) = get(&state, &hers, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        assert!(page.contains(&figure("−100.00 USDT", &[], false)), "{page}");
        assert!(
            page.contains(&figure("−$101.00", &["$1.00 of AI cost taken off"], false)),
            "{page}"
        );
        let (status, _, _) = get(&state, &trading, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// SLX-003 to SLX-010: a user reads what became of the stop-losses of
    /// all their agents and of one, in Paper and in Live, narrowed as the
    /// address says, and beside the other experience in the comparison.
    /// Another user's stop-losses are not theirs (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_stop_losses_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let seeded = seeded_for(state, account, other).await;
        seed_trades(&seeded).await;
        seed_entries(&seeded).await;
        seed_stop_losses(&seeded).await;
        let Seeded {
            state,
            agent,
            graces,
            team,
            ..
        } = seeded;
        let [_, grok, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience/stop-losses", agent.id);
        let tables = |page: &str| count(page, r#"<table class="experience cards">"#);

        // Nobody reads them without a session.
        for path in ["/experience/stop-losses", of_agent.as_str()] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // The stop-losses of all of Ada's agents, on paper.
        let (status, headers, page) =
            get(&state, "/experience/stop-losses?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        let current =
            r#"<a href="/experience/stop-losses?mode=paper" aria-current="page">Stop-losses</a>"#;
        assert!(page.contains(current), "{page}");
        assert!(page.contains(r#"<a href="/experience/entries?mode=paper">Entries</a>"#));
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        // The two roles that a stop-loss counts for, and no analyst.
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("strategist") < at("risk_reviewer"));
        assert!(at("risk_reviewer") < at("execution"));
        assert!(at("execution") < at("measured"));
        assert_eq!(at("market_analyst"), None);
        // For each role the stop-losses that were set, those that closed a
        // position and those that were moved, and how they were carried out.
        assert_eq!(tables(&page), 3 + 3 + 1, "{page}");

        // SLX-002, SLX-003: the Strategist that proposed both positions has
        // the one whose stop-loss nobody moved, which closed it.
        let strategist = section(&page, "strategist");
        let (set, further) = strategist
            .split_once(r#"<h3 id="strategist-stopped">"#)
            .expect("the stop-outs");
        let (stopped, moved) = further
            .split_once(r#"<h3 id="strategist-moved">"#)
            .expect("the moves");
        let proposed = row(set, &gpt.display_name);
        let distance = r#"<td class="number">2.51%<span class="also ">0.50 × ATR</span><span class="measured">1 position</span><span class="unreliable">Not yet reliable</span></td>"#;
        for cell in [
            r#"<td class="number">1</td>"#.to_owned(),
            distance.to_owned(),
            // SLX-008: of its five proposals whose outcome is known.
            figure("20%", &["1 of 5"], true),
            r#"<td class="number">0</td>"#.to_owned(),
            figure("100%", &["1 of 1"], true),
            figure("\u{2212}1.10R", &["1 position"], true),
        ] {
            assert!(proposed.contains(&cell), "{cell}: {proposed}");
        }
        // The one that moved the other stop-loss last has that position,
        // which its take-profit closed.
        let last_mover = row(set, &grok.display_name);
        let distance = r#"<td class="number">2.00%<span class="also ">0.50 × ATR</span><span class="measured">1 position</span><span class="unreliable">Not yet reliable</span></td>"#;
        for cell in [
            distance.to_owned(),
            figure("0%", &["0 of 1"], true),
            // SLX-005.
            figure("25%", &["1 position"], true),
        ] {
            assert!(last_mover.contains(&cell), "{cell}: {last_mover}");
        }
        // One stop-loss set, and one moved.
        assert_eq!(count(last_mover, r#"<td class="number">1</td>"#), 2);
        // SLX-004: after the stop-out the price went a further 1R against
        // the position, in a candle that reached the take-profit too.
        assert!(!stopped.contains(&grok.display_name), "{stopped}");
        let afterwards = row(stopped, &gpt.display_name);
        for cell in [
            figure("0%", &["0 of 1"], true),
            figure("100%", &["1 of 1", "1 ambiguous"], true),
        ] {
            assert!(afterwards.contains(&cell), "{cell}: {afterwards}");
        }
        // SLX-006: what occurred beside what did not, which is said.
        assert!(moved.contains("<strong>Hypothetical.</strong>"), "{moved}");
        assert_eq!(count(strategist, "<strong>Hypothetical.</strong>"), 1);
        assert!(!moved.contains(&gpt.display_name), "{moved}");
        let beside = row(moved, &grok.display_name);
        for cell in [
            // 1.425R, rounded to the even digit as every figure is.
            figure("+1.42R", &["1 position"], true),
            figure("+1.50R", &["1 position"], true),
        ] {
            assert!(beside.contains(&cell), "{cell}: {beside}");
        }
        // The Risk Reviewer approved both.
        let reviewer = section(&page, "risk_reviewer");
        let approved = row(reviewer, &claude.display_name);
        assert!(
            approved.contains(r#"<td class="number">2</td>"#),
            "{approved}"
        );
        assert!(
            approved.contains(&figure("20%", &["1 of 5"], true)),
            "{approved}"
        );
        // SLX-008: how the stop-loss order was filled is of no model.
        let execution = section(&page, "execution");
        let slipped = r#"<td class="number">+0.20%<span class="also ">+0.08R</span><span class="measured">1 stop-loss order</span><span class="unreliable">Not yet reliable</span></td>"#;
        assert!(execution.contains(slipped), "{execution}");
        assert!(
            execution.contains("This is no record of a provider"),
            "{execution}"
        );
        // SLX-009.
        let measured = section(&page, "measured");
        assert!(
            measured.contains("No position is closed at a loss limit"),
            "{measured}"
        );
        assert!(
            measured.contains("This is version 3 of the rule"),
            "{measured}"
        );

        // DXP-008: with real funds, one position, which is open.
        let (status, _, page) = get(&state, "/experience/stop-losses?mode=live", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        assert_eq!(tables(&page), 2, "{page}");
        assert_eq!(page.find(r#"<h2 id="execution">"#), None);
        let live = row(section(&page, "strategist"), &gpt.display_name);
        assert!(live.contains(r#"<td class="number">1</td>"#), "{live}");
        assert!(live.contains(&figure("0%", &["0 of 1"], true)), "{live}");

        // Of one agent.
        let (status, _, page) = get(&state, &of_agent, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let current =
            format!(r#"<a href="{of_agent}?mode=paper" aria-current="page">Stop-losses</a>"#);
        assert!(page.contains(&current), "{page}");
        assert!(page.contains(
            r#"<a href="/experience/stop-losses">The stop-losses of all your agents</a>"#
        ));
        assert_eq!(tables(&page), 3 + 3 + 1, "{page}");

        // SLX-010: narrowed by direction and by role, and not by the type
        // of the entry.
        let short = "/experience/stop-losses?mode=paper&direction=short";
        let (status, _, page) = get(&state, short, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"<option value="short" selected>Short</option>"#));
        assert!(!page.contains(r#"name="entry""#), "{page}");
        let strategist = section(&page, "strategist");
        assert!(!strategist.contains(&grok.display_name), "{strategist}");
        let shorts = row(strategist, &gpt.display_name);
        assert!(
            shorts.contains(&figure("50%", &["1 of 2"], true)),
            "{shorts}"
        );
        let other_tab =
            "<a href=\"/experience/stop-losses?mode=live&#38;direction=short\">Live</a>";
        assert!(page.contains(other_tab), "{page}");
        let long = "/experience/stop-losses?mode=paper&direction=long&role=risk_reviewer";
        let (status, _, page) = get(&state, long, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(">Both roles</option>"), "{page}");
        assert!(!page.contains("Market Analyst</option>"), "{page}");
        assert_eq!(page.find(r#"<h2 id="strategist">"#), None, "{page}");
        // No stop-loss order of a long was filled.
        assert_eq!(page.find(r#"<h2 id="execution">"#), None, "{page}");
        let longs = row(section(&page, "risk_reviewer"), &claude.display_name);
        assert!(longs.contains(&figure("0%", &["0 of 1"], true)), "{longs}");
        // A choice that only another report offers narrows nothing here.
        let others = "/experience/stop-losses?mode=paper&entry=limit&role=market_analyst";
        let (status, _, page) = get(&state, others, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(tables(&page), 3 + 3 + 1, "{page}");

        // SLX-010: the comparison sets the providers side by side on their
        // stop-losses too.
        let (status, _, page) = get(&state, "/experience/comparison?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let group = r#"<th scope="rowgroup" colspan="5" id="strategist-stop-losses">Stop-loss experience</th>"#;
        assert!(page.contains(group), "{page}");
        let strategist = section(&page, "strategist");
        for measure in [
            "Stop-losses set",
            "Median distance",
            "Stopped out: too tight",
        ] {
            let named = format!(r#"<th scope="row">{measure}</th>"#);
            assert!(strategist.contains(&named), "{measure}: {strategist}");
        }
        // No stop-loss counts for an analyst.
        let analyst = section(&page, "market_analyst");
        assert!(!analyst.contains("Stop-loss experience"), "{analyst}");

        // What names nothing does not exist: a value that is none, and an
        // agent that is not theirs.
        let hers = format!("/agents/{}/experience/stop-losses", graces.id);
        for path in [
            "/experience/stop-losses?direction=up",
            "/experience/stop-losses?mode=both",
            "/experience/stop-losses?pair=SOLUSDT",
            hers.as_str(),
            "/agents/0/experience/stop-losses",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's: her one proposal was
        // refused before the service recorded for which rule, and tells
        // nothing of a stop-loss.
        let (status, _, page) = get(&state, &hers, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("No stop-loss is recorded in Paper mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        let (status, _, _) = get(&state, &of_agent, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// TPX-003 to TPX-010: a user reads what became of the take-profits of
    /// their own agents, model by model in the two roles that a take-profit
    /// counts for, of all their agents or of one, in one mode, narrowed by
    /// direction. The comparison tells it by provider. Another user's are
    /// not there (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_take_profits_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let seeded = seeded_for(state, account, other).await;
        seed_trades(&seeded).await;
        seed_entries(&seeded).await;
        seed_stop_losses(&seeded).await;
        seed_take_profits(&seeded).await;
        let Seeded {
            state,
            agent,
            graces,
            team,
            ..
        } = seeded;
        let [_, grok, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience/take-profits", agent.id);
        let tables = |page: &str| count(page, r#"<table class="experience cards">"#);
        let distance = |percent: &str, planned: &str, positions: &str| {
            format!(
                r#"<td class="number">{percent}<span class="also ">{planned}</span><span class="measured">{positions}</span><span class="unreliable">Not yet reliable</span></td>"#
            )
        };

        // Nobody reads them without a session.
        for path in ["/experience/take-profits", of_agent.as_str()] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // The take-profits of all of Ada's agents, on paper.
        let (status, headers, page) =
            get(&state, "/experience/take-profits?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        let current =
            r#"<a href="/experience/take-profits?mode=paper" aria-current="page">Take-profits</a>"#;
        assert!(page.contains(current), "{page}");
        assert!(page.contains(r#"<a href="/experience/stop-losses?mode=paper">Stop-losses</a>"#));
        assert!(page.contains(r#"<a href="/experience/comparison?mode=paper">Comparison</a>"#));
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        // The two roles that a take-profit counts for, and no analyst.
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("strategist") < at("risk_reviewer"));
        assert!(at("risk_reviewer") < at("measured"));
        assert_eq!(at("market_analyst"), None);
        assert_eq!(at("execution"), None);
        // For each role the take-profits that were set, those that closed a
        // position and those that were moved.
        assert_eq!(tables(&page), 3 + 3, "{page}");

        // TPX-002, TPX-003: the Strategist that proposed both positions has
        // the one whose take-profit nobody moved, which closed it.
        let strategist = section(&page, "strategist");
        let (set, further) = strategist
            .split_once(r#"<h3 id="strategist-taken">"#)
            .expect("the take-profits that were reached");
        let (taken, moved) = further
            .split_once(r#"<h3 id="strategist-moved">"#)
            .expect("the moves");
        let proposed = row(set, &gpt.display_name);
        for cell in [
            r#"<td class="number">1</td>"#.to_owned(),
            // TPX-001: 4 of 100, of an R of 2.
            distance("4.00%", "2.00R", "1 position"),
            r#"<td class="number">0</td>"#.to_owned(),
            figure("100%", &["1 of 1"], true),
            // 1.425R, rounded to the even digit as every figure is.
            figure("+1.42R", &["1 position"], true),
            figure("2.00R", &["1 position"], true),
            // TPX-006: 2.85 a unit, of a move of 4.
            figure("71%", &["1 position"], true),
        ] {
            assert!(proposed.contains(&cell), "{cell}: {proposed}");
        }
        // TPX-005: no close of it is one that missed its take-profit.
        assert_eq!(count(proposed, r#"<td class="number">—</td>"#), 1);
        // The one that moved the other take-profit last has that position,
        // which its stop-loss closed after the price had nearly reached
        // the take-profit.
        let last_mover = row(set, &grok.display_name);
        for cell in [
            distance("3.52%", "1.40R", "1 position"),
            figure("0%", &["0 of 1"], true),
            figure("\u{2212}1.10R", &["1 position"], true),
            figure("1.40R", &["1 position"], true),
            figure("100%", &["1 of 1"], true),
        ] {
            assert!(last_mover.contains(&cell), "{cell}: {last_mover}");
        }
        // One take-profit set, and one moved. It kept nothing.
        assert_eq!(count(last_mover, r#"<td class="number">1</td>"#), 2);
        assert_eq!(count(last_mover, r#"<td class="number">—</td>"#), 1);
        // TPX-004: after the take-profit the price went a further 1.25R.
        assert!(!taken.contains(&grok.display_name), "{taken}");
        let afterwards = row(taken, &gpt.display_name);
        for cell in [
            figure("1.25R", &["1 position"], true),
            figure("100%", &["1 of 1"], true),
        ] {
            assert!(afterwards.contains(&cell), "{cell}: {afterwards}");
        }
        // TPX-007: what occurred beside what did not, which is said.
        assert!(moved.contains("<strong>Hypothetical.</strong>"), "{moved}");
        assert_eq!(count(strategist, "<strong>Hypothetical.</strong>"), 1);
        assert!(!moved.contains(&gpt.display_name), "{moved}");
        let beside = row(moved, &grok.display_name);
        for cell in [
            figure("\u{2212}1.10R", &["1 position"], true),
            figure("+1.30R", &["1 position"], true),
        ] {
            assert!(beside.contains(&cell), "{cell}: {beside}");
        }
        // The Risk Reviewer approved both.
        let reviewer = section(&page, "risk_reviewer");
        let approved = row(reviewer, &claude.display_name);
        for cell in [
            r#"<td class="number">2</td>"#.to_owned(),
            distance("3.52%", "1.40R", "2 positions"),
            figure("50%", &["1 of 2"], true),
            figure("+0.16R", &["2 positions"], true),
            figure("1.70R", &["2 positions"], true),
            figure("100%", &["1 of 1"], true),
            figure("71%", &["1 position"], true),
        ] {
            assert!(approved.contains(&cell), "{cell}: {approved}");
        }
        // TPX-005, TPX-009: the rules, as the settings make them.
        let measured = section(&page, "measured");
        assert!(
            measured.contains("it covered at least 80% of the way from the entry"),
            "{measured}"
        );
        assert!(
            measured.contains("No position is closed at a loss limit"),
            "{measured}"
        );
        assert!(
            measured.contains("This is version 3 of the rule"),
            "{measured}"
        );

        // DXP-008: with real funds, one position, which is open.
        let (status, _, page) = get(&state, "/experience/take-profits?mode=live", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        assert_eq!(tables(&page), 2, "{page}");
        let live = row(section(&page, "strategist"), &gpt.display_name);
        assert!(live.contains(r#"<td class="number">1</td>"#), "{live}");
        assert!(live.contains(r#"<td class="number">0</td>"#), "{live}");

        // Of one agent.
        let (status, _, page) = get(&state, &of_agent, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let current =
            format!(r#"<a href="{of_agent}?mode=paper" aria-current="page">Take-profits</a>"#);
        assert!(page.contains(&current), "{page}");
        assert!(page.contains(
            r#"<a href="/experience/take-profits">The take-profits of all your agents</a>"#
        ));
        assert_eq!(tables(&page), 3 + 3, "{page}");
        // The page of the agent leads here.
        let records = format!("/agents/{}?tab=experience", agent.id);
        let (status, _, page) = get(&state, &records, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains(&format!(r#"<a href="{of_agent}">take-profits</a>"#)),
            "{page}"
        );

        // TPX-010: narrowed by direction and by role, and not by the type
        // of the entry.
        let short = "/experience/take-profits?mode=paper&direction=short";
        let (status, _, page) = get(&state, short, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"<option value="short" selected>Short</option>"#));
        assert!(!page.contains(r#"name="entry""#), "{page}");
        let strategist = section(&page, "strategist");
        assert!(!strategist.contains(&gpt.display_name), "{strategist}");
        let shorts = row(strategist, &grok.display_name);
        assert!(
            shorts.contains(&figure("100%", &["1 of 1"], true)),
            "{shorts}"
        );
        // Its take-profit closed no short: main table and moves alone.
        assert_eq!(tables(&page), 2 + 2, "{page}");
        let other_tab =
            "<a href=\"/experience/take-profits?mode=live&#38;direction=short\">Live</a>";
        assert!(page.contains(other_tab), "{page}");
        let long = "/experience/take-profits?mode=paper&direction=long&role=risk_reviewer";
        let (status, _, page) = get(&state, long, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(">Both roles</option>"), "{page}");
        assert!(!page.contains("Market Analyst</option>"), "{page}");
        assert_eq!(page.find(r#"<h2 id="strategist">"#), None, "{page}");
        let longs = row(section(&page, "risk_reviewer"), &claude.display_name);
        assert!(
            longs.contains(&figure("100%", &["1 of 1"], true)),
            "{longs}"
        );
        assert!(
            longs.contains(&distance("4.00%", "2.00R", "1 position")),
            "{longs}"
        );
        // A choice that only another report offers narrows nothing here.
        let others = "/experience/take-profits?mode=paper&entry=limit&role=market_analyst";
        let (status, _, page) = get(&state, others, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(tables(&page), 3 + 3, "{page}");

        // TPX-010: the comparison sets the providers side by side on their
        // take-profits too.
        let (status, _, page) = get(&state, "/experience/comparison?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        for role in ["strategist", "risk_reviewer"] {
            let group = format!(
                r#"<th scope="rowgroup" colspan="5" id="{role}-take-profits">Take-profit experience</th>"#
            );
            assert!(page.contains(&group), "{role}: {page}");
        }
        let strategist = section(&page, "strategist");
        let (_, takes) = strategist
            .split_once(r#"id="strategist-take-profits""#)
            .expect("the take-profits");
        for measure in [
            "Take-profits set",
            "Median distance",
            "Closed by take-profit",
            "Planned reward-to-risk",
            "Too far",
            "Kept of the best move",
            "Closed by take-profit: too near",
            "Closed early in profit",
            "Moved: hypothetical unmoved result",
        ] {
            let named = format!(r#"<th scope="row">{measure}</th>"#);
            assert_eq!(count(takes, &named), 1, "{measure}: {takes}");
        }
        // The Strategists of GPT and of Grok, and no other provider.
        assert!(
            takes.contains(&distance("4.00%", "2.00R", "1 position")),
            "{takes}"
        );
        assert!(
            takes.contains(&distance("3.52%", "1.40R", "1 position")),
            "{takes}"
        );
        assert!(
            page.contains(
                r#"<a href="/experience/take-profits?mode=paper">Take-profits</a> report"#
            ),
            "{page}"
        );
        // No take-profit counts for an analyst.
        let analyst = section(&page, "market_analyst");
        assert!(!analyst.contains("Take-profit experience"), "{analyst}");

        // What names nothing does not exist: a value that is none, and an
        // agent that is not theirs.
        let hers = format!("/agents/{}/experience/take-profits", graces.id);
        for path in [
            "/experience/take-profits?direction=up",
            "/experience/take-profits?mode=both",
            "/experience/take-profits?pair=SOLUSDT",
            "/experience/take_profits",
            hers.as_str(),
            "/agents/0/experience/take-profits",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's: her one proposal
        // opened no position, so no take-profit of hers was set.
        let (status, _, page) = get(&state, &hers, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("No take-profit is recorded in Paper mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        let (status, _, _) = get(&state, &of_agent, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// ENX-007 to ENX-010, ENX-012: a user reads what became of the entries
    /// of all their agents and of one, in Paper and in Live, narrowed as the
    /// address says, and beside the other experience in the comparison.
    /// Another user's entries are not theirs (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_entries_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let seeded = seeded_for(state, account, other).await;
        seed_trades(&seeded).await;
        seed_entries(&seeded).await;
        let Seeded {
            state,
            agent,
            graces,
            team,
            ..
        } = seeded;
        let [gemini, _, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience/entries", agent.id);

        // Nobody reads them without a session.
        for path in ["/experience/entries", of_agent.as_str()] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // The entries of all of Ada's agents, on paper.
        let (status, headers, page) =
            get(&state, "/experience/entries?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        let current = r#"<a href="/experience/entries?mode=paper" aria-current="page">Entries</a>"#;
        assert!(page.contains(current), "{page}");
        assert!(page.contains(r#"<a href="/experience/trading?mode=paper">Trading</a>"#));
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        // A table for the analyst, and two each for the Strategist and the
        // Risk Reviewer: their proposals, and those that opened no position.
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("market_analyst") < at("strategist"));
        assert!(at("strategist") < at("risk_reviewer"));
        assert_eq!(at("sentiment_news_analyst"), None);
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            5,
            "{page}"
        );
        // ENX-007: six proposals of the Strategist, of which five are
        // settled and two opened a position.
        let strategist = section(&page, "strategist");
        let measured = row(strategist, &gpt.display_name);
        let slipped = r#"<td class="number">+0.25%<span class="also ">+0.10R</span><span class="measured">2 entries</span><span class="unreliable">Not yet reliable</span></td>"#;
        let adverse = r#"<td class="number">0.50%<span class="also ">0.25R</span><span class="measured">2 entries</span><span class="unreliable">Not yet reliable</span></td>"#;
        let of_won = r#"<td class="number">0.50%<span class="also ">0.25R</span><span class="measured">1 entry</span><span class="unreliable">Not yet reliable</span></td>"#;
        for cell in [
            r#"<td class="number">6</td>"#.to_owned(),
            figure("40%", &["2 of 5"], true),
            slipped.to_owned(),
            figure("50%", &["1 of 2"], true),
            // ENX-003.
            figure("50%", &["1 of 2", "1 ambiguous"], true),
            figure("0%", &["0 of 2"], true),
            adverse.to_owned(),
            of_won.to_owned(),
        ] {
            assert!(measured.contains(&cell), "{cell}: {measured}");
        }
        // ENX-008, ENX-004: the three that the Risk Reviewer rejected, and
        // what they would have come to, which is said to be hypothetical.
        assert!(
            strategist
                .contains(r#"<h3 id="strategist-unopened">Proposals that opened no position</h3>"#),
            "{strategist}"
        );
        assert!(
            strategist.contains("<strong>Hypothetical.</strong>"),
            "{strategist}"
        );
        let (_, unopened) = strategist
            .split_once(r#"<h3 id="strategist-unopened">"#)
            .unwrap();
        let rejected = row(unopened, &gpt.display_name);
        for cell in [
            "<td>Rejected by the Risk Reviewer</td>".to_owned(),
            r#"<td class="number">3</td>"#.to_owned(),
            figure("60%", &["3 of 5"], true),
            figure("33%", &["1 of 3"], true),
            figure("+0.30R", &["3 proposals"], true),
            r#"<td class="number">1.00%<span class="also ">0.50R</span><span class="measured">3 proposals</span><span class="unreliable">Not yet reliable</span></td>"#.to_owned(),
        ] {
            assert!(rejected.contains(&cell), "{cell}: {rejected}");
        }
        // The Risk Reviewer was asked about five of them.
        let reviewed = row(section(&page, "risk_reviewer"), &claude.display_name);
        assert!(
            reviewed.contains(r#"<td class="number">5</td>"#),
            "{reviewed}"
        );
        // ENX-009: the analyst agreed with the one entry that it gave a
        // stance on.
        let analyst = row(section(&page, "market_analyst"), &gemini.display_name);
        assert!(analyst.contains("<td>Agreed</td>"), "{analyst}");
        assert!(
            analyst.contains(&figure("100%", &["1 of 1"], true)),
            "{analyst}"
        );
        assert!(!section(&page, "market_analyst").contains("<td>Opposed</td>"));

        // DXP-008: with real funds, one proposal that opened a position.
        let (status, _, page) = get(&state, "/experience/entries?mode=live", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        assert_eq!(
            count(&page, r#"<table class="experience cards">"#),
            1,
            "{page}"
        );
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(&figure("100%", &["1 of 1"], true)),
            "{measured}"
        );

        // Of one agent: the five proposals of the first.
        let (status, _, page) = get(&state, &of_agent, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let current = format!(r#"<a href="{of_agent}?mode=paper" aria-current="page">Entries</a>"#);
        assert!(page.contains(&current), "{page}");
        assert!(
            page.contains(r#"<a href="/experience/entries">The entries of all your agents</a>"#)
        );
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">5</td>"#),
            "{measured}"
        );

        // ENX-010: narrowed by direction and by entry type.
        let short = "/experience/entries?mode=paper&direction=short";
        let (status, _, page) = get(&state, short, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"<option value="short" selected>Short</option>"#));
        assert!(page.contains(r#"<option value="" selected>Market and limit</option>"#));
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">2</td>"#),
            "{measured}"
        );
        assert!(
            measured.contains(&figure("50%", &["1 of 2"], true)),
            "{measured}"
        );
        // The other tab is the same choice in the other mode.
        let other_tab = "<a href=\"/experience/entries?mode=live&#38;direction=short\">Live</a>";
        assert!(page.contains(other_tab), "{page}");
        let (status, _, page) = get(
            &state,
            "/experience/entries?mode=paper&entry=limit",
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"<option value="limit" selected>Limit</option>"#));
        assert!(
            page.contains(
                "No proposal to open a position is recorded in Paper mode for this choice."
            ),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        // The other reports are not narrowed by them, and offer neither.
        let (status, _, page) = get(
            &state,
            "/experience/trading?mode=paper&direction=short",
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(!page.contains(r#"name="direction""#), "{page}");
        assert!(page.contains(r#"<a href="/experience/entries?mode=paper">Entries</a>"#));

        // ENX-012: the comparison sets the providers side by side on their
        // entries too.
        let (status, _, page) = get(&state, "/experience/comparison?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let group =
            r#"<th scope="rowgroup" colspan="5" id="strategist-entries">Entry experience</th>"#;
        assert!(page.contains(group), "{page}");
        let strategist = section(&page, "strategist");
        assert!(
            strategist.contains(r#"<th scope="row">Proposals</th>"#),
            "{strategist}"
        );
        assert!(
            strategist.contains(r#"<th scope="row">Rejected by the Risk Reviewer</th>"#),
            "{strategist}"
        );
        assert!(
            strategist.contains("Hypothetical: take-profit first in 1 of 3"),
            "{strategist}"
        );
        let analyst = section(&page, "market_analyst");
        assert!(
            analyst.contains(r#"<th scope="row">Agreed: entries</th>"#),
            "{analyst}"
        );

        // What names nothing does not exist: a value that is none, and an
        // agent that is not theirs.
        let hers = format!("/agents/{}/experience/entries", graces.id);
        for path in [
            "/experience/entries?direction=up",
            "/experience/entries?entry=stop",
            "/experience/entries?mode=both",
            "/experience/entries?pair=SOLUSDT",
            "/experience/trading?direction=up",
            hers.as_str(),
            "/agents/0/experience/entries",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's: the one proposal that
        // the Risk Guard refused.
        let (status, _, page) = get(&state, &hers, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let strategist = section(&page, "strategist");
        let measured = row(strategist, &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">1</td>"#),
            "{measured}"
        );
        assert!(
            measured.contains(&figure("0%", &["0 of 1"], true)),
            "{measured}"
        );
        assert!(
            strategist.contains("<td>Refused by the Risk Guard</td>"),
            "{strategist}"
        );
        assert!(
            !page.contains("Rejected by the Risk Reviewer</td>"),
            "{page}"
        );
        let (status, _, _) = get(&state, &of_agent, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// ACX-006 to ACX-014: a user reads what the models proposed to do for
    /// all their agents and for one, in Paper and in Live, narrowed as the
    /// address says, and beside the other experience in the comparison.
    /// Another user's actions are not theirs (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_actions_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let seeded = seeded_for(state, account, other).await;
        seed_actions(&seeded).await;
        let Seeded {
            state,
            agent,
            graces,
            team,
            ..
        } = seeded;
        let [gemini, _, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience/actions", agent.id);

        // Nobody reads them without a session.
        for path in ["/experience/actions", of_agent.as_str()] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // The actions of all of Ada's agents, on paper.
        let (status, headers, page) =
            get(&state, "/experience/actions?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        let current = r#"<a href="/experience/actions?mode=paper" aria-current="page">Actions</a>"#;
        assert!(page.contains(current), "{page}");
        assert!(page.contains(r#"<a href="/experience/entries?mode=paper">Entries</a>"#));
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("market_analyst") < at("strategist"));
        assert!(at("strategist") < at("risk_reviewer"));
        assert!(at("risk_reviewer") < at("apart"));
        assert_eq!(at("sentiment_news_analyst"), None);

        // ACX-006: five decisions of the Strategist, and one proposal that
        // did not fit. Two of the three proposals other than hold were
        // carried out.
        let strategist = section(&page, "strategist");
        let measured = row(strategist, &gpt.display_name);
        for cell in [
            r#"<td class="number">5</td>"#.to_owned(),
            r#"<span class="measured">2 of 5</span>"#.to_owned(),
            figure("60%", &["3 of 5"], true),
            figure("0%", &["0 of 5"], true),
            figure("67%", &["2 of 3"], true),
            // ACX-002.
            r#"<td class="number">1</td>"#.to_owned(),
        ] {
            assert!(measured.contains(&cell), "{cell}: {measured}");
        }
        for heading in [
            r#"<h3 id="strategist-actions">By action</h3>"#,
            r#"<h3 id="strategist-causes">Proposals that were not carried out</h3>"#,
            r#"<h3 id="strategist-holds">Holds</h3>"#,
            r#"<h3 id="strategist-against">Against its own stance</h3>"#,
            r#"<h3 id="strategist-references">Beside fixed behaviors</h3>"#,
        ] {
            assert_eq!(count(strategist, heading), 1, "{heading}: {strategist}");
        }
        // ACX-009: after them, the prices that go with its proposals to
        // open, as the Entries report tells them.
        let (own, priced) = strategist
            .split_once(r#"<h3 id="strategist-open">With a proposal to open</h3>"#)
            .expect("the entries of its proposals");
        assert!(priced.contains("Entries</a> report"), "{priced}");
        // The actions that it proposed, and no other.
        for action in [
            "<td>Open long</td>",
            "<td>Open short</td>",
            "<td>Hold, no position</td>",
            "<td>Hold, with a position</td>",
            "<td>Rejected by the Risk Reviewer</td>",
            // ACX-008.
            "<td>Saw a setup, stayed out</td>",
            "<td>Opened against its stance</td>",
            "<td>Held against its stance</td>",
            // ACX-012: one of its agents trades Futures.
            "<td>The model</td>",
            "<td>Reference: never holding a position</td>",
            "<td>Reference: always long</td>",
            "<td>Reference: always short</td>",
        ] {
            assert_eq!(count(own, action), 1, "{action}: {own}");
        }
        assert!(!own.contains("<td>Close</td>"), "{own}");
        assert!(!own.contains("<td>Adjust</td>"), "{own}");
        assert!(
            strategist.contains("<strong>References.</strong>"),
            "{strategist}"
        );
        // ACX-007: the hold that missed a move of 3% of the price, which
        // is 1.5 times the volatility measure. The position that it held
        // at 101 closed at 98, with 2 at risk.
        let missed = r#"<td class="number">3.00%<span class="also ">1.50 × ATR</span><span class="measured">1 hold</span><span class="unreliable">Not yet reliable</span></td>"#;
        assert!(own.contains(missed), "{own}");
        assert!(
            own.contains(&figure("\u{2212}1.50R", &["1 hold"], true)),
            "{own}"
        );

        // ACX-010: the Risk Reviewer gave a verdict on the three proposals
        // to open, and rejected one.
        let reviewer = section(&page, "risk_reviewer");
        let reviewed = row(reviewer, &claude.display_name);
        for cell in [
            r#"<td class="number">3</td>"#.to_owned(),
            r#"<span class="measured">2 of 3</span>"#.to_owned(),
            figure("0%", &["0 of 3"], true),
            figure("33%", &["1 of 3"], true),
        ] {
            assert!(reviewed.contains(&cell), "{cell}: {reviewed}");
        }
        assert!(
            reviewer.contains(r#"<h3 id="risk_reviewer-verdicts">By verdict</h3>"#),
            "{reviewer}"
        );
        assert!(
            reviewer.contains(r#"<h3 id="risk_reviewer-rejected">Rejected proposals to open</h3>"#),
            "{reviewer}"
        );
        assert!(
            reviewer.contains("<strong>Hypothetical.</strong>"),
            "{reviewer}"
        );
        // It reduced the risk of none.
        assert!(
            !reviewer.contains(r#"<h3 id="risk_reviewer-reduced">"#),
            "{reviewer}"
        );
        // ACX-011: the analyst agreed with the one action that it gave a
        // stance on.
        let analyst = section(&page, "market_analyst");
        assert!(
            row(analyst, &gemini.display_name).contains("<td>Agreed</td>"),
            "{analyst}"
        );
        assert!(
            analyst.contains(&figure("0%", &["0 of 1"], true)),
            "{analyst}"
        );
        assert!(!analyst.contains("<td>Opposed</td>"), "{analyst}");
        // ACX-002, ACX-013: what is no provider's action.
        let apart = section(&page, "apart");
        assert!(apart.contains("Of the 8 decision cycles"), "{apart}");
        for told in [
            r#"<h3 id="apart-unproposed">Cycles without a valid proposal</h3>"#,
            "A call failed",
            "Skipped",
            "Did not fit the situation",
            r#"<h3 id="apart-closed">Positions that no decision closed</h3>"#,
        ] {
            assert!(apart.contains(told), "{told}: {apart}");
        }
        // How it is measured, with the version of the rule.
        assert!(
            page.contains("An action is scored by which way the price went first by 1 times"),
            "{page}"
        );

        // DXP-008: with real funds, one hold that is not scored yet.
        let (status, _, page) = get(&state, "/experience/actions?mode=live", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("traded with real funds.") && !page.contains(r#"<span class="mode "#),
            "{page}"
        );
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">1</td>"#),
            "{measured}"
        );
        for absent in ["risk_reviewer", "market_analyst", "apart"] {
            assert!(!page.contains(&format!(r#"<h2 id="{absent}">"#)), "{page}");
        }

        // Of one agent: the four decisions of the first, on Spot, where
        // nobody is always short.
        let (status, _, page) = get(&state, &of_agent, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let current = format!(r#"<a href="{of_agent}?mode=paper" aria-current="page">Actions</a>"#);
        assert!(page.contains(&current), "{page}");
        assert!(
            page.contains(r#"<a href="/experience/actions">The actions of all your agents</a>"#)
        );
        let strategist = section(&page, "strategist");
        let measured = row(strategist, &gpt.display_name);
        for cell in [
            r#"<td class="number">4</td>"#.to_owned(),
            figure("75%", &["3 of 4"], true),
            figure("50%", &["1 of 2"], true),
        ] {
            assert!(measured.contains(&cell), "{cell}: {measured}");
        }
        assert!(
            strategist.contains("<td>Reference: always long</td>"),
            "{strategist}"
        );
        assert!(
            !strategist.contains("Reference: always short"),
            "{strategist}"
        );
        assert!(!strategist.contains("<td>Open short</td>"), "{strategist}");
        assert!(
            section(&page, "apart").contains("Of the 7 decision cycles"),
            "{page}"
        );

        // ACX-014: narrowed by action and by situation.
        let holds = "/experience/actions?mode=paper&action=hold";
        let (status, _, page) = get(&state, holds, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"<option value="hold" selected>Hold</option>"#));
        assert!(page.contains(r#"<option value="" selected>With and without a position</option>"#));
        let strategist = section(&page, "strategist");
        let measured = row(strategist, &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">2</td>"#),
            "{measured}"
        );
        assert!(!strategist.contains("<td>Open long</td>"), "{strategist}");
        // A hold needs no approval.
        assert!(!page.contains(r#"<h2 id="risk_reviewer">"#), "{page}");
        // The other tab is the same choice in the other mode.
        let other_tab = "<a href=\"/experience/actions?mode=live&#38;action=hold\">Live</a>";
        assert!(page.contains(other_tab), "{page}");
        let held = "/experience/actions?mode=paper&situation=long";
        let (status, _, page) = get(&state, held, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"<option value="long" selected>Long position</option>"#));
        let strategist = section(&page, "strategist");
        assert!(
            row(strategist, &gpt.display_name).contains(r#"<td class="number">1</td>"#),
            "{strategist}"
        );
        assert!(
            strategist.contains("<td>Hold, with a position</td>"),
            "{strategist}"
        );
        assert!(
            !strategist.contains("<td>Hold, no position</td>"),
            "{strategist}"
        );
        // The first agent was never short.
        let (status, _, page) =
            get(&state, &format!("{of_agent}?situation=short"), Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("No action is recorded in Paper mode for this choice."),
            "{page}"
        );
        assert!(!page.contains(r#"<h2 id="strategist">"#), "{page}");
        // The other reports are not narrowed by them, and offer neither.
        let (status, _, page) = get(
            &state,
            "/experience/entries?mode=paper&action=hold&situation=long",
            Some(&ada),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(!page.contains(r#"name="action""#), "{page}");
        assert!(!page.contains(r#"name="situation""#), "{page}");
        assert!(page.contains(r#"<a href="/experience/actions?mode=paper">Actions</a>"#));

        // ACX-014: the comparison sets the providers side by side on their
        // actions too.
        let (status, _, page) = get(&state, "/experience/comparison?mode=paper", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        for role in ["market_analyst", "strategist", "risk_reviewer"] {
            let group = format!(
                r#"<th scope="rowgroup" colspan="5" id="{role}-actions">Action experience</th>"#
            );
            assert!(page.contains(&group), "{role}: {page}");
        }
        assert!(
            page.contains(r#"<a href="/experience/actions?mode=paper">Actions</a>"#),
            "{page}"
        );

        // What names nothing does not exist: a value that is none, and an
        // agent that is not theirs.
        let hers = format!("/agents/{}/experience/actions", graces.id);
        for path in [
            "/experience/actions?action=open",
            "/experience/actions?situation=flat",
            "/experience/actions?mode=both",
            "/experience/actions?pair=SOLUSDT",
            "/experience/trading?action=open",
            hers.as_str(),
            "/agents/0/experience/actions",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's: one hold that is not
        // scored yet.
        let (status, _, page) = get(&state, &hers, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let strategist = section(&page, "strategist");
        assert!(
            row(strategist, &gpt.display_name).contains(r#"<td class="number">1</td>"#),
            "{strategist}"
        );
        assert!(
            !page.contains("Rejected by the Risk Reviewer</td>"),
            "{page}"
        );
        assert!(!page.contains(r#"<h2 id="apart">"#), "{page}");
        let (status, _, _) = get(&state, &of_agent, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
