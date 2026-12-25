//! AI cost (COST-004 to COST-008): what the calls for an agent cost, what
//! that comes to for each cycle and each trade, and what its trades made
//! after it.
//!
//! The record of a call, with its tokens, the prices applied and its cost,
//! is written where the call is made: by `decisions::record_call` (COST-001
//! to COST-003). Here those records are added up. Nothing here knows about a
//! request, and every function takes the time it is asked at.
//!
//! - **An estimate.** A cost is computed from the tokens that the provider
//!   reported and the catalog prices in force at the time of the call. The
//!   provider's own invoice is authoritative (COST-007).
//! - **Four periods.** [`Period`]: today, the last 7 days, the last 30 days
//!   and the lifetime of the agent (COST-004). A day is a UTC day, and the
//!   last 7 days are today and the six days before it.
//! - **Kept calls and summaries.** After `retention.ai_calls_days` the calls
//!   of a day are summarized and removed (DB-005). Both are counted, so that
//!   a cost stays exact however long ago it was spent. A summary is of a
//!   whole UTC day, which is why a period is of whole days too.
//! - **Unknown is not nothing.** A [`Spend`] is the cost of the calls whose
//!   cost is known, and says how many have none (COST-003).
//! - **Every call.** The calls of the decision cycles and the post-trade
//!   reviews, whatever came of a call. A review counts for the Strategist,
//!   whose model wrote it.
//! - **Paper and Live.** What an agent spends is real in either mode, so
//!   the cost by provider, model and role is of both (COST-004). What it
//!   costs for each cycle and each trade, and what its trades made after it
//!   (COST-005), is told for each mode apart, as experience is (DXP-008): a
//!   call counts for the mode of the cycle that it belongs to.
//!
//! # Money
//!
//! A cost is in US dollars. The result of a trade is an amount of the quote
//! asset of its pair, and `experience.usd_quote_assets` names the assets
//! that count as US dollars, one for one. The result after AI cost is told
//! where every trade is in one of them, as the Trading report does
//! (TXP-002).
//!
//! The AI budgets of an agent are measured in [`budget`] (COST-006), and
//! [`export`] writes the records of the calls as CSV (COST-008).

pub mod budget;
pub mod export;

use std::collections::HashMap;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, ExprTrait, FromQueryResult, QueryFilter,
    QueryOrder, QuerySelect,
    prelude::{Decimal, Expr},
};

use crate::{
    agents::settings::written,
    config::ExperienceSettings,
    db::entity::{
        agent::Mode,
        ai_call, ai_call_summary,
        decision::{self, Status},
        provider_model, trade,
    },
    experience::trading::{self, Closed, Dollars, Money, Unit},
    provider::{ProviderId, Role},
};

/// What some calls cost, in US dollars: an estimate (COST-007).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spend {
    pub calls: u64,
    /// The calls whose cost is not known. `known` leaves them out.
    pub unpriced_calls: u64,
    /// The cost of the calls whose cost is known. None if that of none is.
    pub known: Option<Decimal>,
}

impl Spend {
    /// Counts the calls of `other` too.
    pub fn add(&mut self, other: &Self) {
        self.calls += other.calls;
        self.unpriced_calls += other.unpriced_calls;
        if let Some(known) = other.known {
            self.known = Some(self.known.unwrap_or_default() + known);
        }
    }

    /// What the calls cost, as far as it is known. Nothing where no call was
    /// made. None where calls were made and the cost of none is known: that
    /// is unknown, and never nothing (COST-003).
    pub fn amount(&self) -> Option<Decimal> {
        match self.calls {
            0 => Some(Decimal::ZERO),
            _ => self.known,
        }
    }

    /// What the calls cost for each of `count` things, such as cycles or
    /// trades. None of nothing, and where the cost is unknown.
    pub fn for_each_of(&self, count: u64) -> Option<Decimal> {
        if count == 0 {
            return None;
        }
        Some(self.amount()? / Decimal::from(count))
    }
}

/// An amount of US dollars as a page and a notification write it: to the
/// hundredth of a cent, without the zeros that end a fraction.
pub fn usd(amount: Decimal) -> String {
    let rounded = written(amount.abs().round_dp(4));
    if amount < Decimal::ZERO && rounded != "0" {
        format!("-${rounded}")
    } else {
        format!("${rounded}")
    }
}

/// A period that a cost is told for (COST-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Today,
    SevenDays,
    ThirtyDays,
    Lifetime,
}

impl Period {
    /// In the order a page shows them.
    pub const ALL: [Self; 4] = [
        Self::Today,
        Self::SevenDays,
        Self::ThirtyDays,
        Self::Lifetime,
    ];

    /// The first UTC day that the period counts at `now`: a period is of
    /// whole days, the day of `now` among them. None: every day.
    pub fn from(self, now: DateTime<Utc>) -> Option<NaiveDate> {
        let today = now.date_naive();
        match self {
            Self::Today => Some(today),
            Self::SevenDays => Some(today - Days::new(6)),
            Self::ThirtyDays => Some(today - Days::new(29)),
            Self::Lifetime => None,
        }
    }

    /// The period as a column names it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::SevenDays => "7 days",
            Self::ThirtyDays => "30 days",
            Self::Lifetime => "Lifetime",
        }
    }

    /// The period as an address writes it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::SevenDays => "7",
            Self::ThirtyDays => "30",
            Self::Lifetime => "all",
        }
    }

    /// The period that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|period| period.slug() == slug)
    }

    /// Where the period is in a [`ByPeriod`].
    fn place(self) -> usize {
        match self {
            Self::Today => 0,
            Self::SevenDays => 1,
            Self::ThirtyDays => 2,
            Self::Lifetime => 3,
        }
    }
}

/// One figure for each period, in the order of [`Period::ALL`].
pub type ByPeriod<T> = [T; 4];

/// When the UTC day `day` begins.
pub(crate) fn midnight(day: NaiveDate) -> DateTime<Utc> {
    day.and_time(NaiveTime::MIN).and_utc()
}

/// The calls of one agent, counted.
#[derive(FromQueryResult)]
struct Sum {
    agent_id: Option<i64>,
    calls: i64,
    priced: i64,
    cost: Option<Decimal>,
}

fn spend(calls: i64, priced: i64, cost: Option<Decimal>) -> Spend {
    Spend {
        calls: calls.unsigned_abs(),
        unpriced_calls: (calls - priced).unsigned_abs(),
        known: cost,
    }
}

