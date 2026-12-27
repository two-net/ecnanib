//! The provider experience pages (DXP-003 to DXP-006, DXP-008, TXP-002,
//! TXP-003, TXP-006): how the models that decide for a user's agents have
//! done in their roles.
//!
//! Three reports, each on a page of its own:
//!
//! - **Decisions**: how the stances of each model were scored, whether or
//!   not a trade followed (DXP-003, DXP-004).
//! - **Trading**: what the trades came to that each model held a role for
//!   when they were opened (TXP-002).
//! - **Comparison**: the four providers side by side in each role, on both
//!   (TXP-006).
//!
//! Each is there for every signed-in user, across all of their agents, and
//! for the owner of an agent, of that agent alone. Another user's agent
//! does not exist here (ACC-004), for an Administrator either (ADM-002).
//!
//! A report is of Paper or of Live, and never of both (DXP-008, TXP-003):
//! the two are tabs, told apart by word and color (UI-004). The
//! address narrows it by role, market type, timeframe, pair and period
//! (DXP-005, TXP-003), and the three reports of one choice lead to each
//! other. An address that names a report, a mode, a role, a market type, a
//! timeframe, a pair or a period that there is none of does not exist.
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
    amounts::{Shown, in_risk_units, places_of, to_places, usd},
    config::Settings,
    db::entity::{
        agent::{self, Mode},
        credential::Service,
    },
    exchange::MarketType,
    experience::{
        self,
        lessons::held_for,
        report::{self, By, Calibration, Cost, Filter, Line, Rate},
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

/// The three reports of provider experience.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Decisions,
    Trading,
    Comparison,
}

impl View {
    const ALL: [Self; 3] = [Self::Decisions, Self::Trading, Self::Comparison];

    /// What the address of the report ends in. That of the decisions is the
    /// address of provider experience itself.
    fn path(self) -> &'static str {
        match self {
            Self::Decisions => "",
            Self::Trading => "/trading",
            Self::Comparison => "/comparison",
        }
    }

    /// The report that an address names after that of provider experience.
    fn named(name: &str) -> Option<Self> {
        match name {
            "trading" => Some(Self::Trading),
            "comparison" => Some(Self::Comparison),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Decisions => "Decisions",
            Self::Trading => "Trading",
            Self::Comparison => "Comparison",
        }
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
        Some(Self {
            mode: chosen(&asked.mode, mode)?,
            role: chosen(&asked.role, Role::named)?,
            market: chosen(&asked.market, MarketType::named)?,
            timeframe: chosen(&asked.timeframe, Timeframe::named)?,
            pair: chosen(&asked.pair, pair)?,
            days: chosen(&asked.period, days)?,
        })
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
        } = self;
        role.is_some()
            || market.is_some()
            || timeframe.is_some()
            || pair.is_some()
            || days.is_some()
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
        address
    }
}

/// What the pages of the three reports share: whose experience it is, which
/// report and which mode is shown, and the form that narrows it.
struct Head<'a> {
    /// The agent that the report is of, where it is of one: its identifier
    /// and its name.
    agent: Option<(i64, &'a str)>,
    /// Where the form is sent.
    address: String,
    /// The three reports of the same choice.
    views: Vec<Link>,
    mode: Mode,
    tabs: Vec<Tab>,
    selects: Vec<Select>,
    /// Whether the report is narrowed by anything but its mode.
    narrowed: bool,
}

/// One of the three reports, of the same choice.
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
    min_sample: u32,
    /// The assets that count as US dollars, in words.
    dollars: String,
    /// How long a call is kept, in days.
    calls_days: u32,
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
    /// The decisions, or the trades.
    counted: u64,
    cells: Vec<Cell>,
}

