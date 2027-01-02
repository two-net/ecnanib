//! The reports of decision experience (DXP-003 to DXP-006, DXP-008).
//!
//! [`report`] gives one [`Line`] for each model in each role that it held:
//! of one user, in one mode, for one agent or for all of them, and for the
//! market type, the timeframe, the pair and the period that a [`Filter`]
//! names (DXP-005). A cycle counts by the candle close that it decided at.
//! Asked [`By::Provider`], it gives one line for each provider in each role
//! instead, whatever models of the provider held it: the four providers are
//! compared so (TXP-006).
//!
//! | Reported | Is | Of |
//! |---|---|---|
//! | Decisions | The cycles in which the model was asked in the role | |
//! | Correct | The stances scored as correct | the stances that are scored |
//! | Confidence | The confidence that the model stated on average, against the share of those stances that were correct | the stances scored as correct or incorrect |
//! | Agreement | The stances that the final decision went with: bullish and a long position opened, bearish and a short one, neutral and a hold | the stances of the cycles that ran to their end and opened a position or held |
//! | Failures | The calls that failed, or whose answer was not in the format | the calls |
//! | Timeouts | The calls that the provider did not answer in time | the calls |
//! | Median response | The response time that half of the calls stayed within | the calls |
//! | Cost per decision | What the calls cost, for each cycle that they were made in | those cycles |
//! | Would have lost, would have won | The proposals to open a position that the Risk Reviewer rejected, by which of their stop-loss and their take-profit the price reached first in the follow-up window (DXP-004) | those that are judged |
//!
//! Every rate is a [`Rate`]: it comes with the size of its sample, and says
//! whether that reaches `experience.min_sample` (DXP-006).
//!
//! A cost is of the calls whose cost is known, and a line says how many
//! have none: an unknown cost is never counted as nothing (COST-003).
//!
//! The figures of the calls are of the calls that are still kept: after
//! `retention.ai_calls_days` a call is summarized by day and removed
//! (DB-005), and the summary keeps neither how it ended nor how long it took.
//!
//! What a rejected proposal would have come to is measured of its entry, by
//! the rule of [`entries::measuring`](super::entries::measuring): it did not
//! occur, and is hypothetical. The entry report counts the same measurements
//! by cause, so that the two agree (ENX-008).
//!
//! Paper and Live are never counted together (DXP-008): a filter names one
//! mode. What is counted is the user's own (ACC-004).

use std::{collections::HashMap, num::NonZeroU32};

use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, FromQueryResult, JoinType, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, RelationDef, Select,
    prelude::{Decimal, Expr},
    sea_query::{ExprTrait, Func},
};

use crate::{
    db::entity::{
        Owned,
        action_record::{self, Situation},
        agent::Mode,
        ai_call,
        decision::{self, Action, Status},
        entry_proposal::{self, Cause, EntryType, Reached},
        experience_score::{self, Outcome, Stance},
        provider_model,
        trade::{self, Direction},
    },
    exchange::MarketType,
    provider::{ProviderId, Role},
    scheduler::Timeframe,
};

/// What a report counts (DXP-005, DXP-008).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// One agent, or all of the user's.
    pub agent: Option<i64>,
    /// Paper or Live: never both.
    pub mode: Mode,
    pub role: Option<Role>,
    pub market: Option<MarketType>,
    pub timeframe: Option<Timeframe>,
    pub pair: Option<String>,
    /// The cycles that decided at a candle close from this time on. Of
    /// trades, those that closed from this time on.
    pub since: Option<DateTime<Utc>>,
    /// Of entries and of stop-losses, those in this direction (ENX-010,
    /// SLX-010). The other reports pass over it.
    pub direction: Option<Direction>,
    /// Of entries, those of this entry type (ENX-010). The other reports
    /// pass over it.
    pub entry: Option<EntryType>,
    /// Of actions, the proposals of this action (ACX-014). The other
    /// reports pass over it.
    pub action: Option<Action>,
    /// Of actions, those that were decided on while the agent held this
    /// (ACX-014). The other reports pass over it.
    pub situation: Option<Situation>,
}

impl Filter {
    /// Everything of `mode`.
    pub fn of(mode: Mode) -> Self {
        Self {
            agent: None,
            mode,
            role: None,
            market: None,
            timeframe: None,
            pair: None,
            since: None,
            direction: None,
            entry: None,
            action: None,
            situation: None,
        }
    }

    /// The stances of the user `user_id` that are counted, whenever they
    /// were given.
    fn of_any_time(&self, user_id: i64) -> Select<experience_score::Entity> {
        use experience_score::Column as Score;

        let mut stances =
            experience_score::Entity::owned_by(user_id).filter(Score::Mode.eq(self.mode));
        if let Some(agent) = self.agent {
            stances = stances.filter(Score::AgentId.eq(agent));
        }
        if let Some(role) = self.role {
            stances = stances.filter(Score::Role.eq(role));
        }
        if let Some(market) = self.market {
            stances = stances.filter(Score::MarketType.eq(market));
        }
        if let Some(timeframe) = self.timeframe {
            stances = stances.filter(Score::Timeframe.eq(timeframe));
        }
        if let Some(pair) = &self.pair {
            stances = stances.filter(Score::Pair.eq(pair.as_str()));
        }
        stances
    }

    /// The stances of the user `user_id` that are counted, each with the
    /// decision of its cycle.
    pub(super) fn stances(&self, user_id: i64) -> Select<experience_score::Entity> {
        let mut stances = self.of_any_time(user_id).inner_join(decision::Entity);
        if let Some(since) = self.since {
            stances = stances.filter(decision::Column::CandleCloseAt.gte(since));
        }
        stances
    }

    /// The stances at entry of the closed trades of the user `user_id` that
    /// are counted, each with its trade (TXP-001): a trade counts for each
    /// role of the cycle that opened it, and by the time that it closed at.
    pub(super) fn entries(&self, user_id: i64) -> Select<experience_score::Entity> {
        let entered_by: RelationDef = experience_score::Entity::belongs_to(trade::Entity)
            .from(experience_score::Column::DecisionId)
            .to(trade::Column::EntryDecisionId)
            .into();
        let mut entries = self
            .of_any_time(user_id)
            .join(JoinType::InnerJoin, entered_by)
            .filter(trade::Column::UserId.eq(user_id))
            .filter(trade::Column::Mode.eq(self.mode))
            .filter(trade::Column::ClosedAt.is_not_null())
            .filter(trade::Column::Result.is_not_null());
        if let Some(since) = self.since {
            entries = entries.filter(trade::Column::ClosedAt.gte(since));
        }
        entries
    }

    /// The stances of the cycles of the user `user_id` that proposed to open
    /// a position and are counted, each with the proposal of its cycle
    /// (ENX-006): a proposal counts for each role of its cycle, and by the
    /// candle close that the cycle decided at.
    pub(super) fn proposed(&self, user_id: i64) -> Select<experience_score::Entity> {
        use entry_proposal::Column as Proposal;

        let proposed_in: RelationDef = experience_score::Entity::belongs_to(entry_proposal::Entity)
            .from(experience_score::Column::DecisionId)
            .to(Proposal::DecisionId)
            .into();
        let mut proposed = self
            .of_any_time(user_id)
            .join(JoinType::InnerJoin, proposed_in)
            .filter(Proposal::UserId.eq(user_id));
        if let Some(since) = self.since {
            proposed = proposed.filter(Proposal::DecidedAt.gte(since));
        }
        if let Some(direction) = self.direction {
            proposed = proposed.filter(Proposal::Direction.eq(direction));
        }
        if let Some(entry) = self.entry {
            proposed = proposed.filter(Proposal::EntryType.eq(entry));
        }
        proposed
    }

