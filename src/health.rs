//! Service health (ADM-001): how the service is doing, as an Administrator
//! is shown it.
//!
//! The SRS names service health and does not say what it shows. It shows
//! six things:
//!
//! - **External systems.** How long the database took to answer. For each
//!   market of Binance: whether it is open, or why it is down and since
//!   when (EXC-012), and how the service stands with the request limit
//!   (EXC-009). For each AI provider: when its catalog was last
//!   synchronized, and how that ended (CAT-006).
//! - **Background work.** For each job that the service runs by itself
//!   ([`Job`]): when it last finished a pass, and whether that pass failed.
//!   A job that has finished none for more than twice its interval is late:
//!   that is how one that has stopped shows.
//! - **Performance.** What the service has measured of its own pace since
//!   it started ([`Performance`]): how long after their candle close the
//!   decision cycles started (PRF-001), how many their deadline ended
//!   (PRF-002), and the time that 95 in 100 of the latest page answers
//!   stayed within (PRF-004).
//! - **Availability.** How much of this month and of the month before the
//!   service was up ([`availability`]), beside the 99.5% that are wanted of
//!   it (REL-004). It is measured from the runs that the service records in
//!   its database, so it is known across restarts.
//! - **Activity.** Counts over every user: accounts, running agents beside
//!   how many the service carries (PRF-005), agents in Error, open
//!   positions, and the decision cycles and AI calls of the last [`WINDOW`]
//!   by how they ended.
//! - **The service itself.** Its version, since when it runs, how the run
//!   before ended, the schema that its database has, whether new positions
//!   are halted, and whether Live mode is open to users (LEG-006).
//!
//! Everything is read from what the service knows already: its database,
//! and what its own loops have kept in memory ([`Work`], [`Performance`],
//! `orders::outage`, the request limits of the exchange adapter). Reading it sends nothing to
//! Binance or to a provider.
//!
//! Nothing here tells of one user: every figure is a count over all of
//! them, and no user and no agent is named (ADM-002).

use std::{
    collections::VecDeque,
    num::NonZeroU32,
    sync::{Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QuerySelect,
};

use crate::{
    AppState,
    accounts::suspension,
    catalog::{self, Synchronized},
    config::{LimitSettings, Settings},
    db::{
        self,
        entity::{agent, ai_call, decision, halt, trade},
    },
    decisions,
    exchange::{MarketType, RequestStanding},
    experience,
    orders::outage,
    provider::ProviderId,
    risk,
    scheduler::Timeframe,
    web,
};

pub mod availability;

/// How far back the activity of decision cycles and AI calls is counted.
pub const WINDOW: TimeDelta = TimeDelta::hours(24);

/// What a job may be behind by, beyond twice its interval, before it is
/// late: a pass takes its time.
const GRACE: TimeDelta = TimeDelta::minutes(1);

/// What the service does by itself, in the background (ARC-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// Starts the decision cycles at every candle close (DEC-001).
    CandleClock,
    /// Follows the orders and positions of the agents (EXC-007).
    Orders,
    /// Reconciles every agent with its venue (REL-001).
    Reconciliation,
    /// Removes what is older than its retention period (DB-006).
    Retention,
    /// Scores the stances whose horizon has passed (DXP-002).
    Scoring,
    /// Asks for the review of the trades that have closed (TXP-004).
    Reviews,
    /// Measures the entries whose follow-up window has passed (ENX-002).
    Measuring,
    /// Scores the actions whose horizon has passed (ACX-003).
    Actions,
    /// Brings the catalog in line with the providers (CAT-002).
    Catalog,
}

impl Job {
    /// Every job, in the order a page shows them.
    pub const ALL: [Self; 9] = [
        Self::CandleClock,
        Self::Orders,
        Self::Reconciliation,
        Self::Scoring,
        Self::Actions,
        Self::Measuring,
        Self::Reviews,
        Self::Catalog,
        Self::Retention,
    ];

    fn index(self) -> usize {
        match self {
            Self::CandleClock => 0,
            Self::Orders => 1,
            Self::Reconciliation => 2,
            Self::Retention => 3,
            Self::Scoring => 4,
            Self::Reviews => 5,
            Self::Catalog => 6,
            Self::Measuring => 7,
            Self::Actions => 8,
        }
    }

