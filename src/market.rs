//! The market as the pages show it, as it moves (UI-002): prices, the order
//! book, trades and the candle that is forming.
//!
//! The browser never talks to the exchange. The service follows each pair
//! once, however many pages show it, and `web::live` passes on what comes.
//! Agents have no part in this: what one decides on is read for its decision
//! and stored with it (DEC-002).
//!
//! - **Followed while it is shown.** A page follows its feeds with
//!   [`Hub::watch`], for as long as it holds what that returns. A feed that
//!   no page follows any more is dropped a little later, so that going from
//!   one page to another drops nothing.
//! - **The latest counts.** Of a price, a book or a candle only the latest
//!   is kept, so a page that is slow to take it skips what is in between.
//!   Of the trades the last [`TRADES`] are kept.
//! - **Shown at once.** A stream tells of what happens next, which for a
//!   quiet pair can take minutes. So what a feed is about is read once by
//!   request when it is first followed, and again while its stream is
//!   broken. These reads wait their turn in the request limits of the
//!   exchange like every other (EXC-009).
//! - **Read once for all.** The history of a chart, the deep order book and
//!   the names of the pairs are read by request, and kept for as long as
//!   they hold.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::Hash,
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use chrono::{DateTime, Utc};
use tokio::{
    sync::{Notify, mpsc, watch},
    task::JoinSet,
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use crate::{
    AppState,
    exchange::{
        Candle, Exchange, ExchangeError, Feed, Funding, Interval, MarketTrade, MarketType, News,
        OrderBook, Ticker, Topic,
    },
};

/// How many trades of a pair are kept, for a page that is opened.
pub const TRADES: usize = 40;

/// How many prices the book of a feed holds on each side, and how many the
/// deep one that is read by request.
pub const BOOK_LEVELS: u32 = 20;
const DEEP_LEVELS: u32 = 500;

/// How many closed candles a chart is given. The slowest average that it
/// draws is of 50.
const CHART_CANDLES: u32 = 300;

/// How long a feed is kept that no page follows any more.
const LINGER: Duration = Duration::from_secs(20);

/// How often the feeds are looked through, and how long one is left alone
/// after it was read by request.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const READ_AGAIN: Duration = Duration::from_secs(15);

/// How many streams of pages one user may have open, and one address that
/// is not signed in. A browser itself opens six to one host.
const STREAMS_PER_USER: usize = 12;
const STREAMS_PER_ADDRESS: usize = 24;

/// How long the deep order book holds, and the names of the pairs. The
/// candles of a chart hold until the next one closes.
const DEEP_FOR: Duration = Duration::from_secs(4);
const PAIRS_FOR: Duration = Duration::from_secs(3_600);

/// How much the exchange may lag with the candle that has just closed: until
/// the history of a chart has it, it is read again after this.
const CANDLE_LAG: Duration = Duration::from_secs(5);

/// How many results of one kind are kept at most, before those that no
/// longer hold are dropped.
const KEPT: usize = 256;

/// Who has a page open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Who {
    User(i64),
    Visitor(IpAddr),
}

/// What a page is told of a feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Latest {
    Ticker(Ticker),
    Book(OrderBook),
    /// Those that the page was not told of yet, oldest first.
    Trades(Vec<MarketTrade>),
    Mark(Funding),
    /// The candle that is forming, and whether it has just closed.
    Candle(Candle, bool),
}

/// How the streams stand that a page follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Not all of them are open yet.
    Opening,
    Live,
    /// One of them broke off, and is being opened again.
    Lost,
}

/// What the hub knows of a feed.
struct Held {
    viewers: usize,
    /// Since when no page follows it.
    left_at: Option<Instant>,
    /// Goes up with every change of `latest` and `trades`.
    version: u64,
    latest: Option<Latest>,
    trades: VecDeque<MarketTrade>,
    standing: Standing,
    /// When it was last read by request.
    read_at: Option<Instant>,
}

