//! Agents (AGT-001 to AGT-011): what a user does with an agent, the state an
//! agent is in, and what changes it. Also where agents run (ARC-001).
//!
//! An agent is in one of five states (AGT-004). An action leads from one
//! state to another, and is refused from every other state:
//!
//! | Action | From | To |
//! |---|---|---|
//! | start | Draft, Stopped, Error | Running |
//! | pause | Running | Paused |
//! | resume | Paused | Running |
//! | stop | Running, Paused, Error | Stopped |
//!
//! An agent runs only if nothing stands in its way (AGT-005, AGT-009,
//! AGT-011): [`blockers`] names everything that does. A new agent trades on
//! paper, and trades with real funds only after [`go_live`] (AGT-006).
//!
//! Live mode is closed to users until the operator opens it in the
//! configuration file, which waits for the legal review (LEG-006). While it
//! is closed, no user switches an agent to Live and no Live agent of a user
//! runs: [`live_is_open_to`] is the rule, and [`apply_live_mode`] holds the
//! agents to it at start-up. An Administrator is the operator, who tries
//! Live mode out before it is opened, and is not held.
//!
//! Every change of state is written to the audit trail with its time, its
//! cause and its actor (AGT-004). The event is named after the action. It
//! holds the state the agent came from where the action has more than one.
//!
//! The two loss limits of an agent change its state without its user
//! (RSK-006). How they are measured is in `risk::limits`.
//!
//! - An agent that has reached its **daily loss limit** is paused until the
//!   next UTC day, and then resumed by the service. Until then nothing
//!   starts or resumes it: not its user, and not a stop and a start, or a
//!   higher limit, either.
//! - An agent that has reached its **maximum drawdown** is stopped. It runs
//!   again only when its user starts it, and its drawdown is measured anew
//!   from that moment.
//!
//! [`on_candle_close`] holds the agents of the timeframe to both before they
//! decide, `orders` does when a trade closes, and the Risk Guard opens no
//! position for an agent that has reached one, whatever state it is in.
//!
//! The AI budgets of an agent change its state without its user too
//! (COST-006). How they are measured is in `costs::budget`.
//!
//! - At 80% of its daily or of its monthly budget the user is told, once in
//!   that UTC day or month.
//! - An agent that has used up a budget is **paused**, and its user is told.
//!   A position stays as it is, under its protective orders. The agent runs
//!   again when its user resumes it. Until the budget has room nothing
//!   starts or resumes it: its user waits for the next UTC day or month, or
//!   raises or removes the budget.
//!
//! [`on_candle_close`] holds the agents of the timeframe to their budgets
//! before they decide, a decision cycle does after each of its calls, and
//! `experience::lessons` after each post-trade review: all with
//! [`apply_ai_budgets`].
//!
//! The service carries a number of running agents over all accounts
//! (PRF-005), which the configuration file holds. Once as many run, one more
//! is not started or resumed until another pauses or stops: [`blockers`]
//! says so to whoever asks, as it does of an account's own limit.
//!
//! An account that an Administrator suspends runs nothing (ADM-001): the
//! service pauses its running agents with [`pause_for_suspension`], and
//! starts and resumes none while it is suspended. They stay paused when the
//! account is reactivated.
//!
//! Only the service puts an agent in **Error**, with [`enter_error`]: when
//! its position has no stop-loss on the exchange and cannot be closed either
//! (RSK-004). Its user is told, and stops the agent or starts it again.
//!
//! The pair of an agent is one that the exchange lists and trades on its
//! market (EXC-003), and a Live agent on Futures needs an account in one-way
//! mode (EXC-006).
//!
//! The four roles of an agent each hold one model of the catalog (TEAM-003).
//! A role takes a model only of a provider that the user holds a valid key
//! for (TEAM-005), and one provider holds more than one role only by the
//! user's explicit choice (TEAM-008). How strong a model has proved in a
//! role, and the team that those measurements recommend, is in [`team`]
//! (TEAM-006). A recommended team is applied when the user confirms it, or at
//! a candle close for an agent with automatic role assignment (TEAM-007).
//!
//! Nothing here knows about a request, and every function takes the time it
//! happens at, so that a test decides it.
//!
//! # Order of the locks
//!
//! Whatever changes an agent first holds the account of its owner, and then
//! the agent. So one user's actions come one after the other, which the
//! limits (AGT-011) and the rule of AGT-009 need. They also wait for a change
//! of the user's credentials, and for the deletion of the account. A change
//! that names models holds those before the account, which is the order of
//! the synchronization of the catalog: a model is not removed unnoticed
//! under an agent that runs.

pub mod settings;
pub mod team;

use std::{
    collections::{BTreeSet, HashMap},
    fmt,
};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Select, Set, TransactionTrait,
    prelude::{Decimal, Expr},
    sea_query::{ExprTrait, LockType, OnConflict},
};
use serde_json::{Value, json};
use tokio::{task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;

pub use self::settings::{Invalid, Settings, Submitted};
use crate::{
    AppState,
    amounts::usd,
    audit, catalog, config,
    costs::budget::{self, Level},
    db::{
        self,
        entity::{
            Owned,
            agent::{self, Mode, State},
            audit_event,
            credential::{self, Service, ValidationState},
            notification, provider_model, role_assignment, trade, user,
        },
    },
    decisions,
    exchange::MarketType,
    notifications,
    provider::{ProviderId, Role},
    risk::limits::{self, Standing},
    scheduler::Timeframe,
};

/// The event of an agent that entered the state Error, in the audit trail.
const IN_ERROR: &str = "agent_error";

/// The cause of a change that the owner of the agent asked for.
const BY_THE_USER: &str = "user";

/// The cause of a reassignment of roles that the service made by itself, for
/// an agent with automatic role assignment (TEAM-007).
const AUTOMATIC: &str = "automatic";

/// The cause of the pause of an agent that has reached its daily loss limit
/// (RSK-006).
const DAILY_LOSS_LIMIT: &str = "daily_loss_limit";

/// The cause of the stop of an agent that has reached its maximum drawdown
/// (RSK-006).
const MAX_DRAWDOWN: &str = "max_drawdown";

/// The cause of the resume that ends a pause by the daily loss limit.
const NEXT_UTC_DAY: &str = "next_utc_day";

/// The cause of the pause of an agent that has used up an AI budget
/// (COST-006).
const AI_BUDGET: &str = "ai_budget";

/// The cause of the pause of an agent whose account an Administrator has
/// suspended (ADM-001).
const ACCOUNT_SUSPENDED: &str = "account_suspended";

/// The cause of the pause of a Live agent of a user while Live mode is
/// closed (LEG-006).
const LIVE_MODE_CLOSED: &str = "live_mode_closed";

/// Called by the scheduler when a candle of `timeframe` closes. Returns when
/// what the close started has ended.
///
/// Every running agent of that timeframe decides once (DEC-001). Before
/// that:
///
/// - An agent that the daily loss limit paused is resumed, once its day has
///   passed (RSK-006). Every timeframe has a close at midnight UTC.
/// - An agent that has reached its daily loss limit is paused, and one that
///   has reached its maximum drawdown is stopped (RSK-006).
/// - An agent that has used up an AI budget is paused (COST-006), so that
///   no cycle asks a provider past it.
/// - An agent with automatic role assignment gets the team that its
///   measurements recommend (TEAM-007), so that its cycle decides with it.
///
/// Each of these attends to its agents several at a time ([`attend`]), so
/// that the cycles start within their time however many agents share the
/// close (PRF-001).
///
/// `now` is the time the service came to the close at. A cycle is told that
/// time and what passed here since, so that it knows how long after its
/// candle close it starts, and how long it has until its deadline.
/// `shutdown` ends the cycles that still run (REL-003).
pub async fn on_candle_close(
    state: AppState,
    timeframe: Timeframe,
    close_time: DateTime<Utc>,
    now: DateTime<Utc>,
    shutdown: CancellationToken,
) {
    let came = Instant::now();
    tracing::info!(%timeframe, %close_time, "candle close");
    let resumed = resume_after_daily_loss(&state, Some(timeframe), close_time).await;
    if resumed > 0 {
        tracing::info!(%timeframe, resumed, "agents resumed after their daily loss limit");
    }
    let held = hold_to_loss_limits(&state, timeframe, close_time).await;
    if held > 0 {
        tracing::info!(%timeframe, held, "agents paused or stopped by a loss limit");
    }
    let over_budget = hold_to_ai_budgets(&state, timeframe, close_time).await;
    if over_budget > 0 {
        tracing::info!(%timeframe, over_budget, "agents paused by an AI budget");
    }
    let reassigned = reassign_automatically(&state, timeframe, close_time).await;
    if reassigned > 0 {
        tracing::info!(%timeframe, reassigned, "teams reassigned automatically");
    }
    let passed = TimeDelta::from_std(came.elapsed()).unwrap_or(TimeDelta::MAX);
    let now = now.checked_add_signed(passed).unwrap_or(now);
    decisions::run_due(&state, timeframe, close_time, now, &shutdown).await;
}

/// Attends to each of `agents` with `work`, several at a time, and returns
/// how many `work` said yes of.
///
/// As many are attended to at once as the work of a candle close may
/// (`AppState::at_close`): enough for the cycles of a close to start within
/// their time (PRF-001), and few enough for a page to find a connection to
/// the database meanwhile (PRF-004). The agents of one user still wait for
/// each other, by the account that each transaction holds.
///
/// One agent's failure holds up no other: `work` logs its own.
async fn attend<W, F>(state: &AppState, agents: Vec<agent::Model>, work: W) -> u64
where
    W: Fn(AppState, agent::Model) -> F + Clone + Send + 'static,
    F: Future<Output = bool> + Send + 'static,
{
    let mut attending = JoinSet::new();
    for agent in agents {
        let (state, work) = (state.clone(), work.clone());
        attending.spawn(async move {
            // Never closed.
            let Ok(_turn) = state.at_close.clone().acquire_owned().await else {
                return false;
            };
            work(state, agent).await
        });
    }
    let mut yes = 0;
    while let Some(attended) = attending.join_next().await {
        match attended {
            Ok(true) => yes += 1,
            Ok(false) => {}
            Err(error) => tracing::error!(%error, "attending to an agent broke off"),
        }
    }
    yes
}

/// What changes the state of an agent (AGT-001, AGT-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Pause,
    Resume,
    Stop,
}

impl Action {
    pub const ALL: [Self; 4] = [Self::Start, Self::Pause, Self::Resume, Self::Stop];

    /// The states that the action is taken from.
    pub fn sources(self) -> &'static [State] {
        match self {
            Self::Start => &[State::Draft, State::Stopped, State::Error],
            Self::Pause => &[State::Running],
            Self::Resume => &[State::Paused],
            Self::Stop => &[State::Running, State::Paused, State::Error],
        }
    }

    /// The state that the action leads to.
    pub fn leads_to(self) -> State {
        match self {
            Self::Start | Self::Resume => State::Running,
            Self::Pause => State::Paused,
            Self::Stop => State::Stopped,
        }
    }

    /// The state that the action leads to from `state`, if it is taken from
    /// there.
    pub fn from(self, state: State) -> Option<State> {
        self.sources().contains(&state).then(|| self.leads_to())
    }

    /// The action as an address and a form write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Stop => "stop",
        }
    }

    /// The name of its event in the audit trail.
    fn recorded_as(self) -> &'static str {
        match self {
            Self::Start => "agent_started",
            Self::Pause => "agent_paused",
            Self::Resume => "agent_resumed",
            Self::Stop => "agent_stopped",
        }
    }
}

/// The action as a button names it.
impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Start => "Start",
            Self::Pause => "Pause",
            Self::Resume => "Resume",
            Self::Stop => "Stop",
        })
    }
}

/// Something that stands in the way of an agent running (AGT-005, AGT-009,
/// AGT-011). The text is for the user, and says what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocker {
    /// The agent is in Live mode, and Live mode is not open to its owner
    /// (LEG-006).
    LiveClosed,
    /// A role has no model (TEAM-003).
    NoModel(Role),
    /// The provider no longer lists the model of a role (CAT-007).
    ModelRemoved { role: Role, model: String },
    /// No key is stored for a service that the agent needs.
    NoKey(Service),
    /// The stored key has not passed its check, or no longer passes it.
    InvalidKey(Service),
    /// The Binance key may not trade on the agent's market (KEY-007).
    CannotTrade(MarketType),
    /// The Futures account of the Binance key is in hedge mode, and an
    /// agent trades Futures in one-way mode only (EXC-006).
    HedgeMode,
    /// A setting is outside the limits as they are now.
    Setting(Invalid),
    /// As many agents of the user run as an account may have. Holds the
    /// limit.
    TooManyRunning(u32),
    /// As many agents run, over all accounts, as the service carries
    /// (PRF-005). Holds how many that is.
    ServiceFull(u32),
    /// Another Live agent of the user trades the pair on the market
    /// (AGT-009). Holds its name.
    SamePair {
        name: String,
        market: MarketType,
        pair: String,
    },
    /// The agent has reached its daily loss limit (RSK-006). Holds when the
    /// next UTC day begins: it can run again then.
    DailyLoss { until: DateTime<Utc> },
    /// The agent has used up an AI budget (COST-006). Holds what it has
    /// used of what, in US dollars, and when the next UTC day or month
    /// begins: the budget has room again then.
    AiBudget {
        kind: budget::Kind,
        used: Decimal,
        limit: Decimal,
        until: DateTime<Utc>,
    },
}

impl fmt::Display for Blocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LiveClosed => write!(
                f,
                "Live mode is not open. The agent runs once it is, or after you switch it to Paper."
            ),
            Self::NoModel(role) => write!(f, "The {role} has no model. Choose one."),
            Self::ModelRemoved { role, model } => write!(
                f,
                "{model}, the model of the {role}, is no longer listed by its provider. Choose \
                 another."
            ),
            Self::NoKey(service) => write!(
                f,
                "No {service} key is stored. Add one on the API keys page."
            ),
            Self::InvalidKey(service) => write!(
                f,
                "Your {service} key is not valid. Check it or replace it on the API keys page."
            ),
            Self::CannotTrade(market) => write!(
                f,
                "Your Binance key may not trade on the {market} market. Turn that on for the key \
                 at Binance, then check the key on the API keys page."
            ),
            Self::HedgeMode => write!(
                f,
                "Your Binance Futures account is in hedge mode. Set it to one-way mode at \
                 Binance, then check the key on the API keys page."
            ),
            Self::Setting(invalid) => write!(f, "{invalid}"),
            Self::TooManyRunning(limit) => write!(
                f,
                "The limit of running agents for an account is {limit}, and yours is reached. \
                 Pause or stop one first."
            ),
            Self::ServiceFull(most) => write!(
                f,
                "The service carries {most} running agents over all accounts, and as many run \
                 now. Try again later."
            ),
            Self::SamePair { name, market, pair } => write!(
                f,
                "{name} trades {pair} on the {market} market in Live mode already. Two Live \
                 agents do not trade one pair on one market."
            ),
            Self::DailyLoss { until } => write!(
                f,
                "The agent has reached its daily loss limit. It can run again on {}.",
                midnight(*until)
            ),
            Self::AiBudget {
                kind,
                used,
                limit,
                until,
            } => write!(
                f,
                "The agent has used up its {kind} AI budget: {} of {}. It can run again on {}, or \
                 once you raise or remove the budget.",
                usd(*used),
                usd(*limit),
                midnight(*until)
            ),
        }
    }
}

/// A midnight as a person reads it: its day, and that it is in UTC.
pub fn midnight(at: DateTime<Utc>) -> String {
    at.format("%-d %B %Y at %H:%M UTC").to_string()
}

/// Why an action on an agent is refused. The text is for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error(transparent)]
    Invalid(#[from] Invalid),
    #[error("There is no such agent.")]
    NoAgent,
    #[error("This account no longer exists.")]
    NoAccount,
    #[error("This agent is archived. Duplicate it to work with its settings.")]
    Archived,
    #[error(
        "The limit of agents for an account is {0}, and yours is reached. Archive one to make \
         room."
    )]
    TooManyAgents(u32),
    #[error("{}", not_from(*.0, *.1))]
    NotFrom(Action, State),
    #[error("{}", blocked(.0))]
    Blocked(Vec<Blocker>),
    /// AGT-007.
    #[error(
        "The market, the pair and the timeframe change only while the agent is stopped and \
         holds no position."
    )]
    MarketFixed,
    /// AGT-010: what a position committed is not taken from under it.
    #[error("The allocated capital changes only while the agent holds no position.")]
    CapitalFixed,
    /// EXC-003: an agent trades a pair that the exchange lists.
    #[error("Binance lists no pair {pair} on the {market} market.")]
    NotListed { market: MarketType, pair: String },
    #[error(
        "Binance does not trade {pair} on the {market} market now. An agent takes a pair that \
         trades there{}.", perpetual(*.market)
    )]
    NotTrading { market: MarketType, pair: String },
    #[error("The mode changes only while the agent is stopped and holds no position.")]
    ModeFixed,
    #[error("An agent is archived only while it is stopped and holds no position.")]
    NotAtRest,
    #[error("This agent is in {0} mode already.")]
    AlreadyIn(Mode),
    /// AGT-006.
    #[error("Confirm that this agent is to trade with real funds.")]
    Unconfirmed,
    /// LEG-002.
    #[error("Acknowledge the risk disclosure. It is asked once, before your first Live agent.")]
    Unacknowledged,
    /// LEG-006: the operator has not opened Live mode to users.
    #[error("Live mode is not open yet. Until it is, an agent trades on paper.")]
    LiveClosed,
    /// TEAM-007: what is applied is what the user was shown.
    #[error(
        "The recommended team is no longer the one that this page showed. Look at it again \
         before you apply it."
    )]
    RecommendationChanged,
}

/// What more than trading a pair has to be on `market`.
fn perpetual(market: MarketType) -> &'static str {
    match market {
        MarketType::Spot => "",
        MarketType::Futures => ", as a perpetual contract",
    }
}

fn not_from(action: Action, state: State) -> String {
    let action = action.to_string().to_lowercase();
    let state = match state {
        State::Draft => "a draft",
        State::Running => "running",
        State::Paused => "paused",
        State::Stopped => "stopped",
        State::Error => "in error",
    };
    format!("There is nothing to {action}: the agent is {state}.")
}

fn blocked(blockers: &[Blocker]) -> String {
    let mut text = "The agent cannot run as it is.".to_owned();
    for blocker in blockers {
        text.push(' ');
        text.push_str(&blocker.to_string());
    }
    text
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("database: {0}")]
    Database(#[from] DbErr),
}

impl From<Invalid> for Error {
    fn from(invalid: Invalid) -> Self {
        Self::Refused(invalid.into())
    }
}

/// What of an agent can change as the agent is now (AGT-007, AGT-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changeable {
    /// The market, the pair and the timeframe, and the mode: only while the
    /// agent is stopped and holds no position.
    pub market: bool,
    /// The allocated capital: only while the agent holds no position.
    pub capital: bool,
}

impl Changeable {
    /// For an agent in `state` that holds a position, or does not.
    pub fn of(state: State, holds_position: bool) -> Self {
        Self {
            market: state.is_at_rest() && !holds_position,
            capital: !holds_position,
        }
    }

    /// For an agent that does not exist yet.
    pub const ALL: Self = Self {
        market: true,
        capital: true,
    };
}

/// Whether Live mode is open to `user`, or to a visitor (LEG-006).
///
/// It is open to everybody once the operator has set `legal.live_mode_open`,
/// which waits for the review of the regulatory status by qualified counsel.
/// Before that it is open to an Administrator only: the operator, who trades
/// with their own funds to try the service out. That is not offering it to
/// users.
pub fn live_is_open_to(configuration: &config::Settings, user: Option<&user::Model>) -> bool {
    configuration.legal.live_mode_open
        || user.is_some_and(|user| user.role == user::Role::Administrator)
}

/// What a user says to switch an agent to Live (AGT-006).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Consent {
    /// The explicit confirmation that the agent is to trade with real funds.
    pub confirmed: bool,
    /// The acknowledgement of the risk disclosure (LEG-002). It is asked of
    /// a user once.
    pub acknowledged: bool,
}

