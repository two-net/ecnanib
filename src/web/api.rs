//! The programming interface (API-001 to API-004): what the Android app
//! asks the service (APP-001), in JSON, under `/app/v1`.
//!
//! Its addresses begin with `/app` and not with `/api`: those are the
//! addresses of Binance, and nothing outside the adapter of the exchange
//! names one, which a test of the adapter checks (EXC-001).
//!
//! It is the same service as the pages, and nothing is decided here: the
//! rules of an account are in [`accounts`], and what the dashboard tells is
//! read where the page reads it. So an account is locked, suspended and
//! audited the same whichever of the two it is used through (SEC-004,
//! SEC-009), and its user sees what is theirs and nothing else (ACC-004,
//! SEC-003).
//!
//! - **The session (API-002).** Signing in opens a session like that of a
//!   page, and answers its token. Every later request carries the token in
//!   its `Authorization` header, as [`ApiUser`] reads it: never in a cookie.
//! - **Refusals (API-003).** What is refused is answered with its status and
//!   `{"error": …}`, in the words that the page would show. The app shows
//!   them as they are.
//! - **Versions (API-001).** `/app/v1` tells that this is Ecnanib, and which
//!   version of the interface it speaks. What changes an answer so that an
//!   app could no longer read it gets a new version beside this one.
//!
//! Every answer passes what every page passes: it is correlated and timed
//! (LOG-003, PRF-004), refused over plain HTTP (SEC-001), and refused when
//! the page of another site made a browser send it (SEC-005).

use axum::{
    Json, Router,
    extract::{State, rejection::JsonRejection},
    http::{HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    account::{admitted, refused, too_many},
    dashboard,
    session::{ApiUser, Client},
};
use crate::{
    AppState,
    accounts::{self, SignedIn, throttle},
    db::entity::user,
};

/// The version of the interface, as `/app/v1` tells it.
const VERSION: u32 = 1;

/// How an answer names the service: what an app looks for before it sends
/// an address a password.
const SERVICE: &str = "ecnanib";

/// No cache keeps what belongs to an account, and no token.
const NOT_KEPT: [(HeaderName, &str); 1] = [(header::CACHE_CONTROL, "no-store")];

/// What a client is told whose sign-in is not the JSON that it takes.
const NOT_UNDERSTOOD: &str = "Send the email address and the password as JSON.";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/app/v1", get(service))
        .route("/app/v1/session", post(sign_in).delete(sign_out))
        .route("/app/v1/agents", get(agents))
}

/// A refusal, in the words that a person reads (API-003).
fn told(status: StatusCode, words: &str) -> Response {
    (status, NOT_KEPT, Json(json!({ "error": words }))).into_response()
}

/// What the service is, for whoever asks: it needs no session (API-001).
/// It tells nothing of the build, which is no client's business.
async fn service() -> Json<Value> {
    Json(json!({ "service": SERVICE, "api": VERSION }))
}

#[derive(Deserialize)]
struct Asked {
    email: String,
    password: String,
}

/// Signs in with an address and its password (ACC-002), and answers the
/// token of the session that was opened (API-002).
///
/// It is counted against what its client may send like the form of the
/// sign-in page, and with it: both are sign-ins (SEC-004).
async fn sign_in(
    State(state): State<AppState>,
    client: Client,
    asked: Result<Json<Asked>, JsonRejection>,
) -> Response {
    let Ok(Json(asked)) = asked else {
        return told(StatusCode::BAD_REQUEST, NOT_UNDERSTOOD);
    };
    if let Err(refusal) = admitted(&state, throttle::Form::SignIn, client) {
        let answer = told(StatusCode::TOO_MANY_REQUESTS, &refusal.to_string());
        return too_many(&refusal, answer);
    }
    let signed_in = accounts::sign_in(&state, &asked.email, &asked.password, Utc::now()).await;
    match signed_in.map_err(refused) {
        Ok(signed_in) => opened(&state, &signed_in),
        Err(Ok((status, words))) => told(status, &words),
        Err(Err(response)) => response,
    }
}

