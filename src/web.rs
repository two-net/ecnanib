//! The web interface (ARC-001): server-rendered pages. Templates and static
//! files are compiled into the binary.
//!
//! The browser is the only client, and a page needs nothing that the user
//! would have to install (SVC-001).
//!
//! A page is whole as the server writes it, and `static/app.js` adds to it
//! in the browser:
//!
//! - **Live regions (UI-002).** An element with `data-live` is kept current:
//!   the script asks for the open page again every few seconds and puts in
//!   the regions that changed. [`unchanged`] answers a page that has not
//!   changed with nothing.
//! - **Local times (UI-003).** A page writes every time in UTC, in one of
//!   the shapes of [`minute`], [`second`] and [`crate::agents::midnight`].
//!   The script rewrites them in the time zone of the browser, unless the
//!   account asks for UTC. A new shape needs the script to know it.
//! - **What changed (ANI-001).** The script marks in a region that it puts
//!   in what the one before did not say: a line that is new, a value that
//!   changed. A line is told from the others by its `data-key`.
//! - **Loading (ANI-003).** The script says at the top of a page that
//!   another is on its way.
//!
//! The theme needs no script (THM-001 to THM-004). A page is written in the
//! theme that its user chose, in `templates/base.html`, so the browser draws
//! it in that theme from the start. Every color of `static/app.css` is one
//! of the system or a pair in `light-dark()`, so the color scheme of the page
//! is all that a theme sets, and System follows the device by itself.
//!
//! Nor does the script move anything (ANI-001 to ANI-006). Every movement is
//! in the last section of `static/app.css`, which applies only where the
//! device asks for no less motion and the user has not turned animations off:
//! `templates/base.html` then writes `data-motion="off"` on the page. A
//! movement shows a change that the page also tells without it.

use std::time::Duration;

use askama::Template;
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use rust_embed::Embed;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::Instant;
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
mod legal;
mod models;
mod notifications;
mod orders;
mod prompts;
mod risk;
pub mod session;

/// The response header that tells a request's correlation identifier, so
/// that a report from a user can be matched with the log.
pub const CORRELATION_ID: HeaderName = HeaderName::from_static("x-correlation-id");

/// How long a page may take to answer (PRF-004): 95 in 100 answers stay
/// within it while the service carries as many running agents as it is set
/// to. An answer that takes longer is logged as a warning, and service
/// health tells how the latest stood ([`crate::health::Performance`]).
pub const ANSWER_WITHIN: Duration = Duration::from_secs(1);

#[derive(Embed)]
#[folder = "static/"]
struct Assets;

/// The home page states the service model to a visitor (SVC-001 to SVC-004),
/// and what the service is not: an adviser, a promise of profit, or a part
/// of the exchange or of an AI provider (LEG-001, LEG-003).
#[derive(Template)]
#[template(path = "home.html")]
struct Home<'a> {
    /// The signed-in user: every page shows their address, and how many of
    /// their notifications are unread (NTF-001).
    account: Option<Account<'a>>,
    /// Shown as they are configured: they are the same for every account.
    /// With them, how many running agents the service carries (PRF-005).
    limits: &'a LimitSettings,
    /// Live mode is open to whoever reads the page (LEG-006). While it is
    /// not, the page says that agents trade on paper only.
    live_open: bool,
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
        .merge(legal::routes())
        .merge(models::routes())
        .merge(notifications::routes())
        .merge(prompts::routes())
        .merge(risk::routes())
        // Next to the pages: only what a page answers is told apart from
        // what the script was given last.
        .layer(middleware::from_fn(unchanged))
        // The layer added last is the outer one: a request that is refused
        // is correlated and logged like any other, and its answer tells the
        // browser what every answer does.
        .layer(middleware::from_fn(refuse_cross_site))
        .layer(middleware::from_fn(secure))
        .layer(middleware::from_fn_with_state(state.clone(), correlate))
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

/// A time as a page tells it: to the minute, in UTC. `static/app.js`
/// rewrites it in the time zone of the browser (UI-003).
fn minute(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M UTC").to_string()
}

