//! The AI cost of an agent (COST-004, COST-005), where it stands against
//! its AI budgets (COST-006), and the export of cost records (COST-008).
//!
//! Every cost that a page shows is an estimate, and the page says so
//! (COST-007). A cost that is not known is said to be unknown, and is never
//! shown as nothing (COST-003).
//!
//! An agent belongs to one user (ACC-004): another user's agent does not
//! exist here, and an export holds the calls of the user who asks for it.

use askama::Template;
use axum::{
    Router,
    body::Body,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use futures_util::{StreamExt, stream};
use sea_orm::{DbErr, prelude::Decimal};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::Instrument;

use super::{
    agents::{Named, owned},
    experience::{counted, dollars_in_words, in_dollars, made},
    page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState, agents,
    amounts::{Shown, usd},
    costs::{
        self, ByPeriod, Figures, Period, Spend,
        budget::{self, Budget, Level, WARN_AT_PERCENT},
        export::{self, Scope},
    },
    db::entity::{
        agent::{self, Mode},
        credential::Service,
    },
    provider::ProviderId,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agents/{id}/cost", get(cost_page))
        .route("/agents/{id}/cost/export", get(export_of_agent))
        .route("/cost/export", get(export_of_all))
}

#[derive(Template)]
#[template(path = "agent_cost.html")]
struct CostPage<'a> {
    account: Option<Account<'a>>,
    id: i64,
    name: &'a str,
    /// The mode that the agent is in now (UI-004).
    mode: Mode,
    /// An archived agent has no settings to change.
    archived: bool,
    /// The periods, as the columns name them.
    periods: [&'static str; 4],
    budgets: Vec<BudgetView>,
    /// What every call cost, in each period.
    total: Vec<Cell>,
    by_provider: Vec<Row>,
    by_model: Vec<Row>,
    by_role: Vec<Row>,
    /// What it cost for each cycle and each trade, in each mode that the
    /// agent was in.
    modes: Vec<(Mode, Vec<Row>)>,
    /// What counts for neither mode, in each period. None if nothing does.
    without_mode: Option<Vec<Cell>>,
    /// The periods that an export is of, as an address and as a link name
    /// them.
    exports: [(&'static str, &'static str); 4],
    /// The assets that count as US dollars, in words.
    dollars: String,
    /// How long an AI call is kept before it is summarized.
    calls_days: u32,
}

/// A line of a table: what it is of, and a cell for each period.
struct Row {
    name: String,
    /// What is said of the name, under it.
    of: Option<String>,
    cells: Vec<Cell>,
}

/// A figure, with what is to be said of it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) figure: Shown,
    /// More of the same figure, each on a line of its own: that of each
    /// further asset, where the trades are in more than one.
    pub(super) others: Vec<Shown>,
    pub(super) notes: Vec<String>,
}

impl Cell {
    fn of(figure: impl Into<Shown>) -> Self {
        Self {
            figure: figure.into(),
            ..Self::default()
        }
    }

    /// Nothing to tell.
    fn none() -> Self {
        Self::of("—".to_owned())
    }

    fn noted(mut self, note: Option<String>) -> Self {
        self.notes.extend(note);
        self
    }

    /// What is said of the figure, in one line: for a list, where the notes
    /// stand beside the figure and not under it.
    pub(super) fn said(&self) -> String {
        self.notes.join(", ")
    }

    /// The figure of `name` as the programming interface tells it
    /// (API-005).
    pub(super) fn told(&self, name: &str) -> Value {
        json!({
            "name": name,
            "figure": self.figure.told(),
            "others": self.others.iter().map(Shown::told).collect::<Vec<_>>(),
            "notes": self.notes,
        })
    }
}

/// A cost in US dollars. One that is not known is said to be unknown, and is
/// never shown as nothing (COST-003).
fn dollars(cost: Option<Decimal>) -> String {
    cost.map_or_else(|| "Unknown".to_owned(), usd)
}

/// That some calls are left out of a cost, because theirs is not known.
fn left_out(spend: &Spend) -> Option<String> {
    let unpriced = spend.unpriced_calls;
    (unpriced > 0 && spend.known.is_some())
        .then(|| format!("{} of unknown cost left out", counted(unpriced, "call")))
}

/// What some calls cost (COST-004), with how many they are.
pub(super) fn cost(spend: &Spend) -> Cell {
    let calls = (spend.calls > 0).then(|| counted(spend.calls, "call"));
    Cell::of(dollars(spend.amount()))
        .noted(calls)
        .noted(left_out(spend))
}

/// What some calls cost, without how many they are: for a table that has
/// little room.
pub(super) fn cost_alone(spend: &Spend) -> Cell {
    Cell::of(dollars(spend.amount())).noted(left_out(spend))
}

fn costs_of(spend: &ByPeriod<Spend>) -> Vec<Cell> {
    spend.iter().map(cost).collect()
}

