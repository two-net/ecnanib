//! The retention job (DB-005).
//!
//! Tables are not partitioned (DB-004), so the high-volume records are
//! removed by this job once they are older than their period in `[retention]`:
//!
//! - snapshots and provider outputs are removed. What a decision record needs
//!   for good is in `decisions` and `experience_scores`;
//! - AI calls are summarized into `ai_call_summaries` and then removed, so
//!   that lifetime cost stays exact (COST-004). A summary keeps the mode of
//!   the cycles that its calls belong to (COST-005).
//!
//! The job also removes what an account leaves behind: a session once it has
//! expired, and a deleted account, with everything it owns, once its own
//! period has passed (ACC-007).

use std::{collections::HashMap, num::NonZeroU32, time::Duration};

use chrono::{DateTime, NaiveTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, ExprTrait, FromQueryResult,
    IsolationLevel, QueryFilter, QuerySelect, QueryTrait, Set, TransactionTrait,
    prelude::{Decimal, Expr},
};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use super::entity::{
    agent::Mode, ai_call, ai_call_summary, ai_call_token, decision, provider_output, session,
    snapshot, user,
};
use crate::{
    AppState,
    config::RetentionSettings,
    health::Job,
    logging,
    provider::{ProviderId, Role},
};

/// How many rows one statement removes, so that no statement holds its locks
/// for long.
const BATCH: u64 = 5_000;

/// What one sweep removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub accounts: u64,
    pub sessions: u64,
    pub snapshots: u64,
    pub provider_outputs: u64,
    pub ai_calls: u64,
}

/// Sweeps at start-up and then at every interval, until `shutdown`.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    let settings = &state.settings.retention;
    let interval = Duration::from_secs(u64::from(settings.cleanup_interval_hours.get()) * 60 * 60);
    loop {
        let one_sweep = async {
            match sweep(&state.db, settings, Utc::now(), &shutdown).await {
                Ok(removed) => tracing::info!(
                    accounts = removed.accounts,
                    sessions = removed.sessions,
                    snapshots = removed.snapshots,
                    provider_outputs = removed.provider_outputs,
                    ai_calls = removed.ai_calls,
                    "retention sweep finished; expired records removed"
                ),
                // Nothing is lost: what this sweep left is still expired at
                // the next one.
                Err(error) => {
                    state.work.failed(Job::Retention, Utc::now());
                    tracing::warn!(%error, "retention sweep failed; retrying at the next");
                    return;
                }
            }
            state.work.done(Job::Retention, Utc::now());
        };
        // The entries of one sweep share an identifier (LOG-003).
        let id = logging::correlation_id();
        one_sweep
            .instrument(tracing::info_span!("retention_sweep", correlation_id = %id))
            .await;
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(interval) => {}
        }
    }
}

/// Removes what is older than its retention period at `now`. Stops early,
/// between two statements, once `shutdown` is requested.
pub async fn sweep(
    db: &DatabaseConnection,
    settings: &RetentionSettings,
    now: DateTime<Utc>,
    shutdown: &CancellationToken,
) -> Result<Removed, DbErr> {
    // First, so that nothing of a deleted account is summarized below. Only a
    // deleted account has the time that this filters by.
    let accounts = remove_older::<user::Entity>(
        db,
        user::Column::Id,
        user::Column::DeletedAt,
        cutoff(now, settings.deleted_accounts_days),
        shutdown,
    )
    .await?;
    let sessions = remove_older::<session::Entity>(
        db,
        session::Column::Id,
        session::Column::ExpiresAt,
        now,
        shutdown,
    )
    .await?;
    let snapshots = remove_older::<snapshot::Entity>(
        db,
        snapshot::Column::DecisionId,
        snapshot::Column::CreatedAt,
        cutoff(now, settings.snapshots_days),
        shutdown,
    )
    .await?;
    let provider_outputs = remove_older::<provider_output::Entity>(
        db,
        provider_output::Column::Id,
        provider_output::Column::CreatedAt,
        cutoff(now, settings.provider_outputs_days),
        shutdown,
    )
    .await?;
    let ai_calls =
        summarize_and_remove_ai_calls(db, cutoff(now, settings.ai_calls_days), shutdown).await?;
    Ok(Removed {
        accounts,
        sessions,
        snapshots,
        provider_outputs,
        ai_calls,
    })
}

