using Ecnanib.Shared;

namespace Ecnanib.ExchangeGateway;

/// <summary>
/// The market as it moves, for the pages that show it: the statistics of every symbol over the
/// last 24 hours, for a page of the markets and a line of prices, and one symbol in whole, with
/// its candle in progress, the top of its order book, and its latest trades, for the screen of
/// an agent. Prices update in the UI within 2 seconds, without a manual refresh (FR-NTF-2). See
/// "Market streams" in docs/exchange.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>The exchange says it on a stream, where it has one.</b> A stream is a connection that
/// stays open, on which the exchange says what changes as it changes. It costs nothing of the
/// limit on requests, where reading the same with calls would cost more than the pages are
/// allowed (FR-BIN-4). Nothing is sent on it, and it takes no credential: it is public market
/// data, of a market in an environment, as every read of the gateway is.
/// </para>
/// <para>
/// <b>What is followed is followed once, for everyone who follows it</b> (FR-BIN-3): however
/// many pages show a market or a symbol, there is one connection for it. It is opened with the
/// first that follows, and closed a minute after the last has gone, so that a page that is left
/// and opened again finds it there.
/// </para>
/// <para>
/// <b>Nothing is made up.</b> Where there is no stream, or it has ended, the statistics are read
/// with the calls of <see cref="IExchangeMarketData"/>, each second, while the limit has room:
/// see <see cref="IExchangeLimits.HasRoom"/>. The candle in progress, the order book, and the
/// trades have no such call: they are not there then, and <see cref="MarketFeedState"/> says how
/// what is there is kept.
/// </para>
/// <para>
/// It is no job, and nothing of it is stored: it follows for the pages of this instance, while
/// they are open, and holds what it heard last in memory (NFR-DAT-6).
/// </para>
/// </remarks>
public interface IExchangeMarketWatch
{
    /// <summary>
    /// Follows every symbol of the configuration file on a market, until what it returns is
    /// disposed of. What follows is told at once when the watch holds something, and then when
    /// something of <see cref="Board"/> has changed, half a second after it was last told at
    /// the earliest.
    /// </summary>
    /// <param name="market">The market.</param>
    /// <param name="mode">The environment.</param>
    /// <param name="heard">
    /// What is told. It is told that something changed, and asks <see cref="Board"/> what. It is
    /// called by the watch, so it returns at once, and what it throws is logged and reaches nobody.
    /// </param>
    IDisposable FollowMarket(Market market, TradingMode mode, Action heard);

    /// <summary>
    /// The symbols of a market as the watch holds them now. It asks the exchange nothing, and
    /// never waits: a page that is written asks here. Where nobody follows the market, it holds
    /// no symbol, and is <see cref="MarketFeedState.Starting"/>.
    /// </summary>
    /// <param name="market">The market.</param>
    /// <param name="mode">The environment.</param>
    MarketBoard Board(Market market, TradingMode mode);

    /// <summary>
    /// Follows one symbol in whole, until what it returns is disposed of: its statistics, its
    /// candle in progress of one length, the top of its order book, and its latest trades. What
    /// follows is told at once when the watch holds something, and then what has changed, half
    /// a second after it was last told at the earliest.
    /// </summary>
    /// <param name="market">The market.</param>
    /// <param name="mode">The environment.</param>
    /// <param name="symbol">
    /// The symbol. One that the configuration file does not list is followed with nothing: it is
    /// <see cref="MarketFeedState.NotAvailable"/>, and nothing of it is asked of the exchange.
    /// </param>
    /// <param name="interval">The length of the candle in progress.</param>
    /// <param name="heard">
    /// What is told, with what has changed since it was last told. It is called by the watch, so
    /// it returns at once, and what it throws is logged and reaches nobody.
    /// </param>
    IDisposable FollowSymbol(Market market, TradingMode mode, string symbol, CandleInterval interval, Action<SymbolChange> heard);

    /// <summary>
    /// A symbol as the watch holds it now, or null when nobody follows it with that length of a
    /// candle. It asks the exchange nothing, and never waits.
    /// </summary>
    /// <param name="market">The market.</param>
    /// <param name="mode">The environment.</param>
    /// <param name="symbol">The symbol.</param>
    /// <param name="interval">The length of the candle in progress.</param>
    SymbolBoard? Symbol(Market market, TradingMode mode, string symbol, CandleInterval interval);
}

/// <summary>The symbols of a market, as the watch holds them.</summary>
/// <param name="State">How they are kept: see <see cref="MarketFeedState"/>.</param>
/// <param name="Tickers">
/// The symbols of the configuration file that something was heard of, in the order of the file.
/// A symbol that is not among them is one that the market does not have, or that nothing was
/// heard of yet.
/// </param>
public sealed record MarketBoard(MarketFeedState State, IReadOnlyList<SymbolTicker> Tickers);

