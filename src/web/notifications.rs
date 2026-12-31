//! The Notifications page (NTF-001, NTF-002): what the service told the
//! signed-in user, the newest first, and what of it they have read.
//!
//! - **The list** holds every notification of the account, or the unread
//!   ones, by page. A notification tells when it was written, what it is
//!   about, and where the user acts on it.
//! - **Read and unread.** A notification is unread until its user opens the
//!   list at its latest: that marks all of them as read. The page that
//!   marked them still tells them as unread, and so does every page that
//!   it leads to, so that the user sees what is new to them. The list that
//!   is opened anew tells them as read.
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
    Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, SubsecRound, Utc};
use sea_orm::DbErr;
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
    Router::new().route("/notifications", get(notifications_page))
}

/// Which notifications a list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    All,
    Unread,
}

/// The list that an address names: which notifications, which page of them,
/// and when its user opened it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct View {
    show: Show,
    /// The notification that the page starts before. None: the latest.
    before: Option<i64>,
    /// When the user opened the list, to the millisecond: what they read
    /// then or later is still told as unread. None: the list is opened
    /// anew.
    since: Option<DateTime<Utc>>,
}

impl View {
    /// The address of the list.
    fn address(self) -> String {
        let show = match self.show {
            Show::All => None,
            Show::Unread => Some("show=unread".to_owned()),
        };
        let before = self.before.map(|before| format!("before={before}"));
        let since = self.since.map(|since| since.timestamp_millis());
        let since = since.map(|since| format!("since={since}"));
        // What the address holds: words of this module, and numbers.
        let asked: Vec<String> = show.into_iter().chain(before).chain(since).collect();
        if asked.is_empty() {
            return "/notifications".to_owned();
        }
        format!("/notifications?{}", asked.join("&"))
    }
}

/// What the address of the list says.
#[derive(Deserialize)]
struct Asked {
    show: Option<String>,
    before: Option<String>,
    since: Option<String>,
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
        let since = match self.since.as_deref() {
            None => None,
            Some(since) => Some(DateTime::from_timestamp_millis(identifier(since)?)?),
        };
        Some(View {
            show,
            before,
            since,
        })
    }
}

#[derive(Template)]
#[template(path = "notifications.html")]
struct NotificationsPage<'a> {
    account: Option<Account<'a>>,
    tabs: [Tab; 2],
    /// Whether the list holds the unread ones only.
    only_unread: bool,
    lines: Vec<Line>,
    /// Whether the page holds the latest of its list.
    latest: bool,
    /// The address that the script asks for to keep the list current: this
    /// page, as the user who opened the list when this one did is told it.
    live: String,
    /// The address of the list from its start.
    first: String,
    /// The address of the page of older ones, if there are any.
    older: Option<String>,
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
    /// Whether it is unread to the user who opened the list when this one
    /// did.
    unread: bool,
    /// Where the user acts on it: the address, and what the link says.
    link: Option<(String, &'static str)>,
}