/// A record made before this time is older than `days` at `now`.
fn cutoff(now: DateTime<Utc>, days: NonZeroU32) -> DateTime<Utc> {
    now - TimeDelta::days(days.get().into())
}

/// The first instant of the UTC day that `time` is in.
fn start_of_day(time: DateTime<Utc>) -> DateTime<Utc> {
    time.date_naive().and_time(NaiveTime::MIN).and_utc()
}

/// Removes the rows of `E` whose `time` is before `cutoff`, a batch at a time.
async fn remove_older<E: EntityTrait>(
    db: &DatabaseConnection,
    key: E::Column,
    time: E::Column,
    cutoff: DateTime<Utc>,
    shutdown: &CancellationToken,
) -> Result<u64, DbErr> {
    let mut removed = 0;
    while !shutdown.is_cancelled() {
        let batch = E::find()
            .select_only()
            .column(key)
            .filter(time.lt(cutoff))
            .limit(BATCH)
            .into_query();
        let deleted = E::delete_many()
            .filter(key.in_subquery(batch))
            .exec(db)
            .await?
            .rows_affected;
        removed += deleted;
        if deleted < BATCH {
            break;
        }
    }
    Ok(removed)
}

/// What the summary rows of one day are grouped by.
type SummaryKey = (
    i64,
    Option<i64>,
    ai_call::Purpose,
    Option<Role>,
    ProviderId,
    Option<i64>,
    Option<Mode>,
);

/// The AI calls of one day that share a [`SummaryKey`].
#[derive(FromQueryResult)]
struct CallGroup {
    user_id: i64,
    agent_id: Option<i64>,
    purpose: ai_call::Purpose,
    role: Option<Role>,
    provider: ProviderId,
    provider_model_id: Option<i64>,
    mode: Option<Mode>,
    calls: i64,
    priced_calls: i64,
    cost: Option<Decimal>,
}

/// The tokens that the AI calls of one day with the same [`SummaryKey`] used.
#[derive(FromQueryResult)]
struct TokenGroup {
    user_id: i64,
    agent_id: Option<i64>,
    purpose: ai_call::Purpose,
    role: Option<Role>,
    provider: ProviderId,
    provider_model_id: Option<i64>,
    mode: Option<Mode>,
    tokens: i64,
}

/// Summarizes and removes the AI calls made before `cutoff`, one UTC day at a
/// time, oldest first. Returns how many calls were removed.
///
/// A day is handled whole, once every call of it has expired, and in one
/// transaction: its summary is written exactly once, by the transaction that
/// removes its calls. A call is therefore kept for up to a day longer than
/// the retention period.
async fn summarize_and_remove_ai_calls(
    db: &DatabaseConnection,
    cutoff: DateTime<Utc>,
    shutdown: &CancellationToken,
) -> Result<u64, DbErr> {
    let expired_before = start_of_day(cutoff);
    let mut removed = 0;
    while !shutdown.is_cancelled() {
        let oldest: Option<Option<DateTime<Utc>>> = ai_call::Entity::find()
            .select_only()
            .column_as(ai_call::Column::CalledAt.min(), "oldest")
            .filter(ai_call::Column::CalledAt.lt(expired_before))
            .into_tuple()
            .one(db)
            .await?;
        let Some(oldest) = oldest.flatten() else {
            break;
        };
        let from = start_of_day(oldest);
        removed += summarize_and_remove_day(db, from, from + TimeDelta::days(1)).await?;
    }
    Ok(removed)
}