/// The answer to a sign-in: the token, how long its session lasts at most,
/// and whose it is.
fn opened(state: &AppState, signed_in: &SignedIn) -> Response {
    let user = &signed_in.user;
    let answer = json!({
        "token": signed_in.token.expose(),
        "expires_in": accounts::session_lifetime(state).num_seconds(),
        "account": {
            "email": user.email,
            "administrator": user.role == user::Role::Administrator,
        },
    });
    (StatusCode::OK, NOT_KEPT, Json(answer)).into_response()
}

/// Ends the session of the request (ACC-002). Without one there is nothing
/// to end, and [`ApiUser`] has said so.
async fn sign_out(State(state): State<AppState>, ApiUser(current): ApiUser) -> Response {
    let ended = accounts::sign_out(&state, &current.user, current.token(), Utc::now()).await;
    match ended {
        Ok(()) => (StatusCode::NO_CONTENT, NOT_KEPT).into_response(),
        Err(error) => {
            tracing::error!(%error, "signing out");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The dashboard of the signed-in user (API-004).
async fn agents(State(state): State<AppState>, ApiUser(current): ApiUser) -> Response {
    match dashboard::told(&state, &current).await {
        Ok(dashboard) => (NOT_KEPT, Json(dashboard)).into_response(),
        Err(error) => {
            tracing::error!(%error, "reading the agents of an account");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, Method};
    use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};

    use super::*;
    use crate::{
        db::{
            entity::{agent, audit_event},
            testing,
        },
        testutil,
        web::session,
    };

    const PASSWORD: &str = "correct horse battery";
    const WRONG_PASSWORD: &str = "wrong horse battery";

    /// A service on an empty database, with the settings of the template.
    async fn service() -> AppState {
        AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..testutil::state()
        }
    }

    type Answer = (StatusCode, HeaderMap, String);

    async fn asked(state: &AppState, method: Method, path: &str, token: Option<&str>) -> Answer {
        testutil::send(state.clone(), testutil::json(method, path, token, None)).await
    }

    async fn signing_in(state: &AppState, email: &str, password: &str) -> Answer {
        let body = json!({ "email": email, "password": password });
        let request = testutil::json(Method::POST, "/app/v1/session", None, Some(&body));
        testutil::send(state.clone(), request).await
    }

    fn read(body: &str) -> Value {
        serde_json::from_str(body).unwrap_or_else(|error| panic!("{error}: {body}"))
    }

    /// Registers `email` and signs it in at the interface.
    async fn signed_in(state: &AppState, email: &str) -> String {
        accounts::register(state, email, PASSWORD, "", true, Utc::now())
            .await
            .unwrap();
        let (status, _, body) = signing_in(state, email, PASSWORD).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        read(&body)["token"].as_str().unwrap().to_owned()
    }

    /// API-001: the service says what it is to whoever asks, and no more.
    #[tokio::test]
    async fn the_service_tells_what_it_is_without_a_session() {
        let (status, _, body) = asked(&testutil::state(), Method::GET, "/app/v1", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(read(&body), json!({ "service": "ecnanib", "api": 1 }));
    }

    /// API-002: without a token there is no session, and the answer says so
    /// in words. No database is asked.
    #[tokio::test]
    async fn a_request_without_a_token_is_signed_out() {
        for (method, path) in [
            (Method::GET, "/app/v1/agents"),
            (Method::DELETE, "/app/v1/session"),
        ] {
            let (status, headers, body) = asked(&testutil::state(), method, path, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
            assert_eq!(headers[header::WWW_AUTHENTICATE], "Bearer");
            assert_eq!(read(&body), json!({ "error": "Sign in to go on." }));
        }
    }

    /// A sign-in that is no JSON is refused in words, and is not counted.
    #[tokio::test]
    async fn a_sign_in_that_is_not_json_is_refused() {
        let form = testutil::form("/app/v1/session", None, &[("email", "ada@example.com")]);
        let (status, _, body) = testutil::send(testutil::state(), form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(read(&body), json!({ "error": NOT_UNDERSTOOD }));

        let half = json!({ "email": "ada@example.com" });
        let request = testutil::json(Method::POST, "/app/v1/session", None, Some(&half));
        let (status, _, body) = testutil::send(testutil::state(), request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    /// SEC-005: the page of another site makes no browser sign in here.
    #[tokio::test]
    async fn a_sign_in_sent_from_another_site_is_refused() {
        let body = json!({ "email": "ada@example.com", "password": PASSWORD });
        let mut request = testutil::json(Method::POST, "/app/v1/session", None, Some(&body));
        let elsewhere = HeaderValue::from_static("cross-site");
        request.headers_mut().insert("sec-fetch-site", elsewhere);
        let (status, _, _) = testutil::send(testutil::state(), request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    /// `Bearer` is told in any case, and what follows it is the token.
    #[test]
    fn the_token_is_what_follows_bearer() {
        for (sent, found) in [
            (Some("Bearer abc"), Some("abc")),
            (Some("bearer abc"), Some("abc")),
            (Some("Bearer  abc "), Some("abc")),
            (Some("Bearer"), None),
            (Some("Bearer "), None),
            (Some("Basic abc"), None),
            (Some("abc"), None),
            (None, None),
        ] {
            let mut headers = HeaderMap::new();
            if let Some(sent) = sent {
                headers.insert(header::AUTHORIZATION, HeaderValue::from_static(sent));
            }
            assert_eq!(session::bearer(&headers), found, "{sent:?}");
        }
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// ACC-002, API-002, API-004: a sign-in answers a token, the token
    /// reads the dashboard of its account, and a sign-out ends it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_sign_in_opens_a_session_that_a_sign_out_ends() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";
        accounts::register(&state, email, PASSWORD, "", true, Utc::now())
            .await
            .unwrap();

        let (status, headers, body) = signing_in(&state, email, PASSWORD).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        // The token is told in the answer, and in no cookie.
        assert!(!headers.contains_key(header::SET_COOKIE));
        let answer = read(&body);
        let token = answer["token"].as_str().unwrap();
        assert_eq!(answer["expires_in"], 30 * 24 * 60 * 60);
        let account = json!({ "email": email, "administrator": false });
        assert_eq!(answer["account"], account);

        let (status, headers, body) =
            asked(&state, Method::GET, "/app/v1/agents", Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let dashboard = read(&body);
        assert_eq!(dashboard["account"]["email"], email);
        assert_eq!(dashboard["agents"], json!([]));
        assert_eq!(dashboard["worth"], json!([]));
        assert_eq!(dashboard["in_use"], json!({ "agents": 0, "of": 10 }));
        assert_eq!(dashboard["halted"], false);

        // The same session reads a page: it is one session, of one account.
        let (status, _, _) =
            testutil::send(state.clone(), testutil::page("/agents", Some(token))).await;
        assert_eq!(status, StatusCode::OK);

        let (status, _, _) = asked(&state, Method::DELETE, "/app/v1/session", Some(token)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _, _) = asked(&state, Method::GET, "/app/v1/agents", Some(token)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // SEC-009: both are on the trail.
        let trail = audit_event::Entity::find().all(&state.db).await.unwrap();
        let events: Vec<&str> = trail.iter().map(|event| event.action.as_str()).collect();
        assert!(events.contains(&"sign_in"), "{events:?}");
        assert!(events.contains(&"sign_out"), "{events:?}");
    }

    /// API-002: the cookie of a browser is no session here. The page of
    /// another site would have a browser send it along, and reads nothing.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_cookie_of_a_browser_is_no_session_of_the_interface() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let token = signed_in(&state, "ada@example.com").await;

        let with_cookie = testutil::page("/app/v1/agents", Some(&token));
        let (status, _, body) = testutil::send(state.clone(), with_cookie).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        // And a token in the header opens no page.
        let with_header = testutil::json(Method::GET, "/agents", Some(&token), None);
        let (status, headers, _) = testutil::send(state.clone(), with_header).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
    }

    /// API-003, SEC-004: a wrong password is refused in the words of the
    /// page, tells nothing of the account, and counts toward its lock.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_wrong_password_is_refused_in_words_and_counted() {
        const WRONG: &str = "The email address or the password is wrong.";

        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";
        signed_in(&state, email).await;

        for email in [email, "nobody@example.com"] {
            let (status, _, body) = signing_in(&state, email, WRONG_PASSWORD).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert_eq!(read(&body), json!({ "error": WRONG }));
        }
        let failures = state.settings.accounts.lockout_failures.get();
        for _ in 1..failures {
            signing_in(&state, email, WRONG_PASSWORD).await;
        }
        // Locked: not even the right password signs in.
        let (status, _, body) = signing_in(&state, email, PASSWORD).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
        let words = read(&body)["error"].as_str().unwrap().to_owned();
        assert!(words.starts_with("Too many failed attempts."), "{words}");
    }

    /// SEC-004: the sign-ins of the interface and those of the page are
    /// counted together against what a client may send. One more is refused
    /// without a look at it, and tells when to try again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_client_signs_in_so_often_and_no_more() {
        const HERE: &str = "203.0.113.7";

        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let limits = state.settings.accounts.rate_limits;
        let email = "ada@example.com";
        signed_in(&state, email).await;
        let from_here = |mut request: axum::http::Request<axum::body::Body>| {
            let here = HeaderValue::from_static(HERE);
            request.headers_mut().insert("x-forwarded-for", here);
            testutil::send(state.clone(), request)
        };
        let unknown = json!({ "email": "nobody@example.com", "password": WRONG_PASSWORD });
        let right = json!({ "email": email, "password": PASSWORD });
        let sign_in =
            |body: &Value| testutil::json(Method::POST, "/app/v1/session", None, Some(body));

        // One of them at the page: it counts with the others.
        let fields = [
            ("email", "nobody@example.com"),
            ("password", WRONG_PASSWORD),
        ];
        let (status, _, _) = from_here(testutil::form("/sign-in", None, &fields)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        for _ in 1..limits.sign_in.get() {
            let (status, _, _) = from_here(sign_in(&unknown)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let (status, headers, body) = from_here(sign_in(&right)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
        assert_eq!(headers[header::RETRY_AFTER], "900");
        let words = "Too many attempts from your network. Try again in 15 minutes.";
        assert_eq!(read(&body), json!({ "error": words }));
        // Another client still signs in.
        let (status, _, _) = testutil::send(state.clone(), sign_in(&right)).await;
        assert_eq!(status, StatusCode::OK);
    }

    /// ACC-004, API-004: the dashboard tells the agents of its user, as the
    /// page words them, and nothing of anybody else's.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_dashboard_tells_the_agents_of_its_user_alone() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let now = Utc::now();
        // Bob has an agent, and Ada is given one like it.
        let bob = testing::seed(&state.db, "bob", now).await;
        let token = signed_in(&state, "ada@example.com").await;
        let ada = accounts::signed_in(&state, &token, now).await.unwrap();
        let mut hers = bob.agent.clone().into_active_model();
        hers.id = sea_orm::NotSet;
        hers.user_id = Set(ada.unwrap().id);
        hers.name = Set("Swing".to_owned());
        let hers: agent::Model = hers.insert(&state.db).await.unwrap();

        let (status, _, body) = asked(&state, Method::GET, "/app/v1/agents", Some(&token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let dashboard = read(&body);
        let agents = dashboard["agents"].as_array().unwrap();
        assert_eq!(agents.len(), 1, "{body}");
        assert!(!body.contains("Scalper"), "{body}");
        let told = &agents[0];
        assert_eq!(told["id"], hers.id);
        assert_eq!(told["name"], "Swing");
        assert_eq!(told["pair"], "BTCUSDT");
        assert_eq!(told["market"], "futures");
        assert_eq!(told["leverage"], 5);
        assert_eq!(told["timeframe"], "15m");
        assert_eq!(told["mode"], "paper");
        assert_eq!(told["state"], "draft");
        assert_eq!(told["allocated"], "1,000.00");
        assert_eq!(told["holding"], Value::Null);
        assert_eq!(told["stage"], "Not started yet");
        assert_eq!(told["next"], Value::Null);
        assert_eq!(dashboard["in_use"]["agents"], 1);
        assert_eq!(dashboard["running"]["agents"], 0);
    }
}