    /// The job as an Administrator reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::CandleClock => "Candle clock",
            Self::Orders => "Order following",
            Self::Reconciliation => "Reconciliation",
            Self::Retention => "Retention",
            Self::Scoring => "Experience scoring",
            Self::Reviews => "Post-trade reviews",
            Self::Measuring => "Entry measuring",
            Self::Actions => "Action scoring",
            Self::Catalog => "Catalog synchronization",
        }
    }

    /// What a pass of the job does.
    pub fn does(self) -> &'static str {
        match self {
            Self::CandleClock => "Starts the decision cycles of the agents at a candle close.",
            Self::Orders => "Follows the open orders and positions of the agents.",
            Self::Reconciliation => "Compares what each agent holds with its venue.",
            Self::Retention => "Removes what is older than its retention period.",
            Self::Scoring => "Scores the stances whose evaluation horizon has passed.",
            Self::Reviews => "Asks for the lesson of each trade that has closed.",
            Self::Measuring => "Measures the entries whose follow-up window has passed.",
            Self::Actions => "Scores the actions whose evaluation horizon has passed.",
            Self::Catalog => "Brings the model catalog in line with the providers.",
        }
    }

    /// How long lies between two passes of the job, by `settings`.
    pub fn every(self, settings: &Settings) -> TimeDelta {
        let hours = |hours: NonZeroU32| TimeDelta::hours(hours.get().into());
        let of = |interval: Duration| TimeDelta::from_std(interval).unwrap_or(TimeDelta::MAX);
        let binance = &settings.exchange.binance;
        match self {
            // A candle closes every quarter hour, and the stances are
            // scored after each.
            Self::CandleClock | Self::Scoring => TimeDelta::seconds(Timeframe::M15.seconds()),
            Self::Orders => of(binance.follow_interval),
            Self::Reconciliation => of(binance.reconcile_interval),
            Self::Retention => hours(settings.retention.cleanup_interval_hours),
            Self::Reviews => experience::lessons::EVERY,
            Self::Measuring => experience::entries::EVERY,
            Self::Actions => experience::actions::EVERY,
            Self::Catalog => hours(settings.catalog.sync_interval_hours),
        }
    }
}

/// What is known of the passes of one job since the service started.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Passes {
    /// When the job last finished a pass, and whether that pass failed.
    pub last: Option<(DateTime<Utc>, bool)>,
    /// When a pass of the job last failed, if one has.
    pub failed_at: Option<DateTime<Utc>>,
}

/// How a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It has finished no pass yet, and none is overdue.
    NotYet,
    /// Its last pass went through, in time.
    Fine,
    /// Its last pass failed. It tries again at the next.
    Failed,
    /// It has finished no pass for more than twice its interval.
    Late,
}

impl Passes {
    /// How a job with these passes stands at `now`, if it is due every
    /// `every` and the service runs since `started_at`.
    pub fn standing(
        &self,
        started_at: DateTime<Utc>,
        every: TimeDelta,
        now: DateTime<Utc>,
    ) -> Standing {
        let allowed = every
            .checked_mul(2)
            .and_then(|twice| twice.checked_add(&GRACE));
        // Before its first pass a job is measured from the start.
        let since = self.last.map_or(started_at, |(at, _)| at);
        if allowed.is_some_and(|allowed| now - since > allowed) {
            return Standing::Late;
        }
        match self.last {
            None => Standing::NotYet,
            Some((_, true)) => Standing::Failed,
            Some((_, false)) => Standing::Fine,
        }
    }
}

/// What the background jobs of the service have done since it started. It
/// is kept in memory: a restart begins anew, as the jobs do.
///
/// Each job tells here when it has finished a pass. A job that stops
/// telling is late (`Passes::standing`).
#[derive(Debug)]
pub struct Work {
    started_at: DateTime<Utc>,
    /// The run that this service is, among those it has recorded
    /// (REL-004), once it serves.
    run: OnceLock<i64>,
    passes: Mutex<[Passes; Job::ALL.len()]>,
}

impl Work {
    /// Of a service that started at `started_at`.
    pub fn new(started_at: DateTime<Utc>) -> Self {
        Self {
            started_at,
            run: OnceLock::new(),
            passes: Mutex::default(),
        }
    }

    /// Since when the service runs.
    pub fn started_at(&self) -> DateTime<Utc> {
        self.started_at
    }

    /// The service serves, as the run `run` of those it has recorded.
    pub fn runs_as(&self, run: i64) {
        // A service has one run.
        let _ = self.run.set(run);
    }

    /// The run that this service is. None before it serves.
    pub fn run(&self) -> Option<i64> {
        self.run.get().copied()
    }

    /// `job` finished a pass at `now`.
    pub fn done(&self, job: Job, now: DateTime<Utc>) {
        self.finished(job, false, now);
    }

    /// A pass of `job` failed at `now`. The job tries again at its next.
    pub fn failed(&self, job: Job, now: DateTime<Utc>) {
        self.finished(job, true, now);
    }

    fn finished(&self, job: Job, failed: bool, now: DateTime<Utc>) {
        let mut passes = self.passes.lock().unwrap_or_else(|held| held.into_inner());
        let of_job = &mut passes[job.index()];
        of_job.last = Some((now, failed));
        if failed {
            of_job.failed_at = Some(now);
        }
    }

    /// What is known of the passes of `job`.
    pub fn of(&self, job: Job) -> Passes {
        let passes = self.passes.lock().unwrap_or_else(|held| held.into_inner());
        passes[job.index()]
    }
}

/// How many of the latest answers of the pages are kept, to tell the time
/// that 95 in 100 of them were answered within (PRF-004).
pub const LATEST_ANSWERS: usize = 1_000;

/// How the decision cycles started since the service did (PRF-001).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Starts {
    pub cycles: u64,
    /// Those that started later than [`decisions::START_WITHIN`] after their
    /// candle close.
    pub late: u64,
    /// The longest that one started after its candle close.
    pub slowest: Option<TimeDelta>,
}

