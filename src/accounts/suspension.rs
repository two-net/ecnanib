//! What an Administrator does with the accounts of others (ADM-001 to
//! ADM-003): view them, suspend one and reactivate it.
//!
//! **A suspended account** is one that nobody signs in to. From the moment it
//! is suspended:
//!
//! - Its sessions have ended, and a sign-in or a password reset is refused.
//!   The refusal comes after the right password or recovery code, with the
//!   reason of the suspension if one was given: who does not hold the
//!   account learns nothing about it.
//! - None of its agents runs. The service pauses those that run, and starts
//!   and resumes none, the resume after a daily loss limit included.
//! - No post-trade review is asked for with its keys.
//!
//! What it owns stays as it is. A position stays open under its protective
//! orders, and the service goes on following it and keeping its stop-loss in
//! place, as for any paused agent.
//!
//! **Reactivating** the account lets its holder sign in again. Its agents
//! stay paused until the holder resumes them.
//!
//! **What an Administrator does not do** (ADM-002). The agents of a
//! suspended account are paused by the service, with nobody as the actor,
//! as when a key goes: no setting of an agent changes, no order is sent and
//! no position is closed. [`list`] reads of an account what its line shows:
//! nothing of a credential, and of its agents how many there are.
//!
//! Only the account of a User is suspended. An Administrator is one by the
//! configuration file (ACC-006): whoever operates the service takes the
//! address off the list first. So nobody suspends their own account.
//!
//! Both actions are written to the audit trail with the Administrator as
//! their actor (ADM-003). The reason is on the account, not in the trail.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait,
    sea_query::{LikeExpr, LockType},
};
use serde_json::json;

use super::LONGEST_EMAIL;
use crate::{
    AppState, agents, audit,
    db::entity::{
        Owned,
        agent::{self, State},
        session, user,
    },
    prompts,
};

/// How long the reason of a suspension may be, in characters.
pub const LONGEST_REASON: usize = 300;

/// Why no account was suspended or reactivated. The text is for the
/// Administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("There is no such account.")]
    NoAccount,
    #[error(
        "The account of an Administrator is not suspended. Whoever operates the service takes \
         its address off the list of Administrators first."
    )]
    Administrator,
    #[error("The account is suspended already.")]
    AlreadySuspended,
    #[error("The account is not suspended.")]
    NotSuspended,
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

/// What suspending an account came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suspended {
    /// The account as it is now.
    pub account: user::Model,
    /// How many of its agents ran, and were paused by the service.
    pub agents_paused: u64,
}

/// What an Administrator is shown of an account (ADM-001): who it is, since
/// when, the state it is in, and how many agents it has.
///
/// It holds nothing of the account's password, of its recovery code or of a
/// credential, and of its agents the two counts alone (ADM-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: i64,
    pub email: String,
    pub role: user::Role,
    pub created_at: DateTime<Utc>,
    /// Until when the account accepts no attempt (SEC-004).
    pub locked_until: Option<DateTime<Utc>>,
    pub suspended_at: Option<DateTime<Utc>>,
    pub suspension_reason: Option<String>,
    /// The agents of the account that are not archived.
    pub agents: u64,
    /// Those among them that run.
    pub running: u64,
}

/// How many accounts there are, and how many of them are suspended. A
/// deleted account is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub accounts: u64,
    pub suspended: u64,
}

/// The reason as it is stored: on one line, without the white space around
/// it. None if nothing was given.
///
/// The rule of the reason of a halt (`risk::halt`): the holder of the
/// account reads this one as every user reads that one.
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

/// Holds the account `user_id` until the transaction ends, and returns it as
/// it is now. A deleted account is none (ACC-007).
///
/// Whatever changes an agent or a credential of the account holds it first,
/// and so does what signs in to it, and so does this: they wait for each
/// other, and what comes after a suspension finds the account suspended.
///
/// The hold is the one of an update that changes no key. What only refers to
/// the account, as a notification that is written for it, does not wait for
/// it: such a writer may hold an agent that the suspension waits for, and
/// the two would wait for each other.
async fn hold(db: &impl ConnectionTrait, user_id: i64) -> Result<user::Model, Error> {
    let account = user::Entity::find_by_id(user_id)
        .filter(user::Column::DeletedAt.is_null())
        .lock(LockType::NoKeyUpdate)
        .one(db)
        .await?;
    account.ok_or_else(|| Refusal::NoAccount.into())
}

/// Ends every session of the account.
async fn end_sessions(db: &impl ConnectionTrait, user_id: i64) -> Result<(), DbErr> {
    session::Entity::delete_many()
        .filter(session::Entity::OWNER.eq(user_id))
        .exec(db)
        .await?;
    Ok(())
}

