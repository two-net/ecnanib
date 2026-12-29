//! The exchange contract (ARC-004).
//!
//! Agent logic depends on [`Exchange`] and nothing else. Everything specific
//! to Binance stays in [`binance`]. The trait has two halves:
//!
//! - **Public market data**, read with no credential (EXC-002): candles,
//!   prices, funding, and the [`Listing`] of a pair with its trading rules
//!   (EXC-003). What a page shows of a market as it moves is streamed
//!   ([`Exchange::follow`]): no agent decides on it, and no order is formed
//!   from it.
//! - **Account data and orders**, each call with the keys of the user who
//!   owns the agent, and with no other (EXC-002): orders with a client
//!   identifier of the service's own (EXC-005), what became of them, their
//!   fills with their fees (EXC-010), and what the account holds (EXC-007).
//!
//! The contract has no method that withdraws or transfers funds, and none is
//! added to it (RSK-009). A key that could withdraw is not accepted either
//! (KEY-007). It reads the position mode of a Futures account and has no
//! method that changes it (EXC-006).

use std::{collections::HashSet, fmt};

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{DeriveActiveEnum, EnumIter, prelude::Decimal};
use tokio::sync::{mpsc, watch};

use crate::{
    config::Secret,
    db::entity::order::{Kind, Side, State},
};

pub mod binance;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
pub enum MarketType {
    Spot,
    Futures,
}

impl MarketType {
    pub const ALL: [Self; 2] = [Self::Spot, Self::Futures];

    /// The market as the database and a form write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Futures => "futures",
        }
    }

    /// The market that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|market| market.slug() == slug)
    }
}

/// The market as a person reads it.
impl fmt::Display for MarketType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Spot => "Spot",
            Self::Futures => "Futures",
        })
    }
}

/// A user's API key for the exchange, and its secret (KEY-001). The adapter
/// holds neither: each call gets the keys it needs (KEY-005).
#[derive(Debug)]
pub struct ApiKeys {
    pub key: Secret,
    pub secret: Secret,
}

/// What the exchange allows a key to do (KEY-007), and whether the key works
/// from listed addresses only (KEY-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPermissions {
    pub spot_trading: bool,
    pub futures_trading: bool,
    pub withdrawals: bool,
    pub ip_restricted: bool,
}

impl KeyPermissions {
    /// Whether the key may trade on `market`.
    pub fn trades(self, market: MarketType) -> bool {
        match market {
            MarketType::Spot => self.spot_trading,
            MarketType::Futures => self.futures_trading,
        }
    }
}

/// The length of a candle: an agent's timeframe, or the context timeframe
/// above it (Table 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Interval {
    /// The candles that a resting Paper order is checked against (EXC-011).
    M1,
    M15,
    H1,
    H4,
    D1,
    W1,
}

/// One candle of a pair. Every number is exact, as the exchange writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candle {
    pub open_time: DateTime<Utc>,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    /// In the pair's base asset.
    pub volume: Decimal,
}

/// What a perpetual Futures contract adds to a price (DEC-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Funding {
    /// The price that margin and liquidation are computed from.
    pub mark_price: Decimal,
    /// The rate of the next funding, as a fraction: 0.0001 is 0.01%.
    pub rate: Decimal,
    pub next_at: DateTime<Utc>,
}

/// The exchange's trading rules for one pair on one market (EXC-003). Every
/// order is formed to them, and the Risk Guard checks a plan against them
/// (RSK-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradingRules {
    /// A price is a multiple of this.
    pub price_step: Decimal,
    /// A quantity is a multiple of this.
    pub quantity_step: Decimal,
    /// The least that an order is worth: its quantity times its price, in
    /// the quote asset.
    pub min_order_value: Decimal,
}

/// The last 24 hours of a pair, as the exchange counts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticker {
    pub last: Decimal,
    /// What the price changed by, and that in percent: 2 is 2%.
    pub change: Decimal,
    pub change_percent: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    /// In the base asset.
    pub volume: Decimal,
    /// In the quote asset.
    pub quote_volume: Decimal,
}

/// What rests in the order book at one price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub price: Decimal,
    pub quantity: Decimal,
}

/// The orders nearest to the price of a pair. The nearest is the first, on
/// both sides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrderBook {
    pub bids: Vec<Level>,
    pub asks: Vec<Level>,
}

/// A trade that somebody made on the exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketTrade {
    /// The exchange's number of it. A later trade of the pair has a higher
    /// one.
    pub id: i64,
    pub price: Decimal,
    pub quantity: Decimal,
    /// Whether it was a buyer who took what rested in the book.
    pub bought: bool,
    pub at: DateTime<Utc>,
}

/// What a page follows of a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    Ticker,
    Book,
    Trades,
    /// The mark price and the funding. Futures only.
    Mark,
    /// The candle of this length that is forming.
    Candle(Interval),
}

/// One stream of market data.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Feed {
    pub market: MarketType,
    pub pair: String,
    pub topic: Topic,
}

/// What a stream brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    Ticker(Ticker),
    Book(OrderBook),
    Trade(MarketTrade),
    Mark(Funding),
    /// The candle as it is now, and whether it has closed.
    Candle(Candle, bool),
    /// The stream is open: from here on it brings what happens. It says so
    /// also of a pair that nobody trades at the moment.
    Open,
    /// The stream broke off. What it brought last may be out of date, until
    /// it is open again.
    Interrupted,
}

impl Interval {
    pub const ALL: [Self; 6] = [Self::M1, Self::M15, Self::H1, Self::H4, Self::D1, Self::W1];

    /// Those that a chart is drawn in: the timeframes of the agents.
    pub const CHARTED: [Self; 4] = [Self::M15, Self::H1, Self::H4, Self::D1];

    /// The candle length that `text` writes, as it is displayed.
    pub fn named(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|interval| interval.to_string() == text)
    }

    pub const fn seconds(self) -> i64 {
        match self {
            Self::M1 => 60,
            Self::M15 => 15 * 60,
            Self::H1 => 60 * 60,
            Self::H4 => 4 * 60 * 60,
            Self::D1 => 24 * 60 * 60,
            Self::W1 => 7 * 24 * 60 * 60,
        }
    }

    pub fn length(self) -> TimeDelta {
        TimeDelta::seconds(self.seconds())
    }
}

/// As the interface writes a timeframe.
impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::M1 => "1m",
            Self::M15 => "15m",
            Self::H1 => "1H",
            Self::H4 => "4H",
            Self::D1 => "1D",
            Self::W1 => "1W",
        })
    }
}

