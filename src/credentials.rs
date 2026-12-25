//! Credentials (KEY-001 to KEY-010): the keys that a user brings.
//!
//! A user stores their own Binance API key with its secret key, and their
//! own key for each AI provider they use: one credential for each service
//! (KEY-001). The service has no key of its own to trade or to decide with.
//! Where a user's key is missing, nothing stands in for it.
//!
//! The rules, which `web::credentials` puts on a page. Nothing here knows
//! about a request.
//!
//! - **Checked, then stored.** A key is checked with a request that is
//!   authenticated and changes nothing (KEY-006). Only a key that passed is
//!   stored. A key that its service does not accept, a Binance key that can
//!   withdraw or cannot trade (KEY-007), and a key that could not be checked
//!   are not stored, and what was stored before stays as it was.
//! - **Encrypted.** What is stored is the key under the cipher of
//!   [`cipher`], and a masked form, which is all that is shown again
//!   (KEY-002, KEY-003).
//! - **In the clear for one call.** [`with_keys`] is the only way to a
//!   stored key. The key exists while the call runs that needs it, and is
//!   wiped from memory after it (KEY-005). It is held in a
//!   [`Secret`], which cannot be printed (KEY-004).
//! - **Replaced, deleted, found invalid.** Saving again replaces a
//!   credential. Deleting one, or finding it invalid, pauses every running
//!   agent that depends on it and notifies the user (KEY-009): for the
//!   Binance key those are the Live agents, for a provider's key the agents
//!   with a role on that provider.
//! - **Of an account that exists.** Whatever changes a credential first
//!   holds the account as it is. An account that is deleted meanwhile takes
//!   no credential: its credentials are destroyed at once (ACC-007).
//! - **Another master key.** [`apply_master_key`] stores every credential
//!   again when the master key of the configuration file has changed
//!   (KEY-010).
//!
//! Every function takes the time it happens at, so that a test decides it.

use std::time::Instant;

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, Set, TransactionTrait,
    prelude::{Decimal, Expr},
    sea_query::OnConflict,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::Instrument;
use zeroize::Zeroizing;

use self::cipher::{Binding, CipherError};
use crate::{
    AppState,
    agents::{self, Pause},
    audit,
    config::{MasterKey, Secret},
    db::entity::{
        Owned, agent, ai_call,
        credential::{self, Service, ValidationState},
        notification, provider_model, role_assignment, user,
    },
    exchange::{ApiKeys, ExchangeError, KeyPermissions, MarketType},
    notifications::notify,
    provider::{ProviderError, ProviderId},
};

pub mod cipher;

/// The longest key or secret that is accepted, in characters. The keys of
/// the five services are far shorter.
pub const LONGEST_KEY: usize = 512;

/// Room for a credential as it is encrypted: both of its parts, each
/// character escaped, and what is around them.
const ENCODED_ROOM: usize = 4 * LONGEST_KEY + 64;

/// How many stored credentials [`apply_master_key`] reads at a time.
const BATCH: u64 = 1_000;

/// Why a request of the user was not carried out, or why a key is not
/// valid. The text is for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("Enter the key.")]
    NoKey,
    #[error("Enter the secret key that Binance showed with the API key.")]
    NoSecret,
    #[error(
        "This is not a key: a key has no spaces and at most {LONGEST_KEY} characters. Copy it \
         again, whole."
    )]
    Shape,
    #[error("{}", rejected(*.0))]
    Rejected(Service),
    #[error(
        "This key can withdraw. Ecnanib never withdraws, and accepts no key that could. Turn \
         withdrawals off for the key at Binance."
    )]
    CanWithdraw,
    #[error("This key cannot trade. Turn spot or futures trading on for the key at Binance.")]
    CannotTrade,
    #[error(
        "{0} could not be asked about the key just now, so nothing was changed. Try again in a \
         moment."
    )]
    Unreachable(Service),
    #[error("No {0} key is stored.")]
    NotStored(Service),
    #[error(
        "Your {0} key was replaced or deleted while {0} was asked about it, so nothing was \
         changed."
    )]
    Changed(Service),
    #[error("This account no longer exists.")]
    NoAccount,
}

fn rejected(service: Service) -> String {
    match service {
        Service::Binance => "Binance did not accept this key. Check the API key and its secret \
                             key. If the key is restricted to IP addresses, it must list the \
                             addresses that the API keys page shows."
            .to_owned(),
        provider => format!(
            "{provider} did not accept this key. Check that it is whole, still active, and \
             allowed to list models."
        ),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("database: {0}")]
    Database(#[from] DbErr),
    #[error("credential cipher: {0}")]
    Cipher(#[from] CipherError),
    /// Stored credentials that no key of the configuration file opens.
    #[error("{}", unreadable(*count, *with_previous))]
    Unreadable { count: u64, with_previous: bool },
    #[error("{0}")]
    Internal(String),
}

/// The message names the settings, never a value (CFG-005).
fn unreadable(count: u64, with_previous: bool) -> String {
    let tried = if with_previous {
        "neither `security.master_key` nor `security.previous_master_key` opens them"
    } else {
        "`security.master_key` does not open them"
    };
    format!(
        "stored credentials that cannot be read: {count}; {tried}. Put the key they were stored \
         with back in `security.master_key`, or, to change the master key, in \
         `security.previous_master_key`"
    )
}

/// A credential in the clear: what its service is given. It is wiped from
/// memory when it is dropped, and cannot be printed.
#[derive(Debug)]
pub enum Plain {
    Exchange(ApiKeys),
    Provider(Secret),
}

/// A credential as it is encrypted.
#[derive(Serialize)]
struct Encoded<'a> {
    key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    secret: Option<&'a str>,
}

/// A credential as it was encrypted. Its parts are secrets from the moment
/// they are read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decoded {
    key: Secret,
    #[serde(default)]
    secret: Option<Secret>,
}

impl Plain {
    /// The part that the masked form is made of. A secret key has none.
    fn key(&self) -> &Secret {
        match self {
            Self::Exchange(keys) => &keys.key,
            Self::Provider(key) => key,
        }
    }

    fn encode(&self) -> Result<Zeroizing<Vec<u8>>, Error> {
        let encoded = match self {
            Self::Exchange(keys) => Encoded {
                key: keys.key.expose(),
                secret: Some(keys.secret.expose()),
            },
            Self::Provider(key) => Encoded {
                key: key.expose(),
                secret: None,
            },
        };
        // With room for all of it: the bytes are written where they stay, so
        // that no copy is left behind where the wiping does not reach.
        let mut bytes = Zeroizing::new(Vec::with_capacity(ENCODED_ROOM));
        serde_json::to_writer(&mut *bytes, &encoded)
            .map_err(|_| Error::Internal("a credential could not be encoded".to_owned()))?;
        Ok(bytes)
    }

    /// The error tells nothing of the bytes: they are a secret.
    fn decode(service: Service, bytes: &[u8]) -> Result<Self, Error> {
        let malformed = || Error::Internal(format!("the stored {service} key has not its form"));
        let Decoded { key, secret } = serde_json::from_slice(bytes).map_err(|_| malformed())?;
        match (service.provider(), secret) {
            (None, Some(secret)) => Ok(Self::Exchange(ApiKeys { key, secret })),
            (Some(_), None) => Ok(Self::Provider(key)),
            _ => Err(malformed()),
        }
    }
}

/// What Binance says of a key that it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Access {
    /// What the key may do (KEY-007).
    key: KeyPermissions,
    /// Whether its Futures account is in one-way position mode (EXC-006).
    /// None for a key that may not trade on Futures, and where the mode
    /// could not be read.
    one_way: Option<bool>,
}

/// What a service tells of a key that it accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Told {
    /// Binance: what the key may do.
    Exchange(Access),
    /// A provider: the models that it offers to the key.
    Provider(Vec<String>),
}

impl Told {
    fn access(&self) -> Option<Access> {
        match self {
            Self::Exchange(access) => Some(*access),
            Self::Provider(_) => None,
        }
    }

    /// The models as the database holds them.
    fn models(&self) -> Option<Value> {
        match self {
            Self::Exchange(_) => None,
            Self::Provider(models) => Some(json!(models)),
        }
    }
}

/// What a check of a key found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    /// The service accepts the key.
    Valid(Told),
    Invalid(Refusal),
    /// The service could not be asked. This says nothing about the key.
    Unknown,
}

/// What [`save`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    /// A credential for the service was stored before.
    pub replaced: bool,
    /// Running agents on a market that the new key may not trade on.
    pub agents_paused: u64,
}

/// What [`check`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checked {
    Valid { agents_paused: u64 },
    Invalid { reason: Refusal, agents_paused: u64 },
}

/// Why an agent is paused.
#[derive(Debug, Clone, Copy)]
enum Cause<'a> {
    Deleted,
    Invalid,
    /// The key may not trade on these markets.
    CannotTrade(&'a [MarketType]),
    /// The Futures account of the key is in hedge mode (EXC-006).
    HedgeMode,
}

impl Cause<'_> {
    /// The cause as the audit trail names it.
    fn name(self) -> &'static str {
        match self {
            Self::Deleted => "credential_deleted",
            Self::Invalid => "credential_invalid",
            Self::CannotTrade(_) => "market_not_permitted",
            Self::HedgeMode => "hedge_mode",
        }
    }
}