/// Suspends the account `user_id`, by `administrator` (ADM-001). `reason` is
/// shown to the holder of the account at sign-in, and may be empty.
///
/// At once, and together: the account's sessions end, and the service pauses
/// its running agents. Nothing else of it changes.
pub async fn suspend(
    state: &AppState,
    administrator: &user::Model,
    user_id: i64,
    reason: &str,
    now: DateTime<Utc>,
) -> Result<Suspended, Error> {
    let reason = checked(reason)?;
    let transaction = state.db.begin().await?;
    let account = hold(&transaction, user_id).await?;
    if account.role == user::Role::Administrator {
        return Err(Refusal::Administrator.into());
    }
    if account.suspended_at.is_some() {
        return Err(Refusal::AlreadySuspended.into());
    }

    let mut changed: user::ActiveModel = account.into();
    changed.suspended_at = Set(Some(now));
    changed.suspension_reason = Set(reason);
    changed.updated_at = Set(now);
    let account = changed.update(&transaction).await?;
    end_sessions(&transaction, user_id).await?;
    // Each pause is a change of state that the service made, recorded as one
    // (AGT-004, ADM-002).
    let agents_paused = agents::pause_for_suspension(&transaction, user_id, now).await?;

    // What the reason says is on the account, not in the trail.
    let details = json!({ "user": user_id, "agents_paused": agents_paused });
    audit::record(
        &transaction,
        Some(administrator.id),
        "account_suspended",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(Suspended {
        account,
        agents_paused,
    })
}

/// Reactivates the suspended account `user_id`, by `administrator`
/// (ADM-001), and returns it as it is then.
///
/// Its holder signs in again. Its agents stay as they are: resuming them is
/// the holder's to do.
pub async fn reactivate(
    state: &AppState,
    administrator: &user::Model,
    user_id: i64,
    now: DateTime<Utc>,
) -> Result<user::Model, Error> {
    let transaction = state.db.begin().await?;
    let account = hold(&transaction, user_id).await?;
    if account.suspended_at.is_none() {
        return Err(Refusal::NotSuspended.into());
    }

    let mut changed: user::ActiveModel = account.into();
    changed.suspended_at = Set(None);
    changed.suspension_reason = Set(None);
    changed.updated_at = Set(now);
    let account = changed.update(&transaction).await?;
    // A sign-in that was under way when the account was suspended may have
    // left a session behind. It was good for nothing, and is not now.
    end_sessions(&transaction, user_id).await?;

    let details = json!({ "user": user_id });
    audit::record(
        &transaction,
        Some(administrator.id),
        "account_reactivated",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(account)
}

/// The accounts that are suspended now.
pub async fn suspended(db: &impl ConnectionTrait) -> Result<HashSet<i64>, DbErr> {
    let ids: Vec<i64> = user::Entity::find()
        .select_only()
        .column(user::Column::Id)
        .filter(user::Column::SuspendedAt.is_not_null())
        .into_tuple()
        .all(db)
        .await?;
    Ok(ids.into_iter().collect())
}

/// How many accounts there are, and how many are suspended.
pub async fn counts(db: &impl ConnectionTrait) -> Result<Counts, DbErr> {
    let existing = || user::Entity::find().filter(user::Column::DeletedAt.is_null());
    let accounts = existing().count(db).await?;
    let suspended = existing()
        .filter(user::Column::SuspendedAt.is_not_null())
        .count(db)
        .await?;
    Ok(Counts {
        accounts,
        suspended,
    })
}

/// A pattern that matches the addresses which hold `part`, wherever in
/// them. `part` stands for itself: `%` and `_` in it match only themselves.
fn holding(part: &str) -> LikeExpr {
    let mut pattern = String::with_capacity(part.len() + 2);
    pattern.push('%');
    for character in part.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    LikeExpr::new(pattern).escape('\\')
}

/// The accounts, the newest first and at most `limit`: those registered
/// before the account `before`, or the latest. With `only_suspended`, the
/// suspended ones among them. With an `address` that is not empty, those
/// whose address holds it.
///
/// A deleted account is not among them: it has no address, and nobody signs
/// in to it (ACC-007).
pub async fn list(
    db: &impl ConnectionTrait,
    only_suspended: bool,
    address: &str,
    before: Option<i64>,
    limit: u64,
) -> Result<Vec<Listed>, DbErr> {
    // An address is stored trimmed and in lower case.
    let address = address.trim().to_lowercase();
    if address.len() > LONGEST_EMAIL {
        // No address is that long.
        return Ok(Vec::new());
    }

    // The columns that a line shows, and no others (ADM-002).
    let mut accounts = user::Entity::find()
        .select_only()
        .column(user::Column::Id)
        .column(user::Column::Email)
        .column(user::Column::Role)
        .column(user::Column::CreatedAt)
        .column(user::Column::LockedUntil)
        .column(user::Column::SuspendedAt)
        .column(user::Column::SuspensionReason)
        .filter(user::Column::DeletedAt.is_null())
        .order_by_desc(user::Column::Id)
        .limit(limit);
    if only_suspended {
        accounts = accounts.filter(user::Column::SuspendedAt.is_not_null());
    }
    if !address.is_empty() {
        accounts = accounts.filter(user::Column::Email.like(holding(&address)));
    }
    if let Some(before) = before {
        accounts = accounts.filter(user::Column::Id.lt(before));
    }
    type Row = (
        i64,
        String,
        user::Role,
        DateTime<Utc>,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
        Option<String>,
    );
    let rows: Vec<Row> = accounts.into_tuple().all(db).await?;

    // How many agents each has, by state.
    let ids = rows.iter().map(|row| row.0);
    let counted: Vec<(i64, State, i64)> = agent::Entity::find()
        .select_only()
        .column(agent::Column::UserId)
        .column(agent::Column::State)
        .column_as(agent::Column::Id.count(), "agents")
        .filter(agent::Entity::OWNER.is_in(ids))
        .filter(agent::Column::ArchivedAt.is_null())
        .group_by(agent::Column::UserId)
        .group_by(agent::Column::State)
        .into_tuple()
        .all(db)
        .await?;
    let mut agents: HashMap<i64, (u64, u64)> = HashMap::new();
    for (user_id, state, count) in counted {
        let count = u64::try_from(count).unwrap_or_default();
        let (all, running) = agents.entry(user_id).or_default();
        *all += count;
        if state == State::Running {
            *running += count;
        }
    }

    let listed = rows.into_iter().map(|row| {
        let (id, email, role, created_at, locked_until, suspended_at, suspension_reason) = row;
        let (agents, running) = agents.get(&id).copied().unwrap_or_default();
        Listed {
            id,
            email,
            role,
            created_at,
            locked_until,
            suspended_at,
            suspension_reason,
            agents,
            running,
        }
    });
    Ok(listed.collect())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{DatabaseConnection, prelude::Expr};
    use serde_json::Value;

    use super::*;
    use crate::{
        accounts,
        agents::{
            Action,
            tests::{Ready, closed_trade, open_trade, ready, service, set_state},
        },
        db::{
            entity::{audit_event, credential, notification, order, trade},
            testing,
        },
        notifications,
        scheduler::Timeframe,
    };

    const PASSWORD: &str = "correct horse battery";

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// So many hours after [`now`].
    fn at(hours: i64) -> DateTime<Utc> {
        now() + TimeDelta::hours(hours)
    }

    fn refusal<T: std::fmt::Debug>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn account_refusal<T>(result: Result<T, accounts::Error>) -> accounts::Refusal {
        match result {
            Err(accounts::Error::Refused(refusal)) => refusal,
            Err(error) => panic!("failed: {error}"),
            Ok(_) => panic!("was not refused"),
        }
    }

    async fn reload(db: &DatabaseConnection, id: i64) -> user::Model {
        let user = user::Entity::find_by_id(id).one(db).await.unwrap();
        user.expect("the account exists")
    }

    async fn agent_now(db: &DatabaseConnection, agent: &agent::Model) -> agent::Model {
        let found = agent::Entity::find_by_id(agent.id).one(db).await.unwrap();
        found.expect("the agent exists")
    }

    /// What the audit trail holds, oldest first: the action, its actor and
    /// its details.
    async fn audited(db: &DatabaseConnection) -> Vec<(String, Option<i64>, Value)> {
        let events = audit_event::Entity::find()
            .order_by_asc(audit_event::Column::Id)
            .all(db)
            .await
            .unwrap();
        let told = |event: audit_event::Model| {
            (
                event.action,
                event.actor_user_id,
                event.details.unwrap_or_default(),
            )
        };
        events.into_iter().map(told).collect()
    }

    /// The reason is one line of text that can be seen, as that of a halt.
    #[test]
    fn a_reason_is_one_line_of_text() {
        assert_eq!(checked(""), Ok(None));
        assert_eq!(checked(" \r\n\t "), Ok(None));
        let reason = checked("  Payment is\r\n  overdue. ");
        assert_eq!(reason, Ok(Some("Payment is overdue.".to_owned())));
        assert_eq!(checked("Overdue\u{202e}for now"), Err(Refusal::NotText));
        assert_eq!(checked("Overdue\u{0}"), Err(Refusal::NotText));
        let longest = "é".repeat(LONGEST_REASON);
        assert_eq!(checked(&longest), Ok(Some(longest.clone())));
        assert_eq!(checked(&format!("{longest}é")), Err(Refusal::TooLong));
    }

    /// What is searched for stands for itself.
    #[test]
    fn a_searched_address_matches_only_itself() {
        let pattern = |part| format!("{:?}", holding(part));
        assert_eq!(
            pattern("ada"),
            format!("{:?}", LikeExpr::new("%ada%").escape('\\'))
        );
        let escaped = LikeExpr::new(r"%a\_d\%a\\%").escape('\\');
        assert_eq!(pattern(r"a_d%a\"), format!("{escaped:?}"));
    }

    /// ADM-001, ADM-003: an Administrator suspends an account and
    /// reactivates it. Nobody signs in to it in between, and only its holder
    /// learns why.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_suspends_an_account_and_reactivates_it() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let (ada, recovery_code) =
            accounts::register(&state, "ada@example.com", PASSWORD, "", true, now())
                .await
                .unwrap();
        let other = accounts::sign_in(&state, "ada@example.com", PASSWORD, now())
            .await
            .unwrap();
        let id = ada.user.id;
        let signed_in = async |token: &accounts::Secret, at| {
            let user = accounts::signed_in(&state, token.expose(), at).await;
            user.unwrap().is_some()
        };
        assert!(signed_in(&ada.token, now()).await);

        // Nothing to reactivate yet, and no reason that is no text.
        let refused = reactivate(&state, &admin, id, now()).await;
        assert_eq!(refusal(refused), Refusal::NotSuspended);
        let refused = suspend(&state, &admin, id, "Overdue\u{202e}", now()).await;
        assert_eq!(refusal(refused), Refusal::NotText);
        assert_eq!(reload(db, id).await, ada.user);
        assert!(signed_in(&ada.token, now()).await);

        let events = audited(db).await.len();
        let suspended = suspend(&state, &admin, id, " Payment is\noverdue. ", at(1))
            .await
            .unwrap();
        assert_eq!(suspended.agents_paused, 0);
        let account = &suspended.account;
        assert_eq!(account.suspended_at, Some(at(1)));
        assert_eq!(
            account.suspension_reason.as_deref(),
            Some("Payment is overdue.")
        );
        assert_eq!(account.updated_at, at(1));
        assert_eq!(&reload(db, id).await, account);
        // Nothing else of the account changed.
        let unchanged = user::Model {
            suspended_at: None,
            suspension_reason: None,
            updated_at: now(),
            ..account.clone()
        };
        assert_eq!(unchanged, ada.user);
        // ADM-003: by the Administrator, without the address or the reason.
        let by_the_administrator = (
            "account_suspended".to_owned(),
            Some(admin.id),
            json!({ "user": id, "agents_paused": 0 }),
        );
        assert_eq!(audited(db).await[events..], [by_the_administrator]);

        // Every session has ended.
        assert!(!signed_in(&ada.token, at(1)).await);
        assert!(!signed_in(&other.token, at(1)).await);
        assert_eq!(session::Entity::find().count(db).await.unwrap(), 0);
        // Not twice.
        let refused = suspend(&state, &admin, id, "", at(2)).await;
        assert_eq!(refusal(refused), Refusal::AlreadySuspended);
        assert_eq!(&reload(db, id).await, account);

        // The holder is told at sign-in, and why. Who does not know the
        // password is told what anybody is.
        let events = audited(db).await.len();
        let refused = accounts::sign_in(&state, "ADA@example.com", PASSWORD, at(2)).await;
        let told = accounts::Refusal::Suspended(Some("Payment is overdue.".to_owned()));
        assert_eq!(account_refusal(refused), told);
        assert_eq!(
            told.to_string(),
            "This account is suspended. Reason: Payment is overdue."
        );
        let refused = accounts::sign_in(&state, "ada@example.com", "wrong horse", at(2)).await;
        assert_eq!(account_refusal(refused), accounts::Refusal::SignIn);
        // Nor does the recovery code open it, and it is not used up.
        let new_password = "another correct horse";
        let code = recovery_code.expose();
        let refused = accounts::recover(&state, "ada@example.com", code, new_password, at(2));
        assert_eq!(account_refusal(refused.await), told);
        let wrong = "0000-0000-0000-0000-0000-0000-0000-0000";
        let refused = accounts::recover(&state, "ada@example.com", wrong, new_password, at(2));
        let refused = account_refusal(refused.await);
        assert_eq!(refused, accounts::Refusal::RecoveryCode);
        assert_eq!(session::Entity::find().count(db).await.unwrap(), 0);
        let kept = reload(db, id).await;
        assert_eq!(kept.password_hash, account.password_hash);
        assert_eq!(kept.recovery_code_hash, account.recovery_code_hash);
        // Each attempt is on record, by the account itself.
        let suspended_account = json!({ "cause": "suspended" });
        let attempts = [
            (
                "sign_in_refused".to_owned(),
                Some(id),
                suspended_account.clone(),
            ),
            ("sign_in_failed".to_owned(), Some(id), Value::Null),
            (
                "password_reset_refused".to_owned(),
                Some(id),
                suspended_account,
            ),
            ("recovery_code_refused".to_owned(), Some(id), Value::Null),
        ];
        assert_eq!(audited(db).await[events..], attempts);

        // Reactivated, it is as it was, and its holder signs in.
        let events = audited(db).await.len();
        let reactivated = reactivate(&state, &admin, id, at(3)).await.unwrap();
        assert_eq!(reactivated.suspended_at, None);
        assert_eq!(reactivated.suspension_reason, None);
        assert_eq!(reactivated.updated_at, at(3));
        let by_the_administrator = (
            "account_reactivated".to_owned(),
            Some(admin.id),
            json!({ "user": id }),
        );
        assert_eq!(audited(db).await[events..], [by_the_administrator]);
        // A session of before the suspension stays ended.
        assert!(!signed_in(&ada.token, at(3)).await);
        let again = accounts::sign_in(&state, "ada@example.com", PASSWORD, at(3))
            .await
            .unwrap();
        assert!(signed_in(&again.token, at(3)).await);
        let refused = reactivate(&state, &admin, id, at(3)).await;
        assert_eq!(refusal(refused), Refusal::NotSuspended);

        // Without a reason, the holder is told that much.
        suspend(&state, &admin, id, "  ", at(4)).await.unwrap();
        assert_eq!(reload(db, id).await.suspension_reason, None);
        let refused = accounts::sign_in(&state, "ada@example.com", PASSWORD, at(4)).await;
        let told = account_refusal(refused);
        assert_eq!(told, accounts::Refusal::Suspended(None));
        assert_eq!(told.to_string(), "This account is suspended.");
    }

    /// ADM-001: the account of an Administrator is not suspended, so nobody
    /// suspends their own. Nor is an account that does not exist, or one
    /// that was deleted.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn only_the_account_of_a_user_is_suspended() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let mut promoted: user::ActiveModel = admin.into();
        promoted.role = Set(user::Role::Administrator);
        let admin = promoted.update(db).await.unwrap();
        let other = testing::account(db, "linus", now()).await;
        let mut promoted: user::ActiveModel = other.into();
        promoted.role = Set(user::Role::Administrator);
        let other = promoted.update(db).await.unwrap();
        let (ada, _) = accounts::register(&state, "ada@example.com", PASSWORD, "", true, now())
            .await
            .unwrap();

        for administrator in [&admin, &other] {
            let refused = suspend(&state, &admin, administrator.id, "", now()).await;
            assert_eq!(refusal(refused), Refusal::Administrator);
            assert_eq!(&reload(db, administrator.id).await, administrator);
        }
        let refused = suspend(&state, &admin, ada.user.id + 100, "", now()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        let refused = reactivate(&state, &admin, ada.user.id + 100, now()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);

        // A deleted account is none, whether it was suspended or not.
        accounts::delete(&state, &ada.user, PASSWORD, now())
            .await
            .unwrap();
        let refused = suspend(&state, &admin, ada.user.id, "", now()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        let refused = reactivate(&state, &admin, ada.user.id, now()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        let suspensions = audited(db).await;
        let suspensions = suspensions
            .iter()
            .filter(|(action, ..)| action.starts_with("account_suspended"));
        assert_eq!(suspensions.count(), 0);
    }

    /// ADM-002: the agents of a suspended account are paused by the service.
    /// The Administrator is the actor of the suspension and of nothing that
    /// becomes of an agent: no setting, no order and no position changes,
    /// and nothing is sent to the exchange.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_service_pauses_the_agents_of_a_suspended_account() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let Ready { user, agent, .. } = ready(&state).await;
        agents::act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        let position = open_trade(db, &agent).await;
        // Another user's agent runs on.
        let seeded = testing::seed(db, "linus", now()).await;
        set_state(db, &seeded.agent, State::Running).await;
        let others = agent_now(db, &seeded.agent).await;
        let running = agent_now(db, &agent).await;
        let credentials = credential::Entity::find().all(db).await.unwrap();
        let orders = order::Entity::find().all(db).await.unwrap();
        let trades = trade::Entity::find().all(db).await.unwrap();
        let asked = fakes.exchange.asked();

        let events = audited(db).await.len();
        let suspended = suspend(&state, &admin, user.id, "Under review", at(1))
            .await
            .unwrap();
        assert_eq!(suspended.agents_paused, 1);

        // Paused, and nothing else of it is different.
        let paused = agent_now(db, &agent).await;
        let expected = agent::Model {
            state: State::Paused,
            updated_at: at(1),
            ..running.clone()
        };
        assert_eq!(paused, expected);
        assert_eq!(agent_now(db, &seeded.agent).await, others);
        // AGT-004, ADM-003: the pause is the service's, and the suspension
        // the Administrator's.
        let by_the_service = (
            "agent_paused".to_owned(),
            None,
            json!({ "user": user.id, "agent": agent.id, "cause": "account_suspended" }),
        );
        let by_the_administrator = (
            "account_suspended".to_owned(),
            Some(admin.id),
            json!({ "user": user.id, "agents_paused": 1 }),
        );
        let recorded = [by_the_service, by_the_administrator];
        assert_eq!(audited(db).await[events..], recorded);
        // NTF-001: its owner finds it when the account is active again.
        let told = notification::Entity::owned_by(user.id)
            .all(db)
            .await
            .unwrap();
        let told: Vec<_> = told
            .iter()
            .map(|told| (told.agent_id, told.event, told.message.as_str()))
            .collect();
        let message = "Scalper is paused: your account was suspended. It runs again when you \
                       resume it.";
        let paused_event = notification::Event::AgentPaused;
        assert_eq!(told, [(Some(agent.id), paused_event, message)]);

        // No credential, no order and no position was touched, and Binance
        // was asked nothing.
        assert_eq!(
            credential::Entity::find().all(db).await.unwrap(),
            credentials
        );
        assert_eq!(order::Entity::find().all(db).await.unwrap(), orders);
        assert_eq!(trade::Entity::find().all(db).await.unwrap(), trades);
        assert!(trades.contains(&position));
        assert_eq!(fakes.exchange.asked(), asked);

        // Reactivated, the agent stays paused until its owner resumes it.
        reactivate(&state, &admin, user.id, at(2)).await.unwrap();
        assert_eq!(agent_now(db, &agent).await, expected);
        let user = reload(db, user.id).await;
        agents::act(&state, &user, agent.id, Action::Resume, at(3))
            .await
            .unwrap();
        assert_eq!(agent_now(db, &agent).await.state, State::Running);
    }

    /// ADM-001: nothing starts or resumes an agent of a suspended account:
    /// not a request that was under way, and not the service when the day
    /// of a daily loss limit has passed.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn nothing_of_a_suspended_account_runs() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let Ready { user, agent, .. } = ready(&state).await;
        agents::act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        // The agent loses 8% of its capital, and is paused until midnight
        // UTC by its daily loss limit of 6%.
        closed_trade(db, &agent, at(1), "-80").await;
        let held = agents::hold_to_loss_limits(&state, Timeframe::H1, at(1)).await;
        assert_eq!(held, 1);
        let midnight = at(12);
        assert_eq!(agent_now(db, &agent).await.paused_until, Some(midnight));

        // It did not run, so the suspension pauses nothing.
        let suspended = suspend(&state, &admin, user.id, "", at(2)).await.unwrap();
        assert_eq!(suspended.agents_paused, 0);
        let events = audited(db).await.len();
        let resumed = agents::resume_after_daily_loss(&state, None, midnight).await;
        assert_eq!(resumed, 0);
        let waiting = agent_now(db, &agent).await;
        assert_eq!(waiting.state, State::Paused);
        assert_eq!(waiting.paused_until, Some(midnight));
        // A request of the user that was under way finds no account.
        let refused = agents::act(&state, &user, agent.id, Action::Resume, midnight).await;
        assert!(
            matches!(
                refused,
                Err(agents::Error::Refused(agents::Refusal::NoAccount))
            ),
            "{refused:?}"
        );
        // A stopped agent is not started either.
        agents::act(&state, &user, agent.id, Action::Stop, midnight)
            .await
            .unwrap();
        let refused = agents::act(&state, &user, agent.id, Action::Start, midnight).await;
        assert!(
            matches!(
                refused,
                Err(agents::Error::Refused(agents::Refusal::NoAccount))
            ),
            "{refused:?}"
        );
        set_state(db, &agent_now(db, &agent).await, State::Paused).await;
        assert_eq!(audited(db).await.len(), events + 1);

        // Once the account is active, the service resumes the agent at the
        // next close, as it would have.
        reactivate(&state, &admin, user.id, midnight).await.unwrap();
        let close = midnight + TimeDelta::hours(1);
        let resumed = agents::resume_after_daily_loss(&state, None, close).await;
        assert_eq!(resumed, 1);
        let running = agent_now(db, &agent).await;
        assert_eq!(
            (running.state, running.paused_until),
            (State::Running, None)
        );
    }

    /// ADM-001, ADM-002: the accounts as an Administrator is shown them, a
    /// page at a time: all of them or the suspended ones, or those of an
    /// address. With each, how many agents it has and nothing else of them.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_accounts_are_listed_newest_first() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        assert_eq!(list(db, false, "", None, 10).await.unwrap(), []);
        let empty = Counts {
            accounts: 0,
            suspended: 0,
        };
        assert_eq!(counts(db).await.unwrap(), empty);

        let admin = testing::account(db, "grace", now()).await;
        let Ready { user, agent, .. } = ready(&state).await;
        let seeded = testing::seed(db, "ada_lovelace", at(1)).await;
        let gone = testing::account(db, "gone", at(2)).await;
        let mut deleted: user::ActiveModel = gone.into();
        deleted.email = Set("deleted-9".to_owned());
        deleted.deleted_at = Set(Some(at(2)));
        deleted.update(db).await.unwrap();
        // Ada has a running agent, an archived one and one at rest.
        agents::act(&state, &user, agent.id, Action::Start, now())
            .await
            .unwrap();
        for (name, archived) in [("Second", false), ("Third", true)] {
            let mut copy: agent::ActiveModel = agent.clone().into();
            copy.id = sea_orm::NotSet;
            copy.name = Set(name.to_owned());
            copy.state = Set(State::Stopped);
            copy.archived_at = Set(archived.then(now));
            copy.insert(db).await.unwrap();
        }
        suspend(&state, &admin, seeded.user.id, "Under review", at(3))
            .await
            .unwrap();

        let all = list(db, false, "", None, 10).await.unwrap();
        let line = |listed: &Listed| {
            (
                listed.email.clone(),
                listed.suspended_at,
                listed.agents,
                listed.running,
            )
        };
        let lines: Vec<_> = all.iter().map(line).collect();
        let expected = [
            ("ada_lovelace@example.com".to_owned(), Some(at(3)), 1, 0),
            ("ada@example.com".to_owned(), None, 2, 1),
            ("grace@example.com".to_owned(), None, 0, 0),
        ];
        assert_eq!(lines, expected);
        let first = &all[0];
        assert_eq!(first.id, seeded.user.id);
        assert_eq!(first.role, user::Role::User);
        assert_eq!(first.created_at, at(1));
        assert_eq!(first.suspension_reason.as_deref(), Some("Under review"));
        assert_eq!(first.locked_until, None);
        let both = Counts {
            accounts: 3,
            suspended: 1,
        };
        assert_eq!(counts(db).await.unwrap(), both);

        // A page at a time.
        let page = list(db, false, "", None, 2).await.unwrap();
        assert_eq!(page, all[..2]);
        let rest = list(db, false, "", Some(page[1].id), 2).await.unwrap();
        assert_eq!(rest, all[2..]);
        // The suspended ones.
        let suspended = list(db, true, "", None, 10).await.unwrap();
        assert_eq!(suspended, all[..1]);
        // By what the address holds, whatever its case. `_` and `%` stand
        // for themselves.
        let found = list(db, false, " ADA ", None, 10).await.unwrap();
        assert_eq!(found, all[..2]);
        let found = list(db, false, "a_l", None, 10).await.unwrap();
        assert_eq!(found, all[..1]);
        let found = list(db, true, "ada@", None, 10).await.unwrap();
        assert_eq!(found, []);
        for nothing in ["a_a@", "%", "deleted", &"a".repeat(LONGEST_EMAIL + 1)] {
            let found = list(db, false, nothing, None, 10).await.unwrap();
            assert_eq!(found, [], "{nothing}");
        }
    }

    /// ADM-001: a session of a suspended account signs nobody in, however
    /// it came to be, and does not outlast the suspension.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_session_of_a_suspended_account_signs_nobody_in() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let ada = testing::account(db, "ada", now()).await;
        let signed_in = async |token: &accounts::Secret, at| {
            let user = accounts::signed_in(&state, token.expose(), at).await;
            user.unwrap().map(|user| user.id)
        };
        suspend(&state, &admin, ada.id, "", at(1)).await.unwrap();

        // A session that is there all the same.
        let token = accounts::open_session(&state, db, ada.id, at(1))
            .await
            .unwrap();
        assert_eq!(signed_in(&token, at(1)).await, None);
        // Reactivating the account ends it.
        reactivate(&state, &admin, ada.id, at(2)).await.unwrap();
        assert_eq!(signed_in(&token, at(2)).await, None);
        let sessions = session::Entity::find()
            .filter(session::Entity::OWNER.eq(ada.id))
            .count(db)
            .await
            .unwrap();
        assert_eq!(sessions, 0);
        // One that is opened from then on is a sign-in.
        let token = accounts::open_session(&state, db, ada.id, at(2))
            .await
            .unwrap();
        assert_eq!(signed_in(&token, at(2)).await, Some(ada.id));
    }

    /// ADM-001: a sign-in and a password reset that read the account before
    /// it was suspended wait for the suspension, and are refused by it.
    /// Neither leaves a session, and the reset changes nothing.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn nothing_signs_in_at_the_moment_of_a_suspension() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let (ada, recovery_code) =
            accounts::register(&state, "ada@example.com", PASSWORD, "", true, now())
                .await
                .unwrap();
        let id = ada.user.id;
        let before = reload(db, id).await;
        let sessions = async || {
            let of_it = session::Entity::find().filter(session::Entity::OWNER.eq(id));
            of_it.count(db).await.unwrap()
        };

        for reset in [false, true] {
            let open = sessions().await;
            // A suspension that holds the account, and has not ended yet.
            let suspending = db.begin().await.unwrap();
            let mut account: user::ActiveModel = hold(&suspending, id).await.unwrap().into();
            account.suspended_at = Set(Some(at(1)));
            account.suspension_reason = Set(Some("Under review".to_owned()));
            account.update(&suspending).await.unwrap();

            // The account is read as it was, and the secret is right.
            let entering = {
                let state = state.clone();
                let code = recovery_code.expose().to_owned();
                tokio::spawn(async move {
                    let email = "ada@example.com";
                    if reset {
                        let new = "another correct horse";
                        let reset = accounts::recover(&state, email, &code, new, at(1));
                        reset.await.map(|_| ())
                    } else {
                        let signed = accounts::sign_in(&state, email, PASSWORD, at(1));
                        signed.await.map(|_| ())
                    }
                })
            };
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(!entering.is_finished(), "reset: {reset}");
            suspending.commit().await.unwrap();

            let refused = account_refusal(entering.await.unwrap());
            let reason = Some("Under review".to_owned());
            assert_eq!(refused, accounts::Refusal::Suspended(reason), "{reset}");
            assert_eq!(sessions().await, open, "reset: {reset}");
            let after = reload(db, id).await;
            assert_eq!(after.password_hash, before.password_hash);
            assert_eq!(after.recovery_code_hash, before.recovery_code_hash);
            reactivate(&state, &admin, id, at(2)).await.unwrap();
        }
        // What was refused is on record, and nothing that did not happen.
        let trail = audited(db).await;
        let actions: Vec<&str> = trail.iter().map(|(action, ..)| action.as_str()).collect();
        assert_eq!(
            actions,
            [
                "account_registered",
                "terms_accepted",
                "sign_in_refused",
                "account_reactivated",
                "password_reset_refused",
                "account_reactivated",
            ]
        );
    }

    /// A suspension does not wait for what only refers to the account. The
    /// service pauses an agent and then tells its user, without holding the
    /// account (`orders::reconcile`): a suspension that waited for the
    /// notification, while its writer waited for the agent, would end
    /// neither.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_suspension_waits_for_no_notification() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let admin = testing::account(db, "grace", now()).await;
        let Ready { user, agent, .. } = ready(&state).await;
        set_state(db, &agent, State::Running).await;

        // The agent first.
        let pausing = db.begin().await.unwrap();
        agent::Entity::update_many()
            .col_expr(agent::Column::State, Expr::value(State::Paused))
            .filter(agent::Column::Id.eq(agent.id))
            .exec(&pausing)
            .await
            .unwrap();
        // The suspension holds the account, and waits for the agent.
        let suspending = {
            let state = state.clone();
            let id = user.id;
            tokio::spawn(async move { suspend(&state, &admin, id, "", at(1)).await })
        };
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!suspending.is_finished());
        // Then the notification of the agent's user.
        let event = notification::Event::AgentPaused;
        let message = "Scalper is paused.".to_owned();
        let about = Some((agent.id, agent.mode));
        notifications::notify(&pausing, user.id, about, event, message, now())
            .await
            .unwrap();
        pausing.commit().await.unwrap();

        // The agent was paused already: the suspension pauses none.
        let suspended = suspending.await.unwrap().unwrap();
        assert_eq!(suspended.agents_paused, 0);
        assert!(reload(db, user.id).await.suspended_at.is_some());
        assert_eq!(agent_now(db, &agent).await.state, State::Paused);
    }
}