/// A pair that a market trades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    /// As the exchange writes it, such as `BTCUSDT`.
    pub name: String,
    /// The asset that it is priced and paid in, such as `USDT`.
    pub quote_asset: String,
}

/// What the exchange lists of a pair on a market (EXC-001, EXC-003).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// The asset that is bought and sold, such as `BTC`.
    pub base_asset: String,
    /// The asset that it is priced and paid in, such as `USDT`.
    pub quote_asset: String,
    /// Whether the exchange trades the pair now. It does not during a
    /// maintenance of the pair, and once it is delisted (EXC-012).
    pub trading: bool,
    pub rules: TradingRules,
}

/// An entry or a close, to be sent to the exchange (EXC-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOrder {
    pub market: MarketType,
    pub pair: String,
    /// The service's own identifier of the order, unique (EXC-005).
    pub client_order_id: String,
    pub side: Side,
    /// Market or limit. A stop-loss and a take-profit are a [`Protection`].
    pub kind: Kind,
    pub quantity: Decimal,
    /// The limit price. A limit order rests until it is filled or cancelled.
    pub price: Option<Decimal>,
    /// On Futures, an exit that can only reduce the position (EXC-004).
    pub reduce_only: bool,
}

/// One of the two protective orders of a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leg {
    pub client_order_id: String,
    /// The price at which the order triggers. It is then filled at the
    /// market.
    pub trigger: Decimal,
}

/// The protective orders of a position, to rest on the exchange (RSK-004,
/// REL-002): its stop-loss, its take-profit or both. They close the position
/// and can only reduce it (EXC-004).
///
/// On Spot what a position sells is locked by its protective orders, so the
/// two are placed together, as one cancels the other, and a pair that rests
/// is cancelled before another is placed. On Futures each rests by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protection {
    pub market: MarketType,
    pub pair: String,
    /// The side that closes the position.
    pub side: Side,
    pub quantity: Decimal,
    pub stop_loss: Option<Leg>,
    pub take_profit: Option<Leg>,
}

/// What came of each order of a [`Protection`]. None for one that was not
/// asked for.
#[derive(Debug, Clone)]
pub struct Protected {
    pub stop_loss: Option<Result<OrderState, ExchangeError>>,
    pub take_profit: Option<Result<OrderState, ExchangeError>>,
}

/// Which order of the service is meant: where it trades, what kind it is and
/// the identifier that the service gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderRef {
    pub market: MarketType,
    pub pair: String,
    pub kind: Kind,
    pub client_order_id: String,
    /// The exchange's identifier, where the service knows it.
    pub exchange_order_id: Option<String>,
}

/// An order as the exchange holds it (EXC-007).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderState {
    pub exchange_order_id: String,
    /// Never pending: the exchange has the order.
    pub state: State,
    pub filled_quantity: Decimal,
    /// The average price of what is filled. None while nothing is.
    pub average_price: Option<Decimal>,
}

/// One execution of an order, with what it cost (EXC-010).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    /// The exchange's identifier of the execution.
    pub exchange_trade_id: String,
    pub price: Decimal,
    pub quantity: Decimal,
    pub fee: Decimal,
    /// The asset that the fee was charged in.
    pub fee_asset: String,
    pub at: DateTime<Utc>,
}

/// What an account holds of a pair (EXC-007).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holding {
    /// On Futures the position: above zero long, below zero short, zero
    /// none. On Spot what the account has of the base asset, free or locked
    /// in orders.
    pub quantity: Decimal,
    /// What the exchange holds as the margin of a Futures position.
    pub margin: Option<Decimal>,
    /// Where the exchange would liquidate a Futures position.
    pub liquidation_price: Option<Decimal>,
}

/// One funding of a perpetual contract, as the exchange published it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundingEvent {
    pub at: DateTime<Utc>,
    /// As a fraction: 0.0001 is 0.01%. Above zero, a long position pays it
    /// and a short one receives it.
    pub rate: Decimal,
    /// The price that the funding was computed on.
    pub mark_price: Decimal,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ExchangeError {
    #[error("exchange rejected the credential")]
    Auth,
    #[error("exchange request limit reached")]
    RateLimited,
    /// The exchange has banned the service's address for ignoring its
    /// limits. Nothing is sent until the ban has ended (EXC-009).
    #[error("exchange has banned this address for now")]
    Banned,
    #[error("exchange call timed out")]
    Timeout,
    #[error("exchange unavailable: {0}")]
    Unavailable(String),
    #[error("unexpected exchange response: {0}")]
    InvalidResponse(String),
    /// The exchange took the request and declined it. Nothing was placed or
    /// changed. The reason is in the service's own words.
    #[error("exchange refused: {0}")]
    Refused(String),
}

impl ExchangeError {
    /// Whether the request may have been carried out all the same: its
    /// answer was lost, or was none that tells. What became of an order is
    /// then asked by its client identifier, and it is not sent again before
    /// the exchange has said that it does not know it (EXC-005).
    pub fn outcome_unknown(&self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Unavailable(_) | Self::InvalidResponse(_)
        )
    }
}

/// How the service stands with the request limit of the host of a market
/// (EXC-009), as it has counted it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestStanding {
    /// The weight that the exchange allows in a minute.
    pub limit: u32,
    /// The weight that is used of the current minute.
    pub used: u32,
    /// Until when nothing is sent, after a breach of the limit. None unless
    /// that is so now.
    pub paused_until: Option<DateTime<Utc>>,
    /// Until when the exchange has the address banned. None unless that is
    /// so now.
    pub banned_until: Option<DateTime<Utc>>,
}

/// What the service asks of the exchange. Nothing here moves funds out of
/// an account or between accounts (RSK-009).
#[async_trait]
pub trait Exchange: Send + Sync {
    /// The exchange's clock. Public market data: no credential (EXC-002).
    async fn server_time(&self, market: MarketType) -> Result<DateTime<Utc>, ExchangeError>;

    /// The last `count` candles of `pair` that had closed by `until`, oldest
    /// first. Fewer if the pair has not traded that long. A candle that is
    /// still open at `until` is not among them. Public market data.
    async fn candles(
        &self,
        market: MarketType,
        pair: &str,
        interval: Interval,
        count: u32,
        until: DateTime<Utc>,
    ) -> Result<Vec<Candle>, ExchangeError>;

