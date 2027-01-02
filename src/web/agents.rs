//! The agent pages (AGT-001 to AGT-011): the dashboard of a user's agents,
//! the editor of an agent, the page of one, and the switch to Live.
//!
//! The rules are in [`agents`]. A form that is refused comes back with what
//! was typed and with the reason. An action that was carried out leads to
//! the page of the agent, so that reloading repeats nothing.
//!
//! An agent is addressed by its identifier and is always read as the
//! signed-in user's: another user's agent does not exist here (ACC-004), for
//! an Administrator either (ADM-002).
//!
//! Paper is told from Live by a badge, which Live has not, wherever an
//! agent, a position or a result is shown (UI-004). The dashboard tells what
//! the trades of each agent came to, for each mode apart (UI-005).
//!
//! The dashboard and the page of an agent are kept current while they are
//! open (UI-002): their `data-live` regions, by `static/app.js`.
//!
//! The pages lead a new user to an agent that runs on paper, without any
//! documentation (USE-001). The dashboard shows the three steps until an
//! agent of the account has been started: a key of an AI provider, an
//! agent, its start. The editor proposes a new agent only models that its
//! user holds a key for, and says before anything is typed what is missing.
//! The page of a draft says what starting it does.
//!
//! The editor proposes a new agent its team (TEAM-004), and says which
//! providers the user holds no key for (TEAM-005). The page of an agent shows
//! how strong each model has proved in its role and the team that this
//! recommends (TEAM-006), which the user applies there (TEAM-007). Both warn
//! where one provider holds more than one role (TEAM-008). The page of an
//! agent also lists its latest decisions, each with why the agent acted or
//! held (DEC-014).
//!
//! The page of an agent shows its position, the orders that rest for it and
//! its last trades, and closes the position at once when its user asks for
//! it (AGT-008).
//!
//! The programming interface tells the same of an agent, in JSON (API-005):
//! [`detail`] reads what the page reads.

use std::collections::{HashMap, HashSet};

use askama::Template;
use axum::{
    Form, Router,
    extract::{FromRequestParts, Path, Query, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, prelude::Decimal,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    cycle::{self, Assets, Cycle, SCALE, Station, Ticket},
    dashboard::dashboard,
    decisions::{Chart, Line, Working},
    minute,
    models::usd,
    orders::{OrderRow, is_closing},
    page,
    records::{self, Held, Measured, Records, Tab},
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    agents::{
        self, Action, Blocker, Changeable, Consent, Refusal, Submitted,
        settings::{self, LONGEST_NAME, LONGEST_PAIR, written},
        team::{self, Strength},
    },
    amounts::{places_of, signed_to},
    catalog::{self, Prices, in_words},
    costs::budget::{self, WARN_AT_PERCENT},
    db::entity::{
        agent::{self, Mode, State as AgentState},
        audit_event,
        credential::Service,
        provider_model, trade,
    },
    exchange::{Interval, MarketType},
    experience::trading,
    orders::{self, Closing},
    prompts::{self, Context},
    provider::{ProviderId, Role, token_type},
    risk,
    scheduler::Timeframe,
};

/// How many of its last closed trades the chart of an agent marks. Those
/// that are older than its candles are not drawn.
const MARKED_TRADES: u64 = 50;

pub fn routes() -> Router<AppState> {
    let mut routes = Router::new()
        .route("/agents", get(dashboard_page).post(create))
        .route("/agents/new", get(new_page))
        .route("/agents/stop-all", get(stop_page).post(stop_all))
        .route("/agents/{id}", get(agent_page).post(save))
        .route("/agents/{id}/edit", get(edit_page))
        .route("/agents/{id}/duplicate", post(duplicate))
        .route("/agents/{id}/archive", post(archive))
        .route("/agents/{id}/team", post(apply_team))
        .route("/agents/{id}/close-position", post(close_position))
        .route("/agents/{id}/live", get(live_page).post(go_live))
        .route("/agents/{id}/paper", post(go_paper));
    for action in Action::ALL {
        let path = format!("/agents/{{id}}/{}", action.slug());
        let handler =
            move |State(state): State<AppState>, current: CurrentUser, Named(id): Named| {
                act(state, current, id, action)
            };
        routes = routes.route(&path, post(handler));
    }
    routes
}

/// The agent that the address of a request names. An address that holds no
/// number names none, and does not exist.
pub(super) struct Named(pub(super) i64);

impl<S: Send + Sync> FromRequestParts<S> for Named {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let named = Path::<String>::from_request_parts(parts, state).await;
        named
            .ok()
            .filter(|Path(id)| id.len() <= 18 && id.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|Path(id)| id.parse().ok())
            .map(Self)
            .ok_or(StatusCode::NOT_FOUND)
    }
}

/// The actions that are taken from `state`.
pub(super) fn allowed(state: AgentState) -> Vec<Action> {
    Action::ALL
        .into_iter()
        .filter(|action| action.from(state).is_some())
        .collect()
}

#[derive(Template)]
#[template(path = "agent.html")]
struct AgentPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    id: i64,
    name: &'a str,
    market: MarketType,
    pair: &'a str,
    timeframe: Timeframe,
    leverage: i32,
    mode: Mode,
    state: AgentState,
    /// Why it does not run, in a few words, where that is known.
    halted_by: Option<String>,
    /// When it was archived, in UTC.
    archived: Option<String>,
    actions: Vec<Action>,
    /// What stands in the way of it running (AGT-005).
    blockers: Vec<String>,
    /// Whether new positions are halted for the whole service (RSK-008).
    halted: bool,
    /// Live mode is open to the user (LEG-006). While it is not, the page
    /// says so in place of the way to the switch.
    live_open: bool,
    /// The candle close that the agent decides at next, while it runs: as
    /// the script counts down to it, and in UTC.
    next_close: Option<(i64, String)>,
    assets: Assets,
    /// The candles that the chart can show, by the names of their lengths.
    intervals: [Interval; 4],
    /// The latest cycle that asked anybody. None while there is none.
    cycle: Option<Line>,
    /// The seven steps of that cycle, those that are taken together side by
    /// side (UI-005, ANI-002).
    steps: Vec<Vec<Station>>,
    ticket: Ticket,
    /// The candles that the team last decided on, for a browser that runs
    /// no script.
    chart: Option<Chart>,
    /// What the chart marks of the agent's trading.
    traded: Vec<Traded>,
    tab: Tab,
    /// How many positions it holds and how many of its orders rest.
    positions: usize,
    resting: usize,
    /// Whether an order that closes its position is on its way.
    closing: bool,
    /// The orders that rest, for the programming interface, which tells
    /// them with the position. The page lists them under a tab of their own.
    orders: Vec<OrderRow>,
    records: Records,
}

/// A trade as the chart marks it: where the position was opened, and where
/// it was closed. An open one has the levels that protect it.
struct Traded {
    id: i64,
    long: bool,
    opened: i64,
    entry: String,
    /// When it closed, at what price, and what it made, as it is read.
    closed: Option<(i64, String, String)>,
    stop_loss: Option<String>,
    take_profit: Option<String>,
}

impl Traded {
    fn of(trade: &trade::Model) -> Self {
        let net = trade
            .result
            .map(|result| trading::net(result, trade.fees, trade.funding));
        let closed = trade.closed_at.zip(trade.exit_price).zip(net);
        let open = trade.closed_at.is_none();
        let level = |level: Option<Decimal>| level.filter(|_| open).map(written);
        Self {
            id: trade.id,
            long: trade.direction == trade::Direction::Long,
            opened: trade.opened_at.timestamp_millis(),
            entry: written(trade.entry_price),
            closed: closed.map(|((at, exit), net)| {
                let net = signed_to(net, places_of(trade.quantity * trade.entry_price));
                (at.timestamp_millis(), written(exit), net)
            }),
            stop_loss: level(trade.stop_loss),
            take_profit: level(trade.take_profit),
        }
    }
}

/// A role of an agent's team, and the model that holds it.
pub(super) struct Member {
    pub(super) role: Role,
    pub(super) model: Option<MemberModel>,
    /// What is measured of the model in the role (TEAM-006).
    pub(super) measured: String,
    /// The model that the measurements recommend in its place.
    pub(super) recommended: Option<String>,
    /// What it did in the role for this agent.
    pub(super) cells: Measured,
}

pub(super) struct MemberModel {
    pub(super) name: String,
    pub(super) provider: Service,
    pub(super) deprecated: bool,
    pub(super) removed: bool,
    pub(super) unpriced: bool,
}

impl Member {
    /// The member as the programming interface tells it (API-005), with
    /// each of its figures under the name of its column.
    pub(super) fn told(&self, columns: &[&str]) -> Value {
        let figures = columns.iter().zip(&self.cells);
        json!({
            "role": self.role.to_string(),
            "model": self.model.as_ref().map(|model| json!({
                "name": model.name,
                "provider": model.provider.to_string(),
                "deprecated": model.deprecated,
                "removed": model.removed,
                "unpriced": model.unpriced,
            })),
            "measured": self.measured,
            "recommended": self.recommended,
            "figures": figures.map(|(name, cell)| cell.told(name)).collect::<Vec<_>>(),
        })
    }
}

/// A line of the history of an agent.
pub(super) struct Told {
    /// What tells it from the other lines, so that the page knows a line
    /// that is new (ANI-001).
    pub(super) id: i64,
    /// When, in UTC.
    pub(super) at: String,
    pub(super) what: String,
}

#[derive(Template)]
#[template(path = "agent_editor.html")]
struct EditorPage<'a> {
    account: Option<Account<'a>>,
    error: Option<String>,
    /// The agent that is edited: its identifier and its name as stored. None
    /// for a new one.
    editing: Option<(i64, &'a str)>,
    /// The mode of the agent: a new one trades on paper (UI-004).
    mode: Mode,
    form: &'a Submitted,
    changeable: Changeable,
    markets: Vec<Choice>,
    timeframes: Vec<TimeframeChoice>,
    /// Live mode is open to the user (LEG-006), and so can be asked for.
    live_open: bool,
    /// The asset that the capital is counted in: the quote asset of the
    /// pair. Empty while the exchange has not told it.
    paid_in: String,
    /// The limits that matter to every trade, each with a slider, and what
    /// they are by default and at most, in the same order.
    risk: [Field; 3],
    defaults: [String; 3],
    at_most: [String; 3],
    daily_budget: Field,
    /// What most agents leave as it is proposed: out of the way until it is
    /// opened. It is open where something in it differs from what is
    /// proposed, and where the form was refused: that may be about it.
    more: [Field; 4],
    more_open: bool,
    roles: Vec<RoleField>,
    /// The providers that the user holds no valid key for, in words
    /// (TEAM-005). None if there is a key for each.
    no_key: Option<String>,
    /// The providers that the user holds a valid key for, in words. None if
    /// there is a key for none: then no role can take a model, and the page
    /// of a new agent says so before anything is typed (USE-001).
    held: Option<String>,
    /// The catalog holds no model that can be chosen.
    catalog_empty: bool,
    longest_name: usize,
    longest_pair: usize,
}

/// One of the values of a setting that has a few.
struct Choice {
    value: String,
    label: String,
    selected: bool,
}

/// A timeframe to choose, and what the choice brings with it (PRM-001,
/// PRM-002).
struct TimeframeChoice {
    choice: Choice,
    /// The chart that the agent's own is read within.
    context: Context,
    /// How long a position is expected to be held.
    holding: &'static str,
}

/// A setting that is a number.
struct Field {
    name: &'static str,
    label: &'static str,
    value: String,
    /// The unit that it is told in, after the field.
    unit: &'static str,
    /// What the number may be.
    hint: String,
    required: bool,
    /// The bounds and the step of the slider beside the field, for a number
    /// that has both bounds. The slider is a help of the page: what is
    /// written in the field is what is sent.
    slider: Option<[String; 3]>,
}

/// The model of a role, to choose from the catalog (AGT-003, TEAM-003).
struct RoleField {
    role: Role,
    /// The provider that the default team gives the role (TEAM-004).
    suggested: Service,
    /// The provider that the role sets out with while no model is chosen
    /// for it: the model is then the user's to choose.
    sets_out: Option<Service>,
    /// Why the model that held the role is not among the choices.
    gone: Option<String>,
    providers: Vec<ProviderChoices>,
}

struct ProviderChoices {
    provider: Service,
    /// Whether the user holds a valid key for the provider (TEAM-005).
    has_key: bool,
    models: Vec<Choice>,
}

#[derive(Template)]
#[template(path = "agents_stop.html")]
struct StopPage<'a> {
    account: Option<Account<'a>>,
    /// The agents that would be stopped: the name, the mode and the state
    /// of each.
    stops: Vec<(String, Mode, AgentState)>,
}

#[derive(Template)]
#[template(path = "agent_live.html")]
struct LivePage<'a> {
    account: Option<Account<'a>>,
    /// What was just done with the agent.
    notice: Option<String>,
    error: Option<String>,
    id: i64,
    name: &'a str,
    market: MarketType,
    pair: &'a str,
    capital: String,
    /// Why the agent cannot change its mode as it is now. Then there is
    /// nothing to confirm.
    fixed: Option<String>,
    /// The user has acknowledged the risk disclosure before (LEG-002).
    acknowledged: bool,
    /// What would stand in the way of the agent running in Live mode.
    blockers: Vec<String>,
}

/// What a user says to switch an agent to Live. A box that is not ticked
/// sends nothing.
#[derive(Deserialize)]
struct LiveForm {
    #[serde(default)]
    confirm: String,
    #[serde(default)]
    acknowledge: String,
}

/// Which of its records the address of the page of an agent opens.
#[derive(Deserialize)]
struct Open {
    tab: Option<String>,
}

/// What an action that was carried out leaves in the address of the page it
/// leads to.
#[derive(Deserialize)]
struct Done {
    done: Option<String>,
    count: Option<String>,
}

impl Done {
    /// What was done with the agent named `name`. Only what is known is
    /// said: nothing of the address reaches the page.
    fn with_agent(&self, name: &str) -> Option<String> {
        let said = match self.done.as_deref()? {
            "created" => format!(
                "{name} is created: a draft that trades on paper. Start it when it is ready."
            ),
            "on-paper" => {
                format!("{name} is created, and trades on paper until you confirm the switch.")
            }
            "copied" => format!("{name} is a copy: a draft that trades on paper."),
            "saved" => format!("The settings of {name} are saved."),
            "reassigned" => format!("The team of {name} is reassigned as recommended."),
            "started" => format!("{name} is running."),
            "paused" => format!("{name} is paused."),
            "resumed" => format!("{name} is running again."),
            "stopped" => format!("{name} is stopped."),
            "live" => {
                format!("{name} is in Live mode. When it runs, it trades with real funds.")
            }
            "paper" => format!("{name} is in Paper mode. It sends no order to the exchange."),
            "closed" => format!("The position of {name} is closed."),
            "closing" => format!(
                "The order that closes the position of {name} is sent. The position is closed \
                 when the order is filled."
            ),
            _ => return None,
        };
        Some(said)
    }

    /// What was done with the agents of the user.
    fn with_all(&self) -> Option<String> {
        match self.done.as_deref()? {
            "archived" => Some("The agent is archived.".to_owned()),
            "stopped-all" => {
                let count: u64 = self.count.as_deref()?.parse().ok()?;
                Some(match count {
                    0 => "No agent was running, paused or in error: there was nothing to stop."
                        .to_owned(),
                    1 => "1 agent is stopped.".to_owned(),
                    count => format!("{count} agents are stopped."),
                })
            }
            _ => None,
        }
    }
}

/// The word that the address holds after `action` was carried out.
fn done_word(action: Action) -> &'static str {
    match action {
        Action::Start => "started",
        Action::Pause => "paused",
        Action::Resume => "resumed",
        Action::Stop => "stopped",
    }
}

/// Where an action that was carried out on the agent `id` leads: to its
/// page, so that reloading it repeats nothing.
fn done(id: i64, word: &str) -> Response {
    Redirect::to(&format!("/agents/{id}?done={word}")).into_response()
}

/// [`done`], with `tab` of the records of the agent open.
fn done_in(id: i64, tab: Tab, word: &str) -> Response {
    match tab {
        Tab::Positions => done(id, word),
        tab => {
            let address = format!("/agents/{id}?tab={}&done={word}", tab.slug());
            Redirect::to(&address).into_response()
        }
    }
}