/// Creates an agent of `user` with the settings that were submitted
/// (AGT-001, AGT-002). It is a draft, and it trades on paper (AGT-006). Its
/// pair is one that Binance lists and trades on its market (EXC-003).
///
/// A role takes a model only of a provider that the user holds a valid key
/// for (TEAM-005), and one provider holds more than one role only if the
/// user chose that (TEAM-008).
pub async fn create(
    state: &AppState,
    user: &user::Model,
    submitted: &Submitted,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let settings = settings::validate(submitted, &state.settings.risk)?;
    check_listed(state, settings.market_type, &settings.pair).await?;
    let transaction = state.db.begin().await?;
    let models = hold_models(&transaction, &settings).await?;
    check_shared(&settings, &models)?;
    hold_account(&transaction, user.id).await?;
    room_for_one_more(&transaction, &state.settings.limits, user.id).await?;
    // Every role is given its model here.
    check_keys(&transaction, user.id, &settings.models, &models).await?;

    let mut row = new_agent(user.id, now);
    settings.apply(&mut row);
    let created = row.insert(&transaction).await?;
    assign(&transaction, &created, &settings.models).await?;
    let details = json!({ "user": user.id, "agent": created.id });
    audit::record(
        &transaction,
        Some(user.id),
        "agent_created",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(created)
}

/// Refuses a pair that the exchange does not list on `market`, or lists
/// and does not trade there (EXC-003).
///
/// While the exchange cannot be asked, the pair is taken as it is typed.
/// A cycle reads the listing with the market: it fails on a pair that is
/// not listed, and the Risk Guard opens no position on one that does not
/// trade.
async fn check_listed(state: &AppState, market: MarketType, pair: &str) -> Result<(), Refusal> {
    let pair = pair.to_owned();
    match state.exchange.listing(market, &pair).await {
        Ok(Some(listing)) if listing.trading => Ok(()),
        Ok(Some(_)) => Err(Refusal::NotTrading { market, pair }),
        Ok(None) => Err(Refusal::NotListed { market, pair }),
        Err(error) => {
            tracing::warn!(market = market.slug(), pair, %error, "whether the exchange lists a pair could not be asked");
            Ok(())
        }
    }
}

/// Stores the settings that were submitted for the agent `agent_id` of
/// `user` (AGT-001).
///
/// A market or a pair that changes is one that Binance lists and trades
/// (EXC-003).
///
/// The market, the pair and the timeframe change only while the agent is
/// stopped and holds no position (AGT-007), and the allocated capital only
/// while it holds no position (AGT-010).
///
/// A role that takes another model needs a valid key of the user for the
/// provider of that model (TEAM-005). A role that keeps its model is not
/// asked for one again: what a missing key stops is the agent, not the
/// saving of its other settings. One provider holds more than one role only
/// if the user chose that (TEAM-008).
///
/// An agent that runs keeps running, so a change must put nothing in its
/// way (AGT-005): it is refused with what it would put there. What is in its
/// way already, and not of this change, is not held against it.
pub async fn save(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    submitted: &Submitted,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let settings = settings::validate(submitted, &state.settings.risk)?;
    // The exchange is asked before anything is held, and only about a pair
    // that the agent does not trade already.
    let before = agent::Entity::owned_by(user.id)
        .filter(agent::Column::Id.eq(agent_id))
        .one(&state.db)
        .await?;
    let moves = before.is_some_and(|stored| {
        (stored.market_type, stored.pair.as_str()) != (settings.market_type, settings.pair.as_str())
    });
    if moves {
        check_listed(state, settings.market_type, &settings.pair).await?;
    }
    let transaction = state.db.begin().await?;
    let models = hold_models(&transaction, &settings).await?;
    check_shared(&settings, &models)?;
    hold_account(&transaction, user.id).await?;
    let stored = hold_agent(&transaction, user.id, agent_id).await?;

    let position = holds_position(&transaction, stored.id).await?;
    let changeable = Changeable::of(stored.state, position);
    let same_market = settings.market_type == stored.market_type
        && settings.pair == stored.pair
        && settings.timeframe == stored.timeframe;
    if !changeable.market && !same_market {
        return Err(Refusal::MarketFixed.into());
    }
    if !changeable.capital && settings.allocated_capital != stored.allocated_capital {
        return Err(Refusal::CapitalFixed.into());
    }
    let held: HashMap<Role, i64> = team(&transaction, stored.id)
        .await?
        .into_iter()
        .filter_map(|(role, model)| Some((role, model?.id)))
        .collect();
    let moved: Vec<(Role, i64)> = settings
        .models
        .into_iter()
        .filter(|(role, model)| held.get(role) != Some(model))
        .collect();
    check_keys(&transaction, user.id, &moved, &models).await?;

    let runs = stored.state == State::Running;
    let in_the_way_before = match runs {
        true => blockers(&transaction, &state.settings, &stored, now).await?,
        false => Vec::new(),
    };

    // COST-006: another budget is told of anew, at its own 80%.
    let daily_changed = settings.daily_ai_budget != stored.daily_ai_budget;
    let monthly_changed = settings.monthly_ai_budget != stored.monthly_ai_budget;
    let mut row: agent::ActiveModel = stored.into();
    settings.apply(&mut row);
    if daily_changed {
        row.daily_budget_warned_at = Set(None);
    }
    if monthly_changed {
        row.monthly_budget_warned_at = Set(None);
    }
    row.updated_at = Set(now);
    let saved = row.update(&transaction).await?;
    assign(&transaction, &saved, &settings.models).await?;
    if runs {
        // Nothing of this is stored if it is refused: the transaction ends
        // here.
        nothing_put_in_the_way(
            &transaction,
            &state.settings,
            &saved,
            &in_the_way_before,
            now,
        )
        .await?;
    }
    let details = json!({ "user": user.id, "agent": saved.id });
    audit::record(
        &transaction,
        Some(user.id),
        "agent_edited",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(saved)
}

/// Makes a copy of the agent `agent_id` of `user`, with its settings and its
/// team (AGT-001). The copy is a new agent: a draft that trades on paper
/// (AGT-006), whatever the agent it is made from is. Its roles are not
/// reassigned automatically until the user switches that on for it
/// (TEAM-007). Whether its roles are told their record is a setting, and
/// copied (DXP-007).
pub async fn duplicate(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user.id).await?;
    let source = find(&transaction, user.id, agent_id).await?;
    room_for_one_more(&transaction, &state.settings.limits, user.id).await?;

    let mut row = new_agent(user.id, now);
    row.name = Set(copy_name(&source.name));
    row.market_type = Set(source.market_type);
    row.pair = Set(source.pair.clone());
    row.timeframe = Set(source.timeframe);
    row.allocated_capital = Set(source.allocated_capital);
    row.risk_per_trade_percent = Set(source.risk_per_trade_percent);
    row.leverage = Set(source.leverage);
    row.daily_loss_percent = Set(source.daily_loss_percent);
    row.max_drawdown_percent = Set(source.max_drawdown_percent);
    row.min_reward_to_risk = Set(source.min_reward_to_risk);
    row.min_confidence = Set(source.min_confidence);
    row.daily_ai_budget = Set(source.daily_ai_budget);
    row.monthly_ai_budget = Set(source.monthly_ai_budget);
    row.experience_in_prompts = Set(source.experience_in_prompts);
    row.lessons_in_prompts = Set(source.lessons_in_prompts);
    row.entries_in_prompts = Set(source.entries_in_prompts);
    row.stop_losses_in_prompts = Set(source.stop_losses_in_prompts);
    row.take_profits_in_prompts = Set(source.take_profits_in_prompts);
    row.actions_in_prompts = Set(source.actions_in_prompts);
    let copy = row.insert(&transaction).await?;

    // The team as it is. A model that was removed since is found when the
    // copy is started (AGT-005).
    let models: Vec<(Role, i64)> = team(&transaction, source.id)
        .await?
        .into_iter()
        .filter_map(|(role, model)| Some((role, model?.id)))
        .collect();
    assign(&transaction, &copy, &models).await?;
    let details = json!({ "user": user.id, "agent": copy.id, "copy_of": source.id });
    audit::record(
        &transaction,
        Some(user.id),
        "agent_created",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(copy)
}

/// Starts, pauses, resumes or stops the agent `agent_id` of `user`
/// (AGT-001). The change of state is recorded (AGT-004).
///
/// An agent runs only if nothing stands in its way: a start and a resume
/// are refused with everything that does (AGT-005, AGT-009, AGT-011).
pub async fn act(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    action: Action,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let transaction = state.db.begin().await?;
    let account = hold_account(&transaction, user.id).await?;
    let agent = hold_agent(&transaction, user.id, agent_id).await?;
    let Some(next) = action.from(agent.state) else {
        return Err(Refusal::NotFrom(action, agent.state).into());
    };
    if next == State::Running {
        // ADM-001: nothing of a suspended account runs. Its sessions have
        // ended, so this is a request that was under way when it was
        // suspended, and it is answered as one without an account.
        if account.suspended_at.is_some() {
            return Err(Refusal::NoAccount.into());
        }
        hold_places(&transaction).await?;
        let blockers = blockers(&transaction, &state.settings, &agent, now).await?;
        if !blockers.is_empty() {
            return Err(Refusal::Blocked(blockers).into());
        }
    }
    let this = Condition::all().add(agent::Column::Id.eq(agent.id));
    // RSK-006: an agent that reached its maximum drawdown runs again only
    // by this, and is measured anew from now. Or it would be stopped again
    // at once, by the losses that stopped it before.
    let mut about = None;
    if action == Action::Start {
        let standing = Standing::read(&transaction, &agent, now).await?;
        if standing.max_drawdown_reached(&agent, &state.settings.risk) {
            agent::Entity::update_many()
                .col_expr(agent::Column::DrawdownFrom, Expr::value(Some(now)))
                .filter(this.clone())
                .exec(&transaction)
                .await?;
            about = Some(("drawdown", json!("measured_anew")));
        }
    }
    let change = Change {
        action,
        cause: BY_THE_USER,
        about,
        actor: Some(user.id),
        until: None,
    };
    let changed = change_state(&transaction, this, agent.state, &change, now).await?;
    transaction.commit().await?;
    state.changes.of(agent.user_id);
    // The agent is held, so it was in that state and is the one that changed.
    changed
        .into_iter()
        .next()
        .ok_or_else(|| Refusal::NotFrom(action, agent.state).into())
}

/// Stops every agent of `user` that runs, is paused or is in error, with one
/// action (AGT-008). Returns how many it stopped.
///
/// A position stays as it is, under its protective orders at the exchange:
/// closing one is another action.
pub async fn stop_all(
    state: &AppState,
    user: &user::Model,
    now: DateTime<Utc>,
) -> Result<u64, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user.id).await?;
    let actor = Some(user.id);
    let stopped = stop_each(
        &transaction,
        user.id,
        Action::Stop.sources(),
        "stop_all",
        actor,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(stopped)
}

/// Stops every agent of the account `user_id`, which is being deleted
/// (ACC-007): also one that never ran, since none shall run again. Returns
/// how many it stopped.
///
/// The caller holds the account.
pub async fn stop_for_deletion(
    db: &impl ConnectionTrait,
    user_id: i64,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let not_stopped = [State::Running, State::Paused, State::Error, State::Draft];
    stop_each(db, user_id, &not_stopped, "account_deleted", actor, now).await
}

/// Pauses every running agent of the account `user_id`, which an
/// Administrator has suspended (ADM-001). Returns how many it paused.
///
/// The service pauses them, whoever suspended the account: an Administrator
/// does not change a user's agents (ADM-002), so nobody is the actor. Each
/// pause is recorded and told to the user like any other (AGT-004, NTF-001).
/// A position stays as it is, under its protective orders. The agents stay
/// paused when the account is reactivated: resuming them is the user's to
/// do.
///
/// The caller holds the account.
pub async fn pause_for_suspension(
    db: &impl ConnectionTrait,
    user_id: i64,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let pause = Pause {
        cause: ACCOUNT_SUSPENDED,
        about: None,
        actor: None,
    };
    let of_the_user = Condition::all().add(agent::Entity::OWNER.eq(user_id));
    let why = |_: &agent::Model| {
        "your account was suspended. It runs again when you resume it".to_owned()
    };
    let paused = pause_running(db, of_the_user, &pause, why, now).await?;
    Ok(paused.len() as u64)
}

/// Holds the agents to `legal.live_mode_open`, at start-up (LEG-006).
/// Returns how many it paused.
///
/// While Live mode is closed, no agent of a user runs in it. One that was
/// switched to Live and started while it was open is paused here, so that
/// an operator who closes Live mode again ends the trading with real funds
/// of every user. A position stays as it is, under its protective orders,
/// and its user can still close it. The agents of an Administrator are left
/// as they are, and so is every agent on paper.
///
/// Each pause is recorded and told to the user like any other (AGT-004,
/// NTF-001), with nobody as its actor. This runs before anything is served
/// and before any agent decides, so nothing else changes an agent meanwhile.
pub async fn apply_live_mode(state: &AppState, now: DateTime<Utc>) -> Result<u64, DbErr> {
    if state.settings.legal.live_mode_open {
        return Ok(0);
    }
    let transaction = state.db.begin().await?;
    let administrators: Vec<i64> = user::Entity::find()
        .select_only()
        .column(user::Column::Id)
        .filter(user::Column::Role.eq(user::Role::Administrator))
        .into_tuple()
        .all(&transaction)
        .await?;
    let pause = Pause {
        cause: LIVE_MODE_CLOSED,
        about: None,
        actor: None,
    };
    let of_users = Condition::all()
        .add(agent::Column::Mode.eq(Mode::Live))
        .add(agent::Entity::OWNER.is_not_in(administrators));
    let why = |_: &agent::Model| {
        "Live mode is closed. It runs again when you resume it, once Live mode is open".to_owned()
    };
    let paused = pause_running(&transaction, of_users, &pause, why, now).await?;
    transaction.commit().await?;
    Ok(paused.len() as u64)
}

/// Archives the agent `agent_id` of `user` (AGT-001). An archived agent
/// keeps its records, takes no further action and no longer counts against
/// the number of agents an account may have.
pub async fn archive(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user.id).await?;
    let agent = hold_agent(&transaction, user.id, agent_id).await?;
    let position = holds_position(&transaction, agent.id).await?;
    if !agent.state.is_at_rest() || position {
        return Err(Refusal::NotAtRest.into());
    }
    let mut row: agent::ActiveModel = agent.into();
    row.archived_at = Set(Some(now));
    row.updated_at = Set(now);
    let archived = row.update(&transaction).await?;
    let details = json!({ "user": user.id, "agent": archived.id });
    audit::record(
        &transaction,
        Some(user.id),
        "agent_archived",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(archived)
}

/// Switches the agent `agent_id` of `user` to Live: from now on it trades
/// with real funds (AGT-006).
///
/// It takes the user's explicit confirmation. Before the first Live
/// activation of a user it also takes the acknowledgement of the risk
/// disclosure, which is recorded with its time (LEG-002). Both are written
/// to the audit trail (SEC-009).
///
/// While Live mode is not open to the user, nothing is switched and nothing
/// is recorded, whatever was confirmed (LEG-006).
pub async fn go_live(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    consent: Consent,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let transaction = state.db.begin().await?;
    // The account as it is now: another request may have acknowledged since
    // `user` was read.
    let account = hold_account(&transaction, user.id).await?;
    let agent = hold_agent(&transaction, user.id, agent_id).await?;
    if !live_is_open_to(&state.settings, Some(&account)) {
        return Err(Refusal::LiveClosed.into());
    }
    check_mode_change(&transaction, &agent, Mode::Live).await?;
    if !consent.confirmed {
        return Err(Refusal::Unconfirmed.into());
    }
    let actor = Some(user.id);
    if account.risk_acknowledged_at.is_none() {
        if !consent.acknowledged {
            return Err(Refusal::Unacknowledged.into());
        }
        let mut account: user::ActiveModel = account.into();
        account.risk_acknowledged_at = Set(Some(now));
        account.updated_at = Set(now);
        account.update(&transaction).await?;
        let details = json!({ "user": user.id });
        audit::record(&transaction, actor, "risk_acknowledged", Some(details), now).await?;
    }
    let live = set_mode(&transaction, agent, Mode::Live, now).await?;
    let details = json!({ "user": user.id, "agent": live.id });
    audit::record(
        &transaction,
        actor,
        "agent_live_activated",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(live)
}

/// Switches the agent `agent_id` of `user` back to Paper: it sends no order
/// to the exchange.
pub async fn go_paper(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user.id).await?;
    let agent = hold_agent(&transaction, user.id, agent_id).await?;
    check_mode_change(&transaction, &agent, Mode::Paper).await?;
    let paper = set_mode(&transaction, agent, Mode::Paper, now).await?;
    let details = json!({ "user": user.id, "agent": paper.id });
    let actor = Some(user.id);
    audit::record(
        &transaction,
        actor,
        "agent_paper_activated",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(paper)
}

/// Gives the agent `agent_id` of `user` the team that its measurements
/// recommend (TEAM-006), which the user has confirmed (TEAM-007).
///
/// `confirmed` holds the roles that the page showed as moving, in the order
/// of the roles, each with the model that the page showed for it. If the
/// recommendation is another one by now, nothing is applied: the user is
/// shown it first.
pub async fn apply_recommended(
    state: &AppState,
    user: &user::Model,
    agent_id: i64,
    confirmed: &[(Role, i64)],
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let actor = Some(user.id);
    reassign(state, user.id, agent_id, confirmed, BY_THE_USER, actor, now).await
}

/// Gives every running agent of `timeframe` that has automatic role
/// assignment the team that its measurements recommend, without its user's
/// confirmation (TEAM-007). Returns how many it reassigned.
///
/// One agent's failure holds up no other: it is logged, and the agent decides
/// with the team it has.
pub async fn reassign_automatically(
    state: &AppState,
    timeframe: Timeframe,
    now: DateTime<Utc>,
) -> u64 {
    let automatic = agent::Entity::find()
        .filter(agent::Column::State.eq(State::Running))
        .filter(agent::Column::Timeframe.eq(timeframe))
        .filter(agent::Column::AutomaticRoles.eq(true))
        .filter(agent::Column::ArchivedAt.is_null())
        .order_by_asc(agent::Column::Id)
        .all(&state.db)
        .await;
    let agents = match automatic {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, %timeframe, "reading the agents with automatic role assignment");
            return 0;
        }
    };
    let reassign = move |state: AppState, agent: agent::Model| async move {
        match reassign_as_measured(&state, &agent, now).await {
            Ok(reassigned) => reassigned,
            Err(error) => {
                let (user, agent) = (agent.user_id, agent.id);
                tracing::warn!(user, agent, %error, "automatic role assignment failed");
                false
            }
        }
    };
    attend(state, agents, reassign).await
}

/// Applies what the measurements recommend for `agent`, if they recommend
/// anything, and says whether they did.
async fn reassign_as_measured(
    state: &AppState,
    agent: &agent::Model,
    now: DateTime<Utc>,
) -> Result<bool, Error> {
    let review = team::review(&state.db, &state.settings, agent).await?;
    let moves = review.moves();
    if moves.is_empty() {
        return Ok(false);
    }
    let (user, id) = (agent.user_id, agent.id);
    match reassign(state, user, id, &moves, AUTOMATIC, None, now).await {
        Ok(_) => Ok(true),
        // The agent, or what is measured, changed meanwhile. The next candle
        // close looks again.
        Err(Error::Refused(refusal)) => {
            tracing::debug!(user, agent = id, %refusal, "automatic role assignment not applied");
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Moves the roles `expected` of the agent `agent_id` of the user `user_id`
/// to the models that the recommendation gives them (TEAM-006), and writes
/// the reassignment to the audit trail with its cause and its actor.
///
/// `expected` is what the recommendation was when it was read. It is read
/// again here, with the agent held, and applied only if it is the same.
async fn reassign(
    state: &AppState,
    user_id: i64,
    agent_id: i64,
    expected: &[(Role, i64)],
    cause: &'static str,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<agent::Model, Error> {
    let transaction = state.db.begin().await?;
    hold_these(&transaction, expected.iter().map(|(_, model)| *model)).await?;
    hold_account(&transaction, user_id).await?;
    let agent = hold_agent(&transaction, user_id, agent_id).await?;
    let review = team::review(&transaction, &state.settings, &agent).await?;
    let moves = review.moves();
    if moves.is_empty() || moves != expected {
        return Err(Refusal::RecommendationChanged.into());
    }

    // What is recommended can take its role, so nothing of this is in the
    // way of an agent that runs. It is checked all the same (AGT-005).
    let runs = agent.state == State::Running;
    let in_the_way_before = match runs {
        true => blockers(&transaction, &state.settings, &agent, now).await?,
        false => Vec::new(),
    };
    assign(&transaction, &agent, &moves).await?;
    if runs {
        nothing_put_in_the_way(
            &transaction,
            &state.settings,
            &agent,
            &in_the_way_before,
            now,
        )
        .await?;
    }
    let mut row: agent::ActiveModel = agent.into();
    row.updated_at = Set(now);
    let reassigned = row.update(&transaction).await?;

    let roles: serde_json::Map<String, Value> = review
        .members
        .iter()
        .filter_map(|member| {
            let to = member.recommended.as_ref()?.model.id;
            let from = member.model.as_ref().map(|model| model.id);
            Some((
                member.role.slug().to_owned(),
                json!({ "from": from, "to": to }),
            ))
        })
        .collect();
    let details = json!({
        "user": user_id,
        "agent": reassigned.id,
        "cause": cause,
        "rule": team::RULE_VERSION,
        "roles": roles,
    });
    audit::record(
        &transaction,
        actor,
        "agent_team_reassigned",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    tracing::info!(
        user = user_id,
        agent = reassigned.id,
        cause,
        roles = moves.len(),
        "agent team reassigned"
    );
    Ok(reassigned)
}

/// Everything that stands in the way of `agent` running, as things are now
/// (AGT-005, AGT-009, AGT-011). Nothing, if it can run.
///
/// - It trades on paper, or Live mode is open to its owner (LEG-006).
/// - Every role has a model that its provider still lists.
/// - A valid key is stored for the provider of every role. A Live agent also
///   needs a valid Binance key that may trade on its market (KEY-007). A
///   Paper agent sends no order and reads only public data (EXC-002).
/// - Its settings are within the limits as they are now.
/// - Fewer agents of its owner run than an account may have.
/// - Fewer agents run over all accounts than the service carries (PRF-005).
/// - No other Live agent of its owner trades its pair on its market. A user
///   has one Binance key, so those two would share it (AGT-009).
/// - It has not reached its daily loss limit in the UTC day of `now`, and
///   that limit does not hold it paused (RSK-006).
/// - It has not used up its daily AI budget in the UTC day of `now`, nor its
///   monthly one in the UTC month (COST-006).
pub async fn blockers(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    agent: &agent::Model,
    now: DateTime<Utc>,
) -> Result<Vec<Blocker>, DbErr> {
    let mut blockers = Vec::new();

    let live = agent.mode == Mode::Live;
    // LEG-006: read only while Live mode is closed, which is when it tells
    // an Administrator's agent from a user's.
    if live && !configuration.legal.live_mode_open {
        let owner = user::Entity::find_by_id(agent.user_id).one(db).await?;
        if !live_is_open_to(configuration, owner.as_ref()) {
            blockers.push(Blocker::LiveClosed);
        }
    }

    let mut needed: Vec<Service> = Vec::new();
    for (role, model) in team(db, agent.id).await? {
        let Some(model) = model else {
            blockers.push(Blocker::NoModel(role));
            continue;
        };
        if !model.status.is_usable() {
            blockers.push(Blocker::ModelRemoved {
                role,
                model: model.display_name.clone(),
            });
        }
        let service = Service::from(model.provider);
        if !needed.contains(&service) {
            needed.push(service);
        }
    }
    if live {
        needed.push(Service::Binance);
    }
    let keys: HashMap<Service, credential::Model> = credential::Entity::owned_by(agent.user_id)
        .all(db)
        .await?
        .into_iter()
        .map(|key| (key.service, key))
        .collect();
    for service in needed {
        match keys.get(&service) {
            None => blockers.push(Blocker::NoKey(service)),
            Some(key) if key.validation_state != ValidationState::Valid => {
                blockers.push(Blocker::InvalidKey(service));
            }
            Some(key) if service == Service::Binance => {
                let permitted = match agent.market_type {
                    MarketType::Spot => key.spot_trading,
                    MarketType::Futures => key.futures_trading,
                };
                if permitted != Some(true) {
                    blockers.push(Blocker::CannotTrade(agent.market_type));
                }
                // EXC-006: read when the key was last checked. A mode that
                // could not be read then is read before the entry.
                if agent.market_type == MarketType::Futures && key.one_way == Some(false) {
                    blockers.push(Blocker::HedgeMode);
                }
            }
            Some(_) => {}
        }
    }

    let outside = settings::outside_limits(agent, &configuration.risk);
    blockers.extend(outside.into_iter().map(Blocker::Setting));

    let others = || agent::Entity::owned_by(agent.user_id).filter(agent::Column::Id.ne(agent.id));
    let limit = configuration.limits.running_agents_per_user.get();
    let running = others()
        .filter(agent::Column::State.eq(State::Running))
        .count(db)
        .await?;
    if running >= u64::from(limit) {
        blockers.push(Blocker::TooManyRunning(limit));
    }
    // PRF-005: what one instance carries, over all accounts.
    let most = configuration.limits.running_agents.get();
    let running = agent::Entity::find()
        .filter(agent::Column::Id.ne(agent.id))
        .filter(agent::Column::State.eq(State::Running))
        .count(db)
        .await?;
    if running >= u64::from(most) {
        blockers.push(Blocker::ServiceFull(most));
    }

    if live {
        let same: Vec<agent::Model> = others()
            .filter(agent::Column::Mode.eq(Mode::Live))
            .filter(agent::Column::MarketType.eq(agent.market_type))
            .filter(agent::Column::Pair.eq(agent.pair.as_str()))
            .order_by_asc(agent::Column::Id)
            .all(db)
            .await?;
        for other in same {
            // It trades the pair while it is not stopped, and while it holds
            // a position on it.
            if !other.state.is_at_rest() || holds_position(db, other.id).await? {
                blockers.push(Blocker::SamePair {
                    name: other.name,
                    market: other.market_type,
                    pair: other.pair,
                });
                break;
            }
        }
    }

    // RSK-006: until the next UTC day. What the limit holds is kept on the
    // agent, so that a limit that the user raises since does not end it.
    let held = agent.paused_until.filter(|until| *until > now);
    let standing = Standing::read(db, agent, now).await?;
    let reached = standing.daily_loss_reached(agent, &configuration.risk);
    if let Some(until) = held.or_else(|| reached.then(|| limits::next_day(now))) {
        blockers.push(Blocker::DailyLoss { until });
    }

    // COST-006: until the budget has room. It has when its day or month has
    // passed, or when the user has raised or removed it.
    let budgets = budget::Standing::read(db, agent, now).await?;
    blockers.extend(budgets.used_up().map(|budget| Blocker::AiBudget {
        kind: budget.kind,
        used: budget.used(),
        limit: budget.limit,
        until: budget.until,
    }));
    Ok(blockers)
}

/// The team of the agent `agent_id`: for each of the four roles, the model
/// that holds it, if one does (TEAM-003).
pub async fn team(
    db: &impl ConnectionTrait,
    agent_id: i64,
) -> Result<Vec<(Role, Option<provider_model::Model>)>, DbErr> {
    let mut assigned: HashMap<Role, provider_model::Model> = role_assignment::Entity::find()
        .filter(role_assignment::Column::AgentId.eq(agent_id))
        .find_also_related(provider_model::Entity)
        .all(db)
        .await?
        .into_iter()
        .filter_map(|(assignment, model)| Some((assignment.role, model?)))
        .collect();
    Ok(Role::ALL
        .into_iter()
        .map(|role| (role, assigned.remove(&role)))
        .collect())
}

/// How many agents of the user `user_id` have each model in a role, by the
/// number of the model. An archived agent has none: it asks nobody again.
pub async fn on_models(
    db: &impl ConnectionTrait,
    user_id: i64,
) -> Result<HashMap<i64, u64>, DbErr> {
    let held: Vec<(i64, i64)> = role_assignment::Entity::owned_by(user_id)
        .inner_join(agent::Entity)
        .filter(agent::Column::ArchivedAt.is_null())
        .select_only()
        .column(role_assignment::Column::ProviderModelId)
        .column(role_assignment::Column::AgentId)
        .distinct()
        .into_tuple()
        .all(db)
        .await?;
    let mut agents: HashMap<i64, u64> = HashMap::new();
    for (model, _) in held {
        *agents.entry(model).or_default() += 1;
    }
    Ok(agents)
}

/// The models that the agents of the user `user_id` have in a role, each
/// once: its provider, its identifier there and its name. An archived agent
/// has none.
pub async fn chosen_models(
    db: &impl ConnectionTrait,
    user_id: i64,
) -> Result<Vec<(ProviderId, String, String)>, DbErr> {
    role_assignment::Entity::owned_by(user_id)
        .inner_join(agent::Entity)
        .inner_join(provider_model::Entity)
        .filter(agent::Column::ArchivedAt.is_null())
        .select_only()
        .column(provider_model::Column::Provider)
        .column(provider_model::Column::ModelId)
        .column(provider_model::Column::DisplayName)
        .distinct()
        .order_by_asc(provider_model::Column::DisplayName)
        .into_tuple()
        .all(db)
        .await
}

/// Whether the agent `agent_id` holds a position: a trade of it is open.
pub async fn holds_position(db: &impl ConnectionTrait, agent_id: i64) -> Result<bool, DbErr> {
    let open = trade::Entity::find()
        .filter(trade::Column::AgentId.eq(agent_id))
        .filter(trade::Column::ClosedAt.is_null())
        .count(db)
        .await?;
    Ok(open > 0)
}

/// What the audit trail holds about the agent `agent_id`, the newest first
/// and at most `limit` events: its changes of state with their time, cause
/// and actor (AGT-004), and what else was done with it.
pub async fn history(
    db: &impl ConnectionTrait,
    agent_id: i64,
    limit: u64,
) -> Result<Vec<audit_event::Model>, DbErr> {
    about(agent_id).limit(limit).all(db).await
}

/// The events of the audit trail about the agent `agent_id`, the newest
/// first.
fn about(agent_id: i64) -> Select<audit_event::Entity> {
    // Written as the index of the migration writes it.
    let about = Expr::cust("(details -> 'agent')").eq(json!(agent_id));
    audit_event::Entity::find()
        .filter(about)
        .order_by_desc(audit_event::Column::OccurredAt)
        .order_by_desc(audit_event::Column::Id)
}

/// The event of the audit trail that says why `agent` does not run: the one
/// of the change that took it to the state it is in (AGT-004). None for an
/// agent that runs, and for a draft, which was never started.
pub async fn halted_by(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
) -> Result<Option<audit_event::Model>, DbErr> {
    let change = match agent.state {
        State::Draft | State::Running => return Ok(None),
        State::Paused => Action::Pause.recorded_as(),
        State::Stopped => Action::Stop.recorded_as(),
        State::Error => IN_ERROR,
    };
    about(agent.id)
        .filter(audit_event::Column::Action.eq(change))
        .one(db)
        .await
}

/// Why agents are paused, as the audit trail holds it (AGT-004).
pub struct Pause {
    /// The name of the cause.
    pub cause: &'static str,
    /// What the cause is about, by name: the service of a credential, or a
    /// model. An identifier, never an address or a secret. None where the
    /// cause says it all.
    pub about: Option<(&'static str, Value)>,
    /// The user whose action it follows from, or nobody for the service
    /// itself.
    pub actor: Option<i64>,
}

/// Pauses the running agents among `which` and returns them.
///
/// The owner of each is notified (NTF-001), and each change of state is
/// written to the audit trail with its time, cause and actor (AGT-004). `why`
/// tells the owner the cause: it ends the sentence "*agent* is paused: …".
///
/// An agent that does not run is left as it is: only one that runs can be
/// paused.
pub async fn pause_running(
    db: &impl ConnectionTrait,
    which: Condition,
    pause: &Pause,
    why: impl Fn(&agent::Model) -> String,
    now: DateTime<Utc>,
) -> Result<Vec<agent::Model>, DbErr> {
    let change = Change {
        action: Action::Pause,
        cause: pause.cause,
        about: pause.about.clone(),
        actor: pause.actor,
        until: None,
    };
    let paused = change_state(db, which, State::Running, &change, now).await?;
    for agent in &paused {
        let message = format!("{} is paused: {}.", agent.name, why(agent));
        let event = notification::Event::AgentPaused;
        let about = Some((agent.id, agent.mode));
        notifications::notify(db, agent.user_id, about, event, message, now).await?;
    }
    Ok(paused)
}

/// Takes `agent` to the state Error, from wherever it may hold a position:
/// something is wrong with it that the service cannot put right, and its
/// user has to (AGT-004). Says whether it entered the state now.
///
/// It is written to the audit trail with its `cause`, and the owner is
/// notified (NTF-001). `why` tells the owner what is wrong and what to do:
/// it ends the sentence "*agent* is in error: …". The agent runs again when
/// its user starts it.
pub async fn enter_error(
    state: &AppState,
    agent: &agent::Model,
    cause: &'static str,
    why: &str,
    now: DateTime<Utc>,
) -> Result<bool, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, agent.user_id).await?;
    let from = [State::Running, State::Paused, State::Stopped];
    let held = agent::Entity::find_by_id(agent.id)
        .filter(agent::Column::State.is_in(from))
        .lock(LockType::NoKeyUpdate)
        .one(&transaction)
        .await?;
    let Some(held) = held else {
        return Ok(false);
    };
    let was = held.state;
    let mut row: agent::ActiveModel = held.into();
    row.state = Set(State::Error);
    row.updated_at = Set(now);
    row.update(&transaction).await?;
    let details = json!({
        "user": agent.user_id,
        "agent": agent.id,
        "cause": cause,
        "from": was.slug(),
    });
    audit::record(&transaction, None, IN_ERROR, Some(details), now).await?;
    let message = format!("{} is in error: {why}.", agent.name);
    let event = notification::Event::AgentError;
    let about = Some((agent.id, agent.mode));
    notifications::notify(&transaction, agent.user_id, about, event, message, now).await?;
    transaction.commit().await?;
    state.changes.of(agent.user_id);
    tracing::error!(
        user = agent.user_id,
        agent = agent.id,
        cause,
        from = was.slug(),
        to = State::Error.slug(),
        "agent changed state"
    );
    Ok(true)
}

/// What a loss limit did to an agent (RSK-006).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitReached {
    /// The daily loss limit paused it until the next UTC day. Holds when
    /// that begins.
    DailyLoss { until: DateTime<Utc> },
    /// The maximum drawdown stopped it.
    MaxDrawdown,
}

/// Holds the agents of `timeframe` that run or are paused to their loss
/// limits (RSK-006), as their closed trades tell at `now`. Returns how many
/// it paused or stopped.
///
/// One agent's failure holds up no other: it is logged, and the Risk Guard
/// opens no position for an agent that has reached a limit, whatever state
/// it is in.
pub async fn hold_to_loss_limits(
    state: &AppState,
    timeframe: Timeframe,
    now: DateTime<Utc>,
) -> u64 {
    let active = agent::Entity::find()
        .filter(agent::Column::State.is_in([State::Running, State::Paused]))
        .filter(agent::Column::Timeframe.eq(timeframe))
        .filter(agent::Column::ArchivedAt.is_null())
        .order_by_asc(agent::Column::Id)
        .all(&state.db)
        .await;
    let agents = match active {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, %timeframe, "reading the agents to hold to their loss limits");
            return 0;
        }
    };
    let hold = move |state: AppState, agent: agent::Model| async move {
        let (user, id) = (agent.user_id, agent.id);
        // Most have reached nothing: they are not held up for that.
        let reached = match Standing::read(&state.db, &agent, now).await {
            Ok(standing) => {
                let limits = &state.settings.risk;
                standing.daily_loss_reached(&agent, limits)
                    || standing.max_drawdown_reached(&agent, limits)
            }
            Err(error) => {
                tracing::warn!(user, agent = id, %error, "reading the losses of an agent failed");
                return false;
            }
        };
        if !reached {
            return false;
        }
        match apply_loss_limits(&state, user, id, now).await {
            Ok(held) => held.is_some(),
            // The agent changed meanwhile. The next candle close looks again.
            Err(Error::Refused(refusal)) => {
                tracing::debug!(user, agent = id, %refusal, "loss limits not applied");
                false
            }
            Err(error) => {
                tracing::warn!(user, agent = id, %error, "applying the loss limits failed");
                false
            }
        }
    };
    attend(state, agents, hold).await
}

