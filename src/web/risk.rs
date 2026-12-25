//! The Risk page (RSK-001, RSK-003, RSK-008): the one posture of the
//! service, the defaults and limits of its profile, its safeguards, and
//! whether new positions are halted, for every signed-in user.
//!
//! An Administrator finds here what ADM-001 gives them of it: the halt of
//! new positions for the whole service, and its end. A User is shown
//! neither, and is refused at both addresses.
//!
//! The rules are in [`risk`] and [`risk::halt`].

use askama::Template;
use axum::{
    Form, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::Utc;
use sea_orm::{DbErr, EntityTrait};
use serde::Deserialize;

use super::{
    minute, page,
    session::{Account, Administrator, CurrentUser},
};
use crate::{
    AppState,
    agents::settings::written,
    config::RiskSettings,
    db::entity::{halt as halt_row, user},
    risk::{
        self,
        halt::{Error, LONGEST_REASON, Refusal},
    },
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/risk", get(risk_page))
        .route("/risk/halt", post(halt))
        .route("/risk/resume", post(resume))
}

#[derive(Template)]
#[template(path = "risk.html")]
struct RiskPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    /// The page is an Administrator's: it has the forms, and tells who
    /// halted (ADM-001).
    administrator: bool,
    /// The halt in force.
    halt: Option<HaltView>,
    /// The reason as it was typed and refused.
    reason: String,
    longest_reason: usize,
    /// Table 3.
    profile: Vec<Parameter>,
    safeguards: Vec<Safeguard>,
}

pub(super) struct HaltView {
    pub(super) since: String,
    pub(super) reason: Option<String>,
    /// The address of the Administrator who halted, for an Administrator.
    pub(super) by: Option<String>,
}

/// A parameter of the Aggressive profile, as the configuration file sets
/// it (RSK-003).
struct Parameter {
    name: &'static str,
    default: String,
    /// The bound of what a user may set, with the side it is on.
    limit: String,
}

/// A safeguard that is the same for every agent.
struct Safeguard {
    name: &'static str,
    value: String,
    does: &'static str,
}

/// Table 3, as the configuration file sets it.
fn profile(risk: &RiskSettings) -> Vec<Parameter> {
    let percent = |value| format!("{}%", written(value));
    vec![
        Parameter {
            name: "Risk per trade, of the allocated capital",
            default: percent(risk.risk_per_trade_percent.default),
            limit: format!("At most {}", percent(risk.risk_per_trade_percent.max)),
        },
        Parameter {
            name: "Leverage on Futures",
            default: format!("{}×", risk.leverage.default),
            limit: format!("At most {}×", risk.leverage.max),
        },
        Parameter {
            name: "Daily loss limit, of the allocated capital",
            default: percent(risk.daily_loss_percent.default),
            limit: format!("At most {}", percent(risk.daily_loss_percent.max)),
        },
        Parameter {
            name: "Maximum drawdown, of the allocated capital",
            default: percent(risk.max_drawdown_percent.default),
            limit: format!("At most {}", percent(risk.max_drawdown_percent.max)),
        },
        Parameter {
            name: "Minimum reward-to-risk ratio",
            default: written(risk.min_reward_to_risk.default),
            limit: format!("At least {}", written(risk.min_reward_to_risk.min)),
        },
        Parameter {
            name: "Minimum confidence of the Strategist",
            default: written(risk.min_confidence.default),
            limit: format!("At least {}", written(risk.min_confidence.min)),
        },
    ]
}

fn safeguards(risk: &RiskSettings) -> Vec<Safeguard> {
    let seconds = risk.stop_loss_deadline.as_secs();
    vec![
        Safeguard {
            name: "Stop-loss deadline",
            value: match seconds {
                1 => "1 second".to_owned(),
                seconds => format!("{seconds} seconds"),
            },
            does: "Every position has a stop-loss order resting on the exchange. If none rests \
                   this long after the entry, the position is closed.",
        },
        Safeguard {
            name: "Liquidation safety margin",
            value: format!("{}%", written(risk.liquidation_safety_percent)),
            does: "On Futures, margin is isolated, and a stop-loss keeps this share of the \
                   distance from the entry price to the liquidation price unused. An entry \
                   whose stop-loss is closer to the liquidation price is refused.",
        },
        Safeguard {
            name: "Bound of a market order",
            value: format!("{}%", written(risk.market_entry_max_move_percent)),
            does: "A market order is abandoned if the price has moved from the price at the \
                   decision by more than this.",
        },
    ]
}

