//! The market streams of Binance: what a page shows of a market as it moves
//! (UI-002).
//!
//! It is public data, sent without being asked for each time, so it uses
//! nothing of the request limits (EXC-009), and no key is sent here
//! (EXC-002). No agent decides on it and no order is formed from it: that is
//! read by request, as before.
//!
//! Binance streams from three addresses, and the service has at most one
//! connection to each: Spot, the order book of Futures, and everything else
//! of Futures. One connection carries every pair that any page follows.
//!
//! - **On demand.** A connection is opened when a page first follows
//!   something that it carries, and closed when no page does. In between,
//!   feeds are added and dropped as pages open and close, in few messages:
//!   Binance closes a connection that sends it more than five in a second.
//! - **Opened again.** Binance ends every connection after 24 hours, and a
//!   network breaks. The feeds of a connection that ended are told of as
//!   interrupted, and it is opened again after a pause that doubles while it
//!   keeps failing.
//! - **Never silent.** A connection that says nothing, not even an answer
//!   to a ping, is taken as broken.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use rustls::crypto::aws_lc_rs;
use rustls_platform_verifier::BuilderVerifierExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_tungstenite::{Connector, tungstenite::Message};

use super::{instant, interval_name, number};
use crate::{
    config::BinanceSettings,
    exchange::{
        Candle, ExchangeError, Feed, Funding, Level, MarketTrade, MarketType, News, OrderBook,
        Ticker, Topic,
    },
};

/// How long a connection may take to be opened.
const OPEN_WITHIN: Duration = Duration::from_secs(10);

/// How long a connection that broke off is left alone before it is opened
/// again. The pause doubles while it keeps breaking off, up to
/// [`LONGEST_PAUSE`]: Binance allows 300 attempts in five minutes.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);

/// A connection that lasted this long was well: the next pause is the first
/// one again.
const STEADY: Duration = Duration::from_secs(60);

/// How often Binance is asked for a sign of life, and for how long a
/// connection may give none.
const PING_EVERY: Duration = Duration::from_secs(20);
const SILENT_FOR: Duration = Duration::from_secs(50);

/// The pause between two messages to Binance, which takes five in a second.
const MESSAGE_EVERY: Duration = Duration::from_millis(300);

/// How many streams one message names, and how many one connection carries.
/// Binance allows 1024 on Spot.
const STREAMS_AT_ONCE: usize = 100;
const STREAMS_AT_MOST: usize = 1_000;

/// What Binance is told about streams.
const SUBSCRIBE: &str = "SUBSCRIBE";
const UNSUBSCRIBE: &str = "UNSUBSCRIBE";

/// The three connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Spot,
    /// The order book of Futures.
    FuturesPublic,
    /// Everything else of Futures.
    FuturesMarket,
}

impl Line {
    const ALL: [Self; 3] = [Self::Spot, Self::FuturesPublic, Self::FuturesMarket];

    /// The connection that carries `feed`.
    fn of(feed: &Feed) -> Self {
        match (feed.market, feed.topic) {
            (MarketType::Spot, _) => Self::Spot,
            (MarketType::Futures, Topic::Book) => Self::FuturesPublic,
            (MarketType::Futures, _) => Self::FuturesMarket,
        }
    }

    /// The connection as the log names it.
    fn name(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::FuturesPublic => "futures book",
            Self::FuturesMarket => "futures",
        }
    }
}

/// How Binance names the stream of `feed`. None where it has none: there is
/// no mark price on Spot.
fn stream_name(feed: &Feed) -> Option<String> {
    let pair = feed.pair.to_lowercase();
    let stream = match (feed.market, feed.topic) {
        (_, Topic::Ticker) => "ticker".to_owned(),
        // The twenty nearest prices of each side, once a second on Spot.
        (MarketType::Spot, Topic::Book) => "depth20".to_owned(),
        (MarketType::Futures, Topic::Book) => "depth20@500ms".to_owned(),
        (_, Topic::Trades) => "aggTrade".to_owned(),
        (MarketType::Spot, Topic::Mark) => return None,
        (MarketType::Futures, Topic::Mark) => "markPrice@1s".to_owned(),
        (_, Topic::Candle(interval)) => format!("kline_{}", interval_name(interval)),
    };
    Some(format!("{pair}@{stream}"))
}