    /// The proposals to open a position of the user `user_id` that are
    /// counted, each once and whatever role is asked for (SLX-010): by the
    /// candle close that their cycle decided at, as [`Self::proposed`] counts
    /// them. The entry type is passed over.
    pub(super) fn proposals(&self, user_id: i64) -> Select<entry_proposal::Entity> {
        use entry_proposal::Column as Proposal;

        let mut proposals =
            entry_proposal::Entity::owned_by(user_id).filter(Proposal::Mode.eq(self.mode));
        if let Some(agent) = self.agent {
            proposals = proposals.filter(Proposal::AgentId.eq(agent));
        }
        if let Some(market) = self.market {
            proposals = proposals.filter(Proposal::MarketType.eq(market));
        }
        if let Some(timeframe) = self.timeframe {
            proposals = proposals.filter(Proposal::Timeframe.eq(timeframe));
        }
        if let Some(pair) = &self.pair {
            proposals = proposals.filter(Proposal::Pair.eq(pair.as_str()));
        }
        if let Some(since) = self.since {
            proposals = proposals.filter(Proposal::DecidedAt.gte(since));
        }
        if let Some(direction) = self.direction {
            proposals = proposals.filter(Proposal::Direction.eq(direction));
        }
        proposals
    }

    /// The stances of the cycles of the user `user_id` that are counted, each
    /// with the action record of its cycle (ACX-001): an action counts for
    /// each role of its cycle, and by the candle close that the cycle
    /// decided at. A cycle from before action records were kept has none.
    pub(super) fn acted(&self, user_id: i64) -> Select<experience_score::Entity> {
        use action_record::Column as Record;

        let acted_in: RelationDef = experience_score::Entity::belongs_to(action_record::Entity)
            .from(experience_score::Column::DecisionId)
            .to(Record::DecisionId)
            .into();
        let mut acted = self
            .of_any_time(user_id)
            .join(JoinType::InnerJoin, acted_in)
            .filter(Record::UserId.eq(user_id));
        if let Some(since) = self.since {
            acted = acted.filter(Record::DecidedAt.gte(since));
        }
        if let Some(action) = self.action {
            acted = acted.filter(Record::ProposedAction.eq(action));
        }
        if let Some(situation) = self.situation {
            acted = acted.filter(Record::Situation.eq(situation));
        }
        acted
    }

    /// The action records of the user `user_id` that are counted, each once
    /// and whenever their cycle decided: whatever role, action and situation
    /// are asked for, which a cycle without a proposal has none of
    /// (ACX-002).
    pub(super) fn cycles_of_any_time(&self, user_id: i64) -> Select<action_record::Entity> {
        use action_record::Column as Record;

        let mut cycles =
            action_record::Entity::owned_by(user_id).filter(Record::Mode.eq(self.mode));
        if let Some(agent) = self.agent {
            cycles = cycles.filter(Record::AgentId.eq(agent));
        }
        if let Some(market) = self.market {
            cycles = cycles.filter(Record::MarketType.eq(market));
        }
        if let Some(timeframe) = self.timeframe {
            cycles = cycles.filter(Record::Timeframe.eq(timeframe));
        }
        if let Some(pair) = &self.pair {
            cycles = cycles.filter(Record::Pair.eq(pair.as_str()));
        }
        cycles
    }

    /// Those of them whose cycle decided in the period.
    pub(super) fn cycles(&self, user_id: i64) -> Select<action_record::Entity> {
        let mut cycles = self.cycles_of_any_time(user_id);
        if let Some(since) = self.since {
            cycles = cycles.filter(action_record::Column::DecidedAt.gte(since));
        }
        cycles
    }

    /// The stances of the cycles that opened those trades, each once.
    pub(super) fn entered(&self, user_id: i64) -> Select<experience_score::Entity> {
        let mut opened = trade::Entity::find()
            .select_only()
            .column(trade::Column::EntryDecisionId)
            .filter(trade::Column::UserId.eq(user_id))
            .filter(trade::Column::Mode.eq(self.mode))
            .filter(trade::Column::EntryDecisionId.is_not_null())
            .filter(trade::Column::ClosedAt.is_not_null())
            .filter(trade::Column::Result.is_not_null());
        if let Some(since) = self.since {
            opened = opened.filter(trade::Column::ClosedAt.gte(since));
        }
        self.of_any_time(user_id)
            .filter(experience_score::Column::DecisionId.in_subquery(opened.into_query()))
    }
}

/// What a report has a line for in each role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// Each model that held the role.
    Model,
    /// Each provider that held it, whatever models of the provider did
    /// (TXP-006).
    Provider,
}

impl By {
    /// `counted`, grouped as the report is: by role, by provider and, of
    /// models, by model. The columns `role`, `provider` and
    /// `provider_model_id` say which group a row is of.
    pub(super) fn grouped(
        self,
        counted: Select<experience_score::Entity>,
    ) -> Select<experience_score::Entity> {
        use experience_score::Column as Score;

        let of_stance = |column| Expr::col((experience_score::Entity, column));
        let grouped = counted
            .column(Score::Role)
            .column(Score::Provider)
            .group_by(of_stance(Score::Role))
            .group_by(of_stance(Score::Provider));
        match self {
            Self::Model => grouped
                .column(Score::ProviderModelId)
                .group_by(of_stance(Score::ProviderModelId)),
            // No model in particular.
            Self::Provider => grouped.column_as(Expr::cust("0::bigint"), "provider_model_id"),
        }
    }
}

/// Which group of a report a row is of: see [`By::grouped`].
pub(super) type Key = (Role, ProviderId, i64);

/// What a line of a report is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Model(Box<provider_model::Model>),
    Provider(ProviderId),
}

impl Subject {
    pub fn provider(&self) -> ProviderId {
        match self {
            Self::Model(model) => model.provider,
            Self::Provider(provider) => *provider,
        }
    }

    /// The model, where the line is of one.
    pub fn model(&self) -> Option<&provider_model::Model> {
        match self {
            Self::Model(model) => Some(model),
            Self::Provider(_) => None,
        }
    }

    /// Where the line stands among those of its role: in the order of the
    /// providers, and then of the names of their models.
    fn place(&self) -> (Option<usize>, String, i64) {
        let provider = self.provider();
        let among = ProviderId::ALL.iter().position(|other| *other == provider);
        match self.model() {
            Some(model) => (among, model.display_name.clone(), model.id),
            None => (among, String::new(), 0),
        }
    }
}