/// What the calls for each of `agents` cost that were made from the UTC day
/// `from` on, or ever. An agent that none was made for is not in it.
async fn spent_by_agent(
    db: &impl ConnectionTrait,
    agents: &[i64],
    from: Option<NaiveDate>,
) -> Result<HashMap<i64, Spend>, DbErr> {
    use ai_call_summary::Column as Summary;

    if agents.is_empty() {
        return Ok(HashMap::new());
    }
    let mut kept = ai_call::Entity::find()
        .select_only()
        .column(ai_call::Column::AgentId)
        .column_as(ai_call::Column::Id.count(), "calls")
        // Counting a column counts the rows in which it is not null.
        .column_as(ai_call::Column::Cost.count(), "priced")
        .column_as(ai_call::Column::Cost.sum(), "cost")
        .filter(ai_call::Column::AgentId.is_in(agents.iter().copied()))
        .group_by(ai_call::Column::AgentId);
    let mut summarized = ai_call_summary::Entity::find()
        .select_only()
        .column(Summary::AgentId)
        // PostgreSQL adds whole numbers up to a `numeric`.
        .column_as(Summary::Calls.sum().cast_as("bigint"), "calls")
        .column_as(
            Summary::Calls
                .sum()
                .sub(Summary::UnpricedCalls.sum())
                .cast_as("bigint"),
            "priced",
        )
        .column_as(Summary::Cost.sum(), "cost")
        .filter(Summary::AgentId.is_in(agents.iter().copied()))
        .group_by(Summary::AgentId);
    if let Some(from) = from {
        kept = kept.filter(ai_call::Column::CalledAt.gte(midnight(from)));
        summarized = summarized.filter(Summary::Day.gte(from));
    }
    let kept: Vec<Sum> = kept.into_model().all(db).await?;
    let summarized: Vec<Sum> = summarized.into_model().all(db).await?;

    let mut spent: HashMap<i64, Spend> = HashMap::new();
    for sum in kept.into_iter().chain(summarized) {
        let Some(agent) = sum.agent_id else {
            continue;
        };
        let counted = spend(sum.calls, sum.priced, sum.cost);
        spent.entry(agent).or_default().add(&counted);
    }
    Ok(spent)
}

/// What the calls for the agent `agent_id` cost that were made from the UTC
/// day `from` on, or ever.
pub async fn spent(
    db: &impl ConnectionTrait,
    agent_id: i64,
    from: Option<NaiveDate>,
) -> Result<Spend, DbErr> {
    let mut spent = spent_by_agent(db, &[agent_id], from).await?;
    Ok(spent.remove(&agent_id).unwrap_or_default())
}

/// What the calls for each of `agents` cost in each of `periods` at `now`,
/// in the order of `periods`. An agent that no call was ever made for is in
/// it too, with nothing.
pub async fn of_agents<const N: usize>(
    db: &impl ConnectionTrait,
    agents: &[i64],
    periods: [Period; N],
    now: DateTime<Utc>,
) -> Result<HashMap<i64, [Spend; N]>, DbErr> {
    let mut of_agents: HashMap<i64, [Spend; N]> = agents
        .iter()
        .map(|agent| (*agent, [Spend::default(); N]))
        .collect();
    for (place, period) in periods.into_iter().enumerate() {
        for (agent, spent) in spent_by_agent(db, agents, period.from(now)).await? {
            if let Some(of_agent) = of_agents.get_mut(&agent) {
                of_agent[place] = spent;
            }
        }
    }
    Ok(of_agents)
}

/// What the calls for each of `agents` ever cost in each mode: that of the
/// cycle that a call belongs to (COST-005). A call that belongs to none, as
/// one that is made to learn from a trade that a stopped agent closed,
/// counts for neither.
pub async fn of_modes(
    db: &impl ConnectionTrait,
    agents: &[i64],
) -> Result<HashMap<(i64, Mode), Spend>, DbErr> {
    use ai_call_summary::Column as Summary;

    #[derive(FromQueryResult)]
    struct Sum {
        agent_id: Option<i64>,
        mode: Option<Mode>,
        calls: i64,
        priced: i64,
        cost: Option<Decimal>,
    }

    if agents.is_empty() {
        return Ok(HashMap::new());
    }
    let mode = || Expr::col((decision::Entity, decision::Column::Mode));
    let kept: Vec<Sum> = ai_call::Entity::find()
        .inner_join(decision::Entity)
        .select_only()
        .column(ai_call::Column::AgentId)
        .column_as(mode(), "mode")
        .column_as(ai_call::Column::Id.count(), "calls")
        .column_as(ai_call::Column::Cost.count(), "priced")
        .column_as(ai_call::Column::Cost.sum(), "cost")
        .filter(ai_call::Column::AgentId.is_in(agents.iter().copied()))
        .group_by(ai_call::Column::AgentId)
        .group_by(mode())
        .into_model()
        .all(db)
        .await?;
    let unpriced = Summary::UnpricedCalls.sum();
    let summarized: Vec<Sum> = ai_call_summary::Entity::find()
        .select_only()
        .columns([Summary::AgentId, Summary::Mode])
        .column_as(Summary::Calls.sum().cast_as("bigint"), "calls")
        .column_as(
            Summary::Calls.sum().sub(unpriced).cast_as("bigint"),
            "priced",
        )
        .column_as(Summary::Cost.sum(), "cost")
        .filter(Summary::AgentId.is_in(agents.iter().copied()))
        .group_by(Summary::AgentId)
        .group_by(Summary::Mode)
        .into_model()
        .all(db)
        .await?;
    let mut spent: HashMap<(i64, Mode), Spend> = HashMap::new();
    for sum in kept.into_iter().chain(summarized) {
        if let (Some(agent), Some(mode)) = (sum.agent_id, sum.mode) {
            let counted = spend(sum.calls, sum.priced, sum.cost);
            spent.entry((agent, mode)).or_default().add(&counted);
        }
    }
    Ok(spent)
}

/// What the calls to each provider cost that were made for any of `agents`
/// in `period` at `now`, in the order of the providers. A provider that none
/// was made to is not in it.
pub async fn of_providers(
    db: &impl ConnectionTrait,
    agents: &[i64],
    period: Period,
    now: DateTime<Utc>,
) -> Result<Vec<(ProviderId, Spend)>, DbErr> {
    use ai_call_summary::Column as Summary;

    #[derive(FromQueryResult)]
    struct Sum {
        provider: ProviderId,
        calls: i64,
        priced: i64,
        cost: Option<Decimal>,
    }

    if agents.is_empty() {
        return Ok(Vec::new());
    }
    let mut kept = ai_call::Entity::find()
        .select_only()
        .column(ai_call::Column::Provider)
        .column_as(ai_call::Column::Id.count(), "calls")
        .column_as(ai_call::Column::Cost.count(), "priced")
        .column_as(ai_call::Column::Cost.sum(), "cost")
        .filter(ai_call::Column::AgentId.is_in(agents.iter().copied()))
        .group_by(ai_call::Column::Provider);
    let unpriced = Summary::UnpricedCalls.sum();
    let mut summarized = ai_call_summary::Entity::find()
        .select_only()
        .column(Summary::Provider)
        .column_as(Summary::Calls.sum().cast_as("bigint"), "calls")
        .column_as(
            Summary::Calls.sum().sub(unpriced).cast_as("bigint"),
            "priced",
        )
        .column_as(Summary::Cost.sum(), "cost")
        .filter(Summary::AgentId.is_in(agents.iter().copied()))
        .group_by(Summary::Provider);
    if let Some(from) = period.from(now) {
        kept = kept.filter(ai_call::Column::CalledAt.gte(midnight(from)));
        summarized = summarized.filter(Summary::Day.gte(from));
    }
    let mut sums: Vec<Sum> = kept.into_model().all(db).await?;
    sums.extend(summarized.into_model::<Sum>().all(db).await?);
    let of_provider = |provider: ProviderId| {
        let mut spent = Spend::default();
        for sum in sums.iter().filter(|sum| sum.provider == provider) {
            spent.add(&spend(sum.calls, sum.priced, sum.cost));
        }
        (provider, spent)
    };
    let providers = ProviderId::ALL.into_iter().map(of_provider);
    Ok(providers.filter(|(_, spent)| spent.calls > 0).collect())
}