/// Checks the key that `user` submits for `service` and stores it in place
/// of the one before (KEY-006, KEY-009). For Binance, `secret` is the secret
/// key. A provider's key has none.
///
/// A key that did not pass its check is not stored.
pub async fn save(
    state: &AppState,
    user: &user::Model,
    service: Service,
    key: &Secret,
    secret: &Secret,
    now: DateTime<Utc>,
) -> Result<Saved, Error> {
    let plain = submitted(service, key, secret)?;
    let told = match validate(state, user.id, service, &plain, now).await? {
        Verdict::Valid(told) => told,
        Verdict::Invalid(reason) => return Err(reason.into()),
        Verdict::Unknown => return Err(Refusal::Unreachable(service).into()),
    };
    let access = told.access();
    let binding = Binding {
        user_id: user.id,
        service,
    };
    let master_key = &state.settings.security.master_key;
    let sealed = cipher::seal(master_key, binding, &plain.encode()?)?;
    let masked = mask(plain.key().expose());
    // The check is over, and so is the need for the key (KEY-005).
    drop(plain);

    let transaction = state.db.begin().await?;
    hold_account(&transaction, user.id).await?;
    let replaced = find(&transaction, user.id, service).await?.is_some();
    let stored = credential::ActiveModel {
        user_id: Set(user.id),
        service: Set(service),
        ciphertext: Set(sealed.ciphertext),
        nonce: Set(sealed.nonce),
        masked: Set(masked),
        validation_state: Set(ValidationState::Valid),
        validated_at: Set(Some(now)),
        spot_trading: Set(access.map(|access| access.key.spot_trading)),
        futures_trading: Set(access.map(|access| access.key.futures_trading)),
        ip_restricted: Set(access.map(|access| access.key.ip_restricted)),
        one_way: Set(access.and_then(|access| access.one_way)),
        models: Set(told.models()),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    // One credential for each service: the row that is there is replaced,
    // also if another request stored it since it was looked for.
    let replace = OnConflict::columns([credential::Column::UserId, credential::Column::Service])
        .update_columns([
            credential::Column::Ciphertext,
            credential::Column::Nonce,
            credential::Column::Masked,
            credential::Column::ValidationState,
            credential::Column::ValidatedAt,
            credential::Column::SpotTrading,
            credential::Column::FuturesTrading,
            credential::Column::IpRestricted,
            credential::Column::OneWay,
            credential::Column::Models,
            credential::Column::UpdatedAt,
        ])
        .to_owned();
    credential::Entity::insert(stored)
        .on_conflict(replace)
        .exec(&transaction)
        .await?;
    let actor = Some(user.id);
    let agents_paused = pause_unserved(&transaction, user.id, service, access, actor, now).await?;
    let details = json!({ "user": user.id, "service": service.slug(), "replaced": replaced });
    audit::record(&transaction, actor, "credential_saved", Some(details), now).await?;
    transaction.commit().await?;
    Ok(Saved {
        replaced,
        agents_paused,
    })
}

/// Checks the stored credential of `user` for `service` again (KEY-006).
///
/// A key that is no longer accepted, or that can now withdraw, is marked
/// invalid, and the agents that depend on it are paused (KEY-009). If the
/// service cannot be asked, nothing changes. Nor does anything change if the
/// key was replaced or deleted while its service was asked: what was found
/// is not about what is stored now.
pub async fn check(
    state: &AppState,
    user: &user::Model,
    service: Service,
    now: DateTime<Utc>,
) -> Result<Checked, Error> {
    let Some(stored) = find(&state.db, user.id, service).await? else {
        return Err(Refusal::NotStored(service).into());
    };
    let asked = with_keys(state, &stored, async |plain| {
        validate(state, user.id, service, plain, now).await
    });
    let actor = Some(user.id);
    match asked.await?? {
        Verdict::Valid(told) => {
            let access = told.access();
            let transaction = state.db.begin().await?;
            hold_account(&transaction, user.id).await?;
            let found = this_value(&stored)
                .col_expr(
                    credential::Column::ValidationState,
                    Expr::value(ValidationState::Valid),
                )
                .col_expr(credential::Column::ValidatedAt, Expr::value(Some(now)))
                .col_expr(
                    credential::Column::SpotTrading,
                    Expr::value(access.map(|access| access.key.spot_trading)),
                )
                .col_expr(
                    credential::Column::FuturesTrading,
                    Expr::value(access.map(|access| access.key.futures_trading)),
                )
                .col_expr(
                    credential::Column::IpRestricted,
                    Expr::value(access.map(|access| access.key.ip_restricted)),
                )
                .col_expr(
                    credential::Column::OneWay,
                    Expr::value(access.and_then(|access| access.one_way)),
                )
                .col_expr(credential::Column::Models, Expr::value(told.models()))
                .col_expr(credential::Column::UpdatedAt, Expr::value(now))
                .exec(&transaction)
                .await?
                .rows_affected;
            if found == 0 {
                return Err(Refusal::Changed(service).into());
            }
            let agents_paused =
                pause_unserved(&transaction, user.id, service, access, actor, now).await?;
            if stored.validation_state != ValidationState::Valid {
                let details = json!({ "user": user.id, "service": service.slug() });
                audit::record(&transaction, actor, "credential_valid", Some(details), now).await?;
            }
            transaction.commit().await?;
            Ok(Checked::Valid { agents_paused })
        }
        Verdict::Invalid(reason) => {
            let agents_paused = found_invalid(state, &stored, reason, actor, now).await?;
            Ok(Checked::Invalid {
                reason,
                agents_paused,
            })
        }
        Verdict::Unknown => Err(Refusal::Unreachable(service).into()),
    }
}

/// Records that the stored credential `stored` is not valid, for `reason`
/// (KEY-009): every running agent that depends on it is paused, and the user
/// is notified (NTF-001). Returns how many agents were paused.
///
/// Whatever is refused the key by its service calls this, with the
/// credential it read the key from. `actor` is the user whose action found
/// it out, or nobody.
///
/// - A credential is found invalid once: of one that is known to be invalid,
///   the time of the check changes, and an agent that runs with it all the
///   same is paused. The user is not told again that the key is invalid.
/// - A key that was replaced or deleted since `stored` was read is refused
///   as [`Refusal::Changed`], and nothing changes: a key that fails is the
///   reason to store another, and that one is not the one that failed.
pub async fn found_invalid(
    state: &AppState,
    stored: &credential::Model,
    reason: Refusal,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<u64, Error> {
    let (user_id, service) = (stored.user_id, stored.service);
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user_id).await?;
    let checked =
        || this_value(stored).col_expr(credential::Column::ValidatedAt, Expr::value(Some(now)));
    // Decided by the database, so that two calls that notice it at the same
    // time pause and notify once.
    let newly_invalid = checked()
        .col_expr(
            credential::Column::ValidationState,
            Expr::value(ValidationState::Invalid),
        )
        .col_expr(credential::Column::UpdatedAt, Expr::value(now))
        .filter(credential::Column::ValidationState.ne(ValidationState::Invalid))
        .exec(&transaction)
        .await?
        .rows_affected;
    if newly_invalid == 0 {
        let known_invalid = checked().exec(&transaction).await?.rows_affected;
        if known_invalid == 0 {
            return Err(Refusal::Changed(service).into());
        }
        // Known to be invalid, and told so already. An agent that runs with
        // it all the same is paused: none runs with a key that is refused.
        let agents_paused =
            pause_dependents(&transaction, user_id, service, Cause::Invalid, actor, now).await?;
        transaction.commit().await?;
        return Ok(agents_paused);
    }

    let agents_paused =
        pause_dependents(&transaction, user_id, service, Cause::Invalid, actor, now).await?;
    let message = format!("Your {service} key is no longer valid. {reason}");
    let event = notification::Event::CredentialInvalid;
    notify(&transaction, user_id, None, event, message, now).await?;
    let details = json!({
        "user": user_id,
        "service": service.slug(),
        "agents_paused": agents_paused,
    });
    audit::record(
        &transaction,
        actor,
        "credential_invalid",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(agents_paused)
}

/// Deletes the credential of `user` for `service` (KEY-009). Every running
/// agent that depends on it is paused, and the user is notified. Returns how
/// many agents were paused.
pub async fn delete(
    state: &AppState,
    user: &user::Model,
    service: Service,
    now: DateTime<Utc>,
) -> Result<u64, Error> {
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user.id).await?;
    let deleted = credential::Entity::delete_many()
        .filter(credential::Entity::OWNER.eq(user.id))
        .filter(credential::Column::Service.eq(service))
        .exec(&transaction)
        .await?
        .rows_affected;
    if deleted == 0 {
        return Err(Refusal::NotStored(service).into());
    }
    let actor = Some(user.id);
    let agents_paused =
        pause_dependents(&transaction, user.id, service, Cause::Deleted, actor, now).await?;
    let details = json!({
        "user": user.id,
        "service": service.slug(),
        "agents_paused": agents_paused,
    });
    audit::record(
        &transaction,
        actor,
        "credential_deleted",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(agents_paused)
}

/// Runs `call` with the stored credential `stored` in the clear (KEY-005).
///
/// This is the only way to a stored key. The key is decrypted in memory,
/// exists while `call` runs and is wiped when `call` is done. `call` gives
/// it to the service it belongs to and to nothing else (KEY-004).
pub async fn with_keys<T>(
    state: &AppState,
    stored: &credential::Model,
    call: impl AsyncFnOnce(&Plain) -> T,
) -> Result<T, Error> {
    let plain = open(&state.settings.security.master_key, stored)?;
    Ok(call(&plain).await)
}

/// Brings the stored credentials in line with the master key of the
/// configuration file, at start-up (KEY-010). Returns how many were stored
/// again.
///
/// A credential that only `security.previous_master_key` opens is encrypted
/// again with `security.master_key`, all of them together or none. A
/// credential that no key of the file opens stops the start: the file holds
/// the wrong key, and serving with it would lose what users stored.
pub async fn apply_master_key(state: &AppState, now: DateTime<Utc>) -> Result<u64, Error> {
    let security = &state.settings.security;
    let previous = security.previous_master_key.as_ref();
    let mut stale = Vec::new();
    let mut unreadable = 0;
    let mut after = 0;
    loop {
        let batch = credential::Entity::find()
            .filter(credential::Column::Id.gt(after))
            .order_by_asc(credential::Column::Id)
            .limit(BATCH)
            .all(&state.db)
            .await?;
        let Some(last) = batch.last() else {
            break;
        };
        after = last.id;
        for stored in &batch {
            let binding = binding_of(stored);
            let opens = |key| cipher::open(key, binding, &stored.ciphertext, &stored.nonce);
            if opens(&security.master_key).is_ok() {
                continue;
            }
            match previous.map(opens) {
                // In the clear only to be encrypted again.
                Some(Ok(plain)) => {
                    let sealed = cipher::seal(&security.master_key, binding, &plain)?;
                    stale.push((stored.id, sealed));
                }
                _ => unreadable += 1,
            }
        }
    }
    if unreadable > 0 {
        return Err(Error::Unreadable {
            count: unreadable,
            with_previous: previous.is_some(),
        });
    }
    if stale.is_empty() {
        if previous.is_some() {
            tracing::info!(
                "every stored credential is encrypted with `security.master_key`; \
                 `security.previous_master_key` is no longer needed and can be emptied"
            );
        }
        return Ok(0);
    }

    let transaction = state.db.begin().await?;
    let count = stale.len() as u64;
    for (id, sealed) in stale {
        credential::Entity::update_many()
            .col_expr(
                credential::Column::Ciphertext,
                Expr::value(sealed.ciphertext),
            )
            .col_expr(credential::Column::Nonce, Expr::value(sealed.nonce))
            .col_expr(credential::Column::UpdatedAt, Expr::value(now))
            .filter(credential::Column::Id.eq(id))
            .exec(&transaction)
            .await?;
    }
    let details = json!({ "credentials": count });
    audit::record(
        &transaction,
        None,
        "credentials_reencrypted",
        Some(details),
        now,
    )
    .await?;
    transaction.commit().await?;
    // Not named `credentials`: a value of that name is a secret to the log.
    tracing::info!(
        count,
        "stored credentials encrypted again with `security.master_key`; \
         `security.previous_master_key` can be emptied now"
    );
    Ok(count)
}

/// What is kept of a key to tell it from another once it is stored (KEY-003),
/// and all of it that a page can show: its first and last four characters, fewer of a short key, and none of a very short one. The
/// keys of the five services are longer than any of these.
pub fn mask(key: &str) -> String {
    let characters: Vec<char> = key.chars().collect();
    let shown = match characters.len() {
        0..12 => 0,
        12..16 => 2,
        _ => 4,
    };
    let first: String = characters[..shown].iter().collect();
    let last: String = characters[characters.len() - shown..].iter().collect();
    format!("{first}…{last}")
}

/// The credential that is submitted for `service`, in the form its service
/// takes it.
fn submitted(service: Service, key: &Secret, secret: &Secret) -> Result<Plain, Refusal> {
    let key = shaped(key, Refusal::NoKey)?;
    match service.provider() {
        None => Ok(Plain::Exchange(ApiKeys {
            key,
            secret: shaped(secret, Refusal::NoSecret)?,
        })),
        Some(_) => Ok(Plain::Provider(key)),
    }
}

/// A key as it is pasted, without the white space around it. `missing` is
/// the answer to none at all. A key is made of visible ASCII characters:
/// that is what a request header can carry.
fn shaped(given: &Secret, missing: Refusal) -> Result<Secret, Refusal> {
    let text = given.expose().trim();
    if text.is_empty() {
        return Err(missing);
    }
    if text.len() > LONGEST_KEY || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Refusal::Shape);
    }
    Ok(Secret::new(text))
}

/// Asks the service of a credential whether it accepts it, with a request
/// that changes nothing there (KEY-006). For Binance the answer also tells
/// what the key may do (KEY-007), and a key that trades on Futures is asked
/// for the position mode of its account (EXC-006).
async fn validate(
    state: &AppState,
    user_id: i64,
    service: Service,
    plain: &Plain,
    now: DateTime<Utc>,
) -> Result<Verdict, Error> {
    match (plain, service.provider()) {
        (Plain::Exchange(keys), None) => Ok(match state.exchange.key_permissions(keys).await {
            Ok(key) if key.withdrawals => Verdict::Invalid(Refusal::CanWithdraw),
            Ok(key) if !key.spot_trading && !key.futures_trading => {
                Verdict::Invalid(Refusal::CannotTrade)
            }
            Ok(key) => {
                // The mode is read and never changed. Where it cannot be
                // read it is unknown, and is read again before an entry.
                let one_way = if key.futures_trading {
                    let read = state.exchange.one_way_mode(keys).await;
                    if let Err(error) = &read {
                        tracing::warn!(user = user_id, %error, "the position mode of a key could not be read");
                    }
                    read.ok()
                } else {
                    None
                };
                Verdict::Valid(Told::Exchange(Access { key, one_way }))
            }
            Err(ExchangeError::Auth) => Verdict::Invalid(Refusal::Rejected(service)),
            Err(error) => {
                tracing::warn!(user = user_id, %error, "the exchange could not be asked about a key");
                Verdict::Unknown
            }
        }),
        (Plain::Provider(key), Some(provider)) => {
            let asked = ask_provider(state, user_id, provider, key, now);
            // Whatever is logged during the call carries the provider
            // (LOG-003).
            asked
                .instrument(tracing::info_span!("credential_check", provider = %provider))
                .await
        }
        _ => Err(Error::Internal(format!(
            "a {service} key has not the form of one"
        ))),
    }
}

