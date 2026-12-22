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
    http::{HeaderName, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use rust_embed::Embed;
use serde_json::{Value, json};
use tracing::Instrument;

use crate::{AppState, config::LimitSettings, logging};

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
    /// Shown as they are configured: they are the same for every account.
    limits: &'a LimitSettings,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(home))
        .route("/health", get(health))
        .route("/static/{*path}", get(asset))
        .layer(middleware::from_fn(correlate))
        .with_state(state)
}

/// Gives every request a correlation identifier. Whatever is logged while
/// the request is served carries it (LOG-003).
///
/// The path is logged without its query string, which can hold a token
/// (LOG-004). Issue #6 records the signed-in `user` on this span.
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

async fn home(State(state): State<AppState>) -> Result<Html<String>, StatusCode> {
    let page = Home {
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