/// Holds the agent `agent_id` of the user `user_id` to its loss limits
/// (RSK-006), as its closed trades tell at `now`, and says what that did.
///
/// - Its maximum drawdown is reached: it is stopped, from running or
///   paused. It runs again only when its user starts it.
/// - Its daily loss limit is reached while it runs: it is paused until the
///   next UTC day, when [`resume_after_daily_loss`] resumes it.
///
/// Each is written to the audit trail with its cause (AGT-004), and the
/// owner is notified (NTF-001). A position stays as it is, under its
/// protective orders. `orders` also calls this when a trade closes.
pub async fn apply_loss_limits(
    state: &AppState,
    user_id: i64,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<Option<LimitReached>, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user_id).await?;
    let agent = hold_agent(&transaction, user_id, agent_id).await?;
    let risk = &state.settings.risk;
    let standing = Standing::read(&transaction, &agent, now).await?;
    let this = Condition::all().add(agent::Column::Id.eq(agent.id));
    let active = matches!(agent.state, State::Running | State::Paused);

    let (reached, change, message) = if active && standing.max_drawdown_reached(&agent, risk) {
        let change = Change {
            action: Action::Stop,
            cause: MAX_DRAWDOWN,
            about: None,
            actor: None,
            until: None,
        };
        let message = format!(
            "{} is stopped: its drawdown is {}% of its allocated capital, and its maximum \
             drawdown is {}%. It runs again only when you start it.",
            agent.name,
            settings::written(standing.drawdown_percent(&agent)),
            settings::written(limits::max_drawdown_limit(&agent, risk)),
        );
        (LimitReached::MaxDrawdown, change, message)
    } else if agent.state == State::Running && standing.daily_loss_reached(&agent, risk) {
        let until = limits::next_day(now);
        let change = Change {
            action: Action::Pause,
            cause: DAILY_LOSS_LIMIT,
            about: Some((
                "until",
                json!(until.to_rfc3339_opts(SecondsFormat::Secs, true)),
            )),
            actor: None,
            until: Some(until),
        };
        let message = format!(
            "{} is paused until {}: it has lost {}% of its allocated capital in this UTC day, \
             and its daily loss limit is {}%.",
            agent.name,
            midnight(until),
            settings::written(standing.loss_today_percent(&agent)),
            settings::written(limits::daily_loss_limit(&agent, risk)),
        );
        (LimitReached::DailyLoss { until }, change, message)
    } else {
        return Ok(None);
    };
    change_state(&transaction, this, agent.state, &change, now).await?;
    let event = notification::Event::RiskLimit;
    let about = Some((agent.id, agent.mode));
    notifications::notify(&transaction, user_id, about, event, message, now).await?;
    transaction.commit().await?;
    state.changes.of(user_id);
    Ok(Some(reached))
}

/// Resumes the agents that the daily loss limit paused, once the UTC day in
/// which they reached it has passed (RSK-006). Returns how many it resumed.
///
/// `timeframe`: those of one timeframe, at its candle close. None: all of
/// them, at start-up, so that a midnight that the service missed is made up
/// for.
///
/// An agent runs only if nothing stands in its way (AGT-005): one that
/// cannot run stays paused, and its owner is told why.
pub async fn resume_after_daily_loss(
    state: &AppState,
    timeframe: Option<Timeframe>,
    now: DateTime<Utc>,
) -> u64 {
    let mut due = agent::Entity::find()
        .filter(agent::Column::State.eq(State::Paused))
        .filter(agent::Column::PausedUntil.lte(now))
        .filter(agent::Column::ArchivedAt.is_null())
        .order_by_asc(agent::Column::Id);
    if let Some(timeframe) = timeframe {
        due = due.filter(agent::Column::Timeframe.eq(timeframe));
    }
    let agents = match due.all(&state.db).await {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, "reading the agents to resume after their daily loss limit");
            return 0;
        }
    };
    let resume = move |state: AppState, agent: agent::Model| async move {
        let (user, id) = (agent.user_id, agent.id);
        match resume_when_due(&state, user, id, now).await {
            Ok(resumed) => resumed,
            // The agent, or its account, changed meanwhile.
            Err(Error::Refused(refusal)) => {
                tracing::debug!(user, agent = id, %refusal, "not resumed after its daily loss");
                false
            }
            Err(error) => {
                tracing::warn!(user, agent = id, %error, "resuming after a daily loss failed");
                false
            }
        }
    };
    attend(state, agents, resume).await
}

/// Resumes the agent `agent_id` of the user `user_id`, if the daily loss
/// limit paused it and its day has passed at `now`, and says whether it
/// runs again.
async fn resume_when_due(
    state: &AppState,
    user_id: i64,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<bool, Error> {
    let transaction = state.db.begin().await?;
    let account = hold_account(&transaction, user_id).await?;
    // ADM-001: nothing of a suspended account runs. The agent is looked at
    // again at every candle close of its timeframe, and is resumed at the
    // first one after its account is reactivated.
    if account.suspended_at.is_some() {
        return Ok(false);
    }
    let agent = hold_agent(&transaction, user_id, agent_id).await?;
    let due = agent.paused_until.is_some_and(|until| until <= now);
    if agent.state != State::Paused || !due {
        return Ok(false);
    }
    hold_places(&transaction).await?;
    let in_the_way = blockers(&transaction, &state.settings, &agent, now).await?;
    if in_the_way.is_empty() {
        let change = Change {
            action: Action::Resume,
            cause: NEXT_UTC_DAY,
            about: None,
            actor: None,
            until: None,
        };
        let this = Condition::all().add(agent::Column::Id.eq(agent.id));
        change_state(&transaction, this, State::Paused, &change, now).await?;
        transaction.commit().await?;
        state.changes.of(agent.user_id);
        return Ok(true);
    }
    // It stays paused, and is not looked at again: its user resumes it
    // once nothing is in its way. Unless it is the limit again, by a
    // position that closed since midnight: then until the day after.
    let again = in_the_way.iter().find_map(|blocker| match blocker {
        Blocker::DailyLoss { until } => Some(*until),
        _ => None,
    });
    let (name, about) = (agent.name.clone(), Some((agent.id, agent.mode)));
    let mut row: agent::ActiveModel = agent.into();
    row.paused_until = Set(again);
    row.updated_at = Set(now);
    row.update(&transaction).await?;
    let mut message = format!(
        "{name} stays paused. The day in which it reached its daily loss limit has passed, but \
         it cannot run as it is."
    );
    for blocker in &in_the_way {
        message.push(' ');
        message.push_str(&blocker.to_string());
    }
    let event = notification::Event::AgentPaused;
    notifications::notify(&transaction, user_id, about, event, message, now).await?;
    transaction.commit().await?;
    state.changes.of(user_id);
    Ok(false)
}

/// What holding an agent to its AI budgets came to (COST-006).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgeted {
    /// Where the agent stands against its budgets.
    pub level: Level,
    /// The budget that is used up, if one is: the daily one, if both are.
    pub used_up: Option<budget::Kind>,
    /// Whether the agent was paused now.
    pub paused: bool,
}

/// Holds the running agents of `timeframe` that have an AI budget to it
/// (COST-006), as the records of their calls tell at `now`. Returns how many
/// it paused.
///
/// One agent's failure holds up no other: it is logged, and a cycle looks
/// again after each of its calls.
pub async fn hold_to_ai_budgets(state: &AppState, timeframe: Timeframe, now: DateTime<Utc>) -> u64 {
    let with_a_budget = Condition::any()
        .add(agent::Column::DailyAiBudget.is_not_null())
        .add(agent::Column::MonthlyAiBudget.is_not_null());
    let running = agent::Entity::find()
        .filter(agent::Column::State.eq(State::Running))
        .filter(agent::Column::Timeframe.eq(timeframe))
        .filter(agent::Column::ArchivedAt.is_null())
        .filter(with_a_budget)
        .order_by_asc(agent::Column::Id)
        .all(&state.db)
        .await;
    let agents = match running {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, %timeframe, "reading the agents to hold to their AI budgets");
            return 0;
        }
    };
    let hold = move |state: AppState, agent: agent::Model| async move {
        let (user, id) = (agent.user_id, agent.id);
        match apply_ai_budgets(&state, user, id, now).await {
            Ok(budgeted) => budgeted.paused,
            // The agent, or its account, changed meanwhile.
            Err(Error::Refused(refusal)) => {
                tracing::debug!(user, agent = id, %refusal, "AI budgets not applied");
                false
            }
            Err(error) => {
                tracing::warn!(user, agent = id, %error, "applying the AI budgets failed");
                false
            }
        }
    };
    attend(state, agents, hold).await
}

/// Holds the agent `agent_id` of the user `user_id` to its AI budgets
/// (COST-006), as the records of its calls tell at `now`, and says where it
/// stands against them.
///
/// - It has used 80% of a budget: its user is told, once in the UTC day of a
///   daily budget and once in the UTC month of a monthly one.
/// - It has used up a budget while it runs: it is paused. The pause is
///   written to the audit trail with its cause (AGT-004), and its user is
///   told (NTF-001). A position stays as it is, under its protective orders
///   at the exchange: nothing is closed and no order is cancelled. The agent
///   runs again when its user resumes it, which [`blockers`] refuses until
///   the budget has room.
///
/// A budget counts the cost that is known. What the user is told says how
/// many calls have none (COST-003).
pub async fn apply_ai_budgets(
    state: &AppState,
    user_id: i64,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<Budgeted, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user_id).await?;
    let agent = hold_agent(&transaction, user_id, agent_id).await?;
    let standing = budget::Standing::read(&transaction, &agent, now).await?;
    let level = standing.level();
    if level == Level::Within {
        return Ok(Budgeted {
            level,
            used_up: None,
            paused: false,
        });
    }
    let used_of = |budget: &budget::Budget| {
        format!(
            "{} of its {} AI budget of {} in {}",
            usd(budget.used()),
            budget.kind,
            usd(budget.limit),
            budget.kind.period(),
        )
    };
    // COST-003: what a budget does not count, it says.
    let not_counted = |unpriced: u64| match unpriced {
        0 => String::new(),
        1 => " 1 call of unknown cost is not counted.".to_owned(),
        calls => format!(" {calls} calls of unknown cost are not counted."),
    };
    let event = notification::Event::BudgetThreshold;

    let used_up: Vec<&budget::Budget> = standing.used_up().collect();
    let paused = agent.state == State::Running && !used_up.is_empty();
    if let (true, Some(first)) = (paused, used_up.first()) {
        let change = Change {
            action: Action::Pause,
            cause: AI_BUDGET,
            about: Some(("budget", json!(first.kind.slug()))),
            actor: None,
            until: None,
        };
        let this = Condition::all().add(agent::Column::Id.eq(agent.id));
        change_state(&transaction, this, State::Running, &change, now).await?;
        let used: Vec<String> = used_up.iter().map(|budget| used_of(budget)).collect();
        let until = used_up.iter().map(|budget| budget.until).max();
        let unpriced = used_up.iter().map(|budget| budget.spent.unpriced_calls);
        let message = format!(
            "{} is paused: it has used {}. A position that it holds stays open, under its \
             protective orders at the exchange. It can run again on {}, or once you raise or \
             remove the budget.{}",
            agent.name,
            catalog::in_words(&used),
            midnight(until.unwrap_or(first.until)),
            not_counted(unpriced.max().unwrap_or(0)),
        );
        let about = Some((agent.id, agent.mode));
        notifications::notify(&transaction, user_id, about, event, message, now).await?;
    }

    // Told once in the period of a budget. The pause told of a budget that
    // is used up.
    let mut told = agent::Entity::update_many().filter(agent::Column::Id.eq(agent.id));
    let mut any_told = false;
    for budget in &standing.budgets {
        let reached = budget.level();
        if reached == Level::Within || budget.kind.was_told(&agent, now) {
            continue;
        }
        let column = match budget.kind {
            budget::Kind::Daily => agent::Column::DailyBudgetWarnedAt,
            budget::Kind::Monthly => agent::Column::MonthlyBudgetWarnedAt,
        };
        told = told.col_expr(column, Expr::value(Some(now)));
        any_told = true;
        if paused && reached == Level::UsedUp {
            continue;
        }
        let then = match reached {
            Level::UsedUp => "It does not run until the budget has room.",
            _ => "At 100% it is paused.",
        };
        let message = format!(
            "{} has used {}: {}%. {then}{}",
            agent.name,
            used_of(budget),
            budget.percent(),
            not_counted(budget.spent.unpriced_calls),
        );
        let about = Some((agent.id, agent.mode));
        notifications::notify(&transaction, user_id, about, event, message, now).await?;
    }
    if any_told {
        told.exec(&transaction).await?;
    }
    transaction.commit().await?;
    if any_told || paused {
        state.changes.of(user_id);
    }
    Ok(Budgeted {
        level,
        used_up: used_up.first().map(|budget| budget.kind),
        paused,
    })
}

/// A change of state, as the audit trail holds it (AGT-004).
struct Change {
    action: Action,
    /// The name of the cause.
    cause: &'static str,
    /// What the cause is about, by name. An identifier, never an address or
    /// a secret.
    about: Option<(&'static str, Value)>,
    /// The user whose action it is or follows from, or nobody for the
    /// service itself.
    actor: Option<i64>,
    /// Until when the daily loss limit holds the agent paused (RSK-006).
    /// None for every change but that pause.
    until: Option<DateTime<Utc>>,
}

/// Takes the agents among `which` that are in the state `from` to the state
/// that the action leads to, and returns them as they are then.
///
/// Every change of state goes through here, and each is written to the
/// audit trail with its time, cause and actor (AGT-004). An agent that is
/// not in the state `from` is left as it is.
async fn change_state(
    db: &impl ConnectionTrait,
    which: Condition,
    from: State,
    change: &Change,
    now: DateTime<Utc>,
) -> Result<Vec<agent::Model>, DbErr> {
    let action = change.action;
    let mut update = agent::Entity::update_many()
        .col_expr(agent::Column::State, Expr::value(action.leads_to()))
        .col_expr(agent::Column::UpdatedAt, Expr::value(now));
    // RSK-006: a stop keeps what the daily loss limit holds, so that a stop
    // and a start do not end the pause before its day has passed. Whatever
    // lets the agent run ends it.
    if action != Action::Stop {
        update = update.col_expr(agent::Column::PausedUntil, Expr::value(change.until));
    }
    let changed = update
        .filter(agent::Column::State.eq(from))
        .filter(which)
        .exec_with_returning(db)
        .await?;

    for agent in &changed {
        let mut details = json!({
            "user": agent.user_id,
            "agent": agent.id,
            "cause": change.cause,
        });
        // Where the action has one source, its name says where the agent
        // came from.
        if action.sources().len() > 1 {
            details["from"] = json!(from.slug());
        }
        if let Some((about, value)) = &change.about {
            details[*about] = value.clone();
        }
        audit::record(db, change.actor, action.recorded_as(), Some(details), now).await?;
        tracing::info!(
            user = agent.user_id,
            agent = agent.id,
            cause = change.cause,
            from = from.slug(),
            to = action.leads_to().slug(),
            "agent changed state"
        );
    }
    Ok(changed)
}

/// Stops the agents of the user `user_id` that are in one of the states
/// `from`, and returns how many.
async fn stop_each(
    db: &impl ConnectionTrait,
    user_id: i64,
    from: &[State],
    cause: &'static str,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let change = Change {
        action: Action::Stop,
        cause,
        about: None,
        actor,
        until: None,
    };
    let mut stopped = 0;
    for state in from {
        let of_the_user = Condition::all().add(agent::Entity::OWNER.eq(user_id));
        let these = change_state(db, of_the_user, *state, &change, now).await?;
        stopped += these.len() as u64;
    }
    Ok(stopped)
}

/// Holds the account of the user `user_id` until the transaction ends, and
/// returns it as it is now. An account that is deleted has no agents to
/// change (ACC-007).
///
/// Every transaction that changes an agent of a user starts here, after the
/// models it names. One user's changes wait for each other, for a change of
/// the user's credentials and for the deletion of the account.
async fn hold_account(db: &impl ConnectionTrait, user_id: i64) -> Result<user::Model, Error> {
    let account = user::Entity::find_by_id(user_id)
        .filter(user::Column::DeletedAt.is_null())
        .lock(LockType::NoKeyUpdate)
        .one(db)
        .await?;
    account.ok_or_else(|| Refusal::NoAccount.into())
}

/// Holds the places of the running agents until the transaction ends
/// (PRF-005): of two agents that are started at the same moment, the second
/// counts the first, so they do not both take the last place that the
/// service has.
///
/// Whatever lets an agent run takes this before it counts ([`blockers`]),
/// and after the account and the agent.
async fn hold_places(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    let lock = format!(
        "SELECT pg_advisory_xact_lock({})",
        db::RUNNING_AGENTS_LOCK_KEY
    );
    db.execute_unprepared(&lock).await?;
    Ok(())
}

/// Holds the agent `agent_id` of the user `user_id` until the transaction
/// ends, and returns it as it is now. Another user's agent is no agent
/// (ACC-004), and an archived one takes no action.
async fn hold_agent(
    db: &impl ConnectionTrait,
    user_id: i64,
    agent_id: i64,
) -> Result<agent::Model, Error> {
    let agent = agent::Entity::owned_by(user_id)
        .filter(agent::Column::Id.eq(agent_id))
        .lock(LockType::NoKeyUpdate)
        .one(db)
        .await?
        .ok_or(Refusal::NoAgent)?;
    if agent.archived_at.is_some() {
        return Err(Refusal::Archived.into());
    }
    Ok(agent)
}

/// The agent `agent_id` of the user `user_id`, archived or not.
async fn find(
    db: &impl ConnectionTrait,
    user_id: i64,
    agent_id: i64,
) -> Result<agent::Model, Error> {
    let agent = agent::Entity::owned_by(user_id)
        .filter(agent::Column::Id.eq(agent_id))
        .one(db)
        .await?;
    agent.ok_or_else(|| Refusal::NoAgent.into())
}

/// Holds the catalog models that `settings` names as they are until the
/// transaction ends, and returns them by identifier. A model that the
/// catalog does not hold, or that its provider no longer lists, is refused
/// for its role (TEAM-003, CAT-007).
async fn hold_models(
    db: &impl ConnectionTrait,
    settings: &Settings,
) -> Result<HashMap<i64, provider_model::Model>, Error> {
    let held = hold_these(db, settings.models.iter().map(|(_, model)| *model)).await?;
    for (role, model) in &settings.models {
        let usable = held
            .get(model)
            .is_some_and(|model| model.status.is_usable());
        if !usable {
            return Err(Invalid::Model(*role).into());
        }
    }
    Ok(held)
}

/// Holds the catalog models `named` as they are until the transaction ends,
/// and returns those that the catalog holds, by identifier.
async fn hold_these(
    db: &impl ConnectionTrait,
    named: impl IntoIterator<Item = i64>,
) -> Result<HashMap<i64, provider_model::Model>, DbErr> {
    let named: BTreeSet<i64> = named.into_iter().collect();
    let held = provider_model::Entity::find()
        .filter(provider_model::Column::Id.is_in(named))
        .order_by_asc(provider_model::Column::Id)
        .lock_shared()
        .all(db)
        .await?;
    Ok(held.into_iter().map(|model| (model.id, model)).collect())
}

/// Refuses a team in which one provider holds more than one role, unless the
/// user chose that (TEAM-008). `models` holds the models that the settings
/// name.
fn check_shared(
    settings: &Settings,
    models: &HashMap<i64, provider_model::Model>,
) -> Result<(), Error> {
    if settings.same_provider {
        return Ok(());
    }
    let providers = settings
        .models
        .iter()
        .filter_map(|(_, model)| Some(models.get(model)?.provider));
    match team::shared_provider(providers) {
        Some(provider) => Err(Invalid::SameProvider(provider.into()).into()),
        None => Ok(()),
    }
}

/// Refuses to give one of `roles` its model while the user `user_id` holds
/// no valid key for the provider of that model (TEAM-005). `models` holds
/// the models that the roles name.
///
/// The caller holds the account, so no key of the user changes meanwhile.
async fn check_keys(
    db: &impl ConnectionTrait,
    user_id: i64,
    roles: &[(Role, i64)],
    models: &HashMap<i64, provider_model::Model>,
) -> Result<(), Error> {
    if roles.is_empty() {
        return Ok(());
    }
    let keys = team::valid_keys(db, user_id).await?;
    for (role, model) in roles {
        let Some(model) = models.get(model) else {
            continue;
        };
        if !keys.contains(&model.provider) {
            let (role, service) = (*role, model.provider.into());
            return Err(Invalid::NoValidKey { role, service }.into());
        }
    }
    Ok(())
}

/// Refuses a change to an agent that runs if it put something in the way of
/// it running (AGT-005), with what it put there. `before` holds what was in
/// its way already, which is not held against the change.
async fn nothing_put_in_the_way(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    agent: &agent::Model,
    before: &[Blocker],
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let mut put_there = blockers(db, configuration, agent, now).await?;
    put_there.retain(|blocker| !before.contains(blocker));
    if put_there.is_empty() {
        Ok(())
    } else {
        Err(Refusal::Blocked(put_there).into())
    }
}

/// The agents of the user `user_id` that are not archived.
fn not_archived(user_id: i64) -> sea_orm::Select<agent::Entity> {
    agent::Entity::owned_by(user_id).filter(agent::Column::ArchivedAt.is_null())
}

/// Refuses one more agent for an account that has as many as it may
/// (AGT-011). An archived agent is not counted.
async fn room_for_one_more(
    db: &impl ConnectionTrait,
    limits: &config::LimitSettings,
    user_id: i64,
) -> Result<(), Error> {
    let limit = limits.agents_per_user.get();
    if not_archived(user_id).count(db).await? >= u64::from(limit) {
        return Err(Refusal::TooManyAgents(limit).into());
    }
    Ok(())
}

/// A new agent of the user `user_id`, before its settings: a draft that
/// trades on paper (AGT-006).
fn new_agent(user_id: i64, now: DateTime<Utc>) -> agent::ActiveModel {
    agent::ActiveModel {
        user_id: Set(user_id),
        mode: Set(Mode::Paper),
        automatic_roles: Set(false),
        experience_in_prompts: Set(true),
        lessons_in_prompts: Set(true),
        entries_in_prompts: Set(true),
        stop_losses_in_prompts: Set(true),
        take_profits_in_prompts: Set(true),
        actions_in_prompts: Set(true),
        daily_budget_warned_at: Set(None),
        monthly_budget_warned_at: Set(None),
        state: Set(State::Draft),
        archived_at: Set(None),
        paused_until: Set(None),
        drawdown_from: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
}

/// The name of a copy of the agent named `name`, no longer than a name may
/// be.
fn copy_name(name: &str) -> String {
    format!("Copy of {name}")
        .chars()
        .take(settings::LONGEST_NAME)
        .collect()
}

/// Gives each of the roles its model, in place of the one it had (TEAM-003).
async fn assign(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    models: &[(Role, i64)],
) -> Result<(), DbErr> {
    if models.is_empty() {
        return Ok(());
    }
    let assignments = models
        .iter()
        .map(|(role, model)| role_assignment::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            role: Set(*role),
            provider_model_id: Set(*model),
            ..Default::default()
        });
    let replace = OnConflict::columns([
        role_assignment::Column::AgentId,
        role_assignment::Column::Role,
    ])
    .update_column(role_assignment::Column::ProviderModelId)
    .to_owned();
    role_assignment::Entity::insert_many(assignments)
        .on_conflict(replace)
        .exec(db)
        .await?;
    Ok(())
}

/// Refuses a change of the mode of `agent` to `mode` unless the agent is
/// stopped and holds no position: what it holds was opened in its mode.
async fn check_mode_change(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    mode: Mode,
) -> Result<(), Error> {
    if agent.mode == mode {
        return Err(Refusal::AlreadyIn(mode).into());
    }
    let position = holds_position(db, agent.id).await?;
    if !Changeable::of(agent.state, position).market {
        return Err(Refusal::ModeFixed.into());
    }
    Ok(())
}

async fn set_mode(
    db: &impl ConnectionTrait,
    agent: agent::Model,
    mode: Mode,
    now: DateTime<Utc>,
) -> Result<agent::Model, DbErr> {
    let mut row: agent::ActiveModel = agent.into();
    row.mode = Set(mode);
    row.updated_at = Set(now);
    row.update(db).await
}

#[cfg(test)]
pub mod tests {
    use std::sync::Arc;

    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{DatabaseConnection, Iterable};

    use super::*;
    use crate::{
        config::{Secret, Settings as Configuration},
        credentials,
        db::{entity::ai_call, testing},
        exchange::{
            KeyPermissions, Listing,
            fake::{self, Answer as ExchangeAnswer, TRADING},
        },
        provider::ProviderId,
        testutil::{self, Fakes},
    };

    // Keys of the shape that the services give out. None opens anything.
    pub const BINANCE_KEY: &str =
        "vmPUZE6mv9SD5VNHk4HlWFsOr6aKE2zvsw0MuIgwCIPy6utIco14y7Ju91duEh8A";
    pub const BINANCE_SECRET: &str =
        "NhqPtmdSJYdKjVHjA7PZj4Mge3R5YNiP1e3UZjInClVN65XAbvqqM6A7H5fATj0j";
    pub const PROVIDER_KEY: &str = "sk-test-0123456789abcdefghijklmnopqrstuv";

