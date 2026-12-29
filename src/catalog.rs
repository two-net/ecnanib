//! The model catalog (CAT-001 to CAT-008): the models that each of the four
//! providers offers, with their status, what they support and what they
//! cost.
//!
//! The rules, which `web::models` puts on a page. Nothing here knows about a
//! request.
//!
//! - **Synchronized.** [`run`] brings the catalog in line with the providers
//!   at every start and then every `catalog.sync_interval_hours`, and an
//!   Administrator does it on demand with [`synchronize`] (CAT-002). The
//!   catalog of one provider is also read when an Administrator stores a key
//!   for it ([`synchronize_one`]): so the first key fills the catalog.
//! - **With an Administrator's key.** A provider is asked for its model list
//!   with the valid key that an Administrator has stored for it as their own
//!   (CAT-008). The service has no key of its own, and the configuration
//!   file holds none. The key of the Administrator who asks comes first. A
//!   key that its provider refuses is found invalid, as wherever a key is
//!   refused (KEY-009), and the key of the next Administrator is tried. A
//!   provider that no Administrator holds a valid key for is not asked.
//! - **Each provider for itself.** The providers are asked at the same time,
//!   and the catalog of each is changed in a transaction of its own. A
//!   provider that fails leaves its part of the catalog as it was and holds
//!   up no other (CAT-006). The outcome of every synchronization is kept.
//! - **Never destructive.** A model that its provider no longer lists is
//!   marked removed, and its row and its prices stay (CAT-003). A list that
//!   holds no model at all is taken as a failure, not as a provider that
//!   withdrew everything.
//! - **As told.** The catalog holds what a provider's list tells of a model.
//!   What the list does not tell is unknown, not assumed (CAT-001).
//! - **Priced.** A price that a provider's list tells is taken from it. One
//!   that it does not tell is set by an Administrator with [`set_price`]
//!   (CAT-004). A price is never changed: a change is a new price, in force
//!   from the time it is told or set. A model without a price for its input
//!   or for its output is unpriced (CAT-005).
//! - **Users are told.** When a model becomes deprecated, the users whose
//!   agents use it are notified. When it is removed, their running agents
//!   that use it are paused as well (CAT-007). They stay paused if the model
//!   is listed again: resuming them is the user's to do.
//!
//! Every function takes the time it happens at, so that a test decides it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    time::Duration,
};

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait, Select, Set, TransactionTrait,
    prelude::{Decimal, Expr},
    sea_query::LockType,
};
use serde_json::{Value, json};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use crate::{
    AppState,
    agents::{self, Pause},
    audit,
    config::Secret,
    credentials::{self, Plain},
    db::entity::{
        agent, catalog_sync, credential,
        credential::{Service, ValidationState},
        model_price, notification, provider_model,
        provider_model::Status,
        role_assignment, user,
    },
    health::Job,
    logging,
    notifications::notify,
    provider::{ModelInfo, ProviderError, ProviderId, token_type},
};

/// The most that a million tokens can cost, in US dollars. Far above any
/// price, and low enough to catch a number that is not one.
const HIGHEST_PRICE: u32 = 1_000_000;

/// How many decimal places a price has at most.
const PRICE_SCALE: u32 = 6;

/// The longest reason of a failure that is kept, in characters.
const LONGEST_REASON: usize = 500;

/// A scheduled synchronization and one on demand do not run at the same
/// time: the second waits for the first, and then finds little to do.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Why a price was not set. The text is for the Administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("This model is not in the catalog.")]
    NoModel,
    #[error("A {0} model has no price for that kind of token.")]
    TokenType(Service),
    #[error(
        "Enter the price in US dollars for one million tokens: a number from 0 to \
         {HIGHEST_PRICE} with at most {PRICE_SCALE} decimal places, such as 1.25."
    )]
    Price,
    #[error("{0} tells this price itself. It is taken from what {0} lists.")]
    ToldByProvider(Service),
    #[error("That is the price already.")]
    Unchanged,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error("database: {0}")]
    Database(#[from] DbErr),
}

/// How the synchronization of one provider ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// No Administrator holds a valid key for the provider, so it was not
    /// asked.
    NoKey,
    Synchronized(Changes),
    /// Why, for an Administrator. The provider's part of the catalog is as
    /// it was.
    Failed(String),
}

impl Outcome {
    /// The outcome as the audit trail names it.
    fn name(&self) -> &'static str {
        match self {
            Self::NoKey => "no_key",
            Self::Synchronized(_) => "succeeded",
            Self::Failed(_) => "failed",
        }
    }
}

/// What one synchronization of a provider found and changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    /// The models that the provider lists.
    pub listed: u64,
    /// Of them, the models that the catalog did not hold.
    pub added: u64,
    /// The models that became deprecated.
    pub deprecated: u64,
    /// The models that are no longer listed, and are now marked removed.
    pub removed: u64,
    /// The models that were marked removed and are listed again.
    pub restored: u64,
    /// The prices that are new or have changed.
    pub prices: u64,
    pub agents_paused: u64,
}

/// What is known of the synchronizations of one provider (CAT-006).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synchronized {
    /// The last synchronization, whatever its outcome. For Administrators.
    pub last: Option<catalog_sync::Model>,
    /// When the catalog was last brought in line with the provider. For
    /// every user.
    pub succeeded_at: Option<DateTime<Utc>>,
}

/// The prices of one model that are in force at a time, by token type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prices(BTreeMap<String, model_price::Model>);

impl Prices {
    pub fn get(&self, token_type: &str) -> Option<&model_price::Model> {
        self.0.get(token_type)
    }

    /// Whether what a call to the model costs can be told (CAT-005): every
    /// call reads input and writes output. A model that is not priced is
    /// flagged as unpriced wherever it is selected or reported, and a call to
    /// it has an unknown cost, never none (COST-003).
    pub fn is_priced(&self) -> bool {
        self.get(token_type::INPUT).is_some() && self.get(token_type::OUTPUT).is_some()
    }

    /// Whether the model's provider tells the price of `token_type`. An
    /// Administrator sets no such price (CAT-004).
    pub fn told_by_provider(&self, token_type: &str) -> bool {
        self.get(token_type)
            .is_some_and(|price| price.source == model_price::Source::Provider)
    }
}

impl FromIterator<model_price::Model> for Prices {
    /// From the prices of one model in the order they took effect: a later
    /// one replaces the one before it.
    fn from_iter<T: IntoIterator<Item = model_price::Model>>(prices: T) -> Self {
        let by_type = |price: model_price::Model| (price.token_type.clone(), price);
        Self(prices.into_iter().map(by_type).collect())
    }
}

/// The provider as a person reads it.
fn name_of(provider: ProviderId) -> Service {
    Service::from(provider)
}

/// Synchronizes at start-up and then at every interval, until `shutdown`. A
/// synchronization that is under way at shutdown is abandoned: what it had
/// not finished for a provider is not changed.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    let hours = state.settings.catalog.sync_interval_hours.get();
    let interval = Duration::from_secs(u64::from(hours) * 60 * 60);
    loop {
        // The entries of one synchronization share an identifier (LOG-003).
        let id = logging::correlation_id();
        let one_run = scheduled(&state);
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = one_run.instrument(tracing::info_span!("catalog_sync", correlation_id = %id)) => {}
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(interval) => {}
        }
    }
}

/// One synchronization of the schedule. Service health is told how it
/// ended: it failed if the catalog of a provider could not be read. Why is
/// on record for each provider, with the catalog (CAT-006).
async fn scheduled(state: &AppState) {
    // Without an actor nothing is written to the audit trail, so nothing
    // fails here: each provider reports its own outcome.
    let failed = match synchronize(state, None, Utc::now()).await {
        Ok(outcomes) => {
            let failed =
                |(_, outcome): &(ProviderId, Outcome)| matches!(outcome, Outcome::Failed(_));
            outcomes.iter().any(failed)
        }
        Err(error) => {
            tracing::warn!(%error, "catalog synchronization failed; retrying at the next");
            true
        }
    };
    if failed {
        state.work.failed(Job::Catalog, Utc::now());
    } else {
        state.work.done(Job::Catalog, Utc::now());
    }
}

