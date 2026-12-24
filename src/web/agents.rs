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
//! Paper and Live are told apart by a word, a color and a shape wherever an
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
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, prelude::Decimal};
use serde::Deserialize;

use super::{
    costs::{BudgetView, Cell, budgets, cost, cost_alone},
    decisions::{AtWork, Chart, Line},
    experience::{amount, counted},
    minute,
    orders::{OrderRow, PositionView, TradeRow},
    page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    agents::{
        self, Action, Blocker, Changeable, Consent, Refusal, Submitted,
        settings::{LONGEST_NAME, LONGEST_PAIR, written},
        team::{self, Strength},
    },
    catalog::{self, Prices, in_words},
    costs::{
        self, Period, Spend,
        budget::{self, WARN_AT_PERCENT},
    },
    db::entity::{
        agent::{self, Mode, State as AgentState},
        audit_event,
        credential::Service,
        decision, provider_model,
    },
    decisions,
    exchange::MarketType,
    experience::trading::{self, Figures},
    orders::{self, Closing},
    provider::{ProviderId, Role},
    risk,
    scheduler::Timeframe,
};

/// How many events of its history the page of an agent shows.
const HISTORY: u64 = 50;

/// How many of its latest decisions the page of an agent shows.
const LATEST_DECISIONS: u64 = 10;

/// How many of its last closed trades the page of an agent shows.
const LAST_TRADES: u64 = 10;

