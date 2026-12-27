//! The programming interface (API-001 to API-005): what the Android app
//! asks the service (APP-001), in JSON, under `/app/v1`.
//!
//! Its addresses begin with `/app` and not with `/api`: those are the
//! addresses of Binance, and nothing outside the adapter of the exchange
//! names one, which a test of the adapter checks (EXC-001).
//!
//! It is the same service as the pages, and nothing is decided here: the
//! rules of an account are in [`accounts`], and what the dashboard and an
//! agent tell is read where their pages read it. So an account is locked, suspended and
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
//!   app could no longer read it gets a new version beside this one. What
//!   adds an address, as an agent of its own was added (API-005), changes no
//!   answer: an app that asks an older service for it is told 404.
//!
//! Every answer passes what every page passes: it is correlated and timed
//! (LOG-003, PRF-004), refused over plain HTTP (SEC-001), and refused when
//! the page of another site made a browser send it (SEC-005).

use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    account::{admitted, refused, too_many},
    agents::{detail, owned},
    dashboard,
    decisions::identifier,
    records::Tab,
    session::{ApiUser, Client},
};
use crate::{
    AppState,
    accounts::{self, SignedIn, throttle},
    agents::Refusal,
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
        .route("/app/v1/agents/{id}", get(agent))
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

/// Which records of an agent a request asks for, by the name of their tab on
/// its page.
#[derive(Deserialize)]
struct Of {
    records: Option<String>,
}

/// An agent of the signed-in user (API-005): what its page shows, with the
/// records that the request names, or with the first of them.
///
/// Another user's agent does not exist here, as on its page (ACC-004), and
/// neither does one that the address names by no number. Both are answered
/// in the same words, which tell nothing of whether there is such an agent.
async fn agent(
    State(state): State<AppState>,
    ApiUser(current): ApiUser,
    Path(named): Path<String>,
    of: Result<Query<Of>, QueryRejection>,
) -> Response {
    let no_agent = || told(StatusCode::NOT_FOUND, &Refusal::NoAgent.to_string());
    let Some(id) = identifier(&named) else {
        return no_agent();
    };
    // What names no records asks for the first, as it does at the page.
    let records = of.ok().and_then(|Query(of)| of.records);
    let tab = Tab::told(records.as_deref());
    let read = async {
        match owned(&state, &current, id).await? {
            Some(agent) => detail(&state, &current, &agent, tab).await.map(Some),
            None => Ok(None),
        }
    };
    match read.await {
        Ok(Some(agent)) => (NOT_KEPT, Json(agent)).into_response(),
        Ok(None) => no_agent(),
        Err(error) => {
            tracing::error!(%error, "reading an agent of an account");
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
            (Method::GET, "/app/v1/agents/1"),
            (Method::GET, "/app/v1/agents/nothing"),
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

    /// The user of [`testing::seed`] named `name`, signed in at the
    /// interface, with everything that is stored for them: an agent that
    /// holds a position, the cycle that opened it, and what it cost.
    async fn seeded(state: &AppState, name: &str) -> (testing::Seed, String) {
        let seed = testing::seed(&state.db, name, Utc::now()).await;
        let mut account = seed.user.clone().into_active_model();
        account.password_hash = Set(accounts::password::hash(PASSWORD).await.unwrap());
        account.update(&state.db).await.unwrap();
        let (status, _, body) = signing_in(state, &seed.user.email, PASSWORD).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = read(&body)["token"].as_str().unwrap().to_owned();
        (seed, token)
    }

    /// API-005: an agent is told as its page shows it, with the records
    /// that the request names. A time is a number, for the app to tell in
    /// the time zone of its device, and nothing is told that takes a price
    /// of now.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_is_told_with_the_records_that_are_asked_for() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let (seed, token) = seeded(&state, "bob").await;
        let at = seed.trade.opened_at.timestamp_millis();
        let address = format!("/app/v1/agents/{}", seed.agent.id);
        let asked_for = async |records: &str| {
            let address = format!("{address}{records}");
            let (status, headers, body) = asked(&state, Method::GET, &address, Some(&token)).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            read(&body)
        };

        // Without a name, the first: the position, and the orders that rest.
        let told = asked_for("").await;
        assert_eq!(told["id"], seed.agent.id);
        assert_eq!(told["name"], "Scalper");
        assert_eq!(told["pair"], "BTCUSDT");
        assert_eq!(told["market"], "futures");
        assert_eq!(told["leverage"], 5);
        assert_eq!(told["timeframe"], "15m");
        assert_eq!(told["mode"], "paper");
        assert_eq!(told["state"], "draft");
        assert_eq!(told["archived"], Value::Null);
        assert_eq!(told["next"], Value::Null);
        assert_eq!(told["holds"], json!({ "positions": 1, "orders": 0 }));
        // The cycle that asked somebody last, and its seven steps.
        assert_eq!(told["cycle"]["id"], seed.decision.id);
        assert_eq!(told["cycle"]["at"], at);
        assert_eq!(told["cycle"]["status"], "completed");
        assert_eq!(told["cycle"]["action"], "Open long");
        let steps = told["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 7, "{steps:?}");
        for step in steps {
            let state = step["state"].as_str().unwrap();
            let known = ["waiting", "running", "completed", "failed", "skipped"];
            assert!(known.contains(&state), "{step}");
            assert!(
                step["name"].is_string() && step["came"].is_string(),
                "{step}"
            );
        }
        let records = &told["records"];
        assert_eq!(records["of"], "positions");
        assert_eq!(records["orders"], json!([]));
        let position = &records["position"];
        assert_eq!(position["mode"], "paper");
        assert_eq!(position["long"], true);
        assert_eq!(position["quantity"], "0.015");
        assert_eq!(position["leverage"], 5);
        assert_eq!(position["opened"], at);
        assert!(position["margin"].is_string(), "{position}");
        assert_eq!(position["proposed"]["model"], "GPT fake");
        assert_eq!(position["proposed"]["provider"], "GPT");
        // When it was opened is a number, and not among the facts in UTC.
        let facts = position["facts"].as_array().unwrap();
        assert!(facts.iter().all(|fact| fact[0] != "Opened"), "{facts:?}");
        assert!(
            facts.iter().any(|fact| fact[0] == "Fees so far"),
            "{facts:?}"
        );
        assert!(!told.to_string().contains(" UTC\""), "{told}");

        let told = asked_for("?records=decisions").await;
        let records = &told["records"];
        assert_eq!(records["of"], "decisions");
        let decisions = records["decisions"].as_array().unwrap();
        assert_eq!(decisions.len(), 1, "{records}");
        assert_eq!(decisions[0]["id"], seed.decision.id);
        assert_eq!(decisions[0]["at"], at);
        assert_eq!(decisions[0]["mode"], "paper");
        assert_eq!(decisions[0]["status"], "completed");
        assert_eq!(decisions[0]["action"], "Open long");
        assert!(decisions[0]["why"].is_string());
        assert_eq!(decisions[0]["cost"], "$0.0123");

        // The position is open: no trade is closed yet.
        let told = asked_for("?records=trades").await;
        assert_eq!(told["records"], json!({ "of": "trades", "trades": [] }));

        let told = asked_for("?records=cost").await;
        let records = &told["records"];
        assert_eq!(records["of"], "cost");
        let periods = records["periods"].as_array().unwrap();
        assert_eq!(periods.len(), 4, "{records}");
        for period in periods {
            assert!(period["name"].is_string(), "{period}");
            assert!(period["figure"]["text"].is_string(), "{period}");
        }
        assert_eq!(records["by_provider"][0]["name"], "GPT");
        assert_eq!(records["by_provider"][0]["share"], 100);
        let budgets = records["budgets"].as_array().unwrap();
        assert_eq!(budgets.len(), 1, "{records}");
        assert_eq!(budgets[0]["name"], "Daily budget");
        assert!(budgets[0]["percent"].is_u64(), "{budgets:?}");
        let standing = budgets[0]["standing"].as_str().unwrap();
        assert!(
            ["within", "near", "over"].contains(&standing),
            "{budgets:?}"
        );

        let told = asked_for("?records=experience").await;
        let records = &told["records"];
        assert_eq!(records["of"], "experience");
        let members = records["members"].as_array().unwrap();
        assert_eq!(members.len(), 4, "{records}");
        let strategist = members
            .iter()
            .find(|member| member["role"] == "Strategist")
            .unwrap_or_else(|| panic!("{members:?}"));
        assert_eq!(strategist["model"]["name"], "GPT fake");
        assert_eq!(strategist["model"]["provider"], "GPT");
        assert!(strategist["measured"].is_string());
        assert_eq!(records["automatic"], false);

        // What names no records that are told is told the first: the
        // prompts and the settings of an agent are in its pages alone.
        for records in [
            "?records=settings",
            "?records=prompts",
            "?records=",
            "?records=a&records=b",
        ] {
            assert_eq!(asked_for(records).await["records"]["of"], "positions");
        }
    }

    /// ACC-004, API-003, API-005: another user's agent does not exist, and
    /// neither does one that an address names by no number. Both are told
    /// in the same words.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn another_users_agent_does_not_exist() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let (bob, his) = seeded(&state, "bob").await;
        let hers = signed_in(&state, "ada@example.com").await;
        let address = format!("/app/v1/agents/{}", bob.agent.id);

        let (status, _, body) = asked(&state, Method::GET, &address, Some(&his)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let nowhere = ["/app/v1/agents/0", "/app/v1/agents/x", "/app/v1/agents/1.5"];
        for address in [address.as_str()].into_iter().chain(nowhere) {
            let (status, headers, body) = asked(&state, Method::GET, address, Some(&hers)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{address}: {body}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            assert_eq!(read(&body), json!({ "error": "There is no such agent." }));
            assert!(!body.contains("Scalper"), "{body}");
        }
    }
}