/// What an action that was carried out leaves in the address of the page it
/// returns to.
#[derive(Deserialize)]
pub(super) struct Done {
    done: Option<String>,
}

impl Done {
    /// Only what is known is said: nothing of the address reaches the page.
    pub(super) fn notice(&self) -> Option<String> {
        match self.done.as_deref()? {
            "halted" => Some(
                "New positions are halted for the whole service. Open positions are managed as \
                 before."
                    .to_owned(),
            ),
            "resumed" => Some("Agents open new positions again.".to_owned()),
            _ => None,
        }
    }
}

/// The page that the form was sent from, where it is not this one.
#[derive(Deserialize)]
struct Sent {
    from: Option<String>,
}

impl Sent {
    /// Where the action leads back to. Only what is known is followed:
    /// nothing of the address names a page.
    fn page(&self) -> &'static str {
        match self.from.as_deref() {
            Some("administration") => "/administration",
            _ => "/risk",
        }
    }
}

#[derive(Deserialize)]
struct HaltForm {
    #[serde(default)]
    reason: String,
}

/// The halt in force as the page of an `administrator`, or of a User,
/// tells it.
pub(super) async fn halt_view(
    state: &AppState,
    administrator: bool,
) -> Result<Option<HaltView>, DbErr> {
    let Some(row) = risk::halt::current(&state.db).await? else {
        return Ok(None);
    };
    let halt_row::Model {
        actor_user_id,
        reason,
        changed_at,
        ..
    } = row;
    // Who it was is an Administrator's to know. An account that was deleted
    // since has no address to tell.
    let by = match actor_user_id.filter(|_| administrator) {
        Some(actor) => user::Entity::find_by_id(actor)
            .one(&state.db)
            .await?
            .filter(|actor| actor.deleted_at.is_none())
            .map(|actor| actor.email),
        None => None,
    };
    Ok(Some(HaltView {
        since: minute(changed_at),
        reason,
        by,
    }))
}

