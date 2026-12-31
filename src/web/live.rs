//! What an open page is told as it happens (UI-002): the market of its
//! agents, and that something of its user changed.
//!
//! A page is whole without this. The script of a page opens one stream, of
//! server-sent events, and puts what it brings in the places that the page
//! has for it. The browser talks to this service alone: the market comes
//! from [`crate::market`], which follows it once for every page.
//!
//! - `ticker`, `book`, `trades`, `candle` and `mark` tell of a pair, the
//!   latest of each at most twice a second.
//! - `standing` tells whether the streams behind them are open, so that a
//!   page never shows an old price as the current one.
//! - `changed` tells that something of the user changed. It carries nothing:
//!   the page is read again, and authorized as ever.
//! - `notice` tells how many notifications are unread, and of the newest
//!   one if it was written since the page was opened (NTF-001).
//!
//! No address here takes the name of a pair. A page follows the pairs of
//! agents that its user owns (SEC-003), or the four of the home page, so
//! nobody makes the service follow what they like (SEC-004). A stream ends
//! when its session does, and when the service stops (REL-003).

use std::{
    cmp::Reverse,
    collections::{BTreeMap, VecDeque},
    convert::Infallible,
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderName, HeaderValue, StatusCode, header},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::get,
};
use chrono::Utc;
use sea_orm::{ColumnTrait, DbErr, QueryFilter, QuerySelect, prelude::Decimal};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::broadcast::{self, error::RecvError},
    time::{Instant, Interval as Ticks, MissedTickBehavior},
};
use tokio_util::sync::CancellationToken;

use super::{
    agents::{self, Named},
    session::{Client, CurrentUser},
};
use crate::{
    AppState, accounts,
    agents::settings,
    db::entity::{Owned, agent},
    exchange::{Candle, ExchangeError, Feed, Interval, Level, MarketType, OrderBook, Pair, Topic},
    market::{Latest, Standing, Watching, Who},
    notifications,
};

/// How often a page is told what is new.
const TELL_EVERY: Duration = Duration::from_millis(500);

/// How often a stream makes sure that its session still lasts, and that the
/// agent it is about still belongs to its user.
const CHECK_EVERY: Duration = Duration::from_secs(30);

/// How often a stream says something when there is nothing to tell, so that
/// no proxy takes it for dead.
const ALIVE_EVERY: Duration = Duration::from_secs(15);

/// The pairs whose prices the home page shows.
pub const SHOWN_PAIRS: [&str; 4] = ["BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT"];

/// Tells the proxy in front of the service to pass a stream on as it comes.
const NOT_BUFFERED: HeaderName = HeaderName::from_static("x-accel-buffering");

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/stream", get(of_user))
        .route("/prices/stream", get(of_visitor))
        .route("/agents/{id}/stream", get(of_agent))
        .route("/agents/{id}/candles", get(candles))
        .route("/agents/{id}/depth", get(depth))
        .route("/pairs/{market}", get(pairs))
}

/// Whether `path` is one of these addresses: market data, and no page.
pub fn is_data(path: &str) -> bool {
    let of_agent = path.starts_with("/agents/")
        && ["/stream", "/candles", "/depth"]
            .iter()
            .any(|end| path.ends_with(end));
    of_agent || path.starts_with("/pairs/") || ["/stream", "/prices/stream"].contains(&path)
}

/// Which candles a chart shows.
#[derive(Deserialize)]
struct Charted {
    interval: String,
}

impl Charted {
    fn interval(&self) -> Option<Interval> {
        let mut charted = Interval::CHARTED.into_iter();
        charted.find(|interval| interval.to_string() == self.interval)
    }
}

/// What a stream is about.
enum About {
    /// The four pairs of the home page.
    Home,
    /// Every agent of the user: their prices. On the home page those of its
    /// four pairs too.
    Agents {
        user: i64,
        token: String,
        home: bool,
    },
    /// One agent: all there is of its pair, with the candles of `interval`,
    /// and the prices of the user's other agents.
    Agent {
        user: i64,
        token: String,
        id: i64,
        interval: Interval,
    },
}