/// The addresses of the streams.
#[derive(Debug, Clone)]
pub struct Streams {
    spot: String,
    futures_public: String,
    futures_market: String,
}

/// Why a connection ended.
enum Ended {
    /// No page follows anything that it carries.
    Unwanted,
    /// The service follows nothing any more.
    Over,
    Lost(String),
}

impl Streams {
    pub fn new(settings: &BinanceSettings) -> Self {
        Self {
            spot: settings.spot_stream_url.clone(),
            futures_public: settings.futures_public_stream_url.clone(),
            futures_market: settings.futures_market_stream_url.clone(),
        }
    }

    /// Where `line` leads: streams of any name, each message with the name
    /// of its stream.
    fn address(&self, line: Line) -> String {
        let host = match line {
            Line::Spot => &self.spot,
            Line::FuturesPublic => &self.futures_public,
            Line::FuturesMarket => &self.futures_market,
        };
        format!("{host}/stream")
    }

    /// See [`Exchange::follow`](crate::exchange::Exchange::follow).
    pub async fn follow(
        &self,
        wanted: watch::Receiver<HashSet<Feed>>,
        news: mpsc::Sender<(Feed, News)>,
    ) {
        let keep = |line: Line| self.keep(line, wanted.clone(), news.clone());
        let [spot, public, market] = Line::ALL.map(keep);
        tokio::join!(spot, public, market);
    }

