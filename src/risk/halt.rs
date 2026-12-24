//! The halt of new positions for the whole service (RSK-008, ADM-001).
//!
//! An Administrator halts and resumes. While new positions are halted, the
//! Risk Guard refuses every plan that opens one, for every agent of every
//! user. Nothing else changes: no position is closed, no agent changes its
//! state, and agents manage the positions they hold as before, which
//! includes closing them and moving their stop-loss.
//!
//! Every halt and every resume is a row of `halts` and an event of the
//! audit trail (ADM-003). The last row tells whether new positions are
//! halted now. A halt holds from the next check of the Risk Guard: a plan
//! that passed just before it is not called back.

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DbErr, EntityTrait, QueryOrder, Set, TransactionTrait,
};
use serde_json::json;

use crate::{
    AppState, audit,
    db::entity::{halt, user},
    prompts,
};

/// How long the reason of a halt may be, in characters.
pub const LONGEST_REASON: usize = 300;

/// Why nothing was halted or resumed. The text is for the Administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("New positions are halted already.")]
    AlreadyHalted,
    #[error("New positions are not halted.")]
    NotHalted,
    #[error("The reason is too long: {LONGEST_REASON} characters at most.")]
    TooLong,
    #[error(
        "The reason holds a character that cannot be seen, such as a control character. Type it \
         again without it."
    )]
    NotText,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("database: {0}")]
    Database(#[from] DbErr),
}

/// The halt in force: the row that halted new positions, while nothing has
/// resumed them since.
pub async fn current(db: &impl ConnectionTrait) -> Result<Option<halt::Model>, DbErr> {
    let last = halt::Entity::find()
        .order_by_desc(halt::Column::Id)
        .one(db)
        .await?;
    Ok(last.filter(|last| last.halted))
}

/// The reason as it is stored: on one line, without the white space around
/// it. None if nothing was given.
fn checked(reason: &str) -> Result<Option<String>, Refusal> {
    let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.contains(prompts::unseen) {
        return Err(Refusal::NotText);
    }
    if reason.chars().count() > LONGEST_REASON {
        return Err(Refusal::TooLong);
    }
    Ok(Some(reason).filter(|reason| !reason.is_empty()))
}

