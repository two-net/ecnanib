//! Who a request comes from (ACC-002, ACC-004, ACC-006): the session cookie
//! of a page, the session token of the programming interface (API-002), and
//! the extractors that a handler takes the signed-in user from. And where it
//! comes from (SEC-004): the address of its client.

use std::{
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

use axum::{
    Json,
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, FromQueryResult, QueryFilter, QueryOrder, QuerySelect,
    Select,
};
use serde_json::json;

use crate::{
    AppState, accounts,
    db::entity::{Owned, agent, user},
    exchange::MarketType,
    notifications,
    scheduler::Timeframe,
};

/// The cookie that holds the session token.
///
/// The `__Host-` prefix makes the browser accept it only with `Secure`, for
/// this host alone and for every path of it. So no other host of the domain
/// and nobody on the network can give a browser a session of their own, in
/// which the user would then store their credentials.
pub const COOKIE: &str = "__Host-session";

/// What every session cookie carries, whatever it holds:
///
/// - `Secure`: sent over HTTPS only (SEC-001). Chrome and Firefox also take
///   it from `http://localhost`, where an operator tries the service out.
///   WebKit takes a `__Host-` cookie over HTTPS only.
/// - `HttpOnly`: no script reads it (SEC-005).
/// - `SameSite=Lax`: no request that another site makes carries it. A link
///   that the user follows from elsewhere does.
const ATTRIBUTES: &str = "Path=/; Secure; HttpOnly; SameSite=Lax";

/// The session token among the request's cookies.
pub fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|cookies| cookies.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find(|(name, token)| *name == COOKIE && !token.is_empty())
        .map(|(_, token)| token)
}

/// The header that gives the browser a session `token` for `lifetime`.
pub fn cookie(token: &str, lifetime: TimeDelta) -> HeaderValue {
    let cookie = format!(
        "{COOKIE}={token}; Max-Age={}; {ATTRIBUTES}",
        lifetime.num_seconds()
    );
    // A token is made of URL-safe characters, so this is always a header.
    let mut cookie = HeaderValue::from_str(&cookie).unwrap_or_else(|_| no_cookie());
    cookie.set_sensitive(true);
    cookie
}

/// The header that makes the browser forget its session token.
pub fn no_cookie() -> HeaderValue {
    HeaderValue::from_static("__Host-session=; Max-Age=0; Path=/; Secure; HttpOnly; SameSite=Lax")
}

/// The session token of a request of the programming interface (API-002):
/// what follows `Bearer` in its `Authorization` header.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let told = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = told.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// The signed-in user of a request.
///
/// A handler learns who the user is here and nowhere else: no page takes a
/// user's identifier from its address or from a form. What the user owns is
/// read through [`CurrentUser::find`]. So a user sees and controls only what
/// is theirs (ACC-004), and every request is authorized against the owner of
/// the data it touches (SEC-003).
///
/// A request without a session is sent to the sign-in page.
pub struct CurrentUser {
    pub user: user::Model,
    /// The token of the request's session.
    token: String,
    /// How many of the user's notifications were unread when the request
    /// came (NTF-002).
    unread: u64,
    markets: Vec<Market>,
}

/// The market of an agent, as the line under the header of every page names
/// it: the script of the page puts its price there (UI-002).
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct Market {
    pub agent: i64,
    pub market: MarketType,
    pub pair: String,
    pub timeframe: Timeframe,
}

/// The markets of the agents of `user_id` that are not archived, in the
/// order that the dashboard lists the agents in.
async fn markets(db: &impl ConnectionTrait, user_id: i64) -> Result<Vec<Market>, DbErr> {
    agent::Entity::owned_by(user_id)
        .filter(agent::Column::ArchivedAt.is_null())
        .select_only()
        .column_as(agent::Column::Id, "agent")
        .column_as(agent::Column::MarketType, "market")
        .columns([agent::Column::Pair, agent::Column::Timeframe])
        .order_by_asc(agent::Column::Id)
        .into_model()
        .all(db)
        .await
}