    /// Keeps the connection of `line` open for as long as a feed that it
    /// carries is wanted.
    async fn keep(
        &self,
        line: Line,
        mut wanted: watch::Receiver<HashSet<Feed>>,
        news: mpsc::Sender<(Feed, News)>,
    ) {
        let mut pause = FIRST_PAUSE;
        loop {
            let any = wanted.wait_for(|feeds| feeds.iter().any(|feed| Line::of(feed) == line));
            tokio::select! {
                any = any => if any.is_err() { return },
                () = news.closed() => return,
            }
            let opened = Instant::now();
            let mut carried = HashMap::new();
            let ended = self.carry(line, &mut wanted, &news, &mut carried).await;
            let reason = match ended {
                Ended::Over => return,
                Ended::Unwanted => {
                    pause = FIRST_PAUSE;
                    continue;
                }
                Ended::Lost(reason) => reason,
            };
            if opened.elapsed() > STEADY {
                pause = FIRST_PAUSE;
            }
            // LOG-005.
            tracing::warn!(
                stream = line.name(),
                reason,
                again_in_seconds = pause.as_secs(),
                "a market stream broke off; it is opened again"
            );
            let left: Vec<Feed> = {
                let feeds = wanted.borrow();
                let of_line = feeds.iter().filter(|feed| Line::of(feed) == line);
                of_line.cloned().collect()
            };
            for feed in left {
                if news.send((feed, News::Interrupted)).await.is_err() {
                    return;
                }
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }

    /// Opens the connection of `line` and passes on what it brings, until it
    /// ends. `carried` holds the streams that Binance was asked for, by
    /// their names.
    async fn carry(
        &self,
        line: Line,
        wanted: &mut watch::Receiver<HashSet<Feed>>,
        news: &mpsc::Sender<(Feed, News)>,
        carried: &mut HashMap<String, Feed>,
    ) -> Ended {
        let connector = match connector() {
            Ok(connector) => connector,
            Err(error) => return Ended::Lost(error.to_string()),
        };
        let address = self.address(line);
        let opening =
            tokio_tungstenite::connect_async_tls_with_config(&address, None, true, Some(connector));
        let mut socket = match tokio::time::timeout(OPEN_WITHIN, opening).await {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(error)) => return Ended::Lost(error.to_string()),
            Err(_) => return Ended::Lost("it was not opened in time".to_owned()),
        };
        tracing::info!(stream = line.name(), "a market stream is open");

        let mut to_send = asked(line, &wanted.borrow_and_update(), carried);
        let mut messages = tokio::time::interval(MESSAGE_EVERY);
        messages.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut pings = tokio::time::interval(PING_EVERY);
        let mut heard = Instant::now();
        let mut asked_for = 0_u64;
        // What was subscribed to and has not been confirmed yet, by the
        // number of the message.
        let mut unconfirmed: HashMap<u64, Vec<Feed>> = HashMap::new();
        loop {
            tokio::select! {
                () = news.closed() => return Ended::Over,
                changed = wanted.changed() => {
                    if changed.is_err() {
                        return Ended::Over;
                    }
                    let more = asked(line, &wanted.borrow_and_update(), carried);
                    to_send.extend(more);
                }
                _ = messages.tick(), if !to_send.is_empty() || carried.is_empty() => {
                    let Some((method, streams)) = to_send.pop_front() else {
                        // Everything was dropped, and Binance was told.
                        let _ = socket.close(None).await;
                        return Ended::Unwanted;
                    };
                    asked_for += 1;
                    if method == SUBSCRIBE {
                        let named = streams.iter().filter_map(|name| carried.get(name));
                        unconfirmed.insert(asked_for, named.cloned().collect());
                    }
                    let message = json!({ "method": method, "params": streams, "id": asked_for });
                    if let Err(error) = socket.send(Message::text(message.to_string())).await {
                        return Ended::Lost(error.to_string());
                    }
                }
                _ = pings.tick() => {
                    if heard.elapsed() > SILENT_FOR {
                        return Ended::Lost("it went silent".to_owned());
                    }
                    if let Err(error) = socket.send(Message::Ping(Default::default())).await {
                        return Ended::Lost(error.to_string());
                    }
                }
                message = socket.next() => {
                    let text = match message {
                        // A ping of Binance is answered by the library.
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                            heard = Instant::now();
                            continue;
                        }
                        Some(Ok(Message::Text(text))) => text,
                        Some(Ok(Message::Close(_))) | None => {
                            return Ended::Lost("the exchange closed it".to_owned());
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(error)) => return Ended::Lost(error.to_string()),
                    };
                    heard = Instant::now();
                    let brought = match told(&text, carried) {
                        Told::Nothing => continue,
                        Told::Confirmed(number) => {
                            let open = unconfirmed.remove(&number).unwrap_or_default();
                            open.into_iter().map(|feed| (feed, News::Open)).collect()
                        }
                        Told::News(feed, Ok(brought)) => vec![(feed, brought)],
                        Told::News(_, Err(error)) => {
                            tracing::warn!(
                                stream = line.name(),
                                %error,
                                "a market stream is not as documented"
                            );
                            continue;
                        }
                    };
                    for (feed, brought) in brought {
                        if news.send((feed, brought)).await.is_err() {
                            return Ended::Over;
                        }
                    }
                }
            }
        }
    }
}

/// How the streams are encrypted: as every request of the service is
/// (SEC-001), against the certificates that this host trusts.
fn connector() -> Result<Connector, rustls::Error> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth();
    Ok(Connector::Rustls(Arc::new(config)))
}

/// What Binance has to be told so that the connection of `line` carries what
/// is in `wanted`, and nothing else. `carried` is what it was asked for so
/// far, and is then what it will carry.
fn asked(
    line: Line,
    wanted: &HashSet<Feed>,
    carried: &mut HashMap<String, Feed>,
) -> VecDeque<(&'static str, Vec<String>)> {
    let named: HashMap<String, &Feed> = wanted
        .iter()
        .filter(|feed| Line::of(feed) == line)
        .filter_map(|feed| Some((stream_name(feed)?, feed)))
        .collect();
    let mut dropped: Vec<String> = carried
        .keys()
        .filter(|name| !named.contains_key(*name))
        .cloned()
        .collect();
    for name in &dropped {
        carried.remove(name);
    }
    let mut added: Vec<String> = named
        .keys()
        .filter(|name| !carried.contains_key(*name))
        .cloned()
        .collect();
    dropped.sort();
    added.sort();
    let room = STREAMS_AT_MOST.saturating_sub(carried.len());
    if added.len() > room {
        tracing::warn!(
            stream = line.name(),
            left_out = added.len() - room,
            "a market stream carries no more: what is left out is not live on a page"
        );
        added.truncate(room);
    }
    for name in &added {
        carried.insert(name.clone(), named[name].clone());
    }
    let messages = |method: &'static str, names: Vec<String>| {
        let chunks = names.chunks(STREAMS_AT_ONCE).map(<[String]>::to_vec);
        chunks.map(|names| (method, names)).collect::<Vec<_>>()
    };
    let mut to_send: VecDeque<_> = messages(UNSUBSCRIBE, dropped).into();
    to_send.extend(messages(SUBSCRIBE, added));
    to_send
}