/// A budget of an agent, as a page tells it (COST-006).
pub(super) struct BudgetView {
    /// "Daily budget".
    pub(super) name: &'static str,
    /// "$2.80 of $3.50 used in this UTC day: 80%".
    pub(super) used: String,
    /// How far it is used, as a word and as a class of the style sheet.
    pub(super) level: Option<(&'static str, &'static str)>,
    /// The same as a bar draws it: how much of it, in a hundred, and as a
    /// class of the style sheet.
    pub(super) drawn: (Decimal, &'static str),
    /// What follows from that, and when the budget has room again.
    pub(super) then: String,
    /// The calls that it does not count (COST-003).
    pub(super) not_counted: Option<String>,
}

impl BudgetView {
    fn of(budget: &Budget) -> Self {
        let kind = budget.kind;
        let level = budget.level();
        let again = agents::midnight(budget.until);
        let unpriced = budget.spent.unpriced_calls;
        Self {
            name: match kind {
                budget::Kind::Daily => "Daily budget",
                budget::Kind::Monthly => "Monthly budget",
            },
            used: format!(
                "{} of {} used in {}: {}%",
                usd(budget.used()),
                usd(budget.limit),
                kind.period(),
                budget.percent(),
            ),
            level: match level {
                Level::Within => None,
                Level::Warned => Some(("Close to the budget", "paused")),
                Level::UsedUp => Some(("Used up", "invalid")),
            },
            drawn: (
                budget.percent().min(Decimal::ONE_HUNDRED),
                match level {
                    Level::Within => "",
                    Level::Warned => " near",
                    Level::UsedUp => " over",
                },
            ),
            then: match level {
                Level::UsedUp => format!(
                    "No model is asked for this agent until {again}, unless you raise or remove \
                     the budget."
                ),
                _ => format!(
                    "You are told at {WARN_AT_PERCENT}%. At 100% the agent is paused. The budget \
                     starts anew on {again}."
                ),
            },
            not_counted: (unpriced > 0).then(|| match unpriced {
                1 => "1 call of unknown cost is not counted.".to_owned(),
                calls => format!("{calls} calls of unknown cost are not counted."),
            }),
        }
    }
}

impl BudgetView {
    /// The budget as the programming interface tells it (API-005): how far
    /// it is used in a hundred, and whether that is `within` it, `near` it
    /// or `over` it.
    fn told(&self) -> Value {
        let (used, standing) = self.drawn;
        json!({
            "name": self.name,
            "used": self.used,
            "level": self.level.map(|(word, _)| word),
            "percent": u32::try_from(used.round()).ok(),
            "standing": match standing.trim() {
                "" => "within",
                standing => standing,
            },
            "then": self.then,
            "not_counted": self.not_counted,
        })
    }
}

/// The budgets of an agent as a page tells them, the daily one first.
pub(super) fn budgets(standing: &budget::Standing) -> Vec<BudgetView> {
    standing.budgets.iter().map(BudgetView::of).collect()
}

/// How much of a cost one thing made, as a bar beside its figure.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bar {
    pub(super) name: String,
    /// The provider that it is of, as the styles name its hue.
    pub(super) provider: Option<&'static str>,
    pub(super) cost: Cell,
    /// How long the bar is, in a hundred: the longest is that of the
    /// largest cost.
    pub(super) length: Decimal,
}

impl Bar {
    /// The bar as the programming interface tells it (API-005): its figure,
    /// and how long it is in a hundred.
    fn told(&self) -> Value {
        let mut told = self.cost.told(&self.name);
        told["share"] = json!(u32::try_from(self.length.round()).ok());
        told
    }
}

/// A bar for each of `parts`. One whose cost is not known has none, and
/// says so (COST-003).
pub(super) fn bars(parts: Vec<(String, Option<ProviderId>, Spend)>) -> Vec<Bar> {
    let known = parts.iter().filter_map(|(.., spend)| spend.amount());
    let largest = known.max().unwrap_or_default();
    parts
        .into_iter()
        .map(|(name, provider, spend)| Bar {
            name,
            provider: provider.map(ProviderId::hue),
            length: spend
                .amount()
                .and_then(|cost| (cost * Decimal::ONE_HUNDRED).checked_div(largest))
                .unwrap_or_default()
                .round_dp(1),
            cost: cost_alone(&spend),
        })
        .collect()
}

/// What the page of an agent tells of its AI cost, in short.
pub(super) struct InShort {
    /// What every call cost, under the name of each period.
    pub(super) periods: Vec<(&'static str, Cell)>,
    /// Over the whole life of the agent.
    pub(super) by_provider: Vec<Bar>,
    pub(super) by_role: Vec<Bar>,
    /// What it comes to for each cycle and each trade, in the mode that the
    /// agent is in now (UI-004).
    pub(super) efficiency: Vec<(String, Cell)>,
    pub(super) budgets: Vec<BudgetView>,
}

impl InShort {
    pub(super) async fn read(
        state: &AppState,
        agent: &agent::Model,
        now: DateTime<Utc>,
    ) -> Result<Self, DbErr> {
        let report = costs::report(&state.db, &state.settings.experience, agent.id, now).await?;
        let standing = budget::Standing::read(&state.db, agent, now).await?;
        // The last period is the whole life.
        let whole = |spend: ByPeriod<Spend>| spend[spend.len() - 1];
        let by_provider = report.by_provider().into_iter();
        let by_role = report.by_role().into_iter();
        let mut modes = report.modes.iter();
        Ok(Self {
            periods: Period::ALL
                .into_iter()
                .zip(report.total())
                .map(|(period, spend)| (period.label(), cost(&spend)))
                .collect(),
            by_provider: bars(
                by_provider
                    .map(|(provider, spend)| {
                        let name = Service::from(provider).to_string();
                        (name, Some(provider), whole(spend))
                    })
                    .collect(),
            ),
            by_role: bars(
                by_role
                    .map(|(role, spend)| (role.to_string(), None, whole(spend)))
                    .collect(),
            ),
            efficiency: modes
                .find(|(mode, _)| *mode == agent.mode)
                .map(|(_, figures)| {
                    let rows = efficiency(figures).into_iter();
                    rows.filter_map(|mut row| Some((row.name, row.cells.pop()?)))
                        .collect()
                })
                .unwrap_or_default(),
            budgets: budgets(&standing),
        })
    }