/// Adds a row to `halts`, after it has made sure that the last one is not
/// the same.
async fn change(
    state: &AppState,
    administrator: &user::Model,
    halted: bool,
    reason: Option<String>,
    now: DateTime<Utc>,
) -> Result<halt::Model, Error> {
    let transaction = state.db.begin().await?;
    // One change at a time: whoever comes second finds the first one's row.
    // Reading the table is not held up.
    transaction
        .execute_unprepared("LOCK TABLE halts IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    let in_force = current(&transaction).await?.is_some();
    match (in_force, halted) {
        (true, true) => return Err(Refusal::AlreadyHalted.into()),
        (false, false) => return Err(Refusal::NotHalted.into()),
        _ => {}
    }
    let row = halt::ActiveModel {
        halted: Set(halted),
        actor_user_id: Set(Some(administrator.id)),
        reason: Set(reason),
        changed_at: Set(now),
        ..Default::default()
    }
    .insert(&transaction)
    .await?;
    let action = if halted {
        "new_positions_halted"
    } else {
        "new_positions_resumed"
    };
    // What the reason says is in the row, not in the trail.
    let details = json!({ "halt": row.id });
    audit::record(
        &transaction,
        Some(administrator.id),
        action,
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(row)
}

/// Halts the opening of new positions for the whole service, by
/// `administrator` (RSK-008). `reason` is shown to every user, and may be
/// empty.
///
/// Open positions stay open, and agents go on managing them.
pub async fn halt(
    state: &AppState,
    administrator: &user::Model,
    reason: &str,
    now: DateTime<Utc>,
) -> Result<halt::Model, Error> {
    let reason = checked(reason)?;
    change(state, administrator, true, reason, now).await
}

/// Lets agents open new positions again, by `administrator` (ADM-001).
pub async fn resume(
    state: &AppState,
    administrator: &user::Model,
    now: DateTime<Utc>,
) -> Result<halt::Model, Error> {
    change(state, administrator, false, None, now).await
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{ColumnTrait, PaginatorTrait, QueryFilter};
    use tokio::task::JoinSet;

    use super::*;
    use crate::{
        agents::tests::service,
        db::{
            entity::{agent, audit_event, trade},
            testing,
        },
    };

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    fn later() -> DateTime<Utc> {
        now() + TimeDelta::hours(1)
    }

    fn refusal<T: std::fmt::Debug>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("not refused: {other:?}"),
        }
    }

    async fn audited(db: &impl ConnectionTrait) -> Vec<(String, Option<i64>, serde_json::Value)> {
        audit_event::Entity::find()
            .filter(audit_event::Column::Action.starts_with("new_positions_"))
            .order_by_asc(audit_event::Column::Id)
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| {
                (
                    event.action,
                    event.actor_user_id,
                    event.details.unwrap_or_default(),
                )
            })
            .collect()
    }

    /// The reason is one line of text that can be seen.
    #[test]
    fn a_reason_is_one_line_of_text() {
        assert_eq!(checked(""), Ok(None));
        assert_eq!(checked(" \r\n\t "), Ok(None));
        let reason = checked("  Binance is under\r\n  maintenance. ");
        assert_eq!(reason, Ok(Some("Binance is under maintenance.".to_owned())));
        assert_eq!(checked("Paused\u{202e}for now"), Err(Refusal::NotText));
        assert_eq!(checked("Paused\u{0}"), Err(Refusal::NotText));
        let longest = "é".repeat(LONGEST_REASON);
        assert_eq!(checked(&longest), Ok(Some(longest.clone())));
        assert_eq!(checked(&format!("{longest}é")), Err(Refusal::TooLong));
    }

    /// RSK-008, MNT-001: an Administrator is told in words why nothing was
    /// halted or resumed.
    #[test]
    fn a_refusal_says_why() {
        let said = |refusal: Refusal| refusal.to_string();
        assert_eq!(
            said(Refusal::AlreadyHalted),
            "New positions are halted already."
        );
        assert_eq!(said(Refusal::NotHalted), "New positions are not halted.");
        assert_eq!(
            said(Refusal::TooLong),
            "The reason is too long: 300 characters at most."
        );
        assert_eq!(
            said(Refusal::NotText),
            "The reason holds a character that cannot be seen, such as a control character. Type \
             it again without it."
        );
        // As the page shows it: the refusal itself, with nothing before it.
        let shown = Error::Refused(Refusal::NotHalted).to_string();
        assert_eq!(shown, said(Refusal::NotHalted));
    }

    /// RSK-008, ADM-001, ADM-003: an Administrator halts new positions and
    /// resumes them. Each is recorded, and neither is done twice.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_halts_and_resumes_new_positions() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        assert_eq!(current(db).await.unwrap(), None);
        // Nothing to resume yet.
        let refused = resume(&state, &admin, now()).await;
        assert_eq!(refusal(refused), Refusal::NotHalted);
        assert_eq!(halt::Entity::find().count(db).await.unwrap(), 0);

        let halted = halt(&state, &admin, " Binance is under\nmaintenance. ", now())
            .await
            .unwrap();
        assert!(halted.halted);
        assert_eq!(halted.actor_user_id, Some(admin.id));
        assert_eq!(
            halted.reason.as_deref(),
            Some("Binance is under maintenance.")
        );
        assert_eq!(halted.changed_at, now());
        assert_eq!(current(db).await.unwrap(), Some(halted.clone()));

        // Not twice, and not with a reason that is no text.
        let refused = halt(&state, &admin, "", later()).await;
        assert_eq!(refusal(refused), Refusal::AlreadyHalted);
        assert_eq!(current(db).await.unwrap(), Some(halted.clone()));

        let resumed = resume(&state, &admin, later()).await.unwrap();
        assert!(!resumed.halted);
        assert_eq!(resumed.actor_user_id, Some(admin.id));
        assert_eq!(resumed.reason, None);
        assert_eq!(resumed.changed_at, later());
        assert_eq!(current(db).await.unwrap(), None);
        let refused = resume(&state, &admin, later()).await;
        assert_eq!(refusal(refused), Refusal::NotHalted);
        let refused = halt(&state, &admin, "Paused\u{202e}", later()).await;
        assert_eq!(refusal(refused), Refusal::NotText);
        assert_eq!(current(db).await.unwrap(), None);

        // Both are in the audit trail, without what the reason says.
        let expected = [
            (
                "new_positions_halted".to_owned(),
                Some(admin.id),
                json!({ "halt": halted.id }),
            ),
            (
                "new_positions_resumed".to_owned(),
                Some(admin.id),
                json!({ "halt": resumed.id }),
            ),
        ];
        assert_eq!(audited(db).await, expected);
        // The halts before are kept: a halt without a reason is the third
        // row.
        let again = halt(&state, &admin, "", later()).await.unwrap();
        assert_eq!(again.reason, None);
        assert_eq!(halt::Entity::find().count(db).await.unwrap(), 3);
        assert_eq!(current(db).await.unwrap(), Some(again));
    }

    /// RSK-008: a halt closes no position and changes no agent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_halt_leaves_positions_and_agents_as_they_are() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let seed = testing::seed(db, "ada", now()).await;
        // The halt of the seed is resumed first.
        let admin = testing::account(db, "grace", now()).await;
        resume(&state, &admin, now()).await.unwrap();
        let agents = agent::Entity::find().all(db).await.unwrap();
        let trades = trade::Entity::find().all(db).await.unwrap();
        assert_eq!(trades[0].closed_at, None);

        halt(&state, &admin, "", later()).await.unwrap();
        assert_eq!(agent::Entity::find().all(db).await.unwrap(), agents);
        assert_eq!(trade::Entity::find().all(db).await.unwrap(), trades);
        assert_eq!(seed.trade.closed_at, None);
    }

    /// Two Administrators who halt at the same moment make one halt.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a PostgreSQL database"]
    async fn two_halts_at_once_make_one() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let mut admins = Vec::new();
        for name in ["grace", "edsger", "barbara", "tony"] {
            admins.push(testing::account(db, name, now()).await);
        }
        let mut tasks = JoinSet::new();
        for admin in admins {
            let state = state.clone();
            tasks.spawn(async move { halt(&state, &admin, "", now()).await });
        }
        let results = tasks.join_all().await;
        let halted = results.iter().filter(|result| result.is_ok()).count();
        assert_eq!(halted, 1);
        for result in results {
            if result.is_err() {
                assert_eq!(refusal(result), Refusal::AlreadyHalted);
            }
        }
        assert_eq!(halt::Entity::find().count(db).await.unwrap(), 1);
        assert_eq!(audited(db).await.len(), 1);
    }
}