/// What to tell the user about an action that was not carried out. An error
/// that is not the user's to mend is logged and answered as it is.
fn refused(error: agents::Error) -> Result<(StatusCode, Refusal), Response> {
    match error {
        // Deleted while the request was under way. Its session is gone too.
        agents::Error::Refused(Refusal::NoAccount) => Err(Redirect::to("/sign-in").into_response()),
        agents::Error::Refused(Refusal::NoAgent) => Err(StatusCode::NOT_FOUND.into_response()),
        agents::Error::Refused(refusal) => {
            let status = match refusal {
                // The agent is not as the page that asked had shown it.
                Refusal::NotFrom(..)
                | Refusal::Archived
                | Refusal::MarketFixed
                | Refusal::CapitalFixed
                | Refusal::ModeFixed
                | Refusal::NotAtRest
                | Refusal::AlreadyIn(_)
                | Refusal::RecommendationChanged => StatusCode::CONFLICT,
                // LEG-006: not for this user to do, whatever the form says.
                Refusal::LiveClosed => StatusCode::FORBIDDEN,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            Ok((status, refusal))
        }
        error => {
            tracing::error!(%error, "an agent action failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

/// A page that could not be read is logged and answered as it is.
fn or_failed(built: Result<Response, DbErr>) -> Response {
    built.unwrap_or_else(|error| {
        tracing::error!(%error, "reading the agents of an account");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

/// The agent `id` of `current`, if they have it.
pub(super) async fn owned(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
) -> Result<Option<agent::Model>, DbErr> {
    current
        .find::<agent::Entity>()
        .filter(agent::Column::Id.eq(id))
        .one(&state.db)
        .await
}

/// The page of `agent` with `tab` of its records open, after an action that
/// was carried out (`notice`), one that was not (`error`), or neither.
async fn agent_view(
    state: &AppState,
    current: &CurrentUser,
    agent: &agent::Model,
    tab: Tab,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Result<Response, DbErr> {
    let view = AgentPage {
        notice,
        error,
        ..read(state, current, agent, tab).await?
    };
    Ok(page(status, &view))
}

/// `agent` as the programming interface tells it (API-005), with `tab` of
/// its records: what its page shows, and nothing that takes a price of now.
///
/// As on the dashboard, an amount is told as the page words it, a market, a
/// mode and a state as the database writes them, and a time in milliseconds,
/// for the app to tell in the time zone of the device (UI-003). Nothing of
/// what the agent may be made to do is told: the interface changes nothing.
pub(super) async fn detail(
    state: &AppState,
    current: &CurrentUser,
    agent: &agent::Model,
    tab: Tab,
) -> Result<Value, DbErr> {
    let view = read(state, current, agent, tab).await?;
    let steps = view.steps.iter().flatten().map(Station::told);
    Ok(json!({
        "id": view.id,
        "name": view.name,
        "pair": view.pair,
        "market": view.market.slug(),
        "leverage": view.leverage,
        "timeframe": view.timeframe.to_string(),
        "mode": view.mode.slug(),
        "state": view.state.slug(),
        "halted_by": view.halted_by,
        "base": view.assets.base,
        "unit": view.assets.quote,
        "archived": agent.archived_at.map(|at| at.timestamp_millis()),
        "next": view.next_close.as_ref().map(|(at, _)| at),
        "halted": view.halted,
        "blockers": view.blockers,
        "cycle": view.cycle.as_ref().map(Line::told),
        "steps": steps.collect::<Vec<_>>(),
        "holds": { "positions": view.positions, "orders": view.resting },
        "records": view.records.told(view.tab, &view.orders),
    }))
}

/// What the page of `agent` shows with `tab` of its records open, as it
/// stands now, with nothing to say of an action.
async fn read<'a>(
    state: &AppState,
    current: &'a CurrentUser,
    agent: &'a agent::Model,
    tab: Tab,
) -> Result<AgentPage<'a>, DbErr> {
    let (db, now) = (&state.db, Utc::now());
    let archived = agent.archived_at.is_some();
    let blockers = match archived {
        true => Vec::new(),
        false => agents::blockers(db, &state.settings, agent, now).await?,
    };
    let assets = Assets::read(state, agent).await;
    let open = orders::open_orders(db, agent.id).await?;
    let position = match orders::position(db, agent.id).await? {
        Some(position) => {
            let left = orders::left(db, &position).await?;
            Some((position, left))
        }
        None => None,
    };
    let at_work = Working::read(db, agent).await?;
    let (cycle, steps, ticket, chart) = match &at_work.cycle {
        Some(latest) => {
            let cycle = Cycle {
                agent,
                decision: &latest.decision,
                seated: &latest.seated,
                work: &latest.work,
                snapshot: latest.snapshot.as_ref(),
                orders: &latest.orders,
                held: position
                    .as_ref()
                    .map(|(position, left)| (position.direction, *left)),
                assets: &assets,
            };
            let chart = latest.snapshot.as_ref().and_then(Chart::of);
            let line = Line::of(&latest.decision);
            (Some(line), cycle.stations(), cycle.ticket(), chart)
        }
        None => {
            let running = agent.state == AgentState::Running && !archived;
            let steps = cycle::idle(agent.mode, &at_work.holders);
            (None, steps, cycle::no_ticket(running), None)
        }
    };
    // UI-004: the trades of the other mode are none of what the chart
    // shows.
    let trades = orders::closed_trades(db, agent.id, MARKED_TRADES).await?;
    let traded = position
        .iter()
        .map(|(position, _)| position)
        .chain(trades.iter().filter(|trade| trade.mode == agent.mode))
        .map(Traded::of)
        .collect();
    let held = Held {
        position: position.as_ref(),
        open: &open,
        assets: &assets,
    };
    let records = records::read(state, agent, tab, held, now).await?;
    let resting = open.iter().map(|order| OrderRow::of(order, &assets));
    let resting: Vec<OrderRow> = resting.collect();
    Ok(AgentPage {
        account: Some(current.account()),
        notice: None,
        error: None,
        id: agent.id,
        name: &agent.name,
        market: agent.market_type,
        pair: &agent.pair,
        timeframe: agent.timeframe,
        leverage: agent.leverage,
        mode: agent.mode,
        state: agent.state,
        halted_by: halted_by(db, agent).await?,
        archived: agent.archived_at.map(minute),
        actions: match archived {
            true => Vec::new(),
            false => allowed(agent.state),
        },
        blockers: blockers.iter().map(Blocker::to_string).collect(),
        // An archived agent opens nothing anyway.
        halted: !archived && risk::halt::current(db).await?.is_some(),
        live_open: agents::live_is_open_to(&state.settings, Some(&current.user)),
        next_close: (agent.state == AgentState::Running && !archived).then(|| {
            let next = agent.timeframe.next_close(now);
            (next.timestamp_millis(), minute(next))
        }),
        assets,
        intervals: Interval::CHARTED,
        cycle,
        steps: cycle::together(steps),
        ticket,
        chart,
        traded,
        tab,
        positions: usize::from(position.is_some()),
        resting: open.len(),
        closing: position
            .as_ref()
            .is_some_and(|(position, _)| is_closing(position, &open)),
        orders: resting,
        records,
    })
}

/// The team that `review` is of, as the page of its agent lists it, with
/// what each model did in its role (`figures`). An `archived` agent takes no
/// further action: nothing is recommended to it.
pub(super) async fn members(
    state: &AppState,
    review: team::Review,
    mut figures: HashMap<Role, Measured>,
    archived: bool,
    now: DateTime<Utc>,
) -> Result<Vec<Member>, DbErr> {
    let prices = catalog::prices_in_force(&state.db, now).await?;
    let min_scored = state.settings.team.min_scored_decisions.get();
    let member = |member: team::Member| Member {
        role: member.role,
        measured: measured(&member.strength, member.score, min_scored),
        recommended: member.recommended.filter(|_| !archived).map(|to| {
            let provider = Service::from(to.model.provider);
            let strength = percent(to.score);
            format!(
                "{} of {provider}, strength {strength}",
                to.model.display_name
            )
        }),
        cells: figures.remove(&member.role).unwrap_or_default(),
        model: member.model.map(|model| MemberModel {
            unpriced: !is_priced(&prices, model.id),
            deprecated: model.status == provider_model::Status::Deprecated,
            removed: !model.status.is_usable(),
            provider: Service::from(model.provider),
            name: model.display_name,
        }),
    };
    Ok(review.members.into_iter().map(member).collect())
}

/// What is measured of a model in its role, in words (TEAM-006). A strength
/// is told with the size of its sample, and a model below the minimum of
/// scored decisions as not measured yet (DXP-006).
fn measured(strength: &Strength, score: Option<Decimal>, min_scored: u32) -> String {
    let counted = |count: u64, what: &str| match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    };
    match score {
        Some(score) => format!(
            "Strength {}, from {} and {}.",
            percent(score),
            counted(strength.scored, "scored decision"),
            counted(strength.trades, "closed trade"),
        ),
        None => format!(
            "Not measured yet: {} of {min_scored} scored decisions.",
            strength.scored
        ),
    }
}

/// A strength score, which is from 0 to 1, as a whole percentage.
fn percent(score: Decimal) -> String {
    format!("{}%", (score * Decimal::ONE_HUNDRED).round_dp(0))
}

/// Whether what a call to the model costs can be told (CAT-005).
fn is_priced(prices: &HashMap<i64, Prices>, model: i64) -> bool {
    prices.get(&model).is_some_and(Prices::is_priced)
}

/// What the model asks to read a million tokens, and what to write a
/// million, in US dollars: every call does both. Where a model is chosen, it
/// is listed with the two, and the models of a provider are ordered by their
/// sum. None for a model that is not priced (CAT-005).
fn rates(prices: &HashMap<i64, Prices>, model: i64) -> Option<[Decimal; 2]> {
    let prices = prices.get(&model)?;
    let per_million = |token_type| prices.get(token_type).map(|price| price.usd_per_million);
    Some([
        per_million(token_type::INPUT)?,
        per_million(token_type::OUTPUT)?,
    ])
}

/// A price as the list of the models has room for it: whole dollars without
/// their cents, and any other as the catalog writes it. $3, $1.25, $0.075.
fn dollars(price: Decimal) -> String {
    let price = price.normalize();
    if price.scale() == 0 {
        format!("${price}")
    } else {
        format!("${}", usd(price))
    }
}

/// Why an agent changed its state, as the audit trail holds it (AGT-004).
/// What it names that this build does not know is left out.
struct Cause<'a> {
    name: Option<&'a str>,
    /// The service of the key that it is about.
    service: Option<Service>,
    /// When a pause ends by itself.
    until: Option<DateTime<Utc>>,
    /// The AI budget that was used up.
    budget: Option<budget::Kind>,
}

impl<'a> Cause<'a> {
    fn of(event: &'a audit_event::Model) -> Self {
        let details = event.details.as_ref();
        let detail = |name: &str| details?.get(name)?.as_str();
        let until = detail("until").map(DateTime::parse_from_rfc3339);
        Self {
            name: detail("cause"),
            service: detail("service").and_then(Service::named),
            until: until.and_then(Result::ok).map(|until| until.to_utc()),
            budget: detail("budget").and_then(budget::Kind::named),
        }
    }

    /// The end of a sentence that says what happened to the agent. Nothing
    /// where it is not known why.
    fn sentence(&self) -> String {
        match (self.name, self.service) {
            (Some("user"), _) => " by you".to_owned(),
            (Some("stop_all"), _) => " by you, with all your agents".to_owned(),
            (Some("credential_deleted"), Some(service)) => {
                format!(": your {service} key was deleted")
            }
            (Some("credential_invalid"), Some(service)) => {
                format!(": your {service} key is no longer valid")
            }
            (Some("market_not_permitted"), Some(service)) => {
                format!(": your {service} key may not trade on its market")
            }
            (Some("model_removed"), _) => {
                ": a model it uses is no longer listed by its provider".to_owned()
            }
            // RSK-006.
            (Some("daily_loss_limit"), _) => match self.until.map(agents::midnight) {
                Some(until) => format!(": it reached its daily loss limit. Paused until {until}"),
                None => ": it reached its daily loss limit".to_owned(),
            },
            (Some("max_drawdown"), _) => {
                ": it reached its maximum drawdown. It runs again only when you start it".to_owned()
            }
            (Some("next_utc_day"), _) => {
                ": the day in which it reached its daily loss limit has passed".to_owned()
            }
            // COST-006.
            (Some("ai_budget"), _) => {
                let budget = match self.budget {
                    Some(kind) => format!("its {kind} AI budget"),
                    None => "an AI budget".to_owned(),
                };
                format!(": it used up {budget}. It runs again when you resume it")
            }
            // ADM-001.
            (Some("account_suspended"), _) => {
                ": your account was suspended. It runs again when you resume it".to_owned()
            }
            // LEG-006.
            (Some("live_mode_closed"), _) => ": Live mode is not open to your account".to_owned(),
            // EXC-006.
            (Some("hedge_mode"), _) => {
                ": your Binance Futures account is in hedge mode, not in one-way mode".to_owned()
            }
            // EXC-007.
            (Some("reconciliation"), _) => {
                ": its records differed from Binance, by something that Ecnanib did not do"
                    .to_owned()
            }
            _ => String::new(),
        }
    }

    /// The same in a few words, to stand next to the state that it led to.
    /// None where it is not known why.
    fn in_short(&self) -> Option<String> {
        Some(match (self.name?, self.service) {
            ("user", _) => "By you".to_owned(),
            ("stop_all", _) => "By you, with all your agents".to_owned(),
            ("credential_deleted", Some(service)) => format!("Your {service} key was deleted"),
            ("credential_invalid", Some(service)) => {
                format!("Your {service} key is no longer valid")
            }
            ("market_not_permitted", Some(service)) => {
                format!("Your {service} key may not trade on its market")
            }
            ("model_removed", _) => "A model it uses is no longer listed".to_owned(),
            ("daily_loss_limit", _) => match self.until {
                Some(until) => format!("Daily loss limit reached, until {}", minute(until)),
                None => "Daily loss limit reached".to_owned(),
            },
            ("max_drawdown", _) => "Maximum drawdown reached".to_owned(),
            ("ai_budget", _) => match self.budget {
                Some(budget::Kind::Daily) => "Daily AI budget used up".to_owned(),
                Some(budget::Kind::Monthly) => "Monthly AI budget used up".to_owned(),
                None => "AI budget used up".to_owned(),
            },
            ("account_suspended", _) => "Your account was suspended".to_owned(),
            ("live_mode_closed", _) => "Live mode is not open to your account".to_owned(),
            ("hedge_mode", _) => "Your Binance account is in hedge mode".to_owned(),
            ("reconciliation", _) => "Its records differed from Binance".to_owned(),
            _ => return None,
        })
    }
}

/// Why `agent` does not run, in a few words. None while it runs, for a
/// draft, and where the audit trail does not say.
pub(super) async fn halted_by(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
) -> Result<Option<String>, DbErr> {
    let event = agents::halted_by(db, agent).await?;
    Ok(event.and_then(|event| Cause::of(&event).in_short()))
}

/// What an event of the audit trail tells about an agent (AGT-004): what
/// happened, and its cause. An event that the page has no words for is left
/// out. Nothing of the event reaches the page but through these words.
pub(super) fn told(event: &audit_event::Model) -> Option<Told> {
    let details = event.details.as_ref();
    let detail = |name: &str| details.and_then(|details| details.get(name));
    // Why the service changed the state of the agent, or that the user did.
    let cause = Cause::of(event);
    let why = cause.sentence();
    // What a reconciliation found (EXC-008), in the order it found it.
    let differed = || {
        let found = detail("differences").and_then(|found| found.as_array());
        let found: Vec<String> = found
            .into_iter()
            .flatten()
            .filter_map(|slug| {
                Some(match slug.as_str()? {
                    "stop_loss_cancelled" => "its stop-loss order was cancelled there",
                    "take_profit_cancelled" => "its take-profit order was cancelled there",
                    "entry_cancelled" => "its entry order was cancelled there",
                    "position_reduced" => "a part of its position was closed there",
                    "position_closed" => "its position was closed there",
                    "foreign_position" => {
                        "the account holds a position on its pair that its orders do not explain"
                    }
                    _ => return None,
                })
            })
            .map(str::to_owned)
            .collect();
        match found.is_empty() {
            true => String::new(),
            false => format!(": {}", in_words(&found)),
        }
    };
    // The roles that a reassignment moved, in the order of the roles.
    let moved = || {
        let roles = detail("roles").and_then(|roles| roles.as_object());
        let moved: Vec<String> = Role::ALL
            .into_iter()
            .filter(|role| roles.is_some_and(|roles| roles.contains_key(role.slug())))
            .map(|role| role.to_string())
            .collect();
        match moved.is_empty() {
            true => String::new(),
            false => format!(": {}", in_words(&moved)),
        }
    };
    let what = match event.action.as_str() {
        "agent_created" if detail("copy_of").is_some() => "Created as a copy".to_owned(),
        "agent_created" => "Created".to_owned(),
        "agent_edited" => "Settings saved".to_owned(),
        "agent_team_reassigned" if cause.name == Some("automatic") => {
            format!("Team reassigned automatically{}", moved())
        }
        "agent_team_reassigned" => format!("Team reassigned by you, as recommended{}", moved()),
        "agent_started"
            if detail("drawdown").and_then(|how| how.as_str()) == Some("measured_anew") =>
        {
            format!("Started{why}. Its drawdown is measured anew from here")
        }
        "agent_started" => format!("Started{why}"),
        "agent_paused" => format!("Paused{why}"),
        "agent_resumed" => format!("Resumed{why}"),
        "agent_stopped" => format!("Stopped{why}"),
        // RSK-004.
        "agent_error" if cause.name == Some("unprotected_position") => {
            "In error: its position had no stop-loss on the exchange, and could not be closed"
                .to_owned()
        }
        "agent_error" => "In error".to_owned(),
        "reconciliation_difference" => {
            format!("Its records differed from Binance{}", differed())
        }
        // AGT-008. The request is recorded before anything is done, and
        // what became of it after (SEC-009): the page tells the second. An
        // event from before the two were told apart holds both.
        "position_close_ended" | "position_close_requested" => {
            match detail("outcome").and_then(|outcome| outcome.as_str()) {
                Some("closed") => "Position closed by you".to_owned(),
                Some("on_its_way") => {
                    "You asked to close the position: the order was sent".to_owned()
                }
                Some("refused" | "unavailable") => {
                    "You asked to close the position, and it could not be closed".to_owned()
                }
                Some("failed") => {
                    "You asked to close the position, and the request failed".to_owned()
                }
                _ => return None,
            }
        }
        "agent_archived" => "Archived".to_owned(),
        "agent_live_activated" => "Switched to Live".to_owned(),
        "agent_paper_activated" => "Switched to Paper".to_owned(),
        _ => return None,
    };
    Some(Told {
        id: event.id,
        at: minute(event.occurred_at),
        what,
    })
}

/// The editor: of a new agent, or of `editing`. `form` is what it holds:
/// what is stored, or what was typed and refused with `error`. Without one
/// it holds what a new agent is proposed: the defaults of the risk profile
/// and the default team (TEAM-004), with a provider that the user holds a
/// key for in each role where they hold none for the one of the default team
/// (USE-001). A role sets out with its provider, and with the default model
/// of that provider where the configuration file names one.
async fn editor(
    state: &AppState,
    current: &CurrentUser,
    editing: Option<&agent::Model>,
    form: Option<&Submitted>,
    status: StatusCode,
    error: Option<String>,
) -> Result<Response, DbErr> {
    let db = &state.db;
    let user = current.user.id;
    // A new agent trades on paper, and is measured by that experience.
    let mode = editing.map_or(Mode::Paper, |agent| agent.mode);
    let proposed = team::default_team(db, &state.settings, user, mode).await?;
    let keys = team::valid_keys(db, user).await?;
    let mut new = Submitted::new(&state.settings.risk);
    for role in &proposed {
        if let Some(model) = role.model {
            *new.model_mut(role.role) = model.to_string();
        }
    }
    // The provider that each role sets out with, in the order of the roles.
    let mut providers: Vec<ProviderId> = proposed.iter().map(|role| role.provider).collect();
    if form.is_none() {
        let stand_ins = team::within_reach(db, &state.settings, &proposed, &keys).await?;
        for stand_in in stand_ins {
            let model = stand_in.model.map(|model| model.to_string());
            *new.model_mut(stand_in.role) = model.unwrap_or_default();
            let role = proposed.iter().position(|role| role.role == stand_in.role);
            if let Some(role) = role {
                providers[role] = stand_in.provider;
            }
        }
    }
    let form = form.unwrap_or(&new);
    let named = |held: bool| -> Vec<String> {
        ProviderId::ALL
            .into_iter()
            .filter(|provider| keys.contains(provider) == held)
            .map(|provider| Service::from(provider).to_string())
            .collect()
    };
    let (with_key, without_key) = (named(true), named(false));
    let changeable = match editing {
        Some(agent) => {
            let holds_position = agents::holds_position(db, agent.id).await?;
            Changeable::of(agent.state, holds_position)
        }
        None => Changeable::ALL,
    };
    let models = provider_model::Entity::find()
        .order_by_asc(provider_model::Column::DisplayName)
        .order_by_asc(provider_model::Column::ModelId)
        .all(db)
        .await?;
    let prices = catalog::prices_in_force(db, Utc::now()).await?;
    let roles = proposed
        .iter()
        .zip(providers)
        .map(|(proposed, provider)| {
            let chosen = form.model(proposed.role);
            role_field(proposed, provider, chosen, &models, &prices, &keys)
        })
        .collect();
    let catalog_empty = !models.iter().any(|model| model.status.is_usable());

    let choice = |value: String, label: String, chosen: &str| Choice {
        selected: value == chosen.trim(),
        value,
        label,
    };
    let markets = MarketType::ALL
        .into_iter()
        .map(|market| {
            let label = match market {
                MarketType::Spot => "Spot",
                MarketType::Futures => "USD\u{24c8}-margined futures",
            };
            choice(
                market.slug().to_owned(),
                label.to_owned(),
                &form.market_type,
            )
        })
        .collect();
    let timeframes = Timeframe::ALL
        .into_iter()
        .map(|timeframe| {
            let horizon = prompts::horizon(timeframe);
            let name = timeframe.to_string();
            TimeframeChoice {
                choice: choice(name.clone(), name, &form.timeframe),
                context: horizon.context,
                holding: horizon.holding,
            }
        })
        .collect();
    let paid_in = match (
        MarketType::named(form.market_type.trim()),
        settings::pair(&form.pair),
    ) {
        (Some(market), Some(pair)) => Assets::of_pair(state, market, &pair).await.quote,
        _ => String::new(),
    };

    let limits = &state.settings.risk;
    let field = |name, label, unit, value: &str, hint: String| Field {
        name,
        label,
        unit,
        value: value.to_owned(),
        hint,
        required: true,
        slider: None,
    };
    // A share is above 0, in steps of a tenth of a percent.
    let tenth = Decimal::new(1, 1);
    let up_to = |max: Decimal| Some([tenth, max, tenth].map(written));
    let risk = [
        Field {
            slider: up_to(limits.risk_per_trade_percent.max),
            ..field(
                "risk_per_trade_percent",
                "Risk per trade",
                "% of capital",
                &form.risk_per_trade_percent,
                String::new(),
            )
        },
        Field {
            slider: Some([
                "1".to_owned(),
                limits.leverage.max.to_string(),
                "1".to_owned(),
            ]),
            ..field(
                "leverage",
                "Leverage",
                "x, isolated margin",
                &form.leverage,
                String::new(),
            )
        },
        Field {
            slider: up_to(limits.daily_loss_percent.max),
            ..field(
                "daily_loss_percent",
                "Daily loss limit",
                "% of capital",
                &form.daily_loss_percent,
                String::new(),
            )
        },
    ];
    let defaults = [
        limits.risk_per_trade_percent.default.to_string(),
        limits.leverage.default.to_string(),
        limits.daily_loss_percent.default.to_string(),
    ];
    let at_most = [
        limits.risk_per_trade_percent.max.to_string(),
        limits.leverage.max.to_string(),
        limits.daily_loss_percent.max.to_string(),
    ];
    // COST-006.
    let daily_budget = Field {
        required: false,
        ..field(
            "daily_ai_budget",
            "Daily AI budget",
            "USD",
            &form.daily_ai_budget,
            "The agent pauses when the budget is used up. Empty means no budget.".to_owned(),
        )
    };
    // The service says what is missing in one of these: a browser cannot
    // point at a field that is out of sight.
    let more = [
        field(
            "max_drawdown_percent",
            "Maximum drawdown",
            "% of capital",
            &form.max_drawdown_percent,
            format!(
                "The agent stops when it has lost this much. At most {}.",
                limits.max_drawdown_percent.max
            ),
        ),
        field(
            "min_reward_to_risk",
            "Minimum reward-to-risk ratio",
            "to 1",
            &form.min_reward_to_risk,
            format!("At least {}.", limits.min_reward_to_risk.min),
        ),
        field(
            "min_confidence",
            "Minimum confidence",
            "of 1",
            &form.min_confidence,
            format!(
                "How sure the Strategist must be to act. From {} to 1.",
                limits.min_confidence.min
            ),
        ),
        field(
            "monthly_ai_budget",
            "Monthly AI budget",
            "USD",
            &form.monthly_ai_budget,
            format!(
                "As the daily one, in a UTC calendar month. You are told at {WARN_AT_PERCENT}% \
                 of either."
            ),
        ),
    ]
    .map(|field| Field {
        required: false,
        ..field
    });
    let more_open = error.is_some() || !form.leaves_the_rest_as(&Submitted::new(limits));
    let view = EditorPage {
        account: Some(current.account()),
        error,
        editing: editing.map(|agent| (agent.id, agent.name.as_str())),
        mode,
        form,
        changeable,
        markets,
        timeframes,
        live_open: agents::live_is_open_to(&state.settings, Some(&current.user)),
        paid_in,
        risk,
        defaults,
        at_most,
        daily_budget,
        more,
        more_open,
        roles,
        no_key: (!without_key.is_empty()).then(|| in_words(&without_key)),
        held: (!with_key.is_empty()).then(|| in_words(&with_key)),
        catalog_empty,
        longest_name: LONGEST_NAME,
        longest_pair: LONGEST_PAIR,
    };
    Ok(page(status, &view))
}

/// The choice of the model of a role, with `chosen` selected: the models of
/// the catalog by provider, without those that their provider no longer
/// lists (CAT-007). A model is listed with its price for one million
/// tokens, input / output. The models of a provider are in the order of
/// their price, the cheapest first, and `models` gives the order of those
/// that cost the same. A model without a price comes after those that have
/// one and is flagged as unpriced, and a deprecated one as deprecated
/// (CAT-005). A provider that is not among
/// `keys` is flagged: the user holds no valid key for it (TEAM-005).
/// `proposed` is what the default team gives the role (TEAM-004), and
/// `provider` the one that the role sets out with while no model is chosen.
fn role_field(
    proposed: &team::Proposed,
    provider: ProviderId,
    chosen: &str,
    models: &[provider_model::Model],
    prices: &HashMap<i64, Prices>,
    keys: &HashSet<ProviderId>,
) -> RoleField {
    let role = proposed.role;
    let chosen = chosen.trim();
    let providers = ProviderId::ALL
        .into_iter()
        .map(|provider| {
            let mut offered: Vec<_> = models
                .iter()
                .filter(|model| model.provider == provider && model.status.is_usable())
                .collect();
            // The sort keeps the order of the models that cost the same.
            offered.sort_by_key(|model| {
                let price = rates(prices, model.id).map(|[input, output]| input + output);
                (price.is_none(), price)
            });
            let choice = |model: &provider_model::Model| {
                let mut label = model.display_name.clone();
                let rates = rates(prices, model.id);
                if let Some([input, output]) = rates {
                    label.push_str(&format!(" · {} / {}", dollars(input), dollars(output)));
                }
                if model.status == provider_model::Status::Deprecated {
                    label.push_str(" · Deprecated");
                }
                if rates.is_none() {
                    label.push_str(" · Unpriced");
                }
                let value = model.id.to_string();
                Choice {
                    selected: value == chosen,
                    value,
                    label,
                }
            };
            ProviderChoices {
                provider: Service::from(provider),
                has_key: keys.contains(&provider),
                models: offered.into_iter().map(choice).collect(),
            }
        })
        .filter(|choices: &ProviderChoices| !choices.models.is_empty())
        .collect();
    let gone = models
        .iter()
        .find(|model| model.id.to_string() == chosen && !model.status.is_usable())
        .map(|model| {
            format!(
                "{} held this role, and {} no longer lists it. Choose another model.",
                model.display_name,
                Service::from(model.provider)
            )
        });
    RoleField {
        role,
        suggested: Service::from(proposed.provider),
        sets_out: chosen.is_empty().then(|| Service::from(provider)),
        gone,
        providers,
    }
}

/// The page that switches `agent` to Live (AGT-006): the risk disclosure,
/// the confirmation and, the first time, the acknowledgement (LEG-002).
///
/// While Live mode is not open to the user, the page says so and asks for
/// nothing (LEG-006).
async fn live_view(
    state: &AppState,
    current: &CurrentUser,
    agent: &agent::Model,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Result<Response, DbErr> {
    let db = &state.db;
    let holds_position = agents::holds_position(db, agent.id).await?;
    let fixed = if agent.archived_at.is_some() {
        Some(Refusal::Archived)
    } else if !agents::live_is_open_to(&state.settings, Some(&current.user)) {
        Some(Refusal::LiveClosed)
    } else if agent.mode == Mode::Live {
        Some(Refusal::AlreadyIn(Mode::Live))
    } else if !Changeable::of(agent.state, holds_position).market {
        Some(Refusal::ModeFixed)
    } else {
        None
    };
    // What would be in the way of the agent once it is Live. It does not
    // hold back the switch: the agent is stopped, and is checked when it
    // starts.
    let blockers = if fixed.is_none() {
        let as_live = agent::Model {
            mode: Mode::Live,
            ..agent.clone()
        };
        agents::blockers(db, &state.settings, &as_live, Utc::now()).await?
    } else {
        Vec::new()
    };
    let assets = Assets::read(state, agent).await;
    let view = LivePage {
        account: Some(current.account()),
        notice,
        error,
        id: agent.id,
        name: &agent.name,
        market: agent.market_type,
        pair: &agent.pair,
        capital: assets.paid(agent.allocated_capital),
        fixed: fixed.map(|refusal| refusal.to_string()),
        acknowledged: current.user.risk_acknowledged_at.is_some(),
        blockers: blockers.iter().map(Blocker::to_string).collect(),
    };
    Ok(page(status, &view))
}

/// What the page of an agent says about an action that was refused. What
/// stands in the way of a start is listed on the page itself.
fn said_on_its_page(refusal: &Refusal) -> String {
    match refusal {
        Refusal::Blocked(_) => {
            "The agent cannot run as it is. What stands in the way is listed below.".to_owned()
        }
        refusal => refusal.to_string(),
    }
}

/// Where an action on the agent `id` leads: to its page, with what was done
/// (`Ok` holds the word for it) or with why it was not. `tab` is the one
/// that the action is taken in.
async fn outcome(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
    tab: Tab,
    acted: Result<(i64, &'static str), agents::Error>,
) -> Response {
    match acted.map_err(refused) {
        Ok((id, word)) => done_in(id, tab, word),
        Err(Ok((status, refusal))) => {
            let error = Some(said_on_its_page(&refusal));
            match owned(state, current, id).await {
                Ok(Some(agent)) => {
                    or_failed(agent_view(state, current, &agent, tab, status, None, error).await)
                }
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => or_failed(Err(error)),
            }
        }
        Err(Err(response)) => response,
    }
}

async fn dashboard_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(done): Query<Done>,
) -> Response {
    let notice = done.with_all();
    or_failed(dashboard(&state, &current, StatusCode::OK, notice, None).await)
}

async fn new_page(State(state): State<AppState>, current: CurrentUser) -> Response {
    or_failed(editor(&state, &current, None, None, StatusCode::OK, None).await)
}

async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(form): Form<Submitted>,
) -> Response {
    let created = agents::create(&state, &current.user, &form, Utc::now()).await;
    match created.map_err(refused) {
        // AGT-006: the agent is on paper, and the page that switches it asks
        // for the confirmation. Whoever leaves that page has it on paper.
        Ok(agent)
            if form.wants_live()
                && agents::live_is_open_to(&state.settings, Some(&current.user)) =>
        {
            Redirect::to(&format!("/agents/{}/live?done=on-paper", agent.id)).into_response()
        }
        Ok(agent) => done(agent.id, "created"),
        Err(Ok((status, refusal))) => {
            let error = Some(refusal.to_string());
            or_failed(editor(&state, &current, None, Some(&form), status, error).await)
        }
        Err(Err(response)) => response,
    }
}

async fn agent_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Query(done): Query<Done>,
    Query(open): Query<Open>,
) -> Response {
    let found = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let notice = done.with_agent(&agent.name);
        let tab = Tab::named(open.tab.as_deref());
        agent_view(&state, &current, &agent, tab, StatusCode::OK, notice, None).await
    };
    or_failed(found.await)
}

async fn edit_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let found = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        if agent.archived_at.is_some() {
            // There is nothing to edit: its page says that it is archived.
            return Ok(Redirect::to(&format!("/agents/{id}")).into_response());
        }
        let team: Vec<(Role, provider_model::Model)> = agents::team(&state.db, agent.id)
            .await?
            .into_iter()
            .filter_map(|(role, model)| Some((role, model?)))
            .collect();
        let models: Vec<(Role, i64)> = team.iter().map(|(role, model)| (*role, model.id)).collect();
        // A provider that holds more than one role does so by the user's
        // choice, which the form keeps (TEAM-008).
        let shared = team::shared_provider(team.iter().map(|(_, model)| model.provider));
        let form = Submitted::of(&agent, &models, shared.is_some());
        let form = Some(&form);
        editor(&state, &current, Some(&agent), form, StatusCode::OK, None).await
    };
    or_failed(found.await)
}

async fn save(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Form(form): Form<Submitted>,
) -> Response {
    let saved = agents::save(&state, &current.user, id, &form, Utc::now()).await;
    match saved.map_err(refused) {
        Ok(agent) => done(agent.id, "saved"),
        Err(Ok((status, refusal))) => {
            let error = Some(refusal.to_string());
            match owned(&state, &current, id).await {
                Ok(Some(agent)) if agent.archived_at.is_some() => {
                    let error = Some(said_on_its_page(&refusal));
                    or_failed(
                        agent_view(&state, &current, &agent, Tab::Settings, status, None, error)
                            .await,
                    )
                }
                Ok(Some(agent)) => {
                    let form = Some(&form);
                    or_failed(editor(&state, &current, Some(&agent), form, status, error).await)
                }
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => or_failed(Err(error)),
            }
        }
        Err(Err(response)) => response,
    }
}

async fn act(state: AppState, current: CurrentUser, id: i64, action: Action) -> Response {
    let acted = agents::act(&state, &current.user, id, action, Utc::now()).await;
    let acted = acted.map(|agent| (agent.id, done_word(action)));
    outcome(&state, &current, id, Tab::Positions, acted).await
}

/// Closes the position of the agent at once, at the market (AGT-008). The
/// agent stays in the state it is in.
///
/// What was not done is said on the page of the agent, with what its user
/// can do about it: a position that Ecnanib cannot close is still theirs to
/// close on Binance.
async fn close_position(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let closing = orders::close_position(&state, current.user.id, id, Utc::now()).await;
    let (status, error) = match closing {
        Ok(Closing::Closed) => return done(id, "closed"),
        Ok(Closing::OnItsWay) => return done(id, "closing"),
        Ok(Closing::NoPosition) => (
            StatusCode::CONFLICT,
            "There is no position to close: the agent holds none.".to_owned(),
        ),
        Ok(Closing::Refused(why)) => (
            StatusCode::BAD_GATEWAY,
            format!(
                "The position is not closed: {why}. It is as it was, with its protective orders."
            ),
        ),
        Ok(Closing::Unavailable) => (StatusCode::SERVICE_UNAVAILABLE, NOT_CLOSED_NOW.to_owned()),
        Err(orders::Error::Agent(agents::Error::Refused(Refusal::NoAgent))) => {
            return StatusCode::NOT_FOUND.into_response();
        }
        Err(orders::Error::NoKey) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "The position is not closed: no valid Binance key is stored. Check your key on the \
             API keys page, or close the position on Binance yourself."
                .to_owned(),
        ),
        Err(error) => {
            let (user, agent) = (current.user.id, id);
            tracing::error!(user, agent, %error, "closing a position failed");
            (StatusCode::SERVICE_UNAVAILABLE, NOT_CLOSED_NOW.to_owned())
        }
    };
    match owned(&state, &current, id).await {
        Ok(Some(agent)) => or_failed(
            agent_view(
                &state,
                &current,
                &agent,
                Tab::Positions,
                status,
                None,
                Some(error),
            )
            .await,
        ),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => or_failed(Err(error)),
    }
}