/// The four providers in one role, side by side (TXP-006).
struct Compared {
    role: Role,
    /// The providers, in the order of the columns.
    providers: Vec<Service>,
    /// What they are measured by: on their decisions, and on their trades.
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

/// The four providers side by side in each role that one of them held
/// (TXP-006): on their decisions, and on their trades. `decisions` and
/// `trades` are the lines of the two reports by provider.
fn compared(decisions: &[Line], trades: &[trading::Line], min_sample: NonZeroU32) -> Vec<Compared> {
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
            let held = |provider: &ProviderId| {
                decided(*provider).is_some() || traded_by(*provider).is_some()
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
            let of_decisions = |provider: ProviderId| match decided(provider) {
                Some(line) => {
                    let mut told = vec![Cell::of(line.decisions.to_string())];
                    told.extend(cells(line, min_sample));
                    told
                }
                None => decision_names.iter().map(|_| Cell::none()).collect(),
            };
            let of_trades = |provider: ProviderId| match traded_by(provider) {
                Some(line) => {
                    let mut told = vec![Cell::of(line.figures.trades.to_string())];
                    told.extend(traded(line, min_sample));
                    told
                }
                None => trading_names.iter().map(|_| Cell::none()).collect(),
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
            Some(Compared {
                role,
                providers: ProviderId::ALL.map(Service::from).to_vec(),
                groups: vec![
                    group(
                        "Decision experience",
                        "decisions",
                        &decision_names,
                        ProviderId::ALL.map(of_decisions).into(),
                    ),
                    group(
                        "Trading experience",
                        "trading",
                        &trading_names,
                        ProviderId::ALL.map(of_trades).into(),
                    ),
                ],
            })
        })
        .collect()
}

/// What the form narrows a report by, with what `chosen` holds selected.
/// `pairs` are the pairs that there is experience of.
fn selects(chosen: &Chosen, pairs: &[String]) -> Vec<Select> {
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
    let roles = Role::ALL.map(|role| (role, role.slug().to_owned(), role.to_string()));
    let markets =
        MarketType::ALL.map(|market| (market, market.slug().to_owned(), market.to_string()));
    let timeframes =
        Timeframe::ALL.map(|timeframe| (timeframe, timeframe.to_string(), timeframe.to_string()));
    let pairs = pairs
        .iter()
        .map(|pair| (pair.clone(), pair.clone(), pair.clone()));
    let periods = PERIODS.map(|days| (days, days.to_string(), format!("Last {days} days")));
    vec![
        select("role", "Role", "All roles", chosen.role.as_ref(), roles),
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
    ]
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
        .map(|other| Link {
            label: other.label(),
            address: chosen.address(&format!("{base}{}", other.path()), mode),
            current: other == view,
        })
        .collect();
    let tabs = [Mode::Paper, Mode::Live]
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
        selects: selects(chosen, pairs),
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
    Trading(Vec<trading::Line>),
    /// Both, by provider.
    Comparison(Vec<Line>, Vec<trading::Line>),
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

/// The page that sets the four providers side by side. `decisions` and
/// `trades` are the lines of the two reports by provider.
fn comparison_page<'a>(
    settings: &Settings,
    account: Account<'a>,
    head: Head<'a>,
    decisions: &[Line],
    trades: &[trading::Line],
) -> ComparisonPage<'a> {
    let min_sample = settings.experience.min_sample;
    ComparisonPage {
        account: Some(account),
        head,
        tables: compared(decisions, trades, min_sample),
        rule: experience::scoring::in_words(&settings.experience),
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
        // Paper.
        let mode = chosen
            .mode
            .or(agent.as_ref().map(|agent| agent.mode))
            .unwrap_or(Mode::Paper);
        let filter = chosen.filter(agent_id, mode, now);
        let settings = &state.settings.experience;
        let report = match view_asked {
            View::Decisions => {
                Report::Decisions(report::report(db, user, &filter, By::Model).await?)
            }
            View::Trading => {
                let lines = trading::report(db, user, &filter, By::Model, settings).await?;
                Report::Trading(lines)
            }
            View::Comparison => Report::Comparison(
                report::report(db, user, &filter, By::Provider).await?,
                trading::report(db, user, &filter, By::Provider, settings).await?,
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
                Report::Trading(lines) => page(ok, &trading_page(settings, account, head, lines)),
                Report::Comparison(decisions, trades) => {
                    let view = comparison_page(settings, account, head, decisions, trades);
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
            report::{
                Subject,
                tests::{Seeded, seeded_for},
            },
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

    /// DXP-005: the address of a report narrows it by role, market type,
    /// timeframe, pair and period, in one mode. What names nothing does not
    /// exist.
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
            }
        );
        assert!(chosen.narrows());
        // The other tab is the same report of the other mode.
        assert_eq!(
            chosen.address("/agents/12/experience", Mode::Live),
            "/agents/12/experience?mode=live&role=risk_reviewer&market=futures&timeframe=4H\
             &pair=ETHUSDT&period=30"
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
            }
        );
        assert_eq!(open.filter(None, Mode::Paper, now), Filter::of(Mode::Paper));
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
    /// it is of. Paper and Live are two tabs.
    #[test]
    fn a_report_without_a_record_says_so() {
        let settings = testutil::settings();
        let open = Chosen::default();
        let decisions = View::Decisions;
        let nothing = head(None, decisions, Mode::Paper, &open, &[]);
        let empty = decisions_page(&settings, ADA, nothing, &[], Vec::new());
        let page = empty.render().unwrap();
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        assert!(
            page.contains(r#"<a href="/experience?mode=paper" aria-current="page">Paper</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/experience?mode=live">Live</a>"#),
            "{page}"
        );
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

    /// The three reports of one choice lead to each other, in the same mode
    /// and narrowed alike. An address names a report, or nothing.
    #[test]
    fn the_three_reports_of_one_choice_lead_to_each_other() {
        assert_eq!(View::named("trading"), Some(View::Trading));
        assert_eq!(View::named("comparison"), Some(View::Comparison));
        for nothing in ["", "decisions", "Trading", "trades", "trading/"] {
            assert_eq!(View::named(nothing), None, "{nothing}");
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
                    "Trading",
                    "/experience/trading?mode=live&role=strategist&period=7",
                    true
                ),
                (
                    "Comparison",
                    "/experience/comparison?mode=live&role=strategist&period=7",
                    false
                ),
            ]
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
                    Mode::Paper,
                    "/experience/trading?mode=paper&role=strategist&period=7",
                    false
                ),
                (
                    Mode::Live,
                    "/experience/trading?mode=live&role=strategist&period=7",
                    true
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
            "/agents/12/experience/trading?mode=paper"
        );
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

    /// TXP-006: the four providers stand side by side in each role, on
    /// their decisions and on their trades. Where a provider has nothing to
    /// measure, the page says nothing of it.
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
        let tables = compared(&[decided, reviewed], &[traded], min_sample());
        let roles: Vec<Role> = tables.iter().map(|table| table.role).collect();
        assert_eq!(roles, [Role::Strategist, Role::RiskReviewer]);

        let strategist = &tables[0];
        let providers: Vec<String> = strategist
            .providers
            .iter()
            .map(Service::to_string)
            .collect();
        assert_eq!(providers, ["Claude", "Gemini", "GPT", "Grok"]);
        let [decisions, trading] = strategist.groups.as_slice() else {
            panic!("two groups");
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
        // DXP-004: the Risk Reviewer is measured by what it rejected too,
        // and none of its trades has closed.
        let reviewer = &tables[1];
        let measures = &reviewer.groups[0].measures;
        assert_eq!(measures.len(), 10);
        assert_eq!(measures[8].name, "Rejected, would have lost");
        assert_eq!(
            measures[8].cells[0],
            cell("67%", Some("2 of 3"), None, true)
        );
        let traded = &reviewer.groups[1].measures;
        assert!(traded.iter().all(|measure| {
            measure.cells.len() == 4 && measure.cells.iter().all(|cell| *cell == Cell::none())
        }));
        // A role that nobody held has no table.
        assert!(compared(&[], &[], min_sample()).is_empty());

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
            assert_eq!(count(&page, &cells), 8 + 10 + 10 + 10, "{provider}: {page}");
        }
        let page = testutil::unlabelled(&page);
        for (id, title) in [
            ("strategist-decisions", "Decision experience"),
            ("strategist-trading", "Trading experience"),
            ("risk_reviewer-decisions", "Decision experience"),
            ("risk_reviewer-trading", "Trading experience"),
        ] {
            let group = format!(r#"<th scope="rowgroup" colspan="5" id="{id}">{title}</th>"#);
            assert_eq!(count(&page, &group), 1, "{id}: {page}");
        }
        assert!(page.contains(r#"<th scope="row">Profit factor</th>"#));
        assert!(
            page.contains(
                r#"<td class="number"><svg class="share" aria-hidden="true"><rect class="violet" width="62%" height="8" rx="2"/></svg>62%<span class="measured">28 of 45</span></td>"#
            ),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/agents/12/experience?mode=paper">Decisions</a> report"#)
        );
        let empty = comparison_page(
            &settings,
            ADA,
            super::head(None, View::Comparison, Mode::Live, &Chosen::default(), &[]),
            &[],
            &[],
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

        // All of Ada's agents, on paper.
        let (status, headers, page) = get(&state, "/experience", Some(&ada)).await;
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
        let elsewhere = "/experience?market=futures&timeframe=4H&pair=ETHUSDT";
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
        let (status, _, page) = get(&state, "/experience/trading", Some(&ada)).await;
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
        let elsewhere = "/experience/trading?market=futures";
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
        assert!(!strategist.contains("Rejected"), "{strategist}");
        // Across all agents Claude was Strategist once, beside GPT.
        let (status, _, page) = get(&state, "/experience/comparison", Some(&ada)).await;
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
}
