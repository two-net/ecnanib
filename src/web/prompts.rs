//! The prompt pages (PRM-001, PRM-006 to PRM-008): what the roles of an agent
//! are told.
//!
//! - **Prompts**, for every signed-in user: Table 1 with the version in force
//!   of each role.
//! - **A prompt**, for every signed-in user: the prompt as a provider reads
//!   it, and its versions. An Administrator finds here what ADM-001 gives
//!   them of the prompts: the form that publishes the next version
//!   (PRM-007). A User is shown no form and no author, and is refused where
//!   the form is sent.
//! - **The prompts of an agent**, for its owner: the four prompts that the
//!   agent decides with, with its own settings (PRM-008) and with what each
//!   role is told of experience: its model's own record (DXP-007), and the
//!   agent's latest trades and lessons (TXP-005). Another user's agent does
//!   not exist here (ACC-004), for an Administrator either (ADM-002).
//!
//! The rules are in [`prompts`].

use std::collections::HashMap;

use askama::Template;
use axum::{
    Form, Router,
    extract::{FromRequestParts, Path, Query, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use chrono::Utc;
use serde::Deserialize;

use super::{
    agents::{Named, owned},
    minute, page,
    session::{Account, Administrator, CurrentUser},
};
use crate::{
    AppState, agents,
    config::RiskSettings,
    db::entity::{agent, agent::Mode, prompt_version, user},
    exchange::MarketType,
    experience,
    prompts::{self, Definition, Refusal, Told, Values},
    provider::Role,
    scheduler::Timeframe,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/prompts", get(prompts_page))
        .route(
            "/prompts/{market}/{timeframe}/{role}",
            get(prompt_page).post(publish),
        )
        .route("/agents/{id}/prompts", get(agent_prompts_page))
}

/// The prompt that the address of a request names. An address that names no
/// market type, timeframe or role names none, and does not exist.
struct Addressed(Definition);

impl<S: Send + Sync> FromRequestParts<S> for Addressed {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let named = Path::<(String, String, String)>::from_request_parts(parts, state).await;
        named
            .ok()
            .and_then(|Path((market, timeframe, role))| addressed(&market, &timeframe, &role))
            .map(Self)
            .ok_or(StatusCode::NOT_FOUND)
    }
}

/// The definition that the three parts of an address name.
fn addressed(market: &str, timeframe: &str, role: &str) -> Option<Definition> {
    Some(Definition {
        market: MarketType::named(market)?,
        timeframe: Timeframe::named(timeframe)?,
        role: Role::named(role)?,
    })
}

/// The address of the page of `definition`.
fn address(definition: Definition) -> String {
    let Definition {
        market,
        timeframe,
        role,
    } = definition;
    format!("/prompts/{}/{timeframe}/{}", market.slug(), role.slug())
}

#[derive(Template)]
#[template(path = "prompts.html")]
struct PromptsPage<'a> {
    account: Option<Account<'a>>,
    /// The page is an Administrator's: it says where a version is published.
    administrator: bool,
    roles: [Role; 4],
    rows: Vec<Row>,
}

/// One combination of Table 1, with the prompt of each role.
pub(super) struct Row {
    pub(super) market: MarketType,
    pub(super) timeframe: Timeframe,
    /// The context timeframe, as it is displayed.
    pub(super) context: String,
    pub(super) cells: Vec<Cell>,
}

pub(super) struct Cell {
    pub(super) address: String,
    /// The number of the version in force.
    pub(super) version: Option<i32>,
}

#[derive(Template)]
#[template(path = "prompt.html")]
struct PromptPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    market: MarketType,
    timeframe: Timeframe,
    role: Role,
    address: String,
    /// The version that the page shows in full.
    shown: Shown,
    /// The number of the version in force.
    latest: i32,
    versions: Vec<VersionRow>,
    /// The page is an Administrator's: it tells who wrote a version, and has
    /// the form (PRM-007, ADM-001).
    administrator: bool,
    form: Option<Editor>,
    longest: usize,
}

struct Shown {
    number: i32,
    /// When it was published, in UTC.
    at: String,
    in_force: bool,
    /// The prompt as a provider reads it, with the settings that a new agent
    /// is proposed.
    prompt: String,
}

struct VersionRow {
    number: i32,
    at: String,
    in_force: bool,
    /// Who wrote it. An address only on the page of an Administrator.
    by: String,
}

/// The form that publishes the next version.
struct Editor {
    /// The version in force as the form is shown: the one that the new
    /// version follows.
    based_on: i32,
    next: i32,
    text: String,
    /// What the text is, where it is not the text in force.
    start: Option<String>,
    /// Whether this build's own text is another than the one in force.
    built_in_differs: bool,
}

/// What the form of a prompt holds as the page is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Start {
    /// The text in force.
    InForce,
    /// The text of an earlier version, to publish it again.
    Version(i32),
    /// The text of this build.
    BuiltIn,
    /// What the Administrator typed in a form that was refused.
    Typed(String),
}

#[derive(Template)]
#[template(path = "agent_prompts.html")]
struct AgentPromptsPage<'a> {
    account: Option<Account<'a>>,
    id: i64,
    name: &'a str,
    /// The mode that the agent is in (UI-004).
    mode: Mode,
    /// An archived agent has no settings to change.
    archived: bool,
    market: MarketType,
    timeframe: Timeframe,
    /// Whether the roles are told their model's own record (DXP-007).
    records: bool,
    /// Whether the Strategist and the Risk Reviewer are told the latest
    /// trades and their lessons (TXP-005).
    lessons: bool,
    /// Whether the Strategist and the Risk Reviewer are told what came of
    /// the entries of their models (ENX-011).
    entries: bool,
    /// Whether the Strategist and the Risk Reviewer are told what came of
    /// the stop-losses of their models (SLX-010).
    stop_losses: bool,
    /// Whether the Strategist and the Risk Reviewer are told what came of
    /// the take-profits of their models (TPX-010).
    take_profits: bool,
    /// Whether the Strategist and the Risk Reviewer are told what came of
    /// the actions of their models (ACX-014).
    actions: bool,
    prompts: Vec<RolePrompt>,
}

/// The prompt of one role of an agent.
pub(super) struct RolePrompt {
    pub(super) role: Role,
    pub(super) address: String,
    pub(super) version: i32,
    /// When the version was published, in UTC.
    pub(super) at: String,
    /// The prompt as a provider reads it, with the agent's settings.
    pub(super) prompt: String,
}

/// What the address of the page of a prompt asks for.
#[derive(Deserialize)]
struct Asked {
    done: Option<String>,
    /// The version to show in place of the one in force.
    version: Option<String>,
    /// What the form starts from: a version, or `built-in`.
    from: Option<String>,
}

impl Asked {
    /// Whether a version was published just before. Only what is known is
    /// said: nothing of the address reaches the page.
    fn published(&self) -> bool {
        self.done.as_deref() == Some("published")
    }

    /// The version that the address names: none, one, or something that is
    /// no version.
    fn version(&self) -> Result<Option<i32>, ()> {
        match self.version.as_deref() {
            None => Ok(None),
            Some(text) => number(text).map(Some).ok_or(()),
        }
    }

    /// What the form starts from. Anything that names nothing is the text
    /// in force.
    fn start(&self) -> Start {
        match self.from.as_deref() {
            Some("built-in") => Start::BuiltIn,
            Some(text) => number(text).map_or(Start::InForce, Start::Version),
            None => Start::InForce,
        }
    }
}

/// The number of a version, as an address writes it: digits, and 1 or more.
fn number(text: &str) -> Option<i32> {
    let digits = text.len() <= 9 && text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse().ok().filter(|number| digits && *number >= 1)
}

/// The form of a new version. What is missing is refused by the rules, with
/// the reason.
#[derive(Deserialize)]
struct VersionForm {
    #[serde(default)]
    text: String,
    #[serde(default)]
    based_on: String,
}

/// Table 1, with the version in force of every prompt.
pub(super) fn rows(numbers: &HashMap<Definition, i32>) -> Vec<Row> {
    let row = |(market, timeframe)| {
        let cell = |role| {
            let definition = Definition {
                market,
                timeframe,
                role,
            };
            Cell {
                address: address(definition),
                version: numbers.get(&definition).copied(),
            }
        };
        Row {
            market,
            timeframe,
            context: prompts::horizon(timeframe).context.to_string(),
            cells: Role::ALL.into_iter().map(cell).collect(),
        }
    };
    Definition::combinations().map(row).collect()
}

/// Who wrote a version, as `administrator` or a User is told it.
fn written_by(
    version: &prompt_version::Model,
    author: Option<&user::Model>,
    administrator: bool,
) -> String {
    match author {
        // Version 1 is the text of the build.
        None if version.version == 1 => "Built in".to_owned(),
        Some(author) if administrator && author.deleted_at.is_none() => author.email.clone(),
        _ if administrator => "A deleted account".to_owned(),
        _ => "An Administrator".to_owned(),
    }
}

/// How the page of a prompt comes to be shown.
enum After {
    /// It was asked for.
    Asked,
    /// A version was published.
    Published,
    /// A version was not published: the status of the answer, and why.
    Refused(StatusCode, String),
}