    /// The latest price of `pair`. Public market data.
    async fn price(&self, market: MarketType, pair: &str) -> Result<Decimal, ExchangeError>;

    /// The mark price and the funding of `pair` on Futures. Public market
    /// data.
    async fn funding(&self, pair: &str) -> Result<Funding, ExchangeError>;

    /// What the exchange lists of `pair` on `market`, with its trading rules
    /// (EXC-003). None if it lists no such pair, or on Futures no perpetual
    /// contract of that name (EXC-001). Public market data.
    async fn listing(
        &self,
        market: MarketType,
        pair: &str,
    ) -> Result<Option<Listing>, ExchangeError>;

    /// The fundings of `pair` from `from` up to `until`, oldest first.
    /// Public market data.
    async fn funding_history(
        &self,
        pair: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<Vec<FundingEvent>, ExchangeError>;

    /// The last 24 hours of `pair`. Public market data.
    async fn ticker(&self, market: MarketType, pair: &str) -> Result<Ticker, ExchangeError>;

    /// The `levels` prices nearest to that of `pair` on each side of its
    /// order book. Public market data.
    async fn book(
        &self,
        market: MarketType,
        pair: &str,
        levels: u32,
    ) -> Result<OrderBook, ExchangeError>;

    /// The last `count` trades of `pair`, oldest first. Public market data.
    async fn trades(
        &self,
        market: MarketType,
        pair: &str,
        count: u32,
    ) -> Result<Vec<MarketTrade>, ExchangeError>;

    /// Every pair that `market` trades now, in the order of the alphabet.
    /// Public market data.
    async fn pairs(&self, market: MarketType) -> Result<Vec<Pair>, ExchangeError>;

    /// Follows the feeds that `wanted` names, for as long as it is polled,
    /// and sends what they bring to `news`. `wanted` changes as pages are
    /// opened and closed. A stream that breaks off is opened again. It ends
    /// when nobody holds the other end of either channel. Public market
    /// data.
    async fn follow(
        &self,
        wanted: watch::Receiver<HashSet<Feed>>,
        news: mpsc::Sender<(Feed, News)>,
    );

    /// Whether `market` is open. False while the exchange says that it is
    /// under maintenance, and an error while it cannot be asked (EXC-012).
    /// Public.
    async fn open(&self, market: MarketType) -> Result<bool, ExchangeError>;

    /// How the service stands with the request limit of the host of
    /// `market` at `now` (EXC-009). It is what was counted so far: nothing
    /// is sent to the exchange, and nothing is counted by asking.
    fn request_standing(&self, market: MarketType, now: DateTime<Utc>) -> RequestStanding;

    /// What `keys` are allowed to do, on both markets. The request is
    /// authenticated and changes nothing (KEY-006).
    async fn key_permissions(&self, keys: &ApiKeys) -> Result<KeyPermissions, ExchangeError>;

    /// Whether the Futures account of `keys` is in one-way position mode
    /// (EXC-006). The service reads the mode and never changes it.
    async fn one_way_mode(&self, keys: &ApiKeys) -> Result<bool, ExchangeError>;

    /// Sets isolated margin and `leverage` for `pair` on the Futures account
    /// of `keys`, before an entry (EXC-006, RSK-005).
    async fn prepare_futures(
        &self,
        keys: &ApiKeys,
        pair: &str,
        leverage: u32,
    ) -> Result<(), ExchangeError>;

    /// Sends `order` (EXC-004). An error whose outcome is unknown may have
    /// placed it all the same: [`Exchange::order`] tells.
    async fn place(&self, keys: &ApiKeys, order: &NewOrder) -> Result<OrderState, ExchangeError>;

    /// Places the protective orders of a position (EXC-004).
    async fn protect(&self, keys: &ApiKeys, protection: &Protection) -> Protected;

    /// The order `order` as the exchange holds it. None if the exchange
    /// knows no such order (EXC-007).
    async fn order(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError>;

    /// Cancels `order` and returns it as it is then: cancelled, or filled
    /// before it could be. None if the exchange knows no such order. On Spot
    /// the other protective order of a position goes with it.
    async fn cancel(
        &self,
        keys: &ApiKeys,
        order: &OrderRef,
    ) -> Result<Option<OrderState>, ExchangeError>;

    /// The client identifiers of the orders that rest on `pair` on `market`
    /// in the account of `keys` (EXC-007): every order that may still be
    /// filled or triggered, whoever placed it. What the service holds as
    /// ended must not be among them.
    async fn resting(
        &self,
        keys: &ApiKeys,
        market: MarketType,
        pair: &str,
    ) -> Result<Vec<String>, ExchangeError>;

    /// Every execution of `order` so far, oldest first, with its fee
    /// (EXC-010).
    async fn fills(&self, keys: &ApiKeys, order: &OrderRef) -> Result<Vec<Fill>, ExchangeError>;

    /// What the account of `keys` holds of `pair` on `market` (EXC-007).
    /// `base_asset` is the asset that the pair buys and sells.
    async fn holding(
        &self,
        keys: &ApiKeys,
        market: MarketType,
        pair: &str,
        base_asset: &str,
    ) -> Result<Holding, ExchangeError>;

    /// What the Futures account of `keys` paid in funding for `pair` from
    /// `from` up to `until`, less what it received (EXC-010).
    async fn funding_paid(
        &self,
        keys: &ApiKeys,
        pair: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Result<Decimal, ExchangeError>;
}

/// A test double, so that agent logic runs with no external call (MNT-002).
///
/// It is a small exchange of its own: it lists every pair, keeps the orders
/// it is sent by their client identifier, fills a market order at once at
/// the price of the test and lets a limit order and a protective order rest
/// until the test fills or cancels them.
#[cfg(test)]
pub mod fake {
    use std::{
        collections::HashMap,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use super::*;

    /// What the exchange says about a key.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Answer {
        Permissions(KeyPermissions),
        Rejected,
        Unreachable,
    }

    /// A key that trades on both markets, cannot withdraw and works from
    /// listed addresses only.
    pub const TRADING: KeyPermissions = KeyPermissions {
        spot_trading: true,
        futures_trading: true,
        withdrawals: false,
        ip_restricted: true,
    };

    /// The market data of a test: what the exchange holds of every pair.
    #[derive(Debug, Clone)]
    pub struct Market {
        /// By interval, oldest first.
        pub candles: Vec<(Interval, Vec<Candle>)>,
        pub price: Decimal,
        pub funding: Funding,
    }

    impl Market {
        /// The last 24 hours: the price rose by 2%, to what it is now.
        pub fn ticker(&self) -> Ticker {
            Ticker {
                last: self.price,
                change: self.price * Decimal::new(2, 2),
                change_percent: Decimal::TWO,
                high: self.price * Decimal::new(103, 2),
                low: self.price * Decimal::new(97, 2),
                volume: Decimal::from(1_000),
                quote_volume: self.price * Decimal::from(1_000),
            }
        }

        /// `levels` prices on each side, a step apart, with 1 at each.
        pub fn book(&self, levels: u32) -> OrderBook {
            let step = rules().price_step;
            let level = |away: Decimal| Level {
                price: self.price + away,
                quantity: Decimal::ONE,
            };
            let away = |index: u32| step * Decimal::from(index);
            OrderBook {
                bids: (1..=levels).map(|index| level(-away(index))).collect(),
                asks: (1..=levels).map(|index| level(away(index))).collect(),
            }
        }
    }

    /// The pairs that every market of the fake exchange trades.
    pub const PAIRS: [&str; 3] = ["BTCUSDT", "ETHUSDT", "SOLUSDT"];

    /// The rules of every pair, unless a test lists it otherwise: prices in
    /// steps of 0.1, quantities in steps of 0.001, orders of 5 or more.
    pub fn rules() -> TradingRules {
        TradingRules {
            price_step: Decimal::new(1, 1),
            quantity_step: Decimal::new(1, 3),
            min_order_value: Decimal::from(5),
        }
    }

    /// What the exchange lists of `pair`, unless a test says otherwise: it
    /// trades, by [`rules`], against USDT.
    pub fn listing(pair: &str) -> Listing {
        Listing {
            base_asset: pair.strip_suffix("USDT").unwrap_or(pair).to_owned(),
            quote_asset: "USDT".to_owned(),
            trading: true,
            rules: rules(),
        }
    }

    /// An order as the exchange holds it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Held {
        pub market: MarketType,
        pub pair: String,
        pub client_order_id: String,
        pub side: Side,
        pub kind: Kind,
        pub quantity: Decimal,
        /// The limit price, or the price at which a protective order
        /// triggers.
        pub price: Option<Decimal>,
        pub reduce_only: bool,
        pub state: OrderState,
        pub fills: Vec<Fill>,
        /// On Spot, the other protective order of the position.
        other: Option<String>,
    }

    /// What the exchange lists, from now on.
    #[derive(Debug, Clone)]
    enum Listed {
        Every,
        As(Option<Listing>),
        Unreachable,
    }

    /// What a test arranged for a call of one name.
    #[derive(Debug, Clone)]
    struct Arranged {
        call: &'static str,
        error: ExchangeError,
        /// Whether the call is carried out all the same, so that only its
        /// answer is lost.
        carried_out: bool,
    }

    #[derive(Debug)]
    struct Book {
        listed: Listed,
        closed: Vec<MarketType>,
        unreachable: bool,
        requests: HashMap<MarketType, RequestStanding>,
        one_way: bool,
        arranged: Vec<Arranged>,
        orders: Vec<Held>,
        /// The orders that the exchange says it does not know, the next
        /// time it is asked for one of them.
        overlooked: Vec<String>,
        holdings: HashMap<(MarketType, String), Holding>,
        prepared: Vec<(String, u32)>,
        fundings: Vec<FundingEvent>,
        funding_paid: Decimal,
        /// The fee of a fill as a fraction of its value, and the asset it is
        /// charged in: the quote asset unless a test names another.
        fee_rate: Decimal,
        fee_asset: Option<String>,
        calls: Vec<String>,
        last_id: u64,
    }

    pub struct FakeExchange {
        pub time: DateTime<Utc>,
        answer: Mutex<Answer>,
        asked_with: Mutex<Vec<(String, String)>>,
        /// `None` while the market data cannot be read.
        market: Mutex<Option<Market>>,
        market_reads: Mutex<Vec<String>>,
        /// How many of the next reads of market data are held back.
        held_back: AtomicUsize,
        /// How often the time was read or a market was probed: the two
        /// calls that leave no other record.
        probes: AtomicUsize,
        /// The calls that take their time, and how long.
        slow: Mutex<Vec<(&'static str, std::time::Duration)>>,
        /// What is streamed: the feeds that are wanted, and where news of
        /// them goes. None while nobody follows.
        streamed: Mutex<Option<Streamed>>,
        book: Mutex<Book>,
    }

    type Streamed = (watch::Receiver<HashSet<Feed>>, mpsc::Sender<(Feed, News)>);

    impl FakeExchange {
        pub fn new(time: DateTime<Utc>) -> Self {
            Self {
                time,
                answer: Mutex::new(Answer::Permissions(TRADING)),
                asked_with: Mutex::new(Vec::new()),
                market: Mutex::new(None),
                market_reads: Mutex::new(Vec::new()),
                held_back: AtomicUsize::new(0),
                probes: AtomicUsize::new(0),
                slow: Mutex::new(Vec::new()),
                streamed: Mutex::new(None),
                book: Mutex::new(Book {
                    listed: Listed::Every,
                    closed: Vec::new(),
                    unreachable: false,
                    requests: HashMap::new(),
                    one_way: true,
                    arranged: Vec::new(),
                    orders: Vec::new(),
                    overlooked: Vec::new(),
                    holdings: HashMap::new(),
                    prepared: Vec::new(),
                    fundings: Vec::new(),
                    funding_paid: Decimal::ZERO,
                    fee_rate: Decimal::new(5, 4),
                    fee_asset: None,
                    calls: Vec::new(),
                    last_id: 1000,
                }),
            }
        }

        /// What the exchange holds of every pair from now on. `None`: its
        /// market data cannot be read.
        pub fn market(&self, market: Option<Market>) {
            *self.market.lock().unwrap() = market;
        }

        /// The next `reads` reads of market data are held back, as the
        /// adapter holds a read back to stay within the request limit of
        /// the exchange (EXC-009).
        pub fn hold_back(&self, reads: usize) {
            self.held_back.store(reads, Ordering::Relaxed);
        }

        /// The price of every pair from now on. The market data must be set.
        pub fn price_is(&self, price: Decimal) {
            let mut market = self.market.lock().unwrap();
            market.as_mut().expect("the market data is set").price = price;
        }

        /// The feeds that are followed now.
        pub fn followed(&self) -> HashSet<Feed> {
            let streamed = self.streamed.lock().unwrap();
            let wanted = streamed.as_ref().map(|(wanted, _)| wanted.borrow().clone());
            wanted.unwrap_or_default()
        }

        /// The stream `feed` brings `news`.
        pub async fn brings(&self, feed: Feed, news: News) {
            let streamed = self.streamed.lock().unwrap().clone();
            let (_, sender) = streamed.expect("the streams are followed");
            sender.send((feed, news)).await.unwrap();
        }

        /// How often the exchange was asked anything at all so far, with a
        /// key or without.
        pub fn asked(&self) -> usize {
            self.probes.load(Ordering::Relaxed)
                + self.market_reads.lock().unwrap().len()
                + self.asked_with.lock().unwrap().len()
                + self.calls().len()
        }

        /// Every read of market data so far, oldest first: what was read,
        /// the market and the pair.
        pub fn market_reads(&self) -> Vec<String> {
            self.market_reads.lock().unwrap().clone()
        }

        fn read(
            &self,
            what: &str,
            market: MarketType,
            pair: &str,
        ) -> Result<Market, ExchangeError> {
            let read = format!("{what} {} {pair}", market.slug());
            self.market_reads.lock().unwrap().push(read);
            let held_back = |left: usize| left.checked_sub(1);
            let held = self
                .held_back
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, held_back);
            if held.is_ok() {
                return Err(ExchangeError::RateLimited);
            }
            let market = self.market.lock().unwrap().clone();
            market.ok_or_else(|| ExchangeError::Unavailable("HTTP 503".to_owned()))
        }

        /// What the exchange says about a key from now on.
        pub fn answer(&self, answer: Answer) {
            *self.answer.lock().unwrap() = answer;
        }

        /// The key and secret of every call that took keys so far, oldest
        /// first.
        pub fn asked_with(&self) -> Vec<(String, String)> {
            self.asked_with.lock().unwrap().clone()
        }

        /// What the exchange lists of every pair from now on. `None`: it
        /// lists no such pair.
        pub fn listed(&self, listing: Option<Listing>) {
            self.book.lock().unwrap().listed = Listed::As(listing);
        }

        /// From now on the exchange cannot be asked what it lists.
        pub fn listing_unreachable(&self) {
            self.book.lock().unwrap().listed = Listed::Unreachable;
        }

        /// Whether `market` is open from now on, as the exchange tells it.
        pub fn open_is(&self, market: MarketType, open: bool) {
            let closed = &mut self.book.lock().unwrap().closed;
            closed.retain(|other| *other != market);
            if !open {
                closed.push(market);
            }
        }

        /// Whether the exchange can be asked if a market is open, from now
        /// on.
        pub fn reachable(&self, reachable: bool) {
            self.book.lock().unwrap().unreachable = !reachable;
        }

        /// How the service stands with the request limit of `market` from
        /// now on.
        pub fn requests_are(&self, market: MarketType, standing: RequestStanding) {
            let requests = &mut self.book.lock().unwrap().requests;
            requests.insert(market, standing);
        }

        /// Whether every Futures account is in one-way position mode from
        /// now on.
        pub fn one_way(&self, one_way: bool) {
            self.book.lock().unwrap().one_way = one_way;
        }

        /// The next call named `call` fails with `error` and does nothing.
        /// Calls are named as the methods of [`Exchange`] that take keys.
        pub fn fail(&self, call: &'static str, error: ExchangeError) {
            self.arrange(call, error, false);
        }

        /// The next call named `call` is carried out, and its answer is
        /// lost: the caller gets `error`.
        pub fn lose_answer(&self, call: &'static str, error: ExchangeError) {
            self.arrange(call, error, true);
        }

        /// The next call named `call` takes `delay`: it is noted at once,
        /// and carried out and answered after that. For `place` and
        /// `cancel`.
        pub fn delay(&self, call: &'static str, delay: std::time::Duration) {
            self.slow.lock().unwrap().push((call, delay));
        }

        /// Waits as long as a test arranged for the next call named `call`.
        async fn slowed(&self, call: &str) {
            let delay = {
                let mut slow = self.slow.lock().unwrap();
                let next = slow.iter().position(|(slowed, _)| *slowed == call);
                next.map(|next| slow.remove(next).1)
            };
            if let Some(delay) = delay {
                tokio::time::sleep(delay).await;
            }
        }

        fn arrange(&self, call: &'static str, error: ExchangeError, carried_out: bool) {
            self.book.lock().unwrap().arranged.push(Arranged {
                call,
                error,
                carried_out,
            });
        }

        /// The fee of every fill from now on: `rate` of its value, charged
        /// in `asset`, or in the quote asset if none is named.
        pub fn fees(&self, rate: Decimal, asset: Option<&str>) {
            let mut book = self.book.lock().unwrap();
            book.fee_rate = rate;
            book.fee_asset = asset.map(str::to_owned);
        }

        /// The fundings that the exchange has published.
        pub fn fundings(&self, fundings: Vec<FundingEvent>) {
            self.book.lock().unwrap().fundings = fundings;
        }

        /// What every Futures account has paid in funding, less what it
        /// received.
        pub fn funding_paid_is(&self, paid: Decimal) {
            self.book.lock().unwrap().funding_paid = paid;
        }

        /// Every call that took keys and was about an order or an account,
        /// oldest first.
        pub fn calls(&self) -> Vec<String> {
            self.book.lock().unwrap().calls.clone()
        }

        /// The leverage that was set for each pair, oldest first.
        pub fn prepared(&self) -> Vec<(String, u32)> {
            self.book.lock().unwrap().prepared.clone()
        }

        /// Every order that the exchange was sent, oldest first.
        pub fn orders(&self) -> Vec<Held> {
            self.book.lock().unwrap().orders.clone()
        }

        /// The orders that may still be filled, oldest first.
        pub fn resting(&self) -> Vec<Held> {
            let orders = self.orders().into_iter();
            orders.filter(|order| order.state.state.is_open()).collect()
        }

        /// The order with the client identifier `client_order_id`.
        pub fn held(&self, client_order_id: &str) -> Held {
            let orders = self.orders().into_iter();
            let mut found = orders.filter(|order| order.client_order_id == client_order_id);
            found.next().expect("the exchange has the order")
        }

        /// What the account holds of `pair` on `market`: the position on
        /// Futures, the base asset on Spot.
        pub fn held_quantity(&self, market: MarketType, pair: &str) -> Decimal {
            let book = self.book.lock().unwrap();
            let holding = book.holdings.get(&(market, pair.to_owned()));
            holding.map_or(Decimal::ZERO, |holding| holding.quantity)
        }

        /// The account holds `holding` of `pair` on `market` from now on,
        /// whatever its orders came to: its user changed it on the exchange.
        pub fn holds(&self, market: MarketType, pair: &str, holding: Holding) {
            let mut book = self.book.lock().unwrap();
            book.holdings.insert((market, pair.to_owned()), holding);
        }

        /// Fills what is left of the resting order `client_order_id` at
        /// `price`, at the time `at`.
        pub fn fill(&self, client_order_id: &str, price: Decimal, at: DateTime<Utc>) {
            let mut book = self.book.lock().unwrap();
            let held = book.find(client_order_id).expect("the exchange has it");
            let left = held.quantity - held.state.filled_quantity;
            book.execute(client_order_id, left, price, at);
        }

        /// Fills `quantity` of the resting order `client_order_id` at
        /// `price`, at the time `at`.
        pub fn fill_part(
            &self,
            client_order_id: &str,
            quantity: Decimal,
            price: Decimal,
            at: DateTime<Utc>,
        ) {
            let mut book = self.book.lock().unwrap();
            book.execute(client_order_id, quantity, price, at);
        }

        /// Cancels the order `client_order_id` as its user would on the
        /// exchange itself.
        pub fn cancel_outside(&self, client_order_id: &str) {
            self.book
                .lock()
                .unwrap()
                .end(client_order_id, State::Canceled);
        }

        /// The exchange no longer knows the order `client_order_id`.
        pub fn forget(&self, client_order_id: &str) {
            let mut book = self.book.lock().unwrap();
            book.orders
                .retain(|order| order.client_order_id != client_order_id);
        }

        /// An order that rests on `pair`, placed on the exchange itself:
        /// none that the service knows.
        pub fn rests_outside(&self, market: MarketType, pair: &str, client_order_id: &str) {
            let mut book = self.book.lock().unwrap();
            let (side, kind, quantity) = (Side::Sell, Kind::StopLoss, Decimal::ONE);
            book.rest(
                market,
                pair,
                client_order_id,
                side,
                kind,
                quantity,
                None,
                true,
            )
            .expect("the exchange has no order with this identifier");
        }

        /// The next time it is asked for the order `client_order_id`, the
        /// exchange answers that it knows none, though the order rests.
        pub fn overlook(&self, client_order_id: &str) {
            let mut book = self.book.lock().unwrap();
            book.overlooked.push(client_order_id.to_owned());
        }

        /// Notes a call that took keys, and what a test arranged for it: an
        /// error, and whether the call is carried out all the same.
        fn called(
            &self,
            keys: &ApiKeys,
            call: &'static str,
            about: String,
        ) -> Option<(ExchangeError, bool)> {
            let given = (
                keys.key.expose().to_owned(),
                keys.secret.expose().to_owned(),
            );
            self.asked_with.lock().unwrap().push(given);
            let mut book = self.book.lock().unwrap();
            book.calls.push(format!("{call} {about}"));
            let next = book.arranged.iter().position(|next| next.call == call)?;
            let arranged = book.arranged.remove(next);
            Some((arranged.error, arranged.carried_out))
        }

        fn price_now(&self) -> Result<Decimal, ExchangeError> {
            let market = self.market.lock().unwrap();
            let market = market.as_ref();
            market
                .map(|market| market.price)
                .ok_or_else(|| ExchangeError::Unavailable("HTTP 503".to_owned()))
        }
    }

    impl Book {
        fn find(&self, client_order_id: &str) -> Option<&Held> {
            let mut found = self.orders.iter();
            found.find(|order| order.client_order_id == client_order_id)
        }

        fn find_mut(&mut self, client_order_id: &str) -> Option<&mut Held> {
            let mut found = self.orders.iter_mut();
            found.find(|order| order.client_order_id == client_order_id)
        }

        fn next_id(&mut self) -> String {
            self.last_id += 1;
            self.last_id.to_string()
        }

        /// Takes in an order, which rests.
        #[allow(clippy::too_many_arguments)]
        fn rest(
            &mut self,
            market: MarketType,
            pair: &str,
            client_order_id: &str,
            side: Side,
            kind: Kind,
            quantity: Decimal,
            price: Option<Decimal>,
            reduce_only: bool,
        ) -> Result<OrderState, ExchangeError> {
            if self.find(client_order_id).is_some() {
                return Err(ExchangeError::Refused(
                    "the exchange has an order with this identifier".to_owned(),
                ));
            }
            let state = OrderState {
                exchange_order_id: self.next_id(),
                state: State::New,
                filled_quantity: Decimal::ZERO,
                average_price: None,
            };
            self.orders.push(Held {
                market,
                pair: pair.to_owned(),
                client_order_id: client_order_id.to_owned(),
                side,
                kind,
                quantity,
                price,
                reduce_only,
                state: state.clone(),
                fills: Vec::new(),
                other: None,
            });
            Ok(state)
        }

        /// Fills `quantity` of an order at `price`. On Spot the other
        /// protective order of the position goes.
        fn execute(
            &mut self,
            client_order_id: &str,
            quantity: Decimal,
            price: Decimal,
            at: DateTime<Utc>,
        ) {
            let exchange_trade_id = self.next_id();
            let (rate, asset) = (self.fee_rate, self.fee_asset.clone());
            let held = self.find_mut(client_order_id).expect("the exchange has it");
            assert!(held.state.state.is_open(), "the order rests");
            let base = listing(&held.pair).base_asset;
            let fee_asset = asset.unwrap_or_else(|| listing(&held.pair).quote_asset);
            let fee = if fee_asset == base {
                quantity * rate
            } else {
                quantity * price * rate
            };
            let before = held.state.filled_quantity;
            let paid = held.state.average_price.unwrap_or_default() * before;
            let filled = before + quantity;
            assert!(filled <= held.quantity, "no more than the order");
            held.state.filled_quantity = filled;
            held.state.average_price = Some((paid + price * quantity) / filled);
            held.state.state = if filled == held.quantity {
                State::Filled
            } else {
                State::PartiallyFilled
            };
            held.fills.push(Fill {
                exchange_trade_id,
                price,
                quantity,
                fee,
                fee_asset: fee_asset.clone(),
                at,
            });
            let (market, pair, side) = (held.market, held.pair.clone(), held.side);
            let other = held.other.clone();

            let holding = self.holdings.entry((market, pair)).or_insert(Holding {
                quantity: Decimal::ZERO,
                margin: None,
                liquidation_price: None,
            });
            match side {
                Side::Buy => holding.quantity += quantity,
                Side::Sell => holding.quantity -= quantity,
            }
            // On Spot a fee in the base asset is taken from what was bought.
            if market == MarketType::Spot && fee_asset == base {
                holding.quantity -= fee;
            }
            if let Some(other) = other {
                self.end(&other, State::Expired);
            }
        }

        /// Ends an order that rests. One that has ended stays as it is.
        fn end(&mut self, client_order_id: &str, state: State) -> Option<OrderState> {
            let held = self.find_mut(client_order_id)?;
            if held.state.state.is_open() {
                held.state.state = state;
            }
            Some(held.state.clone())
        }
    }

    #[async_trait]
    impl Exchange for FakeExchange {
        async fn server_time(&self, _market: MarketType) -> Result<DateTime<Utc>, ExchangeError> {
            self.probes.fetch_add(1, Ordering::Relaxed);
            Ok(self.time)
        }

        async fn key_permissions(&self, keys: &ApiKeys) -> Result<KeyPermissions, ExchangeError> {
            let given = (
                keys.key.expose().to_owned(),
                keys.secret.expose().to_owned(),
            );
            self.asked_with.lock().unwrap().push(given);
            match *self.answer.lock().unwrap() {
                Answer::Permissions(permissions) => Ok(permissions),
                Answer::Rejected => Err(ExchangeError::Auth),
                Answer::Unreachable => Err(ExchangeError::Unavailable("HTTP 503".to_owned())),
            }
        }

        async fn candles(
            &self,
            market: MarketType,
            pair: &str,
            interval: Interval,
            count: u32,
            until: DateTime<Utc>,
        ) -> Result<Vec<Candle>, ExchangeError> {
            let held = self.read(&format!("candles {interval}"), market, pair)?;
            let closed: Vec<Candle> = held
                .candles
                .into_iter()
                .filter(|(of, _)| *of == interval)
                .flat_map(|(_, candles)| candles)
                .filter(|candle| candle.open_time + interval.length() <= until)
                .collect();
            let skipped = closed.len().saturating_sub(count as usize);
            Ok(closed.into_iter().skip(skipped).collect())
        }

        async fn price(&self, market: MarketType, pair: &str) -> Result<Decimal, ExchangeError> {
            Ok(self.read("price", market, pair)?.price)
        }

        async fn funding(&self, pair: &str) -> Result<Funding, ExchangeError> {
            Ok(self.read("funding", MarketType::Futures, pair)?.funding)
        }

        async fn listing(
            &self,
            market: MarketType,
            pair: &str,
        ) -> Result<Option<Listing>, ExchangeError> {
            let read = format!("listing {} {pair}", market.slug());
            self.market_reads.lock().unwrap().push(read);
            match self.book.lock().unwrap().listed.clone() {
                Listed::Every => Ok(Some(listing(pair))),
                Listed::As(listing) => Ok(listing),
                Listed::Unreachable => Err(ExchangeError::Unavailable("HTTP 503".to_owned())),
            }
        }

        async fn funding_history(
            &self,
            pair: &str,
            from: DateTime<Utc>,
            until: DateTime<Utc>,
        ) -> Result<Vec<FundingEvent>, ExchangeError> {
            let read = format!("funding history futures {pair}");
            self.market_reads.lock().unwrap().push(read);
            let fundings = self.book.lock().unwrap().fundings.clone().into_iter();
            Ok(fundings
                .filter(|funding| from <= funding.at && funding.at < until)
                .collect())
        }

        async fn ticker(&self, market: MarketType, pair: &str) -> Result<Ticker, ExchangeError> {
            Ok(self.read("ticker", market, pair)?.ticker())
        }

        async fn book(
            &self,
            market: MarketType,
            pair: &str,
            levels: u32,
        ) -> Result<OrderBook, ExchangeError> {
            Ok(self.read("book", market, pair)?.book(levels))
        }

        async fn trades(
            &self,
            market: MarketType,
            pair: &str,
            count: u32,
        ) -> Result<Vec<MarketTrade>, ExchangeError> {
            let price = self.read("trades", market, pair)?.price;
            let trade = |id: u32| MarketTrade {
                id: i64::from(id),
                price,
                quantity: Decimal::ONE,
                bought: id.is_multiple_of(2),
                at: self.time + TimeDelta::seconds(i64::from(id)),
            };
            Ok((1..=count).map(trade).collect())
        }

        async fn pairs(&self, market: MarketType) -> Result<Vec<Pair>, ExchangeError> {
            self.read("pairs", market, "every pair")?;
            let pair = |name: &str| Pair {
                name: name.to_owned(),
                quote_asset: listing(name).quote_asset,
            };
            Ok(PAIRS.map(pair).to_vec())
        }

        async fn follow(
            &self,
            wanted: watch::Receiver<HashSet<Feed>>,
            news: mpsc::Sender<(Feed, News)>,
        ) {
            *self.streamed.lock().unwrap() = Some((wanted, news.clone()));
            news.closed().await;
        }

        async fn open(&self, market: MarketType) -> Result<bool, ExchangeError> {
            self.probes.fetch_add(1, Ordering::Relaxed);
            let book = self.book.lock().unwrap();
            if book.unreachable {
                return Err(ExchangeError::Unavailable("HTTP 503".to_owned()));
            }
            Ok(!book.closed.contains(&market))
        }

        fn request_standing(&self, market: MarketType, _now: DateTime<Utc>) -> RequestStanding {
            // Nothing is used of a limit of 1200, unless a test says so.
            let unused = RequestStanding {
                limit: 1200,
                used: 0,
                paused_until: None,
                banned_until: None,
            };
            let book = self.book.lock().unwrap();
            book.requests.get(&market).copied().unwrap_or(unused)
        }

        async fn one_way_mode(&self, keys: &ApiKeys) -> Result<bool, ExchangeError> {
            if let Some((error, _)) = self.called(keys, "one_way_mode", String::new()) {
                return Err(error);
            }
            Ok(self.book.lock().unwrap().one_way)
        }

        async fn prepare_futures(
            &self,
            keys: &ApiKeys,
            pair: &str,
            leverage: u32,
        ) -> Result<(), ExchangeError> {
            let about = format!("{pair} {leverage}x");
            if let Some((error, _)) = self.called(keys, "prepare_futures", about) {
                return Err(error);
            }
            let mut book = self.book.lock().unwrap();
            book.prepared.push((pair.to_owned(), leverage));
            Ok(())
        }

        async fn place(
            &self,
            keys: &ApiKeys,
            order: &NewOrder,
        ) -> Result<OrderState, ExchangeError> {
            let about = format!(
                "{} {} {} {} {}",
                order.market.slug(),
                order.pair,
                order.side.name(),
                order.kind.name(),
                order.quantity
            );
            let arranged = self.called(keys, "place", about);
            self.slowed("place").await;
            if let Some((error, false)) = arranged {
                return Err(error);
            }
            let price = self.price_now();
            let mut book = self.book.lock().unwrap();
            let state = book.rest(
                order.market,
                &order.pair,
                &order.client_order_id,
                order.side,
                order.kind,
                order.quantity,
                order.price,
                order.reduce_only,
            )?;
            let state = if order.kind == Kind::Market {
                book.execute(&order.client_order_id, order.quantity, price?, self.time);
                let held = book.find(&order.client_order_id);
                held.expect("just taken in").state.clone()
            } else {
                state
            };
            match arranged {
                Some((error, _)) => Err(error),
                None => Ok(state),
            }
        }

        async fn protect(&self, keys: &ApiKeys, protection: &Protection) -> Protected {
            let about = format!(
                "{} {} {} {}",
                protection.market.slug(),
                protection.pair,
                protection.side.name(),
                protection.quantity
            );
            let arranged = self.called(keys, "protect", about);
            let legs = [
                (Kind::StopLoss, &protection.stop_loss),
                (Kind::TakeProfit, &protection.take_profit),
            ];
            let mut placed = legs.map(|(kind, leg)| {
                let leg = leg.as_ref()?;
                if let Some((error, false)) = &arranged {
                    return Some(Err(error.clone()));
                }
                let mut book = self.book.lock().unwrap();
                let rested = book.rest(
                    protection.market,
                    &protection.pair,
                    &leg.client_order_id,
                    protection.side,
                    kind,
                    protection.quantity,
                    Some(leg.trigger),
                    true,
                );
                Some(match &arranged {
                    Some((error, _)) => Err(error.clone()),
                    None => rested,
                })
            });
            // On Spot one of the two cancels the other.
            if protection.market == MarketType::Spot
                && let (Some(stop_loss), Some(take_profit)) =
                    (&protection.stop_loss, &protection.take_profit)
            {
                let mut book = self.book.lock().unwrap();
                let pairs = [
                    (&stop_loss.client_order_id, &take_profit.client_order_id),
                    (&take_profit.client_order_id, &stop_loss.client_order_id),
                ];
                for (one, other) in pairs {
                    if let Some(held) = book.find_mut(one) {
                        held.other = Some(other.clone());
                    }
                }
            }
            Protected {
                stop_loss: placed[0].take(),
                take_profit: placed[1].take(),
            }
        }

        async fn order(
            &self,
            keys: &ApiKeys,
            order: &OrderRef,
        ) -> Result<Option<OrderState>, ExchangeError> {
            let about = order.client_order_id.clone();
            if let Some((error, _)) = self.called(keys, "order", about) {
                return Err(error);
            }
            let mut book = self.book.lock().unwrap();
            let overlooked = &mut book.overlooked;
            if let Some(found) = overlooked
                .iter()
                .position(|id| *id == order.client_order_id)
            {
                overlooked.remove(found);
                return Ok(None);
            }
            let held = book.find(&order.client_order_id);
            Ok(held.map(|held| held.state.clone()))
        }

        async fn cancel(
            &self,
            keys: &ApiKeys,
            order: &OrderRef,
        ) -> Result<Option<OrderState>, ExchangeError> {
            let about = order.client_order_id.clone();
            let arranged = self.called(keys, "cancel", about);
            self.slowed("cancel").await;
            if let Some((error, false)) = arranged {
                return Err(error);
            }
            let mut book = self.book.lock().unwrap();
            let other = book
                .find(&order.client_order_id)
                .and_then(|held| held.other.clone());
            let ended = book.end(&order.client_order_id, State::Canceled);
            if let (Some(ended), Some(other)) = (&ended, other)
                && ended.state == State::Canceled
            {
                book.end(&other, State::Canceled);
            }
            match arranged {
                Some((error, _)) => Err(error),
                None => Ok(ended),
            }
        }

        async fn resting(
            &self,
            keys: &ApiKeys,
            market: MarketType,
            pair: &str,
        ) -> Result<Vec<String>, ExchangeError> {
            let about = format!("{} {pair}", market.slug());
            if let Some((error, _)) = self.called(keys, "resting", about) {
                return Err(error);
            }
            let book = self.book.lock().unwrap();
            let rests = |held: &&Held| {
                held.market == market && held.pair == pair && held.state.state.is_open()
            };
            let resting = book.orders.iter().filter(rests);
            Ok(resting.map(|held| held.client_order_id.clone()).collect())
        }

        async fn fills(
            &self,
            keys: &ApiKeys,
            order: &OrderRef,
        ) -> Result<Vec<Fill>, ExchangeError> {
            let about = order.client_order_id.clone();
            if let Some((error, _)) = self.called(keys, "fills", about) {
                return Err(error);
            }
            let book = self.book.lock().unwrap();
            let held = book.find(&order.client_order_id);
            Ok(held.map(|held| held.fills.clone()).unwrap_or_default())
        }

        async fn holding(
            &self,
            keys: &ApiKeys,
            market: MarketType,
            pair: &str,
            _base_asset: &str,
        ) -> Result<Holding, ExchangeError> {
            let about = format!("{} {pair}", market.slug());
            if let Some((error, _)) = self.called(keys, "holding", about) {
                return Err(error);
            }
            let book = self.book.lock().unwrap();
            let holding = book.holdings.get(&(market, pair.to_owned())).cloned();
            Ok(holding.unwrap_or(Holding {
                quantity: Decimal::ZERO,
                margin: None,
                liquidation_price: None,
            }))
        }

        async fn funding_paid(
            &self,
            keys: &ApiKeys,
            pair: &str,
            _from: DateTime<Utc>,
            _until: DateTime<Utc>,
        ) -> Result<Decimal, ExchangeError> {
            if let Some((error, _)) = self.called(keys, "funding_paid", pair.to_owned()) {
                return Err(error);
            }
            Ok(self.book.lock().unwrap().funding_paid)
        }
    }
}
