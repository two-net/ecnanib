//! Accounts and access (ACC-001 to ACC-008).
//!
//! The rules of an account: registration, sign-in and sessions, the recovery
//! code, the lockout, the Administrator role and deletion. `web::account`
//! puts them on pages. Nothing here knows about a request.
//!
//! An account is registered only by somebody who accepts the terms of
//! service and has read the privacy notice, and when they did is kept
//! (LEG-004). `web::legal` serves the two documents.
//!
//! [`suspension`] holds what an Administrator does with the accounts of
//! others (ADM-001): nobody signs in to a suspended account. [`throttle`]
//! holds how often one client may send the forms that need no session
//! (SEC-004).
//!
//! The service sends no email, so nothing here depends on one:
//!
//! - A forgotten password is reset with the recovery code that the user was
//!   shown once (ACC-002).
//! - An address proves nothing about who registered it. An account takes the
//!   Administrator role only with the sign-up code of the configuration file
//!   (ACC-006).
//!
//! Of a secret that the service gives out, only a SHA-256 is stored: a
//! session token and a recovery code are random, so a fast hash protects
//! them. A password is not, and gets a slow one (`password`).
//!
//! Every function takes the time it happens at, so that a test decides it.

use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseTransaction, DbErr, EntityTrait,
    ExprTrait, QueryFilter, QuerySelect, Set, SqlErr, TransactionTrait, prelude::Expr,
    sea_query::LockType,
};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    AppState, agents, audit,
    config::{self, AdministratorSettings, Secret},
    db::entity::{Owned, credential, session, user},
};

pub mod password;
pub mod suspension;
pub mod throttle;

/// The longest address that is accepted.
pub const LONGEST_EMAIL: usize = 254;

/// Why a request of the user was not carried out. The text is for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// LEG-004: the box of the sign-up form is not ticked.
    #[error("Accept the terms of service and the privacy notice to create an account.")]
    TermsNotAccepted,
    #[error("Enter an email address.")]
    Email,
    #[error(
        "A password has {} to {} characters.",
        password::SHORTEST,
        password::LONGEST
    )]
    PasswordLength,
    /// The address has an account, or it is an Administrator's and the
    /// sign-up code is missing or wrong. The answer does not tell which.
    #[error("This address cannot be registered. If it is yours, sign in or reset your password.")]
    AddressUnavailable,
    #[error("The email address or the password is wrong.")]
    SignIn,
    #[error("The password is wrong.")]
    Password,
    #[error("The email address or the recovery code is wrong.")]
    RecoveryCode,
    #[error("The code is wrong, or this account's address is not an Administrator's.")]
    AdministratorCode,
    #[error("Too many failed attempts. Try again in {}.", minutes(*.0))]
    Locked(i64),
    /// The client has sent as many forms of a kind as it may within a
    /// window (SEC-004), whatever account they were for.
    #[error("Too many attempts from your network. Try again in {}.", minutes(*.0))]
    TooMany(i64),
    /// An Administrator has suspended the account (ADM-001), with this
    /// reason if one was given. Told only to who gave the account's
    /// password or its recovery code.
    #[error("This account is suspended.{}", reason(.0))]
    Suspended(Option<String>),
}

/// Why an account is suspended, as it follows the sentence that says so.
fn reason(reason: &Option<String>) -> String {
    match reason {
        Some(reason) => format!(" Reason: {reason}"),
        None => String::new(),
    }
}

fn minutes(count: i64) -> String {
    match count {
        1 => "1 minute".to_owned(),
        count => format!("{count} minutes"),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("database: {0}")]
    Database(#[from] DbErr),
    #[error("{0}")]
    Internal(String),
}

/// An account, and the token of the session that was opened for it. The
/// token goes into the browser's cookie and nowhere else.
pub struct SignedIn {
    pub user: user::Model,
    pub token: Secret,
}

/// Registers an account and signs it in (ACC-001). Also returns its recovery
/// code, which is shown once.
///
/// `accepted`: whoever registers accepts the terms of service and has read
/// the privacy notice. Without that nothing is registered, and nothing else
/// of the form is looked at. With it, the account keeps when it was said,
/// and so does the audit trail (LEG-004).
///
/// The account of an address in `administrators.emails` is registered only
/// with the sign-up code, and is an Administrator from the start (ACC-006).
pub async fn register(
    state: &AppState,
    email: &str,
    password: &str,
    sign_up_code: &str,
    accepted: bool,
    now: DateTime<Utc>,
) -> Result<(SignedIn, Secret), Error> {
    if !accepted {
        return Err(Refusal::TermsNotAccepted.into());
    }
    let email = normalize(email)?;
    password::check(password)?;
    let administrators = &state.settings.administrators;
    let role = if !administrators.lists(&email) {
        user::Role::User
    } else if is_sign_up_code(administrators, sign_up_code) {
        user::Role::Administrator
    } else {
        return Err(Refusal::AddressUnavailable.into());
    };
    if find_by_email(&state.db, &email).await?.is_some() {
        return Err(Refusal::AddressUnavailable.into());
    }

    let password_hash = password::hash(password).await?;
    let (recovery_code, recovery_code_hash) = new_recovery_code()?;
    let transaction = state.db.begin().await?;
    let inserted = user::ActiveModel {
        email: Set(email),
        password_hash: Set(password_hash),
        role: Set(role),
        theme: Set(user::Theme::System),
        motion: Set(user::Motion::System),
        times: Set(user::Times::Local),
        terms_accepted_at: Set(Some(now)),
        risk_acknowledged_at: Set(None),
        recovery_code_hash: Set(Some(recovery_code_hash)),
        failed_attempts: Set(0),
        locked_until: Set(None),
        suspended_at: Set(None),
        suspension_reason: Set(None),
        deleted_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&transaction)
    .await;
    let user = match inserted {
        Ok(user) => user,
        // Registered by another request since it was looked for.
        Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
            return Err(Refusal::AddressUnavailable.into());
        }
        Err(error) => return Err(error.into()),
    };
    let details = json!({ "role": role_name(role) });
    audit::record(
        &transaction,
        Some(user.id),
        "account_registered",
        Some(details),
        now,
    )
    .await?;
    // LEG-004: on record beside the account, and after it is gone.
    let details = json!({ "user": user.id });
    audit::record(
        &transaction,
        Some(user.id),
        "terms_accepted",
        Some(details),
        now,
    )
    .await?;
    let token = open_session(state, &transaction, user.id, now).await?;
    transaction.commit().await?;
    Ok((SignedIn { user, token }, recovery_code))
}

/// Signs in with an address and its password (ACC-002).
pub async fn sign_in(
    state: &AppState,
    email: &str,
    password: &str,
    now: DateTime<Utc>,
) -> Result<SignedIn, Error> {
    let found = match normalize(email) {
        Ok(email) => find_by_email(&state.db, &email).await?,
        Err(_) => None,
    };
    let Some(user) = found else {
        password::verify_nothing(password).await?;
        return Err(Refusal::SignIn.into());
    };
    check_password(
        state,
        &user,
        password,
        Refusal::SignIn,
        "sign_in_failed",
        now,
    )
    .await?;
    // Many may sign in to an account at the same time: none changes it.
    let wrong = Refusal::SignIn;
    let held = signing_in(state, &user, LockType::Share, wrong, "sign_in_refused", now);
    let (transaction, user) = held.await?;
    audit::record(&transaction, Some(user.id), "sign_in", None, now).await?;
    let token = open_session(state, &transaction, user.id, now).await?;
    transaction.commit().await?;
    Ok(SignedIn { user, token })
}

