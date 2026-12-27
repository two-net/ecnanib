//! Helpers shared by the tests. No test makes an external call.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Method, Request, StatusCode, Uri, header},
};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use chrono::{DateTime, Utc};
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use tokio::sync::Semaphore;
use tower::ServiceExt;

use crate::{
    AppState,
    config::{ProviderSettings, Secret, Settings},
    credentials,
    db::{
        entity::{credential::Service, user},
        testing,
    },
    exchange::fake::FakeExchange,
    health,
    market::Hub,
    provider::{ModelInfo, Provider, ProviderId, fake::FakeProvider, limits::Keys},
    web::session::Account,
};

const KEY: &str = "test-key";

pub fn key() -> Secret {
    Secret::new(KEY)
}

pub const MASTER_KEY: [u8; 32] = [7; 32];

/// What an Administrator presents to take the role.
pub const SIGN_UP_CODE: &str = "test-sign-up-code-0123456789";

/// Who offers the service of a test, and where a user reaches them.
pub const OPERATOR: &str = "Example Trading Ltd";
pub const CONTACT: &str = "legal@example.com";

/// The template, with the six settings that only an operator can give
/// filled in, and with Live mode open as an operator opens it after the
/// legal review (LEG-006).
pub fn config_text() -> String {
    let master_key = BASE64_STANDARD.encode(MASTER_KEY);
    include_str!("../config.example.toml")
        // At the start of its line: `previous_master_key` stays empty.
        .replace(
            "\nmaster_key = \"\"",
            &format!("\nmaster_key = \"{master_key}\""),
        )
        .replace("emails = []", "emails = [\"admin@example.com\"]")
        .replace(
            "sign_up_code = \"\"",
            &format!("sign_up_code = \"{SIGN_UP_CODE}\""),
        )
        .replace("outbound_ips = []", "outbound_ips = [\"203.0.113.10\"]")
        .replace("operator = \"\"", &format!("operator = \"{OPERATOR}\""))
        .replace("contact = \"\"", &format!("contact = \"{CONTACT}\""))
        .replace("live_mode_open = false", "live_mode_open = true")
}

pub fn settings() -> Settings {
    Settings::parse(&config_text()).unwrap()
}

/// The key that `holder` has for `provider`, as [`store_keys`] stores it.
pub fn provider_key(holder: &user::Model, provider: ProviderId) -> String {
    format!("key-{}-{provider}-0123456789", holder.id)
}

/// Stores a key of `holder` for each of `providers`, as the API keys page
/// does: each provider is asked about its key once, and accepts it.
pub async fn store_keys(state: &AppState, holder: &user::Model, providers: &[ProviderId]) {
    for provider in providers {
        let key = Secret::new(provider_key(holder, *provider));
        let none = Secret::new("");
        let service = Service::from(*provider);
        credentials::save(state, holder, service, &key, &none, exchange_time())
            .await
            .unwrap();
    }
}

/// Stores an Administrator named `name` who holds a valid key for each of
/// `providers`: the keys that the model catalog is read with (CAT-008).
pub async fn administrator(state: &AppState, name: &str, providers: &[ProviderId]) -> user::Model {
    let account = testing::account(&state.db, name, exchange_time()).await;
    let mut promoted: user::ActiveModel = account.into();
    promoted.role = Set(user::Role::Administrator);
    let administrator = promoted.update(&state.db).await.unwrap();
    store_keys(state, &administrator, providers).await;
    administrator
}

/// The client the application builds, with the template's timeouts. It
/// also speaks plain HTTP, which the application's own does not: the servers
/// of [`serve`] are local.
pub fn http_client() -> reqwest::Client {
    crate::plain_http_client(&settings().http)
}

/// The source of the service outside its tests: every file of `src` up
/// to its `tests` module, which is the last thing in a file. The two
/// files that only tests use are left out.
pub fn sources() -> Vec<(String, String)> {
    fn gather(folder: &std::path::Path, found: &mut Vec<(String, String)>) {
        let tests =
            regex::Regex::new(r"#\[cfg\(test\)\]\s*(?:pub(?:\(\w+\))? )?mod tests \{").unwrap();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.display().to_string();
            if path.is_dir() {
                gather(&path, found);
            } else if name.ends_with("src/testutil.rs") || name.ends_with("db/testing.rs") {
                continue;
            } else if name.ends_with(".rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let end = tests.find(&text).map_or(text.len(), |tests| tests.start());
                found.push((name, text[..end].to_owned()));
            }
        }
    }
    let mut found = Vec::new();
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    gather(&src, &mut found);
    assert!(found.len() > 40, "{}", found.len());
    // The whole of a file that has no tests, and of the entry point up
    // to its own.
    let main = found.iter().find(|(file, _)| file.ends_with("src/main.rs"));
    assert!(main.is_some_and(|(_, code)| code.contains("async fn serve(")));
    found
}