/// The subjects of the groups that `keys` name, as a report by `by` has
/// them. A model that is no longer stored has none.
pub(super) async fn subjects(
    db: &impl ConnectionTrait,
    by: By,
    keys: impl IntoIterator<Item = Key>,
) -> Result<HashMap<Key, Subject>, DbErr> {
    let keys: Vec<Key> = keys.into_iter().collect();
    if by == By::Provider {
        let of_provider = |key: &Key| (*key, Subject::Provider(key.1));
        return Ok(keys.iter().map(of_provider).collect());
    }
    let models: HashMap<i64, provider_model::Model> = provider_model::Entity::find()
        .filter(provider_model::Column::Id.is_in(keys.iter().map(|key| key.2)))
        .all(db)
        .await?
        .into_iter()
        .map(|model| (model.id, model))
        .collect();
    let of_model = |key: &Key| {
        let model = models.get(&key.2)?.clone();
        Some((*key, Subject::Model(Box::new(model))))
    };
    Ok(keys.iter().filter_map(of_model).collect())
}

/// Where a line of `role` and `subject` stands in a report: in the order of
/// the roles, and then of the subjects.
pub(super) fn place(role: Role, subject: &Subject) -> impl Ord + use<> {
    let among = Role::ALL.iter().position(|other| *other == role);
    (among, subject.place())
}

/// A rate with its sample (DXP-006): `part` of `of`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rate {
    pub part: u64,
    pub of: u64,
}

impl Rate {
    /// The rate, from 0 to 1. None of an empty sample.
    pub fn share(&self) -> Option<Decimal> {
        (self.of > 0).then(|| Decimal::from(self.part) / Decimal::from(self.of))
    }

    /// Whether the sample is large enough to go by.
    pub fn is_reliable(&self, min_sample: NonZeroU32) -> bool {
        self.of >= u64::from(min_sample.get())
    }
}

/// How well stated confidence matched outcomes (DXP-003), over the stances
/// that were scored as correct or as incorrect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calibration {
    /// The confidence that the model stated on average, from 0 to 1.
    pub stated: Decimal,
    /// How many of those stances were correct.
    pub right: Rate,
}

impl Calibration {
    /// How much surer the model was than it was right: above 0 it stated
    /// more confidence than its outcomes bore out, below 0 less.
    pub fn gap(&self) -> Option<Decimal> {
        Some(self.stated - self.right.share()?)
    }
}

/// What the calls of a model in a role cost (DXP-003).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cost {
    /// The cost of the calls whose cost is known, in US dollars. None if
    /// that of none is.
    pub known: Option<Decimal>,
    /// The calls whose cost is not known. `known` leaves them out.
    pub unpriced_calls: u64,
    /// The cycles that the calls were made in.
    pub decisions: u64,
}

impl Cost {
    /// The known cost for each cycle. None where nothing is known.
    pub fn per_decision(&self) -> Option<Decimal> {
        let known = self.known?;
        (self.decisions > 0).then(|| known / Decimal::from(self.decisions))
    }
}

/// What is measured of one model in one role (DXP-003, DXP-004), or of one
/// provider in it (TXP-006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub role: Role,
    pub subject: Subject,
    /// The cycles in which the model was asked in the role.
    pub decisions: u64,
    /// The stances that were scored as correct, of those that are scored.
    pub correct: Rate,
    /// None while no stance is scored as correct or incorrect.
    pub calibration: Option<Calibration>,
    /// The stances that the final decision went with.
    pub agreement: Rate,
    /// The calls that failed or gave no valid answer, of all its calls.
    pub failures: Rate,
    /// The calls that timed out, of all its calls.
    pub timeouts: Rate,
    /// In milliseconds. None without a call that is still kept.
    pub median_response_ms: Option<i32>,
    pub cost: Cost,
    /// The rejected proposals that would have lost, and those that would
    /// have won, of those that are judged (DXP-004). Of the Risk Reviewer.
    pub rejected_lost: Rate,
    pub rejected_won: Rate,
}

/// The stances of one model in one role, counted.
#[derive(FromQueryResult)]
struct StanceGroup {
    role: Role,
    provider: ProviderId,
    provider_model_id: i64,
    decisions: i64,
    scored: i64,
    correct: i64,
    decided: i64,
    stated: Option<Decimal>,
    comparable: i64,
    agreed: i64,
    judged: i64,
    lost: i64,
    won: i64,
}

/// The calls of one model in one role, counted.
#[derive(FromQueryResult)]
pub(super) struct CallGroup {
    role: Role,
    provider: ProviderId,
    provider_model_id: i64,
    pub(super) calls: i64,
    failed: i64,
    timed_out: i64,
    median_ms: Option<i32>,
    /// What the calls cost whose cost is known. None if that of none is.
    pub(super) cost: Option<Decimal>,
    /// The calls whose cost is known.
    pub(super) priced: i64,
    decisions: i64,
}