/// The account that the session `token` belongs to, while the session lasts.
pub async fn signed_in(
    state: &AppState,
    token: &str,
    now: DateTime<Utc>,
) -> Result<Option<user::Model>, DbErr> {
    let found = session::Entity::find()
        .filter(session::Column::TokenHash.eq(digest(token)))
        .filter(session::Column::ExpiresAt.gt(now))
        .find_also_related(user::Entity)
        .one(&state.db)
        .await?;
    // A session of a suspended account is no sign-in (ADM-001): suspending
    // ends them all, and this holds for one that was opened at that moment.
    Ok(found
        .and_then(|(_, user)| user)
        .filter(|user| user.deleted_at.is_none() && user.suspended_at.is_none()))
}

/// Ends the session `token` of `user` (ACC-002).
pub async fn sign_out(
    state: &AppState,
    user: &user::Model,
    token: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    // Together: no session ends that the trail does not tell of (SEC-009).
    let transaction = state.db.begin().await?;
    session::Entity::delete_many()
        .filter(session::Entity::OWNER.eq(user.id))
        .filter(session::Column::TokenHash.eq(digest(token)))
        .exec(&transaction)
        .await?;
    audit::record(&transaction, Some(user.id), "sign_out", None, now).await?;
    transaction.commit().await?;
    Ok(())
}

/// Changes the password of `user`, who gives the current one (ACC-002).
/// Every other session of the account ends: `token` is the one that stays.
pub async fn change_password(
    state: &AppState,
    user: &user::Model,
    token: &str,
    current: &str,
    new: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    // Before the attempt is counted: a new password that is refused says
    // nothing about the current one.
    password::check(new)?;
    check_password(
        state,
        user,
        current,
        Refusal::Password,
        "password_refused",
        now,
    )
    .await?;

    let password_hash = password::hash(new).await?;
    let transaction = state.db.begin().await?;
    let mut account: user::ActiveModel = user.clone().into();
    account.password_hash = Set(password_hash);
    account.updated_at = Set(now);
    account.update(&transaction).await?;
    session::Entity::delete_many()
        .filter(session::Entity::OWNER.eq(user.id))
        .filter(session::Column::TokenHash.ne(digest(token)))
        .exec(&transaction)
        .await?;
    audit::record(&transaction, Some(user.id), "password_changed", None, now).await?;
    transaction.commit().await?;
    Ok(())
}

/// Resets a forgotten password with the account's recovery code (ACC-002).
///
/// The code is used up: the account gets a new one, which is returned. Every
/// session of the account ends, and a new one is opened.
pub async fn recover(
    state: &AppState,
    email: &str,
    recovery_code: &str,
    new_password: &str,
    now: DateTime<Utc>,
) -> Result<(SignedIn, Secret), Error> {
    password::check(new_password)?;
    let found = match normalize(email) {
        Ok(email) => find_by_email(&state.db, &email).await?,
        Err(_) => None,
    };
    let Some(user) = found else {
        return Err(Refusal::RecoveryCode.into());
    };
    locked(&user, now)?;
    let right = user.recovery_code_hash.as_ref() == Some(&recovery_code_digest(recovery_code));
    let wrong = Refusal::RecoveryCode;
    attempt(state, &user, right, wrong, "recovery_code_refused", now).await?;
    // A reset signs in. The code stays as it is, for when the account is
    // reactivated.
    let refused = "password_reset_refused";
    not_suspended(state, &user, refused, now).await?;

    let password_hash = password::hash(new_password).await?;
    let (recovery_code, recovery_code_hash) = new_recovery_code()?;
    // The account as it is by now: it may have been suspended since.
    let wrong = Refusal::RecoveryCode;
    let held = signing_in(state, &user, LockType::NoKeyUpdate, wrong, refused, now);
    let (transaction, user) = held.await?;
    let mut account: user::ActiveModel = user.into();
    account.password_hash = Set(password_hash);
    account.recovery_code_hash = Set(Some(recovery_code_hash));
    account.updated_at = Set(now);
    let user = account.update(&transaction).await?;
    session::Entity::delete_many()
        .filter(session::Entity::OWNER.eq(user.id))
        .exec(&transaction)
        .await?;
    audit::record(&transaction, Some(user.id), "password_reset", None, now).await?;
    let token = open_session(state, &transaction, user.id, now).await?;
    transaction.commit().await?;
    Ok((SignedIn { user, token }, recovery_code))
}

