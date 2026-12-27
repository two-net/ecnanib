//! The pages of an account: sign-up, sign-in and password reset (ACC-001,
//! ACC-002), and the settings: the theme (THM-001), the motion (ANI-005), how
//! times are shown (UI-003), and the account part (ACC-002, ACC-006, ACC-007).
//!
//! Signing in leads to the dashboard (UI-005). Signing up takes a ticked
//! box: whoever registers accepts the terms of service and has read the
//! privacy notice, which the form links to (LEG-004).
//!
//! The rules are in [`accounts`]. A form is sent with POST, and what it
//! holds goes nowhere but there: a refused form comes back with the address
//! filled in, never with a password or a code.
//!
//! The three forms that need no session are rate-limited (SEC-004): each is
//! counted against what its client may send, before anything is done with
//! it.

use askama::Template;
use axum::{
    Form, Router,
    extract::{Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::Utc;
use sea_orm::PaginatorTrait;
use serde::Deserialize;

use super::{
    page,
    session::{self, Account, Client, CurrentUser},
};
use crate::{
    AppState,
    accounts::{self, Refusal, SignedIn, throttle},
    db::entity::{agent, credential, user},
    notifications,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sign-up", get(sign_up_page).post(sign_up))
        .route("/sign-in", get(sign_in_page).post(sign_in))
        .route("/sign-out", post(sign_out))
        .route("/reset-password", get(reset_page).post(reset))
        .route("/settings", get(settings_page))
        .route("/settings/display", post(change_display))
        .route("/settings/password", post(change_password))
        .route("/settings/recovery-code", post(renew_recovery_code))
        .route("/settings/administrator", post(claim_administrator))
        .route("/settings/delete-account", post(delete_account))
}

#[derive(Template)]
#[template(path = "sign_up.html")]
struct SignUpPage<'a> {
    account: Option<Account<'a>>,
    error: Option<String>,
    email: &'a str,
}

#[derive(Template)]
#[template(path = "sign_in.html")]
struct SignInPage<'a> {
    account: Option<Account<'a>>,
    error: Option<String>,
    email: &'a str,
}

#[derive(Template)]
#[template(path = "reset_password.html")]
struct ResetPage<'a> {
    account: Option<Account<'a>>,
    error: Option<String>,
    email: &'a str,
}

/// Shows a recovery code, once.
#[derive(Template)]
#[template(path = "recovery_code.html")]
struct RecoveryCodePage<'a> {
    account: Option<Account<'a>>,
    /// What just happened.
    occasion: &'a str,
    code: &'a str,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<&'static str>,
    error: Option<String>,
    email: &'a str,
    administrator: bool,
    /// The theme that the user chose (THM-001).
    theme: user::Theme,
    /// Whether animations follow the device or are off (ANI-005).
    motion: user::Motion,
    /// Times are shown in UTC, and not in the time zone of the browser
    /// (UI-003).
    utc: bool,
    /// The address is an Administrator's and the account has not taken the
    /// role yet.
    may_claim: bool,
    // What deleting the account stops and destroys.
    agents: u64,
    credentials: u64,
    deleted_accounts_days: u32,
}

#[derive(Template)]
#[template(path = "message.html")]
pub(super) struct MessagePage<'a> {
    pub(super) account: Option<Account<'a>>,
    pub(super) title: &'a str,
    pub(super) message: &'a str,
}

// The forms. None can be printed: each holds a secret.

#[derive(Deserialize)]
struct SignUpForm {
    email: String,
    password: String,
    #[serde(default)]
    sign_up_code: String,
    /// The terms of service are accepted, and the privacy notice is read
    /// (LEG-004). A box that is not ticked sends nothing.
    #[serde(default)]
    accept: String,
}