/// <summary>The statistics of a symbol over the last 24 hours, as the watch holds them.</summary>
/// <param name="Symbol">The exchange's name of the symbol, such as <c>BTCUSDT</c>.</param>
/// <param name="LastPrice">The price that the symbol last traded at.</param>
/// <param name="Change">
/// How far that is from the price of 24 hours before, in the asset that the symbol is priced
/// in: above zero when the price rose, and below it when it fell.
/// </param>
/// <param name="ChangePercent">The same in percent of the price of 24 hours before: <c>1.5</c> is 1.5 percent.</param>
/// <param name="High">The highest price of the 24 hours.</param>
/// <param name="Low">The lowest price of the 24 hours.</param>
/// <param name="BaseVolume">How much was traded in the 24 hours, in the asset that is traded.</param>
/// <param name="QuoteVolume">The same in the asset that the symbol is priced in.</param>
/// <param name="Futures">
/// What the Futures market adds: the mark price, the index price, and the funding. It is null
/// on the Spot market, and until the exchange has said it.
/// </param>
/// <param name="Trend">
/// The closes of the newest closed candles of an hour, oldest first, <see cref="TrendCloses"/>
/// of them at the most: the day that the statistics are of, as a line. It is empty until they
/// were read, and for a symbol that is followed alone, whose screen has its candles.
/// </param>
/// <param name="At">
/// When the exchange said the statistics, by its own clock, where a stream said them, and when
/// the read was sent, by the clock of the service, where a call did.
/// </param>
public sealed record SymbolTicker(
    string Symbol,
    decimal LastPrice,
    decimal Change,
    decimal ChangePercent,
    decimal High,
    decimal Low,
    decimal BaseVolume,
    decimal QuoteVolume,
    FuturesTicker? Futures,
    IReadOnlyList<decimal> Trend,
    DateTimeOffset At)
{
    /// <summary>How many closes a trend holds at the most: those of a day, of an hour each.</summary>
    public const int TrendCloses = 24;
}

/// <summary>What the Futures market adds to the statistics of a symbol.</summary>
/// <param name="MarkPrice">The mark price, which the exchange values a position at and triggers its protective orders on (FR-BIN-F3).</param>
/// <param name="IndexPrice">The index price: what the asset trades at on the spot markets that the exchange weighs, which the mark price is held to.</param>
/// <param name="FundingRate">
/// The funding rate now, as a fraction: <c>0.0001</c> is 0.01 percent. Longs pay shorts when it
/// is above zero, and shorts pay longs when it is below.
/// </param>
/// <param name="NextFundingAt">When funding is next paid.</param>
/// <param name="At">When the exchange said them, by its own clock, on a stream, and when the read was sent, by the clock of the service, with a call.</param>
public sealed record FuturesTicker(decimal MarkPrice, decimal IndexPrice, decimal FundingRate, DateTimeOffset NextFundingAt, DateTimeOffset At);

/// <summary>One symbol in whole, as the watch holds it.</summary>
/// <param name="State">How its statistics are kept: see <see cref="MarketFeedState"/>.</param>
/// <param name="Ticker">Its statistics over the last 24 hours, with no trend, or null when nothing was heard of them.</param>
/// <param name="InProgress">
/// The candle that is in progress, of the length that is followed, as the exchange last said
/// it, or null when no stream says it: between the close of a candle and the first word of the
/// next, and wherever the streams are not there. It is never among the closed candles of
/// <see cref="IExchangeMarketData.GetCandlesAsync"/>.
/// </param>
/// <param name="Depth">The top of the order book as the exchange last said it, or null when no stream says it. An order book that is not said now is not shown as one.</param>
/// <param name="Trades">
/// The latest trades that the exchange said, newest first, <see cref="MostTrades"/> of them at
/// the most. There is none until a stream has said one, and none once no stream says them: a
/// list that has stopped is not shown as the latest.
/// </param>
public sealed record SymbolBoard(
    MarketFeedState State, SymbolTicker? Ticker, ExchangeCandle? InProgress, MarketDepth? Depth, IReadOnlyList<MarketTrade> Trades)
{
    /// <summary>How many trades are held at the most.</summary>
    public const int MostTrades = 24;
}

/// <summary>
/// How the watch keeps the statistics that it holds: which says how far a page can take them for
/// what the market is now, and never that they are something that they are not.
/// </summary>
public enum MarketFeedState
{
    /// <summary>Nothing was heard yet: nobody follows, or what follows began a moment ago.</summary>
    Starting,

    /// <summary>The exchange says them on a stream, as they change.</summary>
    Streaming,

    /// <summary>
    /// No stream says them now: they are read with calls, each second, while the limit on
    /// requests has room. The candle in progress, the order book, and the trades are not there.
    /// </summary>
    Polling,

    /// <summary>
    /// What is held is old: neither a stream nor a call has said anything for some seconds. Each
    /// figure says when it was said.
    /// </summary>
    Stale,

    /// <summary>
    /// Nothing is held, and nothing came: there is no stream and the calls gave nothing, or the
    /// symbol is none of the configuration file.
    /// </summary>
    NotAvailable,
}