/// What a message of Binance tells.
enum Told {
    /// The message of the service with this number was carried out.
    Confirmed(u64),
    News(Feed, Result<News, ExchangeError>),
    /// What is of a stream that was dropped since, and what is refused.
    Nothing,
}

/// What the message `text` tells.
fn told(text: &str, carried: &HashMap<String, Feed>) -> Told {
    let Ok(message) = serde_json::from_str::<Envelope>(text) else {
        return Told::Nothing;
    };
    if let Some(error) = &message.error {
        tracing::warn!(%error, "the exchange refused a market stream");
        return Told::Nothing;
    }
    match (message.stream, message.id) {
        (Some(stream), _) => match carried.get(&stream) {
            Some(feed) => Told::News(feed.clone(), news_of(feed, message.data)),
            None => Told::Nothing,
        },
        (None, Some(number)) => Told::Confirmed(number),
        (None, None) => Told::Nothing,
    }
}

/// A message of a stream: its name, and what it tells. Or the answer to a
/// message of the service, with the number of that, and an error if there is
/// one.
#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    stream: Option<String>,
    #[serde(default)]
    data: Value,
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    error: Option<Value>,
}

/// The 24 hours of a pair as a stream writes them.
#[derive(Deserialize)]
struct StreamedTicker {
    c: String,
    p: String,
    #[serde(rename = "P")]
    percent: String,
    h: String,
    l: String,
    v: String,
    q: String,
}

/// The order book of a pair. Spot and Futures name its sides differently.
#[derive(Deserialize)]
pub struct Depth {
    #[serde(alias = "b")]
    bids: Vec<(String, String)>,
    #[serde(alias = "a")]
    asks: Vec<(String, String)>,
}

impl Depth {
    pub fn book(self) -> Result<OrderBook, ExchangeError> {
        let level = |(price, quantity): (String, String)| -> Result<Level, ExchangeError> {
            Ok(Level {
                price: number(&price)?,
                quantity: number(&quantity)?,
            })
        };
        let side = |levels: Vec<(String, String)>| -> Result<Vec<Level>, ExchangeError> {
            levels.into_iter().map(level).collect()
        };
        Ok(OrderBook {
            bids: side(self.bids)?,
            asks: side(self.asks)?,
        })
    }
}

/// Trades of one order at one price, which Binance tells of as one. A
/// request and a stream write them alike.
#[derive(Deserialize)]
pub struct Traded {
    a: i64,
    p: String,
    q: String,
    #[serde(rename = "T")]
    at: i64,
    /// Whether the buyer's order rested in the book: it was a seller who
    /// took it.
    m: bool,
}

impl Traded {
    pub fn trade(&self) -> Result<MarketTrade, ExchangeError> {
        Ok(MarketTrade {
            id: self.a,
            price: number(&self.p)?,
            quantity: number(&self.q)?,
            bought: !self.m,
            at: instant(self.at)?,
        })
    }
}

#[derive(Deserialize)]
struct Marked {
    p: String,
    r: String,
    #[serde(rename = "T")]
    next_at: i64,
}

#[derive(Deserialize)]
struct Forming {
    k: Kline,
}

#[derive(Deserialize)]
struct Kline {
    t: i64,
    o: String,
    h: String,
    l: String,
    c: String,
    v: String,
    /// Whether the candle has closed.
    x: bool,
}