impl About {
    fn user(&self) -> Option<(i64, &str)> {
        match self {
            Self::Home => None,
            Self::Agents { user, token, .. } | Self::Agent { user, token, .. } => {
                Some((*user, token))
            }
        }
    }

    /// The feeds that it needs now. None if it is no longer there to follow.
    async fn feeds(&self, state: &AppState) -> Result<Option<Vec<Feed>>, DbErr> {
        let feed = |market: MarketType, pair: &str, topic: Topic| Feed {
            market,
            pair: pair.to_owned(),
            topic,
        };
        let shown = SHOWN_PAIRS.map(|pair| feed(MarketType::Spot, pair, Topic::Ticker));
        match self {
            Self::Home => Ok(Some(shown.to_vec())),
            Self::Agents { user, home, .. } => {
                let mut feeds = prices(state, *user).await?;
                if *home {
                    let own = feeds.clone();
                    feeds.extend(shown.into_iter().filter(|feed| !own.contains(feed)));
                }
                Ok(Some(feeds))
            }
            Self::Agent {
                user, id, interval, ..
            } => {
                let found = agent::Entity::owned_by(*user)
                    .filter(agent::Column::Id.eq(*id))
                    .one(&state.db)
                    .await?;
                // The line under the header tells the prices of them all.
                let prices = prices(state, *user).await?;
                Ok(found.map(|agent| {
                    let mut topics = vec![
                        Topic::Ticker,
                        Topic::Book,
                        Topic::Trades,
                        Topic::Candle(*interval),
                    ];
                    if agent.market_type == MarketType::Futures {
                        topics.push(Topic::Mark);
                    }
                    let of = |topic| feed(agent.market_type, &agent.pair, topic);
                    // The price of its own pair is among them, unless it is
                    // archived: nothing is followed twice.
                    let mut feeds: Vec<Feed> = topics.into_iter().map(of).collect();
                    let ticker = feeds[0].clone();
                    feeds.extend(prices.into_iter().filter(|price| *price != ticker));
                    feeds
                }))
            }
        }
    }
}

/// The prices of the pairs that the agents of `user` trade, archived ones
/// aside.
async fn prices(state: &AppState, user: i64) -> Result<Vec<Feed>, DbErr> {
    let pairs: Vec<(MarketType, String)> = agent::Entity::owned_by(user)
        .filter(agent::Column::ArchivedAt.is_null())
        .select_only()
        .column(agent::Column::MarketType)
        .column(agent::Column::Pair)
        .distinct()
        .into_tuple()
        .all(&state.db)
        .await?;
    let of = |(market, pair)| Feed {
        market,
        pair,
        topic: Topic::Ticker,
    };
    Ok(pairs.into_iter().map(of).collect())
}

/// The stream of one open page.
struct Stream {
    state: AppState,
    about: About,
    watching: Watching,
    changes: broadcast::Receiver<i64>,
    over: CancellationToken,
    ticks: Ticks,
    checked_at: Instant,
    /// What waits to be told.
    waiting: VecDeque<Event>,
    /// Something of the user changed since the last tick.
    changed: bool,
    standing: Option<Standing>,
    /// How many notifications were unread, and which was the newest.
    unread: Option<(u64, Option<i64>)>,
}

