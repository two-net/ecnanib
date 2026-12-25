//! The API keys page (KEY-001 to KEY-009): the user's Binance key and
//! their key for each AI provider, masked, with their validation state.
//!
//! The rules are in [`credentials`]. A key travels one way: from the form to
//! the rules. No page shows one again (KEY-003), and a form that is refused
//! comes back with the reason and with nothing that was typed (KEY-004).
//!
//! A credential is addressed by its service, never by an identifier, and
//! always as the signed-in user's: there is no address for the credential
//! of another user (ACC-004, ADM-002).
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
use sea_orm::{DerivePartialModel, PaginatorTrait};
use serde::Deserialize;

use super::{
    minute, page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    config::Secret,
    credentials::{self, Checked, Refusal},
    db::entity::{
        agent,
        credential::{self, Service, ValidationState},
    },
    provider::ProviderId,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/credentials", get(credentials_page))
        .route("/credentials/{service}", post(save))
        .route("/credentials/{service}/check", post(check))
        .route("/credentials/{service}/delete", post(delete))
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
}

/// One service on the page, with what is shown of its stored key.
struct ServiceView {
    service: Service,
    /// Binance: the key has a secret key, permissions and addresses.
    exchange: bool,
    /// Who gives out the key of an AI provider (USE-001). None for Binance,
    /// whose section says what its key has to allow.
    issuer: Option<&'static str>,
    stored: Option<StoredView>,
}

/// The company that a user gets the key of `service` from: an AI provider
/// is known by the name of its models, and its key is had from its maker.
fn issuer(service: Service) -> Option<&'static str> {
    service.provider().map(ProviderId::issuer)
}

/// All that a page shows of a stored credential (KEY-003).
struct StoredView {
    masked: String,
    valid: bool,
    /// When its service was last asked about it, in UTC.
    checked: String,
    /// What Binance allows the key. A provider's key has no such thing.
    exchange: Option<ExchangeView>,
}

struct ExchangeView {
    spot_trading: bool,
    futures_trading: bool,
    ip_restricted: bool,
    /// Whether the Futures account is in one-way mode, which an agent needs
    /// there (EXC-006). None for a key that does not trade Futures, and
    /// while the mode could not be read.
    one_way: Option<bool>,
}