/// Lists the models of `provider` with the user's key: the provider answers
/// only to a key it accepts, and the call costs nothing. It is recorded as
/// an AI call made to validate (COST-001).
async fn ask_provider(
    state: &AppState,
    user_id: i64,
    provider: ProviderId,
    key: &Secret,
    now: DateTime<Utc>,
) -> Result<Verdict, Error> {
    let Some(adapter) = state.providers.get(&provider) else {
        return Err(Error::Internal(format!("no adapter for {provider}")));
    };
    let started = Instant::now();
    let listed = adapter.list_models(key).await;
    let response_ms = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
    let (verdict, outcome) = match listed {
        Ok(models) => {
            let models = models.into_iter().map(|model| model.id).collect();
            let valid = Verdict::Valid(Told::Provider(models));
            (valid, ai_call::Outcome::Succeeded)
        }
        Err(ProviderError::Auth) => (
            Verdict::Invalid(Refusal::Rejected(provider.into())),
            ai_call::Outcome::Failed,
        ),
        Err(error) => {
            tracing::warn!(user = user_id, %error, "the provider could not be asked about a key");
            let outcome = match error {
                ProviderError::Timeout => ai_call::Outcome::TimedOut,
                _ => ai_call::Outcome::Failed,
            };
            (Verdict::Unknown, outcome)
        }
    };
    ai_call::ActiveModel {
        user_id: Set(user_id),
        agent_id: Set(None),
        decision_id: Set(None),
        purpose: Set(ai_call::Purpose::Validation),
        role: Set(None),
        provider: Set(provider),
        provider_model_id: Set(None),
        // A list of models uses no tokens: the cost is known, and nothing.
        cost: Set(Some(Decimal::ZERO)),
        outcome: Set(outcome),
        called_at: Set(now),
        response_ms: Set(response_ms),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(verdict)
}

/// Holds the account of the user `user_id` as it is until the transaction
/// ends, so that it is not deleted meanwhile. An account that is deleted
/// already takes no credential and no change of one (ACC-007).
///
/// Every transaction that changes a credential starts here, and so does the
/// deletion of an account: they wait for each other in one order.
async fn hold_account(db: &impl ConnectionTrait, user_id: i64) -> Result<(), Error> {
    let account = user::Entity::find_by_id(user_id)
        .filter(user::Column::DeletedAt.is_null())
        .lock_shared()
        .one(db)
        .await?;
    match account {
        Some(_) => Ok(()),
        None => Err(Refusal::NoAccount.into()),
    }
}

/// An update of the stored value `stored`, and of no value that replaced it
/// since it was read: every stored value has a nonce of its own (KEY-002).
fn this_value(stored: &credential::Model) -> sea_orm::UpdateMany<credential::Entity> {
    credential::Entity::update_many()
        .filter(credential::Column::Id.eq(stored.id))
        .filter(credential::Column::Nonce.eq(stored.nonce.clone()))
}

fn binding_of(stored: &credential::Model) -> Binding {
    Binding {
        user_id: stored.user_id,
        service: stored.service,
    }
}

/// The stored credential `stored`, in the clear.
fn open(key: &MasterKey, stored: &credential::Model) -> Result<Plain, Error> {
    let bytes = cipher::open(key, binding_of(stored), &stored.ciphertext, &stored.nonce)?;
    Plain::decode(stored.service, &bytes)
}

async fn find(
    db: &impl ConnectionTrait,
    user_id: i64,
    service: Service,
) -> Result<Option<credential::Model>, DbErr> {
    credential::Entity::owned_by(user_id)
        .filter(credential::Column::Service.eq(service))
        .one(db)
        .await
}

/// Pauses the running Live agents on a market that the user's Binance key
/// may not trade on (KEY-007), and those on Futures if the account of the
/// key is in hedge mode (EXC-006). A provider's key has no such limit.
async fn pause_unserved(
    db: &impl ConnectionTrait,
    user_id: i64,
    service: Service,
    access: Option<Access>,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let Some(access) = access else {
        return Ok(0);
    };
    let unserved: Vec<MarketType> = [MarketType::Spot, MarketType::Futures]
        .into_iter()
        .filter(|market| !access.key.trades(*market))
        .collect();
    let mut paused = 0;
    if !unserved.is_empty() {
        let cause = Cause::CannotTrade(&unserved);
        paused += pause_dependents(db, user_id, service, cause, actor, now).await?;
    }
    if access.one_way == Some(false) {
        paused += pause_dependents(db, user_id, service, Cause::HedgeMode, actor, now).await?;
    }
    Ok(paused)
}

/// Records that the Futures account of the Binance key of the user
/// `user_id` is in hedge mode, as an entry found it (EXC-006): the running
/// Live agents on Futures are paused, and the user is notified of each.
/// Returns how many were paused.
///
/// The service reads the mode and never changes it: its user sets one-way
/// mode on Binance, and checks the key again.
pub async fn found_hedge_mode(
    state: &AppState,
    user_id: i64,
    now: DateTime<Utc>,
) -> Result<u64, Error> {
    let service = Service::Binance;
    let transaction = state.db.begin().await?;
    hold_account(&transaction, user_id).await?;
    credential::Entity::update_many()
        .col_expr(credential::Column::OneWay, Expr::value(Some(false)))
        .col_expr(credential::Column::UpdatedAt, Expr::value(now))
        .filter(credential::Entity::OWNER.eq(user_id))
        .filter(credential::Column::Service.eq(service))
        .exec(&transaction)
        .await?;
    let paused =
        pause_dependents(&transaction, user_id, service, Cause::HedgeMode, None, now).await?;
    transaction.commit().await?;
    Ok(paused)
}

/// Pauses every running agent of the user that depends on the credential
/// for `service`, and notifies the user of each (KEY-009, NTF-001). Returns
/// how many were paused.
///
/// - The Binance key: the Live agents. A Paper agent sends no order to the
///   exchange and reads only public data (EXC-002, EXC-011).
/// - A provider's key: the agents with a role on a model of that provider,
///   Paper and Live.
///
/// Each change of state is written to the audit trail with its time, cause
/// and actor (AGT-004).
async fn pause_dependents(
    db: &impl ConnectionTrait,
    user_id: i64,
    service: Service,
    cause: Cause<'_>,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let of_the_user = Condition::all().add(agent::Entity::OWNER.eq(user_id));
    let dependent = match service.provider() {
        None => {
            let live = of_the_user.add(agent::Column::Mode.eq(agent::Mode::Live));
            match cause {
                Cause::CannotTrade(markets) => {
                    live.add(agent::Column::MarketType.is_in(markets.iter().copied()))
                }
                Cause::HedgeMode => live.add(agent::Column::MarketType.eq(MarketType::Futures)),
                Cause::Deleted | Cause::Invalid => live,
            }
        }
        Some(provider) => {
            let with_a_role = role_assignment::Entity::find()
                .select_only()
                .column(role_assignment::Column::AgentId)
                .inner_join(provider_model::Entity)
                .filter(role_assignment::Entity::OWNER.eq(user_id))
                .filter(provider_model::Column::Provider.eq(provider))
                .into_query();
            of_the_user.add(agent::Column::Id.in_subquery(with_a_role))
        }
    };
    let pause = Pause {
        cause: cause.name(),
        about: Some(("service", json!(service.slug()))),
        actor,
    };
    let why = |agent: &agent::Model| match cause {
        Cause::Deleted => format!("your {service} key was deleted"),
        Cause::Invalid => format!("your {service} key is no longer valid"),
        Cause::CannotTrade(_) => {
            let market = agent.market_type;
            format!("your {service} key may not trade on the {market} market")
        }
        Cause::HedgeMode => format!(
            "your {service} Futures account is in hedge mode. Set it to one-way mode on \
             {service}, then check the key again"
        ),
    };
    let paused = agents::pause_running(db, dependent, &pause, why, now).await?;
    Ok(paused.len() as u64)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use base64::prelude::{BASE64_STANDARD, Engine as _};
    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{ActiveValue::NotSet, DatabaseConnection, PaginatorTrait};
    use serde_json::Value;

    use super::*;
    use crate::{
        config::{LogFormat, LogLevel, Settings},
        db::{entity::audit_event, testing},
        exchange::fake::{Answer as ExchangeAnswer, TRADING},
        logging,
        provider::{Role, fake::Answer as ProviderAnswer},
        testutil::{self, Fakes},
    };

    /// What the log writes for a secret.
    const MASKED: &str = "***";

    const KEY: &str = "vmPUZE6mv9SD5VNHk4HlWFsOr6aKE2zvsw0MuIgwCIPy6utIco14y7Ju91duEh8A";
    const SECRET: &str = "NhqPtmdSJYdKjVHjA7PZj4Mge3R5YNiP1e3UZjInClVN65XAbvqqM6A7H5fATj0j";
    const OTHER_KEY: &str = "Zq4fJm1xT8sYc0LwNb7VhUe3RkPd6GaXo9Ii2Hy5Ct1Mn8Bv4Kj7Sg0Wf3El6Du9";
    const OTHER_SECRET: &str = "Ld2Xp9Gs4Vk7Ty1Hn6Bc3Mf8Qj5Wr0Ze4Au7Io2Pe9Sx6Dv3Fb8Gn1Hm5Jk0Ll4Zc7";
    const PROVIDER_KEY: &str = "sk-test-0123456789abcdefghijklmnopqrstuv";

    use Service::Binance;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    fn later() -> DateTime<Utc> {
        now() + TimeDelta::hours(1)
    }

    fn secret(text: &str) -> Secret {
        Secret::new(text)
    }

    fn binance_keys(key: &str, secret_key: &str) -> Plain {
        Plain::Exchange(ApiKeys {
            key: secret(key),
            secret: secret(secret_key),
        })
    }

    /// Why `result` was refused.
    fn refusal<T>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            Err(error) => panic!("failed: {error}"),
            Ok(_) => panic!("was not refused"),
        }
    }

    fn holds(bytes: &[u8], part: &str) -> bool {
        bytes.windows(part.len()).any(|at| at == part.as_bytes())
    }

    /// KEY-003: only a masked form is shown.
    #[test]
    fn a_stored_key_is_shown_masked() {
        assert_eq!(mask(KEY), "vmPU…Eh8A");
        assert_eq!(mask(PROVIDER_KEY), "sk-t…stuv");
        assert_eq!(mask("0123456789abcdef"), "0123…cdef");
        // Of a short key, less. Of a very short one, nothing.
        assert_eq!(mask("0123456789abcde"), "01…de");
        assert_eq!(mask("0123456789ab"), "01…ab");
        assert_eq!(mask("0123456789a"), "…");
        assert_eq!(mask(""), "…");
        // At most half of a key is ever shown, and of a real one far less.
        for length in 0..80 {
            let key = "k".repeat(length);
            let shown = mask(&key).chars().count() - 1;
            assert!(shown * 2 <= length.max(1) + 4, "{length}");
            assert!(shown <= 8, "{length}");
        }
    }

    #[test]
    fn a_submitted_key_is_taken_as_it_was_pasted() {
        let pasted = submitted(
            Binance,
            &secret(&format!("  {KEY}\n")),
            &secret(&format!("\t{SECRET} ")),
        );
        let Ok(Plain::Exchange(keys)) = pasted else {
            panic!("{pasted:?}");
        };
        assert_eq!(keys.key.expose(), KEY);
        assert_eq!(keys.secret.expose(), SECRET);

        // A provider's key has no secret key: what is sent as one is dropped.
        let pasted = submitted(Service::Claude, &secret(PROVIDER_KEY), &secret("dropped"));
        let Ok(Plain::Provider(key)) = pasted else {
            panic!("{pasted:?}");
        };
        assert_eq!(key.expose(), PROVIDER_KEY);

        let refused = |service, key: &str, secret_key: &str| {
            let plain = submitted(service, &secret(key), &secret(secret_key));
            plain.map(|_| ()).unwrap_err()
        };
        assert_eq!(refused(Binance, "", SECRET), Refusal::NoKey);
        assert_eq!(refused(Binance, " \n", SECRET), Refusal::NoKey);
        assert_eq!(refused(Binance, KEY, ""), Refusal::NoSecret);
        assert_eq!(refused(Binance, KEY, "  "), Refusal::NoSecret);
        assert_eq!(refused(Service::Grok, "", ""), Refusal::NoKey);
        let too_long = "k".repeat(LONGEST_KEY + 1);
        for wrong in [
            "two words",
            "line\nbreak",
            "tab\there",
            "naïve-key-0123456789",
            "nul\0byte",
            too_long.as_str(),
        ] {
            assert_eq!(refused(Service::Gpt, wrong, ""), Refusal::Shape, "{wrong}");
            assert_eq!(refused(Binance, wrong, SECRET), Refusal::Shape, "{wrong}");
            assert_eq!(refused(Binance, KEY, wrong), Refusal::Shape, "{wrong}");
        }
        let longest = "k".repeat(LONGEST_KEY);
        assert!(submitted(Service::Gpt, &secret(&longest), &secret("")).is_ok());
    }

    /// KEY-004: a credential in the clear cannot be printed, and what does
    /// not decode tells nothing of what it holds.
    #[test]
    fn a_credential_is_encoded_whole_and_tells_nothing() {
        // Characters that the encoding has to escape.
        let awkward = r#"k"e\y/{}[]:,'<>&"#;
        let plain = binance_keys(awkward, SECRET);
        assert_eq!(
            format!("{plain:?}"),
            "Exchange(ApiKeys { key: Secret(***), secret: Secret(***) })"
        );
        let bytes = plain.encode().unwrap();
        let decoded = Plain::decode(Binance, &bytes);
        let Ok(Plain::Exchange(keys)) = decoded else {
            panic!("{decoded:?}");
        };
        assert_eq!(keys.key.expose(), awkward);
        assert_eq!(keys.secret.expose(), SECRET);

        let provider = Plain::Provider(secret(PROVIDER_KEY));
        assert_eq!(format!("{provider:?}"), "Provider(Secret(***))");
        let provider_bytes = provider.encode().unwrap();
        assert_eq!(
            provider_bytes.as_slice(),
            format!(r#"{{"key":"{PROVIDER_KEY}"}}"#).as_bytes()
        );
        let decoded = Plain::decode(Service::Claude, &provider_bytes);
        assert!(matches!(&decoded, Ok(Plain::Provider(key)) if key.expose() == PROVIDER_KEY));

        // The largest credential fits where it is written: the bytes are
        // never moved, so the wiping reaches all of them.
        let largest = "\"".repeat(LONGEST_KEY);
        let bytes = binance_keys(&largest, &largest).encode().unwrap();
        assert!(bytes.len() <= ENCODED_ROOM, "{}", bytes.len());
        assert_eq!(bytes.capacity(), ENCODED_ROOM);

        let binance_bytes = binance_keys(KEY, SECRET).encode().unwrap();
        for (service, bytes) in [
            // A key in the form of another service.
            (Binance, provider_bytes.as_slice()),
            (Service::Claude, binance_bytes.as_slice()),
            (Service::Claude, b"not json: hunter2".as_slice()),
            (
                Service::Claude,
                br#"{"key":"hunter2","extra":1}"#.as_slice(),
            ),
            (Service::Claude, br#"{"key":["hunter2"]}"#.as_slice()),
            (Service::Claude, b"".as_slice()),
        ] {
            let error = Plain::decode(service, bytes).unwrap_err().to_string();
            assert_eq!(error, format!("the stored {service} key has not its form"));
        }
    }

    /// A credential as a row of the database holds it: `plain`, sealed with
    /// `key` for the user `user_id`.
    fn row(key: &MasterKey, user_id: i64, service: Service, plain: &[u8]) -> credential::Model {
        let binding = Binding { user_id, service };
        let sealed = cipher::seal(key, binding, plain).unwrap();
        credential::Model {
            id: 1,
            user_id,
            service,
            ciphertext: sealed.ciphertext,
            nonce: sealed.nonce,
            masked: "…".to_owned(),
            validation_state: ValidationState::Valid,
            validated_at: Some(now()),
            spot_trading: None,
            futures_trading: None,
            ip_restricted: None,
            one_way: None,
            models: None,
            created_at: now(),
            updated_at: now(),
        }
    }

    /// The credential `stored`, as a service in `state` reads it.
    async fn opened(
        state: &AppState,
        stored: &credential::Model,
    ) -> Result<(String, String), Error> {
        let parts = async |plain: &Plain| match plain {
            Plain::Exchange(keys) => (
                keys.key.expose().to_owned(),
                keys.secret.expose().to_owned(),
            ),
            Plain::Provider(key) => (key.expose().to_owned(), String::new()),
        };
        with_keys(state, stored, parts).await
    }

    /// KEY-002, KEY-005, MNT-001: a stored credential is given to a call in
    /// the clear only as it was stored: under the master key of the
    /// configuration file, for its user and its service. Otherwise the call
    /// is not made, and what is told names no part of the credential.
    #[tokio::test]
    async fn a_stored_credential_opens_only_as_it_was_stored() {
        let state = testutil::state();
        let master_key = &state.settings.security.master_key;
        let keys = binance_keys(KEY, SECRET).encode().unwrap();
        let stored = row(master_key, 7, Binance, &keys);
        assert!(!holds(&stored.ciphertext, KEY) && !holds(&stored.ciphertext, SECRET));
        let read = opened(&state, &stored).await.unwrap();
        assert_eq!(read, (KEY.to_owned(), SECRET.to_owned()));
        let key = Plain::Provider(secret(PROVIDER_KEY)).encode().unwrap();
        let of_provider = row(master_key, 7, Service::Claude, &key);
        let read = opened(&state, &of_provider).await.unwrap();
        assert_eq!(read, (PROVIDER_KEY.to_owned(), String::new()));

        // Why the call was not made with `stored` in `state`.
        let unopened = async |state: &AppState, stored: &credential::Model| {
            let called = std::cell::Cell::new(false);
            let result = with_keys(state, stored, async |_| called.set(true)).await;
            assert!(!called.get(), "the call was made");
            let error = result.unwrap_err();
            let told = format!("{error} {error:?}");
            for part in [KEY, SECRET, PROVIDER_KEY, "hunter2"] {
                assert!(!told.contains(part), "{told}");
            }
            error
        };
        let another = |change: fn(&mut credential::Model)| {
            let mut row = stored.clone();
            change(&mut row);
            row
        };
        // The master key of another service, or of an earlier day.
        let elsewhere = restarted(&state, [5; 32], None);
        let mut closed = vec![unopened(&elsewhere, &stored).await];
        // The row of another user, or for another service: a value that
        // was copied onto another row.
        closed.push(unopened(&state, &another(|row| row.user_id = 8)).await);
        closed.push(unopened(&state, &another(|row| row.service = Service::Claude)).await);
        closed.push(unopened(&state, &another(|row| row.service = Service::Grok)).await);
        // A value or a nonce that was changed, cut or swapped.
        closed.push(unopened(&state, &another(|row| row.ciphertext[0] ^= 1)).await);
        closed.push(unopened(&state, &another(|row| row.nonce[0] ^= 1)).await);
        closed.push(unopened(&state, &another(|row| row.nonce.truncate(11))).await);
        closed.push(unopened(&state, &another(|row| row.ciphertext.truncate(40))).await);
        let swapped = credential::Model {
            nonce: of_provider.nonce.clone(),
            ..stored.clone()
        };
        closed.push(unopened(&state, &swapped).await);
        for error in &closed {
            assert!(
                matches!(error, Error::Cipher(CipherError::Open)),
                "{error:?}"
            );
            assert_eq!(
                error.to_string(),
                "credential cipher: the stored value does not open with this key"
            );
        }

        // What opens and is not a credential of the service.
        for (service, plain) in [
            (Binance, b"not json: hunter2".as_slice()),
            (Binance, br#"{"key":"hunter2"}"#.as_slice()),
            (Binance, br#"{"secret":"hunter2"}"#.as_slice()),
            (
                Service::Gpt,
                br#"{"key":"hunter2","secret":"hunter2"}"#.as_slice(),
            ),
            (Service::Gpt, br#"{"key":null}"#.as_slice()),
            (Service::Gpt, b"\xff\xfe hunter2".as_slice()),
        ] {
            let error = unopened(&state, &row(master_key, 7, service, plain)).await;
            assert!(matches!(error, Error::Internal(_)), "{error:?}");
            assert_eq!(
                error.to_string(),
                format!("the stored {service} key has not its form")
            );
        }
    }

    /// KEY-004, MNT-001: where a key could not be checked, the log names the
    /// user and the failure, and holds no part of the key: at the most
    /// verbose level, and though the log does not know the key as a secret.
    #[tokio::test]
    async fn a_key_that_could_not_be_checked_reaches_no_log() {
        let (state, fakes) = testutil::state_with_fakes();
        let mut settings = testutil::settings().logging;
        settings.level = LogLevel(tracing::Level::TRACE);
        let (subscriber, lines) = logging::testing::capture(&settings, LogFormat::Json, &[]);
        // The test runs on one thread, so this covers every call.
        let _logging = tracing::subscriber::set_default(subscriber);
        let keys = binance_keys(KEY, SECRET);
        let unreadable = || ExchangeError::Unavailable("HTTP 503".to_owned());
        let checks = async || {
            // The exchange does not answer.
            fakes.exchange.answer(ExchangeAnswer::Unreachable);
            let verdict = validate(&state, 7, Binance, &keys, now()).await.unwrap();
            assert_eq!(verdict, Verdict::Unknown);
            // It accepts the key, and does not tell the position mode.
            fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
            fakes.exchange.fail("one_way_mode", unreadable());
            let verdict = validate(&state, 7, Binance, &keys, now()).await.unwrap();
            let access = Access {
                key: TRADING,
                one_way: None,
            };
            assert_eq!(verdict, Verdict::Valid(Told::Exchange(access)));
            // It rejects the key: that is told to the user, and not logged.
            fakes.exchange.answer(ExchangeAnswer::Rejected);
            let verdict = validate(&state, 7, Binance, &keys, now()).await.unwrap();
            assert_eq!(verdict, Verdict::Invalid(Refusal::Rejected(Binance)));
        };
        // Once to make the places that log known, and once more.
        checks().await;
        tracing::callsite::rebuild_interest_cache();
        let before = lines.all().len();
        checks().await;

        let entries = lines.json().split_off(before);
        let told: Vec<_> = entries
            .iter()
            .map(|entry| (entry["message"].as_str().unwrap(), &entry["user"]))
            .collect();
        let user = json!(7);
        assert_eq!(
            told,
            [
                ("the exchange could not be asked about a key", &user),
                ("the position mode of a key could not be read", &user),
            ]
        );
        assert_eq!(entries[0]["error"], "exchange unavailable: HTTP 503");
        // The exchange was given the key each time, and the log never.
        let given = (KEY.to_owned(), SECRET.to_owned());
        assert!(fakes.exchange.asked_with().contains(&given));
        for line in lines.all() {
            for part in [
                KEY,
                SECRET,
                &KEY[..8],
                &SECRET[..8],
                &KEY[56..],
                &SECRET[56..],
            ] {
                assert!(!line.contains(part), "{line}");
            }
        }
    }

    /// KEY-003, MNT-001: the masked form is made of the API key. Of a secret
    /// key nothing is ever shown.
    #[test]
    fn the_masked_form_is_made_of_the_api_key() {
        let keys = binance_keys(KEY, SECRET);
        assert_eq!(keys.key().expose(), KEY);
        let masked = mask(keys.key().expose());
        assert_eq!(masked, "vmPU…Eh8A");
        for shown in masked.split('…') {
            assert!(!SECRET.contains(shown), "{shown}");
        }
        let provider = Plain::Provider(secret(PROVIDER_KEY));
        assert_eq!(provider.key().expose(), PROVIDER_KEY);
        // The two parts the other way round: still of the first.
        let turned = binance_keys(SECRET, KEY);
        assert_eq!(mask(turned.key().expose()), "NhqP…Tj0j");
    }

    /// KEY-006, KEY-007: Binance is asked what a key may do. A key must be
    /// able to trade and must not be able to withdraw.
    #[tokio::test]
    async fn a_binance_key_must_trade_and_must_not_withdraw() {
        let (state, fakes) = testutil::state_with_fakes();
        let plain = binance_keys(KEY, SECRET);
        let spot_only = KeyPermissions {
            futures_trading: false,
            ip_restricted: false,
            ..TRADING
        };
        let can_withdraw = KeyPermissions {
            withdrawals: true,
            ..TRADING
        };
        let reads_only = KeyPermissions {
            spot_trading: false,
            futures_trading: false,
            ..TRADING
        };
        for (answer, verdict) in [
            (
                ExchangeAnswer::Permissions(TRADING),
                // EXC-006: a key that trades on Futures is asked for the
                // position mode of its account.
                Verdict::Valid(Told::Exchange(Access {
                    key: TRADING,
                    one_way: Some(true),
                })),
            ),
            (
                ExchangeAnswer::Permissions(spot_only),
                Verdict::Valid(Told::Exchange(Access {
                    key: spot_only,
                    one_way: None,
                })),
            ),
            (
                ExchangeAnswer::Permissions(can_withdraw),
                Verdict::Invalid(Refusal::CanWithdraw),
            ),
            (
                ExchangeAnswer::Permissions(reads_only),
                Verdict::Invalid(Refusal::CannotTrade),
            ),
            (
                ExchangeAnswer::Rejected,
                Verdict::Invalid(Refusal::Rejected(Binance)),
            ),
            // An exchange that cannot be asked says nothing about the key.
            (ExchangeAnswer::Unreachable, Verdict::Unknown),
        ] {
            fakes.exchange.answer(answer);
            let found = validate(&state, 7, Binance, &plain, now()).await;
            assert_eq!(found.unwrap(), verdict, "{answer:?}");
        }
        // Each answer was asked for once with the keys, and the key that
        // trades on Futures once more, for its position mode.
        assert_eq!(fakes.exchange.asked_with().len(), 7);
        assert_eq!(
            fakes.exchange.asked_with()[0],
            (KEY.to_owned(), SECRET.to_owned())
        );

        // A key goes to the service it belongs to and to no other (KEY-004).
        let misplaced = validate(&state, 7, Service::Claude, &plain, now()).await;
        assert!(
            matches!(misplaced, Err(Error::Internal(_))),
            "{misplaced:?}"
        );
        // Each answer was asked for once with the keys, and the key that
        // trades on Futures once more, for its position mode.
        assert_eq!(fakes.exchange.asked_with().len(), 7);
        assert!(
            fakes
                .providers
                .values()
                .all(|fake| fake.asked_with().is_empty())
        );
    }

    #[test]
    fn a_refusal_says_what_to_do() {
        assert_eq!(
            Refusal::Rejected(Service::Gpt).to_string(),
            "GPT did not accept this key. Check that it is whole, still active, and allowed to \
             list models."
        );
        let binance = Refusal::Rejected(Binance).to_string();
        assert!(
            binance.starts_with("Binance did not accept this key."),
            "{binance}"
        );
        assert!(binance.contains("IP addresses"), "{binance}");
        assert_eq!(
            Refusal::Unreachable(Service::Grok).to_string(),
            "Grok could not be asked about the key just now, so nothing was changed. Try again \
             in a moment."
        );
        assert_eq!(
            Refusal::NotStored(Binance).to_string(),
            "No Binance key is stored."
        );
        assert!(
            Refusal::Shape
                .to_string()
                .contains("at most 512 characters")
        );

        // What stops a start names the settings and no value (CFG-005).
        let one_key = Error::Unreadable {
            count: 3,
            with_previous: false,
        };
        assert!(
            one_key.to_string().starts_with(
                "stored credentials that cannot be read: 3; `security.master_key` does not open \
                 them."
            ),
            "{one_key}"
        );
        let two_keys = Error::Unreadable {
            count: 1,
            with_previous: true,
        };
        assert!(
            two_keys
                .to_string()
                .contains("neither `security.master_key` nor `security.previous_master_key`"),
            "{two_keys}"
        );
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// A service on an empty database, and its test doubles.
    async fn service() -> (AppState, Fakes) {
        let (state, fakes) = testutil::state_with_fakes();
        let state = AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..state
        };
        (state, fakes)
    }

    /// The same service after a restart with other keys in the file.
    fn restarted(state: &AppState, master_key: [u8; 32], previous: Option<[u8; 32]>) -> AppState {
        let line = |name: &str, key: Option<[u8; 32]>| {
            let key = key.map(|key| BASE64_STANDARD.encode(key));
            format!("\n{name} = \"{}\"", key.unwrap_or_default())
        };
        let text = testutil::config_text()
            .replace(
                &line("master_key", Some(testutil::MASTER_KEY)),
                &line("master_key", Some(master_key)),
            )
            .replace(
                &line("previous_master_key", None),
                &line("previous_master_key", previous),
            );
        AppState {
            settings: Arc::new(Settings::parse(&text).unwrap()),
            ..state.clone()
        }
    }

    /// A user who owns a row of everything but a credential: an agent in
    /// Draft, on Paper, with the Strategist on a GPT model.
    async fn user(db: &DatabaseConnection, name: &str) -> testing::Seed {
        let seed = testing::seed(db, name, now()).await;
        credential::Entity::delete_many()
            .filter(credential::Entity::OWNER.eq(seed.user.id))
            .exec(db)
            .await
            .unwrap();
        seed
    }

    /// Another agent of the user, with no role assigned.
    async fn agent(
        db: &DatabaseConnection,
        owner: &testing::Seed,
        name: &str,
        market: MarketType,
        mode: agent::Mode,
        state: agent::State,
    ) -> agent::Model {
        let mut new = agent::ActiveModel::from(owner.agent.clone()).reset_all();
        new.id = NotSet;
        new.name = Set(name.to_owned());
        new.market_type = Set(market);
        new.mode = Set(mode);
        new.state = Set(state);
        new.insert(db).await.unwrap()
    }

    /// Gives a model of `provider` a role in `agent`.
    async fn assign(db: &DatabaseConnection, agent: &agent::Model, provider: ProviderId) {
        let model = provider_model::ActiveModel {
            provider: Set(provider),
            model_id: Set(format!("{provider}-test-{}", agent.id)),
            display_name: Set(format!("{provider} test")),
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
        .unwrap();
        let role = match provider {
            ProviderId::Claude => Role::RiskReviewer,
            ProviderId::Gemini => Role::MarketAnalyst,
            ProviderId::Gpt => Role::Strategist,
            ProviderId::Grok => Role::SentimentNewsAnalyst,
        };
        role_assignment::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            role: Set(role),
            provider_model_id: Set(model.id),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
    }

    async fn set_state(db: &DatabaseConnection, agent: &agent::Model, state: agent::State) {
        let mut changed: agent::ActiveModel = agent.clone().into();
        changed.state = Set(state);
        changed.update(db).await.unwrap();
    }

    async fn state_of(db: &DatabaseConnection, agent: &agent::Model) -> agent::State {
        let found = agent::Entity::find_by_id(agent.id).one(db).await.unwrap();
        found.expect("the agent exists").state
    }

    async fn stored(db: &DatabaseConnection, user_id: i64, service: Service) -> credential::Model {
        let found = find(db, user_id, service).await.unwrap();
        found.expect("the credential is stored")
    }

    /// What the user was notified of by this module, in a fixed order: the
    /// event, the agent and the message.
    async fn notified(
        db: &DatabaseConnection,
        user_id: i64,
    ) -> Vec<(notification::Event, Option<i64>, String)> {
        let events = [
            notification::Event::AgentPaused,
            notification::Event::CredentialInvalid,
        ];
        let mut notifications: Vec<_> = notification::Entity::owned_by(user_id)
            .filter(notification::Column::Event.is_in(events))
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|notification| {
                assert_eq!(notification.read_at, None);
                (
                    notification.event,
                    notification.agent_id,
                    notification.message,
                )
            })
            .collect();
        notifications.sort_by_key(|(_, agent, message)| (*agent, message.clone()));
        notifications
    }

    /// The audit trail of this module for `actor`: each action with its
    /// details, in a fixed order.
    async fn audited(db: &DatabaseConnection, actor: Option<i64>) -> Vec<(String, Value)> {
        let by = match actor {
            Some(id) => audit_event::Column::ActorUserId.eq(id),
            None => audit_event::Column::ActorUserId.is_null(),
        };
        let mut events: Vec<(i64, String, Value)> = audit_event::Entity::find()
            .filter(by)
            // What the seed of a user holds.
            .filter(audit_event::Column::Action.ne("sign_in"))
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| (event.id, event.action, event.details.unwrap_or_default()))
            .collect();
        // One statement pauses several agents, in no order of its own.
        events.sort_by_key(|(id, action, details)| {
            let agent = details["agent"].as_i64();
            (if action == "agent_paused" { 0 } else { *id }, agent)
        });
        events.sort_by_key(|(id, action, _)| if action == "agent_paused" { 0 } else { *id });
        events
            .into_iter()
            .map(|(_, action, details)| (action, details))
            .collect()
    }

    fn actions(events: &[(String, Value)]) -> Vec<&str> {
        events.iter().map(|(action, _)| action.as_str()).collect()
    }

    async fn save_binance(
        state: &AppState,
        owner: &testing::Seed,
        key: &str,
        secret_key: &str,
        at: DateTime<Utc>,
    ) -> Result<Saved, Error> {
        save(
            state,
            &owner.user,
            Binance,
            &secret(key),
            &secret(secret_key),
            at,
        )
        .await
    }

    async fn save_provider(
        state: &AppState,
        owner: &testing::Seed,
        provider: ProviderId,
        key: &str,
    ) -> Result<Saved, Error> {
        let service = Service::from(provider);
        save(
            state,
            &owner.user,
            service,
            &secret(key),
            &secret(""),
            now(),
        )
        .await
    }

    /// KEY-001, KEY-002, KEY-003, KEY-006: a Binance key is checked, stored
    /// encrypted and masked. KEY-009: saving again replaces it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_binance_key_is_checked_encrypted_and_stored() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;

        // A key that trades on Spot only and works from any address.
        let spot_only = KeyPermissions {
            futures_trading: false,
            ip_restricted: false,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(spot_only));
        let pasted = format!("  {KEY}\n");
        let saved = save_binance(&state, &ada, &pasted, SECRET, now()).await;
        let new = Saved {
            replaced: false,
            agents_paused: 0,
        };
        assert_eq!(saved.unwrap(), new);
        // Binance was asked about the key as it is, and nobody else was.
        assert_eq!(
            fakes.exchange.asked_with(),
            [(KEY.to_owned(), SECRET.to_owned())]
        );
        assert!(
            fakes
                .providers
                .values()
                .all(|fake| fake.asked_with().is_empty())
        );

        let first = stored(db, ada.user.id, Binance).await;
        assert_eq!(first.masked, "vmPU…Eh8A");
        assert_eq!(first.validation_state, ValidationState::Valid);
        assert_eq!(first.validated_at, Some(now()));
        assert_eq!(
            (
                first.spot_trading,
                first.futures_trading,
                first.ip_restricted
            ),
            (Some(true), Some(false), Some(false))
        );
        assert_eq!((first.created_at, first.updated_at), (now(), now()));

        // What is stored is not the key, and opens to it with the master key
        // of the file only.
        assert_eq!(first.nonce.len(), cipher::NONCE_LENGTH);
        for part in [KEY, SECRET, &KEY[..8], &SECRET[SECRET.len() - 8..]] {
            assert!(!holds(&first.ciphertext, part), "{part}");
        }
        let row = testing::lines(db, "SELECT credentials::text FROM credentials").await;
        assert!(!row[0].contains(KEY) && !row[0].contains(SECRET), "{row:?}");
        let keys = (KEY.to_owned(), SECRET.to_owned());
        assert_eq!(opened(&state, &first).await.unwrap(), keys);
        let with_another_key = restarted(&state, [8; 32], None);
        let unread = opened(&with_another_key, &first).await;
        assert!(
            matches!(unread, Err(Error::Cipher(CipherError::Open))),
            "{unread:?}"
        );
        // It is this user's and this service's: on another row it does not
        // open.
        let moved = credential::Model {
            user_id: ada.user.id + 1,
            ..first.clone()
        };
        assert!(opened(&state, &moved).await.is_err());

        // Another key replaces it, in the same row.
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        let saved = save_binance(&state, &ada, OTHER_KEY, OTHER_SECRET, later()).await;
        let replaced = Saved {
            replaced: true,
            agents_paused: 0,
        };
        assert_eq!(saved.unwrap(), replaced);
        let second = stored(db, ada.user.id, Binance).await;
        assert_eq!(second.id, first.id);
        assert_eq!(credential::Entity::find().count(db).await.unwrap(), 1);
        assert_eq!(second.masked, "Zq4f…6Du9");
        assert_ne!(second.ciphertext, first.ciphertext);
        assert_ne!(second.nonce, first.nonce);
        assert_eq!(
            (
                second.spot_trading,
                second.futures_trading,
                second.ip_restricted
            ),
            (Some(true), Some(true), Some(true))
        );
        assert_eq!((second.created_at, second.updated_at), (now(), later()));
        assert_eq!(second.validated_at, Some(later()));
        let keys = (OTHER_KEY.to_owned(), OTHER_SECRET.to_owned());
        assert_eq!(opened(&state, &second).await.unwrap(), keys);

        // KEY-002: the same key stored once more gets a nonce of its own.
        save_binance(&state, &ada, OTHER_KEY, OTHER_SECRET, later())
            .await
            .unwrap();
        let third = stored(db, ada.user.id, Binance).await;
        assert_ne!(third.nonce, second.nonce);
        assert_ne!(third.ciphertext, second.ciphertext);

        // SEC-009: credential changes are in the audit trail, without a key.
        let user = ada.user.id;
        let saved = |replaced: bool| {
            let details = json!({ "user": user, "service": "binance", "replaced": replaced });
            ("credential_saved".to_owned(), details)
        };
        assert_eq!(
            audited(db, Some(user)).await,
            [saved(false), saved(true), saved(true)]
        );
        assert_eq!(notified(db, user).await, []);
    }

    /// KEY-006, KEY-007: only a key that passed its check is stored. What
    /// was stored before stays as it was.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_key_that_fails_its_check_is_not_stored() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let bob = user(db, "bob").await;
        save_binance(&state, &ada, KEY, SECRET, now())
            .await
            .unwrap();
        let before = stored(db, ada.user.id, Binance).await;
        let (futures, live, running) = (
            MarketType::Futures,
            agent::Mode::Live,
            agent::State::Running,
        );
        let trading = agent(db, &ada, "Trading", futures, live, running).await;

        let can_withdraw = KeyPermissions {
            withdrawals: true,
            ..TRADING
        };
        let reads_only = KeyPermissions {
            spot_trading: false,
            futures_trading: false,
            ..TRADING
        };
        for (answer, why) in [
            (ExchangeAnswer::Rejected, Refusal::Rejected(Binance)),
            (
                ExchangeAnswer::Permissions(can_withdraw),
                Refusal::CanWithdraw,
            ),
            (
                ExchangeAnswer::Permissions(reads_only),
                Refusal::CannotTrade,
            ),
            (ExchangeAnswer::Unreachable, Refusal::Unreachable(Binance)),
        ] {
            fakes.exchange.answer(answer);
            // Replacing a key, and storing a first one.
            for owner in [&ada, &bob] {
                let refused = save_binance(&state, owner, OTHER_KEY, OTHER_SECRET, later()).await;
                assert_eq!(refusal(refused), why, "{answer:?}");
            }
            assert_eq!(stored(db, ada.user.id, Binance).await, before, "{answer:?}");
            assert_eq!(find(db, bob.user.id, Binance).await.unwrap(), None);
        }

        // What is not a key is not sent anywhere.
        let asked = fakes.exchange.asked_with().len();
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        for (key, secret_key, why) in [
            ("", SECRET, Refusal::NoKey),
            (KEY, " ", Refusal::NoSecret),
            ("two words", SECRET, Refusal::Shape),
            (KEY, "line\nbreak", Refusal::Shape),
        ] {
            let refused = save_binance(&state, &ada, key, secret_key, later()).await;
            assert_eq!(refusal(refused), why);
        }
        assert_eq!(fakes.exchange.asked_with().len(), asked);

        // Nothing else happened: the agent runs, nobody was notified, and
        // the trail holds the one key that was stored.
        assert_eq!(stored(db, ada.user.id, Binance).await, before);
        assert_eq!(state_of(db, &trading).await, agent::State::Running);
        assert_eq!(notified(db, ada.user.id).await, []);
        let trail = audited(db, Some(ada.user.id)).await;
        assert_eq!(actions(&trail), ["credential_saved"]);
        assert_eq!(audited(db, Some(bob.user.id)).await, []);
    }

    /// KEY-001, KEY-006: a provider's key is checked with a request to the
    /// provider that costs nothing. COST-001: the call is recorded.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_provider_key_is_checked_with_its_provider() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let claude = &fakes.providers[&ProviderId::Claude];

        let saved = save_provider(&state, &ada, ProviderId::Claude, PROVIDER_KEY).await;
        let new = Saved {
            replaced: false,
            agents_paused: 0,
        };
        assert_eq!(saved.unwrap(), new);
        // The key went to its provider, and to nobody else.
        assert_eq!(claude.asked_with(), [PROVIDER_KEY]);
        for (provider, fake) in &fakes.providers {
            let asked = usize::from(*provider == ProviderId::Claude);
            assert_eq!(fake.asked_with().len(), asked, "{provider}");
        }
        assert!(fakes.exchange.asked_with().is_empty());

        let first = stored(db, ada.user.id, Service::Claude).await;
        assert_eq!(first.masked, "sk-t…stuv");
        assert_eq!(first.validation_state, ValidationState::Valid);
        // What Binance tells of a key, a provider does not.
        assert_eq!(
            (
                first.spot_trading,
                first.futures_trading,
                first.ip_restricted
            ),
            (None, None, None)
        );
        // What it offers to the key is kept, for the page.
        let offers = first.models.as_ref().and_then(Value::as_array).unwrap();
        assert!(!offers.is_empty() && offers.iter().all(Value::is_string));
        assert!(!holds(&first.ciphertext, PROVIDER_KEY));
        let key = (PROVIDER_KEY.to_owned(), String::new());
        assert_eq!(opened(&state, &first).await.unwrap(), key);

        // A key that the provider refuses, and a provider that is not
        // reached: neither is stored.
        let other = "sk-test-other-0123456789abcdefghijklmnop";
        claude.answer(ProviderAnswer::Rejected);
        let refused = save_provider(&state, &ada, ProviderId::Claude, other).await;
        assert_eq!(refusal(refused), Refusal::Rejected(Service::Claude));
        claude.answer(ProviderAnswer::Unreachable);
        let refused = save_provider(&state, &ada, ProviderId::Claude, other).await;
        assert_eq!(refusal(refused), Refusal::Unreachable(Service::Claude));
        assert_eq!(stored(db, ada.user.id, Service::Claude).await, first);

        // Each provider has a key of its own.
        save_provider(&state, &ada, ProviderId::Gemini, other)
            .await
            .unwrap();
        assert_eq!(fakes.providers[&ProviderId::Gemini].asked_with(), [other]);
        assert_eq!(
            stored(db, ada.user.id, Service::Gemini).await.masked,
            "sk-t…mnop"
        );
        assert_eq!(stored(db, ada.user.id, Service::Claude).await, first);
        assert_eq!(credential::Entity::find().count(db).await.unwrap(), 2);

        // Every call is recorded as one made to validate, at no cost.
        let calls = ai_call::Entity::find()
            .filter(ai_call::Column::Purpose.eq(ai_call::Purpose::Validation))
            .order_by_asc(ai_call::Column::Id)
            .all(db)
            .await
            .unwrap();
        let recorded: Vec<_> = calls
            .iter()
            .map(|call| (call.provider, call.outcome))
            .collect();
        assert_eq!(
            recorded,
            [
                (ProviderId::Claude, ai_call::Outcome::Succeeded),
                (ProviderId::Claude, ai_call::Outcome::Failed),
                (ProviderId::Claude, ai_call::Outcome::TimedOut),
                (ProviderId::Gemini, ai_call::Outcome::Succeeded),
            ]
        );
        for call in calls {
            assert_eq!(call.user_id, ada.user.id);
            assert_eq!(
                (call.agent_id, call.decision_id, call.role),
                (None, None, None)
            );
            assert_eq!(call.provider_model_id, None);
            assert_eq!(call.cost, Some(Decimal::ZERO));
            assert_eq!(call.called_at, now());
        }
    }

    /// KEY-009, NTF-001: a Binance key that is found invalid pauses the
    /// user's running Live agents and notifies the user.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_binance_key_found_invalid_pauses_the_live_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let bob = user(db, "bob").await;
        save_binance(&state, &ada, KEY, SECRET, now())
            .await
            .unwrap();
        save_binance(&state, &bob, OTHER_KEY, OTHER_SECRET, now())
            .await
            .unwrap();

        use MarketType::{Futures, Spot};
        use agent::{Mode::Live, Mode::Paper, State::Paused, State::Running, State::Stopped};
        let live_futures = agent(db, &ada, "Live futures", Futures, Live, Running).await;
        let live_spot = agent(db, &ada, "Live spot", Spot, Live, Running).await;
        let paper = agent(db, &ada, "Paper", Futures, Paper, Running).await;
        let stopped = agent(db, &ada, "Stopped", Futures, Live, Stopped).await;
        let bobs = agent(db, &bob, "Bob's", Futures, Live, Running).await;
        let before = stored(db, ada.user.id, Binance).await;

        // An exchange that cannot be asked changes nothing (KEY-009 is about
        // a key that is found invalid, not one that is not found out).
        fakes.exchange.answer(ExchangeAnswer::Unreachable);
        let refused = check(&state, &ada.user, Binance, later()).await;
        assert_eq!(refusal(refused), Refusal::Unreachable(Binance));
        assert_eq!(stored(db, ada.user.id, Binance).await, before);
        assert_eq!(state_of(db, &live_futures).await, Running);
        assert_eq!(notified(db, ada.user.id).await, []);

        // Binance no longer accepts the key.
        fakes.exchange.answer(ExchangeAnswer::Rejected);
        let checked = check(&state, &ada.user, Binance, later()).await.unwrap();
        let rejected = Refusal::Rejected(Binance);
        let invalid = Checked::Invalid {
            reason: rejected,
            agents_paused: 2,
        };
        assert_eq!(checked, invalid);
        // It was asked about the stored key, decrypted for the call.
        let asked = fakes.exchange.asked_with();
        assert_eq!(asked.last().unwrap(), &(KEY.to_owned(), SECRET.to_owned()));

        let found = stored(db, ada.user.id, Binance).await;
        assert_eq!(found.validation_state, ValidationState::Invalid);
        assert_eq!(
            (found.validated_at, found.updated_at),
            (Some(later()), later())
        );
        assert_eq!(found.ciphertext, before.ciphertext);
        // The running Live agents are paused. A Paper agent trades nowhere,
        // and an agent that does not run has nothing to pause.
        for (agent, state) in [
            (&live_futures, Paused),
            (&live_spot, Paused),
            (&paper, Running),
            (&stopped, Stopped),
            (&ada.agent, agent::State::Draft),
            (&bobs, Running),
        ] {
            assert_eq!(state_of(db, agent).await, state, "{}", agent.name);
        }
        let paused = agent::Entity::find_by_id(live_spot.id).one(db).await;
        assert_eq!(paused.unwrap().unwrap().updated_at, later());
        // Another user's key is their own.
        let bobs_key = stored(db, bob.user.id, Binance).await;
        assert_eq!(bobs_key.validation_state, ValidationState::Valid);
        assert_eq!(notified(db, bob.user.id).await, []);

        let credential_invalid = (
            notification::Event::CredentialInvalid,
            None,
            format!("Your Binance key is no longer valid. {rejected}"),
        );
        let paused = |agent: &agent::Model| {
            let message = format!(
                "{} is paused: your Binance key is no longer valid.",
                agent.name
            );
            (notification::Event::AgentPaused, Some(agent.id), message)
        };
        let expected = [
            credential_invalid,
            paused(&live_futures),
            paused(&live_spot),
        ];
        assert_eq!(notified(db, ada.user.id).await, expected);

        let user = ada.user.id;
        let agent_paused = |agent: &agent::Model| {
            let details = json!({
                "user": user,
                "agent": agent.id,
                "cause": "credential_invalid",
                "service": "binance",
            });
            ("agent_paused".to_owned(), details)
        };
        let trail = audited(db, Some(user)).await;
        assert_eq!(
            trail[..2],
            [agent_paused(&live_futures), agent_paused(&live_spot)]
        );
        assert_eq!(
            actions(&trail[2..]),
            ["credential_saved", "credential_invalid"]
        );
        assert_eq!(
            trail[3].1,
            json!({ "user": user, "service": "binance", "agents_paused": 2 })
        );

        // Found invalid once: checked again, the time of the check changes,
        // and the user is not told again.
        let again = now() + TimeDelta::hours(2);
        let checked = check(&state, &ada.user, Binance, again).await.unwrap();
        let still_invalid = Checked::Invalid {
            reason: rejected,
            agents_paused: 0,
        };
        assert_eq!(checked, still_invalid);
        assert_eq!(notified(db, user).await, expected);
        assert_eq!(audited(db, Some(user)).await.len(), 4);
        let found = stored(db, user, Binance).await;
        assert_eq!(found.validation_state, ValidationState::Invalid);
        assert_eq!(
            (found.validated_at, found.updated_at),
            (Some(again), later())
        );

        // No agent runs with a key that is refused: one that runs all the
        // same is paused when the key is refused again.
        set_state(db, &live_spot, Running).await;
        let checked = check(&state, &ada.user, Binance, again).await.unwrap();
        let paused_again = Checked::Invalid {
            reason: rejected,
            agents_paused: 1,
        };
        assert_eq!(checked, paused_again);
        assert_eq!(state_of(db, &live_spot).await, Paused);
        assert_eq!(state_of(db, &paper).await, Running);
        let notifications = notified(db, user).await;
        assert_eq!(notifications.len(), 4);
        let invalid = notification::Event::CredentialInvalid;
        let told = notifications.iter().filter(|(event, ..)| *event == invalid);
        assert_eq!(told.count(), 1);
        let trail = audited(db, Some(user)).await;
        assert_eq!(trail.len(), 5);
        assert_eq!(
            actions(&trail[..3]),
            ["agent_paused", "agent_paused", "agent_paused"]
        );

        // Put right at Binance, the key is valid again. Its agents stay
        // paused: resuming them is the user's to do.
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        let checked = check(&state, &ada.user, Binance, again).await.unwrap();
        assert_eq!(checked, Checked::Valid { agents_paused: 0 });
        let found = stored(db, user, Binance).await;
        assert_eq!(found.validation_state, ValidationState::Valid);
        assert_eq!(state_of(db, &live_futures).await, Paused);
        let trail = audited(db, Some(user)).await;
        assert_eq!(trail.last().unwrap().0, "credential_valid");
        // Valid before and valid now is no change to record.
        check(&state, &ada.user, Binance, again).await.unwrap();
        assert_eq!(audited(db, Some(user)).await.len(), 6);

        // A call that Binance refuses finds a key out as well, in a cycle
        // or with an order. Then nobody is the actor.
        let bobs_key = stored(db, bob.user.id, Binance).await;
        let found = found_invalid(&state, &bobs_key, rejected, None, again).await;
        assert_eq!(found.unwrap(), 1);
        assert_eq!(state_of(db, &bobs).await, Paused);
        let bobs_key = stored(db, bob.user.id, Binance).await;
        assert_eq!(bobs_key.validation_state, ValidationState::Invalid);
        assert_eq!(notified(db, bob.user.id).await.len(), 2);
        let by_the_service = audited(db, None).await;
        assert_eq!(
            actions(&by_the_service),
            ["agent_paused", "credential_invalid"]
        );
        assert_eq!(by_the_service[0].1["user"], bob.user.id);
    }

    /// KEY-009: a key that fails is the reason to store another. What is
    /// found out about the key that failed says nothing about the one that
    /// replaced it meanwhile.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn what_is_found_about_a_replaced_key_changes_nothing() {
        let _turn = testing::TURN.lock().await;
        let (state, _fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        save_binance(&state, &ada, KEY, SECRET, now())
            .await
            .unwrap();
        let (futures, live) = (MarketType::Futures, agent::Mode::Live);
        let trading = agent(db, &ada, "Trading", futures, live, agent::State::Running).await;

        // A call is made with the key. While Binance refuses it, the user
        // stores another.
        let read = stored(db, ada.user.id, Binance).await;
        save_binance(&state, &ada, OTHER_KEY, OTHER_SECRET, later())
            .await
            .unwrap();
        let replaced = stored(db, ada.user.id, Binance).await;
        assert_eq!(replaced.id, read.id);

        let rejected = Refusal::Rejected(Binance);
        let found = found_invalid(&state, &read, rejected, None, later()).await;
        assert_eq!(refusal(found), Refusal::Changed(Binance));
        assert_eq!(stored(db, ada.user.id, Binance).await, replaced);
        assert_eq!(state_of(db, &trading).await, agent::State::Running);
        assert_eq!(notified(db, ada.user.id).await, []);
        assert_eq!(audited(db, None).await, []);

        // The same of a key that was deleted meanwhile.
        delete(&state, &ada.user, Binance, later()).await.unwrap();
        let found = found_invalid(&state, &replaced, rejected, None, later()).await;
        assert_eq!(refusal(found), Refusal::Changed(Binance));
        assert_eq!(find(db, ada.user.id, Binance).await.unwrap(), None);
        assert_eq!(audited(db, None).await, []);
        assert_eq!(
            Refusal::Changed(Service::Gpt).to_string(),
            "Your GPT key was replaced or deleted while GPT was asked about it, so nothing was \
             changed."
        );
    }

    /// KEY-007: a key must be allowed to trade on the market of the agent
    /// that uses it, and a key that can withdraw is rejected, also when it
    /// could not before.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_binance_key_serves_the_markets_it_may_trade_on() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        save_binance(&state, &ada, KEY, SECRET, now())
            .await
            .unwrap();

        use MarketType::{Futures, Spot};
        use agent::{Mode::Live, Mode::Paper, State::Paused, State::Running};
        let live_futures = agent(db, &ada, "Live futures", Futures, Live, Running).await;
        let live_spot = agent(db, &ada, "Live spot", Spot, Live, Running).await;
        let paper_futures = agent(db, &ada, "Paper futures", Futures, Paper, Running).await;

        // The key may no longer trade futures. It is still a valid key.
        let spot_only = KeyPermissions {
            futures_trading: false,
            ip_restricted: false,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(spot_only));
        let checked = check(&state, &ada.user, Binance, later()).await.unwrap();
        assert_eq!(checked, Checked::Valid { agents_paused: 1 });
        let found = stored(db, ada.user.id, Binance).await;
        assert_eq!(found.validation_state, ValidationState::Valid);
        assert_eq!(
            (
                found.spot_trading,
                found.futures_trading,
                found.ip_restricted
            ),
            (Some(true), Some(false), Some(false))
        );
        assert_eq!(state_of(db, &live_futures).await, Paused);
        assert_eq!(state_of(db, &live_spot).await, Running);
        assert_eq!(state_of(db, &paper_futures).await, Running);
        let paused_futures = (
            notification::Event::AgentPaused,
            Some(live_futures.id),
            "Live futures is paused: your Binance key may not trade on the Futures market."
                .to_owned(),
        );
        assert_eq!(
            notified(db, ada.user.id).await,
            std::slice::from_ref(&paused_futures)
        );
        let trail = audited(db, Some(ada.user.id)).await;
        assert_eq!(actions(&trail), ["agent_paused", "credential_saved"]);
        assert_eq!(trail[0].1["cause"], "market_not_permitted");

        // It is replaced by a key for futures only.
        let futures_only = KeyPermissions {
            spot_trading: false,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(futures_only));
        let saved = save_binance(&state, &ada, OTHER_KEY, OTHER_SECRET, later()).await;
        let replaced = Saved {
            replaced: true,
            agents_paused: 1,
        };
        assert_eq!(saved.unwrap(), replaced);
        assert_eq!(state_of(db, &live_spot).await, Paused);
        let paused_spot = (
            notification::Event::AgentPaused,
            Some(live_spot.id),
            "Live spot is paused: your Binance key may not trade on the Spot market.".to_owned(),
        );
        assert_eq!(
            notified(db, ada.user.id).await,
            [paused_futures.clone(), paused_spot.clone()]
        );

        // The user resumes the futures agent, and later allows the key to
        // withdraw. Such a key is not accepted: it is invalid.
        set_state(db, &live_futures, Running).await;
        let can_withdraw = KeyPermissions {
            withdrawals: true,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(can_withdraw));
        let checked = check(&state, &ada.user, Binance, later()).await.unwrap();
        let invalid = Checked::Invalid {
            reason: Refusal::CanWithdraw,
            agents_paused: 1,
        };
        assert_eq!(checked, invalid);
        let found = stored(db, ada.user.id, Binance).await;
        assert_eq!(found.validation_state, ValidationState::Invalid);
        assert_eq!(state_of(db, &live_futures).await, Paused);
        assert_eq!(state_of(db, &paper_futures).await, Running);
        let notifications = notified(db, ada.user.id).await;
        assert_eq!(notifications.len(), 4);
        let (event, agent, message) = &notifications[0];
        assert_eq!(
            (*event, *agent),
            (notification::Event::CredentialInvalid, None)
        );
        assert!(
            message.starts_with("Your Binance key is no longer valid. This key can withdraw."),
            "{message}"
        );
    }

    /// KEY-009: a user deletes a credential at any time. The agents that
    /// depend on it are paused: for a provider's key, those with a role on
    /// that provider, on Paper as well as Live.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_deleted_credential_pauses_the_agents_that_depend_on_it() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let bob = user(db, "bob").await;
        for owner in [&ada, &bob] {
            save_provider(&state, owner, ProviderId::Gpt, PROVIDER_KEY)
                .await
                .unwrap();
            save_binance(&state, owner, KEY, SECRET, now())
                .await
                .unwrap();
        }
        save_provider(&state, &ada, ProviderId::Claude, PROVIDER_KEY)
            .await
            .unwrap();

        use MarketType::{Futures, Spot};
        use agent::{Mode::Live, Mode::Paper, State::Draft, State::Paused, State::Running};
        // The agent of a seed has its Strategist on a GPT model.
        set_state(db, &ada.agent, Running).await;
        set_state(db, &bob.agent, Running).await;
        let on_claude = agent(db, &ada, "On Claude", Spot, Paper, Running).await;
        assign(db, &on_claude, ProviderId::Claude).await;
        let on_both = agent(db, &ada, "On both", Futures, Live, Running).await;
        assign(db, &on_both, ProviderId::Gpt).await;
        assign(db, &on_both, ProviderId::Claude).await;
        let draft = agent(db, &ada, "Draft", Spot, Paper, Draft).await;
        assign(db, &draft, ProviderId::Gpt).await;

        // The GPT key goes.
        let paused = delete(&state, &ada.user, Service::Gpt, later()).await;
        assert_eq!(paused.unwrap(), 2);
        assert_eq!(find(db, ada.user.id, Service::Gpt).await.unwrap(), None);
        for (agent, state) in [
            (&ada.agent, Paused),
            (&on_both, Paused),
            (&on_claude, Running),
            (&draft, Draft),
            (&bob.agent, Running),
        ] {
            assert_eq!(state_of(db, agent).await, state, "{}", agent.name);
        }
        // The user's other keys, and the keys of others, are still there.
        assert_eq!(
            credential::Entity::owned_by(ada.user.id)
                .count(db)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            credential::Entity::owned_by(bob.user.id)
                .count(db)
                .await
                .unwrap(),
            2
        );
        let paused = |agent: &agent::Model, service: &str| {
            let message = format!("{} is paused: your {service} key was deleted.", agent.name);
            (notification::Event::AgentPaused, Some(agent.id), message)
        };
        assert_eq!(
            notified(db, ada.user.id).await,
            [paused(&ada.agent, "GPT"), paused(&on_both, "GPT")]
        );
        assert_eq!(notified(db, bob.user.id).await, []);
        let trail = audited(db, Some(ada.user.id)).await;
        assert_eq!(
            trail.last().unwrap(),
            &(
                "credential_deleted".to_owned(),
                json!({ "user": ada.user.id, "service": "gpt", "agents_paused": 2 })
            )
        );
        assert_eq!(trail[0].1["cause"], "credential_deleted");
        assert_eq!(trail[0].1["service"], "gpt");

        // What is not stored is neither deleted nor checked, and nothing
        // stands in for it (KEY-001): no service is asked with another key.
        let asked = fakes.providers[&ProviderId::Gpt].asked_with().len();
        let refused = delete(&state, &ada.user, Service::Gpt, later()).await;
        assert_eq!(refusal(refused), Refusal::NotStored(Service::Gpt));
        let refused = check(&state, &ada.user, Service::Gpt, later()).await;
        assert_eq!(refusal(refused), Refusal::NotStored(Service::Gpt));
        assert_eq!(fakes.providers[&ProviderId::Gpt].asked_with().len(), asked);

        // Claude refuses the key it has: the one agent on Claude that still
        // runs is paused.
        fakes.providers[&ProviderId::Claude].answer(ProviderAnswer::Rejected);
        let checked = check(&state, &ada.user, Service::Claude, later()).await;
        let invalid = Checked::Invalid {
            reason: Refusal::Rejected(Service::Claude),
            agents_paused: 1,
        };
        assert_eq!(checked.unwrap(), invalid);
        assert_eq!(state_of(db, &on_claude).await, Paused);
        assert_eq!(
            fakes.providers[&ProviderId::Claude]
                .asked_with()
                .last()
                .unwrap(),
            PROVIDER_KEY
        );

        // The Binance key goes: of bob's agents, the Live ones are paused.
        let live = agent(db, &bob, "Live", Futures, Live, Running).await;
        let paused = delete(&state, &bob.user, Binance, later()).await;
        assert_eq!(paused.unwrap(), 1);
        assert_eq!(find(db, bob.user.id, Binance).await.unwrap(), None);
        assert_eq!(state_of(db, &live).await, Paused);
        // On Paper, with its Strategist on GPT, whose key is still there.
        assert_eq!(state_of(db, &bob.agent).await, Running);
        assert_eq!(notified(db, bob.user.id).await, [paused_for(&live)]);
        fn paused_for(agent: &agent::Model) -> (notification::Event, Option<i64>, String) {
            let message = format!("{} is paused: your Binance key was deleted.", agent.name);
            (notification::Event::AgentPaused, Some(agent.id), message)
        }
        assert!(stored(db, ada.user.id, Binance).await.validation_state == ValidationState::Valid);
    }

    /// ACC-007: the credentials of a deleted account are destroyed at once.
    /// A request of the account that was under way stores none after that.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_deleted_account_takes_no_credential() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let bob = user(db, "bob").await;
        save_provider(&state, &ada, ProviderId::Gpt, PROVIDER_KEY)
            .await
            .unwrap();
        let gpt = stored(db, ada.user.id, Service::Gpt).await;

        // The account is deleted while a request of it is under way: the
        // request still holds the account as it was.
        let mut deleted: user::ActiveModel = ada.user.clone().into();
        deleted.deleted_at = Set(Some(now()));
        deleted.update(db).await.unwrap();

        let refused = save_binance(&state, &ada, KEY, SECRET, later()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        assert_eq!(find(db, ada.user.id, Binance).await.unwrap(), None);
        let refused = check(&state, &ada.user, Service::Gpt, later()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        let rejected = Refusal::Rejected(Service::Gpt);
        let refused = found_invalid(&state, &gpt, rejected, None, later()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        let refused = delete(&state, &ada.user, Service::Gpt, later()).await;
        assert_eq!(refusal(refused), Refusal::NoAccount);
        // Nothing of it changed, and nothing was recorded.
        assert_eq!(stored(db, ada.user.id, Service::Gpt).await, gpt);
        assert_eq!(notified(db, ada.user.id).await, []);
        let trail = audited(db, Some(ada.user.id)).await;
        assert_eq!(actions(&trail), ["credential_saved"]);
        assert_eq!(audited(db, None).await, []);

        // Another account is not held up by it.
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        save_binance(&state, &bob, KEY, SECRET, later())
            .await
            .unwrap();
        assert_eq!(
            Refusal::NoAccount.to_string(),
            "This account no longer exists."
        );
    }

    /// KEY-010: the master key is changed by an administrative procedure
    /// that encrypts every stored credential again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_new_master_key_encrypts_every_credential_again() {
        let _turn = testing::TURN.lock().await;
        let (state, _fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let bob = user(db, "bob").await;
        save_binance(&state, &ada, KEY, SECRET, now())
            .await
            .unwrap();
        save_provider(&state, &ada, ProviderId::Claude, PROVIDER_KEY)
            .await
            .unwrap();
        save_binance(&state, &bob, OTHER_KEY, OTHER_SECRET, now())
            .await
            .unwrap();
        let all = || async {
            let rows = credential::Entity::find().order_by_asc(credential::Column::Id);
            rows.all(db).await.unwrap()
        };
        let before = all().await;

        // A start with the key that everything is stored with changes
        // nothing.
        assert_eq!(apply_master_key(&state, later()).await.unwrap(), 0);
        assert_eq!(all().await, before);

        // A start with the wrong key is no start, and changes nothing.
        let wrong = restarted(&state, [5; 32], None);
        let error = apply_master_key(&wrong, later()).await.unwrap_err();
        let unreadable = |count, with_previous| {
            move |error: &Error| {
                matches!(error, Error::Unreadable { count: found, with_previous: tried }
                    if *found == count && *tried == with_previous)
            }
        };
        assert!(unreadable(3, false)(&error), "{error}");
        let wrong = restarted(&state, [5; 32], Some([6; 32]));
        let error = apply_master_key(&wrong, later()).await.unwrap_err();
        assert!(unreadable(3, true)(&error), "{error}");
        assert_eq!(all().await, before);
        assert_eq!(audited(db, None).await, []);

        // The operator puts a new key in the file, and the key before it
        // beside it.
        let rotated = restarted(&state, [8; 32], Some(testutil::MASTER_KEY));
        assert_eq!(apply_master_key(&rotated, later()).await.unwrap(), 3);
        let after = all().await;
        assert_eq!(after.len(), 3);
        for (old, new) in before.iter().zip(&after) {
            // Stored again, with a nonce of its own: the same credential.
            assert_ne!(new.ciphertext, old.ciphertext);
            assert_ne!(new.nonce, old.nonce);
            assert_eq!(new.updated_at, later());
            let same = credential::Model {
                ciphertext: old.ciphertext.clone(),
                nonce: old.nonce.clone(),
                updated_at: old.updated_at,
                ..new.clone()
            };
            assert_eq!(&same, old);
            assert_eq!(
                opened(&rotated, new).await.unwrap(),
                opened(&state, old).await.unwrap()
            );
            // The key before opens it no more.
            assert!(opened(&state, new).await.is_err());
        }
        let keys = (KEY.to_owned(), SECRET.to_owned());
        assert_eq!(opened(&rotated, &after[0]).await.unwrap(), keys);
        assert_eq!(
            audited(db, None).await,
            [(
                "credentials_reencrypted".to_owned(),
                json!({ "credentials": 3 })
            )]
        );

        // The next start has nothing left to do, with the key before still
        // in the file and once it is emptied.
        assert_eq!(apply_master_key(&rotated, later()).await.unwrap(), 0);
        let settled = restarted(&state, [8; 32], None);
        assert_eq!(apply_master_key(&settled, later()).await.unwrap(), 0);
        assert_eq!(all().await, after);
        // The key before alone no longer starts the service.
        let error = apply_master_key(&state, later()).await.unwrap_err();
        assert!(unreadable(3, false)(&error), "{error}");

        // All together or none: one credential that no key of the file
        // opens stops the start, and the others stay as they were.
        let stray = restarted(&state, [5; 32], None);
        save_provider(&stray, &bob, ProviderId::Grok, PROVIDER_KEY)
            .await
            .unwrap();
        let mixed = all().await;
        let again = restarted(&state, [9; 32], Some([8; 32]));
        let error = apply_master_key(&again, later()).await.unwrap_err();
        assert!(unreadable(1, true)(&error), "{error}");
        assert_eq!(all().await, mixed);
        assert_eq!(audited(db, None).await.len(), 1);

        // Without the stray one, the key is changed once more.
        delete(&stray, &bob.user, Service::Grok, later())
            .await
            .unwrap();
        assert_eq!(apply_master_key(&again, later()).await.unwrap(), 3);
        let last = stored(db, ada.user.id, Binance).await;
        assert_eq!(opened(&again, &last).await.unwrap(), keys);
        assert_eq!(audited(db, None).await.len(), 2);
    }

    /// KEY-010, MNT-001: a start after a change of the master key encrypts
    /// again what the key before holds, and nothing else. A credential that
    /// was stored with the new key already is left as it is.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_new_master_key_leaves_what_it_opens_already() {
        let _turn = testing::TURN.lock().await;
        let (state, _fakes) = service().await;
        let db = &state.db;
        let ada = user(db, "ada").await;
        let bob = user(db, "bob").await;
        save_binance(&state, &ada, KEY, SECRET, now())
            .await
            .unwrap();
        save_provider(&state, &bob, ProviderId::Gemini, PROVIDER_KEY)
            .await
            .unwrap();
        // The service ran with the new key for a while, and the start that
        // would have encrypted the others again did not come to its end.
        let rotated = restarted(&state, [8; 32], Some(testutil::MASTER_KEY));
        save_provider(&rotated, &ada, ProviderId::Claude, PROVIDER_KEY)
            .await
            .unwrap();
        save_binance(&rotated, &bob, OTHER_KEY, OTHER_SECRET, now())
            .await
            .unwrap();
        let all = || async {
            let rows = credential::Entity::find().order_by_asc(credential::Column::Id);
            rows.all(db).await.unwrap()
        };
        let before = all().await;
        let under_the_new_key = [false, false, true, true];
        for (row, new) in before.iter().zip(under_the_new_key) {
            assert_eq!(opened(&rotated, row).await.is_ok(), new, "{}", row.service);
            assert_eq!(opened(&state, row).await.is_ok(), !new, "{}", row.service);
        }

        assert_eq!(apply_master_key(&rotated, later()).await.unwrap(), 2);
        let after = all().await;
        for ((old, new), was_new) in before.iter().zip(&after).zip(under_the_new_key) {
            if was_new {
                assert_eq!(new, old);
            } else {
                assert_ne!(new.nonce, old.nonce);
                assert_eq!(new.updated_at, later());
                assert_eq!(
                    opened(&rotated, new).await.unwrap(),
                    opened(&state, old).await.unwrap()
                );
            }
        }
        let read = [
            (KEY, SECRET),
            (PROVIDER_KEY, ""),
            (PROVIDER_KEY, ""),
            (OTHER_KEY, OTHER_SECRET),
        ];
        for (row, (key, secret_key)) in after.iter().zip(read) {
            let opened = opened(&rotated, row).await.unwrap();
            assert_eq!(opened, (key.to_owned(), secret_key.to_owned()));
        }
        assert_eq!(
            audited(db, None).await,
            [(
                "credentials_reencrypted".to_owned(),
                json!({ "credentials": 2 })
            )]
        );
        // Once the key before is emptied, every one of them opens.
        let settled = restarted(&state, [8; 32], None);
        assert_eq!(apply_master_key(&settled, later()).await.unwrap(), 0);
        assert_eq!(all().await, after);

        // LOG-004: the log tells how many were encrypted again, as a number.
        // A value named `credentials` would be masked as a secret is.
        let logging = testutil::settings().logging;
        let (subscriber, lines) = logging::testing::capture(&logging, LogFormat::Json, &[]);
        let _logging = tracing::subscriber::set_default(subscriber);
        tracing::callsite::rebuild_interest_cache();
        let once_more = restarted(&state, [9; 32], Some([8; 32]));
        assert_eq!(apply_master_key(&once_more, later()).await.unwrap(), 4);
        let entries = lines.json();
        let told = |entry: &&Value| {
            let message = entry["message"].as_str().unwrap_or_default();
            message.starts_with("stored credentials encrypted again")
        };
        let told = entries.iter().find(told).expect("the change is logged");
        assert_eq!(told["count"], 4, "{told}");
        assert!(!told.to_string().contains(MASKED), "{told}");
    }
}