/// What is said when a position could not be closed, and nothing tells
/// that it is the user's to mend.
const NOT_CLOSED_NOW: &str = "The position is not closed: Binance could not be asked now. Try \
                              again, or close the position on Binance yourself.";

/// Applies the team that the page of the agent showed as recommended
/// (TEAM-007). The form names each role that moves, with the model that the
/// page showed for it.
async fn apply_team(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Form(shown): Form<HashMap<String, String>>,
) -> Response {
    // An identifier is a number that the page was given. What is not one
    // names no model: then nothing is applied.
    let identifier = |text: &String| {
        let is_number = text.len() <= 18 && text.bytes().all(|byte| byte.is_ascii_digit());
        text.parse::<i64>().ok().filter(|_| is_number)
    };
    let confirmed: Option<Vec<(Role, i64)>> = Role::ALL
        .into_iter()
        .filter_map(|role| Some((role, shown.get(role.slug())?)))
        .map(|(role, model)| Some((role, identifier(model)?)))
        .collect();
    let applied = match confirmed {
        Some(confirmed) => {
            let (user, now) = (&current.user, Utc::now());
            agents::apply_recommended(&state, user, id, &confirmed, now).await
        }
        None => Err(Refusal::RecommendationChanged.into()),
    };
    let applied = applied.map(|agent| (agent.id, "reassigned"));
    outcome(&state, &current, id, Tab::Experience, applied).await
}

async fn duplicate(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let copied = agents::duplicate(&state, &current.user, id, Utc::now()).await;
    // To the page of the copy.
    let copied = copied.map(|copy| (copy.id, "copied"));
    outcome(&state, &current, id, Tab::Positions, copied).await
}

async fn archive(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let archived = agents::archive(&state, &current.user, id, Utc::now()).await;
    match archived {
        // It has left the dashboard, which says so.
        Ok(_) => Redirect::to("/agents?done=archived").into_response(),
        Err(error) => outcome(&state, &current, id, Tab::Settings, Err(error)).await,
    }
}

/// What "Stop all agents" does, before it is done: a page of its own, which
/// the dashboard opens in place.
async fn stop_page(State(state): State<AppState>, current: CurrentUser) -> Response {
    let read = current
        .find::<agent::Entity>()
        .filter(agent::Column::ArchivedAt.is_null())
        .order_by_asc(agent::Column::Id)
        .all(&state.db);
    let built = read.await.map(|agents| {
        let mut stops = agents;
        stops.retain(|agent| Action::Stop.from(agent.state).is_some());
        let view = StopPage {
            account: Some(current.account()),
            stops: stops
                .into_iter()
                .map(|agent| (agent.name, agent.mode, agent.state))
                .collect(),
        };
        page(StatusCode::OK, &view)
    });
    or_failed(built)
}

async fn stop_all(State(state): State<AppState>, current: CurrentUser) -> Response {
    let stopped = agents::stop_all(&state, &current.user, Utc::now()).await;
    match stopped.map_err(refused) {
        Ok(count) => {
            Redirect::to(&format!("/agents?done=stopped-all&count={count}")).into_response()
        }
        Err(Ok((status, refusal))) => {
            let error = Some(refusal.to_string());
            or_failed(dashboard(&state, &current, status, None, error).await)
        }
        Err(Err(response)) => response,
    }
}

async fn live_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Query(done): Query<Done>,
) -> Response {
    let found = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let notice = done.with_agent(&agent.name);
        live_view(&state, &current, &agent, StatusCode::OK, notice, None).await
    };
    or_failed(found.await)
}

async fn go_live(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Form(form): Form<LiveForm>,
) -> Response {
    let consent = Consent {
        confirmed: !form.confirm.is_empty(),
        acknowledged: !form.acknowledge.is_empty(),
    };
    let live = agents::go_live(&state, &current.user, id, consent, Utc::now()).await;
    match live.map_err(refused) {
        Ok(agent) => done(agent.id, "live"),
        Err(Ok((status, refusal))) => {
            // What was ticked is not kept: a refused form is confirmed anew.
            let error = match refusal {
                Refusal::Unconfirmed | Refusal::Unacknowledged => Some(refusal.to_string()),
                // The page says itself why the mode is fixed.
                _ => None,
            };
            match owned(&state, &current, id).await {
                Ok(Some(agent)) => {
                    or_failed(live_view(&state, &current, &agent, status, None, error).await)
                }
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => or_failed(Err(error)),
            }
        }
        Err(Err(response)) => response,
    }
}

