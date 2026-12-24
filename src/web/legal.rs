//! Legal and disclosure (LEG-001 to LEG-004): the terms of service, the
//! privacy notice and the risk disclosure.
//!
//! The three are pages of their own, and anybody reads them: they are
//! there before registration (LEG-004), and the sign-up form links to the
//! two that it asks a new user to accept. `templates/base.html` writes below
//! every page that the service gives no financial advice, guarantees no
//! profit and can cost all the capital of an agent (LEG-001), that it is
//! independent of the exchange and of every AI provider (LEG-003), and where
//! the three are.
//!
//! The risk disclosure is one text, `templates/disclosure.html`. Its page
//! shows it, and so does the page that switches an agent to Live, where a
//! user acknowledges it (LEG-002).
//!
//! The documents are written from what the service does. Who offers it and
//! where they are reached come from `[legal]` of the configuration file, and
//! every period that the privacy notice names is the one of the file.

use askama::Template;
use axum::{Router, extract::State, http::StatusCode, response::Response, routing::get};

use super::{
    page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState, agents,
    config::{LimitSettings, RetentionSettings, Rotation, Settings},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/terms", get(terms))
        .route("/privacy", get(privacy))
        .route("/risk-disclosure", get(risk_disclosure))
}

/// The terms of service (LEG-004). They state what LEG-001 and LEG-003 ask.
#[derive(Template)]
#[template(path = "terms.html")]
struct TermsPage<'a> {
    account: Option<Account<'a>>,
    /// Who offers the service.
    operator: &'a str,
    /// Where they are reached, as it is read and as a link leads there.
    contact: &'a str,
    contact_link: String,
    /// The fair-use limits, as they are configured (SVC-004).
    limits: &'a LimitSettings,
}

/// The privacy notice (LEG-004).
#[derive(Template)]
#[template(path = "privacy.html")]
struct PrivacyPage<'a> {
    account: Option<Account<'a>>,
    operator: &'a str,
    contact: &'a str,
    contact_link: String,
    /// How long a sign-in lasts.
    session_days: u32,
    /// For how long the forms of one network address are counted (SEC-004).
    window_minutes: u32,
    retention: &'a RetentionSettings,
    /// For how long a log file is kept, if the service writes any.
    log_kept: Option<String>,
}

/// The risk disclosure, as a page of its own (LEG-001).
#[derive(Template)]
#[template(path = "risk_disclosure.html")]
struct RiskDisclosurePage<'a> {
    account: Option<Account<'a>>,
    /// Live mode is open to whoever reads the page (LEG-006).
    live_open: bool,
}

/// For how long the service keeps a log file: as many files as it keeps,
/// each of a day or of an hour. None while it writes none.
fn log_kept(settings: &Settings) -> Option<String> {
    let file = &settings.logging.file;
    let kept = file.keep_files.get();
    let unit = match (file.rotation, kept) {
        (Rotation::Daily, 1) => "day",
        (Rotation::Daily, _) => "days",
        (Rotation::Hourly, 1) => "hour",
        (Rotation::Hourly, _) => "hours",
    };
    file.enabled.then(|| format!("{kept} {unit}"))
}

async fn terms(State(state): State<AppState>, current: Option<CurrentUser>) -> Response {
    let legal = &state.settings.legal;
    let view = TermsPage {
        account: current.as_ref().map(CurrentUser::account),
        operator: &legal.operator,
        contact: &legal.contact,
        contact_link: legal.contact_link(),
        limits: &state.settings.limits,
    };
    page(StatusCode::OK, &view)
}

async fn privacy(State(state): State<AppState>, current: Option<CurrentUser>) -> Response {
    let settings = &state.settings;
    let view = PrivacyPage {
        account: current.as_ref().map(CurrentUser::account),
        operator: &settings.legal.operator,
        contact: &settings.legal.contact,
        contact_link: settings.legal.contact_link(),
        session_days: settings.accounts.session_days.get(),
        window_minutes: settings.accounts.rate_limits.window_minutes.get(),
        retention: &settings.retention,
        log_kept: log_kept(settings),
    };
    page(StatusCode::OK, &view)
}