/// What every page shows of the signed-in user: in its header who they are,
/// how many of their notifications are unread (NTF-001), and for an
/// Administrator the way to the Administration screen (ADM-001). And what
/// the page itself takes from their settings: its theme (THM-003), whether
/// anything of it moves (ANI-005), and whether its times stay in UTC
/// (UI-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Account<'a> {
    pub email: &'a str,
    pub unread: u64,
    pub administrator: bool,
    /// The theme that the user chose, as a page names it: `dark` or
    /// `light`. The page is written in it, so that it is drawn in it from
    /// the start. `None` is System: the page follows the device (THM-002).
    pub theme: Option<&'static str>,
    /// The user turned animations off (ANI-005). The page is written so,
    /// and nothing of it moves. Otherwise it follows the device, which may
    /// ask for less motion itself.
    pub still: bool,
    /// The user asks for times in UTC. Otherwise `static/app.js` rewrites
    /// them in the time zone of the browser.
    pub utc: bool,
    /// The markets of the user's agents.
    pub markets: &'a [Market],
}

impl<'a> Account<'a> {
    /// `user` as the header shows them, with `unread` notifications and
    /// agents on `markets`.
    pub fn of(user: &'a user::Model, unread: u64, markets: &'a [Market]) -> Self {
        Self {
            email: &user.email,
            unread,
            administrator: user.role == user::Role::Administrator,
            theme: match user.theme {
                user::Theme::System => None,
                user::Theme::Dark => Some("dark"),
                user::Theme::Light => Some("light"),
            },
            still: user.motion == user::Motion::Off,
            utc: user.times == user::Times::Utc,
            markets,
        }
    }
}

impl CurrentUser {
    pub fn token(&self) -> &str {
        &self.token
    }

    /// The user as the header of a page shows them.
    pub fn account(&self) -> Account<'_> {
        Account::of(&self.user, self.unread, &self.markets)
    }

    /// The rows of `E` that this user owns. A row of another user is not
    /// among them, so asking for it by its identifier finds nothing.
    pub fn find<E: Owned>(&self) -> Select<E> {
        E::owned_by(self.user.id)
    }
}

#[cfg(test)]
impl CurrentUser {
    /// The signed-in `user` of a request, with no notification unread.
    pub fn of(user: user::Model) -> Self {
        Self {
            user,
            token: String::new(),
            unread: 0,
            markets: Vec::new(),
        }
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        current_user(token(&parts.headers), state)
            .await?
            .ok_or_else(|| Redirect::to("/sign-in").into_response())
    }
}

/// `Option<CurrentUser>`: for a page that a visitor may see as well.
impl OptionalFromRequestParts<AppState> for CurrentUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Option<Self>, Response> {
        current_user(token(&parts.headers), state).await
    }
}

/// What a request of the programming interface is told that comes without a
/// session, or with one that has ended.
const SIGNED_OUT: &str = "Sign in to go on.";

/// The signed-in user of a request of the programming interface (API-002).
///
/// The session is one that a sign-in opened, at a page or at the interface:
/// both are the same to [`accounts::signed_in`]. Its token is taken from the
/// `Authorization` header alone. A browser sends its cookie along with
/// whatever a page makes it ask, and this header with nothing, so no page of
/// another site reads or changes anything here on a user's behalf (SEC-005).
///
/// A request without a session is answered 401, in words: there is no page
/// to send it to.
pub struct ApiUser(pub CurrentUser);

impl FromRequestParts<AppState> for ApiUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let current = current_user(bearer(&parts.headers), state).await?;
        current.map(Self).ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                Json(json!({ "error": SIGNED_OUT })),
            )
                .into_response()
        })
    }
}