async fn go_paper(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let paper = agents::go_paper(&state, &current.user, id, Utc::now()).await;
    let paper = paper.map(|agent| (agent.id, "paper"));
    outcome(&state, &current, id, Tab::Settings, paper).await
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use sea_orm::{ActiveModelTrait, DatabaseConnection, PaginatorTrait, Set};
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        agents::{
            team::tests::{config_with_minimum, measured_exchange, with_default_models},
            tests::{
                PROVIDER_KEY, PROVIDERS, catalog, form as filled, keys, model, now, restarted,
                service, service_with, set_state,
            },
        },
        db::{
            entity::{credential, model_price, user},
            testing,
        },
        testutil::{self, leads},
    };

    const PASSWORD: &str = "correct horse battery";

    const PAPER: &str = r#"<span class="mode paper">Paper</span>"#;
    /// How Live is told where a word is needed. It has no badge.
    const LIVE: &str = "Live";
    const CANNOT_RUN: &str =
        "The agent cannot run as it is. What stands in the way is listed below.";

    fn done(word: Option<&str>, count: Option<&str>) -> Done {
        Done {
            done: word.map(str::to_owned),
            count: count.map(str::to_owned),
        }
    }

    /// Only a fixed vocabulary of the address reaches the page.
    #[test]
    fn a_notice_says_only_what_is_known() {
        let with_agent = |word: &str| done(Some(word), None).with_agent("Scalper");
        assert_eq!(
            with_agent("created").unwrap(),
            "Scalper is created: a draft that trades on paper. Start it when it is ready."
        );
        assert_eq!(with_agent("started").unwrap(), "Scalper is running.");
        assert_eq!(with_agent("resumed").unwrap(), "Scalper is running again.");
        assert_eq!(
            with_agent("live").unwrap(),
            "Scalper is in Live mode. When it runs, it trades with real funds."
        );
        // Every action that leads to the page of an agent has its words.
        for action in Action::ALL {
            assert!(with_agent(done_word(action)).is_some(), "{action}");
        }
        for word in ["copied", "saved", "paper", "closed", "closing"] {
            assert!(with_agent(word).is_some(), "{word}");
        }
        assert_eq!(
            with_agent("closed").unwrap(),
            "The position of Scalper is closed."
        );
        assert_eq!(
            with_agent("reassigned").unwrap(),
            "The team of Scalper is reassigned as recommended."
        );
        for word in ["", "Started", "archived", "stopped-all", "<b>started</b>"] {
            assert_eq!(with_agent(word), None, "{word}");
        }
        assert_eq!(done(None, Some("2")).with_agent("Scalper"), None);

        let with_all = |word: &str, count: Option<&str>| done(Some(word), count).with_all();
        assert_eq!(
            with_all("archived", None).unwrap(),
            "The agent is archived."
        );
        assert_eq!(
            with_all("stopped-all", Some("0")).unwrap(),
            "No agent was running, paused or in error: there was nothing to stop."
        );
        assert_eq!(
            with_all("stopped-all", Some("1")).unwrap(),
            "1 agent is stopped."
        );
        assert_eq!(
            with_all("stopped-all", Some("4")).unwrap(),
            "4 agents are stopped."
        );
        // What is not a count is no count.
        for count in [None, Some(""), Some("-1"), Some("many"), Some("<b>2</b>")] {
            assert_eq!(with_all("stopped-all", count), None, "{count:?}");
        }
        for word in ["", "started", "Archived", "<script>"] {
            assert_eq!(with_all(word, Some("2")), None, "{word}");
        }
    }

    /// AGT-004: the history tells a change of state with its time and its
    /// cause, in words of its own.
    #[test]
    fn the_history_tells_what_happened_and_why() {
        let line = |action: &str, details: Value| {
            let event = audit_event::Model {
                id: 1,
                actor_user_id: Some(7),
                action: action.to_owned(),
                details: Some(details),
                occurred_at: now(),
            };
            told(&event).map(|told| {
                assert_eq!(told.at, "2026-12-22 12:00 UTC");
                told.what
            })
        };
        let by = |cause: &str| json!({ "user": 7, "agent": 3, "cause": cause });
        let about = |cause: &str, service: &str| json!({ "user": 7, "agent": 3, "cause": cause, "service": service });
        let said = |action: &str, details: Value| line(action, details).unwrap();

        assert_eq!(said("agent_created", json!({ "agent": 3 })), "Created");
        let copy = json!({ "agent": 3, "copy_of": 2 });
        assert_eq!(said("agent_created", copy), "Created as a copy");
        assert_eq!(
            said("agent_edited", json!({ "agent": 3 })),
            "Settings saved"
        );
        // TEAM-007: a reassignment tells who applied it, and the roles that
        // moved.
        let reassigned = |cause: &str, roles: Value| {
            let details = json!({ "agent": 3, "cause": cause, "rule": 1, "roles": roles });
            said("agent_team_reassigned", details)
        };
        let two = json!({
            "risk_reviewer": { "from": 4, "to": 3 },
            "strategist": { "from": 3, "to": 4 },
        });
        assert_eq!(
            reassigned("user", two.clone()),
            "Team reassigned by you, as recommended: Strategist and Risk Reviewer"
        );
        assert_eq!(
            reassigned("automatic", two),
            "Team reassigned automatically: Strategist and Risk Reviewer"
        );
        let one = json!({ "market_analyst": { "from": null, "to": 1 } });
        assert_eq!(
            reassigned("automatic", one),
            "Team reassigned automatically: Market Analyst"
        );
        // What names no role is not told.
        let unknown = json!({ "<b>": { "from": 1, "to": 2 } });
        assert_eq!(
            reassigned("user", unknown),
            "Team reassigned by you, as recommended"
        );
        assert_eq!(said("agent_started", by("user")), "Started by you");
        assert_eq!(said("agent_paused", by("user")), "Paused by you");
        assert_eq!(said("agent_resumed", by("user")), "Resumed by you");
        assert_eq!(said("agent_stopped", by("user")), "Stopped by you");
        assert_eq!(
            said("agent_stopped", by("stop_all")),
            "Stopped by you, with all your agents"
        );
        assert_eq!(
            said("agent_paused", about("credential_deleted", "grok")),
            "Paused: your Grok key was deleted"
        );
        assert_eq!(
            said("agent_paused", about("credential_invalid", "binance")),
            "Paused: your Binance key is no longer valid"
        );
        assert_eq!(
            said("agent_paused", about("market_not_permitted", "binance")),
            "Paused: your Binance key may not trade on its market"
        );
        let removed = json!({ "agent": 3, "cause": "model_removed", "model": 12 });
        assert_eq!(
            said("agent_paused", removed),
            "Paused: a model it uses is no longer listed by its provider"
        );
        // RSK-006: what a loss limit did, and what ended it.
        let until = json!({
            "user": 7, "agent": 3, "cause": "daily_loss_limit", "until": "2026-12-23T00:00:00Z"
        });
        assert_eq!(
            said("agent_paused", until),
            "Paused: it reached its daily loss limit. Paused until 23 December 2026 at 00:00 UTC"
        );
        let unknown = json!({ "agent": 3, "cause": "daily_loss_limit", "until": "<b>" });
        assert_eq!(
            said("agent_paused", unknown),
            "Paused: it reached its daily loss limit"
        );
        assert_eq!(
            said("agent_resumed", by("next_utc_day")),
            "Resumed: the day in which it reached its daily loss limit has passed"
        );
        assert_eq!(
            said("agent_stopped", by("max_drawdown")),
            "Stopped: it reached its maximum drawdown. It runs again only when you start it"
        );
        // COST-006: which budget paused it. Only a budget that there is is
        // named.
        for (budget, named) in [
            ("daily", "its daily AI budget"),
            ("monthly", "its monthly AI budget"),
            ("<b>", "an AI budget"),
        ] {
            let used_up = json!({ "user": 7, "agent": 3, "cause": "ai_budget", "budget": budget });
            assert_eq!(
                said("agent_paused", used_up),
                format!("Paused: it used up {named}. It runs again when you resume it")
            );
        }
        // ADM-001: its account was suspended.
        assert_eq!(
            said("agent_paused", by("account_suspended")),
            "Paused: your account was suspended. It runs again when you resume it"
        );
        let anew = json!({ "agent": 3, "cause": "user", "drawdown": "measured_anew" });
        assert_eq!(
            said("agent_started", anew),
            "Started by you. Its drawdown is measured anew from here"
        );
        let other = json!({ "agent": 3, "cause": "user", "drawdown": "<b>" });
        assert_eq!(said("agent_started", other), "Started by you");
        assert_eq!(said("agent_archived", json!({ "agent": 3 })), "Archived");
        assert_eq!(
            said("agent_live_activated", json!({ "agent": 3 })),
            "Switched to Live"
        );
        assert_eq!(
            said("agent_paper_activated", json!({ "agent": 3 })),
            "Switched to Paper"
        );

        // AGT-008, SEC-009: a close by hand is told by what became of it.
        // The request that the trail holds before it is not a line of its
        // own.
        let closing = |outcome: &str| json!({ "user": 7, "agent": 3, "outcome": outcome });
        for (outcome, told) in [
            ("closed", "Position closed by you"),
            (
                "on_its_way",
                "You asked to close the position: the order was sent",
            ),
            (
                "refused",
                "You asked to close the position, and it could not be closed",
            ),
            (
                "unavailable",
                "You asked to close the position, and it could not be closed",
            ),
            (
                "failed",
                "You asked to close the position, and the request failed",
            ),
        ] {
            assert_eq!(said("position_close_ended", closing(outcome)), told);
        }
        // An event from before the request and its end were told apart.
        assert_eq!(
            said("position_close_requested", closing("closed")),
            "Position closed by you"
        );
        let request = json!({ "user": 7, "agent": 3 });
        assert_eq!(line("position_close_requested", request), None);
        for outcome in ["no_position", "<b>"] {
            assert_eq!(line("position_close_ended", closing(outcome)), None);
        }

        // LEG-006.
        assert_eq!(
            said("agent_paused", by("live_mode_closed")),
            "Paused: Live mode is not open to your account"
        );

        // A cause that has no words is not told, and nothing of an event
        // reaches the page as it is.
        assert_eq!(said("agent_paused", by("<script>")), "Paused");
        assert_eq!(
            said("agent_paused", about("credential_deleted", "<b>")),
            "Paused"
        );
        assert_eq!(said("agent_stopped", json!({ "agent": 3 })), "Stopped");
        // Nor an event that the page has no words for.
        assert_eq!(line("credential_saved", json!({ "agent": 3 })), None);
        assert_eq!(line("<script>", by("user")), None);
    }

    /// AGT-004: next to a state stands why the agent is in it, in a few
    /// words. Every cause that the history has words for has them here.
    #[test]
    fn a_state_says_in_a_few_words_what_led_to_it() {
        let why = |details: Value| {
            let event = audit_event::Model {
                id: 1,
                actor_user_id: None,
                action: "agent_paused".to_owned(),
                details: Some(details),
                occurred_at: DateTime::UNIX_EPOCH,
            };
            let cause = Cause::of(&event);
            // Both have words for it, or neither has.
            assert_eq!(cause.in_short().is_some(), !cause.sentence().is_empty());
            cause.in_short()
        };
        for (cause, told) in [
            ("user", "By you"),
            ("stop_all", "By you, with all your agents"),
            ("model_removed", "A model it uses is no longer listed"),
            ("daily_loss_limit", "Daily loss limit reached"),
            ("max_drawdown", "Maximum drawdown reached"),
            ("ai_budget", "AI budget used up"),
            ("account_suspended", "Your account was suspended"),
            ("live_mode_closed", "Live mode is not open to your account"),
            ("hedge_mode", "Your Binance account is in hedge mode"),
            ("reconciliation", "Its records differed from Binance"),
        ] {
            assert_eq!(why(json!({ "cause": cause })).as_deref(), Some(told));
        }
        for (cause, told) in [
            ("credential_deleted", "Your Binance key was deleted"),
            ("credential_invalid", "Your Binance key is no longer valid"),
            (
                "market_not_permitted",
                "Your Binance key may not trade on its market",
            ),
        ] {
            let details = json!({ "cause": cause, "service": "binance" });
            assert_eq!(why(details).as_deref(), Some(told));
            // Nothing of an event reaches the page as it is.
            assert_eq!(why(json!({ "cause": cause, "service": "<b>" })), None);
        }
        // COST-006, RSK-006: which budget it was, and until when it rests.
        let budget = json!({ "cause": "ai_budget", "budget": "daily" });
        assert_eq!(why(budget).as_deref(), Some("Daily AI budget used up"));
        let budget = json!({ "cause": "ai_budget", "budget": "monthly" });
        assert_eq!(why(budget).as_deref(), Some("Monthly AI budget used up"));
        let until = json!({ "cause": "daily_loss_limit", "until": "2026-12-25T00:00:00Z" });
        assert_eq!(
            why(until).as_deref(),
            Some("Daily loss limit reached, until 2026-12-25 00:00 UTC")
        );
        assert_eq!(why(json!({ "cause": "<script>" })), None);
        assert_eq!(why(json!({ "agent": 3 })), None);
    }

    #[test]
    fn the_actions_of_an_agent_are_the_ones_its_state_allows() {
        use Action::{Pause, Resume, Start, Stop};
        assert_eq!(allowed(AgentState::Draft), [Start]);
        assert_eq!(allowed(AgentState::Running), [Pause, Stop]);
        assert_eq!(allowed(AgentState::Paused), [Resume, Stop]);
        assert_eq!(allowed(AgentState::Stopped), [Start]);
        assert_eq!(allowed(AgentState::Error), [Start, Stop]);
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

    async fn post(
        state: &AppState,
        path: &str,
        token: Option<&str>,
        fields: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, String) {
        testutil::send(state.clone(), testutil::form(path, token, fields)).await
    }

    /// Signs up at the page. Returns the session token and the account.
    async fn signed_up(state: &AppState, email: &str) -> (String, user::Model) {
        let fields = [("email", email), ("password", PASSWORD), testutil::ACCEPTED];
        let (status, headers, body) = post(state, "/sign-up", None, &fields).await;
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

    /// Where a response leads.
    fn location(headers: &HeaderMap) -> &str {
        headers[header::LOCATION].to_str().unwrap()
    }

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// The section of `page` under the heading with `id`.
    fn under<'a>(page: &'a str, id: &str) -> &'a str {
        let labelled = format!(r#" aria-labelledby="{id}""#);
        let (_, rest) = page
            .split_once(&labelled)
            .unwrap_or_else(|| panic!("{id}: {page}"));
        rest.split_once("</section>").unwrap().0
    }

    /// What the page of the agent at `path` shows with `tab` of its records
    /// open.
    async fn opened(state: &AppState, path: &str, tab: Tab, token: &str) -> String {
        let address = format!("{path}?tab={}", tab.slug());
        let (status, _, page) = get(state, &address, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        testutil::records(&page).to_owned()
    }

    /// A form as a browser sends it: a box that is not ticked sends nothing.
    fn fields(form: &Submitted) -> Vec<(&'static str, &str)> {
        let boxes = [
            ("same_provider", &form.same_provider),
            ("automatic_roles", &form.automatic_roles),
            ("experience_in_prompts", &form.experience_in_prompts),
            ("lessons_in_prompts", &form.lessons_in_prompts),
            ("entries_in_prompts", &form.entries_in_prompts),
            ("stop_losses_in_prompts", &form.stop_losses_in_prompts),
            ("take_profits_in_prompts", &form.take_profits_in_prompts),
            ("actions_in_prompts", &form.actions_in_prompts),
        ];
        let ticked = boxes
            .into_iter()
            .filter(|(_, sent)| !sent.is_empty())
            .map(|(name, sent)| (name, sent.as_str()));
        let mut fields: Vec<(&'static str, &str)> = vec![
            ("name", &form.name),
            ("market_type", &form.market_type),
            ("pair", &form.pair),
            ("timeframe", &form.timeframe),
            ("mode", &form.mode),
            ("allocated_capital", &form.allocated_capital),
            ("risk_per_trade_percent", &form.risk_per_trade_percent),
            ("leverage", &form.leverage),
            ("daily_loss_percent", &form.daily_loss_percent),
            ("max_drawdown_percent", &form.max_drawdown_percent),
            ("min_reward_to_risk", &form.min_reward_to_risk),
            ("min_confidence", &form.min_confidence),
            ("daily_ai_budget", &form.daily_ai_budget),
            ("monthly_ai_budget", &form.monthly_ai_budget),
            ("market_analyst", &form.market_analyst),
            ("sentiment_news_analyst", &form.sentiment_news_analyst),
            ("strategist", &form.strategist),
            ("risk_reviewer", &form.risk_reviewer),
        ];
        fields.extend(ticked);
        fields
    }

    /// Creates an agent at the page, and returns its identifier.
    async fn created(state: &AppState, token: &str, form: &Submitted) -> i64 {
        let (status, headers, body) = post(state, "/agents", Some(token), &fields(form)).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        let page = location(&headers);
        let id = page
            .strip_prefix("/agents/")
            .and_then(|rest| rest.strip_suffix("?done=created"));
        id.expect(page).parse().unwrap()
    }

    async fn stored(db: &DatabaseConnection, id: i64) -> agent::Model {
        let found = agent::Entity::find_by_id(id).one(db).await.unwrap();
        found.expect("the agent exists")
    }

    /// Gives `model` a price for what every call reads and writes. The page
    /// asks for the prices that are in force as it is served.
    async fn priced(db: &DatabaseConnection, model: &provider_model::Model) {
        let since = Utc::now() - chrono::TimeDelta::days(1);
        for token_type in ["input", "output"] {
            model_price::ActiveModel {
                provider_model_id: Set(model.id),
                token_type: Set(token_type.to_owned()),
                usd_per_million: Set(testing::decimal("1.25")),
                source: Set(model_price::Source::Administrator),
                effective_from: Set(since),
                created_at: Set(since),
                ..Default::default()
            }
            .insert(db)
            .await
            .unwrap();
        }
    }

    async fn set_status(
        db: &DatabaseConnection,
        model: &provider_model::Model,
        status: provider_model::Status,
    ) {
        let mut changed: provider_model::ActiveModel = model.clone().into();
        changed.status = Set(status);
        changed.update(db).await.unwrap();
    }

    /// AGT-001, AGT-011, ACC-004: the dashboard lists the agents of the
    /// signed-in user, with what can be done with each.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_dashboard_lists_the_agents_of_the_user_and_no_others() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, ada_account) = signed_up(&state, "ada@example.com").await;
        let (grace, _) = signed_up(&state, "grace@example.com").await;
        let team = catalog(db).await;
        keys(&state, &ada_account, &PROVIDERS).await;

        let (status, headers, page) = get(&state, "/agents", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<b>You have no agent yet</b>"), "{page}");
        assert!(page.contains("<dd>0 of 10</dd>"), "{page}");
        assert!(page.contains("<dd>0 of 5</dd>"), "{page}");
        assert!(
            page.contains(r#"href="/agents/new">Create agent</a>"#),
            "{page}"
        );
        assert!(!page.contains("Stop all agents"), "{page}");
        // USE-001: with a key for each provider and no agent, the next
        // step is the agent.
        assert!(page.contains(GUIDE), "{page}");
        assert!(
            page.contains("You hold a valid key for Claude, Gemini, GPT and Grok."),
            "{page}"
        );
        assert_eq!(leads(&page, "Create an agent"), "/agents/new");
        // Every page of a signed-in user leads here, and it is named as
        // Table 4 names it (UI-005).
        assert!(
            page.contains(r#"<a href="/agents">Dashboard</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<h1 class="unseen">Dashboard</h1>"#),
            "{page}"
        );
        assert!(
            page.contains("<title>Dashboard · Ecnanib</title>"),
            "{page}"
        );

        let first = created(&state, &ada, &filled(&state, &team)).await;
        let swing = Submitted {
            name: "Swing <trader>".to_owned(),
            market_type: "futures".to_owned(),
            pair: "ethusdt".to_owned(),
            timeframe: "4H".to_owned(),
            ..filled(&state, &team)
        };
        let second = created(&state, &ada, &swing).await;
        set_state(db, &stored(db, second).await, AgentState::Running).await;

        let (_, _, page) = get(&state, "/agents", Some(&ada)).await;
        assert!(page.contains("<dd>2 of 10</dd>"), "{page}");
        assert!(page.contains("<dd>1 of 5</dd>"), "{page}");
        // USE-001: an agent has been started, and nobody is shown the way.
        assert!(!page.contains(GUIDE), "{page}");
        let link = format!(r#"<a class="name" href="/agents/{first}">Scalper</a>"#);
        assert_eq!(count(&page, &link), 1, "{page}");
        // A name is text, whatever it holds.
        let link = format!(r#"<a class="name" href="/agents/{second}">Swing &#60;trader&#62;</a>"#);
        assert_eq!(count(&page, &link), 1, "{page}");
        assert!(!page.contains("<trader>"), "{page}");
        // UI-004: the mode is told by its word, and by its look: of each
        // agent, and of what those that were started are worth.
        assert_eq!(count(under(&page, "agents"), PAPER), 2, "{page}");
        let worth = under(&page, "balances");
        assert!(worth.contains(&format!("{PAPER} equity across agents")));
        assert_eq!(count(worth, "allocated to 1 agent, in paper money"), 1);
        assert!(!worth.contains("Live equity"), "{worth}");
        assert_eq!(count(&page, r#"<span class="state draft">Draft</span>"#), 1);
        assert_eq!(
            count(&page, r#"<span class="state running">Running</span>"#),
            1
        );
        // A cell names its column: on a narrow screen a row is a card,
        // and the heads of the columns are not shown (UI-001).
        for column in [
            "Last price",
            "24h change",
            "Position",
            "Result",
            "Equity",
            "AI cost, 30 days",
            "Team at work",
            "State",
        ] {
            let head = format!(">{column}</th>");
            assert_eq!(count(under(&page, "agents"), &head), 1, "{column}");
            let named = format!(r#" data-label="{column}""#);
            assert_eq!(count(&page, &named), 2, "{column}");
        }
        for told in [
            r#"<b translate="no">BTCUSDT</b> <span class="tag">Spot</span> <span class="tag">1H</span>"#,
            r#"<b translate="no">ETHUSDT</b> <span class="tag">Futures 5x</span> <span class="tag">4H</span>"#,
            "Not started yet",
        ] {
            assert_eq!(count(under(&page, "agents"), told), 1, "{told}: {page}");
        }
        // What the state of each allows, and nothing else.
        let action = |id: i64, action: &str| format!(r#"action="/agents/{id}/{action}""#);
        for (id, offered) in [(first, ["start"].as_slice()), (second, &["pause", "stop"])] {
            for name in ["start", "pause", "resume", "stop"] {
                let times = usize::from(offered.contains(&name));
                assert_eq!(count(&page, &action(id, name)), times, "{id} {name}");
            }
        }
        // AGT-008: one action stops them all. It is confirmed on a page that
        // names the agents that stop.
        let link = r#"href="/agents/stop-all" data-dialog>Stop all agents</a>"#;
        assert_eq!(count(&page, link), 1, "{page}");
        let (status, _, page) = get(&state, "/agents/stop-all", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, r#"action="/agents/stop-all""#), 1, "{page}");
        assert!(
            page.contains("<strong>Swing &#60;trader&#62;</strong>"),
            "{page}"
        );
        assert!(!page.contains("<strong>Scalper</strong>"), "{page}");
        // The other way out is a button beside it: it changes nothing.
        let stays =
            r#"<a class="button quiet large" href="/agents" data-stays>Keep them running</a>"#;
        assert_eq!(count(&page, stays), 1, "{page}");
        let (status, _, page) = get(&state, "/agents/stop-all", Some(&grace)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("there is nothing to stop."), "{page}");
        assert_eq!(count(&page, r#"action="/agents/stop-all""#), 0, "{page}");
        assert!(!page.contains("Swing"), "{page}");

        // Another user has none of them.
        let (_, _, page) = get(&state, "/agents", Some(&grace)).await;
        assert!(page.contains("<b>You have no agent yet</b>"), "{page}");
        assert!(!page.contains("Scalper"), "{page}");
        // USE-001: she is shown the way, and holds no key yet. The keys of
        // another user are not hers.
        assert!(page.contains(GUIDE), "{page}");
        assert_eq!(leads(&page, "Store a key"), "/credentials");
        assert!(!page.contains("You hold a valid key"), "{page}");

        let (status, headers, _) = post(&state, "/agents/stop-all", Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), "/agents?done=stopped-all&count=1");
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(page.contains("1 agent is stopped."), "{page}");
        assert!(!page.contains("Stop all agents"), "{page}");
        assert_eq!(stored(db, second).await.state, AgentState::Stopped);
        // AGT-004: under its state stands why it does not run. Nothing
        // stands under that of a draft.
        let stopped = r#"<span class="state stopped">Stopped</span><span class="measured">By you, with all your agents</span>"#;
        assert_eq!(count(&page, stopped), 1, "{page}");
        let draft = r#"<span class="state draft">Draft</span>"#;
        assert_eq!(count(&page, draft), 1, "{page}");
        assert_eq!(
            count(&page, &format!(r#"{draft}<span class="measured">"#)),
            0
        );

        // An archived agent is listed apart, and no longer counted.
        let (status, headers, _) =
            post(&state, &format!("/agents/{first}/archive"), Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), "/agents?done=archived");
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(page.contains("The agent is archived."), "{page}");
        assert!(page.contains("<dd>1 of 10</dd>"), "{page}");
        assert!(
            page.contains(r#"<h2 id="archived">Archived</h2>"#),
            "{page}"
        );
        assert_eq!(count(&page, &action(first, "start")), 0, "{page}");
        assert_eq!(
            count(
                under(&page, "archived"),
                &format!(r#"href="/agents/{first}""#)
            ),
            1
        );
        assert!(!under(&page, "agents").contains("Scalper"), "{page}");
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 2);
    }

    /// The two modes in the form of a new agent.
    const PAPER_CHOSEN: &str =
        r#"<input type="radio" name="mode" value="paper" checked><span>Paper</span>"#;
    const LIVE_OFFERED: &str = r#"<input type="radio" name="mode" value="live"><span>Live</span>"#;

    /// Where the model of a role is chosen, each is listed with its price for
    /// one million tokens, input / output, and the models of a provider are
    /// in the order of their price: the cheapest first, by what it costs to
    /// read a million tokens and to write a million, and those without a
    /// price last. Models that cost the same keep the order of their names.
    #[test]
    fn the_models_of_a_provider_are_offered_with_and_by_their_price() {
        use provider_model::Status::{Active, Deprecated, Removed};
        let model = |id: i64, provider, name: &str, status| provider_model::Model {
            id,
            provider,
            model_id: name.to_lowercase(),
            display_name: name.to_owned(),
            status,
            structured_output: None,
            live_search: None,
            effort: None,
            context_tokens: None,
            first_seen_at: now(),
            last_seen_at: now(),
        };
        let priced = |model: i64, prices: &[(&str, &str)]| {
            let price = |(token_type, usd): &(&str, &str)| model_price::Model {
                id: 0,
                provider_model_id: model,
                token_type: (*token_type).to_owned(),
                usd_per_million: testing::decimal(usd),
                source: model_price::Source::Provider,
                effective_from: now(),
                created_at: now(),
            };
            (model, prices.iter().map(price).collect::<Prices>())
        };
        // By name, as the editor reads the catalog.
        let models = [
            model(1, ProviderId::Claude, "Fable", Active),
            model(2, ProviderId::Claude, "Gone", Removed),
            model(3, ProviderId::Claude, "Haiku", Active),
            model(4, ProviderId::Claude, "Legacy", Deprecated),
            model(5, ProviderId::Claude, "Lite", Active),
            model(6, ProviderId::Claude, "Mini", Active),
            model(7, ProviderId::Claude, "Opus", Active),
            model(8, ProviderId::Claude, "Preview", Active),
            model(9, ProviderId::Claude, "Sonnet", Active),
            model(10, ProviderId::Gpt, "Large", Active),
            model(11, ProviderId::Gpt, "Small", Active),
        ];
        let prices = HashMap::from([
            priced(1, &[("input", "10"), ("output", "50")]),
            priced(2, &[("input", "0.1"), ("output", "0.5")]),
            priced(3, &[("input", "1.00"), ("output", "5.00")]),
            priced(4, &[("input", "3"), ("output", "15")]),
            // Lite reads for less than Mini and writes for more: the two
            // prices count together.
            priced(5, &[("input", "2"), ("output", "12")]),
            priced(6, &[("input", "4"), ("output", "8")]),
            // A model is priced by what it reads and what it writes: with
            // one of the two only, what a call costs cannot be told.
            priced(7, &[("input", "0.5")]),
            priced(
                9,
                &[("input", "3"), ("output", "15"), ("cache_read", "0.3")],
            ),
            priced(10, &[("input", "20"), ("output", "80")]),
            priced(11, &[("input", "0.075"), ("output", "0.3")]),
        ]);
        let proposed = team::Proposed {
            role: Role::RiskReviewer,
            provider: ProviderId::Claude,
            model: None,
        };
        let keys = HashSet::from([ProviderId::Claude]);
        let field = role_field(&proposed, ProviderId::Claude, "9", &models, &prices, &keys);

        let offered: Vec<(String, Vec<&str>)> = field
            .providers
            .iter()
            .map(|choices| {
                let labels = choices.models.iter().map(|model| model.label.as_str());
                (choices.provider.to_string(), labels.collect())
            })
            .collect();
        // Whole dollars are told without their cents, and any other price
        // with them and with every digit beyond that it has.
        let claude = [
            "Haiku · $1 / $5",
            "Mini · $4 / $8",
            "Lite · $2 / $12",
            "Legacy · $3 / $15 · Deprecated",
            "Sonnet · $3 / $15",
            "Fable · $10 / $50",
            "Opus · Unpriced",
            "Preview · Unpriced",
        ];
        let gpt = ["Small · $0.075 / $0.30", "Large · $20 / $80"];
        assert_eq!(
            offered,
            [
                ("Claude".to_owned(), claude.to_vec()),
                ("GPT".to_owned(), gpt.to_vec()),
            ]
        );
        // The order moves no choice: the model that holds the role is the
        // one that is selected.
        let selected: Vec<&str> = field
            .providers
            .iter()
            .flat_map(|choices| &choices.models)
            .filter(|model| model.selected)
            .map(|model| model.label.as_str())
            .collect();
        assert_eq!(selected, ["Sonnet · $3 / $15"]);
    }

    /// AGT-002, AGT-003, CAT-005, CAT-007: the editor offers the settings of
    /// an agent and, for each role, the models of the catalog.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_editor_offers_the_catalog_and_flags_what_has_no_price() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        keys(&state, &account, &PROVIDERS).await;

        // Without a catalog there is nothing to choose.
        let (status, _, page) = get(&state, "/agents/new", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("The catalog holds no model yet"), "{page}");

        let team = catalog(db).await;
        priced(db, &team[2]).await;
        let deprecated = model(db, ProviderId::Claude, "claude-test-0").await;
        set_status(db, &deprecated, provider_model::Status::Deprecated).await;
        priced(db, &deprecated).await;
        let removed = model(db, ProviderId::Gpt, "gpt-test-0").await;
        set_status(db, &removed, provider_model::Status::Removed).await;

        let (_, _, page) = get(&state, "/agents/new", Some(&ada)).await;
        assert!(!page.contains("The catalog holds no model yet"), "{page}");
        // Each of the four roles is offered every model that can be chosen,
        // by provider.
        let option = |model: &provider_model::Model, flags: &str| {
            format!(
                r#"<option value="{}">{}{flags}</option>"#,
                model.id, model.display_name
            )
        };
        const PRICE: &str = " · $1.25 / $1.25";
        assert_eq!(count(&page, &option(&team[2], PRICE)), 4, "{page}");
        for unpriced in [&team[0], &team[1], &team[3]] {
            assert_eq!(count(&page, &option(unpriced, " · Unpriced")), 4, "{page}");
        }
        let flags = format!("{PRICE} · Deprecated");
        assert_eq!(count(&page, &option(&deprecated, &flags)), 4, "{page}");
        assert_eq!(count(&page, "for one million tokens: input / output"), 1);
        assert!(!page.contains("gpt-test-0"), "{page}");
        for provider in ["Claude", "Gemini", "GPT", "Grok"] {
            let group = format!(r#"<optgroup label="{provider}">"#);
            assert_eq!(count(&page, &group), 4, "{provider}");
        }
        // The template names no default model, so no model is chosen for
        // the user: each role sets out with the provider that the default
        // team gives it (TEAM-004), and the market and the timeframe have a
        // value to start from.
        assert_eq!(count(&page, " selected>"), 0, "{page}");
        let sets_out = |provider: &str| format!(r#" data-provider="{provider}" required>"#);
        for provider in ["Gemini", "Grok", "GPT", "Claude"] {
            assert_eq!(count(&page, &sets_out(provider)), 1, "{provider}");
        }
        // USE-001: with a key for one provider only, every role sets out
        // with that one.
        let (bob, one_key) = signed_up(&state, "bob@example.com").await;
        keys(&state, &one_key, &PROVIDERS[3..]).await;
        let (_, _, within_reach) = get(&state, "/agents/new", Some(&bob)).await;
        assert_eq!(
            count(&within_reach, &sets_out("Claude")),
            4,
            "{within_reach}"
        );
        assert_eq!(count(&within_reach, " data-provider="), 4);
        assert_eq!(count(&within_reach, " selected>"), 0, "{within_reach}");
        let chosen = |name: &str, value: &str| {
            format!(r#"<input type="radio" name="{name}" value="{value}" checked required>"#)
        };
        assert_eq!(count(&page, " checked required>"), 2, "{page}");
        assert!(page.contains(&chosen("market_type", "spot")), "{page}");
        assert!(page.contains(&chosen("timeframe", "1H")), "{page}");
        assert_eq!(
            count(&page, r#"<option value="">Choose a model</option>"#),
            4
        );
        // The provider that the default team gives a role is named
        // (TEAM-004).
        for suggested in ["Gemini", "Grok", "GPT", "Claude"] {
            let hint = format!("Suggested provider: {suggested}.");
            assert_eq!(count(&page, &hint), 1, "{suggested}");
        }
        // RSK-003: the defaults of the profile, and its limits.
        for (name, default) in [
            ("risk_per_trade_percent", "2"),
            ("leverage", "5"),
            ("daily_loss_percent", "6"),
            ("max_drawdown_percent", "25"),
            ("min_reward_to_risk", "1.2"),
            ("min_confidence", "0.55"),
            // USE-001: what a new agent begins with.
            ("allocated_capital", "2000"),
            ("daily_ai_budget", "10"),
            ("monthly_ai_budget", ""),
        ] {
            let field =
                format!(r#"name="{name}" type="text" inputmode="decimal" value="{default}""#);
            assert_eq!(count(&page, &field), 1, "{name}");
        }
        // The leverage only where there is one.
        for limits in [
            r#"Defaults are 2%<span data-only="futures">, 5x</span> and 6%."#,
            r#"The limits are 5%<span data-only="futures">, 10x</span> and 15%,"#,
        ] {
            assert!(page.contains(limits), "{limits}: {page}");
        }
        // PRM-001, PRM-002: what each timeframe brings with it, of which the
        // styles show the chosen one.
        for (timeframe, context, holding) in [
            ("15m", "1H", "30 minutes to 6 hours"),
            ("1H", "4H", "2 hours to 2 days"),
            ("4H", "1D", "half a day to a week"),
            ("1D", "1W", "2 days to 4 weeks"),
        ] {
            let set = format!(
                r#"<p class="hint" data-only="{timeframe}">Uses the <span data-only="spot">Spot</span><span data-only="futures">Futures</span> {timeframe} prompt set, with the {context} chart as context. Holds last {holding}.</p>"#
            );
            assert_eq!(count(&page, &set), 1, "{page}");
            let shown =
                format!(r#":not(:has([value="{timeframe}"]:checked)) [data-only="{timeframe}"]"#);
            let styles = include_str!("../../static/app.css");
            assert_eq!(count(styles, &shown), 1, "{timeframe}");
        }
        // The capital is counted in what the pair is paid in.
        const PAID_IN: &str = r#"<span id="allocated_capital_unit" translate="no">USDT</span>"#;
        assert_eq!(count(&page, PAID_IN), 1, "{page}");
        // AGT-006: a new agent is on paper unless something else is asked
        // for.
        assert!(page.contains(PAPER_CHOSEN), "{page}");
        assert!(page.contains(LIVE_OFFERED), "{page}");
        // What most leave as it is proposed is folded away.
        const FOLDED: &str = r#"<details class="more">"#;
        const UNFOLDED: &str = r#"<details class="more" open>"#;
        assert_eq!((count(&page, FOLDED), count(&page, UNFOLDED)), (1, 0));
        assert!(page.contains("From 0.5 to 1."), "{page}");
        assert!(page.contains(r#"action="/agents""#), "{page}");

        // What is refused comes back as it was typed, with the reason, and
        // stores nothing.
        let typed = Submitted {
            name: "Trend rider".to_owned(),
            timeframe: "1D".to_owned(),
            allocated_capital: "0".to_owned(),
            monthly_ai_budget: "40".to_owned(),
            ..filled(&state, &team)
        };
        let (status, _, page) = post(&state, "/agents", Some(&ada), &fields(&typed)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains(r#"<p class="error" role="alert">Enter the capital"#),
            "{page}"
        );
        assert!(
            page.contains(r#"name="name" type="text" value="Trend rider""#),
            "{page}"
        );
        assert!(page.contains(&chosen("timeframe", "1D")), "{page}");
        assert!(
            page.contains(r#"name="monthly_ai_budget" type="text" inputmode="decimal" value="40""#)
        );
        // Every setting is in sight: what is refused may be any of them.
        assert_eq!((count(&page, FOLDED), count(&page, UNFOLDED)), (0, 1));
        for chosen in &team {
            let selected = format!(r#"<option value="{}" selected>"#, chosen.id);
            assert_eq!(count(&page, &selected), 1, "{page}");
        }
        // A model that is not offered is not taken either.
        let with_removed = Submitted {
            strategist: removed.id.to_string(),
            ..filled(&state, &team)
        };
        let sent = fields(&with_removed);
        let (status, _, page) = post(&state, "/agents", Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains("The model chosen for the Strategist is not in the catalog"));
        assert!(page.contains("gpt-test-0 (test) held this role, and GPT no longer lists it."));
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 0);

        // What is valid is created, and leads to the page of the agent.
        let valid = Submitted {
            allocated_capital: "2500.50".to_owned(),
            ..typed
        };
        let id = created(&state, &ada, &valid).await;
        let agent = stored(db, id).await;
        assert_eq!((agent.state, agent.mode), (AgentState::Draft, Mode::Paper));
        let path = format!("/agents/{id}?done=created");
        let (status, _, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Trend rider is created: a draft that trades on paper."));
        let path = format!("/agents/{id}");
        let settings = opened(&state, &path, Tab::Settings, &ada).await;
        for told in [
            "<dt>Allocated capital</dt><dd>2,500.50 USDT</dd>",
            "<dt>Monthly AI budget</dt><dd>$40.00</dd>",
            "<dt>Daily AI budget</dt><dd>None</dd>",
        ] {
            assert!(settings.contains(told), "{told}: {settings}");
        }
        // CAT-005: a model without a price is flagged where it is shown.
        let of_team = opened(&state, &path, Tab::Experience, &ada).await;
        assert_eq!(
            count(&of_team, r#"<span class="state unpriced">Unpriced</span>"#),
            3,
            "{of_team}"
        );

        // The editor of the agent holds what is stored.
        let (status, _, page) = get(&state, &format!("/agents/{id}/edit"), Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains(&format!(r#"action="/agents/{id}""#)),
            "{page}"
        );
        assert!(
            page.contains(r#"name="name" type="text" value="Trend rider""#),
            "{page}"
        );
        assert!(
            page.contains(r#"inputmode="decimal" value="2500.5""#),
            "{page}"
        );
        for chosen in &team {
            let selected = format!(r#"<option value="{}" selected>"#, chosen.id);
            assert_eq!(count(&page, &selected), 1, "{page}");
        }
        assert!(!page.contains("disabled"), "{page}");
        assert!(!page.contains("readonly"), "{page}");

        // A model that was removed since is no longer offered, and the role
        // says so.
        set_status(db, &team[0], provider_model::Status::Removed).await;
        let (_, _, page) = get(&state, &format!("/agents/{id}/edit"), Some(&ada)).await;
        assert!(
            page.contains("gemini-test-1 (test) held this role, and Gemini no longer lists it.")
        );
        assert_eq!(
            count(&page, &format!(r#"<option value="{}""#, team[0].id)),
            0
        );
    }

    /// AGT-001, AGT-004, AGT-005, AGT-007: the page of an agent shows what
    /// is in its way, what its state allows, and what happened to it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_page_of_an_agent_tells_what_is_in_its_way_and_what_happened() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let team = catalog(db).await;
        let form = filled(&state, &team);
        // An agent is created with a key for the provider of every role
        // (TEAM-005). Then the keys go.
        keys(&state, &account, &PROVIDERS).await;
        let id = created(&state, &ada, &form).await;
        let path = format!("/agents/{id}");
        let act =
            async |action: &str| post(&state, &format!("{path}/{action}"), Some(&ada), &[]).await;
        credential::Entity::delete_many().exec(db).await.unwrap();

        // No key is stored: the page says what is missing, and a start is
        // refused.
        let (status, headers, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<h2 id="blockers">Before it can run</h2>"#),
            "{page}"
        );
        for provider in ["Gemini", "Grok", "GPT", "Claude"] {
            let missing =
                format!("<li>No {provider} key is stored. Add one on the API keys page.</li>");
            assert_eq!(count(&page, &missing), 1, "{page}");
        }
        // USE-001: under them, the way to where each is mended. Nothing
        // says what a start does while one cannot be made.
        assert_eq!(leads(&page, "API keys page"), "/credentials");
        assert_eq!(leads(&page, "editor"), format!("{path}/edit"));
        assert!(!page.contains("Start lets the agent decide"), "{page}");
        assert!(page.contains(PAPER), "{page}");
        assert!(
            page.contains(r#"<span class="state draft">Draft</span>"#),
            "{page}"
        );
        let (status, _, page) = act("start").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains(CANNOT_RUN), "{page}");
        assert!(page.contains("<li>No Gemini key is stored."), "{page}");
        assert_eq!(stored(db, id).await.state, AgentState::Draft);

        keys(&state, &account, &PROVIDERS).await;
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
        assert!(!page.contains(r#"id="blockers""#), "{page}");
        let (status, headers, _) = act("start").await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), format!("{path}?done=started"));
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(page.contains(r#"<p class="notice" role="status">Scalper is running.</p>"#));
        assert!(
            page.contains(r#"<span class="state running">Running</span>"#),
            "{page}"
        );
        for (action, offered) in [("start", 0), ("pause", 1), ("resume", 0), ("stop", 1)] {
            let form = format!(r#"action="{path}/{action}""#);
            assert_eq!(count(&page, &form), offered, "{action}");
        }
        let settings = async || opened(&state, &path, Tab::Settings, &ada).await;
        let told = settings().await;
        assert!(told.contains("UTC</time> Started by you</li>"), "{told}");
        assert!(told.contains("UTC</time> Created</li>"), "{told}");

        // What its state does not allow is refused, and says so.
        let (status, _, page) = act("start").await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            page.contains("There is nothing to start: the agent is running."),
            "{page}"
        );
        let (status, _, _) = act("resume").await;
        assert_eq!(status, StatusCode::CONFLICT);

        // AGT-007: while it runs, its market is fixed. The editor shows it
        // so, and a change of it is refused with what was typed.
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert!(page.contains(r#"<input type="hidden" name="market_type" value="spot">"#));
        assert!(page.contains(r#"<input type="hidden" name="timeframe" value="1H">"#));
        let choices = MarketType::ALL.len() + Timeframe::ALL.len();
        assert_eq!(count(&page, " disabled required>"), choices, "{page}");
        assert_eq!(count(&page, " readonly>"), 1, "{page}");
        let moved = Submitted {
            name: "Renamed".to_owned(),
            pair: "ETHUSDT".to_owned(),
            ..form.clone()
        };
        let (status, _, page) = post(&state, &path, Some(&ada), &fields(&moved)).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("change only while the agent is stopped and holds no position"));
        assert!(
            page.contains(r#"name="name" type="text" value="Renamed""#),
            "{page}"
        );
        assert_eq!(stored(db, id).await.name, "Scalper");
        // The rest is saved while it runs.
        let renamed = Submitted {
            name: "Renamed".to_owned(),
            leverage: "3".to_owned(),
            ..form.clone()
        };
        let (status, headers, _) = post(&state, &path, Some(&ada), &fields(&renamed)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), format!("{path}?done=saved"));
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(
            page.contains("The settings of Renamed are saved."),
            "{page}"
        );
        let told = settings().await;
        assert!(told.contains("<dt>Leverage</dt><dd>3×</dd>"), "{told}");
        assert!(told.contains("UTC</time> Settings saved</li>"), "{told}");

        // Paused, resumed and stopped, each from the page.
        for (action, word, now_in) in [
            ("pause", "paused", AgentState::Paused),
            ("resume", "resumed", AgentState::Running),
            ("stop", "stopped", AgentState::Stopped),
        ] {
            let (status, headers, _) = act(action).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{action}");
            assert_eq!(location(&headers), format!("{path}?done={word}"));
            assert_eq!(stored(db, id).await.state, now_in);
            // Why it is in the state stands beside it, here and on the
            // dashboard. An agent that runs has no reason to tell.
            let state_of = format!(r#"<span class="state {0}">{now_in}</span>"#, now_in.slug());
            let reason = usize::from(now_in != AgentState::Running);
            let (_, _, page) = get(&state, &path, Some(&ada)).await;
            assert_eq!(count(&page, &state_of), 1, "{page}");
            let beside = format!(r#"{state_of} <span class="hint">By you</span>"#);
            assert_eq!(count(&page, &beside), reason, "{page}");
            let (_, _, page) = get(&state, "/agents", Some(&ada)).await;
            let under_it = format!(r#"{state_of}<span class="measured">By you</span>"#);
            assert_eq!(count(&page, &under_it), reason, "{page}");
        }
        let page = settings().await;
        for told in ["Stopped by you", "Resumed by you", "Paused by you"] {
            assert_eq!(
                count(&page, &format!("UTC</time> {told}</li>")),
                1,
                "{told}"
            );
        }

        // A copy is a new agent, and its page is where the copy leads.
        let (status, headers, _) = act("duplicate").await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let copy = location(&headers).to_owned();
        assert_eq!(copy, format!("/agents/{}?done=copied", id + 1));
        let (_, _, page) = get(&state, &copy, Some(&ada)).await;
        assert!(page.contains("Copy of Renamed is a copy: a draft that trades on paper."));
        let of_copy = format!("/agents/{}", id + 1);
        let told = opened(&state, &of_copy, Tab::Settings, &ada).await;
        assert!(told.contains("UTC</time> Created as a copy</li>"), "{told}");

        // Archived: its page says so, offers nothing but a copy, and takes
        // no action.
        let (status, _, _) = act("archive").await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (status, _, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains(r#"<span class="state archived">Archived "#),
            "{page}"
        );
        for tab in Tab::ALL {
            let address = format!("{path}?tab={}", tab.slug());
            let (_, _, page) = get(&state, &address, Some(&ada)).await;
            for gone in ["start", "edit", "archive", "live", "paper", "team"] {
                let link = format!(r#""{path}/{gone}""#);
                assert_eq!(count(&page, &link), 0, "{gone} in {tab:?}");
            }
        }
        for page in ["cost", "prompts", "decisions", "experience"] {
            let (status, _, shown) = get(&state, &format!("{path}/{page}"), Some(&ada)).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            let editor = format!(r#""{path}/edit""#);
            assert_eq!(count(&shown, &editor), 0, "{page}: {shown}");
        }
        let told = settings().await;
        assert!(told.contains("UTC</time> Archived</li>"), "{told}");
        assert_eq!(count(&told, &format!(r#"action="{path}/duplicate""#)), 1);
        let (status, headers, _) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), path);
        let (status, _, page) = act("start").await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("This agent is archived."), "{page}");
        let (status, _, page) = post(&state, &path, Some(&ada), &fields(&form)).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("This agent is archived."), "{page}");
    }

    /// AGT-006, LEG-002, UI-004: an agent is switched to Live on a page of
    /// its own, with the risk disclosure, the confirmation and, the first
    /// time, the acknowledgement.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_goes_live_with_the_confirmation_and_the_acknowledgement() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let team = catalog(db).await;
        keys(&state, &account, &PROVIDERS).await;
        let form = filled(&state, &team);
        let id = created(&state, &ada, &form).await;
        let path = format!("/agents/{id}");
        let live = format!("{path}/live");
        let acknowledged = async || {
            let account = user::Entity::find_by_id(account.id).one(db).await.unwrap();
            account.unwrap().risk_acknowledged_at
        };
        const CONFIRM: &str = r#"<input type="checkbox" name="confirm" value="yes" required>"#;
        const ACKNOWLEDGE: &str =
            r#"<input type="checkbox" name="acknowledge" value="yes" required>"#;

        // AGT-006: whoever asks for Live in the form of a new agent has one
        // on paper all the same, and is led to the page that switches it.
        let asked = Submitted {
            name: "Straight to Live".to_owned(),
            mode: "live".to_owned(),
            ..form.clone()
        };
        let sent = fields(&asked);
        let (status, headers, body) = post(&state, "/agents", Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        let to = location(&headers);
        let made = to
            .strip_prefix("/agents/")
            .and_then(|rest| rest.strip_suffix("/live?done=on-paper"));
        let made: i64 = made.expect(to).parse().unwrap();
        let agent = stored(db, made).await;
        assert_eq!((agent.state, agent.mode), (AgentState::Draft, Mode::Paper));
        assert_eq!(acknowledged().await, None);
        let (_, _, page) = get(&state, to, Some(&ada)).await;
        let told = "Straight to Live is created, and trades on paper until you confirm the switch.";
        assert!(page.contains(told), "{page}");
        assert_eq!(count(&page, CONFIRM), 1, "{page}");
        // A form that is refused still holds the choice.
        let refused = Submitted {
            allocated_capital: "0".to_owned(),
            ..asked
        };
        let sent = fields(&refused);
        let (status, _, page) = post(&state, "/agents", Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains(r#"name="mode" value="live" checked>"#));
        assert_eq!(count(&page, PAPER_CHOSEN), 0, "{page}");

        // The page of the agent leads to the switch.
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(
            count(
                &page,
                &format!(r#"href="{live}" data-dialog>Switch to Live</a>"#)
            ),
            1
        );

        let (status, headers, page) = get(&state, &live, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<h2 id="disclosure">Risk disclosure</h2>"#),
            "{page}"
        );
        assert!(page.contains("You can lose all the capital that you allocate to an agent."));
        assert!(
            page.contains("Ecnanib gives no financial advice."),
            "{page}"
        );
        assert!(page.contains("Ecnanib guarantees no profit."), "{page}");
        assert_eq!(count(&page, CONFIRM), 1, "{page}");
        assert_eq!(count(&page, ACKNOWLEDGE), 1, "{page}");
        assert!(page.contains(
            "on the Spot market with real funds, up to its allocated capital of 1,000.00 USDT."
        ));
        // The other way out is a button beside it: it changes nothing.
        let stays =
            format!(r#"<a class="button quiet large" href="{path}" data-stays>Stay in Paper</a>"#);
        assert_eq!(count(&page, &stays), 1, "{page}");
        // What it would still need in Live mode is told beforehand.
        assert!(page.contains("<li>No Binance key is stored."), "{page}");

        // Neither box, or only one of them, switches nothing.
        for (sent, reason) in [
            (
                vec![],
                "Confirm that this agent is to trade with real funds.",
            ),
            (
                vec![("acknowledge", "yes")],
                "Confirm that this agent is to trade with real funds.",
            ),
            (vec![("confirm", "yes")], "Acknowledge the risk disclosure."),
        ] {
            let (status, _, page) = post(&state, &live, Some(&ada), &sent).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{sent:?}");
            assert!(page.contains(reason), "{page}");
            // What was ticked is confirmed anew.
            assert_eq!(count(&page, CONFIRM), 1, "{page}");
            assert_eq!(count(&page, ACKNOWLEDGE), 1, "{page}");
        }
        assert_eq!(stored(db, id).await.mode, Mode::Paper);
        assert_eq!(acknowledged().await, None);

        let both = [("confirm", "yes"), ("acknowledge", "yes")];
        let (status, headers, _) = post(&state, &live, Some(&ada), &both).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), format!("{path}?done=live"));
        assert_eq!(stored(db, id).await.mode, Mode::Live);
        let at = acknowledged().await;
        assert!(at.is_some());
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(page.contains("Scalper is in Live mode. When it runs, it trades with real funds."));
        // UI-004: Live does not look like Paper: beside the name of the agent
        // and beside its order the badge is gone, and none takes its place.
        assert_eq!(count(&page, PAPER), 0, "{page}");
        assert_eq!(count(&page, r#"<span class="mode "#), 0, "{page}");
        let told = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(told.contains("UTC</time> Switched to Live</li>"), "{told}");
        assert!(
            told.contains("When it runs, the agent trades with real funds"),
            "{told}"
        );
        // It does not run without a Binance key (AGT-005).
        assert!(page.contains("<li>No Binance key is stored."), "{page}");
        // On the dashboard its row has no badge, and that of the agent beside
        // it, which is on paper, has one.
        let (_, _, page) = get(&state, "/agents", Some(&ada)).await;
        let (_, row) = page.split_once(r#"">Scalper</a>"#).unwrap();
        let (row, _) = row.split_once("</th>").unwrap();
        assert!(!row.contains(r#"class="mode"#), "{row}");
        assert_eq!(count(under(&page, "agents"), PAPER), 1, "{page}");

        // It is Live already: there is nothing to confirm.
        let (status, _, page) = get(&state, &live, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("This agent is in Live mode already."),
            "{page}"
        );
        assert_eq!(count(&page, CONFIRM), 0, "{page}");
        let (status, _, page) = post(&state, &live, Some(&ada), &both).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            page.contains("This agent is in Live mode already."),
            "{page}"
        );

        // The acknowledgement is asked once. The confirmation is asked for
        // every agent.
        let other = Submitted {
            name: "Swing".to_owned(),
            ..form.clone()
        };
        let second = created(&state, &ada, &other).await;
        let second_live = format!("/agents/{second}/live");
        let (_, _, page) = get(&state, &second_live, Some(&ada)).await;
        assert_eq!(count(&page, CONFIRM), 1, "{page}");
        assert_eq!(count(&page, ACKNOWLEDGE), 0, "{page}");
        let (status, _, _) = post(&state, &second_live, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let confirmed = [("confirm", "yes")];
        let (status, _, _) = post(&state, &second_live, Some(&ada), &confirmed).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(stored(db, second).await.mode, Mode::Live);
        assert_eq!(acknowledged().await, at);

        // Back to paper from its page, with neither.
        let (status, headers, _) = post(&state, &format!("{path}/paper"), Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        // To the tab that the mode is changed in.
        assert_eq!(
            location(&headers),
            format!("{path}?tab=settings&done=paper")
        );
        assert_eq!(stored(db, id).await.mode, Mode::Paper);
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(page.contains("Scalper is in Paper mode. It sends no order to the exchange."));
        assert!(page.contains("UTC</time> Switched to Paper</li>"), "{page}");

        // While it runs, its mode is fixed: the page says so and asks
        // nothing.
        set_state(db, &stored(db, id).await, AgentState::Running).await;
        let (_, _, page) = get(&state, &live, Some(&ada)).await;
        assert!(
            page.contains("The mode changes only while the agent is stopped"),
            "{page}"
        );
        assert_eq!(count(&page, CONFIRM), 0, "{page}");
        let (status, _, _) = post(&state, &live, Some(&ada), &both).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(stored(db, id).await.mode, Mode::Paper);
    }

    /// LEG-006: while Live mode is closed, the pages of an agent say so to
    /// a user, in place of the way to Live and of the form that switches.
    /// The form, sent all the same, is refused and changes nothing. An
    /// Administrator, who is the operator, is shown the form as ever.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_pages_say_that_live_mode_is_not_open() {
        let _turn = testing::TURN.lock().await;
        let closed =
            testutil::config_text().replace("live_mode_open = true", "live_mode_open = false");
        let (state, _) = service_with(&closed).await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let mut administrator: user::ActiveModel = other.clone().into();
        administrator.role = Set(user::Role::Administrator);
        administrator.update(db).await.unwrap();
        let team = catalog(db).await;
        keys(&state, &account, &PROVIDERS).await;
        keys(&state, &other, &PROVIDERS).await;
        let form = filled(&state, &team);
        let id = created(&state, &ada, &form).await;
        let hers = created(&state, &grace, &form).await;
        let path = format!("/agents/{id}");
        let live = format!("{path}/live");
        const NOT_OPEN: &str = "Live mode is not open yet. Until it is, an agent trades on paper.";
        const CONFIRM: &str = r#"<input type="checkbox" name="confirm" value="yes" required>"#;
        let both = [("confirm", "yes"), ("acknowledge", "yes")];
        let acknowledged = async |id: i64| {
            let account = user::Entity::find_by_id(id).one(db).await.unwrap();
            account.unwrap().risk_acknowledged_at
        };

        // The form of a new agent: Live cannot be chosen, and why. One that
        // is sent with it all the same creates an agent on paper.
        let (_, _, page) = get(&state, "/agents/new", Some(&ada)).await;
        assert!(page.contains(PAPER_CHOSEN), "{page}");
        assert!(page.contains(r#"name="mode" value="live" disabled>"#));
        assert!(page.contains("Live mode is not open yet."), "{page}");
        let asked = Submitted {
            mode: "live".to_owned(),
            name: "Not yet".to_owned(),
            ..form.clone()
        };
        let made = created(&state, &ada, &asked).await;
        assert_eq!(stored(db, made).await.mode, Mode::Paper);

        // The page of the agent: no way to Live, and why.
        let (status, _, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, "Switch to Live"), 0, "{page}");
        let settings = opened(&state, &path, Tab::Settings, &ada).await;
        assert_eq!(count(&settings, "Switch to Live"), 0, "{settings}");
        let hint = format!(r#"<p class="hint">{NOT_OPEN}</p>"#);
        assert_eq!(count(&settings, &hint), 1, "{settings}");
        // It runs on paper as ever: the page offers its start.
        assert_eq!(count(&page, PAPER), 2, "{page}");
        assert!(
            page.contains(&format!(r#"action="{path}/start""#)),
            "{page}"
        );

        // The page of the switch, for somebody who knows its address: why
        // there is nothing to switch, and no form. The disclosure is a link
        // away, as on every page.
        let (status, _, page) = get(&state, &live, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        let warning = format!(r#"<p class="warning" role="note">{NOT_OPEN}</p>"#);
        assert_eq!(count(&page, &warning), 1, "{page}");
        assert!(
            page.contains(r#"<a href="/risk-disclosure">Risk disclosure</a>"#),
            "{page}"
        );
        assert_eq!(count(&page, CONFIRM), 0, "{page}");
        assert_eq!(count(&page, r#"name="acknowledge""#), 0, "{page}");
        assert_eq!(count(&page, &format!(r#"action="{live}""#)), 0, "{page}");

        // The form, sent all the same.
        let before = stored(db, id).await;
        for sent in [&both[..], &[]] {
            let (status, headers, page) = post(&state, &live, Some(&ada), sent).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{sent:?}");
            assert!(!headers.contains_key(header::LOCATION), "{sent:?}");
            assert!(page.contains(NOT_OPEN), "{page}");
            assert_eq!(count(&page, CONFIRM), 0, "{page}");
        }
        assert_eq!(stored(db, id).await, before);
        assert_eq!(acknowledged(account.id).await, None);
        // The home page says it to a visitor too.
        let (_, _, page) = get(&state, "/", None).await;
        assert!(
            page.contains("Live mode is not open yet. Until it is, agents trade on paper only."),
            "{page}"
        );

        // The Administrator: the way, the form, and the switch.
        let path = format!("/agents/{hers}");
        let live = format!("{path}/live");
        let (_, _, page) = get(&state, &path, Some(&grace)).await;
        assert_eq!(
            count(
                &page,
                &format!(r#"href="{live}" data-dialog>Switch to Live</a>"#)
            ),
            1,
            "{page}"
        );
        assert_eq!(count(&page, NOT_OPEN), 0, "{page}");
        let (status, _, page) = get(&state, &live, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, CONFIRM), 1, "{page}");
        assert_eq!(count(&page, NOT_OPEN), 0, "{page}");
        let (status, headers, _) = post(&state, &live, Some(&grace), &both).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), format!("{path}?done=live"));
        assert_eq!(stored(db, hers).await.mode, Mode::Live);
        assert!(acknowledged(other.id).await.is_some());
        // Another user's agent is no agent, closed or open (ACC-004).
        let (status, _, _) = post(&state, &live, Some(&ada), &both).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // The operator opens Live mode and starts the service again: the
        // user is shown what an_agent_goes_live_with_the_confirmation_and_
        // the_acknowledgement tells.
        let open = restarted(&state, &testutil::config_text());
        let path = format!("/agents/{id}");
        let live = format!("{path}/live");
        let (_, _, page) = get(&open, &path, Some(&ada)).await;
        assert_eq!(
            count(
                &page,
                &format!(r#"href="{live}" data-dialog>Switch to Live</a>"#)
            ),
            1,
            "{page}"
        );
        assert_eq!(count(&page, NOT_OPEN), 0, "{page}");
        let (_, _, page) = get(&open, &live, Some(&ada)).await;
        assert_eq!(count(&page, CONFIRM), 1, "{page}");
        let (status, _, _) = post(&open, &live, Some(&ada), &both).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(stored(db, id).await.mode, Mode::Live);
    }

    /// ACC-004, ADM-002, SEC-003: another user's agent does not exist, at
    /// any address, for a User and for an Administrator too.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn another_users_agent_does_not_exist() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let (linus, third) = signed_up(&state, "linus@example.com").await;
        let team = catalog(db).await;
        keys(&state, &account, &PROVIDERS).await;
        keys(&state, &other, &PROVIDERS).await;
        keys(&state, &third, &PROVIDERS).await;
        let form = filled(&state, &team);
        let id = created(&state, &ada, &form).await;
        let before = stored(db, id).await;
        assert_eq!(third.role, user::Role::User);
        let mut administrator: user::ActiveModel = other.into();
        administrator.role = Set(user::Role::Administrator);
        administrator.update(db).await.unwrap();
        let others = [("an Administrator", &grace), ("a User", &linus)];

        let pages = [
            "",
            "/edit",
            "/live",
            "/cost",
            "/cost/export",
            "/decisions",
            "/experience",
            "/prompts",
        ];
        let actions = [
            "",
            "/duplicate",
            "/archive",
            "/team",
            "/live",
            "/paper",
            "/close-position",
            "/start",
            "/pause",
            "/resume",
            "/stop",
        ];
        let sent = [
            fields(&form),
            vec![("confirm", "yes"), ("acknowledge", "yes")],
        ]
        .concat();
        // The agent of another user, an agent that does not exist, and what
        // is no identifier.
        let other_id = (id + 100).to_string();
        for named in [
            id.to_string().as_str(),
            other_id.as_str(),
            "abc",
            "-1",
            "1x",
            "+1",
            "0x1",
        ] {
            for (who, session) in others {
                for page in pages {
                    let path = format!("/agents/{named}{page}");
                    let (status, _, body) = get(&state, &path, Some(session)).await;
                    assert_eq!(status, StatusCode::NOT_FOUND, "{path} for {who}");
                    assert!(!body.contains("Scalper"), "{path} for {who}");
                }
                for action in actions {
                    let path = format!("/agents/{named}{action}");
                    let (status, _, body) = post(&state, &path, Some(session), &sent).await;
                    assert_eq!(status, StatusCode::NOT_FOUND, "{path} for {who}");
                    assert!(!body.contains("Scalper"), "{path} for {who}");
                }
            }
        }
        assert_eq!(stored(db, id).await, before);
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 1);
        for (who, session) in others {
            // Their own agents, of which there are none.
            let (_, _, page) = post(&state, "/agents/stop-all", Some(session), &[]).await;
            assert_eq!(page, "", "{who}");
            let (status, _, page) = get(&state, "/agents", Some(session)).await;
            assert_eq!(status, StatusCode::OK, "{who}");
            assert!(!page.contains("Scalper"), "{who}: {page}");
        }
        assert_eq!(stored(db, id).await, before);
        // SEC-009: nothing that was refused is told as done to the agent.
        let recorded = crate::agents::history(db, id, 100).await.unwrap();
        let recorded: Vec<&str> = recorded.iter().map(|event| event.action.as_str()).collect();
        assert_eq!(recorded, ["agent_created"]);

        // Its owner has it at every one of them.
        for page in pages {
            let path = format!("/agents/{id}{page}");
            let (status, _, _) = get(&state, &path, Some(&ada)).await;
            assert_eq!(status, StatusCode::OK, "{path}");
        }
    }

    /// AGT-008, EXC-010: the page of an agent shows its position, with the
    /// orders that rest for it, and closes it at once when its user asks.
    /// The agent stays as it is, and the trade is listed with what closed
    /// it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_closes_the_position_at_the_page_of_the_agent() {
        use crate::decisions::tests::{close, desk_for};

        const BUTTON: &str =
            r#"<button type="submit" class="quiet small">Close at market</button>"#;
        const NO_POSITION: &str = "<b>No open position</b>";

        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (ada, user) = signed_up(&state, "ada@example.com").await;
        let desk = desk_for(state, fakes, user).await;
        let state = &desk.state;
        let id = desk.ready.agent.id;
        let path = format!("/agents/{id}");
        let closes = format!("{path}/close-position");

        // Nothing is held: nothing is offered, and nothing is closed.
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert!(page.contains(NO_POSITION), "{page}");
        assert_eq!(count(&page, BUTTON), 0, "{page}");
        let (status, _, page) = post(state, &closes, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            page.contains("There is no position to close: the agent holds none.</p>"),
            "{page}"
        );

        // A cycle opens a position.
        desk.agree();
        desk.run(close(), chrono::TimeDelta::seconds(2)).await;
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert_eq!(count(&page, BUTTON), 1, "{page}");
        // From its line, and from beside the name of the agent.
        let form = format!(r#"<form method="post" action="{closes}">"#);
        assert_eq!(count(testutil::records(&page), &form), 1, "{page}");
        assert_eq!(count(&page, &form), 2, "{page}");
        assert!(page.contains(">Close position now</button>"), "{page}");
        assert!(page.contains(">Positions (1)</a>"), "{page}");
        assert!(page.contains(">Open orders (2)</a>"), "{page}");
        let trades = opened(state, &path, Tab::Trades, &ada).await;
        assert!(trades.contains("<b>No closed trades yet</b>"), "{trades}");
        assert!(!page.contains("No stop-loss order rests"), "{page}");

        // It is closed where it stands, and the agent runs on.
        let (status, headers, body) = post(state, &closes, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(location(&headers), format!("{path}?done=closed"));
        let (_, _, page) = get(state, location(&headers), Some(&ada)).await;
        assert!(
            page.contains("The position of Scalper is closed.</p>"),
            "{page}"
        );
        assert!(page.contains(NO_POSITION), "{page}");
        assert_eq!(count(&page, &form), 0, "{page}");
        assert!(page.contains(">Positions (0)</a>"), "{page}");
        assert!(page.contains(">Open orders (0)</a>"), "{page}");
        assert_eq!(stored(&state.db, id).await.state, AgentState::Running);
        // The trade, with what closed it, leads to the decision that opened
        // it. The price fell by the slippage on the way in and on the way
        // out: 0.019 at 50026.50075, and out at 49976.49925.
        let decided = desk.decisions().await.remove(0);
        let opened_by = format!(
            r#"<a href="{path}/decisions/{}" data-dialog><time>"#,
            decided.id
        );
        let page = opened(state, &path, Tab::Trades, &ada).await;
        let page = testutil::unlabelled(&page);
        for told in [
            opened_by.as_str(),
            r#"<td><span class="rise">Long</span></td>"#,
            r#"<td class="number">0.019</td>"#,
            r#"<td class="number">50,026.5</td>"#,
            r#"<td class="number">49,976.5</td>"#,
            r#"<td class="number"><span class="fall">−0.95</span></td>"#,
            "<td>None</td>",
            "<td>Closed by you</td>",
        ] {
            assert!(page.contains(told), "{told}: {page}");
        }
        let history = opened(state, &path, Tab::Settings, &ada).await;
        assert!(
            history.contains("UTC</time> Position closed by you</li>"),
            "{history}"
        );
        // On paper: no call took a key.
        assert!(desk.fakes.exchange.asked_with().is_empty());
        assert!(desk.fakes.exchange.calls().is_empty());

        // TXP-004: the trade has no lesson yet. Once the Strategist model
        // has reviewed it, the page shows the lesson with the trade, as
        // text.
        assert!(!page.contains(r#"<tr class="lesson">"#), "{page}");
        let strategist = desk.role(crate::provider::Role::Strategist);
        strategist.say(r#"{"lesson": "The <stop> was too tight."}"#);
        let stop = tokio_util::sync::CancellationToken::new();
        let swept = crate::experience::lessons::sweep(state, Utc::now(), &stop).await;
        assert_eq!(swept.unwrap().learned, 1);
        let page = opened(state, &path, Tab::Trades, &ada).await;
        assert!(
            page.contains(
                r#"<td colspan="14" class="whole"><strong>Lesson</strong> The &#60;stop&#62; was too tight.</td>"#
            ),
            "{page}"
        );

        // Once more: there is nothing left to close.
        let (status, _, _) = post(state, &closes, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    /// The page at `path` as the script of an open page asks for it again:
    /// with the tag of what it was given last.
    async fn asked_again(
        state: &AppState,
        path: &str,
        token: &str,
        tag: &str,
    ) -> (StatusCode, HeaderMap, String) {
        let mut request = testutil::page(path, Some(token));
        let tag = header::HeaderValue::from_str(tag).unwrap();
        request.headers_mut().insert(header::IF_NONE_MATCH, tag);
        testutil::send(state.clone(), request).await
    }

    /// UI-002, UI-004, UI-005: the page of an agent shows the team at
    /// work, and the dashboard what the trades came to. Both name the parts
    /// that are kept current, and both tell Paper from Live wherever a
    /// position, a trade, a decision or a result is shown.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_screens_of_an_agent_are_kept_current_and_tell_paper_from_live() {
        use crate::{
            db::entity::{decision, snapshot},
            decisions::tests::{close, desk_for, running},
            experience::trading::{Unit, net},
        };

        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (ada, user) = signed_up(&state, "ada@example.com").await;
        let desk = desk_for(state, fakes, user).await;
        let state = &desk.state;
        let db = &state.db;
        let id = desk.ready.agent.id;
        let path = format!("/agents/{id}");

        // UI-002: the page says where it is asked for again, with the tab
        // that is open, and names each part that is kept current once.
        for tab in Tab::ALL {
            let address = format!("{path}?tab={}", tab.slug());
            let (_, _, page) = get(state, &address, Some(&ada)).await;
            let source = format!(r#"<div class="desk" data-live-src="{address}">"#);
            assert_eq!(count(&page, &source), 1, "{tab:?}: {page}");
            for region in [
                "unread", "markets", "status", "warnings", "traded", "at-work", "cycle", "ticket",
                "records",
            ] {
                let named = format!(r#" data-live="{region}""#);
                assert_eq!(count(&page, &named), 1, "{region} in {tab:?}: {page}");
            }
            let link = format!(r#"<a href="{address}" data-swap aria-current="page">"#);
            assert_eq!(count(&page, &link), 1, "{tab:?}: {page}");
            assert_eq!(count(&page, " data-swap"), Tab::ALL.len(), "{page}");
        }
        // UI-005: the team has not worked yet, and each of the seven steps
        // waits. The agent runs, so the page tells when it decides next.
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert!(page.contains("Next cycle <span data-until=\"1"), "{page}");
        let at_work = under(&page, "at-work");
        assert_eq!(count(at_work, r#" data-state="waiting""#), 7, "{at_work}");
        assert_eq!(count(at_work, r#"<div class="seat""#), 7, "{at_work}");
        assert!(
            at_work.contains("A cycle runs at every candle close"),
            "{at_work}"
        );
        let ticket = under(&page, "ticket");
        assert!(
            ticket.contains("Waiting for the first cycle at the next candle close."),
            "{ticket}"
        );
        // ANI-001: nor are there candles of the team to draw yet.
        assert!(!page.contains(r#"<svg class="candles""#), "{page}");

        // A cycle is under way, and reads the market first: nobody is asked
        // before the snapshot is taken (DEC-002).
        let begun = running(&desk, close()).await;
        let record = format!("{path}/decisions/{}", begun.id);
        let steps = |page: &str| -> Vec<Vec<(String, String)>> {
            let seat = regex::Regex::new(r#"data-key="([^"]+)" data-state="([^"]+)""#).unwrap();
            under(page, "at-work")
                .split("<li>")
                .skip(1)
                .map(|step| {
                    seat.captures_iter(step)
                        .map(|seat| (seat[1].to_owned(), seat[2].to_owned()))
                        .collect()
                })
                .collect()
        };
        let stand = |states: [&str; 7]| -> Vec<Vec<(String, String)>> {
            let [
                snapshot,
                analyst,
                sentiment,
                strategist,
                reviewer,
                guard,
                order,
            ] = states;
            let seat = |name: &str, state: &str| (name.to_owned(), state.to_owned());
            vec![
                vec![seat("snapshot", snapshot)],
                vec![
                    seat("market_analyst", analyst),
                    seat("sentiment_news_analyst", sentiment),
                ],
                vec![seat("strategist", strategist)],
                vec![seat("risk_reviewer", reviewer)],
                vec![seat("guard", guard)],
                vec![seat("order", order)],
            ]
        };
        const WAITS: &str = "waiting";
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert_eq!(
            steps(&page),
            stand(["running", WAITS, WAITS, WAITS, WAITS, WAITS, WAITS])
        );
        let deciding = format!(
            r#"{PAPER} <span class="state running">Running</span> The cycle at the candle close of 2026-12-22 12:00 UTC."#
        );
        assert_eq!(count(&page, &deciding), 1, "{page}");
        assert!(
            under(&page, "ticket").contains(r#"<span class="state busy">Preparing</span>"#),
            "{page}"
        );

        // ANI-002: with it, the two analysts are at work together, and the
        // Strategist and then the Risk Reviewer wait for them (DEC-006). A
        // card says how far its step is, which is what highlights the one
        // at work, and leads to what the record holds of it.
        snapshot::ActiveModel {
            decision_id: Set(begun.id),
            user_id: Set(begun.user_id),
            content: Set(json!({ "price": "50001.5" })),
            created_at: Set(close()),
        }
        .insert(db)
        .await
        .unwrap();
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert_eq!(
            steps(&page),
            stand([
                "completed",
                "running",
                "running",
                WAITS,
                WAITS,
                WAITS,
                WAITS
            ])
        );
        let at_work = under(&page, "at-work");
        for name in [
            "Snapshot",
            "Market Analyst",
            "Sentiment &#38; News Analyst",
            "Strategist",
            "Risk Reviewer",
            "Risk Guard",
            "Order",
        ] {
            let named = format!("<h3>{name}</h3>");
            assert_eq!(count(at_work, &named), 1, "{named}: {at_work}");
        }
        for role in Role::ALL {
            let link = format!(
                r#"<a class="seat" href="{record}#{}" data-dialog"#,
                role.slug()
            );
            assert_eq!(count(at_work, &link), 1, "{link}: {at_work}");
        }
        // Each role names the model that holds it, under the hue of its
        // provider.
        for model in &desk.ready.team {
            let held = format!(r#"<span class="sub">{}</span>"#, model.display_name);
            assert_eq!(count(at_work, &held), 1, "{held}: {at_work}");
            let lamp = format!(
                r#"<span class="lamp {} "#,
                Service::from(model.provider).hue()
            );
            assert_eq!(count(at_work, &lamp), 1, "{lamp}: {at_work}");
        }
        // ANI-005: how far a step is stands there as a word.
        assert_eq!(count(at_work, "Working…</span>"), 2, "{at_work}");
        assert_eq!(count(at_work, "Waiting</span>"), 4, "{at_work}");
        // This snapshot holds no candles: there are none to draw.
        assert!(!page.contains(r#"<svg class="candles""#), "{page}");
        decision::Entity::delete_by_id(begun.id)
            .exec(db)
            .await
            .unwrap();

        // A cycle opens a position on paper.
        desk.agree();
        desk.run(close(), chrono::TimeDelta::seconds(2)).await;
        let decided = desk.decisions().await.remove(0);
        let record = format!("{path}/decisions/{}", decided.id);
        let (_, headers, page) = get(state, &path, Some(&ada)).await;
        // A browser that loads the page is given no tag.
        assert!(!headers.contains_key(header::ETAG), "{headers:?}");
        let worked = format!(
            r#"{PAPER} <span class="state completed">Decided</span> The cycle at the candle close of 2026-12-22 12:00 UTC."#
        );
        assert_eq!(count(&page, &worked), 1, "{page}");
        // ANI-002: the cards say that every step is done, and in short what
        // it came to.
        assert_eq!(steps(&page), stand(["completed"; 7]));
        let at_work = under(&page, "at-work");
        for came in [
            "Bullish 0.70</span>",
            "Neutral 0.40</span>",
            "Open long</span>",
            "Approve</span>",
            "Passed</span>",
            "Paper buy 0.019 BTC</span>",
        ] {
            assert_eq!(count(at_work, came), 1, "{came}: {at_work}");
        }
        // The order that came of it, as an exchange shows one: nobody can
        // send it, or anything like it, from here.
        let ticket = under(&page, "ticket");
        for told in [
            r#"<span class="state filled">Filled</span>"#,
            PAPER,
            r#"<span class="on">Market</span>"#,
            r#"<span class="buy">Buy</span>"#,
            r#"<b class="figure">0.019 BTC</b>"#,
            "<b>52,000.0 USDT</b>",
            "<b>49,000.0 USDT</b>",
            r#"<p class="sent buy ">Buy BTC</p>"#,
            "<dt>Verdict</dt><dd>Approve</dd>",
            "<dt>Risk Guard</dt><dd>Passed</dd>",
            "Filled on paper at 50,026.50075 USDT.",
        ] {
            assert!(ticket.contains(told), "{told}: {ticket}");
        }
        for control in ["<button", "<input", "<form", "<a "] {
            assert!(!ticket.contains(control), "{control}: {ticket}");
        }
        // ANI-001: for a browser without the script, the candles that the
        // cycle was given are drawn, the newest of them, each with its
        // prices in words (ANI-005).
        let (_, drawn) = page.split_once("<noscript>").unwrap();
        let (_, drawn) = drawn.split_once(r#"<svg class="candles""#).unwrap();
        let (drawn, _) = drawn.split_once("</svg>").unwrap();
        assert!(
            drawn.contains(r#"role="img" aria-label="60 candles of 1H. "#),
            "{drawn}"
        );
        assert_eq!(count(drawn, "<g class="), Chart::DRAWN, "{drawn}");
        assert_eq!(count(drawn, "<title>"), Chart::DRAWN, "{drawn}");
        // No style and no color of its own: the styles hold both (THM-004).
        assert!(!drawn.contains("style="), "{drawn}");
        assert!(!drawn.contains("fill="), "{drawn}");
        // The script draws the trade on its chart, with its levels.
        let trade = r#"data-side="long" data-opened=""#;
        assert_eq!(count(&page, trade), 1, "{page}");
        assert!(
            page.contains(r#" data-stop="49000" data-target="52000"></i>"#),
            "{page}"
        );
        // UI-004: the position and the decision tell their mode.
        let held = format!(r#"<p class="hint">{PAPER} Risk at entry "#);
        let records = testutil::records(&page);
        assert_eq!(count(records, &held), 1, "{records}");
        let decisions = opened(state, &path, Tab::Decisions, &ada).await;
        let line = format!(
            r#"<a href="{record}" data-dialog>Open long</a> {PAPER} <span class="state completed">Decided</span>"#
        );
        assert_eq!(count(&decisions, &line), 1, "{decisions}");

        // UI-002: nothing has changed, so the script is answered with
        // nothing. Then the position is closed, and it is given the page.
        let (status, headers, _) = asked_again(state, &path, &ada, "\"-\"").await;
        assert_eq!(status, StatusCode::OK);
        let tag = headers[header::ETAG].to_str().unwrap().to_owned();
        let (status, _, body) = asked_again(state, &path, &ada, &tag).await;
        assert_eq!((status, body.as_str()), (StatusCode::NOT_MODIFIED, ""));
        let closes = format!("{path}/close-position");
        let (status, _, _) = post(state, &closes, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (status, headers, page) = asked_again(state, &path, &ada, &tag).await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(headers[header::ETAG], tag.as_str());
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<b>No open position</b>"), "{page}");
        // The chart marks where it was closed, and its levels are gone.
        assert_eq!(count(&page, " data-closed="), 1, "{page}");
        assert!(!page.contains(" data-stop="), "{page}");
        // The trade tells its mode too.
        let badge = format!(r#"<td data-label="Mode">{PAPER}</td>"#);
        let trades = opened(state, &path, Tab::Trades, &ada).await;
        assert_eq!(count(&trades, &badge), 1, "{trades}");

        // UI-005: the dashboard tells what the trades came to, after fees
        // and funding, with the mode that they were made in.
        let closed = trade::Entity::find().one(db).await.unwrap().unwrap();
        let came_to = net(closed.result.unwrap(), closed.fees, closed.funding);
        let unit = Unit::of(closed.quote_asset.clone(), &closed.pair);
        let places = places_of(closed.quantity * closed.entry_price);
        let made = crate::amounts::Shown::made(came_to, places).of(&unit.to_string());
        assert_ne!(made.tone, "", "{made}");
        let result = |mode: &str| {
            format!(
                r#"<li>{mode} <span class="veiled"><span class="figure {}">{made}</span></span><span class="veil" aria-label="Hidden">••••</span> <span class="measured">1 trade</span></li>"#,
                made.tone
            )
        };
        let (_, _, page) = get(state, "/agents", Some(&ada)).await;
        assert_eq!(
            count(&page, r#"<div class="sheet" data-live-src="/agents">"#),
            1,
            "{page}"
        );
        for region in [
            "unread",
            "markets",
            "warnings",
            "guide",
            "balances",
            "agents",
            "cost",
            "decisions",
        ] {
            let named = format!(r#" data-live="{region}""#);
            assert_eq!(count(&page, &named), 1, "{region}: {page}");
        }
        let line = r#"<tr role="row" data-key=""#;
        assert_eq!(count(&page, line), 1, "{page}");
        assert!(page.contains("USDT</span>"), "{page}");
        assert_eq!(count(&page, &result(PAPER)), 1, "{page}");
        assert!(!page.contains("No closed trade"), "{page}");
        assert_eq!(count(&page, &result(LIVE)), 0, "{page}");
        // What the script counts on from.
        let realized = format!(r#" data-realized="{}""#, came_to.normalize());
        assert_eq!(count(&page, &realized), 1, "{realized}: {page}");

        // A result is of the mode that its trades were made in, whatever
        // mode the agent is in now. Paper and Live are never added up.
        let mut with_real_funds: trade::ActiveModel = closed.clone().into();
        with_real_funds.id = sea_orm::ActiveValue::NotSet;
        with_real_funds.mode = Set(Mode::Live);
        with_real_funds.insert(db).await.unwrap();
        let (_, _, page) = get(state, "/agents", Some(&ada)).await;
        assert_eq!(count(&page, &result(PAPER)), 1, "{page}");
        assert_eq!(count(&page, &result(LIVE)), 1, "{page}");
        assert!(
            page.find(&result(PAPER)) < page.find(&result(LIVE)),
            "{page}"
        );
        assert_eq!(count(&page, line), 1, "{page}");
        // The agent is on paper, and so is what it is worth.
        assert_eq!(count(&page, &realized), 1, "{realized}: {page}");
        assert!(!under(&page, "balances").contains("Live equity"), "{page}");
        let trades = opened(state, &path, Tab::Trades, &ada).await;
        let word = format!(r#"<td data-label="Mode">{LIVE}</td>"#);
        assert_eq!(count(&trades, &word), 1, "{trades}");
        // Nor does the chart of an agent on paper mark a trade that was
        // made with real funds.
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert_eq!(count(&page, "<i data-trade="), 1, "{page}");

        // An agent without a closed trade says so.
        let (grace, _) = signed_up(state, "grace@example.com").await;
        let (_, _, page) = get(state, "/agents", Some(&grace)).await;
        assert!(!page.contains(r#"class="results""#), "{page}");
    }

    /// EXC-003: the editor refuses a pair that Binance does not list on the
    /// market, and says so.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_editor_refuses_a_pair_that_binance_does_not_list() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let team = catalog(db).await;
        keys(&state, &account, &PROVIDERS).await;
        let form = Submitted {
            pair: "NOPEUSDT".to_owned(),
            ..filled(&state, &team)
        };

        fakes.exchange.listed(None);
        let (status, _, page) = post(&state, "/agents", Some(&ada), &fields(&form)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains("Binance lists no pair NOPEUSDT on the Spot market.</p>"),
            "{page}"
        );
        // What was typed is kept.
        assert!(page.contains(r#"value="NOPEUSDT""#), "{page}");
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 0);

        // Binance cannot be asked: the agent is stored, and its cycle finds
        // out.
        fakes.exchange.listing_unreachable();
        let id = created(&state, &ada, &form).await;
        assert_eq!(stored(db, id).await.pair, "NOPEUSDT");
    }

    const SAME_PROVIDER: &str = r#"<input type="checkbox" name="same_provider" value="yes""#;
    const AUTOMATIC_ROLES: &str = r#"<input type="checkbox" name="automatic_roles" value="yes""#;
    const RECORD: &str = r#"<input type="checkbox" name="experience_in_prompts" value="yes""#;
    const LESSONS: &str = r#"<input type="checkbox" name="lessons_in_prompts" value="yes""#;
    const ENTRIES: &str = r#"<input type="checkbox" name="entries_in_prompts" value="yes""#;
    const STOP_LOSSES: &str = r#"<input type="checkbox" name="stop_losses_in_prompts" value="yes""#;
    const TAKE_PROFITS: &str =
        r#"<input type="checkbox" name="take_profits_in_prompts" value="yes""#;
    const ACTIONS: &str = r#"<input type="checkbox" name="actions_in_prompts" value="yes""#;

    /// Whether the page holds the box that `input` begins, and has it
    /// ticked. None if the page holds no such box, or more than one.
    fn ticked(page: &str, input: &str) -> Option<bool> {
        let (unticked, ticked) = (format!("{input}>"), format!("{input} checked>"));
        match (count(page, &unticked), count(page, &ticked)) {
            (1, 0) => Some(false),
            (0, 1) => Some(true),
            _ => None,
        }
    }

    /// TEAM-004, TEAM-005, TEAM-007, TEAM-008: the editor proposes a new
    /// agent its team, says which providers the user holds no key for, and
    /// leaves two choices to the user: one provider in more than one role,
    /// and automatic role assignment.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_editor_proposes_a_team_and_takes_what_the_user_has_keys_for() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let team = catalog(db).await;
        let [gemini, _, _, claude] = &team;
        let other_gpt = model(db, ProviderId::Gpt, "gpt-test-2").await;
        // The operator names a default model for each provider.
        let state = restarted(&state, &with_default_models(testutil::config_text(), &team));
        let selected = |model: &provider_model::Model| {
            format!(
                r#"<option value="{}" selected>{} · Unpriced</option>"#,
                model.id, model.display_name
            )
        };
        let group = |provider: &str, flag: &str| format!(r#"<optgroup label="{provider}{flag}">"#);
        const NO_KEY: &str = " · No valid key";

        // TEAM-004: a new agent is proposed the role map with those models.
        let (status, _, page) = get(&state, "/agents/new", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        for model in &team {
            assert_eq!(count(&page, &selected(model)), 1, "{page}");
        }
        assert_eq!(count(&page, " selected>"), 4, "{page}");
        // A role that holds a model sets out with it: no provider is named
        // apart from it.
        assert_eq!(count(&page, " data-provider="), 0, "{page}");
        // TEAM-005: the user holds no key, and the page says so.
        assert!(
            page.contains("You hold no valid key for Claude, Gemini, GPT and Grok."),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/credentials">API keys page</a>"#),
            "{page}"
        );
        for provider in ["Claude", "Gemini", "GPT", "Grok"] {
            assert_eq!(count(&page, &group(provider, NO_KEY)), 4, "{provider}");
            assert_eq!(count(&page, &group(provider, "")), 0, "{provider}");
        }
        // USE-001: before anything is typed, the page says that a key comes
        // first.
        assert!(
            page.contains("<strong>Store a key of an AI provider first.</strong>"),
            "{page}"
        );
        // TEAM-007, TEAM-008: neither choice is made for the user.
        assert_eq!(ticked(&page, SAME_PROVIDER), Some(false), "{page}");
        assert_eq!(ticked(&page, AUTOMATIC_ROLES), Some(false), "{page}");
        // DXP-007: the roles are told their record unless the user switches
        // that off.
        assert_eq!(ticked(&page, RECORD), Some(true), "{page}");
        assert!(page.contains("reduces independent review"), "{page}");

        // Without a key no role takes a model: nothing is created, and the
        // form comes back with the reason.
        let proposed = filled(&state, &team);
        let sent = fields(&proposed);
        let (status, _, page) = post(&state, "/agents", Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains(
                "You hold no valid Gemini key, so the Market Analyst cannot take a Gemini model. \
                 Store your key on the API keys page, or choose a model of another provider."
            ),
            "{page}"
        );
        assert_eq!(count(&page, &selected(gemini)), 1, "{page}");
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 0);

        // With a key for three providers, the fourth is still marked.
        keys(&state, &account, &PROVIDERS[..3]).await;
        let (_, _, page) = get(&state, "/agents/new", Some(&ada)).await;
        assert!(page.contains("You hold no valid key for Claude."), "{page}");
        assert_eq!(count(&page, &group("Claude", NO_KEY)), 4, "{page}");
        for provider in ["Gemini", "GPT", "Grok"] {
            assert_eq!(count(&page, &group(provider, "")), 4, "{provider}");
        }
        // USE-001: the role of Claude is proposed a model that the user
        // holds a key for, and the page says what follows from that.
        assert!(
            page.contains("You hold a valid key for Gemini, GPT and Grok only"),
            "{page}"
        );
        assert!(
            !page.contains("Store a key of an AI provider first"),
            "{page}"
        );
        assert_eq!(count(&page, &selected(claude)), 0, "{page}");
        assert_eq!(count(&page, &selected(gemini)), 2, "{page}");
        assert_eq!(count(&page, " selected>"), 4, "{page}");
        // TEAM-008: that Gemini then holds two roles stays theirs to choose.
        assert_eq!(ticked(&page, SAME_PROVIDER), Some(false), "{page}");
        let (status, _, page) = post(&state, "/agents", Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains("You hold no valid Claude key, so the Risk Reviewer cannot take"),
            "{page}"
        );

        // TEAM-008: GPT in two roles is refused until the user chooses it.
        let shared = Submitted {
            risk_reviewer: other_gpt.id.to_string(),
            ..proposed.clone()
        };
        let (status, _, page) = post(&state, "/agents", Some(&ada), &fields(&shared)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains(
                "GPT would hold more than one role, which reduces independent review. Tick the \
                 box under Team to choose that, or give each role to another provider."
            ),
            "{page}"
        );
        assert_eq!(ticked(&page, SAME_PROVIDER), Some(false), "{page}");
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 0);
        let chosen = Submitted {
            same_provider: "yes".to_owned(),
            automatic_roles: "yes".to_owned(),
            ..shared
        };
        let id = created(&state, &ada, &chosen).await;
        assert!(stored(db, id).await.automatic_roles);
        assert!(stored(db, id).await.experience_in_prompts);
        assert!(stored(db, id).await.lessons_in_prompts);
        assert!(stored(db, id).await.entries_in_prompts);
        assert!(stored(db, id).await.stop_losses_in_prompts);
        assert!(stored(db, id).await.take_profits_in_prompts);
        assert!(stored(db, id).await.actions_in_prompts);

        // The page of the agent warns of it, and says what is switched on.
        let path = format!("/agents/{id}");
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Record in prompts</dt><dd>On</dd>"),
            "{page}"
        );
        assert!(
            page.contains("<dt>Trades and lessons in prompts</dt><dd>On</dd>"),
            "{page}"
        );
        let page = opened(&state, &path, Tab::Experience, &ada).await;
        let report =
            format!(r#"<a href="/agents/{id}/experience">Provider experience of this agent</a>"#);
        assert!(page.contains(&report), "{page}");
        assert!(
            page.contains(
                r#"<p class="warning" role="note">GPT holds more than one role. This reduces independent review"#
            ),
            "{page}"
        );
        assert!(
            page.contains("Automatic role assignment is on: a recommended team is applied without your confirmation."),
            "{page}"
        );
        // Its editor holds both choices, so that it is saved again as it is.
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, SAME_PROVIDER), Some(true), "{page}");
        assert_eq!(ticked(&page, AUTOMATIC_ROLES), Some(true), "{page}");
        assert_eq!(count(&page, &selected(&other_gpt)), 1, "{page}");
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&chosen)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);

        // With a key for Claude the Risk Reviewer moves to it. Both boxes
        // are sent unticked: four providers hold the roles, and nothing is
        // reassigned automatically.
        keys(&state, &account, &PROVIDERS[3..]).await;
        let (status, _, _) = post(&state, &path, Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.automatic_roles);
        let page = opened(&state, &path, Tab::Experience, &ada).await;
        assert!(!page.contains("holds more than one role"), "{page}");
        assert!(
            page.contains("Automatic role assignment is off: a recommended team is applied only when you confirm it."),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, SAME_PROVIDER), Some(false), "{page}");
        assert_eq!(ticked(&page, AUTOMATIC_ROLES), Some(false), "{page}");
        assert_eq!(ticked(&page, RECORD), Some(true), "{page}");
        assert_eq!(ticked(&page, LESSONS), Some(true), "{page}");
        assert_eq!(ticked(&page, ENTRIES), Some(true), "{page}");
        assert_eq!(count(&page, &selected(claude)), 1, "{page}");
        assert!(!page.contains("No valid key"), "{page}");
        assert!(!page.contains("You hold no valid key"), "{page}");
        assert!(!page.contains("You hold a valid key for"), "{page}");

        // DXP-007: sent without its box, the agent's roles are no longer
        // told their record, and its pages say so.
        let untold = Submitted {
            experience_in_prompts: String::new(),
            ..proposed.clone()
        };
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&untold)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.experience_in_prompts);
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Record in prompts</dt><dd>Off</dd>"),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, RECORD), Some(false), "{page}");
        let (_, _, page) = get(&state, &format!("{path}/prompts"), Some(&ada)).await;
        assert!(
            page.contains("The roles of this agent are not told how the stances of their models"),
            "{page}"
        );
        // The trades and the lessons are told still: that is another box.
        assert!(stored(db, id).await.lessons_in_prompts);
        assert!(
            page.contains("are also told the latest closed trades of this agent"),
            "{page}"
        );

        // TXP-005: sent without its box, the Strategist and the Risk
        // Reviewer are no longer told the trades and the lessons.
        let unlearned = Submitted {
            lessons_in_prompts: String::new(),
            ..proposed.clone()
        };
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&unlearned)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.lessons_in_prompts);
        assert!(stored(db, id).await.experience_in_prompts);
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Trades and lessons in prompts</dt><dd>Off</dd>"),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, LESSONS), Some(false), "{page}");
        assert_eq!(ticked(&page, RECORD), Some(true), "{page}");
        let (_, _, page) = get(&state, &format!("{path}/prompts"), Some(&ada)).await;
        assert!(
            page.contains("are not told the trades of this agent or their lessons"),
            "{page}"
        );
        // The entries are told still: that is another box.
        assert!(stored(db, id).await.entries_in_prompts);
        assert!(
            page.contains("are also told what came of the entries that their models proposed"),
            "{page}"
        );

        // ENX-011: sent without its box, the Strategist and the Risk
        // Reviewer are no longer told what came of their entries.
        let unmeasured = Submitted {
            entries_in_prompts: String::new(),
            ..proposed.clone()
        };
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&unmeasured)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.entries_in_prompts);
        assert!(stored(db, id).await.lessons_in_prompts);
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Entry experience in prompts</dt><dd>Off</dd>"),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, ENTRIES), Some(false), "{page}");
        assert_eq!(ticked(&page, LESSONS), Some(true), "{page}");
        let (_, _, page) = get(&state, &format!("{path}/prompts"), Some(&ada)).await;
        assert!(
            page.contains("are not told what came of the entries of their models"),
            "{page}"
        );
        // The stop-losses are told still: that is another box.
        assert!(stored(db, id).await.stop_losses_in_prompts);
        assert!(
            page.contains(
                "are also told what came of the stop-losses that their models set and approved"
            ),
            "{page}"
        );

        // SLX-010: sent without its box, the Strategist and the Risk
        // Reviewer are no longer told what came of their stop-losses.
        let unmeasured = Submitted {
            stop_losses_in_prompts: String::new(),
            ..proposed.clone()
        };
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&unmeasured)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.stop_losses_in_prompts);
        assert!(stored(db, id).await.entries_in_prompts);
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Stop-loss experience in prompts</dt><dd>Off</dd>"),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, STOP_LOSSES), Some(false), "{page}");
        assert_eq!(ticked(&page, ENTRIES), Some(true), "{page}");
        let (_, _, page) = get(&state, &format!("{path}/prompts"), Some(&ada)).await;
        assert!(
            page.contains("are not told what came of the stop-losses of their models"),
            "{page}"
        );
        // The take-profits are told still: that is another box.
        assert!(stored(db, id).await.take_profits_in_prompts);
        assert!(
            page.contains(
                "are also told what came of the take-profits that their models set and approved"
            ),
            "{page}"
        );

        // TPX-010: sent without its box, the Strategist and the Risk
        // Reviewer are no longer told what came of their take-profits.
        let unmeasured = Submitted {
            take_profits_in_prompts: String::new(),
            ..proposed.clone()
        };
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&unmeasured)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.take_profits_in_prompts);
        assert!(stored(db, id).await.stop_losses_in_prompts);
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Take-profit experience in prompts</dt><dd>Off</dd>"),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, TAKE_PROFITS), Some(false), "{page}");
        assert_eq!(ticked(&page, STOP_LOSSES), Some(true), "{page}");
        let (_, _, page) = get(&state, &format!("{path}/prompts"), Some(&ada)).await;
        assert!(
            page.contains("are not told what came of the take-profits of their models"),
            "{page}"
        );
        // The actions are told still: that is another box.
        assert!(stored(db, id).await.actions_in_prompts);
        assert!(
            page.contains(
                "are also told what came of the actions that their models proposed and reviewed"
            ),
            "{page}"
        );

        // ACX-014: sent without its box, the Strategist and the Risk
        // Reviewer are no longer told what came of their actions.
        let unmeasured = Submitted {
            actions_in_prompts: String::new(),
            ..proposed.clone()
        };
        let (status, _, _) = post(&state, &path, Some(&ada), &fields(&unmeasured)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(!stored(db, id).await.actions_in_prompts);
        assert!(stored(db, id).await.take_profits_in_prompts);
        let page = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            page.contains("<dt>Action experience in prompts</dt><dd>Off</dd>"),
            "{page}"
        );
        let (_, _, page) = get(&state, &format!("{path}/edit"), Some(&ada)).await;
        assert_eq!(ticked(&page, ACTIONS), Some(false), "{page}");
        assert_eq!(ticked(&page, TAKE_PROFITS), Some(true), "{page}");
        let (_, _, page) = get(&state, &format!("{path}/prompts"), Some(&ada)).await;
        assert!(
            page.contains("are not told what came of the actions of their models"),
            "{page}"
        );
    }

    /// TEAM-006, TEAM-007: the page of an agent shows how strong each model
    /// has proved in its role and the team that this recommends, which is
    /// applied when the user confirms it there.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_page_of_an_agent_shows_strengths_and_applies_the_recommended_team() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service_with(&config_with_minimum(4)).await;
        let db = &state.db;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let team = catalog(db).await;
        let [gemini, grok, gpt, claude] = &team;
        keys(&state, &account, &PROVIDERS).await;
        let id = created(&state, &ada, &filled(&state, &team)).await;
        let path = format!("/agents/{id}");
        // What is measured of its team is under a tab of its page.
        let measured = format!("{path}?tab=experience");
        let apply = format!(r#"<form method="post" action="{path}/team">"#);
        let hidden = |role: &str, model: &provider_model::Model| {
            format!(
                r#"<input type="hidden" name="{role}" value="{}">"#,
                model.id
            )
        };
        const UNMEASURED: &str =
            r#"<span class="measured">Not measured yet: 0 of 4 scored decisions.</span>"#;

        // Nothing is measured: the page says how far each role is, and
        // recommends nothing.
        let (status, _, page) = get(&state, &measured, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, UNMEASURED), 4, "{page}");
        assert_eq!(count(&page, &apply), 0, "{page}");
        assert!(!page.contains("Recommended:"), "{page}");
        assert!(
            page.contains("A model is measured once 4 of its decisions in the role are scored."),
            "{page}"
        );
        assert!(page.contains("in your own Paper experience"), "{page}");
        // There is nothing to apply.
        let (status, _, page) = post(&state, &format!("{path}/team"), Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            page.contains(
                "The recommended team is no longer the one that this page showed. Look at it \
                 again before you apply it."
            ),
            "{page}"
        );

        // GPT and Claude are measured as Strategist and as Risk Reviewer,
        // and each is stronger in the other's role.
        measured_exchange(db, &stored(db, id).await, &team).await;
        let (_, _, page) = get(&state, &measured, Some(&ada)).await;
        assert_eq!(count(&page, UNMEASURED), 2, "{page}");
        assert_eq!(
            count(
                &page,
                "Strength 50%, from 4 scored decisions and 0 closed trades."
            ),
            2,
            "{page}"
        );
        assert_eq!(
            count(
                &page,
                r#"<span class="recommended">Recommended: claude-test-1 (test) of Claude, strength 100%.</span>"#
            ),
            1,
            "{page}"
        );
        assert_eq!(
            count(
                &page,
                r#"<span class="recommended">Recommended: gpt-test-1 (test) of GPT, strength 75%.</span>"#
            ),
            1,
            "{page}"
        );
        // TEAM-007: it waits for the user, with what it would move.
        assert_eq!(count(&page, &apply), 1, "{page}");
        let moves = count(testutil::records(&page), r#"<input type="hidden""#);
        assert_eq!(moves, 2, "{page}");
        assert_eq!(count(&page, &hidden("strategist", claude)), 1, "{page}");
        assert_eq!(count(&page, &hidden("risk_reviewer", gpt)), 1, "{page}");
        assert!(
            page.contains("Nothing changes until you apply it."),
            "{page}"
        );
        assert!(
            page.contains(r#"<button type="submit">Apply the recommended team</button>"#),
            "{page}"
        );

        // What is no confirmation of the team that is shown applies nothing:
        // a part of it, another model, and what names no model.
        let (claude_id, gpt_id, grok_id) = (
            claude.id.to_string(),
            gpt.id.to_string(),
            grok.id.to_string(),
        );
        let shown = [
            ("strategist", claude_id.as_str()),
            ("risk_reviewer", gpt_id.as_str()),
        ];
        for sent in [
            &shown[..1],
            &[shown[0], ("risk_reviewer", grok_id.as_str())],
            &[shown[0], ("risk_reviewer", "")],
            &[shown[0], ("risk_reviewer", "+4")],
            &[shown[0], shown[1], ("market_analyst", grok_id.as_str())],
        ] {
            let (status, _, page) = post(&state, &format!("{path}/team"), Some(&ada), sent).await;
            assert_eq!(status, StatusCode::CONFLICT, "{sent:?}");
            assert!(
                page.contains("The recommended team is no longer the one"),
                "{page}"
            );
            // The page shows the recommendation as it is now.
            assert_eq!(count(&page, &apply), 1, "{page}");
        }
        let models = async || {
            let team = agents::team(db, id).await.unwrap();
            let models = team
                .into_iter()
                .map(|(_, model)| model.map(|model| model.id));
            models.collect::<Vec<_>>()
        };
        let as_created: Vec<Option<i64>> = team.iter().map(|model| Some(model.id)).collect();
        assert_eq!(models().await, as_created);

        // What the page showed is applied. A field that names no role is
        // none of it.
        let sent = [shown[0], shown[1], ("csrf", "x")];
        let (status, headers, _) = post(&state, &format!("{path}/team"), Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), format!("{measured}&done=reassigned"));
        assert_eq!(
            models().await,
            [
                Some(gemini.id),
                Some(grok.id),
                Some(claude.id),
                Some(gpt.id)
            ]
        );
        let (_, _, page) = get(&state, location(&headers), Some(&ada)).await;
        assert!(
            page.contains(
                r#"<p class="notice" role="status">The team of Scalper is reassigned as recommended.</p>"#
            ),
            "{page}"
        );
        let history = opened(&state, &path, Tab::Settings, &ada).await;
        assert!(
            history.contains(
                "UTC</time> Team reassigned by you, as recommended: Strategist and Risk Reviewer</li>"
            ),
            "{history}"
        );
        // Each role shows the strength of the model that holds it now, and
        // nothing more is recommended.
        for strength in ["Strength 100%, from 4", "Strength 75%, from 4"] {
            assert_eq!(count(&page, strength), 1, "{page}");
        }
        assert_eq!(count(&page, &apply), 0, "{page}");
        assert!(!page.contains("Recommended:"), "{page}");
        // The same confirmation applies nothing twice.
        let (status, _, _) = post(&state, &format!("{path}/team"), Some(&ada), &shown).await;
        assert_eq!(status, StatusCode::CONFLICT);

        // An archived agent is recommended nothing: it takes no action.
        let second = Submitted {
            name: "Swing".to_owned(),
            ..filled(&state, &team)
        };
        let second = created(&state, &ada, &second).await;
        let second_path = format!("/agents/{second}");
        let (_, _, page) = get(&state, &format!("{second_path}?tab=experience"), Some(&ada)).await;
        assert_eq!(count(&page, "Recommended:"), 2, "{page}");
        let archive = format!("{second_path}/archive");
        let (status, _, _) = post(&state, &archive, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, &format!("{second_path}?tab=experience"), Some(&ada)).await;
        assert!(!page.contains("Recommended:"), "{page}");
        assert!(!page.contains(r#"/team""#), "{page}");
        assert_eq!(count(&page, "Strength 50%, from 4"), 2, "{page}");
        let team_path = format!("{second_path}/team");
        let (status, _, page) = post(&state, &team_path, Some(&ada), &shown).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("This agent is archived."), "{page}");
    }
    const GUIDE: &str = r#"<h2 id="start">Getting started</h2>"#;

    /// What the form of `page` that is sent to `action` holds as the page
    /// shows it, and so what a browser sends of it: every field with its
    /// value, a choice with what is selected, and a box only if it is ticked.
    fn shown_form(page: &str, action: &str) -> Vec<(String, String)> {
        let opening = format!(r#"<form method="post" action="{action}""#);
        assert_eq!(count(page, &opening), 1, "{action} in:\n{page}");
        let (_, rest) = page.split_once(&opening).unwrap();
        let (form, _) = rest.split_once("</form>").unwrap();
        let attribute = |tag: &str, name: &str| -> Option<String> {
            let (_, rest) = tag.split_once(&format!(r#" {name}=""#))?;
            Some(rest.split_once('"')?.0.to_owned())
        };
        let field =
            regex::Regex::new(r"(?s)<input ([^>]*)>|<select ([^>]*)>(.*?)</select>").unwrap();
        let selected = regex::Regex::new(r#"<option value="([^"]*)" selected>"#).unwrap();
        let mut fields = Vec::new();
        for found in field.captures_iter(form) {
            if let Some(input) = found.get(1) {
                let tag = format!(" {}", input.as_str());
                // A field without a name is a help of the page, such as a
                // slider: a browser sends nothing of it.
                let Some(name) = attribute(&tag, "name") else {
                    continue;
                };
                let kind = attribute(&tag, "type").unwrap_or_default();
                let is_box = matches!(kind.as_str(), "checkbox" | "radio");
                if !is_box || tag.contains(" checked") {
                    fields.push((name, attribute(&tag, "value").unwrap_or_default()));
                }
            } else {
                let tag = format!(" {}", &found[2]);
                let name = attribute(&tag, "name").expect("a choice has a name");
                let chosen = selected.captures(&found[3]);
                let chosen = chosen.map_or_else(String::new, |chosen| chosen[1].to_owned());
                fields.push((name, chosen));
            }
        }
        fields
    }

    /// Ticks the box `name` that `page` shows, in `form`.
    fn tick(form: &mut Vec<(String, String)>, page: &str, name: &str) {
        let shown = format!(r#"<input type="checkbox" name="{name}" value=""#);
        assert_eq!(count(page, &shown), 1, "{name} in:\n{page}");
        let (_, rest) = page.split_once(&shown).unwrap();
        let (value, _) = rest.split_once('"').unwrap();
        form.push((name.to_owned(), value.to_owned()));
    }

    /// What the field `name` of `form` holds.
    fn held<'a>(form: &'a [(String, String)], name: &str) -> &'a str {
        let field = form.iter().find(|(field, _)| field == name);
        &field.unwrap_or_else(|| panic!("no field {name}")).1
    }

    /// Types `value` into the field `name` of `form`.
    fn typed(form: &mut [(String, String)], name: &str, value: &str) {
        let field = form.iter_mut().find(|(field, _)| field == name);
        field.unwrap_or_else(|| panic!("no field {name}")).1 = value.to_owned();
    }

    /// Sends `form` to `path`, as a browser does.
    async fn send(
        state: &AppState,
        path: &str,
        token: Option<&str>,
        form: &[(String, String)],
    ) -> (StatusCode, HeaderMap, String) {
        let fields: Vec<(&str, &str)> = form
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        post(state, path, token, &fields).await
    }

    /// USE-001: a new user creates and starts a Paper agent without
    /// documentation.
    ///
    /// The test goes the way as somebody does who knows nothing of the
    /// service. From the home page on, every address is one that the page
    /// before leads to, and every form is sent as its page shows it, with
    /// what the page asks the user to give: an address and a password, the
    /// acceptance of the terms (LEG-004), a key, and the name, the pair and
    /// the capital of the agent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_new_user_creates_and_starts_a_paper_agent_by_what_the_pages_say() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let team = catalog(&state.db).await;
        let [.., claude] = &team;
        // The operator names a default model for each provider.
        let state = restarted(&state, &with_default_models(testutil::config_text(), &team));
        let db = &state.db;

        // The home page leads to the form of an account.
        let (_, _, page) = get(&state, "/", None).await;
        let sign_up = leads(&page, "Create an account");
        let (_, _, page) = get(&state, &sign_up, None).await;
        let mut form = shown_form(&page, &sign_up);
        typed(&mut form, "email", "ada@example.com");
        typed(&mut form, "password", PASSWORD);
        // The form asks for one thing more, which is a box on it: the terms
        // of service and the privacy notice, each a link away (LEG-004).
        let (asked, _) = page.split_once("</main>").unwrap();
        for document in ["Terms of service", "Privacy notice"] {
            let address = leads(asked, document);
            let (status, _, read) = get(&state, &address, None).await;
            assert_eq!(status, StatusCode::OK, "{address}");
            assert!(read.contains(&format!("<h1>{document}</h1>")), "{read}");
        }
        tick(&mut form, &page, "accept");
        let (status, headers, page) = send(&state, &sign_up, None, &form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let ada = testutil::session_token(&headers).unwrap();
        let ada = Some(ada.as_str());

        // The recovery code leads to the Dashboard, and the Dashboard to
        // the first step: a key.
        let dashboard = leads(&page, "I have saved it");
        let (_, _, page) = get(&state, &dashboard, ada).await;
        assert!(page.contains(GUIDE), "{page}");
        let credentials = leads(&page, "Store a key");
        let (_, _, page) = get(&state, &credentials, ada).await;
        assert!(
            page.contains("An agent that trades on paper needs no Binance key"),
            "{page}"
        );
        assert!(
            page.contains("A Claude key is an API key of Anthropic."),
            "{page}"
        );
        assert!(!page.contains("create your first agent"), "{page}");
        let to_claude = format!("{credentials}/claude");
        let way = format!(r#"href="{to_claude}" data-dialog>Store a key"#);
        assert_eq!(count(&page, &way), 1, "{page}");
        let (_, _, page) = get(&state, &to_claude, ada).await;
        let mut form = shown_form(&page, &to_claude);
        typed(&mut form, "api_key", PROVIDER_KEY);
        let (status, headers, page) = send(&state, &to_claude, ada, &form).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let (_, _, page) = get(&state, location(&headers), ada).await;
        assert!(page.contains("Your Claude key is stored."), "{page}");

        // With the key, both pages lead to the second step: an agent.
        let editor = leads(&page, "create your first agent");
        let (_, _, page) = get(&state, &dashboard, ada).await;
        assert!(page.contains("You hold a valid key for Claude."), "{page}");
        assert_eq!(leads(&page, "Create an agent"), editor);

        // The form proposes what the user can use: a Claude model in every
        // role. It says that one provider then holds them all, and that
        // the box for that is theirs to tick (TEAM-008).
        let (_, _, page) = get(&state, &editor, ada).await;
        assert!(
            page.contains("You hold a valid key for Claude only"),
            "{page}"
        );
        assert!(page.contains("tick the box for that under Team"), "{page}");
        let to_agents = "/agents";
        let mut form = shown_form(&page, to_agents);
        for role in Role::ALL {
            assert_eq!(held(&form, role.slug()), claude.id.to_string(), "{role}");
        }
        assert_eq!(ticked(&page, SAME_PROVIDER), Some(false), "{page}");
        typed(&mut form, "name", "First");
        typed(&mut form, "pair", "BTCUSDT");
        typed(&mut form, "allocated_capital", "1000");

        // Sent without the box, the form comes back with what was typed
        // and says again what to do.
        let (status, _, page) = send(&state, to_agents, ada, &form).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{page}");
        assert!(
            page.contains("Claude would hold more than one role"),
            "{page}"
        );
        assert!(page.contains("Tick the box under Team"), "{page}");
        let mut form = shown_form(&page, to_agents);
        assert_eq!(held(&form, "name"), "First");
        assert_eq!(held(&form, "strategist"), claude.id.to_string());
        form.push(("same_provider".to_owned(), "yes".to_owned()));
        let (status, headers, page) = send(&state, to_agents, ada, &form).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");

        // The agent is a draft on paper. Its page says what Start does,
        // and nothing stands in its way.
        let created = location(&headers).to_owned();
        let (_, _, page) = get(&state, &created, ada).await;
        assert!(
            page.contains(
                "First is created: a draft that trades on paper. Start it when it is ready."
            ),
            "{page}"
        );
        assert!(page.contains(PAPER), "{page}");
        assert!(
            page.contains(
                "Start lets the agent decide at the close of every candle of its timeframe. It \
                 trades on paper: no order is sent to Binance."
            ),
            "{page}"
        );
        assert!(!page.contains("Before it can run"), "{page}");
        let of_agent = created.strip_suffix("?done=created").expect(&created);
        let id: i64 = of_agent.strip_prefix("/agents/").unwrap().parse().unwrap();
        // The Dashboard leads to the third step: the start, on that page.
        let (_, _, on_dashboard) = get(&state, &dashboard, ada).await;
        assert_eq!(leads(&on_dashboard, "Open First"), of_agent);

        let start = format!("{of_agent}/start");
        let form = shown_form(&page, &start);
        assert!(form.is_empty(), "{form:?}");
        assert!(
            page.contains(r#"<button type="submit" class="quiet small">Start</button>"#),
            "{page}"
        );
        let (status, headers, page) = send(&state, &start, ada, &form).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let (_, _, page) = get(&state, location(&headers), ada).await;
        assert!(page.contains("First is running."), "{page}");
        assert!(
            page.contains(r#"<span class="state running">Running</span>"#),
            "{page}"
        );
        assert!(page.contains("Next cycle <span data-until="), "{page}");
        assert!(
            page.contains("Waiting for the first cycle at the next candle close."),
            "{page}"
        );

        // It runs on paper: no order was sent to the exchange.
        let agent = stored(db, id).await;
        assert_eq!(
            (agent.state, agent.mode),
            (AgentState::Running, Mode::Paper)
        );
        assert!(fakes.exchange.orders().is_empty());
        // The way is gone: the Dashboard shows the agent, and the
        // API keys page leads to no first agent any more.
        let (_, _, page) = get(&state, &dashboard, ada).await;
        assert!(!page.contains(GUIDE), "{page}");
        assert!(page.contains("<dd>1 of 5</dd>"), "{page}");
        let (_, _, page) = get(&state, &credentials, ada).await;
        assert!(!page.contains("create your first agent"), "{page}");
    }
}
