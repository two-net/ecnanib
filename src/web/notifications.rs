//! The Notifications page (NTF-001, NTF-002): what the service told the
//! signed-in user, the newest first, and what of it they have read.
//!
//! - **The list** holds every notification of the account, or the unread
//!   ones, by page. A notification tells when it was written, what it is
//!   about, and where the user acts on it.
//! - **Read and unread.** A notification is unread until its user marks it
//!   as read: that one, or all of them. Reading the page changes nothing.
//!
//! The header of every page tells how many are unread, with the link that
//! leads here: [`Account`]. The list and that number are kept current while
//! a page is open (UI-002): `static/app.js`.
//!
//! A notification about an agent tells the mode that the agent was in
//! (UI-004).
//!
//! Another user's notification does not exist here (ACC-004).
//!
//! The rules are in [`notifications`].

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::Utc;
use serde::Deserialize;

use super::{
    decisions::identifier,
    minute, page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    db::entity::{
        agent::Mode,
        notification::{self, Event},
    },
    notifications::{self, PAGE},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/notifications", get(notifications_page))
        .route("/notifications/read-all", post(read_all))
        .route("/notifications/{id}/read", post(read))
}

/// Which notifications a list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    All,
    Unread,
}

/// The list that an address names: which notifications, and which page of
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct View {
    show: Show,
    /// The notification that the page starts before. None: the latest.
    before: Option<i64>,
}

impl View {
    /// The address of the list.
    fn address(self) -> String {
        let mut address = "/notifications".to_owned();
        let mut join = '?';
        for (name, value) in self.fields() {
            address.push_str(&format!("{join}{name}={value}"));
            join = '&';
        }
        address
    }

    /// What the address holds, and what a form holds that leads back to
    /// the list: a word of this module, and a number.
    fn fields(self) -> Vec<(&'static str, String)> {
        let show = match self.show {
            Show::All => None,
            Show::Unread => Some(("show", "unread".to_owned())),
        };
        let before = self.before.map(|before| ("before", before.to_string()));
        show.into_iter().chain(before).collect()
    }
}

/// What the address of the list says, and a form that was sent from it.
#[derive(Deserialize)]
struct Asked {
    show: Option<String>,
    before: Option<String>,
    /// In the form that marks all as read: the newest notification that its
    /// page showed.
    through: Option<String>,
}

impl Asked {
    /// The list that is asked for. One that this module does not write
    /// names none.
    fn view(&self) -> Option<View> {
        let show = match self.show.as_deref() {
            None => Show::All,
            Some("unread") => Show::Unread,
            Some(_) => return None,
        };
        let before = match self.before.as_deref() {
            None => None,
            Some(before) => Some(identifier(before)?),
        };
        Some(View { show, before })
    }
}

#[derive(Template)]
#[template(path = "notifications.html")]
struct NotificationsPage<'a> {
    account: Option<Account<'a>>,
    tabs: [Tab; 2],
    /// Whether the list holds the unread ones only.
    only_unread: bool,
    /// How many are unread, in words, while any is.
    unread: Option<String>,
    /// The newest notification of the page, where "Mark all as read" is
    /// offered: it marks through that one, and nothing that was written
    /// since.
    mark_all: Option<i64>,
    lines: Vec<Line>,
    /// Whether the page holds the latest of its list.
    latest: bool,
    /// The address of the list from its start.
    first: String,
    /// The address of the page of older ones, if there are any.
    older: Option<String>,
    /// What a form says of the list, so that it leads back to this page.
    fields: Vec<(&'static str, String)>,
}

/// One of the two lists, as the page offers it.
struct Tab {
    label: &'static str,
    address: String,
    current: bool,
}