/// The user that the session `token` of a request belongs to, with what
/// every answer tells them.
async fn current_user(
    token: Option<&str>,
    state: &AppState,
) -> Result<Option<CurrentUser>, Response> {
    let Some(token) = token else {
        return Ok(None);
    };
    let user = match accounts::signed_in(state, token, Utc::now()).await {
        Ok(Some(user)) => user,
        Ok(None) => return Ok(None),
        Err(error) => {
            tracing::error!(%error, "looking up the session of a request");
            return Err(StatusCode::SERVICE_UNAVAILABLE.into_response());
        }
    };
    // On the request's span, so that every entry of the request carries the
    // user (LOG-003).
    tracing::Span::current().record("user", user.id);
    // Every page tells both, so they are read with the user (NTF-001).
    let unread = notifications::unread(&state.db, user.id);
    let (unread, markets) = match tokio::try_join!(unread, markets(&state.db, user.id)) {
        Ok(read) => read,
        Err(error) => {
            tracing::error!(%error, "reading what every page tells its user");
            return Err(StatusCode::SERVICE_UNAVAILABLE.into_response());
        }
    };
    Ok(Some(CurrentUser {
        user,
        token: token.to_owned(),
        unread,
        markets,
    }))
}

/// The header in which the proxy tells where a request comes from.
const FORWARDED_FOR: &str = "x-forwarded-for";

/// The address of the client of a request, which the forms that need no
/// session are counted by (SEC-004).
///
/// The service listens on its own host only (SEC-001). So what connects to
/// it is the proxy that terminates TLS, and the proxy tells where a request
/// comes from: it appends the address that it saw to `X-Forwarded-For`. The
/// last address of the header is therefore the proxy's word. Whatever stands
/// before it is what the client sent along itself, and proves nothing.
///
/// A request without the header was made on the host itself, by the
/// operator. So was one whose last address is none: nothing that a client
/// wrote is taken in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client(pub IpAddr);

impl Client {
    /// The client that sent a request with these `headers`.
    pub fn of(headers: &HeaderMap) -> Self {
        let told = headers
            .get_all(FORWARDED_FOR)
            .iter()
            .next_back()
            .and_then(|addresses| addresses.to_str().ok())
            .and_then(|addresses| addresses.rsplit(',').next())
            .map(str::trim);
        // Some proxies write the port too.
        let address = told.and_then(|told| {
            let with_port = || told.parse::<SocketAddr>().ok().map(|address| address.ip());
            told.parse::<IpAddr>().ok().or_else(with_port)
        });
        Self(address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)))
    }
}

impl<S: Sync> FromRequestParts<S> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(Self::of(&parts.headers))
    }
}

/// A signed-in Administrator (ACC-006). A signed-in User is refused.
///
/// The Administration screen is behind this, and so is every action of
/// ADM-001 on the pages that every user reads.
pub struct Administrator(pub CurrentUser);