/// What the calls to one model in one role cost, in each period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub provider: ProviderId,
    /// None for calls that name no model, or one that the catalog no longer
    /// holds.
    pub model: Option<provider_model::Model>,
    pub role: Option<Role>,
    pub spend: ByPeriod<Spend>,
}

/// What an agent's calls cost against what it did, in one mode and one
/// period (COST-005).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Figures {
    /// The cycles that ran: to their end, or until they failed. A cycle
    /// that was skipped asked nobody.
    pub cycles: u64,
    /// What the calls of the decision cycles cost.
    pub cycle_cost: Spend,
    /// What every call cost: those of the cycles, and the post-trade
    /// reviews.
    pub cost: Spend,
    /// The trades that closed.
    pub trades: u64,
    /// What they came to after their fees and their funding, in each unit.
    pub money: Vec<Money>,
    /// Those in an asset that counts as US dollars. None if none is.
    pub dollars: Option<Dollars>,
}

impl Figures {
    /// Whether the agent did anything that is counted here.
    pub fn is_empty(&self) -> bool {
        self.cycles == 0 && self.trades == 0 && self.cost.calls == 0
    }

    /// What a cycle cost: the cost of the calls of the cycles, for each
    /// cycle that ran.
    pub fn per_cycle(&self) -> Option<Decimal> {
        self.cycle_cost.for_each_of(self.cycles)
    }

    /// What a trade cost: the cost of every call, for each trade that
    /// closed.
    pub fn per_trade(&self) -> Option<Decimal> {
        self.cost.for_each_of(self.trades)
    }

    /// How many trades are in an asset that does not count as US dollars.
    pub fn in_other_assets(&self) -> u64 {
        self.trades - self.dollars.map_or(0, |dollars| dollars.trades)
    }

    /// What the trades made after AI cost, in US dollars: less than nothing
    /// where the agent spent and closed no trade. None where a trade is in
    /// an asset that does not count as US dollars: the results then add up
    /// to no amount of US dollars. None too where the cost is unknown: it is
    /// not taken as nothing (COST-003).
    pub fn net_of_ai_cost(&self) -> Option<Decimal> {
        if self.in_other_assets() > 0 {
            return None;
        }
        let made = self.dollars.map_or(Decimal::ZERO, |dollars| dollars.net);
        Some(made - self.cost.amount()?)
    }
}

/// What the AI calls for an agent cost (COST-004), and what that comes to
/// against its cycles and its trades (COST-005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// A line for each model in each role that was called for the agent, in
    /// the order of the providers, then of the names of the models, then of
    /// the roles.
    pub lines: Vec<Line>,
    /// For each mode that the agent decided, traded or spent in: its
    /// figures in each period.
    pub modes: Vec<(Mode, ByPeriod<Figures>)>,
    /// What counts for neither mode: the calls that are recorded without
    /// the mode of their cycle, as those of a summary that was written
    /// before a summary kept it. It is in `lines`.
    pub without_mode: ByPeriod<Spend>,
}

impl Report {
    /// What every call cost, in each period.
    pub fn total(&self) -> ByPeriod<Spend> {
        let mut total = ByPeriod::<Spend>::default();
        for line in &self.lines {
            add(&mut total, &line.spend);
        }
        total
    }

    /// What the calls to each provider cost, in the order of the providers.
    pub fn by_provider(&self) -> Vec<(ProviderId, ByPeriod<Spend>)> {
        let mut by_provider: Vec<(ProviderId, ByPeriod<Spend>)> = Vec::new();
        for line in &self.lines {
            match by_provider.last_mut() {
                Some((provider, spend)) if *provider == line.provider => add(spend, &line.spend),
                _ => by_provider.push((line.provider, line.spend)),
            }
        }
        by_provider
    }

    /// What the calls to each model cost, in the order of the lines.
    pub fn by_model(&self) -> Vec<(ProviderId, Option<&provider_model::Model>, ByPeriod<Spend>)> {
        let mut by_model: Vec<(ProviderId, Option<&provider_model::Model>, ByPeriod<Spend>)> =
            Vec::new();
        for line in &self.lines {
            let model = line.model.as_ref();
            match by_model.last_mut() {
                Some((provider, last, spend))
                    if *provider == line.provider
                        && last.map(|model| model.id) == model.map(|model| model.id) =>
                {
                    add(spend, &line.spend);
                }
                _ => by_model.push((line.provider, model, line.spend)),
            }
        }
        by_model
    }

    /// What the calls in each role cost, in the order of the roles. A role
    /// that was never called is not in it.
    pub fn by_role(&self) -> Vec<(Role, ByPeriod<Spend>)> {
        Role::ALL
            .into_iter()
            .filter_map(|role| {
                let mut of_role = self
                    .lines
                    .iter()
                    .filter(|line| line.role == Some(role))
                    .peekable();
                of_role.peek()?;
                let mut spend = ByPeriod::<Spend>::default();
                for line in of_role {
                    add(&mut spend, &line.spend);
                }
                Some((role, spend))
            })
            .collect()
    }
}

fn add(to: &mut ByPeriod<Spend>, spend: &ByPeriod<Spend>) {
    for (to, spend) in to.iter_mut().zip(spend) {
        to.add(spend);
    }
}

/// The calls of one model in one role, for one purpose and in one mode,
/// counted.
#[derive(FromQueryResult)]
struct Group {
    provider: ProviderId,
    provider_model_id: Option<i64>,
    role: Option<Role>,
    purpose: ai_call::Purpose,
    mode: Option<Mode>,
    calls: i64,
    priced: i64,
    cost: Option<Decimal>,
}

/// The calls for the agent `agent_id` that were made from the UTC day
/// `from` on, or ever: those that are kept, and those that are summarized.
async fn groups(
    db: &impl ConnectionTrait,
    agent_id: i64,
    from: Option<NaiveDate>,
) -> Result<Vec<Group>, DbErr> {
    use ai_call_summary::Column as Summary;

    // The mode of a call is that of the cycle that it belongs to.
    let mode = || Expr::col((decision::Entity, decision::Column::Mode));
    let mut kept = ai_call::Entity::find()
        .select_only()
        .left_join(decision::Entity)
        .filter(ai_call::Column::AgentId.eq(agent_id));
    let mut summarized = ai_call_summary::Entity::find()
        .select_only()
        .filter(Summary::AgentId.eq(agent_id));
    for column in [
        ai_call::Column::Provider,
        ai_call::Column::ProviderModelId,
        ai_call::Column::Role,
        ai_call::Column::Purpose,
    ] {
        kept = kept
            .column(column)
            .group_by(Expr::col((ai_call::Entity, column)));
    }
    for column in [
        Summary::Provider,
        Summary::ProviderModelId,
        Summary::Role,
        Summary::Purpose,
        Summary::Mode,
    ] {
        summarized = summarized.column(column).group_by(column);
    }
    if let Some(from) = from {
        kept = kept.filter(ai_call::Column::CalledAt.gte(midnight(from)));
        summarized = summarized.filter(Summary::Day.gte(from));
    }
    let mut groups: Vec<Group> = kept
        .column_as(mode(), "mode")
        .group_by(mode())
        .column_as(ai_call::Column::Id.count(), "calls")
        .column_as(ai_call::Column::Cost.count(), "priced")
        .column_as(ai_call::Column::Cost.sum(), "cost")
        .into_model()
        .all(db)
        .await?;
    let summarized: Vec<Group> = summarized
        .column_as(Summary::Calls.sum().cast_as("bigint"), "calls")
        .column_as(
            Summary::Calls
                .sum()
                .sub(Summary::UnpricedCalls.sum())
                .cast_as("bigint"),
            "priced",
        )
        .column_as(Summary::Cost.sum(), "cost")
        .into_model()
        .all(db)
        .await?;
    groups.extend(summarized);
    Ok(groups)
}