async fn risk_disclosure(State(state): State<AppState>, current: Option<CurrentUser>) -> Response {
    let user = current.as_ref().map(|current| &current.user);
    let view = RiskDisclosurePage {
        account: current.as_ref().map(CurrentUser::account),
        live_open: agents::live_is_open_to(&state.settings, user),
    };
    page(StatusCode::OK, &view)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::header;

    use super::*;
    use crate::testutil;

    /// A service with the settings of the template, in which every `from`
    /// is written as its `to`.
    fn service(changes: &[(&str, &str)]) -> AppState {
        let mut text = testutil::config_text();
        for (from, to) in changes {
            assert!(text.contains(from), "the template has no `{from}`");
            text = text.replacen(from, to, 1);
        }
        AppState {
            settings: Arc::new(Settings::parse(&text).unwrap()),
            ..testutil::state()
        }
    }

    /// The page at `path`, as a visitor is served it.
    async fn read(state: &AppState, path: &str) -> String {
        let request = testutil::page(path, None);
        let (status, headers, page) = testutil::send(state.clone(), request).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{path}");
        page
    }

    /// What `page` holds between its `<main>` and the end of it.
    fn main_of(page: &str) -> &str {
        &page[page.find("<main>").unwrap()..page.find("</main>").unwrap()]
    }

    /// LEG-004: the terms of service and the privacy notice are there
    /// before registration. Nobody needs an account to read them, the
    /// sign-up form links to both, and each names who offers the service
    /// and where they are reached, as the configuration file says.
    #[tokio::test]
    async fn the_terms_and_the_privacy_notice_are_there_before_registration() {
        let state = testutil::state();
        let contact = format!(r#"<a href="mailto:{0}">{0}</a>"#, testutil::CONTACT);
        for (path, heading) in [
            ("/terms", "Terms of service"),
            ("/privacy", "Privacy notice"),
        ] {
            // No session, and no database: the state of the test has none.
            let page = read(&state, path).await;
            assert!(page.contains(&format!("<h1>{heading}</h1>")), "{page}");
            let title = format!("<title>{heading} · Ecnanib</title>");
            assert!(page.contains(&title), "{page}");
            // A visitor is led to an account from it, and not to a screen.
            assert!(page.contains(r#"<a href="/sign-up">Sign up</a>"#), "{page}");
            assert!(!page.contains(r#"<a href="/agents">"#), "{page}");

            let document = main_of(&page);
            assert!(document.contains(testutil::OPERATOR), "{path}: {document}");
            assert!(document.contains(&contact), "{path}: {document}");
            // Nothing of it waits to be filled in.
            for unfinished in ["TODO", "TBD", "[", "]", "lorem"] {
                assert!(!document.contains(unfinished), "{path}: {unfinished}");
            }
        }

        // The form of an account leads to both, and so does each to the
        // other.
        let sign_up = read(&state, "/sign-up").await;
        let form = main_of(&sign_up);
        assert!(
            form.contains(r#"<a href="/terms">Terms of service</a>"#),
            "{form}"
        );
        assert!(
            form.contains(r#"<a href="/privacy">Privacy notice</a>"#),
            "{form}"
        );
        let terms = read(&state, "/terms").await;
        assert!(
            main_of(&terms).contains(r#"<a href="/privacy">Privacy notice</a>"#),
            "{terms}"
        );

        // Another operator, who is reached at a page.
        let operator = format!("operator = \"{}\"", testutil::OPERATOR);
        let reached = format!("contact = \"{}\"", testutil::CONTACT);
        let other = service(&[
            (&operator, "operator = \"Ada & Sons <Trading>\""),
            (
                &reached,
                "contact = \"https://example.com/contact?about=ecnanib\"",
            ),
        ]);
        for path in ["/terms", "/privacy"] {
            let page = read(&other, path).await;
            let document = main_of(&page);
            // SEC-005: what the file says is shown as text.
            assert!(
                document.contains("Ada &#38; Sons &#60;Trading&#62;"),
                "{path}: {document}"
            );
            assert!(!document.contains(testutil::OPERATOR), "{path}: {document}");
            assert!(
                document.contains(
                    r#"<a href="https://example.com/contact?about=ecnanib">https://example.com/contact?about=ecnanib</a>"#
                ),
                "{path}: {document}"
            );
            assert!(!document.contains("mailto:"), "{path}: {document}");
        }
    }

    /// LEG-001, LEG-003: the terms state that the service gives no
    /// financial advice, guarantees no profit and can cost all the capital
    /// of an agent, and that it is independent of the exchange and of every
    /// AI provider, each by the name of who is behind it. LEG-005: they say
    /// that a user's accounts elsewhere stay under the terms of those
    /// services.
    #[tokio::test]
    async fn the_terms_state_what_the_service_is_not() {
        let page = read(&testutil::state(), "/terms").await;
        let terms = main_of(&page);
        for statement in [
            "Ecnanib gives no financial advice.",
            "is a recommendation to buy, to sell or to hold anything.",
            "Ecnanib guarantees no profit.",
            "<strong>You can lose all the capital that you allocate to an agent.</strong>",
            r#"<a href="/risk-disclosure">Read the risk disclosure</a>"#,
            "Ecnanib is independent. It is not affiliated with, and not endorsed or sponsored \
             by, Binance or any AI provider: Anthropic (Claude), Google (Gemini), OpenAI (GPT) \
             and xAI (Grok).",
            "Their names belong to their owners.",
            "Your accounts with Binance and with the AI providers stay under their terms.",
            "Ecnanib refuses a Binance key that may withdraw.",
            "Live mode may be closed. While it is closed, agents trade on paper.",
            "An account may have 10 agents, of which 5 may run at the same time.",
        ] {
            assert!(
                terms.contains(statement),
                "`{statement}` is not in:\n{terms}"
            );
        }

        // The limits are the ones of the file (SVC-004).
        let other = service(&[
            ("agents_per_user = 10", "agents_per_user = 7"),
            ("running_agents_per_user = 5", "running_agents_per_user = 3"),
        ]);
        let page = read(&other, "/terms").await;
        assert!(
            page.contains("An account may have 7 agents, of which 3 may run at the same time."),
            "{page}"
        );
    }

    /// LEG-004: the privacy notice says what is kept, what is sent to whom,
    /// and for how long. Every period that it names is the one of the
    /// configuration file, so the notice of a service is true of it.
    #[tokio::test]
    async fn the_privacy_notice_tells_the_periods_of_the_configuration_file() {
        let page = read(&testutil::state(), "/privacy").await;
        let notice = main_of(&page);
        for statement in [
            "Of your password and of your recovery code only a hash is kept",
            "until it expires after 30 days or you sign out.",
            "for 15 minutes, in memory. It keeps no record of your network address.",
            "Ecnanib sets one cookie, which keeps you signed in.",
            "It loads nothing from another site: no analytics, no advertising and no tracker.",
            "A key is sent only to the service that it belongs to.",
            "The providers are Claude, Gemini, GPT and Grok.",
            "Nothing is sold, and nothing is shared with another user.",
            "An Administrator does not see your keys",
            "Market snapshots are removed after 30 days, and what the AI models answered after \
             90 days.",
            "The record of each AI call is removed after 365 days.",
            "<li>A log file of the service is kept for 30 days.</li>",
            "Within 30 days: everything else that the account owns is removed.",
            "your keys, your email address, your password, your recovery code and your \
             sign-ins are destroyed.",
        ] {
            assert!(
                notice.contains(statement),
                "`{statement}` is not in:\n{notice}"
            );
        }

        let other = service(&[
            ("session_days = 30", "session_days = 7"),
            ("window_minutes = 15", "window_minutes = 5"),
            ("snapshots_days = 30", "snapshots_days = 14"),
            ("provider_outputs_days = 90", "provider_outputs_days = 60"),
            ("ai_calls_days = 365", "ai_calls_days = 180"),
            ("deleted_accounts_days = 30", "deleted_accounts_days = 10"),
            ("rotation = \"daily\"", "rotation = \"hourly\""),
            ("keep_files = 30", "keep_files = 48"),
        ]);
        let page = read(&other, "/privacy").await;
        let notice = main_of(&page);
        for statement in [
            "until it expires after 7 days or you sign out.",
            "for 5 minutes, in memory.",
            "Market snapshots are removed after 14 days, and what the AI models answered after \
             60 days.",
            "The record of each AI call is removed after 180 days.",
            "<li>A log file of the service is kept for 48 hours.</li>",
            "Within 10 days: everything else that the account owns is removed.",
        ] {
            assert!(
                notice.contains(statement),
                "`{statement}` is not in:\n{notice}"
            );
        }
        // Nothing of the template's values is left in it.
        for old in [
            "after 30 days",
            "after 90 days",
            "after 365 days",
            "15 minutes",
        ] {
            assert!(!notice.contains(old), "{old}: {notice}");
        }

        // A service that writes no log file says nothing of one.
        let lines = "[logging.file]\nenabled = true";
        let other = service(&[(lines, "[logging.file]\nenabled = false")]);
        let page = read(&other, "/privacy").await;
        assert!(!page.contains("A log file of the service"), "{page}");
        assert_eq!(log_kept(&other.settings), None);
        let one = service(&[("keep_files = 30", "keep_files = 1")]);
        assert_eq!(log_kept(&one.settings).as_deref(), Some("1 day"));
    }

    /// LEG-001, LEG-002: the risk disclosure is one text. Anybody reads it
    /// on a page of its own, and the page that switches an agent to Live
    /// shows the same, where the user acknowledges it: both include
    /// `templates/disclosure.html`, and neither writes a point of it.
    #[tokio::test]
    async fn the_risk_disclosure_is_one_text() {
        const POINTS: [&str; 5] = [
            "<li>Ecnanib gives no financial advice. What an agent decides is no \
             recommendation.</li>",
            "<li>Ecnanib guarantees no profit. Results on paper and results in the past say \
             nothing certain about results with real funds.</li>",
            "<li><strong>You can lose all the capital that you allocate to an agent.</strong> \
             With leverage, losses come faster.</li>",
            "<li>The agent decides by AI models, which can be wrong, and trades without asking \
             you first.</li>",
            "<li>You are responsible for your Binance account, for your keys and for the trades \
             that your agents make.</li>",
        ];
        let state = testutil::state();
        let page = read(&state, "/risk-disclosure").await;
        assert!(page.contains("<h1>Risk disclosure</h1>"), "{page}");
        assert!(
            page.contains("<title>Risk disclosure · Ecnanib</title>"),
            "{page}"
        );
        let disclosure = main_of(&page);
        let places: Vec<usize> = POINTS
            .iter()
            .map(|point| {
                assert_eq!(disclosure.matches(point).count(), 1, "{point}");
                disclosure.find(point).unwrap()
            })
            .collect();
        assert!(places.is_sorted(), "{places:?}");

        let part = include_str!("../../templates/disclosure.html");
        for point in POINTS {
            assert_eq!(part.matches(point).count(), 1, "{point}");
        }
        assert_eq!(part.matches("<li>").count(), POINTS.len(), "{part}");
        for (name, template) in [
            (
                "agent_live.html",
                include_str!("../../templates/agent_live.html"),
            ),
            (
                "risk_disclosure.html",
                include_str!("../../templates/risk_disclosure.html"),
            ),
        ] {
            let includes = template
                .matches("{% include \"disclosure.html\" %}")
                .count();
            assert_eq!(includes, 1, "{name}");
            for word in ["no financial advice", "guarantees no profit", "lose all"] {
                assert!(!template.contains(word), "{name}: {word}");
            }
        }
        // On the Live page it stands under its heading, above the form that
        // acknowledges it.
        let live = include_str!("../../templates/agent_live.html");
        let places = [
            r#"<h2 id="disclosure">Risk disclosure</h2>"#,
            "{% include \"disclosure.html\" %}",
            r#"name="acknowledge""#,
        ]
        .map(|part| live.find(part).unwrap_or_else(|| panic!("{part}")));
        assert!(places.is_sorted(), "{places:?}");

        // LEG-006: while Live mode is closed, the page says so.
        const NOT_OPEN: &str = "Live mode is not open yet. Until it is, agents trade on paper.";
        assert!(!page.contains(NOT_OPEN), "{page}");
        let closed = service(&[("live_mode_open = true", "live_mode_open = false")]);
        let page = read(&closed, "/risk-disclosure").await;
        assert!(page.contains(NOT_OPEN), "{page}");
    }
}