/// Brings the catalog in line with what every provider lists now (CAT-002).
/// Returns how it ended for each provider, in the order a page shows them.
///
/// The providers are asked at the same time, each in a task of its own: none
/// waits for another or fails with another (CAT-006). `actor` is the
/// Administrator who asked for it, or nobody for the schedule. An
/// Administrator's request is written to the audit trail (ADM-003), and
/// their own keys are the first that the providers are asked with (CAT-008).
pub async fn synchronize(
    state: &AppState,
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<Vec<(ProviderId, Outcome)>, DbErr> {
    synchronize_these(state, &ProviderId::ALL, actor, now).await
}

/// Brings the catalog of `provider` alone in line with what it lists now:
/// the Administrator `actor` has stored a key for it (CAT-008). So the
/// catalog holds the models of a provider from the first key on, and does
/// not wait for the schedule. Returns how it ended.
///
/// It is the Administrator's doing, and is written to the audit trail as a
/// synchronization on demand is (ADM-003).
pub async fn synchronize_one(
    state: &AppState,
    provider: ProviderId,
    actor: i64,
    now: DateTime<Utc>,
) -> Result<Outcome, DbErr> {
    let outcomes = synchronize_these(state, &[provider], Some(actor), now).await?;
    let ended = outcomes.into_iter().next();
    // A provider that was asked for has an outcome.
    Ok(ended.map_or(Outcome::NoKey, |(_, outcome)| outcome))
}

/// Brings the catalog in line with what each of `providers` lists now.
/// Returns how it ended for each, in the order a page shows them.
async fn synchronize_these(
    state: &AppState,
    providers: &[ProviderId],
    actor: Option<i64>,
    now: DateTime<Utc>,
) -> Result<Vec<(ProviderId, Outcome)>, DbErr> {
    let _turn = ONE_AT_A_TIME.lock().await;
    // A task for each provider. Abandoning the synchronization stops them.
    let mut tasks = JoinSet::new();
    let mut asked = HashMap::new();
    for provider in providers.iter().copied() {
        let state = state.clone();
        // Whatever is logged for a provider, by the adapter or by a library,
        // carries it (LOG-003).
        let span = tracing::info_span!("catalog_provider", provider = %provider);
        let one = async move { synchronize_provider(&state, provider, actor, now).await };
        asked.insert(tasks.spawn(one.instrument(span)).id(), provider);
    }
    let mut ended = HashMap::new();
    while let Some(joined) = tasks.join_next_with_id().await {
        let (task, outcome) = match joined {
            Ok(ended) => ended,
            // The task did not end by itself: something in it panicked.
            Err(error) => {
                let provider = asked[&error.id()];
                tracing::error!(%provider, %error, "catalog synchronization stopped");
                let reason = "The synchronization stopped unexpectedly. The log tells why.";
                record_failure(&state.db, provider, reason, now).await;
                (error.id(), Outcome::Failed(reason.to_owned()))
            }
        };
        ended.insert(asked[&task], outcome);
    }
    let outcomes: Vec<(ProviderId, Outcome)> = ProviderId::ALL
        .into_iter()
        .filter_map(|provider| Some((provider, ended.remove(&provider)?)))
        .collect();
    if actor.is_some() {
        let details: serde_json::Map<String, Value> = outcomes
            .iter()
            .map(|(provider, outcome)| (provider.to_string(), json!(outcome.name())))
            .collect();
        let details = Some(Value::Object(details));
        audit::record(&state.db, actor, "catalog_synchronized", details, now).await?;
    }
    Ok(outcomes)
}

/// Asks one provider for its models and brings its part of the catalog in
/// line with them. Whatever goes wrong is the outcome, and is kept for the
/// Administrators. The keys of the Administrator `first` are the first that
/// the provider is asked with.
async fn synchronize_provider(
    state: &AppState,
    provider: ProviderId,
    first: Option<i64>,
    now: DateTime<Utc>,
) -> Outcome {
    let name = name_of(provider);
    let listed = match administrator_keys(&state.db, provider, first).await {
        Ok(keys) if keys.is_empty() => {
            tracing::info!("no Administrator holds a valid key; not synchronized");
            return Outcome::NoKey;
        }
        Ok(keys) => list(state, provider, &keys, now).await.map(whole_list),
        Err(error) => {
            tracing::error!(%error, "reading the keys of the Administrators");
            let reason = "The keys of the Administrators could not be read. The log tells why.";
            record_failure(&state.db, provider, reason, now).await;
            return Outcome::Failed(reason.to_owned());
        }
    };
    let stored = match listed {
        // No provider offers nothing. A list without a model is one that
        // went wrong, and is not a reason to mark every model removed.
        Ok(models) if models.is_empty() => Err(format!(
            "{name} listed no model that an agent can use. The catalog is as it was."
        )),
        Ok(models) => apply(&state.db, provider, &models, now)
            .await
            .map_err(|error| {
                tracing::error!(%error, "storing the catalog");
                "The catalog could not be stored. The log tells why.".to_owned()
            }),
        Err(error) => Err(reason(provider, &error)),
    };
    match stored {
        Ok(changes) => {
            tracing::info!(
                listed = changes.listed,
                added = changes.added,
                deprecated = changes.deprecated,
                removed = changes.removed,
                restored = changes.restored,
                prices = changes.prices,
                agents_paused = changes.agents_paused,
                "catalog synchronized"
            );
            Outcome::Synchronized(changes)
        }
        Err(reason) => {
            let reason = shortened(&reason);
            tracing::warn!(reason, "catalog not synchronized; it is as it was");
            record_failure(&state.db, provider, &reason, now).await;
            Outcome::Failed(reason)
        }
    }
}

/// The valid keys that the Administrators hold: the service reads the
/// catalog with these and with no other key (CAT-008).
///
/// The account of an Administrator is never suspended, and one that is
/// deleted holds no key (ACC-007).
fn of_administrators() -> Select<credential::Entity> {
    let administrators = user::Entity::find()
        .select_only()
        .column(user::Column::Id)
        .filter(user::Column::Role.eq(user::Role::Administrator))
        .filter(user::Column::DeletedAt.is_null())
        .into_query();
    credential::Entity::find()
        .filter(credential::Column::UserId.in_subquery(administrators))
        .filter(credential::Column::ValidationState.eq(ValidationState::Valid))
}

/// The stored keys that the catalog of `provider` is read with: the valid
/// key of every Administrator for it. That of the Administrator `first`,
/// who asks, comes first, and then those of the others in the order of
/// their accounts.
async fn administrator_keys(
    db: &impl ConnectionTrait,
    provider: ProviderId,
    first: Option<i64>,
) -> Result<Vec<credential::Model>, DbErr> {
    let mut keys = of_administrators()
        .filter(credential::Column::Service.eq(Service::from(provider)))
        .order_by_asc(credential::Column::UserId)
        .all(db)
        .await?;
    // The others stay in their order.
    keys.sort_by_key(|key| Some(key.user_id) != first);
    Ok(keys)
}

/// The providers that an Administrator holds a valid key for: those that a
/// synchronization asks (CAT-008).
pub async fn with_a_key(db: &impl ConnectionTrait) -> Result<HashSet<ProviderId>, DbErr> {
    let held: Vec<Service> = of_administrators()
        .select_only()
        .column(credential::Column::Service)
        .distinct()
        .into_tuple()
        .all(db)
        .await?;
    Ok(held.into_iter().filter_map(Service::provider).collect())
}

/// Asks `provider` for its models with the first of `keys` that it accepts.
///
/// A key lists models here and does nothing else (CAT-008). It is in the
/// clear for the one call (KEY-005). A key that the provider refuses is
/// found invalid: the agents of its Administrator that depend on it are
/// paused, and the Administrator is notified (KEY-009). Then the next key is
/// tried. Whatever else goes wrong would go wrong with every key.
async fn list(
    state: &AppState,
    provider: ProviderId,
    keys: &[credential::Model],
    now: DateTime<Utc>,
) -> Result<Vec<ModelInfo>, ProviderError> {
    let Some(adapter) = state.providers.get(&provider) else {
        return Err(ProviderError::Unavailable("it has no adapter".to_owned()));
    };
    let mut listed = Err(ProviderError::Auth);
    for stored in keys {
        let asking = credentials::with_keys(state, stored, async |plain| match plain {
            // What went wrong is told to the Administrators, and the key to
            // nobody.
            Plain::Provider(key) => {
                let listed = adapter.list_models(key).await;
                listed.map_err(|error| without_key(error, key))
            }
            Plain::Exchange(_) => Err(ProviderError::Unavailable(
                "the stored key is not a provider's".to_owned(),
            )),
        });
        listed = match asking.await {
            Ok(listed) => listed,
            Err(error) => {
                tracing::error!(%error, "a stored key could not be opened");
                Err(ProviderError::Unavailable(
                    "the stored key could not be opened".to_owned(),
                ))
            }
        };
        if !matches!(listed, Err(ProviderError::Auth)) {
            break;
        }
        let refused = credentials::Refusal::Rejected(stored.service);
        match credentials::found_invalid(state, stored, refused, None, now).await {
            Ok(agents_paused) => {
                tracing::warn!(agents_paused, "a provider rejected the stored key");
            }
            // The key was replaced since it was read, perhaps.
            Err(error) => tracing::warn!(%error, "a rejected key was not marked as invalid"),
        }
    }
    listed
}

/// `error` without `key`, wherever what a provider answered repeats it.
fn without_key(error: ProviderError, key: &Secret) -> ProviderError {
    let masked = |detail: String| detail.replace(key.expose(), "***");
    match error {
        ProviderError::Unavailable(detail) => ProviderError::Unavailable(masked(detail)),
        ProviderError::InvalidResponse(detail) => ProviderError::InvalidResponse(masked(detail)),
        error => error,
    }
}

/// Keeps that a synchronization of `provider` failed, and why (CAT-006).
/// That it cannot be kept is logged, and changes nothing else.
async fn record_failure(
    db: &DatabaseConnection,
    provider: ProviderId,
    reason: &str,
    now: DateTime<Utc>,
) {
    let failed = catalog_sync::ActiveModel {
        provider: Set(provider),
        outcome: Set(catalog_sync::Outcome::Failed),
        error: Set(Some(reason.to_owned())),
        finished_at: Set(now),
        ..Default::default()
    };
    if let Err(error) = failed.insert(db).await {
        tracing::error!(%provider, %error, "recording a failed catalog synchronization");
    }
}

/// A list as the catalog takes it: each model once, and none without an
/// identifier.
fn whole_list(models: Vec<ModelInfo>) -> Vec<ModelInfo> {
    let mut seen = HashSet::new();
    let mut models = models;
    models.retain(|model| !model.id.trim().is_empty() && seen.insert(model.id.clone()));
    models
}

/// Why a provider's list could not be had, for an Administrator.
fn reason(provider: ProviderId, error: &ProviderError) -> String {
    let name = name_of(provider);
    match error {
        ProviderError::Auth => format!(
            "{name} did not accept the key that an Administrator holds for it. The key is \
             marked invalid. Its holder replaces it on the API keys page."
        ),
        ProviderError::RateLimited => format!(
            "{name} is limiting the requests of the Administrator's key. It is asked again later."
        ),
        ProviderError::Timeout => format!("{name} did not answer in time."),
        ProviderError::Unavailable(detail) => format!("{name} could not be reached: {detail}."),
        ProviderError::InvalidResponse(detail) => {
            format!("{name} did not answer with a list of models: {detail}.")
        }
    }
}

/// `reason`, cut to what is kept of one.
fn shortened(reason: &str) -> String {
    if reason.chars().count() <= LONGEST_REASON {
        return reason.to_owned();
    }
    let kept: String = reason.chars().take(LONGEST_REASON - 1).collect();
    format!("{kept}…")
}

/// Brings the catalog of `provider` in line with the models it lists, in one
/// transaction: all of it or nothing.
async fn apply(
    db: &DatabaseConnection,
    provider: ProviderId,
    listed: &[ModelInfo],
    now: DateTime<Utc>,
) -> Result<Changes, DbErr> {
    let of_provider = || provider_model::Column::Provider.eq(provider);
    let transaction = db.begin().await?;
    // Held until the end, so that a price that an Administrator sets for one
    // of these models comes before all of this or after it.
    let known = provider_model::Entity::find()
        .filter(of_provider())
        .lock(LockType::NoKeyUpdate)
        .all(&transaction)
        .await?;
    let known: HashMap<&str, &provider_model::Model> = known
        .iter()
        .map(|model| (model.model_id.as_str(), model))
        .collect();

    let mut changes = Changes {
        listed: listed.len() as u64,
        ..Default::default()
    };
    let mut new = Vec::new();
    let mut deprecated = HashSet::new();
    for model in listed {
        let status = if model.deprecated {
            Status::Deprecated
        } else {
            Status::Active
        };
        let display_name = match model.display_name.trim() {
            "" => model.id.as_str(),
            name => name,
        };
        let Some(held) = known.get(model.id.as_str()) else {
            new.push(provider_model::ActiveModel {
                provider: Set(provider),
                model_id: Set(model.id.clone()),
                display_name: Set(display_name.to_owned()),
                status: Set(status),
                structured_output: Set(model.structured_output),
                live_search: Set(model.live_search),
                effort: Set(model.effort),
                context_tokens: Set(model.context_tokens),
                first_seen_at: Set(now),
                last_seen_at: Set(now),
                ..Default::default()
            });
            continue;
        };
        let as_held = held.display_name == display_name
            && held.status == status
            && held.structured_output == model.structured_output
            && held.live_search == model.live_search
            && held.effort == model.effort
            && held.context_tokens == model.context_tokens;
        if !as_held {
            let mut told: provider_model::ActiveModel = (*held).clone().into();
            told.display_name = Set(display_name.to_owned());
            told.status = Set(status);
            told.structured_output = Set(model.structured_output);
            told.live_search = Set(model.live_search);
            told.effort = Set(model.effort);
            told.context_tokens = Set(model.context_tokens);
            told.update(&transaction).await?;
        }
        match (held.status, status) {
            (Status::Active, Status::Deprecated) => {
                deprecated.insert(held.id);
            }
            (Status::Removed, _) => changes.restored += 1,
            _ => {}
        }
    }
    changes.added = new.len() as u64;
    changes.deprecated = deprecated.len() as u64;
    if !new.is_empty() {
        provider_model::Entity::insert_many(new)
            .exec(&transaction)
            .await?;
    }

    let listed_ids = || listed.iter().map(|model| model.id.as_str());
    provider_model::Entity::update_many()
        .col_expr(provider_model::Column::LastSeenAt, Expr::value(now))
        .filter(of_provider())
        .filter(provider_model::Column::ModelId.is_in(listed_ids()))
        .exec(&transaction)
        .await?;
    // CAT-003: marked, not deleted. When it was last seen stays as it is.
    let removed = provider_model::Entity::update_many()
        .col_expr(provider_model::Column::Status, Expr::value(Status::Removed))
        .filter(of_provider())
        .filter(provider_model::Column::Status.ne(Status::Removed))
        .filter(provider_model::Column::ModelId.is_not_in(listed_ids()))
        .exec_with_returning(&transaction)
        .await?;
    changes.removed = removed.len() as u64;

    let held = provider_model::Entity::find()
        .filter(of_provider())
        .all(&transaction)
        .await?;
    changes.prices = take_prices(&transaction, &held, listed, now).await?;

    let deprecated: Vec<&provider_model::Model> = held
        .iter()
        .filter(|model| deprecated.contains(&model.id))
        .collect();
    let removed: Vec<&provider_model::Model> = removed.iter().collect();
    changes.agents_paused = tell_users(&transaction, &deprecated, &removed, now).await?;

    catalog_sync::ActiveModel {
        provider: Set(provider),
        outcome: Set(catalog_sync::Outcome::Succeeded),
        error: Set(None),
        finished_at: Set(now),
        ..Default::default()
    }
    .insert(&transaction)
    .await?;
    transaction.commit().await?;
    Ok(changes)
}

/// Takes the prices that the provider's list tells (CAT-004). A price that
/// is new, or is not the one in force, becomes a new price from `now`. Every
/// price before it stays. Returns how many were taken.
async fn take_prices(
    db: &impl ConnectionTrait,
    held: &[provider_model::Model],
    listed: &[ModelInfo],
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    if listed.iter().all(|model| model.prices.is_empty()) {
        return Ok(0);
    }
    let held: HashMap<&str, i64> = held
        .iter()
        .map(|model| (model.model_id.as_str(), model.id))
        .collect();
    let in_force = prices_in_force(db, now).await?;
    let mut told = Vec::new();
    for model in listed {
        let Some(id) = held.get(model.id.as_str()) else {
            continue;
        };
        for price in &model.prices {
            let known = in_force
                .get(id)
                .and_then(|prices| prices.get(price.token_type));
            if known.is_some_and(|known| known.usd_per_million == price.usd_per_million) {
                continue;
            }
            told.push(model_price::ActiveModel {
                provider_model_id: Set(*id),
                token_type: Set(price.token_type.to_owned()),
                usd_per_million: Set(price.usd_per_million),
                source: Set(model_price::Source::Provider),
                effective_from: Set(now),
                created_at: Set(now),
                ..Default::default()
            });
        }
    }
    let taken = told.len() as u64;
    if !told.is_empty() {
        model_price::Entity::insert_many(told).exec(db).await?;
    }
    Ok(taken)
}

/// Tells the users whose agents use a model that it became deprecated or
/// was removed, and pauses the running agents that use a removed one
/// (CAT-007, NTF-001). Returns how many agents were paused.
///
/// The service pauses them, whoever asked for the synchronization: an
/// Administrator does not change a user's agents (ADM-002).
async fn tell_users(
    db: &impl ConnectionTrait,
    deprecated: &[&provider_model::Model],
    removed: &[&provider_model::Model],
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let model_ids = deprecated.iter().chain(removed).map(|model| model.id);
    let model_ids: Vec<i64> = model_ids.collect();
    if model_ids.is_empty() {
        return Ok(0);
    }
    // The owner, the agent and the model of every role on one of them.
    let roles: Vec<(i64, i64, i64)> = role_assignment::Entity::find()
        .select_only()
        .column(role_assignment::Column::UserId)
        .column(role_assignment::Column::AgentId)
        .column(role_assignment::Column::ProviderModelId)
        .filter(role_assignment::Column::ProviderModelId.is_in(model_ids))
        .into_tuple()
        .all(db)
        .await?;
    if roles.is_empty() {
        return Ok(0);
    }

    // The accounts are held as they are before anything of theirs changes,
    // in the order that the deletion of an account holds its own: the two
    // wait for each other and never block each other for good. An account
    // that is deleted already is told nothing (ACC-007).
    let owners: BTreeSet<i64> = roles.iter().map(|(user, _, _)| *user).collect();
    let accounts: Vec<i64> = user::Entity::find()
        .select_only()
        .column(user::Column::Id)
        .filter(user::Column::Id.is_in(owners))
        .filter(user::Column::DeletedAt.is_null())
        .order_by_asc(user::Column::Id)
        .lock_shared()
        .into_tuple()
        .all(db)
        .await?;
    let agent_ids: BTreeSet<i64> = roles.iter().map(|(_, agent, _)| *agent).collect();
    let agent_names: HashMap<i64, String> = agent::Entity::find()
        .filter(agent::Column::Id.is_in(agent_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|agent| (agent.id, agent.name))
        .collect();
    // The agents of an account that use `model`, with their names in order.
    let using = |account: i64, model: &provider_model::Model| -> (Vec<i64>, Vec<String>) {
        let ids: BTreeSet<i64> = roles
            .iter()
            .filter(|(user, _, used)| *user == account && *used == model.id)
            .map(|(_, agent, _)| *agent)
            .collect();
        let mut names: Vec<String> = ids
            .iter()
            .filter_map(|id| agent_names.get(id).cloned())
            .collect();
        names.sort();
        (ids.into_iter().collect(), names)
    };

    for model in deprecated {
        let provider = name_of(model.provider);
        for account in &accounts {
            let (_, names) = using(*account, model);
            if names.is_empty() {
                continue;
            }
            let message = format!(
                "{provider} has deprecated {}, which {} {}. Choose another model before \
                 {provider} removes it.",
                model.display_name,
                in_words(&names),
                if names.len() == 1 { "uses" } else { "use" },
            );
            let event = notification::Event::ModelDeprecated;
            notify(db, *account, None, event, message, now).await?;
        }
    }

    let mut agents_paused = 0;
    for model in removed {
        let provider = name_of(model.provider);
        let gone = format!("{provider} no longer lists {}", model.display_name);
        for account in &accounts {
            let (ids, names) = using(*account, model);
            if names.is_empty() {
                continue;
            }
            let pause = Pause {
                cause: "model_removed",
                about: Some(("model", json!(model.id))),
                actor: None,
            };
            let these = Condition::all().add(agent::Column::Id.is_in(ids));
            let paused = agents::pause_running(db, these, &pause, |_| gone.clone(), now).await?;
            agents_paused += paused.len() as u64;
            let message = format!(
                "{gone}, which {} {}. Choose another model for {}.",
                in_words(&names),
                if names.len() == 1 { "uses" } else { "use" },
                if names.len() == 1 { "it" } else { "them" },
            );
            let event = notification::Event::ModelRemoved;
            notify(db, *account, None, event, message, now).await?;
        }
    }
    Ok(agents_paused)
}

/// "A", "A and B", "A, B and C".
pub fn in_words(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The prices in force at `at`, by model: of each token type, the price with
/// the latest effective time that is not after `at` (CAT-004). The cost of a
/// call is computed from these (COST-002).
pub async fn prices_in_force(
    db: &impl ConnectionTrait,
    at: DateTime<Utc>,
) -> Result<HashMap<i64, Prices>, DbErr> {
    let told = model_price::Entity::find()
        .filter(model_price::Column::EffectiveFrom.lte(at))
        .order_by_asc(model_price::Column::EffectiveFrom)
        .order_by_asc(model_price::Column::Id)
        .all(db)
        .await?;
    let mut in_force: HashMap<i64, Prices> = HashMap::new();
    for price in told {
        // In the order they took effect: a later one replaces the one before.
        let prices = in_force.entry(price.provider_model_id).or_default();
        prices.0.insert(price.token_type.clone(), price);
    }
    Ok(in_force)
}

/// The prices of the model `model_id` that are in force at `at`. The cost of
/// one call is computed from these (COST-002).
pub async fn prices_of(
    db: &impl ConnectionTrait,
    model_id: i64,
    at: DateTime<Utc>,
) -> Result<Prices, DbErr> {
    let told = model_price::Entity::find()
        .filter(model_price::Column::ProviderModelId.eq(model_id))
        .filter(model_price::Column::EffectiveFrom.lte(at))
        .order_by_asc(model_price::Column::EffectiveFrom)
        .order_by_asc(model_price::Column::Id)
        .all(db)
        .await?;
    Ok(told.into_iter().collect())
}

/// The last synchronization of every provider, and when each last succeeded
/// (CAT-006).
pub async fn last_synchronizations(
    db: &impl ConnectionTrait,
) -> Result<HashMap<ProviderId, Synchronized>, DbErr> {
    let mut synchronized = HashMap::new();
    for provider in ProviderId::ALL {
        let last_of = |outcome: Option<catalog_sync::Outcome>| {
            let mut of_provider = catalog_sync::Entity::find()
                .filter(catalog_sync::Column::Provider.eq(provider))
                .order_by_desc(catalog_sync::Column::FinishedAt)
                .order_by_desc(catalog_sync::Column::Id);
            if let Some(outcome) = outcome {
                of_provider = of_provider.filter(catalog_sync::Column::Outcome.eq(outcome));
            }
            of_provider.one(db)
        };
        let last = last_of(None).await?;
        let succeeded_at = match &last {
            None => None,
            Some(last) if last.outcome == catalog_sync::Outcome::Succeeded => {
                Some(last.finished_at)
            }
            Some(_) => last_of(Some(catalog_sync::Outcome::Succeeded))
                .await?
                .map(|succeeded| succeeded.finished_at),
        };
        synchronized.insert(provider, Synchronized { last, succeeded_at });
    }
    Ok(synchronized)
}

/// Sets the price of one token type of a model, as `administrator` enters it
/// (CAT-004, ADM-001). `usd_per_million` is in US dollars for one million
/// tokens. The price is in force from `now`, and the one before it is kept.
///
/// A price that the model's provider tells is not set here. The action is
/// written to the audit trail (ADM-003).
pub async fn set_price(
    state: &AppState,
    administrator: &user::Model,
    model_id: i64,
    token_type: &str,
    usd_per_million: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let price = entered_price(usd_per_million)?;
    let transaction = state.db.begin().await?;
    // Held until the end: a synchronization of the model, or another price
    // for it, comes before all of this or after it.
    let model = provider_model::Entity::find_by_id(model_id)
        .lock(LockType::NoKeyUpdate)
        .one(&transaction)
        .await?
        .ok_or(Refusal::NoModel)?;
    let name = name_of(model.provider);
    let priced_by = state
        .providers
        .get(&model.provider)
        .map_or(&[][..], |adapter| adapter.token_types());
    let Some(token_type) = priced_by.iter().find(|known| **known == token_type) else {
        return Err(Refusal::TokenType(name).into());
    };

    let in_force = prices_in_force(&transaction, now).await?;
    let before = in_force
        .get(&model.id)
        .and_then(|prices| prices.get(token_type));
    match before {
        Some(before) if before.source == model_price::Source::Provider => {
            return Err(Refusal::ToldByProvider(name).into());
        }
        Some(before) if before.usd_per_million == price => {
            return Err(Refusal::Unchanged.into());
        }
        _ => {}
    }
    model_price::ActiveModel {
        provider_model_id: Set(model.id),
        token_type: Set((*token_type).to_owned()),
        usd_per_million: Set(price),
        source: Set(model_price::Source::Administrator),
        effective_from: Set(now),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(&transaction)
    .await?;
    let details = json!({
        "model": model.id,
        "token_type": token_type,
        "usd_per_million": price.to_string(),
    });
    let actor = Some(administrator.id);
    audit::record(&transaction, actor, "model_price_set", Some(details), now).await?;
    transaction.commit().await?;
    Ok(())
}

/// The price that an Administrator typed. Exact, and without the zeros that
/// end a fraction.
fn entered_price(text: &str) -> Result<Decimal, Refusal> {
    let price = plain_decimal(text, 7, PRICE_SCALE).ok_or(Refusal::Price)?;
    if price > Decimal::from(HIGHEST_PRICE) {
        return Err(Refusal::Price);
    }
    Ok(price)
}

/// A number as a person types it into a form: digits, with a decimal point
/// if it has a fraction. At most `whole` digits before the point and `scale`
/// after it. No sign, no exponent and no grouping: what is not plainly a
/// number is none.
///
/// Exact, and without the zeros that end a fraction.
pub fn plain_decimal(text: &str, whole: usize, scale: u32) -> Option<Decimal> {
    let text = text.trim();
    let (before, after) = text.split_once('.').unwrap_or((text, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let shaped = !before.is_empty()
        && before.len() <= whole
        && after.len() <= scale as usize
        && digits(before)
        && digits(after)
        && !text.ends_with('.');
    if !shaped {
        return None;
    }
    let number: Decimal = text.parse().ok()?;
    Some(number.normalize())
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};
    use sea_orm::{ActiveValue::NotSet, PaginatorTrait};

    use super::*;
    use crate::{
        db::{
            entity::{Owned, ai_call, audit_event},
            testing,
        },
        provider::{Role, TokenPrice, fake::Answer},
        testutil::{self, Fakes},
    };

    use ProviderId::{Claude, Gemini, Gpt, Grok};

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    fn later() -> DateTime<Utc> {
        now() + TimeDelta::hours(1)
    }

    fn much_later() -> DateTime<Utc> {
        now() + TimeDelta::hours(2)
    }

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// A model of which the list tells nothing but its identifier.
    fn listed(id: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_owned(),
            display_name: id.to_owned(),
            ..Default::default()
        }
    }

    fn price(token_type: &'static str, usd: &str) -> TokenPrice {
        TokenPrice {
            token_type,
            usd_per_million: decimal(usd),
        }
    }

    /// Why `result` was refused.
    fn refusal<T>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            Err(error) => panic!("failed: {error}"),
            Ok(_) => panic!("was not refused"),
        }
    }

    /// CAT-004: a price is entered as a plain number of dollars, and is kept
    /// exactly.
    #[test]
    fn an_entered_price_is_a_plain_number() {
        for (entered, kept) in [
            ("1.25", "1.25"),
            (" 3 ", "3"),
            ("0", "0"),
            ("0.000", "0"),
            ("15.00", "15"),
            ("0.075", "0.075"),
            ("0.000001", "0.000001"),
            ("1000000", "1000000"),
            ("007.50", "7.5"),
        ] {
            let price = entered_price(entered).unwrap();
            assert_eq!(price.to_string(), kept, "{entered}");
        }
        for entered in [
            "",
            " ",
            ".",
            ".5",
            "5.",
            "-1",
            "+1",
            "1,25",
            "1.2.5",
            "1e3",
            "$3",
            "3 USD",
            "free",
            "NaN",
            "0.0000001",
            "1000000.01",
            "1000001",
            "99999999",
            "１",
        ] {
            assert_eq!(entered_price(entered), Err(Refusal::Price), "{entered}");
        }
    }

    /// CAT-005: a model is priced when what a call costs can be told.
    #[test]
    fn a_model_without_a_price_for_input_or_output_is_unpriced() {
        let of = |token_types: &[&str], source| {
            let prices = token_types.iter().map(|token_type| {
                let price = model_price::Model {
                    id: 1,
                    provider_model_id: 1,
                    token_type: (*token_type).to_owned(),
                    usd_per_million: Decimal::ZERO,
                    source,
                    effective_from: now(),
                    created_at: now(),
                };
                ((*token_type).to_owned(), price)
            });
            Prices(prices.collect())
        };
        let administrator = model_price::Source::Administrator;
        assert!(!Prices::default().is_priced());
        assert!(!of(&["input"], administrator).is_priced());
        assert!(!of(&["output", "cache_read"], administrator).is_priced());
        // Also when the price is nothing: it is told.
        assert!(of(&["input", "output"], administrator).is_priced());
        assert!(of(&["input", "output", "cache_read"], administrator).is_priced());

        // CAT-004: a price that the provider tells is the provider's.
        assert!(!Prices::default().told_by_provider("input"));
        assert!(!of(&["input", "output"], administrator).told_by_provider("input"));
        let told = of(&["input"], model_price::Source::Provider);
        assert!(told.told_by_provider("input"));
        assert!(!told.told_by_provider("output"));
    }

    /// CAT-006: an Administrator reads why a provider's list could not be
    /// had, and what to mend.
    #[test]
    fn a_failure_says_what_went_wrong() {
        assert_eq!(
            reason(Gpt, &ProviderError::Auth),
            "GPT did not accept the key that an Administrator holds for it. The key is marked \
             invalid. Its holder replaces it on the API keys page."
        );
        assert_eq!(
            reason(Claude, &ProviderError::Timeout),
            "Claude did not answer in time."
        );
        assert_eq!(
            reason(Grok, &ProviderError::Unavailable("HTTP 503".to_owned())),
            "Grok could not be reached: HTTP 503."
        );
        let odd = ProviderError::InvalidResponse("HTTP 404".to_owned());
        assert_eq!(
            reason(Gemini, &odd),
            "Gemini did not answer with a list of models: HTTP 404."
        );
        assert!(reason(Gpt, &ProviderError::RateLimited).starts_with("GPT is limiting"));

        // CAT-008, KEY-004: what a provider answers is told without the key
        // that it was asked with.
        let key = Secret::new("sk-0123456789");
        let repeated = ProviderError::Unavailable("HTTP 502 for sk-0123456789".to_owned());
        let told = reason(Grok, &without_key(repeated, &key));
        assert_eq!(told, "Grok could not be reached: HTTP 502 for ***.");
        let odd = ProviderError::InvalidResponse("no list for sk-0123456789".to_owned());
        assert!(!reason(Grok, &without_key(odd, &key)).contains("sk-"));
        let refused = without_key(ProviderError::Auth, &key);
        assert!(matches!(refused, ProviderError::Auth));

        assert_eq!(shortened("short"), "short");
        let long = shortened(&"é".repeat(LONGEST_REASON + 10));
        assert_eq!(long.chars().count(), LONGEST_REASON);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_list_holds_each_model_once() {
        let models = whole_list(vec![
            listed("a"),
            listed("b"),
            ModelInfo {
                deprecated: true,
                ..listed("a")
            },
            listed(""),
            listed(" "),
        ]);
        assert_eq!(models, [listed("a"), listed("b")]);
    }

    #[test]
    fn agents_are_named_in_words() {
        let names = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            in_words(&names)
        };
        assert_eq!(names(&["Scalper"]), "Scalper");
        assert_eq!(names(&["Scalper", "Swing"]), "Scalper and Swing");
        assert_eq!(names(&["A", "B", "C"]), "A, B and C");
    }

    #[test]
    fn a_refusal_says_what_to_do() {
        assert_eq!(
            Refusal::Price.to_string(),
            "Enter the price in US dollars for one million tokens: a number from 0 to 1000000 \
             with at most 6 decimal places, such as 1.25."
        );
        assert_eq!(
            Refusal::ToldByProvider(Service::Grok).to_string(),
            "Grok tells this price itself. It is taken from what Grok lists."
        );
        assert_eq!(
            Refusal::TokenType(Service::Gpt).to_string(),
            "A GPT model has no price for that kind of token."
        );
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// The Administrator of [`service`], by name.
    const KEYHOLDER: &str = "keyholder";

    /// A service on an empty database with an Administrator who holds a
    /// valid key for each of `keyed`, and its test doubles. Each of those
    /// providers was asked about its key once, when it was stored.
    async fn service(keyed: &[ProviderId]) -> (AppState, Fakes) {
        let (state, fakes) = testutil::state_with_fakes();
        let state = AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..state
        };
        testutil::administrator(&state, KEYHOLDER, keyed).await;
        (state, fakes)
    }

    /// The Administrator of [`service`].
    async fn keyholder(db: &DatabaseConnection) -> user::Model {
        let address = format!("{KEYHOLDER}@example.com");
        let found = user::Entity::find().filter(user::Column::Email.eq(address));
        found.one(db).await.unwrap().expect("the account exists")
    }

    /// The stored key of `holder` for `provider`, as it stands.
    async fn stored_key(
        db: &DatabaseConnection,
        holder: &user::Model,
        provider: ProviderId,
    ) -> credential::Model {
        let found = credential::Entity::owned_by(holder.id)
            .filter(credential::Column::Service.eq(Service::from(provider)));
        found.one(db).await.unwrap().expect("the key is stored")
    }

    /// The keys that `provider` was asked with since the first `after` of
    /// its calls, oldest first.
    fn asked_since(fakes: &Fakes, provider: ProviderId, after: usize) -> Vec<String> {
        fakes.providers[&provider].asked_with().split_off(after)
    }

    /// The catalog of `provider`, in the order of the identifiers.
    async fn catalog(db: &DatabaseConnection, provider: ProviderId) -> Vec<provider_model::Model> {
        provider_model::Entity::find()
            .filter(provider_model::Column::Provider.eq(provider))
            .order_by_asc(provider_model::Column::ModelId)
            .all(db)
            .await
            .unwrap()
    }

    /// The catalogs of `providers`, one after the other.
    async fn catalogs(
        db: &DatabaseConnection,
        providers: &[ProviderId],
    ) -> Vec<provider_model::Model> {
        let mut models = Vec::new();
        for provider in providers {
            models.extend(catalog(db, *provider).await);
        }
        models
    }

    async fn model(
        db: &DatabaseConnection,
        provider: ProviderId,
        id: &str,
    ) -> provider_model::Model {
        let models = catalog(db, provider).await;
        let found = models.into_iter().find(|model| model.model_id == id);
        found.unwrap_or_else(|| panic!("{id} is not in the catalog"))
    }

    /// Every price of a model that was ever told or set, oldest first: its
    /// token type, the price, who gave it and from when.
    async fn price_history(
        db: &DatabaseConnection,
        model: &provider_model::Model,
    ) -> Vec<(String, String, model_price::Source, DateTime<Utc>)> {
        model_price::Entity::find()
            .filter(model_price::Column::ProviderModelId.eq(model.id))
            .order_by_asc(model_price::Column::EffectiveFrom)
            .order_by_asc(model_price::Column::TokenType)
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|price| {
                assert_eq!(price.created_at, price.effective_from);
                (
                    price.token_type,
                    price.usd_per_million.normalize().to_string(),
                    price.source,
                    price.effective_from,
                )
            })
            .collect()
    }

    /// The synchronizations of `provider`, oldest first.
    async fn synchronizations(
        db: &DatabaseConnection,
        provider: ProviderId,
    ) -> Vec<(catalog_sync::Outcome, Option<String>, DateTime<Utc>)> {
        catalog_sync::Entity::find()
            .filter(catalog_sync::Column::Provider.eq(provider))
            .order_by_asc(catalog_sync::Column::Id)
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|sync| (sync.outcome, sync.error, sync.finished_at))
            .collect()
    }

    async fn sync(state: &AppState, at: DateTime<Utc>) -> HashMap<ProviderId, Outcome> {
        let outcomes = synchronize(state, None, at).await.unwrap();
        let providers: Vec<ProviderId> = outcomes.iter().map(|(provider, _)| *provider).collect();
        assert_eq!(providers, ProviderId::ALL);
        outcomes.into_iter().collect()
    }

    fn changes(outcome: &Outcome) -> Changes {
        match outcome {
            Outcome::Synchronized(changes) => *changes,
            other => panic!("not synchronized: {other:?}"),
        }
    }

    /// What this module told the user, in a fixed order: the event, the
    /// agent and the message.
    async fn notified(
        db: &DatabaseConnection,
        user_id: i64,
    ) -> Vec<(notification::Event, Option<i64>, String)> {
        let events = [
            notification::Event::AgentPaused,
            notification::Event::ModelDeprecated,
            notification::Event::ModelRemoved,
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

    /// The audit trail but for what the seed of a user holds, and for the
    /// keys that were stored: each action with its actor and its details,
    /// oldest first.
    async fn audited(db: &DatabaseConnection) -> Vec<(String, Option<i64>, Value)> {
        audit_event::Entity::find()
            .filter(audit_event::Column::Action.is_not_in(["sign_in", "credential_saved"]))
            .order_by_asc(audit_event::Column::Id)
            .all(db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| {
                let details = event.details.unwrap_or_default();
                (event.action, event.actor_user_id, details)
            })
            .collect()
    }

    /// Another agent of the user, with the Strategist on the same model.
    async fn agent(
        db: &DatabaseConnection,
        owner: &testing::Seed,
        name: &str,
        state: agent::State,
    ) -> agent::Model {
        let mut new = agent::ActiveModel::from(owner.agent.clone()).reset_all();
        new.id = NotSet;
        new.name = Set(name.to_owned());
        new.state = Set(state);
        let new = new.insert(db).await.unwrap();
        role_assignment::ActiveModel {
            user_id: Set(new.user_id),
            agent_id: Set(new.id),
            role: Set(Role::Strategist),
            provider_model_id: Set(owner.provider_model.id),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
        new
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

    /// CAT-001, CAT-002, CAT-008: a synchronization fills the catalog with
    /// what each provider lists, asking each with the key that an
    /// Administrator holds for it and for its list only.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_synchronization_fills_the_catalog_with_what_each_provider_lists() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&ProviderId::ALL).await;
        let db = &state.db;
        fakes.providers[&Claude].list(vec![
            ModelInfo {
                id: "claude-new".to_owned(),
                display_name: "Claude New".to_owned(),
                deprecated: false,
                structured_output: Some(true),
                live_search: Some(false),
                effort: Some(true),
                context_tokens: Some(1_000_000),
                prices: vec![],
            },
            ModelInfo {
                id: "claude-old".to_owned(),
                display_name: " ".to_owned(),
                deprecated: true,
                ..Default::default()
            },
        ]);

        let outcomes = sync(&state, now()).await;
        let found = Changes {
            listed: 2,
            added: 2,
            ..Default::default()
        };
        assert_eq!(changes(&outcomes[&Claude]), found);
        for provider in [Gemini, Gpt, Grok] {
            let found = Changes {
                listed: 1,
                added: 1,
                ..Default::default()
            };
            assert_eq!(changes(&outcomes[&provider]), found, "{provider}");
        }

        let models = catalog(db, Claude).await;
        assert_eq!(models.len(), 2);
        let new = &models[0];
        assert_eq!(
            (new.model_id.as_str(), new.display_name.as_str()),
            ("claude-new", "Claude New")
        );
        assert_eq!(new.status, Status::Active);
        assert_eq!(new.structured_output, Some(true));
        assert_eq!(new.live_search, Some(false));
        assert_eq!(new.effort, Some(true));
        assert_eq!(new.context_tokens, Some(1_000_000));
        assert_eq!((new.first_seen_at, new.last_seen_at), (now(), now()));
        // What the list did not tell is unknown. A model without a name
        // goes by its identifier.
        let old = &models[1];
        assert_eq!(
            (old.model_id.as_str(), old.display_name.as_str()),
            ("claude-old", "claude-old")
        );
        assert_eq!(old.status, Status::Deprecated);
        assert_eq!(old.structured_output, None);
        assert_eq!(old.live_search, None);
        assert_eq!(old.effort, None);
        assert_eq!(old.context_tokens, None);
        assert!(old.status.is_usable());
        for provider in [Gemini, Gpt, Grok] {
            let models = catalog(db, provider).await;
            assert_eq!(models.len(), 1, "{provider}");
            assert_eq!(models[0].model_id, format!("{provider}-fake-1"));
        }

        // CAT-008: each provider was asked once, for its list, with the key
        // that the Administrator holds for it: the one it was asked about
        // when the key was stored.
        let holder = keyholder(db).await;
        for (provider, fake) in &fakes.providers {
            let key = testutil::provider_key(&holder, *provider);
            assert_eq!(fake.asked_with(), [key.clone(), key], "{provider}");
        }
        // The list is read for the catalog, and for no agent: no AI call is
        // recorded for it. Those on record are the checks of the four keys
        // when they were stored. The schedule is nobody's action.
        let checks = ai_call::Entity::find()
            .filter(ai_call::Column::Purpose.eq(ai_call::Purpose::Validation))
            .count(db)
            .await
            .unwrap();
        assert_eq!(checks, 4);
        assert_eq!(ai_call::Entity::find().count(db).await.unwrap(), checks);
        assert_eq!(audited(db).await, []);
        for provider in ProviderId::ALL {
            let expected = [(catalog_sync::Outcome::Succeeded, None, now())];
            assert_eq!(synchronizations(db, provider).await, expected);
        }

        // The next one finds the same models: they were seen again, and
        // nothing else changes.
        let outcomes = sync(&state, later()).await;
        let found = Changes {
            listed: 2,
            ..Default::default()
        };
        assert_eq!(changes(&outcomes[&Claude]), found);
        let again = catalog(db, Claude).await;
        assert_eq!(again.len(), 2);
        for (before, after) in models.iter().zip(&again) {
            assert_eq!(after.id, before.id);
            assert_eq!(after.first_seen_at, now());
            assert_eq!(after.last_seen_at, later());
            assert_eq!(after.status, before.status);
        }
        // What a provider tells of a model now replaces what it told.
        fakes.providers[&Claude].list(vec![
            ModelInfo {
                display_name: "Claude Newer".to_owned(),
                live_search: Some(true),
                effort: Some(false),
                context_tokens: Some(2_000_000),
                structured_output: Some(true),
                ..listed("claude-new")
            },
            listed("claude-old"),
        ]);
        sync(&state, much_later()).await;
        let new = model(db, Claude, "claude-new").await;
        assert_eq!(new.display_name, "Claude Newer");
        assert_eq!(new.live_search, Some(true));
        assert_eq!(new.effort, Some(false));
        assert_eq!(new.context_tokens, Some(2_000_000));
        assert_eq!((new.first_seen_at, new.last_seen_at), (now(), much_later()));
        // A model can stop being on its way out.
        assert_eq!(model(db, Claude, "claude-old").await.status, Status::Active);
    }

    /// CAT-003: a model that its provider no longer lists is marked removed.
    /// Its row and its prices stay.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_model_that_is_no_longer_listed_is_marked_removed_not_deleted() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Grok]).await;
        let db = &state.db;
        let staying = listed("grok-staying");
        let leaving = ModelInfo {
            prices: vec![
                price(token_type::INPUT, "3"),
                price(token_type::OUTPUT, "15"),
            ],
            ..listed("grok-leaving")
        };
        fakes.providers[&Grok].list(vec![staying.clone(), leaving.clone()]);
        sync(&state, now()).await;
        let before = model(db, Grok, "grok-leaving").await;
        let prices = price_history(db, &before).await;
        assert_eq!(prices.len(), 2);

        fakes.providers[&Grok].list(vec![staying.clone()]);
        let outcomes = sync(&state, later()).await;
        let found = Changes {
            listed: 1,
            removed: 1,
            ..Default::default()
        };
        assert_eq!(changes(&outcomes[&Grok]), found);
        let removed = model(db, Grok, "grok-leaving").await;
        assert_eq!(removed.id, before.id);
        assert_eq!(removed.status, Status::Removed);
        assert!(!removed.status.is_usable());
        // Seen last when it was last listed.
        assert_eq!(
            (removed.first_seen_at, removed.last_seen_at),
            (now(), now())
        );
        assert_eq!(price_history(db, &removed).await, prices);
        let stays = model(db, Grok, "grok-staying").await;
        assert_eq!(
            (stays.status, stays.last_seen_at),
            (Status::Active, later())
        );

        // It stays removed, and is not removed again.
        let outcomes = sync(&state, later() + TimeDelta::minutes(1)).await;
        assert_eq!(changes(&outcomes[&Grok]).removed, 0);
        assert_eq!(catalog(db, Grok).await.len(), 2);

        // Listed again, it is the same model, and usable again.
        fakes.providers[&Grok].list(vec![staying, leaving]);
        let outcomes = sync(&state, much_later()).await;
        let found = Changes {
            listed: 2,
            restored: 1,
            ..Default::default()
        };
        assert_eq!(changes(&outcomes[&Grok]), found);
        let back = model(db, Grok, "grok-leaving").await;
        assert_eq!(back.id, before.id);
        assert_eq!(back.status, Status::Active);
        assert_eq!(
            (back.first_seen_at, back.last_seen_at),
            (now(), much_later())
        );
        assert_eq!(price_history(db, &back).await, prices);
    }

    /// Service health is told how a synchronization of the schedule ended:
    /// it failed if the catalog of a provider could not be read, and a
    /// provider that no Administrator holds a key for is none that failed.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_schedule_tells_service_health_how_it_ended() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Claude, Gemini]).await;
        let told = || state.work.of(Job::Catalog);
        assert_eq!(told().last, None);

        scheduled(&state).await;
        let done = told();
        assert!(matches!(done.last, Some((_, false))), "{done:?}");
        assert_eq!(done.failed_at, None);

        fakes.providers[&Gemini].answer(Answer::Unreachable);
        scheduled(&state).await;
        let failed = told();
        assert!(matches!(failed.last, Some((_, true))), "{failed:?}");
        assert_eq!(failed.failed_at, failed.last.map(|(at, _)| at));

        // The next one that succeeds is one that did not fail. When one
        // last failed stays on record.
        fakes.providers[&Gemini].answer(Answer::Models);
        scheduled(&state).await;
        let again = told();
        assert!(matches!(again.last, Some((_, false))), "{again:?}");
        assert_eq!(again.failed_at, failed.failed_at);
    }

    /// CAT-006: a provider that fails leaves its part of the catalog as it
    /// was and holds up no other. The outcome of each is kept.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_provider_that_fails_changes_nothing_and_holds_up_no_other() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&ProviderId::ALL).await;
        let db = &state.db;
        sync(&state, now()).await;
        let others = [Gemini, Gpt, Grok];
        let before = catalogs(db, &others).await;

        fakes.providers[&Claude].list(vec![listed("claude-fake-2")]);
        fakes.providers[&Gemini].answer(Answer::Unreachable);
        fakes.providers[&Gpt].answer(Answer::Rejected);
        // A list without a model is not a provider that withdrew them all.
        fakes.providers[&Grok].list(vec![listed("")]);
        let outcomes = sync(&state, later()).await;

        let found = Changes {
            listed: 1,
            added: 1,
            removed: 1,
            ..Default::default()
        };
        assert_eq!(changes(&outcomes[&Claude]), found);
        let timed_out = "Gemini did not answer in time.";
        let refused = "GPT did not accept the key that an Administrator holds for it. The key \
                       is marked invalid. Its holder replaces it on the API keys page.";
        let empty = "Grok listed no model that an agent can use. The catalog is as it was.";
        assert_eq!(outcomes[&Gemini], Outcome::Failed(timed_out.to_owned()));
        assert_eq!(outcomes[&Gpt], Outcome::Failed(refused.to_owned()));
        assert_eq!(outcomes[&Grok], Outcome::Failed(empty.to_owned()));

        // Not a model of theirs is touched: none removed, none seen again.
        let after = catalogs(db, &others).await;
        assert_eq!(after, before);
        assert_eq!(after.len(), 3);
        assert!(after.iter().all(|model| model.status == Status::Active));
        let gone = model(db, Claude, "claude-fake-1").await;
        assert_eq!(gone.status, Status::Removed);

        let failed = catalog_sync::Outcome::Failed;
        let succeeded = catalog_sync::Outcome::Succeeded;
        for (provider, reason) in [(Gemini, timed_out), (Gpt, refused), (Grok, empty)] {
            let expected = [
                (succeeded, None, now()),
                (failed, Some(reason.to_owned()), later()),
            ];
            assert_eq!(synchronizations(db, provider).await, expected);
        }
        let last = last_synchronizations(db).await.unwrap();
        // Administrators see the outcome of the last one, users the time
        // that the catalog was last brought in line.
        let of_gemini = &last[&Gemini];
        let attempt = of_gemini.last.as_ref().unwrap();
        assert_eq!((attempt.outcome, attempt.finished_at), (failed, later()));
        assert_eq!(attempt.error.as_deref(), Some(timed_out));
        assert_eq!(of_gemini.succeeded_at, Some(now()));
        let of_claude = &last[&Claude];
        let attempt = of_claude.last.as_ref().unwrap();
        assert_eq!(
            (attempt.outcome, attempt.error.as_deref()),
            (succeeded, None)
        );
        assert_eq!(of_claude.succeeded_at, Some(later()));

        // Once the provider answers again, its catalog is brought in line.
        fakes.providers[&Gemini].answer(Answer::Models);
        let outcomes = sync(&state, much_later()).await;
        assert_eq!(changes(&outcomes[&Gemini]).listed, 1);
        // GPT is not asked again with the key that it refused.
        assert_eq!(outcomes[&Gpt], Outcome::NoKey);
        let last = last_synchronizations(db).await.unwrap();
        assert_eq!(last[&Gemini].succeeded_at, Some(much_later()));
        assert_eq!(last[&Gpt].succeeded_at, Some(now()));
        let attempt = last[&Gpt].last.as_ref().unwrap();
        assert_eq!((attempt.outcome, attempt.finished_at), (failed, later()));
    }

    /// CAT-008: a provider is asked with the valid key of an Administrator
    /// and with no other. One that no Administrator holds a valid key for is
    /// not asked, and nothing stands in for the key: not the key of a User,
    /// and not a key that is known to be invalid.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_provider_that_no_administrator_holds_a_valid_key_for_is_not_asked() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Claude, Gemini]).await;
        let db = &state.db;
        let holder = keyholder(db).await;
        // A User holds a valid key for GPT, and the key of the Administrator
        // for Gemini is known to be invalid. Nobody holds one for Grok.
        let ada = testing::account(db, "ada", now()).await;
        testutil::store_keys(&state, &ada, &[Gpt]).await;
        let mut invalid: credential::ActiveModel = stored_key(db, &holder, Gemini).await.into();
        invalid.validation_state = Set(ValidationState::Invalid);
        invalid.update(db).await.unwrap();
        assert_eq!(with_a_key(db).await.unwrap(), HashSet::from([Claude]));

        let outcomes = sync(&state, now()).await;
        assert_eq!(changes(&outcomes[&Claude]).added, 1);
        for (provider, stored) in [(Gemini, 1), (Gpt, 1), (Grok, 0)] {
            assert_eq!(outcomes[&provider], Outcome::NoKey, "{provider}");
            // Asked about the key that was stored, and not since.
            assert_eq!(asked_since(&fakes, provider, stored), [""; 0], "{provider}");
            assert!(catalog(db, provider).await.is_empty());
            assert_eq!(synchronizations(db, provider).await, []);
        }
        let last = last_synchronizations(db).await.unwrap();
        assert_eq!(last[&Gpt], Synchronized::default());
        assert_eq!(last[&Claude].succeeded_at, Some(now()));

        // The key of an account is one that the catalog is read with from
        // when the account is an Administrator's.
        let mut promoted: user::ActiveModel = ada.clone().into();
        promoted.role = Set(user::Role::Administrator);
        promoted.update(db).await.unwrap();
        assert_eq!(with_a_key(db).await.unwrap(), HashSet::from([Claude, Gpt]));
        let outcomes = sync(&state, later()).await;
        assert_eq!(changes(&outcomes[&Gpt]).added, 1);
        assert_eq!(
            asked_since(&fakes, Gpt, 1),
            [testutil::provider_key(&ada, Gpt)]
        );
        assert_eq!(outcomes[&Grok], Outcome::NoKey);
    }

    /// CAT-008, KEY-009: a provider is asked with the key of the
    /// Administrator who asks, and otherwise with that of the first
    /// Administrator who holds one. A key that the provider refuses is found
    /// invalid, as wherever a key is refused, and the next is tried.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_refused_key_is_found_invalid_and_the_next_administrator_s_is_tried() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Claude]).await;
        let db = &state.db;
        let first = keyholder(db).await;
        let second = testutil::administrator(&state, "second", &[Claude]).await;
        let key = |holder: &user::Model| testutil::provider_key(holder, Claude);
        // Each key was asked about when it was stored.
        let mut asked = 2;
        let mut since = |fakes: &Fakes| {
            let with = asked_since(fakes, Claude, asked);
            asked += with.len();
            with
        };

        // The schedule: the key of the first Administrator who holds one.
        let outcomes = sync(&state, now()).await;
        assert_eq!(changes(&outcomes[&Claude]).added, 1);
        assert_eq!(since(&fakes), [key(&first)]);
        // On demand: the key of the Administrator who asks.
        synchronize(&state, Some(second.id), now()).await.unwrap();
        assert_eq!(since(&fakes), [key(&second)]);
        synchronize(&state, Some(first.id), now()).await.unwrap();
        assert_eq!(since(&fakes), [key(&first)]);

        // Claude accepts the key of the first no longer: it is found
        // invalid, its holder is told, and the key of the second lists.
        fakes.providers[&Claude].refuse(&key(&first));
        let outcomes = sync(&state, later()).await;
        assert_eq!(changes(&outcomes[&Claude]).listed, 1);
        assert_eq!(since(&fakes), [key(&first), key(&second)]);
        let refused = stored_key(db, &first, Claude).await;
        assert_eq!(refused.validation_state, ValidationState::Invalid);
        assert_eq!(refused.validated_at, Some(later()));
        let valid = stored_key(db, &second, Claude).await;
        assert_eq!(valid.validation_state, ValidationState::Valid);
        let told = notification::Entity::owned_by(first.id)
            .filter(notification::Column::Event.eq(notification::Event::CredentialInvalid))
            .all(db)
            .await
            .unwrap();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(
            told[0]
                .message
                .starts_with("Your Claude key is no longer valid."),
            "{told:?}"
        );
        let expected = [(catalog_sync::Outcome::Succeeded, None, later())];
        assert_eq!(synchronizations(db, Claude).await[3..], expected);
        // Nobody's action found it out: the service did.
        let found: Vec<_> = audited(db).await.into_iter().rev().take(1).collect();
        let details = json!({ "user": first.id, "service": "claude", "agents_paused": 0 });
        assert_eq!(found, [("credential_invalid".to_owned(), None, details)]);

        // From then on the key that is left is the one that is asked with,
        // also for the Administrator whose own is invalid.
        synchronize(&state, Some(first.id), later()).await.unwrap();
        assert_eq!(since(&fakes), [key(&second)]);

        // Once Claude accepts none, the synchronization fails, and says what
        // is to be done. Then no key is left to ask with.
        fakes.providers[&Claude].refuse(&key(&second));
        let outcomes = sync(&state, much_later()).await;
        let reason = "Claude did not accept the key that an Administrator holds for it. The key \
                      is marked invalid. Its holder replaces it on the API keys page.";
        assert_eq!(outcomes[&Claude], Outcome::Failed(reason.to_owned()));
        assert_eq!(since(&fakes), [key(&second)]);
        let refused = stored_key(db, &second, Claude).await;
        assert_eq!(refused.validation_state, ValidationState::Invalid);
        assert_eq!(catalog(db, Claude).await.len(), 1);
        assert_eq!(with_a_key(db).await.unwrap(), HashSet::new());
        let outcomes = sync(&state, much_later()).await;
        assert_eq!(outcomes[&Claude], Outcome::NoKey);
        assert_eq!(since(&fakes), [""; 0]);
    }

    /// CAT-004: where a provider's list tells prices, they are taken from
    /// it, and a change is a new price with its own date.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_price_that_a_provider_tells_is_kept_with_its_date() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Grok]).await;
        let db = &state.db;
        let told = |input: &str, output: &str| {
            let prices = vec![
                price(token_type::INPUT, input),
                price(token_type::CACHE_READ, "0.2"),
                price(token_type::OUTPUT, output),
            ];
            vec![
                ModelInfo {
                    prices,
                    ..listed("grok-priced")
                },
                listed("grok-untold"),
            ]
        };
        fakes.providers[&Grok].list(told("1.25", "2.5"));

        let outcomes = sync(&state, now()).await;
        assert_eq!(changes(&outcomes[&Grok]).prices, 3);
        let priced = model(db, Grok, "grok-priced").await;
        let untold = model(db, Grok, "grok-untold").await;
        let provider = model_price::Source::Provider;
        let text =
            |token_type: &str, usd: &str, at| (token_type.to_owned(), usd.to_owned(), provider, at);
        let first = vec![
            text("cache_read", "0.2", now()),
            text("input", "1.25", now()),
            text("output", "2.5", now()),
        ];
        assert_eq!(price_history(db, &priced).await, first);
        assert_eq!(price_history(db, &untold).await, []);

        // Told the same again, nothing is added.
        let outcomes = sync(&state, later()).await;
        assert_eq!(changes(&outcomes[&Grok]).prices, 0);
        assert_eq!(price_history(db, &priced).await, first);

        // One price changes: it is a new price, and the old one stays.
        fakes.providers[&Grok].list(told("1.25", "3"));
        let outcomes = sync(&state, much_later()).await;
        assert_eq!(changes(&outcomes[&Grok]).prices, 1);
        let mut history = first.clone();
        history.push(text("output", "3", much_later()));
        assert_eq!(price_history(db, &priced).await, history);

        // The price in force at a time is the latest that is not after it.
        let output_at = async |at| {
            let in_force = prices_in_force(db, at).await.unwrap();
            let prices = in_force.get(&priced.id).cloned().unwrap_or_default();
            let output = prices.get(token_type::OUTPUT);
            output.map(|price| price.usd_per_million.normalize().to_string())
        };
        assert_eq!(output_at(now() - TimeDelta::seconds(1)).await, None);
        assert_eq!(output_at(now()).await.as_deref(), Some("2.5"));
        assert_eq!(output_at(later()).await.as_deref(), Some("2.5"));
        assert_eq!(output_at(much_later()).await.as_deref(), Some("3"));

        // CAT-005: priced, and the other one is not.
        let in_force = prices_in_force(db, much_later()).await.unwrap();
        assert!(in_force[&priced.id].is_priced());
        assert!(in_force[&priced.id].told_by_provider("input"));
        assert!(!in_force.contains_key(&untold.id));

        // Such a price is not set by hand.
        let admin = testing::seed(db, "admin", now()).await.user;
        for token_type in ["input", "output", "cache_read"] {
            let set = set_price(&state, &admin, priced.id, token_type, "9", much_later()).await;
            assert_eq!(refusal(set), Refusal::ToldByProvider(Service::Grok));
        }
        assert_eq!(price_history(db, &priced).await, history);
        // One that the provider does not tell is.
        set_price(&state, &admin, untold.id, "input", "9", much_later())
            .await
            .unwrap();
        let in_force = prices_in_force(db, much_later()).await.unwrap();
        assert!(!in_force[&untold.id].told_by_provider("input"));
        // Once the provider tells it, the provider's price is in force.
        let mut both = told("1.25", "3");
        both[1].prices = vec![price(token_type::INPUT, "7")];
        fakes.providers[&Grok].list(both);
        let at = much_later() + TimeDelta::minutes(1);
        let outcomes = sync(&state, at).await;
        assert_eq!(changes(&outcomes[&Grok]).prices, 1);
        let administrator = model_price::Source::Administrator;
        let by_hand = (
            "input".to_owned(),
            "9".to_owned(),
            administrator,
            much_later(),
        );
        assert_eq!(
            price_history(db, &untold).await,
            [by_hand, text("input", "7", at)]
        );
        let in_force = prices_in_force(db, at).await.unwrap();
        assert!(in_force[&untold.id].told_by_provider("input"));
    }

    /// CAT-004, CAT-005, ADM-003: where a provider tells no price, an
    /// Administrator sets it. Every change is kept with its date, and is
    /// written to the audit trail.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_sets_the_prices_that_no_provider_tells() {
        let _turn = testing::TURN.lock().await;
        let (state, _fakes) = service(&[Claude]).await;
        let db = &state.db;
        sync(&state, now()).await;
        let admin = testing::seed(db, "admin", now()).await.user;
        let claude = model(db, Claude, "claude-fake-1").await;
        let priced = async |at| {
            let in_force = prices_in_force(db, at).await.unwrap();
            in_force.get(&claude.id).is_some_and(Prices::is_priced)
        };
        assert!(!priced(now()).await);

        set_price(&state, &admin, claude.id, "input", "3.00", later())
            .await
            .unwrap();
        // The price of its output is still missing: unpriced.
        assert!(!priced(later()).await);
        set_price(&state, &admin, claude.id, "output", " 15 ", later())
            .await
            .unwrap();
        assert!(priced(later()).await);
        // Not before it was set.
        assert!(!priced(now()).await);

        // A change is a new price. The one before it stays.
        set_price(&state, &admin, claude.id, "input", "2.5", much_later())
            .await
            .unwrap();
        let administrator = model_price::Source::Administrator;
        let text = |token_type: &str, usd: &str, at| {
            (token_type.to_owned(), usd.to_owned(), administrator, at)
        };
        let history = vec![
            text("input", "3", later()),
            text("output", "15", later()),
            text("input", "2.5", much_later()),
        ];
        assert_eq!(price_history(db, &claude).await, history);
        let in_force = prices_in_force(db, much_later()).await.unwrap();
        let input = in_force[&claude.id].get("input").unwrap();
        assert_eq!(input.usd_per_million, decimal("2.5"));
        assert!(!in_force[&claude.id].told_by_provider("input"));

        // What is refused changes nothing.
        let at = much_later() + TimeDelta::minutes(1);
        for (model_id, token_type, entered, expected) in [
            (0, "input", "1", Refusal::NoModel),
            (
                claude.id,
                "cache_write",
                "1",
                Refusal::TokenType(Service::Claude),
            ),
            (
                claude.id,
                "tokens",
                "1",
                Refusal::TokenType(Service::Claude),
            ),
            (claude.id, "", "1", Refusal::TokenType(Service::Claude)),
            (claude.id, "input", "-1", Refusal::Price),
            (claude.id, "input", "", Refusal::Price),
            (claude.id, "input", "2.50", Refusal::Unchanged),
            (claude.id, "output", "15", Refusal::Unchanged),
        ] {
            let set = set_price(&state, &admin, model_id, token_type, entered, at).await;
            assert_eq!(refusal(set), expected, "{token_type} {entered}");
        }
        assert_eq!(price_history(db, &claude).await, history);

        // A synchronization leaves a price that was set as it is.
        sync(&state, at).await;
        assert_eq!(price_history(db, &claude).await, history);

        let set = |token_type: &str, usd: &str| {
            let details = json!({
                "model": claude.id,
                "token_type": token_type,
                "usd_per_million": usd,
            });
            ("model_price_set".to_owned(), Some(admin.id), details)
        };
        assert_eq!(
            audited(db).await,
            [set("input", "3"), set("output", "15"), set("input", "2.5")]
        );
    }

    /// CAT-007: when a model becomes deprecated, the users whose agents use
    /// it are told, once.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_deprecated_model_is_told_to_the_users_of_its_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Gpt]).await;
        let db = &state.db;
        // Each has an agent with the Strategist on a GPT model of their own.
        let ada = testing::seed(db, "ada", now()).await;
        let bob = testing::seed(db, "bob", now()).await;
        let running = agent::State::Running;
        set_state(db, &ada.agent, running).await;
        agent(db, &ada, "Swing", agent::State::Stopped).await;
        let both = |ada_deprecated| {
            vec![
                ModelInfo {
                    display_name: "GPT fake".to_owned(),
                    deprecated: ada_deprecated,
                    ..listed("gpt-fake-ada")
                },
                listed("gpt-fake-bob"),
            ]
        };
        fakes.providers[&Gpt].list(both(false));
        let outcomes = sync(&state, now()).await;
        assert_eq!(changes(&outcomes[&Gpt]).deprecated, 0);
        assert_eq!(notified(db, ada.user.id).await, []);

        fakes.providers[&Gpt].list(both(true));
        let outcomes = sync(&state, later()).await;
        let found = changes(&outcomes[&Gpt]);
        assert_eq!((found.deprecated, found.agents_paused), (1, 0));
        let told = [(
            notification::Event::ModelDeprecated,
            None,
            "GPT has deprecated GPT fake, which Scalper and Swing use. Choose another model \
             before GPT removes it."
                .to_owned(),
        )];
        assert_eq!(notified(db, ada.user.id).await, told);
        // Nobody else is told, and no agent is paused: the model still works.
        assert_eq!(notified(db, bob.user.id).await, []);
        assert_eq!(state_of(db, &ada.agent).await, running);
        let deprecated = model(db, Gpt, "gpt-fake-ada").await;
        assert_eq!(deprecated.status, Status::Deprecated);
        assert!(deprecated.status.is_usable());

        // Deprecated still, the user is not told again.
        sync(&state, much_later()).await;
        assert_eq!(notified(db, ada.user.id).await, told);
        // No state of an agent changed, so the audit trail holds nothing.
        assert_eq!(audited(db).await, []);
    }

    /// CAT-007: when a model is removed, the running agents that use it are
    /// paused and their users are told. AGT-004: each change of state is
    /// recorded with its cause.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_removed_model_pauses_the_agents_that_use_it() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Gpt]).await;
        let db = &state.db;
        let ada = testing::seed(db, "ada", now()).await;
        let bob = testing::seed(db, "bob", now()).await;
        let gone = testing::seed(db, "gone", now()).await;
        let running = agent::State::Running;
        for owner in [&ada, &bob, &gone] {
            set_state(db, &owner.agent, running).await;
        }
        let swing = agent(db, &ada, "Swing", agent::State::Stopped).await;
        let second = agent(db, &ada, "Momentum", running).await;
        // An account that was deleted: nothing is told to it.
        let mut deleted: user::ActiveModel = gone.user.clone().into();
        deleted.deleted_at = Set(Some(now()));
        deleted.update(db).await.unwrap();

        // GPT lists the model of bob and no other.
        fakes.providers[&Gpt].list(vec![listed("gpt-fake-bob")]);
        let outcomes = sync(&state, later()).await;
        let found = Changes {
            listed: 1,
            removed: 2,
            agents_paused: 2,
            ..Default::default()
        };
        assert_eq!(changes(&outcomes[&Gpt]), found);

        let removed = model(db, Gpt, "gpt-fake-ada").await;
        assert_eq!(removed.status, Status::Removed);
        let paused = agent::State::Paused;
        assert_eq!(state_of(db, &ada.agent).await, paused);
        assert_eq!(state_of(db, &second).await, paused);
        // An agent that does not run is not paused. Its user is told all
        // the same: it cannot start with the model.
        assert_eq!(state_of(db, &swing).await, agent::State::Stopped);
        assert_eq!(state_of(db, &bob.agent).await, running);
        assert_eq!(state_of(db, &gone.agent).await, running);

        let paused_event = notification::Event::AgentPaused;
        let mut expected = vec![
            (
                notification::Event::ModelRemoved,
                None,
                "GPT no longer lists GPT fake, which Momentum, Scalper and Swing use. Choose \
                 another model for them."
                    .to_owned(),
            ),
            (
                paused_event,
                Some(ada.agent.id),
                "Scalper is paused: GPT no longer lists GPT fake.".to_owned(),
            ),
            (
                paused_event,
                Some(second.id),
                "Momentum is paused: GPT no longer lists GPT fake.".to_owned(),
            ),
        ];
        expected.sort_by_key(|(_, agent, message)| (*agent, message.clone()));
        assert_eq!(notified(db, ada.user.id).await, expected);
        assert_eq!(notified(db, bob.user.id).await, []);
        assert_eq!(notified(db, gone.user.id).await, []);

        // The service paused them: nobody is the actor (ADM-002).
        let mut events = audited(db).await;
        events.sort_by_key(|(_, _, details)| details["agent"].as_i64());
        let pause_of = |agent: &agent::Model| {
            let details = json!({
                "user": ada.user.id,
                "agent": agent.id,
                "cause": "model_removed",
                "model": removed.id,
            });
            ("agent_paused".to_owned(), None, details)
        };
        assert_eq!(events, [pause_of(&ada.agent), pause_of(&second)]);

        // Removed still, nothing happens again.
        sync(&state, later() + TimeDelta::minutes(1)).await;
        assert_eq!(notified(db, ada.user.id).await, expected);

        // Listed again, the model is usable, and the agents stay paused:
        // resuming them is the user's to do.
        fakes.providers[&Gpt].list(vec![listed("gpt-fake-ada"), listed("gpt-fake-bob")]);
        let outcomes = sync(&state, much_later()).await;
        let found = changes(&outcomes[&Gpt]);
        assert_eq!((found.restored, found.agents_paused), (1, 0));
        assert_eq!(model(db, Gpt, "gpt-fake-ada").await.status, Status::Active);
        assert_eq!(state_of(db, &ada.agent).await, paused);
        assert_eq!(notified(db, ada.user.id).await, expected);
    }

    /// CAT-002, ADM-003: a synchronization that an Administrator asks for is
    /// written to the audit trail, with how it ended for each provider.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_synchronization_on_demand_is_written_to_the_audit_trail() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service(&[Claude, Gemini]).await;
        let db = &state.db;
        let admin = testing::seed(db, "admin", now()).await.user;
        fakes.providers[&Gemini].answer(Answer::Unreachable);

        let outcomes = synchronize(&state, Some(admin.id), now()).await.unwrap();
        assert_eq!(outcomes.len(), 4);
        let details = json!({
            "claude": "succeeded",
            "gemini": "failed",
            "gpt": "no_key",
            "grok": "no_key",
        });
        let event = ("catalog_synchronized".to_owned(), Some(admin.id), details);
        assert_eq!(audited(db).await, std::slice::from_ref(&event));
        assert_eq!(catalog(db, Claude).await.len(), 1);

        // CAT-008: so is the synchronization of the one provider that an
        // Administrator stores a key for. No other provider is asked.
        let holder = keyholder(db).await;
        fakes.providers[&Gemini].answer(Answer::Models);
        let asked = fakes.providers[&Claude].asked_with().len();
        let ended = synchronize_one(&state, Gemini, holder.id, later()).await;
        assert_eq!(changes(&ended.unwrap()).added, 1);
        assert_eq!(fakes.providers[&Claude].asked_with().len(), asked);
        let details = json!({ "gemini": "succeeded" });
        let one = ("catalog_synchronized".to_owned(), Some(holder.id), details);
        assert_eq!(audited(db).await, [event, one]);
        let expected = [
            (
                catalog_sync::Outcome::Failed,
                Some("Gemini did not answer in time.".to_owned()),
                now(),
            ),
            (catalog_sync::Outcome::Succeeded, None, later()),
        ];
        assert_eq!(synchronizations(db, Gemini).await, expected);
        assert_eq!(synchronizations(db, Claude).await.len(), 1);
    }
}