impl Held {
    fn new() -> Self {
        Self {
            viewers: 0,
            left_at: None,
            version: 0,
            latest: None,
            trades: VecDeque::new(),
            standing: Standing::Opening,
            read_at: None,
        }
    }

    /// Takes in what is known now.
    fn take(&mut self, latest: Latest) {
        if let Latest::Trades(trades) = latest {
            let known = self.trades.back().map_or(i64::MIN, |trade| trade.id);
            let new = trades.into_iter().filter(|trade| trade.id > known);
            let before = self.trades.len();
            self.trades.extend(new);
            if self.trades.len() == before {
                return;
            }
            let surplus = self.trades.len().saturating_sub(TRADES);
            self.trades.drain(..surplus);
        } else {
            self.latest = Some(latest);
        }
        self.version += 1;
    }

    /// Whether it has to be read by request: nothing is known of it yet, or
    /// its stream is broken.
    fn wants_a_read(&self, topic: Topic) -> bool {
        // The candle that is forming comes by stream alone: the chart has
        // the closed ones, and the last price.
        let readable = !matches!(topic, Topic::Candle(_));
        let known = self.latest.is_some() || !self.trades.is_empty();
        let rested = self.read_at.is_none_or(|at| at.elapsed() >= READ_AGAIN);
        let lacking = !known || self.standing == Standing::Lost;
        readable && self.viewers > 0 && lacking && rested
    }
}

/// What was read by request, for as long as it holds. Whoever asks for the
/// same meanwhile waits for the one read.
struct Kept<K, V>(Mutex<HashMap<K, Slot<V>>>);

type Slot<V> = Arc<tokio::sync::Mutex<Option<(Instant, V)>>>;

impl<K: Eq + Hash, V: Clone> Kept<K, V> {
    fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }

    /// What is kept under `key`, or else what `read` finds, with how long
    /// it holds. A failure is not kept.
    async fn get<F>(&self, key: K, read: F) -> Result<V, ExchangeError>
    where
        F: Future<Output = Result<(V, Duration), ExchangeError>>,
    {
        let slot = {
            let mut slots = held(&self.0);
            if slots.len() >= KEPT && !slots.contains_key(&key) {
                let now = Instant::now();
                slots.retain(|_, slot| {
                    // One that is being read right now stays.
                    slot.try_lock().map_or(true, |kept| {
                        kept.as_ref().is_some_and(|(until, _)| *until > now)
                    })
                });
            }
            slots.entry(key).or_default().clone()
        };
        let mut slot = slot.lock().await;
        if let Some((until, value)) = &*slot
            && *until > Instant::now()
        {
            return Ok(value.clone());
        }
        let (value, holds) = read.await?;
        *slot = Some((Instant::now() + holds, value.clone()));
        Ok(value)
    }
}

/// A lock that no panic leaves shut: what it guards is whole between any two
/// changes.
fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

type OfPair = (MarketType, String);

pub struct Hub {
    exchange: Arc<dyn Exchange>,
    feeds: Mutex<HashMap<Feed, Held>>,
    /// The feeds that the exchange is asked to stream.
    wanted: watch::Sender<HashSet<Feed>>,
    /// A feed was followed for the first time.
    added: Notify,
    streams: Mutex<HashMap<Who, usize>>,
    candles: Kept<(MarketType, String, Interval), Arc<Vec<Candle>>>,
    deep: Kept<OfPair, Arc<OrderBook>>,
    pairs: Kept<MarketType, Arc<Vec<String>>>,
    /// The service stops: every page that is open is let go.
    over: CancellationToken,
}

impl Hub {
    pub fn new(exchange: Arc<dyn Exchange>) -> Self {
        Self {
            exchange,
            feeds: Mutex::new(HashMap::new()),
            wanted: watch::Sender::new(HashSet::new()),
            added: Notify::new(),
            streams: Mutex::new(HashMap::new()),
            candles: Kept::new(),
            deep: Kept::new(),
            pairs: Kept::new(),
            over: CancellationToken::new(),
        }
    }