/// Serves `router` on a free local port and returns its base URL.
pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

/// A server that redirects every request to a second server, and a flag that
/// tells whether the second server was reached.
pub async fn redirecting_server() -> (String, Arc<AtomicBool>) {
    let reached = Arc::new(AtomicBool::new(false));
    let flag = reached.clone();
    let elsewhere = serve(Router::new().fallback(move || {
        flag.store(true, Ordering::SeqCst);
        async { "elsewhere" }
    }))
    .await;
    let base_url = serve(Router::new().fallback(move |uri: Uri| {
        let location = format!("{elsewhere}{}", uri.path());
        async move { (StatusCode::FOUND, [(header::LOCATION, location)]) }
    }))
    .await;
    (base_url, reached)
}

pub fn provider_settings(base_url: &str) -> ProviderSettings {
    ProviderSettings {
        base_url: base_url.to_owned(),
        default_model: String::new(),
    }
}

/// Whether the request carries the test key as a bearer token.
pub fn has_bearer(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|value| value.as_bytes() == format!("Bearer {KEY}").as_bytes())
}

/// Whether the request carries the test key in the header `name`.
pub fn has_key(headers: &HeaderMap, name: &str) -> bool {
    headers
        .get(name)
        .is_some_and(|value| value.as_bytes() == KEY.as_bytes())
}

/// What the web interface of a service in `state` answers to `request`: the
/// status, the headers and the body.
pub async fn send(state: AppState, request: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let response = crate::web::router(state).oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (
        parts.status,
        parts.headers,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

/// A request for the page at `path`, with the session `token` if there is
/// one.
pub fn page(path: &str, token: Option<&str>) -> Request<Body> {
    with_session(Request::get(path), token)
        .body(Body::empty())
        .unwrap()
}

/// A form with `fields`, sent to `path` as a browser sends it from a page of
/// the service, with the session `token` if there is one.
pub fn form(path: &str, token: Option<&str>, fields: &[(&str, &str)]) -> Request<Body> {
    let encode = |text: &str| -> String {
        let escape = |byte: u8| match byte {
            byte if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
            byte => format!("%{byte:02X}"),
        };
        text.bytes().map(escape).collect()
    };
    let body: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect();
    with_session(Request::post(path), token)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(body.join("&")))
        .unwrap()
}

/// A request of the programming interface (API-001): `method` at `path`,
/// with the session `token` in its `Authorization` header if there is one,
/// and with `body` if there is one. It is sent as the app sends it, which is
/// no browser: it names no site that it comes from, and carries no cookie.
pub fn json(
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&serde_json::Value>,
) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ACCEPT, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => request.body(Body::empty()).unwrap(),
    }
}

fn with_session(
    request: axum::http::request::Builder,
    token: Option<&str>,
) -> axum::http::request::Builder {
    match token {
        Some(token) => request.header(
            header::COOKIE,
            format!("theme=dark; {}={token}", crate::web::session::COOKIE),
        ),
        None => request,
    }
}

/// The box of the sign-up form, ticked: the terms of service are accepted
/// and the privacy notice is read (LEG-004).
pub const ACCEPTED: (&str, &str) = ("accept", "yes");

/// The session token that a response gives the browser.
pub fn session_token(headers: &HeaderMap) -> Option<String> {
    let cookie = headers.get(header::SET_COOKIE)?.to_str().unwrap();
    let (name, rest) = cookie.split_once('=')?;
    assert_eq!(name, crate::web::session::COOKIE);
    let token = rest.split(';').next()?;
    (!token.is_empty()).then(|| token.to_owned())
}

/// An account as sign-up makes it, without what sign-up stores of secrets.
pub fn user(id: i64) -> user::Model {
    user::Model {
        id,
        email: format!("user-{id}@example.com"),
        password_hash: String::new(),
        role: user::Role::User,
        theme: user::Theme::System,
        motion: user::Motion::System,
        times: user::Times::Local,
        terms_accepted_at: None,
        risk_acknowledged_at: None,
        recovery_code_hash: None,
        failed_attempts: 0,
        locked_until: None,
        suspended_at: None,
        suspension_reason: None,
        deleted_at: None,
        created_at: exchange_time(),
        updated_at: exchange_time(),
    }
}

