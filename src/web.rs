//! The web interface (ARC-001): server-rendered pages. Templates and static
//! files are compiled into the binary.
//!
//! A page needs nothing that the user would have to install (SVC-001): a
//! browser is all it takes. The Android app (APP-001) reads no page. It
//! asks the programming interface in [`api`], which answers in JSON what a
//! page would show (API-001).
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

use std::{sync::LazyLock, time::Duration};

use askama::Template;
use axum::{
    Json, Router,
    body::Body,
    extract::{OptionalFromRequestParts, Path, Request, State},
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

use self::{
    account::MessagePage,
    session::{Account, CurrentUser},
};
use crate::{
    AppState, amounts::grouped, config::LimitSettings, db::entity::credential::Service, logging,
    provider::Role,
};

mod account;
mod administration;
mod agents;
mod api;
mod costs;
mod credentials;
mod cycle;
mod dashboard;
mod decisions;
mod experience;
mod legal;
mod live;
mod models;
mod notifications;
mod orders;
mod prompts;
mod records;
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

/// What the static files are addressed under: sixteen hexadecimal digits
/// that are others when any of the files is another.
///
/// A page names its files under it, as `/static/<stamp>/app.js`, and the
/// files name each other from where they are. So no file changes under an
/// address, and whatever keeps one, a browser or a proxy on the way, may
/// keep it for good ([`KEPT_FOR_GOOD`]): the pages of a new release name
/// new addresses, and nothing that was kept answers under them. No cache
/// keeps a page ([`page`]), so a page is always the one of the release
/// that runs.
pub(crate) fn stamp() -> &'static str {
    static STAMP: LazyLock<String> = LazyLock::new(|| {
        let mut names: Vec<_> = Assets::iter().collect();
        names.sort();
        let mut all = Sha256::new();
        for name in names {
            if let Some(file) = Assets::get(&name) {
                all.update(name.as_bytes());
                all.update(file.metadata.sha256_hash());
            }
        }
        all.finalize()[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    });
    &STAMP
}

/// Whether a part of an address has the shape of a [`stamp`]. No folder of
/// `static/` has it.
fn is_stamp(part: &str) -> bool {
    part.len() == 16 && part.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// What is told about a file under the [`stamp`] of this binary: anything
/// may keep it for a year without asking again. It is never another file.
const KEPT_FOR_GOOD: &str = "public, max-age=31536000, immutable";

/// What is told about a file under any other address: whatever keeps it
/// asks again before it uses it. Without this, a proxy decides for itself
/// how long a browser keeps a file, and a new release is drawn by the script
/// of the one before.
const ASKED_AGAIN: &str = "no-cache";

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
    /// How many decisions the agents of the service have made, and the word
    /// for them. None where the database does not tell, and before the first.
    decided: Option<(String, &'static str)>,
    /// The pairs whose prices the script puts beside them.
    pairs: [&'static str; 4],
    /// The provider that a new agent is proposed for each role.
    desk: [(Role, Service); 4],
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/health", get(health))
        .route("/static/{*path}", get(asset))
        .merge(account::routes())
        .merge(administration::routes())
        .merge(agents::routes())
        .merge(api::routes())
        .merge(costs::routes())
        .merge(credentials::routes())
        .merge(decisions::routes())
        .merge(experience::routes())
        .merge(legal::routes())
        .merge(live::routes())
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
        .layer(middleware::from_fn_with_state(state.clone(), in_words))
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

/// Whether what `path` answers is a page, a form of one, or an answer of
/// the programming interface: what a user waits for (PRF-004). The files
/// that are compiled in are not, and nor is the check that a monitor asks
/// for. Nor is the market data that an open page takes in: it is there as
/// fast as the exchange tells it.
fn is_page(path: &str) -> bool {
    path != "/health" && !path.starts_with("/static/") && !live::is_data(path)
}

/// Answers in words where a page was asked for and there is none to show.
///
/// A handler refuses with a status alone, which is enough for the script. A
/// browser that is given nothing to show puts up a page of its own, from
/// which no link leads back. Only an answer without a body is given one: a
/// refusal that has words keeps them.
async fn in_words(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let wanted = is_page(request.uri().path()) && takes_a_page(request.headers());
    let (parts, body) = request.into_parts();
    let asked = wanted.then(|| parts.clone());
    let response = next.run(Request::from_parts(parts, body)).await;
    let status = response.status();
    let is_silent = (status.is_client_error() || status.is_server_error())
        && !response.headers().contains_key(header::CONTENT_TYPE);
    let Some(mut asked) = asked.filter(|_| is_silent) else {
        return response;
    };
    // Where the database does not answer, it is not asked who reads this.
    let current = match status {
        StatusCode::SERVICE_UNAVAILABLE => None,
        _ => <CurrentUser as OptionalFromRequestParts<AppState>>::from_request_parts(
            &mut asked, &state,
        )
        .await
        .unwrap_or(None),
    };
    let (title, message) = words_of(status);
    let told = MessagePage {
        account: current.as_ref().map(CurrentUser::account),
        title,
        message,
    };
    page(status, &told)
}

/// Whether the browser asks for a page to show. The script does not: it
/// takes whatever comes.
fn takes_a_page(headers: &HeaderMap) -> bool {
    let accepted = headers.get(header::ACCEPT);
    accepted
        .and_then(|kinds| kinds.to_str().ok())
        .is_some_and(|kinds| kinds.contains("text/html"))
}

/// The title and the message of a page that tells `status`. What belongs to
/// another user is told like what does not exist (ACC-004).
fn words_of(status: StatusCode) -> (&'static str, &'static str) {
    match status {
        StatusCode::NOT_FOUND => (
            "Nothing is here",
            "There is no page at this address, or it is not one of yours.",
        ),
        StatusCode::FORBIDDEN => (
            "Not open to your account",
            "Only an Administrator can do this.",
        ),
        StatusCode::SERVICE_UNAVAILABLE => (
            "Not available just now",
            "The service cannot reach its data. Try again in a moment.",
        ),
        status if status.is_client_error() => (
            "That cannot be done",
            "The service does not take this request. Go back and try again.",
        ),
        _ => (
            "Something went wrong",
            "The service could not finish this, and has logged why. Look at how things \
             stand before you try again.",
        ),
    }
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
/// - `script-src`, `style-src`, `font-src`, `img-src`: from the service
///   itself.
/// - `connect-src 'self'`: `static/app.js` asks for the open page again, and
///   follows the streams of the service.
/// - `form-action 'self'`: a form is sent to the service and nowhere else.
/// - `base-uri 'none'`: nothing moves what the addresses of a page start
///   from.
/// - `frame-ancestors 'none'`: no page of another site shows one of these
///   inside it, to have its user click on what they do not see.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     font-src 'self'; img-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; \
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
    let decided = state.decided.count(&state.db).await;
    let page = Home {
        account: current.as_ref().map(CurrentUser::account),
        limits: &state.settings.limits,
        live_open: crate::agents::live_is_open_to(&state.settings, user),
        decided: decided.filter(|count| *count > 0).map(|count| {
            let word = if count == 1 { "decision" } else { "decisions" };
            (grouped(count.into()), word)
        }),
        pairs: live::SHOWN_PAIRS,
        desk: Role::ALL.map(|role| (role, state.settings.initial_roles.get(role).into())),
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

/// A file that is compiled in. The stamp is no part of its name: a page of
/// the release before, still open in a browser, asks under the stamp of that
/// release, and is given the file of this one, which nothing keeps.
async fn asset(Path(path): Path<String>) -> Response {
    let (name, kept) = match path.split_once('/') {
        Some((first, name)) if first == stamp() => (name, KEPT_FOR_GOOD),
        Some((first, name)) if is_stamp(first) => (name, ASKED_AGAIN),
        _ => (path.as_str(), ASKED_AGAIN),
    };
    match Assets::get(name) {
        Some(file) => (
            [
                (header::CONTENT_TYPE, file.metadata.mimetype()),
                (header::CACHE_CONTROL, kept),
            ],
            file.data,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
pub mod tests {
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

    /// The home page as `account` reads it, after 1,234 decisions.
    fn home<'a>(settings: &'a Settings, account: Option<Account<'a>>) -> Home<'a> {
        Home {
            account,
            limits: &settings.limits,
            live_open: true,
            decided: Some(("1,234".to_owned(), "decisions")),
            pairs: live::SHOWN_PAIRS,
            desk: Role::ALL.map(|role| (role, settings.initial_roles.get(role).into())),
        }
    }

    /// Whether the header of `page` holds the product name, which leads to
    /// `address` (UI-001).
    fn under_the_product_name(page: &str, address: &str) -> bool {
        let brand = format!(r#"<a class="brand" href="{address}">"#);
        page.split_once(&brand)
            .and_then(|(_, rest)| rest.split_once("</a>"))
            .is_some_and(|(brand, _)| brand.ends_with("</svg>Ecnanib"))
    }

    #[tokio::test]
    async fn home_page_carries_the_product_name() {
        let (status, content_type, body) = get("/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.starts_with("text/html"), "{content_type}");
        assert!(body.contains("<title>Ecnanib</title>"), "{body}");
        assert!(under_the_product_name(&body, "/"), "{body}");
    }

    /// The home page tells how many decisions the service has made, and
    /// makes none up: while it knows of none, or its database does not
    /// answer, it is served without a number.
    #[tokio::test]
    async fn the_home_page_counts_the_decisions_that_were_made() {
        let settings = testutil::settings();
        let page = home(&settings, None).render().unwrap();
        let counted = r#"<span class="large-number">1,234</span>decisions made so far by "#;
        assert!(page.contains(counted), "{page}");

        // The database of this test is not there.
        let (status, _, page) = get("/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!page.contains("large-number"), "{page}");
        assert!(!page.contains("made so far"), "{page}");
        assert!(page.contains("working as one trading desk</h1>"), "{page}");
        // A price is shown once the market has told it, and never before: not
        // in the line under the header, and not in the card.
        let prices: Vec<&str> = page.split(r#"data-show="last">"#).skip(1).collect();
        let (line, card) = prices.split_at(live::SHOWN_PAIRS.len());
        assert_eq!(card.len(), live::SHOWN_PAIRS.len(), "{page}");
        assert!(line.iter().all(|price| price.starts_with('<')), "{page}");
        assert!(card.iter().all(|price| price.starts_with("—<")), "{page}");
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
            "<a class=\"button quiet small\" href=\"/sign-in\">Sign in</a>",
            "<a class=\"button small\" href=\"/sign-up\">Sign up</a>",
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
        let foot = &foot[..foot.find("</footer>").unwrap()];
        let for_everybody = &foot[foot.find("{% endif %}").unwrap()..];
        assert!(for_everybody.contains(&stated), "{base}");
        // That `endif` is the last thing of the footer that decides.
        assert_eq!(for_everybody.matches("{%").count(), 1, "{for_everybody}");
        assert_eq!(base.matches("gives no financial advice").count(), 1);

        // A signed-in user reads them below the lines of the times.
        let settings = testutil::settings();
        let home = home(&settings, Some(testutil::account("ada@example.com")));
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
        let main = main_of(&page);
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

    /// What `page` holds between its `<main>` and the end of it.
    pub fn main_of(page: &str) -> &str {
        let (_, rest) = page.split_once("<main ").unwrap();
        rest.split_once("</main>").unwrap().0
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
        for path in [
            "/credentials",
            "/credentials/claude",
            "/credentials/claude/delete",
        ] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            assert_eq!(body, "", "{path}");
        }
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
        for path in ["/models", "/models/1/prices"] {
            let request = testutil::page(path, None);
            let (status, headers, body) = testutil::send(state.clone(), request).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            assert_eq!(body, "", "{path}");
        }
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
            "font-src",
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
        assert_eq!(policy.len(), 9, "{policy:?}");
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
        assert!(
            base.contains(
                r#"<script src="/static/{{ crate::web::stamp() }}/app.js" defer></script>"#
            )
        );
    }

    /// A browser that finds nothing is told so in a page of the service,
    /// with the way back. The script and a file are answered as before.
    #[tokio::test]
    async fn a_browser_is_told_in_words_what_it_cannot_have() {
        let asked = |path: &str, accepted: &'static str| {
            Request::get(path)
                .header(header::ACCEPT, accepted)
                .body(Body::empty())
                .unwrap()
        };
        let browser = "text/html,application/xhtml+xml,*/*;q=0.8";
        let (status, headers, body) =
            testutil::send(testutil::state(), asked("/nowhere", browser)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(body.contains("<h1>Nothing is here</h1>"), "{body}");
        assert!(body.contains(r#"<a href="/">Home</a>"#));
        for (path, accepted) in [
            ("/nowhere", "*/*"),
            ("/static/missing.css", browser),
            ("/agents/1/stream/nowhere", "text/event-stream"),
        ] {
            let (status, _, body) = testutil::send(testutil::state(), asked(path, accepted)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            assert_eq!(body, "", "{path}");
        }
    }

    /// Every failure has words of its own kind, and none tells whether what
    /// belongs to another user exists (ACC-004).
    #[test]
    fn every_failure_has_a_title_and_a_message() {
        let of = |status| words_of(status).0;
        assert_eq!(of(StatusCode::NOT_FOUND), "Nothing is here");
        assert_eq!(of(StatusCode::FORBIDDEN), "Not open to your account");
        assert_eq!(of(StatusCode::METHOD_NOT_ALLOWED), "That cannot be done");
        assert_eq!(
            of(StatusCode::SERVICE_UNAVAILABLE),
            "Not available just now"
        );
        assert_eq!(
            of(StatusCode::INTERNAL_SERVER_ERROR),
            "Something went wrong"
        );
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

    /// No file changes under the address that a page names it by: the
    /// address holds a stamp that is another when a file is. So what keeps
    /// a file may keep it for good, and a page of a new release is drawn by
    /// the files of that release, whatever a browser or a proxy kept of the
    /// one before.
    #[tokio::test]
    async fn a_file_is_kept_only_under_an_address_that_changes_with_it() {
        let stamp = stamp();
        assert!(is_stamp(stamp), "{stamp}");
        for part in ["fonts", "app.css", "0123456789abcdeg", "0123456789abcde"] {
            assert!(!is_stamp(part), "{part}");
        }

        // A page names its files under the stamp, and nowhere else. The
        // files name each other from where they are, so under it too.
        let (_, _, page) = get("/sign-in").await;
        for name in ["icon.svg", "app.css", "app.js"] {
            let address = format!(r#""/static/{stamp}/{name}""#);
            assert_eq!(page.matches(&address).count(), 1, "{name}: {page}");
        }
        assert_eq!(page.matches("/static/").count(), 3, "{page}");
        let styles = include_str!("../static/app.css");
        assert_eq!(styles.matches(r#"url("fonts/plex-sans-"#).count(), 3);
        assert_eq!(styles.matches("url(").count(), 3, "{styles}");
        for file in [styles, include_str!("../static/app.js")] {
            assert!(!file.contains("/static/"), "{file}");
        }

        for name in ["app.css", "app.js", "terminal.js", "icon.svg"] {
            let under_the_stamp = format!("/static/{stamp}/{name}");
            let (status, headers, kept) = answered(asking(&under_the_stamp, None)).await;
            assert_eq!(status, StatusCode::OK, "{name}");
            assert_eq!(headers[header::CACHE_CONTROL], KEPT_FOR_GOOD, "{name}");
            // The same file under no stamp, and under the stamp of another
            // release: nothing keeps it without asking again.
            for address in [
                format!("/static/{name}"),
                format!("/static/0123456789abcdef/{name}"),
            ] {
                let (status, headers, body) = answered(asking(&address, None)).await;
                assert_eq!(status, StatusCode::OK, "{address}");
                assert_eq!(headers[header::CACHE_CONTROL], ASKED_AGAIN, "{address}");
                assert_eq!(body, kept, "{address}");
            }
        }
        // A font, which is no text.
        let font = format!("/static/{stamp}/fonts/plex-sans-400.woff2");
        let request = Request::get(font).body(Body::empty()).unwrap();
        let response = router(testutil::state()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], KEPT_FOR_GOOD);

        let missing = format!("/static/{stamp}/missing.css");
        let (status, headers, _) = answered(asking(&missing, None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!headers.contains_key(header::CACHE_CONTROL), "{headers:?}");
    }

    /// UI-001, UI-002, UI-003: what a page does in the browser is in files
    /// of the service's own. Every page loads one, and holds no script
    /// itself. The page of an agent has it load the other, which draws the
    /// market.
    #[tokio::test]
    async fn every_page_loads_the_one_script() {
        let (status, content_type, script) = get("/static/app.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.contains("javascript"), "{content_type}");
        let (status, content_type, terminal) = get("/static/terminal.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(content_type.contains("javascript"), "{content_type}");
        assert_eq!(script.matches("import(").count(), 1, "{script}");
        assert!(script.contains("import('./terminal.js')"), "{script}");
        // They write text and elements that the server rendered, never
        // markup from text, and ask no other host for anything.
        for part in [
            "innerHTML",
            "outerHTML =",
            "insertAdjacentHTML",
            "eval(",
            "import ",
        ] {
            assert!(!script.contains(part), "{part}");
            assert!(!terminal.contains(part), "{part}");
        }
        // The one address in them is the name of what a drawing is made of.
        assert!(!script.contains("://"), "{script}");
        assert_eq!(terminal.matches("://").count(), 1, "{terminal}");
        assert!(terminal.contains("const SVG = 'http://www.w3.org/2000/svg';"));

        let the_script = format!(
            r#"<script src="/static/{}/app.js" defer></script>"#,
            stamp()
        );
        for path in VISITOR_PAGES {
            let (status, _, page) = get(path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert_eq!(page.matches(&the_script).count(), 1, "{path}: {page}");
            assert_eq!(page.matches("<script").count(), 1, "{path}: {page}");
            // UI-001: the product name, and a page that fits a phone.
            assert!(under_the_product_name(&page, "/"), "{path}: {page}");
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
            let page = home(&settings, Some(account));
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
            let page = home(&settings, Some(account));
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
        let terminal = include_str!("../static/terminal.js");
        for part in [".style", ".animate(", "setInterval", "startViewTransition"] {
            assert!(!script.contains(part), "{part}");
            assert!(!terminal.contains(part), "{part}");
        }
        // A chart is drawn once for all that came since the browser last
        // drew, and not again until something else comes.
        assert!(!script.contains("requestAnimationFrame"), "{script}");
        assert_eq!(terminal.matches("requestAnimationFrame").count(), 1);
        // What the browser would do is kept back twice: a link that is
        // opened on the page that it is on, and an arrow key that reads the
        // chart. ANI-004: nothing else is kept from anybody.
        assert_eq!(script.matches("preventDefault").count(), 1, "{script}");
        assert!(
            script.contains("open(link).then(arrived, () => location.assign(link.href));"),
            "{script}"
        );
        assert_eq!(terminal.matches("preventDefault").count(), 1, "{terminal}");
        assert!(terminal.contains("{ ArrowLeft: 1, ArrowRight: -1 }"));
        let styles = include_str!("../static/app.css");
        let (still, moving) = still_and_moving(styles);
        for (named, shown) in [
            ("dataset.arrived", "[data-arrived]"),
            ("dataset.changed", "[data-changed]"),
            ("dataset.tick", "[data-tick]"),
            ("dataset.turning", "[data-turning]"),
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

    /// USE-002: on a narrow screen each line of a table becomes a card, and
    /// its header is not shown. So every cell of such a table names the
    /// column that it is of, in the words of the header.
    #[test]
    fn a_cell_of_a_card_names_its_column() {
        let table = regex::Regex::new(r#"(?s)<table class="([^"]*)"[^>]*>(.*?)</table>"#).unwrap();
        let cell = regex::Regex::new(r"<td([^>]*)>").unwrap();
        let named = regex::Regex::new(r#" data-label="([^"]*)""#).unwrap();
        let column = regex::Regex::new(r#"<th scope="col"[^>]*>([^<]*)</th>"#).unwrap();
        let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
        let mut labels = 0;
        for file in std::fs::read_dir(templates).unwrap() {
            let path = file.unwrap().path();
            let template = std::fs::read_to_string(&path).unwrap();
            for table in table.captures_iter(&template) {
                if !table[1].split(' ').any(|class| class == "cards") {
                    continue;
                }
                let columns: Vec<_> = column
                    .captures_iter(&table[2])
                    .map(|column| column.get(1).unwrap().as_str())
                    .collect();
                for cell in cell.captures_iter(&table[2]) {
                    // One that takes a whole line says itself what it is.
                    if cell[1].contains(r#"class="whole""#) {
                        continue;
                    }
                    let label = named.captures(&cell[1]);
                    let label = label.unwrap_or_else(|| panic!("{}: {}", path.display(), &cell[0]));
                    let label = label.get(1).unwrap().as_str();
                    // A label that the template takes from a list, as it
                    // takes the header, or one before or between what the
                    // template decides about the header.
                    let decided = format!("{label}{{%");
                    let names = |column: &&str| *column == label || column.contains(&decided);
                    let written = label.contains("{{") || columns.iter().any(names);
                    assert!(written, "{}: {label} of {columns:?}", path.display());
                    labels += 1;
                }
            }
        }
        assert!(labels > 50, "{labels}");
    }

    /// UI-002: under the header of every page is a line of the markets of
    /// the user's agents. It names each and leads to its agent. Its prices
    /// are the script's to fill in: without one they are not made up.
    #[test]
    fn the_line_of_markets_names_those_of_the_agents() {
        use crate::{exchange::MarketType, scheduler::Timeframe, web::session::Market};

        let markets = [
            Market {
                agent: 4,
                market: MarketType::Futures,
                pair: "BTCUSDT".to_owned(),
                timeframe: Timeframe::H4,
            },
            Market {
                agent: 9,
                market: MarketType::Spot,
                pair: "ETHUSDC".to_owned(),
                timeframe: Timeframe::M15,
            },
        ];
        let settings = testutil::settings();
        let page = |markets| {
            let account = Account {
                markets,
                ..testutil::account("ada@example.com")
            };
            home(&settings, Some(account)).render().unwrap()
        };
        let strip = r#"<nav class="strip""#;
        let own = |(before, line): (&str, &str)| (before.to_owned(), line.to_owned());
        let whole = page(&markets);
        let (_, line) = whole.split_once(strip).unwrap();
        let (line, _) = line.split_once("</nav>").unwrap();
        assert!(line.contains(r#"data-live="markets""#), "{line}");
        for (place, of, pair, timeframe) in [
            ("/agents/4", "futures:BTCUSDT", "BTCUSDT", "4H"),
            ("/agents/9", "spot:ETHUSDC", "ETHUSDC", "15m"),
        ] {
            let link = format!(
                r#"<a href="{place}" data-of="{of}"><b translate="no">{pair}</b> <span class="sub">{timeframe}</span>"#
            );
            assert!(line.contains(&link), "{link}: {line}");
        }
        let unfilled = r#"<span class="price" data-show="last"></span>"#;
        assert_eq!(line.matches(unfilled).count(), 2, "{line}");
        // That of a user without an agent is empty.
        let (_, line) = page(&[]).split_once(strip).map(own).unwrap();
        assert!(
            !line.split("</nav>").next().unwrap().contains("<a "),
            "{line}"
        );
    }

    /// UI-002: a visitor has no agents. On the home page their line is of the
    /// pairs that everybody is shown, filled in from the same stream as the
    /// card below it. It leads nowhere, and is not read out a second time.
    #[test]
    fn a_visitor_sees_the_markets_that_everybody_is_shown() {
        let settings = testutil::settings();
        let page = home(&settings, None).render().unwrap();
        assert!(page.contains(r#"data-stream="/prices/stream""#), "{page}");
        let strip = r#"<ul class="strip scripted" role="list" aria-hidden="true">"#;
        let (above, line) = page.split_once(strip).unwrap();
        assert!(above.trim_end().ends_with("</header>"), "{above}");
        let (line, _) = line.split_once("</ul>").unwrap();
        for pair in live::SHOWN_PAIRS {
            let shown = format!(
                r#"<li data-of="spot:{pair}"><b translate="no">{pair}</b> <span class="sub">Spot</span> <span class="price" data-show="last"></span>"#
            );
            assert!(line.contains(&shown), "{shown}: {line}");
        }
        assert_eq!(line.matches("<li ").count(), live::SHOWN_PAIRS.len());
        assert!(!line.contains("<a "), "{line}");
        // A user has the line of their own agents there, and this one not.
        let account = testutil::account("ada@example.com");
        let own = home(&settings, Some(account)).render().unwrap();
        assert!(!own.contains(strip), "{own}");
        assert!(own.contains(r#"<nav class="strip""#), "{own}");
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
        // One that the styles have named: `var(--blue)`.
        let named = regex::Regex::new(r"var\(--[a-z-]+\)").unwrap();
        let mut pairs = 0;
        for line in styles.lines() {
            // What a property is set to. A selector may hold a `#` too.
            let Some((_, value)) = line.split_once(": ") else {
                continue;
            };
            if !line.starts_with(' ') || !value.ends_with(';') {
                continue;
            }
            if written_out.is_match(&named.replace_all(value, "")) {
                // Where it is named, and nowhere else.
                assert!(line.starts_with("  --"), "{line}");
                assert!(value.starts_with("light-dark("), "{line}");
                pairs += 1;
            }
        }
        assert_eq!(pairs, colors(styles).len(), "the pairs that are measured");

        // Nothing else colors a page: no template brings a style or a color
        // of its own, and the scripts set none.
        let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
        let mut read = Vec::new();
        for file in std::fs::read_dir(templates).unwrap() {
            let path = file.unwrap().path();
            let template = std::fs::read_to_string(&path).unwrap();
            for part in ["style=", "<style", "color=\"", "fill=\"", "stroke=\""] {
                assert!(!template.contains(part), "{}: {part}", path.display());
            }
            read.push(path);
        }
        // The one that every page is written from is among them.
        assert!(
            read.iter().any(|path| path.ends_with("base.html")),
            "{read:?}"
        );
        for script in [
            include_str!("../static/app.js"),
            include_str!("../static/terminal.js"),
        ] {
            for part in [".style", "'fill'", "'stroke'", "fill:", "stroke:"] {
                assert!(!script.contains(part), "{part}");
            }
        }
    }

    /// The names of the pairs of colors that `styles` holds, each once.
    fn colors(styles: &str) -> Vec<&str> {
        let named = styles.lines().filter_map(|line| {
            let (name, value) = line.strip_prefix("  --")?.split_once(": ")?;
            value.starts_with("light-dark(").then_some(name)
        });
        named.collect()
    }

    /// What the rule of `selector` declares, which the styles hold once.
    fn rule<'a>(styles: &'a str, selector: &str) -> &'a str {
        let opening = format!("\n{selector} {{\n");
        assert_eq!(styles.matches(&opening).count(), 1, "{selector}");
        let (_, rest) = styles.split_once(&opening).unwrap();
        rest.split_once("\n}").unwrap().0
    }

    /// What text is written on by itself: the page, a panel on it, what is
    /// raised from a panel, what lies over the page, and the three tinted
    /// boxes.
    const GROUNDS: [&str; 7] = [
        "page",
        "panel",
        "raised",
        "over",
        "accent-tint",
        "rise-tint",
        "fall-tint",
    ];

    /// The colors that text is written in, as the styles name them, each
    /// with all that it is written on. `the_colors_are_read_in_both_themes`
    /// measures them, and `text_takes_a_measured_color_and_is_never_dimmed`
    /// holds the styles to them.
    const WRITTEN: [(&str, &[&str]); 11] = [
        ("ink", &GROUNDS),
        // A button and a line of a menu that the pointer rests on.
        ("ink", &["pressed"]),
        ("soft", &GROUNDS),
        ("muted", &GROUNDS),
        ("accent-text", &["page", "panel", "raised", "accent-tint"]),
        ("rise-text", &["page", "panel", "raised", "rise-tint"]),
        ("fall-text", &["page", "panel", "raised", "fall-tint"]),
        // A button.
        ("on-accent", &["accent", "accent-deep"]),
        // Live, a side of an order, the last price at the edge of a chart.
        ("on-fill", &["rise-fill", "fall-fill", "accent-deep"]),
        ("on-tip", &["tip"]),
        // The number of the home page, which is written large.
        ("large", &[]),
    ];

    /// What is drawn and has to be told from what it is on: a candle, an
    /// average, the direction of a price, the hue of a provider.
    const DRAWN: [&str; 8] = [
        "rise", "fall", "near", "far", "orange", "blue", "teal", "mono",
    ];

    /// What tells nothing: a line that parts two things, the rim of a
    /// panel, the track of a slider, a shadow, and what darkens the page
    /// under a dialog. The outline of a field is among them by the choice of
    /// the design: a device that asks for more contrast is shown
    /// `--edge-strong` in its place, which is measured.
    const QUIET: [&str; 6] = ["line", "rim", "faint", "edge", "shadow", "shade"];

    /// THM-004, USE-002: what a page says is read in both themes, on whatever
    /// it is written on. WCAG 2.1 AA asks a contrast of 4.5 to 1 of text, of
    /// 3 to 1 of text that is large, and of 3 to 1 of the boundary of a
    /// control and of a drawing that tells something.
    #[test]
    fn the_colors_are_read_in_both_themes() {
        const TEXT: f64 = 4.5;
        const DRAWING: f64 = 3.0;
        const BLACK: u32 = 0x00_00_00;
        const WHITE: u32 = 0xff_ff_ff;

        // The measure itself, by what WCAG 2.1 says of black and white.
        assert!((contrast(BLACK, WHITE) - 21.0).abs() < 1e-9);
        assert!((contrast(WHITE, WHITE) - 1.0).abs() < 1e-9);
        assert!(contrast(0x77_77_77, WHITE) < TEXT);
        assert!(contrast(0x76_76_76, WHITE) >= TEXT);

        let styles = include_str!("../static/app.css");
        let mut measured = std::collections::HashSet::new();
        let mut check = |what: &'static str, on: &'static str, enough: f64| {
            let (what_light, what_dark) = pair(styles, what);
            let (on_light, on_dark) = pair(styles, on);
            for (theme, one, other) in [
                ("Light", what_light, on_light),
                ("Dark", what_dark, on_dark),
            ] {
                let found = contrast(one, other);
                assert!(
                    found >= enough,
                    "{theme}: --{what} on --{on}, #{one:06x} on #{other:06x}: {found:.2}"
                );
            }
            measured.extend([what, on]);
        };
        for (text, grounds) in WRITTEN {
            for ground in grounds {
                check(text, ground, TEXT);
            }
        }
        check("large", "page", DRAWING);
        // The boundary of a field, and of a choice, for whoever asks for more
        // contrast.
        assert!(styles.contains(
            "@media (prefers-contrast: more) {\n  :root {\n    --edge: var(--edge-strong);\n"
        ));
        check("edge-strong", "page", DRAWING);
        check("edge-strong", "panel", DRAWING);
        // Where the keyboard is.
        for ground in ["page", "panel", "raised", "over"] {
            check("focus", ground, DRAWING);
        }
        // In a panel, and in the line of a table that the pointer rests on.
        for drawn in DRAWN {
            check(drawn, "panel", DRAWING);
            check(drawn, "raised", DRAWING);
        }

        // No color is left out: whoever names another measures it above, or
        // says that it tells nothing.
        for name in colors(styles) {
            assert!(
                measured.contains(name) != QUIET.contains(&name),
                "--{name} is measured, or it is quiet"
            );
        }
        assert_eq!(measured.len() + QUIET.len(), colors(styles).len());
    }

    /// USE-002: text is written in a color that is measured, on a ground that
    /// is measured, and nothing makes it fainter than that.
    ///
    /// - Nothing is made less opaque. That would dim a link and a state with
    ///   the text around them, and twice where one such thing is in another.
    ///   What is to be quieter takes `--muted`.
    /// - A color of text is one of [`WRITTEN`], and what is behind it one of
    ///   the grounds there: what the test above measures.
    /// - A field is outlined with `--edge`, and the place of the keyboard
    ///   with `--focus`. Nothing takes that outline away.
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

        let named = |value: &str| -> Option<String> {
            let name = value.strip_prefix("var(--")?.strip_suffix(')')?;
            Some(name.to_owned())
        };
        let on = |name: &str| WRITTEN.iter().any(|(_, grounds)| grounds.contains(&name));
        let (mut written, mut behind) = (0, 0);
        for (property, value) in declarations(styles) {
            match (property, named(value)) {
                // The color that it would have anyway: one of the others.
                ("color", None) => assert_eq!(value, "inherit"),
                ("color", Some(name)) => {
                    let known = WRITTEN.iter().any(|(text, _)| *text == name);
                    assert!(known, "{property}: {value}");
                    written += 1;
                }
                ("background", None) => assert_eq!(value, "none"),
                // A ground, or a mark that nothing is written on.
                ("background", Some(name)) => {
                    let mark = ["soft", "muted", "shade", "on-fill"].contains(&name.as_str());
                    assert!(
                        on(&name) || mark || DRAWN.contains(&name.as_str()),
                        "{property}: {value}"
                    );
                    behind += 1;
                }
                _ => {
                    assert_ne!(property, "background-color", "{value}");
                }
            }
        }
        assert!(written >= 60, "the styles are read: {written}");
        assert!(behind >= 50, "the styles are read: {behind}");
        // No color is mixed: one that is would be measured nowhere.
        assert!(!styles.contains("color-mix("), "{styles}");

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
        const OUTLINE: &str = "0.125rem solid var(--focus)";
        let focus = rule(styles, ":focus-visible");
        assert!(focus.contains(&format!("  outline: {OUTLINE};")), "{focus}");
        for (property, value) in declarations(styles) {
            if property == "outline" {
                assert_eq!(value, OUTLINE, "{property}: {value}");
            }
            for part in ["outline-color", "outline-style", "outline-width"] {
                assert_ne!(property, part, "{property}: {value}");
            }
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
            // The letters of English, the dot between two things, the dash
            // where there is nothing to say, and the dots of a hidden
            // amount.
            let other = |letter: &char| !letter.is_ascii() && !['·', '—', '•'].contains(letter);
            let found: String = template.chars().filter(other).collect();
            assert_eq!(found, "", "{name}");
        }
        assert!(pages >= 29, "{pages}");
        // The three of the Experience pages, the risk disclosure, the
        // records of an agent, a bar, the prompt sets, the signs, and the
        // addresses that a Binance key is restricted to.
        assert_eq!(parts, 9, "the parts of a page");

        let script = include_str!("../static/app.js");
        let terminal = include_str!("../static/terminal.js");
        assert!(script.is_ascii() && terminal.is_ascii(), "the scripts");
        assert_eq!(script.matches("Intl.").count(), 1, "{script}");
        assert!(
            script.contains("new Intl.DateTimeFormat('en', {"),
            "{script}"
        );
        assert!(!terminal.contains("Intl."), "{terminal}");
        for part in ["toLocale", "navigator.language", ".lang"] {
            assert!(!script.contains(part), "{part}");
            assert!(!terminal.contains(part), "{part}");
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
            let page = home(&settings, account);
            page.render().unwrap()
        };
        const SIGN_UP: &str = r#"<a class="button large" href="/sign-up">Create an account</a>"#;
        const DASHBOARD: &str = r#"<a class="button large" href="/agents">Open the Dashboard</a>"#;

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
        // The product name leads here from every page, signed in or not.
        assert!(under_the_product_name(&page, "/"), "{page}");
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
            assert!(under_the_product_name(&page, "/"), "{page}");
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
            ("/agents/new".to_owned(), "Create agent", false),
            (format!("/agents/{id}/edit"), "Edit Scalper", false),
            (format!("/agents/{id}"), "Scalper", true),
            ("/credentials".to_owned(), "API keys", false),
            ("/models".to_owned(), "Models", false),
            ("/experience".to_owned(), "Provider experience", false),
            ("/notifications".to_owned(), "Notifications", true),
            ("/settings".to_owned(), "Settings", false),
            ("/administration".to_owned(), "Administration", true),
        ];
        let the_script = format!(
            r#"<script src="/static/{}/app.js" defer></script>"#,
            stamp()
        );
        let header_of_every_page = [
            r#"<nav aria-label="Screens">"#,
            r#"<a href="/agents">Dashboard</a>"#,
            r#"<a href="/agents/new">Create agent</a>"#,
            r#"<a class="icon" href="/notifications" title="Notifications">"#,
            r#"<span class="unseen">Notifications</span><span data-live="unread"></span></a>"#,
            r#"<a href="/experience">Providers</a>"#,
            r#"<a href="/models">Models</a>"#,
            r#"<a href="/administration">Administration</a>"#,
            r#"<a href="/credentials">API keys</a>"#,
            r#"<a href="/settings">Settings</a>"#,
            r#"<p class="who">admin@example.com</p>"#,
            the_script.as_str(),
            r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#,
            // What the script says below the page, and where it says it.
            r#"<span id="zone">Times are in UTC.</span>"#,
            r#"<p id="live" hidden>This page updates by itself.</p>"#,
            r#"<p id="stalled" role="status"></p>"#,
        ];
        let named = regex::Regex::new(r"<h1(?: [^>]*)?>([^<]*)</h1>").unwrap();
        for (path, heading, current) in screens {
            let (status, _, page) = get(path.clone(), token.clone()).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            // One heading, which some screens say to a screen reader alone.
            let headings: Vec<_> = named
                .captures_iter(&page)
                .map(|found| found[1].to_owned())
                .collect();
            assert_eq!(headings, [heading], "{path}: {page}");
            assert!(under_the_product_name(&page, "/"), "{path}: {page}");
            let title = format!("<title>{heading} · Ecnanib</title>");
            assert!(page.contains(&title), "{path}: {page}");
            for part in header_of_every_page {
                assert!(page.contains(part), "{path}: {part}: {page}");
            }
            assert_eq!(page.matches("<script").count(), 1, "{path}: {page}");
            // The script asks again only for a page that holds a part to
            // keep current beside the number in the header.
            let main = main_of(&page);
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
        correlation_id("/terms").await;
        tracing::callsite::rebuild_interest_cache();
        let before = lines.all().len();

        let id = correlation_id("/health?reset_token=hunter2").await;
        let other = correlation_id("/terms").await;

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
        for path in [
            "/health",
            "/static/app.js",
            "/static/app.css",
            "/stream",
            "/prices/stream",
            "/agents/7/stream",
            "/agents/7/candles",
            "/agents/7/depth",
            "/pairs/spot",
        ] {
            assert!(!is_page(path), "{path}");
        }
    }
}