    /// Opens a stream for a page of `who`, which follows nothing yet. None
    /// if they have as many open as one may.
    pub fn watch(self: &Arc<Self>, who: Who) -> Option<Watching> {
        let most = match who {
            Who::User(_) => STREAMS_PER_USER,
            Who::Visitor(_) => STREAMS_PER_ADDRESS,
        };
        let mut streams = held(&self.streams);
        let open = streams.entry(who).or_default();
        if *open >= most {
            return None;
        }
        *open += 1;
        drop(streams);
        Some(Watching {
            hub: self.clone(),
            who,
            feeds: Vec::new(),
        })
    }

    /// Ends when the service stops: no stream of a page may hold it up
    /// (REL-003).
    pub fn over(&self) -> CancellationToken {
        self.over.clone()
    }

    /// How the streams stand that any page follows, for service health
    /// (ADM-001): how many feeds there are, and how many of them are lost.
    pub fn standing(&self) -> (usize, usize) {
        let feeds = held(&self.feeds);
        let lost = |feed: &&Held| feed.standing == Standing::Lost;
        (feeds.len(), feeds.values().filter(lost).count())
    }

    /// The closed candles of a chart, oldest first.
    pub async fn candles(
        &self,
        market: MarketType,
        pair: &str,
        interval: Interval,
        now: DateTime<Utc>,
    ) -> Result<Arc<Vec<Candle>>, ExchangeError> {
        let read = async {
            let candles = self
                .exchange
                .candles(market, pair, interval, CHART_CANDLES, now)
                .await?;
            let length = interval.seconds();
            let closed_at = now.timestamp().div_euclid(length) * length;
            let whole = candles
                .last()
                .is_some_and(|last| (last.open_time + interval.length()).timestamp() == closed_at);
            let left = u64::try_from(closed_at + length - now.timestamp()).unwrap_or(0);
            let holds = if whole {
                Duration::from_secs(left)
            } else {
                CANDLE_LAG
            };
            Ok((Arc::new(candles), holds))
        };
        let key = (market, pair.to_owned(), interval);
        self.candles.get(key, read).await
    }

    /// The order book of a pair, far from its price as well.
    pub async fn deep_book(
        &self,
        market: MarketType,
        pair: &str,
    ) -> Result<Arc<OrderBook>, ExchangeError> {
        let read = async {
            let book = self.exchange.book(market, pair, DEEP_LEVELS).await?;
            Ok((Arc::new(book), DEEP_FOR))
        };
        self.deep.get((market, pair.to_owned()), read).await
    }

    /// The names of the pairs that `market` trades.
    pub async fn pairs(&self, market: MarketType) -> Result<Arc<Vec<String>>, ExchangeError> {
        let read = async {
            let pairs = self.exchange.pairs(market).await?;
            Ok((Arc::new(pairs), PAIRS_FOR))
        };
        self.pairs.get(market, read).await
    }

    /// Takes in what a stream brought.
    fn take(&self, feed: &Feed, news: News) {
        let mut feeds = held(&self.feeds);
        // One that was dropped since is of no use.
        let Some(held) = feeds.get_mut(feed) else {
            return;
        };
        let latest = match news {
            News::Open => {
                held.standing = Standing::Live;
                return;
            }
            News::Interrupted => {
                held.standing = Standing::Lost;
                return;
            }
            News::Ticker(ticker) => Latest::Ticker(ticker),
            News::Book(book) => Latest::Book(book),
            News::Trade(trade) => Latest::Trades(vec![trade]),
            News::Mark(funding) => Latest::Mark(funding),
            News::Candle(candle, closed) => Latest::Candle(candle, closed),
        };
        held.standing = Standing::Live;
        held.take(latest);
    }

    /// Takes in what a request read. A stream that brought something
    /// meanwhile knows better.
    fn take_read(&self, feed: &Feed, latest: Latest) {
        let mut feeds = held(&self.feeds);
        if let Some(held) = feeds.get_mut(feed)
            && (held.latest.is_none() || held.standing == Standing::Lost)
        {
            held.take(latest);
        }
    }