/// How the decision cycles ended since the service started (PRF-002).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Ends {
    pub cycles: u64,
    /// Those that their deadline ended, as hold (DEC-010).
    pub by_deadline: u64,
    /// The longest after its deadline that the record of one was written.
    /// None: every record was written before its deadline.
    pub latest: Option<TimeDelta>,
}

/// How long the pages took to answer since the service started (PRF-004).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Pages {
    pub answers: u64,
    /// Those that took longer than [`web::ANSWER_WITHIN`].
    pub slow: u64,
    /// How many of the latest answers the two times below are of: no more
    /// than [`LATEST_ANSWERS`].
    pub latest: usize,
    /// The time that 95 in 100 of them were answered within.
    pub percentile_95: Option<Duration>,
    pub slowest: Option<Duration>,
}

/// What the service has measured of itself.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub starts: Starts,
    pub ends: Ends,
    pub pages: Pages,
}

/// What the service measures of its own pace (PRF-001, PRF-002, PRF-004):
/// how long after their candle close the decision cycles started, how they
/// stood with their deadline when they ended, and how long the pages took.
///
/// It is kept in memory, as [`Work`] is: one instance is active at a time
/// (ARC-003), and a restart begins anew.
#[derive(Debug, Default)]
pub struct Performance(Mutex<Counted>);

#[derive(Debug, Default)]
struct Counted {
    starts: Starts,
    ends: Ends,
    answers: u64,
    slow: u64,
    /// What the latest answers took, in milliseconds, oldest first.
    latest: VecDeque<u32>,
}

impl Performance {
    fn counted(&self) -> std::sync::MutexGuard<'_, Counted> {
        // A count is still a count after a panic elsewhere.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A decision cycle started `after_close` its candle close (PRF-001).
    pub fn cycle_started(&self, after_close: TimeDelta) {
        let mut counted = self.counted();
        let starts = &mut counted.starts;
        starts.cycles += 1;
        if after_close > decisions::START_WITHIN {
            starts.late += 1;
        }
        starts.slowest = starts.slowest.max(Some(after_close));
    }

    /// A decision cycle ended, and its record was written `after_deadline`
    /// its deadline: before it, if that is negative. `by_deadline` says
    /// that the deadline ended it (PRF-002).
    pub fn cycle_ended(&self, by_deadline: bool, after_deadline: TimeDelta) {
        let mut counted = self.counted();
        let ends = &mut counted.ends;
        ends.cycles += 1;
        if by_deadline {
            ends.by_deadline += 1;
        }
        if after_deadline > TimeDelta::zero() {
            ends.latest = ends.latest.max(Some(after_deadline));
        }
    }

    /// A page was answered, and that `took` so long (PRF-004).
    pub fn page_answered(&self, took: Duration) {
        let mut counted = self.counted();
        counted.answers += 1;
        if took > web::ANSWER_WITHIN {
            counted.slow += 1;
        }
        if counted.latest.len() >= LATEST_ANSWERS {
            counted.latest.pop_front();
        }
        let milliseconds = u32::try_from(took.as_millis()).unwrap_or(u32::MAX);
        counted.latest.push_back(milliseconds);
    }

    /// What was measured so far.
    pub fn measured(&self) -> Measured {
        let counted = self.counted();
        let mut latest: Vec<u32> = counted.latest.iter().copied().collect();
        latest.sort_unstable();
        // The time that 95 in 100 stayed within: the smallest that as many
        // as that did not exceed.
        let rank = (latest.len() * 95).div_ceil(100);
        let of = |milliseconds: &u32| Duration::from_millis((*milliseconds).into());
        Measured {
            starts: counted.starts,
            ends: counted.ends,
            pages: Pages {
                answers: counted.answers,
                slow: counted.slow,
                latest: latest.len(),
                percentile_95: rank.checked_sub(1).and_then(|at| latest.get(at)).map(of),
                slowest: latest.last().map(of),
            },
        }
    }
}

/// One market of the exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Market {
    pub market: MarketType,
    /// Whether it is open, as the probes found it (EXC-012).
    pub standing: outage::Standing,
    /// How the service stands with its request limit (EXC-009).
    pub requests: RequestStanding,
}

/// One AI provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    pub provider: ProviderId,
    /// Whether an Administrator holds a valid key to read its catalog with
    /// (CAT-008).
    pub keyed: bool,
    pub synchronized: Synchronized,
}

/// One background job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Background {
    pub job: Job,
    pub every: TimeDelta,
    pub passes: Passes,
    pub standing: Standing,
}

/// How many decision cycles started in the last [`WINDOW`], by how they
/// stand.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Cycles {
    pub completed: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Those that have not ended yet.
    pub running: u64,
}

/// How many AI calls were made in the last [`WINDOW`] for a decision or for
/// a post-trade review, by how they ended. A call that has not been answered
/// yet is among the failed ones until it is (COST-003).
///
/// The calls that validate a key are not among them: a key that a user
/// mistyped says nothing about the service.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Calls {
    pub succeeded: u64,
    pub invalid_output: u64,
    pub timed_out: u64,
    pub failed: u64,
}

