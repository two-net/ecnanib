//! The web interface (ARC-001): server-rendered pages. Templates and static
//! files are compiled into the binary.
//!
//! The browser is the only client, and a page needs nothing that the user
//! would have to install (SVC-001).

use std::time::Instant;

use askama::Template;
use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use rust_embed::Embed;
use serde_json::{Value, json};
use tracing::Instrument;

use self::session::{Account, CurrentUser};
use crate::{AppState, config::LimitSettings, logging};

mod account;
mod administration;
mod agents;
mod costs;
mod credentials;
mod decisions;
mod experience;
mod models;
mod notifications;
mod orders;
mod prompts;
mod risk;
pub mod session;

/// The response header that tells a request's correlation identifier, so
/// that a report from a user can be matched with the log.
pub const CORRELATION_ID: HeaderName = HeaderName::from_static("x-correlation-id");

#[derive(Embed)]
#[folder = "static/"]
struct Assets;

/// The home page states the service model to a visitor (SVC-001 to SVC-004).
#[derive(Template)]
#[template(path = "home.html")]
struct Home<'a> {
    /// The signed-in user: every page shows their address, and how many of
    /// their notifications are unread (NTF-001).
    account: Option<Account<'a>>,
    /// Shown as they are configured: they are the same for every account.
    limits: &'a LimitSettings,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/health", get(health))
        .route("/static/{*path}", get(asset))
        .merge(account::routes())
        .merge(administration::routes())
        .merge(agents::routes())
        .merge(costs::routes())
        .merge(credentials::routes())
        .merge(decisions::routes())
        .merge(experience::routes())
        .merge(models::routes())
        .merge(notifications::routes())
        .merge(prompts::routes())
        .merge(risk::routes())
        // The layer added last is the outer one: a request that is refused
        // is correlated and logged like any other.
        .layer(middleware::from_fn(refuse_cross_site))
        .layer(middleware::from_fn(correlate))
        .with_state(state)
}

/// A page that shows what belongs to an account. No cache keeps it.
fn page(status: StatusCode, template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => (status, [(header::CACHE_CONTROL, "no-store")], Html(html)).into_response(),
        Err(error) => {
            tracing::error!(%error, "rendering a page");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// A time as a page tells it: to the minute, in UTC.
fn minute(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M UTC").to_string()
}

/// Gives every request a correlation identifier. Whatever is logged while
/// the request is served carries it (LOG-003).
///
/// The path is logged without its query string, which can hold a token
/// (LOG-004). [`CurrentUser`] records the signed-in `user` on this span.
async fn correlate(request: Request, next: Next) -> Response {
    let id = logging::correlation_id();
    let span = tracing::info_span!(
        "request",
        correlation_id = %id,
        method = %request.method(),
        path = request.uri().path(),
        user = tracing::field::Empty,
    );
    let started = Instant::now();
    let serve = async {
        let mut response = next.run(request).await;
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::debug!(
            status = response.status().as_u16(),
            elapsed_ms,
            "request served"
        );
        if let Ok(id) = HeaderValue::from_str(&id.to_string()) {
            response.headers_mut().insert(CORRELATION_ID, id);
        }
        response
    };
    serve.instrument(span).await
}

/// What a person reads whose browser sent a form from the page of another
/// site.
const SENT_FROM_ELSEWHERE: &str =
    "This form was not sent from a page of this service. Open the service and try again.";

/// Refuses a request that changes something and that the page of another
/// site made the browser send (SEC-005). Every form of the service is sent
/// with POST, the sign-in form included, and none is sent from elsewhere.
async fn refuse_cross_site(request: Request, next: Next) -> Response {
    let reads = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if !reads && is_cross_site(request.headers()) {
        tracing::warn!("request from another site refused");
        // With words, so that a browser shows them and not a page of its own.
        return (StatusCode::FORBIDDEN, SENT_FROM_ELSEWHERE).into_response();
    }
    next.run(request).await
}

/// Whether the browser says that a page of another site made the request.
fn is_cross_site(headers: &HeaderMap) -> bool {
    // A current browser says where every request comes from. `none` is the
    // user's own doing, such as a typed address.
    if let Some(site) = headers.get("sec-fetch-site") {
        return !matches!(site.as_bytes(), b"same-origin" | b"none");
    }
    // An older one names the origin of the page that sends a form. It must
    // be the host that the request is for.
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    match (text(header::ORIGIN), text(header::HOST)) {
        (Some(origin), Some(host)) => origin
            .split_once("://")
            .is_none_or(|(_, origin_host)| !origin_host.eq_ignore_ascii_case(host)),
        // No browser: nothing sends its cookies along unasked.
        _ => false,
    }
}

async fn home(
    State(state): State<AppState>,
    current: Option<CurrentUser>,
) -> Result<Html<String>, StatusCode> {
    let page = Home {
        account: current.as_ref().map(CurrentUser::account),
        limits: &state.settings.limits,
    };
    page.render().map(Html).map_err(|error| {
        tracing::error!(%error, "rendering the home page");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

async fn health(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    match state.db.ping().await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "status": "ok", "database": "up" })),
        ),
        Err(error) => {
            tracing::warn!(%error, "health check: database unreachable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "status": "unavailable", "database": "down" })),
            )
        }
    }
}