    /// Drops the feeds that no page has followed for a while.
    fn drop_left(&self) {
        let mut feeds = held(&self.feeds);
        let before = feeds.len();
        feeds.retain(|_, held| held.left_at.is_none_or(|at| at.elapsed() < LINGER));
        if feeds.len() < before {
            self.want(&feeds);
        }
    }

    /// Asks the exchange for the streams of `feeds`, and for no others.
    fn want(&self, feeds: &HashMap<Feed, Held>) {
        self.wanted.send_replace(feeds.keys().cloned().collect());
    }

    /// The feeds that have to be read by request now. They are left alone
    /// for a while after that.
    fn to_read(&self) -> Vec<Feed> {
        let mut feeds = held(&self.feeds);
        let lacking = feeds
            .iter_mut()
            .filter(|(feed, held)| held.wants_a_read(feed.topic));
        lacking
            .map(|(feed, held)| {
                held.read_at = Some(Instant::now());
                feed.clone()
            })
            .collect()
    }

    /// Reads by request what `feed` is about.
    async fn read(&self, feed: &Feed) -> Result<Latest, ExchangeError> {
        let (market, pair) = (feed.market, feed.pair.as_str());
        Ok(match feed.topic {
            Topic::Ticker => Latest::Ticker(self.exchange.ticker(market, pair).await?),
            Topic::Book => Latest::Book(self.exchange.book(market, pair, BOOK_LEVELS).await?),
            Topic::Trades => {
                let count = u32::try_from(TRADES).unwrap_or(u32::MAX);
                Latest::Trades(self.exchange.trades(market, pair, count).await?)
            }
            Topic::Mark => Latest::Mark(self.exchange.funding(pair).await?),
            Topic::Candle(_) => {
                let reason = "a candle that is forming is not read by request";
                return Err(ExchangeError::Unavailable(reason.to_owned()));
            }
        })
    }

    /// Looks after the feeds: reads what has to be read, and drops what
    /// nobody follows any more.
    async fn look_after(self: &Arc<Self>) {
        let mut reads = JoinSet::new();
        let mut looks = tokio::time::interval(LOOK_EVERY);
        looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = self.added.notified() => {}
                _ = looks.tick() => self.drop_left(),
                Some(_) = reads.join_next() => continue,
            }
            for feed in self.to_read() {
                let hub = self.clone();
                reads.spawn(async move {
                    match hub.read(&feed).await {
                        Ok(latest) => hub.take_read(&feed, latest),
                        Err(error) => tracing::debug!(
                            market = feed.market.slug(),
                            pair = feed.pair,
                            %error,
                            "market data for a page could not be read"
                        ),
                    }
                });
            }
        }
    }
}

/// The feeds that one page follows. They are followed until it is dropped.
pub struct Watching {
    hub: Arc<Hub>,
    who: Who,
    /// With what the page was told of each: the version, and the number of
    /// the last trade.
    feeds: Vec<(Feed, u64, i64)>,
}

impl Watching {
    /// Follows `wanted` from now on, and nothing else. What the page was
    /// told of a feed that stays is not told again.
    pub fn follow(&mut self, wanted: impl IntoIterator<Item = Feed>) {
        let wanted: HashSet<Feed> = wanted.into_iter().collect();
        let mut feeds = held(&self.hub.feeds);
        self.feeds.retain(|(feed, ..)| {
            let stays = wanted.contains(feed);
            if !stays {
                leave(&mut feeds, feed);
            }
            stays
        });
        let before = feeds.len();
        for feed in wanted {
            if self.feeds.iter().any(|(followed, ..)| *followed == feed) {
                continue;
            }
            let held = feeds.entry(feed.clone()).or_insert_with(Held::new);
            held.viewers += 1;
            held.left_at = None;
            self.feeds.push((feed, 0, i64::MIN));
        }
        if feeds.len() > before {
            self.hub.want(&feeds);
            self.hub.added.notify_one();
        }
    }