/// Replaces the recovery code of `user`, who gives the password. The new
/// code is returned, to be shown once. The old one no longer works.
pub async fn renew_recovery_code(
    state: &AppState,
    user: &user::Model,
    password: &str,
    now: DateTime<Utc>,
) -> Result<Secret, Error> {
    check_password(
        state,
        user,
        password,
        Refusal::Password,
        "password_refused",
        now,
    )
    .await?;
    let (recovery_code, recovery_code_hash) = new_recovery_code()?;
    let transaction = state.db.begin().await?;
    let mut account: user::ActiveModel = user.clone().into();
    account.recovery_code_hash = Set(Some(recovery_code_hash));
    account.updated_at = Set(now);
    account.update(&transaction).await?;
    audit::record(
        &transaction,
        Some(user.id),
        "recovery_code_renewed",
        None,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(recovery_code)
}

/// Whether the account `user` could take the Administrator role with the
/// sign-up code: its address is listed, and it does not hold the role yet.
pub fn may_claim_administrator(state: &AppState, user: &user::Model) -> bool {
    user.role == user::Role::User && state.settings.administrators.lists(&user.email)
}

/// Gives `user` the Administrator role (ACC-006): for an account that
/// existed before its address was listed in `administrators.emails`.
///
/// Being listed is not enough. Whoever registered the address must also
/// know the sign-up code, as at registration.
pub async fn claim_administrator(
    state: &AppState,
    user: &user::Model,
    sign_up_code: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let administrators = &state.settings.administrators;
    if !administrators.lists(&user.email) {
        return Err(Refusal::AdministratorCode.into());
    }
    if user.role == user::Role::Administrator {
        return Ok(());
    }
    locked(user, now)?;
    let right = is_sign_up_code(administrators, sign_up_code);
    let wrong = Refusal::AdministratorCode;
    attempt(state, user, right, wrong, "administrator_code_refused", now).await?;

    let transaction = state.db.begin().await?;
    let mut account: user::ActiveModel = user.clone().into();
    account.role = Set(user::Role::Administrator);
    account.updated_at = Set(now);
    account.update(&transaction).await?;
    audit::record(
        &transaction,
        Some(user.id),
        "administrator_claimed",
        None,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(())
}

/// Has the pages of `user` drawn in `theme` (THM-001), animated or not as
/// `motion` says (ANI-005), and their times shown in the user's local time
/// zone or in UTC (UI-003). The account keeps all three: every page of it is
/// so from then on, in whichever browser the user signs in (THM-003).
pub async fn set_display(
    state: &AppState,
    user: &user::Model,
    theme: user::Theme,
    motion: user::Motion,
    times: user::Times,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let mut account: user::ActiveModel = user.clone().into();
    account.theme = Set(theme);
    account.motion = Set(motion);
    account.times = Set(times);
    account.updated_at = Set(now);
    account.update(&state.db).await?;
    Ok(())
}

/// Deletes the account of `user`, who gives the password (ACC-007).
///
/// At once, and together: the account's agents are stopped, its stored
/// credentials and its sessions are destroyed, and the account loses its
/// address, its password and its recovery code, so that nobody signs in to
/// it again. What it still owns is removed by the retention job once
/// `retention.deleted_accounts_days` have passed.
pub async fn delete(
    state: &AppState,
    user: &user::Model,
    password: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    check_password(
        state,
        user,
        password,
        Refusal::Password,
        "password_refused",
        now,
    )
    .await?;

    let transaction = state.db.begin().await?;
    // Whatever stores something for the account holds it first, and so does
    // this: they wait for each other in one order, and what comes after
    // finds no account (ACC-007).
    user::Entity::find_by_id(user.id)
        .lock_exclusive()
        .one(&transaction)
        .await?;
    // Each stop is a change of state, recorded as one (AGT-004).
    let agents = agents::stop_for_deletion(&transaction, user.id, Some(user.id), now).await?;
    let credentials = credential::Entity::delete_many()
        .filter(credential::Entity::OWNER.eq(user.id))
        .exec(&transaction)
        .await?
        .rows_affected;
    session::Entity::delete_many()
        .filter(session::Entity::OWNER.eq(user.id))
        .exec(&transaction)
        .await?;

    let mut account: user::ActiveModel = user.clone().into();
    // No address has this shape, so no sign-in and no registration meets it.
    account.email = Set(format!("deleted-{}", user.id));
    // No password has this hash.
    account.password_hash = Set(String::new());
    account.recovery_code_hash = Set(None);
    account.role = Set(user::Role::User);
    account.failed_attempts = Set(0);
    account.locked_until = Set(None);
    account.deleted_at = Set(Some(now));
    account.updated_at = Set(now);
    account.update(&transaction).await?;

    let details = json!({ "agents_stopped": agents, "credentials_destroyed": credentials });
    audit::record(
        &transaction,
        Some(user.id),
        "account_deleted",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(())
}

/// Brings the Administrators in line with the configuration file, at
/// start-up (ACC-006).
///
/// An account whose address is no longer listed loses the role. No account
/// gains it here: that takes the sign-up code. An address that no
/// Administrator has registered yet is logged.
pub async fn apply_administrators(state: &AppState, now: DateTime<Utc>) -> Result<(), DbErr> {
    let listed = &state.settings.administrators.emails;
    let administrators = user::Entity::find()
        .filter(user::Column::Role.eq(user::Role::Administrator))
        .all(&state.db)
        .await?;
    for address in listed {
        if !administrators.iter().any(|user| &user.email == address) {
            tracing::info!(
                %address,
                "no account holds the Administrator role for this address yet; \
                 it takes the sign-up code, at sign-up or in the account's settings"
            );
        }
    }
    for user in administrators {
        if listed.contains(&user.email) {
            continue;
        }
        let id = user.id;
        let transaction = state.db.begin().await?;
        let mut account: user::ActiveModel = user.into();
        account.role = Set(user::Role::User);
        account.updated_at = Set(now);
        account.update(&transaction).await?;
        let details = json!({ "user": id, "role": role_name(user::Role::User) });
        audit::record(&transaction, None, "role_changed", Some(details), now).await?;
        transaction.commit().await?;
    }
    Ok(())
}

/// How long the browser keeps the cookie of a session.
pub fn session_lifetime(state: &AppState) -> TimeDelta {
    TimeDelta::days(state.settings.accounts.session_days.get().into())
}

/// Checks `password` against the account's. A wrong one is counted, answered
/// with `wrong` and audited as `failure`.
async fn check_password(
    state: &AppState,
    user: &user::Model,
    password: &str,
    wrong: Refusal,
    failure: &'static str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    // First: a locked account does not even look at the attempt.
    locked(user, now)?;
    let right = password::verify(password, &user.password_hash).await?;
    attempt(state, user, right, wrong, failure, now).await
}

/// Refuses what would sign in to an account that an Administrator has
/// suspended (ADM-001), and writes the attempt to the audit trail as
/// `refused`.
///
/// It comes after the password or the recovery code was found right: so
/// only the holder of the account learns that it is suspended, and why.
async fn not_suspended(
    state: &AppState,
    user: &user::Model,
    refused: &'static str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    if user.suspended_at.is_none() {
        return Ok(());
    }
    Err(suspended(state, user, refused, now).await?)
}

/// Records that the suspended account `user` was refused, as the event
/// `refused`, and returns the refusal.
async fn suspended(
    state: &AppState,
    user: &user::Model,
    refused: &'static str,
    now: DateTime<Utc>,
) -> Result<Error, Error> {
    let details = json!({ "cause": "suspended" });
    audit::record(&state.db, Some(user.id), refused, Some(details), now).await?;
    Ok(Refusal::Suspended(user.suspension_reason.clone()).into())
}

/// Begins the transaction that signs in to the account of `user`, whose
/// secret was right, and holds the account as it is now until it ends.
///
/// ADM-001: a suspension holds the account too. It waits for this
/// transaction, and ends the session that it opened, or this one waits for
/// it, and finds the account suspended. So nothing signs in to an account at
/// the moment it is suspended, though the account was read before.
///
/// An account that was deleted since is refused as `wrong`, like one that
/// there is none of.
async fn signing_in(
    state: &AppState,
    user: &user::Model,
    hold: LockType,
    wrong: Refusal,
    refused: &'static str,
    now: DateTime<Utc>,
) -> Result<(DatabaseTransaction, user::Model), Error> {
    let transaction = state.db.begin().await?;
    let held = user::Entity::find_by_id(user.id)
        .filter(user::Column::DeletedAt.is_null())
        .lock(hold)
        .one(&transaction)
        .await?;
    let Some(held) = held else {
        return Err(wrong.into());
    };
    if held.suspended_at.is_some() {
        // The refusal is recorded whatever becomes of this transaction.
        transaction.rollback().await?;
        return Err(suspended(state, &held, refused, now).await?);
    }
    Ok((transaction, held))
}

/// Whether the account accepts an attempt at `now` (SEC-004).
fn locked(user: &user::Model, now: DateTime<Utc>) -> Result<(), Refusal> {
    match user.locked_until {
        Some(until) if until > now => {
            // Rounded up: "in 0 minutes" would be an invitation.
            Err(Refusal::Locked(((until - now).num_seconds() + 59) / 60))
        }
        _ => Ok(()),
    }
}

/// Admits a right attempt at a secret of the account and counts a wrong one
/// (SEC-004).
///
/// After `accounts.lockout_failures` wrong attempts in a row, the account
/// accepts none for `accounts.lockout_minutes`. A wrong password, recovery
/// code and sign-up code all count, wherever they are entered.
async fn attempt(
    state: &AppState,
    user: &user::Model,
    right: bool,
    wrong: Refusal,
    failure: &'static str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let db = &state.db;
    if right {
        // Decided by the database, not by `user`, which may have been read
        // before another attempt was counted.
        user::Entity::update_many()
            .col_expr(user::Column::FailedAttempts, Expr::value(0))
            .col_expr(
                user::Column::LockedUntil,
                Expr::value(None::<DateTime<Utc>>),
            )
            .filter(user::Column::Id.eq(user.id))
            .filter(
                user::Column::FailedAttempts
                    .ne(0)
                    .or(user::Column::LockedUntil.is_not_null()),
            )
            .exec(db)
            .await?;
        return Ok(());
    }

    // Together: no failure is counted that the trail does not tell of, and
    // no account is locked without the event that says so (SEC-009).
    let transaction = db.begin().await?;
    audit::record(&transaction, Some(user.id), failure, None, now).await?;
    // Counted by the database, so that attempts made at the same time all
    // count.
    let counted = user::Entity::update_many()
        .col_expr(
            user::Column::FailedAttempts,
            Expr::col(user::Column::FailedAttempts).add(1),
        )
        .filter(user::Column::Id.eq(user.id))
        .exec_with_returning(&transaction)
        .await?;
    let settings = &state.settings.accounts;
    let limit = i32::try_from(settings.lockout_failures.get()).unwrap_or(i32::MAX);
    let Some(account) = counted
        .into_iter()
        .find(|user| user.failed_attempts >= limit)
    else {
        transaction.commit().await?;
        return Err(wrong.into());
    };

    let lock_minutes = i64::from(settings.lockout_minutes.get());
    let mut account: user::ActiveModel = account.into();
    account.failed_attempts = Set(0);
    account.locked_until = Set(Some(now + TimeDelta::minutes(lock_minutes)));
    account.update(&transaction).await?;
    audit::record(&transaction, Some(user.id), "account_locked", None, now).await?;
    transaction.commit().await?;
    Err(Refusal::Locked(lock_minutes).into())
}

/// Opens a session for the account and returns its token.
async fn open_session(
    state: &AppState,
    db: &impl ConnectionTrait,
    user_id: i64,
    now: DateTime<Utc>,
) -> Result<Secret, Error> {
    let token = BASE64_URL_SAFE_NO_PAD.encode(random::<32>()?);
    session::ActiveModel {
        user_id: Set(user_id),
        token_hash: Set(digest(&token)),
        created_at: Set(now),
        expires_at: Set(now + session_lifetime(state)),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(Secret::new(token))
}

/// An address as it is stored and compared: trimmed, in lower case.
fn normalize(email: &str) -> Result<String, Refusal> {
    let email = email.trim().to_lowercase();
    if email.len() <= LONGEST_EMAIL && config::is_email(&email) {
        Ok(email)
    } else {
        Err(Refusal::Email)
    }
}

/// The account of a normalized address. A deleted account has no address.
async fn find_by_email(
    db: &impl ConnectionTrait,
    email: &str,
) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find()
        .filter(user::Column::Email.eq(email))
        .filter(user::Column::DeletedAt.is_null())
        .one(db)
        .await
}

/// A role as the audit trail names it, which is how the database stores it.
fn role_name(role: user::Role) -> &'static str {
    match role {
        user::Role::User => "user",
        user::Role::Administrator => "administrator",
    }
}

/// Whether `code` is the sign-up code of the configuration file.
fn is_sign_up_code(administrators: &AdministratorSettings, code: &str) -> bool {
    // Digests are compared, so that the time it takes tells nothing about
    // the code.
    digest(code.trim()) == digest(administrators.sign_up_code.expose().trim())
}

/// What is stored of a random secret, and what it is found by.
fn digest(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::Internal(format!("no random bytes: {error}")))?;
    Ok(bytes)
}