#[derive(Deserialize)]
struct SignInForm {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct ResetForm {
    email: String,
    recovery_code: String,
    password: String,
}

#[derive(Deserialize)]
struct ChangePasswordForm {
    current_password: String,
    new_password: String,
}

/// A form that is confirmed with the account's password.
#[derive(Deserialize)]
struct PasswordForm {
    password: String,
}

#[derive(Deserialize)]
struct ClaimForm {
    sign_up_code: String,
}

/// The theme, the motion, and how times are to be shown. A form that chooses
/// nothing of one sends nothing of it.
#[derive(Deserialize)]
struct DisplayForm {
    #[serde(default)]
    theme: String,
    #[serde(default)]
    motion: String,
    #[serde(default)]
    times: String,
}

/// What a settings form that was carried out leaves in the address of the
/// page it returns to.
#[derive(Deserialize)]
struct Done {
    done: Option<String>,
}

/// What to tell the user about an action that was not carried out. An error
/// that is not the user's to mend is logged and answered as it is.
pub(super) fn refused(error: accounts::Error) -> Result<(StatusCode, String), Response> {
    match error {
        accounts::Error::Refused(refusal) => {
            let status = match refusal {
                Refusal::Locked(_) | Refusal::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
                // ADM-001: the right password, and no way in.
                Refusal::Suspended(_) => StatusCode::FORBIDDEN,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            Ok((status, refusal.to_string()))
        }
        error => {
            tracing::error!(%error, "an account action failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

/// Counts a `form` that needs no session against what its `client` may
/// send (SEC-004). A form that is one too many is not looked at: it reaches
/// no account, and costs the service no password hash.
pub(super) fn admitted(
    state: &AppState,
    form: throttle::Form,
    client: Client,
) -> Result<(), Refusal> {
    let limits = &state.settings.accounts.rate_limits;
    state.throttle.admit(form, client.0, limits, Utc::now())
}

/// The `page` of a form that was one too many, which also tells a client
/// that is no browser when to try again.
pub(super) fn too_many(refusal: &Refusal, page: Response) -> Response {
    let Refusal::TooMany(minutes) = refusal else {
        return page;
    };
    let mut response = page;
    let seconds = HeaderValue::from(minutes.saturating_mul(60));
    response.headers_mut().insert(header::RETRY_AFTER, seconds);
    response
}

/// `response`, which also gives the browser the session that was opened.
fn with_session(state: &AppState, signed_in: &SignedIn, response: Response) -> Response {
    let cookie = session::cookie(signed_in.token.expose(), accounts::session_lifetime(state));
    with_cookie(cookie, response)
}

fn with_cookie(cookie: HeaderValue, mut response: Response) -> Response {
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

fn recovery_code_page(account: Account<'_>, occasion: &str, code: &str) -> Response {
    let page_of_code = RecoveryCodePage {
        account: Some(account),
        occasion,
        code,
    };
    page(StatusCode::OK, &page_of_code)
}

async fn sign_up_page() -> Response {
    let form = SignUpPage {
        account: None,
        error: None,
        email: "",
    };
    page(StatusCode::OK, &form)
}

async fn sign_up(
    State(state): State<AppState>,
    client: Client,
    Form(form): Form<SignUpForm>,
) -> Response {
    if let Err(refusal) = admitted(&state, throttle::Form::SignUp, client) {
        let form = SignUpPage {
            account: None,
            error: Some(refusal.to_string()),
            email: &form.email,
        };
        return too_many(&refusal, page(StatusCode::TOO_MANY_REQUESTS, &form));
    }
    let registered = accounts::register(
        &state,
        &form.email,
        &form.password,
        &form.sign_up_code,
        !form.accept.is_empty(),
        Utc::now(),
    )
    .await;
    match registered.map_err(refused) {
        Ok((signed_in, recovery_code)) => {
            // A new account has been told nothing yet, and has no agent.
            let account = Account::of(&signed_in.user, 0, &[]);
            let shown = recovery_code_page(
                account,
                "Your account is ready, and you are signed in.",
                recovery_code.expose(),
            );
            with_session(&state, &signed_in, shown)
        }
        Err(Ok((status, error))) => {
            let form = SignUpPage {
                account: None,
                error: Some(error),
                email: &form.email,
            };
            page(status, &form)
        }
        Err(Err(response)) => response,
    }
}

async fn sign_in_page() -> Response {
    let form = SignInPage {
        account: None,
        error: None,
        email: "",
    };
    page(StatusCode::OK, &form)
}

async fn sign_in(
    State(state): State<AppState>,
    client: Client,
    Form(form): Form<SignInForm>,
) -> Response {
    if let Err(refusal) = admitted(&state, throttle::Form::SignIn, client) {
        let form = SignInPage {
            account: None,
            error: Some(refusal.to_string()),
            email: &form.email,
        };
        return too_many(&refusal, page(StatusCode::TOO_MANY_REQUESTS, &form));
    }
    let signed_in = accounts::sign_in(&state, &form.email, &form.password, Utc::now()).await;
    match signed_in.map_err(refused) {
        // UI-005: to the dashboard.
        Ok(signed_in) => with_session(&state, &signed_in, Redirect::to("/agents").into_response()),
        Err(Ok((status, error))) => {
            let form = SignInPage {
                account: None,
                error: Some(error),
                email: &form.email,
            };
            page(status, &form)
        }
        Err(Err(response)) => response,
    }
}

/// Without a session there is nothing to end, and the answer is the same.
async fn sign_out(State(state): State<AppState>, current: Option<CurrentUser>) -> Response {
    if let Some(current) = current {
        let ended = accounts::sign_out(&state, &current.user, current.token(), Utc::now()).await;
        if let Err(error) = ended {
            tracing::error!(%error, "signing out");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }
    with_cookie(session::no_cookie(), Redirect::to("/").into_response())
}

async fn reset_page() -> Response {
    let form = ResetPage {
        account: None,
        error: None,
        email: "",
    };
    page(StatusCode::OK, &form)
}

async fn reset(
    State(state): State<AppState>,
    client: Client,
    Form(form): Form<ResetForm>,
) -> Response {
    if let Err(refusal) = admitted(&state, throttle::Form::ResetPassword, client) {
        let form = ResetPage {
            account: None,
            error: Some(refusal.to_string()),
            email: &form.email,
        };
        return too_many(&refusal, page(StatusCode::TOO_MANY_REQUESTS, &form));
    }
    let recovered = accounts::recover(
        &state,
        &form.email,
        &form.recovery_code,
        &form.password,
        Utc::now(),
    )
    .await;
    match recovered.map_err(refused) {
        Ok((signed_in, recovery_code)) => {
            // The code is shown this once, whatever else fails: the header
            // then tells of no unread notification, and of no market.
            let user = &signed_in.user;
            let unread = notifications::unread(&state.db, user.id).await;
            let unread = unread.unwrap_or_else(|error| {
                tracing::warn!(%error, "counting the unread notifications after a reset");
                0
            });
            let account = Account::of(user, unread, &[]);
            let shown = recovery_code_page(
                account,
                "Your password is changed, and you are signed in. Every other sign-in has ended. \
                 The recovery code you just used no longer works: this is your new one.",
                recovery_code.expose(),
            );
            with_session(&state, &signed_in, shown)
        }
        Err(Ok((status, error))) => {
            let form = ResetPage {
                account: None,
                error: Some(error),
                email: &form.email,
            };
            page(status, &form)
        }
        Err(Err(response)) => response,
    }
}

/// The settings of `current`, after an action that was carried out
/// (`notice`), one that was not (`error`), or neither.
async fn settings(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<&'static str>,
    error: Option<String>,
) -> Response {
    let agents = current.find::<agent::Entity>().count(&state.db);
    let credentials = current.find::<credential::Entity>().count(&state.db);
    let (agents, credentials) = match tokio::try_join!(agents, credentials) {
        Ok(counts) => counts,
        Err(error) => {
            tracing::error!(%error, "counting what an account owns");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let user = &current.user;
    let settings = SettingsPage {
        account: Some(current.account()),
        notice,
        error,
        email: &user.email,
        administrator: user.role == user::Role::Administrator,
        theme: user.theme,
        motion: user.motion,
        utc: user.times == user::Times::Utc,
        may_claim: accounts::may_claim_administrator(state, user),
        agents,
        credentials,
        deleted_accounts_days: state.settings.retention.deleted_accounts_days.get(),
    };
    page(status, &settings)
}

/// The settings again, after an action on them. One that was carried out
/// leads back to the page with `done`, so that reloading it repeats nothing.
async fn settings_after(
    state: &AppState,
    current: &CurrentUser,
    done: &'static str,
    outcome: Result<(), accounts::Error>,
) -> Response {
    match outcome.map_err(refused) {
        Ok(()) => Redirect::to(&format!("/settings?done={done}")).into_response(),
        Err(Ok((status, error))) => settings(state, current, status, None, Some(error)).await,
        Err(Err(response)) => response,
    }
}

async fn settings_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(done): Query<Done>,
) -> Response {
    // Only what is known is shown: nothing of the address reaches the page.
    let notice = match done.done.as_deref() {
        Some("password") => Some("Your password is changed. Every other sign-in has ended."),
        Some("administrator") => Some("This account is now an Administrator."),
        Some("display") => Some("The display settings are saved."),
        _ => None,
    };
    settings(&state, &current, StatusCode::OK, notice, None).await
}

async fn change_password(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(form): Form<ChangePasswordForm>,
) -> Response {
    let changed = accounts::change_password(
        &state,
        &current.user,
        current.token(),
        &form.current_password,
        &form.new_password,
        Utc::now(),
    )
    .await;
    settings_after(&state, &current, "password", changed).await
}

/// THM-001: the Dark, the Light or the System theme. ANI-005: animations as
/// the device asks, or none. UI-003: times in the user's local time zone, or
/// in UTC. What is no choice of one changes none of them.
async fn change_display(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(form): Form<DisplayForm>,
) -> Response {
    let theme = match form.theme.as_str() {
        "system" => Ok(user::Theme::System),
        "dark" => Ok(user::Theme::Dark),
        "light" => Ok(user::Theme::Light),
        _ => Err("Choose a theme."),
    };
    let motion = match form.motion.as_str() {
        "system" => Ok(user::Motion::System),
        "off" => Ok(user::Motion::Off),
        _ => Err("Choose whether animations play."),
    };
    let times = match form.times.as_str() {
        "local" => Ok(user::Times::Local),
        "utc" => Ok(user::Times::Utc),
        _ => Err("Choose how times are shown."),
    };
    let (theme, motion, times) = match (theme, motion, times) {
        (Ok(theme), Ok(motion), Ok(times)) => (theme, motion, times),
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return settings(&state, &current, status, None, Some(error.to_owned())).await;
        }
    };
    let now = Utc::now();
    let set = accounts::set_display(&state, &current.user, theme, motion, times, now).await;
    settings_after(&state, &current, "display", set).await
}

async fn renew_recovery_code(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(form): Form<PasswordForm>,
) -> Response {
    let renewed =
        accounts::renew_recovery_code(&state, &current.user, &form.password, Utc::now()).await;
    match renewed.map_err(refused) {
        Ok(recovery_code) => recovery_code_page(
            current.account(),
            "This is your new recovery code. The one before it no longer works.",
            recovery_code.expose(),
        ),
        Err(Ok((status, error))) => settings(&state, &current, status, None, Some(error)).await,
        Err(Err(response)) => response,
    }
}

async fn claim_administrator(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(form): Form<ClaimForm>,
) -> Response {
    let claimed =
        accounts::claim_administrator(&state, &current.user, &form.sign_up_code, Utc::now()).await;
    settings_after(&state, &current, "administrator", claimed).await
}

async fn delete_account(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(form): Form<PasswordForm>,
) -> Response {
    let deleted = accounts::delete(&state, &current.user, &form.password, Utc::now()).await;
    match deleted.map_err(refused) {
        Ok(()) => {
            let days = state.settings.retention.deleted_accounts_days;
            let message = format!(
                "Your agents are stopped, and your stored credentials, your email address and \
                 your password are gone. What is left of your records is removed within {days} \
                 days."
            );
            let gone = MessagePage {
                account: None,
                title: "Your account is deleted",
                message: &message,
            };
            with_cookie(session::no_cookie(), page(StatusCode::OK, &gone))
        }
        Err(Ok((status, error))) => settings(&state, &current, status, None, Some(error)).await,
        Err(Err(response)) => response,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::HeaderMap;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    use super::*;
    use crate::{
        config::{LogFormat, LogLevel, Settings},
        db::{entity::audit_event, testing},
        logging, testutil,
    };

    // These tests need the database of `config.toml`:
    // `cargo test -- --ignored`

    const PASSWORD: &str = "correct horse battery";
    const OTHER_PASSWORD: &str = "staple battery horse";
    const WRONG_PASSWORD: &str = "wrong horse battery";
    /// What the settings say once the Display form is carried out.
    const SAVED: &str = r#"<p class="notice" role="status">The display settings are saved.</p>"#;

    /// A service on an empty database, with the settings of the template.
    async fn service() -> AppState {
        AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..testutil::state()
        }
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

    /// Signs up at the page and returns the session token and the recovery
    /// code.
    async fn signed_up(state: &AppState, email: &str) -> (String, String) {
        let fields = [("email", email), ("password", PASSWORD), testutil::ACCEPTED];
        let (status, headers, body) = post(state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        (
            testutil::session_token(&headers).unwrap(),
            shown_code(&body),
        )
    }

    /// The recovery code that a page shows.
    fn shown_code(page: &str) -> String {
        let (_, rest) = page.split_once("<code>").expect("a page with a code");
        let (code, _) = rest.split_once("</code>").unwrap();
        assert_eq!(code.len(), 39, "{code}");
        code.to_owned()
    }

    async fn user_id(state: &AppState, email: &str) -> i64 {
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap();
        user.expect("the account exists").id
    }

    /// LEG-004: the form of an account is carried out only with the box
    /// that accepts the terms of service and the privacy notice. A browser
    /// does not send the form without it, and a client that does is told
    /// why there is no account. With the box, when the two were accepted is
    /// kept on the account and in the audit trail.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_visitor_signs_up_only_with_the_terms_accepted() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let db = &state.db;
        let email = "ada@example.com";
        const REASON: &str =
            "Accept the terms of service and the privacy notice to create an account.";
        const BOX: &str = r#"<input type="checkbox" name="accept" value="yes" required>"#;

        // No box, and a box that says nothing.
        for fields in [
            vec![("email", email), ("password", PASSWORD)],
            vec![("email", email), ("password", PASSWORD), ("accept", "")],
        ] {
            let (status, headers, body) = post(&state, "/sign-up", None, &fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{fields:?}");
            assert!(!headers.contains_key(header::SET_COOKIE), "{fields:?}");
            let error = format!(r#"<p class="error" role="alert">{REASON}</p>"#);
            assert!(body.contains(&error), "{body}");
            // The form comes back with the address, and with the box to
            // tick: it is never ticked for the user.
            assert!(body.contains("value=\"ada@example.com\""), "{body}");
            assert_eq!(body.matches(BOX).count(), 1, "{body}");
            assert!(!body.contains(PASSWORD), "{body}");
        }
        assert_eq!(user::Entity::find().count(db).await.unwrap(), 0);
        assert_eq!(audit_event::Entity::find().count(db).await.unwrap(), 0);

        // With it.
        let before = Utc::now();
        let (token, _) = signed_up(&state, email).await;
        let after = Utc::now();
        let account = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(db)
            .await
            .unwrap()
            .expect("the account exists");
        let accepted_at = account.terms_accepted_at.expect("the terms were accepted");
        // The database keeps a time to the microsecond.
        let second = chrono::TimeDelta::seconds(1);
        assert!(
            before - second <= accepted_at && accepted_at <= after + second,
            "{accepted_at}"
        );
        assert_eq!(accepted_at, account.created_at);
        let accepted = audit_event::Entity::find()
            .filter(audit_event::Column::Action.eq("terms_accepted"))
            .all(db)
            .await
            .unwrap();
        assert_eq!(accepted.len(), 1, "{accepted:?}");
        assert_eq!(accepted[0].actor_user_id, Some(account.id));
        assert_eq!(accepted[0].occurred_at, accepted_at);

        // A signed-in user is asked nothing more: no page holds the box.
        for path in ["/", "/settings"] {
            let (status, _, body) = get(&state, path, Some(&token)).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(!body.contains("name=\"accept\""), "{path}: {body}");
        }
    }

    /// ACC-001, ACC-002: register, sign in and sign out, at the pages.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_visitor_signs_up_signs_in_and_signs_out() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";

        // Sign-up signs in, and shows the recovery code.
        let fields = [
            ("email", " Ada@Example.com"),
            ("password", PASSWORD),
            testutil::ACCEPTED,
        ];
        let (status, headers, body) = post(&state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = testutil::session_token(&headers).unwrap();
        let cookie = headers[header::SET_COOKIE].to_str().unwrap();
        assert!(
            cookie.ends_with("; Max-Age=2592000; Path=/; Secure; HttpOnly; SameSite=Lax"),
            "{cookie}"
        );
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        shown_code(&body);
        assert!(body.contains("It is shown this once."), "{body}");
        assert!(!body.contains(PASSWORD), "{body}");

        // Every page knows the user now.
        let (status, _, body) = get(&state, "/", Some(&token)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("<p class=\"who\">ada@example.com</p>"),
            "{body}"
        );
        assert!(body.contains("action=\"/sign-out\""), "{body}");
        assert!(!body.contains("/sign-up"), "{body}");
        let (status, headers, body) = get(&state, "/settings", Some(&token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(body.contains("<dd>ada@example.com</dd>"), "{body}");
        assert!(body.contains("<dd>User</dd>"), "{body}");
        assert!(body.contains("Your agents are stopped: 0 now."), "{body}");
        assert!(body.contains("removed within 30 days"), "{body}");
        assert!(!body.contains("Administrator"), "{body}");

        // A form that is refused comes back with the address, and with no
        // secret.
        let fields = [
            ("email", email),
            ("password", OTHER_PASSWORD),
            testutil::ACCEPTED,
        ];
        let (status, headers, body) = post(&state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body.contains("This address cannot be registered."),
            "{body}"
        );
        assert!(body.contains("value=\"ada@example.com\""), "{body}");
        assert!(!body.contains(OTHER_PASSWORD), "{body}");
        assert!(!headers.contains_key(header::SET_COOKIE));
        let fields = [
            ("email", "bob@example.com"),
            ("password", "hunter2"),
            testutil::ACCEPTED,
        ];
        let (status, _, body) = post(&state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body.contains("A password has 12 to 128 characters."),
            "{body}"
        );
        assert!(!body.contains("hunter2"), "{body}");

        // Signed out, the token opens nothing.
        let (status, headers, _) = post(&state, "/sign-out", Some(&token), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/");
        assert_eq!(testutil::session_token(&headers), None);
        let (status, headers, _) = get(&state, "/settings", Some(&token)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        let (_, _, body) = get(&state, "/", Some(&token)).await;
        assert!(!body.contains(email), "{body}");

        // Sign-in. What is typed into the form is shown as text (SEC-005).
        let fields = [("email", email), ("password", WRONG_PASSWORD)];
        let (status, headers, body) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body.contains("The email address or the password is wrong."),
            "{body}"
        );
        assert!(!headers.contains_key(header::SET_COOKIE));
        let markup = "\"><script>alert(1)</script>";
        let fields = [("email", markup), ("password", PASSWORD)];
        let (status, _, body) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!body.contains("<script>"), "{body}");

        let fields = [("email", email), ("password", PASSWORD)];
        let (status, headers, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        // UI-005: signing in leads to the dashboard.
        assert_eq!(headers[header::LOCATION], "/agents");
        let again = testutil::session_token(&headers).unwrap();
        assert_ne!(again, token);
        let (status, _, _) = get(&state, "/settings", Some(&again)).await;
        assert_eq!(status, StatusCode::OK);

        // SEC-004: after five failures in a row the account is locked, and
        // says for how long.
        let fields = [("email", email), ("password", WRONG_PASSWORD)];
        for _ in 0..4 {
            let (status, _, _) = post(&state, "/sign-in", None, &fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let (status, _, body) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(
            body.contains("Too many failed attempts. Try again in 15 minutes."),
            "{body}"
        );
        let fields = [("email", email), ("password", PASSWORD)];
        let (status, headers, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(!headers.contains_key(header::SET_COOKIE));
    }

    /// SEC-004: a client sends so many sign-in, sign-up and password-reset
    /// forms in a window, whatever they hold. One more is refused without a
    /// look at it, and tells when to try again. Each kind is counted by
    /// itself, and so is each client: the address that the proxy tells.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_client_sends_so_many_forms_and_no_more() {
        const HERE: &str = "203.0.113.7";
        const ELSEWHERE: &str = "203.0.113.8";
        const TOO_MANY: &str = "Too many attempts from your network. Try again in 15 minutes.";

        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let limits = state.settings.accounts.rate_limits;
        assert_eq!(limits.window_minutes.get(), 15);
        let email = "ada@example.com";
        accounts::register(&state, email, PASSWORD, "", true, Utc::now())
            .await
            .unwrap();
        // A form as the proxy passes it on, from the client it names.
        let sent = async |from: &str, path: &str, fields: &[(&str, &str)]| {
            let mut form = testutil::form(path, None, fields);
            let from = HeaderValue::from_str(from).unwrap();
            form.headers_mut().insert("x-forwarded-for", from);
            testutil::send(state.clone(), form).await
        };
        let refused = |(status, headers, body): (StatusCode, HeaderMap, String)| {
            assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
            assert!(body.contains(TOO_MANY), "{body}");
            // At most the whole window, in seconds.
            let after: u32 = headers[header::RETRY_AFTER]
                .to_str()
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(after, 900);
            assert!(!headers.contains_key(header::SET_COOKIE));
            body
        };

        // Sign-in: wrong or right, each form counts.
        let unknown = [
            ("email", "nobody@example.com"),
            ("password", WRONG_PASSWORD),
        ];
        let right = [("email", email), ("password", PASSWORD)];
        for _ in 1..limits.sign_in.get() {
            let (status, _, _) = sent(HERE, "/sign-in", &unknown).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let (status, headers, _) = sent(HERE, "/sign-in", &right).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert!(testutil::session_token(&headers).is_some());
        // One more, and not even the right password opens a session.
        let body = refused(sent(HERE, "/sign-in", &right).await);
        assert!(body.contains("value=\"ada@example.com\""), "{body}");
        assert!(!body.contains(PASSWORD), "{body}");
        refused(sent(HERE, "/sign-in", &unknown).await);
        // What the client writes before the proxy's word changes nothing.
        let dressed = format!("{ELSEWHERE}, {HERE}");
        refused(sent(&dressed, "/sign-in", &right).await);
        // The account is not locked by it: another client signs in to it,
        // and so does a form that came through no proxy.
        let (status, _, _) = sent(ELSEWHERE, "/sign-in", &right).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (status, _, _) = post(&state, "/sign-in", None, &right).await;
        assert_eq!(status, StatusCode::SEE_OTHER);

        // Each kind is counted by itself: the client still signs up. A form
        // that is refused for what it holds counts like any other.
        let short = [
            ("email", "bob@example.com"),
            ("password", "hunter2"),
            testutil::ACCEPTED,
        ];
        for _ in 0..limits.sign_up.get() {
            let (status, _, _) = sent(HERE, "/sign-up", &short).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let accounts_before = user::Entity::find().count(&state.db).await.unwrap();
        let good = [
            ("email", "bob@example.com"),
            ("password", PASSWORD),
            testutil::ACCEPTED,
        ];
        let body = refused(sent(HERE, "/sign-up", &good).await);
        assert!(body.contains("value=\"bob@example.com\""), "{body}");
        // No account was made of it.
        let accounts_after = user::Entity::find().count(&state.db).await.unwrap();
        assert_eq!(accounts_after, accounts_before);
        let (status, _, body) = sent(ELSEWHERE, "/sign-up", &good).await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // Password reset. For no account: five failures would lock one,
        // which is told in the same way and is another matter.
        let wrong = [
            ("email", "nobody@example.com"),
            ("recovery_code", "0000-0000"),
            ("password", OTHER_PASSWORD),
        ];
        for _ in 0..limits.password_reset.get() {
            let (status, _, _) = sent(HERE, "/reset-password", &wrong).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let body = refused(sent(HERE, "/reset-password", &wrong).await);
        assert!(!body.contains("0000-0000"), "{body}");
        let (status, _, _) = sent(ELSEWHERE, "/reset-password", &wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        // The forms themselves are still read, and so is every other page:
        // only what is sent is counted.
        for path in ["/sign-in", "/sign-up", "/reset-password", "/"] {
            let mut page = testutil::page(path, None);
            let from = HeaderValue::from_static(HERE);
            page.headers_mut().insert("x-forwarded-for", from);
            let (status, _, _) = testutil::send(state.clone(), page).await;
            assert_eq!(status, StatusCode::OK, "{path}");
        }
    }

    /// ACC-002: reset a forgotten password, at the page.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_forgotten_password_is_reset_with_the_recovery_code() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";
        let (token, code) = signed_up(&state, email).await;

        let wrong = [
            ("email", email),
            ("recovery_code", "0000-0000"),
            ("password", OTHER_PASSWORD),
        ];
        let (status, headers, body) = post(&state, "/reset-password", None, &wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body.contains("The email address or the recovery code is wrong."),
            "{body}"
        );
        assert!(body.contains("value=\"ada@example.com\""), "{body}");
        assert!(!body.contains("0000-0000"), "{body}");
        assert!(!headers.contains_key(header::SET_COOKIE));

        let right = [
            ("email", email),
            ("recovery_code", code.as_str()),
            ("password", OTHER_PASSWORD),
        ];
        let (status, headers, body) = post(&state, "/reset-password", None, &right).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_ne!(shown_code(&body), code);
        assert!(!body.contains(OTHER_PASSWORD), "{body}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");

        // The session from before has ended, and a new one is open.
        let (status, _, _) = get(&state, "/settings", Some(&token)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let new_token = testutil::session_token(&headers).unwrap();
        let (status, _, _) = get(&state, "/settings", Some(&new_token)).await;
        assert_eq!(status, StatusCode::OK);

        // The code is used up, and the new password is the password.
        let (status, _, _) = post(&state, "/reset-password", None, &right).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let fields = [("email", email), ("password", PASSWORD)];
        let (status, _, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let fields = [("email", email), ("password", OTHER_PASSWORD)];
        let (status, _, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }

    /// ACC-002, ACC-006, ACC-007: the account part of the settings.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_settings_change_and_delete_the_account() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "late@example.com";
        let (token, code) = signed_up(&state, email).await;
        let token = Some(token.as_str());

        // The password.
        let wrong = [
            ("current_password", WRONG_PASSWORD),
            ("new_password", OTHER_PASSWORD),
        ];
        let (status, _, body) = post(&state, "/settings/password", token, &wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body.contains("<p class=\"error\" role=\"alert\">The password is wrong.</p>"),
            "{body}"
        );
        assert!(body.contains("<dd>late@example.com</dd>"), "{body}");
        let right = [
            ("current_password", PASSWORD),
            ("new_password", OTHER_PASSWORD),
        ];
        let (status, headers, _) = post(&state, "/settings/password", token, &right).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/settings?done=password");
        let (status, _, body) = get(&state, "/settings?done=password", token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Your password is changed."), "{body}");
        // The page says only what it knows.
        let (_, _, body) = get(&state, "/settings?done=%3Cb%3Ehunter2%3C%2Fb%3E", token).await;
        assert!(!body.contains("hunter2"), "{body}");
        assert!(!body.contains("class=\"notice\""), "{body}");

        // A new recovery code.
        let password = [("password", OTHER_PASSWORD)];
        let (status, headers, body) =
            post(&state, "/settings/recovery-code", token, &password).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_ne!(shown_code(&body), code);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        let (status, _, body) = post(
            &state,
            "/settings/recovery-code",
            token,
            &[("password", PASSWORD)],
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!body.contains("<code>"), "{body}");

        // The Administrator role is offered to a listed address only, and
        // taken with the sign-up code.
        let (_, _, body) = get(&state, "/settings", token).await;
        assert!(!body.contains("/settings/administrator"), "{body}");
        let claim = [("sign_up_code", testutil::SIGN_UP_CODE)];
        let (status, _, _) = post(&state, "/settings/administrator", token, &claim).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let listed = testutil::config_text().replace(
            "emails = [\"admin@example.com\"]",
            "emails = [\"admin@example.com\", \"late@example.com\"]",
        );
        let state = AppState {
            settings: Arc::new(Settings::parse(&listed).unwrap()),
            ..state
        };
        let (_, _, body) = get(&state, "/settings", token).await;
        assert!(
            body.contains("action=\"/settings/administrator\""),
            "{body}"
        );
        assert!(body.contains("<dd>User</dd>"), "{body}");
        let wrong = [("sign_up_code", "wrong-code-wrong-code")];
        let (status, _, body) = post(&state, "/settings/administrator", token, &wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(body.contains("The code is wrong"), "{body}");
        let (status, headers, _) = post(&state, "/settings/administrator", token, &claim).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/settings?done=administrator");
        let (_, _, body) = get(&state, "/settings?done=administrator", token).await;
        assert!(body.contains("<dd>Administrator</dd>"), "{body}");
        assert!(
            body.contains("This account is now an Administrator."),
            "{body}"
        );
        assert!(
            !body.contains("action=\"/settings/administrator\""),
            "{body}"
        );

        // Deletion takes the password, and leaves nothing to sign in to.
        let id = user_id(&state, email).await;
        let wrong = [("password", WRONG_PASSWORD)];
        let (status, _, _) = post(&state, "/settings/delete-account", token, &wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, headers, body) =
            post(&state, "/settings/delete-account", token, &password).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Your account is deleted"), "{body}");
        assert!(body.contains("removed within 30 days"), "{body}");
        assert_eq!(testutil::session_token(&headers), None);
        assert!(headers.contains_key(header::SET_COOKIE));

        let (status, _, _) = get(&state, "/settings", token).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let fields = [("email", email), ("password", OTHER_PASSWORD)];
        let (status, _, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let gone = user::Entity::find_by_id(id).one(&state.db).await.unwrap();
        let gone = gone.unwrap();
        assert_eq!(gone.email, format!("deleted-{id}"));
        assert!(gone.deleted_at.is_some());
    }

    /// LOG-004, ACC-001, MNT-001: a password, a recovery code, the sign-up
    /// code and a session token are in no entry of the log, at the most
    /// verbose level and though the log does not know them as secrets:
    /// through sign-up, sign-in, a change and a reset of the password, a new
    /// recovery code and the claim of the Administrator role, and where
    /// each of them is refused.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_password_and_a_code_reach_no_log() {
        const RESET_PASSWORD: &str = "battery staple correct";
        const WRONG_CODE: &str = "wrong-recovery-code-0123";
        const WRONG_SIGN_UP_CODE: &str = "wrong-code-wrong-code";
        let _turn = testing::TURN.lock().await;
        let email = "ada@example.com";
        let state = service().await;
        // The same service, once the operator has listed the address as an
        // Administrator's.
        let listed = testutil::config_text().replace(
            "emails = [\"admin@example.com\"]",
            "emails = [\"admin@example.com\", \"ada@example.com\"]",
        );
        let listed = AppState {
            settings: Arc::new(Settings::parse(&listed).unwrap()),
            ..state.clone()
        };

        // Everything is logged, and nothing here is a secret that the log
        // would know to mask.
        let mut settings = testutil::settings().logging;
        settings.level = LogLevel(tracing::Level::TRACE);
        let (subscriber, lines) = logging::testing::capture(&settings, LogFormat::Json, &[]);
        // The test runs on one thread, so this covers every request.
        let _logging = tracing::subscriber::set_default(subscriber);
        tracing::callsite::rebuild_interest_cache();

        let mut requests = 0;
        let mut sent =
            async |state: &AppState, path: &str, token: Option<&str>, fields: &[(&str, &str)]| {
                requests += 1;
                let (status, headers, body) = post(state, path, token, fields).await;
                (status, testutil::session_token(&headers), body)
            };
        let (ok, refused) = (StatusCode::OK, StatusCode::UNPROCESSABLE_ENTITY);
        let done = StatusCode::SEE_OTHER;

        // Sign-up, and once more with the same address.
        let fields = [("email", email), ("password", PASSWORD), testutil::ACCEPTED];
        let (status, first, body) = sent(&state, "/sign-up", None, &fields).await;
        assert_eq!(status, ok, "{body}");
        let (first, first_code) = (first.unwrap(), shown_code(&body));
        let fields = [
            ("email", email),
            ("password", OTHER_PASSWORD),
            testutil::ACCEPTED,
        ];
        assert_eq!(sent(&state, "/sign-up", None, &fields).await.0, refused);
        // Sign-in.
        let fields = [("email", email), ("password", WRONG_PASSWORD)];
        assert_eq!(sent(&state, "/sign-in", None, &fields).await.0, refused);
        let fields = [("email", email), ("password", PASSWORD)];
        let (status, second, _) = sent(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, done);
        let second = second.unwrap();
        let token = Some(second.as_str());
        // A change of the password.
        let fields = [
            ("current_password", WRONG_PASSWORD),
            ("new_password", OTHER_PASSWORD),
        ];
        assert_eq!(
            sent(&state, "/settings/password", token, &fields).await.0,
            refused
        );
        let fields = [
            ("current_password", PASSWORD),
            ("new_password", OTHER_PASSWORD),
        ];
        assert_eq!(
            sent(&state, "/settings/password", token, &fields).await.0,
            done
        );
        // A new recovery code.
        let fields = [("password", PASSWORD)];
        let (status, ..) = sent(&state, "/settings/recovery-code", token, &fields).await;
        assert_eq!(status, refused);
        let fields = [("password", OTHER_PASSWORD)];
        let (status, _, body) = sent(&state, "/settings/recovery-code", token, &fields).await;
        assert_eq!(status, ok, "{body}");
        let second_code = shown_code(&body);
        // The claim of the Administrator role.
        let fields = [("sign_up_code", WRONG_SIGN_UP_CODE)];
        let (status, ..) = sent(&listed, "/settings/administrator", token, &fields).await;
        assert_eq!(status, refused);
        let fields = [("sign_up_code", testutil::SIGN_UP_CODE)];
        let (status, ..) = sent(&listed, "/settings/administrator", token, &fields).await;
        assert_eq!(status, done);
        // A reset of the password.
        let fields = [
            ("email", email),
            ("recovery_code", WRONG_CODE),
            ("password", RESET_PASSWORD),
        ];
        assert_eq!(
            sent(&state, "/reset-password", None, &fields).await.0,
            refused
        );
        let fields = [
            ("email", email),
            ("recovery_code", second_code.as_str()),
            ("password", RESET_PASSWORD),
        ];
        let (status, third, body) = sent(&state, "/reset-password", None, &fields).await;
        assert_eq!(status, ok, "{body}");
        let (third, third_code) = (third.unwrap(), shown_code(&body));
        assert_eq!(sent(&state, "/sign-out", Some(&third), &[]).await.0, done);

        // Every request was logged, and what happened to the account too.
        let entries = lines.json();
        let served = |entry: &&serde_json::Value| entry["message"] == "request served";
        assert_eq!(entries.iter().filter(served).count(), requests);
        let audited = |action: &str| entries.iter().any(|entry| entry["action"] == action);
        assert!(audited("sign_in") && audited("sign_out"), "{entries:?}");
        let secrets = [
            PASSWORD,
            OTHER_PASSWORD,
            WRONG_PASSWORD,
            RESET_PASSWORD,
            WRONG_CODE,
            WRONG_SIGN_UP_CODE,
            testutil::SIGN_UP_CODE,
            &first_code,
            &second_code,
            &third_code,
            &first,
            &second,
            &third,
            email,
        ];
        for line in lines.all() {
            for secret in secrets {
                // As it is, and as a form sends it.
                for written in [secret.to_owned(), secret.replace(' ', "+")] {
                    assert!(!line.contains(&written), "{written}: {line}");
                }
            }
        }
    }

    /// LOG-003: the entries of a signed-in user's request carry the user.
    /// UI-003: times are told in the user's local time zone, with the
    /// option to tell them in UTC. The choice is the account's: every page
    /// carries it, for the script that rewrites the times.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_chooses_how_times_are_shown() {
        const LOCAL: &str = r#"<input type="radio" name="times" value="local""#;
        const UTC: &str = r#"<input type="radio" name="times" value="utc""#;
        const IN_UTC: &str = r#"<html lang="en" data-times="utc">"#;

        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let (token, _) = signed_up(&state, "ada@example.com").await;
        let token = Some(token.as_str());
        let email = "ada@example.com";
        let times = |state: AppState| async move {
            let id = user_id(&state, email).await;
            let user = user::Entity::find_by_id(id).one(&state.db).await;
            user.unwrap().unwrap().times
        };

        // A new account is told times in its own time zone.
        assert_eq!(times(state.clone()).await, user::Times::Local);
        let (_, _, page) = get(&state, "/settings", token).await;
        assert!(page.contains(r#"<h2 id="display">Display</h2>"#), "{page}");
        assert!(
            page.contains(r#"<form method="post" action="/settings/display" class="set">"#),
            "{page}"
        );
        assert!(page.contains(&format!("{LOCAL} checked>")), "{page}");
        assert!(page.contains(&format!("{UTC}>")), "{page}");
        assert!(page.contains(r#"<html lang="en">"#), "{page}");
        // Without the script a page is in UTC, and says so. It leads to
        // the choice.
        assert!(
            page.contains(
                r##"<span id="zone">Times are in UTC.</span> <a href="/settings#display">Change how times are shown</a>"##
            ),
            "{page}"
        );

        // In UTC: every page of the account says so from then on.
        let utc = [("theme", "system"), ("motion", "system"), ("times", "utc")];
        let (status, headers, _) = post(&state, "/settings/display", token, &utc).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/settings?done=display");
        assert_eq!(times(state.clone()).await, user::Times::Utc);
        let (_, _, page) = get(&state, "/settings?done=display", token).await;
        assert!(page.contains(SAVED), "{page}");
        assert!(page.contains(&format!("{UTC} checked>")), "{page}");
        assert!(page.contains(&format!("{LOCAL}>")), "{page}");
        for path in ["/settings", "/agents", "/notifications", "/"] {
            let (_, _, page) = get(&state, path, token).await;
            assert!(page.contains(IN_UTC), "{path}: {page}");
        }
        // A visitor has no such choice.
        let (_, _, page) = get(&state, "/sign-in", None).await;
        assert!(!page.contains("data-times"), "{page}");

        // What is no choice changes nothing, and says so.
        for fields in [
            &[("theme", "system"), ("motion", "system"), ("times", "moon")][..],
            &[("theme", "system"), ("motion", "system")],
        ] {
            let (status, _, page) = post(&state, "/settings/display", token, fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                page.contains(r#"<p class="error" role="alert">Choose how times are shown.</p>"#),
                "{page}"
            );
            assert!(!page.contains("moon"), "{page}");
            assert_eq!(times(state.clone()).await, user::Times::Utc);
        }

        // Back to the time zone of the browser.
        let local = [
            ("theme", "system"),
            ("motion", "system"),
            ("times", "local"),
        ];
        let (status, headers, _) = post(&state, "/settings/display", token, &local).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/settings?done=display");
        assert_eq!(times(state.clone()).await, user::Times::Local);
        let (_, _, page) = get(&state, "/settings?done=display", token).await;
        assert!(page.contains(SAVED), "{page}");
        assert!(page.contains(&format!("{LOCAL} checked>")), "{page}");
        assert!(!page.contains("data-times"), "{page}");

        // ACC-004: nobody chooses without a session.
        let (status, headers, _) = post(&state, "/settings/display", None, &utc).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(times(state.clone()).await, user::Times::Local);
    }

    /// THM-001: a user chooses the Dark, the Light or the System theme.
    /// THM-002: a new account has System, and its pages follow the device.
    /// THM-003: the choice is the account's. Every page of it is written in
    /// the theme, so that it is drawn in it from the start, at every
    /// sign-in.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_chooses_a_theme() {
        const SYSTEM: &str = r#"<input type="radio" name="theme" value="system""#;
        const DARK: &str = r#"<input type="radio" name="theme" value="dark""#;
        const LIGHT: &str = r#"<input type="radio" name="theme" value="light""#;
        const NO_THEME: &str = r#"<html lang="en">"#;
        const FOLLOWS: &str = r#"<meta name="color-scheme" content="light dark">"#;

        async fn theme(state: &AppState, email: &str) -> user::Theme {
            let id = user_id(state, email).await;
            let user = user::Entity::find_by_id(id).one(&state.db).await;
            user.unwrap().unwrap().theme
        }

        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";
        let (first, _) = signed_up(&state, email).await;
        let token = Some(first.as_str());

        // A new account has System: its pages follow the device.
        assert_eq!(theme(&state, email).await, user::Theme::System);
        let (_, _, page) = get(&state, "/settings", token).await;
        assert!(page.contains("<legend>Theme</legend>"), "{page}");
        assert!(page.contains(&format!("{SYSTEM} checked>")), "{page}");
        assert!(page.contains(&format!("{DARK}>")), "{page}");
        assert!(page.contains(&format!("{LIGHT}>")), "{page}");
        assert!(page.contains(NO_THEME), "{page}");
        assert!(page.contains(FOLLOWS), "{page}");

        // Dark, then Light: every page of the account is written in it.
        for (chosen, stored, radio) in [
            ("dark", user::Theme::Dark, DARK),
            ("light", user::Theme::Light, LIGHT),
        ] {
            let fields = [("theme", chosen), ("motion", "system"), ("times", "local")];
            let (status, headers, _) = post(&state, "/settings/display", token, &fields).await;
            assert_eq!(status, StatusCode::SEE_OTHER);
            assert_eq!(headers[header::LOCATION], "/settings?done=display");
            assert_eq!(theme(&state, email).await, stored);

            let html = format!(r#"<html lang="en" data-theme="{chosen}">"#);
            let scheme = format!(r#"<meta name="color-scheme" content="{chosen}">"#);
            for path in ["/settings?done=display", "/agents", "/notifications", "/"] {
                let (status, _, page) = get(&state, path, token).await;
                assert_eq!(status, StatusCode::OK, "{path}");
                assert!(page.contains(&html), "{path}: {page}");
                assert!(page.contains(&scheme), "{path}: {page}");
                assert!(!page.contains(FOLLOWS), "{path}: {page}");
            }
            let (_, _, page) = get(&state, "/settings?done=display", token).await;
            assert!(page.contains(SAVED), "{page}");
            assert!(page.contains(&format!("{radio} checked>")), "{page}");
            assert!(page.contains(&format!("{SYSTEM}>")), "{page}");
            // One theme, one motion, and one way to show times. The menu of
            // the header holds the same theme.
            let main = crate::web::tests::main_of(&page);
            assert_eq!(main.matches(" checked>").count(), 3, "{main}");
            assert_eq!(page.matches(&format!("{radio} checked>")).count(), 2);
            assert_eq!(page.matches(" checked>").count(), 4, "{page}");
        }

        // Beside how times are shown: the form sets both.
        let both = [("theme", "light"), ("motion", "system"), ("times", "utc")];
        post(&state, "/settings/display", token, &both).await;
        let (_, _, page) = get(&state, "/agents", token).await;
        assert!(
            page.contains(r#"<html lang="en" data-theme="light" data-times="utc">"#),
            "{page}"
        );

        // What is no choice changes nothing, of the times either, and says
        // so.
        for fields in [
            &[("theme", "moon"), ("motion", "system"), ("times", "local")][..],
            &[("theme", ""), ("motion", "system"), ("times", "local")],
            &[("motion", "system"), ("times", "local")],
        ] {
            let (status, _, page) = post(&state, "/settings/display", token, fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                page.contains(r#"<p class="error" role="alert">Choose a theme.</p>"#),
                "{page}"
            );
            assert!(!page.contains("moon"), "{page}");
            assert!(page.contains(&format!("{LIGHT} checked>")), "{page}");
            assert!(
                page.contains(r#"<html lang="en" data-theme="light" data-times="utc">"#),
                "{page}"
            );
            assert_eq!(theme(&state, email).await, user::Theme::Light);
        }

        // THM-003: the theme is the account's, not the browser's. Whoever
        // signs in again, anywhere, finds it. Signed out, the pages follow
        // the device: nobody is known whose theme it would be.
        post(&state, "/sign-out", token, &[]).await;
        for path in ["/", "/sign-in", "/sign-up", "/reset-password"] {
            let (_, _, page) = get(&state, path, token).await;
            assert!(page.contains(NO_THEME), "{path}: {page}");
            assert!(page.contains(FOLLOWS), "{path}: {page}");
        }
        let fields = [("email", email), ("password", PASSWORD)];
        let (status, headers, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let again = testutil::session_token(&headers).unwrap();
        assert_ne!(again, first);
        let token = Some(again.as_str());
        let (_, _, page) = get(&state, "/agents", token).await;
        assert!(
            page.contains(r#"<html lang="en" data-theme="light""#),
            "{page}"
        );
        assert!(
            page.contains(r#"<meta name="color-scheme" content="light">"#),
            "{page}"
        );

        // Each user has their own.
        let (other, _) = signed_up(&state, "bob@example.com").await;
        let (_, _, page) = get(&state, "/agents", Some(&other)).await;
        assert!(page.contains(NO_THEME), "{page}");
        assert!(page.contains(FOLLOWS), "{page}");
        let dark = [("theme", "dark"), ("motion", "system"), ("times", "local")];
        post(&state, "/settings/display", Some(&other), &dark).await;
        assert_eq!(theme(&state, "bob@example.com").await, user::Theme::Dark);
        assert_eq!(theme(&state, email).await, user::Theme::Light);

        // Back to System: the page says nothing of a theme again.
        let system = [
            ("theme", "system"),
            ("motion", "system"),
            ("times", "local"),
        ];
        let (status, _, _) = post(&state, "/settings/display", token, &system).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(theme(&state, email).await, user::Theme::System);
        let (_, _, page) = get(&state, "/settings", token).await;
        assert!(page.contains(NO_THEME), "{page}");
        assert!(page.contains(FOLLOWS), "{page}");
        assert!(page.contains(&format!("{SYSTEM} checked>")), "{page}");

        // ACC-004: nobody chooses without a session.
        let (status, headers, _) = post(&state, "/settings/display", None, &dark).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(theme(&state, email).await, user::Theme::System);
    }

    /// ANI-005: the interface offers a setting that turns animations off.
    /// A new account has System, and its pages follow the device's
    /// reduced-motion preference. The choice is the account's: every page of
    /// it is written so, and no script is needed for it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_turns_animations_off() {
        const SYSTEM: &str = r#"<input type="radio" name="motion" value="system""#;
        const OFF: &str = r#"<input type="radio" name="motion" value="off""#;
        const MOVES: &str = r#"<html lang="en">"#;
        const STILL: &str = r#"<html lang="en" data-motion="off">"#;

        async fn motion(state: &AppState, email: &str) -> user::Motion {
            let id = user_id(state, email).await;
            let user = user::Entity::find_by_id(id).one(&state.db).await;
            user.unwrap().unwrap().motion
        }

        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";
        let (first, _) = signed_up(&state, email).await;
        let token = Some(first.as_str());

        // A new account has System: its pages say nothing of motion, and
        // follow the device.
        assert_eq!(motion(&state, email).await, user::Motion::System);
        let (_, _, page) = get(&state, "/settings", token).await;
        assert!(page.contains(r#"<b id="motion_name">Motion</b>"#), "{page}");
        assert!(page.contains(&format!("{SYSTEM} checked>")), "{page}");
        assert!(page.contains(&format!("{OFF}>")), "{page}");
        assert!(page.contains(MOVES), "{page}");

        // Off: every page of the account is written so.
        let off = [("theme", "system"), ("motion", "off"), ("times", "local")];
        let (status, headers, _) = post(&state, "/settings/display", token, &off).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/settings?done=display");
        assert_eq!(motion(&state, email).await, user::Motion::Off);
        for path in ["/settings?done=display", "/agents", "/notifications", "/"] {
            let (status, _, page) = get(&state, path, token).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(page.contains(STILL), "{path}: {page}");
        }
        let (_, _, page) = get(&state, "/settings?done=display", token).await;
        assert!(page.contains(SAVED), "{page}");
        assert!(page.contains(&format!("{OFF} checked>")), "{page}");
        assert!(page.contains(&format!("{SYSTEM}>")), "{page}");

        // Beside the theme and how times are shown: the form sets all three.
        let all = [("theme", "dark"), ("motion", "off"), ("times", "utc")];
        post(&state, "/settings/display", token, &all).await;
        let (_, _, page) = get(&state, "/agents", token).await;
        let written = r#"<html lang="en" data-theme="dark" data-motion="off" data-times="utc">"#;
        assert!(page.contains(written), "{page}");

        // What is no choice changes nothing, of the other two either, and
        // says so.
        for fields in [
            &[("theme", "light"), ("motion", "fast"), ("times", "local")][..],
            &[("theme", "light"), ("motion", ""), ("times", "local")],
            &[("theme", "light"), ("times", "local")],
        ] {
            let (status, _, page) = post(&state, "/settings/display", token, fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                page.contains(
                    r#"<p class="error" role="alert">Choose whether animations play.</p>"#
                ),
                "{page}"
            );
            assert!(!page.contains("fast"), "{page}");
            assert!(page.contains(&format!("{OFF} checked>")), "{page}");
            assert!(page.contains(written), "{page}");
            assert_eq!(motion(&state, email).await, user::Motion::Off);
        }

        // The choice is the account's, not the browser's. Signed out, the
        // pages follow the device: nobody is known whose choice it would be.
        post(&state, "/sign-out", token, &[]).await;
        for path in ["/", "/sign-in", "/sign-up", "/reset-password"] {
            let (_, _, page) = get(&state, path, token).await;
            assert!(page.contains(MOVES), "{path}: {page}");
        }
        let fields = [("email", email), ("password", PASSWORD)];
        let (_, headers, _) = post(&state, "/sign-in", None, &fields).await;
        let again = testutil::session_token(&headers).unwrap();
        let token = Some(again.as_str());
        let (_, _, page) = get(&state, "/agents", token).await;
        assert!(page.contains(written), "{page}");

        // Each user has their own.
        let (other, _) = signed_up(&state, "bob@example.com").await;
        let (_, _, page) = get(&state, "/agents", Some(&other)).await;
        assert!(page.contains(MOVES), "{page}");

        // Back to System: the page says nothing of motion again.
        let system = [
            ("theme", "system"),
            ("motion", "system"),
            ("times", "local"),
        ];
        let (status, _, _) = post(&state, "/settings/display", token, &system).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(motion(&state, email).await, user::Motion::System);
        let (_, _, page) = get(&state, "/settings", token).await;
        assert!(page.contains(MOVES), "{page}");
        assert!(page.contains(&format!("{SYSTEM} checked>")), "{page}");

        // ACC-004: nobody chooses without a session.
        let (status, headers, _) = post(&state, "/settings/display", None, &off).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(motion(&state, email).await, user::Motion::System);
    }

    /// LOG-004: none carries the session token.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_entries_of_a_request_carry_its_user() {
        let _turn = testing::TURN.lock().await;
        let state = service().await;
        let email = "ada@example.com";
        let (token, _) = signed_up(&state, email).await;
        let id = user_id(&state, email).await;

        let mut settings = testutil::settings().logging;
        settings.level = LogLevel(tracing::Level::DEBUG);
        let (subscriber, lines) = logging::testing::capture(&settings, LogFormat::Json, &[]);
        // The test runs on one thread, so this covers the whole request.
        let _logging = tracing::subscriber::set_default(subscriber);
        // Make the places that log known, then have them asked again: see
        // `entries_of_a_request_carry_its_correlation_identifier`.
        get(&state, "/settings", Some(&token)).await;
        tracing::callsite::rebuild_interest_cache();
        let before = lines.all().len();

        get(&state, "/settings", Some(&token)).await;
        get(&state, "/settings", None).await;
        post(&state, "/sign-out", Some(&token), &[]).await;

        let entries = lines.json().split_off(before);
        let served: Vec<_> = entries
            .iter()
            .filter(|entry| entry["message"] == "request served")
            .collect();
        assert_eq!(served.len(), 3, "{entries:?}");
        assert_eq!(served[0]["user"], id);
        assert_eq!(served[0]["status"], 200);
        assert_eq!(served[0]["path"], "/settings");
        // Nobody is signed in.
        assert!(served[1].get("user").is_none(), "{}", served[1]);
        assert_eq!(served[1]["status"], 303);
        assert_eq!(served[2]["user"], id);

        // What happens to an account is logged with the account.
        let event = entries
            .iter()
            .find(|entry| entry["message"] == "audit event")
            .expect("signing out is logged");
        assert_eq!(event["level"], "INFO");
        assert_eq!(event["action"], "sign_out");
        assert_eq!(event["user"], id);
        assert_eq!(event["correlation_id"], served[2]["correlation_id"]);

        for line in lines.all() {
            assert!(!line.contains(&token), "{line}");
            assert!(!line.contains(email), "{line}");
        }
    }
}