    /// What is new of the feeds since this was last asked.
    pub fn news(&mut self) -> Vec<(Feed, Latest)> {
        let feeds = held(&self.hub.feeds);
        let mut news = Vec::new();
        for (feed, version, trade) in &mut self.feeds {
            let Some(held) = feeds.get(feed) else {
                continue;
            };
            if held.version == *version {
                continue;
            }
            *version = held.version;
            let latest = if feed.topic == Topic::Trades {
                let new = held.trades.iter().filter(|new| new.id > *trade);
                let new: Vec<MarketTrade> = new.cloned().collect();
                *trade = held.trades.back().map_or(*trade, |last| last.id);
                Some(Latest::Trades(new))
            } else {
                held.latest.clone()
            };
            news.extend(latest.map(|latest| (feed.clone(), latest)));
        }
        news
    }

    /// How the streams of the feeds stand together.
    pub fn standing(&self) -> Standing {
        let feeds = held(&self.hub.feeds);
        let of = |(feed, ..): &(Feed, u64, i64)| {
            feeds
                .get(feed)
                .map_or(Standing::Opening, |held| held.standing)
        };
        let all: Vec<Standing> = self.feeds.iter().map(of).collect();
        match () {
            () if all.contains(&Standing::Lost) => Standing::Lost,
            () if all.contains(&Standing::Opening) => Standing::Opening,
            () => Standing::Live,
        }
    }
}

/// One page less follows `feed`.
fn leave(feeds: &mut HashMap<Feed, Held>, feed: &Feed) {
    if let Some(held) = feeds.get_mut(feed) {
        held.viewers = held.viewers.saturating_sub(1);
        if held.viewers == 0 {
            held.left_at = Some(Instant::now());
        }
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut feeds = held(&self.hub.feeds);
        for (feed, ..) in &self.feeds {
            leave(&mut feeds, feed);
        }
        drop(feeds);
        let mut streams = held(&self.hub.streams);
        if let Some(open) = streams.get_mut(&self.who) {
            *open -= 1;
            if *open == 0 {
                streams.remove(&self.who);
            }
        }
    }
}