/// The page, after an action that was carried out (`notice`), one that was
/// not (`error`, with the `reason` that was typed), or neither.
async fn risk_view(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<String>,
    refused: Option<(String, String)>,
) -> Response {
    let administrator = current.user.role == user::Role::Administrator;
    let halt = match halt_view(state, administrator).await {
        Ok(halt) => halt,
        Err(error) => {
            tracing::error!(%error, "reading the halt of new positions");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let (error, reason) = refused.unzip();
    let view = RiskPage {
        account: Some(current.account()),
        notice,
        error,
        administrator,
        halt,
        reason: reason.unwrap_or_default(),
        longest_reason: LONGEST_REASON,
        profile: profile(&state.settings.risk),
        safeguards: safeguards(&state.settings.risk),
    };
    page(status, &view)
}

async fn risk_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(done): Query<Done>,
) -> Response {
    // Only an Administrator does what a notice tells of.
    let notice = match current.user.role {
        user::Role::Administrator => done.notice(),
        user::Role::User => None,
    };
    risk_view(&state, &current, StatusCode::OK, notice, None).await
}

/// How a halt or a resume that was asked for ended.
async fn changed(
    state: &AppState,
    current: &CurrentUser,
    result: Result<halt_row::Model, Error>,
    sent: &Sent,
    done: &str,
    typed: String,
) -> Response {
    match result {
        Ok(_) => Redirect::to(&format!("{}?done={done}", sent.page())).into_response(),
        Err(Error::Refused(refusal)) => {
            let status = match refusal {
                Refusal::AlreadyHalted | Refusal::NotHalted => StatusCode::CONFLICT,
                Refusal::TooLong | Refusal::NotText => StatusCode::UNPROCESSABLE_ENTITY,
            };
            let refused = Some((refusal.to_string(), typed));
            risk_view(state, current, status, None, refused).await
        }
        Err(error) => {
            tracing::error!(%error, "changing the halt of new positions");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// RSK-008: halts the opening of new positions for the whole service.
async fn halt(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Query(sent): Query<Sent>,
    Form(form): Form<HaltForm>,
) -> Response {
    let halted = risk::halt::halt(&state, &current.user, &form.reason, Utc::now()).await;
    changed(&state, &current, halted, &sent, "halted", form.reason).await
}

/// ADM-001: lets agents open new positions again.
async fn resume(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Query(sent): Query<Sent>,
) -> Response {
    let resumed = risk::halt::resume(&state, &current.user, Utc::now()).await;
    changed(&state, &current, resumed, &sent, "resumed", String::new()).await
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use sea_orm::{ColumnTrait, QueryFilter, QueryOrder};

    use super::*;
    use crate::{
        agents::tests::service,
        db::{
            entity::{audit_event, halt as halt_row},
            testing,
        },
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";
    const HALT: &str = r#"<form method="post" action="/risk/halt">"#;
    const RESUME: &str = r#"<form method="post" action="/risk/resume">"#;

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    fn rendered(administrator: bool, halt: Option<HaltView>, refused: Option<&str>) -> String {
        let settings = testutil::settings();
        let view = RiskPage {
            account: Some(testutil::account("ada@example.com")),
            notice: None,
            error: refused.map(|_| Refusal::TooLong.to_string()),
            administrator,
            halt,
            reason: refused.unwrap_or_default().to_owned(),
            longest_reason: LONGEST_REASON,
            profile: profile(&settings.risk),
            safeguards: safeguards(&settings.risk),
        };
        view.render().unwrap()
    }

    fn halted(reason: Option<&str>, by: Option<&str>) -> Option<HaltView> {
        Some(HaltView {
            since: "2026-12-22 12:00 UTC".to_owned(),
            reason: reason.map(str::to_owned),
            by: by.map(str::to_owned),
        })
    }

    /// Only a fixed vocabulary of the address reaches the page.
    #[test]
    fn a_notice_says_only_what_is_known() {
        let notice = |done: Option<&str>| {
            let done = Done {
                done: done.map(str::to_owned),
            };
            done.notice()
        };
        assert!(
            notice(Some("halted"))
                .unwrap()
                .starts_with("New positions are halted")
        );
        assert_eq!(
            notice(Some("resumed")).unwrap(),
            "Agents open new positions again."
        );
        for done in [None, Some(""), Some("Halted"), Some("<script>")] {
            assert_eq!(notice(done), None, "{done:?}");
        }
    }

    /// RSK-001, RSK-003: every user reads the posture, the defaults and
    /// limits of Table 3 as the configuration file sets them, and the
    /// safeguards.
    #[test]
    fn the_page_states_the_profile_and_its_safeguards() {
        let page = rendered(false, None, None);
        assert!(page.contains("<h1>Risk</h1>"), "{page}");
        assert!(page.contains("Aggressive"), "{page}");
        for row in [
            (
                "Risk per trade, of the allocated capital",
                "2%",
                "At most 5%",
            ),
            ("Leverage on Futures", "5×", "At most 10×"),
            (
                "Daily loss limit, of the allocated capital",
                "6%",
                "At most 15%",
            ),
            (
                "Maximum drawdown, of the allocated capital",
                "25%",
                "At most 50%",
            ),
            ("Minimum reward-to-risk ratio", "1.2", "At least 1"),
            (
                "Minimum confidence of the Strategist",
                "0.55",
                "At least 0.5",
            ),
        ] {
            let (name, default, limit) = row;
            let cells = format!(
                "<th scope=\"row\">{name}</th>\n                <td class=\"number\">{default}</td>\n                <td>{limit}</td>"
            );
            assert!(page.contains(&cells), "{name}: {page}");
        }
        for (name, value) in [
            ("Stop-loss deadline", "10 seconds"),
            ("Liquidation safety margin", "25%"),
            ("Bound of a market order", "0.5%"),
        ] {
            let term = format!("<dt>{name}: {value}</dt>");
            assert!(page.contains(&term), "{name}: {page}");
        }
        // RSK-009.
        assert!(
            page.contains("never withdraws or transfers funds"),
            "{page}"
        );
        // Nothing is halted, and a User is given no form.
        assert!(page.contains("Agents open new positions."), "{page}");
        assert_eq!(
            count(&page, "<form method=\"post\" action=\"/risk"),
            0,
            "{page}"
        );

        // A limit that the operator set otherwise is shown as it is set.
        let text = testutil::config_text().replace(
            "leverage = { default = 5, max = 10 }",
            "leverage = { default = 2, max = 3 }",
        );
        let settings = crate::config::Settings::parse(&text).unwrap();
        let rows = profile(&settings.risk);
        assert_eq!(
            (rows[1].default.as_str(), rows[1].limit.as_str()),
            ("2×", "At most 3×")
        );
        let text = testutil::config_text().replace(
            "stop_loss_deadline_seconds = 10",
            "stop_loss_deadline_seconds = 1",
        );
        let settings = crate::config::Settings::parse(&text).unwrap();
        assert_eq!(safeguards(&settings.risk)[0].value, "1 second");
    }

    /// RSK-008, ADM-001: every user is told of a halt and its reason. Only
    /// an Administrator is told who halted, and is given the forms.
    #[test]
    fn a_halt_is_told_to_everyone_and_ended_by_an_administrator() {
        let reason = Some("Binance is under <maintenance>.");
        let user = rendered(false, halted(reason, None), None);
        assert!(user.contains("New positions are halted"), "{user}");
        assert!(user.contains("since 2026-12-22 12:00 UTC"), "{user}");
        assert!(
            user.contains("Binance is under &#60;maintenance&#62;."),
            "{user}"
        );
        assert!(
            user.contains("Open positions are managed as before"),
            "{user}"
        );
        assert!(!user.contains("Agents open new positions."), "{user}");
        assert!(!user.contains("Halted by"), "{user}");
        assert_eq!(
            count(&user, "<form method=\"post\" action=\"/risk"),
            0,
            "{user}"
        );

        let admin = rendered(true, halted(reason, Some("grace@example.com")), None);
        assert!(admin.contains("Halted by grace@example.com."), "{admin}");
        assert_eq!(
            (count(&admin, RESUME), count(&admin, HALT)),
            (1, 0),
            "{admin}"
        );
        // An account that was deleted since.
        let admin = rendered(true, halted(None, None), None);
        assert!(!admin.contains("Halted by"), "{admin}");
        assert!(!admin.contains("Reason"), "{admin}");

        // While nothing is halted, an Administrator is given the form to
        // halt, with what was typed and refused.
        let admin = rendered(true, None, Some("Too <long>"));
        assert_eq!(
            (count(&admin, RESUME), count(&admin, HALT)),
            (0, 1),
            "{admin}"
        );
        assert_eq!(count(&admin, r#"<label for="reason">"#), 1, "{admin}");
        assert!(admin.contains(r#"value="Too &#60;long&#62;""#), "{admin}");
        assert!(admin.contains(r#"maxlength="300""#), "{admin}");
        assert!(admin.contains(r#"role="alert""#), "{admin}");
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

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

    /// Signs up at the page, with the sign-up code if `administrator`.
    /// Returns the session token and the account.
    async fn signed_up(
        state: &AppState,
        email: &str,
        administrator: bool,
    ) -> (String, user::Model) {
        let code = if administrator {
            testutil::SIGN_UP_CODE
        } else {
            ""
        };
        let fields = [
            ("email", email),
            ("password", PASSWORD),
            ("sign_up_code", code),
            testutil::ACCEPTED,
        ];
        let (status, headers, body) = post(state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap()
            .expect("the account exists");
        (testutil::session_token(&headers).unwrap(), user)
    }

    async fn audited(state: &AppState) -> Vec<(String, Option<i64>)> {
        audit_event::Entity::find()
            .filter(audit_event::Column::Action.starts_with("new_positions_"))
            .order_by_asc(audit_event::Column::Id)
            .all(&state.db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| (event.action, event.actor_user_id))
            .collect()
    }

    /// RSK-008, ADM-001: a User reads whether new positions are halted, and
    /// can neither halt nor resume them.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_halt_and_changes_nothing() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        // Not without signing in.
        let (status, headers, _) = get(&state, "/risk", None).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");

        let (token, _ada) = signed_up(&state, "ada@example.com", false).await;
        let token = Some(token.as_str());
        let (status, headers, page) = get(&state, "/risk", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("Agents open new positions."), "{page}");
        assert!(page.contains(r#"<a href="/risk">Risk</a>"#), "{page}");
        assert_eq!(
            count(&page, "<form method=\"post\" action=\"/risk"),
            0,
            "{page}"
        );
        // A notice is an Administrator's.
        let (_, _, page) = get(&state, "/risk?done=halted", token).await;
        assert!(!page.contains(r#"class="notice""#), "{page}");

        let (status, _, _) = post(&state, "/risk/halt", token, &[("reason", "Mine.")]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _, _) = post(&state, "/risk/resume", token, &[]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        // Nor as if it were sent from the Administration screen.
        for address in ["/risk/halt", "/risk/resume"] {
            let from = format!("{address}?from=administration");
            let (status, _, page) = post(&state, &from, token, &[("reason", "Mine.")]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{from}: {page}");
        }
        let (status, _, _) = post(&state, "/risk/halt", None, &[]).await;
        assert_ne!(status, StatusCode::OK);
        assert_eq!(risk::halt::current(&state.db).await.unwrap(), None);
        assert_eq!(audited(&state).await, []);

        // Once an Administrator has halted, the User is told, with the
        // reason and without who it was.
        let (admin_token, _grace) = signed_up(&state, "admin@example.com", true).await;
        let fields = [("reason", "Binance is under maintenance.")];
        let (status, ..) = post(&state, "/risk/halt", Some(&admin_token), &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, "/risk", token).await;
        assert!(page.contains("New positions are halted"), "{page}");
        assert!(page.contains("Binance is under maintenance."), "{page}");
        assert!(!page.contains("admin@example.com"), "{page}");
        assert_eq!(
            count(&page, "<form method=\"post\" action=\"/risk"),
            0,
            "{page}"
        );
        let (status, _, _) = post(&state, "/risk/resume", token, &[]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(risk::halt::current(&state.db).await.unwrap().is_some());
        // The dashboard of the User's agents tells it too.
        let (_, _, agents) = get(&state, "/agents", token).await;
        assert!(agents.contains("New positions are halted"), "{agents}");
    }

    /// RSK-008, ADM-001, ADM-003: an Administrator halts new positions and
    /// resumes them at the page, and both are in the audit trail.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_halts_and_resumes_at_the_page() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (token, grace) = signed_up(&state, "admin@example.com", true).await;
        let token = Some(token.as_str());
        let (_, _, page) = get(&state, "/risk", token).await;
        assert_eq!((count(&page, HALT), count(&page, RESUME)), (1, 0), "{page}");
        let (_, _, agents) = get(&state, "/agents", token).await;
        assert!(!agents.contains("New positions are halted"), "{agents}");

        // A reason that is too long halts nothing, and is given back.
        let long = "x".repeat(LONGEST_REASON + 1);
        let (status, _, page) = post(&state, "/risk/halt", token, &[("reason", &long)]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains("The reason is too long: 300 characters at most."),
            "{page}"
        );
        assert!(page.contains(&format!(r#"value="{long}""#)), "{page}");
        assert_eq!(risk::halt::current(&state.db).await.unwrap(), None);

        let fields = [("reason", " Binance is under maintenance. ")];
        let (status, headers, _) = post(&state, "/risk/halt", token, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/risk?done=halted");
        let (_, _, page) = get(&state, "/risk?done=halted", token).await;
        assert!(page.contains(r#"class="notice""#), "{page}");
        assert!(page.contains("Binance is under maintenance."), "{page}");
        assert!(page.contains("Halted by admin@example.com."), "{page}");
        assert_eq!((count(&page, HALT), count(&page, RESUME)), (0, 1), "{page}");
        let row = risk::halt::current(&state.db).await.unwrap().unwrap();
        assert_eq!(row.actor_user_id, Some(grace.id));
        assert_eq!(row.reason.as_deref(), Some("Binance is under maintenance."));

        // Not twice.
        let (status, _, page) = post(&state, "/risk/halt", token, &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("New positions are halted already."), "{page}");

        let (status, headers, _) = post(&state, "/risk/resume", token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/risk?done=resumed");
        let (_, _, page) = get(&state, "/risk?done=resumed", token).await;
        assert!(page.contains("Agents open new positions again."), "{page}");
        assert_eq!((count(&page, HALT), count(&page, RESUME)), (1, 0), "{page}");
        assert_eq!(risk::halt::current(&state.db).await.unwrap(), None);
        let (status, _, page) = post(&state, "/risk/resume", token, &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("New positions are not halted."), "{page}");

        // ADM-003.
        let expected = [
            ("new_positions_halted".to_owned(), Some(grace.id)),
            ("new_positions_resumed".to_owned(), Some(grace.id)),
        ];
        assert_eq!(audited(&state).await, expected);
        let rows = halt_row::Entity::find().all(&state.db).await.unwrap();
        assert_eq!(rows.len(), 2);
    }
}