/// A notification as the list tells it.
struct Line {
    id: i64,
    /// When it was written, in UTC.
    at: String,
    /// What it is about.
    kind: &'static str,
    /// The mode that its agent was in, or that its position was of
    /// (UI-004). None where it is about no agent, and for one that was
    /// written before the mode was recorded.
    mode: Option<Mode>,
    message: String,
    unread: bool,
    /// Where the user acts on it: the address, and what the link says.
    link: Option<(String, &'static str)>,
}

impl Line {
    fn of(notification: &notification::Model) -> Self {
        Self {
            id: notification.id,
            at: minute(notification.created_at),
            kind: kind(notification.event),
            mode: notification.mode,
            message: notification.message.clone(),
            unread: notification.read_at.is_none(),
            link: link(notification),
        }
    }
}

/// A notification as a page tells it that is open while it is written:
/// what it is about, what it says, and where the user acts on it.
pub fn in_short(notification: &notification::Model) -> serde_json::Value {
    let link = link(notification).map(|(address, _)| address);
    serde_json::json!({
        "kind": kind(notification.event),
        "message": notification.message,
        "link": link,
    })
}

/// What a notification is about, as the list says it.
fn kind(event: Event) -> &'static str {
    match event {
        Event::PositionOpened => "Position opened",
        Event::PositionClosed => "Position closed",
        Event::AgentPaused => "Agent paused",
        Event::AgentStopped => "Agent stopped",
        Event::AgentError => "Agent in error",
        Event::CredentialInvalid => "Credential invalid",
        Event::ModelDeprecated => "Model deprecated",
        Event::ModelRemoved => "Model removed",
        Event::BudgetThreshold => "AI budget",
        Event::RiskLimit => "Risk limit",
        Event::ReconciliationDifference => "Reconciliation",
        Event::ExchangeOutage => "Exchange availability",
    }
}

/// Where the user acts on a notification: the page of its agent, or the
/// page of what an event without an agent is about.
fn link(notification: &notification::Model) -> Option<(String, &'static str)> {
    if let Some(agent) = notification.agent_id {
        return Some((format!("/agents/{agent}"), "Go to the agent"));
    }
    match notification.event {
        Event::CredentialInvalid => Some(("/credentials".to_owned(), "Go to API keys")),
        Event::ModelDeprecated | Event::ModelRemoved => {
            Some(("/models".to_owned(), "Go to Models"))
        }
        Event::PositionOpened
        | Event::PositionClosed
        | Event::AgentPaused
        | Event::AgentStopped
        | Event::AgentError
        | Event::BudgetThreshold
        | Event::RiskLimit
        | Event::ReconciliationDifference
        | Event::ExchangeOutage => None,
    }
}

/// The page of the list `view` for `account`. `found` are its notifications,
/// the newest first, and `more` says whether older ones follow.
fn list_view<'a>(
    account: Account<'a>,
    view: View,
    found: &[notification::Model],
    more: bool,
) -> NotificationsPage<'a> {
    let latest = view.before.is_none();
    let tab = |label, show| Tab {
        label,
        address: View { show, before: None }.address(),
        current: view.show == show,
    };
    let unread = match account.unread {
        0 => None,
        1 => Some("1 notification is unread.".to_owned()),
        unread => Some(format!("{unread} notifications are unread.")),
    };
    let older = found.last().filter(|_| more).map(|last| View {
        before: Some(last.id),
        ..view
    });
    NotificationsPage {
        account: Some(account),
        tabs: [tab("All", Show::All), tab("Unread", Show::Unread)],
        only_unread: view.show == Show::Unread,
        mark_all: found
            .first()
            .filter(|_| latest && unread.is_some())
            .map(|newest| newest.id),
        unread,
        lines: found.iter().map(Line::of).collect(),
        latest,
        first: View {
            before: None,
            ..view
        }
        .address(),
        older: older.map(View::address),
        fields: view.fields(),
    }
}