/// A new recovery code, and what is stored of it. The code is 128 random
/// bits as 32 hexadecimal digits, in groups of four to be read and typed.
fn new_recovery_code() -> Result<(Secret, Vec<u8>), Error> {
    let mut code = String::new();
    for (index, byte) in random::<16>()?.iter().enumerate() {
        if index > 0 && index % 2 == 0 {
            code.push('-');
        }
        code.push_str(&format!("{byte:02x}"));
    }
    let stored = recovery_code_digest(&code);
    Ok((Secret::new(code), stored))
}

/// The digest of a recovery code as the user gives it back: in any case,
/// with or without what separates its groups.
fn recovery_code_digest(code: &str) -> Vec<u8> {
    let digits: String = code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_lowercase())
        .collect();
    digest(&digits)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::TimeZone;
    use sea_orm::{DatabaseConnection, PaginatorTrait, QueryOrder};
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::{
        config::Settings,
        db::{
            entity::{agent, audit_event},
            retention, testing,
        },
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";
    const OTHER_PASSWORD: &str = "staple battery horse";
    const WRONG_PASSWORD: &str = "wrong horse battery";

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// Why `result` was refused.
    fn refusal<T>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            Err(error) => panic!("failed: {error}"),
            Ok(_) => panic!("was not refused"),
        }
    }

    #[test]
    fn an_address_is_stored_trimmed_and_in_lower_case() {
        assert_eq!(normalize(" Ada@Example.COM\n").unwrap(), "ada@example.com");
        for wrong in ["", "ada", "ada@", "@example.com", "a da@example.com"] {
            assert_eq!(normalize(wrong), Err(Refusal::Email), "{wrong}");
        }
        // What a deleted account has in place of its address is none.
        assert_eq!(normalize("deleted-7"), Err(Refusal::Email));

        let longest = format!("{}@example.com", "a".repeat(LONGEST_EMAIL - 12));
        assert_eq!(longest.len(), LONGEST_EMAIL);
        normalize(&longest).unwrap();
        assert_eq!(normalize(&format!("a{longest}")), Err(Refusal::Email));
    }

    #[test]
    fn a_recovery_code_is_128_random_bits_in_groups_of_four() {
        let (code, stored) = new_recovery_code().unwrap();
        let code = code.expose();
        let groups: Vec<&str> = code.split('-').collect();
        assert_eq!(groups.len(), 8, "{code}");
        for group in groups {
            assert_eq!(group.len(), 4, "{code}");
            assert!(
                group.chars().all(|digit| digit.is_ascii_hexdigit()),
                "{code}"
            );
        }
        // Only a digest is stored, and the code is found however it is typed.
        assert_eq!(stored.len(), 32);
        assert_eq!(recovery_code_digest(code), stored);
        let typed = format!("  {} ", code.to_uppercase().replace('-', " "));
        assert_eq!(recovery_code_digest(&typed), stored);
        assert_ne!(recovery_code_digest(&code[1..]), stored);

        let (other, _) = new_recovery_code().unwrap();
        assert_ne!(other.expose(), code);
    }

    /// The code is hidden wherever it could be printed.
    #[test]
    fn a_secret_that_is_given_out_cannot_be_printed() {
        let (code, _) = new_recovery_code().unwrap();
        assert_eq!(format!("{code:?}"), "Secret(***)");
    }

    #[test]
    fn the_sign_up_code_is_the_one_of_the_configuration_file() {
        let administrators = testutil::settings().administrators;
        assert!(is_sign_up_code(&administrators, testutil::SIGN_UP_CODE));
        let pasted = format!(" {}\n", testutil::SIGN_UP_CODE);
        assert!(is_sign_up_code(&administrators, &pasted));
        for wrong in ["", " ", "test-sign-up-code", "TEST-SIGN-UP-CODE-0123456789"] {
            assert!(!is_sign_up_code(&administrators, wrong), "{wrong}");
        }
    }

    /// SEC-004: a locked account says how long it stays locked.
    #[test]
    fn a_lock_lasts_until_its_time() {
        let user = |locked_until| user::Model {
            locked_until,
            ..testutil::user(7)
        };
        let until = now() + TimeDelta::minutes(15);
        assert_eq!(locked(&user(None), now()), Ok(()));
        assert_eq!(locked(&user(Some(until)), now()), Err(Refusal::Locked(15)));
        // Rounded up.
        let later = now() + TimeDelta::seconds(61);
        assert_eq!(locked(&user(Some(until)), later), Err(Refusal::Locked(14)));
        let last = until - TimeDelta::seconds(1);
        assert_eq!(locked(&user(Some(until)), last), Err(Refusal::Locked(1)));
        assert_eq!(locked(&user(Some(until)), until), Ok(()));

        assert_eq!(
            Refusal::Locked(15).to_string(),
            "Too many failed attempts. Try again in 15 minutes."
        );
        assert_eq!(
            Refusal::Locked(1).to_string(),
            "Too many failed attempts. Try again in 1 minute."
        );
        assert_eq!(
            Refusal::PasswordLength.to_string(),
            "A password has 12 to 128 characters."
        );
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// A service on an empty database, with the settings of the template.
    async fn state() -> AppState {
        AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..testutil::state()
        }
    }

    /// The same service after a restart with other Administrators.
    fn restarted(state: &AppState, emails: &str) -> AppState {
        let text = testutil::config_text().replace(
            "emails = [\"admin@example.com\"]",
            &format!("emails = [{emails}]"),
        );
        AppState {
            settings: Arc::new(Settings::parse(&text).unwrap()),
            ..state.clone()
        }
    }

    async fn reload(db: &DatabaseConnection, id: i64) -> user::Model {
        let user = user::Entity::find_by_id(id).one(db).await.unwrap();
        user.expect("the account exists")
    }

    /// What the audit trail holds of `actor`, oldest first.
    async fn audited(db: &DatabaseConnection, actor: Option<i64>) -> Vec<String> {
        let by = match actor {
            Some(id) => audit_event::Column::ActorUserId.eq(id),
            None => audit_event::Column::ActorUserId.is_null(),
        };
        let events = audit_event::Entity::find()
            .filter(by)
            .order_by_asc(audit_event::Column::Id)
            .all(db)
            .await
            .unwrap();
        events.into_iter().map(|event| event.action).collect()
    }

    async fn is_signed_in(state: &AppState, token: &Secret, at: DateTime<Utc>) -> bool {
        let user = signed_in(state, token.expose(), at).await.unwrap();
        user.is_some()
    }

    /// ACC-001, ACC-002 and SEC-002, SEC-009.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_account_is_registered_signed_in_and_signed_out() {
        let _turn = testing::TURN.lock().await;
        let state = state().await;
        let db = &state.db;

        let (first, recovery_code) =
            register(&state, " Ada@Example.com ", PASSWORD, "", true, now())
                .await
                .unwrap();
        let user = &first.user;
        assert_eq!(user.email, "ada@example.com");
        assert_eq!(user.role, user::Role::User);
        assert!(user.password_hash.starts_with("$argon2id$"), "{user:?}");
        assert_eq!(
            user.recovery_code_hash,
            Some(recovery_code_digest(recovery_code.expose()))
        );
        assert_eq!(user.theme, user::Theme::System);
        assert_eq!(user.motion, user::Motion::System);
        // LEG-004.
        assert_eq!(user.terms_accepted_at, Some(now()));
        assert_eq!((user.created_at, user.updated_at), (now(), now()));

        // Registered is signed in. Of the token, the database has a digest.
        let signed = signed_in(&state, first.token.expose(), now())
            .await
            .unwrap();
        assert_eq!(signed.as_ref(), Some(user));
        let sessions = session::Entity::find().all(db).await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].token_hash, digest(first.token.expose()));
        assert_eq!(sessions[0].expires_at, now() + TimeDelta::days(30));

        // What is not registered.
        for (email, password, why) in [
            (
                "ADA@example.com",
                OTHER_PASSWORD,
                Refusal::AddressUnavailable,
            ),
            ("ada", PASSWORD, Refusal::Email),
            ("bob@example.com", "hunter2", Refusal::PasswordLength),
        ] {
            let refused = register(&state, email, password, "", true, now()).await;
            assert_eq!(refusal(refused), why, "{email}");
        }
        assert_eq!(user::Entity::find().count(db).await.unwrap(), 1);

        // Another sign-in is another session.
        let second = sign_in(&state, "Ada@example.com ", PASSWORD, now())
            .await
            .unwrap();
        assert_eq!(second.user.id, user.id);
        assert_ne!(second.token.expose(), first.token.expose());
        for (email, password) in [
            ("ada@example.com", WRONG_PASSWORD),
            ("ada@example.com", ""),
            ("nobody@example.com", PASSWORD),
            ("not an address", PASSWORD),
        ] {
            let refused = sign_in(&state, email, password, now()).await;
            assert_eq!(refusal(refused), Refusal::SignIn, "{email}");
        }

        // A session lasts `accounts.session_days`, and no token but its own
        // opens it.
        let end = now() + TimeDelta::days(30);
        assert!(is_signed_in(&state, &first.token, end - TimeDelta::seconds(1)).await);
        assert!(!is_signed_in(&state, &first.token, end).await);
        assert!(!is_signed_in(&state, &Secret::new("no-such-token"), now()).await);
        assert!(!is_signed_in(&state, &Secret::new(""), now()).await);

        // Signing out ends one session.
        sign_out(&state, user, first.token.expose(), now())
            .await
            .unwrap();
        assert!(!is_signed_in(&state, &first.token, now()).await);
        assert!(is_signed_in(&state, &second.token, now()).await);

        assert_eq!(
            audited(db, Some(user.id)).await,
            [
                "account_registered",
                "terms_accepted",
                "sign_in",
                "sign_in_failed",
                "sign_in_failed",
                "sign_out"
            ]
        );
        // An attempt at an address without an account has no actor to be
        // recorded for.
        assert_eq!(audited(db, None).await, [] as [&str; 0]);
    }

    /// LEG-004: an account is registered only by somebody who accepts the
    /// terms of service and the privacy notice. Without that nothing is
    /// looked at and nothing is kept. With it, when they were accepted is on
    /// the account and in the audit trail.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_account_is_registered_only_with_the_terms_accepted() {
        let _turn = testing::TURN.lock().await;
        let state = state().await;
        let db = &state.db;
        let kept = async || {
            (
                user::Entity::find().count(db).await.unwrap(),
                session::Entity::find().count(db).await.unwrap(),
                audit_event::Entity::find().count(db).await.unwrap(),
            )
        };

        // Not accepted: that is the answer, whatever else is right or wrong
        // with what was sent, so it tells nothing of an address (ACC-001).
        for (email, password, code) in [
            ("ada@example.com", PASSWORD, ""),
            ("ada", PASSWORD, ""),
            ("ada@example.com", "hunter2", ""),
            ("admin@example.com", PASSWORD, ""),
            ("admin@example.com", PASSWORD, testutil::SIGN_UP_CODE),
        ] {
            let refused = register(&state, email, password, code, false, now()).await;
            assert_eq!(refusal(refused), Refusal::TermsNotAccepted, "{email}");
        }
        assert_eq!(
            Refusal::TermsNotAccepted.to_string(),
            "Accept the terms of service and the privacy notice to create an account."
        );
        assert_eq!(kept().await, (0, 0, 0));

        // Accepted: an Administrator accepts them as a User does.
        let later = now() + TimeDelta::minutes(5);
        let (ada, _) = register(&state, "ada@example.com", PASSWORD, "", true, now())
            .await
            .unwrap();
        let code = testutil::SIGN_UP_CODE;
        let (admin, _) = register(&state, "admin@example.com", PASSWORD, code, true, later)
            .await
            .unwrap();
        assert_eq!(admin.user.role, user::Role::Administrator);
        for (account, at) in [(&ada.user, now()), (&admin.user, later)] {
            assert_eq!(account.terms_accepted_at, Some(at));
            let stored = user::Entity::find_by_id(account.id).one(db).await.unwrap();
            assert_eq!(stored.unwrap().terms_accepted_at, Some(at));
            // In the trail: who accepted, and when.
            let accepted = audit_event::Entity::find()
                .filter(audit_event::Column::Action.eq("terms_accepted"))
                .filter(audit_event::Column::ActorUserId.eq(account.id))
                .all(db)
                .await
                .unwrap();
            assert_eq!(accepted.len(), 1, "{accepted:?}");
            assert_eq!(accepted[0].occurred_at, at);
            assert_eq!(accepted[0].details, Some(json!({ "user": account.id })));
        }
        // Nothing else that an account does accepts them anew.
        sign_in(&state, "ada@example.com", PASSWORD, later)
            .await
            .unwrap();
        assert_eq!(
            audited(db, Some(ada.user.id)).await,
            ["account_registered", "terms_accepted", "sign_in"]
        );
        let stored = user::Entity::find_by_id(ada.user.id).one(db).await.unwrap();
        assert_eq!(stored.unwrap().terms_accepted_at, Some(now()));
    }

    /// SEC-004: repeated failures lock the account temporarily.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn repeated_failures_lock_the_account_for_a_while() {
        let _turn = testing::TURN.lock().await;
        let state = state().await;
        let email = "ada@example.com";
        let (ada, _) = register(&state, email, PASSWORD, "", true, now())
            .await
            .unwrap();
        let (bob, _) = register(&state, "bob@example.com", PASSWORD, "", true, now())
            .await
            .unwrap();

        // `accounts.lockout_failures` is 5 and `accounts.lockout_minutes` 15.
        for _ in 0..4 {
            let refused = sign_in(&state, email, WRONG_PASSWORD, now()).await;
            assert_eq!(refusal(refused), Refusal::SignIn);
        }
        let refused = sign_in(&state, email, WRONG_PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::Locked(15));

        // Locked, the account does not look at an attempt: not at the right
        // password, and not at the recovery code.
        let soon = now() + TimeDelta::minutes(1);
        let refused = sign_in(&state, email, PASSWORD, soon).await;
        assert_eq!(refusal(refused), Refusal::Locked(14));
        let refused = recover(&state, email, "0000", OTHER_PASSWORD, soon).await;
        assert_eq!(refusal(refused), Refusal::Locked(14));
        let locked = reload(&state.db, ada.user.id).await;
        let refused = change_password(
            &state,
            &locked,
            ada.token.expose(),
            PASSWORD,
            OTHER_PASSWORD,
            soon,
        )
        .await;
        assert_eq!(refusal(refused), Refusal::Locked(14));
        // The session that was open stays open, and other accounts are not
        // concerned.
        assert!(is_signed_in(&state, &ada.token, soon).await);
        sign_in(&state, "bob@example.com", PASSWORD, soon)
            .await
            .unwrap();
        assert!(is_signed_in(&state, &bob.token, soon).await);

        // After its time the lock is over, and a right attempt clears it.
        let later = now() + TimeDelta::minutes(15);
        sign_in(&state, email, PASSWORD, later).await.unwrap();
        let user = reload(&state.db, ada.user.id).await;
        assert_eq!((user.failed_attempts, user.locked_until), (0, None));

        // Failures count in a row: a right attempt starts the count again.
        for _ in 0..4 {
            let refused = sign_in(&state, email, WRONG_PASSWORD, later).await;
            assert_eq!(refusal(refused), Refusal::SignIn);
        }
        sign_in(&state, email, PASSWORD, later).await.unwrap();
        for _ in 0..4 {
            let refused = sign_in(&state, email, WRONG_PASSWORD, later).await;
            assert_eq!(refusal(refused), Refusal::SignIn);
        }
        assert_eq!(reload(&state.db, ada.user.id).await.failed_attempts, 4);

        let events = audited(&state.db, Some(ada.user.id)).await;
        let count = |action: &str| events.iter().filter(|event| *event == action).count();
        assert_eq!(count("sign_in_failed"), 13, "{events:?}");
        assert_eq!(count("account_locked"), 1, "{events:?}");
    }

    /// ACC-002: a user changes their password.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_changed_password_ends_the_other_sessions() {
        let _turn = testing::TURN.lock().await;
        let state = state().await;
        let email = "ada@example.com";
        let (here, _) = register(&state, email, PASSWORD, "", true, now())
            .await
            .unwrap();
        let elsewhere = sign_in(&state, email, PASSWORD, now()).await.unwrap();
        let token = here.token.expose();

        let refused = change_password(
            &state,
            &here.user,
            token,
            WRONG_PASSWORD,
            OTHER_PASSWORD,
            now(),
        )
        .await;
        assert_eq!(refusal(refused), Refusal::Password);
        // A new password that is refused is no attempt at the current one.
        let refused =
            change_password(&state, &here.user, token, WRONG_PASSWORD, "hunter2", now()).await;
        assert_eq!(refusal(refused), Refusal::PasswordLength);
        assert_eq!(reload(&state.db, here.user.id).await.failed_attempts, 1);
        assert!(is_signed_in(&state, &elsewhere.token, now()).await);

        change_password(&state, &here.user, token, PASSWORD, OTHER_PASSWORD, now())
            .await
            .unwrap();
        assert!(is_signed_in(&state, &here.token, now()).await);
        assert!(!is_signed_in(&state, &elsewhere.token, now()).await);
        let user = reload(&state.db, here.user.id).await;
        assert_eq!(user.failed_attempts, 0);
        assert_ne!(user.password_hash, here.user.password_hash);

        let refused = sign_in(&state, email, PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::SignIn);
        sign_in(&state, email, OTHER_PASSWORD, now()).await.unwrap();
        assert!(
            audited(&state.db, Some(user.id))
                .await
                .contains(&"password_changed".to_owned())
        );
    }

    /// ACC-002: a user resets a forgotten password.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_recovery_code_resets_a_forgotten_password() {
        let _turn = testing::TURN.lock().await;
        let state = state().await;
        let email = "ada@example.com";
        let (first, code) = register(&state, email, PASSWORD, "", true, now())
            .await
            .unwrap();
        let second = sign_in(&state, email, PASSWORD, now()).await.unwrap();
        let (bob, bobs_code) = register(&state, "bob@example.com", PASSWORD, "", true, now())
            .await
            .unwrap();

        // Not with a wrong code, not with another account's, and not for an
        // address without an account.
        for (address, given) in [
            (email, "0000-0000-0000-0000-0000-0000-0000-0000"),
            (email, ""),
            (email, bobs_code.expose()),
            ("nobody@example.com", code.expose()),
        ] {
            let refused = recover(&state, address, given, OTHER_PASSWORD, now()).await;
            assert_eq!(refusal(refused), Refusal::RecoveryCode, "{address}");
        }
        let refused = recover(&state, email, code.expose(), "hunter2", now()).await;
        assert_eq!(refusal(refused), Refusal::PasswordLength);
        assert!(is_signed_in(&state, &first.token, now()).await);

        // With the code, as it is typed from a note.
        let typed = code.expose().to_uppercase().replace('-', " ");
        let (recovered, new_code) =
            recover(&state, " ADA@example.com", &typed, OTHER_PASSWORD, now())
                .await
                .unwrap();
        assert_eq!(recovered.user.id, first.user.id);
        assert_ne!(new_code.expose(), code.expose());
        // Whoever was signed in is signed out.
        assert!(!is_signed_in(&state, &first.token, now()).await);
        assert!(!is_signed_in(&state, &second.token, now()).await);
        assert!(is_signed_in(&state, &recovered.token, now()).await);
        assert!(is_signed_in(&state, &bob.token, now()).await);
        let refused = sign_in(&state, email, PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::SignIn);
        sign_in(&state, email, OTHER_PASSWORD, now()).await.unwrap();

        // A code is used up.
        let refused = recover(&state, email, code.expose(), PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::RecoveryCode);

        // A lost code is replaced, by who knows the password.
        let user = reload(&state.db, first.user.id).await;
        let refused = renew_recovery_code(&state, &user, PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::Password);
        let renewed = renew_recovery_code(&state, &user, OTHER_PASSWORD, now())
            .await
            .unwrap();
        let refused = recover(&state, email, new_code.expose(), PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::RecoveryCode);
        recover(&state, email, renewed.expose(), PASSWORD, now())
            .await
            .unwrap();
        assert_eq!(reload(&state.db, user.id).await.failed_attempts, 0);

        // Guessing a code locks the account like guessing a password.
        for _ in 0..4 {
            let refused = recover(&state, email, "0000", OTHER_PASSWORD, now()).await;
            assert_eq!(refusal(refused), Refusal::RecoveryCode);
        }
        let refused = recover(&state, email, "0000", OTHER_PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::Locked(15));

        let events = audited(&state.db, Some(user.id)).await;
        for action in [
            "password_reset",
            "recovery_code_renewed",
            "recovery_code_refused",
        ] {
            assert!(events.contains(&action.to_owned()), "{action}: {events:?}");
        }
    }

    /// ACC-006: two roles, and the configuration file designates the
    /// Administrators.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_is_listed_and_knows_the_sign_up_code() {
        let _turn = testing::TURN.lock().await;
        // `administrators.emails` holds admin@example.com.
        let state = state().await;
        let db = &state.db;
        let code = testutil::SIGN_UP_CODE;

        // A listed address is not registered without the code. The answer is
        // the one for an address that is taken.
        for wrong in ["", "wrong-code-wrong-code"] {
            let refused = register(&state, "Admin@Example.com", PASSWORD, wrong, true, now()).await;
            assert_eq!(refusal(refused), Refusal::AddressUnavailable);
        }
        assert_eq!(user::Entity::find().count(db).await.unwrap(), 0);
        let (admin, _) = register(&state, "Admin@Example.com", PASSWORD, code, true, now())
            .await
            .unwrap();
        assert_eq!(admin.user.role, user::Role::Administrator);

        // The code makes nothing of an address that is not listed.
        let (late, _) = register(&state, "late@example.com", PASSWORD, code, true, now())
            .await
            .unwrap();
        assert_eq!(late.user.role, user::Role::User);
        assert!(!may_claim_administrator(&state, &late.user));
        let refused = claim_administrator(&state, &late.user, code, now()).await;
        assert_eq!(refusal(refused), Refusal::AdministratorCode);
        assert_eq!(reload(db, late.user.id).await.role, user::Role::User);

        // The operator lists the address and restarts. Being listed gives
        // the account nothing yet: who registered it may be anyone.
        let state = restarted(&state, "\"admin@example.com\", \"late@example.com\"");
        apply_administrators(&state, now()).await.unwrap();
        let user = reload(db, late.user.id).await;
        assert_eq!(user.role, user::Role::User);
        assert!(may_claim_administrator(&state, &user));
        let refused = claim_administrator(&state, &user, "wrong-code-wrong-code", now()).await;
        assert_eq!(refusal(refused), Refusal::AdministratorCode);
        assert_eq!(reload(db, user.id).await.role, user::Role::User);

        claim_administrator(&state, &user, code, now())
            .await
            .unwrap();
        let user = reload(db, user.id).await;
        assert_eq!(user.role, user::Role::Administrator);
        assert_eq!(user.failed_attempts, 0);
        assert!(!may_claim_administrator(&state, &user));
        // Taken twice, the role is still held.
        claim_administrator(&state, &user, "", now()).await.unwrap();

        // The operator removes the first address and restarts.
        let state = restarted(&state, "\"late@example.com\"");
        apply_administrators(&state, now()).await.unwrap();
        assert_eq!(reload(db, admin.user.id).await.role, user::Role::User);
        assert_eq!(reload(db, user.id).await.role, user::Role::Administrator);
        // Nothing changes at the next start.
        apply_administrators(&state, now()).await.unwrap();

        assert_eq!(
            audited(db, Some(user.id)).await,
            [
                "account_registered",
                "terms_accepted",
                "administrator_code_refused",
                "administrator_claimed"
            ]
        );
        // The service itself took the role away.
        assert_eq!(audited(db, None).await, ["role_changed"]);
        let change = audit_event::Entity::find()
            .filter(audit_event::Column::Action.eq("role_changed"))
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            change.details,
            Some(json!({ "user": admin.user.id, "role": "user" }))
        );
    }

    /// ACC-007: deletion stops the agents, destroys the stored credentials
    /// at once, and removes the personal data within a configured period.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_deleted_account_is_gone_at_once_and_removed_later() {
        let _turn = testing::TURN.lock().await;
        let state = state().await;
        let db = &state.db;
        let email = "leaving@example.com";

        // Two accounts that own a row of everything.
        let leaving = testing::seed(db, "leaving", now()).await;
        let staying = testing::seed(db, "staying", now()).await;
        let mut account: user::ActiveModel = leaving.user.clone().into();
        account.password_hash = Set(password::hash(PASSWORD).await.unwrap());
        let user = account.update(db).await.unwrap();
        let mut running: agent::ActiveModel = leaving.agent.clone().into();
        running.state = Set(agent::State::Running);
        running.update(db).await.unwrap();
        // Another agent of the account, which never ran.
        let mut draft: agent::ActiveModel = leaving.agent.clone().into();
        draft.id = sea_orm::NotSet;
        draft.name = Set("Never started".to_owned());
        let draft = draft.insert(db).await.unwrap();
        let session = sign_in(&state, email, PASSWORD, now()).await.unwrap();

        let refused = delete(&state, &user, WRONG_PASSWORD, now()).await;
        assert_eq!(refusal(refused), Refusal::Password);
        assert_eq!(reload(db, user.id).await.deleted_at, None);

        let deleted_at = now() + TimeDelta::hours(1);
        delete(&state, &user, PASSWORD, deleted_at).await.unwrap();

        // At once: no agent runs, no credential and no session is left, and
        // the account has no address, no password and no recovery code.
        let agent = agent::Entity::find_by_id(leaving.agent.id).one(db).await;
        let agent = agent.unwrap().unwrap();
        assert_eq!(agent.state, agent::State::Stopped);
        assert_eq!(agent.updated_at, deleted_at);
        // Each stop is recorded with its time, cause and actor (AGT-004):
        // also the one of an agent that never ran, since none runs again.
        let never_ran = agent::Entity::find_by_id(draft.id).one(db).await;
        assert_eq!(never_ran.unwrap().unwrap().state, agent::State::Stopped);
        let stops = audit_event::Entity::find()
            .filter(audit_event::Column::Action.eq("agent_stopped"))
            .order_by_asc(audit_event::Column::Id)
            .all(db)
            .await
            .unwrap();
        let stops: Vec<_> = stops
            .into_iter()
            .map(|event| (event.actor_user_id, event.occurred_at, event.details))
            .collect();
        let stop = |agent: i64, from: &str| {
            let details = json!({
                "user": user.id,
                "agent": agent,
                "cause": "account_deleted",
                "from": from,
            });
            (Some(user.id), deleted_at, Some(details))
        };
        assert_eq!(
            stops,
            [stop(leaving.agent.id, "running"), stop(draft.id, "draft")]
        );
        let owned = |id: i64| async move {
            let credentials = credential::Entity::owned_by(id).count(db).await.unwrap();
            let sessions = session::Entity::owned_by(id).count(db).await.unwrap();
            (credentials, sessions)
        };
        assert_eq!(owned(user.id).await, (0, 0));
        let gone = reload(db, user.id).await;
        assert_eq!(gone.email, format!("deleted-{}", user.id));
        assert_eq!(gone.password_hash, "");
        assert_eq!(gone.recovery_code_hash, None);
        assert_eq!(gone.deleted_at, Some(deleted_at));

        // Nobody signs in to it again.
        assert!(!is_signed_in(&state, &session.token, deleted_at).await);
        for address in [email, gone.email.as_str()] {
            let refused = sign_in(&state, address, PASSWORD, deleted_at).await;
            assert_eq!(refusal(refused), Refusal::SignIn, "{address}");
            let refused = sign_in(&state, address, "", deleted_at).await;
            assert_eq!(refusal(refused), Refusal::SignIn, "{address}");
        }
        let refused = recover(&state, email, "0000", PASSWORD, deleted_at).await;
        assert_eq!(refusal(refused), Refusal::RecoveryCode);

        // The other account has lost nothing.
        assert_eq!(owned(staying.user.id).await, (1, 1));
        let other = agent::Entity::find_by_id(staying.agent.id).one(db).await;
        assert_eq!(other.unwrap().unwrap(), staying.agent);
        assert_eq!(reload(db, staying.user.id).await, staying.user);

        // The address is free: its owner may come back as a new account.
        let (back, _) = register(&state, email, PASSWORD, "", true, deleted_at)
            .await
            .unwrap();
        assert_ne!(back.user.id, user.id);

        // The rest goes with `retention.deleted_accounts_days`, which is 30.
        let sweeping = CancellationToken::new();
        let settings = &state.settings.retention;
        let last_day = deleted_at + TimeDelta::days(30);
        let removed = retention::sweep(db, settings, last_day, &sweeping).await;
        // No account yet. The session that the other account's seed gave it
        // has expired, and so have the two snapshots.
        let expected = retention::Removed {
            sessions: 1,
            snapshots: 2,
            ..Default::default()
        };
        assert_eq!(removed.unwrap(), expected);
        assert_eq!(agent::Entity::owned_by(user.id).count(db).await.unwrap(), 2);

        // A second later the account goes, and with it what it owns. The
        // session of the account that came back has lasted its 30 days.
        let after = last_day + TimeDelta::seconds(1);
        let removed = retention::sweep(db, settings, after, &sweeping).await;
        let expected = retention::Removed {
            accounts: 1,
            sessions: 1,
            ..Default::default()
        };
        assert_eq!(removed.unwrap(), expected);
        assert!(!is_signed_in(&state, &back.token, after).await);
        assert!(
            user::Entity::find_by_id(user.id)
                .one(db)
                .await
                .unwrap()
                .is_none()
        );
        let owners = testing::lines(db, "SELECT DISTINCT user_id::text FROM trades").await;
        assert_eq!(owners, [staying.user.id.to_string()]);
        assert_eq!(agent::Entity::owned_by(user.id).count(db).await.unwrap(), 0);
        // The accounts that were not deleted are still there.
        assert_eq!(user::Entity::find().count(db).await.unwrap(), 2);

        // SEC-009: the audit trail stays, with the number of its actor and
        // without the address. The number is all that is left of the
        // account.
        let deletion = audit_event::Entity::find()
            .filter(audit_event::Column::Action.eq("account_deleted"))
            .one(db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(deletion.actor_user_id, Some(user.id));
        assert_eq!(deletion.occurred_at, deleted_at);
        assert_eq!(
            deletion.details,
            Some(json!({ "agents_stopped": 2, "credentials_destroyed": 1 }))
        );
    }
}