/// A time to the second, in UTC, with its day: a time of day alone could
/// not be told in another time zone.
fn second(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

/// Answers the script that asks for a page again with nothing, where the
/// page has not changed since (UI-002).
///
/// `static/app.js` asks for the open page every few seconds, and sends the
/// tag of what it was given last. Only the script sends one: no cache keeps
/// a page. The page is still read and rendered, so what is saved is what
/// would be sent, and a page that has changed is sent whole.
async fn unchanged(request: Request, next: Next) -> Response {
    let asked = match *request.method() {
        Method::GET => request.headers().get(header::IF_NONE_MATCH).cloned(),
        _ => None,
    };
    let response = next.run(request).await;
    let Some(asked) = asked else {
        return response;
    };
    // A page, and nothing else: an export is sent as it is read.
    let content_type = response.headers().get(header::CONTENT_TYPE);
    let is_page = response.status() == StatusCode::OK
        && content_type.is_some_and(|kind| kind.as_bytes().starts_with(b"text/html"));
    if !is_page {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let body = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(body) => body,
        Err(error) => {
            tracing::error!(%error, "reading a page to tell whether it changed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let tag = tag_of(&body);
    parts.headers.insert(header::ETAG, tag.clone());
    if asked == tag {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_TYPE);
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }
    Response::from_parts(parts, Body::from(body))
}

/// What tells one state of a page from another: a part of the digest of
/// what it holds, as an entity tag writes it.
fn tag_of(body: &[u8]) -> HeaderValue {
    let digest = Sha256::digest(body);
    let hex: String = digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    // Hexadecimal digits between quotes are always a header value.
    HeaderValue::from_str(&format!("\"{hex}\""))
        .unwrap_or_else(|_| HeaderValue::from_static("\"\""))
}

/// Gives every request a correlation identifier. Whatever is logged while
/// the request is served carries it (LOG-003).
///
/// The path is logged without its query string, which can hold a token
/// (LOG-004). [`CurrentUser`] records the signed-in `user` on this span.
///
/// It also takes the time of every answer. What a page took is counted for
/// service health, and one that took longer than [`ANSWER_WITHIN`] is
/// logged as a warning, which names the page (PRF-004).
async fn correlate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let id = logging::correlation_id();
    let span = tracing::info_span!(
        "request",
        correlation_id = %id,
        method = %request.method(),
        path = request.uri().path(),
        user = tracing::field::Empty,
    );
    let page = is_page(request.uri().path());
    let started = Instant::now();
    let serve = async {
        let mut response = next.run(request).await;
        let took = started.elapsed();
        let elapsed_ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        let status = response.status().as_u16();
        tracing::debug!(status, elapsed_ms, "request served");
        if page {
            state.performance.page_answered(took);
            if took > ANSWER_WITHIN {
                // LOG-005.
                tracing::warn!(status, elapsed_ms, "request served slowly");
            }
        }
        if let Ok(id) = HeaderValue::from_str(&id.to_string()) {
            response.headers_mut().insert(CORRELATION_ID, id);
        }
        response
    };
    serve.instrument(span).await
}

/// Whether what `path` answers is a page, or a form of one: what a user
/// waits for (PRF-004). The files that are compiled in are not, and nor is
/// the check that a monitor asks for.
fn is_page(path: &str) -> bool {
    path != "/health" && !path.starts_with("/static/")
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

/// The header in which the proxy tells how a request reached it.
const FORWARDED_PROTO: &str = "x-forwarded-proto";

/// What a page may load and do (SEC-005): the files of the service itself,
/// and nothing else.
///
/// A page holds no script and no style of its own: both are files under
/// `/static`. So a script that a text brought into a page would not run,
/// whatever the escaping of the templates had let through.
///
/// - `default-src 'none'`: nothing that is not named below is loaded.
/// - `script-src`, `style-src`, `img-src`: from the service itself.
/// - `connect-src 'self'`: `static/app.js` asks for the open page again.
/// - `form-action 'self'`: a form is sent to the service and nowhere else.
/// - `base-uri 'none'`: nothing moves what the addresses of a page start
///   from.
/// - `frame-ancestors 'none'`: no page of another site shows one of these
///   inside it, to have its user click on what they do not see.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; \
     frame-ancestors 'none'";

/// What every answer tells the browser (SEC-001, SEC-005).
///
/// - `Strict-Transport-Security`: for a year, the browser reaches this host
///   over HTTPS only, whatever address its user types or follows. A browser
///   heeds it only where it came over HTTPS, so it does no harm where an
///   operator tries the service out on its own host.
/// - `X-Content-Type-Options`: a file is what the service says it is.
/// - `X-Frame-Options`: what `frame-ancestors` says, for a browser that
///   does not know it.
/// - `Referrer-Policy`: no other site learns the address of a page. Not
///   `no-referrer`: with it a browser sends `Origin: null` with the
///   service's own forms, and [`is_cross_site`] would refuse them where the
///   browser does not say `Sec-Fetch-Site`.
const TOLD_TO_THE_BROWSER: [(HeaderName, &str); 5] = [
    (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
    (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "same-origin"),
];

/// What a person reads whose form reached the proxy over plain HTTP.
const NOT_OVER_HTTPS: &str =
    "This service is reached over HTTPS only. Open it at an address that starts with https://";

/// Serves nothing that reached the proxy over plain HTTP (SEC-001), and
/// tells the browser with every answer what protects a page (SEC-005).
async fn secure(request: Request, next: Next) -> Response {
    let mut response = match not_over_https(&request) {
        Some(refusal) => refusal,
        None => next.run(request).await,
    };
    let headers = response.headers_mut();
    for (name, value) in TOLD_TO_THE_BROWSER {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// The answer to a request that the proxy says it took over plain HTTP: the
/// same address over HTTPS for what reads a page, and a refusal for a form,
/// which is not asked for again. `None` for every other request.
///
/// The proxy is expected to lead plain HTTP to HTTPS itself. This holds
/// where it passes such a request on instead. A request that says nothing
/// was made on the host itself, where the service listens.
fn not_over_https(request: &Request) -> Option<Response> {
    let headers = request.headers();
    // The last word is the proxy's: what stands before it is the client's.
    let scheme = headers.get_all(FORWARDED_PROTO).iter().next_back()?;
    let scheme = scheme.to_str().ok()?.rsplit(',').next()?.trim();
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    tracing::warn!("request over plain HTTP refused");
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    let address = request
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str());
    let location = host
        .filter(|_| reads)
        .and_then(|host| HeaderValue::from_str(&format!("https://{host}{address}")).ok());
    Some(match location {
        Some(location) => (
            StatusCode::PERMANENT_REDIRECT,
            [(header::LOCATION, location)],
        )
            .into_response(),
        None => (StatusCode::BAD_REQUEST, NOT_OVER_HTTPS).into_response(),
    })
}

async fn home(
    State(state): State<AppState>,
    current: Option<CurrentUser>,
) -> Result<Html<String>, StatusCode> {
    let user = current.as_ref().map(|current| &current.user);
    let page = Home {
        account: current.as_ref().map(CurrentUser::account),
        limits: &state.settings.limits,
        live_open: crate::agents::live_is_open_to(&state.settings, user),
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
    use chrono::TimeZone;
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
            .replace("running_agents_per_user = 5", "running_agents_per_user = 3")
            .replace("running_agents = 250", "running_agents = 40");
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
            // PRF-005
            "The service carries 40 running agents over all accounts",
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
        // LEG-004: the two documents are a link away from the form, which
        // is not sent without the box that accepts them.
        let accept = "<label class=\"check\"><input type=\"checkbox\" name=\"accept\" \
                      value=\"yes\" required> <span>I accept the <a href=\"/terms\">Terms of \
                      service</a> and have read the <a href=\"/privacy\">Privacy \
                      notice</a>.</span></label>";
        assert!(body.contains(accept), "{body}");
        let (box_at, button_at) = (
            body.find(accept).unwrap(),
            body.find("<button type=\"submit\">Create account</button>")
                .unwrap(),
        );
        assert!(box_at < button_at, "{body}");
        // No other form asks for it.
        for path in ["/sign-in", "/reset-password"] {
            let (_, _, body) = get(path).await;
            assert!(!body.contains("name=\"accept\""), "{path}: {body}");
        }
    }

    /// The pages that a visitor is served: the home page, the three forms
    /// of an account, and the three documents (LEG-004).
    const VISITOR_PAGES: [&str; 7] = [
        "/",
        "/sign-in",
        "/sign-up",
        "/reset-password",
        "/terms",
        "/privacy",
        "/risk-disclosure",
    ];

    /// LEG-001: the service gives no financial advice, guarantees no profit,
    /// and a user can lose all the capital allocated to an agent.
    const NO_ADVICE: &str = "Ecnanib gives no financial advice and guarantees no profit. You can \
                             lose all the capital that you allocate to an agent.";

    /// LEG-003: the service is independent of the exchange and of every AI
    /// provider.
    const INDEPENDENT: &str = "Ecnanib is independent: it is not affiliated with, and not \
                               endorsed by, Binance or any AI provider.";

    /// LEG-001, LEG-003, LEG-004: every page says below it what the service
    /// is not, and where its three documents are. A visitor reads it before
    /// there is an account, and a signed-in user on every screen: the two
    /// sentences are in `templates/base.html`, which every page is written
    /// from.
    #[tokio::test]
    async fn every_page_states_what_the_service_is_not() {
        let stated = format!("<p class=\"stated\">{NO_ADVICE} {INDEPENDENT}</p>");
        let documents = [
            r#"<a href="/terms">Terms of service</a>"#,
            r#"<a href="/privacy">Privacy notice</a>"#,
            r#"<a href="/risk-disclosure">Risk disclosure</a>"#,
        ];
        for path in VISITOR_PAGES {
            let (status, _, page) = get(path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            let foot = &page[page.find(r#"<footer class="foot">"#).unwrap()..];
            assert_eq!(foot.matches(&stated).count(), 1, "{path}: {foot}");
            assert!(foot.contains(r#"<nav aria-label="Legal">"#), "{foot}");
            for document in documents {
                assert!(foot.contains(document), "{path}: {document}: {foot}");
            }
            // A visitor is told nothing that changes, and no time.
            for part in [r#"id="zone""#, r#"id="live""#, r#"id="stalled""#] {
                assert!(!foot.contains(part), "{path}: {part}");
            }
        }

        // The base of every page holds the two sentences once, outside of
        // anything that depends on who reads the page.
        let base = include_str!("../templates/base.html");
        let foot = &base[base.find(r#"<footer class="foot">"#).unwrap()..];
        let for_everybody = &foot[foot.find("{% endif %}").unwrap()..];
        assert!(for_everybody.contains(&stated), "{base}");
        // That `endif` is the last thing of the template that decides.
        assert_eq!(for_everybody.matches("{%").count(), 1, "{for_everybody}");
        assert_eq!(base.matches("gives no financial advice").count(), 1);

        // A signed-in user reads them below the lines of the times.
        let settings = testutil::settings();
        let home = Home {
            account: Some(testutil::account("ada@example.com")),
            limits: &settings.limits,
            live_open: true,
        };
        let page = home.render().unwrap();
        let foot = &page[page.find(r#"<footer class="foot">"#).unwrap()..];
        let (zone, said) = (
            foot.find(r#"<span id="zone">"#).unwrap(),
            foot.find(&stated).unwrap(),
        );
        assert!(zone < said, "{foot}");

        // The styles write them in a color that is measured (USE-002).
        let styles = include_str!("../static/app.css");
        let quiet = rule(styles, ".foot .stated");
        assert!(quiet.contains("  color: var(--muted);"), "{quiet}");
    }

    /// LEG-001, LEG-003: the home page says the same to a visitor among
    /// what the service is, with the way to the risk disclosure, and names
    /// whom the service is independent of. LEG-006: while Live mode is
    /// closed it says that agents trade on paper.
    #[tokio::test]
    async fn the_home_page_states_what_the_service_is_not() {
        let (_, _, page) = get("/").await;
        let main = &page[page.find("<main>").unwrap()..page.find("</main>").unwrap()];
        for statement in [
            "<li><strong>No advice, no promise.</strong> Ecnanib gives no financial advice and \
             guarantees no profit. You can lose all the capital that you allocate to an agent. \
             <a href=\"/risk-disclosure\">Read the risk disclosure</a></li>",
            "<li><strong>Independent.</strong> Ecnanib is not affiliated with, and not endorsed \
             by, Binance or any AI provider: Anthropic (Claude), Google (Gemini), OpenAI (GPT) \
             and xAI (Grok).</li>",
        ] {
            assert!(main.contains(statement), "`{statement}` is not in:\n{main}");
        }
        // The tests run a service whose operator has opened Live mode.
        const ON_PAPER: &str = "<li><strong>On paper for now.</strong> Live mode is not open yet. \
                                Until it is, agents trade on paper only.</li>";
        assert!(!main.contains(ON_PAPER), "{main}");

        let closed =
            testutil::config_text().replace("live_mode_open = true", "live_mode_open = false");
        let state = AppState {
            settings: Arc::new(Settings::parse(&closed).unwrap()),
            ..testutil::state()
        };
        let (status, _, page) = get_from(state, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains(ON_PAPER), "{page}");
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

    /// SEC-001, SEC-005: every answer tells the browser to come over HTTPS
    /// only, and what a page may load and do: a page, a file, an address
    /// that there is nothing at, the way to the sign-in page, a refusal.
    #[tokio::test]
    async fn every_answer_tells_the_browser_what_protects_a_page() {
        let read = |path: &str| Request::get(path).body(Body::empty()).unwrap();
        let from_elsewhere = Request::post("/sign-out")
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap();
        let over_plain_http = Request::get("/")
            .header(FORWARDED_PROTO, "http")
            .header(header::HOST, "ecnanib.example")
            .body(Body::empty())
            .unwrap();
        for (request, answered) in [
            (read("/"), StatusCode::OK),
            (read("/sign-in"), StatusCode::OK),
            (read("/static/app.js"), StatusCode::OK),
            (read("/static/missing.css"), StatusCode::NOT_FOUND),
            (read("/nowhere"), StatusCode::NOT_FOUND),
            (read("/settings"), StatusCode::SEE_OTHER),
            (from_elsewhere, StatusCode::FORBIDDEN),
            (over_plain_http, StatusCode::PERMANENT_REDIRECT),
        ] {
            let path = request.uri().path().to_owned();
            let (status, headers, _) = testutil::send(testutil::state(), request).await;
            assert_eq!(status, answered, "{path}");
            for (name, value) in [
                ("strict-transport-security", "max-age=31536000"),
                ("content-security-policy", CONTENT_SECURITY_POLICY),
                ("x-content-type-options", "nosniff"),
                ("x-frame-options", "DENY"),
                ("referrer-policy", "same-origin"),
            ] {
                let told = headers.get_all(name).iter().collect::<Vec<_>>();
                assert_eq!(told, [value], "{path}: {name}");
            }
        }
    }

    /// SEC-005: a page loads and runs what the service serves itself, and
    /// nothing that is written into it. So no template holds a script, a
    /// style or a handler of its own, and none writes a text as markup.
    #[test]
    fn a_page_runs_nothing_that_is_written_into_it() {
        let policy: Vec<(&str, Vec<&str>)> = CONTENT_SECURITY_POLICY
            .split(';')
            .map(|directive| {
                let mut words = directive.split_whitespace();
                (words.next().unwrap(), words.collect())
            })
            .collect();
        let sources = |name: &str| {
            let found = policy.iter().find(|(directive, _)| *directive == name);
            found
                .unwrap_or_else(|| panic!("no `{name}` in {policy:?}"))
                .1
                .clone()
        };
        assert_eq!(sources("default-src"), ["'none'"]);
        for directive in [
            "script-src",
            "style-src",
            "img-src",
            "connect-src",
            "form-action",
        ] {
            assert_eq!(sources(directive), ["'self'"], "{directive}");
        }
        assert_eq!(sources("base-uri"), ["'none'"]);
        assert_eq!(sources("frame-ancestors"), ["'none'"]);
        // Nothing is named twice, and nothing lets in what a page holds
        // itself or what another host serves.
        assert_eq!(policy.len(), 8, "{policy:?}");
        for word in [
            "unsafe-inline",
            "unsafe-eval",
            "unsafe-hashes",
            "*",
            "data:",
            "http",
        ] {
            assert!(!CONTENT_SECURITY_POLICY.contains(word), "{word}");
        }

        // What the policy would refuse is in no template to begin with.
        let handler = regex::Regex::new(r#"(?i)[\s"']on[a-z]+\s*="#).unwrap();
        let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
        let mut scripts = 0;
        for file in std::fs::read_dir(templates).unwrap() {
            let path = file.unwrap().path();
            let template = std::fs::read_to_string(&path).unwrap();
            let name = path.display();
            for part in [
                "style=",
                "<style",
                "javascript:",
                "srcdoc=",
                "<iframe",
                "<object",
            ] {
                assert!(!template.contains(part), "{name}: {part}");
            }
            assert!(!handler.is_match(&template), "{name}: a handler");
            // A text is escaped where it is written (askama), and nothing
            // switches that off.
            for part in ["|safe", "| safe", "escape =", "escape=", "{% autoescape"] {
                assert!(!template.contains(part), "{name}: {part}");
            }
            // No address of another host: a page asks no other for anything.
            for part in ["http://", "https://", "src=\"//", "href=\"//"] {
                assert!(!template.contains(part), "{name}: {part}");
            }
            scripts += template.matches("<script").count();
        }
        // The one script, in the page that every other is written from.
        assert_eq!(scripts, 1);
        let base = include_str!("../templates/base.html");
        assert!(base.contains(r#"<script src="/static/app.js" defer></script>"#));
    }

    /// SEC-001: what reached the proxy over plain HTTP is not served. A
    /// page is asked for again over HTTPS, and a form is refused: what it
    /// held has been sent in the clear already.
    #[tokio::test]
    async fn a_request_over_plain_http_is_not_served() {
        let asked = |method: Method, address: &str, scheme: &[&str], host: Option<&str>| {
            let mut request = Request::builder().method(method).uri(address);
            for scheme in scheme {
                request = request.header(FORWARDED_PROTO, *scheme);
            }
            if let Some(host) = host {
                request = request.header(header::HOST, host);
            }
            let request = request
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap();
            testutil::send(testutil::state(), request)
        };
        let here = Some("ecnanib.example");

        for (address, scheme) in [
            ("/", vec!["http"]),
            ("/sign-in", vec!["HTTP"]),
            ("/static/app.css", vec![" http "]),
            ("/prompts/futures/15m/strategist?version=1", vec!["http"]),
            // The last word is the proxy's.
            ("/", vec!["https, http"]),
            ("/", vec!["https", "http"]),
        ] {
            for method in [Method::GET, Method::HEAD] {
                let (status, headers, body) = asked(method, address, &scheme, here).await;
                assert_eq!(status, StatusCode::PERMANENT_REDIRECT, "{address}");
                let location = format!("https://ecnanib.example{address}");
                assert_eq!(headers[header::LOCATION], location.as_str());
                assert_eq!(body, "");
                assert!(!headers.contains_key(header::SET_COOKIE));
            }
        }
        // A form is not asked for again, and nothing is done with it.
        for method in [Method::POST, Method::PUT, Method::DELETE] {
            let (status, headers, body) = asked(method, "/sign-out", &["http"], here).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body, NOT_OVER_HTTPS);
            assert!(!headers.contains_key(header::LOCATION));
            assert!(!headers.contains_key(header::SET_COOKIE));
        }
        // Without a host there is nowhere to lead.
        let (status, _, body) = asked(Method::GET, "/", &["http"], None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, NOT_OVER_HTTPS);

        // Over HTTPS, and on the host itself, where no proxy says anything.
        for scheme in [
            vec!["https"],
            vec!["http, https"],
            vec!["http", "https"],
            vec![],
        ] {
            let (status, _, _) = asked(Method::GET, "/", &scheme, here).await;
            assert_eq!(status, StatusCode::OK, "{scheme:?}");
            let (status, headers, _) = asked(Method::POST, "/sign-out", &scheme, here).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{scheme:?}");
            assert_eq!(headers[header::LOCATION], "/");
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

    /// UI-001, UI-002, UI-003: what a page does in the browser is one file
    /// of the service's own. Every page loads it, and holds no script
    /// itself.
    #[tokio::test]
    async fn every_page_loads_the_one_script() {
        let (status, content_type, script) = get("/static/app.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.contains("javascript"), "{content_type}");
        // It writes text and elements that the server rendered, never
        // markup from text.
        for part in ["innerHTML", "outerHTML =", "insertAdjacentHTML", "eval("] {
            assert!(!script.contains(part), "{part}");
        }

        for path in VISITOR_PAGES {
            let (status, _, page) = get(path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert_eq!(
                page.matches(r#"<script src="/static/app.js" defer></script>"#)
                    .count(),
                1,
                "{path}: {page}"
            );
            assert_eq!(page.matches("<script").count(), 1, "{path}: {page}");
            // UI-001: the product name, and a page that fits a phone.
            assert!(
                page.contains(r#"<a class="brand" href="/">Ecnanib</a>"#),
                "{path}: {page}"
            );
            assert!(page.contains("Ecnanib</title>"), "{path}: {page}");
            assert!(
                page.contains(
                    r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#
                ),
                "{path}: {page}"
            );
            // A visitor has no setting: times are told in their time zone,
            // and the page follows the device (THM-002).
            assert!(page.contains(r#"<html lang="en">"#), "{path}: {page}");
            assert!(
                page.contains(r#"<meta name="color-scheme" content="light dark">"#),
                "{path}: {page}"
            );
        }
    }

    /// THM-003: a page is written in the theme that its user chose, so the
    /// browser draws it in that theme from the start and never in the other:
    /// no script sets it. The `color-scheme` of the page tells the browser
    /// before the styles are there. THM-002: of System a page says nothing,
    /// and follows the device.
    #[test]
    fn a_page_is_written_in_the_theme_of_its_user() {
        let settings = testutil::settings();
        let written = |theme: Option<&'static str>, utc: bool| {
            let account = Account {
                theme,
                utc,
                ..testutil::account("ada@example.com")
            };
            let page = Home {
                account: Some(account),
                limits: &settings.limits,
                live_open: true,
            };
            page.render().unwrap()
        };

        for (theme, html, scheme) in [
            (None, r#"<html lang="en">"#, "light dark"),
            (
                Some("dark"),
                r#"<html lang="en" data-theme="dark">"#,
                "dark",
            ),
            (
                Some("light"),
                r#"<html lang="en" data-theme="light">"#,
                "light",
            ),
        ] {
            let page = written(theme, false);
            assert!(page.contains(html), "{theme:?}: {page}");
            let meta = format!(r#"<meta name="color-scheme" content="{scheme}">"#);
            assert!(page.contains(&meta), "{theme:?}: {page}");
            assert_eq!(page.matches(r#"name="color-scheme""#).count(), 1, "{page}");
            // Before the styles, which are read in the scheme.
            let told = page.find(&meta).unwrap();
            assert!(
                told < page.find("<link rel=\"stylesheet\"").unwrap(),
                "{page}"
            );
        }
        // Beside how the times of the account are shown (UI-003).
        let page = written(Some("dark"), true);
        assert!(
            page.contains(r#"<html lang="en" data-theme="dark" data-times="utc">"#),
            "{page}"
        );
    }

    /// ANI-005: a page is written with the choice of its user to have
    /// nothing animated, and the styles then move nothing: no script is
    /// needed for it. Of System a page says nothing, and follows the device.
    #[test]
    fn a_page_is_written_with_the_motion_of_its_user() {
        let settings = testutil::settings();
        let written = |account: Account<'_>| {
            let page = Home {
                account: Some(account),
                limits: &settings.limits,
                live_open: true,
            };
            page.render().unwrap()
        };
        let ada = testutil::account("ada@example.com");
        let page = written(ada);
        assert!(page.contains(r#"<html lang="en">"#), "{page}");
        assert!(!page.contains("data-motion"), "{page}");
        let page = written(Account { still: true, ..ada });
        assert!(
            page.contains(r#"<html lang="en" data-motion="off">"#),
            "{page}"
        );
        // Beside the theme, and how the times of the account are shown.
        let all = Account {
            theme: Some("dark"),
            still: true,
            utc: true,
            ..ada
        };
        let page = written(all);
        assert!(
            page.contains(
                r#"<html lang="en" data-theme="dark" data-motion="off" data-times="utc">"#
            ),
            "{page}"
        );
    }

    /// The styles above the section that holds every movement, and that
    /// section.
    fn still_and_moving(styles: &str) -> (&str, &str) {
        const SECTION: &str =
            "\n/* Motion (ANI-001 to ANI-006). Everything that moves is in this section.\n";
        assert_eq!(styles.matches(SECTION).count(), 1);
        let (still, moving) = styles.split_once(SECTION).unwrap();
        // What the section says of itself is no rule.
        let (_, moving) = moving.split_once("*/\n").unwrap();
        (still, moving)
    }

    /// The properties that the declarations of `styles` set, each with what
    /// it is set to.
    fn declarations(styles: &str) -> impl Iterator<Item = (&str, &str)> {
        styles.lines().filter_map(|line| {
            let (property, value) = line.trim().split_once(": ")?;
            let declared = line.starts_with(' ') && !property.contains(' ');
            Some((property, value.strip_suffix(';')?)).filter(|_| declared)
        })
    }

    /// ANI-005: the interface honors the device's reduced-motion preference
    /// and the setting that turns animations off, because whatever moves is
    /// in one section of the styles, which applies under neither. ANI-004:
    /// what shows a change there lasts 400 ms at most, and nothing keeps a
    /// click from a page. ANI-006: only what a browser draws without laying
    /// the page out again is animated. Whoever adds a movement adds it there.
    #[test]
    fn whatever_moves_is_in_one_section_that_a_page_can_turn_off() {
        let styles = include_str!("../static/app.css");
        let (still, moving) = still_and_moving(styles);
        let moves = |property: &str| {
            property.starts_with("animation") || property.starts_with("transition")
        };

        // Above the section nothing moves.
        assert!(!still.contains("@keyframes"), "{still}");
        assert!(!still.contains("@media (prefers-reduced-motion"), "{still}");
        for (property, value) in declarations(still) {
            assert!(!moves(property), "{property}: {value}");
        }
        assert!(declarations(still).count() > 100, "the styles are read");

        // The section is one block, to the end of the styles: for a device
        // that asks for no less motion.
        const DEVICE: &str = "@media (prefers-reduced-motion: no-preference) {\n";
        assert!(moving.starts_with(DEVICE), "{moving}");
        assert!(moving.ends_with("\n}\n"), "{moving}");
        let closed_before_the_end = moving.lines().filter(|line| line.starts_with('}')).count();
        assert_eq!(closed_before_the_end, 1, "{moving}");
        assert_eq!(styles.matches("@media (prefers-reduced-motion").count(), 1);
        // Within it, one rule holds everything that moves: for a page whose
        // user has not turned animations off. The frames follow it.
        const PAGE: &str = "  :root:not([data-motion=\"off\"]) {\n";
        let rules = moving.strip_prefix(DEVICE).unwrap();
        assert!(rules.starts_with(PAGE), "{rules}");
        let (page, frames) = rules.split_once("\n  }\n").unwrap();
        let animated = declarations(page).filter(|(property, _)| moves(property));
        assert!(animated.count() >= 8, "{page}");
        for (property, value) in declarations(frames) {
            assert!(!moves(property), "{property}: {value}");
        }
        assert!(!frames.contains("\n  :root"), "{frames}");

        // ANI-004: a length of time is one of the three of the section,
        // none above 400 ms. Only what shows work that goes on is given
        // another, and repeats for as long as the work does.
        let length = regex::Regex::new(r"(?:^|[ (,])(\d*\.?\d+)(ms|s)\b").unwrap();
        let mut lengths = 0;
        for (property, value) in declarations(page) {
            let named = ["--quick", "--move", "--slow"].contains(&property);
            if !named && !moves(property) {
                assert!(!length.is_match(value), "{property}: {value}");
                continue;
            }
            for found in length.captures_iter(value) {
                let milliseconds = match &found[2] {
                    "ms" => found[1].parse::<f64>().unwrap(),
                    _ => found[1].parse::<f64>().unwrap() * 1000.0,
                };
                assert!(
                    (named && milliseconds <= 400.0) || value.ends_with(" infinite"),
                    "{property}: {value}"
                );
                lengths += 1;
            }
            // A movement that ends takes one of the three.
            if moves(property) && value != "none" && !value.ends_with(" infinite") {
                let timed = ["var(--quick)", "var(--move)", "var(--slow)"];
                assert!(
                    timed.iter().any(|length| value.contains(length)),
                    "{property}: {value}"
                );
            }
        }
        assert!(lengths >= 6, "{page}");

        // ANI-006: a frame changes how clear a thing is and where it is
        // drawn, and nothing that lays the page out again.
        assert!(frames.matches("@keyframes ").count() >= 5, "{frames}");
        for (property, value) in declarations(frames) {
            assert!(
                ["opacity", "transform"].contains(&property),
                "{property}: {value}"
            );
        }

        // ANI-004: nothing keeps a click or a key from a page.
        for part in ["pointer-events", "user-select: none", "inert"] {
            assert!(!styles.contains(part), "{part}");
        }
    }

    /// ANI-001, ANI-003: the script names what changed and that a page is on
    /// its way, and the styles show it. It moves nothing itself, so that
    /// motion is off wherever the styles say so (ANI-005), and nothing of it
    /// runs for every frame (ANI-006).
    #[test]
    fn the_script_names_what_changed_and_the_styles_show_it() {
        let script = include_str!("../static/app.js");
        for part in [
            ".style",
            ".animate(",
            "requestAnimationFrame",
            "setInterval",
            "startViewTransition",
            "preventDefault",
        ] {
            assert!(!script.contains(part), "{part}");
        }
        let styles = include_str!("../static/app.css");
        let (still, moving) = still_and_moving(styles);
        for (named, shown) in [
            ("dataset.arrived", "[data-arrived]"),
            ("dataset.changed", "[data-changed]"),
        ] {
            assert!(script.contains(named), "{named}");
            assert!(moving.contains(shown), "{shown}");
            // Without motion a mark shows nothing: the page says the change.
            assert!(!still.contains(shown), "{shown}");
        }
        // A page on its way is told with motion off as well, by a line that
        // is still.
        assert!(script.contains("dataset.loading"), "{script}");
        assert!(still.contains(":root[data-loading]::before {"), "{still}");
        assert!(moving.contains("&[data-loading]::before {"), "{moving}");
        // So is a role at work (ANI-002), by its card.
        assert!(still.contains(".seat[data-state=\"running\"] {"), "{still}");
        assert!(
            moving.contains(".seat[data-state=\"running\"]::before {"),
            "{moving}"
        );
    }

    /// The Light and the Dark color of the pair that `styles` names `name`.
    fn pair(styles: &str, name: &str) -> (u32, u32) {
        let declared = format!("\n  --{name}: light-dark(#");
        let (_, rest) = styles
            .split_once(&declared)
            .unwrap_or_else(|| panic!("--{name} is no pair of colors"));
        let (light, rest) = rest.split_once(", #").unwrap();
        let (dark, _) = rest.split_once(");").unwrap();
        let color = |hex: &str| {
            assert_eq!(hex.len(), 6, "--{name}: {hex}");
            u32::from_str_radix(hex, 16).unwrap()
        };
        (color(light), color(dark))
    }

    /// How light a color is, as WCAG 2.1 measures it.
    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((color >> shift) & 0xff) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    /// The contrast of two colors, as WCAG 2.1 measures it: from 1 to 21.
    fn contrast(one: u32, other: u32) -> f64 {
        let (one, other) = (luminance(one), luminance(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    /// THM-004: every screen is usable in Dark and in Light, because the
    /// styles hold no color of one theme alone. A color is one of the
    /// system, which the browser has in both, or a pair in `light-dark()`.
    /// So the color scheme of the page is all that a theme sets. Whoever
    /// adds a color, for a chart or an animation as well, adds it as a pair.
    #[test]
    fn every_color_of_the_styles_is_one_of_both_themes() {
        let styles = include_str!("../static/app.css");
        // What a theme sets: System follows the device (THM-002), and the
        // theme that a page is written in overrides it (THM-001).
        for rule in [
            ":root {\n  color-scheme: light dark;\n",
            ":root[data-theme=\"dark\"] {\n  color-scheme: dark;\n}",
            ":root[data-theme=\"light\"] {\n  color-scheme: light;\n}",
        ] {
            assert!(styles.contains(rule), "{rule}");
        }
        assert_eq!(styles.matches("color-scheme:").count(), 3, "{styles}");

        // A color that is written out, by its digits, by a function or by
        // its name.
        let written_out = [
            r"#[0-9a-fA-F]{3,8}\b",
            r"\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(",
            r"\b(?:white|black|gr[ae]y|silver|red|green|blue|yellow|orange|purple)\b",
        ];
        let written_out = regex::Regex::new(&written_out.join("|")).unwrap();
        let mut pairs = 0;
        for line in styles.lines() {
            // What a property is set to. A selector may hold a `#` too.
            let Some((_, value)) = line.split_once(": ") else {
                continue;
            };
            if !line.starts_with(' ') || !value.ends_with(';') {
                continue;
            }
            if written_out.is_match(value) {
                assert!(value.starts_with("light-dark("), "{line}");
                pairs += 1;
            }
        }
        assert_eq!(pairs, 6, "the pairs that `pair` reads");

        // Nothing else colors a page: no template brings a style of its
        // own, and the script sets none.
        let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
        let mut read = Vec::new();
        for file in std::fs::read_dir(templates).unwrap() {
            let path = file.unwrap().path();
            let template = std::fs::read_to_string(&path).unwrap();
            for part in ["style=", "<style", "color=\""] {
                assert!(!template.contains(part), "{}: {part}", path.display());
            }
            read.push(path);
        }
        // The one that every page is written from is among them.
        assert!(
            read.iter().any(|path| path.ends_with("base.html")),
            "{read:?}"
        );
        let script = include_str!("../static/app.js");
        assert!(!script.contains(".style"), "{script}");
    }

    /// `share` in a hundred of `color` in `page`, as the styles mix a tint:
    /// `color-mix(in srgb, color share%, page)`.
    fn mixed(color: u32, share: u32, page: u32) -> u32 {
        let channel = |shift: u32| {
            let of = |color: u32| (color >> shift) & 0xff;
            let mixed = of(color) * share + of(page) * (100 - share);
            ((mixed + 50) / 100) << shift
        };
        channel(16) | channel(8) | channel(0)
    }

    /// What the rule of `selector` declares, which the styles hold once.
    fn rule<'a>(styles: &'a str, selector: &str) -> &'a str {
        let opening = format!("\n{selector} {{\n");
        assert_eq!(styles.matches(&opening).count(), 1, "{selector}");
        let (_, rest) = styles.split_once(&opening).unwrap();
        rest.split_once("\n}").unwrap().0
    }

    /// The colors that text is written in, as the styles name them. Each is
    /// measured by `the_colors_are_read_in_both_themes` on what it is written
    /// on, and `text_takes_a_measured_color_and_is_never_dimmed` holds the
    /// styles to them.
    const WRITTEN_IN: [&str; 10] = [
        // The color that it would have anyway: one of the others.
        "inherit",
        "CanvasText",
        "var(--muted)",
        "var(--ok)",
        "var(--danger)",
        "var(--caution)",
        // On `CanvasText`, a button, and on `--ok`, the provider of a role
        // at work.
        "Canvas",
        // On `--danger`: Live, and a button that destroys.
        "var(--on-danger)",
        // The browser's own, which it draws on its own `Canvas` and `Field`.
        "LinkText",
        "FieldText",
    ];

    /// How much of a color a tinted box takes, in a hundred: a message, a
    /// warning, what stands in the way of an agent.
    const TINT: u32 = 12;

    /// THM-004, USE-002: what a page says is read in both themes, on whatever
    /// it is written on. WCAG 2.1 AA asks a contrast of 4.5 to 1 of text, and
    /// of 3 to 1 of the boundary of a control.
    ///
    /// Text is written on the page, or in a box that is tinted with one of
    /// the three colors. So each color of text is measured on all four, in
    /// Light and in Dark. The colors of the browser are not measured: a link
    /// and what a field holds are drawn in them on the browser's own ground.
    #[test]
    fn the_colors_are_read_in_both_themes() {
        const TEXT: f64 = 4.5;
        const BOUNDARY: f64 = 3.0;
        // `Canvas`, which a page is drawn on: white in Light, and in Dark
        // what Chrome, Firefox and Safari each take. `CanvasText` is black
        // on the one and white on the others.
        const LIGHT: u32 = 0xff_ff_ff;
        const DARK: [u32; 3] = [0x12_12_12, 0x1c_1b_22, 0x1e_1e_1e];
        const BLACK: u32 = 0x00_00_00;
        const WHITE: u32 = 0xff_ff_ff;

        // The measure itself, by what WCAG 2.1 says of black and white.
        assert!((contrast(BLACK, LIGHT) - 21.0).abs() < 1e-9);
        assert!((contrast(LIGHT, LIGHT) - 1.0).abs() < 1e-9);
        assert!(contrast(0x77_77_77, LIGHT) < TEXT);
        assert!(contrast(0x76_76_76, LIGHT) >= TEXT);
        // And the mixing, by a half and by the two ends.
        assert_eq!(mixed(BLACK, 50, WHITE), 0x80_80_80);
        assert_eq!(mixed(0xb3_26_1e, 100, WHITE), 0xb3_26_1e);
        assert_eq!(mixed(0xb3_26_1e, 0, WHITE), WHITE);

        let styles = include_str!("../static/app.css");
        let mut themes = vec![("Light".to_owned(), LIGHT, BLACK, false)];
        for page in DARK {
            themes.push((format!("Dark on #{page:06x}"), page, WHITE, true));
        }

        let mut measured = 0;
        for (theme, page, text, in_dark) in themes {
            // The color of a pair in this theme.
            let of = |name: &str| {
                let (light, dark) = pair(styles, name);
                if in_dark { dark } else { light }
            };
            let mut check = |what: &str, one: u32, other: u32, enough: f64| {
                let found = contrast(one, other);
                assert!(
                    found >= enough,
                    "{theme}: {what}, #{one:06x} on #{other:06x}: {found:.2}"
                );
                measured += 1;
            };
            // What text is written on.
            let mut grounds = vec![("the page".to_owned(), page)];
            for tint in ["ok", "danger", "caution"] {
                let ground = mixed(of(tint), TINT, page);
                grounds.push((format!("a box tinted with --{tint}"), ground));
            }
            for (on, ground) in grounds {
                check(&format!("the text of the page on {on}"), text, ground, TEXT);
                for name in ["muted", "ok", "danger", "caution"] {
                    check(&format!("--{name} on {on}"), of(name), ground, TEXT);
                }
            }
            // What is written on a color itself: a button, the provider of a
            // role at work, Live and a button that destroys.
            check("Canvas on CanvasText", page, text, TEXT);
            check("Canvas on --ok", page, of("ok"), TEXT);
            check(
                "--on-danger on --danger",
                of("on-danger"),
                of("danger"),
                TEXT,
            );
            // The boundary of a field, and the outline of where the keyboard
            // is, which is in the color of the text.
            check("--edge on the page", of("edge"), page, BOUNDARY);
            check("the outline of the focus", text, page, BOUNDARY);
        }
        // Four pages, each with twenty colors of text on a ground and five
        // more.
        assert_eq!(measured, 4 * (4 * 5 + 5));

        // The colors above are the ones that the styles write text in: the
        // other test holds them to that. Here: none of them is forgotten.
        for name in ["muted", "ok", "danger", "caution", "on-danger"] {
            assert!(WRITTEN_IN.contains(&format!("var(--{name})").as_str()));
        }
    }

    /// USE-002: text is written in a color that is measured, on a ground that
    /// is measured, and nothing makes it fainter than that.
    ///
    /// - Nothing is made less opaque. That would dim a link and a state with
    ///   the text around them, and twice where one such thing is in another.
    ///   What is to be quieter takes `--muted`.
    /// - A color of text is one of [`WRITTEN_IN`], and a tinted box takes
    ///   [`TINT`] in a hundred of a color: what the test above measures.
    /// - A field is outlined with `--edge`, and the place of the keyboard
    ///   with the color of the text. Nothing takes that outline away.
    ///
    /// Whoever adds a color of text, or a ground, adds it to that test.
    #[test]
    fn text_takes_a_measured_color_and_is_never_dimmed() {
        let styles = include_str!("../static/app.css");
        let (still, _) = still_and_moving(styles);

        // Above the section of what moves, nothing is less than opaque. In
        // it, a frame is, for the 400 ms at most that a movement lasts
        // (ANI-004).
        for (property, value) in declarations(still) {
            assert_ne!(property, "opacity", "{property}: {value}");
            assert_ne!(property, "filter", "{property}: {value}");
            assert!(!value.contains("opacity("), "{property}: {value}");
        }

        let mut written = 0;
        for (property, value) in declarations(styles) {
            if property == "color" {
                assert!(WRITTEN_IN.contains(&value), "{property}: {value}");
                written += 1;
            }
        }
        assert!(written >= 40, "the styles are read: {written}");
        // A link keeps the color of the browser wherever it is not given
        // that of the text around it.
        assert!(!styles.contains("VisitedText"), "{styles}");

        // What is mixed: the three tints, the line that parts two things,
        // and two shades that nothing is written on.
        let tints = ["ok", "danger", "caution"]
            .map(|name| format!("color-mix(in srgb, var(--{name}) {TINT}%, Canvas)"));
        let plain = [
            // `--line`.
            "color-mix(in srgb, CanvasText 30%, Canvas)",
            // The shadow of what is said over a page.
            "color-mix(in srgb, CanvasText 18%, transparent)",
            // The room of the candle that the pointer rests on.
            "color-mix(in srgb, CanvasText 8%, transparent)",
        ];
        let mix = regex::Regex::new(r"color-mix\((?:[^()]|\([^()]*\))*\)").unwrap();
        let mut tinted = 0;
        for found in mix.find_iter(styles) {
            let found = found.as_str();
            let known = tints.iter().any(|tint| tint == found);
            assert!(known || plain.contains(&found), "{found}");
            tinted += usize::from(known);
        }
        assert!(tinted >= 5, "{tinted}");
        assert_eq!(
            styles.matches("color-mix(").count(),
            mix.find_iter(styles).count()
        );

        // A field: its boundary is the one that is measured, and what a
        // field holds that cannot be changed is read like any other text.
        let field = rule(styles, "input,\nselect,\ntextarea");
        assert!(
            field.contains("  border: 1px solid var(--edge);"),
            "{field}"
        );
        let fixed = rule(styles, "input[readonly],\nselect:disabled");
        assert!(fixed.contains("  color: var(--muted);"), "{fixed}");
        // Where the keyboard is.
        let focus = rule(styles, ":focus-visible");
        assert!(
            focus.contains("  outline: 0.15rem solid CanvasText;"),
            "{focus}"
        );
        for (property, value) in declarations(styles) {
            if property == "outline" || property == "outline-color" {
                assert_eq!(value, "0.15rem solid CanvasText", "{property}: {value}");
            }
            assert_ne!(property, "outline-style", "{property}: {value}");
            assert_ne!(property, "outline-width", "{property}: {value}");
        }
    }

    /// USE-003: the interface is in English, and in no other language.
    ///
    /// - Every page says so to the browser: it is written from
    ///   `templates/base.html`, whose document is in `en`. No template opens
    ///   a document of its own, and none names another language.
    /// - The script writes a time in English whatever the language of the
    ///   browser is: its one formatter is pinned to `en`, and it asks the
    ///   browser for no language.
    /// - The service asks a request for no language either: there is one.
    ///
    /// No test tells whether a sentence is English. This one tells that the
    /// pages and the script are written in its letters, so that a text in
    /// another script does not go unnoticed.
    #[test]
    fn the_interface_is_in_english() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
        let (mut pages, mut parts) = (0, 0);
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let template = std::fs::read_to_string(&path).unwrap();
            if name == "base.html" {
                assert!(
                    template.starts_with("<!doctype html>\n<html lang=\"en\""),
                    "{template}"
                );
                assert_eq!(template.matches("lang=").count(), 1, "{template}");
            } else {
                for part in ["<html", "<!doctype", "<body", "lang="] {
                    assert!(!template.contains(part), "{name}: {part}");
                }
                if template.starts_with("{% extends \"base.html\" %}\n") {
                    pages += 1;
                } else {
                    // A part of a page: it extends nothing.
                    assert!(!template.contains("{% extends"), "{name}");
                    parts += 1;
                }
            }
            // The letters of English, the dot between two things, and the
            // dash where there is nothing to say.
            let other = |letter: &char| !letter.is_ascii() && !['·', '—'].contains(letter);
            let found: String = template.chars().filter(other).collect();
            assert_eq!(found, "", "{name}");
        }
        assert!(pages >= 29, "{pages}");
        // The three of the Experience pages, and the risk disclosure.
        assert_eq!(parts, 4, "the parts of a page");

        let script = include_str!("../static/app.js");
        assert!(script.is_ascii(), "the script");
        assert_eq!(script.matches("Intl.").count(), 1, "{script}");
        assert!(
            script.contains("new Intl.DateTimeFormat('en', {"),
            "{script}"
        );
        for part in ["toLocale", "navigator.language", ".lang"] {
            assert!(!script.contains(part), "{part}");
        }

        // A request is asked for no language, and an answer names none
        // beside the one that its page is written in.
        for (file, code) in testutil::sources() {
            let code = code.to_lowercase();
            for part in ["accept-language", "accept_language", "content_language"] {
                assert!(!code.contains(part), "{file}: {part}");
            }
        }
    }

    /// USE-001: the home page tells a visitor the way to a first agent, and
    /// leads to its first step. It leads a signed-in user to the Dashboard,
    /// which shows the steps that are left.
    #[test]
    fn the_home_page_leads_to_the_first_step() {
        let settings = testutil::settings();
        let written = |account: Option<Account<'_>>| {
            let page = Home {
                account,
                limits: &settings.limits,
                live_open: true,
            };
            page.render().unwrap()
        };
        const SIGN_UP: &str = r#"<a class="button" href="/sign-up">Create an account</a>"#;
        const DASHBOARD: &str = r#"<a class="button" href="/agents">Open the Dashboard</a>"#;

        let page = written(None);
        assert!(page.contains(SIGN_UP), "{page}");
        assert!(!page.contains(DASHBOARD), "{page}");
        // The three steps, in their order.
        let steps = [
            "<li><strong>Create an account.</strong>",
            "<li><strong>Store a key of an AI provider.</strong>",
            "<li><strong>Create an agent and start it.</strong>",
        ];
        let places: Vec<usize> = steps
            .iter()
            .map(|step| page.find(step).unwrap_or_else(|| panic!("{step}: {page}")))
            .collect();
        assert!(places.is_sorted(), "{places:?}");
        // The providers, as their list names them.
        let keys = "Your agents decide with your own key for Claude, Gemini, GPT or Grok. One is \
                    enough to begin.";
        assert!(page.contains(keys), "{page}");
        assert!(page.contains("sends no order to Binance"), "{page}");

        let page = written(Some(testutil::account("ada@example.com")));
        assert!(page.contains(DASHBOARD), "{page}");
        assert!(!page.contains(SIGN_UP), "{page}");
        assert!(page.contains(steps[1]), "{page}");
    }

    /// UI-003: every time that a page tells is written in UTC in one of
    /// three shapes. `static/app.js` reads exactly these and rewrites them
    /// in the time zone of the browser: a shape that it does not know stays
    /// in UTC. Whoever changes a shape here changes `TIME` there.
    #[test]
    fn a_time_is_written_in_a_shape_that_the_script_reads() {
        let at = Utc.with_ymd_and_hms(2026, 12, 22, 21, 24, 5).unwrap();
        assert_eq!(minute(at), "2026-12-22 21:24 UTC");
        assert_eq!(second(at), "2026-12-22 21:24:05 UTC");
        assert_eq!(crate::agents::midnight(at), "22 December 2026 at 21:24 UTC");
        // A day of one digit is written with one.
        let early = Utc.with_ymd_and_hms(2026, 12, 1, 8, 0, 0).unwrap();
        assert_eq!(
            crate::agents::midnight(early),
            "1 December 2026 at 08:00 UTC"
        );

        let script = include_str!("../static/app.js");
        for shape in [
            // `minute` and `second`.
            r"(\\d{4})-(\\d{2})-(\\d{2}) (\\d{2}):(\\d{2})(?::(\\d{2}))? UTC",
            // `agents::midnight`.
            r"(\\d{1,2}) (' + MONTHS.join('|') + ') (\\d{4}) at (\\d{2}):(\\d{2}) UTC",
        ] {
            assert!(script.contains(shape), "{shape}");
        }
        // What a model wrote and what a prompt holds is never rewritten.
        assert!(script.contains(".said, .lesson"), "{script}");
        assert!(script.contains("pre, code"), "{script}");
    }

    /// What `request` is answered: the status, the headers and the body.
    async fn answered(request: Request<Body>) -> (StatusCode, HeaderMap, String) {
        testutil::send(testutil::state(), request).await
    }

    fn asking(path: &str, tag: Option<&str>) -> Request<Body> {
        let request = Request::get(path);
        let request = match tag {
            Some(tag) => request.header(header::IF_NONE_MATCH, tag),
            None => request,
        };
        request.body(Body::empty()).unwrap()
    }

    /// UI-002: the script asks for the open page again every few seconds,
    /// with the tag of what it was given last. A page that has not changed
    /// is answered with nothing, and one that has is sent whole.
    #[tokio::test]
    async fn a_page_that_has_not_changed_is_answered_with_nothing() {
        // A browser that loads a page sends no tag, and is given none: no
        // cache keeps a page.
        let (status, headers, page) = answered(asking("/sign-in", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::ETAG), "{headers:?}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");

        // The script has nothing yet: the page, and its tag.
        let (status, headers, first) = answered(asking("/sign-in", Some("\"-\""))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(first, page);
        let tag = headers[header::ETAG].to_str().unwrap().to_owned();
        assert_eq!(tag.len(), 34, "{tag}");
        assert!(tag.starts_with('"') && tag.ends_with('"'), "{tag}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");

        // The same page again: nothing.
        let (status, headers, body) = answered(asking("/sign-in", Some(&tag))).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED);
        assert_eq!(body, "");
        assert_eq!(headers[header::ETAG], tag.as_str());
        assert!(!headers.contains_key(header::CONTENT_TYPE), "{headers:?}");
        assert!(headers.contains_key("x-correlation-id"), "{headers:?}");

        // Another page under the tag of the first: that page, whole.
        let (status, headers, other) = answered(asking("/sign-up", Some(&tag))).await;
        assert_eq!(status, StatusCode::OK);
        assert!(other.contains(r#"action="/sign-up""#), "{other}");
        assert_ne!(headers[header::ETAG], tag.as_str());

        // Only a page is told apart: not a file, not the health of the
        // service, not what leads elsewhere, and nothing that a form sends.
        let (status, headers, _) = answered(asking("/static/app.css", Some(&tag))).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::ETAG), "{headers:?}");
        let (status, headers, _) = answered(asking("/health", Some(&tag))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!headers.contains_key(header::ETAG), "{headers:?}");
        // The session has ended: the script is led to the sign-in page.
        let (status, headers, _) = answered(asking("/agents", Some(&tag))).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert!(!headers.contains_key(header::ETAG), "{headers:?}");
        let mut sent = testutil::form("/sign-in", None, &[("email", ""), ("password", "")]);
        let tag_of_form = HeaderValue::from_str(&tag).unwrap();
        sent.headers_mut()
            .insert(header::IF_NONE_MATCH, tag_of_form);
        let (status, headers, _) = answered(sent).await;
        assert_ne!(status, StatusCode::NOT_MODIFIED);
        assert!(!headers.contains_key(header::ETAG), "{headers:?}");
    }

    /// The tag of a page tells what the page holds, and nothing else.
    #[test]
    fn the_tag_of_a_page_is_a_digest_of_what_it_holds() {
        assert_eq!(tag_of(b"<p>one</p>"), tag_of(b"<p>one</p>"));
        assert_ne!(tag_of(b"<p>one</p>"), tag_of(b"<p>two</p>"));
        // SHA-256 of nothing, by its first sixteen bytes.
        assert_eq!(tag_of(b""), "\"e3b0c44298fc1c149afbf4c8996fb924\"");
    }

    // The test below needs the database of `config.toml`:
    // `cargo test -- --ignored`

    /// UI-005: the ten screens of the interface, each under the product
    /// name (UI-001) and reached from the header of every other. The four
    /// that show what changes by itself are kept current (UI-002).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_ten_screens_are_there_under_the_product_name() {
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        use crate::{
            agents::tests::{PROVIDERS, catalog, form, keys, now, service},
            db::{entity::user, testing},
        };

        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let get = |path: String, token: Option<String>| {
            testutil::send(state.clone(), testutil::page(&path, token.as_deref()))
        };

        // Sign-up and sign-in. A new account is led to the dashboard.
        for (path, heading) in [("/sign-up", "Sign up"), ("/sign-in", "Sign in")] {
            let (status, _, page) = get(path.to_owned(), None).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(page.contains(&format!("<h1>{heading}</h1>")), "{page}");
            assert!(page.contains(&format!("<title>{heading} · Ecnanib</title>")));
            assert!(page.contains(r#"<a class="brand" href="/">Ecnanib</a>"#));
            // A visitor is told nothing that changes, and no time.
            assert!(!page.contains("data-live"), "{page}");
            assert!(!page.contains(r#"id="zone""#), "{page}");
            assert!(!page.contains(r#"id="live""#), "{page}");
        }
        let fields = [
            ("email", "admin@example.com"),
            ("password", "correct horse battery"),
            ("sign_up_code", testutil::SIGN_UP_CODE),
            testutil::ACCEPTED,
        ];
        let sign_up = testutil::form("/sign-up", None, &fields);
        let (status, headers, page) = testutil::send(state.clone(), sign_up).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains(r#"<a class="button" href="/agents">I have saved it</a>"#),
            "{page}"
        );
        let token = testutil::session_token(&headers);
        let admin = user::Entity::find()
            .filter(user::Column::Email.eq("admin@example.com"))
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        let team = catalog(&state.db).await;
        keys(&state, &admin, &PROVIDERS).await;
        let agent = crate::agents::create(&state, &admin, &form(&state, &team), now())
            .await
            .unwrap();
        let id = agent.id;

        // The other screens, with whether each is kept current.
        let screens = [
            ("/agents".to_owned(), "Dashboard", true),
            ("/agents/new".to_owned(), "New agent", false),
            (format!("/agents/{id}/edit"), "Edit Scalper", false),
            (format!("/agents/{id}"), "Scalper", true),
            ("/credentials".to_owned(), "Credentials", false),
            ("/models".to_owned(), "Models", false),
            ("/experience".to_owned(), "Provider experience", false),
            ("/notifications".to_owned(), "Notifications", true),
            ("/settings".to_owned(), "Settings", false),
            ("/administration".to_owned(), "Administration", true),
        ];
        let header_of_every_page = [
            r#"<a class="brand" href="/">Ecnanib</a>"#,
            r#"<nav aria-label="Screens">"#,
            r#"<a href="/agents">Dashboard</a>"#,
            r#"<a href="/notifications">Notifications<span data-live="unread"></span></a>"#,
            r#"<a href="/experience">Experience</a>"#,
            r#"<a href="/models">Models</a>"#,
            r#"<a href="/administration">Administration</a>"#,
            r#"<a href="/credentials">Credentials</a>"#,
            r#"<a href="/settings">Settings</a>"#,
            r#"<span class="who">admin@example.com</span>"#,
            r#"<script src="/static/app.js" defer></script>"#,
            r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#,
            // What the script says below the page, and where it says it.
            r#"<span id="zone">Times are in UTC.</span>"#,
            r#"<p id="live" hidden>This page updates by itself.</p>"#,
            r#"<p id="stalled" role="status"></p>"#,
        ];
        for (path, heading, current) in screens {
            let (status, _, page) = get(path.clone(), token.clone()).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(
                page.contains(&format!("<h1>{heading}</h1>")),
                "{path}: {page}"
            );
            let title = format!("<title>{heading} · Ecnanib</title>");
            assert!(page.contains(&title), "{path}: {page}");
            for part in header_of_every_page {
                assert!(page.contains(part), "{path}: {part}: {page}");
            }
            assert_eq!(page.matches("<script").count(), 1, "{path}: {page}");
            // The script asks again only for a page that holds a part to
            // keep current beside the number in the header.
            let main = &page[page.find("<main>").unwrap()..page.find("</main>").unwrap()];
            assert_eq!(main.contains(" data-live=\""), current, "{path}: {main}");
        }

        // Somebody who is no Administrator is offered nine of them.
        let fields = [
            ("email", "ada@example.com"),
            ("password", "correct horse battery"),
            testutil::ACCEPTED,
        ];
        let sign_up = testutil::form("/sign-up", None, &fields);
        let (_, headers, _) = testutil::send(state.clone(), sign_up).await;
        let ada = testutil::session_token(&headers);
        let (_, _, page) = get("/agents".to_owned(), ada.clone()).await;
        assert!(!page.contains("/administration"), "{page}");
        let (status, _, _) = get("/administration".to_owned(), ada).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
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

    /// PRF-004: the time of every page answer is counted, and an answer
    /// that took longer than a second is logged as a warning that names the
    /// page. The files and the liveness check are not counted.
    #[tokio::test(start_paused = true)]
    async fn the_time_of_a_page_is_counted_and_a_slow_one_is_logged() {
        let (subscriber, lines) = logging::testing::capture(
            &testutil::settings().logging,
            crate::config::LogFormat::Json,
            &[],
        );
        let _logging = tracing::subscriber::set_default(subscriber);
        let state = testutil::state();
        let takes = |milliseconds: u64| {
            axum::routing::get(move || async move {
                tokio::time::sleep(Duration::from_millis(milliseconds)).await;
                StatusCode::NO_CONTENT
            })
        };
        let service = Router::new()
            .route("/quick", takes(40))
            .route("/just", takes(1_000))
            .route("/slow", takes(2_500))
            .route("/static/slow.css", takes(2_500))
            .route("/health", takes(2_500))
            .layer(middleware::from_fn_with_state(state.clone(), correlate))
            .with_state(state.clone());
        for path in [
            "/quick",
            "/static/slow.css",
            "/just",
            "/health",
            "/slow?reset_token=hunter2",
            "/quick",
        ] {
            let request = Request::get(path).body(Body::empty()).unwrap();
            let response = service.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT, "{path}");
        }

        let pages = state.performance.measured().pages;
        assert_eq!((pages.answers, pages.slow, pages.latest), (4, 1, 4));
        assert_eq!(pages.percentile_95, Some(Duration::from_millis(2_500)));
        assert_eq!(pages.slowest, Some(Duration::from_millis(2_500)));

        let entries = lines.json();
        let slow: Vec<_> = entries
            .iter()
            .filter(|entry| entry["message"] == "request served slowly")
            .collect();
        assert_eq!(slow.len(), 1, "{entries:?}");
        assert_eq!(slow[0]["level"], "WARN");
        assert_eq!(slow[0]["path"], "/slow");
        assert_eq!(slow[0]["status"], 204);
        assert_eq!(slow[0]["elapsed_ms"], 2_500);
        assert!(slow[0]["correlation_id"].is_string(), "{}", slow[0]);
        for line in lines.all() {
            assert!(!line.contains("hunter2"), "{line}");
        }
    }

    #[test]
    fn the_files_and_the_liveness_check_are_no_pages() {
        for path in ["/", "/dashboard", "/agents/7", "/healthy", "/statics"] {
            assert!(is_page(path), "{path}");
        }
        for path in ["/health", "/static/app.js", "/static/app.css"] {
            assert!(!is_page(path), "{path}");
        }
    }
}