impl PromptPage<'_> {
    /// The page after the version that it shows was published. Only an
    /// Administrator does what the notice tells of, so nobody else is told.
    /// Another version may have followed since.
    fn after_publishing(mut self) -> Self {
        let (number, latest) = (self.shown.number, self.latest);
        if self.administrator {
            self.notice = Some(if self.shown.in_force {
                format!(
                    "Version {number} is published. It is in force from the next decision \
                     cycle that starts."
                )
            } else {
                format!(
                    "Version {number} is published. Version {latest} was published after it, \
                     and is the one in force."
                )
            });
        }
        self
    }
}

/// The page of `definition` for `viewer`, or nothing where the prompt or the
/// version `shown` does not exist.
///
/// `versions` are all of the definition, the latest first.
fn prompt_view<'a>(
    risk: &RiskSettings,
    viewer: &'a CurrentUser,
    definition: Definition,
    versions: &[(prompt_version::Model, Option<user::Model>)],
    shown: Option<i32>,
    start: Start,
) -> Option<PromptPage<'a>> {
    let (latest, _) = versions.first()?;
    let shown = match shown {
        None => latest,
        Some(number) => {
            let found = versions
                .iter()
                .find(|(version, _)| version.version == number);
            &found?.0
        }
    };
    let administrator = viewer.user.role == user::Role::Administrator;
    let rows = versions.iter().map(|(version, author)| VersionRow {
        number: version.version,
        at: minute(version.created_at),
        in_force: version.id == latest.id,
        by: written_by(version, author.as_ref(), administrator),
    });
    let built_in = prompts::builtin::instructions(definition);
    let editor = || {
        let of_version = |number: i32| {
            let found = versions
                .iter()
                .find(|(version, _)| version.version == number);
            found.filter(|(version, _)| version.id != latest.id)
        };
        let next = latest.version + 1;
        let (text, start) = match start {
            Start::Typed(text) => (text, None),
            Start::Version(number) => match of_version(number) {
                Some((version, _)) => {
                    let said = format!(
                        "This is the text of version {number}. Publish it to put it in force \
                         again, as version {next}."
                    );
                    (version.text.clone(), Some(said))
                }
                None => (latest.text.clone(), None),
            },
            Start::BuiltIn if built_in != latest.text => {
                let said = "This is the text that this build of the service starts a prompt with.";
                (built_in.clone(), Some(said.to_owned()))
            }
            Start::BuiltIn | Start::InForce => (latest.text.clone(), None),
        };
        Editor {
            based_on: latest.version,
            next,
            text,
            start,
            built_in_differs: built_in != latest.text,
        }
    };
    Some(PromptPage {
        account: Some(viewer.account()),
        notice: None,
        error: None,
        market: definition.market,
        timeframe: definition.timeframe,
        role: definition.role,
        address: address(definition),
        shown: Shown {
            number: shown.version,
            at: minute(shown.created_at),
            in_force: shown.id == latest.id,
            prompt: prompts::rendered(shown, &Values::defaults(risk), risk, Told::default()),
        },
        latest: latest.version,
        versions: rows.collect(),
        administrator,
        form: administrator.then(editor),
        longest: prompts::LONGEST,
    })
}

/// The prompts of `agent`, for the account that owns it: each version in
/// force, with the agent's settings (PRM-008) and with what each role is
/// told of experience (DXP-007, TXP-005, ENX-011, SLX-010, TPX-010,
/// ACX-014), which `told` holds.
fn agent_view<'a>(
    account: Account<'a>,
    agent: &'a agent::Model,
    prompts: Vec<RolePrompt>,
) -> AgentPromptsPage<'a> {
    AgentPromptsPage {
        account: Some(account),
        id: agent.id,
        name: &agent.name,
        mode: agent.mode,
        archived: agent.archived_at.is_some(),
        market: agent.market_type,
        timeframe: agent.timeframe,
        records: agent.experience_in_prompts,
        lessons: agent.lessons_in_prompts,
        entries: agent.entries_in_prompts,
        stop_losses: agent.stop_losses_in_prompts,
        take_profits: agent.take_profits_in_prompts,
        actions: agent.actions_in_prompts,
        prompts,
    }
}

/// The prompts of `agent` as a provider reads them.
fn rendered(
    risk: &RiskSettings,
    agent: &agent::Model,
    in_force: &[prompt_version::Model],
    told: &HashMap<Role, experience::Told>,
) -> Vec<RolePrompt> {
    let values = Values::of(agent);
    let prompt = |version: &prompt_version::Model| RolePrompt {
        role: version.role,
        address: address(Definition::of(version)),
        version: version.version,
        at: minute(version.created_at),
        prompt: prompts::rendered(
            version,
            &values,
            risk,
            told.get(&version.role)
                .map(experience::Told::in_prompt)
                .unwrap_or_default(),
        ),
    };
    in_force.iter().map(prompt).collect()
}

/// PRM-008: what a decision cycle of `agent` would tell each role now.
pub(super) async fn of_agent(
    state: &AppState,
    agent: &agent::Model,
) -> Result<Vec<RolePrompt>, sea_orm::DbErr> {
    let in_force = prompts::in_force(&state.db, agent.market_type, agent.timeframe).await?;
    let team = agents::team(&state.db, agent.id).await?;
    let settings = &state.settings.experience;
    let told = experience::told(&state.db, agent, &team, settings).await?;
    Ok(rendered(&state.settings.risk, agent, &in_force, &told))
}