async fn asset(Path(path): Path<String>) -> Response {
    match Assets::get(&path) {
        Some(file) => (
            [(header::CONTENT_TYPE, file.metadata.mimetype())],
            file.data,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    use super::*;
    use crate::{config::Settings, testutil};

    async fn get(path: &str) -> (StatusCode, String, String) {
        get_from(testutil::state(), path).await
    }

    /// The status, content type and body that a service in `state` answers.
    async fn get_from(state: AppState, path: &str) -> (StatusCode, String, String) {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = router(state).oneshot(request).await.unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            content_type,
            String::from_utf8(body.to_vec()).unwrap(),
        )
    }

    #[tokio::test]
    async fn home_page_carries_the_product_name() {
        let (status, content_type, body) = get("/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.starts_with("text/html"), "{content_type}");
        assert!(body.contains("<h1>Ecnanib</h1>"), "{body}");
    }

    /// SVC-001 to SVC-004: a visitor is told what kind of service this is,
    /// and the fair-use limits shown are the configured ones.
    #[tokio::test]
    async fn home_page_states_the_service_model() {
        let text = testutil::config_text()
            .replace("agents_per_user = 10", "agents_per_user = 7")
            .replace("running_agents_per_user = 5", "running_agents_per_user = 3");
        let state = AppState {
            settings: Arc::new(Settings::parse(&text).unwrap()),
            ..testutil::state()
        };

        let (status, _, body) = get_from(state, "/").await;
        assert_eq!(status, StatusCode::OK);
        for statement in [
            // SVC-001
            "Ecnanib is a hosted service. There is nothing to install.",
            // SVC-002
            "Ecnanib charges nothing. You pay your AI providers and Binance yourself, \
             through your own keys.",
            // SVC-003
            "An account belongs to one person.",
            // SVC-004
            "Agents per account: 7. Running at the same time: 3.",
            "These limits are the same for everyone.",
            "no payment raises them.",
        ] {
            assert!(body.contains(statement), "`{statement}` is not in:\n{body}");
        }

        // Another configuration, other limits: nothing is fixed in the page.
        let (_, _, body) = get("/").await;
        assert!(
            body.contains("Agents per account: 10. Running at the same time: 5."),
            "{body}"
        );
    }

    /// ACC-001, ACC-002: a visitor finds the way in, and the forms.
    #[tokio::test]
    async fn a_visitor_is_served_the_account_forms() {
        let (_, _, body) = get("/").await;
        for link in [
            "<a href=\"/sign-in\">Sign in</a>",
            "<a href=\"/sign-up\">Sign up</a>",
        ] {
            assert!(body.contains(link), "`{link}` is not in:\n{body}");
        }
        assert!(!body.contains("/settings"), "{body}");
        assert!(!body.contains("/notifications"), "{body}");
        assert!(!body.contains("/sign-out"), "{body}");

        for path in ["/sign-up", "/sign-in", "/reset-password"] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(testutil::state(), request).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            let form = format!("<form method=\"post\" action=\"{path}\">");
            assert!(body.contains(&form), "{path}:\n{body}");
            // What an account's page shows is kept by no cache.
            assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{path}");
        }

        // The pages tell the rules that the service applies.
        let request = testutil::page("/sign-up", None);
        let (_, _, body) = testutil::send(testutil::state(), request).await;
        assert!(body.contains("12 to 128 characters."), "{body}");
        assert!(
            body.contains("minlength=\"12\" maxlength=\"128\""),
            "{body}"
        );
        assert!(body.contains("name=\"sign_up_code\""), "{body}");
        assert!(body.contains("Ecnanib sends no email."), "{body}");
    }

    /// ACC-004: what belongs to an account is served to nobody without its
    /// session.
    #[tokio::test]
    async fn the_settings_are_served_to_nobody_without_a_session() {
        let request = testutil::page("/settings", None);
        let (status, headers, body) = testutil::send(testutil::state(), request).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(body, "");

        for path in [
            "/settings/password",
            "/settings/recovery-code",
            "/settings/administrator",
            "/settings/delete-account",
        ] {
            let request = testutil::form(path, None, &[("password", "correct horse battery")]);
            let (status, headers, _) = testutil::send(testutil::state(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }

        // The credentials, and what is done with them (KEY-004).
        let (state, fakes) = testutil::state_with_fakes();
        let request = testutil::page("/credentials", None);
        let (status, headers, body) = testutil::send(state.clone(), request).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(body, "");
        for path in [
            "/credentials/binance",
            "/credentials/claude",
            "/credentials/binance/check",
            "/credentials/binance/delete",
        ] {
            let fields = [("api_key", "a-key-0123456789"), ("api_secret", "a-secret")];
            let request = testutil::form(path, None, &fields);
            let (status, headers, _) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }
        // The catalog, and what an Administrator does with it (ADM-001).
        let request = testutil::page("/models", None);
        let (status, headers, body) = testutil::send(state.clone(), request).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(body, "");
        for path in ["/models/synchronize", "/models/1/prices"] {
            let fields = [("token_type", "input"), ("usd_per_million", "1")];
            let request = testutil::form(path, None, &fields);
            let (status, headers, _) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }
        // The agents, and what is done with them (AGT-001).
        for path in [
            "/agents",
            "/agents/new",
            "/agents/1",
            "/agents/1/edit",
            "/agents/1/live",
            // What an agent cost, and the records of it (COST-004, COST-008).
            "/agents/1/cost",
            "/agents/1/cost/export",
            "/cost/export",
        ] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            assert_eq!(body, "", "{path}");
        }
        for path in [
            "/agents",
            "/agents/stop-all",
            "/agents/1",
            "/agents/1/duplicate",
            "/agents/1/archive",
            "/agents/1/live",
            "/agents/1/paper",
            "/agents/1/start",
            "/agents/1/pause",
            "/agents/1/resume",
            "/agents/1/stop",
        ] {
            let fields = [
                ("name", "Scalper"),
                ("confirm", "yes"),
                ("acknowledge", "yes"),
            ];
            let request = testutil::form(path, None, &fields);
            let (status, headers, _) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }
        // The prompts, and what an Administrator does with them (PRM-007).
        // An address that names no prompt tells a visitor nothing either.
        for path in [
            "/prompts",
            "/prompts/futures/15m/strategist",
            "/prompts/futures/15m/strategist?version=1",
            "/prompts/futures/15m/trader",
            "/agents/1/prompts",
        ] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            assert_eq!(body, "", "{path}");
        }
        for path in [
            "/prompts/futures/15m/strategist",
            "/prompts/futures/15m/trader",
        ] {
            let fields = [("text", "Buy everything."), ("based_on", "1")];
            let request = testutil::form(path, None, &fields);
            let (status, headers, _) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }
        // The notifications, and what marks them as read (NTF-002).
        for path in ["/notifications", "/notifications?show=unread"] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            assert_eq!(body, "", "{path}");
        }
        for path in ["/notifications/1/read", "/notifications/read-all"] {
            let request = testutil::form(path, None, &[("through", "1")]);
            let (status, headers, _) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }
        // The Administration screen, and what is done with an account
        // there (ADM-001).
        for path in [
            "/administration",
            "/administration/accounts",
            "/administration/accounts?show=suspended&q=ada",
        ] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            assert_eq!(body, "", "{path}");
        }
        for path in [
            "/administration/accounts/1/suspend",
            "/administration/accounts/1/reactivate",
        ] {
            let request = testutil::form(path, None, &[("reason", "Mine.")]);
            let (status, headers, _) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
        }
        // A visitor's key goes nowhere: no service was asked about it. Nor
        // is a provider asked for its models.
        assert!(fakes.exchange.asked_with().is_empty());
        assert!(
            fakes
                .providers
                .values()
                .all(|fake| fake.asked_with().is_empty())
        );

        // Signing out without a session ends nothing, and still leaves the
        // browser without a token.
        let request = testutil::form("/sign-out", None, &[]);
        let (status, headers, _) = testutil::send(testutil::state(), request).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/");
        assert_eq!(testutil::session_token(&headers), None);
        assert!(headers.contains_key(header::SET_COOKIE));
    }

    /// SEC-005: what a page of another site makes the browser send is told
    /// apart from what the service's own pages send.
    #[test]
    fn a_request_from_another_site_is_told_apart() {
        fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
            let pairs = pairs.iter().map(|(name, value)| {
                (
                    HeaderName::from_static(name),
                    HeaderValue::from_static(value),
                )
            });
            pairs.collect()
        }
        let here = ("host", "ecnanib.example");

        for own in [
            vec![("sec-fetch-site", "same-origin")],
            // The user's own doing, such as a typed address.
            vec![("sec-fetch-site", "none")],
            // The browser's word counts, whatever else is sent.
            vec![
                ("sec-fetch-site", "same-origin"),
                ("origin", "https://evil.example"),
                here,
            ],
            vec![("origin", "https://ecnanib.example"), here],
            vec![("origin", "https://Ecnanib.Example"), here],
            vec![
                ("origin", "http://127.0.0.1:8080"),
                ("host", "127.0.0.1:8080"),
            ],
            // No browser.
            vec![],
            vec![here],
        ] {
            assert!(!is_cross_site(&headers(&own)), "{own:?}");
        }
        for other in [
            vec![("sec-fetch-site", "cross-site")],
            // Another host of the same domain is another site here.
            vec![("sec-fetch-site", "same-site")],
            vec![
                ("sec-fetch-site", "cross-site"),
                ("origin", "https://ecnanib.example"),
                here,
            ],
            vec![("origin", "https://evil.example"), here],
            vec![("origin", "https://ecnanib.example.evil.example"), here],
            vec![("origin", "https://ecnanib.example:8443"), here],
            vec![("origin", "null"), here],
        ] {
            assert!(is_cross_site(&headers(&other)), "{other:?}");
        }
    }

    /// SEC-005: a form that another site sends is refused, the sign-in form
    /// included. A page is read from anywhere.
    #[tokio::test]
    async fn a_form_sent_from_another_site_is_refused() {
        let sent_from = |site: &'static str| {
            Request::post("/sign-out")
                .header("sec-fetch-site", site)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::empty())
                .unwrap()
        };
        let (status, headers, body) =
            testutil::send(testutil::state(), sent_from("cross-site")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, SENT_FROM_ELSEWHERE);
        // Refused, it is still a request with an identifier.
        assert!(headers.contains_key(CORRELATION_ID));
        assert!(!headers.contains_key(header::SET_COOKIE));

        let (status, _, _) = testutil::send(testutil::state(), sent_from("same-origin")).await;
        assert_eq!(status, StatusCode::SEE_OTHER);

        for path in ["/", "/sign-in"] {
            let followed = Request::get(path)
                .header("sec-fetch-site", "cross-site")
                .body(Body::empty())
                .unwrap();
            let (status, _, _) = testutil::send(testutil::state(), followed).await;
            assert_eq!(status, StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn static_files_are_served_from_the_binary() {
        let (status, content_type, body) = get("/static/app.css").await;
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.starts_with("text/css"), "{content_type}");
        assert!(!body.is_empty());

        let (status, _, _) = get("/static/missing.css").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn health_reports_an_unreachable_database() {
        let (status, _, body) = get("/health").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains(r#""database":"down""#), "{body}");
    }

    /// The identifier that the response to a request for `uri` tells.
    async fn correlation_id(uri: &str) -> String {
        let request = Request::get(uri).body(Body::empty()).unwrap();
        let response = router(testutil::state()).oneshot(request).await.unwrap();
        let id = response
            .headers()
            .get(CORRELATION_ID)
            .expect("an identifier");
        id.to_str().unwrap().to_owned()
    }

    /// LOG-003: every request has a correlation identifier of its own.
    #[tokio::test]
    async fn every_response_tells_its_correlation_identifier() {
        let first = correlation_id("/").await;
        let second = correlation_id("/").await;
        assert_eq!(first.len(), 36, "{first}");
        assert_ne!(first, second);
        // Also where no page answers.
        assert_eq!(correlation_id("/static/missing.css").await.len(), 36);
        assert_eq!(correlation_id("/no-such-page").await.len(), 36);
    }

    /// LOG-003: what is logged while a request is served carries the
    /// request's identifier. LOG-004: the query string is not logged.
    #[tokio::test]
    async fn entries_of_a_request_carry_its_correlation_identifier() {
        let mut settings = testutil::settings().logging;
        settings.level = crate::config::LogLevel(tracing::Level::DEBUG);
        let (subscriber, lines) =
            logging::testing::capture(&settings, crate::config::LogFormat::Json, &[]);
        // The test runs on one thread, so this covers the whole request.
        let _logging = tracing::subscriber::set_default(subscriber);
        // `tracing` decides once for each place that logs whether anyone
        // listens there, and a test that runs beside this one may be the
        // first to reach a place, with no subscriber. A place at debug level
        // is reached only while a subscriber at that level exists. So make
        // the places known now, then have them all asked again.
        correlation_id("/health").await;
        correlation_id("/").await;
        tracing::callsite::rebuild_interest_cache();
        let before = lines.all().len();

        let id = correlation_id("/health?reset_token=hunter2").await;
        let other = correlation_id("/").await;

        let entries = lines.json().split_off(before);
        let messages: Vec<&str> = entries
            .iter()
            .map(|entry| entry["message"].as_str().unwrap())
            .collect();
        assert_eq!(
            messages,
            [
                "health check: database unreachable",
                "request served",
                "request served"
            ]
        );
        // Written by the handler, and by the middleware.
        for entry in &entries[..2] {
            assert_eq!(entry["correlation_id"], id.as_str());
            assert_eq!(entry["method"], "GET");
            assert_eq!(entry["path"], "/health");
            assert!(entry.get("user").is_none(), "{entry}");
        }
        assert_eq!(entries[0]["level"], "WARN");
        assert_eq!(entries[1]["level"], "DEBUG");
        assert_eq!(entries[1]["status"], 503);
        assert!(entries[1]["elapsed_ms"].is_u64(), "{}", entries[1]);
        assert_eq!(entries[2]["correlation_id"], other.as_str());
        assert_eq!(entries[2]["status"], 200);
        for line in lines.all() {
            assert!(!line.contains("hunter2"), "{line}");
        }
    }
}