async fn notifications_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(asked): Query<Asked>,
) -> Response {
    let Some(view) = asked.view() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let only_unread = view.show == Show::Unread;
    // One more than a page holds tells whether another follows.
    let found = notifications::list(
        &state.db,
        current.user.id,
        only_unread,
        view.before,
        PAGE + 1,
    )
    .await;
    match found {
        Ok(mut found) => {
            let more = found.len() as u64 > PAGE;
            found.truncate(PAGE as usize);
            page(
                StatusCode::OK,
                &list_view(current.account(), view, &found, more),
            )
        }
        Err(error) => {
            tracing::error!(%error, "reading the notifications of an account");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// NTF-002: marks one notification as read, and leads back to the list
/// that the form was sent from.
async fn read(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Form(asked): Form<Asked>,
) -> Response {
    // An address that holds no number names no notification.
    let Some(id) = identifier(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(view) = asked.view() else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    match notifications::mark_read(&state.db, current.user.id, id, Utc::now()).await {
        Ok(true) => Redirect::to(&view.address()).into_response(),
        // The user has none with this number.
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "marking a notification as read");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// NTF-002: marks as read all that the user was shown, and leads back to
/// the list that the form was sent from.
async fn read_all(
    State(state): State<AppState>,
    current: CurrentUser,
    Form(asked): Form<Asked>,
) -> Response {
    let through = asked.through.as_deref().and_then(identifier);
    let (Some(through), Some(view)) = (through, asked.view()) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let user = current.user.id;
    match notifications::mark_all_read(&state.db, user, through, Utc::now()).await {
        Ok(_) => Redirect::to(&view.address()).into_response(),
        Err(error) => {
            tracing::error!(%error, "marking the notifications of an account as read");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use sea_orm::{ColumnTrait, EntityTrait, Iterable, QueryFilter};

    use super::*;
    use crate::{
        agents::tests::service,
        db::{entity::user, testing},
        notifications::tests::written,
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";
    const UNREAD: &str = r#"<span class="state unread">Unread</span>"#;
    const MARK_ALL: &str = r#"<form class="end" method="post" action="/notifications/read-all">"#;

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    fn ada(unread: u64) -> Account<'static> {
        Account {
            email: "ada@example.com",
            unread,
            administrator: false,
            theme: None,
            still: false,
            utc: false,
            markets: &[],
        }
    }

    fn all() -> View {
        View {
            show: Show::All,
            before: None,
        }
    }

    fn only_unread() -> View {
        View {
            show: Show::Unread,
            before: None,
        }
    }

    /// The notification `id`, written at the time of the tests.
    fn told(id: i64, event: Event, agent: Option<i64>, read: bool) -> notification::Model {
        let at = testutil::exchange_time();
        notification::Model {
            id,
            user_id: 1,
            agent_id: agent,
            mode: agent.map(|_| Mode::Paper),
            event,
            message: format!("Notification {id}."),
            read_at: read.then_some(at),
            created_at: at,
        }
    }

    fn asked(show: Option<&str>, before: Option<&str>) -> Asked {
        Asked {
            show: show.map(str::to_owned),
            before: before.map(str::to_owned),
            through: None,
        }
    }

    /// Only what this module writes names a list: nothing else of an
    /// address reaches a page or a redirect.
    #[test]
    fn an_address_names_a_list_or_none() {
        assert_eq!(asked(None, None).view(), Some(all()));
        assert_eq!(asked(Some("unread"), None).view(), Some(only_unread()));
        let paged = View {
            show: Show::Unread,
            before: Some(12),
        };
        assert_eq!(asked(Some("unread"), Some("12")).view(), Some(paged));
        for (show, before) in [
            (Some("all"), None),
            (Some(""), None),
            (Some("Unread"), None),
            (Some("<script>"), None),
            (None, Some("")),
            (None, Some("-1")),
            (None, Some("1 OR 1=1")),
            (None, Some("//evil.example")),
            (Some("unread"), Some("twelve")),
        ] {
            assert!(asked(show, before).view().is_none(), "{show:?} {before:?}");
        }

        // A list is written as it is read.
        assert_eq!(all().address(), "/notifications");
        assert_eq!(only_unread().address(), "/notifications?show=unread");
        assert_eq!(paged.address(), "/notifications?show=unread&before=12");
        let earlier = View {
            show: Show::All,
            before: Some(7),
        };
        assert_eq!(earlier.address(), "/notifications?before=7");
        assert_eq!(asked(None, Some("7")).view(), Some(earlier));
    }

    /// NTF-001: every event has its words, and each notification leads to
    /// where the user acts on it.
    #[test]
    fn a_notification_tells_what_it_is_about_and_where_to_act() {
        let mut kinds: Vec<&str> = Event::iter().map(kind).collect();
        assert_eq!(kinds.len(), 12);
        assert!(kinds.iter().all(|kind| !kind.is_empty()));
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(kinds.len(), 12, "two events are told with the same words");

        let link_of = |event, agent| {
            let link = link(&told(1, event, agent, false));
            link.map(|(address, _)| address)
        };
        // With an agent: its page, whatever the event.
        for event in Event::iter() {
            assert_eq!(link_of(event, Some(7)).as_deref(), Some("/agents/7"));
        }
        // Without one: the page of what the event is about, if it has one.
        for (event, address) in [
            (Event::CredentialInvalid, Some("/credentials")),
            (Event::ModelDeprecated, Some("/models")),
            (Event::ModelRemoved, Some("/models")),
            (Event::ExchangeOutage, None),
            (Event::AgentPaused, None),
        ] {
            assert_eq!(link_of(event, None).as_deref(), address, "{event:?}");
        }
    }

    /// NTF-002: the list tells what is read and what is unread, by word and
    /// by look, and offers to mark what is unread.
    #[test]
    fn the_list_tells_read_from_unread() {
        let found = [
            told(3, Event::AgentError, Some(7), false),
            told(2, Event::CredentialInvalid, None, true),
            told(1, Event::ExchangeOutage, None, false),
        ];
        let page = list_view(ada(2), all(), &found, false).render().unwrap();

        assert!(page.contains("<h1>Notifications</h1>"), "{page}");
        assert!(
            page.contains(r#"<a href="/notifications" aria-current="page">All</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/notifications?show=unread">Unread</a>"#),
            "{page}"
        );
        // Three lines, two of them unread.
        assert_eq!(count(&page, r#"<li data-key=""#), 1, "{page}");
        assert_eq!(
            count(&page, r#"<li class="unread" data-key=""#),
            2,
            "{page}"
        );
        // ANI-001: each is told from the others, so that the page knows a
        // notification that arrives.
        for id in 1..=3 {
            assert_eq!(count(&page, &format!(r#" data-key="{id}">"#)), 1, "{page}");
        }
        assert_eq!(count(&page, UNREAD), 2, "{page}");
        for part in [
            r#"<time class="when">2026-12-21 16:20 UTC</time>"#,
            r#"<b>Agent in error</b>"#,
            r#"<b>Credential invalid</b>"#,
            r#"<b>Exchange availability</b>"#,
            "<br>Notification 3.</p>",
            r#"<a href="/agents/7">Go to the agent</a>"#,
            r#"<a href="/credentials">Go to API keys</a>"#,
            "2 notifications are unread.",
        ] {
            assert!(page.contains(part), "`{part}` is not in:\n{page}");
        }
        // What is unread can be marked, and what is read cannot.
        for (id, offered) in [(3, 1), (2, 0), (1, 1)] {
            let form = format!(r#"<form method="post" action="/notifications/{id}/read">"#);
            assert_eq!(count(&page, &form), offered, "{id}: {page}");
        }
        assert_eq!(count(&page, "Mark as read</button>"), 2, "{page}");
        // All of them, through the newest that the page shows.
        assert_eq!(count(&page, MARK_ALL), 1, "{page}");
        assert!(
            page.contains(r#"<input type="hidden" name="through" value="3">"#),
            "{page}"
        );
        // The first page of all: a form says nothing else of the list.
        assert!(!page.contains(r#"name="show""#), "{page}");
        assert!(!page.contains(r#"name="before""#), "{page}");
        assert!(!page.contains(r#"class="pages""#), "{page}");

        // With one unread, in the singular.
        let page = list_view(ada(1), all(), &found[1..], false);
        let page = page.render().unwrap();
        assert!(page.contains("1 notification is unread."), "{page}");

        // With nothing unread there is nothing to mark.
        let read = [told(2, Event::CredentialInvalid, None, true)];
        let page = list_view(ada(0), all(), &read, false).render().unwrap();
        assert!(!page.contains("unread."), "{page}");
        assert!(!page.contains(UNREAD), "{page}");
        assert_eq!(count(&page, r#" action="/notifications"#), 0, "{page}");
    }

    /// UI-004: a notification about an agent tells the mode that the agent
    /// was in. One that is about no agent tells none, and neither does one
    /// that was written before the mode was recorded: so Live is a word here,
    /// and not the lack of a badge.
    #[test]
    fn a_notification_about_an_agent_tells_paper_from_live() {
        const PAPER: &str = r#"<b>Position opened</b> <span class="mode paper">Paper</span> <span class="state unread">"#;
        const LIVE: &str = r#"<b>Position closed</b> Live<br>"#;

        let with_real_funds = notification::Model {
            mode: Some(Mode::Live),
            ..told(3, Event::PositionClosed, Some(7), true)
        };
        let before_it_was_recorded = notification::Model {
            mode: None,
            ..told(2, Event::AgentPaused, Some(7), true)
        };
        let found = [
            told(4, Event::PositionOpened, Some(7), false),
            with_real_funds,
            before_it_was_recorded,
            told(1, Event::CredentialInvalid, None, true),
        ];
        let lines: Vec<Option<Mode>> = found.iter().map(|told| Line::of(told).mode).collect();
        assert_eq!(lines, [Some(Mode::Paper), Some(Mode::Live), None, None]);

        let page = list_view(ada(1), all(), &found, false).render().unwrap();
        assert_eq!(count(&page, PAPER), 1, "{page}");
        assert_eq!(count(&page, LIVE), 1, "{page}");
        assert_eq!(count(&page, r#"<span class="mode "#), 1, "{page}");
        assert!(page.contains(r#"<b>Agent paused</b><br>"#), "{page}");
    }

    /// UI-002: the list is kept current while the page is open, with what
    /// marks it as read: a form marks through the newest that is shown.
    #[test]
    fn the_list_is_a_part_that_is_kept_current() {
        let found = [told(3, Event::AgentError, Some(7), false)];
        let page = list_view(ada(1), all(), &found, false).render().unwrap();
        const LIST: &str = r#" aria-label="Notification list" data-live="notifications">"#;
        assert_eq!(count(&page, LIST), 1, "{page}");
        let list = &page[page.find(LIST).unwrap()..];
        let list = &list[..list.find("</main>").unwrap()];
        for part in [
            r#"<input type="hidden" name="through" value="3">"#,
            r#"<ol class="feed notes" role="list">"#,
            "1 notification is unread.",
        ] {
            assert_eq!(count(list, part), 1, "{part}: {list}");
        }
        // The tabs stay as they are: they say which list is open.
        assert!(!list.contains(r#"<nav class="tabs""#), "{list}");
        // The number in the header is another part, on every page.
        assert_eq!(count(&page, r#"<span data-live="unread">"#), 1, "{page}");
    }

    /// NTF-002: the unread ones alone, and the pages of a long list. A form
    /// leads back to the list that it was sent from.
    #[test]
    fn the_list_is_narrowed_and_paged() {
        let found = [
            told(9, Event::PositionOpened, Some(7), false),
            told(8, Event::PositionClosed, Some(7), false),
        ];
        let page = list_view(ada(5), only_unread(), &found, true);
        let page = page.render().unwrap();
        assert!(
            page.contains(r#"<a href="/notifications?show=unread" aria-current="page">Unread</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/notifications">All</a>"#),
            "{page}"
        );
        // Older ones follow the last of the page.
        assert!(
            page.contains(r#"<a href="/notifications?show=unread&#38;before=8">Older</a>"#),
            "{page}"
        );
        assert!(!page.contains(">Latest</a>"), "{page}");
        // Every form says which list it was sent from: three of them.
        let show = r#"<input type="hidden" name="show" value="unread">"#;
        assert_eq!(count(&page, show), 3, "{page}");
        assert!(!page.contains(r#"name="before""#), "{page}");
        assert_eq!(count(&page, MARK_ALL), 1, "{page}");

        // A page of older ones: it leads to the latest, says where it is,
        // and does not offer to mark all, which it does not show.
        let earlier = View {
            show: Show::Unread,
            before: Some(10),
        };
        let page = list_view(ada(5), earlier, &found, false).render().unwrap();
        assert!(
            page.contains(r#"<a href="/notifications?show=unread">Latest</a>"#),
            "{page}"
        );
        assert!(!page.contains(">Older</a>"), "{page}");
        assert_eq!(count(&page, MARK_ALL), 0, "{page}");
        let before = r#"<input type="hidden" name="before" value="10">"#;
        assert_eq!((count(&page, show), count(&page, before)), (2, 2), "{page}");
        assert!(page.contains("5 notifications are unread."), "{page}");
    }

    /// A list that holds nothing says so, and says which nothing it is.
    #[test]
    fn an_empty_list_says_so() {
        let page = list_view(ada(0), all(), &[], false).render().unwrap();
        assert!(page.contains("You have no notification yet."), "{page}");
        let main = crate::web::tests::main_of(&page);
        assert!(!main.contains("<li"), "{main}");
        assert_eq!(count(&page, MARK_ALL), 0, "{page}");

        let page = list_view(ada(0), only_unread(), &[], false);
        let page = page.render().unwrap();
        assert!(page.contains("You have no unread notification."), "{page}");
        assert!(!page.contains("You have no notification yet."), "{page}");

        let earlier = View {
            show: Show::All,
            before: Some(1),
        };
        let page = list_view(ada(0), earlier, &[], false).render().unwrap();
        assert!(page.contains("There is no earlier notification."), "{page}");
        assert!(
            page.contains(r#"<a href="/notifications">Latest</a>"#),
            "{page}"
        );
    }

    /// What a notification says is shown as the text it is.
    #[test]
    fn a_message_is_shown_as_text() {
        let mut found = told(1, Event::AgentPaused, Some(7), false);
        found.message = "<script>alert(1)</script> & co is paused.".to_owned();
        let page = list_view(ada(1), all(), &[found], false);
        let page = page.render().unwrap();
        assert!(!page.contains("<script>"), "{page}");
        assert!(page.contains("alert(1)"), "{page}");
        assert!(page.contains("co is paused."), "{page}");
    }

    /// NTF-001: the header of a page tells how many notifications are
    /// unread, in a number and in words, and nothing while none is.
    #[test]
    fn the_header_tells_how_many_are_unread() {
        let told = |unread: &str| {
            format!(
                r#"<span class="unseen">Notifications</span><span data-live="unread">{unread}</span></a>"#
            )
        };
        let page = list_view(ada(3), all(), &[], false).render().unwrap();
        let three = r#"<span class="count">3<span class="unseen"> unread</span></span>"#;
        assert!(page.contains(&told(three)), "{page}");
        let page = list_view(ada(0), all(), &[], false).render().unwrap();
        assert!(page.contains(&told("")), "{page}");
        assert!(!page.contains(r#"class="count""#), "{page}");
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

    /// Signs up at the page. Returns the session token and the account.
    async fn signed_up(state: &AppState, email: &str) -> (String, user::Model) {
        let fields = [("email", email), ("password", PASSWORD), testutil::ACCEPTED];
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

    /// The identifiers of the notifications that a page lists, in its order.
    fn listed(page: &str) -> Vec<i64> {
        let message = "<br>Notification ";
        let numbers = page.split(message).skip(1).map(|rest| {
            let (nth, _) = rest.split_once(' ').expect("the message has words");
            nth.parse().expect("a number")
        });
        numbers.collect()
    }

    /// The header's count of unread notifications on the page at `path`.
    async fn in_header(state: &AppState, path: &str, token: &str) -> Option<u64> {
        let (status, _, body) = get(state, path, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        let (_, rest) = body.split_once(r#"<span class="count">"#)?;
        let (count, _) = rest.split_once('<').expect("the count ends");
        Some(count.trim().parse().expect("a number"))
    }

    /// NTF-001, NTF-002: a user is told on every page how many
    /// notifications are unread, reads them in the list, and marks them as
    /// read, one by one or all that the page showed.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_notifications_and_marks_them_as_read() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        // Not without signing in.
        let (status, headers, body) = get(&state, "/notifications", None).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(body, "");

        let (token, ada) = signed_up(&state, "ada@example.com").await;
        let token = token.as_str();
        // Nothing yet: the page says so, and no header carries a count.
        let (status, headers, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(body.contains("You have no notification yet."), "{body}");
        for path in ["/", "/agents", "/settings", "/notifications"] {
            assert_eq!(in_header(&state, path, token).await, None, "{path}");
        }

        // Three are written: every page tells of them.
        let at = testutil::exchange_time();
        let ids = written(&state.db, ada.id, 3, at).await;
        for path in ["/", "/agents", "/credentials", "/notifications"] {
            assert_eq!(in_header(&state, path, token).await, Some(3), "{path}");
        }
        // The list holds the newest first, all unread. Reading it changes
        // nothing.
        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(listed(&body), [2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 3, "{body}");
        assert!(body.contains("3 notifications are unread."), "{body}");
        assert_eq!(in_header(&state, "/notifications", token).await, Some(3));

        // One is marked: the form leads back to the list.
        let path = format!("/notifications/{}/read", ids[1]);
        let (status, headers, _) = post(&state, &path, Some(token), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/notifications");
        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(listed(&body), [2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 2, "{body}");
        assert_eq!(count(&body, &format!(r#"action="{path}""#)), 0, "{body}");
        assert_eq!(in_header(&state, "/agents", token).await, Some(2));
        // Marked again, nothing changes.
        let (status, _, _) = post(&state, &path, Some(token), &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(in_header(&state, "/agents", token).await, Some(2));

        // The unread ones alone, and back to them from their form.
        let (_, _, body) = get(&state, "/notifications?show=unread", Some(token)).await;
        assert_eq!(listed(&body), [2, 0]);
        let path = format!("/notifications/{}/read", ids[0]);
        let fields = [("show", "unread")];
        let (status, headers, _) = post(&state, &path, Some(token), &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/notifications?show=unread");
        let (_, _, body) = get(&state, "/notifications?show=unread", Some(token)).await;
        assert_eq!(listed(&body), [2]);

        // All that the page showed. One that is written after the page was
        // built stays unread: nobody saw it.
        let through = ids[2].to_string();
        let later = written(&state.db, ada.id, 1, at).await;
        let fields = [("through", through.as_str())];
        let (status, headers, _) =
            post(&state, "/notifications/read-all", Some(token), &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/notifications");
        assert_eq!(in_header(&state, "/agents", token).await, Some(1));
        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(count(&body, UNREAD), 1, "{body}");
        assert!(body.contains("1 notification is unread."), "{body}");
        let form = format!(r#"action="/notifications/{}/read""#, later[0]);
        assert_eq!(count(&body, &form), 1, "{body}");
        // Then that one too: the count goes, and the list stays.
        let through = later[0].to_string();
        let fields = [("through", through.as_str()), ("show", "unread")];
        let (status, headers, _) =
            post(&state, "/notifications/read-all", Some(token), &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/notifications?show=unread");
        assert_eq!(in_header(&state, "/agents", token).await, None);
        let (_, _, body) = get(&state, "/notifications?show=unread", Some(token)).await;
        assert!(body.contains("You have no unread notification."), "{body}");
        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(listed(&body).len(), 4);
        assert_eq!(count(&body, UNREAD), 0, "{body}");

        // What names no list, no notification or no bound does nothing.
        for path in [
            "/notifications?show=all",
            "/notifications?before=x",
            "/notifications?show=unread&before=-1",
        ] {
            let (status, _, _) = get(&state, path, Some(token)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }
        let (status, _, _) = post(&state, "/notifications/x/read", Some(token), &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = post(&state, "/notifications/999999/read", Some(token), &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let path = format!("/notifications/{}/read", ids[0]);
        let fields = [("show", "https://evil.example")];
        let (status, headers, _) = post(&state, &path, Some(token), &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!headers.contains_key(header::LOCATION));
        for fields in [vec![], vec![("through", "all")], vec![("through", "")]] {
            let (status, _, _) =
                post(&state, "/notifications/read-all", Some(token), &fields).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{fields:?}");
        }
        // A page has no form that sends it from elsewhere.
        let (status, _, _) = get(&state, "/notifications/read-all", Some(token)).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }

    /// NTF-002: a long list is read by page, the newest first.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_long_list_is_read_by_page() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (token, ada) = signed_up(&state, "ada@example.com").await;
        let token = token.as_str();
        let total = i64::try_from(PAGE).unwrap() + 5;
        let ids = written(&state.db, ada.id, total, testutil::exchange_time()).await;

        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        let first: Vec<i64> = (5..total).rev().collect();
        assert_eq!(listed(&body), first);
        assert!(!body.contains(">Latest</a>"), "{body}");
        // The page of older ones starts before the last of this one.
        let older = format!("/notifications?before={}", ids[5]);
        assert!(
            body.contains(&format!(r#"<a href="{older}">Older</a>"#)),
            "{body}"
        );

        let (status, _, body) = get(&state, &older, Some(token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed(&body), [4, 3, 2, 1, 0]);
        assert!(
            body.contains(r#"<a href="/notifications">Latest</a>"#),
            "{body}"
        );
        assert!(!body.contains(">Older</a>"), "{body}");
        // Marked from there, the form leads back there.
        let path = format!("/notifications/{}/read", ids[2]);
        let before = ids[5].to_string();
        let fields = [("before", before.as_str())];
        let (status, headers, _) = post(&state, &path, Some(token), &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], older.as_str());
        let (_, _, body) = get(&state, &older, Some(token)).await;
        assert_eq!(count(&body, UNREAD), 4, "{body}");
    }

    /// ACC-004, SEC-003: another user's notifications are not listed, not
    /// counted and not marked.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn another_users_notifications_do_not_exist_here() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada_token, ada) = signed_up(&state, "ada@example.com").await;
        let (bob_token, bob) = signed_up(&state, "bob@example.com").await;
        let at = testutil::exchange_time();
        let of_ada = written(&state.db, ada.id, 2, at).await;
        let of_bob = written(&state.db, bob.id, 1, at).await;

        let (_, _, body) = get(&state, "/notifications", Some(&bob_token)).await;
        assert_eq!(listed(&body), [0]);
        assert!(body.contains(&format!("of user {}.", bob.id)), "{body}");
        assert!(!body.contains(&format!("of user {}.", ada.id)), "{body}");
        assert_eq!(in_header(&state, "/agents", &bob_token).await, Some(1));

        // By its number either: it is not found, and stays unread.
        let path = format!("/notifications/{}/read", of_ada[0]);
        let (status, _, _) = post(&state, &path, Some(&bob_token), &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        // Nor by marking all, through a number beyond theirs.
        let through = (of_ada[1].max(of_bob[0]) + 10).to_string();
        let fields = [("through", through.as_str())];
        let (status, _, _) =
            post(&state, "/notifications/read-all", Some(&bob_token), &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(in_header(&state, "/agents", &bob_token).await, None);
        assert_eq!(in_header(&state, "/agents", &ada_token).await, Some(2));

        // Nor without a session: nothing is marked.
        let path = format!("/notifications/{}/read", of_ada[0]);
        let (status, headers, _) = post(&state, &path, None, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(in_header(&state, "/agents", &ada_token).await, Some(2));
    }
}
