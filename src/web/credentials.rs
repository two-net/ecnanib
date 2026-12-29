//! The API keys page (KEY-001 to KEY-009): the user's Binance key and
//! their key for each AI provider, masked, with their validation state.
//!
//! The rules are in [`credentials`]. A key travels one way: from the form to
//! the rules. No page shows one again (KEY-003), and a form that is refused
//! comes back with the reason and with nothing that was typed (KEY-004).
//!
//! The page tells what the last check of each key found: what Binance allows
//! it, and whether the models that the agents of the user have are among
//! those that a provider offers to it. The form of a key and the question
//! before one is deleted are pages of their own, which the script opens over
//! this one.
//!
//! A credential is addressed by its service, never by an identifier, and
//! always as the signed-in user's: there is no address for the credential
//! of another user (ACC-004, ADM-002).
//!
//! The key that an Administrator stores for a provider is also what the
//! model catalog of that provider is read with (CAT-008). The page tells an
//! Administrator so, and the catalog of the provider is read as soon as the
//! key is stored.
//!
//! The page tells a new user what the way to a first agent needs of it
//! (USE-001): that an agent on paper needs no Binance key, who gives out the
//! key of each AI provider, and, once one is stored, where to go on.

use std::net::IpAddr;

use askama::Template;
use axum::{
    Form, Router,
    extract::{FromRequestParts, Path, Query, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use sea_orm::{DerivePartialModel, PaginatorTrait, prelude::Json};
use serde::Deserialize;

use super::{
    minute, page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState, agents,
    catalog::{self, in_words},
    config::Secret,
    credentials::{self, Checked, Refusal},
    db::entity::{
        agent,
        credential::{self, Service, ValidationState},
        user,
    },
    provider::ProviderId,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/credentials", get(credentials_page))
        .route("/credentials/{service}", get(key_page).post(save))
        .route("/credentials/{service}/check", post(check))
        .route(
            "/credentials/{service}/delete",
            get(delete_page).post(delete),
        )
}

/// The service that the address of a request names. An address that names
/// none does not exist.
struct Named(Service);

impl<S: Send + Sync> FromRequestParts<S> for Named {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let named = Path::<String>::from_request_parts(parts, state).await;
        named
            .ok()
            .and_then(|Path(slug)| Service::named(&slug))
            .map(Self)
            .ok_or(StatusCode::NOT_FOUND)
    }
}

#[derive(Template)]
#[template(path = "credentials.html")]
struct CredentialsPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    /// Where the service's requests come from (KEY-008).
    outbound_ips: &'a [IpAddr],
    services: Vec<ServiceView>,
    /// The user is an Administrator: the model catalog is read with their
    /// key of a provider (CAT-008).
    administrator: bool,
    /// Whether the user holds a valid key of an AI provider: one that an
    /// agent can decide with.
    decides: bool,
    /// Whether the page leads on to a first agent (USE-001): the user holds
    /// a valid key of an AI provider, and has no agent yet.
    next: bool,
}

/// What a page reads of a stored credential: all but the encrypted key,
/// which no page has a use for (KEY-004).
#[derive(DerivePartialModel)]
#[sea_orm(entity = "credential::Entity")]
struct Shown {
    service: Service,
    masked: String,
    validation_state: ValidationState,
    validated_at: Option<DateTime<Utc>>,
    spot_trading: Option<bool>,
    futures_trading: Option<bool>,
    ip_restricted: Option<bool>,
    one_way: Option<bool>,
    models: Option<Json>,
}

impl Shown {
    fn is_valid(&self) -> bool {
        self.validation_state == ValidationState::Valid
    }

    /// The last characters of the key, which tell it from another. All that
    /// a page shows of it (KEY-003).
    fn ending(&self) -> String {
        let (_, last) = self.masked.rsplit_once('…').unwrap_or_default();
        last.to_owned()
    }
}

/// One service on the page, with what is shown of its stored key.
struct ServiceView {
    service: Service,
    /// Who gives out the key of an AI provider (USE-001). None for Binance.
    issuer: Option<&'static str>,
    stored: Option<StoredView>,
}

/// The company that a user gets the key of `service` from: an AI provider
/// is known by the name of its models, and its key is had from its maker.
fn issuer(service: Service) -> Option<&'static str> {
    service.provider().map(ProviderId::issuer)
}

/// All that the page shows of a stored credential (KEY-003).
struct StoredView {
    ending: String,
    valid: bool,
    /// When its service was last asked about it, in UTC.
    checked: String,
    /// What that check found (KEY-006, KEY-007).
    checks: Vec<Check>,
    /// The Futures account of the key is not in the mode that an agent
    /// needs there (EXC-006).
    hedge_mode: bool,
    /// The key works from any address (KEY-008).
    unrestricted: bool,
}

/// One thing that a check found of a key.
#[derive(Debug, PartialEq, Eq)]
struct Check {
    /// How it stands, by the mark of `signs.html` that shows it: `yes`, `no`
    /// for what is to be put right, or `without` for what the key was not
    /// given, which an agent may need or not.
    mark: &'static str,
    found: String,
}

impl Check {
    fn new(mark: &'static str, found: impl Into<String>) -> Self {
        Self {
            mark,
            found: found.into(),
        }
    }

    /// What Binance allows the key. A market that it may not trade on is no
    /// fault of the key.
    fn enabled(what: &str, enabled: bool) -> Self {
        match enabled {
            true => Self::new("yes", format!("{what} is enabled")),
            false => Self::new("without", format!("{what} is not enabled")),
        }
    }

    /// Whether the models `chosen`, those of this provider that the agents
    /// of the user have, are among those that it `offers` to the key. Each
    /// is its identifier and its name.
    fn reach(offers: &[&str], chosen: &[(&str, &str)]) -> Self {
        let missing: Vec<String> = chosen
            .iter()
            .filter(|(id, _)| !offers.contains(id))
            .map(|(_, name)| (*name).to_owned())
            .collect();
        match (missing.is_empty(), chosen.len(), offers.len()) {
            (false, ..) => Self::new("no", format!("Out of reach: {}", in_words(&missing))),
            (true, 0, 0) => Self::new("no", "No model is reachable"),
            (true, 0, 1) => Self::new("yes", "1 model is reachable"),
            (true, 0, offered) => Self::new("yes", format!("{offered} models are reachable")),
            (true, 1, _) => Self::new("yes", "The selected model is reachable"),
            (true, ..) => Self::new("yes", "The selected models are reachable"),
        }
    }
}

/// A model that the agents of a user have: its provider, its identifier
/// there and its name.
type Chosen = (ProviderId, String, String);