impl Stream {
    /// The next event, or None at the end of the stream.
    async fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.waiting.pop_front() {
                return Some(event);
            }
            tokio::select! {
                () = self.over.cancelled() => return None,
                hint = self.changes.recv() => {
                    let of_user = self.about.user().map(|(user, _)| user);
                    self.changed |= match hint {
                        Ok(user) => of_user == Some(user),
                        // Some were missed: this user's may be among them.
                        Err(RecvError::Lagged(_)) => of_user.is_some(),
                        Err(RecvError::Closed) => return None,
                    };
                    continue;
                }
                _ = self.ticks.tick() => {}
            }
            match self.gather().await {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    // The page has its last word, and asks again by itself.
                    tracing::error!(%error, "reading what an open page is told");
                    return None;
                }
            }
        }
    }

    /// Puts what is new in line. False once the stream may not go on.
    async fn gather(&mut self) -> Result<bool, DbErr> {
        let changed = std::mem::take(&mut self.changed);
        if changed || self.checked_at.elapsed() >= CHECK_EVERY {
            self.checked_at = Instant::now();
            if let Some((user, token)) = self.about.user() {
                let signed_in = accounts::signed_in(&self.state, token, Utc::now()).await?;
                if signed_in.is_none_or(|signed_in| signed_in.id != user) {
                    return Ok(false);
                }
            }
            let Some(feeds) = self.about.feeds(&self.state).await? else {
                return Ok(false);
            };
            self.watching.follow(feeds);
        }
        if changed {
            self.waiting.push_back(event("changed", &json!({})));
        }
        if changed || self.unread.is_none() {
            self.notice().await?;
        }
        let standing = self.watching.standing();
        if self.standing.replace(standing) != Some(standing) {
            let word = match standing {
                Standing::Opening => "opening",
                Standing::Live => "live",
                Standing::Lost => "lost",
            };
            self.waiting
                .push_back(event("standing", &json!({ "is": word })));
        }
        let news = self.watching.news();
        self.waiting
            .extend(news.iter().map(|(feed, latest)| told(feed, latest)));
        Ok(true)
    }

    /// Tells how many notifications are unread, if that changed, with the
    /// newest one if it was written since the stream was opened.
    async fn notice(&mut self) -> Result<(), DbErr> {
        let Some((user, _)) = self.about.user() else {
            return Ok(());
        };
        let db = &self.state.db;
        let unread = notifications::unread(db, user).await?;
        let newest = notifications::list(db, user, false, None, None, 1)
            .await?
            .pop();
        let now = (unread, newest.as_ref().map(|newest| newest.id));
        let before = self.unread.replace(now);
        let Some(before) = before.filter(|before| *before != now) else {
            return Ok(());
        };
        let written = newest.filter(|newest| Some(newest.id) > before.1);
        let written = written.map(|newest| super::notifications::in_short(&newest));
        let notice = json!({ "unread": unread, "written": written });
        self.waiting.push_back(event("notice", &notice));
        Ok(())
    }
}

fn event(name: &str, data: &Value) -> Event {
    Event::default().event(name).data(data.to_string())
}

/// A number as the script reads it, without the zeros that Binance ends it
/// with.
fn plain(number: Decimal) -> String {
    number.normalize().to_string()
}

/// How a page names the pair of `feed`, so that a price finds its row.
fn key(feed: &Feed) -> String {
    format!("{}:{}", feed.market.slug(), feed.pair)
}

/// What is `latest` of `feed`, as an event.
fn told(feed: &Feed, latest: &Latest) -> Event {
    match latest {
        Latest::Ticker(ticker) => event(
            "ticker",
            &json!({
                "of": key(feed),
                "last": plain(ticker.last),
                "change": plain(ticker.change),
                "percent": plain(ticker.change_percent),
                "high": plain(ticker.high),
                "low": plain(ticker.low),
                "volume": plain(ticker.volume),
                "quote": plain(ticker.quote_volume),
            }),
        ),
        Latest::Book(book) => event("book", &sides(book)),
        Latest::Trades(trades) => {
            let trade = |trade: &crate::exchange::MarketTrade| {
                json!([
                    trade.id,
                    trade.at.timestamp_millis(),
                    plain(trade.price),
                    plain(trade.quantity),
                    trade.bought,
                ])
            };
            event("trades", &trades.iter().map(trade).collect())
        }
        Latest::Mark(funding) => event(
            "mark",
            &json!({
                "price": plain(funding.mark_price),
                "rate": plain(funding.rate),
                "next": funding.next_at.timestamp_millis(),
            }),
        ),
        Latest::Candle(candle, closed) => {
            let interval = match feed.topic {
                Topic::Candle(interval) => interval.to_string(),
                _ => String::new(),
            };
            event(
                "candle",
                &json!({ "interval": interval, "row": row(candle), "closed": closed }),
            )
        }
    }
}