impl FromRequestParts<AppState> for Administrator {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let current =
            <CurrentUser as FromRequestParts<AppState>>::from_request_parts(parts, state).await?;
        match current.user.role {
            user::Role::Administrator => Ok(Self(current)),
            user::Role::User => Err(StatusCode::FORBIDDEN.into_response()),
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::{Router, routing::get};
    use sea_orm::{ColumnTrait, DbBackend, EntityTrait, QueryFilter, QueryTrait};
    use tower::ServiceExt;

    use super::*;
    use crate::{
        db::{
            entity::{agent, credential, order, session as stored_session, trade},
            testing,
        },
        testutil,
    };

    fn cookies(headers: &[&'static str]) -> HeaderMap {
        let headers = headers
            .iter()
            .map(|cookies| (header::COOKIE, HeaderValue::from_static(cookies)));
        headers.collect()
    }

    #[test]
    fn the_session_token_is_found_among_the_cookies() {
        for (sent, found) in [
            (vec!["__Host-session=abc"], Some("abc")),
            (vec!["theme=dark; __Host-session=abc; other=1"], Some("abc")),
            (vec!["theme=dark;__Host-session=abc"], Some("abc")),
            // A browser may send its cookies in several headers.
            (vec!["theme=dark", "__Host-session=abc"], Some("abc")),
            // Only what follows the first `=` is the token.
            (vec!["__Host-session=a=b"], Some("a=b")),
            (vec![], None),
            (vec!["theme=dark"], None),
            (vec!["__Host-session="], None),
            (vec!["__Host-session"], None),
            // Another cookie, whatever it is called.
            (vec!["session=abc"], None),
            (vec!["x__Host-session=abc"], None),
            (vec!["__host-session=abc"], None),
        ] {
            assert_eq!(token(&cookies(&sent)), found, "{sent:?}");
        }
    }

    /// SEC-004: the client of a request is the address that the proxy saw,
    /// and nothing that the client wrote itself.
    #[test]
    fn the_client_of_a_request_is_what_the_proxy_tells() {
        fn forwarded(lines: &[&'static str]) -> HeaderMap {
            let lines = lines.iter().map(|line| {
                (
                    FORWARDED_FOR.parse().unwrap(),
                    HeaderValue::from_static(line),
                )
            });
            lines.collect::<HeaderMap>()
        }
        for (told, client) in [
            (vec!["203.0.113.7"], "203.0.113.7"),
            (vec![" 203.0.113.7 "], "203.0.113.7"),
            // What stands before the last address is the client's own word.
            (vec!["198.51.100.1, 203.0.113.7"], "203.0.113.7"),
            (vec!["127.0.0.1,10.0.0.1,203.0.113.7"], "203.0.113.7"),
            (vec!["198.51.100.1", "10.0.0.1, 203.0.113.7"], "203.0.113.7"),
            (vec!["2001:db8::7"], "2001:db8::7"),
            (vec!["203.0.113.7:51234"], "203.0.113.7"),
            (vec!["[2001:db8::7]:51234"], "2001:db8::7"),
            // No proxy: the request was made on the host itself.
            (vec![], "127.0.0.1"),
            // No address where the proxy writes one: nothing else is taken
            // in its place.
            (vec!["203.0.113.7, unknown"], "127.0.0.1"),
            (vec!["203.0.113.7,"], "127.0.0.1"),
            (vec![""], "127.0.0.1"),
        ] {
            let expected: IpAddr = client.parse().unwrap();
            assert_eq!(Client::of(&forwarded(&told)), Client(expected), "{told:?}");
        }
    }

    /// SEC-001, SEC-005: the cookie is for this host, over HTTPS, and for no
    /// script.
    #[test]
    fn the_session_cookie_is_kept_from_everything_but_this_host() {
        let cookie = cookie("abc", TimeDelta::days(30));
        assert_eq!(
            cookie.to_str().unwrap(),
            "__Host-session=abc; Max-Age=2592000; Path=/; Secure; HttpOnly; SameSite=Lax"
        );
        // Whatever prints the header does not print the token (LOG-004).
        assert!(cookie.is_sensitive());
        assert_eq!(format!("{cookie:?}"), "Sensitive");

        // The cookie is forgotten with the attributes it was set with.
        let forgotten = format!("{COOKIE}=; Max-Age=0; {ATTRIBUTES}");
        assert_eq!(no_cookie().to_str().unwrap(), forgotten);
    }

    /// ACC-004, SEC-003: what a handler reads of a user-owned table is
    /// narrowed to the signed-in user.
    #[test]
    fn what_a_user_owns_is_found_by_its_owner() {
        let current = CurrentUser {
            user: testutil::user(7),
            token: String::new(),
            unread: 3,
            markets: Vec::new(),
        };
        // NTF-001: what the header of a page shows of them.
        let shown = Account {
            email: "user-7@example.com",
            unread: 3,
            administrator: false,
            theme: None,
            still: false,
            utc: false,
            markets: &[],
        };
        assert_eq!(current.account(), shown);
        let sql = |query: sea_orm::sea_query::SelectStatement| {
            DbBackend::Postgres.build(&query).to_string()
        };
        let agents = sql(current.find::<agent::Entity>().into_query());
        assert!(
            agents.ends_with(r#"FROM "agents" WHERE "agents"."user_id" = 7"#),
            "{agents}"
        );
        let orders = sql(current.find::<order::Entity>().into_query());
        assert!(
            orders.ends_with(r#"FROM "orders" WHERE "orders"."user_id" = 7"#),
            "{orders}"
        );
    }

    /// THM-001, THM-003: a page is told the theme that its user chose. Of
    /// System it is told nothing: it follows the device (THM-002).
    #[test]
    fn a_page_is_told_the_theme_that_its_user_chose() {
        for (chosen, told) in [
            (user::Theme::System, None),
            (user::Theme::Dark, Some("dark")),
            (user::Theme::Light, Some("light")),
        ] {
            let user = user::Model {
                theme: chosen,
                ..testutil::user(7)
            };
            assert_eq!(Account::of(&user, 0, &[]).theme, told, "{chosen:?}");
        }
    }

    /// ANI-005: a page is told that its user turned animations off. Of
    /// System it is told nothing: it follows the device.
    #[test]
    fn a_page_is_told_that_its_user_turned_animations_off() {
        for (chosen, still) in [(user::Motion::System, false), (user::Motion::Off, true)] {
            let user = user::Model {
                motion: chosen,
                ..testutil::user(7)
            };
            assert_eq!(Account::of(&user, 0, &[]).still, still, "{chosen:?}");
        }
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// ACC-004, SEC-003: a user sees only their own agents, credentials and
    /// records. Another user's row is not found, even by its identifier.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reaches_only_what_they_own() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let ada = testing::seed(&db, "ada", testutil::exchange_time()).await;
        let bob = testing::seed(&db, "bob", testutil::exchange_time()).await;
        let current = CurrentUser {
            user: ada.user.clone(),
            token: String::new(),
            unread: 0,
            markets: Vec::new(),
        };

        let agents = current.find::<agent::Entity>().all(&db).await.unwrap();
        assert_eq!(agents, std::slice::from_ref(&ada.agent));
        let credentials = current.find::<credential::Entity>().all(&db).await;
        assert_eq!(credentials.unwrap(), std::slice::from_ref(&ada.credential));
        let trades = current.find::<trade::Entity>().all(&db).await.unwrap();
        assert_eq!(trades, std::slice::from_ref(&ada.trade));
        let sessions = current.find::<stored_session::Entity>().all(&db).await;
        assert_eq!(sessions.unwrap(), std::slice::from_ref(&ada.session));

        let by_id = |id: i64| {
            current
                .find::<agent::Entity>()
                .filter(agent::Column::Id.eq(id))
        };
        assert_eq!(by_id(ada.agent.id).one(&db).await.unwrap(), Some(ada.agent));
        assert_eq!(by_id(bob.agent.id).one(&db).await.unwrap(), None);
        // The row is there: it is someone else's.
        let theirs = agent::Entity::find_by_id(bob.agent.id).one(&db).await;
        assert_eq!(theirs.unwrap(), Some(bob.agent));
    }

    /// ACC-006: what is for Administrators is refused to a User.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_is_told_from_a_user() {
        let _turn = testing::TURN.lock().await;
        let state = AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..testutil::state()
        };
        let password = "correct horse battery";
        let now = Utc::now();
        let (user, _) = accounts::register(&state, "ada@example.com", password, "", true, now)
            .await
            .unwrap();
        let code = testutil::SIGN_UP_CODE;
        let (administrator, _) =
            accounts::register(&state, "admin@example.com", password, code, true, now)
                .await
                .unwrap();

        let for_administrators =
            |Administrator(current): Administrator| async move { current.user.email };
        let router = Router::new()
            .route("/administration", get(for_administrators))
            .with_state(state);
        let ask = |token: Option<&str>| {
            let request = testutil::page("/administration", token);
            router.clone().oneshot(request)
        };

        let response = ask(Some(administrator.token.expose())).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
        assert_eq!(body.unwrap(), "admin@example.com");

        let response = ask(Some(user.token.expose())).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let response = ask(None).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/sign-in");
        let response = ask(Some("no-such-token")).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
    }
}