    /// The services whose models hold the roles of [`catalog`], in the order
    /// of the roles.
    pub const PROVIDERS: [Service; 4] = [
        Service::Gemini,
        Service::Grok,
        Service::Gpt,
        Service::Claude,
    ];

    pub fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    fn later() -> DateTime<Utc> {
        at(1)
    }

    /// So many hours after [`now`].
    fn at(hours: i64) -> DateTime<Utc> {
        now() + TimeDelta::hours(hours)
    }

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// Why `result` was refused.
    fn refusal<T>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            Err(error) => panic!("failed: {error}"),
            Ok(_) => panic!("was not refused"),
        }
    }

    /// A service on a scratch schema, with the configuration file `text`.
    pub async fn service_with(text: &str) -> (AppState, Fakes) {
        let (state, fakes) = testutil::state_with_fakes();
        let state = AppState {
            settings: Arc::new(Configuration::parse(text).unwrap()),
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..state
        };
        (state, fakes)
    }

    pub async fn service() -> (AppState, Fakes) {
        service_with(&testutil::config_text()).await
    }

    /// The configuration file with `setting` in place of what the template
    /// holds for it.
    pub fn config_with(template: &str, setting: &str) -> String {
        let text = testutil::config_text();
        assert!(text.contains(template), "{template}");
        text.replace(template, setting)
    }

    /// The same service after a restart with the configuration file `text`.
    pub fn restarted(state: &AppState, text: &str) -> AppState {
        AppState {
            settings: Arc::new(Configuration::parse(text).unwrap()),
            ..state.clone()
        }
    }

    /// Puts the model `id` of `provider` into the catalog.
    pub async fn model(
        db: &DatabaseConnection,
        provider: ProviderId,
        id: &str,
    ) -> provider_model::Model {
        provider_model::ActiveModel {
            provider: Set(provider),
            model_id: Set(id.to_owned()),
            display_name: Set(format!("{id} (test)")),
            status: Set(provider_model::Status::Active),
            structured_output: Set(Some(true)),
            live_search: Set(Some(false)),
            context_tokens: Set(None),
            first_seen_at: Set(now()),
            last_seen_at: Set(now()),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    /// Puts a model of each provider into the catalog, and returns them in
    /// the order of the roles: each is of the provider that the template
    /// gives that role.
    pub async fn catalog(db: &DatabaseConnection) -> [provider_model::Model; 4] {
        [
            model(db, ProviderId::Gemini, "gemini-test-1").await,
            model(db, ProviderId::Grok, "grok-test-1").await,
            model(db, ProviderId::Gpt, "gpt-test-1").await,
            model(db, ProviderId::Claude, "claude-test-1").await,
        ]
    }

    /// Stores a key of `user` for each of `services`, as the Credentials
    /// page does.
    pub async fn keys(state: &AppState, user: &user::Model, services: &[Service]) {
        for service in services {
            let (key, secret) = match service {
                Service::Binance => (BINANCE_KEY, BINANCE_SECRET),
                _ => (PROVIDER_KEY, ""),
            };
            let (key, secret) = (Secret::new(key), Secret::new(secret));
            credentials::save(state, user, *service, &key, &secret, now())
                .await
                .unwrap();
        }
    }

    /// A form that is filled in, with the models `team` for the roles.
    pub fn form(state: &AppState, team: &[provider_model::Model; 4]) -> Submitted {
        let mut submitted = settings::tests::filled(&state.settings.risk);
        for (role, model) in Role::ALL.into_iter().zip(team) {
            *submitted.model_mut(role) = model.id.to_string();
        }
        submitted
    }

    /// A user with a key for every provider, the catalog, and one agent of
    /// the user: all that an agent on paper needs to run.
    pub struct Ready {
        pub user: user::Model,
        pub team: [provider_model::Model; 4],
        pub agent: agent::Model,
    }

    pub async fn ready(state: &AppState) -> Ready {
        let user = testing::account(&state.db, "ada", now()).await;
        let team = catalog(&state.db).await;
        keys(state, &user, &PROVIDERS).await;
        let agent = create(state, &user, &form(state, &team), now())
            .await
            .unwrap();
        Ready { user, team, agent }
    }

    /// Another agent of `user`, named `name`.
    async fn another(
        state: &AppState,
        ready: &Ready,
        user: &user::Model,
        name: &str,
    ) -> agent::Model {
        let submitted = Submitted {
            name: name.to_owned(),
            ..form(state, &ready.team)
        };
        create(state, user, &submitted, now()).await.unwrap()
    }

    pub async fn set_state(db: &DatabaseConnection, agent: &agent::Model, state: State) {
        let mut changed: agent::ActiveModel = agent.clone().into();
        changed.state = Set(state);
        changed.update(db).await.unwrap();
    }

    async fn reload(db: &DatabaseConnection, agent: &agent::Model) -> agent::Model {
        let found = agent::Entity::find_by_id(agent.id).one(db).await.unwrap();
        found.expect("the agent exists")
    }

    async fn state_of(db: &DatabaseConnection, agent: &agent::Model) -> State {
        reload(db, agent).await.state
    }

    /// How many agents the user has that are not archived, and how many of
    /// the user's agents run: the two numbers that are limited (AGT-011).
    async fn in_use(db: &DatabaseConnection, user: &user::Model) -> (u64, u64) {
        let agents = not_archived(user.id).count(db).await.unwrap();
        let running = agent::Entity::owned_by(user.id)
            .filter(agent::Column::State.eq(State::Running))
            .count(db)
            .await
            .unwrap();
        (agents, running)
    }

    /// Opens a position of `agent`.
    pub async fn open_trade(db: &DatabaseConnection, agent: &agent::Model) -> trade::Model {
        trade::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            mode: Set(agent.mode),
            market_type: Set(agent.market_type),
            pair: Set(agent.pair.clone()),
            direction: Set(trade::Direction::Long),
            entry_decision_id: Set(None),
            strategist_model_id: Set(None),
            risk_reviewer_model_id: Set(None),
            quantity: Set(decimal("0.015")),
            entry_price: Set(decimal("67123.4")),
            exit_price: Set(None),
            result: Set(None),
            fees: Set(decimal("0.4")),
            funding: Set(decimal("0")),
            opened_at: Set(now()),
            closed_at: Set(None),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    /// A trade of `agent` that closed at `closed_at` with `result`, before
    /// fees of 0.4 and funding of 0.1.
    pub async fn closed_trade(
        db: &DatabaseConnection,
        agent: &agent::Model,
        closed_at: DateTime<Utc>,
        result: &str,
    ) -> trade::Model {
        let mut closed: trade::ActiveModel = open_trade(db, agent).await.into();
        closed.opened_at = Set(closed_at - TimeDelta::hours(1));
        closed.closed_at = Set(Some(closed_at));
        closed.exit_price = Set(Some(decimal("66000")));
        closed.result = Set(Some(decimal(result)));
        closed.funding = Set(decimal("0.1"));
        closed.update(db).await.unwrap()
    }

    /// Records an AI call for `agent` at `called_at` that cost `cost` US
    /// dollars, or whose cost is not known.
    pub async fn called(
        db: &DatabaseConnection,
        agent: &agent::Model,
        called_at: DateTime<Utc>,
        cost: Option<&str>,
    ) -> ai_call::Model {
        ai_call::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(Some(agent.id)),
            decision_id: Set(None),
            purpose: Set(ai_call::Purpose::Decision),
            role: Set(Some(Role::Strategist)),
            provider: Set(ProviderId::Gpt),
            provider_model_id: Set(None),
            cost: Set(cost.map(decimal)),
            outcome: Set(ai_call::Outcome::Succeeded),
            called_at: Set(called_at),
            response_ms: Set(1200),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    /// The notifications so far, oldest first: the agent, the event and the
    /// message of each.
    async fn notified(db: &DatabaseConnection) -> Vec<(Option<i64>, notification::Event, String)> {
        notification::Entity::find()
            .order_by_asc(notification::Column::Id)
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|told| (told.agent_id, told.event, told.message))
            .collect()
    }

    /// CAT-002: the Models page tells how many agents of its user have a
    /// model in a role. Two roles of one agent are one, an archived agent is
    /// none, and another user's agents are nobody's business.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_model_is_counted_once_for_each_agent_that_has_it() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let ready = ready(&state).await;
        let [gemini, grok, gpt, claude] = ready.team.clone().map(|model| model.id);
        let second = another(&state, &ready, &ready.user, "Second").await;
        let mut twice: role_assignment::ActiveModel = role_assignment::Entity::find()
            .filter(role_assignment::Column::AgentId.eq(second.id))
            .filter(role_assignment::Column::Role.eq(Role::RiskReviewer))
            .one(&state.db)
            .await
            .unwrap()
            .unwrap()
            .into();
        twice.provider_model_id = Set(gpt);
        twice.update(&state.db).await.unwrap();
        let third = another(&state, &ready, &ready.user, "Third").await;
        archive(&state, &ready.user, third.id, now()).await.unwrap();

        let counted = on_models(&state.db, ready.user.id).await.unwrap();
        let expected = [(gemini, 2), (grok, 2), (gpt, 2), (claude, 1)];
        assert_eq!(counted, HashMap::from(expected));
        let nobody = on_models(&state.db, ready.user.id + 1).await.unwrap();
        assert!(nobody.is_empty());
    }

    async fn close_trade(db: &DatabaseConnection, trade: trade::Model) {
        let mut closed: trade::ActiveModel = trade.into();
        closed.closed_at = Set(Some(later()));
        closed.update(db).await.unwrap();
    }

    pub async fn set_validity(
        db: &DatabaseConnection,
        user: &user::Model,
        service: Service,
        validity: ValidationState,
    ) {
        credential::Entity::update_many()
            .col_expr(credential::Column::ValidationState, Expr::value(validity))
            .filter(credential::Entity::OWNER.eq(user.id))
            .filter(credential::Column::Service.eq(service))
            .exec(db)
            .await
            .unwrap();
    }

    pub async fn set_status(
        db: &DatabaseConnection,
        model: &provider_model::Model,
        status: provider_model::Status,
    ) {
        let mut changed: provider_model::ActiveModel = model.clone().into();
        changed.status = Set(status);
        changed.update(db).await.unwrap();
    }

    /// The models that hold the roles of `agent`, in the order of the roles.
    async fn models_of(db: &DatabaseConnection, agent: &agent::Model) -> Vec<Option<i64>> {
        let team = team(db, agent.id).await.unwrap();
        team.into_iter()
            .map(|(_, model)| model.map(|model| model.id))
            .collect()
    }

    type Event = (String, Option<i64>, DateTime<Utc>, Value);

    /// What the audit trail holds about agents, in the order it was written.
    async fn audited(db: &DatabaseConnection) -> Vec<Event> {
        let about_agents = Condition::any()
            .add(audit_event::Column::Action.starts_with("agent_"))
            .add(audit_event::Column::Action.eq("risk_acknowledged"));
        audit_event::Entity::find()
            .filter(about_agents)
            .order_by_asc(audit_event::Column::Id)
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| {
                let details = event.details.unwrap_or_default();
                (
                    event.action,
                    event.actor_user_id,
                    event.occurred_at,
                    details,
                )
            })
            .collect()
    }

    fn event(action: &str, actor: &user::Model, at: DateTime<Utc>, details: Value) -> Event {
        (action.to_owned(), Some(actor.id), at, details)
    }

    const CONSENT: Consent = Consent {
        confirmed: true,
        acknowledged: true,
    };

    /// AGT-004: an action leads from some states to one, and from no other.
    #[test]
    fn an_action_is_taken_from_its_states_and_no_others() {
        use Action::{Pause, Resume, Start, Stop};
        use State::{Draft, Error, Paused, Running, Stopped};
        let table = [
            (Start, Draft, Some(Running)),
            (Start, Running, None),
            (Start, Paused, None),
            (Start, Stopped, Some(Running)),
            (Start, Error, Some(Running)),
            (Pause, Draft, None),
            (Pause, Running, Some(Paused)),
            (Pause, Paused, None),
            (Pause, Stopped, None),
            (Pause, Error, None),
            (Resume, Draft, None),
            (Resume, Running, None),
            (Resume, Paused, Some(Running)),
            (Resume, Stopped, None),
            (Resume, Error, None),
            (Stop, Draft, None),
            (Stop, Running, Some(Stopped)),
            (Stop, Paused, Some(Stopped)),
            (Stop, Stopped, None),
            (Stop, Error, Some(Stopped)),
        ];
        assert_eq!(table.len(), Action::ALL.len() * State::iter().count());
        for (action, from, to) in table {
            assert_eq!(action.from(from), to, "{action} from {from}");
        }
        // No action leads to a draft or to an error: an agent is a draft
        // until it first runs, and only the service finds an error.
        for action in Action::ALL {
            assert!(![Draft, Error].contains(&action.leads_to()), "{action}");
        }
        let names = Action::ALL.map(|action| (action.slug(), action.recorded_as()));
        assert_eq!(
            names,
            [
                ("start", "agent_started"),
                ("pause", "agent_paused"),
                ("resume", "agent_resumed"),
                ("stop", "agent_stopped"),
            ]
        );
    }

    /// AGT-007, AGT-010.
    #[test]
    fn what_of_an_agent_can_change_follows_its_state_and_its_position() {
        for state in State::iter() {
            let at_rest = matches!(state, State::Draft | State::Stopped);
            let free = Changeable::of(state, false);
            assert_eq!((free.market, free.capital), (at_rest, true), "{state}");
            let held = Changeable::of(state, true);
            assert_eq!((held.market, held.capital), (false, false), "{state}");
        }
        // An agent that does not exist yet is as free as a draft.
        assert_eq!(Changeable::ALL, Changeable::of(State::Draft, false));
    }

    #[test]
    fn a_refusal_tells_the_user_what_is_in_the_way() {
        assert_eq!(
            Refusal::NotFrom(Action::Pause, State::Stopped).to_string(),
            "There is nothing to pause: the agent is stopped."
        );
        assert_eq!(
            Refusal::NotFrom(Action::Start, State::Running).to_string(),
            "There is nothing to start: the agent is running."
        );
        let blockers = vec![
            Blocker::NoKey(Service::Gemini),
            Blocker::CannotTrade(MarketType::Futures),
        ];
        assert_eq!(
            Refusal::Blocked(blockers).to_string(),
            "The agent cannot run as it is. No Gemini key is stored. Add one on the API keys \
             page. Your Binance key may not trade on the Futures market. Turn that on for the \
             key at Binance, then check the key on the API keys page."
        );
        let same = Blocker::SamePair {
            name: "Scalper".to_owned(),
            market: MarketType::Spot,
            pair: "BTCUSDT".to_owned(),
        };
        assert!(
            same.to_string()
                .starts_with("Scalper trades BTCUSDT on the Spot market in Live mode already.")
        );
        assert_eq!(
            Refusal::TooManyAgents(10).to_string(),
            "The limit of agents for an account is 10, and yours is reached. Archive one to make \
             room."
        );
        // A setting is refused in the words of its own rule.
        let invalid = Invalid::Leverage(10);
        assert_eq!(
            Refusal::from(invalid.clone()).to_string(),
            invalid.to_string()
        );
        assert_eq!(
            Blocker::Setting(invalid.clone()).to_string(),
            invalid.to_string()
        );
    }

    #[test]
    fn a_copy_is_named_after_what_it_copies() {
        assert_eq!(copy_name("Scalper"), "Copy of Scalper");
        let longest = "é".repeat(settings::LONGEST_NAME);
        let copy = copy_name(&longest);
        assert_eq!(copy.chars().count(), settings::LONGEST_NAME);
        assert!(copy.starts_with("Copy of é"));
    }

    /// AGT-001, AGT-002, AGT-006: a new agent is a draft that trades on
    /// paper, with a model for each role.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_new_agent_is_a_draft_on_paper_with_its_team() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let user = testing::account(db, "ada", now()).await;
        let team = catalog(db).await;
        keys(&state, &user, &PROVIDERS).await;

        let submitted = Submitted {
            market_type: "futures".to_owned(),
            pair: "ethusdt".to_owned(),
            timeframe: "4H".to_owned(),
            daily_ai_budget: "3.50".to_owned(),
            ..form(&state, &team)
        };
        let agent = create(&state, &user, &submitted, now()).await.unwrap();
        assert_eq!(agent.user_id, user.id);
        assert_eq!((agent.state, agent.mode), (State::Draft, Mode::Paper));
        // TEAM-007: its roles are not reassigned automatically.
        assert!(!agent.automatic_roles);
        assert_eq!(agent.archived_at, None);
        assert_eq!((agent.created_at, agent.updated_at), (now(), now()));
        assert_eq!(agent.name, "Scalper");
        assert_eq!(agent.market_type, MarketType::Futures);
        assert_eq!(agent.pair, "ETHUSDT");
        assert_eq!(agent.timeframe, Timeframe::H4);
        assert_eq!(agent.allocated_capital, decimal("1000"));
        assert_eq!(agent.risk_per_trade_percent, decimal("2"));
        assert_eq!(agent.leverage, 5);
        assert_eq!(agent.daily_loss_percent, decimal("6"));
        assert_eq!(agent.max_drawdown_percent, decimal("25"));
        assert_eq!(agent.min_reward_to_risk, decimal("1.2"));
        assert_eq!(agent.min_confidence, decimal("0.55"));
        assert_eq!(agent.daily_ai_budget, Some(decimal("3.5")));
        assert_eq!(agent.monthly_ai_budget, None);
        assert_eq!(reload(db, &agent).await, agent);

        // TEAM-003: each role has one model, and each assignment is the
        // user's own (ACC-004).
        let expected: Vec<Option<i64>> = team.iter().map(|model| Some(model.id)).collect();
        assert_eq!(models_of(db, &agent).await, expected);
        let owners = role_assignment::Entity::owned_by(user.id).count(db).await;
        assert_eq!(owners.unwrap(), 4);
        // What it was typed as is what its form shows again.
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(team.iter().map(|model| model.id))
            .collect();
        let shown = Submitted::of(&agent, &models, false);
        let typed = Submitted {
            pair: "ETHUSDT".to_owned(),
            daily_ai_budget: "3.5".to_owned(),
            ..submitted.clone()
        };
        assert_eq!(shown, typed);

        let created = json!({ "user": user.id, "agent": agent.id });
        assert_eq!(
            audited(db).await,
            [event("agent_created", &user, now(), created)]
        );

        // What is refused stores nothing.
        let unknown = Submitted {
            strategist: "999999".to_owned(),
            ..submitted.clone()
        };
        let refused = create(&state, &user, &unknown, now()).await;
        let no_model = |role| Refusal::Invalid(Invalid::Model(role));
        assert_eq!(refusal(refused), no_model(Role::Strategist));
        // A model that its provider no longer lists is not chosen (CAT-007).
        set_status(db, &team[3], provider_model::Status::Removed).await;
        let refused = create(&state, &user, &submitted, now()).await;
        assert_eq!(refusal(refused), no_model(Role::RiskReviewer));
        // One that is deprecated still is.
        set_status(db, &team[3], provider_model::Status::Deprecated).await;
        let nameless = Submitted {
            name: " ".to_owned(),
            ..submitted.clone()
        };
        let refused = create(&state, &user, &nameless, now()).await;
        assert_eq!(refusal(refused), Refusal::Invalid(Invalid::Name));
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 1);
        assert_eq!(role_assignment::Entity::find().count(db).await.unwrap(), 4);
        create(&state, &user, &submitted, now()).await.unwrap();

        // An account that is deleted gets no agent (ACC-007).
        let mut account: user::ActiveModel = user.clone().into();
        account.deleted_at = Set(Some(now()));
        account.update(db).await.unwrap();
        let refused = create(&state, &user, &submitted, later()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        let refused = act(&state, &user, agent.id, Action::Start, later()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 2);
    }

    /// AGT-011: the number of agents of a user is limited by the
    /// configuration file.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_account_holds_no_more_agents_than_it_may() {
        let _turn = testing::TURN.lock().await;
        // No more may run than there may be.
        let text = config_with("agents_per_user = 10", "agents_per_user = 2")
            .replace("running_agents_per_user = 5", "running_agents_per_user = 2");
        let (state, _) = service_with(&text).await;
        let db = &state.db;
        let ada = testing::account(db, "ada", now()).await;
        let grace = testing::account(db, "grace", now()).await;
        let team = catalog(db).await;
        keys(&state, &ada, &PROVIDERS).await;
        keys(&state, &grace, &PROVIDERS).await;
        let submitted = form(&state, &team);

        let first = create(&state, &ada, &submitted, now()).await.unwrap();
        create(&state, &ada, &submitted, now()).await.unwrap();
        assert_eq!(in_use(db, &ada).await, (2, 0));
        let refused = create(&state, &ada, &submitted, now()).await;
        assert_eq!(refusal(refused), Refusal::TooManyAgents(2));
        let refused = duplicate(&state, &ada, first.id, now()).await;
        assert_eq!(refusal(refused), Refusal::TooManyAgents(2));
        assert_eq!(agent::Entity::owned_by(ada.id).count(db).await.unwrap(), 2);

        // The limit is each user's own.
        create(&state, &grace, &submitted, now()).await.unwrap();

        // An archived agent makes room: it is not counted.
        archive(&state, &ada, first.id, later()).await.unwrap();
        assert_eq!(in_use(db, &ada).await, (1, 0));
        // It can still be copied.
        let copy = duplicate(&state, &ada, first.id, later()).await.unwrap();
        assert_eq!(copy.archived_at, None);
        let refused = create(&state, &ada, &submitted, later()).await;
        assert_eq!(refusal(refused), Refusal::TooManyAgents(2));
        assert_eq!(agent::Entity::owned_by(ada.id).count(db).await.unwrap(), 3);
    }

    /// AGT-005: an agent starts only if every credential it needs is valid,
    /// every model it uses is usable and its settings are within limits.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_starts_only_when_nothing_stands_in_its_way() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let user = testing::account(db, "ada", now()).await;
        let team = catalog(db).await;
        let submitted = form(&state, &team);
        // An agent is created with a key for the provider of every role
        // (TEAM-005). Then the keys go.
        keys(&state, &user, &PROVIDERS).await;
        let agent = create(&state, &user, &submitted, now()).await.unwrap();
        credential::Entity::delete_many()
            .filter(credential::Entity::OWNER.eq(user.id))
            .exec(db)
            .await
            .unwrap();
        let in_the_way = async |state: &AppState| {
            let found = blockers(db, &state.settings, &agent, now()).await.unwrap();
            // A start is refused with exactly what is found, and changes
            // nothing.
            if !found.is_empty() {
                let refused = act(state, &user, agent.id, Action::Start, later()).await;
                assert_eq!(refusal(refused), Refusal::Blocked(found.clone()));
                assert_eq!(state_of(db, &agent).await, State::Draft);
            }
            found
        };

        // No key for the provider of any role.
        let no_keys = PROVIDERS.map(Blocker::NoKey);
        assert_eq!(in_the_way(&state).await, no_keys);
        keys(&state, &user, &PROVIDERS[..3]).await;
        assert_eq!(in_the_way(&state).await, [Blocker::NoKey(Service::Claude)]);
        keys(&state, &user, &PROVIDERS[3..]).await;
        assert_eq!(in_the_way(&state).await, []);

        // A key that does not pass its check, or has not passed one.
        for validity in [ValidationState::Invalid, ValidationState::Unchecked] {
            set_validity(db, &user, Service::Grok, validity).await;
            let invalid = [Blocker::InvalidKey(Service::Grok)];
            assert_eq!(in_the_way(&state).await, invalid, "{validity:?}");
        }
        set_validity(db, &user, Service::Grok, ValidationState::Valid).await;

        // A model that its provider no longer lists (CAT-007). One that is
        // deprecated is still usable.
        set_status(db, &team[2], provider_model::Status::Removed).await;
        let removed = Blocker::ModelRemoved {
            role: Role::Strategist,
            model: "gpt-test-1 (test)".to_owned(),
        };
        assert_eq!(in_the_way(&state).await, [removed]);
        set_status(db, &team[2], provider_model::Status::Deprecated).await;
        assert_eq!(in_the_way(&state).await, []);

        // A role without a model (TEAM-003).
        role_assignment::Entity::delete_many()
            .filter(role_assignment::Column::AgentId.eq(agent.id))
            .filter(role_assignment::Column::Role.eq(Role::MarketAnalyst))
            .exec(db)
            .await
            .unwrap();
        let no_model = [Blocker::NoModel(Role::MarketAnalyst)];
        assert_eq!(in_the_way(&state).await, no_model);
        save(&state, &user, agent.id, &submitted, now())
            .await
            .unwrap();
        assert_eq!(in_the_way(&state).await, []);

        // Settings that were within the limits when they were saved, and are
        // not since the operator lowered a limit.
        let text = config_with(
            "leverage = { default = 5, max = 10 }",
            "leverage = { default = 2, max = 3 }",
        );
        let stricter = restarted(&state, &text);
        let outside = [Blocker::Setting(Invalid::Leverage(3))];
        assert_eq!(in_the_way(&stricter).await, outside);

        // With nothing in the way it starts.
        let running = act(&state, &user, agent.id, Action::Start, later()).await;
        let running = running.unwrap();
        assert_eq!(
            (running.state, running.updated_at),
            (State::Running, later())
        );
        assert_eq!(reload(db, &agent).await, running);
        let started = json!({
            "user": user.id,
            "agent": agent.id,
            "cause": "user",
            "from": "draft",
        });
        let events = audited(db).await;
        assert_eq!(
            events.last(),
            Some(&event("agent_started", &user, later(), started))
        );
    }

    /// AGT-005, KEY-007, EXC-006: an agent that trades with real funds
    /// needs a valid Binance key that may trade on its market, and on
    /// Futures an account in one-way mode. One on paper needs none.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_live_agent_needs_a_binance_key_that_trades_on_its_market() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let user = testing::account(db, "ada", now()).await;
        let team = catalog(db).await;
        keys(&state, &user, &PROVIDERS).await;
        let submitted = Submitted {
            market_type: "futures".to_owned(),
            ..form(&state, &team)
        };
        let agent = create(&state, &user, &submitted, now()).await.unwrap();
        let in_the_way = async || {
            let agent = reload(db, &agent).await;
            blockers(db, &state.settings, &agent, now()).await.unwrap()
        };

        // On paper nothing is missing.
        assert_eq!(in_the_way().await, []);
        go_live(&state, &user, agent.id, CONSENT, now())
            .await
            .unwrap();
        assert_eq!(in_the_way().await, [Blocker::NoKey(Service::Binance)]);

        // A key that trades on the other market only.
        let spot_only = KeyPermissions {
            futures_trading: false,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(spot_only));
        keys(&state, &user, &[Service::Binance]).await;
        let cannot = [Blocker::CannotTrade(MarketType::Futures)];
        assert_eq!(in_the_way().await, cannot);
        let refused = act(&state, &user, agent.id, Action::Start, now()).await;
        assert_eq!(refusal(refused), Refusal::Blocked(cannot.to_vec()));

        // A key that trades there, of an account in hedge mode (EXC-006).
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        fakes.exchange.one_way(false);
        keys(&state, &user, &[Service::Binance]).await;
        let hedge = [Blocker::HedgeMode];
        assert_eq!(in_the_way().await, hedge);
        assert_eq!(
            hedge[0].to_string(),
            "Your Binance Futures account is in hedge mode. Set it to one-way mode at Binance, \
             then check the key on the API keys page."
        );
        let refused = act(&state, &user, agent.id, Action::Start, now()).await;
        assert_eq!(refusal(refused), Refusal::Blocked(hedge.to_vec()));
        // Its user sets one-way mode at Binance, and has the key checked.
        fakes.exchange.one_way(true);
        credentials::check(&state, &user, Service::Binance, now())
            .await
            .unwrap();
        assert_eq!(in_the_way().await, []);

        keys(&state, &user, &[Service::Binance]).await;
        assert_eq!(in_the_way().await, []);
        set_validity(db, &user, Service::Binance, ValidationState::Invalid).await;
        assert_eq!(in_the_way().await, [Blocker::InvalidKey(Service::Binance)]);
        set_validity(db, &user, Service::Binance, ValidationState::Valid).await;
        let started = act(&state, &user, agent.id, Action::Start, now()).await;
        assert_eq!(started.unwrap().state, State::Running);

        // The key is deleted: the service pauses the agent (KEY-009), and
        // the agent does not resume without one.
        let paused = credentials::delete(&state, &user, Service::Binance, later()).await;
        assert_eq!(paused.unwrap(), 1);
        assert_eq!(state_of(db, &agent).await, State::Paused);
        let refused = act(&state, &user, agent.id, Action::Resume, later()).await;
        let no_key = vec![Blocker::NoKey(Service::Binance)];
        assert_eq!(refusal(refused), Refusal::Blocked(no_key));
        assert_eq!(state_of(db, &agent).await, State::Paused);
        keys(&state, &user, &[Service::Binance]).await;
        let resumed = act(&state, &user, agent.id, Action::Resume, later()).await;
        assert_eq!(resumed.unwrap().state, State::Running);
    }

    /// EXC-003: an agent takes a pair that Binance lists and trades on its
    /// market. While Binance cannot be asked, the pair is taken as it was
    /// typed, and a pair that stays is not asked for again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_pair_that_binance_does_not_trade_is_refused() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let user = testing::account(db, "ada", now()).await;
        let team = catalog(db).await;
        keys(&state, &user, &PROVIDERS).await;
        let exchange = &fakes.exchange;
        let pair = "NOPEUSDT".to_owned();
        let submitted = Submitted {
            pair: "nopeusdt".to_owned(),
            ..form(&state, &team)
        };

        exchange.listed(None);
        let refused = create(&state, &user, &submitted, now()).await;
        let not_listed = Refusal::NotListed {
            market: MarketType::Spot,
            pair: pair.clone(),
        };
        assert_eq!(
            not_listed.to_string(),
            "Binance lists no pair NOPEUSDT on the Spot market."
        );
        assert_eq!(refusal(refused), not_listed);

        // Listed, and not traded: halted, or not a perpetual contract.
        let halted = Listing {
            trading: false,
            ..fake::listing(&pair)
        };
        exchange.listed(Some(halted));
        let on_futures = Submitted {
            market_type: "futures".to_owned(),
            ..submitted.clone()
        };
        let refused = create(&state, &user, &on_futures, now()).await;
        let not_trading = Refusal::NotTrading {
            market: MarketType::Futures,
            pair: pair.clone(),
        };
        assert_eq!(
            not_trading.to_string(),
            "Binance does not trade NOPEUSDT on the Futures market now. An agent takes a pair \
             that trades there, as a perpetual contract."
        );
        assert_eq!(refusal(refused), not_trading);
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 0);
        assert_eq!(
            exchange.market_reads(),
            ["listing spot NOPEUSDT", "listing futures NOPEUSDT"]
        );

        // Binance cannot be asked: the pair is taken, and a cycle finds out.
        exchange.listing_unreachable();
        let agent = create(&state, &user, &submitted, now()).await.unwrap();
        assert_eq!(agent.pair, pair);

        // A pair that stays is not asked for again, whatever Binance lists.
        exchange.listed(None);
        let asked = exchange.market_reads().len();
        let renamed = Submitted {
            name: "Renamed".to_owned(),
            ..submitted.clone()
        };
        let saved = save(&state, &user, agent.id, &renamed, now()).await;
        assert_eq!(saved.unwrap().name, "Renamed");
        assert_eq!(exchange.market_reads().len(), asked);
        // One that changes is.
        let moved = Submitted {
            pair: "ETHUSDT".to_owned(),
            ..renamed
        };
        let refused = save(&state, &user, agent.id, &moved, now()).await;
        let not_listed = Refusal::NotListed {
            market: MarketType::Spot,
            pair: "ETHUSDT".to_owned(),
        };
        assert_eq!(refusal(refused), not_listed);
        assert_eq!(reload(db, &agent).await.pair, pair);
        exchange.listed(Some(fake::listing("ETHUSDT")));
        let saved = save(&state, &user, agent.id, &moved, now()).await;
        assert_eq!(saved.unwrap().pair, "ETHUSDT");
    }

    /// AGT-001, AGT-004: an agent is started, paused, resumed and stopped,
    /// and every change of state is recorded with its time, cause and actor.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn every_change_of_state_is_recorded_with_its_time_cause_and_actor() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, agent, .. } = ready(&state).await;

        use Action::{Pause, Resume, Start, Stop};
        use State::{Draft, Error, Paused, Running, Stopped};
        let steps = [
            (Start, Draft, Running),
            (Pause, Running, Paused),
            (Resume, Paused, Running),
            (Stop, Running, Stopped),
            (Start, Stopped, Running),
            (Pause, Running, Paused),
            (Stop, Paused, Stopped),
            // Only the service finds an error. The user stops the agent, or
            // starts it again.
            (Stop, Error, Stopped),
            (Start, Error, Running),
        ];
        let created = json!({ "user": user.id, "agent": agent.id });
        let mut expected = vec![event("agent_created", &user, now(), created)];
        for (hour, (action, from, to)) in (1..).zip(steps) {
            if from == Error {
                set_state(db, &agent, Error).await;
            }
            assert_eq!(state_of(db, &agent).await, from);
            let changed = act(&state, &user, agent.id, action, at(hour)).await;
            let changed = changed.unwrap();
            assert_eq!((changed.state, changed.updated_at), (to, at(hour)));
            assert_eq!(reload(db, &agent).await, changed);

            let mut details = json!({ "user": user.id, "agent": agent.id, "cause": "user" });
            // The name of the event says where a pause and a resume came
            // from. A start and a stop have more than one source.
            if matches!(action, Start | Stop) {
                details["from"] = json!(from.slug());
            }
            expected.push(event(action.recorded_as(), &user, at(hour), details));
        }
        assert_eq!(audited(db).await, expected);
        // What the user does is on the page: it is no notification.
        let notified = notification::Entity::find().count(db).await.unwrap();
        assert_eq!(notified, 0);
    }

    /// AGT-004: an action that the state of the agent does not allow is
    /// refused, and nothing changes.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_action_is_refused_from_a_state_it_is_not_taken_from() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, agent, .. } = ready(&state).await;

        let mut refusals = 0;
        for from in State::iter() {
            set_state(db, &agent, from).await;
            for action in Action::ALL {
                if action.from(from).is_some() {
                    continue;
                }
                let refused = act(&state, &user, agent.id, action, later()).await;
                assert_eq!(refusal(refused), Refusal::NotFrom(action, from));
                assert_eq!(state_of(db, &agent).await, from);
                refusals += 1;
            }
        }
        assert_eq!(refusals, 12);
        let actions: Vec<String> = audited(db).await.into_iter().map(|event| event.0).collect();
        assert_eq!(actions, ["agent_created"]);
    }

    /// AGT-011: the number of running agents of a user is limited by the
    /// configuration file.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn no_more_agents_of_an_account_run_than_may() {
        let _turn = testing::TURN.lock().await;
        let text = config_with("running_agents_per_user = 5", "running_agents_per_user = 1");
        let (state, _) = service_with(&text).await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, first) = (&ready.user, &ready.agent);
        let second = another(&state, &ready, user, "Swing").await;
        let grace = testing::account(db, "grace", now()).await;
        keys(&state, &grace, &PROVIDERS).await;
        let hers = another(&state, &ready, &grace, "Hers").await;
        let too_many = || Refusal::Blocked(vec![Blocker::TooManyRunning(1)]);

        act(&state, user, first.id, Action::Start, now())
            .await
            .unwrap();
        let refused = act(&state, user, second.id, Action::Start, now()).await;
        assert_eq!(refusal(refused), too_many());
        assert_eq!(state_of(db, &second).await, State::Draft);
        // The limit is each user's own.
        act(&state, &grace, hers.id, Action::Start, now())
            .await
            .unwrap();

        // A paused agent does not run: another may. Then it does not resume.
        act(&state, user, first.id, Action::Pause, now())
            .await
            .unwrap();
        act(&state, user, second.id, Action::Start, now())
            .await
            .unwrap();
        let refused = act(&state, user, first.id, Action::Resume, now()).await;
        assert_eq!(refusal(refused), too_many());
        assert_eq!(state_of(db, first).await, State::Paused);
        act(&state, user, second.id, Action::Stop, now())
            .await
            .unwrap();
        act(&state, user, first.id, Action::Resume, now())
            .await
            .unwrap();
        assert_eq!(in_use(db, user).await, (2, 1));

        // The agent that runs is not in its own way.
        let running = reload(db, first).await;
        let found = blockers(db, &state.settings, &running, now())
            .await
            .unwrap();
        assert_eq!(found, []);
    }

    /// AGT-011: two starts at the same moment are one after the other.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn starts_at_the_same_moment_do_not_pass_the_limit() {
        let _turn = testing::TURN.lock().await;
        let text = config_with("running_agents_per_user = 5", "running_agents_per_user = 1");
        let (state, _) = service_with(&text).await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, first) = (&ready.user, &ready.agent);
        let second = another(&state, &ready, user, "Swing").await;

        let (one, other) = tokio::join!(
            act(&state, user, first.id, Action::Start, now()),
            act(&state, user, second.id, Action::Start, now()),
        );
        let (started, refused) = match (one, other) {
            (Ok(started), refused @ Err(_)) | (refused @ Err(_), Ok(started)) => (started, refused),
            (one, other) => panic!("{one:?}, {other:?}"),
        };
        assert_eq!(started.state, State::Running);
        let too_many = vec![Blocker::TooManyRunning(1)];
        assert_eq!(refusal(refused), Refusal::Blocked(too_many));
        assert_eq!(in_use(db, user).await, (2, 1));
    }

    /// PRF-005: no more agents run, over all accounts, than the service
    /// carries. One more is not started or resumed, by its user or by the
    /// service, until another pauses or stops.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn no_more_agents_run_than_the_service_carries() {
        let _turn = testing::TURN.lock().await;
        let text = config_with("running_agents_per_user = 5", "running_agents_per_user = 2")
            .replace("running_agents = 250", "running_agents = 2");
        let (state, _) = service_with(&text).await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, first) = (&ready.user, &ready.agent);
        let grace = testing::account(db, "grace", now()).await;
        keys(&state, &grace, &PROVIDERS).await;
        let hers = another(&state, &ready, &grace, "Hers").await;
        let also_hers = another(&state, &ready, &grace, "Also hers").await;
        let full = || Refusal::Blocked(vec![Blocker::ServiceFull(2)]);
        assert_eq!(
            Blocker::ServiceFull(2).to_string(),
            "The service carries 2 running agents over all accounts, and as many run now. Try \
             again later."
        );

        act(&state, user, first.id, Action::Start, now())
            .await
            .unwrap();
        act(&state, &grace, hers.id, Action::Start, now())
            .await
            .unwrap();
        // Each account has room, and the service has none.
        let refused = act(&state, &grace, also_hers.id, Action::Start, now()).await;
        assert_eq!(refusal(refused), full());
        assert_eq!(state_of(db, &also_hers).await, State::Draft);
        // An agent that runs is not in its own way.
        let running = reload(db, first).await;
        let found = blockers(db, &state.settings, &running, now())
            .await
            .unwrap();
        assert_eq!(found, []);

        // One pauses: another may run. Then the first does not resume.
        act(&state, user, first.id, Action::Pause, now())
            .await
            .unwrap();
        act(&state, &grace, also_hers.id, Action::Start, now())
            .await
            .unwrap();
        let refused = act(&state, user, first.id, Action::Resume, now()).await;
        assert_eq!(refusal(refused), full());
        assert_eq!(state_of(db, first).await, State::Paused);

        // Nor does the service resume it, when the day of its daily loss
        // limit has passed. Its user is told why.
        let mut held: agent::ActiveModel = reload(db, first).await.into();
        held.paused_until = Set(Some(now()));
        held.update(db).await.unwrap();
        assert_eq!(resume_after_daily_loss(&state, None, later()).await, 0);
        let stays = reload(db, first).await;
        assert_eq!((stays.state, stays.paused_until), (State::Paused, None));
        let told = notified(db).await.pop().unwrap();
        assert_eq!(
            (told.0, told.1),
            (Some(first.id), notification::Event::AgentPaused)
        );
        assert!(
            told.2.ends_with(
                "it cannot run as it is. The service carries 2 running agents over all \
                 accounts, and as many run now. Try again later."
            ),
            "{}",
            told.2
        );

        // One stops: there is room again.
        act(&state, &grace, hers.id, Action::Stop, now())
            .await
            .unwrap();
        act(&state, user, first.id, Action::Resume, now())
            .await
            .unwrap();
        let running = agent::Entity::find().filter(agent::Column::State.eq(State::Running));
        assert_eq!(running.count(db).await.unwrap(), 2);
    }

    /// PRF-005: two agents of two users that are started at the same moment
    /// do not both take the last place that the service has.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn starts_at_the_same_moment_do_not_pass_what_the_service_carries() {
        let _turn = testing::TURN.lock().await;
        let text = config_with("running_agents_per_user = 5", "running_agents_per_user = 1")
            .replace("running_agents = 250", "running_agents = 1");
        let (state, _) = service_with(&text).await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, first) = (&ready.user, &ready.agent);
        let grace = testing::account(db, "grace", now()).await;
        keys(&state, &grace, &PROVIDERS).await;
        let hers = another(&state, &ready, &grace, "Hers").await;

        for _ in 0..5 {
            let (one, other) = tokio::join!(
                act(&state, user, first.id, Action::Start, now()),
                act(&state, &grace, hers.id, Action::Start, now()),
            );
            let (started, refused) = match (one, other) {
                (Ok(started), refused @ Err(_)) | (refused @ Err(_), Ok(started)) => {
                    (started, refused)
                }
                (one, other) => panic!("{one:?}, {other:?}"),
            };
            assert_eq!(started.state, State::Running);
            let full = vec![Blocker::ServiceFull(1)];
            assert_eq!(refusal(refused), Refusal::Blocked(full));
            let running = agent::Entity::find().filter(agent::Column::State.eq(State::Running));
            assert_eq!(running.count(db).await.unwrap(), 1);
            // Again, from the start.
            let owner = if started.user_id == user.id {
                user
            } else {
                &grace
            };
            act(&state, owner, started.id, Action::Stop, now())
                .await
                .unwrap();
        }
    }

    /// PRF-001, PRF-004: the work of a candle close attends to its agents
    /// several at a time, and to no more than half of the connections to
    /// the database serve.
    #[tokio::test(start_paused = true)]
    async fn a_candle_close_attends_to_several_agents_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let state = testutil::state();
        assert_eq!(state.settings.database.at_a_close(), 10);
        let agent = |id: i64| agent::Model {
            id,
            user_id: 7,
            name: format!("Agent {id}"),
            market_type: MarketType::Spot,
            pair: "BTCUSDT".to_owned(),
            timeframe: Timeframe::H1,
            mode: Mode::Paper,
            allocated_capital: Decimal::from(1_000),
            risk_per_trade_percent: Decimal::from(2),
            leverage: 5,
            daily_loss_percent: Decimal::from(6),
            max_drawdown_percent: Decimal::from(25),
            min_reward_to_risk: Decimal::from(2),
            min_confidence: Decimal::from(1),
            daily_ai_budget: None,
            monthly_ai_budget: None,
            daily_budget_warned_at: None,
            monthly_budget_warned_at: None,
            automatic_roles: false,
            experience_in_prompts: true,
            lessons_in_prompts: true,
            entries_in_prompts: true,
            stop_losses_in_prompts: true,
            take_profits_in_prompts: true,
            actions_in_prompts: true,
            state: State::Running,
            archived_at: None,
            paused_until: None,
            drawdown_from: None,
            created_at: now(),
            updated_at: now(),
        };
        let agents: Vec<agent::Model> = (1..=25).map(agent).collect();
        let at_once = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let work = {
            let (at_once, most) = (at_once.clone(), most.clone());
            move |_: AppState, agent: agent::Model| {
                let (at_once, most) = (at_once.clone(), most.clone());
                async move {
                    let now = at_once.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    at_once.fetch_sub(1, Ordering::SeqCst);
                    // One of them breaks off, which holds up no other.
                    assert_ne!(agent.id, 13, "the work on one agent breaks off");
                    agent.id % 2 == 0
                }
            }
        };
        let started = Instant::now();
        let yes = attend(&state, agents, work).await;
        // Twelve of the 25 have an even number.
        assert_eq!(yes, 12);
        assert_eq!(most.load(Ordering::SeqCst), 10);
        // Ten at a time, a second each: three seconds, and not 25.
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(3));
    }

    /// AGT-008: a user stops all of their agents with one action.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn all_agents_of_a_user_are_stopped_with_one_action() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let user = &ready.user;
        let grace = testing::account(db, "grace", now()).await;
        keys(&state, &grace, &PROVIDERS).await;
        let hers = another(&state, &ready, &grace, "Hers").await;
        set_state(db, &hers, State::Running).await;

        let mut agents = vec![(ready.agent.clone(), State::Draft)];
        for from in [State::Running, State::Paused, State::Stopped, State::Error] {
            let agent = another(&state, &ready, user, &from.to_string()).await;
            set_state(db, &agent, from).await;
            agents.push((agent, from));
        }
        let position = open_trade(db, &agents[1].0).await;

        let stopped = stop_all(&state, user, later()).await.unwrap();
        assert_eq!(stopped, 3);
        for (agent, from) in &agents {
            let now_in = match from {
                State::Draft => State::Draft,
                _ => State::Stopped,
            };
            assert_eq!(state_of(db, agent).await, now_in, "{from}");
        }
        // Each stop is recorded as one (AGT-004).
        let stops: Vec<Event> = audited(db)
            .await
            .into_iter()
            .filter(|(action, ..)| action == "agent_stopped")
            .collect();
        let stop = |index: usize| {
            let (agent, from) = &agents[index];
            let details = json!({
                "user": user.id,
                "agent": agent.id,
                "cause": "stop_all",
                "from": from.slug(),
            });
            event("agent_stopped", user, later(), details)
        };
        assert_eq!(stops, [stop(1), stop(2), stop(4)]);

        // A position stays open: closing it is another action. Another
        // user's agent runs on.
        let open = trade::Entity::find_by_id(position.id)
            .one(db)
            .await
            .unwrap();
        assert_eq!(open.unwrap().closed_at, None);
        assert_eq!(state_of(db, &hers).await, State::Running);
        // With nothing left to stop, nothing happens.
        assert_eq!(stop_all(&state, user, later()).await.unwrap(), 0);
    }

    /// AGT-007: market type, trading pair and timeframe change only while
    /// the agent is stopped and holds no position. AGT-010: the allocated
    /// capital changes only while it holds no position.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_market_of_an_agent_changes_only_while_it_is_stopped_with_no_position() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let stored = form(&state, &team);
        let market: [fn(&mut Submitted); 3] = [
            |form| form.market_type = "futures".to_owned(),
            |form| form.pair = "ETHUSDT".to_owned(),
            |form| form.timeframe = "1D".to_owned(),
        ];
        let rest: [fn(&mut Submitted); 4] = [
            |form| form.name = "Renamed".to_owned(),
            |form| form.leverage = "3".to_owned(),
            |form| form.monthly_ai_budget = "40".to_owned(),
            |form| form.allocated_capital = "2500".to_owned(),
        ];
        let try_each = async |changes: &[fn(&mut Submitted)]| {
            let mut outcomes = Vec::new();
            for change in changes {
                let mut submitted = stored.clone();
                change(&mut submitted);
                let outcome = save(&state, &user, agent.id, &submitted, later()).await;
                outcomes.push(
                    outcome
                        .map(|_| ())
                        .map_err(|error| refusal::<()>(Err(error))),
                );
                // Back to what it was, by the row itself: this is not about
                // what can be saved.
                let mut row: agent::ActiveModel = agent.clone().into();
                row.state = sea_orm::NotSet;
                row.reset(agent::Column::Name);
                row.reset(agent::Column::MarketType);
                row.reset(agent::Column::Pair);
                row.reset(agent::Column::Timeframe);
                row.reset(agent::Column::Leverage);
                row.reset(agent::Column::MonthlyAiBudget);
                row.reset(agent::Column::AllocatedCapital);
                row.update(db).await.unwrap();
            }
            outcomes
        };

        for from in State::iter() {
            set_state(db, &agent, from).await;
            let outcomes = try_each(&market).await;
            let expected = match from {
                State::Draft | State::Stopped => Ok(()),
                State::Running | State::Paused | State::Error => Err(Refusal::MarketFixed),
            };
            assert_eq!(outcomes, vec![expected; 3], "{from}");
            // The rest changes in every state.
            assert_eq!(try_each(&rest).await, vec![Ok(()); 4], "{from}");
        }

        // With a position, also while it is stopped.
        let position = open_trade(db, &agent).await;
        for from in [State::Stopped, State::Running] {
            set_state(db, &agent, from).await;
            let fixed = vec![Err(Refusal::MarketFixed); 3];
            assert_eq!(try_each(&market).await, fixed, "{from}");
            let capital_fixed = vec![Ok(()), Ok(()), Ok(()), Err(Refusal::CapitalFixed)];
            assert_eq!(try_each(&rest).await, capital_fixed, "{from}");
        }
        // The same capital, written another way, is no change of it.
        let same = Submitted {
            allocated_capital: "1000.00".to_owned(),
            ..stored.clone()
        };
        save(&state, &user, agent.id, &same, later()).await.unwrap();

        // The position is closed: a stopped agent is free again.
        close_trade(db, position).await;
        set_state(db, &agent, State::Stopped).await;
        assert_eq!(try_each(&market).await, vec![Ok(()); 3]);
        assert_eq!(try_each(&rest).await, vec![Ok(()); 4]);

        // What is saved is stored, with its time and in the trail.
        let changed = Submitted {
            name: "Day trader".to_owned(),
            market_type: "futures".to_owned(),
            pair: "ETHUSDT".to_owned(),
            timeframe: "1D".to_owned(),
            allocated_capital: "2500".to_owned(),
            // Claude holds two roles then, which is the user's to choose
            // (TEAM-008).
            strategist: team[3].id.to_string(),
            same_provider: "yes".to_owned(),
            ..stored.clone()
        };
        let saved = save(&state, &user, agent.id, &changed, at(2))
            .await
            .unwrap();
        assert_eq!(saved.name, "Day trader");
        assert_eq!(saved.market_type, MarketType::Futures);
        assert_eq!(saved.pair, "ETHUSDT");
        assert_eq!(saved.timeframe, Timeframe::D1);
        assert_eq!(saved.allocated_capital, decimal("2500"));
        assert_eq!((saved.created_at, saved.updated_at), (now(), at(2)));
        // Its state and its mode are not settings.
        assert_eq!((saved.state, saved.mode), (State::Stopped, Mode::Paper));
        assert_eq!(reload(db, &agent).await, saved);
        let models = [team[0].id, team[1].id, team[3].id, team[3].id].map(Some);
        assert_eq!(models_of(db, &agent).await, models);
        let edited = json!({ "user": user.id, "agent": agent.id });
        let events = audited(db).await;
        assert_eq!(
            events.last(),
            Some(&event("agent_edited", &user, at(2), edited))
        );
    }

    /// AGT-005: an agent that runs keeps running, so what is saved for it is
    /// something it can run with.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_running_agent_is_saved_only_with_what_it_can_run_with() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let stored = form(&state, &team);
        act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let before = reload(db, &agent).await;
        let models_before = models_of(db, &agent).await;

        // A model of a provider that the user has a key for.
        let other_gpt = model(db, ProviderId::Gpt, "gpt-test-2").await;
        // The user has no key for Claude any more.
        credentials::delete(&state, &user, Service::Claude, now())
            .await
            .unwrap();
        assert_eq!(state_of(db, &agent).await, State::Paused);
        // A role that keeps its model is not asked for its key again: the
        // rest is saved, and the agent is checked when it resumes.
        save(&state, &user, agent.id, &stored, now()).await.unwrap();
        let refused = act(&state, &user, agent.id, Action::Resume, now()).await;
        let no_key = vec![Blocker::NoKey(Service::Claude)];
        assert_eq!(refusal(refused), Refusal::Blocked(no_key));

        // The Risk Reviewer moves to a model that the user has a key for,
        // and the agent resumes. GPT holds two roles then, which is the
        // user's to choose (TEAM-008).
        let moved = Submitted {
            risk_reviewer: other_gpt.id.to_string(),
            same_provider: "yes".to_owned(),
            ..stored.clone()
        };
        save(&state, &user, agent.id, &moved, now()).await.unwrap();
        act(&state, &user, agent.id, Action::Resume, now())
            .await
            .unwrap();

        // Back to Claude while it runs: a role takes no model of a provider
        // without a valid key (TEAM-005), and nothing of the change is
        // stored.
        let renamed = Submitted {
            name: "Renamed".to_owned(),
            ..stored.clone()
        };
        let refused = save(&state, &user, agent.id, &renamed, later()).await;
        let no_valid_key = Invalid::NoValidKey {
            role: Role::RiskReviewer,
            service: Service::Claude,
        };
        assert_eq!(refusal(refused), Refusal::Invalid(no_valid_key));
        let after = reload(db, &agent).await;
        assert_eq!(
            (after.name.as_str(), after.state),
            ("Scalper", State::Running)
        );
        assert_eq!(after.updated_at, before.updated_at);
        let models = models_of(db, &agent).await;
        assert_eq!(models[3], Some(other_gpt.id));
        assert_eq!(models[..3], models_before[..3]);

        // What it can run with is saved while it runs.
        let renamed = Submitted {
            name: "Renamed".to_owned(),
            ..moved.clone()
        };
        // Also when something is in its way that is not of this change: the
        // operator has lowered a limit, and more agents run than may now.
        let other = Submitted {
            name: "Swing".to_owned(),
            ..moved.clone()
        };
        let other = create(&state, &user, &other, later()).await.unwrap();
        act(&state, &user, other.id, Action::Start, later())
            .await
            .unwrap();
        let text = config_with("running_agents_per_user = 5", "running_agents_per_user = 1");
        let state = restarted(&state, &text);
        let running = reload(db, &agent).await;
        let found = blockers(db, &state.settings, &running, now())
            .await
            .unwrap();
        assert_eq!(found, [Blocker::TooManyRunning(1)]);
        let saved = save(&state, &user, agent.id, &renamed, later())
            .await
            .unwrap();
        assert_eq!(
            (saved.name.as_str(), saved.state),
            ("Renamed", State::Running)
        );
    }

    /// AGT-006, LEG-002, SEC-009: Live takes an explicit confirmation, and
    /// before a user's first Live activation the acknowledgement of the risk
    /// disclosure, which is recorded.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn live_takes_a_confirmation_and_the_first_time_an_acknowledgement() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        let second = another(&state, &ready, user, "Swing").await;
        let account = async || {
            user::Entity::find_by_id(user.id)
                .one(db)
                .await
                .unwrap()
                .unwrap()
        };
        let confirmed = Consent {
            confirmed: true,
            acknowledged: false,
        };
        let acknowledged = Consent {
            confirmed: false,
            acknowledged: true,
        };

        for (consent, refusal_) in [
            (Consent::default(), Refusal::Unconfirmed),
            (acknowledged, Refusal::Unconfirmed),
            (confirmed, Refusal::Unacknowledged),
        ] {
            let refused = go_live(&state, user, agent.id, consent, now()).await;
            assert_eq!(refusal(refused), refusal_);
        }
        assert_eq!(reload(db, agent).await.mode, Mode::Paper);
        assert_eq!(account().await.risk_acknowledged_at, None);

        let live = go_live(&state, user, agent.id, CONSENT, later())
            .await
            .unwrap();
        assert_eq!((live.mode, live.state), (Mode::Live, State::Draft));
        assert_eq!(live.updated_at, later());
        assert_eq!(reload(db, agent).await, live);
        assert_eq!(account().await.risk_acknowledged_at, Some(later()));
        let refused = go_live(&state, user, agent.id, CONSENT, later()).await;
        assert_eq!(refusal(refused), Refusal::AlreadyIn(Mode::Live));

        // The acknowledgement is asked once. The confirmation is asked for
        // every agent, every time.
        let refused = go_live(&state, user, second.id, acknowledged, at(2)).await;
        assert_eq!(refusal(refused), Refusal::Unconfirmed);
        // `user` is the account as it was read before it acknowledged.
        assert_eq!(user.risk_acknowledged_at, None);
        go_live(&state, user, second.id, confirmed, at(2))
            .await
            .unwrap();
        assert_eq!(account().await.risk_acknowledged_at, Some(later()));

        // Back to paper takes neither.
        let paper = go_paper(&state, user, second.id, at(3)).await.unwrap();
        assert_eq!((paper.mode, paper.updated_at), (Mode::Paper, at(3)));
        let refused = go_paper(&state, user, second.id, at(3)).await;
        assert_eq!(refusal(refused), Refusal::AlreadyIn(Mode::Paper));

        let about = |agent: &agent::Model| json!({ "user": user.id, "agent": agent.id });
        let events: Vec<Event> = audited(db)
            .await
            .into_iter()
            .filter(|(action, ..)| action != "agent_created")
            .collect();
        assert_eq!(
            events,
            [
                event(
                    "risk_acknowledged",
                    user,
                    later(),
                    json!({ "user": user.id })
                ),
                event("agent_live_activated", user, later(), about(agent)),
                event("agent_live_activated", user, at(2), about(&second)),
                event("agent_paper_activated", user, at(3), about(&second)),
            ]
        );

        // The mode changes only while the agent is stopped and holds no
        // position: what it holds was opened in its mode.
        for from in [State::Running, State::Paused, State::Error] {
            set_state(db, agent, from).await;
            set_state(db, &second, from).await;
            let refused = go_paper(&state, user, agent.id, at(4)).await;
            assert_eq!(refusal(refused), Refusal::ModeFixed, "{from}");
            let refused = go_live(&state, user, second.id, CONSENT, at(4)).await;
            assert_eq!(refusal(refused), Refusal::ModeFixed, "{from}");
        }
        set_state(db, agent, State::Stopped).await;
        set_state(db, &second, State::Stopped).await;
        let position = open_trade(db, agent).await;
        let refused = go_paper(&state, user, agent.id, at(4)).await;
        assert_eq!(refusal(refused), Refusal::ModeFixed);
        close_trade(db, position).await;
        go_paper(&state, user, agent.id, at(4)).await.unwrap();
        go_live(&state, user, second.id, confirmed, at(4))
            .await
            .unwrap();
    }

    /// Makes the account of `user` an Administrator's, as the sign-up code
    /// does.
    async fn promoted(db: &DatabaseConnection, user: &user::Model) -> user::Model {
        let mut account: user::ActiveModel = user.clone().into();
        account.role = Set(user::Role::Administrator);
        account.update(db).await.unwrap()
    }

    /// LEG-006: Live mode is closed to users until the operator opens it in
    /// the configuration file, which waits for the legal review. Until then
    /// no user switches an agent to Live, whatever they confirm, and nothing
    /// of it is recorded. An Administrator is the operator, and is not held.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn live_mode_is_closed_to_users_until_the_operator_opens_it() {
        let _turn = testing::TURN.lock().await;
        let closed = config_with("live_mode_open = true", "live_mode_open = false");
        let (state, _) = service_with(&closed).await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        keys(&state, user, &[Service::Binance]).await;
        let admin = promoted(db, &testing::account(db, "admin", now()).await).await;
        keys(&state, &admin, &PROVIDERS).await;
        keys(&state, &admin, &[Service::Binance]).await;
        let theirs = another(&state, &ready, &admin, "Theirs").await;
        let account = async |user: &user::Model| {
            user::Entity::find_by_id(user.id)
                .one(db)
                .await
                .unwrap()
                .unwrap()
        };
        // What the trail holds of a switch, and of an acknowledgement.
        let switched = async || -> Vec<Event> {
            let all = audited(db).await.into_iter();
            all.filter(|(action, ..)| !["agent_created", "agent_started"].contains(&&**action))
                .filter(|(action, ..)| action != "agent_stopped")
                .collect()
        };

        assert!(!live_is_open_to(&state.settings, None));
        assert!(!live_is_open_to(&state.settings, Some(user)));
        assert!(live_is_open_to(&state.settings, Some(&admin)));

        // A user: refused before anything is asked, so the answer is the
        // same whatever was ticked.
        for consent in [CONSENT, Consent::default()] {
            let refused = go_live(&state, user, agent.id, consent, now()).await;
            assert_eq!(refusal(refused), Refusal::LiveClosed);
        }
        assert_eq!(
            Refusal::LiveClosed.to_string(),
            "Live mode is not open yet. Until it is, an agent trades on paper."
        );
        assert_eq!(reload(db, agent).await, *agent);
        assert_eq!(account(user).await.risk_acknowledged_at, None);
        assert_eq!(switched().await, []);
        // Another user's agent is no agent, as ever (ACC-004).
        let refused = go_live(&state, user, theirs.id, CONSENT, now()).await;
        assert_eq!(refusal(refused), Refusal::NoAgent);
        // On paper the agent runs as it always did.
        assert_eq!(
            blockers(db, &state.settings, agent, now()).await.unwrap(),
            []
        );
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        act(&state, user, agent.id, Action::Stop, now())
            .await
            .unwrap();

        // The Administrator's agent goes Live, with the acknowledgement that
        // everybody gives, and runs.
        let refused = go_live(&state, &admin, theirs.id, Consent::default(), later()).await;
        assert_eq!(refusal(refused), Refusal::Unconfirmed);
        let live = go_live(&state, &admin, theirs.id, CONSENT, later())
            .await
            .unwrap();
        assert_eq!(live.mode, Mode::Live);
        assert_eq!(account(&admin).await.risk_acknowledged_at, Some(later()));
        assert_eq!(
            blockers(db, &state.settings, &live, later()).await.unwrap(),
            []
        );
        let running = act(&state, &admin, theirs.id, Action::Start, later())
            .await
            .unwrap();
        assert_eq!(running.state, State::Running);
        let about = |agent: &agent::Model| json!({ "user": agent.user_id, "agent": agent.id });
        let of_the_administrator = [
            event(
                "risk_acknowledged",
                &admin,
                later(),
                json!({ "user": admin.id }),
            ),
            event("agent_live_activated", &admin, later(), about(&theirs)),
        ];
        assert_eq!(switched().await, of_the_administrator);

        // The operator opens Live mode, and starts the service again.
        let open = restarted(&state, &testutil::config_text());
        assert!(live_is_open_to(&open.settings, None));
        assert!(live_is_open_to(&open.settings, Some(user)));
        let refused = go_live(&open, user, agent.id, Consent::default(), at(2)).await;
        assert_eq!(refusal(refused), Refusal::Unconfirmed);
        let live = go_live(&open, user, agent.id, CONSENT, at(2))
            .await
            .unwrap();
        assert_eq!(live.mode, Mode::Live);
        assert_eq!(account(user).await.risk_acknowledged_at, Some(at(2)));
        act(&open, user, agent.id, Action::Start, at(2))
            .await
            .unwrap();
        let mut events = of_the_administrator.to_vec();
        events.extend([
            event("risk_acknowledged", user, at(2), json!({ "user": user.id })),
            event("agent_live_activated", user, at(2), about(agent)),
        ]);
        assert_eq!(switched().await, events);
    }

    /// LEG-006: while Live mode is closed, no Live agent of a user runs. An
    /// operator who closes it again ends the trading with real funds of
    /// every user at the next start: their running Live agents are paused,
    /// each with a notification and an entry in the trail, and none is
    /// started or resumed until Live mode is open or the agent is back on
    /// paper. Agents on paper, and the agents of an Administrator, are left
    /// as they are.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn closing_live_mode_pauses_the_live_agents_of_users() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, live) = (&ready.user, &ready.agent);
        keys(&state, user, &[Service::Binance]).await;
        let on_paper = another(&state, &ready, user, "Swing").await;
        // Live on another pair (AGT-009), and never started.
        let idle = Submitted {
            name: "Idle".to_owned(),
            pair: "ETHUSDT".to_owned(),
            ..form(&state, &ready.team)
        };
        let idle = create(&state, user, &idle, now()).await.unwrap();
        let admin = promoted(db, &testing::account(db, "admin", now()).await).await;
        keys(&state, &admin, &PROVIDERS).await;
        keys(&state, &admin, &[Service::Binance]).await;
        let theirs = another(&state, &ready, &admin, "Theirs").await;
        for (owner, agent) in [(user, live), (user, &idle), (&admin, &theirs)] {
            go_live(&state, owner, agent.id, CONSENT, now())
                .await
                .unwrap();
        }
        for (owner, agent) in [(user, live), (user, &on_paper), (&admin, &theirs)] {
            act(&state, owner, agent.id, Action::Start, now())
                .await
                .unwrap();
        }
        let states = async || {
            [
                state_of(db, live).await,
                state_of(db, &on_paper).await,
                state_of(db, &idle).await,
                state_of(db, &theirs).await,
            ]
        };
        let as_started = [State::Running, State::Running, State::Draft, State::Running];
        assert_eq!(states().await, as_started);

        // While Live mode is open, a start of the service changes nothing.
        assert_eq!(apply_live_mode(&state, later()).await.unwrap(), 0);
        assert_eq!(states().await, as_started);
        assert_eq!(notified(db).await, []);

        // The operator closes it, and starts the service again.
        let closed = config_with("live_mode_open = true", "live_mode_open = false");
        let closed = restarted(&state, &closed);
        assert_eq!(apply_live_mode(&closed, at(2)).await.unwrap(), 1);
        assert_eq!(
            states().await,
            [State::Paused, State::Running, State::Draft, State::Running]
        );
        assert_eq!(
            notified(db).await,
            [(
                Some(live.id),
                notification::Event::AgentPaused,
                "Scalper is paused: Live mode is closed. It runs again when you resume it, once \
                 Live mode is open."
                    .to_owned()
            )]
        );
        let pauses: Vec<Event> = audited(db)
            .await
            .into_iter()
            .filter(|(action, ..)| action == "agent_paused")
            .collect();
        // The service paused it: nobody is the actor.
        let details = json!({ "user": user.id, "agent": live.id, "cause": "live_mode_closed" });
        assert_eq!(pauses, [("agent_paused".to_owned(), None, at(2), details)]);
        // The next start finds nothing more to pause.
        assert_eq!(apply_live_mode(&closed, at(3)).await.unwrap(), 0);
        assert_eq!(notified(db).await.len(), 1);

        // Nothing lets a Live agent of the user run: no resume, and no
        // start of one that is stopped or was never started.
        let held = || Refusal::Blocked(vec![Blocker::LiveClosed]);
        let refused = act(&closed, user, live.id, Action::Resume, at(3)).await;
        assert_eq!(refusal(refused), held());
        let refused = act(&closed, user, idle.id, Action::Start, at(3)).await;
        assert_eq!(refusal(refused), held());
        assert_eq!(
            Blocker::LiveClosed.to_string(),
            "Live mode is not open. The agent runs once it is, or after you switch it to Paper."
        );
        let paused = reload(db, live).await;
        let found = blockers(db, &closed.settings, &paused, at(3)).await;
        assert_eq!(found.unwrap(), [Blocker::LiveClosed]);
        // The Administrator's agent is not held, and the one on paper is
        // none of this.
        let found = blockers(db, &closed.settings, &reload(db, &theirs).await, at(3)).await;
        assert_eq!(found.unwrap(), []);
        let found = blockers(db, &closed.settings, &reload(db, &on_paper).await, at(3)).await;
        assert_eq!(found.unwrap(), []);

        // The user stops it, takes it back to paper, and it runs there.
        act(&closed, user, live.id, Action::Stop, at(3))
            .await
            .unwrap();
        let refused = act(&closed, user, live.id, Action::Start, at(3)).await;
        assert_eq!(refusal(refused), held());
        go_paper(&closed, user, live.id, at(3)).await.unwrap();
        act(&closed, user, live.id, Action::Start, at(3))
            .await
            .unwrap();
        let refused = go_live(&closed, user, on_paper.id, CONSENT, at(3)).await;
        assert_eq!(refusal(refused), Refusal::LiveClosed);

        // An account that is no longer an Administrator's is a user's: its
        // Live agent is paused at the start after that.
        let mut account: user::ActiveModel = admin.clone().into();
        account.role = Set(user::Role::User);
        account.update(db).await.unwrap();
        assert_eq!(apply_live_mode(&closed, at(4)).await.unwrap(), 1);
        assert_eq!(state_of(db, &theirs).await, State::Paused);
        assert_eq!(state_of(db, live).await, State::Running);
        assert_eq!(state_of(db, &on_paper).await, State::Running);

        // Open again: the user resumes what was paused.
        act(&state, &admin, theirs.id, Action::Resume, at(5))
            .await
            .unwrap();
    }

    /// AGT-009: two Live agents of a user, who has one Binance credential,
    /// do not trade the same pair on the same market type.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn two_live_agents_do_not_trade_one_pair_on_one_market() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, first) = (&ready.user, &ready.agent);
        keys(&state, user, &[Service::Binance]).await;
        let second = another(&state, &ready, user, "Swing").await;
        let grace = testing::account(db, "grace", now()).await;
        keys(&state, &grace, &PROVIDERS).await;
        keys(&state, &grace, &[Service::Binance]).await;
        let hers = another(&state, &ready, &grace, "Hers").await;
        for (owner, agent) in [(user, first), (user, &second), (&grace, &hers)] {
            go_live(&state, owner, agent.id, CONSENT, now())
                .await
                .unwrap();
        }
        let start = async |owner: &user::Model, agent: &agent::Model| {
            act(&state, owner, agent.id, Action::Start, now()).await
        };
        let same_pair = || {
            Refusal::Blocked(vec![Blocker::SamePair {
                name: "Scalper".to_owned(),
                market: MarketType::Spot,
                pair: "BTCUSDT".to_owned(),
            }])
        };

        start(user, first).await.unwrap();
        assert_eq!(refusal(start(user, &second).await), same_pair());
        // Another user has another credential.
        start(&grace, &hers).await.unwrap();

        // While the first is paused or in error it has not let go of the
        // pair.
        for held in [State::Paused, State::Error] {
            set_state(db, first, held).await;
            assert_eq!(refusal(start(user, &second).await), same_pair(), "{held}");
        }
        // Nor while it is stopped with a position on the pair.
        set_state(db, first, State::Stopped).await;
        let position = open_trade(db, first).await;
        assert_eq!(refusal(start(user, &second).await), same_pair());
        close_trade(db, position).await;

        // The other market, or another pair, is another matter. So is paper:
        // it sends no order.
        let stored = form(&state, &ready.team);
        let swing = |change: fn(&mut Submitted)| {
            let mut submitted = Submitted {
                name: "Swing".to_owned(),
                ..stored.clone()
            };
            change(&mut submitted);
            submitted
        };
        set_state(db, first, State::Running).await;
        let on_futures = swing(|form| form.market_type = "futures".to_owned());
        save(&state, user, second.id, &on_futures, now())
            .await
            .unwrap();
        start(user, &second).await.unwrap();
        act(&state, user, second.id, Action::Stop, now())
            .await
            .unwrap();
        let other_pair = swing(|form| form.pair = "ETHUSDT".to_owned());
        save(&state, user, second.id, &other_pair, now())
            .await
            .unwrap();
        start(user, &second).await.unwrap();
        act(&state, user, second.id, Action::Stop, now())
            .await
            .unwrap();
        save(&state, user, second.id, &swing(|_| ()), now())
            .await
            .unwrap();
        assert_eq!(refusal(start(user, &second).await), same_pair());
        go_paper(&state, user, second.id, now()).await.unwrap();
        start(user, &second).await.unwrap();
        act(&state, user, second.id, Action::Stop, now())
            .await
            .unwrap();
        go_live(&state, user, second.id, CONSENT, now())
            .await
            .unwrap();

        // The first is stopped and holds nothing: the second takes the pair,
        // and then the first does not start.
        act(&state, user, first.id, Action::Stop, now())
            .await
            .unwrap();
        start(user, &second).await.unwrap();
        let taken = Refusal::Blocked(vec![Blocker::SamePair {
            name: "Swing".to_owned(),
            market: MarketType::Spot,
            pair: "BTCUSDT".to_owned(),
        }]);
        assert_eq!(refusal(start(user, first).await), taken);
    }

    /// AGT-001, AGT-006: a copy is a new agent, so it is a draft that trades
    /// on paper.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_copy_of_an_agent_is_a_new_draft_on_paper() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        keys(&state, &user, &[Service::Binance]).await;
        go_live(&state, &user, agent.id, CONSENT, now())
            .await
            .unwrap();
        act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let source = reload(db, &agent).await;
        assert_eq!((source.mode, source.state), (Mode::Live, State::Running));

        let copy = duplicate(&state, &user, agent.id, later()).await.unwrap();
        assert_ne!(copy.id, source.id);
        let expected = agent::Model {
            id: copy.id,
            name: "Copy of Scalper".to_owned(),
            mode: Mode::Paper,
            state: State::Draft,
            created_at: later(),
            updated_at: later(),
            ..source.clone()
        };
        assert_eq!(copy, expected);
        assert_eq!(reload(db, &copy).await, copy);
        assert_eq!(models_of(db, &copy).await, models_of(db, &source).await);
        // The agent it was made from is as it was.
        assert_eq!(reload(db, &agent).await, source);
        let created = json!({ "user": user.id, "agent": copy.id, "copy_of": source.id });
        let events = audited(db).await;
        assert_eq!(
            events.last(),
            Some(&event("agent_created", &user, later(), created))
        );

        // A model that was removed since is copied with the rest, and is in
        // the way of a start.
        set_status(db, &team[0], provider_model::Status::Removed).await;
        let copy = duplicate(&state, &user, agent.id, later()).await.unwrap();
        let found = blockers(db, &state.settings, &copy, now()).await.unwrap();
        let removed = Blocker::ModelRemoved {
            role: Role::MarketAnalyst,
            model: "gemini-test-1 (test)".to_owned(),
        };
        assert_eq!(found, [removed]);
    }

    /// AGT-001: an agent is archived while it is stopped and holds no
    /// position. Then it takes no further action.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_is_archived_only_while_stopped_with_no_position() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;

        for from in [State::Running, State::Paused, State::Error] {
            set_state(db, &agent, from).await;
            let refused = archive(&state, &user, agent.id, later()).await;
            assert_eq!(refusal(refused), Refusal::NotAtRest, "{from}");
        }
        set_state(db, &agent, State::Stopped).await;
        let position = open_trade(db, &agent).await;
        let refused = archive(&state, &user, agent.id, later()).await;
        assert_eq!(refusal(refused), Refusal::NotAtRest);
        assert_eq!(reload(db, &agent).await.archived_at, None);
        close_trade(db, position).await;

        let archived = archive(&state, &user, agent.id, later()).await.unwrap();
        // Archiving is no state: the agent is archived in the state it
        // rests in (AGT-004).
        assert_eq!(archived.state, State::Stopped);
        assert_eq!(archived.archived_at, Some(later()));
        assert_eq!(archived.updated_at, later());
        assert_eq!(reload(db, &agent).await, archived);
        let details = json!({ "user": user.id, "agent": agent.id });
        let events = audited(db).await;
        assert_eq!(
            events.last(),
            Some(&event("agent_archived", &user, later(), details))
        );

        // It takes no further action.
        let stored = form(&state, &team);
        let id = agent.id;
        let refused = [
            act(&state, &user, id, Action::Start, at(2))
                .await
                .map(|_| ()),
            save(&state, &user, id, &stored, at(2)).await.map(|_| ()),
            archive(&state, &user, id, at(2)).await.map(|_| ()),
            go_live(&state, &user, id, CONSENT, at(2)).await.map(|_| ()),
            go_paper(&state, &user, id, at(2)).await.map(|_| ()),
        ];
        for outcome in refused {
            assert_eq!(refusal(outcome), Refusal::Archived);
        }
        assert_eq!(reload(db, &agent).await, archived);
        assert_eq!(stop_all(&state, &user, at(2)).await.unwrap(), 0);
        let account = user::Entity::find_by_id(user.id).one(db).await.unwrap();
        assert_eq!(account.unwrap().risk_acknowledged_at, None);
        // A draft is archived as well: it rests too.
        let draft = create(&state, &user, &stored, at(2)).await.unwrap();
        let archived = archive(&state, &user, draft.id, at(2)).await.unwrap();
        assert_eq!(archived.state, State::Draft);
    }

    /// ACC-004: another user's agent is no agent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn another_users_agent_is_no_agent() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { team, agent, .. } = ready(&state).await;
        let other = testing::account(db, "grace", now()).await;
        keys(&state, &other, &PROVIDERS).await;
        let stored = form(&state, &team);
        let id = agent.id;

        let mut refused = vec![
            save(&state, &other, id, &stored, later()).await.map(|_| ()),
            duplicate(&state, &other, id, later()).await.map(|_| ()),
            archive(&state, &other, id, later()).await.map(|_| ()),
            go_live(&state, &other, id, CONSENT, later())
                .await
                .map(|_| ()),
            go_paper(&state, &other, id, later()).await.map(|_| ()),
        ];
        for action in Action::ALL {
            let outcome = act(&state, &other, id, action, later()).await;
            refused.push(outcome.map(|_| ()));
        }
        // Nor is one that does not exist.
        refused.push(
            act(&state, &other, id + 100, Action::Start, later())
                .await
                .map(|_| ()),
        );
        for outcome in refused {
            assert_eq!(refusal(outcome), Refusal::NoAgent);
        }
        assert_eq!(reload(db, &agent).await, agent);
        assert_eq!(agent::Entity::find().count(db).await.unwrap(), 1);
        assert_eq!(stop_all(&state, &other, later()).await.unwrap(), 0);
        // Nothing of it is in the other user's trail, and the other user
        // has acknowledged nothing.
        let actors: Vec<Option<i64>> = audited(db).await.into_iter().map(|event| event.1).collect();
        assert_eq!(actors, [Some(agent.user_id)]);
        let account = user::Entity::find_by_id(other.id).one(db).await.unwrap();
        assert_eq!(account.unwrap().risk_acknowledged_at, None);
    }

    /// AGT-004: the changes of state of an agent are read from the audit
    /// trail, whoever caused them.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_history_of_an_agent_is_what_the_trail_holds_about_it() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        let other = another(&state, &ready, user, "Swing").await;

        act(&state, user, agent.id, Action::Start, at(1))
            .await
            .unwrap();
        act(&state, user, other.id, Action::Start, at(1))
            .await
            .unwrap();
        // The service pauses both: a key they need is deleted (KEY-009).
        let paused = credentials::delete(&state, user, Service::Grok, at(2)).await;
        assert_eq!(paused.unwrap(), 2);
        act(&state, user, agent.id, Action::Stop, at(3))
            .await
            .unwrap();

        let told = async |limit: u64| {
            let events = history(db, agent.id, limit).await.unwrap();
            events
                .into_iter()
                .map(|event| {
                    let details = event.details.unwrap_or_default();
                    let cause = details["cause"].as_str().map(str::to_owned);
                    assert_eq!(details["agent"], json!(agent.id));
                    (event.action, event.occurred_at, cause)
                })
                .collect::<Vec<_>>()
        };
        let line = |action: &str, hour: i64, cause: Option<&str>| {
            (action.to_owned(), at(hour), cause.map(str::to_owned))
        };
        // The newest first, and nothing of the other agent.
        let all = [
            line("agent_stopped", 3, Some("user")),
            line("agent_paused", 2, Some("credential_deleted")),
            line("agent_started", 1, Some("user")),
            line("agent_created", 0, None),
        ];
        assert_eq!(told(50).await, all);
        assert_eq!(told(2).await, all[..2]);
        assert_eq!(history(db, other.id, 50).await.unwrap().len(), 3);
        assert_eq!(history(db, other.id + 100, 50).await.unwrap().len(), 0);
    }

    /// TEAM-005: a role takes a model only of a provider that the user holds
    /// a valid key for. A role that keeps its model is not asked again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_role_takes_a_model_only_with_a_valid_key() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let user = testing::account(db, "ada", now()).await;
        let team = catalog(db).await;
        let submitted = form(&state, &team);
        let no_key = |role, service| Refusal::Invalid(Invalid::NoValidKey { role, service });

        // Another user's keys are no keys of this one (ACC-004).
        let grace = testing::account(db, "grace", now()).await;
        keys(&state, &grace, &PROVIDERS).await;
        let refused = create(&state, &user, &submitted, now()).await;
        assert_eq!(
            refusal(refused),
            no_key(Role::MarketAnalyst, Service::Gemini)
        );
        keys(&state, &user, &PROVIDERS[..3]).await;
        let refused = create(&state, &user, &submitted, now()).await;
        assert_eq!(
            refusal(refused),
            no_key(Role::RiskReviewer, Service::Claude)
        );
        assert_eq!(agent::Entity::owned_by(user.id).count(db).await.unwrap(), 0);
        assert_eq!(
            role_assignment::Entity::owned_by(user.id)
                .count(db)
                .await
                .unwrap(),
            0
        );

        // A team on the providers that the user has a key for is created.
        let other_gpt = model(db, ProviderId::Gpt, "gpt-test-2").await;
        let three = Submitted {
            risk_reviewer: other_gpt.id.to_string(),
            same_provider: "yes".to_owned(),
            ..submitted.clone()
        };
        let agent = create(&state, &user, &three, now()).await.unwrap();
        // With a key for Claude, the Risk Reviewer moves to its model.
        let refused = save(&state, &user, agent.id, &submitted, now()).await;
        assert_eq!(
            refusal(refused),
            no_key(Role::RiskReviewer, Service::Claude)
        );
        keys(&state, &user, &PROVIDERS[3..]).await;
        save(&state, &user, agent.id, &submitted, now())
            .await
            .unwrap();
        let expected: Vec<Option<i64>> = team.iter().map(|model| Some(model.id)).collect();
        assert_eq!(models_of(db, &agent).await, expected);

        // A key that does not pass its check, or has not passed one, is no
        // valid key.
        let other_grok = model(db, ProviderId::Grok, "grok-test-2").await;
        let to_grok = Submitted {
            sentiment_news_analyst: other_grok.id.to_string(),
            ..submitted.clone()
        };
        for validity in [ValidationState::Invalid, ValidationState::Unchecked] {
            set_validity(db, &user, Service::Grok, validity).await;
            let refused = save(&state, &user, agent.id, &to_grok, now()).await;
            let role = Role::SentimentNewsAnalyst;
            assert_eq!(
                refusal(refused),
                no_key(role, Service::Grok),
                "{validity:?}"
            );
            let refused = create(&state, &user, &submitted, now()).await;
            assert_eq!(
                refusal(refused),
                no_key(role, Service::Grok),
                "{validity:?}"
            );
        }
        // The role keeps its model: the rest of the agent is saved, and the
        // missing key is in the way of its start (AGT-005).
        let renamed = Submitted {
            name: "Renamed".to_owned(),
            strategist: other_gpt.id.to_string(),
            ..submitted.clone()
        };
        let saved = save(&state, &user, agent.id, &renamed, later()).await;
        assert_eq!(saved.unwrap().name, "Renamed");
        assert_eq!(models_of(db, &agent).await[2], Some(other_gpt.id));
        assert_eq!(models_of(db, &agent).await[1], Some(team[1].id));
        let found = blockers(db, &state.settings, &agent, now()).await.unwrap();
        assert_eq!(found, [Blocker::InvalidKey(Service::Grok)]);

        // With the key valid again the role moves.
        set_validity(db, &user, Service::Grok, ValidationState::Valid).await;
        save(&state, &user, agent.id, &to_grok, later())
            .await
            .unwrap();
        assert_eq!(models_of(db, &agent).await[1], Some(other_grok.id));

        // A copy takes the team as it is, whatever keys there are.
        credentials::delete(&state, &user, Service::Gemini, later())
            .await
            .unwrap();
        let copy = duplicate(&state, &user, agent.id, later()).await.unwrap();
        assert_eq!(models_of(db, &copy).await, models_of(db, &agent).await);
    }

    /// TEAM-008: one provider holds more than one role of an agent only by
    /// the user's explicit choice.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn one_provider_holds_more_than_one_role_only_by_choice() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let stored = form(&state, &team);
        let same = |service| Refusal::Invalid(Invalid::SameProvider(service));

        // The same model in two roles, and two models of one provider.
        let other_gpt = model(db, ProviderId::Gpt, "gpt-test-2").await;
        for reviewer in [&team[2], &other_gpt] {
            let shared = Submitted {
                risk_reviewer: reviewer.id.to_string(),
                ..stored.clone()
            };
            let refused = create(&state, &user, &shared, now()).await;
            assert_eq!(refusal(refused), same(Service::Gpt));
            let refused = save(&state, &user, agent.id, &shared, now()).await;
            assert_eq!(refusal(refused), same(Service::Gpt));
        }
        let expected: Vec<Option<i64>> = team.iter().map(|model| Some(model.id)).collect();
        assert_eq!(models_of(db, &agent).await, expected);
        assert_eq!(agent::Entity::owned_by(user.id).count(db).await.unwrap(), 1);

        // By the user's choice it does.
        let chosen = Submitted {
            risk_reviewer: other_gpt.id.to_string(),
            same_provider: "yes".to_owned(),
            ..stored.clone()
        };
        save(&state, &user, agent.id, &chosen, now()).await.unwrap();
        assert_eq!(models_of(db, &agent).await[3], Some(other_gpt.id));
        let created = create(&state, &user, &chosen, now()).await.unwrap();
        assert_eq!(models_of(db, &created).await[3], Some(other_gpt.id));

        // The form of the agent keeps the choice, so that it is saved again
        // as it is. Without it, the team is refused as before.
        let saved = reload(db, &agent).await;
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(models_of(db, &agent).await.into_iter().flatten())
            .collect();
        let shown = Submitted::of(&saved, &models, true);
        assert_eq!(shown, chosen);
        save(&state, &user, agent.id, &shown, now()).await.unwrap();
        let unchosen = Submitted::of(&saved, &models, false);
        let refused = save(&state, &user, agent.id, &unchosen, now()).await;
        assert_eq!(refusal(refused), same(Service::Gpt));

        // A team of four providers needs no choice, and takes none amiss.
        let four = Submitted {
            same_provider: "yes".to_owned(),
            ..stored.clone()
        };
        save(&state, &user, agent.id, &four, now()).await.unwrap();
        save(&state, &user, agent.id, &stored, now()).await.unwrap();
        assert_eq!(models_of(db, &agent).await, expected);

        // A copy takes the team as it was chosen.
        let copy = duplicate(&state, &user, created.id, later()).await.unwrap();
        assert_eq!(models_of(db, &copy).await[3], Some(other_gpt.id));
    }

    /// TEAM-006, TEAM-007: a recommended reassignment is applied when the
    /// user confirms it, and as the user was shown it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_recommended_team_is_applied_when_the_user_confirms_it() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service_with(&team::tests::config_with_minimum(4)).await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, team, agent) = (&ready.user, &ready.team, &ready.agent);
        let [gemini, grok, gpt, claude] = team;
        let as_created: Vec<Option<i64>> = team.iter().map(|model| Some(model.id)).collect();
        let changed = |result| assert_eq!(refusal(result), Refusal::RecommendationChanged);

        // Nothing is measured, so nothing is recommended, and nothing is
        // there to apply.
        changed(apply_recommended(&state, user, agent.id, &[], now()).await);
        let exchange = [(Role::Strategist, claude.id), (Role::RiskReviewer, gpt.id)];
        changed(apply_recommended(&state, user, agent.id, &exchange, now()).await);

        team::tests::measured_exchange(db, agent, team).await;
        let review = team::review(db, &state.settings, agent).await.unwrap();
        assert_eq!(review.moves(), exchange);
        // TEAM-007: nothing is applied by itself.
        assert_eq!(
            reassign_automatically(&state, agent.timeframe, now()).await,
            0
        );
        assert_eq!(models_of(db, agent).await, as_created);

        // What the user confirms is what is recommended now: a part of it,
        // or another model, is no confirmation of it.
        changed(apply_recommended(&state, user, agent.id, &exchange[..1], now()).await);
        let other = [(Role::Strategist, claude.id), (Role::RiskReviewer, grok.id)];
        changed(apply_recommended(&state, user, agent.id, &other, now()).await);
        changed(apply_recommended(&state, user, agent.id, &[], now()).await);
        assert_eq!(models_of(db, agent).await, as_created);
        // Another user's agent is no agent (ACC-004).
        let grace = testing::account(db, "grace", now()).await;
        let refused = apply_recommended(&state, &grace, agent.id, &exchange, now()).await;
        assert_eq!(refusal(refused), Refusal::NoAgent);
        assert_eq!(audited(db).await.len(), 1);

        // The agent runs, and keeps running with its new team.
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let applied = apply_recommended(&state, user, agent.id, &exchange, later()).await;
        let applied = applied.unwrap();
        assert_eq!(
            (applied.state, applied.updated_at),
            (State::Running, later())
        );
        assert_eq!(
            models_of(db, agent).await,
            [
                Some(gemini.id),
                Some(grok.id),
                Some(claude.id),
                Some(gpt.id)
            ]
        );
        assert_eq!(
            blockers(db, &state.settings, &applied, now())
                .await
                .unwrap(),
            []
        );
        let reassigned = json!({
            "user": user.id,
            "agent": agent.id,
            "cause": "user",
            "rule": 1,
            "roles": {
                "strategist": { "from": gpt.id, "to": claude.id },
                "risk_reviewer": { "from": claude.id, "to": gpt.id },
            },
        });
        let events = audited(db).await;
        assert_eq!(
            events.last(),
            Some(&event("agent_team_reassigned", user, later(), reassigned))
        );
        assert_eq!(history(db, agent.id, 50).await.unwrap().len(), 3);

        // The team is as strong as anything that is measured: nothing more
        // is recommended, and the same confirmation applies nothing twice.
        let review = team::review(db, &state.settings, &applied).await.unwrap();
        assert_eq!(review.moves(), []);
        changed(apply_recommended(&state, user, agent.id, &exchange, later()).await);
        assert_eq!(audited(db).await.len(), events.len());

        // An archived agent takes no further action.
        let draft = another(&state, &ready, user, "Swing").await;
        let review = team::review(db, &state.settings, &draft).await.unwrap();
        assert_eq!(review.moves(), exchange);
        archive(&state, user, draft.id, later()).await.unwrap();
        let refused = apply_recommended(&state, user, draft.id, &exchange, later()).await;
        assert_eq!(refusal(refused), Refusal::Archived);
    }

    /// TEAM-007: with automatic role assignment, which is off unless the
    /// user switches it on, a recommended reassignment is applied at the
    /// candle close of an agent that runs.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn roles_are_reassigned_automatically_only_where_it_is_switched_on() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service_with(&team::tests::config_with_minimum(4)).await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, grok, gpt, claude] = &team;
        let as_created: Vec<Option<i64>> = team.iter().map(|model| Some(model.id)).collect();
        let exchanged = vec![
            Some(gemini.id),
            Some(grok.id),
            Some(claude.id),
            Some(gpt.id),
        ];

        // The agent of `ready` has it off. Three have it on: one that runs
        // on the same timeframe, one that runs on another, and a draft.
        let with = async |name: &str, timeframe: &str| {
            let submitted = Submitted {
                name: name.to_owned(),
                timeframe: timeframe.to_owned(),
                automatic_roles: "yes".to_owned(),
                ..form(&state, &team)
            };
            let created = create(&state, &user, &submitted, now()).await.unwrap();
            assert!(created.automatic_roles);
            created
        };
        let automatic = with("Automatic", "1H").await;
        let daily = with("Daily", "1D").await;
        let draft = with("Draft", "1H").await;
        assert!(!agent.automatic_roles);
        for agent in [&agent, &automatic, &daily] {
            act(&state, &user, agent.id, Action::Start, now())
                .await
                .unwrap();
        }

        // Nothing is measured: a candle close reassigns nothing.
        assert_eq!(
            reassign_automatically(&state, Timeframe::H1, at(1)).await,
            0
        );
        // The experience is the user's, whichever agent made it.
        team::tests::measured_exchange(db, &agent, &team).await;
        for agent in [&agent, &automatic, &daily, &draft] {
            let review = team::review(db, &state.settings, agent).await.unwrap();
            assert_eq!(review.moves().len(), 2, "{}", agent.name);
        }

        // The candle of one hour closes.
        assert_eq!(
            reassign_automatically(&state, Timeframe::H1, at(2)).await,
            1
        );
        assert_eq!(models_of(db, &automatic).await, exchanged);
        // Not the agent that has it off, not the one whose candle did not
        // close, and not the one that does not run.
        for agent in [&agent, &daily, &draft] {
            assert_eq!(models_of(db, agent).await, as_created, "{}", agent.name);
        }
        let running = reload(db, &automatic).await;
        assert_eq!((running.state, running.updated_at), (State::Running, at(2)));
        // The service did it, and the trail says so (AGT-004).
        let reassigned = json!({
            "user": user.id,
            "agent": automatic.id,
            "cause": "automatic",
            "rule": 1,
            "roles": {
                "strategist": { "from": gpt.id, "to": claude.id },
                "risk_reviewer": { "from": claude.id, "to": gpt.id },
            },
        });
        let by_the_service = ("agent_team_reassigned".to_owned(), None, at(2), reassigned);
        assert_eq!(audited(db).await.last(), Some(&by_the_service));

        // The next candle finds nothing more to do.
        let events = audited(db).await.len();
        assert_eq!(
            reassign_automatically(&state, Timeframe::H1, at(3)).await,
            0
        );
        assert_eq!(audited(db).await.len(), events);

        // The scheduler calls this at the close of a candle of one day.
        let shutdown = CancellationToken::new();
        on_candle_close(state.clone(), Timeframe::D1, at(24), Utc::now(), shutdown).await;
        assert_eq!(models_of(db, &daily).await, exchanged);
        assert_eq!(reload(db, &daily).await.updated_at, at(24));
        // DEC-001: and the agent of that timeframe decided, with the team
        // it was just given.
        let decided = decisions::timeline(db, daily.id, None, 10).await.unwrap();
        assert_eq!(decided.len(), 1);
        assert_eq!(decided[0].candle_close_at, at(24));
        let hourly = decisions::timeline(db, automatic.id, None, 10)
            .await
            .unwrap();
        assert!(hourly.is_empty());

        // Switched off again, nothing is applied without the user. The
        // recommendation waits for a confirmation, which the user gives.
        let off = Submitted {
            name: "Draft".to_owned(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, draft.id, &off, at(25)).await.unwrap();
        assert!(!saved.automatic_roles);
        act(&state, &user, draft.id, Action::Start, at(25))
            .await
            .unwrap();
        assert_eq!(
            reassign_automatically(&state, Timeframe::H1, at(26)).await,
            0
        );
        assert_eq!(models_of(db, &draft).await, as_created);
        let moves = [(Role::Strategist, claude.id), (Role::RiskReviewer, gpt.id)];
        apply_recommended(&state, &user, draft.id, &moves, at(27))
            .await
            .unwrap();
        assert_eq!(models_of(db, &draft).await, exchanged);

        // A copy of an agent that has it on is a new agent: it has it off.
        let copy = duplicate(&state, &user, automatic.id, at(28))
            .await
            .unwrap();
        assert!(!copy.automatic_roles);
        assert!(reload(db, &automatic).await.automatic_roles);
    }

    /// DXP-007: the roles of a new agent are told their record. The user
    /// switches that off and on for an agent, whatever its state, and a copy
    /// has it as the agent it is made from.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_record_in_prompts_is_on_until_the_user_switches_it_off() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        assert!(agent.experience_in_prompts);
        act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();

        // The box is not ticked: a running agent is saved without it.
        let off = Submitted {
            experience_in_prompts: String::new(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &off, at(1)).await.unwrap();
        assert!(!saved.experience_in_prompts);
        assert_eq!(state_of(db, &agent).await, State::Running);
        // Its form holds what is stored.
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(&team)
            .map(|(role, model)| (role, model.id))
            .collect();
        assert_eq!(Submitted::of(&saved, &models, false), off);
        let copy = duplicate(&state, &user, agent.id, at(2)).await.unwrap();
        assert!(!copy.experience_in_prompts);

        let on = form(&state, &team);
        let saved = save(&state, &user, agent.id, &on, at(3)).await.unwrap();
        assert!(saved.experience_in_prompts);
        assert_eq!(Submitted::of(&saved, &models, false), on);
        let copy = duplicate(&state, &user, agent.id, at(4)).await.unwrap();
        assert!(copy.experience_in_prompts);
    }

    /// TXP-005: the Strategist and the Risk Reviewer of a new agent are told
    /// its latest trades and lessons. The user switches that off and on for
    /// an agent, apart from the record of DXP-007, and a copy has it as the
    /// agent it is made from.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_lessons_in_prompts_are_on_until_the_user_switches_them_off() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let Ready { user, team, agent } = ready(&state).await;
        assert!(agent.lessons_in_prompts);

        let off = Submitted {
            lessons_in_prompts: String::new(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &off, at(1)).await.unwrap();
        assert!(!saved.lessons_in_prompts);
        // The other box is as it was.
        assert!(saved.experience_in_prompts);
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(&team)
            .map(|(role, model)| (role, model.id))
            .collect();
        assert_eq!(Submitted::of(&saved, &models, false), off);
        let copy = duplicate(&state, &user, agent.id, at(2)).await.unwrap();
        assert!(!copy.lessons_in_prompts && copy.experience_in_prompts);

        let on = form(&state, &team);
        let saved = save(&state, &user, agent.id, &on, at(3)).await.unwrap();
        assert!(saved.lessons_in_prompts);
        let copy = duplicate(&state, &user, agent.id, at(4)).await.unwrap();
        assert!(copy.lessons_in_prompts);
    }

    /// ENX-011: the Strategist and the Risk Reviewer of a new agent are told
    /// their entry experience. The user switches that off and on for an
    /// agent, apart from the two other boxes, and a copy has it as the agent
    /// it is made from.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_entries_in_prompts_are_on_until_the_user_switches_them_off() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let Ready { user, team, agent } = ready(&state).await;
        assert!(agent.entries_in_prompts);

        let off = Submitted {
            entries_in_prompts: String::new(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &off, at(1)).await.unwrap();
        assert!(!saved.entries_in_prompts);
        // The other boxes are as they were.
        assert!(saved.experience_in_prompts && saved.lessons_in_prompts);
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(&team)
            .map(|(role, model)| (role, model.id))
            .collect();
        assert_eq!(Submitted::of(&saved, &models, false), off);
        let copy = duplicate(&state, &user, agent.id, at(2)).await.unwrap();
        assert!(!copy.entries_in_prompts && copy.lessons_in_prompts);

        let on = form(&state, &team);
        let saved = save(&state, &user, agent.id, &on, at(3)).await.unwrap();
        assert!(saved.entries_in_prompts);
        let copy = duplicate(&state, &user, agent.id, at(4)).await.unwrap();
        assert!(copy.entries_in_prompts);
    }

    /// SLX-010: the Strategist and the Risk Reviewer of a new agent are told
    /// their stop-loss experience. The user switches that off and on for an
    /// agent, apart from the three other boxes, and a copy has it as the
    /// agent it is made from.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_stop_losses_in_prompts_are_on_until_the_user_switches_them_off() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let Ready { user, team, agent } = ready(&state).await;
        assert!(agent.stop_losses_in_prompts);

        let off = Submitted {
            stop_losses_in_prompts: String::new(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &off, at(1)).await.unwrap();
        assert!(!saved.stop_losses_in_prompts);
        // The other boxes are as they were.
        assert!(saved.experience_in_prompts && saved.lessons_in_prompts);
        assert!(saved.entries_in_prompts);
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(&team)
            .map(|(role, model)| (role, model.id))
            .collect();
        assert_eq!(Submitted::of(&saved, &models, false), off);
        let copy = duplicate(&state, &user, agent.id, at(2)).await.unwrap();
        assert!(!copy.stop_losses_in_prompts && copy.entries_in_prompts);

        let on = form(&state, &team);
        let saved = save(&state, &user, agent.id, &on, at(3)).await.unwrap();
        assert!(saved.stop_losses_in_prompts);
        let copy = duplicate(&state, &user, agent.id, at(4)).await.unwrap();
        assert!(copy.stop_losses_in_prompts);
    }

    /// TPX-010: the Strategist and the Risk Reviewer of a new agent are told
    /// their take-profit experience. The user switches that off and on for
    /// an agent, apart from the four other boxes, and a copy has it as the
    /// agent it is made from.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_take_profits_in_prompts_are_on_until_the_user_switches_them_off() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let Ready { user, team, agent } = ready(&state).await;
        assert!(agent.take_profits_in_prompts);

        let off = Submitted {
            take_profits_in_prompts: String::new(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &off, at(1)).await.unwrap();
        assert!(!saved.take_profits_in_prompts);
        // The other boxes are as they were.
        assert!(saved.experience_in_prompts && saved.lessons_in_prompts);
        assert!(saved.entries_in_prompts && saved.stop_losses_in_prompts);
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(&team)
            .map(|(role, model)| (role, model.id))
            .collect();
        assert_eq!(Submitted::of(&saved, &models, false), off);
        let copy = duplicate(&state, &user, agent.id, at(2)).await.unwrap();
        assert!(!copy.take_profits_in_prompts && copy.stop_losses_in_prompts);

        let on = form(&state, &team);
        let saved = save(&state, &user, agent.id, &on, at(3)).await.unwrap();
        assert!(saved.take_profits_in_prompts);
        let copy = duplicate(&state, &user, agent.id, at(4)).await.unwrap();
        assert!(copy.take_profits_in_prompts);
    }

    /// ACX-014: the Strategist and the Risk Reviewer of a new agent are told
    /// their action experience. The user switches that off and on for an
    /// agent, apart from the five other boxes, and a copy has it as the
    /// agent it is made from.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_actions_in_prompts_are_on_until_the_user_switches_them_off() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let Ready { user, team, agent } = ready(&state).await;
        assert!(agent.actions_in_prompts);

        let off = Submitted {
            actions_in_prompts: String::new(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &off, at(1)).await.unwrap();
        assert!(!saved.actions_in_prompts);
        // The other boxes are as they were.
        assert!(saved.experience_in_prompts && saved.lessons_in_prompts);
        assert!(saved.entries_in_prompts && saved.stop_losses_in_prompts);
        assert!(saved.take_profits_in_prompts);
        let models: Vec<(Role, i64)> = Role::ALL
            .into_iter()
            .zip(&team)
            .map(|(role, model)| (role, model.id))
            .collect();
        assert_eq!(Submitted::of(&saved, &models, false), off);
        let copy = duplicate(&state, &user, agent.id, at(2)).await.unwrap();
        assert!(!copy.actions_in_prompts && copy.take_profits_in_prompts);

        let on = form(&state, &team);
        let saved = save(&state, &user, agent.id, &on, at(3)).await.unwrap();
        assert!(saved.actions_in_prompts);
        let copy = duplicate(&state, &user, agent.id, at(4)).await.unwrap();
        assert!(copy.actions_in_prompts);
    }

    /// When the UTC day after [`now`] begins: twelve hours after it.
    fn midnight_after() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 23, 0, 0, 0).unwrap()
    }

    /// RSK-006: an agent that reaches its daily loss limit is paused until
    /// the next UTC day, and resumed by the service then. Nothing resumes
    /// it before: not its user, and not a higher limit.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_that_reaches_its_daily_loss_limit_is_paused_until_the_next_utc_day() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        assert_eq!(midnight_after(), at(12));

        // 6% of 1000 is 60. A trade loses its result, its fees and its
        // funding: 59.49 and 0.5 are 59.99.
        closed_trade(db, &agent, at(1), "-59.49").await;
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(1)).await, 0);
        assert_eq!(state_of(db, &agent).await, State::Running);
        // A trade that won gives the day room again, and one that lost
        // yesterday takes none.
        closed_trade(db, &agent, at(1), "20.5").await;
        closed_trade(db, &agent, now() - TimeDelta::hours(13), "-30").await;
        closed_trade(db, &agent, at(2), "-19.5").await;
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(2)).await, 0);
        // The limit is reached at the limit: 0.01 more.
        closed_trade(db, &agent, at(2), "0.49").await;
        // An agent is held at the close of its own timeframe.
        assert_eq!(hold_to_loss_limits(&state, Timeframe::M15, at(2)).await, 0);
        assert_eq!(state_of(db, &agent).await, State::Running);
        let events = audited(db).await.len();
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(2)).await, 1);

        let paused = reload(db, &agent).await;
        assert_eq!(paused.state, State::Paused);
        assert_eq!(paused.paused_until, Some(midnight_after()));
        assert_eq!(paused.updated_at, at(2));
        // AGT-004: with its time, its cause and nobody as its actor.
        let details = json!({
            "user": user.id,
            "agent": agent.id,
            "cause": "daily_loss_limit",
            "until": "2026-12-23T00:00:00Z",
        });
        let by_the_limit = ("agent_paused".to_owned(), None, at(2), details);
        assert_eq!(audited(db).await[events..], [by_the_limit]);
        // NTF-001.
        let message = "Scalper is paused until 23 December 2026 at 00:00 UTC: it has lost 6% of \
                       its allocated capital in this UTC day, and its daily loss limit is 6%.";
        let told = (
            Some(agent.id),
            notification::Event::RiskLimit,
            message.to_owned(),
        );
        assert_eq!(notified(db).await, [told]);
        // Once.
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(3)).await, 0);
        assert_eq!(notified(db).await.len(), 1);

        // Its user does not resume it before the day has passed.
        let held = Refusal::Blocked(vec![Blocker::DailyLoss {
            until: midnight_after(),
        }]);
        let refused = act(&state, &user, agent.id, Action::Resume, at(3)).await;
        assert_eq!(refusal(refused), held);
        assert_eq!(
            held.to_string(),
            "The agent cannot run as it is. The agent has reached its daily loss limit. It can \
             run again on 23 December 2026 at 00:00 UTC."
        );
        // Nor does a higher limit end it.
        let raised = Submitted {
            daily_loss_percent: "15".to_owned(),
            ..form(&state, &team)
        };
        let saved = save(&state, &user, agent.id, &raised, at(4)).await.unwrap();
        assert_eq!(saved.paused_until, Some(midnight_after()));
        let refused = act(&state, &user, agent.id, Action::Resume, at(4)).await;
        assert_eq!(refusal(refused), held);
        // Nor the service, a moment before midnight.
        let before = midnight_after() - TimeDelta::seconds(1);
        assert_eq!(resume_after_daily_loss(&state, None, before).await, 0);
        assert_eq!(state_of(db, &agent).await, State::Paused);

        // At midnight UTC it runs again, by the service.
        let events = audited(db).await.len();
        let resumed = resume_after_daily_loss(&state, Some(Timeframe::M15), midnight_after());
        assert_eq!(resumed.await, 0);
        let resumed = resume_after_daily_loss(&state, Some(Timeframe::H1), midnight_after());
        assert_eq!(resumed.await, 1);
        let running = reload(db, &agent).await;
        assert_eq!(running.state, State::Running);
        assert_eq!(running.paused_until, None);
        let details = json!({ "user": user.id, "agent": agent.id, "cause": "next_utc_day" });
        let next_day = ("agent_resumed".to_owned(), None, midnight_after(), details);
        assert_eq!(audited(db).await[events..], [next_day]);
        assert_eq!(notified(db).await.len(), 1);
        // What it lost yesterday is not lost today.
        let today = midnight_after();
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, today).await, 0);
        assert_eq!(resume_after_daily_loss(&state, None, today).await, 0);
        assert_eq!(state_of(db, &agent).await, State::Running);
    }

    /// RSK-006: the pause of the daily loss limit outlasts a stop and a
    /// start. An agent that was not running when it reached the limit does
    /// not run before the next UTC day either.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn nothing_runs_an_agent_past_its_daily_loss_limit_before_the_next_utc_day() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        let other = another(&state, &ready, user, "Swing").await;
        for agent in [agent, &other] {
            act(&state, user, agent.id, Action::Start, now())
                .await
                .unwrap();
        }
        // The other one is paused by its user when its position closes.
        act(&state, user, other.id, Action::Pause, at(1))
            .await
            .unwrap();
        closed_trade(db, agent, at(2), "-70").await;
        closed_trade(db, &other, at(2), "-70").await;
        let reached = apply_loss_limits(&state, user.id, agent.id, at(2)).await;
        let until = midnight_after();
        assert_eq!(reached.unwrap(), Some(LimitReached::DailyLoss { until }));
        // Not twice, and not for an agent that does not run.
        let again = apply_loss_limits(&state, user.id, agent.id, at(2)).await;
        assert_eq!(again.unwrap(), None);
        let paused = apply_loss_limits(&state, user.id, other.id, at(2)).await;
        assert_eq!(paused.unwrap(), None);
        assert_eq!(reload(db, &other).await.paused_until, None);
        assert_eq!(notified(db).await.len(), 1);

        let held = Refusal::Blocked(vec![Blocker::DailyLoss { until }]);
        // A stop is always allowed, and keeps what the limit holds.
        let stopped = act(&state, user, agent.id, Action::Stop, at(3)).await;
        assert_eq!(stopped.unwrap().paused_until, Some(until));
        let refused = act(&state, user, agent.id, Action::Start, at(3)).await;
        assert_eq!(refusal(refused), held);
        // The one that its user paused has lost as much today.
        let refused = act(&state, user, other.id, Action::Resume, at(3)).await;
        assert_eq!(refusal(refused), held);
        let found = blockers(db, &state.settings, &other, at(3)).await.unwrap();
        assert_eq!(found, [Blocker::DailyLoss { until }]);

        // The service resumes only what it paused: neither of these.
        assert_eq!(resume_after_daily_loss(&state, None, until).await, 0);
        assert_eq!(state_of(db, agent).await, State::Stopped);
        assert_eq!(state_of(db, &other).await, State::Paused);
        // Their user runs both again on the next UTC day.
        let started = act(&state, user, agent.id, Action::Start, until).await;
        let started = started.unwrap();
        assert_eq!(
            (started.state, started.paused_until),
            (State::Running, None)
        );
        // The losses of one day are far from the maximum drawdown: nothing
        // is measured anew.
        assert_eq!(started.drawdown_from, None);
        let resumed = act(&state, user, other.id, Action::Resume, until).await;
        assert_eq!(resumed.unwrap().state, State::Running);
    }

    /// RSK-006, AGT-005: an agent that cannot run when its day has passed
    /// stays paused, and its owner is told why, once.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_that_cannot_run_stays_paused_after_its_daily_loss() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, agent, .. } = ready(&state).await;
        act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        closed_trade(db, &agent, at(1), "-80").await;
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(1)).await, 1);
        // Meanwhile a key that it needs is no longer valid.
        set_validity(db, &user, Service::Gpt, ValidationState::Invalid).await;

        let events = audited(db).await.len();
        let midnight = midnight_after();
        assert_eq!(resume_after_daily_loss(&state, None, midnight).await, 0);
        let paused = reload(db, &agent).await;
        assert_eq!((paused.state, paused.paused_until), (State::Paused, None));
        assert_eq!(audited(db).await.len(), events);
        let told = notified(db).await;
        assert_eq!(told.len(), 2);
        assert_eq!(told[1].1, notification::Event::AgentPaused);
        assert_eq!(
            told[1].2,
            "Scalper stays paused. The day in which it reached its daily loss limit has passed, \
             but it cannot run as it is. Your GPT key is not valid. Check it or replace it on \
             the API keys page."
        );
        // It is an agent that is paused, like any other: the service does
        // not look at it again, and its user resumes it.
        let later = midnight + TimeDelta::hours(1);
        assert_eq!(resume_after_daily_loss(&state, None, later).await, 0);
        assert_eq!(notified(db).await.len(), 2);
        set_validity(db, &user, Service::Gpt, ValidationState::Valid).await;
        let resumed = act(&state, &user, agent.id, Action::Resume, later).await;
        assert_eq!(resumed.unwrap().state, State::Running);

        // A position that closed since midnight with a loss beyond the
        // limit holds the agent for another day.
        closed_trade(db, &agent, later, "-90").await;
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, later).await, 1);
        let day_after = midnight + TimeDelta::days(1);
        assert_eq!(reload(db, &agent).await.paused_until, Some(day_after));
        closed_trade(db, &agent, day_after + TimeDelta::minutes(5), "-90").await;
        let late = day_after + TimeDelta::minutes(10);
        assert_eq!(resume_after_daily_loss(&state, None, late).await, 0);
        let held = reload(db, &agent).await;
        let third_day = day_after + TimeDelta::days(1);
        assert_eq!(
            (held.state, held.paused_until),
            (State::Paused, Some(third_day))
        );
    }

    /// RSK-006: an agent that reaches its maximum drawdown is stopped. It
    /// runs again only when its user starts it, and is measured anew then.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_that_reaches_its_maximum_drawdown_is_stopped_until_its_user_starts_it() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        let other = another(&state, &ready, user, "Swing").await;
        for agent in [agent, &other] {
            act(&state, user, agent.id, Action::Start, now())
                .await
                .unwrap();
        }
        act(&state, user, other.id, Action::Pause, now())
            .await
            .unwrap();

        // 25% of 1000 is 250. It won 100, and then lost 249.99 of where
        // that took it, over three days: each trade also costs 0.5 of fees
        // and funding.
        let days = |count: i64| now() - TimeDelta::days(count);
        closed_trade(db, agent, days(4), "100.5").await;
        closed_trade(db, agent, days(3), "-99.5").await;
        closed_trade(db, agent, days(2), "-99.5").await;
        closed_trade(db, agent, at(1), "-49.49").await;
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(1)).await, 0);
        // The same losses stop an agent that is paused.
        closed_trade(db, &other, days(2), "-299.5").await;
        closed_trade(db, agent, at(1), "0.49").await;
        let events = audited(db).await.len();
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, at(2)).await, 2);

        let stopped = reload(db, agent).await;
        assert_eq!(
            (stopped.state, stopped.paused_until),
            (State::Stopped, None)
        );
        assert_eq!(state_of(db, &other).await, State::Stopped);
        let by_the_limit = |agent: &agent::Model, from: &str| {
            let details = json!({
                "user": user.id,
                "agent": agent.id,
                "cause": "max_drawdown",
                "from": from,
            });
            ("agent_stopped".to_owned(), None, at(2), details)
        };
        let expected = [
            by_the_limit(agent, "running"),
            by_the_limit(&other, "paused"),
        ];
        // The two are attended to at once, and either may be the first.
        let mut written = audited(db).await[events..].to_vec();
        written.sort_by_key(|event| event.3["agent"].as_i64());
        assert_eq!(written, expected);
        let mut told = notified(db).await;
        told.sort_by_key(|told| told.0);
        assert_eq!(told.len(), 2);
        assert_eq!(
            told[0],
            (
                Some(agent.id),
                notification::Event::RiskLimit,
                "Scalper is stopped: its drawdown is 25% of its allocated capital, and its \
                 maximum drawdown is 25%. It runs again only when you start it."
                    .to_owned()
            )
        );
        assert!(
            told[1]
                .2
                .starts_with("Swing is stopped: its drawdown is 30%")
        );

        // The service does not run it again, on no day.
        let next_day = midnight_after();
        assert_eq!(resume_after_daily_loss(&state, None, next_day).await, 0);
        assert_eq!(
            hold_to_loss_limits(&state, Timeframe::H1, next_day).await,
            0
        );
        assert_eq!(state_of(db, agent).await, State::Stopped);
        assert_eq!(audited(db).await.len(), events + 2);

        // Its user does, and its drawdown is measured anew from then.
        let started = act(&state, user, agent.id, Action::Start, next_day).await;
        let started = started.unwrap();
        assert_eq!(started.state, State::Running);
        assert_eq!(started.drawdown_from, Some(next_day));
        let details = json!({
            "user": user.id,
            "agent": agent.id,
            "cause": "user",
            "from": "stopped",
            "drawdown": "measured_anew",
        });
        let by_the_user = ("agent_started".to_owned(), Some(user.id), next_day, details);
        assert_eq!(audited(db).await.last(), Some(&by_the_user));
        let standing = Standing::read(db, &started, next_day).await.unwrap();
        assert_eq!(standing, Standing::default());
        let after = next_day + TimeDelta::hours(1);
        assert_eq!(hold_to_loss_limits(&state, Timeframe::H1, after).await, 0);
        assert_eq!(state_of(db, agent).await, State::Running);
        // What it loses from here counts again.
        closed_trade(db, agent, after, "-39.5").await;
        let standing = Standing::read(db, &started, after).await.unwrap();
        assert_eq!(standing.drawdown, decimal("40"));
        assert_eq!(standing.loss_today, decimal("40"));
        // A start that finds no drawdown reached leaves the measure as it
        // is.
        act(&state, user, agent.id, Action::Stop, after)
            .await
            .unwrap();
        let again = act(&state, user, agent.id, Action::Start, after).await;
        assert_eq!(again.unwrap().drawdown_from, Some(next_day));
    }

    /// RSK-006, DEC-001: at a candle close, an agent is held to its loss
    /// limits before it decides, and one whose day has passed runs and
    /// decides again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_candle_close_holds_an_agent_to_its_loss_limits_before_it_decides() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, agent, .. } = ready(&state).await;
        act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        closed_trade(db, &agent, at(1), "-75").await;

        let shutdown = CancellationToken::new();
        on_candle_close(
            state.clone(),
            Timeframe::H1,
            at(2),
            Utc::now(),
            shutdown.clone(),
        )
        .await;
        assert_eq!(state_of(db, &agent).await, State::Paused);
        let decided = decisions::timeline(db, agent.id, None, 10).await.unwrap();
        assert!(decided.is_empty(), "{decided:?}");

        // Every timeframe has a close at midnight UTC.
        let midnight = midnight_after();
        on_candle_close(state.clone(), Timeframe::H1, midnight, Utc::now(), shutdown).await;
        assert_eq!(state_of(db, &agent).await, State::Running);
        let decided = decisions::timeline(db, agent.id, None, 10).await.unwrap();
        assert_eq!(decided.len(), 1);
        assert_eq!(decided[0].candle_close_at, midnight);
    }

    /// The form of [`ready`] with the AI budgets `daily` and `monthly`.
    fn budgets(state: &AppState, ready: &Ready, daily: &str, monthly: &str) -> Submitted {
        Submitted {
            daily_ai_budget: daily.to_owned(),
            monthly_ai_budget: monthly.to_owned(),
            ..form(state, &ready.team)
        }
    }

    fn budgeted(level: Level, used_up: Option<budget::Kind>, paused: bool) -> Budgeted {
        Budgeted {
            level,
            used_up,
            paused,
        }
    }

    /// COST-006: the user is told when an agent has used 80% of a budget:
    /// once in the UTC day of a daily budget, and anew after the budget
    /// changed. A call of unknown cost adds nothing, and is told of
    /// (COST-003).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_user_is_told_once_when_an_agent_has_used_80_percent_of_a_budget() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        let with = |daily: &str| budgets(&state, &ready, daily, "40");
        save(&state, user, agent.id, &with("3.50"), now())
            .await
            .unwrap();
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let apply = |at| apply_ai_budgets(&state, user.id, agent.id, at);
        let event = notification::Event::BudgetThreshold;

        // Below 80% nothing is said. What was spent yesterday is not spent
        // today, and a call of unknown cost adds nothing.
        called(db, agent, at(1), Some("2.7999")).await;
        called(db, agent, at(1), None).await;
        called(db, agent, now() - TimeDelta::hours(13), Some("3")).await;
        let within = budgeted(Level::Within, None, false);
        assert_eq!(apply(at(1)).await.unwrap(), within);
        assert!(notified(db).await.is_empty());
        assert_eq!(reload(db, agent).await.daily_budget_warned_at, None);

        // 80% is reached at 80%: 0.0001 more.
        called(db, agent, at(2), Some("0.0001")).await;
        let warned = budgeted(Level::Warned, None, false);
        assert_eq!(apply(at(2)).await.unwrap(), warned);
        let message = "Scalper has used $2.80 of its daily AI budget of $3.50 in this UTC day: 80%. \
                       At 100% it is paused. 1 call of unknown cost is not counted.";
        assert_eq!(
            notified(db).await,
            [(Some(agent.id), event, message.to_owned())]
        );
        let told = reload(db, agent).await;
        assert_eq!(told.daily_budget_warned_at, Some(at(2)));
        assert_eq!(told.monthly_budget_warned_at, None);
        assert_eq!(told.state, State::Running);
        // Once in the day.
        called(db, agent, at(3), Some("0.1")).await;
        assert_eq!(apply(at(3)).await.unwrap(), warned);
        assert_eq!(notified(db).await.len(), 1);

        // Another budget is told of anew, at its own 80%.
        save(&state, user, agent.id, &with("3.60"), at(4))
            .await
            .unwrap();
        assert_eq!(reload(db, agent).await.daily_budget_warned_at, None);
        assert_eq!(apply(at(4)).await.unwrap(), warned);
        let message = "Scalper has used $2.90 of its daily AI budget of $3.60 in this UTC day: 80%. \
                       At 100% it is paused. 1 call of unknown cost is not counted.";
        let told = notified(db).await;
        assert_eq!(told.len(), 2);
        assert_eq!(told[1], (Some(agent.id), event, message.to_owned()));
        // The same budget, saved again, is not.
        save(&state, user, agent.id, &with("3.6"), at(5))
            .await
            .unwrap();
        assert_eq!(reload(db, agent).await.daily_budget_warned_at, Some(at(4)));
        assert_eq!(apply(at(5)).await.unwrap(), warned);
        assert_eq!(notified(db).await.len(), 2);

        // The next UTC day starts at nothing, and is told of when it gets
        // there.
        let next_day = midnight_after();
        assert_eq!(apply(next_day).await.unwrap(), within);
        called(db, agent, next_day, Some("2.88")).await;
        assert_eq!(apply(next_day).await.unwrap(), warned);
        let message = "Scalper has used $2.88 of its daily AI budget of $3.60 in this UTC day: \
                       80%. At 100% it is paused.";
        let told = notified(db).await;
        assert_eq!(told.len(), 3);
        assert_eq!(told[2], (Some(agent.id), event, message.to_owned()));
        // The month is not at 80% of its own budget: 8.78 of 40.
        assert_eq!(reload(db, agent).await.monthly_budget_warned_at, None);
    }

    /// COST-006: an agent that has used up a budget is paused, and its
    /// position stays as it is. Its user resumes it, once the budget has
    /// room: on the next UTC day, or after raising the budget.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_that_has_used_up_an_ai_budget_is_paused_and_keeps_its_position() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        let with = |daily: &str| budgets(&state, &ready, daily, "");
        save(&state, user, agent.id, &with("3.50"), now())
            .await
            .unwrap();
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let position = open_trade(db, agent).await;
        let apply = |at| apply_ai_budgets(&state, user.id, agent.id, at);
        let event = notification::Event::BudgetThreshold;

        // A hundredth of a cent short of the budget, the agent runs.
        called(db, agent, at(1), Some("3.4999")).await;
        called(db, agent, at(1), None).await;
        called(db, agent, at(1), None).await;
        assert_eq!(hold_to_ai_budgets(&state, Timeframe::H1, at(1)).await, 0);
        assert_eq!(state_of(db, agent).await, State::Running);
        assert_eq!(notified(db).await.len(), 1);

        // At the budget it is paused, at the close of its own timeframe.
        called(db, agent, at(2), Some("0.0001")).await;
        assert_eq!(hold_to_ai_budgets(&state, Timeframe::M15, at(2)).await, 0);
        assert_eq!(state_of(db, agent).await, State::Running);
        let events = audited(db).await.len();
        assert_eq!(hold_to_ai_budgets(&state, Timeframe::H1, at(2)).await, 1);

        let paused = reload(db, agent).await;
        assert_eq!(paused.state, State::Paused);
        // No day ends the pause: its user does.
        assert_eq!(paused.paused_until, None);
        assert_eq!(paused.updated_at, at(2));
        // AGT-004: with its time, its cause and nobody as its actor.
        let details = json!({
            "user": user.id,
            "agent": agent.id,
            "cause": "ai_budget",
            "budget": "daily",
        });
        let by_the_budget = ("agent_paused".to_owned(), None, at(2), details);
        assert_eq!(audited(db).await[events..], [by_the_budget]);
        // NTF-001: told once, by the pause.
        let message = "Scalper is paused: it has used $3.50 of its daily AI budget of $3.50 in this \
                       UTC day. A position that it holds stays open, under its protective orders \
                       at the exchange. It can run again on 23 December 2026 at 00:00 UTC, or \
                       once you raise or remove the budget. 2 calls of unknown cost are not \
                       counted.";
        let told = notified(db).await;
        assert_eq!(told.len(), 2);
        assert_eq!(told[1], (Some(agent.id), event, message.to_owned()));
        // The position is as it was: nothing is closed.
        let held = trade::Entity::find_by_id(position.id).one(db).await;
        assert_eq!(held.unwrap(), Some(position));
        // Once.
        assert_eq!(hold_to_ai_budgets(&state, Timeframe::H1, at(3)).await, 0);
        let daily = Some(budget::Kind::Daily);
        let used_up = budgeted(Level::UsedUp, daily, false);
        assert_eq!(apply(at(3)).await.unwrap(), used_up);
        assert_eq!(notified(db).await.len(), 2);

        // Its user does not resume it while the budget is used up.
        let in_the_way = Refusal::Blocked(vec![Blocker::AiBudget {
            kind: budget::Kind::Daily,
            used: decimal("3.5"),
            limit: decimal("3.5"),
            until: midnight_after(),
        }]);
        let refused = act(&state, user, agent.id, Action::Resume, at(3)).await;
        assert_eq!(refusal(refused), in_the_way);
        assert_eq!(
            in_the_way.to_string(),
            "The agent cannot run as it is. The agent has used up its daily AI budget: $3.50 of \
             $3.50. It can run again on 23 December 2026 at 00:00 UTC, or once you raise or remove \
             the budget."
        );
        let before = midnight_after() - TimeDelta::seconds(1);
        let refused = act(&state, user, agent.id, Action::Resume, before).await;
        assert_eq!(refusal(refused), in_the_way);
        // The service does not resume it either.
        assert_eq!(
            resume_after_daily_loss(&state, None, midnight_after()).await,
            0
        );

        // A higher budget has room, and the agent runs when its user says.
        save(&state, user, agent.id, &with("5"), at(4))
            .await
            .unwrap();
        assert_eq!(state_of(db, agent).await, State::Paused);
        let resumed = act(&state, user, agent.id, Action::Resume, at(4)).await;
        assert_eq!(resumed.unwrap().state, State::Running);
        assert_eq!(
            apply(at(4)).await.unwrap(),
            budgeted(Level::Within, None, false)
        );
        // No budget is lowered under what an agent that runs has used.
        let refused = save(&state, user, agent.id, &with("3"), at(4)).await;
        let lowered = Refusal::Blocked(vec![Blocker::AiBudget {
            kind: budget::Kind::Daily,
            used: decimal("3.5"),
            limit: decimal("3"),
            until: midnight_after(),
        }]);
        assert_eq!(refusal(refused), lowered);
        assert_eq!(reload(db, agent).await.daily_ai_budget, Some(decimal("5")));

        // Used up again: the pause tells of it, and nothing tells twice.
        called(db, agent, at(5), Some("1.6")).await;
        assert_eq!(
            apply(at(5)).await.unwrap(),
            budgeted(Level::UsedUp, daily, true)
        );
        let told = notified(db).await;
        assert_eq!(told.len(), 3);
        assert!(
            told[2]
                .2
                .starts_with("Scalper is paused: it has used $5.10 of")
        );
        assert_eq!(reload(db, agent).await.daily_budget_warned_at, Some(at(5)));
        // The next UTC day has room.
        let resumed = act(&state, user, agent.id, Action::Resume, midnight_after()).await;
        assert_eq!(resumed.unwrap().state, State::Running);
        let within = budgeted(Level::Within, None, false);
        assert_eq!(apply(midnight_after()).await.unwrap(), within);
        assert_eq!(notified(db).await.len(), 3);
    }

    /// COST-006: a monthly budget is of the UTC calendar month. An agent
    /// over both budgets runs again when both have room.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_monthly_ai_budget_is_of_the_utc_calendar_month() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        save(
            &state,
            user,
            agent.id,
            &budgets(&state, &ready, "9", "40"),
            now(),
        )
        .await
        .unwrap();
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let apply = |at| apply_ai_budgets(&state, user.id, agent.id, at);
        let event = notification::Event::BudgetThreshold;
        let december = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        let january = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();

        // The last second of November is not of December, and its first is.
        called(db, agent, december - TimeDelta::seconds(1), Some("100")).await;
        called(db, agent, december, Some("26")).await;
        called(db, agent, at(1), Some("5.9999")).await;
        assert_eq!(
            apply(at(1)).await.unwrap(),
            budgeted(Level::Within, None, false)
        );
        called(db, agent, at(1), Some("0.0001")).await;
        assert_eq!(
            apply(at(1)).await.unwrap(),
            budgeted(Level::Warned, None, false)
        );
        let message = "Scalper has used $32.00 of its monthly AI budget of $40.00 in this UTC month: \
                       80%. At 100% it is paused.";
        assert_eq!(
            notified(db).await,
            [(Some(agent.id), event, message.to_owned())]
        );
        let told = reload(db, agent).await;
        assert_eq!(told.monthly_budget_warned_at, Some(at(1)));
        assert_eq!(told.daily_budget_warned_at, None);

        // Over both: the pause names both, and when both have room.
        called(db, agent, at(2), Some("8.5")).await;
        let events = audited(db).await.len();
        let daily = Some(budget::Kind::Daily);
        assert_eq!(
            apply(at(2)).await.unwrap(),
            budgeted(Level::UsedUp, daily, true)
        );
        let message = "Scalper is paused: it has used $14.50 of its daily AI budget of $9.00 in this \
                       UTC day and $40.50 of its monthly AI budget of $40.00 in this UTC month. A \
                       position that it holds stays open, under its protective orders at the \
                       exchange. It can run again on 1 January 2027 at 00:00 UTC, or once you \
                       raise or remove the budget.";
        let told = notified(db).await;
        assert_eq!(told.len(), 2);
        assert_eq!(told[1], (Some(agent.id), event, message.to_owned()));
        let details = &audited(db).await[events].3;
        assert_eq!(details["cause"], "ai_budget");
        assert_eq!(details["budget"], "daily");
        assert_eq!(reload(db, agent).await.daily_budget_warned_at, Some(at(2)));

        // The next day has room for the day, and none for the month.
        let monthly = |until| {
            Refusal::Blocked(vec![Blocker::AiBudget {
                kind: budget::Kind::Monthly,
                used: decimal("40.5"),
                limit: decimal("40"),
                until,
            }])
        };
        let refused = act(&state, user, agent.id, Action::Resume, midnight_after()).await;
        assert_eq!(refusal(refused), monthly(january));
        assert_eq!(
            monthly(january).to_string(),
            "The agent cannot run as it is. The agent has used up its monthly AI budget: $40.50 \
             of $40.00. It can run again on 1 January 2027 at 00:00 UTC, or once you raise or \
             remove the budget."
        );
        let refused = act(
            &state,
            user,
            agent.id,
            Action::Resume,
            january - TimeDelta::seconds(1),
        );
        assert_eq!(refusal(refused.await), monthly(january));
        // The next month has.
        let resumed = act(&state, user, agent.id, Action::Resume, january).await;
        assert_eq!(resumed.unwrap().state, State::Running);
        assert_eq!(
            apply(january).await.unwrap(),
            budgeted(Level::Within, None, false)
        );
        assert_eq!(notified(db).await.len(), 2);
    }

    /// COST-006: an agent without a budget is held to none, and one that
    /// does not run is told of its budget and not paused.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn only_a_running_agent_is_paused_by_its_ai_budget() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let apply = |at| apply_ai_budgets(&state, user.id, agent.id, at);

        // No budget: whatever it spends.
        called(db, agent, at(1), Some("250")).await;
        assert_eq!(hold_to_ai_budgets(&state, Timeframe::H1, at(1)).await, 0);
        assert_eq!(
            apply(at(1)).await.unwrap(),
            budgeted(Level::Within, None, false)
        );
        assert_eq!(state_of(db, agent).await, State::Running);
        assert!(
            blockers(db, &state.settings, agent, at(1))
                .await
                .unwrap()
                .is_empty()
        );
        assert!(notified(db).await.is_empty());

        // A stopped agent is given a budget that is used up already: it is
        // told of, and its state stays.
        act(&state, user, agent.id, Action::Stop, at(2))
            .await
            .unwrap();
        save(
            &state,
            user,
            agent.id,
            &budgets(&state, &ready, "", "200"),
            at(2),
        )
        .await
        .unwrap();
        let events = audited(db).await.len();
        let monthly = Some(budget::Kind::Monthly);
        assert_eq!(
            apply(at(2)).await.unwrap(),
            budgeted(Level::UsedUp, monthly, false)
        );
        assert_eq!(state_of(db, agent).await, State::Stopped);
        assert_eq!(audited(db).await.len(), events);
        let message = "Scalper has used $250.00 of its monthly AI budget of $200.00 in this UTC month: \
                       125%. It does not run until the budget has room.";
        let event = notification::Event::BudgetThreshold;
        assert_eq!(
            notified(db).await,
            [(Some(agent.id), event, message.to_owned())]
        );
        // It does not start.
        let refused = act(&state, user, agent.id, Action::Start, at(3)).await;
        assert!(matches!(
            refusal(refused),
            Refusal::Blocked(found) if matches!(found[..], [Blocker::AiBudget { .. }])
        ));
        assert_eq!(
            apply(at(3)).await.unwrap(),
            budgeted(Level::UsedUp, monthly, false)
        );
        assert_eq!(notified(db).await.len(), 1);

        // An archived agent is held to nothing.
        archive(&state, user, agent.id, at(4)).await.unwrap();
        assert_eq!(refusal(apply(at(4)).await), Refusal::Archived);
    }

    /// COST-006, DEC-001: at a candle close, an agent is held to its AI
    /// budgets before it decides. No model is asked for one that has used
    /// a budget up, and the next day does not resume it: its user does.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_candle_close_holds_an_agent_to_its_ai_budgets_before_it_decides() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let ready = ready(&state).await;
        let (user, agent) = (&ready.user, &ready.agent);
        save(
            &state,
            user,
            agent.id,
            &budgets(&state, &ready, "3.50", ""),
            now(),
        )
        .await
        .unwrap();
        act(&state, user, agent.id, Action::Start, now())
            .await
            .unwrap();
        called(db, agent, at(1), Some("3.5")).await;

        let shutdown = CancellationToken::new();
        on_candle_close(
            state.clone(),
            Timeframe::H1,
            at(2),
            Utc::now(),
            shutdown.clone(),
        )
        .await;
        assert_eq!(state_of(db, agent).await, State::Paused);
        let decided = decisions::timeline(db, agent.id, None, 10).await.unwrap();
        assert!(decided.is_empty(), "{decided:?}");

        // Every timeframe has a close at midnight UTC.
        let midnight = midnight_after();
        on_candle_close(
            state.clone(),
            Timeframe::H1,
            midnight,
            Utc::now(),
            shutdown.clone(),
        )
        .await;
        assert_eq!(state_of(db, agent).await, State::Paused);
        let decided = decisions::timeline(db, agent.id, None, 10).await.unwrap();
        assert!(decided.is_empty(), "{decided:?}");

        // Resumed by its user, it decides again.
        act(&state, user, agent.id, Action::Resume, midnight)
            .await
            .unwrap();
        let next = midnight + TimeDelta::hours(1);
        on_candle_close(state.clone(), Timeframe::H1, next, Utc::now(), shutdown).await;
        assert_eq!(state_of(db, agent).await, State::Running);
        let decided = decisions::timeline(db, agent.id, None, 10).await.unwrap();
        assert_eq!(decided.len(), 1);
        assert_eq!(decided[0].candle_close_at, next);
    }
}