pub fn routes() -> Router<AppState> {
    let mut routes = Router::new()
        .route("/agents", get(dashboard_page).post(create))
        .route("/agents/new", get(new_page))
        .route("/agents/stop-all", post(stop_all))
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

#[derive(Template)]
#[template(path = "agents.html")]
struct DashboardPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    agents: Vec<Row>,
    archived: Vec<Row>,
    /// How many agents the user has and may have, and how many of them run
    /// and may run (AGT-011).
    in_use: (usize, u32),
    running: (usize, u32),
    /// Whether an agent runs, is paused or is in error: one that "Stop all
    /// agents" stops (AGT-008).
    any_to_stop: bool,
    /// Whether new positions are halted for the whole service (RSK-008).
    halted: bool,
    /// The periods that the AI cost of an agent is shown for.
    periods: [&'static str; 2],
    /// The way to a first agent, while no agent of the account has ever
    /// been started (USE-001).
    guide: Option<Guide>,
}

/// The three steps that lead a new user to an agent that runs on paper
/// (USE-001): a key of an AI provider, an agent, and its start. The
/// dashboard shows them until an agent of the account has been started.
struct Guide {
    /// The providers that the user holds a valid key for, in words. None
    /// while they hold none: an agent decides with the user's own keys
    /// (KEY-001), so a key comes first.
    keys: Option<String>,
    /// The agent to start: the first draft of the account, by its
    /// identifier and its name. None while there is none.
    draft: Option<(i64, String)>,
}

impl Guide {
    /// The step to take now, from 1 to 3: the first that is not done.
    fn next(&self) -> u8 {
        match (&self.keys, &self.draft) {
            (None, _) => 1,
            (Some(_), None) => 2,
            (Some(_), Some(_)) => 3,
        }
    }

    /// Whether `step` is done. The third never is: once an agent has been
    /// started, there is no guide.
    fn done(&self, step: u8) -> bool {
        match step {
            1 => self.keys.is_some(),
            2 => self.draft.is_some(),
            _ => false,
        }
    }

    /// Where `step` stands, as the page marks it and as it says it: in a
    /// word, never by a color alone.
    fn stands(&self, step: u8) -> (&'static str, &'static str) {
        if self.done(step) {
            ("done", "Done")
        } else if step == self.next() {
            ("next", "Next")
        } else {
            ("later", "Then")
        }
    }
}

/// An agent on the dashboard.
struct Row {
    id: i64,
    name: String,
    market: MarketType,
    pair: String,
    timeframe: Timeframe,
    mode: Mode,
    state: AgentState,
    /// What its closed trades came to, in each mode that it closed one in.
    results: Vec<Came>,
    /// What its AI calls cost in each of [`SHOWN`]: an estimate (COST-004,
    /// COST-007).
    cost: Vec<Cell>,
    /// What its state allows.
    actions: Vec<Action>,
}

/// What the closed trades of an agent came to in one mode, after their fees
/// and their funding (UI-005). Paper and Live are never added up (UI-004).
struct Came {
    mode: Mode,
    /// An amount of each asset that the trades are in.
    amounts: Vec<String>,
    /// How many trades they are.
    trades: String,
}

impl Came {
    fn of(mode: Mode, figures: &Figures) -> Self {
        Self {
            mode,
            amounts: figures
                .money
                .iter()
                .map(|money| amount(money.net, &money.unit))
                .collect(),
            trades: counted(figures.trades, "trade"),
        }
    }
}

/// The periods that the dashboard shows the AI cost of an agent for.
const SHOWN: [Period; 2] = [Period::Today, Period::ThirtyDays];

impl Row {
    /// `agent`, whose AI calls cost `spent` in each of [`SHOWN`] and whose
    /// closed trades `came_to` this in each mode.
    fn of(agent: agent::Model, spent: &[Spend; 2], came_to: &[(Mode, Figures)]) -> Self {
        let actions = if agent.archived_at.is_some() {
            Vec::new()
        } else {
            allowed(agent.state)
        };
        Self {
            id: agent.id,
            name: agent.name,
            market: agent.market_type,
            pair: agent.pair,
            timeframe: agent.timeframe,
            mode: agent.mode,
            state: agent.state,
            results: came_to
                .iter()
                .map(|(mode, figures)| Came::of(*mode, figures))
                .collect(),
            cost: spent.iter().map(cost_alone).collect(),
            actions,
        }
    }
}

/// The actions that are taken from `state`.
fn allowed(state: AgentState) -> Vec<Action> {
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
    mode: Mode,
    state: AgentState,
    /// When it was archived, in UTC.
    archived: Option<String>,
    actions: Vec<Action>,
    /// What stands in the way of it running (AGT-005).
    blockers: Vec<String>,
    settings: Vec<(&'static str, String)>,
    team: Vec<Member>,
    /// The roles that the measurements would give to another model, as a
    /// form names them, each with that model (TEAM-006). The form that
    /// applies the recommendation sends them back (TEAM-007).
    moves: Vec<(&'static str, i64)>,
    /// The provider that holds more than one role (TEAM-008).
    shared: Option<Service>,
    /// Whether a recommendation is applied without the user (TEAM-007).
    automatic: bool,
    /// How many scored decisions a model needs in a role to be measured.
    min_scored: u32,
    holds_position: bool,
    /// The position that it holds, with its levels and what it has cost.
    position: Option<PositionView>,
    /// Its orders that rest or are on their way.
    resting: Vec<OrderRow>,
    /// Its last closed trades, the newest first.
    trades: Vec<TradeRow>,
    /// Whether its mode can change as it is now.
    mode_changeable: bool,
    /// Live mode is open to the user (LEG-006). While it is not, the page
    /// says so in place of the way to the switch.
    live_open: bool,
    can_archive: bool,
    /// The latest decisions (DEC-014).
    decisions: Vec<Line>,
    /// The team at work on the latest cycle that asked anybody (UI-005).
    /// None while the agent has run none.
    at_work: Option<AtWork>,
    /// The candles that the team last decided on, as a drawing (ANI-001).
    /// None while the agent has run no cycle, and once the snapshot of the
    /// cycle is no longer kept.
    chart: Option<Chart>,
    /// The candle close that the agent decides at next, in UTC, while it
    /// runs.
    next_close: Option<String>,
    /// What its AI calls cost in each period, under the name of the period:
    /// an estimate (COST-004, COST-007).
    cost: Vec<(&'static str, Cell)>,
    /// Where it stands against its AI budgets (COST-006).
    budgets: Vec<BudgetView>,
    history: Vec<Told>,
    /// Whether new positions are halted for the whole service (RSK-008).
    halted: bool,
}

/// A role of an agent's team, and the model that holds it.
struct Member {
    role: Role,
    model: Option<MemberModel>,
    /// What is measured of the model in the role (TEAM-006).
    measured: String,
    /// The model that the measurements recommend in its place.
    recommended: Option<String>,
}

struct MemberModel {
    name: String,
    provider: Service,
    deprecated: bool,
    removed: bool,
    unpriced: bool,
}

/// A line of the history of an agent.
struct Told {
    /// What tells it from the other lines, so that the page knows a line
    /// that is new (ANI-001).
    id: i64,
    /// When, in UTC.
    at: String,
    what: String,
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
    timeframes: Vec<Choice>,
    risk: Vec<Field>,
    budgets: Vec<Field>,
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

/// A setting that is a number.
struct Field {
    name: &'static str,
    label: &'static str,
    value: String,
    /// What the number may be.
    hint: String,
    required: bool,
}

/// The model of a role, to choose from the catalog (AGT-003, TEAM-003).
struct RoleField {
    role: Role,
    /// The provider that the default team gives the role (TEAM-004).
    suggested: Service,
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
#[template(path = "agent_live.html")]
struct LivePage<'a> {
    account: Option<Account<'a>>,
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

/// The dashboard of `current`, after an action that was carried out
/// (`notice`), one that was not (`error`), or neither.
async fn dashboard(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Result<Response, DbErr> {
    let all = current
        .find::<agent::Entity>()
        .order_by_asc(agent::Column::Id)
        .all(&state.db)
        .await?;
    // USE-001: a draft has never been started, so an account that has only
    // drafts, or no agent, is shown the way to its first agent.
    let never_started = all.iter().all(|agent| agent.state == AgentState::Draft);
    let (archived, agents): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|agent| agent.archived_at.is_some());
    let guide = if never_started {
        let held = team::valid_keys(&state.db, current.user.id).await?;
        let keys: Vec<String> = ProviderId::ALL
            .into_iter()
            .filter(|provider| held.contains(provider))
            .map(|provider| Service::from(provider).to_string())
            .collect();
        Some(Guide {
            keys: (!keys.is_empty()).then(|| in_words(&keys)),
            draft: agents.first().map(|agent| (agent.id, agent.name.clone())),
        })
    } else {
        None
    };
    let running = agents
        .iter()
        .filter(|agent| agent.state == AgentState::Running)
        .count();
    let any_to_stop = agents
        .iter()
        .any(|agent| Action::Stop.from(agent.state).is_some());
    let limits = &state.settings.limits;
    // COST-004: what the calls for each agent cost.
    let listed: Vec<i64> = agents.iter().map(|agent| agent.id).collect();
    let spent = costs::of_agents(&state.db, &listed, SHOWN, Utc::now()).await?;
    let nothing = [Spend::default(); 2];
    // UI-005: what the trades of each agent came to.
    let came_to = trading::of_agents(&state.db, &listed).await?;
    let row = |agent: agent::Model| {
        let spent = spent.get(&agent.id).unwrap_or(&nothing);
        let came_to = came_to.get(&agent.id).map_or(&[][..], Vec::as_slice);
        Row::of(agent, spent, came_to)
    };
    let view = DashboardPage {
        account: Some(current.account()),
        notice,
        error,
        in_use: (agents.len(), limits.agents_per_user.get()),
        running: (running, limits.running_agents_per_user.get()),
        any_to_stop,
        halted: risk::halt::current(&state.db).await?.is_some(),
        periods: SHOWN.map(Period::label),
        guide,
        agents: agents.into_iter().map(&row).collect(),
        // Its page tells what an archived agent cost.
        archived: archived.into_iter().map(&row).collect(),
    };
    Ok(page(status, &view))
}

/// The page of `agent`, after an action that was carried out (`notice`),
/// one that was not (`error`), or neither.
async fn agent_view(
    state: &AppState,
    current: &CurrentUser,
    agent: &agent::Model,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Result<Response, DbErr> {
    let db = &state.db;
    let archived = agent.archived_at.is_some();
    let holds_position = agents::holds_position(db, agent.id).await?;
    let changeable = Changeable::of(agent.state, holds_position);
    let blockers = if archived {
        Vec::new()
    } else {
        agents::blockers(db, &state.settings, agent, Utc::now()).await?
    };
    let prices = catalog::prices_in_force(db, Utc::now()).await?;
    let min_scored = state.settings.team.min_scored_decisions.get();
    let review = team::review(db, &state.settings, agent).await?;
    // An archived agent takes no further action: nothing is recommended.
    let moves = match archived {
        true => Vec::new(),
        false => review.moves(),
    };
    let providers = review
        .members
        .iter()
        .filter_map(|member| Some(member.model.as_ref()?.provider));
    let shared = team::shared_provider(providers).map(Service::from);
    // The model that holds each role now.
    let holders: HashMap<Role, (String, Service)> = review
        .members
        .iter()
        .filter_map(|member| {
            let model = member.model.as_ref()?;
            let holder = (model.display_name.clone(), Service::from(model.provider));
            Some((member.role, holder))
        })
        .collect();
    let team = review
        .members
        .into_iter()
        .map(|member| Member {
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
            model: member.model.map(|model| MemberModel {
                unpriced: !is_priced(&prices, model.id),
                deprecated: model.status == provider_model::Status::Deprecated,
                removed: !model.status.is_usable(),
                provider: Service::from(model.provider),
                name: model.display_name,
            }),
        })
        .collect();
    let history = agents::history(db, agent.id, HISTORY)
        .await?
        .iter()
        .filter_map(told)
        .collect();
    let decided = decisions::timeline(db, agent.id, None, LATEST_DECISIONS).await?;
    // UI-005: the team at work. A cycle that was skipped asked nobody.
    let worked = decided
        .iter()
        .find(|decision| decision.status != decision::Status::Skipped);
    let (at_work, chart) = match worked {
        Some(latest) => {
            let seated = decisions::consulted(db, latest).await?;
            let snapshot = decisions::snapshot_of(db, latest).await?;
            (
                Some(AtWork::of(latest, &seated, &holders)),
                snapshot.as_ref().and_then(Chart::of),
            )
        }
        None => (None, None),
    };
    let open = orders::open_orders(db, agent.id).await?;
    let position = match orders::position(db, agent.id).await? {
        Some(position) => {
            let held = orders::left(db, &position).await?;
            Some(PositionView::of(&position, held, &open))
        }
        None => None,
    };
    let trades = orders::closed_trades(db, agent.id, LAST_TRADES).await?;
    // TXP-004: what was learned from each.
    let reviewed = trades.iter().map(|trade| trade.id);
    let mut lessons = crate::experience::lessons::of_trades(db, reviewed).await?;
    // COST-004, COST-006.
    let now = Utc::now();
    let spent = costs::totals(db, agent.id, now).await?;
    let standing = budget::Standing::read(db, agent, now).await?;
    let view = AgentPage {
        account: Some(current.account()),
        notice,
        error,
        id: agent.id,
        name: &agent.name,
        mode: agent.mode,
        state: agent.state,
        archived: agent.archived_at.map(minute),
        actions: if archived {
            Vec::new()
        } else {
            allowed(agent.state)
        },
        blockers: blockers.iter().map(Blocker::to_string).collect(),
        settings: shown_settings(agent),
        team,
        moves: moves
            .into_iter()
            .map(|(role, model)| (role.slug(), model))
            .collect(),
        shared,
        automatic: agent.automatic_roles,
        min_scored,
        holds_position,
        position,
        resting: open.iter().map(OrderRow::of).collect(),
        trades: trades
            .iter()
            .map(|trade| TradeRow::of(trade, lessons.remove(&trade.id)))
            .collect(),
        mode_changeable: !archived && changeable.market,
        live_open: agents::live_is_open_to(&state.settings, Some(&current.user)),
        can_archive: !archived && agent.state.is_at_rest() && !holds_position,
        decisions: decided.iter().map(Line::of).collect(),
        at_work,
        chart,
        next_close: (agent.state == AgentState::Running && !archived)
            .then(|| minute(agent.timeframe.next_close(now))),
        cost: Period::ALL
            .into_iter()
            .zip(&spent)
            .map(|(period, spent)| (period.label(), cost(spent)))
            .collect(),
        budgets: budgets(&standing),
        history,
        // An archived agent opens nothing anyway.
        halted: !archived && risk::halt::current(db).await?.is_some(),
    };
    Ok(page(status, &view))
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

/// The settings of `agent` as its page lists them (AGT-002).
fn shown_settings(agent: &agent::Model) -> Vec<(&'static str, String)> {
    let percent = |value| format!("{}%", written(value));
    // An amount of money, to the cent.
    let budget = |budget: Option<Decimal>| match budget {
        Some(budget) => format!("${budget:.2}"),
        None => "None".to_owned(),
    };
    vec![
        ("Market", agent.market_type.to_string()),
        ("Pair", agent.pair.clone()),
        ("Timeframe", agent.timeframe.to_string()),
        ("Allocated capital", written(agent.allocated_capital)),
        ("Risk per trade", percent(agent.risk_per_trade_percent)),
        ("Leverage", format!("{}×", agent.leverage)),
        ("Daily loss limit", percent(agent.daily_loss_percent)),
        ("Maximum drawdown", percent(agent.max_drawdown_percent)),
        ("Minimum reward-to-risk", written(agent.min_reward_to_risk)),
        ("Minimum confidence", written(agent.min_confidence)),
        ("Daily AI budget", budget(agent.daily_ai_budget)),
        ("Monthly AI budget", budget(agent.monthly_ai_budget)),
        // DXP-007.
        (
            "Record in prompts",
            if agent.experience_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
        // TXP-005.
        (
            "Trades and lessons in prompts",
            if agent.lessons_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
    ]
}

/// What an event of the audit trail tells about an agent (AGT-004): what
/// happened, and its cause. An event that the page has no words for is left
/// out. Nothing of the event reaches the page but through these words.
fn told(event: &audit_event::Model) -> Option<Told> {
    let details = event.details.as_ref();
    let detail = |name: &str| details.and_then(|details| details.get(name));
    let cause = detail("cause").and_then(|cause| cause.as_str());
    let service = detail("service")
        .and_then(|service| service.as_str())
        .and_then(Service::named);
    // Why the service changed the state of the agent, or that the user did.
    let why = match (cause, service) {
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
        (Some("daily_loss_limit"), _) => {
            let until = detail("until")
                .and_then(|until| until.as_str())
                .and_then(|until| DateTime::parse_from_rfc3339(until).ok())
                .map(|until| agents::midnight(until.to_utc()));
            match until {
                Some(until) => format!(": it reached its daily loss limit. Paused until {until}"),
                None => ": it reached its daily loss limit".to_owned(),
            }
        }
        (Some("max_drawdown"), _) => {
            ": it reached its maximum drawdown. It runs again only when you start it".to_owned()
        }
        (Some("next_utc_day"), _) => {
            ": the day in which it reached its daily loss limit has passed".to_owned()
        }
        // COST-006.
        (Some("ai_budget"), _) => {
            let budget = detail("budget")
                .and_then(|budget| budget.as_str())
                .and_then(budget::Kind::named);
            let budget = match budget {
                Some(kind) => format!("its {kind} AI budget"),
                None => "an AI budget".to_owned(),
            };
            format!(": it used up {budget}. It runs again when you resume it")
        }
        // ADM-001.
        (Some("account_suspended"), _) => {
            ": your account was suspended. It runs again when you resume it".to_owned()
        }
        // EXC-006.
        (Some("hedge_mode"), _) => {
            ": your Binance Futures account is in hedge mode, not in one-way mode".to_owned()
        }
        // EXC-007.
        (Some("reconciliation"), _) => {
            ": its records differed from Binance, by something that Ecnanib did not do".to_owned()
        }
        _ => String::new(),
    };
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
        "agent_team_reassigned" if cause == Some("automatic") => {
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
        "agent_error" if cause == Some("unprotected_position") => {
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
/// and the default team (TEAM-004), with a model that the user holds a key
/// for in each role where they hold none for the one of the default team
/// (USE-001).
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
    if form.is_none() {
        let stand_ins = team::within_reach(db, &state.settings, &proposed, &keys).await?;
        for (role, model) in stand_ins {
            *new.model_mut(role) = model.to_string();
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
        .map(|proposed| {
            let chosen = form.model(proposed.role);
            role_field(proposed, chosen, &models, &prices, &keys)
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
            choice(
                market.slug().to_owned(),
                market.to_string(),
                &form.market_type,
            )
        })
        .collect();
    let timeframes = Timeframe::ALL
        .into_iter()
        .map(|timeframe| {
            choice(
                timeframe.to_string(),
                timeframe.to_string(),
                &form.timeframe,
            )
        })
        .collect();

    let limits = &state.settings.risk;
    let field = |name, label, value: &str, hint: String, required| Field {
        name,
        label,
        value: value.to_owned(),
        hint,
        required,
    };
    let risk = vec![
        field(
            "risk_per_trade_percent",
            "Risk per trade, %",
            &form.risk_per_trade_percent,
            format!(
                "The share of the allocated capital that is lost if the stop-loss is hit. Above \
                 0, at most {}.",
                limits.risk_per_trade_percent.max
            ),
            true,
        ),
        field(
            "leverage",
            "Leverage",
            &form.leverage,
            format!(
                "On Futures. A whole number from 1 to {}.",
                limits.leverage.max
            ),
            true,
        ),
        field(
            "daily_loss_percent",
            "Daily loss limit, %",
            &form.daily_loss_percent,
            format!("Above 0, at most {}.", limits.daily_loss_percent.max),
            true,
        ),
        field(
            "max_drawdown_percent",
            "Maximum drawdown, %",
            &form.max_drawdown_percent,
            format!("Above 0, at most {}.", limits.max_drawdown_percent.max),
            true,
        ),
        field(
            "min_reward_to_risk",
            "Minimum reward-to-risk ratio",
            &form.min_reward_to_risk,
            format!("At least {}.", limits.min_reward_to_risk.min),
            true,
        ),
        field(
            "min_confidence",
            "Minimum confidence",
            &form.min_confidence,
            format!(
                "How sure the Strategist must be to act. From {} to 1.",
                limits.min_confidence.min
            ),
            true,
        ),
    ];
    // COST-006.
    let budget = |period: &str| {
        format!(
            "In US dollars, for the estimated cost of the agent's AI calls in a UTC {period}. \
             You are told at {WARN_AT_PERCENT}% of it, and at 100% the agent is paused. Leave it \
             empty for no budget."
        )
    };
    let budgets = vec![
        field(
            "daily_ai_budget",
            "Daily AI budget, $",
            &form.daily_ai_budget,
            budget("day"),
            false,
        ),
        field(
            "monthly_ai_budget",
            "Monthly AI budget, $",
            &form.monthly_ai_budget,
            budget("calendar month"),
            false,
        ),
    ];

    let view = EditorPage {
        account: Some(current.account()),
        error,
        editing: editing.map(|agent| (agent.id, agent.name.as_str())),
        mode,
        form,
        changeable,
        markets,
        timeframes,
        risk,
        budgets,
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
/// lists (CAT-007). A model without a price is flagged as unpriced, and a
/// deprecated one as deprecated (CAT-005). A provider that is not among
/// `keys` is flagged: the user holds no valid key for it (TEAM-005).
/// `proposed` is what the default team gives the role (TEAM-004).
fn role_field(
    proposed: &team::Proposed,
    chosen: &str,
    models: &[provider_model::Model],
    prices: &HashMap<i64, Prices>,
    keys: &HashSet<ProviderId>,
) -> RoleField {
    let role = proposed.role;
    let chosen = chosen.trim();
    let providers = ProviderId::ALL
        .into_iter()
        .map(|provider| ProviderChoices {
            provider: Service::from(provider),
            has_key: keys.contains(&provider),
            models: models
                .iter()
                .filter(|model| model.provider == provider && model.status.is_usable())
                .map(|model| {
                    let mut label = model.display_name.clone();
                    if model.status == provider_model::Status::Deprecated {
                        label.push_str(" · Deprecated");
                    }
                    if !is_priced(prices, model.id) {
                        label.push_str(" · Unpriced");
                    }
                    let value = model.id.to_string();
                    Choice {
                        selected: value == chosen,
                        value,
                        label,
                    }
                })
                .collect(),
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
    let view = LivePage {
        account: Some(current.account()),
        error,
        id: agent.id,
        name: &agent.name,
        market: agent.market_type,
        pair: &agent.pair,
        capital: written(agent.allocated_capital),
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
/// (`Ok` holds the word for it) or with why it was not.
async fn outcome(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
    acted: Result<(i64, &'static str), agents::Error>,
) -> Response {
    match acted.map_err(refused) {
        Ok((id, word)) => done(id, word),
        Err(Ok((status, refusal))) => {
            let error = Some(said_on_its_page(&refusal));
            match owned(state, current, id).await {
                Ok(Some(agent)) => {
                    or_failed(agent_view(state, current, &agent, status, None, error).await)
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
) -> Response {
    let found = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let notice = done.with_agent(&agent.name);
        agent_view(&state, &current, &agent, StatusCode::OK, notice, None).await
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
                    or_failed(agent_view(&state, &current, &agent, status, None, error).await)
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
    outcome(&state, &current, id, acted).await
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
             Credentials page, or close the position on Binance yourself."
                .to_owned(),
        ),
        Err(error) => {
            let (user, agent) = (current.user.id, id);
            tracing::error!(user, agent, %error, "closing a position failed");
            (StatusCode::SERVICE_UNAVAILABLE, NOT_CLOSED_NOW.to_owned())
        }
    };
    match owned(&state, &current, id).await {
        Ok(Some(agent)) => {
            or_failed(agent_view(&state, &current, &agent, status, None, Some(error)).await)
        }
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
    outcome(&state, &current, id, applied).await
}

async fn duplicate(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let copied = agents::duplicate(&state, &current.user, id, Utc::now()).await;
    // To the page of the copy.
    let copied = copied.map(|copy| (copy.id, "copied"));
    outcome(&state, &current, id, copied).await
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
        Err(error) => outcome(&state, &current, id, Err(error)).await,
    }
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
) -> Response {
    let found = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        live_view(&state, &current, &agent, StatusCode::OK, None).await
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
                    or_failed(live_view(&state, &current, &agent, status, error).await)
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
    outcome(&state, &current, id, paper).await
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
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";

    const PAPER: &str = r#"<span class="mode paper">Paper</span>"#;
    const LIVE: &str = r#"<span class="mode live">Live</span>"#;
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

    /// A form as a browser sends it: a box that is not ticked sends nothing.
    fn fields(form: &Submitted) -> Vec<(&'static str, &str)> {
        let boxes = [
            ("same_provider", &form.same_provider),
            ("automatic_roles", &form.automatic_roles),
            ("experience_in_prompts", &form.experience_in_prompts),
            ("lessons_in_prompts", &form.lessons_in_prompts),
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
        assert!(page.contains("<p>You have no agent yet.</p>"), "{page}");
        assert!(page.contains("<dd>0 of 10</dd>"), "{page}");
        assert!(page.contains("<dd>0 of 5</dd>"), "{page}");
        assert!(
            page.contains(r#"href="/agents/new">New agent</a>"#),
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
        assert!(page.contains("<h1>Dashboard</h1>"), "{page}");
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
        let link = format!(r#"<a href="/agents/{first}">Scalper</a>"#);
        assert_eq!(count(&page, &link), 1, "{page}");
        // A name is text, whatever it holds.
        let link = format!(r#"<a href="/agents/{second}">Swing &#60;trader&#62;</a>"#);
        assert_eq!(count(&page, &link), 1, "{page}");
        assert!(!page.contains("<trader>"), "{page}");
        // UI-004: the mode is told by its word, and by its look.
        assert_eq!(count(&page, PAPER), 2, "{page}");
        assert_eq!(count(&page, r#"<span class="state draft">Draft</span>"#), 1);
        assert_eq!(
            count(&page, r#"<span class="state running">Running</span>"#),
            1
        );
        // A cell names its column: on a narrow screen a row is a card,
        // and the heads of the columns are not shown (UI-001).
        for told in [
            r#"<td role="cell" data-label="Market">Spot</td>"#,
            r#"<td role="cell" data-label="Market">Futures</td>"#,
            ">BTCUSDT</td>",
            ">ETHUSDT</td>",
            r#"<td role="cell" data-label="Timeframe">1H</td>"#,
            r#"<td role="cell" data-label="Timeframe">4H</td>"#,
        ] {
            assert_eq!(count(&page, told), 1, "{told}");
        }
        // What the state of each allows, and nothing else.
        let action = |id: i64, action: &str| format!(r#"action="/agents/{id}/{action}""#);
        for (id, offered) in [(first, ["start"].as_slice()), (second, &["pause", "stop"])] {
            for name in ["start", "pause", "resume", "stop"] {
                let times = usize::from(offered.contains(&name));
                assert_eq!(count(&page, &action(id, name)), times, "{id} {name}");
            }
        }
        // AGT-008: one action stops them all.
        assert_eq!(count(&page, r#"action="/agents/stop-all""#), 1, "{page}");

        // Another user has none of them.
        let (_, _, page) = get(&state, "/agents", Some(&grace)).await;
        assert!(page.contains("<p>You have no agent yet.</p>"), "{page}");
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
        assert_eq!(count(&page, &format!(r#"href="/agents/{first}""#)), 1);
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 2);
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
        assert_eq!(count(&page, &option(&team[2], "")), 4, "{page}");
        for unpriced in [&team[0], &team[1], &team[3]] {
            assert_eq!(count(&page, &option(unpriced, " · Unpriced")), 4, "{page}");
        }
        assert_eq!(count(&page, &option(&deprecated, " · Deprecated")), 4);
        assert!(!page.contains("gpt-test-0"), "{page}");
        for provider in ["Claude", "Gemini", "GPT", "Grok"] {
            let group = format!(r#"<optgroup label="{provider}">"#);
            assert_eq!(count(&page, &group), 4, "{provider}");
        }
        // The template names no default model, so no model is chosen for
        // the user: only the market and the timeframe have a value to start
        // from.
        assert_eq!(count(&page, " selected>"), 2, "{page}");
        assert!(page.contains(r#"<option value="spot" selected>Spot</option>"#));
        assert!(page.contains(r#"<option value="1H" selected>1H</option>"#));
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
            ("daily_ai_budget", ""),
        ] {
            let field =
                format!(r#"name="{name}" type="text" inputmode="decimal" value="{default}""#);
            assert_eq!(count(&page, &field), 1, "{name}");
        }
        assert!(page.contains("Above 0, at most 5."), "{page}");
        assert!(page.contains("A whole number from 1 to 10."), "{page}");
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
        assert!(
            page.contains(r#"<option value="1D" selected>1D</option>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"name="monthly_ai_budget" type="text" inputmode="decimal" value="40""#)
        );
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
        assert!(page.contains("<dd>2500.5</dd>"), "{page}");
        assert!(page.contains("<dd>$40.00</dd>"), "{page}");
        // CAT-005: a model without a price is flagged where it is shown.
        assert_eq!(
            count(&page, r#"<span class="state unpriced">Unpriced</span>"#),
            3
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
                format!("<li>No {provider} key is stored. Add one on the Credentials page.</li>");
            assert_eq!(count(&page, &missing), 1, "{page}");
        }
        // USE-001: under them, the way to where each is mended. Nothing
        // says what a start does while one cannot be made.
        assert_eq!(leads(&page, "Credentials page"), "/credentials");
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
        assert!(page.contains("UTC</time> Started by you</li>"), "{page}");
        assert!(page.contains("UTC</time> Created</li>"), "{page}");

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
        assert_eq!(count(&page, " disabled>"), 2, "{page}");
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
        assert!(page.contains("<dd>3×</dd>"), "{page}");
        assert!(page.contains("UTC</time> Settings saved</li>"), "{page}");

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
        }
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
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
        assert!(page.contains("UTC</time> Created as a copy</li>"), "{page}");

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
        assert!(page.contains("UTC</time> Archived</li>"), "{page}");
        for gone in ["start", "edit", "archive", "live", "paper"] {
            assert_eq!(count(&page, &format!(r#""{path}/{gone}""#)), 0, "{gone}");
        }
        assert_eq!(count(&page, &format!(r#"action="{path}/duplicate""#)), 1);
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

        // The page of the agent leads to the switch.
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(
            count(&page, &format!(r#"href="{live}">Switch to Live</a>"#)),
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
        assert!(
            page.contains(
                "on the Spot market with real funds, up to its allocated capital of 1000."
            )
        );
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
        // UI-004: Live does not look like Paper.
        assert_eq!(count(&page, LIVE), 2, "{page}");
        assert_eq!(count(&page, PAPER), 0, "{page}");
        assert!(page.contains("UTC</time> Switched to Live</li>"), "{page}");
        // It does not run without a Binance key (AGT-005).
        assert!(page.contains("<li>No Binance key is stored."), "{page}");
        let (_, _, page) = get(&state, "/agents", Some(&ada)).await;
        assert_eq!(count(&page, LIVE), 1, "{page}");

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
        assert_eq!(location(&headers), format!("{path}?done=paper"));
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

        // The page of the agent: no way to Live, and why.
        let (status, _, page) = get(&state, &path, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, "Switch to Live"), 0, "{page}");
        let hint = format!(r#"<p class="hint">{NOT_OPEN}</p>"#);
        assert_eq!(count(&page, &hint), 1, "{page}");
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
            count(&page, &format!(r#"href="{live}">Switch to Live</a>"#)),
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
            count(&page, &format!(r#"href="{live}">Switch to Live</a>"#)),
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

        const BUTTON: &str = r#"<button type="submit" class="destructive">Close position</button>"#;
        const NO_POSITION: &str = "<p>The agent holds no position.</p>";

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
        let form = format!(r#"<form method="post" action="{closes}">"#);
        assert_eq!(count(&page, &form), 1, "{page}");
        assert!(page.contains("<h3>Orders that rest</h3>"), "{page}");
        assert!(!page.contains("<h3>Last trades</h3>"), "{page}");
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
        assert_eq!(count(&page, BUTTON), 0, "{page}");
        assert!(!page.contains("<h3>Orders that rest</h3>"), "{page}");
        assert_eq!(stored(&state.db, id).await.state, AgentState::Running);
        // The trade, with what closed it, leads to the decision that opened
        // it. The price fell by the slippage on the way in and on the way
        // out: 0.019 at 50026.50075, and out at 49976.49925.
        let decided = desk.decisions().await.remove(0);
        let opened_by = format!(r#"<a href="{path}/decisions/{}"><time>"#, decided.id);
        for told in [
            "<h3>Last trades</h3>",
            opened_by.as_str(),
            "<td>Long</td>",
            r#"<td class="number">0.019</td>"#,
            r#"<td class="number">50026.50075</td>"#,
            r#"<td class="number">49976.49925</td>"#,
            r#"<td class="number">-0.9500285</td>"#,
            "<td>None</td>",
            "<td>Closed by you</td>",
            "UTC</time> Position closed by you</li>",
        ] {
            assert!(page.contains(told), "{told}: {page}");
        }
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
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert!(
            page.contains(
                r#"<td colspan="11"><strong>Lesson</strong> The &#60;stop&#62; was too tight.</td>"#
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
        use sea_orm::{ActiveModelTrait, Set};

        use crate::{
            db::entity::{decision, trade},
            decisions::tests::{close, desk_for, running},
            experience::trading::{Unit, net},
        };

        const ANSWERED: &str = r#"<span class="state completed">Answered</span>"#;

        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (ada, user) = signed_up(&state, "ada@example.com").await;
        let desk = desk_for(state, fakes, user).await;
        let state = &desk.state;
        let db = &state.db;
        let id = desk.ready.agent.id;
        let path = format!("/agents/{id}");

        // UI-002: the page says where it is asked for again, and names
        // each part that is kept current once.
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        let source = format!(r#"<div class="sheet wide" data-live-src="{path}">"#);
        assert_eq!(count(&page, &source), 1, "{page}");
        for region in [
            "unread",
            "status",
            "at-work",
            "chart",
            "position",
            "settings",
            "team",
            "mode",
            "decisions",
            "cost",
            "history",
            "archive",
        ] {
            let named = format!(r#" data-live="{region}""#);
            assert_eq!(count(&page, &named), 1, "{region}: {page}");
        }
        // UI-005: the team has not worked yet. The agent runs, so the page
        // tells when it decides next.
        let at_work = &page[page.find(r#"<h2 id="at-work">Team at work</h2>"#).unwrap()..];
        let at_work = &at_work[..at_work.find("</section>").unwrap()];
        assert!(
            at_work.contains("The team has not worked yet."),
            "{at_work}"
        );
        assert!(
            at_work.contains("The next candle closes at 20"),
            "{at_work}"
        );
        assert!(!at_work.contains(r#"<ol class="team""#), "{at_work}");
        // ANI-001: nor are there candles to draw yet.
        assert!(page.contains("There are no candles yet."), "{page}");
        assert!(!page.contains("<svg"), "{page}");

        // A cycle is under way: the two analysts are at work, and the other
        // two wait for them. Each role names the model that holds it.
        let begun = running(&desk, close()).await;
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        let record = format!("{path}/decisions/{}", begun.id);
        let deciding = format!(
            r#"{PAPER} <span class="state running">Deciding</span> The team is deciding at the candle close of <a href="{record}">"#
        );
        assert_eq!(count(&page, &deciding), 1, "{page}");
        assert_eq!(
            count(&page, r#"<span class="state running">Working</span>"#),
            2,
            "{page}"
        );
        assert_eq!(
            count(&page, r#"<span class="state waiting">Waiting</span>"#),
            2,
            "{page}"
        );
        // ANI-002: each role is a card of the team, in the steps of a
        // cycle (DEC-006): the two analysts together, then the Strategist,
        // then the Risk Reviewer. A card says how far its role is, which is
        // what highlights the one at work.
        let at_work = &page[page.find(r#"<h2 id="at-work">Team at work</h2>"#).unwrap()..];
        let at_work = &at_work[..at_work.find("</section>").unwrap()];
        assert_eq!(count(at_work, r#"<ol class="team""#), 1, "{at_work}");
        let steps: Vec<&str> = at_work.split("<li>").skip(1).collect();
        let cards = |step: &str| -> Vec<String> {
            let seats = step.split(r#"<div class="seat" "#).skip(1);
            seats
                .map(|seat| seat[..seat.find('>').unwrap()].to_owned())
                .collect()
        };
        assert_eq!(steps.len(), 3, "{at_work}");
        assert_eq!(
            cards(steps[0]),
            [
                r#"data-key="market_analyst" data-state="running""#,
                r#"data-key="sentiment_news_analyst" data-state="running""#,
            ]
        );
        assert_eq!(
            cards(steps[1]),
            [r#"data-key="strategist" data-state="waiting""#]
        );
        assert_eq!(
            cards(steps[2]),
            [r#"data-key="risk_reviewer" data-state="waiting""#]
        );
        for role in [
            "Market Analyst",
            "Sentiment &#38; News Analyst",
            "Strategist",
            "Risk Reviewer",
        ] {
            let named = format!("<h3>{role}</h3>");
            assert_eq!(count(at_work, &named), 1, "{named}: {at_work}");
        }
        // Each names its provider and the model that holds it.
        for model in &desk.ready.team {
            let provider = Service::from(model.provider);
            let held = format!(
                r#"<p class="holder"><span class="provider">{provider}</span> {}</p>"#,
                model.display_name
            );
            assert_eq!(count(at_work, &held), 1, "{held}: {at_work}");
        }
        // ANI-003: what a role has still to come to has its place, and its
        // state says in a word that nothing is there yet (ANI-005).
        let awaited = r#"<p class="came"><span class="pending" aria-hidden="true"></span><span class="unseen">Nothing yet</span></p>"#;
        assert_eq!(count(at_work, awaited), 4, "{at_work}");
        // A cycle that has no snapshot has no candles to draw, and the page
        // says so.
        assert!(page.contains("are not kept"), "{page}");
        assert!(!page.contains("<svg"), "{page}");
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
            r#"{PAPER} <span class="state completed">Decided</span> The team last worked at the candle close of <a href="{record}">"#
        );
        assert_eq!(count(&page, &worked), 1, "{page}");
        assert!(page.contains("<strong>Open long.</strong>"), "{page}");
        assert_eq!(count(&page, ANSWERED), 4, "{page}");
        for said in [
            r#"<p class="came"><span class="fact"><small>Stance</small> Bullish&nbsp;·</span> <span class="fact"><small>Confidence</small> 0.7</span></p>"#,
            r#"<p class="came"><span class="fact"><small>Stance</small> Neutral&nbsp;·</span> <span class="fact"><small>Confidence</small> 0.4</span></p>"#,
            r#"<span class="fact"><small>Proposal</small> Open a long position"#,
            r#"<span class="fact"><small>Verdict</small> Approve"#,
        ] {
            assert_eq!(count(&page, said), 1, "{said}: {page}");
        }
        // ANI-002: the cards say that every role has finished, and nothing
        // holds a place any more.
        assert_eq!(count(&page, r#" data-state="completed">"#), 4, "{page}");
        assert!(!page.contains(r#"class="pending""#), "{page}");
        // ANI-001: the candles that the cycle was given are drawn, the
        // newest of them, each told from the others by when it opened. The
        // drawing is told in figures too, and leads to the candles as a
        // table (ANI-005).
        let chart = &page[page.find(r#"<h2 id="chart">Candles</h2>"#).unwrap()..];
        let chart = &chart[..chart.find("</section>").unwrap()];
        assert_eq!(count(chart, "<svg "), 1, "{chart}");
        assert_eq!(
            count(chart, "role=\"img\" aria-label=\"60 candles of 1H. "),
            1
        );
        assert_eq!(count(chart, r#"<g class="candle "#), Chart::DRAWN);
        let keys: HashSet<&str> = chart
            .split(r#"" data-key=""#)
            .skip(1)
            .map(|rest| &rest[..rest.find('"').unwrap()])
            .collect();
        assert_eq!(keys.len(), Chart::DRAWN, "{chart}");
        assert!(chart.contains("<dt>Last close</dt>"), "{chart}");
        assert!(
            chart.contains(&format!(r#"<a href="{record}#snapshot">"#)),
            "{chart}"
        );
        // No style and no color of its own: the styles hold both (THM-004).
        assert!(!chart.contains("style="), "{chart}");
        assert!(!chart.contains("fill="), "{chart}");
        // UI-004: the position and the decision tell their mode.
        let held = format!(r#"<h2 id="position">Position {PAPER}</h2>"#);
        assert!(page.contains(&held), "{page}");
        let line = format!(
            r#"<tr data-mode="paper" data-key="{}">
                <th scope="row"><a href="{record}"><time>"#,
            decided.id
        );
        assert_eq!(count(&page, &line), 1, "{page}");
        let badge = format!("<td>{PAPER}</td>");
        assert_eq!(count(&page, &badge), 1, "{page}");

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
        assert!(
            page.contains(r#"<h2 id="position">Position</h2>"#),
            "{page}"
        );
        // The trade tells its mode too: the line of the decision, and now
        // that of the trade.
        assert_eq!(
            count(&page, r#"<tr data-mode="paper" data-key=""#),
            2,
            "{page}"
        );
        assert_eq!(count(&page, &badge), 2, "{page}");

        // UI-005: the dashboard tells what the trades came to, after fees
        // and funding, with the mode that they were made in.
        let closed = trade::Entity::find().one(db).await.unwrap().unwrap();
        let came_to = net(closed.result.unwrap(), closed.fees, closed.funding);
        let unit = Unit::of(closed.quote_asset.clone(), &closed.pair);
        let result = |mode: &str| {
            format!(
                r#"<li>{mode} <span class="figure">{}</span><span class="measured">1 trade</span></li>"#,
                amount(came_to, &unit)
            )
        };
        let (_, _, page) = get(state, "/agents", Some(&ada)).await;
        assert_eq!(
            count(&page, r#"<div class="sheet wide" data-live-src="/agents">"#),
            1,
            "{page}"
        );
        assert_eq!(count(&page, r#"<div data-live="agents">"#), 1, "{page}");
        assert_eq!(
            count(&page, r#"<tr role="row" data-mode="paper" data-key=""#),
            1,
            "{page}"
        );
        assert!(page.contains("USDT</span>"), "{page}");
        assert_eq!(count(&page, &result(PAPER)), 1, "{page}");
        assert!(!page.contains("No closed trade"), "{page}");
        assert!(!page.contains(LIVE), "{page}");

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
        assert_eq!(
            count(&page, r#"<tr role="row" data-mode="paper" data-key=""#),
            1,
            "{page}"
        );
        let (_, _, page) = get(state, &path, Some(&ada)).await;
        assert_eq!(
            count(&page, r#"<tr data-mode="live" data-key=""#),
            1,
            "{page}"
        );
        assert_eq!(count(&page, &format!("<td>{LIVE}</td>")), 1, "{page}");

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
        assert_eq!(count(&page, " selected>"), 6, "{page}");
        // TEAM-005: the user holds no key, and the page says so.
        assert!(
            page.contains("You hold no valid key for Claude, Gemini, GPT and Grok."),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/credentials">Credentials page</a>"#),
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
        assert!(page.contains("This reduces independent review"), "{page}");

        // Without a key no role takes a model: nothing is created, and the
        // form comes back with the reason.
        let proposed = filled(&state, &team);
        let sent = fields(&proposed);
        let (status, _, page) = post(&state, "/agents", Some(&ada), &sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains(
                "You hold no valid Gemini key, so the Market Analyst cannot take a Gemini model. \
                 Store your key on the Credentials page, or choose a model of another provider."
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
        assert_eq!(count(&page, " selected>"), 6, "{page}");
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

        // The page of the agent warns of it, and says what is switched on.
        let path = format!("/agents/{id}");
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
        assert!(
            page.contains("<dt>Record in prompts</dt>\n          <dd>On</dd>"),
            "{page}"
        );
        assert!(
            page.contains("<dt>Trades and lessons in prompts</dt>\n          <dd>On</dd>"),
            "{page}"
        );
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
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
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
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
        assert!(
            page.contains("<dt>Record in prompts</dt>\n          <dd>Off</dd>"),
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
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
        assert!(
            page.contains("<dt>Trades and lessons in prompts</dt>\n          <dd>Off</dd>"),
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
        let (status, _, page) = get(&state, &path, Some(&ada)).await;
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
        let (_, _, page) = get(&state, &path, Some(&ada)).await;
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
        assert_eq!(count(&page, r#"<input type="hidden""#), 2, "{page}");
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
        assert_eq!(location(&headers), format!("{path}?done=reassigned"));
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
        assert!(
            page.contains(
                "UTC</time> Team reassigned by you, as recommended: Strategist and Risk Reviewer</li>"
            ),
            "{page}"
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
        let (_, _, page) = get(&state, &second_path, Some(&ada)).await;
        assert_eq!(count(&page, "Recommended:"), 2, "{page}");
        let archive = format!("{second_path}/archive");
        let (status, _, _) = post(&state, &archive, Some(&ada), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, &second_path, Some(&ada)).await;
        assert!(!page.contains("Recommended:"), "{page}");
        assert!(!page.contains(r#"/team""#), "{page}");
        assert_eq!(count(&page, "Strength 50%, from 4"), 2, "{page}");
        let team_path = format!("{second_path}/team");
        let (status, _, page) = post(&state, &team_path, Some(&ada), &shown).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("This agent is archived."), "{page}");
    }
    const GUIDE: &str = r#"<h2 id="start">Getting started</h2>"#;

    /// Where the link of `page` that says `text` leads. A page holds one.
    fn leads(page: &str, text: &str) -> String {
        let link = format!(
            r#"<a (?:class="[^"]*" )?href="([^"]+)">{}</a>"#,
            regex::escape(text)
        );
        let link = regex::Regex::new(&link).unwrap();
        let found: Vec<&str> = link
            .captures_iter(page)
            .map(|found| found.get(1).unwrap().as_str())
            .collect();
        assert_eq!(found.len(), 1, "`{text}` in:\n{page}");
        found[0].to_owned()
    }

    /// What the form of `page` that is sent to `action` holds as the page
    /// shows it, and so what a browser sends of it: every field with its
    /// value, a choice with what is selected, and a box only if it is ticked.
    fn shown_form(page: &str, action: &str) -> Vec<(String, String)> {
        let opening = format!(r#"<form method="post" action="{action}">"#);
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
                let name = attribute(&tag, "name").expect("a field has a name");
                let kind = attribute(&tag, "type").unwrap_or_default();
                let is_box = matches!(kind.as_str(), "checkbox" | "radio");
                if !is_box || tag.ends_with(" checked") {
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

    /// USE-001: the dashboard shows a user who has never started an agent
    /// the three steps to one that runs on paper, and where each stands: in
    /// a word, and the next one is marked for what reads the page aloud.
    #[test]
    fn the_dashboard_shows_the_way_to_a_first_agent() {
        let shown = |guide: Option<Guide>| {
            let page = DashboardPage {
                account: Some(testutil::account("ada@example.com")),
                notice: None,
                error: None,
                agents: Vec::new(),
                archived: Vec::new(),
                in_use: (0, 10),
                running: (0, 5),
                any_to_stop: false,
                halted: false,
                periods: SHOWN.map(Period::label),
                guide,
            };
            page.render().unwrap()
        };
        let step = |next: bool, title: &str, class: &str, word: &str| {
            let current = if next { r#" aria-current="step""# } else { "" };
            format!(
                "<li{current}>\n            <strong>{title}</strong> <span class=\"state \
                 {class}\">{word}</span>"
            )
        };
        const KEY: &str = "Store a key of an AI provider.";
        const AGENT: &str = "Create an agent.";
        const START: &str = "Start it.";
        const TO_EDITOR: &str = r#"<a href="/agents/new">Create an agent</a>"#;
        let scout = || Some((7, "Scout".to_owned()));

        // A new account: a key comes first, and nothing leads past it.
        let page = shown(Some(Guide {
            keys: None,
            draft: None,
        }));
        assert!(page.contains(GUIDE), "{page}");
        assert!(page.contains(&step(true, KEY, "next", "Next")), "{page}");
        assert!(
            page.contains(&step(false, AGENT, "later", "Then")),
            "{page}"
        );
        assert!(
            page.contains(&step(false, START, "later", "Then")),
            "{page}"
        );
        assert_eq!(leads(&page, "Store a key"), "/credentials");
        assert!(!page.contains(TO_EDITOR), "{page}");
        // The providers, as their list names them.
        let keys = "<p>An agent decides with your own keys for Claude, Gemini, GPT and Grok. One \
                    key is enough to begin.";
        assert!(page.contains(keys), "{page}");
        assert!(page.contains("needs no Binance key"), "{page}");
        assert_eq!(count(&page, r#" aria-current="step""#), 1, "{page}");

        // With a key: the agent is next.
        let page = shown(Some(Guide {
            keys: Some("Claude and GPT".to_owned()),
            draft: None,
        }));
        assert!(page.contains(&step(false, KEY, "done", "Done")), "{page}");
        assert!(page.contains(&step(true, AGENT, "next", "Next")), "{page}");
        assert!(
            page.contains(&step(false, START, "later", "Then")),
            "{page}"
        );
        assert!(
            page.contains("You hold a valid key for Claude and GPT."),
            "{page}"
        );
        assert_eq!(leads(&page, "Store another key"), "/credentials");
        assert!(page.contains(TO_EDITOR), "{page}");
        assert_eq!(count(&page, r#" aria-current="step""#), 1, "{page}");

        // With a draft: its start is next, on its page.
        let page = shown(Some(Guide {
            keys: Some("Claude".to_owned()),
            draft: scout(),
        }));
        assert!(page.contains(&step(false, KEY, "done", "Done")), "{page}");
        assert!(page.contains(&step(false, AGENT, "done", "Done")), "{page}");
        assert!(page.contains(&step(true, START, "next", "Next")), "{page}");
        assert_eq!(leads(&page, "Open Scout"), "/agents/7");
        assert!(!page.contains(TO_EDITOR), "{page}");

        // A draft whose key was deleted since: the key is next again.
        let page = shown(Some(Guide {
            keys: None,
            draft: scout(),
        }));
        assert!(page.contains(&step(true, KEY, "next", "Next")), "{page}");
        assert!(page.contains(&step(false, AGENT, "done", "Done")), "{page}");
        assert!(
            page.contains(&step(false, START, "later", "Then")),
            "{page}"
        );

        // Once an agent has been started there is no guide.
        let page = shown(None);
        assert!(!page.contains(GUIDE), "{page}");
        assert!(!page.contains(r#"class="steps""#), "{page}");
        assert!(page.contains("<p>You have no agent yet.</p>"), "{page}");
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
            page.contains(r#"<button type="submit">Start</button>"#),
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
        assert!(page.contains("The next candle closes at"), "{page}");

        // It runs on paper: no order was sent to the exchange.
        let agent = stored(db, id).await;
        assert_eq!(
            (agent.state, agent.mode),
            (AgentState::Running, Mode::Paper)
        );
        assert!(fakes.exchange.orders().is_empty());
        // The way is gone: the Dashboard shows the agent, and the
        // Credentials page leads to no first agent any more.
        let (_, _, page) = get(&state, &dashboard, ada).await;
        assert!(!page.contains(GUIDE), "{page}");
        assert!(page.contains("<dd>1 of 5</dd>"), "{page}");
        let (_, _, page) = get(&state, &credentials, ada).await;
        assert!(!page.contains("create your first agent"), "{page}");
    }
}