/// The cycles of one mode that ran, counted.
#[derive(FromQueryResult)]
struct Ran {
    mode: Mode,
    cycles: i64,
}

/// How many cycles of the agent `agent_id` ran in each mode: those that
/// decided at a candle close from the UTC day `from` on, or ever.
async fn cycles(
    db: &impl ConnectionTrait,
    agent_id: i64,
    from: Option<NaiveDate>,
) -> Result<Vec<Ran>, DbErr> {
    let mut ran = decision::Entity::find()
        .select_only()
        .column(decision::Column::Mode)
        .column_as(decision::Column::Id.count(), "cycles")
        .filter(decision::Column::AgentId.eq(agent_id))
        .filter(decision::Column::Status.is_in([Status::Completed, Status::Failed]))
        .group_by(decision::Column::Mode);
    if let Some(from) = from {
        ran = ran.filter(decision::Column::CandleCloseAt.gte(midnight(from)));
    }
    ran.into_model().all(db).await
}

/// A closed trade of an agent.
#[derive(FromQueryResult)]
struct Traded {
    mode: Mode,
    pair: String,
    quote_asset: Option<String>,
    result: Decimal,
    fees: Decimal,
    funding: Decimal,
    opened_at: DateTime<Utc>,
    closed_at: DateTime<Utc>,
}

/// What a mode of an agent is counted by, in each period.
#[derive(Default)]
struct OfMode {
    cycles: ByPeriod<u64>,
    cycle_cost: ByPeriod<Spend>,
    cost: ByPeriod<Spend>,
}