impl StoredView {
    /// `chosen` holds the models that the agents of the user have, of every
    /// provider.
    fn of(stored: &Shown, chosen: &[Chosen]) -> Self {
        let valid = stored.is_valid();
        // Of a key that is not accepted, what was found before says nothing.
        let known = |found: Option<bool>| found.filter(|_| valid);
        let one_way = known(stored.one_way).filter(|_| stored.futures_trading == Some(true));
        let mut checks = vec![match valid {
            true => Check::new("yes", "Key accepted"),
            false => Check::new("no", "Key not accepted"),
        }];
        if let Some(spot) = known(stored.spot_trading) {
            checks.push(Check::enabled("Spot trading", spot));
        }
        if let Some(futures) = known(stored.futures_trading) {
            checks.push(Check::enabled("Futures trading", futures));
        }
        if let Some(restricted) = known(stored.ip_restricted) {
            // KEY-007: a key that could withdraw is not valid.
            checks.push(Check::new("yes", "Withdrawals are disabled, as required"));
            checks.push(match restricted {
                true => Check::new("yes", "Restricted to IP addresses"),
                false => Check::new("no", "Not restricted to IP addresses"),
            });
        }
        if let Some(one_way) = one_way {
            checks.push(match one_way {
                true => Check::new("yes", "Futures account in one-way mode"),
                false => Check::new("no", "Futures account in hedge mode"),
            });
        }
        let offers = stored.models.as_ref().and_then(Json::as_array);
        if let (true, Some(offers)) = (valid, offers) {
            let offers: Vec<&str> = offers.iter().filter_map(Json::as_str).collect();
            let chosen: Vec<(&str, &str)> = chosen
                .iter()
                .filter(|(provider, ..)| Some(*provider) == stored.service.provider())
                .map(|(_, id, name)| (id.as_str(), name.as_str()))
                .collect();
            checks.push(Check::reach(&offers, &chosen));
        }
        Self {
            ending: stored.ending(),
            valid,
            checked: stored
                .validated_at
                .map_or_else(|| "never".to_owned(), minute),
            checks,
            hedge_mode: one_way == Some(false),
            unrestricted: known(stored.ip_restricted) == Some(false),
        }
    }
}

/// The page that takes a key, which is stored in place of the one before
/// (KEY-009).
#[derive(Template)]
#[template(path = "credential_form.html")]
struct KeyPage<'a> {
    account: Option<Account<'a>>,
    error: Option<String>,
    service: Service,
    issuer: Option<&'static str>,
    /// The last characters of the key that is stored now.
    ending: Option<String>,
    /// Where the service's requests come from (KEY-008).
    outbound_ips: &'a [IpAddr],
}

/// The page that asks before a key is deleted, with what follows from it
/// (KEY-009).
#[derive(Template)]
#[template(path = "credential_delete.html")]
struct DeletePage<'a> {
    account: Option<Account<'a>>,
    service: Service,
    ending: String,
}

/// The form of a key. It cannot be printed, and what it held is wiped when
/// the request is done: both fields are secrets.
#[derive(Deserialize)]
struct KeyForm {
    api_key: Secret,
    /// Binance only.
    #[serde(default = "no_secret")]
    api_secret: Secret,
}

fn no_secret() -> Secret {
    Secret::new("")
}

/// What an action that was carried out leaves in the address of the page it
/// returns to.
#[derive(Deserialize)]
struct Done {
    done: Option<String>,
    service: Option<String>,
    paused: Option<String>,
}

impl Done {
    /// Only what is known is said: nothing of the address reaches the page.
    fn notice(&self) -> Option<String> {
        let service = Service::named(self.service.as_deref()?)?;
        let paused = self.paused.as_deref().and_then(|count| count.parse().ok());
        let paused = paused_agents(paused.unwrap_or(0));
        match self.done.as_deref()? {
            "saved" => Some(format!(
                "Your {service} key is stored. {service} accepts it.{paused}"
            )),
            "checked" => Some(format!("{service} accepts your key.{paused}")),
            "deleted" => Some(format!("Your {service} key is deleted.{paused}")),
            _ => None,
        }
    }
}

/// A sentence on the agents that an action paused, if it paused any.
fn paused_agents(count: u64) -> String {
    match count {
        0 => String::new(),
        1 => " 1 running agent that depends on it is paused.".to_owned(),
        count => format!(" {count} running agents that depend on it are paused."),
    }
}

/// Where an action that was carried out leads: back to the page, so that
/// reloading it repeats nothing.
fn done(action: &str, service: Service, agents_paused: u64) -> Response {
    let service = service.slug();
    let paused = match agents_paused {
        0 => String::new(),
        count => format!("&paused={count}"),
    };
    Redirect::to(&format!(
        "/credentials?done={action}&service={service}{paused}"
    ))
    .into_response()
}