/// What a message of the stream of `feed` tells.
fn news_of(feed: &Feed, data: Value) -> Result<News, ExchangeError> {
    let unread = |error: serde_json::Error| ExchangeError::InvalidResponse(error.to_string());
    Ok(match feed.topic {
        Topic::Ticker => {
            let ticker: StreamedTicker = serde_json::from_value(data).map_err(unread)?;
            News::Ticker(Ticker {
                last: number(&ticker.c)?,
                change: number(&ticker.p)?,
                change_percent: number(&ticker.percent)?,
                high: number(&ticker.h)?,
                low: number(&ticker.l)?,
                volume: number(&ticker.v)?,
                quote_volume: number(&ticker.q)?,
            })
        }
        Topic::Book => {
            let depth: Depth = serde_json::from_value(data).map_err(unread)?;
            News::Book(depth.book()?)
        }
        Topic::Trades => {
            let traded: Traded = serde_json::from_value(data).map_err(unread)?;
            News::Trade(traded.trade()?)
        }
        Topic::Mark => {
            let marked: Marked = serde_json::from_value(data).map_err(unread)?;
            News::Mark(Funding {
                mark_price: number(&marked.p)?,
                rate: number(&marked.r)?,
                next_at: instant(marked.next_at)?,
            })
        }
        Topic::Candle(_) => {
            let Forming { k } = serde_json::from_value(data).map_err(unread)?;
            let candle = Candle {
                open_time: instant(k.t)?,
                open: number(&k.o)?,
                high: number(&k.h)?,
                low: number(&k.l)?,
                close: number(&k.c)?,
                volume: number(&k.v)?,
            };
            News::Candle(candle, k.x)
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::net::TcpListener;

    use super::*;
    use crate::testutil;

    fn feed(market: MarketType, pair: &str, topic: Topic) -> Feed {
        Feed {
            market,
            pair: pair.to_owned(),
            topic,
        }
    }

    const M15: Topic = Topic::Candle(crate::exchange::Interval::M15);

    /// Every stream that the service asks for, by the name that Binance
    /// documents, and the connection that carries it.
    #[test]
    fn a_feed_is_a_stream_of_one_connection() {
        let named = |market, topic| {
            let feed = feed(market, "BTCUSDT", topic);
            (Line::of(&feed), stream_name(&feed))
        };
        let on = |line, name: &str| (line, Some(name.to_owned()));
        use MarketType::{Futures, Spot};
        for (market, topic, expected) in [
            (Spot, Topic::Ticker, on(Line::Spot, "btcusdt@ticker")),
            (Spot, Topic::Book, on(Line::Spot, "btcusdt@depth20")),
            (Spot, Topic::Trades, on(Line::Spot, "btcusdt@aggTrade")),
            (Spot, M15, on(Line::Spot, "btcusdt@kline_15m")),
            (Spot, Topic::Mark, (Line::Spot, None)),
            (
                Futures,
                Topic::Ticker,
                on(Line::FuturesMarket, "btcusdt@ticker"),
            ),
            (
                Futures,
                Topic::Book,
                on(Line::FuturesPublic, "btcusdt@depth20@500ms"),
            ),
            (
                Futures,
                Topic::Trades,
                on(Line::FuturesMarket, "btcusdt@aggTrade"),
            ),
            (
                Futures,
                Topic::Mark,
                on(Line::FuturesMarket, "btcusdt@markPrice@1s"),
            ),
            (Futures, M15, on(Line::FuturesMarket, "btcusdt@kline_15m")),
        ] {
            assert_eq!(named(market, topic), expected, "{market} {topic:?}");
        }
        let addresses = Line::ALL.map(|line| {
            let streams = Streams::new(&testutil::settings().exchange.binance);
            streams.address(line)
        });
        assert_eq!(
            addresses,
            [
                "wss://stream.binance.com:9443/stream",
                "wss://fstream.binance.com/public/stream",
                "wss://fstream.binance.com/market/stream",
            ]
        );
    }

    /// Binance is told what changed, and nothing twice.
    #[test]
    fn a_connection_is_told_what_changed() {
        let ticker = feed(MarketType::Spot, "BTCUSDT", Topic::Ticker);
        let book = feed(MarketType::Spot, "BTCUSDT", Topic::Book);
        let other = feed(MarketType::Spot, "ETHUSDT", Topic::Ticker);
        let elsewhere = feed(MarketType::Futures, "BTCUSDT", Topic::Ticker);
        let mut carried = HashMap::new();
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();

        let first = HashSet::from([ticker.clone(), book, elsewhere]);
        let sent = asked(Line::Spot, &first, &mut carried);
        let both: Vec<String> = names(&["btcusdt@depth20", "btcusdt@ticker"]);
        assert_eq!(sent, [("SUBSCRIBE", both)]);
        assert!(asked(Line::Spot, &first, &mut carried).is_empty());

        let next = HashSet::from([ticker, other]);
        let sent = asked(Line::Spot, &next, &mut carried);
        let expected: [(&str, Vec<String>); 2] = [
            ("UNSUBSCRIBE", names(&["btcusdt@depth20"])),
            ("SUBSCRIBE", names(&["ethusdt@ticker"])),
        ];
        assert_eq!(sent, expected);

        // Many in few messages, and no more than a connection carries.
        let many: HashSet<Feed> = (0..STREAMS_AT_MOST + 50)
            .map(|index| feed(MarketType::Spot, &format!("P{index}"), Topic::Ticker))
            .collect();
        let sent = asked(Line::Spot, &many, &mut HashMap::new());
        assert_eq!(sent.len(), STREAMS_AT_MOST / STREAMS_AT_ONCE);
        let streams: usize = sent.iter().map(|(_, names)| names.len()).sum();
        assert_eq!(streams, STREAMS_AT_MOST);
    }

    fn decimal(text: &str) -> sea_orm::prelude::Decimal {
        text.parse().unwrap()
    }

    /// The messages below are Binance's own, as it sent them.
    #[test]
    fn reads_what_each_stream_tells() {
        let read = |feed: &Feed, data: Value| {
            let name = stream_name(feed).unwrap();
            let carried = HashMap::from([(name.clone(), feed.clone())]);
            let text = json!({ "stream": name, "data": data }).to_string();
            let Told::News(of, news) = told(&text, &carried) else {
                panic!("{text}");
            };
            assert_eq!(&of, feed);
            news
        };
        use MarketType::{Futures, Spot};

        let ticker = json!({
            "e": "24hrTicker", "E": 1_798_139_873_017_i64, "s": "BTCUSDT", "p": "1420.00000000",
            "P": "3.019", "w": "48412.19184028", "x": "47029.99000000", "c": "48450.00000000",
            "Q": "0.00059000", "b": "48450.00000000", "B": "10.92892000", "a": "48450.01000000",
            "A": "0.00044000", "o": "47030.00000000", "h": "49964.84000000",
            "l": "46833.90000000", "v": "27916.61973000", "q": "1351504749.90083450",
            "O": 1_798_053_473_010_i64, "C": 1_798_139_873_010_i64, "n": 4_610_000,
        });
        let expected = News::Ticker(Ticker {
            last: decimal("48450.00000000"),
            change: decimal("1420.00000000"),
            change_percent: decimal("3.019"),
            high: decimal("49964.84000000"),
            low: decimal("46833.90000000"),
            volume: decimal("27916.61973000"),
            quote_volume: decimal("1351504749.90083450"),
        });
        for market in MarketType::ALL {
            let news = read(&feed(market, "BTCUSDT", Topic::Ticker), ticker.clone());
            assert_eq!(news.unwrap(), expected);
        }

        // The sides of a book have other names on Futures.
        let expected = News::Book(OrderBook {
            bids: vec![Level {
                price: decimal("48423.00"),
                quantity: decimal("5.956"),
            }],
            asks: vec![Level {
                price: decimal("48423.10"),
                quantity: decimal("0.5"),
            }],
        });
        let spot = json!({
            "lastUpdateId": 106_006_259_528_i64,
            "bids": [["48423.00", "5.956"]], "asks": [["48423.10", "0.5"]],
        });
        let futures = json!({
            "e": "depthUpdate", "E": 1_798_139_872_789_i64, "s": "BTCUSDT", "U": 1, "u": 2,
            "b": [["48423.00", "5.956"]], "a": [["48423.10", "0.5"]],
        });
        for (market, data) in [(Spot, spot), (Futures, futures)] {
            let news = read(&feed(market, "BTCUSDT", Topic::Book), data);
            assert_eq!(news.unwrap(), expected);
        }

        // `m` says that the buyer's order rested, so a seller took it.
        let trade = |maker: bool| {
            json!({
                "e": "aggTrade", "E": 1_798_139_872_799_i64, "a": 3_651_060_270_i64,
                "s": "BTCUSDT", "p": "48423.10", "q": "0.003", "nq": "0.003",
                "f": 8_582_006_077_i64, "l": 8_582_006_077_i64, "T": 1_798_139_872_649_i64,
                "m": maker,
            })
        };
        for (maker, bought) in [(false, true), (true, false)] {
            let news = read(&feed(Futures, "BTCUSDT", Topic::Trades), trade(maker));
            let expected = News::Trade(MarketTrade {
                id: 3_651_060_270,
                price: decimal("48423.10"),
                quantity: decimal("0.003"),
                bought,
                at: instant(1_798_139_872_649).unwrap(),
            });
            assert_eq!(news.unwrap(), expected);
        }

        let mark = json!({
            "e": "markPriceUpdate", "E": 1_798_139_873_000_i64, "s": "BTCUSDT",
            "p": "48424.94458696", "P": "48548.19684982", "i": "48442.13847826",
            "r": "0.00010000", "T": 1_798_156_800_000_i64,
        });
        let news = read(&feed(Futures, "BTCUSDT", Topic::Mark), mark);
        let expected = News::Mark(Funding {
            mark_price: decimal("48424.94458696"),
            rate: decimal("0.00010000"),
            next_at: instant(1_798_156_800_000).unwrap(),
        });
        assert_eq!(news.unwrap(), expected);

        let candle = json!({
            "e": "kline", "E": 1_798_139_872_931_i64, "s": "BTCUSDT",
            "k": {
                "t": 1_798_139_700_000_i64, "T": 1_798_140_599_999_i64, "s": "BTCUSDT",
                "i": "15m", "o": "48400.40", "c": "48423.10", "h": "48434.40", "l": "48362.00",
                "v": "373.310", "n": 12159, "x": false, "q": "18067204.99930",
            },
        });
        let news = read(&feed(Futures, "BTCUSDT", M15), candle);
        let expected = Candle {
            open_time: instant(1_798_139_700_000).unwrap(),
            open: decimal("48400.40"),
            high: decimal("48434.40"),
            low: decimal("48362.00"),
            close: decimal("48423.10"),
            volume: decimal("373.310"),
        };
        assert_eq!(news.unwrap(), News::Candle(expected, false));

        // What is not as documented is an error, and what is of no stream
        // is nothing.
        let odd = read(&feed(Spot, "BTCUSDT", Topic::Ticker), json!({ "c": 1 }));
        assert!(matches!(odd, Err(ExchangeError::InvalidResponse(_))));
        let confirmed = told(r#"{"result": null, "id": 7}"#, &HashMap::new());
        assert!(matches!(confirmed, Told::Confirmed(7)));
        for text in [
            r#"{"error": {"code": 2, "msg": "Invalid request"}, "id": 1}"#,
            r#"{"stream": "ethusdt@ticker", "data": {}}"#,
            "not a message",
        ] {
            let told = told(text, &HashMap::new());
            assert!(matches!(told, Told::Nothing), "{text}");
        }
    }

    /// Binance as far as its streams go. It notes the address of each
    /// connection and what it is told there, answers a subscription to a
    /// ticker with a price that counts up, and closes a connection when
    /// `close` changes.
    async fn exchange(close: watch::Receiver<u32>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("ws://{}", listener.local_addr().unwrap());
        let noted = Arc::new(Mutex::new(Vec::new()));
        let notes = noted.clone();
        let priced = Arc::new(Mutex::new(0));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (notes, priced, mut close) = (notes.clone(), priced.clone(), close.clone());
                tokio::spawn(async move {
                    close.mark_unchanged();
                    let opened = notes.clone();
                    #[allow(clippy::result_large_err)]
                    let callback = move |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                                         response| {
                        opened.lock().unwrap().push(format!("open {}", request.uri()));
                        Ok(response)
                    };
                    let accepted = tokio_tungstenite::accept_hdr_async(stream, callback);
                    let mut socket = accepted.await.unwrap();
                    loop {
                        let message = tokio::select! {
                            _ = close.changed() => return,
                            message = socket.next() => message,
                        };
                        let text = match message {
                            Some(Ok(Message::Text(text))) => text,
                            Some(Ok(Message::Close(_))) | None => {
                                notes.lock().unwrap().push("closed".to_owned());
                                return;
                            }
                            _ => continue,
                        };
                        let told: Value = serde_json::from_str(&text).unwrap();
                        let method = told["method"].as_str().unwrap().to_owned();
                        let streams: Vec<String> =
                            serde_json::from_value(told["params"].clone()).unwrap();
                        let note = format!("{method} {}", streams.join(" "));
                        notes.lock().unwrap().push(note);
                        let answer = json!({ "result": null, "id": told["id"] });
                        let _ = socket.send(Message::text(answer.to_string())).await;
                        if method != "SUBSCRIBE" {
                            continue;
                        }
                        for stream in streams.iter().filter(|name| name.ends_with("@ticker")) {
                            let price = {
                                let mut priced = priced.lock().unwrap();
                                *priced += 1;
                                priced.to_string()
                            };
                            let ticker = json!({ "stream": stream, "data": {
                                "c": price, "p": "1", "P": "1", "h": "1", "l": "1", "v": "1", "q": "1",
                            }});
                            let _ = socket.send(Message::text(ticker.to_string())).await;
                        }
                    }
                });
            }
        });
        (address, noted)
    }

    /// What a ticker brings next: that it is open, a price, or that it
    /// broke off.
    async fn next(news: &mut mpsc::Receiver<(Feed, News)>) -> String {
        let waited = tokio::time::timeout(Duration::from_secs(10), news.recv());
        match waited.await.expect("news in time").expect("still open").1 {
            News::Open => "open".to_owned(),
            News::Ticker(ticker) => ticker.last.to_string(),
            News::Interrupted => "interrupted".to_owned(),
            other => panic!("{other:?}"),
        }
    }

    /// UI-002: a connection is opened when something is followed, carries
    /// what is followed, is opened again when it breaks off, and is closed
    /// when nothing is followed any more.
    #[tokio::test]
    async fn follows_what_is_wanted_and_opens_a_broken_stream_again() {
        let (close, closing) = watch::channel(0);
        let (address, noted) = exchange(closing).await;
        let streams = Streams {
            spot: address.clone(),
            futures_public: format!("{address}/public"),
            futures_market: format!("{address}/market"),
        };
        let (wanted, wants) = watch::channel(HashSet::new());
        let (sender, mut news) = mpsc::channel(16);
        let following = tokio::spawn(async move { streams.follow(wants, sender).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(noted.lock().unwrap().is_empty(), "nothing is wanted yet");

        let ticker = feed(MarketType::Futures, "BTCUSDT", Topic::Ticker);
        wanted.send_replace(HashSet::from([ticker]));
        assert_eq!(next(&mut news).await, "open");
        assert_eq!(next(&mut news).await, "1");
        let opened = ["open /market/stream", "SUBSCRIBE btcusdt@ticker"];
        assert_eq!(*noted.lock().unwrap(), opened);

        // It breaks off: the page is told, and the stream is opened again.
        noted.lock().unwrap().clear();
        close.send_replace(1);
        assert_eq!(next(&mut news).await, "interrupted");
        assert_eq!(next(&mut news).await, "open");
        assert_eq!(next(&mut news).await, "2");
        assert_eq!(*noted.lock().unwrap(), opened);

        // Nobody follows it any more.
        noted.lock().unwrap().clear();
        wanted.send_replace(HashSet::new());
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if noted.lock().unwrap().len() == 2 {
                break;
            }
        }
        assert_eq!(
            *noted.lock().unwrap(),
            ["UNSUBSCRIBE btcusdt@ticker", "closed"]
        );

        // The service stops following.
        drop(news);
        let ended = tokio::time::timeout(Duration::from_secs(5), following);
        ended.await.expect("it ends").unwrap();
    }
}