    /// The same as the programming interface tells it (API-005).
    pub(super) fn told(&self) -> Value {
        let named = |cells: &mut dyn Iterator<Item = (&str, &Cell)>| -> Vec<Value> {
            cells.map(|(name, cell)| cell.told(name)).collect()
        };
        let bars = |bars: &[Bar]| bars.iter().map(Bar::told).collect::<Vec<_>>();
        json!({
            "periods": named(&mut self.periods.iter().map(|(name, cell)| (*name, cell))),
            "by_provider": bars(&self.by_provider),
            "by_role": bars(&self.by_role),
            "efficiency": named(
                &mut self.efficiency.iter().map(|(name, cell)| (name.as_str(), cell)),
            ),
            "budgets": self.budgets.iter().map(BudgetView::told).collect::<Vec<_>>(),
        })
    }
}

/// How many of something, or a dash for none.
fn count(count: u64) -> Cell {
    Cell::of(count.to_string())
}

/// A cost for each of some things. A dash where there is none of them, and
/// unknown where the cost is.
fn for_each(count: u64, cost: Option<Decimal>) -> Cell {
    match count {
        0 => Cell::none(),
        _ => Cell::of(dollars(cost)),
    }
}

/// What the trades came to after their fees and their funding: an amount of
/// each asset that they are in, never added up.
fn result(figures: &Figures) -> Cell {
    let mut amounts = figures.money.iter().map(|money| made(money, money.net));
    let Some(first) = amounts.next() else {
        return Cell::none();
    };
    Cell {
        others: amounts.collect(),
        ..Cell::of(first)
    }
}

/// What the trades made after AI cost (COST-005). Where a trade is in an
/// asset that does not count as US dollars, the cost is taken from nothing:
/// the results add up to no amount of US dollars.
fn after_ai_cost(figures: &Figures) -> Cell {
    if figures.is_empty() {
        return Cell::none();
    }
    let elsewhere = figures.in_other_assets();
    if elsewhere > 0 {
        let not_dollars = format!("{} not in US dollars", counted(elsewhere, "trade"));
        return Cell::none()
            .noted(Some(not_dollars))
            .noted(Some("AI cost not taken off".to_owned()));
    }
    match figures.net_of_ai_cost() {
        Some(after) => Cell::of(in_dollars(&figures.money, after)).noted(left_out(&figures.cost)),
        None => Cell::of("Unknown".to_owned()).noted(Some("The AI cost is not known".to_owned())),
    }
}

/// What an agent's calls cost against what it did in one mode (COST-005):
/// a line for each figure, with a cell for each period.
fn efficiency(figures: &ByPeriod<Figures>) -> Vec<Row> {
    let row = |name: &str, of: &str, cell: fn(&Figures) -> Cell| Row {
        name: name.to_owned(),
        of: Some(of.to_owned()),
        cells: figures.iter().map(cell).collect(),
    };
    vec![
        row("Cycles", "That ran to their end, or failed", |figures| {
            count(figures.cycles)
        }),
        row("AI cost of the cycles", "Their calls", |figures| {
            cost(&figures.cycle_cost)
        }),
        row("AI cost per cycle", "On average", |figures| {
            for_each(figures.cycles, figures.per_cycle())
        }),
        row("Closed trades", "By the time they closed at", |figures| {
            count(figures.trades)
        }),
        row(
            "AI cost",
            "The cycles and the post-trade reviews",
            |figures| cost(&figures.cost),
        ),
        row("AI cost per trade", "On average", |figures| {
            for_each(figures.trades, figures.per_trade())
        }),
        row("Trading result", "After fees and funding", result),
        row(
            "Trading result after AI cost",
            "In US dollars",
            after_ai_cost,
        ),
    ]
}

/// A page that could not be read is logged and answered as it is.
fn or_failed(built: Result<Response, DbErr>) -> Response {
    built.unwrap_or_else(|error| {
        tracing::error!(%error, "reading the AI cost of an agent");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

async fn cost_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let built = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let (db, now) = (&state.db, Utc::now());
        let report = costs::report(db, &state.settings.experience, agent.id, now).await?;
        let standing = budget::Standing::read(db, &agent, now).await?;
        let named = |name: String, of: Option<String>, spend: &ByPeriod<Spend>| Row {
            name,
            of,
            cells: costs_of(spend),
        };
        let unnamed = || "A model that is no longer listed".to_owned();
        let without_mode = &report.without_mode;
        let view = CostPage {
            account: Some(current.account()),
            id: agent.id,
            name: &agent.name,
            mode: agent.mode,
            archived: agent.archived_at.is_some(),
            periods: Period::ALL.map(Period::label),
            budgets: budgets(&standing),
            total: costs_of(&report.total()),
            by_provider: report
                .by_provider()
                .iter()
                .map(|(provider, spend)| named(Service::from(*provider).to_string(), None, spend))
                .collect(),
            by_model: report
                .by_model()
                .iter()
                .map(|(provider, model, spend)| {
                    let name = model.map_or_else(unnamed, |model| model.display_name.clone());
                    named(name, Some(Service::from(*provider).to_string()), spend)
                })
                .collect(),
            by_role: report
                .by_role()
                .iter()
                .map(|(role, spend)| named(role.to_string(), None, spend))
                .collect(),
            modes: report
                .modes
                .iter()
                .map(|(mode, figures)| (*mode, efficiency(figures)))
                .collect(),
            without_mode: without_mode
                .iter()
                .any(|spend| spend.calls > 0)
                .then(|| costs_of(without_mode)),
            exports: Period::ALL.map(|period| (period.slug(), exported(period))),
            dollars: dollars_in_words(&state.settings),
            calls_days: state.settings.retention.ai_calls_days.get(),
        };
        Ok(page(StatusCode::OK, &view))
    };
    or_failed(built.await)
}

/// The calls of a period, as a link to their export names them.
fn exported(period: Period) -> &'static str {
    match period {
        Period::Today => "The calls of today",
        Period::SevenDays => "The calls of the last 7 days",
        Period::ThirtyDays => "The calls of the last 30 days",
        Period::Lifetime => "Every call that is kept",
    }
}

/// What an export is asked to hold.
#[derive(Deserialize)]
struct Chosen {
    period: Option<String>,
}

impl Chosen {
    /// The period that the address names. Every call that is kept, where
    /// it names none that there is.
    fn period(&self) -> Period {
        let named = self.period.as_deref().and_then(Period::named);
        named.unwrap_or(Period::Lifetime)
    }
}

async fn export_of_agent(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Query(chosen): Query<Chosen>,
) -> Response {
    let agent = match owned(&state, &current, id).await {
        Ok(Some(agent)) => agent,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return or_failed(Err(error)),
    };
    let now = Utc::now();
    let scope = Scope {
        user_id: current.user.id,
        agent_id: Some(agent.id),
        from: chosen.period().from(now),
    };
    // Its identifier, and not its name: a name is the user's to choose.
    let file = format!("ecnanib-ai-calls-agent-{}-{}.csv", agent.id, day(now));
    exported_file(&state, scope, &file).await
}

async fn export_of_all(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(chosen): Query<Chosen>,
) -> Response {
    let now = Utc::now();
    let scope = Scope {
        user_id: current.user.id,
        agent_id: None,
        from: chosen.period().from(now),
    };
    let file = format!("ecnanib-ai-calls-{}.csv", day(now));
    exported_file(&state, scope, &file).await
}

/// The UTC day of `at`, as the name of a file writes it.
fn day(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d").to_string()
}

/// The calls of `scope` as a CSV file named `file` (COST-008). The file is
/// sent as it is read, a batch of calls at a time, and no cache keeps it.
///
/// The first batch is read before anything is sent, so that an export that
/// cannot be read is answered as a failure and not as an empty file.
async fn exported_file(state: &AppState, scope: Scope, file: &str) -> Response {
    let db = state.db.clone();
    let first = match export::batch(&db, &scope, 0).await {
        Ok(first) => first,
        Err(error) => {
            tracing::error!(%error, "reading the cost records to export");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let mut head = export::header();
    let after = first.map(|(lines, last)| {
        head.push_str(&lines);
        last
    });
    // What is read after the answer has begun is logged as the request is.
    let span = tracing::Span::current();
    let rest = stream::try_unfold(after, move |after| {
        let db = db.clone();
        let read = async move {
            let Some(after) = after else {
                return Ok(None);
            };
            match export::batch(&db, &scope, after).await {
                Ok(Some((lines, last))) => Ok(Some((lines, Some(last)))),
                Ok(None) => Ok(None),
                Err(error) => {
                    // The file ends here, short of its end: the browser is
                    // told that the download failed.
                    tracing::error!(%error, "reading the cost records to export");
                    Err(error)
                }
            }
        };
        read.instrument(span.clone())
    });
    let lines = stream::once(async move { Ok::<_, DbErr>(head) }).chain(rest);
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{file}\""),
        ),
        (header::CACHE_CONTROL, "no-store".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    (headers, Body::from_stream(lines)).into_response()
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{
        ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set,
    };

    use super::*;
    use crate::{
        agents::{
            Submitted,
            tests::{PROVIDERS, called, catalog, closed_trade, form, keys, service},
        },
        costs::budget::Kind,
        db::{
            entity::{agent, ai_call, ai_call_token, decision, provider_model, trade, user},
            testing,
        },
        experience::trading::{Dollars, Money, Unit},
        provider::Role,
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn spend(calls: u64, unpriced_calls: u64, known: Option<&str>) -> Spend {
        Spend {
            calls,
            unpriced_calls,
            known: known.map(decimal),
        }
    }

    /// What a page shows as `text`, in the color that its sign asks for.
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

    fn cell(figure: &str, notes: &[&str]) -> Cell {
        Cell {
            figure: shown(figure),
            others: Vec::new(),
            notes: notes.iter().map(|note| (*note).to_owned()).collect(),
        }
    }

    fn money(asset: &str, net: &str, trades: u64) -> Money {
        Money {
            unit: Unit::Asset(asset.to_owned()),
            trades,
            worth: match asset {
                "BTC" => decimal("0.02"),
                _ => Decimal::ONE_THOUSAND,
            },
            won: 0,
            lost: 0,
            net: decimal(net),
            average_win: None,
            average_loss: None,
            profit_factor: None,
            max_drawdown: Decimal::ZERO,
        }
    }

    /// COST-003, COST-004: a cost that is not known is said to be unknown,
    /// and never shown as nothing. A cost that leaves calls out says how
    /// many.
    #[test]
    fn an_unknown_cost_is_never_shown_as_nothing() {
        assert_eq!(cost(&spend(0, 0, None)), cell("$0.00", &[]));
        assert_eq!(
            cost(&spend(12, 0, Some("1.20500"))),
            cell("$1.2050", &["12 calls"])
        );
        assert_eq!(cost(&spend(3, 3, None)), cell("Unknown", &["3 calls"]));
        assert_eq!(
            cost(&spend(5, 1, Some("0.42"))),
            cell("$0.42", &["5 calls", "1 call of unknown cost left out"])
        );
        assert_eq!(
            cost_alone(&spend(5, 2, Some("0.42"))),
            cell("$0.42", &["2 calls of unknown cost left out"])
        );
        assert_eq!(cost_alone(&spend(1, 1, None)), cell("Unknown", &[]));
        // In a list, what is said of a figure is one line.
        assert_eq!(
            cost(&spend(5, 1, Some("0.42"))).said(),
            "5 calls, 1 call of unknown cost left out"
        );
        assert_eq!(cost(&spend(0, 0, None)).said(), "");
    }

    /// COST-006: a budget tells what is used of it, how far that is, what
    /// follows and what it does not count.
    #[test]
    fn a_budget_tells_where_it_stands() {
        let until = Utc.with_ymd_and_hms(2026, 12, 24, 0, 0, 0).unwrap();
        let budget = |known: &str, unpriced_calls| Budget {
            kind: Kind::Daily,
            limit: decimal("3.50"),
            spent: Spend {
                calls: 9,
                unpriced_calls,
                known: Some(decimal(known)),
            },
            until,
        };

        let within = BudgetView::of(&budget("1.05", 0));
        assert_eq!(within.name, "Daily budget");
        assert_eq!(within.used, "$1.05 of $3.50 used in this UTC day: 30%");
        assert_eq!(within.level, None);
        assert_eq!(
            within.then,
            "You are told at 80%. At 100% the agent is paused. The budget starts anew on 24 \
             December 2026 at 00:00 UTC."
        );
        assert_eq!(within.not_counted, None);

        let warned = BudgetView::of(&budget("2.8", 1));
        assert_eq!(warned.used, "$2.80 of $3.50 used in this UTC day: 80%");
        assert_eq!(warned.level, Some(("Close to the budget", "paused")));
        assert_eq!(
            warned.not_counted.as_deref(),
            Some("1 call of unknown cost is not counted.")
        );

        let used_up = BudgetView::of(&budget("3.6204", 4));
        assert_eq!(used_up.used, "$3.6204 of $3.50 used in this UTC day: 103%");
        assert_eq!(used_up.level, Some(("Used up", "invalid")));
        assert_eq!(
            used_up.then,
            "No model is asked for this agent until 24 December 2026 at 00:00 UTC, unless you \
             raise or remove the budget."
        );
        assert_eq!(
            used_up.not_counted.as_deref(),
            Some("4 calls of unknown cost are not counted.")
        );

        let monthly = BudgetView::of(&Budget {
            kind: Kind::Monthly,
            ..budget("0", 0)
        });
        assert_eq!(monthly.name, "Monthly budget");
        assert_eq!(monthly.used, "$0.00 of $3.50 used in this UTC month: 0%");
    }

    /// COST-005: what a cycle and a trade cost, and what the trades made
    /// after AI cost. Nothing is divided by nothing, and an unknown cost is
    /// taken off nothing.
    #[test]
    fn a_mode_tells_what_a_cycle_and_a_trade_cost() {
        let traded = Figures {
            cycles: 40,
            cycle_cost: spend(160, 0, Some("2")),
            cost: spend(163, 0, Some("2.4")),
            trades: 3,
            money: vec![money("USDT", "12.5", 3)],
            dollars: Some(Dollars {
                net: decimal("12.5"),
                trades: 3,
            }),
        };
        let unknown = Figures {
            cycles: 2,
            cycle_cost: spend(8, 8, None),
            cost: spend(8, 8, None),
            trades: 1,
            money: vec![money("USDT", "-4", 1)],
            dollars: Some(Dollars {
                net: decimal("-4"),
                trades: 1,
            }),
        };
        let elsewhere = Figures {
            cycles: 5,
            cycle_cost: spend(20, 1, Some("0.5")),
            cost: spend(20, 1, Some("0.5")),
            trades: 2,
            money: vec![money("BTC", "0.001", 1), money("USDT", "3", 1)],
            dollars: Some(Dollars {
                net: decimal("3"),
                trades: 1,
            }),
        };
        let rows = efficiency(&[traded, unknown, elsewhere, Figures::default()]);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Cycles",
                "AI cost of the cycles",
                "AI cost per cycle",
                "Closed trades",
                "AI cost",
                "AI cost per trade",
                "Trading result",
                "Trading result after AI cost",
            ]
        );
        let line = |name: &str| &rows.iter().find(|row| row.name == name).unwrap().cells;

        assert_eq!(
            line("Cycles"),
            &[
                cell("40", &[]),
                cell("2", &[]),
                cell("5", &[]),
                cell("0", &[])
            ]
        );
        assert_eq!(
            line("AI cost per cycle"),
            &[
                cell("$0.05", &[]),
                cell("Unknown", &[]),
                cell("$0.10", &[]),
                cell("—", &[])
            ]
        );
        assert_eq!(
            line("AI cost per trade"),
            &[
                cell("$0.80", &[]),
                cell("Unknown", &[]),
                cell("$0.25", &[]),
                cell("—", &[])
            ]
        );
        let result = line("Trading result");
        assert_eq!(result[0], cell("+12.50 USDT", &[]));
        assert_eq!(result[1], cell("−4.00 USDT", &[]));
        assert_eq!(result[2].figure, shown("+0.001000 BTC"));
        assert_eq!(result[2].others, [shown("+3.00 USDT")]);
        assert_eq!(result[3], cell("—", &[]));
        assert_eq!(
            line("Trading result after AI cost"),
            &[
                cell("+$10.10", &[]),
                cell("Unknown", &["The AI cost is not known"]),
                cell("—", &["1 trade not in US dollars", "AI cost not taken off"]),
                cell("—", &[]),
            ]
        );
    }

    /// COST-005: an agent that spent and closed no trade made less than
    /// nothing.
    #[test]
    fn what_was_spent_without_a_trade_is_a_loss() {
        let spent = Figures {
            cycles: 4,
            cycle_cost: spend(16, 2, Some("0.3")),
            cost: spend(16, 2, Some("0.3")),
            ..Figures::default()
        };
        assert_eq!(
            after_ai_cost(&spent),
            cell("−$0.30", &["2 calls of unknown cost left out"])
        );
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    const PASSWORD: &str = "correct horse battery";

    async fn get(
        state: &AppState,
        path: &str,
        token: Option<&str>,
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        testutil::send(state.clone(), testutil::page(path, token)).await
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

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// The part of a page under the heading with `id`.
    fn section<'a>(page: &'a str, id: &str) -> &'a str {
        // A section that is kept current names that after its heading.
        let labelled = format!(r#" aria-labelledby="{id}""#);
        let from = page
            .find(&labelled)
            .unwrap_or_else(|| panic!("{id}: {page}"));
        let rest = &page[from..];
        &rest[..rest.find("</section>").unwrap()]
    }

    /// A call for `agent` under `cycle`, with the tokens that it used: the
    /// type, how many and the price applied.
    async fn call(
        db: &DatabaseConnection,
        agent: &agent::Model,
        cycle: Option<&decision::Model>,
        asked: (Role, &provider_model::Model, DateTime<Utc>),
        cost: Option<&str>,
        tokens: &[(&str, i64, Option<&str>)],
    ) -> ai_call::Model {
        let (role, model, called_at) = asked;
        let mut call: ai_call::ActiveModel = called(db, agent, called_at, cost).await.into();
        call.decision_id = Set(cycle.map(|cycle| cycle.id));
        call.role = Set(Some(role));
        call.provider = Set(model.provider);
        call.provider_model_id = Set(Some(model.id));
        let call = call.update(db).await.unwrap();
        for (token_type, tokens, unit_price) in tokens {
            ai_call_token::ActiveModel {
                ai_call_id: Set(call.id),
                token_type: Set((*token_type).to_owned()),
                user_id: Set(agent.user_id),
                tokens: Set(*tokens),
                unit_price: Set(unit_price.map(decimal)),
            }
            .insert(db)
            .await
            .unwrap();
        }
        call
    }

    /// COST-004 to COST-008: the page of an agent, its cost page and the
    /// dashboard show what its AI calls cost, as an estimate, with where it
    /// stands against its budgets. The records are exported as CSV. All of
    /// it is the owner's alone (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_ai_cost_of_an_agent_is_shown_as_an_estimate_and_exported() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, _) = signed_up(&state, "grace@example.com").await;
        let team = catalog(db).await;
        let (gpt, claude) = (&team[2], &team[3]);
        keys(&state, &account, &PROVIDERS).await;
        // A name that a spreadsheet would take for a formula.
        let submitted = Submitted {
            name: "=Scalper, \"fast\"".to_owned(),
            daily_ai_budget: "0.05".to_owned(),
            monthly_ai_budget: "40".to_owned(),
            ..form(&state, &team)
        };
        // A page tells the time that it is served at.
        let now = Utc::now();
        let agent = agents::create(&state, &account, &submitted, now)
            .await
            .unwrap();
        let id = agent.id;
        let page_of = format!("/agents/{id}");
        let cost_page = format!("/agents/{id}/cost");

        // Before any call.
        let (status, headers, page) = get(&state, &cost_page, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("No AI call has been made for this agent yet."));
        // COST-007.
        assert!(
            page.contains("<strong>Every cost here is an estimate.</strong>"),
            "{page}"
        );
        assert!(page.contains("Your provider's own invoice is authoritative."));
        let budgets = section(&page, "budgets");
        assert!(
            budgets.contains("$0.00 of $0.05 used in this UTC day: 0%"),
            "{budgets}"
        );
        assert!(budgets.contains("$0.00 of $40.00 used in this UTC month: 0%"));
        assert_eq!(count(budgets, r#"<span class="state"#), 0, "{budgets}");
        // A name is text, whatever it holds.
        assert!(page.contains("=Scalper, &#34;fast&#34;"), "{page}");

        // A cycle of today on paper: a call that is priced and one that is
        // not. And a call of 40 days ago.
        let cycle = decision::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            mode: Set(Mode::Paper),
            candle_close_at: Set(now),
            status: Set(decision::Status::Completed),
            action: Set(None),
            final_decision: Set(None),
            computed: Set(None),
            made: Set(None),
            risk_guard: Set(None),
            ai_cost: Set(None),
            started_at: Set(now),
            finished_at: Set(Some(now)),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
        let used = [
            ("output", 200, Some("10.00")),
            ("input", 1_000, Some("1.25")),
        ];
        let asked = (Role::Strategist, gpt, now);
        call(db, &agent, Some(&cycle), asked, Some("0.03"), &used).await;
        let asked = (Role::RiskReviewer, claude, now);
        call(
            db,
            &agent,
            Some(&cycle),
            asked,
            None,
            &[("input", 300, None)],
        )
        .await;
        let long_ago = now - TimeDelta::days(40);
        let asked = (Role::Strategist, gpt, long_ago);
        call(db, &agent, None, asked, Some("1.5"), &[]).await;
        // A trade that closed today: 10 less fees of 0.4 and funding of 0.1.
        let mut trade: trade::ActiveModel = closed_trade(db, &agent, now, "10").await.into();
        trade.quote_asset = Set(Some("USDT".to_owned()));
        trade.update(db).await.unwrap();

        let (_, _, page) = get(&state, &cost_page, Some(&ada)).await;
        assert!(!page.contains("No AI call has been made"), "{page}");
        // COST-004: today and the lifetime. COST-003: the call of unknown
        // cost is left out, and told of.
        let total = section(&page, "estimated");
        let left_out = "1 call of unknown cost left out";
        let today =
            format!("<dt>Today</dt>\n          <dd>$0.03 <small>2 calls, {left_out}</small></dd>");
        assert!(total.contains(&today), "{total}");
        let lifetime = format!(
            "<dt>Lifetime</dt>\n          <dd>$1.53 <small>3 calls, {left_out}</small></dd>"
        );
        assert!(total.contains(&lifetime), "{total}");
        // By provider, model and role.
        let by_provider = section(&page, "by-provider");
        for column in ["Today", "7 days", "30 days", "Lifetime"] {
            let head = format!(r#"<th scope="col" class="number">{column}</th>"#);
            assert_eq!(count(by_provider, &head), 1, "{column}");
        }
        assert!(by_provider.contains(r#"<th scope="row">Claude</th>"#));
        assert!(by_provider.contains(r#"<th scope="row">GPT</th>"#));
        // Unknown, and never nothing.
        let unknown = r#"<td class="number">Unknown<span class="measured">1 call</span></td>"#;
        assert_eq!(count(by_provider, unknown), 4, "{by_provider}");
        let known = r#"<td class="number">$0.03<span class="measured">1 call</span></td>"#;
        assert_eq!(count(by_provider, known), 3, "{by_provider}");
        let all = r#"<td class="number">$1.53<span class="measured">2 calls</span></td>"#;
        assert_eq!(count(by_provider, all), 1, "{by_provider}");
        let by_model = section(&page, "by-model");
        assert!(
            by_model.contains(r#"<th scope="row">gpt-test-1 (test) <small>GPT</small></th>"#),
            "{by_model}"
        );
        let by_role = section(&page, "by-role");
        assert!(by_role.contains(r#"<th scope="row">Strategist</th>"#));
        assert!(by_role.contains(r#"<th scope="row">Risk Reviewer</th>"#));
        assert!(!by_role.contains("Market Analyst"), "{by_role}");

        // COST-005: for each cycle and each trade, in the mode it was in.
        let on_paper = section(&page, "paper");
        assert!(on_paper.contains(r#"<span class="mode paper">Paper</span>"#));
        assert!(!page.contains(r#"<section aria-labelledby="live">"#));
        let row = |name: &str| {
            let from = on_paper.find(&format!(r#"<th scope="row">{name} "#));
            let rest = &on_paper[from.unwrap_or_else(|| panic!("{name}: {on_paper}"))..];
            &rest[..rest.find("</tr>").unwrap()]
        };
        assert_eq!(count(row("Cycles"), r#"<td class="number">1</td>"#), 4);
        assert_eq!(
            count(row("AI cost per cycle"), r#"<td class="number">$0.03</td>"#),
            4
        );
        assert_eq!(
            count(row("AI cost per trade"), r#"<td class="number">$0.03</td>"#),
            4
        );
        assert_eq!(
            count(
                row("Trading result"),
                r#"<td class="number"><span class="rise">+9.50 USDT</span></td>"#
            ),
            4
        );
        let after = r#"<td class="number"><span class="rise">+$9.47</span><span class="measured">1 call of unknown cost left out</span></td>"#;
        assert_eq!(count(row("Trading result after AI cost"), after), 4);
        // The call of 40 days ago belongs to no cycle, and so to no mode.
        assert!(
            section(&page, "measured").contains(
                "for neither mode: Today $0.00, 7 days $0.00, 30 days $0.00, Lifetime $1.50."
            ),
            "{page}"
        );

        // COST-006: where it stands against its budgets. The call of 40 days
        // ago is of another month.
        let budgets = section(&page, "budgets");
        assert!(
            budgets.contains("$0.03 of $0.05 used in this UTC day: 60%"),
            "{budgets}"
        );
        assert!(budgets.contains("1 call of unknown cost is not counted."));
        assert!(budgets.contains("$0.03 of $40.00 used in this UTC month: 0%"));

        // The page of the agent tells the same in short, and leads here.
        let (_, _, page) = get(&state, &format!("{page_of}?tab=cost"), Some(&ada)).await;
        let cost = testutil::records(&page);
        let today = format!("<dt>Today</dt><dd>$0.03 <small>2 calls, {left_out}</small></dd>");
        assert!(cost.contains(&today), "{cost}");
        let lifetime =
            format!("<dt>Lifetime</dt><dd>$1.53 <small>3 calls, {left_out}</small></dd>");
        assert!(cost.contains(&lifetime), "{cost}");
        assert!(cost.contains("<b>Daily budget</b>"), "{cost}");
        assert!(cost.contains("$0.03 of $0.05 used in this UTC day: 60%"));
        assert!(cost.contains("Estimates in US dollars"), "{cost}");
        assert!(cost.contains("Your provider's own invoice is authoritative."));
        assert!(
            cost.contains(&format!(r#"<a href="{cost_page}">"#)),
            "{cost}"
        );
        assert!(!page.contains(r#"<h2 id="blockers">"#), "{page}");

        // The dashboard: the 30 days and today of the agent, the lifetime,
        // and the lifetime by provider.
        let (_, _, page) = get(&state, "/agents", Some(&ada)).await;
        let head = r#"<th scope="col" role="columnheader" class="number">AI cost, 30 days</th>"#;
        assert_eq!(count(&page, head), 1, "{page}");
        let shown = format!(
            r#"<td role="cell" class="number" data-label="AI cost, 30 days"><a href="{cost_page}">$0.03</a><span class="measured">1 call of unknown cost left out</span><span class="measured">$0.03 today</span></td>"#
        );
        assert_eq!(count(&page, &shown), 1, "{page}");
        let whole = r#"<dt>AI cost so far</dt><dd><span class="veiled">$1.53</span>"#;
        assert_eq!(count(&page, whole), 1, "{page}");
        let by_provider = section(&page, "cost");
        assert_eq!(count(by_provider, "<li"), 2, "{by_provider}");
        assert!(by_provider.contains("GPT"), "{by_provider}");
        assert!(by_provider.contains("Claude"), "{by_provider}");
        assert!(by_provider.contains("Unknown"), "{by_provider}");
        assert!(by_provider.contains("An estimate in US dollars"));
        assert!(
            page.contains(r#"<a class="end" href="/cost/export" download>"#),
            "{page}"
        );

        // A budget that is used up says so, and stands in the way.
        let asked = (Role::Strategist, gpt, now);
        call(db, &agent, Some(&cycle), asked, Some("0.02"), &[]).await;
        let (_, _, page) = get(&state, &cost_page, Some(&ada)).await;
        let budgets = section(&page, "budgets");
        assert!(
            budgets.contains(
                r#"$0.05 of $0.05 used in this UTC day: 100% <span class="state invalid">Used up</span>"#
            ),
            "{budgets}"
        );
        assert!(budgets.contains("No model is asked for this agent until"));
        let (_, _, page) = get(&state, &page_of, Some(&ada)).await;
        assert!(
            section(&page, "blockers")
                .contains("The agent has used up its daily AI budget: $0.05 of $0.05."),
            "{page}"
        );

        // COST-008: the records of today, as a file.
        let export = format!("{cost_page}/export");
        let (status, headers, file) =
            get(&state, &format!("{export}?period=today"), Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{file}");
        assert_eq!(headers[header::CONTENT_TYPE], "text/csv; charset=utf-8");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let named = format!(
            "attachment; filename=\"ecnanib-ai-calls-agent-{id}-{}.csv\"",
            now.format("%Y-%m-%d")
        );
        assert_eq!(headers[header::CONTENT_DISPOSITION], named.as_str());
        let lines: Vec<&str> = file.split_terminator("\r\n").collect();
        assert_eq!(lines.len(), 4, "{file}");
        assert_eq!(format!("{}\r\n", lines[0]), export::header());
        let called_at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        // The name stays a name: quoted, and no formula.
        let of_agent = format!(
            r#"{called_at},{id},"'=Scalper, ""fast""",{},decision"#,
            cycle.id
        );
        assert_eq!(
            lines[1],
            format!(
                r#"{of_agent},strategist,gpt,"gpt-test-1",succeeded,1200,1000,1.25,200,10,,,,,0.03"#
            )
        );
        // COST-003: no cost, and not a cost of 0.
        assert_eq!(
            lines[2],
            format!(
                r#"{of_agent},risk_reviewer,claude,"claude-test-1",succeeded,1200,300,,,,,,,,"#
            )
        );
        assert!(lines[3].ends_with(",0.02"), "{}", lines[3]);
        // Every call that is kept, where the address names no period.
        for period in ["", "?period=all", "?period=year"] {
            let (_, _, file) = get(&state, &format!("{export}{period}"), Some(&ada)).await;
            assert_eq!(count(&file, "\r\n"), 5, "{period}: {file}");
        }
        let (_, _, file) = get(&state, &format!("{export}?period=30"), Some(&ada)).await;
        assert_eq!(count(&file, "\r\n"), 4, "{file}");

        // All the calls of the user: also those that validated a key. The
        // four keys were validated when they were stored.
        let mut validation: ai_call::ActiveModel = called(db, &agent, now, None).await.into();
        validation.agent_id = Set(None);
        validation.purpose = Set(ai_call::Purpose::Validation);
        validation.role = Set(None);
        validation.outcome = Set(ai_call::Outcome::Failed);
        validation.update(db).await.unwrap();
        let (status, headers, file) = get(&state, "/cost/export", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        let named = format!(
            "attachment; filename=\"ecnanib-ai-calls-{}.csv\"",
            now.format("%Y-%m-%d")
        );
        assert_eq!(headers[header::CONTENT_DISPOSITION], named.as_str());
        let lines: Vec<&str> = file.split_terminator("\r\n").collect();
        assert_eq!(lines.len(), 10, "{file}");
        assert_eq!(count(&file, ",,,,validation,,"), 5, "{file}");
        // It names no agent, cycle, role or model, and its cost is not known.
        assert_eq!(
            lines[9],
            format!("{called_at},,,,validation,,gpt,,failed,1200,,,,,,,,,")
        );
        // The file of the agent does not hold it.
        let (_, _, file) = get(&state, &export, Some(&ada)).await;
        assert_eq!(count(&file, "\r\n"), 5, "{file}");

        // More calls than a batch holds are all in the file, in the order
        // that they were recorded in.
        let many = (0..export::BATCH + 5).map(|_| ai_call::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(Some(agent.id)),
            decision_id: Set(None),
            purpose: Set(ai_call::Purpose::Decision),
            role: Set(Some(Role::MarketAnalyst)),
            provider: Set(gpt.provider),
            provider_model_id: Set(Some(gpt.id)),
            cost: Set(Some(decimal("0.0001"))),
            outcome: Set(ai_call::Outcome::Succeeded),
            called_at: Set(now),
            response_ms: Set(900),
            ..Default::default()
        });
        ai_call::Entity::insert_many(many).exec(db).await.unwrap();
        let (status, _, file) = get(&state, &export, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        let lines: Vec<&str> = file.split_terminator("\r\n").collect();
        assert_eq!(lines.len() as u64, 5 + export::BATCH + 5);
        assert!(lines[1].ends_with(",0.03"), "{}", lines[1]);
        assert!(lines.last().unwrap().ends_with(",0.0001"));
        assert_eq!(count(&file, ",market_analyst,"), 1005);

        // ACC-004: none of it is another user's.
        for path in [&cost_page, &export] {
            let (status, _, body) = get(&state, path, Some(&grace)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            assert!(!body.contains("Scalper"), "{path}");
        }
        let (status, _, file) = get(&state, "/cost/export", Some(&grace)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(file, export::header());
        let (_, _, page) = get(&state, "/agents", Some(&grace)).await;
        let whole = r#"<dt>AI cost so far</dt><dd><span class="veiled">$0.00</span>"#;
        assert_eq!(count(&page, whole), 1, "{page}");
        assert!(page.contains("No AI call has been made yet."), "{page}");
        // An address that names no agent names nothing.
        for named in ["abc", "0x1", "-1"] {
            for rest in ["cost", "cost/export"] {
                let path = format!("/agents/{named}/{rest}");
                let (status, _, _) = get(&state, &path, Some(&ada)).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            }
        }
    }

    #[test]
    fn an_export_is_of_the_period_that_its_address_names() {
        let chosen = |period: Option<&str>| Chosen {
            period: period.map(str::to_owned),
        };
        assert_eq!(chosen(Some("today")).period(), Period::Today);
        assert_eq!(chosen(Some("7")).period(), Period::SevenDays);
        assert_eq!(chosen(Some("30")).period(), Period::ThirtyDays);
        assert_eq!(chosen(Some("all")).period(), Period::Lifetime);
        // Every call that is kept, where it names none.
        assert_eq!(chosen(None).period(), Period::Lifetime);
        assert_eq!(chosen(Some("year")).period(), Period::Lifetime);
        let at = Utc.with_ymd_and_hms(2026, 12, 23, 23, 59, 59).unwrap();
        assert_eq!(day(at), "2026-12-23");
    }
}