/// The calls of `purpose` that were made for `stances`, counted for each
/// group of a report by `by`.
///
/// The calls of a role in a cycle are those of its stance there: the stance
/// tells the market, the timeframe, the pair and the mode that the cycle ran
/// in, whatever the agent is set to now.
pub(super) async fn calls(
    db: &impl ConnectionTrait,
    user_id: i64,
    stances: Select<experience_score::Entity>,
    purpose: ai_call::Purpose,
    by: By,
) -> Result<HashMap<Key, CallGroup>, DbErr> {
    use experience_score::Column as Score;

    let made_for: RelationDef = experience_score::Entity::belongs_to(ai_call::Entity)
        .from((Score::DecisionId, Score::Role))
        .to((ai_call::Column::DecisionId, ai_call::Column::Role))
        .into();
    let ended = |outcomes: &[ai_call::Outcome]| {
        count_where(ai_call::Column::Outcome.is_in(outcomes.iter().copied()))
    };
    // A response time that a call took: of an even number, the lower of the
    // two in the middle. Exact, as every figure is.
    let median =
        Expr::cust(r#"percentile_disc(0.5) WITHIN GROUP (ORDER BY "ai_calls"."response_ms")"#);
    let cycle = Expr::col((ai_call::Entity, ai_call::Column::DecisionId));
    let in_cycles = Expr::expr(Func::count_distinct(cycle));
    let counted = stances
        .join(JoinType::InnerJoin, made_for)
        .filter(ai_call::Column::UserId.eq(user_id))
        .filter(ai_call::Column::Purpose.eq(purpose))
        .select_only()
        .column_as(ai_call::Column::Id.count(), "calls")
        .column_as(
            ended(&[ai_call::Outcome::Failed, ai_call::Outcome::InvalidOutput]),
            "failed",
        )
        .column_as(ended(&[ai_call::Outcome::TimedOut]), "timed_out")
        .column_as(median, "median_ms")
        .column_as(ai_call::Column::Cost.sum(), "cost")
        .column_as(ai_call::Column::Cost.count(), "priced")
        .column_as(in_cycles, "decisions");
    let groups: Vec<CallGroup> = by.grouped(counted).into_model().all(db).await?;
    Ok(groups
        .into_iter()
        .map(|group| ((group.role, group.provider, group.provider_model_id), group))
        .collect())
}

/// How many rows of a group `condition` holds for. PostgreSQL adds whole
/// numbers up to a `bigint` or a `numeric`.
fn count_where(condition: Expr) -> Expr {
    Expr::expr(Expr::case(condition, 1).finally(0))
        .sum()
        .cast_as("bigint")
}

pub(super) fn count(counted: i64) -> u64 {
    counted.unsigned_abs()
}

/// What is measured of the models that decided for the user `user_id`, as
/// `filter` counts it: a line for each role and model, or for each role and
/// provider, in the order of the roles and then of the providers.
pub async fn report(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    by: By,
) -> Result<Vec<Line>, DbErr> {
    use experience_score::Column as Score;

    let decided = Score::Outcome.is_in([Outcome::Correct, Outcome::Incorrect]);
    let stated = Expr::case(
        decided.clone(),
        Expr::col((experience_score::Entity, Score::Confidence)),
    )
    .finally(Decimal::ZERO);
    // The final decision went with a stance where it opened a position in
    // its direction, or held on a neutral one. A cycle that broke off
    // decided nothing, and to close or to adjust is neither.
    let went_with = |stance: Stance, action: Action| {
        Score::Stance
            .eq(stance)
            .and(decision::Column::Action.eq(action))
    };
    let comparable = decision::Column::Status
        .eq(Status::Completed)
        .and(Score::Stance.is_not_null())
        .and(decision::Column::Action.is_in([Action::OpenLong, Action::OpenShort, Action::Hold]));
    let agreed = went_with(Stance::Bullish, Action::OpenLong)
        .or(went_with(Stance::Bearish, Action::OpenShort))
        .or(went_with(Stance::Neutral, Action::Hold));
    // DXP-004: what the proposal that the Risk Reviewer rejected would have
    // reached first, as its entry is measured (ENX-008). A cycle has one
    // proposal at most, so the stances stay one row each.
    let rejected_in: RelationDef = experience_score::Entity::belongs_to(entry_proposal::Entity)
        .from(Score::DecisionId)
        .to(entry_proposal::Column::DecisionId)
        .into();
    let reached = |reached: Option<Reached>| {
        let rejected = Score::Role
            .eq(Role::RiskReviewer)
            .and(entry_proposal::Column::Cause.eq(Cause::Rejected));
        match reached {
            Some(reached) => rejected.and(entry_proposal::Column::FirstReached.eq(reached)),
            None => rejected.and(entry_proposal::Column::FirstReached.is_not_null()),
        }
    };
    let counted = filter
        .stances(user_id)
        .join(JoinType::LeftJoin, rejected_in)
        .select_only()
        .column_as(Score::Id.count(), "decisions")
        // Counting a column counts the rows in which it is not null.
        .column_as(Score::Outcome.count(), "scored")
        .column_as(count_where(Score::Outcome.eq(Outcome::Correct)), "correct")
        .column_as(count_where(decided), "decided")
        .column_as(Expr::expr(stated).sum(), "stated")
        .column_as(count_where(comparable.clone()), "comparable")
        .column_as(count_where(comparable.and(agreed)), "agreed")
        .column_as(count_where(reached(None)), "judged")
        .column_as(count_where(reached(Some(Reached::StopLoss))), "lost")
        .column_as(count_where(reached(Some(Reached::TakeProfit))), "won");
    let stances: Vec<StanceGroup> = by.grouped(counted).into_model().all(db).await?;
    let key = |group: &StanceGroup| (group.role, group.provider, group.provider_model_id);

    let decision = ai_call::Purpose::Decision;
    let mut calls = calls(db, user_id, filter.stances(user_id), decision, by).await?;
    let mut subjects = subjects(db, by, stances.iter().map(key)).await?;

    let mut lines: Vec<Line> = stances
        .into_iter()
        .filter_map(|group| {
            let key = key(&group);
            let subject = subjects.remove(&key)?;
            Some(line(group, subject, calls.remove(&key)))
        })
        .collect();
    lines.sort_by_key(|line| place(line.role, &line.subject));
    Ok(lines)
}

fn line(stances: StanceGroup, subject: Subject, calls: Option<CallGroup>) -> Line {
    let decided = count(stances.decided);
    let right = Rate {
        part: count(stances.correct),
        of: decided,
    };
    let calibration = stances
        .stated
        .filter(|_| decided > 0)
        .map(|stated| Calibration {
            stated: stated / Decimal::from(decided),
            right,
        });
    let judged = count(stances.judged);
    let made = calls.as_ref().map_or(0, |calls| count(calls.calls));
    let ended = |ended: fn(&CallGroup) -> i64| Rate {
        part: calls.as_ref().map_or(0, |calls| count(ended(calls))),
        of: made,
    };
    Line {
        role: stances.role,
        subject,
        decisions: count(stances.decisions),
        correct: Rate {
            part: count(stances.correct),
            of: count(stances.scored),
        },
        calibration,
        agreement: Rate {
            part: count(stances.agreed),
            of: count(stances.comparable),
        },
        failures: ended(|calls| calls.failed),
        timeouts: ended(|calls| calls.timed_out),
        median_response_ms: calls.as_ref().and_then(|calls| calls.median_ms),
        cost: calls.as_ref().map_or_else(Cost::default, |calls| Cost {
            known: calls.cost,
            unpriced_calls: count(calls.calls - calls.priced),
            decisions: count(calls.decisions),
        }),
        rejected_lost: Rate {
            part: count(stances.lost),
            of: judged,
        },
        rejected_won: Rate {
            part: count(stances.won),
            of: judged,
        },
    }
}

/// The pairs that the user `user_id` has experience of, in the order of
/// their names: of one agent, or of all.
pub async fn pairs(
    db: &impl ConnectionTrait,
    user_id: i64,
    agent: Option<i64>,
) -> Result<Vec<String>, DbErr> {
    use experience_score::Column as Score;

    let mut pairs = experience_score::Entity::owned_by(user_id)
        .select_only()
        .column(Score::Pair)
        .distinct()
        .order_by_asc(Score::Pair);
    if let Some(agent) = agent {
        pairs = pairs.filter(Score::AgentId.eq(agent));
    }
    pairs.into_tuple().all(db).await
}

#[cfg(test)]
pub mod tests {
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
    use serde_json::json;

    use super::*;
    use crate::{
        AppState,
        agents::{
            self,
            settings::Submitted,
            tests::{PROVIDERS, catalog, form, keys, now, service},
        },
        db::{
            entity::{agent, user},
            testing,
        },
        prompts,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// DXP-006: a rate comes with its sample, and is reliable from the
    /// minimum on.
    #[test]
    fn a_rate_is_reliable_from_the_minimum_sample_on() {
        let min_sample = NonZeroU32::new(30).unwrap();
        let rate = |part, of| Rate { part, of };
        assert_eq!(rate(9, 12).share(), Some(decimal("0.75")));
        assert_eq!(rate(0, 12).share(), Some(Decimal::ZERO));
        // Nothing is said of an empty sample: it is not a rate of 0.
        assert_eq!(rate(0, 0).share(), None);
        assert!(!rate(0, 0).is_reliable(min_sample));
        assert!(!rate(29, 29).is_reliable(min_sample));
        assert!(rate(0, 30).is_reliable(min_sample));
        assert!(rate(12, 31).is_reliable(min_sample));
    }

    /// DXP-003: a model that states more confidence than its outcomes bear
    /// out has a gap above 0.
    #[test]
    fn the_confidence_gap_is_what_was_stated_less_what_was_right() {
        let calibration = |stated, part, of| Calibration {
            stated: decimal(stated),
            right: Rate { part, of },
        };
        assert_eq!(calibration("0.8", 3, 5).gap(), Some(decimal("0.2")));
        assert_eq!(calibration("0.5", 4, 5).gap(), Some(decimal("-0.3")));
        assert_eq!(calibration("0.5", 0, 0).gap(), None);
    }

    /// COST-003: a cost for each decision is of what is known, and nothing
    /// is known where no call has a cost.
    #[test]
    fn a_cost_per_decision_is_of_the_known_cost() {
        let cost = Cost {
            known: Some(decimal("0.06")),
            unpriced_calls: 1,
            decisions: 4,
        };
        assert_eq!(cost.per_decision(), Some(decimal("0.015")));
        let unknown = Cost {
            known: None,
            unpriced_calls: 5,
            decisions: 4,
        };
        assert_eq!(unknown.per_decision(), None);
        assert_eq!(Cost::default().per_decision(), None);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// What a seeded cycle traded on: the agent's own Spot BTCUSDT 1H,
    /// unless a test says otherwise.
    pub const TRADED: (MarketType, Timeframe, &str) = (MarketType::Spot, Timeframe::H1, "BTCUSDT");

    /// A service with the experience of two users. See [`seeded`].
    pub struct Seeded {
        pub state: AppState,
        pub ada: user::Model,
        /// The agent of Ada that most of it is of.
        pub agent: agent::Model,
        /// Another agent of Ada.
        pub second: agent::Model,
        pub grace: user::Model,
        pub graces: agent::Model,
        /// The models of the four roles, in the order of the roles: of
        /// Gemini, Grok, GPT and Claude.
        pub team: [provider_model::Model; 4],
    }

    /// A proposal to open a position in `direction` at the market, made in
    /// `cycle` by the Strategist model and reviewed by the Risk Reviewer
    /// model of `models`: from a price of 100, with its stop-loss 2 away
    /// and its take-profit 4 away. Nothing is known of what became of it: a
    /// test says that, and stores it.
    pub fn proposed(
        cycle: &decision::Model,
        (strategist, reviewer): (&provider_model::Model, &provider_model::Model),
        direction: Direction,
        (market, timeframe, pair): (MarketType, Timeframe, &str),
    ) -> entry_proposal::ActiveModel {
        let (stop_loss, take_profit) = match direction {
            Direction::Long => ("98", "104"),
            Direction::Short => ("102", "96"),
        };
        entry_proposal::ActiveModel {
            user_id: Set(cycle.user_id),
            agent_id: Set(cycle.agent_id),
            decision_id: Set(cycle.id),
            mode: Set(cycle.mode),
            market_type: Set(market),
            timeframe: Set(timeframe),
            pair: Set(pair.to_owned()),
            direction: Set(direction),
            entry_type: Set(EntryType::Market),
            strategist_model_id: Set(strategist.id),
            risk_reviewer_model_id: Set(reviewer.id),
            decided_at: Set(cycle.candle_close_at),
            decision_price: Set(decimal("100")),
            volatility: Set(None),
            proposed_entry: Set(None),
            proposed_stop_loss: Set(decimal(stop_loss)),
            proposed_take_profit: Set(decimal(take_profit)),
            placed_entry: Set(None),
            placed_stop_loss: Set(None),
            placed_take_profit: Set(None),
            trade_id: Set(None),
            fill_price: Set(None),
            filled_at: Set(None),
            cause: Set(None),
            stop_loss_refused: Set(None),
            settled_at: Set(None),
            first_reached: Set(None),
            ambiguous: Set(None),
            moved_in_favor: Set(None),
            hypothetical_result: Set(None),
            interval: Set(None),
            rule_version: Set(None),
            measured_at: Set(None),
            created_at: Set(cycle.candle_close_at),
            ..Default::default()
        }
    }

    /// `proposal` opened no position for `cause`, and is judged: the price
    /// reached `reached` first in its follow-up window, after it had gone
    /// `moved` in the proposed direction, and the proposal would have come
    /// to `result`.
    pub fn judged(
        mut proposal: entry_proposal::ActiveModel,
        cause: Cause,
        reached: Reached,
        (moved, result): (&str, &str),
    ) -> entry_proposal::ActiveModel {
        let at = proposal.decided_at.clone().unwrap();
        proposal.cause = Set(Some(cause));
        proposal.settled_at = Set(Some(at));
        proposal.first_reached = Set(Some(reached));
        proposal.ambiguous = Set(Some(false));
        proposal.moved_in_favor = Set(Some(decimal(moved)));
        proposal.hypothetical_result = Set(Some(decimal(result)));
        proposal.interval = Set(Some("1m".to_owned()));
        proposal.rule_version = Set(Some(1));
        proposal.measured_at = Set(Some(at + TimeDelta::hours(12)));
        proposal
    }

    /// Writes the records of cycles as a test tells them.
    pub struct Book<'a> {
        pub db: &'a DatabaseConnection,
        /// A prompt version, which every stance names.
        pub version: i64,
    }

    impl Book<'_> {
        /// A cycle of `agent` in `mode` that decided `hour` hours after
        /// [`now`], and how it ended.
        pub async fn cycle(
            &self,
            agent: &agent::Model,
            mode: Mode,
            hour: i64,
            status: Status,
            action: Option<Action>,
        ) -> decision::Model {
            let close = now() + TimeDelta::hours(hour);
            decision::ActiveModel {
                user_id: Set(agent.user_id),
                agent_id: Set(agent.id),
                mode: Set(mode),
                candle_close_at: Set(close),
                status: Set(status),
                action: Set(action),
                final_decision: Set(Some(json!({ "reason": "none" }))),
                computed: Set(None),
                made: Set(None),
                risk_guard: Set(None),
                ai_cost: Set(None),
                started_at: Set(close),
                finished_at: Set(Some(close)),
                ..Default::default()
            }
            .insert(self.db)
            .await
            .unwrap()
        }

        /// The stance of `model` in `role` in `cycle`: what it said and how
        /// sure, and how that was scored.
        pub async fn stance(
            &self,
            cycle: &decision::Model,
            role: Role,
            model: &provider_model::Model,
            said: Option<(Stance, &str)>,
            outcome: Option<Outcome>,
            (market, timeframe, pair): (MarketType, Timeframe, &str),
        ) {
            experience_score::ActiveModel {
                user_id: Set(cycle.user_id),
                agent_id: Set(cycle.agent_id),
                decision_id: Set(cycle.id),
                role: Set(role),
                provider: Set(model.provider),
                provider_model_id: Set(model.id),
                prompt_version_id: Set(self.version),
                mode: Set(cycle.mode),
                market_type: Set(market),
                timeframe: Set(timeframe),
                pair: Set(pair.to_owned()),
                stance: Set(said.map(|(stance, _)| stance)),
                confidence: Set(said.map(|(_, confidence)| decimal(confidence))),
                outcome: Set(outcome),
                rule_version: Set(outcome.map(|_| 1)),
                scored_at: Set(outcome.map(|_| cycle.candle_close_at)),
                reference_price: Set(None),
                horizon_price: Set(None),
                min_move: Set(None),
                ..Default::default()
            }
            .insert(self.db)
            .await
            .unwrap();
        }

        /// The proposal of `cycle` to open a position in `direction`, which
        /// the Risk Reviewer rejected, and which of its take-profit and its
        /// stop-loss the price reached first afterwards (DXP-004). `models`
        /// are those of the Strategist and of the Risk Reviewer.
        async fn rejected(
            &self,
            cycle: &decision::Model,
            models: (&provider_model::Model, &provider_model::Model),
            direction: Direction,
            reached: Reached,
        ) {
            let came_to = match reached {
                Reached::TakeProfit => ("4", "3.8"),
                Reached::StopLoss => ("0.5", "-2.2"),
                Reached::Neither => ("1", "0.2"),
            };
            let proposal = proposed(cycle, models, direction, TRADED);
            judged(proposal, Cause::Rejected, reached, came_to)
                .insert(self.db)
                .await
                .unwrap();
        }

        /// A call to `model` for `role` in `cycle`: how it ended, how long
        /// it took and what it cost.
        async fn call(
            &self,
            cycle: &decision::Model,
            role: Role,
            model: &provider_model::Model,
            (purpose, outcome): (ai_call::Purpose, ai_call::Outcome),
            response_ms: i32,
            cost: Option<&str>,
        ) {
            ai_call::ActiveModel {
                user_id: Set(cycle.user_id),
                agent_id: Set(Some(cycle.agent_id)),
                decision_id: Set(Some(cycle.id)),
                purpose: Set(purpose),
                role: Set(Some(role)),
                provider: Set(model.provider),
                provider_model_id: Set(Some(model.id)),
                cost: Set(cost.map(decimal)),
                outcome: Set(outcome),
                called_at: Set(cycle.candle_close_at),
                response_ms: Set(response_ms),
                ..Default::default()
            }
            .insert(self.db)
            .await
            .unwrap();
        }
    }

    /// A service that holds this experience. Hours count from [`now`].
    ///
    /// Of Ada's first agent, on paper, with GPT as Strategist and Claude as
    /// Risk Reviewer:
    ///
    /// | Hour | Ended | Strategist | Its calls | Risk Reviewer |
    /// |---|---|---|---|---|
    /// | 0 | open long | bullish 0.8, correct | answered | bullish 0.6, correct |
    /// | 1 | hold | bullish 0.9, incorrect | invalid, answered | bearish 0.8, correct: rejected, would have lost |
    /// | 2 | hold | bullish 0.7, correct | timed out, answered | bearish 0.7, incorrect: rejected, would have won |
    /// | 3 | failed | no answer | failed, failed | not asked |
    /// | 4 | open short | bearish 0.7, not scored | answered | bearish 0.5, not scored |
    /// | 5 | hold | bearish 0.6, neither | answered | neutral 0.5, correct: rejected, neither |
    /// | 7 | close | bullish 0.5 on Futures 4H ETHUSDT, not scored | none kept | not asked |
    ///
    /// At hour 0 Gemini was Market Analyst: bullish 0.7, correct, and none of
    /// its calls is kept. At hour 6 the agent decided once with real funds.
    /// Ada's second agent decided at hours 8 and 9, the second time with
    /// Claude as Strategist. Grace's agent decided at hour 0, on SOLUSDT.
    pub async fn seeded() -> Seeded {
        let (state, _) = service().await;
        let ada = testing::account(&state.db, "ada", now()).await;
        let grace = testing::account(&state.db, "grace", now()).await;
        seeded_for(state, ada, grace).await
    }

    /// The same for `ada` and `grace`, whose accounts the service holds
    /// already.
    pub async fn seeded_for(state: AppState, ada: user::Model, grace: user::Model) -> Seeded {
        use ai_call::Outcome::{Failed, InvalidOutput, Succeeded, TimedOut};
        use ai_call::Purpose::{Decision, PostTradeReview};

        let db = &state.db;
        prompts::apply_builtin(db, now()).await.unwrap();
        let version = prompts::in_force(db, MarketType::Spot, Timeframe::H1)
            .await
            .unwrap()[0]
            .id;
        let team = catalog(db).await;
        let named = |name: &str| Submitted {
            name: name.to_owned(),
            ..form(&state, &team)
        };
        let mut agents = Vec::new();
        for (user, name) in [(&ada, "Scalper"), (&ada, "Second"), (&grace, "Hers")] {
            if agents.len() != 1 {
                keys(&state, user, &PROVIDERS).await;
            }
            let created = agents::create(&state, user, &named(name), now()).await;
            agents.push(created.unwrap());
        }
        let [agent, second, graces]: [agent::Model; 3] = agents.try_into().unwrap();
        let [gemini, _, gpt, claude] = &team;
        let book = Book { db, version };
        let (analyst, strategist, reviewer) =
            (Role::MarketAnalyst, Role::Strategist, Role::RiskReviewer);
        let (bullish, bearish, neutral) = (Stance::Bullish, Stance::Bearish, Stance::Neutral);
        let (correct, incorrect) = (Some(Outcome::Correct), Some(Outcome::Incorrect));
        let (paper, live) = (Mode::Paper, Mode::Live);
        let (done, hold) = (Status::Completed, Some(Action::Hold));
        let answered = (Decision, Succeeded);

        // Hour 0: a long position is opened.
        let cycle = book
            .cycle(&agent, paper, 0, done, Some(Action::OpenLong))
            .await;
        let said = Some((bullish, "0.7"));
        book.stance(&cycle, analyst, gemini, said, correct, TRADED)
            .await;
        let said = Some((bullish, "0.8"));
        book.stance(&cycle, strategist, gpt, said, correct, TRADED)
            .await;
        book.call(&cycle, strategist, gpt, answered, 1000, Some("0.01"))
            .await;
        // A call that is no part of a decision is none of these.
        let review = (PostTradeReview, Failed);
        book.call(&cycle, strategist, gpt, review, 99_999, Some("9"))
            .await;
        let said = Some((bullish, "0.6"));
        book.stance(&cycle, reviewer, claude, said, correct, TRADED)
            .await;
        book.call(&cycle, reviewer, claude, answered, 800, Some("0.005"))
            .await;

        // Hour 1: a rejection that would have lost.
        let cycle = book.cycle(&agent, paper, 1, done, hold).await;
        let said = Some((bullish, "0.9"));
        book.stance(&cycle, strategist, gpt, said, incorrect, TRADED)
            .await;
        let invalid = (Decision, InvalidOutput);
        book.call(&cycle, strategist, gpt, invalid, 500, Some("0.02"))
            .await;
        book.call(&cycle, strategist, gpt, answered, 3000, Some("0.03"))
            .await;
        let said = Some((bearish, "0.8"));
        book.stance(&cycle, reviewer, claude, said, correct, TRADED)
            .await;
        book.rejected(&cycle, (gpt, claude), Direction::Long, Reached::StopLoss)
            .await;
        book.call(&cycle, reviewer, claude, answered, 800, Some("0.005"))
            .await;

        // Hour 2: a rejection that would have won.
        let cycle = book.cycle(&agent, paper, 2, done, hold).await;
        let said = Some((bullish, "0.7"));
        book.stance(&cycle, strategist, gpt, said, correct, TRADED)
            .await;
        let timed_out = (Decision, TimedOut);
        book.call(&cycle, strategist, gpt, timed_out, 60_000, None)
            .await;
        book.call(&cycle, strategist, gpt, answered, 2000, Some("0.01"))
            .await;
        let said = Some((bearish, "0.7"));
        book.stance(&cycle, reviewer, claude, said, incorrect, TRADED)
            .await;
        book.rejected(&cycle, (gpt, claude), Direction::Long, Reached::TakeProfit)
            .await;
        book.call(&cycle, reviewer, claude, answered, 800, Some("0.005"))
            .await;

        // Hour 3: the Strategist gives no answer, and the cycle fails.
        let cycle = book.cycle(&agent, paper, 3, Status::Failed, None).await;
        book.stance(&cycle, strategist, gpt, None, None, TRADED)
            .await;
        for response_ms in [100, 200] {
            let failed = (Decision, Failed);
            book.call(&cycle, strategist, gpt, failed, response_ms, None)
                .await;
        }

        // Hour 4: a short position is opened. Nothing of it is scored yet.
        let cycle = book
            .cycle(&agent, paper, 4, done, Some(Action::OpenShort))
            .await;
        let said = Some((bearish, "0.7"));
        book.stance(&cycle, strategist, gpt, said, None, TRADED)
            .await;
        book.call(&cycle, strategist, gpt, answered, 1500, Some("0.04"))
            .await;
        let said = Some((bearish, "0.5"));
        book.stance(&cycle, reviewer, claude, said, None, TRADED)
            .await;
        book.call(&cycle, reviewer, claude, answered, 800, Some("0.005"))
            .await;

        // Hour 5: a rejection, after which the price did not move.
        let cycle = book.cycle(&agent, paper, 5, done, hold).await;
        let (said, neither) = (Some((bearish, "0.6")), Some(Outcome::Neutral));
        book.stance(&cycle, strategist, gpt, said, neither, TRADED)
            .await;
        book.call(&cycle, strategist, gpt, answered, 2500, Some("0.01"))
            .await;
        let said = Some((neutral, "0.5"));
        book.stance(&cycle, reviewer, claude, said, correct, TRADED)
            .await;
        book.rejected(&cycle, (gpt, claude), Direction::Short, Reached::Neither)
            .await;
        book.call(&cycle, reviewer, claude, answered, 800, Some("0.005"))
            .await;

        // Hour 6: with real funds.
        let cycle = book
            .cycle(&agent, live, 6, done, Some(Action::OpenLong))
            .await;
        let said = Some((bullish, "0.9"));
        book.stance(&cycle, strategist, gpt, said, correct, TRADED)
            .await;
        book.call(&cycle, strategist, gpt, answered, 4000, Some("0.5"))
            .await;

        // Hour 7: the agent had moved to another market, timeframe and
        // pair, and closed its position.
        let cycle = book
            .cycle(&agent, paper, 7, done, Some(Action::Close))
            .await;
        let elsewhere = (MarketType::Futures, Timeframe::H4, "ETHUSDT");
        let said = Some((bullish, "0.5"));
        book.stance(&cycle, strategist, gpt, said, None, elsewhere)
            .await;

        // Ada's second agent, the second time with Claude as Strategist.
        let cycle = book
            .cycle(&second, paper, 8, done, Some(Action::OpenLong))
            .await;
        let said = Some((bullish, "0.5"));
        book.stance(&cycle, strategist, gpt, said, correct, TRADED)
            .await;
        book.call(&cycle, strategist, gpt, answered, 700, Some("0.02"))
            .await;
        let cycle = book.cycle(&second, paper, 9, done, hold).await;
        let said = Some((bearish, "0.9"));
        book.stance(&cycle, strategist, claude, said, incorrect, TRADED)
            .await;

        // Grace's agent: none of it is Ada's.
        let cycle = book
            .cycle(&graces, paper, 0, done, Some(Action::OpenLong))
            .await;
        let hers = (MarketType::Spot, Timeframe::H1, "SOLUSDT");
        let said = Some((bullish, "0.9"));
        book.stance(&cycle, strategist, gpt, said, incorrect, hers)
            .await;
        book.call(&cycle, strategist, gpt, answered, 5000, Some("1"))
            .await;

        Seeded {
            state,
            ada,
            agent,
            second,
            grace,
            graces,
            team,
        }
    }

    fn rate(part: u64, of: u64) -> Rate {
        Rate { part, of }
    }

    /// The role and the provider of each line, in their order.
    fn of(lines: &[Line]) -> Vec<(Role, ProviderId)> {
        lines
            .iter()
            .map(|line| (line.role, line.subject.provider()))
            .collect()
    }

    /// DXP-003, DXP-004, DXP-006: what is measured of each model in each
    /// role, every rate with its sample.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_measures_each_model_in_each_role() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded().await;
        let db = &seeded.state.db;
        let [gemini, _, gpt, claude] = &seeded.team;
        let filter = Filter {
            agent: Some(seeded.agent.id),
            ..Filter::of(Mode::Paper)
        };
        let lines = report(db, seeded.ada.id, &filter, By::Model).await.unwrap();
        assert_eq!(lines.len(), 3, "{lines:?}");
        let of_model = |model: &provider_model::Model| Subject::Model(Box::new(model.clone()));

        // A model whose calls are no longer kept: its stances are, and
        // nothing is said of its calls.
        let none = rate(0, 0);
        let whole = Calibration {
            stated: decimal("0.7"),
            right: rate(1, 1),
        };
        assert_eq!(
            lines[0],
            Line {
                role: Role::MarketAnalyst,
                subject: of_model(gemini),
                decisions: 1,
                correct: rate(1, 1),
                calibration: Some(whole),
                agreement: rate(1, 1),
                failures: none,
                timeouts: none,
                median_response_ms: None,
                cost: Cost::default(),
                rejected_lost: none,
                rejected_won: none,
            }
        );

        let strategist = &lines[1];
        assert_eq!(
            (strategist.role, &strategist.subject),
            (Role::Strategist, &of_model(gpt))
        );
        // Seven cycles asked it: one of them got no answer.
        assert_eq!(strategist.decisions, 7);
        // Of the four that are scored, two are correct, one is incorrect
        // and one is neither.
        assert_eq!(strategist.correct, rate(2, 4));
        // Over the three that the price decided, it stated 0.8 on average
        // and was right in two.
        let calibration = strategist.calibration.unwrap();
        assert_eq!(calibration.stated, decimal("0.8"));
        assert_eq!(calibration.right, rate(2, 3));
        assert!(calibration.gap().unwrap() > decimal("0.13"));
        // The final decision went with it where it opened what it said:
        // hours 0 and 4, of the five cycles that opened a position or held.
        // To close is neither, and a failed cycle decided nothing.
        assert_eq!(strategist.agreement, rate(2, 5));
        // Nine calls of decisions: one invalid answer and two failures, and
        // one timeout. The call of a post-trade review is none of them.
        assert_eq!(strategist.failures, rate(3, 9));
        assert_eq!(strategist.timeouts, rate(1, 9));
        // 100, 200, 500, 1000, 1500, 2000, 2500, 3000, 60000.
        assert_eq!(strategist.median_response_ms, Some(1500));
        // COST-003: the three calls without a cost are left out, and told.
        assert_eq!(
            strategist.cost,
            Cost {
                known: Some(decimal("0.12")),
                unpriced_calls: 3,
                decisions: 6,
            }
        );
        assert_eq!(strategist.cost.per_decision(), Some(decimal("0.02")));
        assert_eq!(
            (strategist.rejected_lost, strategist.rejected_won),
            (none, none)
        );

        let reviewer = &lines[2];
        assert_eq!(
            (reviewer.role, &reviewer.subject),
            (Role::RiskReviewer, &of_model(claude))
        );
        assert_eq!(reviewer.decisions, 5);
        assert_eq!(reviewer.correct, rate(3, 4));
        let calibration = reviewer.calibration.unwrap();
        assert_eq!(calibration.stated, decimal("0.65"));
        assert_eq!(calibration.right, rate(3, 4));
        assert_eq!(calibration.gap(), Some(decimal("-0.1")));
        assert_eq!(reviewer.agreement, rate(3, 5));
        assert_eq!(
            (reviewer.failures, reviewer.timeouts),
            (rate(0, 5), rate(0, 5))
        );
        assert_eq!(reviewer.median_response_ms, Some(800));
        assert_eq!(reviewer.cost.per_decision(), Some(decimal("0.005")));
        assert_eq!(reviewer.cost.unpriced_calls, 0);
        // DXP-004: of the three rejections that are judged, one would have
        // reached its stop-loss first and lost, one its take-profit and
        // won, and one neither.
        assert_eq!(reviewer.rejected_lost, rate(1, 3));
        assert_eq!(reviewer.rejected_won, rate(1, 3));
    }

    /// DXP-005, DXP-008: a report is of one agent or of all, of Paper or of
    /// Live, and narrowed by role, market type, timeframe, pair and period.
    /// It holds nothing of another user (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_counts_what_its_filter_names() {
        use ProviderId::{Claude, Gemini, Gpt};
        use Role::{MarketAnalyst, RiskReviewer, Strategist};

        let _turn = testing::TURN.lock().await;
        let seeded = seeded().await;
        let db = &seeded.state.db;
        let ada = seeded.ada.id;
        let paper = Filter::of(Mode::Paper);
        let counted =
            async |user: i64, filter: Filter| report(db, user, &filter, By::Model).await.unwrap();
        // The decisions of the one line that a filter leaves.
        let strategist = async |filter: Filter| {
            let lines = counted(ada, filter).await;
            assert_eq!(of(&lines), [(Strategist, Gpt)], "{lines:?}");
            lines[0].clone()
        };

        // All of Ada's agents: a line for each role and model, in the order
        // of the roles and then of the providers.
        let all = counted(ada, paper.clone()).await;
        assert_eq!(
            of(&all),
            [
                (MarketAnalyst, Gemini),
                (Strategist, Claude),
                (Strategist, Gpt),
                (RiskReviewer, Claude),
            ]
        );
        assert_eq!((all[1].decisions, all[1].correct), (1, rate(0, 1)));
        // The second agent's cycle is counted with the first one's.
        let gpt = &all[2];
        assert_eq!((gpt.decisions, gpt.correct), (8, rate(3, 5)));
        assert_eq!(gpt.calibration.unwrap().stated, decimal("0.725"));
        assert_eq!(gpt.agreement, rate(3, 6));
        assert_eq!(gpt.failures, rate(3, 10));
        assert_eq!(gpt.median_response_ms, Some(1000));
        assert_eq!(gpt.cost.per_decision(), Some(decimal("0.02")));

        // One agent.
        let second = Filter {
            agent: Some(seeded.second.id),
            ..paper.clone()
        };
        let lines = counted(ada, second).await;
        assert_eq!(of(&lines), [(Strategist, Claude), (Strategist, Gpt)]);
        assert_eq!((lines[1].decisions, lines[1].failures), (1, rate(0, 1)));

        // DXP-008: Live apart from Paper.
        let live = strategist(Filter::of(Mode::Live)).await;
        assert_eq!((live.decisions, live.correct), (1, rate(1, 1)));
        assert_eq!(live.median_response_ms, Some(4000));
        assert_eq!(live.cost.known, Some(decimal("0.5")));

        // A role.
        let role = Filter {
            role: Some(RiskReviewer),
            ..paper.clone()
        };
        assert_eq!(of(&counted(ada, role).await), [(RiskReviewer, Claude)]);

        // A market type, a timeframe and a pair, as the cycle traded them:
        // the agent has gone back to Spot 1H BTCUSDT since.
        for filter in [
            Filter {
                market: Some(MarketType::Futures),
                ..paper.clone()
            },
            Filter {
                timeframe: Some(Timeframe::H4),
                ..paper.clone()
            },
            Filter {
                pair: Some("ETHUSDT".to_owned()),
                ..paper.clone()
            },
        ] {
            let line = strategist(filter.clone()).await;
            assert_eq!(
                (line.decisions, line.correct),
                (1, rate(0, 0)),
                "{filter:?}"
            );
            assert_eq!((line.failures, line.agreement), (rate(0, 0), rate(0, 0)));
        }
        let spot = Filter {
            agent: Some(seeded.agent.id),
            role: Some(Strategist),
            market: Some(MarketType::Spot),
            timeframe: Some(Timeframe::H1),
            pair: Some("BTCUSDT".to_owned()),
            ..paper.clone()
        };
        let line = strategist(spot).await;
        assert_eq!((line.decisions, line.failures), (6, rate(3, 9)));

        // A period: the cycles that decided from hour 3 on.
        let lately = Filter {
            agent: Some(seeded.agent.id),
            role: Some(Strategist),
            since: Some(now() + TimeDelta::hours(3)),
            ..paper.clone()
        };
        let line = strategist(lately).await;
        assert_eq!((line.decisions, line.correct), (4, rate(0, 1)));
        assert_eq!((line.failures, line.timeouts), (rate(2, 4), rate(0, 4)));
        assert_eq!(line.calibration, None);
        let never = Filter {
            since: Some(now() + TimeDelta::hours(10)),
            ..paper.clone()
        };
        assert!(counted(ada, never).await.is_empty());

        // ACC-004: Grace's experience is hers, and Ada's is not.
        let hers = counted(seeded.grace.id, paper.clone()).await;
        assert_eq!(of(&hers), [(Strategist, Gpt)]);
        assert_eq!((hers[0].decisions, hers[0].correct), (1, rate(0, 1)));
        assert_eq!(hers[0].median_response_ms, Some(5000));
        let not_hers = Filter {
            agent: Some(seeded.agent.id),
            ..paper
        };
        assert!(counted(seeded.grace.id, not_hers).await.is_empty());

        // The pairs that a user has experience of.
        assert_eq!(pairs(db, ada, None).await.unwrap(), ["BTCUSDT", "ETHUSDT"]);
        let of_second = pairs(db, ada, Some(seeded.second.id)).await.unwrap();
        assert_eq!(of_second, ["BTCUSDT"]);
        assert_eq!(pairs(db, seeded.grace.id, None).await.unwrap(), ["SOLUSDT"]);
        let of_adas = pairs(db, seeded.grace.id, Some(seeded.agent.id)).await;
        assert!(of_adas.unwrap().is_empty());
    }
}