/// Both sides of a book, the nearest price first.
fn sides(book: &OrderBook) -> Value {
    let side = |levels: &[Level]| -> Value {
        let level = |level: &Level| json!([plain(level.price), plain(level.quantity)]);
        levels.iter().map(level).collect()
    };
    json!({ "bids": side(&book.bids), "asks": side(&book.asks) })
}

/// A candle: when it opened, then open, high, low, close and volume.
fn row(candle: &Candle) -> Value {
    json!([
        candle.open_time.timestamp_millis(),
        plain(candle.open),
        plain(candle.high),
        plain(candle.low),
        plain(candle.close),
        plain(candle.volume),
    ])
}

/// Opens the stream `about` for `who`.
async fn open(state: AppState, who: Who, about: About) -> Response {
    let feeds = match about.feeds(&state).await {
        Ok(Some(feeds)) => feeds,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "opening the stream of a page");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let Some(mut watching) = state.market.watch(who) else {
        tracing::warn!("a stream was refused: too many are open");
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    watching.follow(feeds);
    let mut ticks = tokio::time::interval(TELL_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let stream = Stream {
        about,
        watching,
        changes: state.changes.listen(),
        over: state.market.over(),
        ticks,
        checked_at: Instant::now(),
        waiting: VecDeque::new(),
        changed: false,
        standing: None,
        unread: None,
        state,
    };
    let events = futures_util::stream::unfold(stream, |mut stream| async {
        let event = stream.next().await?;
        Some((Ok::<_, Infallible>(event), stream))
    });
    let alive = KeepAlive::new().interval(ALIVE_EVERY);
    let mut response = Sse::new(events).keep_alive(alive).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(NOT_BUFFERED, HeaderValue::from_static("no"));
    response
}

async fn of_visitor(State(state): State<AppState>, Client(address): Client) -> Response {
    open(state, Who::Visitor(address), About::Home).await
}

/// Which page of a signed-in user asks, where it is the home page.
#[derive(Deserialize)]
struct Shown {
    shown: Option<String>,
}

async fn of_user(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(asked): Query<Shown>,
) -> Response {
    let about = About::Agents {
        user: current.user.id,
        token: current.token().to_owned(),
        home: asked.shown.as_deref() == Some("home"),
    };
    open(state, Who::User(current.user.id), about).await
}

async fn of_agent(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Query(charted): Query<Charted>,
) -> Response {
    let Some(interval) = charted.interval() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let about = About::Agent {
        user: current.user.id,
        token: current.token().to_owned(),
        id,
        interval,
    };
    open(state, Who::User(current.user.id), about).await
}

/// The agent `id` of `current`, or the answer that there is none.
async fn owned(state: &AppState, current: &CurrentUser, id: i64) -> Result<agent::Model, Response> {
    match agents::owned(state, current, id).await {
        Ok(Some(agent)) => Ok(agent),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            tracing::error!(%error, "reading the agent of a chart");
            Err(StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

/// Market data as JSON, or that the exchange did not tell it. The page says
/// so and asks again.
fn data<T>(read: Result<Arc<T>, ExchangeError>, json: impl Fn(&T) -> Value) -> Response {
    match read {
        Ok(read) => {
            let headers = [(header::CACHE_CONTROL, "no-store")];
            (headers, Json(json(&read))).into_response()
        }
        Err(error) => {
            tracing::debug!(%error, "market data for a page could not be read");
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}

/// The closed candles of an agent's pair, for its chart.
async fn candles(
    State(state): State<AppState>,
    current: CurrentUser,
    Named(id): Named,
    Query(charted): Query<Charted>,
) -> Response {
    let Some(interval) = charted.interval() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let agent = match owned(&state, &current, id).await {
        Ok(agent) => agent,
        Err(response) => return response,
    };
    let hub = &state.market;
    let read = hub.candles(agent.market_type, &agent.pair, interval, Utc::now());
    data(read.await, |candles| candles.iter().map(row).collect())
}

/// The order book of an agent's pair, for the depth view of its chart.
async fn depth(State(state): State<AppState>, current: CurrentUser, Named(id): Named) -> Response {
    let agent = match owned(&state, &current, id).await {
        Ok(agent) => agent,
        Err(response) => return response,
    };
    let read = state.market.deep_book(agent.market_type, &agent.pair);
    data(read.await, sides)
}

/// The pairs that a market trades, for the form of an agent. The service
/// checks the one that is sent all the same.
async fn pairs(
    State(state): State<AppState>,
    _current: CurrentUser,
    Path(market): Path<String>,
) -> Response {
    let Some(market) = MarketType::named(&market) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    data(state.market.pairs(market).await, by_quote_asset)
}

/// The pairs by the asset that they are paid in, the one with the most pairs
/// first. A pair whose name an agent cannot hold is not offered.
fn by_quote_asset(pairs: &Vec<Pair>) -> Value {
    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for pair in pairs {
        if settings::pair(&pair.name).as_ref() == Some(&pair.name) {
            let group = groups.entry(&pair.quote_asset).or_default();
            group.push(&pair.name);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, names)| Reverse(names.len()));
    let group = |(asset, names)| json!({ "asset": asset, "pairs": names });
    groups.into_iter().map(group).collect()
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request};
    use chrono::DateTime;
    use futures_util::StreamExt;
    use sea_orm::EntityTrait;
    use tower::ServiceExt;

    use super::*;
    use crate::{
        agents::tests::{PROVIDERS, catalog, form as filled, keys, service},
        db::{entity::user, testing},
        decisions::snapshot,
        exchange::{News, Ticker, fake::FakeExchange},
        market,
        scheduler::Timeframe,
        testutil,
    };

    /// The exchange has market data, whose last candle has just closed.
    fn trading(fake: &FakeExchange) {
        let quarter = 900;
        let close = Utc::now().timestamp().div_euclid(quarter) * quarter;
        let close = DateTime::from_timestamp(close, 0).unwrap();
        fake.market(Some(snapshot::tests::market(Timeframe::M15, close)));
    }

    /// The events that an open stream has told so far, by name and data.
    /// Reads until `enough`.
    async fn told_until(
        response: Response,
        enough: impl Fn(&[(String, Value)]) -> bool,
    ) -> (Vec<(String, Value)>, axum::body::BodyDataStream) {
        assert_eq!(response.status(), StatusCode::OK);
        let kind = &response.headers()[header::CONTENT_TYPE];
        assert_eq!(kind, "text/event-stream");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["x-accel-buffering"], "no");
        let mut body = response.into_body().into_data_stream();
        let mut events = Vec::new();
        let mut text = String::new();
        while !enough(&events) {
            let next = tokio::time::timeout(Duration::from_secs(10), body.next());
            let part = next.await.expect("an event in time").expect("still open");
            text.push_str(std::str::from_utf8(&part.unwrap()).unwrap());
            while let Some((whole, rest)) = text.split_once("\n\n") {
                let field = |name: &str| {
                    let mut lines = whole.lines();
                    lines.find_map(|line| line.strip_prefix(name).map(str::trim).map(str::to_owned))
                };
                if let (Some(event), Some(data)) = (field("event:"), field("data:")) {
                    events.push((event, serde_json::from_str(&data).unwrap()));
                }
                text = rest.to_owned();
            }
        }
        (events, body)
    }

    fn of<'a>(events: &'a [(String, Value)], name: &str) -> Vec<&'a Value> {
        let named = events.iter().filter(|(event, _)| event == name);
        named.map(|(_, data)| data).collect()
    }

    fn get(address: &str) -> Request<Body> {
        Request::get(address).body(Body::empty()).unwrap()
    }

    /// Keeps the hub of `state` running, as the service does.
    fn followed(state: &AppState) -> CancellationToken {
        let shutdown = CancellationToken::new();
        tokio::spawn(market::run(state.clone(), shutdown.clone()));
        shutdown
    }

    #[test]
    fn market_data_is_told_from_the_pages() {
        for path in [
            "/stream",
            "/prices/stream",
            "/agents/7/stream",
            "/agents/7/candles",
            "/agents/7/depth",
            "/pairs/futures",
        ] {
            assert!(is_data(path), "{path}");
        }
        for path in ["/", "/agents/7", "/agents/7/edit", "/streams", "/a/stream"] {
            assert!(!is_data(path), "{path}");
        }
    }

    /// UI-002: a visitor is told the prices of the home page, as they come,
    /// and of whether they are current. The stream ends with the service.
    #[tokio::test]
    async fn the_home_page_is_told_its_prices() {
        let (state, fakes) = testutil::state_with_fakes();
        trading(&fakes.exchange);
        let shutdown = followed(&state);
        let router = super::super::router(state);

        let response = router.clone().oneshot(get("/prices/stream")).await.unwrap();
        // The prices are read once, before the stream of any brings one.
        let all = |events: &[(String, Value)]| of(events, "ticker").len() == SHOWN_PAIRS.len();
        let (events, mut body) = told_until(response, all).await;
        assert_eq!(of(&events, "standing"), [&json!({ "is": "opening" })]);
        let mut pairs: Vec<&str> = of(&events, "ticker")
            .into_iter()
            .map(|ticker| ticker["of"].as_str().unwrap())
            .collect();
        pairs.sort_unstable();
        let expected = [
            "spot:BNBUSDT",
            "spot:BTCUSDT",
            "spot:ETHUSDT",
            "spot:SOLUSDT",
        ];
        assert_eq!(pairs, expected);
        assert!(of(&events, "changed").is_empty() && of(&events, "notice").is_empty());

        // What a stream brings is passed on as it is.
        let feed = |pair: &str| Feed {
            market: MarketType::Spot,
            pair: pair.to_owned(),
            topic: Topic::Ticker,
        };
        let ticker = Ticker {
            last: "48450.10000000".parse().unwrap(),
            change: "-1.50".parse().unwrap(),
            change_percent: "-0.003".parse().unwrap(),
            high: "49964.84".parse().unwrap(),
            low: "46833.90".parse().unwrap(),
            volume: "27916.6".parse().unwrap(),
            quote_volume: "1351504749.9".parse().unwrap(),
        };
        fakes
            .exchange
            .brings(feed("BTCUSDT"), News::Ticker(ticker))
            .await;
        let next = body.next().await.unwrap().unwrap();
        let next = std::str::from_utf8(&next).unwrap();
        let data = next.lines().find_map(|line| line.strip_prefix("data: "));
        let told: Value = serde_json::from_str(data.unwrap()).unwrap();
        let expected = json!({
            "of": "spot:BTCUSDT", "last": "48450.1", "change": "-1.5", "percent": "-0.003",
            "high": "49964.84", "low": "46833.9", "volume": "27916.6", "quote": "1351504749.9",
        });
        assert_eq!(told, expected);

        // REL-003: an open page does not hold up the stop of the service.
        shutdown.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(5), async {
            while body.next().await.is_some() {}
        });
        ended.await.expect("the stream ends");
    }

    /// Every address of a signed-in user sends a visitor to the sign-in
    /// page, and tells nothing.
    #[tokio::test]
    async fn a_visitor_is_told_nothing_of_a_user() {
        let (state, fakes) = testutil::state_with_fakes();
        for address in [
            "/stream",
            "/agents/1/stream?interval=15m",
            "/agents/1/candles?interval=15m",
            "/agents/1/depth",
            "/pairs/spot",
        ] {
            let (status, headers, _) = testutil::send(state.clone(), get(address)).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{address}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }
        assert!(fakes.exchange.market_reads().is_empty());
    }

    /// The user whose session is `token` asks for `address`.
    async fn asks(state: &AppState, token: &str, address: &str) -> Response {
        let request = testutil::page(address, Some(token));
        super::super::router(state.clone())
            .oneshot(request)
            .await
            .unwrap()
    }

    async fn json_of(response: Response) -> Value {
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
        serde_json::from_slice(&body.unwrap()).unwrap()
    }

    /// A new user, with the token of their session.
    async fn signed_up(state: &AppState, email: &str) -> (user::Model, String) {
        let fields = [
            ("email", email),
            ("password", "correct horse battery"),
            testutil::ACCEPTED,
        ];
        let form = testutil::form("/sign-up", None, &fields);
        let (_, headers, _) = testutil::send(state.clone(), form).await;
        let found = user::Entity::find().filter(user::Column::Email.eq(email));
        let user = found.one(&state.db).await.unwrap().unwrap();
        (user, testutil::session_token(&headers).unwrap())
    }

    /// UI-002, SEC-003: the owner of an agent is told all there is of its
    /// pair, and that something of theirs changed. Another user gets
    /// nothing of it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_owner_of_an_agent_follows_its_market() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        trading(&fakes.exchange);
        let shutdown = followed(&state);
        let (owner, token) = signed_up(&state, "owner@example.com").await;
        let (_, other) = signed_up(&state, "other@example.com").await;
        let team = catalog(&state.db).await;
        keys(&state, &owner, &PROVIDERS).await;
        let form = filled(&state, &team);
        let agent = crate::agents::create(&state, &owner, &form, Utc::now());
        let agent = agent.await.unwrap();
        let reads = fakes.exchange.market_reads().len();
        let pair = format!("{}:{}", agent.market_type.slug(), agent.pair);

        let address = format!("/agents/{}/stream?interval=15m", agent.id);
        for (token, address, status) in [
            (&other, address.clone(), StatusCode::NOT_FOUND),
            (
                &other,
                format!("/agents/{}/depth", agent.id),
                StatusCode::NOT_FOUND,
            ),
            (
                &other,
                format!("/agents/{}/candles?interval=15m", agent.id),
                StatusCode::NOT_FOUND,
            ),
            (&token, "/agents/0/depth".to_owned(), StatusCode::NOT_FOUND),
            (
                &token,
                format!("/agents/{}/stream?interval=7m", agent.id),
                StatusCode::BAD_REQUEST,
            ),
            (&token, "/pairs/margin".to_owned(), StatusCode::NOT_FOUND),
        ] {
            let response = asks(&state, token, &address).await;
            assert_eq!(response.status(), status, "{address}");
        }
        assert_eq!(fakes.exchange.market_reads().len(), reads);

        let response = asks(&state, &token, &address).await;
        let all = |events: &[(String, Value)]| {
            ["ticker", "book", "trades"]
                .iter()
                .all(|name| !of(events, name).is_empty())
        };
        let (events, body) = told_until(response, all).await;
        assert_eq!(of(&events, "ticker")[0]["of"], pair);
        let book = of(&events, "book")[0];
        assert_eq!(book["bids"].as_array().unwrap().len(), 20);
        assert_eq!(book["asks"].as_array().unwrap().len(), 20);
        let trades = of(&events, "trades")[0].as_array().unwrap();
        assert_eq!(trades.len(), market::TRADES);
        assert!(
            trades
                .windows(2)
                .all(|two| two[0][0].as_i64() < two[1][0].as_i64())
        );

        // Another user's change is not theirs.
        state.changes.of(owner.id + 1_000);
        let mut told = String::new();
        let mut body = body;
        let waited = async {
            loop {
                let part = body.next().await.unwrap().unwrap();
                told.push_str(std::str::from_utf8(&part).unwrap());
            }
        };
        let quiet = tokio::time::timeout(Duration::from_millis(1_200), waited).await;
        assert!(quiet.is_err() && !told.contains("event: changed"), "{told}");
        // Theirs is told, with the notification that came of it.
        crate::notifications::notify(
            &state.db,
            owner.id,
            Some((agent.id, agent.mode)),
            crate::db::entity::notification::Event::AgentPaused,
            "It was paused.".to_owned(),
            Utc::now(),
        )
        .await
        .unwrap();
        state.changes.of(owner.id);
        let mut told = String::new();
        while !told.contains("event: notice") || !told.ends_with("\n\n") {
            let next = tokio::time::timeout(Duration::from_secs(10), body.next());
            let part = next.await.unwrap().unwrap().unwrap();
            told.push_str(std::str::from_utf8(&part).unwrap());
        }
        assert!(told.contains("event: changed"), "{told}");
        let notice = told.split("event: notice").nth(1).unwrap();
        let notice = notice.lines().find_map(|line| line.strip_prefix("data: "));
        let notice: Value = serde_json::from_str(notice.unwrap()).unwrap();
        assert_eq!(notice["unread"], 1);
        assert_eq!(notice["written"]["message"], "It was paused.");
        assert_eq!(notice["written"]["link"], format!("/agents/{}", agent.id));

        // On the home page the prices that it shows are told as well, and a
        // pair that is both theirs and shown there is told once.
        let response = asks(&state, &token, "/stream?shown=home").await;
        let theirs = usize::from(!pair.starts_with("spot:"));
        let count = SHOWN_PAIRS.len() + theirs;
        let all = |events: &[(String, Value)]| of(events, "ticker").len() >= count;
        let (events, _) = told_until(response, all).await;
        let mut told: Vec<&str> = of(&events, "ticker")
            .into_iter()
            .map(|ticker| ticker["of"].as_str().unwrap())
            .collect();
        told.sort_unstable();
        told.dedup();
        assert_eq!(told.len(), count, "{told:?}");
        assert!(told.contains(&pair.as_str()), "{told:?}");
        assert!(told.contains(&"spot:SOLUSDT"), "{told:?}");
        // Any other page of theirs is told their own markets alone.
        let response = asks(&state, &token, "/stream").await;
        let one = |events: &[(String, Value)]| !of(events, "ticker").is_empty();
        let (events, _) = told_until(response, one).await;
        assert_eq!(of(&events, "ticker")[0]["of"], pair);

        // The history of the chart, the deep book and the names of the
        // pairs are read once, however often they are asked for.
        let before = fakes.exchange.market_reads().len();
        for _ in 0..2 {
            let address = format!("/agents/{}/candles?interval=15m", agent.id);
            let candles = json_of(asks(&state, &token, &address).await).await;
            assert_eq!(candles[0].as_array().unwrap().len(), 6);
            let address = format!("/agents/{}/depth", agent.id);
            let book = json_of(asks(&state, &token, &address).await).await;
            assert_eq!(book["bids"].as_array().unwrap().len(), 500);
            let pairs = json_of(asks(&state, &token, "/pairs/spot").await).await;
            let paid_in = json!({
                "asset": "USDT",
                "pairs": ["BTCUSDT", "ETHUSDT", "SOLUSDT"],
            });
            assert_eq!(pairs, json!([paid_in]));
        }
        assert_eq!(fakes.exchange.market_reads().len() - before, 3);

        // The stream ends with its session.
        accounts::sign_out(&state, &owner, &token, Utc::now())
            .await
            .unwrap();
        state.changes.of(owner.id);
        let ended = tokio::time::timeout(Duration::from_secs(5), async {
            while body.next().await.is_some() {}
        });
        ended.await.expect("the stream ends");
        shutdown.cancel();
    }

    /// The exchange does not tell: the page is told so, and nothing is made
    /// up for it.
    #[test]
    fn market_data_that_cannot_be_read_is_no_data() {
        let read: Result<Arc<Vec<Pair>>, _> =
            Err(ExchangeError::Unavailable("HTTP 503".to_owned()));
        let response = data(read, by_quote_asset);
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    }

    /// The form of an agent offers the pairs by what they are paid in, most
    /// of them first, and none that it would refuse.
    #[test]
    fn the_pairs_of_a_market_are_offered_by_their_quote_asset() {
        let pair = |name: &str, quote_asset: &str| Pair {
            name: name.to_owned(),
            quote_asset: quote_asset.to_owned(),
        };
        let pairs = vec![
            pair("BTCUSDT", "USDT"),
            pair("ETHBTC", "BTC"),
            pair("ETHUSDT", "USDT"),
            pair("SOLBNB", "BNB"),
            pair("\u{5e01}USDT", "USDT"),
        ];
        assert_eq!(
            by_quote_asset(&pairs),
            json!([
                { "asset": "USDT", "pairs": ["BTCUSDT", "ETHUSDT"] },
                { "asset": "BNB", "pairs": ["SOLBNB"] },
                { "asset": "BTC", "pairs": ["ETHBTC"] },
            ])
        );
        assert_eq!(by_quote_asset(&Vec::new()), json!([]));
    }
}