/// Handles the AI calls made from `from` until `until`, which is one UTC day.
async fn summarize_and_remove_day(
    db: &DatabaseConnection,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let in_day = || {
        ai_call::Column::CalledAt
            .gte(from)
            .and(ai_call::Column::CalledAt.lt(until))
    };
    let key_columns = [
        ai_call::Column::UserId,
        ai_call::Column::AgentId,
        ai_call::Column::Purpose,
        ai_call::Column::Role,
        ai_call::Column::Provider,
        ai_call::Column::ProviderModelId,
    ];

    // One snapshot for the whole transaction: the calls that are removed are
    // exactly the calls that were summarized.
    let transaction = db
        .begin_with_config(Some(IsolationLevel::RepeatableRead), None)
        .await?;

    // The mode of a call is that of the cycle that it belongs to (COST-005).
    let mode = || Expr::col((decision::Entity, decision::Column::Mode));
    let mut calls = ai_call::Entity::find()
        .select_only()
        .left_join(decision::Entity)
        .filter(in_day());
    let mut tokens = ai_call::Entity::find()
        .select_only()
        .inner_join(ai_call_token::Entity)
        .left_join(decision::Entity)
        .filter(in_day());
    for column in key_columns {
        let qualified = || Expr::col((ai_call::Entity, column));
        calls = calls.column(column).group_by(qualified());
        tokens = tokens.column(column).group_by(qualified());
    }
    let calls = calls.column_as(mode(), "mode").group_by(mode());
    let tokens = tokens.column_as(mode(), "mode").group_by(mode());
    let calls: Vec<CallGroup> = calls
        .column_as(ai_call::Column::Id.count(), "calls")
        // Counting a column counts the rows in which it is not null.
        .column_as(ai_call::Column::Cost.count(), "priced_calls")
        .column_as(ai_call::Column::Cost.sum(), "cost")
        .into_model()
        .all(&transaction)
        .await?;
    let tokens: Vec<TokenGroup> = tokens
        // PostgreSQL adds whole numbers up to a `numeric`.
        .column_as(
            ai_call_token::Column::Tokens.sum().cast_as("bigint"),
            "tokens",
        )
        .into_model()
        .all(&transaction)
        .await?;
    let mut tokens: HashMap<SummaryKey, i64> = tokens
        .into_iter()
        .map(|group| {
            let key = (
                group.user_id,
                group.agent_id,
                group.purpose,
                group.role,
                group.provider,
                group.provider_model_id,
                group.mode,
            );
            (key, group.tokens)
        })
        .collect();

    let day = from.date_naive();
    let summaries: Vec<ai_call_summary::ActiveModel> = calls
        .into_iter()
        .map(|group| {
            let key = (
                group.user_id,
                group.agent_id,
                group.purpose,
                group.role,
                group.provider,
                group.provider_model_id,
                group.mode,
            );
            ai_call_summary::ActiveModel {
                user_id: Set(group.user_id),
                agent_id: Set(group.agent_id),
                day: Set(day),
                purpose: Set(group.purpose),
                role: Set(group.role),
                provider: Set(group.provider),
                provider_model_id: Set(group.provider_model_id),
                mode: Set(group.mode),
                calls: Set(group.calls),
                unpriced_calls: Set(group.calls - group.priced_calls),
                tokens: Set(tokens.remove(&key).unwrap_or(0)),
                cost: Set(group.cost),
                ..Default::default()
            }
        })
        .collect();
    let summarized = summaries.len();
    ai_call_summary::Entity::insert_many(summaries)
        .exec(&transaction)
        .await?;

    // The token rows of a call go with it.
    let removed = ai_call::Entity::delete_many()
        .filter(in_day())
        .exec(&transaction)
        .await?
        .rows_affected;
    transaction.commit().await?;
    tracing::info!(%day, calls = removed, summaries = summarized, "AI calls summarized and removed");
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use sea_orm::{ActiveModelTrait, PaginatorTrait, QueryOrder};
    use serde_json::json;

    use super::*;
    use crate::{
        db::{
            entity::decision,
            testing::{self, Seed, decimal},
        },
        testutil,
    };

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// A decision of the seed's agent, with a snapshot made at `snapshot_at`.
    async fn decision_with_snapshot(
        db: &DatabaseConnection,
        seed: &Seed,
        snapshot_at: DateTime<Utc>,
    ) -> decision::Model {
        let decision = decision::ActiveModel {
            id: sea_orm::NotSet,
            candle_close_at: Set(snapshot_at),
            ..seed.decision.clone().into()
        }
        .insert(db)
        .await
        .unwrap();
        snapshot::ActiveModel {
            decision_id: Set(decision.id),
            user_id: Set(seed.user.id),
            content: Set(json!({})),
            created_at: Set(snapshot_at),
        }
        .insert(db)
        .await
        .unwrap();
        decision
    }

    async fn output_at(db: &DatabaseConnection, seed: &Seed, created_at: DateTime<Utc>) {
        provider_output::ActiveModel {
            id: sea_orm::NotSet,
            created_at: Set(created_at),
            ..seed.provider_output.clone().into()
        }
        .insert(db)
        .await
        .unwrap();
    }

    /// An AI call of the seed's agent, with its token counts by type.
    async fn call_at(
        db: &DatabaseConnection,
        seed: &Seed,
        called_at: DateTime<Utc>,
        role: Role,
        cost: Option<&str>,
        tokens: &[(&str, i64)],
    ) {
        let call = ai_call::ActiveModel {
            id: sea_orm::NotSet,
            called_at: Set(called_at),
            role: Set(Some(role)),
            cost: Set(cost.map(decimal)),
            ..seed.ai_call.clone().into()
        }
        .insert(db)
        .await
        .unwrap();
        for (token_type, count) in tokens {
            ai_call_token::ActiveModel {
                ai_call_id: Set(call.id),
                token_type: Set((*token_type).to_owned()),
                user_id: Set(seed.user.id),
                tokens: Set(*count),
                unit_price: Set(cost.map(|_| decimal("1.25"))),
            }
            .insert(db)
            .await
            .unwrap();
        }
    }

    /// DB-005. Needs the database of `config.toml`: `cargo test -- --ignored`
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_sweep_removes_what_has_expired_and_summarizes_ai_calls() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        // 30 days for snapshots, 90 for provider outputs and 365 for AI calls.
        let settings = testutil::settings().retention;
        let running = CancellationToken::new();
        let day =
            |year, month, day, hour| Utc.with_ymd_and_hms(year, month, day, hour, 0, 0).unwrap();

        // Everything in the seed is as new as can be, and stays.
        let seed = testing::seed(&db, "ada", now()).await;

        let expired = decision_with_snapshot(&db, &seed, now() - TimeDelta::days(31)).await;
        let kept = decision_with_snapshot(&db, &seed, now() - TimeDelta::days(29)).await;
        output_at(&db, &seed, now() - TimeDelta::days(91)).await;
        output_at(&db, &seed, now() - TimeDelta::days(89)).await;

        // A day long past: two priced calls of one role and an unpriced call
        // of another.
        let long_ago = [
            (
                8,
                Role::Strategist,
                Some("0.0123"),
                vec![("input", 1_000), ("output", 200)],
            ),
            (20, Role::Strategist, Some("0.0077"), vec![("input", 500)]),
            (21, Role::RiskReviewer, None, vec![("input", 300)]),
        ];
        for (hour, role, cost, tokens) in long_ago {
            call_at(&db, &seed, day(2025, 11, 17, hour), role, cost, &tokens).await;
        }
        // The same day: a call of a cycle that ran in Live mode, and one that
        // belongs to no cycle. The seed's own cycle ran on paper.
        let live = decision::ActiveModel {
            id: sea_orm::NotSet,
            mode: Set(Mode::Live),
            candle_close_at: Set(day(2025, 11, 17, 22)),
            ..seed.decision.clone().into()
        }
        .insert(&db)
        .await
        .unwrap();
        for (cycle, cost) in [(Some(live.id), "0.03"), (None, "0.004")] {
            let call = ai_call::ActiveModel {
                id: sea_orm::NotSet,
                decision_id: Set(cycle),
                called_at: Set(day(2025, 11, 17, 22)),
                role: Set(Some(Role::MarketAnalyst)),
                cost: Set(Some(decimal(cost))),
                ..seed.ai_call.clone().into()
            }
            .insert(&db)
            .await
            .unwrap();
            ai_call_token::ActiveModel {
                ai_call_id: Set(call.id),
                token_type: Set("input".to_owned()),
                user_id: Set(seed.user.id),
                tokens: Set(40),
                unit_price: Set(Some(decimal("1.25"))),
            }
            .insert(&db)
            .await
            .unwrap();
        }
        // The last day that has expired as a whole.
        call_at(
            &db,
            &seed,
            day(2025, 12, 21, 23),
            Role::Strategist,
            Some("0.01"),
            &[],
        )
        .await;
        // Older than 365 days by twelve hours, but its day has not yet
        // expired as a whole.
        call_at(
            &db,
            &seed,
            day(2025, 12, 22, 0),
            Role::Strategist,
            Some("0.5"),
            &[("input", 10)],
        )
        .await;

        // A sweep that is told to stop removes nothing.
        let stopped = CancellationToken::new();
        stopped.cancel();
        assert_eq!(
            sweep(&db, &settings, now(), &stopped).await.unwrap(),
            Removed::default()
        );

        let removed = sweep(&db, &settings, now(), &running).await.unwrap();
        assert_eq!(
            removed,
            Removed {
                snapshots: 1,
                provider_outputs: 1,
                ai_calls: 6,
                ..Removed::default()
            }
        );

        let snapshots: Vec<i64> = snapshot::Entity::find()
            .order_by_asc(snapshot::Column::DecisionId)
            .all(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|snapshot| snapshot.decision_id)
            .collect();
        assert_eq!(snapshots, [seed.decision.id, kept.id]);
        // The decision record itself outlives its snapshot.
        assert!(
            decision::Entity::find_by_id(expired.id)
                .one(&db)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(provider_output::Entity::find().count(&db).await.unwrap(), 2);
        assert_eq!(ai_call::Entity::find().count(&db).await.unwrap(), 2);
        // The token rows of the removed calls went with them.
        assert_eq!(ai_call_token::Entity::find().count(&db).await.unwrap(), 2);
        // The cycle of a call that went stays: it is the decision record.
        assert!(
            decision::Entity::find_by_id(live.id)
                .one(&db)
                .await
                .unwrap()
                .is_some()
        );

        let summaries = || async {
            ai_call_summary::Entity::find()
                .filter(ai_call_summary::Column::Id.ne(seed.ai_call_summary.id))
                .order_by_asc(ai_call_summary::Column::Day)
                .order_by_desc(ai_call_summary::Column::Role)
                .order_by_asc(ai_call_summary::Column::Mode)
                .all(&db)
                .await
                .unwrap()
                .into_iter()
                .map(|summary| {
                    assert_eq!(summary.user_id, seed.user.id);
                    assert_eq!(summary.agent_id, Some(seed.agent.id));
                    assert_eq!(summary.purpose, ai_call::Purpose::Decision);
                    assert_eq!(summary.provider, ProviderId::Gpt);
                    assert_eq!(summary.provider_model_id, Some(seed.provider_model.id));
                    (
                        summary.day.to_string(),
                        summary.role,
                        summary.mode,
                        summary.calls,
                        summary.unpriced_calls,
                        summary.tokens,
                        summary.cost,
                    )
                })
                .collect::<Vec<_>>()
        };
        let expected = [
            (
                "2025-11-17".to_owned(),
                Some(Role::Strategist),
                Some(Mode::Paper),
                2,
                0,
                1_700,
                // 0.0123 + 0.0077, exactly.
                Some(decimal("0.02")),
            ),
            // An unknown cost stays unknown: it is not counted as zero.
            (
                "2025-11-17".to_owned(),
                Some(Role::RiskReviewer),
                Some(Mode::Paper),
                1,
                1,
                300,
                None,
            ),
            // COST-005: what was spent in Live mode stays apart from what
            // was spent on paper, and from what belongs to no cycle.
            (
                "2025-11-17".to_owned(),
                Some(Role::MarketAnalyst),
                Some(Mode::Live),
                1,
                0,
                40,
                Some(decimal("0.03")),
            ),
            (
                "2025-11-17".to_owned(),
                Some(Role::MarketAnalyst),
                None,
                1,
                0,
                40,
                Some(decimal("0.004")),
            ),
            (
                "2025-12-21".to_owned(),
                Some(Role::Strategist),
                Some(Mode::Paper),
                1,
                0,
                0,
                Some(decimal("0.01")),
            ),
        ];
        assert_eq!(summaries().await, expected);

        // Nothing is left to remove, and no day is summarized twice.
        assert_eq!(
            sweep(&db, &settings, now(), &running).await.unwrap(),
            Removed::default()
        );
        assert_eq!(summaries().await, expected);
    }

    #[test]
    fn a_record_expires_when_it_is_older_than_its_period() {
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 9, 30, 0).unwrap();
        let days = NonZeroU32::new(30).unwrap();
        assert_eq!(
            cutoff(now, days),
            Utc.with_ymd_and_hms(2026, 11, 22, 9, 30, 0).unwrap()
        );
    }

    /// AI calls are summarized by UTC day, so a day is handled only once all
    /// of it has expired.
    #[test]
    fn a_day_starts_at_midnight_utc() {
        let midnight = Utc.with_ymd_and_hms(2026, 12, 22, 0, 0, 0).unwrap();
        assert_eq!(start_of_day(midnight), midnight);
        assert_eq!(
            start_of_day(Utc.with_ymd_and_hms(2026, 12, 22, 23, 59, 59).unwrap()),
            midnight
        );
    }
}