/// <summary>What has changed of a symbol that is followed, since what follows was last told.</summary>
[Flags]
public enum SymbolChange
{
    /// <summary>Its statistics, or what the Futures market adds to them.</summary>
    Ticker = 1,

    /// <summary>Its candle in progress.</summary>
    Candle = 2,

    /// <summary>
    /// A candle has closed: the closed candles of <see cref="IExchangeMarketData.GetCandlesAsync"/>
    /// have one more, once the exchange gives it.
    /// </summary>
    CandleClosed = 4,

    /// <summary>The top of its order book.</summary>
    Depth = 8,

    /// <summary>Its latest trades.</summary>
    Trades = 16,

    /// <summary>How its statistics are kept: see <see cref="MarketFeedState"/>.</summary>
    State = 32,
}

/// <summary>
/// The top of the order book of a symbol: the best prices that are bid and asked, each with how
/// much rests there. They are the levels as the exchange has them, and none is put together
/// with another.
/// </summary>
/// <param name="Bids">The prices that buyers bid, best first: the highest price first.</param>
/// <param name="Asks">The prices that sellers ask, best first: the lowest price first.</param>
/// <param name="At">
/// When the exchange said it, by its own clock, where it says so, which it does on the Futures
/// market, and when it was heard, by the clock of the service, otherwise.
/// </param>
public sealed record MarketDepth(IReadOnlyList<DepthLevel> Bids, IReadOnlyList<DepthLevel> Asks, DateTimeOffset At)
{
    /// <summary>
    /// The best levels of each side as a page lists them: each with how much rests at it and at
    /// every better price of its side, the distance between the best bid and the best ask, and
    /// the share of the bids in what rests at the levels that are listed.
    /// </summary>
    /// <param name="levels">How many levels of each side are listed, at the most: 1 or more.</param>
    public DepthLadder Ladder(int levels)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(levels, 1);

        var bids = Rows(Bids, levels);
        var asks = Rows(Asks, levels);
        var bid = bids.Count > 0 ? bids[^1].Total : 0m;
        var ask = asks.Count > 0 ? asks[^1].Total : 0m;

        return new DepthLadder(
            bids,
            asks,
            Bids.Count > 0 && Asks.Count > 0 ? Asks[0].Price - Bids[0].Price : null,
            bid + ask > 0m ? bid / (bid + ask) : null);
    }

    private static IReadOnlyList<DepthRow> Rows(IReadOnlyList<DepthLevel> side, int levels)
    {
        var rows = new List<DepthRow>(Math.Min(levels, side.Count));
        var total = 0m;

        for (var index = 0; index < side.Count && index < levels; index++)
        {
            total += side[index].Quantity;
            rows.Add(new DepthRow(side[index].Price, side[index].Quantity, total));
        }

        return rows;
    }
}

/// <summary>One price of an order book, and how much rests there.</summary>
/// <param name="Price">The price.</param>
/// <param name="Quantity">How much rests at it, in the asset that is traded.</param>
public sealed record DepthLevel(decimal Price, decimal Quantity);

/// <summary>The top of an order book as a page lists it: see <see cref="MarketDepth.Ladder"/>.</summary>
/// <param name="Bids">The best bids, best first.</param>
/// <param name="Asks">The best asks, best first.</param>
/// <param name="Spread">The best ask less the best bid, or null when a side holds nothing.</param>
/// <param name="BidShare">
/// The share of the bids in what rests at the levels that are listed, from 0 to 1: above a half,
/// more rests on the side of the buyers. It is null when nothing rests at any of them.
/// </param>
public sealed record DepthLadder(IReadOnlyList<DepthRow> Bids, IReadOnlyList<DepthRow> Asks, decimal? Spread, decimal? BidShare);

/// <summary>One level of an order book as a page lists it.</summary>
/// <param name="Price">The price.</param>
/// <param name="Quantity">How much rests at it, in the asset that is traded.</param>
/// <param name="Total">How much rests at it and at every better price of its side.</param>
public sealed record DepthRow(decimal Price, decimal Quantity, decimal Total);

/// <summary>
/// A trade of the market, as the exchange says it: the executions of one order that took, at one
/// price, as one.
/// </summary>
/// <param name="FirstTradeId">The number that the exchange gave the first execution of it.</param>
/// <param name="LastTradeId">The number that the exchange gave the last execution of it.</param>
/// <param name="Price">The price.</param>
/// <param name="Quantity">How much was traded, in the asset that is traded.</param>
/// <param name="At">When it was traded, by the clock of the exchange.</param>
/// <param name="BuyerIsTaker">
/// Whether the buyer took: the order that bought was executed against one that rested. So the
/// trade lifted the price that was asked. Otherwise the seller took.
/// </param>
public sealed record MarketTrade(long FirstTradeId, long LastTradeId, decimal Price, decimal Quantity, DateTimeOffset At, bool BuyerIsTaker);