/// What to tell the user about an action that was not carried out. An error
/// that is not the user's to mend is logged and answered as it is.
fn refused(error: credentials::Error) -> Result<(StatusCode, String), Response> {
    match error {
        // Deleted while the request was under way. Its session is gone too.
        credentials::Error::Refused(Refusal::NoAccount) => {
            Err(Redirect::to("/sign-in").into_response())
        }
        credentials::Error::Refused(refusal) => {
            let status = match refusal {
                Refusal::Unreachable(_) => StatusCode::SERVICE_UNAVAILABLE,
                Refusal::NotStored(_) => StatusCode::NOT_FOUND,
                Refusal::Changed(_) => StatusCode::CONFLICT,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            Ok((status, refusal.to_string()))
        }
        error => {
            tracing::error!(%error, "a credential action failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

/// What is stored of the keys of `current`, as a page reads it, or the answer
/// where that cannot be read.
async fn shown(state: &AppState, current: &CurrentUser) -> Result<Vec<Shown>, Response> {
    let shown = current
        .find::<credential::Entity>()
        .into_partial_model::<Shown>()
        .all(&state.db)
        .await;
    shown.map_err(|error| {
        tracing::error!(%error, "reading the credentials of an account");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

/// The last characters of the key that `current` has stored for `service`.
/// None without one.
async fn stored_ending(
    state: &AppState,
    current: &CurrentUser,
    service: Service,
) -> Result<Option<String>, Response> {
    let shown = shown(state, current).await?;
    let stored = shown.iter().find(|stored| stored.service == service);
    Ok(stored.map(Shown::ending))
}

/// The credentials of `current`, after an action that was carried out
/// (`notice`), one that was not (`error`), or neither.
async fn credentials(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Response {
    let stored = match shown(state, current).await {
        Ok(stored) => stored,
        Err(response) => return response,
    };
    let chosen = match agents::chosen_models(&state.db, current.user.id).await {
        Ok(chosen) => chosen,
        Err(error) => {
            tracing::error!(%error, "reading the models that the agents of an account have");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let services = Service::ALL
        .into_iter()
        .map(|service| ServiceView {
            service,
            issuer: issuer(service),
            stored: stored
                .iter()
                .find(|stored| stored.service == service)
                .map(|stored| StoredView::of(stored, &chosen)),
        })
        .collect();
    // USE-001: with a key that an agent can decide with, and no agent yet,
    // the next step is the agent.
    let decides = stored
        .iter()
        .any(|stored| stored.service.provider().is_some() && stored.is_valid());
    let next = decides
        && match current.find::<agent::Entity>().count(&state.db).await {
            Ok(agents) => agents == 0,
            Err(error) => {
                tracing::error!(%error, "counting the agents of an account");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
    let view = CredentialsPage {
        account: Some(current.account()),
        notice,
        error,
        outbound_ips: &state.settings.server.outbound_ips,
        services,
        administrator: current.user.role == user::Role::Administrator,
        decides,
        next,
    };
    page(status, &view)
}

/// The form of a key of `service`, after one that was refused with `error`,
/// or anew.
async fn key_form(
    state: &AppState,
    current: &CurrentUser,
    service: Service,
    status: StatusCode,
    error: Option<String>,
) -> Response {
    let ending = match stored_ending(state, current, service).await {
        Ok(ending) => ending,
        Err(response) => return response,
    };
    let view = KeyPage {
        account: Some(current.account()),
        error,
        service,
        issuer: issuer(service),
        ending,
        outbound_ips: &state.settings.server.outbound_ips,
    };
    page(status, &view)
}

async fn key_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(service): Named,
) -> Response {
    key_form(&state, &current, service, StatusCode::OK, None).await
}

async fn delete_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(service): Named,
) -> Response {
    match stored_ending(&state, &current, service).await {
        Ok(Some(ending)) => {
            let view = DeletePage {
                account: Some(current.account()),
                service,
                ending,
            };
            page(StatusCode::OK, &view)
        }
        // There is nothing to delete: the page of the keys says so.
        Ok(None) => Redirect::to("/credentials").into_response(),
        Err(response) => response,
    }
}

async fn credentials_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(done): Query<Done>,
) -> Response {
    credentials(&state, &current, StatusCode::OK, done.notice(), None).await
}

async fn save(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(service): Named,
    Form(form): Form<KeyForm>,
) -> Response {
    let saved = credentials::save(
        &state,
        &current.user,
        service,
        &form.api_key,
        &form.api_secret,
        Utc::now(),
    )
    .await;
    match saved.map_err(refused) {
        Ok(saved) => {
            read_catalog(&state, &current.user, service).await;
            done("saved", service, saved.agents_paused)
        }
        Err(Ok((status, error))) => {
            let error = format!("{error} Nothing was stored.");
            key_form(&state, &current, service, status, Some(error)).await
        }
        Err(Err(response)) => response,
    }
}

/// CAT-008: the catalog of a provider is read with the key that an
/// Administrator holds for it, so it is read as soon as `user`, an
/// Administrator, has stored a key for `service`. The catalog does not wait
/// for the schedule to hold the models of a provider that just got its
/// first key.
///
/// The key is stored whatever comes of this: how the synchronization ended
/// is kept with the catalog, and the Models page tells it.
async fn read_catalog(state: &AppState, user: &user::Model, service: Service) {
    let Some(provider) = service.provider() else {
        return;
    };
    if user.role != user::Role::Administrator {
        return;
    }
    if let Err(error) = catalog::synchronize_one(state, provider, user.id, Utc::now()).await {
        tracing::error!(%error, "synchronizing the catalog with a key that was stored");
    }
}

async fn check(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(service): Named,
) -> Response {
    let checked = credentials::check(&state, &current.user, service, Utc::now()).await;
    match checked.map_err(refused) {
        Ok(Checked::Valid { agents_paused }) => done("checked", service, agents_paused),
        // The check was carried out, and this is what it found.
        Ok(Checked::Invalid {
            reason,
            agents_paused,
        }) => {
            let paused = paused_agents(agents_paused);
            let error = format!("{reason} Your {service} key is marked invalid.{paused}");
            credentials(&state, &current, StatusCode::OK, None, Some(error)).await
        }
        Err(Ok((status, error))) => credentials(&state, &current, status, None, Some(error)).await,
        Err(Err(response)) => response,
    }
}

async fn delete(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(service): Named,
) -> Response {
    let deleted = credentials::delete(&state, &current.user, service, Utc::now()).await;
    match deleted.map_err(refused) {
        Ok(agents_paused) => done("deleted", service, agents_paused),
        Err(Ok((status, error))) => credentials(&state, &current, status, None, Some(error)).await,
        Err(Err(response)) => response,
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use sea_orm::{
        ActiveModelTrait, ActiveValue::NotSet, ColumnTrait, EntityTrait, QueryFilter, Set,
    };

    use super::*;
    use crate::{
        config::{LogFormat, LogLevel},
        db::{
            entity::{agent, audit_event, provider_model, user},
            testing,
        },
        exchange::{
            KeyPermissions,
            fake::{Answer as ExchangeAnswer, TRADING},
        },
        logging,
        provider::{ModelInfo, fake::Answer as ProviderAnswer},
        testutil::{self, Fakes},
    };

    const PASSWORD: &str = "correct horse battery";
    const KEY: &str = "vmPUZE6mv9SD5VNHk4HlWFsOr6aKE2zvsw0MuIgwCIPy6utIco14y7Ju91duEh8A";
    const SECRET: &str = "NhqPtmdSJYdKjVHjA7PZj4Mge3R5YNiP1e3UZjInClVN65XAbvqqM6A7H5fATj0j";
    const OTHER_KEY: &str = "Zq4fJm1xT8sYc0LwNb7VhUe3RkPd6GaXo9Ii2Hy5Ct1Mn8Bv4Kj7Sg0Wf3El6Du9";
    const OTHER_SECRET: &str = "Ld2Xp9Gs4Vk7Ty1Hn6Bc3Mf8Qj5Wr0Ze4Au7Io2Pe9Sx6Dv3Fb8Gn1Hm5Jk0Ll4Zc7";
    const PROVIDER_KEY: &str = "sk-test-0123456789abcdefghijklmnopqrstuv";
    /// Every key and secret that these tests submit.
    const SUBMITTED: [&str; 5] = [KEY, SECRET, OTHER_KEY, OTHER_SECRET, PROVIDER_KEY];

    const NOTHING_STORED: &str = r#"<span class="sub">No key is stored.</span>"#;
    const UNRESTRICTED: &str = "This key works from any address.";
    /// What the page shows of [`KEY`], of [`OTHER_KEY`] and of
    /// [`PROVIDER_KEY`].
    const SHOWN: &str = "</span>Eh8A</code>";
    const OTHER_SHOWN: &str = "</span>6Du9</code>";
    const PROVIDER_SHOWN: &str = "</span>stuv</code>";
    const ACCEPTED: &str = "<span>Key accepted</span>";
    const NOT_ACCEPTED: &str = "<span>Key not accepted</span>";

    /// Only a fixed vocabulary of the address reaches the page.
    #[test]
    fn a_notice_says_only_what_is_known() {
        let notice = |done: Option<&str>, service: Option<&str>, paused: Option<&str>| {
            let text = |part: Option<&str>| part.map(str::to_owned);
            let done = Done {
                done: text(done),
                service: text(service),
                paused: text(paused),
            };
            done.notice()
        };
        assert_eq!(
            notice(Some("saved"), Some("binance"), None).unwrap(),
            "Your Binance key is stored. Binance accepts it."
        );
        assert_eq!(
            notice(Some("checked"), Some("gpt"), None).unwrap(),
            "GPT accepts your key."
        );
        assert_eq!(
            notice(Some("deleted"), Some("claude"), Some("1")).unwrap(),
            "Your Claude key is deleted. 1 running agent that depends on it is paused."
        );
        assert_eq!(
            notice(Some("saved"), Some("binance"), Some("3")).unwrap(),
            "Your Binance key is stored. Binance accepts it. 3 running agents that depend on it \
             are paused."
        );
        // What is not a count is no count.
        for paused in ["0", "", "-1", "many", "<b>2</b>", "2 "] {
            assert_eq!(
                notice(Some("deleted"), Some("grok"), Some(paused)).unwrap(),
                "Your Grok key is deleted.",
                "{paused}"
            );
        }
        for (done, service) in [
            (None, None),
            (Some("saved"), None),
            (None, Some("binance")),
            (Some("saved"), Some("openai")),
            (Some("saved"), Some("<script>")),
            (Some("stolen"), Some("binance")),
            (Some("Saved"), Some("binance")),
        ] {
            assert_eq!(
                notice(done, service, Some("2")),
                None,
                "{done:?} {service:?}"
            );
        }
    }

    /// KEY-006, KEY-007: what the last check of a key found, in one line. Of
    /// a key that is not accepted, nothing that was found before is told.
    #[test]
    fn what_a_check_found_is_told_of_a_valid_key_alone() {
        let binance = Shown {
            service: Service::Binance,
            masked: "vmPU…Eh8A".to_owned(),
            validation_state: ValidationState::Valid,
            validated_at: Some(testutil::exchange_time()),
            spot_trading: Some(true),
            futures_trading: Some(true),
            ip_restricted: Some(false),
            one_way: Some(false),
            models: None,
        };
        let told = |stored: &Shown, chosen: &[Chosen]| -> Vec<String> {
            let checks = StoredView::of(stored, chosen).checks.into_iter();
            checks
                .map(|check| format!("{}: {}", check.mark, check.found))
                .collect()
        };
        assert_eq!(
            told(&binance, &[]),
            [
                "yes: Key accepted",
                "yes: Spot trading is enabled",
                "yes: Futures trading is enabled",
                "yes: Withdrawals are disabled, as required",
                "no: Not restricted to IP addresses",
                "no: Futures account in hedge mode",
            ]
        );
        let view = StoredView::of(&binance, &[]);
        assert_eq!(view.ending, "Eh8A");
        assert!(view.hedge_mode && view.unrestricted);
        let refused = Shown {
            validation_state: ValidationState::Invalid,
            ..binance
        };
        assert_eq!(told(&refused, &[]), ["no: Key not accepted"]);
        let view = StoredView::of(&refused, &[]);
        assert!(!view.hedge_mode && !view.unrestricted);

        // A provider: the models of the agents, among those that it offers.
        let mut gpt = Shown {
            service: Service::Gpt,
            masked: "sk-t…stuv".to_owned(),
            validation_state: ValidationState::Valid,
            validated_at: Some(testutil::exchange_time()),
            spot_trading: None,
            futures_trading: None,
            ip_restricted: None,
            one_way: None,
            models: Some(serde_json::json!(["gpt-a", "gpt-b"])),
        };
        let chosen = |provider: ProviderId, id: &str| (provider, id.to_owned(), id.to_uppercase());
        let a = chosen(ProviderId::Gpt, "gpt-a");
        let b = chosen(ProviderId::Gpt, "gpt-b");
        let c = chosen(ProviderId::Gpt, "gpt-c");
        let d = chosen(ProviderId::Gpt, "gpt-d");
        // That one is asked with another key.
        let other = chosen(ProviderId::Grok, "grok-a");
        for (chosen, found) in [
            (vec![], "yes: 2 models are reachable"),
            (vec![other.clone()], "yes: 2 models are reachable"),
            (
                vec![a.clone(), other],
                "yes: The selected model is reachable",
            ),
            (vec![a.clone(), b], "yes: The selected models are reachable"),
            (vec![a.clone(), c.clone()], "no: Out of reach: GPT-C"),
            (vec![c, d], "no: Out of reach: GPT-C and GPT-D"),
        ] {
            assert_eq!(told(&gpt, &chosen), ["yes: Key accepted", found]);
        }
        // A provider that offers the key nothing.
        gpt.models = Some(serde_json::json!([]));
        assert_eq!(
            told(&gpt, &[]),
            ["yes: Key accepted", "no: No model is reachable"]
        );
        // It was checked before the service kept what a provider offers.
        gpt.models = None;
        assert_eq!(told(&gpt, &[a]), ["yes: Key accepted"]);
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

    async fn get(
        state: &AppState,
        path: &str,
        token: Option<&str>,
    ) -> (StatusCode, HeaderMap, String) {
        testutil::send(state.clone(), testutil::page(path, token)).await
    }

    async fn post(
        state: &AppState,
        path: &str,
        token: Option<&str>,
        fields: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, String) {
        testutil::send(state.clone(), testutil::form(path, token, fields)).await
    }

    /// Signs up at the page. Returns the session token and the account.
    async fn signed_up(state: &AppState, email: &str) -> (String, user::Model) {
        let fields = [("email", email), ("password", PASSWORD), testutil::ACCEPTED];
        let (status, headers, body) = post(state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap();
        (
            testutil::session_token(&headers).unwrap(),
            user.expect("the account exists"),
        )
    }

    /// A running Live agent on the Futures market for `owner`.
    async fn live_agent(state: &AppState, owner: &user::Model) -> agent::Model {
        let seed = testing::seed(&state.db, "seed", testutil::exchange_time()).await;
        let mut new = agent::ActiveModel::from(seed.agent).reset_all();
        new.id = NotSet;
        new.user_id = Set(owner.id);
        new.market_type = Set(crate::exchange::MarketType::Futures);
        new.mode = Set(agent::Mode::Live);
        new.state = Set(agent::State::Running);
        new.insert(&state.db).await.unwrap()
    }

    /// Where a response leads.
    fn location(headers: &HeaderMap) -> &str {
        headers[header::LOCATION].to_str().unwrap()
    }

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// No page shows a key, whole or in part beyond its masked form
    /// (KEY-003, KEY-004).
    fn shows_no_key(page: &str) {
        for key in SUBMITTED {
            assert!(!page.contains(key), "{page}");
            assert!(!page.contains(&key[..12]), "{page}");
            assert!(!page.contains(&key[key.len() - 12..]), "{page}");
        }
    }

    /// SEC-003, ACC-004: a key is its user's own at every address. There is
    /// no address for the key of another user, so what one user stores,
    /// checks and deletes reaches their own keys only, and the page shows
    /// nothing of another's.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn what_a_user_does_with_keys_reaches_their_own_only() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let db = &state.db;
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        let (ada, hers) = signed_up(&state, "ada@example.com").await;
        let (bob, his) = signed_up(&state, "bob@example.com").await;
        let (ada, bob) = (Some(ada.as_str()), Some(bob.as_str()));
        let keys_of = async |owner: i64| {
            credential::Entity::find()
                .filter(credential::Column::UserId.eq(owner))
                .all(db)
                .await
                .unwrap()
        };
        let location = |(status, headers, body): (StatusCode, HeaderMap, String)| {
            assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
            headers[header::LOCATION].to_str().unwrap().to_owned()
        };

        // Ada stores a Binance key and a Claude key.
        let binance = [("api_key", KEY), ("api_secret", SECRET)];
        let claude = [("api_key", PROVIDER_KEY)];
        location(post(&state, "/credentials/binance", ada, &binance).await);
        location(post(&state, "/credentials/claude", ada, &claude).await);
        let stored = keys_of(hers.id).await;
        assert_eq!(stored.len(), 2);

        // Bob is shown nothing of them.
        let (status, _, page) = get(&state, "/credentials", bob).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, NOTHING_STORED), 5, "{page}");
        assert!(!page.contains("Eh8A") && !page.contains("stuv"), "{page}");
        shows_no_key(&page);
        // Nor does the page that would delete one: there is none.
        let (status, headers, _) = get(&state, "/credentials/claude/delete", bob).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/credentials");
        let (_, _, page) = get(&state, "/credentials/claude", bob).await;
        assert!(page.contains("<h1>Store your Claude key</h1>"), "{page}");
        assert!(!page.contains("stuv"), "{page}");

        // He checks and deletes the keys of those services: his own, of
        // which there are none. Hers are as they were.
        for service in ["binance", "claude"] {
            for action in ["check", "delete"] {
                let path = format!("/credentials/{service}/{action}");
                let (status, _, page) = post(&state, &path, bob, &[]).await;
                assert_ne!(status, StatusCode::INTERNAL_SERVER_ERROR, "{path}");
                assert!(!page.contains("Eh8A") && !page.contains("stuv"), "{path}");
                assert_eq!(keys_of(hers.id).await, stored, "{path}");
            }
        }
        assert!(keys_of(his.id).await.is_empty());

        // He stores a Binance key of his own, under the same address. It is
        // another row, and hers is not replaced.
        let other = [("api_key", OTHER_KEY), ("api_secret", OTHER_SECRET)];
        let saved = location(post(&state, "/credentials/binance", bob, &other).await);
        assert_eq!(saved, "/credentials?done=saved&service=binance");
        assert_eq!(keys_of(hers.id).await, stored);
        let (_, _, page) = get(&state, &saved, bob).await;
        assert!(
            page.contains(OTHER_SHOWN) && !page.contains(SHOWN),
            "{page}"
        );
        assert_eq!(count(&page, NOTHING_STORED), 4, "{page}");
        let (_, _, page) = get(&state, "/credentials", ada).await;
        assert!(
            page.contains(SHOWN) && !page.contains(OTHER_SHOWN),
            "{page}"
        );
        assert_eq!(count(&page, NOTHING_STORED), 3, "{page}");

        // He checks it, replaces it and deletes it: hers stays, with what
        // it holds and when it was last checked.
        location(post(&state, "/credentials/binance/check", bob, &[]).await);
        location(post(&state, "/credentials/binance", bob, &other).await);
        assert_eq!(keys_of(his.id).await.len(), 1);
        assert_eq!(keys_of(hers.id).await, stored);
        let deleted = location(post(&state, "/credentials/binance/delete", bob, &[]).await);
        assert_eq!(deleted, "/credentials?done=deleted&service=binance");
        assert!(keys_of(his.id).await.is_empty());
        assert_eq!(keys_of(hers.id).await, stored);
        let (_, _, page) = get(&state, "/credentials", ada).await;
        assert!(page.contains(SHOWN), "{page}");
        assert_eq!(count(&page, NOTHING_STORED), 3, "{page}");

        // SEC-009: each change is in the audit trail under who made it.
        let changes = testing::lines(
            db,
            "SELECT format('%s %s by %s', action, details ->> 'service', actor_user_id) \
             FROM audit_events WHERE action LIKE 'credential%' ORDER BY id",
        )
        .await;
        let (hers, his) = (hers.id, his.id);
        assert_eq!(
            changes,
            [
                format!("credential_saved binance by {hers}"),
                format!("credential_saved claude by {hers}"),
                format!("credential_saved binance by {his}"),
                format!("credential_saved binance by {his}"),
                format!("credential_deleted binance by {his}"),
            ]
        );
    }

    /// KEY-001, KEY-003, KEY-006 to KEY-009: a user stores, checks, replaces
    /// and deletes their keys at the page.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_stores_checks_and_deletes_their_keys() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (token, ada) = signed_up(&state, "ada@example.com").await;
        let token = Some(token.as_str());
        let binance = [("api_key", KEY), ("api_secret", SECRET)];

        // Nothing is stored yet. The form of the Binance key tells where the
        // service's requests come from (KEY-008).
        let (status, headers, page) = get(&state, "/credentials", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<a href="/credentials">API keys</a>"#),
            "{page}"
        );
        const ADDRESS: &str = r#"<code translate="no">203.0.113.10</code>"#;
        // They stand where a key is entered, and not on the page itself.
        assert_eq!(count(&page, ADDRESS), 0, "{page}");
        assert_eq!(count(&page, NOTHING_STORED), 5, "{page}");
        for service in Service::ALL {
            // The page leads to the form of each key, which its dialog shows.
            let path = format!("/credentials/{}", service.slug());
            let leads = format!(r#"<a class="button small" href="{path}" data-dialog>Store a key"#);
            assert_eq!(count(&page, &leads), 1, "{page}");
            let (status, headers, form) = get(&state, &path, token).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            let heading = format!("<h1>Store your {service} key</h1>");
            assert!(form.contains(&heading), "{form}");
            let action = format!(r#"<form method="post" action="{path}">"#);
            assert_eq!(count(&form, &action), 1, "{form}");
            // A secret key is asked for where there is one: at Binance. So
            // are the addresses that its key is to be restricted to.
            let at_binance = usize::from(service == Service::Binance);
            assert_eq!(count(&form, r#"name="api_key" type="password""#), 1);
            let secret = r#"name="api_secret" type="password""#;
            assert_eq!(count(&form, secret), at_binance);
            assert_eq!(count(&form, r#"autocomplete="off""#), 1 + at_binance);
            assert_eq!(count(&form, ADDRESS), at_binance);
            assert_eq!(count(&form, "Do not allow withdrawals."), at_binance);
        }

        // A Binance key that trades on Spot only and works from anywhere.
        let spot_only = KeyPermissions {
            futures_trading: false,
            ip_restricted: false,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(spot_only));
        let (status, headers, body) = post(&state, "/credentials/binance", token, &binance).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(
            location(&headers),
            "/credentials?done=saved&service=binance"
        );
        assert_eq!(body, "");
        let (status, headers, page) = get(&state, location(&headers), token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(
                r#"<p class="notice" role="status">Your Binance key is stored. Binance accepts it.</p>"#
            ),
            "{page}"
        );
        // Masked, and nothing more of it (KEY-003).
        assert_eq!(count(&page, SHOWN), 1, "{page}");
        for way in [
            r#"<form method="post" action="/credentials/binance/check"><button type="submit" class="small">Validate"#,
            r#"<a class="button quiet small" href="/credentials/binance" data-dialog>Replace"#,
            r#"<a class="button quiet small" href="/credentials/binance/delete" data-dialog>Delete"#,
        ] {
            assert_eq!(count(&page, way), 1, "{way}: {page}");
        }
        shows_no_key(&page);
        assert!(page.contains(ACCEPTED), "{page}");
        assert!(
            page.contains(r#"<span>Spot trading is enabled</span>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<span>Futures trading is not enabled</span>"#),
            "{page}"
        );
        assert!(
            page.contains("<span>Not restricted to IP addresses</span>"),
            "{page}"
        );
        // KEY-007: a key that could withdraw is not stored, so none can.
        assert!(
            page.contains("<span>Withdrawals are disabled, as required</span>"),
            "{page}"
        );
        // KEY-008: a key that is not restricted to addresses is warned of,
        // with the addresses that it is to be restricted to.
        assert_eq!(count(&page, UNRESTRICTED), 1, "{page}");
        let to = r#"at Binance to <code translate="no">203.0.113.10</code>: then it is"#;
        assert_eq!(count(&page, to), 1, "{page}");
        assert_eq!(count(&page, NOTHING_STORED), 4, "{page}");

        // A provider's key.
        let claude = [("api_key", PROVIDER_KEY)];
        let (status, headers, _) = post(&state, "/credentials/claude", token, &claude).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(location(&headers), "/credentials?done=saved&service=claude");
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(
            page.contains("Your Claude key is stored. Claude accepts it."),
            "{page}"
        );
        assert!(page.contains(PROVIDER_SHOWN), "{page}");
        shows_no_key(&page);
        // What Claude offers to the key: nothing is chosen of it yet.
        assert_eq!(
            count(&page, "<span>1 model is reachable</span>"),
            1,
            "{page}"
        );
        assert_eq!(count(&page, NOTHING_STORED), 3, "{page}");
        // What Binance tells of a key is shown of the Binance key only.
        assert_eq!(count(&page, "<span>Spot trading is "), 1, "{page}");
        assert_eq!(count(&page, UNRESTRICTED), 1, "{page}");

        // A key that is refused is not stored, and the form comes back
        // without it (KEY-004). The key before it stays.
        let other = [("api_key", OTHER_KEY), ("api_secret", OTHER_SECRET)];
        fakes.exchange.answer(ExchangeAnswer::Rejected);
        let (status, headers, page) = post(&state, "/credentials/binance", token, &other).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<p class="error" role="alert">Binance did not accept this key."#),
            "{page}"
        );
        assert!(page.contains("Nothing was stored.</p>"), "{page}");
        shows_no_key(&page);
        assert!(
            page.contains(r#"<code translate="no">Eh8A</code> stays."#),
            "{page}"
        );

        let can_withdraw = KeyPermissions {
            withdrawals: true,
            ..TRADING
        };
        fakes
            .exchange
            .answer(ExchangeAnswer::Permissions(can_withdraw));
        let (status, _, page) = post(&state, "/credentials/binance", token, &other).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains("This key can withdraw."), "{page}");
        assert!(
            page.contains(r#"<code translate="no">Eh8A</code> stays."#),
            "{page}"
        );

        fakes.exchange.answer(ExchangeAnswer::Unreachable);
        let (status, _, page) = post(&state, "/credentials/binance", token, &other).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            page.contains("Binance could not be asked about the key just now"),
            "{page}"
        );
        shows_no_key(&page);

        // What is not a key is told so, without being repeated.
        let asked = fakes.exchange.asked_with().len();
        for (fields, said) in [
            (
                [("api_key", "two words"), ("api_secret", SECRET)],
                "This is not a key:",
            ),
            (
                [("api_key", "  "), ("api_secret", SECRET)],
                "Enter the key.",
            ),
            (
                [("api_key", KEY), ("api_secret", "")],
                "Enter the secret key that Binance showed with the API key.",
            ),
        ] {
            let (status, _, page) = post(&state, "/credentials/binance", token, &fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{fields:?}");
            assert!(page.contains(said), "{page}");
            assert!(!page.contains("two words"), "{page}");
            shows_no_key(&page);
        }
        // A form without its field is no form of the page.
        let (status, _, body) = post(&state, "/credentials/binance", token, &[]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(fakes.exchange.asked_with().len(), asked);

        // The key is checked again (KEY-006). It is restricted now, and may
        // trade futures.
        let agent = live_agent(&state, &ada).await;
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        let (status, headers, body) = post(&state, "/credentials/binance/check", token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(
            location(&headers),
            "/credentials?done=checked&service=binance"
        );
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(page.contains("Binance accepts your key.</p>"), "{page}");
        assert!(
            page.contains("<span>Restricted to IP addresses</span>"),
            "{page}"
        );
        assert_eq!(count(&page, UNRESTRICTED), 0, "{page}");
        // EXC-006: and the position mode of its Futures account.
        assert!(
            page.contains("<span>Futures account in one-way mode</span>"),
            "{page}"
        );
        assert!(!page.contains("hedge mode"), "{page}");
        assert_eq!(
            fakes.exchange.asked_with().last().unwrap(),
            &(KEY.to_owned(), SECRET.to_owned())
        );

        // Binance cannot be asked: nothing changes.
        fakes.exchange.answer(ExchangeAnswer::Unreachable);
        let (status, _, page) = post(&state, "/credentials/binance/check", token, &[]).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(page.contains("so nothing was changed"), "{page}");
        assert!(page.contains(ACCEPTED), "{page}");

        // Binance no longer accepts the key: it is invalid, and the agent
        // that trades with it is paused (KEY-009).
        fakes.exchange.answer(ExchangeAnswer::Rejected);
        let (status, headers, page) = post(&state, "/credentials/binance/check", token, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(
                "Your Binance key is marked invalid. 1 running agent that depends on it is \
                 paused.</p>"
            ),
            "{page}"
        );
        assert!(page.contains(NOT_ACCEPTED), "{page}");
        assert!(
            page.contains("Binance does not accept this key as it is."),
            "{page}"
        );
        shows_no_key(&page);
        let paused = agent::Entity::find_by_id(agent.id).one(&state.db).await;
        assert_eq!(paused.unwrap().unwrap().state, agent::State::Paused);
        // It stays so on the page that is read later.
        let (_, _, page) = get(&state, "/credentials", token).await;
        assert!(page.contains(NOT_ACCEPTED), "{page}");
        assert!(page.contains(ACCEPTED), "{page}");

        // Another key replaces it (KEY-009).
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        let (status, headers, _) = post(&state, "/credentials/binance", token, &other).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(page.contains(OTHER_SHOWN), "{page}");
        assert!(!page.contains("Eh8A"), "{page}");
        assert_eq!(count(&page, ACCEPTED), 2, "{page}");
        shows_no_key(&page);

        // Another user sees none of it, and has no address for it.
        let (bobs_token, _) = signed_up(&state, "bob@example.com").await;
        let bobs_token = Some(bobs_token.as_str());
        let (_, _, page) = get(&state, "/credentials", bobs_token).await;
        assert_eq!(count(&page, NOTHING_STORED), 5, "{page}");
        assert!(!page.contains("6Du9") && !page.contains("stuv"), "{page}");
        for path in ["/credentials/binance/check", "/credentials/binance/delete"] {
            let (status, _, page) = post(&state, path, bobs_token, &[]).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            assert!(page.contains("No Binance key is stored."), "{page}");
        }
        // Nor did anybody ask Binance with ada's key for bob. A key that
        // trades Futures is asked for its position mode as well (EXC-006):
        // twice for the check, once each while Binance could not be asked
        // and when it refused the key, and twice for the key that replaced
        // it.
        assert_eq!(fakes.exchange.asked_with().len(), asked + 6);

        // A provider's key is checked with its provider.
        fakes.providers[&ProviderId::Claude].answer(ProviderAnswer::Rejected);
        let (status, _, page) = post(&state, "/credentials/claude/check", token, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Claude did not accept this key."), "{page}");
        assert!(
            page.contains("Your Claude key is marked invalid.</p>"),
            "{page}"
        );

        // The keys are deleted (KEY-009), once the page that says what
        // follows is answered.
        let (status, _, page) = get(&state, "/credentials/binance/delete", token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("Your running Live agents are paused:"),
            "{page}"
        );
        let confirm = r#"<form method="post" action="/credentials/binance/delete">"#;
        assert_eq!(count(&page, confirm), 1, "{page}");
        let stays = r#"<a class="button quiet large" href="/credentials" data-stays>Keep it</a>"#;
        assert_eq!(count(&page, stays), 1, "{page}");
        let (status, headers, body) = post(&state, "/credentials/binance/delete", token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(
            location(&headers),
            "/credentials?done=deleted&service=binance"
        );
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(page.contains("Your Binance key is deleted.</p>"), "{page}");
        assert!(!page.contains("6Du9"), "{page}");
        assert_eq!(count(&page, NOTHING_STORED), 4, "{page}");
        let (status, _, page) = post(&state, "/credentials/binance/delete", token, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(page.contains("No Binance key is stored."), "{page}");

        // A service that is none has no address.
        for path in [
            "/credentials/openai",
            "/credentials/Binance",
            "/credentials/openai/check",
            "/credentials/1/delete",
        ] {
            let (status, _, body) = post(&state, path, token, &claude).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            assert_eq!(body, "", "{path}");
        }
        for path in ["/credentials/openai", "/credentials/1/delete"] {
            let (status, _, body) = get(&state, path, token).await;
            assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, ""));
        }
    }

    /// KEY-006: the page tells whether the models that the agents of the
    /// user have are among those that the provider offers to the key, by
    /// what it said when the key was last checked.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_page_tells_whether_the_selected_models_are_reachable() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (token, ada) = signed_up(&state, "ada@example.com").await;
        let token = Some(token.as_str());
        let team = agents::tests::catalog(&state.db).await;
        agents::tests::keys(&state, &ada, &agents::tests::PROVIDERS).await;
        let form = agents::tests::form(&state, &team);
        let agent = agents::create(&state, &ada, &form, testutil::exchange_time())
            .await
            .unwrap();
        // The model of the agent that is of Claude, and a list with it.
        let of_claude = team
            .iter()
            .find(|model| model.provider == ProviderId::Claude)
            .unwrap();
        let claude = &fakes.providers[&ProviderId::Claude];
        let info = |id: &str| ModelInfo {
            id: id.to_owned(),
            display_name: id.to_owned(),
            deprecated: false,
            structured_output: None,
            live_search: None,
            effort: None,
            context_tokens: None,
            prices: Vec::new(),
        };
        let told = async |found: &str| {
            let (status, _, body) = post(&state, "/credentials/claude/check", token, &[]).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
            let (_, _, page) = get(&state, "/credentials", token).await;
            // The card of that key, and not of another.
            let (_, card) = page.split_once("<h2>Claude API key</h2>").unwrap();
            let (card, _) = card.split_once("<h2>").unwrap();
            assert_eq!(count(card, found), 1, "{found}: {card}");
        };
        claude.list(vec![info("claude-other"), info(&of_claude.model_id)]);
        told("<span>The selected model is reachable</span>").await;
        claude.list(vec![info("claude-other")]);
        let missing = format!("<span>Out of reach: {}</span>", of_claude.display_name);
        told(&missing).await;
        // An archived agent asks nobody again.
        agents::archive(&state, &ada, agent.id, testutil::exchange_time())
            .await
            .unwrap();
        told("<span>1 model is reachable</span>").await;
    }

    /// KEY-004: a key is never written to a log, whatever becomes of it, and
    /// never sent back to the browser.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_key_reaches_no_log_and_no_page() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (token, ada) = signed_up(&state, "ada@example.com").await;
        let token = Some(token.as_str());

        // Everything is logged, and the keys are no secrets that the log
        // would know to mask.
        let mut settings = testutil::settings().logging;
        settings.level = LogLevel(tracing::Level::TRACE);
        let (subscriber, lines) = logging::testing::capture(&settings, LogFormat::Json, &[]);
        // The test runs on one thread, so this covers every request.
        let _logging = tracing::subscriber::set_default(subscriber);
        tracing::callsite::rebuild_interest_cache();

        let binance = [("api_key", KEY), ("api_secret", SECRET)];
        let other = [("api_key", OTHER_KEY), ("api_secret", OTHER_SECRET)];
        let provider = [("api_key", PROVIDER_KEY)];
        let mut pages = Vec::new();
        let mut sent = async |path: &str, fields: &[(&str, &str)]| {
            let (status, headers, body) = post(&state, path, token, fields).await;
            pages.push(body);
            if status == StatusCode::SEE_OTHER {
                pages.push(get(&state, location(&headers), token).await.2);
            }
            status
        };
        // Stored, refused, not checked, checked, found invalid and deleted.
        assert_eq!(
            sent("/credentials/binance", &binance).await,
            StatusCode::SEE_OTHER
        );
        fakes.exchange.answer(ExchangeAnswer::Rejected);
        assert_eq!(
            sent("/credentials/binance", &other).await,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        fakes.exchange.answer(ExchangeAnswer::Unreachable);
        assert_eq!(
            sent("/credentials/binance", &other).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            sent("/credentials/binance/check", &[]).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        fakes.exchange.answer(ExchangeAnswer::Rejected);
        assert_eq!(
            sent("/credentials/binance/check", &[]).await,
            StatusCode::OK
        );
        assert_eq!(
            sent("/credentials/binance/delete", &[]).await,
            StatusCode::SEE_OTHER
        );
        let gpt = &fakes.providers[&ProviderId::Gpt];
        assert_eq!(
            sent("/credentials/gpt", &provider).await,
            StatusCode::SEE_OTHER
        );
        gpt.answer(ProviderAnswer::Unreachable);
        assert_eq!(
            sent("/credentials/gpt/check", &[]).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        gpt.answer(ProviderAnswer::Rejected);
        assert_eq!(
            sent("/credentials/gpt", &provider).await,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(sent("/credentials/gpt/check", &[]).await, StatusCode::OK);
        // A form that is cut short.
        let cut = [("api_secret", SECRET)];
        assert_eq!(
            sent("/credentials/binance", &cut).await,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(pages.len(), 14);
        for page in &pages {
            shows_no_key(page);
        }

        // The services were asked with the keys, so the keys were there to
        // be logged.
        assert_eq!(fakes.exchange.asked_with().len(), 6);
        assert_eq!(gpt.asked_with().len(), 4);
        let written = lines.all();
        for line in &written {
            for key in SUBMITTED {
                assert!(!line.contains(key), "{line}");
                assert!(!line.contains(&key[..12]), "{line}");
                assert!(!line.contains(&key[key.len() - 12..]), "{line}");
            }
        }

        // What happened to a credential is logged, with its user (LOG-003).
        let entries = lines.json();
        let actions: Vec<_> = entries
            .iter()
            .filter(|entry| entry["message"] == "audit event")
            .map(|entry| {
                assert_eq!(entry["user"], ada.id, "{entry}");
                entry["action"].as_str().unwrap().to_owned()
            })
            .collect();
        assert_eq!(
            actions,
            [
                "credential_saved",
                "credential_invalid",
                "credential_deleted",
                "credential_saved",
                "credential_invalid",
            ]
        );
        // A service that could not be asked is a warning, with its reason.
        let unreachable = entries
            .iter()
            .filter(|entry| entry["level"] == "WARN")
            .count();
        assert_eq!(unreachable, 3, "{written:?}");
        // A call to a provider is logged with the provider (LOG-003).
        let provider_warning = entries
            .iter()
            .find(|entry| entry["message"] == "the provider could not be asked about a key")
            .expect("the provider was not reached");
        assert_eq!(provider_warning["provider"], "gpt", "{provider_warning}");
        assert_eq!(provider_warning["user"], ada.id, "{provider_warning}");
    }
    /// CAT-008: the key that an Administrator stores for a provider is what
    /// the model catalog of that provider is read with, and it is read as
    /// soon as the key is stored. The key of a User reads no catalog.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_key_that_an_administrator_stores_reads_the_catalog_of_its_provider() {
        use ProviderId::{Claude, Gemini, Grok};
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let key = [("api_key", PROVIDER_KEY)];
        let models = async |provider: ProviderId| {
            let held = provider_model::Entity::find()
                .filter(provider_model::Column::Provider.eq(provider))
                .count(&state.db);
            held.await.unwrap()
        };
        let asked = |provider: ProviderId| fakes.providers[&provider].asked_with();

        // A User stores a key: Claude is asked about the key, and for
        // nothing else. The catalog is as it was.
        let (token, _ada) = signed_up(&state, "ada@example.com").await;
        let token = Some(token.as_str());
        let (status, headers, body) = post(&state, "/credentials/claude", token, &key).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(location(&headers), "/credentials?done=saved&service=claude");
        assert_eq!(asked(Claude), [PROVIDER_KEY]);
        assert_eq!(models(Claude).await, 0);
        let (_, _, page) = get(&state, "/credentials", token).await;
        assert!(!page.contains("Administrator"), "{page}");

        // An Administrator stores one: Gemini is asked about the key, and
        // then for its models with it.
        let fields = [
            ("email", "admin@example.com"),
            ("password", PASSWORD),
            ("sign_up_code", testutil::SIGN_UP_CODE),
            testutil::ACCEPTED,
        ];
        let (status, headers, body) = post(&state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let admin = testutil::session_token(&headers).unwrap();
        let admin = Some(admin.as_str());
        let (_, _, page) = get(&state, "/credentials", admin).await;
        assert_eq!(
            count(&page, "You are an Administrator, so the "),
            1,
            "{page}"
        );
        let (status, headers, body) = post(&state, "/credentials/gemini", admin, &key).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(location(&headers), "/credentials?done=saved&service=gemini");
        assert_eq!(asked(Gemini), [PROVIDER_KEY, PROVIDER_KEY]);
        assert_eq!(models(Gemini).await, 1);
        // No other provider was asked, and none with the key of the User.
        assert_eq!(asked(Claude), [PROVIDER_KEY]);
        assert_eq!(models(Claude).await, 0);
        // ADM-003: it is the Administrator's doing.
        let synchronized = audit_event::Entity::find()
            .filter(audit_event::Column::Action.eq("catalog_synchronized"))
            .all(&state.db)
            .await
            .unwrap();
        assert_eq!(synchronized.len(), 1, "{synchronized:?}");
        let details = serde_json::json!({ "gemini": "succeeded" });
        assert_eq!(synchronized[0].details, Some(details));
        assert!(synchronized[0].actor_user_id.is_some());
        let (_, _, page) = get(&state, "/models", admin).await;
        assert!(page.contains("gemini-fake-1"), "{page}");
        let unkeyed = "Claude, GPT and Grok are not synchronized: no Administrator holds a valid \
                       key for them.";
        assert!(page.contains(unkeyed), "{page}");

        // A key that its provider refuses is not stored, and reads nothing.
        fakes.providers[&Grok].answer(ProviderAnswer::Rejected);
        let (status, _, _) = post(&state, "/credentials/grok", admin, &key).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(asked(Grok), [PROVIDER_KEY]);
        assert_eq!(models(Grok).await, 0);
        // The Binance key of an Administrator reads no catalog either.
        let binance = [("api_key", KEY), ("api_secret", SECRET)];
        let (status, _, body) = post(&state, "/credentials/binance", admin, &binance).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(asked(Gemini).len(), 2);
        assert_eq!(asked(Claude).len(), 1);
    }

    /// USE-001: the page tells a new user what the way to a first agent
    /// needs of it. An agent on paper needs no Binance key, each AI provider
    /// is named with who gives out its key, and with a key to decide with
    /// and no agent yet the page leads on to the agent.
    #[test]
    fn the_page_tells_a_new_user_which_key_comes_first() {
        let shown_to = |administrator: bool, next: bool| {
            let services = Service::ALL
                .into_iter()
                .map(|service| ServiceView {
                    service,
                    issuer: issuer(service),
                    stored: None,
                })
                .collect();
            let page = CredentialsPage {
                account: Some(testutil::account("ada@example.com")),
                notice: None,
                error: None,
                outbound_ips: &[],
                services,
                administrator,
                decides: next,
                next,
            };
            page.render().unwrap()
        };
        let shown = |next: bool| shown_to(false, next);
        const NEXT: &str = r#"<p>Next: <a href="/agents/new">create your first agent</a>.</p>"#;

        const BEGIN: &str = "An agent that trades on paper needs no Binance key: only a key for \
                             the AI provider of each of its roles. One provider's key is enough \
                             to begin.";

        let page = shown(false);
        assert_eq!(page.matches(BEGIN).count(), 1, "{page}");
        for (provider, company) in [
            ("Claude", "Anthropic"),
            ("Gemini", "Google"),
            ("GPT", "OpenAI"),
            ("Grok", "xAI"),
        ] {
            let told = format!(
                "<p class=\"hint\">A {provider} key is an API key of {company}. Create one in your {company} \
                 account.</p>"
            );
            assert_eq!(page.matches(&told).count(), 1, "{told}: {page}");
        }
        // Binance: its form says what its key has to allow.
        assert!(!page.contains("A Binance key is"), "{page}");
        assert_eq!(page.matches("is an API key of").count(), 4, "{page}");
        assert!(!page.contains(NEXT), "{page}");

        let page = shown(true);
        assert_eq!(page.matches(NEXT).count(), 1, "{page}");
        assert!(!page.contains(BEGIN), "{page}");

        // CAT-008: an Administrator is told that the model catalog is read
        // with their key of a provider. A User is told nothing of it.
        const CATALOG: &str = r#"You are an Administrator, so the <a href="/models">model catalog</a> of the service is read with your key for an AI provider"#;
        for next in [false, true] {
            assert_eq!(shown_to(true, next).matches(CATALOG).count(), 1);
            let page = shown_to(false, next);
            assert!(!page.contains("Administrator"), "{page}");
            assert!(!page.contains("model catalog"), "{page}");
        }
    }
}