/// What the header of a page shows of the signed-in user with the address
/// `email`, who has no notification unread.
pub fn account(email: &str) -> Account<'_> {
    Account {
        email,
        unread: 0,
        administrator: false,
        theme: None,
        still: false,
        utc: false,
        markets: &[],
    }
}

pub fn exchange_time() -> DateTime<Utc> {
    DateTime::from_timestamp(1_797_870_000, 0).unwrap()
}

/// The test doubles of a state, to say what they answer and to see what they
/// were asked.
pub struct Fakes {
    pub exchange: Arc<FakeExchange>,
    pub providers: HashMap<ProviderId, Arc<FakeProvider>>,
}

impl Fakes {
    /// How often the exchange and the providers were asked anything at all
    /// so far, with a key or without.
    pub fn asked(&self) -> usize {
        let of = |fake: &Arc<FakeProvider>| fake.asked_with().len() + fake.questions().len();
        self.exchange.asked() + self.providers.values().map(of).sum::<usize>()
    }
}

/// `state` as it is after a start with `settings`: what is made from the
/// settings at start-up is made anew.
pub fn with_settings(state: AppState, settings: Settings) -> AppState {
    AppState {
        at_close: Arc::new(Semaphore::new(settings.database.at_a_close())),
        keys: Arc::new(Keys::new(settings.decision.call_spacing())),
        settings: Arc::new(settings),
        ..state
    }
}

/// A connection to a database that is not there: whoever asks it is told so
/// at once, as by a service whose database is down.
fn no_database() -> DatabaseConnection {
    let pool = sea_orm::sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(20))
        // Neither of these: a pool that keeps watch needs a runtime, and
        // not every test has one.
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_lazy("postgres://nobody@127.0.0.1:1/nothing")
        .unwrap();
    sea_orm::SqlxPostgresConnector::from_sqlx_postgres_pool(pool)
}

/// Application state with test doubles for every external system and a
/// database that is not there.
pub fn state() -> AppState {
    state_with_fakes().0
}

/// The same state, and its test doubles.
pub fn state_with_fakes() -> (AppState, Fakes) {
    let exchange = Arc::new(FakeExchange::new(exchange_time()));
    let fakes: HashMap<ProviderId, Arc<FakeProvider>> = ProviderId::ALL
        .into_iter()
        .map(|id| {
            let model = ModelInfo {
                id: format!("{id}-fake-1"),
                display_name: format!("{id} fake 1"),
                ..Default::default()
            };
            (id, Arc::new(FakeProvider::new(id, vec![model])))
        })
        .collect();
    let providers = fakes
        .iter()
        .map(|(id, fake)| (*id, fake.clone() as Arc<dyn Provider>))
        .collect::<HashMap<_, _>>();
    let settings = settings();
    let state = AppState {
        at_close: Arc::new(Semaphore::new(settings.database.at_a_close())),
        // Tests that ask one after the other do not wait for a turn: those
        // that are about the spacing set it (`with_settings`).
        keys: Arc::new(Keys::new(Duration::ZERO)),
        settings: Arc::new(settings),
        db: no_database(),
        market: Arc::new(Hub::new(exchange.clone())),
        exchange: exchange.clone(),
        providers: Arc::new(providers),
        orders: Arc::default(),
        work: Arc::new(health::Work::new(exchange_time())),
        throttle: Arc::default(),
        performance: Arc::default(),
        changes: Arc::default(),
        decided: Arc::default(),
    };
    let fakes = Fakes {
        exchange,
        providers: fakes,
    };
    (state, fakes)
}

/// `page` without the names that the cells of its tables have for a narrow
/// screen, where each stands beside its cell: they tell nothing that the
/// heads of the columns do not.
pub fn unlabelled(page: &str) -> String {
    let mut parts = page.split(" data-label=\"");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        plain.push_str(part.split_once('"').map_or(part, |(_, rest)| rest));
    }
    plain
}

/// What the open tab of the page of an agent shows, and the tabs.
pub fn records(page: &str) -> &str {
    let (_, rest) = page
        .split_once(r#" data-live="records">"#)
        .unwrap_or_else(|| panic!("{page}"));
    rest.split_once("</main>").unwrap().0
}

/// Where the link of `page` that says `text` leads. A page holds one.
pub fn leads(page: &str, text: &str) -> String {
    let link = format!(
        r#"<a (?:class="[^"]*" )?href="([^"]+)">{}</a>"#,
        regex::escape(text)
    );
    let link = regex::Regex::new(&link).unwrap();
    let found: Vec<&str> = link
        .captures_iter(page)
        .map(|found| found.get(1).unwrap().as_str())
        .collect();
    assert_eq!(found.len(), 1, "`{text}` in:\n{page}");
    found[0].to_owned()
}