/// What the AI calls for the agent `agent_id` cost at `now`, by provider,
/// model and role and in each period (COST-004), and what that comes to for
/// each cycle and each trade, with what its trades made after it, in each
/// mode (COST-005). `settings` name the assets that count as US dollars.
///
/// A call counts by the time that it was made at, a cycle by the candle
/// close that it decided at, and a trade by the time that it closed at.
pub async fn report(
    db: &impl ConnectionTrait,
    settings: &ExperienceSettings,
    agent_id: i64,
    now: DateTime<Utc>,
) -> Result<Report, DbErr> {
    type Key = (ProviderId, Option<i64>, Option<Role>);

    let mut by_key: HashMap<Key, ByPeriod<Spend>> = HashMap::new();
    let mut by_mode: HashMap<Option<Mode>, OfMode> = HashMap::new();
    for period in Period::ALL {
        let (at, from) = (period.place(), period.from(now));
        for group in groups(db, agent_id, from).await? {
            let counted = spend(group.calls, group.priced, group.cost);
            let key = (group.provider, group.provider_model_id, group.role);
            by_key.entry(key).or_default()[at].add(&counted);
            let of_mode = by_mode.entry(group.mode).or_default();
            of_mode.cost[at].add(&counted);
            if group.purpose == ai_call::Purpose::Decision {
                of_mode.cycle_cost[at].add(&counted);
            }
        }
        for ran in cycles(db, agent_id, from).await? {
            by_mode.entry(Some(ran.mode)).or_default().cycles[at] = ran.cycles.unsigned_abs();
        }
    }

    let called: Vec<i64> = by_key.keys().filter_map(|(_, model, _)| *model).collect();
    let models: HashMap<i64, provider_model::Model> = provider_model::Entity::find()
        .filter(provider_model::Column::Id.is_in(called))
        .all(db)
        .await?
        .into_iter()
        .map(|model| (model.id, model))
        .collect();
    let mut lines: Vec<Line> = by_key
        .into_iter()
        .map(|((provider, model, role), spend)| Line {
            provider,
            model: model.and_then(|model| models.get(&model).cloned()),
            role,
            spend,
        })
        .collect();
    let provider_place = |provider: ProviderId| ProviderId::ALL.iter().position(|p| *p == provider);
    let role_place = |role: Option<Role>| Role::ALL.iter().position(|r| Some(*r) == role);
    lines.sort_by_cached_key(|line| {
        let model = line.model.as_ref();
        (
            provider_place(line.provider),
            model.map(|model| (model.display_name.clone(), model.id)),
            role_place(line.role),
        )
    });

    let traded: Vec<Traded> = trade::Entity::find()
        .select_only()
        .columns([
            trade::Column::Mode,
            trade::Column::Pair,
            trade::Column::QuoteAsset,
            trade::Column::Result,
            trade::Column::Fees,
            trade::Column::Funding,
            trade::Column::OpenedAt,
            trade::Column::ClosedAt,
        ])
        .filter(trade::Column::AgentId.eq(agent_id))
        .filter(trade::Column::ClosedAt.is_not_null())
        .filter(trade::Column::Result.is_not_null())
        // In the order that they closed in: see `trading::figures`.
        .order_by_asc(trade::Column::ClosedAt)
        .order_by_asc(trade::Column::Id)
        .into_model()
        .all(db)
        .await?;

    let mut modes = Vec::new();
    for mode in [Mode::Paper, Mode::Live] {
        let of_mode = by_mode.remove(&Some(mode)).unwrap_or_default();
        let figures: ByPeriod<Figures> = Period::ALL.map(|period| {
            let (at, from) = (period.place(), period.from(now).map(midnight));
            let closed: Vec<Closed> = traded
                .iter()
                .filter(|trade| trade.mode == mode)
                .filter(|trade| from.is_none_or(|from| trade.closed_at >= from))
                .map(|trade| Closed {
                    unit: Unit::of(trade.quote_asset.clone(), &trade.pair),
                    net: trading::net(trade.result, trade.fees, trade.funding),
                    held: trade.closed_at - trade.opened_at,
                })
                .collect();
            let came_to = trading::figures(&closed);
            Figures {
                cycles: of_mode.cycles[at],
                cycle_cost: of_mode.cycle_cost[at],
                cost: of_mode.cost[at],
                trades: came_to.trades,
                dollars: trading::dollars(&came_to.money, settings),
                money: came_to.money,
            }
        });
        // The lifetime holds every other period.
        if !figures[Period::Lifetime.place()].is_empty() {
            modes.push((mode, figures));
        }
    }
    let without_mode = by_mode.remove(&None).map(|of_mode| of_mode.cost);
    Ok(Report {
        lines,
        modes,
        without_mode: without_mode.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};

    use super::*;
    use crate::{
        agents::{
            self, Submitted,
            tests::{Ready, called, closed_trade, form, now, ready, service},
        },
        db::{entity::agent, testing},
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn at(year: i32, month: u32, day: u32, time: (u32, u32, u32)) -> DateTime<Utc> {
        let (hour, minute, second) = time;
        Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
            .unwrap()
    }

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn spend_of(calls: u64, unpriced_calls: u64, known: Option<&str>) -> Spend {
        Spend {
            calls,
            unpriced_calls,
            known: known.map(decimal),
        }
    }

    /// Calls that all have a known cost.
    fn priced(calls: u64, known: &str) -> Spend {
        spend_of(calls, 0, Some(known))
    }

    const NOTHING: Spend = Spend {
        calls: 0,
        unpriced_calls: 0,
        known: None,
    };

    /// COST-004: a period is of whole UTC days, the day of the question
    /// among them, whatever the hour.
    #[test]
    fn a_period_is_of_whole_utc_days() {
        for time in [(0, 0, 0), (12, 30, 0), (23, 59, 59)] {
            let now = at(2026, 12, 23, time);
            assert_eq!(Period::Today.from(now), Some(day(2026, 12, 23)));
            assert_eq!(Period::SevenDays.from(now), Some(day(2026, 12, 17)));
            assert_eq!(Period::ThirtyDays.from(now), Some(day(2026, 11, 24)));
            assert_eq!(Period::Lifetime.from(now), None);
        }
        // Across a year, and a February of 29 days.
        let now = at(2028, 3, 1, (8, 0, 0));
        assert_eq!(Period::SevenDays.from(now), Some(day(2028, 2, 24)));
        assert_eq!(Period::ThirtyDays.from(now), Some(day(2028, 2, 1)));
        let now = at(2027, 1, 3, (8, 0, 0));
        assert_eq!(Period::SevenDays.from(now), Some(day(2026, 12, 28)));
        assert_eq!(midnight(day(2026, 12, 28)), at(2026, 12, 28, (0, 0, 0)));

        let labels = Period::ALL.map(Period::label);
        assert_eq!(labels, ["Today", "7 days", "30 days", "Lifetime"]);
        for (place, period) in Period::ALL.into_iter().enumerate() {
            assert_eq!(period.place(), place);
            assert_eq!(Period::named(period.slug()), Some(period));
        }
        assert_eq!(Period::named("year"), None);
        assert_eq!(Period::named(""), None);
    }

    /// COST-003: an unknown cost is never added as nothing. What is known
    /// is added up, and the calls of unknown cost are counted beside it.
    #[test]
    fn an_unknown_cost_is_never_added_as_nothing() {
        // No call cost nothing.
        assert_eq!(Spend::default(), NOTHING);
        assert_eq!(NOTHING.amount(), Some(Decimal::ZERO));
        // Calls of unknown cost did not.
        let unknown = spend_of(3, 3, None);
        assert_eq!(unknown.amount(), None);
        assert_eq!(unknown.for_each_of(3), None);

        let mut spent = NOTHING;
        spent.add(&unknown);
        assert_eq!(spent, unknown);
        spent.add(&priced(2, "0.0123"));
        spent.add(&spend_of(4, 1, Some("0.0077")));
        assert_eq!(spent, spend_of(9, 4, Some("0.02")));
        assert_eq!(spent.amount(), Some(decimal("0.02")));
        spent.add(&NOTHING);
        assert_eq!(spent, spend_of(9, 4, Some("0.02")));

        // For each of some things, and of nothing for none.
        assert_eq!(priced(8, "0.3").for_each_of(4), Some(decimal("0.075")));
        assert_eq!(priced(8, "0.3").for_each_of(0), None);
        assert_eq!(NOTHING.for_each_of(5), Some(Decimal::ZERO));
        // A call that cost nothing is known to have.
        assert_eq!(priced(1, "0").amount(), Some(Decimal::ZERO));
    }

    #[test]
    fn dollars_are_written_to_the_hundredth_of_a_cent() {
        for (amount, written) in [
            ("0", "$0"),
            ("3.50", "$3.5"),
            ("40", "$40"),
            ("0.00335", "$0.0034"),
            ("0.00004", "$0"),
            ("-0.00004", "$0"),
            ("-12.34567", "-$12.3457"),
            ("1234.5", "$1234.5"),
        ] {
            assert_eq!(usd(decimal(amount)), written, "{amount}");
        }
    }

    /// COST-005: the trades made what they came to less the AI cost. That
    /// is told in US dollars or not at all, and never with an unknown cost
    /// taken as nothing.
    #[test]
    fn a_result_after_ai_cost_is_in_us_dollars_or_not_told() {
        let money = |asset: &str, net: &str, trades| Money {
            unit: Unit::Asset(asset.to_owned()),
            trades,
            won: 0,
            lost: 0,
            net: decimal(net),
            average_win: None,
            average_loss: None,
            profit_factor: None,
            max_drawdown: Decimal::ZERO,
        };
        let dollars = |net: &str, trades| {
            Some(Dollars {
                net: decimal(net),
                trades,
            })
        };
        let figures = Figures {
            cycles: 40,
            cycle_cost: priced(160, "2"),
            cost: spend_of(163, 2, Some("2.4")),
            trades: 3,
            money: vec![money("USDT", "12.5", 3)],
            dollars: dollars("12.5", 3),
        };
        assert!(!figures.is_empty());
        assert_eq!(figures.per_cycle(), Some(decimal("0.05")));
        assert_eq!(figures.per_trade(), Some(decimal("0.8")));
        assert_eq!(figures.in_other_assets(), 0);
        // The calls of unknown cost are left out, and counted.
        assert_eq!(figures.net_of_ai_cost(), Some(decimal("10.1")));

        // A loss stays a loss, and gets larger.
        let lost = Figures {
            money: vec![money("USDC", "-4", 3)],
            dollars: dollars("-4", 3),
            ..figures.clone()
        };
        assert_eq!(lost.net_of_ai_cost(), Some(decimal("-6.4")));

        // Not a trade in another asset.
        let elsewhere = Figures {
            money: vec![money("BTC", "0.001", 1), money("USDT", "3", 2)],
            dollars: dollars("3", 2),
            ..figures.clone()
        };
        assert_eq!(elsewhere.in_other_assets(), 1);
        assert_eq!(elsewhere.net_of_ai_cost(), None);
        // The cost of a trade is told all the same.
        assert_eq!(elsewhere.per_trade(), Some(decimal("0.8")));

        // Not with a cost that is unknown.
        let unknown = Figures {
            cycle_cost: spend_of(160, 160, None),
            cost: spend_of(163, 163, None),
            ..figures.clone()
        };
        assert_eq!(unknown.per_cycle(), None);
        assert_eq!(unknown.per_trade(), None);
        assert_eq!(unknown.net_of_ai_cost(), None);

        // What was spent without a trade is lost. Nothing is for each of no
        // trade.
        let no_trade = Figures {
            trades: 0,
            money: Vec::new(),
            dollars: None,
            ..figures
        };
        assert_eq!(no_trade.per_trade(), None);
        assert_eq!(no_trade.net_of_ai_cost(), Some(decimal("-2.4")));
        assert!(Figures::default().is_empty());
        assert_eq!(Figures::default().net_of_ai_cost(), Some(Decimal::ZERO));
    }

    /// A decision cycle of `agent` in `mode`, for the candle that closed at
    /// `close`.
    async fn cycle(
        db: &DatabaseConnection,
        agent: &agent::Model,
        mode: Mode,
        close: DateTime<Utc>,
        status: Status,
    ) -> decision::Model {
        decision::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            mode: Set(mode),
            candle_close_at: Set(close),
            status: Set(status),
            action: Set(None),
            final_decision: Set(None),
            computed: Set(None),
            made: Set(None),
            risk_guard: Set(None),
            ai_cost: Set(None),
            started_at: Set(close),
            finished_at: Set(Some(close)),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    /// A call for `agent` under `cycle`, at the candle close of the cycle.
    async fn call(
        db: &DatabaseConnection,
        agent: &agent::Model,
        cycle: &decision::Model,
        asked: (Role, &provider_model::Model),
        cost: Option<&str>,
    ) -> ai_call::Model {
        let (role, model) = asked;
        let mut call: ai_call::ActiveModel =
            called(db, agent, cycle.candle_close_at, cost).await.into();
        call.decision_id = Set(Some(cycle.id));
        call.role = Set(Some(role));
        call.provider = Set(model.provider);
        call.provider_model_id = Set(Some(model.id));
        call.update(db).await.unwrap()
    }

    /// The summary of the calls of `agent` on `day`.
    async fn summary(
        db: &DatabaseConnection,
        agent: &agent::Model,
        day: NaiveDate,
        asked: (Role, &provider_model::Model, Option<Mode>),
        counted: (i64, i64, Option<&str>),
    ) {
        let (role, model, mode) = asked;
        let (calls, unpriced_calls, cost) = counted;
        ai_call_summary::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(Some(agent.id)),
            day: Set(day),
            purpose: Set(ai_call::Purpose::Decision),
            role: Set(Some(role)),
            provider: Set(model.provider),
            provider_model_id: Set(Some(model.id)),
            mode: Set(mode),
            calls: Set(calls),
            unpriced_calls: Set(unpriced_calls),
            tokens: Set(calls * 1_000),
            cost: Set(cost.map(decimal)),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
    }

    /// The trade as one that closed in `mode`, in the quote asset `asset`.
    async fn traded_in(
        db: &DatabaseConnection,
        trade: trade::Model,
        mode: Mode,
        asset: Option<&str>,
    ) {
        let mut trade: trade::ActiveModel = trade.into();
        trade.mode = Set(mode);
        trade.quote_asset = Set(asset.map(str::to_owned));
        trade.update(db).await.unwrap();
    }

    /// COST-003, COST-004: what each provider cost over several agents is
    /// added up from the calls that are kept and from the summaries, in the
    /// order of the providers. A call of unknown cost is counted as one, and
    /// a provider that nobody called is not told.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_cost_of_several_agents_is_added_up_by_provider() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, _, gpt, claude] = &team;
        let other = crate::agents::duplicate(&state, &user, agent.id, now())
            .await
            .unwrap();
        let now = now();
        let today = at(2026, 12, 22, (1, 0, 0));
        let one = cycle(db, &agent, Mode::Paper, today, Status::Completed).await;
        call(db, &agent, &one, (Role::Strategist, gpt), Some("0.03")).await;
        call(db, &agent, &one, (Role::RiskReviewer, claude), None).await;
        let two = cycle(db, &other, Mode::Paper, today, Status::Completed).await;
        call(db, &other, &two, (Role::Strategist, gpt), Some("0.02")).await;
        let old = (Role::MarketAnalyst, gemini, Some(Mode::Paper));
        summary(db, &agent, day(2025, 11, 17), old, (10, 2, Some("0.8"))).await;

        let both = [agent.id, other.id];
        let of =
            async |agents: &[i64], period| of_providers(db, agents, period, now).await.unwrap();
        let claude = (ProviderId::Claude, spend_of(1, 1, None));
        let gemini = (ProviderId::Gemini, spend_of(10, 2, Some("0.8")));
        let gpt = (ProviderId::Gpt, priced(2, "0.05"));
        let ever = of(&both, Period::Lifetime).await;
        assert_eq!(ever, [claude, gemini, gpt]);
        assert_eq!(of(&both, Period::ThirtyDays).await, [claude, gpt]);
        let alone = of(&[other.id], Period::Lifetime).await;
        assert_eq!(alone, [(ProviderId::Gpt, priced(1, "0.02"))]);
        assert_eq!(of(&[], Period::Lifetime).await, []);
    }

    /// UI-004: what the calls of an agent cost on Paper and on Live is told
    /// apart, with the calls that are no longer kept. A call that was made
    /// for no cycle is of neither.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_cost_of_paper_and_of_live_is_told_apart() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, _, gpt, _] = &team;
        let other = crate::agents::duplicate(&state, &user, agent.id, now())
            .await
            .unwrap();
        let (paper, live) = (Mode::Paper, Mode::Live);
        let asked = (Role::Strategist, gpt);
        let one = cycle(
            db,
            &agent,
            paper,
            at(2026, 12, 22, (1, 0, 0)),
            Status::Completed,
        )
        .await;
        call(db, &agent, &one, asked, Some("0.03")).await;
        call(db, &agent, &one, asked, None).await;
        let two = cycle(
            db,
            &agent,
            live,
            at(2026, 12, 22, (2, 0, 0)),
            Status::Completed,
        )
        .await;
        call(db, &agent, &two, asked, Some("0.02")).await;
        called(db, &agent, now(), Some("7")).await;
        let summarized = |mode| (Role::MarketAnalyst, gemini, mode);
        let long_ago = day(2025, 11, 17);
        summary(
            db,
            &agent,
            long_ago,
            summarized(Some(paper)),
            (10, 2, Some("0.8")),
        )
        .await;
        summary(db, &agent, long_ago, summarized(None), (5, 0, Some("9"))).await;

        let both = of_modes(db, &[agent.id, other.id]).await.unwrap();
        let expected = HashMap::from([
            ((agent.id, paper), spend_of(12, 3, Some("0.83"))),
            ((agent.id, live), priced(1, "0.02")),
        ]);
        assert_eq!(both, expected);
        assert_eq!(of_modes(db, &[]).await.unwrap(), HashMap::new());
    }

    /// COST-004, COST-005: the cost of an agent is added up from the calls
    /// that are kept and from the summaries of those that are not, by
    /// provider, model and role, for today, 7 days, 30 days and its
    /// lifetime. What a cycle and a trade cost, and what the trades made
    /// after it, is told for Paper and for Live apart.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_cost_of_an_agent_is_added_up_for_each_period() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, grok, gpt, claude] = &team;
        let (market_analyst, sentiment) = (Role::MarketAnalyst, Role::SentimentNewsAnalyst);
        let (strategist, reviewer) = (Role::Strategist, Role::RiskReviewer);
        // 22 December 2026, at noon.
        let now = now();
        let (paper, live) = (Mode::Paper, Mode::Live);
        let (completed, failed) = (Status::Completed, Status::Failed);

        // Today: a cycle of four calls, and the review of a trade under it.
        let today = cycle(db, &agent, paper, at(2026, 12, 22, (1, 0, 0)), completed).await;
        call(db, &agent, &today, (market_analyst, gemini), Some("0.01")).await;
        call(db, &agent, &today, (sentiment, grok), Some("0.02")).await;
        call(db, &agent, &today, (strategist, gpt), Some("0.03")).await;
        call(db, &agent, &today, (reviewer, claude), Some("0.04")).await;
        let mut review: ai_call::ActiveModel =
            call(db, &agent, &today, (strategist, gpt), Some("0.007"))
                .await
                .into();
        review.purpose = Set(ai_call::Purpose::PostTradeReview);
        review.update(db).await.unwrap();
        // A cycle that was skipped asked nobody, and is none.
        let skipped = at(2026, 12, 22, (2, 0, 0));
        cycle(db, &agent, paper, skipped, Status::Skipped).await;

        // The first of the 7 days: a cycle that failed, with a call of
        // unknown cost.
        let sixth = cycle(db, &agent, paper, at(2026, 12, 16, (0, 0, 0)), failed).await;
        call(db, &agent, &sixth, (market_analyst, gemini), Some("0.005")).await;
        call(db, &agent, &sixth, (sentiment, grok), None).await;
        // The second before: of the 30 days. Another model was the
        // Strategist then.
        let before = at(2026, 12, 15, (23, 59, 59));
        let seventh = cycle(db, &agent, paper, before, completed).await;
        call(db, &agent, &seventh, (strategist, claude), Some("0.5")).await;

        // The first of the 30 days, in Live mode, and the second before.
        let first = cycle(db, &agent, live, at(2026, 11, 23, (0, 0, 0)), completed).await;
        call(db, &agent, &first, (strategist, gpt), Some("1")).await;
        let before = at(2026, 11, 22, (23, 59, 59));
        let earlier = cycle(db, &agent, live, before, completed).await;
        call(db, &agent, &earlier, (reviewer, claude), Some("2")).await;

        // Long ago: calls that were summarized and removed. One summary is
        // of calls of unknown cost, and one was written before a summary
        // kept the mode.
        let long_ago = day(2025, 11, 17);
        let counted = (10, 2, Some("0.8"));
        summary(
            db,
            &agent,
            long_ago,
            (strategist, gpt, Some(paper)),
            counted,
        )
        .await;
        let counted = (2, 2, None);
        summary(
            db,
            &agent,
            long_ago,
            (reviewer, claude, Some(live)),
            counted,
        )
        .await;
        let counted = (3, 0, Some("0.03"));
        summary(
            db,
            &agent,
            long_ago,
            (market_analyst, gemini, None),
            counted,
        )
        .await;

        // What is not of the agent: a call that validated a key, and the
        // call of another agent.
        let mut validation: ai_call::ActiveModel = called(db, &agent, now, Some("9")).await.into();
        validation.agent_id = Set(None);
        validation.purpose = Set(ai_call::Purpose::Validation);
        validation.update(db).await.unwrap();
        let other = Submitted {
            name: "Swing".to_owned(),
            ..form(&state, &team)
        };
        let other = agents::create(&state, &user, &other, now).await.unwrap();
        called(db, &other, now, Some("7")).await;

        // The trades: a result less fees of 0.4 and funding of 0.1.
        let won = closed_trade(db, &agent, at(2026, 12, 22, (3, 0, 0)), "10").await;
        traded_in(db, won, paper, Some("USDT")).await;
        let lost = closed_trade(db, &agent, at(2026, 12, 12, (3, 0, 0)), "-4").await;
        traded_in(db, lost, paper, Some("USDC")).await;
        // One whose asset was not recorded: it counts as no US dollars.
        let unrecorded = closed_trade(db, &agent, at(2026, 11, 23, (0, 0, 0)), "20").await;
        traded_in(db, unrecorded, live, None).await;

        let settings = &state.settings.experience;
        let report = report(db, settings, agent.id, now).await.unwrap();

        // COST-004: every call, in each period.
        let total = [
            priced(5, "0.107"),
            spend_of(7, 1, Some("0.112")),
            spend_of(9, 1, Some("1.612")),
            spend_of(25, 5, Some("4.442")),
        ];
        assert_eq!(report.total(), total);
        for period in Period::ALL {
            let spent = spent(db, agent.id, period.from(now)).await.unwrap();
            assert_eq!(spent, total[period.place()], "{period:?}");
        }

        // By provider, in the order of the providers.
        let by_provider = [
            (
                ProviderId::Claude,
                [
                    priced(1, "0.04"),
                    priced(1, "0.04"),
                    priced(2, "0.54"),
                    spend_of(5, 2, Some("2.54")),
                ],
            ),
            (
                ProviderId::Gemini,
                [
                    priced(1, "0.01"),
                    priced(2, "0.015"),
                    priced(2, "0.015"),
                    priced(5, "0.045"),
                ],
            ),
            (
                ProviderId::Gpt,
                [
                    priced(2, "0.037"),
                    priced(2, "0.037"),
                    priced(3, "1.037"),
                    spend_of(13, 2, Some("1.837")),
                ],
            ),
            (
                ProviderId::Grok,
                [
                    priced(1, "0.02"),
                    spend_of(2, 1, Some("0.02")),
                    spend_of(2, 1, Some("0.02")),
                    spend_of(2, 1, Some("0.02")),
                ],
            ),
        ];
        assert_eq!(report.by_provider(), by_provider);

        // By model: each provider has one here, whatever the role.
        let by_model: Vec<_> = report
            .by_model()
            .into_iter()
            .map(|(provider, model, spend)| (provider, model.map(|model| model.id), spend))
            .collect();
        let models = [claude.id, gemini.id, gpt.id, grok.id];
        let expected: Vec<_> = by_provider
            .iter()
            .zip(models)
            .map(|((provider, spend), model)| (*provider, Some(model), *spend))
            .collect();
        assert_eq!(by_model, expected);

        // By role: the Strategist was two models, and wrote the review.
        let by_role = [
            (market_analyst, by_provider[1].1),
            (sentiment, by_provider[3].1),
            (
                strategist,
                [
                    priced(2, "0.037"),
                    priced(2, "0.037"),
                    priced(4, "1.537"),
                    spend_of(14, 2, Some("2.337")),
                ],
            ),
            (
                reviewer,
                [
                    priced(1, "0.04"),
                    priced(1, "0.04"),
                    priced(1, "0.04"),
                    spend_of(4, 2, Some("2.04")),
                ],
            ),
        ];
        assert_eq!(report.by_role(), by_role);
        // A line for each model in each role, in that order.
        let lines: Vec<_> = report
            .lines
            .iter()
            .map(|line| (line.provider, line.role, line.spend[3].calls))
            .collect();
        assert_eq!(
            lines,
            [
                (ProviderId::Claude, Some(strategist), 1),
                (ProviderId::Claude, Some(reviewer), 4),
                (ProviderId::Gemini, Some(market_analyst), 5),
                (ProviderId::Gpt, Some(strategist), 13),
                (ProviderId::Grok, Some(sentiment), 2),
            ]
        );

        // COST-005: for each mode apart.
        let [(on_paper, paper_figures), (with_funds, live_figures)] = &report.modes[..] else {
            panic!("{:?}", report.modes);
        };
        assert_eq!((*on_paper, *with_funds), (paper, live));
        let cycles = |figures: &ByPeriod<Figures>| figures.clone().map(|figures| figures.cycles);
        let trades = |figures: &ByPeriod<Figures>| figures.clone().map(|figures| figures.trades);
        let per_cycle = |figures: &ByPeriod<Figures>| figures.clone().map(|f| f.per_cycle());
        let per_trade = |figures: &ByPeriod<Figures>| figures.clone().map(|f| f.per_trade());
        let after = |figures: &ByPeriod<Figures>| figures.clone().map(|f| f.net_of_ai_cost());
        let some = |amount: &str| Some(decimal(amount));

        // On paper. The cycle that was skipped is none.
        assert_eq!(cycles(paper_figures), [1, 2, 3, 3]);
        assert_eq!(trades(paper_figures), [1, 1, 2, 2]);
        let cycle_cost = paper_figures.clone().map(|figures| figures.cycle_cost);
        assert_eq!(
            cycle_cost,
            [
                priced(4, "0.1"),
                spend_of(6, 1, Some("0.105")),
                spend_of(7, 1, Some("0.605")),
                spend_of(17, 3, Some("1.405")),
            ]
        );
        // With the review of the trade.
        let cost = paper_figures.clone().map(|figures| figures.cost);
        assert_eq!(
            cost,
            [
                priced(5, "0.107"),
                spend_of(7, 1, Some("0.112")),
                spend_of(8, 1, Some("0.612")),
                spend_of(18, 3, Some("1.412")),
            ]
        );
        assert_eq!(
            per_cycle(paper_figures),
            [
                some("0.1"),
                some("0.0525"),
                Some(decimal("0.605") / Decimal::from(3)),
                Some(decimal("1.405") / Decimal::from(3)),
            ]
        );
        assert_eq!(
            per_trade(paper_figures),
            [some("0.107"), some("0.112"), some("0.306"), some("0.706")]
        );
        // 9.5 today, and 9.5 less 4.5 in the 30 days: USDT and USDC count as
        // US dollars, and are amounts of two assets all the same.
        let nets = |figures: &Figures| -> Vec<(String, Decimal)> {
            let money = figures.money.iter();
            money
                .map(|money| (money.unit.to_string(), money.net))
                .collect()
        };
        assert_eq!(
            nets(&paper_figures[0]),
            [("USDT".to_owned(), decimal("9.5"))]
        );
        assert_eq!(
            nets(&paper_figures[3]),
            [
                ("USDC".to_owned(), decimal("-4.5")),
                ("USDT".to_owned(), decimal("9.5")),
            ]
        );
        assert_eq!(
            after(paper_figures),
            [some("9.393"), some("9.388"), some("4.388"), some("3.588")]
        );

        // With real funds: nothing in the 7 days.
        assert_eq!(cycles(live_figures), [0, 0, 1, 2]);
        assert_eq!(trades(live_figures), [0, 0, 1, 1]);
        assert!(live_figures[0].is_empty() && live_figures[1].is_empty());
        let cost = live_figures.clone().map(|figures| figures.cost);
        assert_eq!(
            cost,
            [NOTHING, NOTHING, priced(1, "1"), spend_of(4, 2, Some("3")),]
        );
        assert_eq!(
            per_cycle(live_figures),
            [None, None, some("1"), some("1.5")]
        );
        assert_eq!(per_trade(live_figures), [None, None, some("1"), some("3")]);
        // The trade is in an asset that counts as no US dollars: the cost
        // is taken from nothing.
        assert_eq!(live_figures[3].in_other_assets(), 1);
        assert_eq!(live_figures[3].dollars, None);
        assert_eq!(
            after(live_figures),
            [Some(Decimal::ZERO), Some(Decimal::ZERO), None, None]
        );

        // What was summarized without its mode counts in the totals, and
        // for neither mode.
        assert_eq!(
            report.without_mode,
            [NOTHING, NOTHING, NOTHING, priced(3, "0.03")]
        );

        // The dashboard: each agent of the user, also one that never called.
        let never = Submitted {
            name: "Idle".to_owned(),
            ..form(&state, &team)
        };
        let never = agents::create(&state, &user, &never, now).await.unwrap();
        let shown = [Period::Today, Period::ThirtyDays];
        let listed = [agent.id, other.id, never.id];
        let each = of_agents(db, &listed, shown, now).await.unwrap();
        assert_eq!(each.len(), 3);
        assert_eq!(each[&agent.id], [total[0], total[2]]);
        assert_eq!(each[&other.id], [priced(1, "7"), priced(1, "7")]);
        assert_eq!(each[&never.id], [NOTHING, NOTHING]);
        assert!(of_agents(db, &[], shown, now).await.unwrap().is_empty());

        // An agent without a call has nothing to report.
        let nothing = super::report(db, settings, never.id, now).await.unwrap();
        assert!(nothing.lines.is_empty() && nothing.modes.is_empty());
        assert_eq!(nothing.total(), [NOTHING; 4]);
    }

    /// COST-006: a budget is measured by the records of the calls of its
    /// UTC day or month: those that are kept, and those that are
    /// summarized.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_budget_is_measured_by_the_records_of_the_calls() {
        use budget::{Budget, Kind, Level, Standing};

        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let Ready { team, agent, .. } = ready(&state).await;
        let gpt = &team[2];
        // 22 December 2026, at noon.
        let now = now();

        // An agent without a budget is asked nothing about.
        let standing = Standing::read(db, &agent, now).await.unwrap();
        assert_eq!(standing, Standing::default());
        assert!(!budget::has_any(&agent));

        let mut with: agent::ActiveModel = agent.clone().into();
        with.daily_ai_budget = Set(Some(decimal("0.50")));
        with.monthly_ai_budget = Set(Some(decimal("10")));
        let agent = with.update(db).await.unwrap();
        assert!(budget::has_any(&agent));

        // The first moment of the day and of the month, and the last before.
        called(db, &agent, at(2026, 12, 22, (0, 0, 0)), Some("0.25")).await;
        called(db, &agent, at(2026, 12, 21, (23, 59, 59)), Some("3")).await;
        called(db, &agent, at(2026, 12, 1, (0, 0, 0)), Some("4.4")).await;
        called(db, &agent, at(2026, 11, 30, (23, 59, 59)), Some("50")).await;
        // A call of unknown cost, and one that failed and cost all the same.
        called(db, &agent, now, None).await;
        let mut failed: ai_call::ActiveModel = called(db, &agent, now, Some("0.14")).await.into();
        failed.outcome = Set(ai_call::Outcome::Failed);
        failed.update(db).await.unwrap();
        // Calls of the month that were summarized already, as a short
        // retention has it.
        let counted = (6, 1, Some("0.61"));
        let asked = (Role::Strategist, gpt, Some(Mode::Paper));
        summary(db, &agent, day(2026, 12, 5), asked, counted).await;
        summary(db, &agent, day(2026, 11, 30), asked, counted).await;

        let standing = Standing::read(db, &agent, now).await.unwrap();
        let daily = Budget {
            kind: Kind::Daily,
            limit: decimal("0.5"),
            spent: spend_of(3, 1, Some("0.39")),
            until: at(2026, 12, 23, (0, 0, 0)),
        };
        let monthly = Budget {
            kind: Kind::Monthly,
            limit: decimal("10"),
            spent: spend_of(11, 2, Some("8.4")),
            until: at(2027, 1, 1, (0, 0, 0)),
        };
        assert_eq!(standing.budgets, [daily, monthly]);
        // 78% of the day, and 84% of the month.
        assert_eq!(daily.level(), Level::Within);
        assert_eq!(monthly.level(), Level::Warned);
        assert_eq!(standing.level(), Level::Warned);
        assert_eq!(standing.used_up().count(), 0);

        // The next day starts at nothing, and the month goes on.
        let tomorrow = now + TimeDelta::days(1);
        let standing = Standing::read(db, &agent, tomorrow).await.unwrap();
        assert_eq!(standing.budgets[0].spent, NOTHING);
        assert_eq!(standing.budgets[0].until, at(2026, 12, 24, (0, 0, 0)));
        assert_eq!(standing.budgets[1].spent, monthly.spent);
        // And the next month too.
        let january = at(2027, 1, 1, (0, 0, 0));
        let standing = Standing::read(db, &agent, january).await.unwrap();
        assert_eq!(standing.budgets[1].spent, NOTHING);
        assert_eq!(standing.level(), Level::Within);
    }
}