/// What the users and their agents are doing, in counts over all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    pub accounts: suspension::Counts,
    pub agents_running: u64,
    /// How many agents the service carries running at a time (PRF-005).
    pub agents_running_most: u32,
    /// Those among the running agents that trade with real funds.
    pub agents_running_live: u64,
    pub agents_in_error: u64,
    pub positions_open: u64,
    /// Those among the open positions that are held with real funds.
    pub positions_open_live: u64,
    pub cycles: Cycles,
    pub calls: Calls,
}

/// The service itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Itself {
    pub version: &'static str,
    pub started_at: DateTime<Utc>,
    /// How the run before this one ended, and how long the service was
    /// down after it (REL-004). None for the first run.
    pub before: Option<availability::Before>,
    /// The migration that was applied last: the schema that the database
    /// has (DB-003).
    pub migration: Option<String>,
    /// The halt of new positions that is in force (RSK-008).
    pub halt: Option<halt::Model>,
    /// Whether the operator has opened Live mode to users in the
    /// configuration file (LEG-006).
    pub live_mode_open: bool,
}

/// How the service is doing at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub at: DateTime<Utc>,
    /// How long the database took to answer.
    pub database: Duration,
    pub markets: [Market; 2],
    /// How many streams of market data the open pages follow, and how many
    /// of them are lost (UI-002).
    pub streams: (usize, usize),
    pub providers: Vec<Provider>,
    pub background: Vec<Background>,
    /// What the service has measured of its own pace since it started
    /// (PRF-001, PRF-002, PRF-004).
    pub performance: Measured,
    /// How available the service was in this month so far, and in the
    /// month before (REL-004). None for a month that nothing was measured
    /// in.
    pub availability: [Option<availability::Month>; 2],
    pub activity: Activity,
    pub itself: Itself,
}

/// How the service is doing at `now` (ADM-001).
pub async fn report(state: &AppState, now: DateTime<Utc>) -> Result<Report, DbErr> {
    let db = &state.db;
    let asked = Instant::now();
    db.ping().await?;
    let database = asked.elapsed();

    let market = |market: MarketType| Market {
        market,
        standing: state.orders.markets().standing(market),
        requests: state.exchange.request_standing(market, now),
    };
    let mut synchronized = catalog::last_synchronizations(db).await?;
    let keyed = catalog::with_a_key(db).await?;
    let provider = |provider: ProviderId| Provider {
        provider,
        keyed: keyed.contains(&provider),
        synchronized: synchronized.remove(&provider).unwrap_or_default(),
    };
    let providers = ProviderId::ALL.into_iter().map(provider).collect();

    let work = &state.work;
    let background = |job: Job| {
        let every = job.every(&state.settings);
        let passes = work.of(job);
        Background {
            job,
            every,
            passes,
            standing: passes.standing(work.started_at(), every, now),
        }
    };

    let before = match work.run() {
        Some(run) => availability::before(db, run).await?,
        None => None,
    };
    Ok(Report {
        at: now,
        database,
        markets: [market(MarketType::Spot), market(MarketType::Futures)],
        streams: state.market.standing(),
        providers,
        background: Job::ALL.into_iter().map(background).collect(),
        performance: state.performance.measured(),
        availability: availability::months(db, work.run(), now).await?,
        activity: activity(db, &state.settings.limits, now).await?,
        itself: Itself {
            version: env!("CARGO_PKG_VERSION"),
            started_at: work.started_at(),
            before,
            migration: db::last_migration(db).await?,
            halt: risk::halt::current(db).await?,
            live_mode_open: state.settings.legal.live_mode_open,
        },
    })
}

/// What `count` rows of a query came to. No count is negative.
fn counted(count: i64) -> u64 {
    u64::try_from(count).unwrap_or_default()
}