impl StoredView {
    fn of(stored: &Shown) -> Self {
        let exchange = match (
            stored.spot_trading,
            stored.futures_trading,
            stored.ip_restricted,
        ) {
            (Some(spot_trading), Some(futures_trading), Some(ip_restricted)) => {
                Some(ExchangeView {
                    spot_trading,
                    futures_trading,
                    ip_restricted,
                    one_way: stored.one_way.filter(|_| futures_trading),
                })
            }
            _ => None,
        };
        Self {
            masked: stored.masked.clone(),
            valid: stored.validation_state == ValidationState::Valid,
            checked: stored
                .validated_at
                .map_or_else(|| "Never".to_owned(), minute),
            exchange,
        }
    }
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

/// The credentials of `current`, after an action that was carried out
/// (`notice`), one that was not (`error`), or neither.
async fn credentials(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Response {
    let shown = current
        .find::<credential::Entity>()
        .into_partial_model::<Shown>()
        .all(&state.db)
        .await;
    let stored = match shown {
        Ok(stored) => stored,
        Err(error) => {
            tracing::error!(%error, "reading the credentials of an account");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let services = Service::ALL
        .into_iter()
        .map(|service| ServiceView {
            service,
            exchange: service.provider().is_none(),
            issuer: issuer(service),
            stored: stored
                .iter()
                .find(|stored| stored.service == service)
                .map(StoredView::of),
        })
        .collect();
    // USE-001: with a key that an agent can decide with, and no agent yet,
    // the next step is the agent.
    let decides = stored.iter().any(|stored| {
        stored.service.provider().is_some() && stored.validation_state == ValidationState::Valid
    });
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
        next,
    };
    page(status, &view)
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
        Ok(saved) => done("saved", service, saved.agents_paused),
        Err(Ok((status, error))) => {
            let error = format!("{error} Nothing was stored.");
            credentials(&state, &current, status, None, Some(error)).await
        }
        Err(Err(response)) => response,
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
            entity::{agent, user},
            testing,
        },
        exchange::{
            KeyPermissions,
            fake::{Answer as ExchangeAnswer, TRADING},
        },
        logging,
        provider::fake::Answer as ProviderAnswer,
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
        const HERS: &str = r#"<code translate="no">vmPU…Eh8A</code>"#;
        const HIS: &str = r#"<code translate="no">Zq4f…6Du9</code>"#;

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
        assert!(!page.contains("vmPU") && !page.contains("sk-t"), "{page}");
        shows_no_key(&page);

        // He checks and deletes the keys of those services: his own, of
        // which there are none. Hers are as they were.
        for service in ["binance", "claude"] {
            for action in ["check", "delete"] {
                let path = format!("/credentials/{service}/{action}");
                let (status, _, page) = post(&state, &path, bob, &[]).await;
                assert_ne!(status, StatusCode::INTERNAL_SERVER_ERROR, "{path}");
                assert!(!page.contains("vmPU") && !page.contains("sk-t"), "{path}");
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
        assert!(page.contains(HIS) && !page.contains("vmPU"), "{page}");
        assert_eq!(count(&page, NOTHING_STORED), 4, "{page}");
        let (_, _, page) = get(&state, "/credentials", ada).await;
        assert!(page.contains(HERS) && !page.contains("Zq4f"), "{page}");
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
        assert!(page.contains(HERS), "{page}");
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

        // Nothing is stored yet. The page tells where the service's requests
        // come from (KEY-008).
        let (status, headers, page) = get(&state, "/credentials", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<a href="/credentials">API keys</a>"#),
            "{page}"
        );
        assert!(page.contains("<code>203.0.113.10</code>"), "{page}");
        assert_eq!(count(&page, NOTHING_STORED), 5, "{page}");
        for service in Service::ALL {
            let form = format!(
                r#"<form method="post" action="/credentials/{}">"#,
                service.slug()
            );
            assert_eq!(count(&page, &form), 1, "{page}");
        }
        // A secret key is asked for where there is one: at Binance.
        assert_eq!(count(&page, r#"name="api_key" type="password""#), 5);
        assert_eq!(count(&page, r#"name="api_secret" type="password""#), 1);
        assert_eq!(count(&page, r#"autocomplete="off""#), 6);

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
        assert!(
            page.contains(r#"<code translate="no">vmPU…Eh8A</code>"#),
            "{page}"
        );
        shows_no_key(&page);
        assert!(
            page.contains(r#"<span class="state valid">Valid</span>"#),
            "{page}"
        );
        assert!(
            page.contains("<span>Spot trading: Allowed</span>"),
            "{page}"
        );
        assert!(
            page.contains("<span>Futures trading: Not allowed</span>"),
            "{page}"
        );
        assert!(
            page.contains("<span>IP addresses: Not restricted</span>"),
            "{page}"
        );
        // KEY-007: a key that could withdraw is not stored, so none can.
        assert!(
            page.contains("<span>Withdrawals: Not allowed</span>"),
            "{page}"
        );
        // KEY-008: a key that is not restricted to addresses is warned of.
        assert_eq!(count(&page, UNRESTRICTED), 1, "{page}");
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
        assert!(
            page.contains(r#"<code translate="no">sk-t…stuv</code>"#),
            "{page}"
        );
        shows_no_key(&page);
        assert_eq!(count(&page, NOTHING_STORED), 3, "{page}");
        // What Binance tells of a key is shown of the Binance key only.
        assert_eq!(count(&page, "<span>Spot trading: "), 1, "{page}");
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
            page.contains(r#"<code translate="no">vmPU…Eh8A</code>"#),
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
            page.contains(r#"<code translate="no">vmPU…Eh8A</code>"#),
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
            page.contains("<span>IP addresses: Restricted</span>"),
            "{page}"
        );
        assert_eq!(count(&page, UNRESTRICTED), 0, "{page}");
        // EXC-006: and the position mode of its Futures account.
        assert!(
            page.contains("<span>Futures position mode: One-way</span>"),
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
        assert!(
            page.contains(r#"<span class="state valid">Valid</span>"#),
            "{page}"
        );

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
        assert!(
            page.contains(r#"<span class="state invalid">Invalid</span>"#),
            "{page}"
        );
        assert!(
            page.contains("Binance does not accept this key as it is."),
            "{page}"
        );
        shows_no_key(&page);
        let paused = agent::Entity::find_by_id(agent.id).one(&state.db).await;
        assert_eq!(paused.unwrap().unwrap().state, agent::State::Paused);
        // It stays so on the page that is read later.
        let (_, _, page) = get(&state, "/credentials", token).await;
        assert!(
            page.contains(r#"<span class="state invalid">Invalid</span>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<span class="state valid">Valid</span>"#),
            "{page}"
        );

        // Another key replaces it (KEY-009).
        fakes.exchange.answer(ExchangeAnswer::Permissions(TRADING));
        let (status, headers, _) = post(&state, "/credentials/binance", token, &other).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(
            page.contains(r#"<code translate="no">Zq4f…6Du9</code>"#),
            "{page}"
        );
        assert!(!page.contains("vmPU…Eh8A"), "{page}");
        assert_eq!(
            count(&page, r#"<span class="state valid">Valid</span>"#),
            2,
            "{page}"
        );
        shows_no_key(&page);

        // Another user sees none of it, and has no address for it.
        let (bobs_token, _) = signed_up(&state, "bob@example.com").await;
        let bobs_token = Some(bobs_token.as_str());
        let (_, _, page) = get(&state, "/credentials", bobs_token).await;
        assert_eq!(count(&page, NOTHING_STORED), 5, "{page}");
        assert!(
            !page.contains("Zq4f…6Du9") && !page.contains("sk-t…stuv"),
            "{page}"
        );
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

        // The keys are deleted (KEY-009).
        let (status, headers, body) = post(&state, "/credentials/binance/delete", token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(
            location(&headers),
            "/credentials?done=deleted&service=binance"
        );
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(page.contains("Your Binance key is deleted.</p>"), "{page}");
        assert!(!page.contains("Zq4f…6Du9"), "{page}");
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
    /// USE-001: the page tells a new user what the way to a first agent
    /// needs of it. An agent on paper needs no Binance key, each AI provider
    /// is named with who gives out its key, and with a key to decide with
    /// and no agent yet the page leads on to the agent.
    #[test]
    fn the_page_tells_a_new_user_which_key_comes_first() {
        let shown = |next: bool| {
            let services = Service::ALL
                .into_iter()
                .map(|service| ServiceView {
                    service,
                    exchange: service.provider().is_none(),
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
                next,
            };
            page.render().unwrap()
        };
        const NEXT: &str = r#"<p>Next: <a href="/agents/new">create your first agent</a>.</p>"#;

        let page = shown(false);
        assert!(
            page.contains(
                "An agent that trades on paper needs no Binance key: only a key for the AI \
                 provider of each of its roles. One provider's key is enough to begin."
            ),
            "{page}"
        );
        for (provider, company) in [
            ("Claude", "Anthropic"),
            ("Gemini", "Google"),
            ("GPT", "OpenAI"),
            ("Grok", "xAI"),
        ] {
            let told = format!(
                "<p class=\"hint\">A {provider} key is an API key of {company}. Create one in your {company} \
                 account, and paste it here.</p>"
            );
            assert_eq!(page.matches(&told).count(), 1, "{told}: {page}");
        }
        // Binance: its section says what its key has to allow.
        assert!(!page.contains("A Binance key is"), "{page}");
        assert_eq!(page.matches("is an API key of").count(), 4, "{page}");
        assert!(!page.contains(NEXT), "{page}");

        let page = shown(true);
        assert_eq!(page.matches(NEXT).count(), 1, "{page}");
    }
}