impl Line {
    /// `notification` as the list tells it that its user opened at `since`.
    fn of(notification: &notification::Model, since: Option<DateTime<Utc>>) -> Self {
        Self {
            id: notification.id,
            at: minute(notification.created_at),
            kind: kind(notification.event),
            mode: notification.mode,
            message: notification.message.clone(),
            unread: notifications::unread_at(notification.read_at, since),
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
///
/// Every address of the page says when the list was opened, as `view` does:
/// so what was unread then is unread on the page that the address leads to.
fn list_view<'a>(
    account: Account<'a>,
    view: View,
    found: &[notification::Model],
    more: bool,
) -> NotificationsPage<'a> {
    let tab = |label, show| Tab {
        label,
        address: View {
            show,
            before: None,
            ..view
        }
        .address(),
        current: view.show == show,
    };
    let older = found.last().filter(|_| more).map(|last| View {
        before: Some(last.id),
        ..view
    });
    NotificationsPage {
        account: Some(account),
        tabs: [tab("All", Show::All), tab("Unread", Show::Unread)],
        only_unread: view.show == Show::Unread,
        lines: found
            .iter()
            .map(|found| Line::of(found, view.since))
            .collect(),
        latest: view.before.is_none(),
        live: view.address(),
        first: View {
            before: None,
            ..view
        }
        .address(),
        older: older.map(View::address),
    }
}

/// NTF-002: the list, which its latest page marks as read.
///
/// The page that marks tells what it marked as unread: it says in its
/// addresses when the list was opened, and the script that keeps it current
/// asks with that. So does a page of older ones that it leads to, which
/// marks nothing: what is written while the user reads there is not on it.
async fn notifications_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(asked): Query<Asked>,
) -> Response {
    let Some(mut view) = asked.view() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (db, user) = (&state.db, current.user.id);
    let only_unread = view.show == Show::Unread;
    // As an address tells it, so that the page says when it marked.
    let now = Utc::now().trunc_subsecs(3);
    let read = async {
        let mut marked = 0;
        if view.before.is_none() {
            // Before the list is read: nothing is marked that is not in it.
            marked = notifications::mark_all_read(db, user, now).await?;
            view.since = view.since.or(Some(now));
        }
        // One more than a page holds tells whether another follows.
        let limit = PAGE + 1;
        let found = notifications::list(db, user, only_unread, view.since, view.before, limit);
        Ok::<_, DbErr>((marked, found.await?))
    };
    match read.await {
        Ok((marked, mut found)) => {
            let more = found.len() as u64 > PAGE;
            found.truncate(PAGE as usize);
            // The header counted before the list was marked.
            let mut account = current.account();
            account.unread = account.unread.saturating_sub(marked);
            page(StatusCode::OK, &list_view(account, view, &found, more))
        }
        Err(error) => {
            tracing::error!(%error, "reading the notifications of an account");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use chrono::TimeDelta;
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
            since: None,
        }
    }

    fn only_unread() -> View {
        View {
            show: Show::Unread,
            ..all()
        }
    }

    /// `view` as the user is told it who opened the list at `since`.
    fn opened(view: View, since: DateTime<Utc>) -> View {
        View {
            since: Some(since),
            ..view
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

    fn asked(show: Option<&str>, before: Option<&str>, since: Option<&str>) -> Asked {
        Asked {
            show: show.map(str::to_owned),
            before: before.map(str::to_owned),
            since: since.map(str::to_owned),
        }
    }

    /// Only what this module writes names a list: nothing else of an
    /// address reaches a page or a redirect.
    #[test]
    fn an_address_names_a_list_or_none() {
        assert_eq!(asked(None, None, None).view(), Some(all()));
        let unread = asked(Some("unread"), None, None);
        assert_eq!(unread.view(), Some(only_unread()));
        let paged = View {
            before: Some(12),
            ..only_unread()
        };
        let older = asked(Some("unread"), Some("12"), None);
        assert_eq!(older.view(), Some(paged));
        for (show, before, since) in [
            (Some("all"), None, None),
            (Some(""), None, None),
            (Some("Unread"), None, None),
            (Some("<script>"), None, None),
            (None, Some(""), None),
            (None, Some("-1"), None),
            (None, Some("1 OR 1=1"), None),
            (None, Some("//evil.example"), None),
            (Some("unread"), Some("twelve"), None),
            (None, None, Some("")),
            (None, None, Some("-1")),
            (None, None, Some("now")),
            (None, None, Some("2026-12-21T16:20:00Z")),
            // No time is that far.
            (None, None, Some("999999999999999999")),
        ] {
            let asked = asked(show, before, since);
            assert!(asked.view().is_none(), "{show:?} {before:?} {since:?}");
        }

        // A list is written as it is read.
        assert_eq!(all().address(), "/notifications");
        assert_eq!(only_unread().address(), "/notifications?show=unread");
        assert_eq!(paged.address(), "/notifications?show=unread&before=12");
        let earlier = View {
            before: Some(7),
            ..all()
        };
        assert_eq!(earlier.address(), "/notifications?before=7");
        assert_eq!(asked(None, Some("7"), None).view(), Some(earlier));

        // With the time that it was opened at, to the millisecond.
        let at = testutil::exchange_time() + TimeDelta::milliseconds(123);
        let time = at.timestamp_millis().to_string();
        assert!(time.ends_with("123"), "{time}");
        assert_eq!(
            opened(all(), at).address(),
            format!("/notifications?since={time}")
        );
        assert_eq!(
            opened(paged, at).address(),
            format!("/notifications?show=unread&before=12&since={time}")
        );
        assert_eq!(
            asked(None, None, Some(&time)).view(),
            Some(opened(all(), at))
        );
        assert_eq!(
            asked(Some("unread"), Some("12"), Some(&time)).view(),
            Some(opened(paged, at))
        );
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
    /// by look. Nothing on it marks: opening it did.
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
            "A notification is unread until you open this page.",
        ] {
            assert!(page.contains(part), "`{part}` is not in:\n{page}");
        }
        // The user marks nothing: the page has nothing to mark with.
        let main = crate::web::tests::main_of(&page);
        assert!(!main.contains("<form"), "{main}");
        assert!(!main.contains("<button"), "{main}");
        assert!(!main.contains("as read"), "{main}");
        // The first page of a short list leads to no other.
        assert!(!page.contains(r#"class="pages""#), "{page}");

        // With nothing unread, no line says that it is.
        let read = [told(2, Event::CredentialInvalid, None, true)];
        let page = list_view(ada(0), all(), &read, false).render().unwrap();
        assert!(!page.contains(UNREAD), "{page}");
        assert_eq!(count(&page, r#"<li data-key="2">"#), 1, "{page}");
    }

    /// NTF-002: the page that marked the list tells as unread what it
    /// marked, and what was marked while it stayed open. What was read
    /// before is read, and the list that is opened anew tells as unread
    /// only what is.
    #[test]
    fn what_opening_the_list_marked_is_unread_on_its_page() {
        let at = testutil::exchange_time();
        let read_at = |id, read_at| notification::Model {
            read_at: Some(read_at),
            ..told(id, Event::PositionOpened, Some(7), false)
        };
        let found = [
            // Written since, and not marked yet.
            told(4, Event::PositionClosed, Some(7), false),
            // Marked while the page was open, and when it was opened.
            read_at(3, at + TimeDelta::seconds(5)),
            read_at(2, at),
            // Read before.
            read_at(1, at - TimeDelta::milliseconds(1)),
        ];
        let unread = |page: &str| -> Vec<i64> {
            let unread = (1..=4).filter(|id| {
                let line = format!(r#"<li class="unread" data-key="{id}">"#);
                page.contains(&line)
            });
            unread.collect()
        };

        let page = list_view(ada(0), opened(all(), at), &found, false);
        let page = page.render().unwrap();
        assert_eq!(unread(&page), [2, 3, 4], "{page}");
        assert_eq!(count(&page, UNREAD), 3, "{page}");
        assert_eq!(count(&page, r#"<li data-key="1">"#), 1, "{page}");
        // They are read: the header counts none.
        assert!(!page.contains(r#"class="count""#), "{page}");

        let page = list_view(ada(1), all(), &found, false).render().unwrap();
        assert_eq!(unread(&page), [4], "{page}");
        assert_eq!(count(&page, UNREAD), 1, "{page}");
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
        let lines = found.iter().map(|told| Line::of(told, None).mode);
        let lines: Vec<Option<Mode>> = lines.collect();
        assert_eq!(lines, [Some(Mode::Paper), Some(Mode::Live), None, None]);

        let page = list_view(ada(1), all(), &found, false).render().unwrap();
        assert_eq!(count(&page, PAPER), 1, "{page}");
        assert_eq!(count(&page, LIVE), 1, "{page}");
        assert_eq!(count(&page, r#"<span class="mode "#), 1, "{page}");
        assert!(page.contains(r#"<b>Agent paused</b><br>"#), "{page}");
    }

    /// UI-002: the list is kept current while the page is open. The script
    /// asks for it as the user is told it who opened the list when the page
    /// did: what the page marked stays unread on it.
    #[test]
    fn the_list_is_a_part_that_is_kept_current() {
        let at = testutil::exchange_time();
        let time = at.timestamp_millis();
        let found = [told(3, Event::AgentError, Some(7), false)];
        let page = list_view(ada(0), opened(all(), at), &found, false);
        let page = page.render().unwrap();
        let list = format!(
            r#" aria-label="Notification list" data-live="notifications" data-live-src="/notifications?since={time}">"#
        );
        assert_eq!(count(&page, &list), 1, "{page}");
        assert_eq!(count(&page, "data-live-src="), 1, "{page}");
        let list = &page[page.find(&list).unwrap()..];
        let list = &list[..list.find("</main>").unwrap()];
        for part in [
            r#"<ol class="feed notes" role="list">"#,
            r#"<li class="unread" data-key="3">"#,
        ] {
            assert_eq!(count(list, part), 1, "{part}: {list}");
        }
        // The tabs stay as they are: they say which list is open.
        assert!(!list.contains(r#"<nav class="tabs""#), "{list}");
        // The number in the header is another part, on every page.
        assert_eq!(count(&page, r#"<span data-live="unread">"#), 1, "{page}");

        // A page of older ones, of the unread alone: all that it says.
        let earlier = View {
            before: Some(8),
            ..opened(only_unread(), at)
        };
        let page = list_view(ada(0), earlier, &found, false).render().unwrap();
        let asks = format!(
            r#" data-live-src="/notifications?show=unread&#38;before=8&#38;since={time}">"#
        );
        assert_eq!(count(&page, &asks), 1, "{page}");
        // One that is opened anew says no time.
        let earlier = View {
            before: Some(8),
            ..all()
        };
        let page = list_view(ada(1), earlier, &found, false).render().unwrap();
        let asks = r#" data-live-src="/notifications?before=8">"#;
        assert_eq!(count(&page, asks), 1, "{page}");
    }

    /// NTF-002: the unread ones alone, and the pages of a long list. Each
    /// address says when the list was opened, so that the page it leads to
    /// tells as unread what this one does.
    #[test]
    fn the_list_is_narrowed_and_paged() {
        let at = testutil::exchange_time();
        let time = at.timestamp_millis();
        let found = [
            told(9, Event::PositionOpened, Some(7), false),
            told(8, Event::PositionClosed, Some(7), false),
        ];
        let page = list_view(ada(0), opened(only_unread(), at), &found, true);
        let page = page.render().unwrap();
        for part in [
            format!(
                r#"<a href="/notifications?show=unread&#38;since={time}" aria-current="page">Unread</a>"#
            ),
            format!(r#"<a href="/notifications?since={time}">All</a>"#),
            // Older ones follow the last of the page.
            format!(
                r#"<a href="/notifications?show=unread&#38;before=8&#38;since={time}">Older</a>"#
            ),
        ] {
            assert!(page.contains(&part), "`{part}` is not in:\n{page}");
        }
        assert!(!page.contains(">Latest</a>"), "{page}");

        // A page of older ones: it leads to the latest, and to nothing
        // older where nothing is.
        let earlier = View {
            before: Some(10),
            ..opened(only_unread(), at)
        };
        let page = list_view(ada(0), earlier, &found, false).render().unwrap();
        let latest = format!(r#"<a href="/notifications?show=unread&#38;since={time}">Latest</a>"#);
        assert!(page.contains(&latest), "{page}");
        assert!(!page.contains(">Older</a>"), "{page}");

        // A list that is opened anew says no time: the page that it leads
        // to says when it opened the list.
        let page = list_view(ada(5), only_unread(), &found, true);
        let page = page.render().unwrap();
        for part in [
            r#"<a href="/notifications?show=unread" aria-current="page">Unread</a>"#,
            r#"<a href="/notifications">All</a>"#,
            r#"<a href="/notifications?show=unread&#38;before=8">Older</a>"#,
        ] {
            assert!(page.contains(part), "`{part}` is not in:\n{page}");
        }
        assert!(!page.contains("since="), "{page}");
    }

    /// A list that holds nothing says so, and says which nothing it is.
    #[test]
    fn an_empty_list_says_so() {
        let page = list_view(ada(0), all(), &[], false).render().unwrap();
        assert!(page.contains("You have no notification yet."), "{page}");
        let main = crate::web::tests::main_of(&page);
        assert!(!main.contains("<li"), "{main}");

        let page = list_view(ada(0), only_unread(), &[], false);
        let page = page.render().unwrap();
        assert!(page.contains("You have no unread notification."), "{page}");
        assert!(!page.contains("You have no notification yet."), "{page}");

        let earlier = View {
            before: Some(1),
            ..all()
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

    /// The list of a page: the part that the script keeps current.
    fn list_of(page: &str) -> &str {
        let list = &page[page.find(r#" data-live="notifications""#).unwrap()..];
        &list[..list.find("</main>").unwrap()]
    }

    /// The address that the script asks for to keep the list of a page
    /// current.
    fn asks(page: &str) -> String {
        let (_, rest) = page.split_once(r#" data-live-src=""#).unwrap();
        let (address, _) = rest.split_once('"').expect("the address ends");
        address.replace("&#38;", "&")
    }

    /// When the list was opened, as the addresses of a page say it.
    fn since(page: &str) -> String {
        let asks = asks(page);
        let (_, time) = asks.rsplit_once("since=").expect("the page says when");
        time.to_owned()
    }

    /// NTF-001, NTF-002: a user is told on every page how many
    /// notifications are unread. Opening the list marks them all as read,
    /// and its page still tells which ones the user had not read.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_notifications_by_opening_the_list() {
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

        // Three are written: every other page tells of them, and reading
        // one of those changes nothing.
        let at = testutil::exchange_time();
        written(&state.db, ada.id, 3, at).await;
        for path in ["/", "/agents", "/credentials", "/agents"] {
            assert_eq!(in_header(&state, path, token).await, Some(3), "{path}");
        }
        // The list holds the newest first, all unread: and opening it
        // marked them all, so that no header counts them any more.
        let (_, _, first) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(listed(&first), [2, 1, 0]);
        assert_eq!(count(&first, UNREAD), 3, "{first}");
        assert!(!first.contains(r#"class="count""#), "{first}");
        assert_eq!(notifications::unread(&state.db, ada.id).await.unwrap(), 0);
        assert_eq!(in_header(&state, "/agents", token).await, None);

        // The page says when it opened the list. The script that keeps it
        // current asks with that, and is told what the page tells.
        let live = asks(&first);
        let time = since(&first);
        assert_eq!(live, format!("/notifications?since={time}"));
        let (status, _, body) = get(&state, &live, Some(token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list_of(&body), list_of(&first));
        // So are the unread ones alone, as the page leads to them.
        let unread = format!("/notifications?show=unread&since={time}");
        let tab = format!(r#"<a href="{}">Unread</a>"#, unread.replace('&', "&#38;"));
        assert!(first.contains(&tab), "{first}");
        let (_, _, body) = get(&state, &unread, Some(token)).await;
        assert_eq!(listed(&body), [2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 3, "{body}");

        // Opened anew, the list tells them as read, and none is unread.
        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(listed(&body), [2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 0, "{body}");
        let (_, _, body) = get(&state, "/notifications?show=unread", Some(token)).await;
        assert!(body.contains("You have no unread notification."), "{body}");

        // One is written while the first page is still open. The other
        // pages count it, until the first page is kept current: that
        // marks it, and tells it as unread with those of before.
        written(&state.db, ada.id, 1, at).await;
        assert_eq!(in_header(&state, "/agents", token).await, Some(1));
        let (_, _, kept) = get(&state, &live, Some(token)).await;
        assert_eq!(listed(&kept), [0, 2, 1, 0]);
        assert_eq!(count(&kept, UNREAD), 4, "{kept}");
        assert!(!kept.contains(r#"class="count""#), "{kept}");
        assert_eq!(in_header(&state, "/agents", token).await, None);
        // It stays so for as long as the page is open.
        let (_, _, body) = get(&state, &live, Some(token)).await;
        assert_eq!(list_of(&body), list_of(&kept));
        // Opened anew, all four are read, and still in the list.
        let (_, _, body) = get(&state, "/notifications", Some(token)).await;
        assert_eq!(listed(&body), [0, 2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 0, "{body}");

        // What names no list, no bound or no time does nothing.
        for path in [
            "/notifications?show=all",
            "/notifications?before=x",
            "/notifications?show=unread&before=-1",
            "/notifications?since=now",
            "/notifications?since=-1",
        ] {
            let (status, _, _) = get(&state, path, Some(token)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }
    }

    /// NTF-002: a long list is read by page, the newest first. Opening it
    /// marks all of it, and each of its pages tells what the user had not
    /// read. A page of older ones marks nothing.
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
        assert_eq!(count(&body, UNREAD), first.len(), "{body}");
        assert!(!body.contains(">Latest</a>"), "{body}");
        // All are marked, those of the older page too.
        assert_eq!(in_header(&state, "/agents", token).await, None);
        // The page of older ones starts before the last of this one, and
        // says when the list was opened.
        let time = since(&body);
        let older = format!("/notifications?before={}&since={time}", ids[5]);
        let leads = format!(r#"<a href="{}">Older</a>"#, older.replace('&', "&#38;"));
        assert!(body.contains(&leads), "{body}");

        // There, the user reads the others for the first time: unread.
        let (status, _, body) = get(&state, &older, Some(token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed(&body), [4, 3, 2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 5, "{body}");
        let latest = format!("/notifications?since={time}");
        assert!(
            body.contains(&format!(r#"<a href="{latest}">Latest</a>"#)),
            "{body}"
        );
        assert!(!body.contains(">Older</a>"), "{body}");
        // Opened anew, that page tells them as read.
        let anew = format!("/notifications?before={}", ids[5]);
        let (_, _, body) = get(&state, &anew, Some(token)).await;
        assert_eq!(listed(&body), [4, 3, 2, 1, 0]);
        assert_eq!(count(&body, UNREAD), 0, "{body}");
        assert!(
            body.contains(r#"<a href="/notifications">Latest</a>"#),
            "{body}"
        );

        // One is written while the user reads older ones. It is not on
        // their page, which does not mark it: its header counts it.
        written(&state.db, ada.id, 1, testutil::exchange_time()).await;
        assert_eq!(in_header(&state, &older, token).await, Some(1));
        assert_eq!(in_header(&state, &anew, token).await, Some(1));
        // The latest page holds it, and marks it: unread there, with the
        // others that the user had not read when they opened the list.
        let (_, _, body) = get(&state, &latest, Some(token)).await;
        assert_eq!(listed(&body)[..2], [0, total - 1]);
        assert_eq!(count(&body, UNREAD), first.len(), "{body}");
        assert_eq!(in_header(&state, &older, token).await, None);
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
        written(&state.db, ada.id, 2, at).await;
        written(&state.db, bob.id, 1, at).await;
        assert_eq!(in_header(&state, "/agents", &bob_token).await, Some(1));

        let (_, _, body) = get(&state, "/notifications", Some(&bob_token)).await;
        assert_eq!(listed(&body), [0]);
        assert!(body.contains(&format!("of user {}.", bob.id)), "{body}");
        assert!(!body.contains(&format!("of user {}.", ada.id)), "{body}");
        // Opening the list marked what is Bob's, and nothing of Ada's.
        assert_eq!(in_header(&state, "/agents", &bob_token).await, None);
        assert_eq!(in_header(&state, "/agents", &ada_token).await, Some(2));
        // Nor does the time that Bob opened it at tell him anything of
        // hers.
        let unread = format!("/notifications?show=unread&since={}", since(&body));
        let (_, _, body) = get(&state, &unread, Some(&bob_token)).await;
        assert_eq!(listed(&body), [0]);
        assert!(!body.contains(&format!("of user {}.", ada.id)), "{body}");
        assert_eq!(in_header(&state, "/agents", &ada_token).await, Some(2));

        // Nor without a session: nothing is marked.
        let (status, headers, _) = get(&state, "/notifications", None).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        assert_eq!(in_header(&state, "/agents", &ada_token).await, Some(2));
    }
}