/// What the users and their agents are doing at `now`.
async fn activity(
    db: &impl ConnectionTrait,
    limits: &LimitSettings,
    now: DateTime<Utc>,
) -> Result<Activity, DbErr> {
    let since = now - WINDOW;

    let running: Vec<(agent::Mode, i64)> = agent::Entity::find()
        .select_only()
        .column(agent::Column::Mode)
        .column_as(agent::Column::Id.count(), "agents")
        .filter(agent::Column::State.eq(agent::State::Running))
        .filter(agent::Column::ArchivedAt.is_null())
        .group_by(agent::Column::Mode)
        .into_tuple()
        .all(db)
        .await?;
    let agents_in_error = agent::Entity::find()
        .filter(agent::Column::State.eq(agent::State::Error))
        .filter(agent::Column::ArchivedAt.is_null())
        .count(db)
        .await?;
    let open: Vec<(agent::Mode, i64)> = trade::Entity::find()
        .select_only()
        .column(trade::Column::Mode)
        .column_as(trade::Column::Id.count(), "trades")
        .filter(trade::Column::ClosedAt.is_null())
        .group_by(trade::Column::Mode)
        .into_tuple()
        .all(db)
        .await?;
    let by_mode = |counts: &[(agent::Mode, i64)]| {
        let of = |live: bool| {
            let these = counts
                .iter()
                .filter(|(mode, _)| !live || *mode == agent::Mode::Live);
            these.map(|(_, count)| counted(*count)).sum::<u64>()
        };
        (of(false), of(true))
    };
    let (agents_running, agents_running_live) = by_mode(&running);
    let (positions_open, positions_open_live) = by_mode(&open);

    let started: Vec<(decision::Status, i64)> = decision::Entity::find()
        .select_only()
        .column(decision::Column::Status)
        .column_as(decision::Column::Id.count(), "cycles")
        .filter(decision::Column::StartedAt.gt(since))
        .group_by(decision::Column::Status)
        .into_tuple()
        .all(db)
        .await?;
    let mut cycles = Cycles::default();
    for (status, count) in started {
        let count = counted(count);
        match status {
            decision::Status::Completed => cycles.completed += count,
            decision::Status::Skipped => cycles.skipped += count,
            decision::Status::Failed => cycles.failed += count,
            decision::Status::Running => cycles.running += count,
        }
    }

    let of_the_service = [
        ai_call::Purpose::Decision,
        ai_call::Purpose::PostTradeReview,
    ];
    let made: Vec<(ai_call::Outcome, i64)> = ai_call::Entity::find()
        .select_only()
        .column(ai_call::Column::Outcome)
        .column_as(ai_call::Column::Id.count(), "calls")
        .filter(ai_call::Column::CalledAt.gt(since))
        .filter(ai_call::Column::Purpose.is_in(of_the_service))
        .group_by(ai_call::Column::Outcome)
        .into_tuple()
        .all(db)
        .await?;
    let mut calls = Calls::default();
    for (outcome, count) in made {
        let count = counted(count);
        match outcome {
            ai_call::Outcome::Succeeded => calls.succeeded += count,
            ai_call::Outcome::InvalidOutput => calls.invalid_output += count,
            ai_call::Outcome::TimedOut => calls.timed_out += count,
            ai_call::Outcome::Failed => calls.failed += count,
        }
    }

    Ok(Activity {
        accounts: suspension::counts(db).await?,
        agents_running,
        agents_running_most: limits.running_agents.get(),
        agents_running_live,
        agents_in_error,
        positions_open,
        positions_open_live,
        cycles,
        calls,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::TimeZone;
    use sea_orm::{ActiveModelTrait, Set};

    use super::*;
    use crate::{
        agents::tests::{service, set_state},
        db::{entity::catalog_sync, testing},
        exchange::ExchangeError,
        testutil,
    };

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// So many seconds after [`now`].
    fn at(seconds: i64) -> DateTime<Utc> {
        now() + TimeDelta::seconds(seconds)
    }

    /// PRF-001, PRF-002: how the decision cycles started and ended is
    /// counted since the service started.
    #[test]
    fn the_starts_and_the_ends_of_the_cycles_are_counted() {
        let performance = Performance::default();
        assert_eq!(performance.measured(), Measured::default());
        let milliseconds = TimeDelta::milliseconds;

        // Five seconds after the close is in time, and more is late.
        for after_close in [800, 5_000, 5_001, 120] {
            performance.cycle_started(milliseconds(after_close));
        }
        let starts = Starts {
            cycles: 4,
            late: 1,
            slowest: Some(milliseconds(5_001)),
        };
        assert_eq!(performance.measured().starts, starts);

        // A cycle that ends before its deadline, one that the deadline
        // ends, and one whose order was on its way when the deadline came.
        performance.cycle_ended(false, milliseconds(-40_000));
        assert_eq!(performance.measured().ends.latest, None);
        performance.cycle_ended(true, milliseconds(12));
        performance.cycle_ended(false, milliseconds(700));
        performance.cycle_ended(false, milliseconds(0));
        let ends = Ends {
            cycles: 4,
            by_deadline: 1,
            latest: Some(milliseconds(700)),
        };
        assert_eq!(performance.measured().ends, ends);
        assert_eq!(performance.measured().starts, starts);
        assert_eq!(performance.measured().pages, Pages::default());
    }

    /// PRF-004: the time that 95 in 100 of the latest page answers stayed
    /// within, and how many took longer than a second.
    #[test]
    fn the_time_of_95_in_100_page_answers_is_told() {
        let milliseconds = Duration::from_millis;
        let answered = |times: &mut dyn Iterator<Item = u64>| {
            let performance = Performance::default();
            for time in times {
                performance.page_answered(milliseconds(time));
            }
            performance.measured().pages
        };

        // One answer is all there is.
        let one = answered(&mut [30].into_iter());
        let told = Pages {
            answers: 1,
            slow: 0,
            latest: 1,
            percentile_95: Some(milliseconds(30)),
            slowest: Some(milliseconds(30)),
        };
        assert_eq!(one, told);

        // Of a hundred that took 1 to 100 ms, 95 took 95 ms or less.
        let hundred = answered(&mut (1..=100).rev());
        assert_eq!(hundred.percentile_95, Some(milliseconds(95)));
        assert_eq!(hundred.slowest, Some(milliseconds(100)));
        // Of twenty, nineteen did: one slow answer in twenty does not show,
        // and two do.
        let mut twenty = vec![40; 19];
        twenty.push(3_000);
        let one_slow = answered(&mut twenty.clone().into_iter());
        assert_eq!(one_slow.percentile_95, Some(milliseconds(40)));
        assert_eq!((one_slow.answers, one_slow.slow), (20, 1));
        twenty[0] = 2_000;
        let two_slow = answered(&mut twenty.into_iter());
        assert_eq!(two_slow.percentile_95, Some(milliseconds(2_000)));
        assert_eq!(two_slow.slowest, Some(milliseconds(3_000)));

        // A second is in time, and more is slow.
        let edge = answered(&mut [1_000, 1_001].into_iter());
        assert_eq!((edge.answers, edge.slow), (2, 1));

        // The two times are of the latest answers: what was slow long ago
        // is counted, and no longer shows in them.
        let mut many = std::iter::repeat_n(2_000, 1_500).chain(std::iter::repeat_n(10, 1_000));
        let recovered = answered(&mut many);
        let told = Pages {
            answers: 2_500,
            slow: 1_500,
            latest: LATEST_ANSWERS,
            percentile_95: Some(milliseconds(10)),
            slowest: Some(milliseconds(10)),
        };
        assert_eq!(recovered, told);
    }

    /// Each job is due as the configuration file says, or as the clock of
    /// the candles does.
    #[test]
    fn a_job_is_due_at_its_interval() {
        let settings = testutil::settings();
        let every = |job: Job| job.every(&settings).num_seconds();
        assert_eq!(every(Job::CandleClock), 15 * 60);
        assert_eq!(every(Job::Scoring), 15 * 60);
        assert_eq!(every(Job::Orders), 5);
        assert_eq!(every(Job::Reconciliation), 300);
        assert_eq!(every(Job::Reviews), 60);
        assert_eq!(every(Job::Measuring), 60);
        assert_eq!(every(Job::Actions), 60);
        assert_eq!(every(Job::Retention), 24 * 60 * 60);
        assert_eq!(every(Job::Catalog), 24 * 60 * 60);
        // Each has a name and a place of its own.
        let mut places: Vec<usize> = Job::ALL.iter().map(|job| job.index()).collect();
        places.sort_unstable();
        assert_eq!(places, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        for job in Job::ALL {
            assert!(
                !job.name().is_empty() && job.does().ends_with('.'),
                "{job:?}"
            );
        }
    }

    /// ADM-001: a job tells when it finished a pass, and whether the pass
    /// failed. One that tells nothing for more than twice its interval is
    /// late: so does a job show that has stopped.
    #[test]
    fn a_job_that_stops_telling_is_late() {
        let work = Work::new(now());
        assert_eq!(work.started_at(), now());
        let every = TimeDelta::seconds(300);
        let standing = |job: Job, seconds: i64| work.of(job).standing(now(), every, at(seconds));
        let job = Job::Reconciliation;

        // Before its first pass it is measured from the start: twice the
        // interval and a minute.
        assert_eq!(work.of(job), Passes::default());
        assert_eq!(standing(job, 0), Standing::NotYet);
        assert_eq!(standing(job, 660), Standing::NotYet);
        assert_eq!(standing(job, 661), Standing::Late);

        work.done(job, at(700));
        let passed = Passes {
            last: Some((at(700), false)),
            failed_at: None,
        };
        assert_eq!(work.of(job), passed);
        assert_eq!(standing(job, 700), Standing::Fine);
        assert_eq!(standing(job, 1360), Standing::Fine);
        assert_eq!(standing(job, 1361), Standing::Late);
        // Each job is its own.
        assert_eq!(work.of(Job::Orders), Passes::default());

        // A pass that failed shows until the next goes through, and when
        // one last failed stays known.
        work.failed(job, at(1400));
        assert_eq!(standing(job, 1400), Standing::Failed);
        assert_eq!(standing(job, 2061), Standing::Late);
        work.done(job, at(1700));
        let recovered = Passes {
            last: Some((at(1700), false)),
            failed_at: Some(at(1400)),
        };
        assert_eq!(work.of(job), recovered);
        assert_eq!(standing(job, 1700), Standing::Fine);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// The report at `now`. Reading it asks nothing of Binance, and of no
    /// provider: not with a key, and not without.
    async fn read(state: &AppState, fakes: &testutil::Fakes, now: DateTime<Utc>) -> Report {
        let asked = fakes.asked();
        let report = report(state, now).await.unwrap();
        assert_eq!(fakes.asked(), asked, "an external system was asked");
        report
    }

    /// ADM-001, ADM-002: service health tells of the external systems, of
    /// the background work, of the activity of all users in counts, and of
    /// the service itself.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_report_tells_how_the_service_is_doing() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let state = AppState {
            work: Arc::new(Work::new(now())),
            ..state
        };
        let db = &state.db;

        // A service that has just started, on an empty database.
        let fresh = read(&state, &fakes, now()).await;
        assert_eq!(fresh.at, now());
        let nothing = Activity {
            accounts: suspension::Counts {
                accounts: 0,
                suspended: 0,
            },
            agents_running: 0,
            agents_running_most: 250,
            agents_running_live: 0,
            agents_in_error: 0,
            positions_open: 0,
            positions_open_live: 0,
            cycles: Cycles::default(),
            calls: Calls::default(),
        };
        assert_eq!(fresh.activity, nothing);
        // PRF-001, PRF-002, PRF-004: it has measured nothing yet.
        assert_eq!(fresh.performance, Measured::default());
        let unused = RequestStanding {
            limit: 1200,
            used: 0,
            paused_until: None,
            banned_until: None,
        };
        for (market, of) in fresh
            .markets
            .iter()
            .zip([MarketType::Spot, MarketType::Futures])
        {
            assert_eq!(market.market, of);
            assert_eq!(market.standing, outage::Standing::default());
            assert_eq!(market.requests, unused);
        }
        let providers: Vec<_> = fresh.providers.iter().map(|of| of.provider).collect();
        assert_eq!(providers, ProviderId::ALL);
        for provider in &fresh.providers {
            assert_eq!(provider.synchronized, Synchronized::default());
        }
        let jobs: Vec<_> = fresh.background.iter().map(|of| of.job).collect();
        assert_eq!(jobs, Job::ALL);
        for job in &fresh.background {
            assert_eq!(job.standing, Standing::NotYet, "{:?}", job.job);
            assert_eq!(job.every, job.job.every(&state.settings));
        }
        assert_eq!(fresh.itself.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(fresh.itself.started_at, now());
        assert_eq!(
            fresh.itself.migration.as_deref(),
            Some("m20270102_000024_action_experience")
        );
        assert_eq!(fresh.itself.halt, None);

        // Two users. One row of everything for each, an hour ago: a Paper
        // agent with an open position, a completed cycle, a call that went
        // through, a failed synchronization of one provider and a halt.
        let hour_ago = now() - TimeDelta::hours(1);
        let ada = testing::seed(db, "ada", hour_ago).await;
        let linus = testing::seed(db, "linus", hour_ago).await;
        set_state(db, &ada.agent, agent::State::Running).await;
        let mut live: agent::ActiveModel = linus.agent.clone().into();
        live.state = Set(agent::State::Running);
        live.mode = Set(agent::Mode::Live);
        live.update(db).await.unwrap();
        let mut held: trade::ActiveModel = linus.trade.clone().into();
        held.mode = Set(agent::Mode::Live);
        held.update(db).await.unwrap();
        // A third user's agent is in Error, and its position is closed. Its
        // cycle and its call are older than the last day.
        let long_ago = now() - WINDOW;
        let grace = testing::seed(db, "grace", long_ago).await;
        set_state(db, &grace.agent, agent::State::Error).await;
        let mut closed: trade::ActiveModel = grace.trade.clone().into();
        closed.closed_at = Set(Some(hour_ago));
        closed.update(db).await.unwrap();
        // What else the last day held: a cycle that failed and one that was
        // skipped, a call that timed out for a review, and the check of a
        // key, which is not counted.
        let mut failed: decision::ActiveModel = ada.decision.clone().into();
        failed.id = sea_orm::NotSet;
        failed.candle_close_at = Set(hour_ago + TimeDelta::minutes(15));
        failed.status = Set(decision::Status::Failed);
        failed.insert(db).await.unwrap();
        let mut skipped: decision::ActiveModel = ada.decision.clone().into();
        skipped.id = sea_orm::NotSet;
        skipped.candle_close_at = Set(hour_ago + TimeDelta::minutes(30));
        skipped.status = Set(decision::Status::Skipped);
        skipped.insert(db).await.unwrap();
        let mut timed_out: ai_call::ActiveModel = ada.ai_call.clone().into();
        timed_out.id = sea_orm::NotSet;
        timed_out.purpose = Set(ai_call::Purpose::PostTradeReview);
        timed_out.outcome = Set(ai_call::Outcome::TimedOut);
        timed_out.insert(db).await.unwrap();
        let mut validation: ai_call::ActiveModel = ada.ai_call.clone().into();
        validation.id = sea_orm::NotSet;
        validation.purpose = Set(ai_call::Purpose::Validation);
        validation.outcome = Set(ai_call::Outcome::Failed);
        validation.insert(db).await.unwrap();
        let admin = testing::account(db, "admin", now()).await;
        suspension::suspend(&state, &admin, grace.user.id, "", now())
            .await
            .unwrap();

        // What the loops have kept: Spot is under maintenance, Futures is
        // banned, and two jobs have finished a pass.
        fakes.exchange.open_is(MarketType::Spot, false);
        outage::probe(&state, at(15)).await;
        let unreachable: Result<bool, ExchangeError> = Err(ExchangeError::Timeout);
        let markets = state.orders.markets();
        markets.probed(MarketType::Futures, &unreachable, at(15));
        let banned = RequestStanding {
            limit: 2400,
            used: 2400,
            paused_until: None,
            banned_until: Some(at(600)),
        };
        fakes.exchange.requests_are(MarketType::Futures, banned);
        state.work.done(Job::Orders, at(20));
        state.work.failed(Job::Catalog, at(25));

        // PRF-001, PRF-004: what the service has measured of itself.
        state
            .performance
            .cycle_started(TimeDelta::milliseconds(900));
        state
            .performance
            .cycle_ended(true, TimeDelta::milliseconds(15));
        state.performance.page_answered(Duration::from_millis(120));

        let told = read(&state, &fakes, at(30)).await;
        assert_eq!(told.performance, state.performance.measured());
        assert_eq!(told.performance.starts.cycles, 1);
        assert_eq!(told.performance.ends.by_deadline, 1);
        let answered = Some(Duration::from_millis(120));
        assert_eq!(told.performance.pages.percentile_95, answered);
        let activity = Activity {
            accounts: suspension::Counts {
                accounts: 4,
                suspended: 1,
            },
            agents_running: 2,
            agents_running_most: 250,
            agents_running_live: 1,
            agents_in_error: 1,
            positions_open: 2,
            positions_open_live: 1,
            cycles: Cycles {
                completed: 2,
                skipped: 1,
                failed: 1,
                running: 0,
            },
            calls: Calls {
                succeeded: 2,
                invalid_output: 0,
                timed_out: 1,
                failed: 0,
            },
        };
        assert_eq!(told.activity, activity);

        let [spot, futures] = told.markets;
        let maintenance = outage::Standing {
            down: Some((outage::Down::Maintenance, at(15))),
            failures: 0,
            probed_at: Some(at(15)),
        };
        assert_eq!(spot.standing, maintenance);
        assert_eq!(spot.requests, unused);
        assert_eq!(futures.standing.down, None);
        assert_eq!(futures.standing.failures, 1);
        assert_eq!(futures.requests, banned);

        // The provider whose synchronization failed, and the others.
        for provider in &told.providers {
            let last = provider.synchronized.last.as_ref();
            if provider.provider == ProviderId::Gpt {
                let last = last.expect("it was synchronized");
                assert_eq!(last.outcome, catalog_sync::Outcome::Failed);
                assert_eq!(last.finished_at, long_ago.max(hour_ago));
                assert_eq!(provider.synchronized.succeeded_at, None);
            } else {
                assert_eq!(last, None, "{}", provider.provider);
            }
        }

        let standing = |job: Job| {
            let of_job = told.background.iter().find(|of| of.job == job);
            of_job.expect("every job is told").standing
        };
        assert_eq!(standing(Job::Orders), Standing::Fine);
        assert_eq!(standing(Job::Catalog), Standing::Failed);
        assert_eq!(standing(Job::Retention), Standing::NotYet);
        // Order following is due every five seconds: a minute and eleven
        // seconds without a pass is late.
        let later = read(&state, &fakes, at(20 + 71)).await;
        let orders = later.background.iter().find(|of| of.job == Job::Orders);
        assert_eq!(orders.unwrap().standing, Standing::Late);

        // The halt that is in force is the last one.
        let halt = told.itself.halt.expect("new positions are halted");
        assert!(halt.halted);
        assert_eq!(halt.id, grace.halt.id.max(ada.halt.id).max(linus.halt.id));
    }

    /// Each loop of the service tells of the pass that it makes when it
    /// starts. The candle clock tells at a candle close, which none is
    /// waited for here.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_loops_tell_of_their_passes() {
        use tokio_util::sync::CancellationToken;

        use crate::{catalog, db::retention, experience, orders};

        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let shutdown = CancellationToken::new();
        let loops = [
            tokio::spawn(orders::run(state.clone(), shutdown.clone())),
            tokio::spawn(retention::run(state.clone(), shutdown.clone())),
            tokio::spawn(experience::run(state.clone(), shutdown.clone())),
            tokio::spawn(experience::lessons::run(state.clone(), shutdown.clone())),
            tokio::spawn(experience::entries::run(state.clone(), shutdown.clone())),
            tokio::spawn(experience::actions::run(state.clone(), shutdown.clone())),
            tokio::spawn(catalog::run(state.clone(), shutdown.clone())),
        ];
        let theirs = [
            Job::Orders,
            Job::Reconciliation,
            Job::Retention,
            Job::Scoring,
            Job::Reviews,
            Job::Measuring,
            Job::Actions,
            Job::Catalog,
        ];
        let told = |job: &Job| state.work.of(*job).last.is_some();
        for _ in 0..500 {
            if theirs.iter().all(told) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        shutdown.cancel();
        for running in loops {
            running.await.unwrap();
        }
        for job in theirs {
            let passes = state.work.of(job);
            assert!(
                matches!(passes.last, Some((_, false))),
                "{job:?}: {passes:?}"
            );
            assert_eq!(passes.failed_at, None, "{job:?}");
        }
        assert_eq!(state.work.of(Job::CandleClock).last, None);
    }
}