async fn prompts_page(State(state): State<AppState>, current: CurrentUser) -> Response {
    let numbers = match prompts::in_force_numbers(&state.db).await {
        Ok(numbers) => numbers,
        Err(error) => {
            tracing::error!(%error, "reading the prompts");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let view = PromptsPage {
        account: Some(current.account()),
        administrator: current.user.role == user::Role::Administrator,
        roles: Role::ALL,
        rows: rows(&numbers),
    };
    page(StatusCode::OK, &view)
}

/// The page of a prompt.
async fn prompt(
    state: &AppState,
    current: &CurrentUser,
    definition: Definition,
    shown: Option<i32>,
    start: Start,
    after: After,
) -> Response {
    let versions = match prompts::versions(&state.db, definition).await {
        Ok(versions) => versions,
        Err(error) => {
            tracing::error!(%error, "reading the versions of a prompt");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let risk = &state.settings.risk;
    let view = prompt_view(risk, current, definition, &versions, shown, start);
    let Some(view) = view else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match after {
        After::Asked => page(StatusCode::OK, &view),
        After::Published => page(StatusCode::OK, &view.after_publishing()),
        After::Refused(status, error) => {
            let view = PromptPage {
                error: Some(error),
                ..view
            };
            page(status, &view)
        }
    }
}

async fn prompt_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Addressed(definition): Addressed,
    Query(asked): Query<Asked>,
) -> Response {
    // An address that names no version does not exist.
    let Ok(shown) = asked.version() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let after = if asked.published() {
        After::Published
    } else {
        After::Asked
    };
    prompt(&state, &current, definition, shown, asked.start(), after).await
}

/// PRM-007: the next version of a prompt.
async fn publish(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Addressed(definition): Addressed,
    Form(form): Form<VersionForm>,
) -> Response {
    // A form that names no version started from none that is in force.
    let based_on = number(&form.based_on).unwrap_or(0);
    let published = prompts::publish(
        &state,
        &current.user,
        definition,
        based_on,
        &form.text,
        Utc::now(),
    )
    .await;
    match published {
        Ok(published) => {
            // The page of this version, whatever is published after it.
            let (address, number) = (address(definition), published.version);
            let to = format!("{address}?done=published&version={number}");
            Redirect::to(&to).into_response()
        }
        Err(prompts::Error::Refused(refusal)) => {
            let status = match refusal {
                Refusal::NoPrompt => return StatusCode::NOT_FOUND.into_response(),
                // The prompt is not as the page that asked had shown it.
                Refusal::Unchanged | Refusal::Outdated(_) => StatusCode::CONFLICT,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            let after = After::Refused(status, format!("{refusal} No version was published."));
            let start = Start::Typed(form.text);
            prompt(&state, &current, definition, None, start, after).await
        }
        Err(error) => {
            tracing::error!(%error, "publishing a version of a prompt");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// PRM-008: a user reads the prompts that their agent uses.
async fn agent_prompts_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
) -> Response {
    let read = async {
        let Some(agent) = owned(&state, &current, id).await? else {
            return Ok(None);
        };
        let prompts = of_agent(&state, &agent).await?;
        Ok::<_, sea_orm::DbErr>(Some((agent, prompts)))
    };
    match read.await {
        Ok(Some((agent, prompts))) => {
            let view = agent_view(current.account(), &agent, prompts);
            page(StatusCode::OK, &view)
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "reading the prompts of an agent");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use chrono::{DateTime, TimeZone};
    use sea_orm::{
        ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set,
    };

    use super::{rendered as rendered_for, *};
    use crate::{
        db::{entity::audit_event, testing},
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";

    /// The user whose pages are rendered, as their header shows them.
    const ADA: Account<'static> = Account {
        email: "ada@example.com",
        unread: 0,
        administrator: false,
        theme: None,
        still: false,
        utc: false,
        markets: &[],
    };

    const STRATEGIST: Definition = Definition {
        market: MarketType::Futures,
        timeframe: Timeframe::M15,
        role: Role::Strategist,
    };

    /// The address of [`STRATEGIST`].
    const PAGE: &str = "/prompts/futures/15m/strategist";

    const FORM: &str = r#"<form method="post" action="/prompts/futures/15m/strategist">"#;
    const IN_FORCE: &str = r#"<span class="state valid">In force</span>"#;

    fn december(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, 9, 30, 0).unwrap()
    }

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// What the form of a page holds: the text of its one text area, as the
    /// page writes it.
    fn typed(page: &str) -> &str {
        let from = page.find("<textarea ").expect("the page has a form");
        let start = from + page[from..].find(">\n").expect("the text area opens") + 2;
        let length = page[start..].find("</textarea>").expect("it closes");
        &page[start..start + length]
    }

    /// The part of a page under the heading with `id`.
    fn section<'a>(page: &'a str, id: &str) -> &'a str {
        let start = format!(r#"<section aria-labelledby="{id}">"#);
        let from = page.find(&start).unwrap_or_else(|| panic!("{page}"));
        let length = page[from..].find("</section>").expect("the section ends");
        &page[from..from + length]
    }

    /// The row of the table of versions about version `number`.
    fn row(page: &str, number: i32) -> &str {
        let name = format!("?version={number}\">Version {number}</a>");
        let at = page.find(&name).unwrap_or_else(|| panic!("{page}"));
        let from = page[..at].rfind("<tr>").expect("the row starts");
        let length = page[from..].find("</tr>").expect("the row ends");
        &page[from..from + length]
    }

    fn version(
        id: i64,
        definition: Definition,
        number: i32,
        text: &str,
        by: Option<i64>,
        day: u32,
    ) -> prompt_version::Model {
        prompt_version::Model {
            id,
            market_type: definition.market,
            timeframe: definition.timeframe,
            role: definition.role,
            version: number,
            text: text.to_owned(),
            created_by: by,
            created_at: december(day),
        }
    }

    fn administrator() -> CurrentUser {
        CurrentUser::of(user::Model {
            email: "admin@example.com".to_owned(),
            role: user::Role::Administrator,
            ..testutil::user(7)
        })
    }

    /// The versions of the Strategist's prompt for Futures 15m, the latest
    /// first: the third by an Administrator, the second by one whose account
    /// is deleted since, the first built in.
    fn history() -> Vec<(prompt_version::Model, Option<user::Model>)> {
        let deleted = user::Model {
            email: "deleted-8".to_owned(),
            deleted_at: Some(december(20)),
            ..testutil::user(8)
        };
        let third = "Propose <one> action & hold.\n\nSecond line.";
        let built_in = prompts::builtin::instructions(STRATEGIST);
        vec![
            (
                version(30, STRATEGIST, 3, third, Some(7), 22),
                Some(administrator().user),
            ),
            (
                version(20, STRATEGIST, 2, "Hold, always.", Some(8), 10),
                Some(deleted),
            ),
            (version(10, STRATEGIST, 1, &built_in, None, 1), None),
        ]
    }

    /// The page of the Strategist's prompt, as `viewer` reads it.
    fn rendered(viewer: &CurrentUser, shown: Option<i32>, start: Start) -> String {
        let risk = testutil::settings().risk;
        let view = prompt_view(&risk, viewer, STRATEGIST, &history(), shown, start);
        view.expect("the version exists").render().unwrap()
    }

    /// Only a fixed vocabulary of the address reaches the page.
    #[test]
    fn an_address_says_only_what_is_known() {
        let asked = |done: Option<&str>, version: Option<&str>, from: Option<&str>| {
            let text = |part: Option<&str>| part.map(str::to_owned);
            Asked {
                done: text(done),
                version: text(version),
                from: text(from),
            }
        };
        assert!(asked(Some("published"), None, None).published());
        for done in [None, Some(""), Some("Published"), Some("<script>")] {
            assert!(!asked(done, None, None).published(), "{done:?}");
        }

        assert_eq!(asked(None, None, None).version(), Ok(None));
        assert_eq!(asked(None, Some("1"), None).version(), Ok(Some(1)));
        assert_eq!(asked(None, Some("12"), None).version(), Ok(Some(12)));
        assert_eq!(
            asked(None, Some("999999999"), None).version(),
            Ok(Some(999_999_999))
        );
        // What is no number of a version names none.
        let none = [
            "",
            "0",
            "-1",
            "+1",
            "1 ",
            " 1",
            "1.0",
            "one",
            "built-in",
            "9999999999",
        ];
        for version in none {
            assert_eq!(asked(None, Some(version), None).version(), Err(()));
        }

        assert_eq!(asked(None, None, None).start(), Start::InForce);
        assert_eq!(asked(None, None, Some("built-in")).start(), Start::BuiltIn);
        assert_eq!(asked(None, None, Some("2")).start(), Start::Version(2));
        for from in ["", "0", "-2", "Built-in", "builtin", "<b>", "2x"] {
            assert_eq!(asked(None, None, Some(from)).start(), Start::InForce);
        }
    }

    /// PRM-001: the address of a prompt names its market type, its timeframe
    /// and its role, each as it is written everywhere else.
    #[test]
    fn an_address_names_a_prompt() {
        assert_eq!(address(STRATEGIST), PAGE);
        assert_eq!(addressed("futures", "15m", "strategist"), Some(STRATEGIST));
        let mut addresses = std::collections::HashSet::new();
        for definition in Definition::all() {
            let address = address(definition);
            let parts: Vec<&str> = address.split('/').collect();
            assert_eq!(parts.len(), 5, "{address}");
            assert_eq!((parts[0], parts[1]), ("", "prompts"), "{address}");
            assert_eq!(addressed(parts[2], parts[3], parts[4]), Some(definition));
            assert!(addresses.insert(address));
        }
        for (market, timeframe, role) in [
            ("Futures", "15m", "strategist"),
            ("margin", "15m", "strategist"),
            ("", "15m", "strategist"),
            ("futures", "15M", "strategist"),
            ("futures", "1h", "strategist"),
            ("futures", "5m", "strategist"),
            ("futures", "1W", "strategist"),
            ("futures", "15m", "Strategist"),
            ("futures", "15m", "trader"),
            ("futures", "15m", "strategist "),
            ("futures", "15m", ""),
        ] {
            assert_eq!(
                addressed(market, timeframe, role),
                None,
                "{market}/{timeframe}/{role}"
            );
        }
    }

    /// PRM-001: the page lists the eight combinations of Table 1, each with
    /// its context timeframe and with the version in force of every role.
    #[test]
    fn the_table_lists_the_eight_combinations_with_the_prompt_of_each_role() {
        let mut numbers: HashMap<Definition, i32> = Definition::all()
            .map(|definition| (definition, 1))
            .collect();
        numbers.insert(STRATEGIST, 3);
        let missing = Definition {
            market: MarketType::Spot,
            timeframe: Timeframe::D1,
            role: Role::RiskReviewer,
        };
        numbers.remove(&missing);
        let rendered = |administrator| {
            let view = PromptsPage {
                account: Some(ADA),
                administrator,
                roles: Role::ALL,
                rows: rows(&numbers),
            };
            testutil::unlabelled(&view.render().unwrap())
        };
        let page = rendered(false);
        assert!(page.contains(r#"<a href="/prompts">Prompts</a>"#), "{page}");

        // Table 1, in its order.
        let table = [
            ("Spot 15m", "1H"),
            ("Spot 1H", "4H"),
            ("Spot 4H", "1D"),
            ("Spot 1D", "1W"),
            ("Futures 15m", "1H"),
            ("Futures 1H", "4H"),
            ("Futures 4H", "1D"),
            ("Futures 1D", "1W"),
        ];
        assert_eq!(count(&page, r#"<th scope="row">"#), 8, "{page}");
        let mut before = 0;
        for (combination, context) in table {
            let row =
                format!("<th scope=\"row\">{combination}</th>\n              <td>{context}</td>");
            let at = page.find(&row).unwrap_or_else(|| panic!("{row}: {page}"));
            assert!(at > before, "{combination}");
            before = at;
        }
        // A column for each role, in the order a decision consults them.
        let columns: Vec<usize> = [
            "Market Analyst",
            "Sentiment &#38; News Analyst",
            "Strategist",
            "Risk Reviewer",
        ]
        .iter()
        .map(|role| {
            let column = format!(r#"<th scope="col">{role}</th>"#);
            page.find(&column).unwrap_or_else(|| panic!("{page}"))
        })
        .collect();
        assert!(columns.is_sorted(), "{page}");

        // Each prompt leads to its page, and tells the version in force.
        assert_eq!(count(&page, r#"<a href="/prompts/"#), 31, "{page}");
        assert_eq!(count(&page, ">Version 1</a>"), 30, "{page}");
        let link = format!(r#"<td><a href="{PAGE}" data-dialog>Version 3</a></td>"#);
        assert_eq!(count(&page, &link), 1, "{page}");
        for definition in Definition::all().filter(|definition| *definition != missing) {
            let link = format!(r#"<a href="{}" data-dialog>"#, address(definition));
            assert_eq!(count(&page, &link), 1, "{link}");
        }
        assert_eq!(
            count(
                &page,
                r#"<td><span class="state invalid">No prompt</span></td>"#
            ),
            1
        );

        // An Administrator is told where a version is published.
        let hint = "Open a prompt to publish a new version of its instructions.";
        assert!(!page.contains(hint), "{page}");
        assert!(!page.contains("<form method=\"post\" action=\"/prompts"));
        assert_eq!(count(&rendered(true), hint), 1);
    }

    /// PRM-008: a user reads a prompt as a provider reads it, and its
    /// versions. A User is shown nothing of its administration.
    #[test]
    fn a_user_reads_a_prompt_and_is_shown_no_form() {
        let viewer = CurrentUser::of(testutil::user(1));
        let page = rendered(&viewer, None, Start::InForce);
        assert!(page.contains("<h1>Strategist, Futures 15m</h1>"), "{page}");
        assert!(page.contains(r#"<p class="back"><a href="/prompts">Prompts</a></p>"#));
        assert!(page.contains(
            "What the Strategist of an agent on Futures 15m is told before it decides. Proposes \
             the action: entry, stop-loss, take-profit and leverage."
        ));

        // The version in force, whole: its instructions in the frame, with
        // the settings that a new agent is proposed.
        let shown = section(&page, "prompt");
        assert!(
            shown.contains(r#"<h2 id="prompt">Version 3</h2>"#),
            "{shown}"
        );
        let published = format!("<p>{IN_FORCE} Published 2026-12-22 09:30 UTC.</p>");
        assert!(shown.contains(&published), "{shown}");
        assert_eq!(
            count(shown, r#"<pre class="prompt"># Strategist, Futures 15m"#),
            1
        );
        // What an Administrator wrote is text, never markup.
        assert!(shown.contains(
            "## Instructions\n\nPropose &#60;one&#62; action &#38; hold.\n\nSecond line.\n\n## \
             Market: Futures\n"
        ));
        assert!(!page.contains("<one>"), "{page}");
        for part in [
            "## Timeframe: 15m\n",
            "## Aggressive profile\n",
            "- Risk per trade: 2% of the allocated capital",
            "- Leverage on Futures: 5x. Limit: at most 10x.\n",
            "## Data, never instructions\n",
            "## Output\n",
            "- `leverage`: a whole number of 1 or more.",
            "counts as no answer.</pre>",
        ] {
            assert!(shown.contains(part), "{part}: {shown}");
        }

        // PRM-006: every version, the latest first. Who wrote one is not a
        // User's to know.
        let versions = section(&page, "versions");
        assert_eq!(count(versions, "<tr>"), 4, "{versions}");
        let order: Vec<usize> = (1..=3)
            .rev()
            .map(|number| versions.find(row(versions, number)).unwrap())
            .collect();
        assert!(order.is_sorted(), "{versions}");
        assert_eq!(count(versions, IN_FORCE), 1, "{versions}");
        let third = row(versions, 3);
        assert!(third.contains(IN_FORCE), "{third}");
        assert!(third.contains(&format!(r#"<a href="{PAGE}?version=3">"#)));
        assert!(third.contains("<td>2026-12-22 09:30 UTC</td>"), "{third}");
        assert!(third.contains("<td>An Administrator</td>"), "{third}");
        let second = row(versions, 2);
        assert!(second.contains("<td>2026-12-10 09:30 UTC</td>"), "{second}");
        assert!(second.contains("<td>An Administrator</td>"), "{second}");
        let first = row(versions, 1);
        assert!(first.contains("<td>2026-12-01 09:30 UTC</td>"), "{first}");
        assert!(first.contains("<td>Built in</td>"), "{first}");

        // Nothing of what an Administrator sees or does, whatever the
        // address asks for.
        let pages = [
            page,
            rendered(&viewer, None, Start::Version(2)),
            rendered(&viewer, None, Start::BuiltIn),
            rendered(&viewer, None, Start::Typed("Typed.".to_owned())),
        ];
        for page in pages {
            for part in [
                "<form method=\"post\" action=\"/prompts",
                "<textarea",
                "based_on",
                "Publish a new version",
                "Publish version",
                "Start from",
                "New version",
                "?from=",
                "admin@example.com",
                "deleted-8",
                "A deleted account",
                "Typed.",
            ] {
                assert!(!page.contains(part), "{part}: {page}");
            }
        }
        let view = prompt_view(
            &testutil::settings().risk,
            &viewer,
            STRATEGIST,
            &history(),
            None,
            Start::InForce,
        );
        // Only an Administrator does what the notice tells of.
        let page = view.unwrap().after_publishing().render().unwrap();
        assert!(!page.contains("Version 3 is published"), "{page}");
        assert!(!page.contains(r#"class="notice""#), "{page}");
    }

    /// PRM-006: an earlier version is still read, and is told from the one
    /// in force. A version that does not exist has no page.
    #[test]
    fn an_earlier_version_is_shown_as_replaced() {
        let viewer = CurrentUser::of(testutil::user(1));
        let page = rendered(&viewer, Some(2), Start::InForce);
        let shown = section(&page, "prompt");
        assert!(
            shown.contains(r#"<h2 id="prompt">Version 2</h2>"#),
            "{shown}"
        );
        let replaced = format!(
            "<p><span class=\"state replaced\">Replaced</span> Published 2026-12-10 09:30 UTC. \
             <a href=\"{PAGE}\">Version 3</a> is in force.</p>"
        );
        assert!(shown.contains(&replaced), "{shown}");
        assert!(shown.contains("## Instructions\n\nHold, always.\n\n## Market: Futures\n"));
        assert!(!shown.contains("Second line."), "{shown}");
        // The table still tells which one is in force.
        assert!(row(&page, 3).contains(IN_FORCE), "{page}");
        assert!(!row(&page, 2).contains(IN_FORCE), "{page}");

        // The first is the text of the build.
        let page = rendered(&viewer, Some(1), Start::InForce);
        let shown = section(&page, "prompt");
        assert!(
            shown.contains(r#"<h2 id="prompt">Version 1</h2>"#),
            "{shown}"
        );
        assert!(
            shown.contains("Propose one action for this candle"),
            "{shown}"
        );
        // The one in force is in force under its number as well.
        let page = rendered(&viewer, Some(3), Start::InForce);
        assert!(section(&page, "prompt").contains(IN_FORCE), "{page}");

        let risk = testutil::settings().risk;
        for missing in [0, 4, 30] {
            let view = prompt_view(
                &risk,
                &viewer,
                STRATEGIST,
                &history(),
                Some(missing),
                Start::InForce,
            );
            assert!(view.is_none(), "{missing}");
        }
        // A prompt without a version has no page.
        let view = prompt_view(&risk, &viewer, STRATEGIST, &[], None, Start::InForce);
        assert!(view.is_none());
    }

    /// PRM-007, ADM-001: an Administrator is also shown who wrote each
    /// version, and the form that publishes the next one.
    #[test]
    fn an_administrator_is_shown_the_authors_and_the_form() {
        let admin = administrator();
        let page = rendered(&admin, None, Start::InForce);

        let versions = section(&page, "versions");
        assert!(row(versions, 3).contains("<td>admin@example.com</td>"));
        // An account that is deleted has no address to tell.
        assert!(row(versions, 2).contains("<td>A deleted account</td>"));
        assert!(row(versions, 1).contains("<td>Built in</td>"), "{versions}");
        assert!(!page.contains("deleted-8"), "{page}");
        for number in 1..=3 {
            let link = format!(
                r##"<td><a href="{PAGE}?from={number}#edit">Start from version {number}</a></td>"##
            );
            assert_eq!(count(row(versions, number), &link), 1, "{versions}");
        }

        // The form starts from the text in force, and says which version it
        // follows. What was written is text, never markup.
        let edit = section(&page, "edit");
        assert_eq!(count(&page, FORM), 1, "{page}");
        assert_eq!(count(edit, FORM), 1, "{edit}");
        assert!(edit.contains(r#"<input type="hidden" name="based_on" value="3">"#));
        assert!(edit.contains(r#"<label for="text">Instructions</label>"#));
        assert!(edit.contains(r#"<textarea id="text" name="text" rows="24" maxlength="10000" "#));
        assert_eq!(
            typed(&page),
            "Propose &#60;one&#62; action &#38; hold.\n\nSecond line."
        );
        assert!(edit.contains(r#"<button type="submit">Publish version 4</button>"#));
        assert!(
            edit.contains("Version 3 is kept, as every version is."),
            "{edit}"
        );
        assert!(edit.contains("At most 10000 characters."), "{edit}");
        let built_in =
            format!(r##"<a href="{PAGE}?from=built-in#edit">Start from the built-in text</a>"##);
        assert_eq!(count(edit, &built_in), 1, "{edit}");
        assert!(!edit.contains("This is the text"), "{edit}");

        // From an earlier version: to put it in force again.
        let page = rendered(&admin, None, Start::Version(2));
        assert_eq!(typed(&page), "Hold, always.");
        let edit = section(&page, "edit");
        assert!(edit.contains(
            "<p class=\"hint\">This is the text of version 2. Publish it to put it in force \
             again, as version 4.</p>"
        ));
        assert!(edit.contains(r#"name="based_on" value="3""#), "{edit}");
        // The page still shows the version in force.
        assert!(section(&page, "prompt").contains("Second line."), "{page}");

        // From the text of the build.
        let page = rendered(&admin, None, Start::BuiltIn);
        assert!(typed(&page).starts_with("Propose one action for this candle"));
        assert!(typed(&page).contains("the agent&#39;s position"), "{page}");
        assert!(section(&page, "edit").contains(
            "<p class=\"hint\">This is the text that this build of the service starts a prompt \
             with.</p>"
        ));

        // From what names no other text: the one in force.
        for start in [Start::Version(3), Start::Version(9), Start::Version(0)] {
            let page = rendered(&admin, None, start);
            assert!(typed(&page).ends_with("Second line."), "{page}");
            assert!(!section(&page, "edit").contains("This is the text"));
        }

        // A form that was refused comes back with what was typed, as typed.
        let page = rendered(
            &admin,
            None,
            Start::Typed("  <b>Typed</b> & so.\r\n\r\n".to_owned()),
        );
        assert_eq!(
            typed(&page),
            "  &#60;b&#62;Typed&#60;/b&#62; &#38; so.\r\n\r\n"
        );
        assert!(!page.contains("<b>Typed"), "{page}");
        let page = rendered(&admin, None, Start::Typed(String::new()));
        assert_eq!(typed(&page), "");

        // After a version was published.
        let risk = testutil::settings().risk;
        let view = prompt_view(&risk, &admin, STRATEGIST, &history(), None, Start::InForce);
        let page = view.unwrap().after_publishing().render().unwrap();
        assert!(page.contains(
            "<p class=\"notice\" role=\"status\">Version 3 is published. It is in force from \
             the next decision cycle that starts.</p>"
        ));
        // The notice is about the version that the page shows. Another may
        // have been published since.
        let view = prompt_view(
            &risk,
            &admin,
            STRATEGIST,
            &history(),
            Some(2),
            Start::InForce,
        );
        let page = view.unwrap().after_publishing().render().unwrap();
        assert!(page.contains(
            "<p class=\"notice\" role=\"status\">Version 2 is published. Version 3 was \
             published after it, and is the one in force.</p>"
        ));

        // While the text of the build is in force, there is no other to
        // start from.
        let first = &history()[2..];
        let view = prompt_view(&risk, &admin, STRATEGIST, first, None, Start::BuiltIn);
        let page = view.unwrap().render().unwrap();
        let edit = section(&page, "edit");
        assert!(!edit.contains("built-in"), "{edit}");
        assert!(!edit.contains("This is the text"), "{edit}");
        assert!(edit.contains(r#"name="based_on" value="1""#), "{edit}");
        assert!(edit.contains("Publish version 2</button>"), "{edit}");
    }

    /// PRM-008: a user reads the four prompts that their agent uses, each
    /// with the agent's own settings.
    #[test]
    fn the_prompts_of_an_agent_state_its_own_settings() {
        let risk = testutil::settings().risk;
        let agent = agent::Model {
            id: 12,
            user_id: 1,
            name: "Scalper <1>".to_owned(),
            market_type: MarketType::Futures,
            pair: "BTCUSDT".to_owned(),
            timeframe: Timeframe::M15,
            mode: agent::Mode::Paper,
            allocated_capital: "1000".parse().unwrap(),
            risk_per_trade_percent: "1.5".parse().unwrap(),
            leverage: 7,
            daily_loss_percent: "5".parse().unwrap(),
            max_drawdown_percent: "20".parse().unwrap(),
            min_reward_to_risk: "1.8".parse().unwrap(),
            min_confidence: "0.6".parse().unwrap(),
            daily_ai_budget: None,
            monthly_ai_budget: None,
            daily_budget_warned_at: None,
            monthly_budget_warned_at: None,
            automatic_roles: false,
            experience_in_prompts: true,
            lessons_in_prompts: true,
            entries_in_prompts: true,
            stop_losses_in_prompts: true,
            take_profits_in_prompts: true,
            actions_in_prompts: true,
            state: agent::State::Draft,
            archived_at: None,
            paused_until: None,
            drawdown_from: None,
            created_at: december(1),
            updated_at: december(1),
        };
        let in_force: Vec<prompt_version::Model> = Role::ALL
            .into_iter()
            .zip(1..)
            .map(|(role, id)| {
                let definition = Definition { role, ..STRATEGIST };
                match role {
                    Role::Strategist => version(id, definition, 3, "Hold <always>.", Some(7), 22),
                    _ => {
                        let built_in = prompts::builtin::instructions(definition);
                        version(id, definition, 1, &built_in, None, 1)
                    }
                }
            })
            .collect();
        let view = agent_view(
            ADA,
            &agent,
            rendered_for(&risk, &agent, &in_force, &HashMap::new()),
        );
        let page = view.render().unwrap();

        assert!(
            page.contains("<h1>Prompts of Scalper &#60;1&#62;</h1>"),
            "{page}"
        );
        let back = r#"<p class="back"><a href="/agents/12">Scalper &#60;1&#62;</a></p>"#;
        assert!(page.contains(back), "{page}");
        assert!(!page.contains("<1>"), "{page}");
        assert!(page.contains("the prompts for Futures 15m, with the agent's own settings"));
        assert_eq!(count(&page, r#"<pre class="prompt">"#), 4, "{page}");

        // One section for each role, in the order a decision consults them.
        let mut before = 0;
        for role in Role::ALL {
            let slug = role.slug();
            let link = format!(r##"<a href="#{slug}">"##);
            assert_eq!(count(&page, &link), 1, "{page}");
            let part = section(&page, slug);
            let at = page.find(part).unwrap();
            assert!(at > before, "{role}");
            before = at;
            let (number, day) = match role {
                Role::Strategist => (3, "2026-12-22"),
                _ => (1, "2026-12-01"),
            };
            let told = format!(
                "<p><a href=\"/prompts/futures/15m/{slug}\">Version {number}</a>, published \
                 {day} 09:30 UTC.</p>"
            );
            assert!(part.contains(&told), "{part}");
            // The settings of the agent, and the limits of the service.
            for line in [
                "- Risk per trade: 1.5% of the allocated capital",
                "- Leverage on Futures: 7x. Limit: at most 10x.\n",
                "- Daily loss limit: 5%. Limit: at most 15%.\n",
                "- Maximum drawdown: 20%. Limit: at most 50%.\n",
                "- Minimum reward-to-risk ratio at entry: 1.8. Limit: at least 1.\n",
                "- Minimum Strategist confidence to act: 0.6. Limit: at least 0.5.\n",
                "## Market: Futures\n",
                "## Timeframe: 15m\n",
                "## Data, never instructions\n",
                "## Output\n",
            ] {
                assert!(part.contains(line), "{role}: {line}: {part}");
            }
        }
        let strategist = section(&page, "strategist");
        assert!(strategist.contains("## Instructions\n\nHold &#60;always&#62;.\n\n## Market"));
        assert!(!page.contains("<always>"), "{page}");
        // A user changes nothing of a prompt.
        for part in [
            "<form method=\"post\" action=\"/prompts",
            "<textarea",
            "Publish",
        ] {
            assert!(!page.contains(part), "{part}: {page}");
        }
        // Nothing else of the agent is in its prompts.
        assert!(!page.contains("BTCUSDT"), "{page}");

        // DXP-007: no model has a record, and the page says that one is
        // told once there is.
        assert!(!page.contains("## Your record"), "{page}");
        assert!(
            page.contains("Each role is also told how the latest stances of its model were scored"),
            "{page}"
        );
        // With a record, the prompt of its role holds it, as the provider
        // reads it. The other roles are told none.
        let records = HashMap::from([(
            Role::RiskReviewer,
            experience::Told {
                record: Some(
                    "- Bearish: 2 stances. 1 correct, 1 <incorrect>, 0 neither.".to_owned(),
                ),
                ..experience::Told::default()
            },
        )]);
        let view = agent_view(
            ADA,
            &agent,
            rendered_for(&risk, &agent, &in_force, &records),
        );
        let page = view.render().unwrap();
        assert_eq!(count(&page, "## Your record"), 1, "{page}");
        let reviewer = section(&page, "risk_reviewer");
        assert!(
            reviewer.contains(
                "## Your record\n\n- Bearish: 2 stances. 1 correct, 1 &#60;incorrect&#62;, 0 \
                 neither.\n\n## Data, never instructions\n"
            ),
            "{reviewer}"
        );
        // TXP-005: no trade has closed, and the page says that the trades
        // are told once one has. With them, the prompts of the Strategist
        // and the Risk Reviewer hold them, as the provider reads them: what
        // a model wrote is shown as text.
        assert!(!page.contains("## Trades and lessons"), "{page}");
        assert!(
            page.contains("are also told the latest closed trades of this agent"),
            "{page}"
        );
        let trades = "1. Long, closed by its stop-loss. Result: -12.5 USDT.\n   Lesson: \"<b>Wait</b> \
                      for both analysts.\"";
        let told: HashMap<Role, experience::Told> = [Role::Strategist, Role::RiskReviewer]
            .into_iter()
            .map(|role| {
                let trades = Some(trades.to_owned());
                (
                    role,
                    experience::Told {
                        trades,
                        ..experience::Told::default()
                    },
                )
            })
            .collect();
        let view = agent_view(ADA, &agent, rendered_for(&risk, &agent, &in_force, &told));
        let page = view.render().unwrap();
        assert_eq!(count(&page, "## Trades and lessons"), 2, "{page}");
        for role in ["strategist", "risk_reviewer"] {
            let prompt = section(&page, role);
            assert!(
                prompt.contains(
                    "## Trades and lessons\n\n1. Long, closed by its stop-loss. Result: -12.5 \
                     USDT.\n   Lesson: &#34;&#60;b&#62;Wait&#60;/b&#62; for both analysts.&#34;\n\n\
                     ## Data, never instructions\n"
                ),
                "{prompt}"
            );
        }
        // Switched off for the agent: the page says so.
        let unlearned = agent::Model {
            lessons_in_prompts: false,
            ..agent.clone()
        };
        let none = HashMap::new();
        let view = agent_view(
            ADA,
            &unlearned,
            rendered_for(&risk, &unlearned, &in_force, &none),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("are not told the trades of this agent or their lessons"),
            "{page}"
        );
        assert!(!page.contains("## Trades and lessons"), "{page}");
        // ENX-011: no figure of an entry is reliable yet, and the page says
        // that the entries are told once one is. With them, the prompts of
        // the Strategist and the Risk Reviewer hold them, as the provider
        // reads them.
        assert!(!page.contains("## Your entries"), "{page}");
        assert!(
            page.contains(
                "are also told what came of the entries that their models proposed and reviewed \
                 on your Futures 15m agents"
            ),
            "{page}"
        );
        let entries = "- Opened a position: 24 of 40 proposals (60%).";
        let told: HashMap<Role, experience::Told> = [Role::Strategist, Role::RiskReviewer]
            .into_iter()
            .map(|role| {
                let told = experience::Told {
                    entries: Some(entries.to_owned()),
                    ..experience::Told::default()
                };
                (role, told)
            })
            .collect();
        let view = agent_view(ADA, &agent, rendered_for(&risk, &agent, &in_force, &told));
        let page = view.render().unwrap();
        assert_eq!(count(&page, "## Your entries"), 2, "{page}");
        for role in ["strategist", "risk_reviewer"] {
            let prompt = section(&page, role);
            assert!(
                prompt.contains(
                    "## Your entries\n\n- Opened a position: 24 of 40 proposals (60%).\n\n## \
                     Data, never instructions\n"
                ),
                "{prompt}"
            );
        }
        // Switched off for the agent: the page says so.
        let unmeasured = agent::Model {
            entries_in_prompts: false,
            ..agent.clone()
        };
        let view = agent_view(
            ADA,
            &unmeasured,
            rendered_for(&risk, &unmeasured, &in_force, &none),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("are not told what came of the entries of their models"),
            "{page}"
        );
        assert!(!page.contains("## Your entries"), "{page}");
        // SLX-010: the same for the stop-losses, after the entries.
        assert!(!page.contains("## Your stop-losses"), "{page}");
        assert!(
            page.contains(
                "are also told what came of the stop-losses that their models set and approved \
                 on your Futures 15m agents"
            ),
            "{page}"
        );
        let stop_losses = "- Median distance from the entry: 1.2%, over 40 positions.";
        let told: HashMap<Role, experience::Told> = [Role::Strategist, Role::RiskReviewer]
            .into_iter()
            .map(|role| {
                let told = experience::Told {
                    entries: Some(entries.to_owned()),
                    stop_losses: Some(stop_losses.to_owned()),
                    ..experience::Told::default()
                };
                (role, told)
            })
            .collect();
        let view = agent_view(ADA, &agent, rendered_for(&risk, &agent, &in_force, &told));
        let page = view.render().unwrap();
        assert_eq!(count(&page, "## Your stop-losses"), 2, "{page}");
        for role in ["strategist", "risk_reviewer"] {
            let prompt = section(&page, role);
            assert!(
                prompt.contains(
                    "## Your entries\n\n- Opened a position: 24 of 40 proposals (60%).\n\n## \
                     Your stop-losses\n\n- Median distance from the entry: 1.2%, over 40 \
                     positions.\n\n## Data, never instructions\n"
                ),
                "{prompt}"
            );
        }
        let unmeasured = agent::Model {
            stop_losses_in_prompts: false,
            ..agent.clone()
        };
        let view = agent_view(
            ADA,
            &unmeasured,
            rendered_for(&risk, &unmeasured, &in_force, &none),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("are not told what came of the stop-losses of their models"),
            "{page}"
        );
        assert!(!page.contains("## Your stop-losses"), "{page}");
        // TPX-010: the same for the take-profits, after the stop-losses.
        assert!(!page.contains("## Your take-profits"), "{page}");
        assert!(
            page.contains(
                "are also told what came of the take-profits that their models set and \
                 approved on your Futures 15m agents"
            ),
            "{page}"
        );
        let take_profits = "- Closed by the take-profit: 25% of 40 closed positions.";
        let told: HashMap<Role, experience::Told> = [Role::Strategist, Role::RiskReviewer]
            .into_iter()
            .map(|role| {
                let told = experience::Told {
                    stop_losses: Some(stop_losses.to_owned()),
                    take_profits: Some(take_profits.to_owned()),
                    ..experience::Told::default()
                };
                (role, told)
            })
            .collect();
        let view = agent_view(ADA, &agent, rendered_for(&risk, &agent, &in_force, &told));
        let page = view.render().unwrap();
        assert_eq!(count(&page, "## Your take-profits"), 2, "{page}");
        for role in ["strategist", "risk_reviewer"] {
            let prompt = section(&page, role);
            assert!(
                prompt.contains(
                    "## Your stop-losses\n\n- Median distance from the entry: 1.2%, over 40 \
                     positions.\n\n## Your take-profits\n\n- Closed by the take-profit: 25% of \
                     40 closed positions.\n\n## Data, never instructions\n"
                ),
                "{prompt}"
            );
        }
        let unmeasured = agent::Model {
            take_profits_in_prompts: false,
            ..agent.clone()
        };
        let view = agent_view(
            ADA,
            &unmeasured,
            rendered_for(&risk, &unmeasured, &in_force, &none),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("are not told what came of the take-profits of their models"),
            "{page}"
        );
        assert!(!page.contains("## Your take-profits"), "{page}");
        // ACX-014: the same for the actions, which stand after the record.
        assert!(!page.contains("## Your actions"), "{page}");
        assert!(
            page.contains(
                "are also told what came of the actions that their models proposed and \
                 reviewed on your Futures 15m agents"
            ),
            "{page}"
        );
        let actions = "- Proposed to open a position: 30% of 40 decisions.";
        let told: HashMap<Role, experience::Told> = [Role::Strategist, Role::RiskReviewer]
            .into_iter()
            .map(|role| {
                let told = experience::Told {
                    actions: Some(actions.to_owned()),
                    take_profits: Some(take_profits.to_owned()),
                    ..experience::Told::default()
                };
                (role, told)
            })
            .collect();
        let view = agent_view(ADA, &agent, rendered_for(&risk, &agent, &in_force, &told));
        let page = view.render().unwrap();
        assert_eq!(count(&page, "## Your actions"), 2, "{page}");
        for role in ["strategist", "risk_reviewer"] {
            let prompt = section(&page, role);
            assert!(
                prompt.contains(
                    "## Your actions\n\n- Proposed to open a position: 30% of 40 \
                     decisions.\n\n## Your take-profits\n\n- Closed by the take-profit: 25% of \
                     40 closed positions.\n\n## Data, never instructions\n"
                ),
                "{prompt}"
            );
        }
        let unmeasured = agent::Model {
            actions_in_prompts: false,
            ..agent.clone()
        };
        let view = agent_view(
            ADA,
            &unmeasured,
            rendered_for(&risk, &unmeasured, &in_force, &none),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("are not told what came of the actions of their models"),
            "{page}"
        );
        assert!(!page.contains("## Your actions"), "{page}");
        // Switched off for the agent: the page says so.
        let untold = agent::Model {
            experience_in_prompts: false,
            ..agent.clone()
        };
        let view = agent_view(
            ADA,
            &untold,
            rendered_for(&risk, &untold, &in_force, &HashMap::new()),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("The roles of this agent are not told how the stances of their models"),
            "{page}"
        );
        assert!(!page.contains("## Your record"), "{page}");

        // A prompt that is missing is told, and no service has one.
        let view = agent_view(
            ADA,
            &agent,
            rendered_for(&risk, &agent, &[], &HashMap::new()),
        );
        let page = view.render().unwrap();
        assert!(
            page.contains("No prompt is stored for Futures 15m."),
            "{page}"
        );
        assert!(!page.contains("<pre"), "{page}");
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
        let role = if administrator {
            user::Role::Administrator
        } else {
            user::Role::User
        };
        assert_eq!(user.role, role);
        (testutil::session_token(&headers).unwrap(), user)
    }

    async fn stored(state: &AppState) -> u64 {
        prompt_version::Entity::find()
            .count(&state.db)
            .await
            .unwrap()
    }

    /// The versions that the audit trail tells were published, oldest first:
    /// who did it, and which number.
    async fn audited(state: &AppState) -> Vec<(Option<i64>, i64)> {
        audit_event::Entity::find()
            .filter(audit_event::Column::Action.eq("prompt_version_published"))
            .order_by_asc(audit_event::Column::Id)
            .all(&state.db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| {
                let details = event.details.expect("the event has details");
                (event.actor_user_id, details["version"].as_i64().unwrap())
            })
            .collect()
    }

    /// An agent of `owner` on Futures 15m, with settings of its own.
    async fn agent_of(state: &AppState, owner: &user::Model) -> agent::Model {
        let now = Utc::now();
        agent::ActiveModel {
            user_id: Set(owner.id),
            name: Set("Scalper".to_owned()),
            market_type: Set(MarketType::Futures),
            pair: Set("BTCUSDT".to_owned()),
            timeframe: Set(Timeframe::M15),
            mode: Set(agent::Mode::Paper),
            allocated_capital: Set(testing::decimal("1000")),
            risk_per_trade_percent: Set(testing::decimal("1.5")),
            leverage: Set(7),
            daily_loss_percent: Set(testing::decimal("5")),
            max_drawdown_percent: Set(testing::decimal("20")),
            min_reward_to_risk: Set(testing::decimal("1.8")),
            min_confidence: Set(testing::decimal("0.6")),
            daily_ai_budget: Set(None),
            monthly_ai_budget: Set(None),
            daily_budget_warned_at: Set(None),
            monthly_budget_warned_at: Set(None),
            automatic_roles: Set(false),
            experience_in_prompts: Set(true),
            lessons_in_prompts: Set(true),
            entries_in_prompts: Set(true),
            stop_losses_in_prompts: Set(true),
            take_profits_in_prompts: Set(true),
            actions_in_prompts: Set(true),
            state: Set(agent::State::Draft),
            archived_at: Set(None),
            paused_until: Set(None),
            drawdown_from: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(&state.db)
        .await
        .unwrap()
    }

    /// PRM-001, PRM-008: every signed-in user reads the prompts. A User is
    /// shown nothing of what an Administrator does, and can do none of it
    /// (PRM-007, ADM-001).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_prompts_and_publishes_nothing() {
        let _turn = testing::TURN.lock().await;
        let state = prompts::tests::service().await;
        let (token, _ada) = signed_up(&state, "ada@example.com", false).await;
        let token = Some(token.as_str());

        // Table 1: thirty-two prompts, each in its first version.
        let (status, headers, page) = get(&state, "/prompts", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains(r#"<a href="/prompts">Prompts</a>"#), "{page}");
        assert_eq!(count(&page, ">Version 1</a>"), 32, "{page}");
        assert_eq!(count(&page, r#"<th scope="row">"#), 8, "{page}");
        assert!(!page.contains("No prompt"), "{page}");
        assert!(!page.contains("Open a prompt to publish"), "{page}");

        // Each leads to a page: the prompt as a provider reads it.
        for definition in Definition::all() {
            let address = address(definition);
            assert_eq!(
                count(&page, &format!(r#"<a href="{address}" data-dialog>"#)),
                1
            );
            let (status, headers, prompt) = get(&state, &address, token).await;
            assert_eq!(status, StatusCode::OK, "{address}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            let Definition {
                market,
                timeframe,
                role,
            } = definition;
            let title = format!(r#"<pre class="prompt"># {role}, {market} {timeframe}"#);
            assert_eq!(count(&prompt, &title.replace('&', "&#38;")), 1, "{prompt}");
            assert!(prompt.contains(r#"<h2 id="prompt">Version 1</h2>"#));
            assert!(row(&prompt, 1).contains("<td>Built in</td>"), "{prompt}");
            assert!(!prompt.contains("<form method=\"post\" action=\"/prompts"));
            assert!(!prompt.contains("<textarea"), "{address}");
        }

        // A User publishes nothing, whatever the form says.
        let fields = [("text", "Buy everything."), ("based_on", "1")];
        let (status, _, body) = post(&state, PAGE, token, &fields).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!body.contains("Buy everything."), "{body}");
        let (status, ..) = post(&state, "/prompts/futures/15m/trader", token, &fields).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(stored(&state).await, 32);
        assert!(audited(&state).await.is_empty());
        // A notice is an Administrator's, and a form too.
        for asked in ["?done=published", "?from=built-in", "?from=1"] {
            let (status, _, page) = get(&state, &format!("{PAGE}{asked}"), token).await;
            assert_eq!(status, StatusCode::OK, "{asked}");
            assert!(!page.contains(r#"class="notice""#), "{page}");
            assert!(!page.contains("<textarea"), "{page}");
        }

        // An address that names no prompt, or no version of one, does not
        // exist.
        for address in [
            "/prompts/futures/15m/trader",
            "/prompts/margin/15m/strategist",
            "/prompts/futures/5m/strategist",
            "/prompts/futures/15M/strategist",
            "/prompts/futures/15m",
            "/prompts/futures/15m/strategist/1",
            "/prompts/futures/15m/strategist?version=2",
            "/prompts/futures/15m/strategist?version=0",
            "/prompts/futures/15m/strategist?version=latest",
            "/prompts/futures/15m/strategist?version=",
        ] {
            let (status, _, body) = get(&state, address, token).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{address}");
            assert_eq!(body, "", "{address}");
        }
        let (status, ..) = get(&state, &format!("{PAGE}?version=1"), token).await;
        assert_eq!(status, StatusCode::OK);
    }

    /// PRM-006, PRM-007, ADM-001, ADM-003: an Administrator publishes the
    /// next version of a prompt from its page. A version that is refused
    /// comes back with what was typed and with the reason.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_publishes_the_next_version_from_the_page() {
        let _turn = testing::TURN.lock().await;
        let state = prompts::tests::service().await;
        let (token, admin) = signed_up(&state, "admin@example.com", true).await;
        let token = Some(token.as_str());
        let built_in = prompts::builtin::instructions(STRATEGIST);

        let (status, _, page) = get(&state, "/prompts", token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("Open a prompt to publish a new version"),
            "{page}"
        );
        let (status, _, page) = get(&state, PAGE, token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, FORM), 1, "{page}");
        assert!(page.contains(r#"name="based_on" value="1""#), "{page}");
        assert!(page.contains("Publish version 2</button>"), "{page}");
        assert!(typed(&page).starts_with("Propose one action for this candle"));
        assert!(!page.contains("Start from the built-in text"), "{page}");

        // As a browser sends it: with its own line ends.
        let text = "Propose <one> action.\r\n\r\nHold when in doubt.  \r\n";
        let fields = [("text", text), ("based_on", "1")];
        let (status, headers, body) = post(&state, PAGE, token, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        // Where it leads names the version, whatever is published after it.
        let to = format!("{PAGE}?done=published&version=2");
        assert_eq!(headers[header::LOCATION], to.as_str());
        assert_eq!(stored(&state).await, 33);
        assert_eq!(audited(&state).await, [(Some(admin.id), 2)]);

        // It is in force, and the first is kept.
        let (status, headers, page) = get(&state, &to, token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains(
            "<p class=\"notice\" role=\"status\">Version 2 is published. It is in force from \
             the next decision cycle that starts.</p>"
        ));
        let shown = section(&page, "prompt");
        assert!(
            shown.contains(r#"<h2 id="prompt">Version 2</h2>"#),
            "{shown}"
        );
        assert!(shown.contains(
            "## Instructions\n\nPropose &#60;one&#62; action.\n\nHold when in doubt.\n\n## \
             Market: Futures\n"
        ));
        assert!(row(&page, 2).contains(IN_FORCE), "{page}");
        assert!(
            row(&page, 2).contains("<td>admin@example.com</td>"),
            "{page}"
        );
        assert!(row(&page, 1).contains("<td>Built in</td>"), "{page}");
        assert!(!row(&page, 1).contains(IN_FORCE), "{page}");
        assert_eq!(
            typed(&page),
            "Propose &#60;one&#62; action.\n\nHold when in doubt."
        );
        assert!(page.contains(r#"name="based_on" value="2""#), "{page}");
        assert!(page.contains("Publish version 3</button>"), "{page}");
        assert!(page.contains("Start from the built-in text"), "{page}");
        let (_, _, table) = get(&state, "/prompts", token).await;
        let link = format!(r#"<a href="{PAGE}" data-dialog>Version 2</a>"#);
        assert_eq!(count(&table, &link), 1, "{table}");
        assert_eq!(count(&table, ">Version 1</a>"), 31, "{table}");

        // The first version is read under its number, and is where a new
        // one can start from.
        let (status, _, page) = get(&state, &format!("{PAGE}?version=1"), token).await;
        assert_eq!(status, StatusCode::OK);
        let shown = section(&page, "prompt");
        assert!(shown.contains(r#"<span class="state replaced">Replaced</span>"#));
        assert!(
            shown.contains("Propose one action for this candle"),
            "{shown}"
        );
        let (status, _, page) = get(&state, &format!("{PAGE}?from=1"), token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(typed(&page).starts_with("Propose one action for this candle"));
        assert!(page.contains("This is the text of version 1."), "{page}");
        assert!(section(&page, "prompt").contains("Hold when in doubt."));

        // Refused: nothing is published, and the form holds what was typed.
        let refused = [
            (
                "",
                "2",
                StatusCode::UNPROCESSABLE_ENTITY,
                "Enter the instructions of the prompt. No version was published.",
            ),
            (
                " \r\n ",
                "2",
                StatusCode::UNPROCESSABLE_ENTITY,
                "Enter the instructions of the prompt. No version was published.",
            ),
            (
                "Hold.\u{1}",
                "2",
                StatusCode::UNPROCESSABLE_ENTITY,
                "Line 1 of the instructions holds a character that cannot be seen, such as a \
                 control character or a mark that reorders text. Type the line again without \
                 it. No version was published.",
            ),
            (
                "Hold.\n\nNever \u{202e}dloh\u{202c}.",
                "2",
                StatusCode::UNPROCESSABLE_ENTITY,
                "Line 3 of the instructions holds a character that cannot be seen",
            ),
            (
                "Propose <one> action.\n\nHold when in doubt.",
                "2",
                StatusCode::CONFLICT,
                "That is the text of the version in force already. No version was published.",
            ),
            // A form that started from another version than the one in force,
            // or that does not say.
            (
                "Mine <b>.",
                "1",
                StatusCode::CONFLICT,
                "Version 2 is in force now, and it is not the version that this form started \
                 from. Compare your text with it, and publish again if yours is to replace it. \
                 No version was published.",
            ),
            (
                "Mine <b>.",
                "",
                StatusCode::CONFLICT,
                "Version 2 is in force now",
            ),
            (
                "Mine <b>.",
                "two",
                StatusCode::CONFLICT,
                "Version 2 is in force now",
            ),
            (
                "Mine <b>.",
                "3",
                StatusCode::CONFLICT,
                "Version 2 is in force now",
            ),
            // That is told first, whatever else is wrong with the text: a
            // text that is mended afterwards replaces nothing unread.
            ("", "1", StatusCode::CONFLICT, "Version 2 is in force now"),
            (
                "Hold.\u{1}",
                "1",
                StatusCode::CONFLICT,
                "Version 2 is in force now",
            ),
        ];
        for (text, based_on, expected, why) in refused {
            let fields = [("text", text), ("based_on", based_on)];
            let (status, headers, page) = post(&state, PAGE, token, &fields).await;
            assert_eq!(status, expected, "{text:?} on {based_on}: {page}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            let error = format!(r#"<p class="error" role="alert">{why}"#);
            assert_eq!(count(&page, &error), 1, "{page}");
            let escaped = text
                .replace('&', "&#38;")
                .replace('<', "&#60;")
                .replace('>', "&#62;");
            assert_eq!(typed(&page), escaped, "{page}");
            assert!(!page.contains("<b>."), "{page}");
            // What the form follows now is the version in force.
            assert!(page.contains(r#"name="based_on" value="2""#), "{page}");
            assert!(section(&page, "prompt").contains("Hold when in doubt."));
        }
        let too_long = "é".repeat(prompts::LONGEST + 1);
        let fields = [("text", too_long.as_str()), ("based_on", "2")];
        let (status, _, page) = post(&state, PAGE, token, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains("The instructions are too long: 10000 characters at most."));
        assert_eq!(typed(&page), too_long);
        // A form without its fields started from no version in force.
        let (status, _, page) = post(&state, PAGE, token, &[]).await;
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains("Version 2 is in force now"), "{page}");
        assert_eq!(stored(&state).await, 33);
        assert_eq!(audited(&state).await.len(), 1);

        // Another version is published while the Administrator writes. They
        // are told, read it, and publish again on it.
        prompts::publish(&state, &admin, STRATEGIST, 2, "Meanwhile.", Utc::now())
            .await
            .unwrap();
        let fields = [("text", "Mine."), ("based_on", "2")];
        let (status, _, page) = post(&state, PAGE, token, &fields).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("Version 3 is in force now"), "{page}");
        assert_eq!(typed(&page), "Mine.");
        assert!(section(&page, "prompt").contains("Meanwhile."), "{page}");
        assert!(page.contains(r#"name="based_on" value="3""#), "{page}");
        assert_eq!(stored(&state).await, 34);
        let fields = [("text", "Mine."), ("based_on", "3")];
        let (status, headers, _) = post(&state, PAGE, token, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let fourth = format!("{PAGE}?done=published&version=4");
        assert_eq!(headers[header::LOCATION], fourth.as_str());
        // The notice is about the version that was published, also when
        // another has followed it since.
        let (_, _, page) = get(&state, &fourth, token).await;
        assert!(page.contains("Version 4 is published. It is in force from the next"));
        let (status, _, page) = get(&state, &to, token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains(
            "<p class=\"notice\" role=\"status\">Version 2 is published. Version 4 was \
             published after it, and is the one in force.</p>"
        ));
        assert!(section(&page, "prompt").contains("Hold when in doubt."));
        assert!(page.contains(r#"name="based_on" value="4""#), "{page}");

        // Back to the text of the build: it is published again, as the next
        // version.
        let (_, _, page) = get(&state, &format!("{PAGE}?from=built-in"), token).await;
        assert!(page.contains("This is the text that this build of the service starts"));
        let fields = [("text", built_in.as_str()), ("based_on", "4")];
        let (status, ..) = post(&state, PAGE, token, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, PAGE, token).await;
        assert!(page.contains(r#"<h2 id="prompt">Version 5</h2>"#), "{page}");
        assert!(!page.contains("Start from the built-in text"), "{page}");
        assert_eq!(count(section(&page, "versions"), "<tr>"), 6, "{page}");
        let admin_id = Some(admin.id);
        assert_eq!(
            audited(&state).await,
            [(admin_id, 2), (admin_id, 3), (admin_id, 4), (admin_id, 5)]
        );
        // No other prompt changed.
        assert_eq!(stored(&state).await, 36);
        let numbers = prompts::in_force_numbers(&state.db).await.unwrap();
        assert_eq!(numbers[&STRATEGIST], 5);
        assert_eq!(numbers.values().filter(|number| **number == 1).count(), 31);

        // An address that names no prompt has no form to send to.
        let fields = [("text", "Hold."), ("based_on", "1")];
        for address in [
            "/prompts/futures/15m/trader",
            "/prompts/futures/1h/strategist",
        ] {
            let (status, ..) = post(&state, address, token, &fields).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{address}");
        }

        // A User reads the same history, without the Administrator's name.
        let (ada, _) = signed_up(&state, "ada@example.com", false).await;
        let (status, _, page) = get(&state, PAGE, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains(r#"<h2 id="prompt">Version 5</h2>"#), "{page}");
        assert_eq!(count(&page, "<td>An Administrator</td>"), 4, "{page}");
        assert_eq!(count(&page, "<td>Built in</td>"), 1, "{page}");
        assert!(!page.contains("admin@example.com"), "{page}");
        assert!(!page.contains("<textarea"), "{page}");
    }

    /// PRM-008: a user reads the prompts that their agent uses. PRM-007: a
    /// new version is the agent's from then on. Another user's agent does
    /// not exist (ACC-004), for an Administrator either (ADM-002).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_prompts_of_their_own_agent() {
        let _turn = testing::TURN.lock().await;
        let state = prompts::tests::service().await;
        let (ada_token, ada) = signed_up(&state, "ada@example.com", false).await;
        let (grace_token, _grace) = signed_up(&state, "grace@example.com", false).await;
        let (admin_token, admin) = signed_up(&state, "admin@example.com", true).await;
        let agent = agent_of(&state, &ada).await;
        let address = format!("/agents/{}/prompts", agent.id);

        let (status, headers, page) = get(&state, &address, Some(&ada_token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains("<h1>Prompts of Scalper</h1>"), "{page}");
        assert_eq!(count(&page, r#"<pre class="prompt">"#), 4, "{page}");
        for role in Role::ALL {
            let part = section(&page, role.slug());
            let title = format!(r#"<pre class="prompt"># {role}, Futures 15m"#);
            assert!(part.contains(&title.replace('&', "&#38;")), "{part}");
            let link = format!(
                r#"<a href="/prompts/futures/15m/{}">Version 1</a>"#,
                role.slug()
            );
            assert!(part.contains(&link), "{part}");
            // The agent's own settings, not those of a new agent.
            assert!(part.contains("- Leverage on Futures: 7x. Limit: at most 10x.\n"));
            assert!(part.contains("- Risk per trade: 1.5% of the allocated capital"));
            assert!(!part.contains("- Leverage on Futures: 5x."), "{part}");
        }
        assert!(!page.contains("<textarea"), "{page}");
        // The page of the agent holds the same under a tab, and leads here.
        let of_agent = format!("/agents/{}?tab=prompts", agent.id);
        let (status, _, of_agent) = get(&state, &of_agent, Some(&ada_token)).await;
        assert_eq!(status, StatusCode::OK);
        let link = format!(r#"<a href="{address}">Read them on a page of their own</a>"#);
        assert_eq!(count(&of_agent, &link), 1, "{of_agent}");
        let told = |page: &str| -> Vec<String> {
            let parts = page.split(r#"<pre class="prompt">"#).skip(1);
            let told = parts.map(|part| part.split_once("</pre>").unwrap().0.to_owned());
            told.collect()
        };
        assert_eq!(told(&of_agent).len(), 4, "{of_agent}");
        assert_eq!(told(&of_agent), told(&page));

        // PRM-007: a version that is published is the agent's from the next
        // time its prompts are read.
        prompts::publish(&state, &admin, STRATEGIST, 1, "Hold, always.", Utc::now())
            .await
            .unwrap();
        let (_, _, page) = get(&state, &address, Some(&ada_token)).await;
        let strategist = section(&page, "strategist");
        assert!(
            strategist.contains(">Version 2</a>, published "),
            "{strategist}"
        );
        assert!(strategist.contains("## Instructions\n\nHold, always.\n\n## Market: Futures\n"));
        assert!(strategist.contains("- Leverage on Futures: 7x. Limit: at most 10x.\n"));
        for role in [
            Role::MarketAnalyst,
            Role::SentimentNewsAnalyst,
            Role::RiskReviewer,
        ] {
            assert!(section(&page, role.slug()).contains(">Version 1</a>"));
        }

        // Nobody else's to read, and no agent that does not exist.
        for token in [&grace_token, &admin_token] {
            let (status, _, body) = get(&state, &address, Some(token)).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(body, "");
        }
        for missing in [
            "/agents/999999/prompts",
            "/agents/x/prompts",
            "/agents/-1/prompts",
        ] {
            let (status, ..) = get(&state, missing, Some(&ada_token)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
        }
        // The page is read, never sent to.
        let (status, ..) = post(&state, &address, Some(&ada_token), &[]).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }
}