/// Follows the market for the pages that are open, until `shutdown`. Then
/// their streams are ended.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    let hub = state.market.clone();
    let (sender, mut receiver) = mpsc::channel(1_024);
    let follow = hub.exchange.follow(hub.wanted.subscribe(), sender);
    let take = async {
        while let Some((feed, news)) = receiver.recv().await {
            hub.take(&feed, news);
        }
    };
    tokio::select! {
        () = shutdown.cancelled() => hub.over.cancel(),
        () = follow => {}
        () = take => {}
        () = hub.look_after() => {}
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use sea_orm::prelude::Decimal;

    use super::*;
    use crate::{
        decisions::snapshot,
        exchange::fake::{FakeExchange, Market},
        scheduler::Timeframe,
        testutil,
    };

    fn feed(topic: Topic) -> Feed {
        Feed {
            market: MarketType::Futures,
            pair: "BTCUSDT".to_owned(),
            topic,
        }
    }

    const ADA: Who = Who::User(1);

    fn market() -> Market {
        snapshot::tests::market(Timeframe::M15, snapshot::tests::close())
    }

    /// The hub at work, and the exchange that it follows.
    async fn at_work() -> (Arc<Hub>, Arc<FakeExchange>, CancellationToken) {
        let (state, fakes) = testutil::state_with_fakes();
        fakes.exchange.market(Some(market()));
        let shutdown = CancellationToken::new();
        tokio::spawn(run(state.clone(), shutdown.clone()));
        settle().await;
        (state.market.clone(), fakes.exchange, shutdown)
    }

    /// Lets what is under way get to its end. The clock of the tests stands
    /// still but for what they wait.
    async fn settle() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    fn trade(id: i64) -> MarketTrade {
        MarketTrade {
            id,
            price: Decimal::from(50_000),
            quantity: Decimal::ONE,
            bought: true,
            at: testutil::exchange_time() + TimeDelta::seconds(id),
        }
    }

    fn ticker(last: i64) -> Ticker {
        Ticker {
            last: Decimal::from(last),
            ..market().ticker()
        }
    }

    /// Pages that show the same follow it once, and a feed that no page
    /// follows any more is dropped a little later.
    #[tokio::test(start_paused = true)]
    async fn a_feed_is_followed_once_and_for_as_long_as_it_is_shown() {
        let (hub, exchange, _shutdown) = at_work().await;
        assert!(exchange.followed().is_empty());
        let (price, book) = (feed(Topic::Ticker), feed(Topic::Book));

        let mut one = hub.watch(ADA).unwrap();
        one.follow([price.clone(), book.clone()]);
        let mut other = hub.watch(Who::User(2)).unwrap();
        other.follow([price.clone()]);
        settle().await;
        let both = HashSet::from([price.clone(), book.clone()]);
        assert_eq!(exchange.followed(), both);
        // Each was read once by request, for both pages.
        let mut reads = exchange.market_reads();
        reads.sort();
        assert_eq!(reads, ["book futures BTCUSDT", "ticker futures BTCUSDT"]);
        assert_eq!(one.news().len(), 2);
        let told = [(price.clone(), Latest::Ticker(market().ticker()))];
        assert_eq!(other.news(), told);
        assert!(other.news().is_empty(), "it was told");

        // A page that goes and one that comes: the feed stays.
        drop(one);
        tokio::time::sleep(LINGER / 2).await;
        assert_eq!(exchange.followed(), both);
        let again = hub.watch(ADA).unwrap();
        drop(again);
        tokio::time::sleep(LINGER).await;
        assert_eq!(exchange.followed(), HashSet::from([price]));
        // A page that turns to something else.
        other.follow([book.clone()]);
        tokio::time::sleep(LINGER + LOOK_EVERY).await;
        assert_eq!(exchange.followed(), HashSet::from([book]));
    }

    /// Of a price the latest counts, and of the trades each is told once.
    #[tokio::test(start_paused = true)]
    async fn a_slow_page_skips_prices_and_misses_no_trade() {
        let (hub, exchange, _shutdown) = at_work().await;
        // Nothing can be read by request: what is told comes by stream.
        exchange.market(None);
        let (price, trades) = (feed(Topic::Ticker), feed(Topic::Trades));
        let mut page = hub.watch(ADA).unwrap();
        page.follow([price.clone(), trades.clone()]);
        settle().await;
        assert!(page.news().is_empty());
        assert_eq!(page.standing(), Standing::Opening);

        for last in [1, 2, 3] {
            exchange
                .brings(price.clone(), News::Ticker(ticker(last)))
                .await;
        }
        for id in [7, 8, 8, 6] {
            exchange
                .brings(trades.clone(), News::Trade(trade(id)))
                .await;
        }
        settle().await;
        assert_eq!(page.standing(), Standing::Live);
        let news: HashMap<Feed, Latest> = page.news().into_iter().collect();
        assert_eq!(news[&price], Latest::Ticker(ticker(3)));
        assert_eq!(news[&trades], Latest::Trades(vec![trade(7), trade(8)]));
        exchange.brings(trades.clone(), News::Trade(trade(9))).await;
        settle().await;
        assert_eq!(
            page.news(),
            [(trades.clone(), Latest::Trades(vec![trade(9)]))]
        );

        // A page that is opened now is told the last of them, and no more
        // than that are kept.
        for id in 10..100 {
            exchange
                .brings(trades.clone(), News::Trade(trade(id)))
                .await;
        }
        settle().await;
        let mut late = hub.watch(ADA).unwrap();
        late.follow([trades]);
        let news = late.news();
        let [(_, Latest::Trades(kept))] = news.as_slice() else {
            panic!("{news:?}");
        };
        assert_eq!(kept.len(), TRADES);
        assert_eq!(kept.last(), Some(&trade(99)));
    }

    /// A page knows when its prices are not current. Until the stream is
    /// open again, they are read by request.
    #[tokio::test(start_paused = true)]
    async fn a_broken_stream_is_told_and_bridged() {
        let (hub, exchange, _shutdown) = at_work().await;
        let price = feed(Topic::Ticker);
        let mut page = hub.watch(ADA).unwrap();
        page.follow([price.clone()]);
        exchange.brings(price.clone(), News::Open).await;
        settle().await;
        assert_eq!(page.standing(), Standing::Live);
        assert_eq!(page.news().len(), 1);
        assert_eq!(hub.standing(), (1, 0));

        exchange.brings(price.clone(), News::Interrupted).await;
        exchange.price_is(Decimal::from(42));
        settle().await;
        assert_eq!(page.standing(), Standing::Lost);
        assert_eq!(hub.standing(), (1, 1));
        tokio::time::sleep(READ_AGAIN + LOOK_EVERY).await;
        let news = page.news();
        let [(_, Latest::Ticker(read))] = news.as_slice() else {
            panic!("{news:?}");
        };
        assert_eq!(read.last, Decimal::from(42));
        assert_eq!(page.standing(), Standing::Lost, "a read is no stream");

        exchange.brings(price, News::Open).await;
        settle().await;
        assert_eq!(page.standing(), Standing::Live);
        // Now that it is open, nothing more is read by request.
        let reads = exchange.market_reads().len();
        tokio::time::sleep(READ_AGAIN * 4).await;
        assert_eq!(exchange.market_reads().len(), reads);
    }

    /// SEC-004: nobody keeps the service busy with more streams than a
    /// person has pages open.
    #[tokio::test(start_paused = true)]
    async fn one_user_opens_a_limited_number_of_streams() {
        let (hub, _, shutdown) = at_work().await;
        let mut open: Vec<Watching> = (0..STREAMS_PER_USER)
            .map(|_| hub.watch(ADA).expect("within the limit"))
            .collect();
        assert!(hub.watch(ADA).is_none());
        assert!(hub.watch(Who::User(2)).is_some());
        assert!(hub.watch(Who::Visitor([203, 0, 113, 7].into())).is_some());
        open.pop();
        assert!(hub.watch(ADA).is_some());

        assert!(!hub.over().is_cancelled());
        shutdown.cancel();
        settle().await;
        assert!(hub.over().is_cancelled());
    }

    /// The closed candles hold until the next one closes, and those that
    /// lack the one that has just closed are read again soon.
    #[tokio::test(start_paused = true)]
    async fn the_history_of_a_chart_is_read_once_a_candle() {
        let (hub, exchange, _shutdown) = at_work().await;
        let close = snapshot::tests::close();
        let ask = |now: DateTime<Utc>| {
            let hub = hub.clone();
            async move {
                let market = MarketType::Futures;
                hub.candles(market, "BTCUSDT", Interval::M15, now).await
            }
        };
        let first = ask(close + TimeDelta::minutes(5)).await.unwrap();
        let last = first.last().unwrap();
        assert_eq!(last.open_time + Interval::M15.length(), close);
        tokio::time::sleep(Duration::from_secs(590)).await;
        ask(close + TimeDelta::minutes(14)).await.unwrap();
        assert_eq!(exchange.market_reads().len(), 1);

        // The next candle has closed, and the exchange does not have it yet.
        tokio::time::sleep(Duration::from_secs(20)).await;
        let next = close + TimeDelta::seconds(901);
        ask(next).await.unwrap();
        ask(next).await.unwrap();
        assert_eq!(exchange.market_reads().len(), 2);
        tokio::time::sleep(CANDLE_LAG).await;
        ask(next).await.unwrap();
        assert_eq!(exchange.market_reads().len(), 3);

        // A failure is not kept.
        exchange.market(None);
        let other = hub.deep_book(MarketType::Spot, "ETHUSDT").await;
        assert!(other.is_err());
        exchange.market(Some(market()));
        let book = hub.deep_book(MarketType::Spot, "ETHUSDT").await.unwrap();
        assert_eq!(book.bids.len(), DEEP_LEVELS as usize);
    }
}
