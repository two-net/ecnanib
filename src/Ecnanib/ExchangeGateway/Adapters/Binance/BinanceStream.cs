using Ecnanib.Shared;

namespace Ecnanib.ExchangeGateway.Adapters.Binance;

/// <summary>
/// One market stream of Binance that the gateway reads: what it says, of which symbol, the name
/// that Binance gives it, and the route of the address that serves it. These are all of them,
/// and nothing outside this class can make one, so what the gateway can follow on a stream is
/// this list, as what it can call is that of <see cref="BinanceEndpoint"/>. See "Market streams"
/// in docs/exchange.md.
/// </summary>
/// <remarks>
/// <para>
/// A stream is named in the address that a connection is opened with:
/// <c>/stream?streams=btcusdt@ticker/btcusdt@aggTrade</c>. So a connection subscribes by its
/// address, and sends nothing. Binance then says each event with the name of its stream beside
/// it, which is how what is heard is told apart.
/// </para>
/// <para>
/// A symbol is in a name in small letters, which Binance requires. It is one of the
/// configuration file, in capital letters and digits, so a name holds nothing that an address
/// would have to encode, and no text of a caller.
/// </para>
/// </remarks>
internal sealed class BinanceStream
{
    /// <summary>How many prices of each side of an order book are read: the 10 best, of the 5, 10, or 20 that Binance gives.</summary>
    public const int DepthLevels = 10;

    /// <summary>
    /// How many streams one address names at the most. Binance takes 1024 on one connection.
    /// This is far fewer, so that an address stays short enough for whatever stands between.
    /// </summary>
    public const int MostInAnAddress = 100;

    private BinanceStream(BinanceStreamKind kind, Market market, string symbol, string name, BinanceStreamRoute route)
    {
        Kind = kind;
        Market = market;
        Symbol = symbol;
        Name = name;
        Route = route;
    }

    /// <summary>What the stream says.</summary>
    public BinanceStreamKind Kind { get; }

    /// <summary>The market whose address of the configuration file serves it.</summary>
    public Market Market { get; }

    /// <summary>The symbol that it is of, as the configuration file writes it.</summary>
    public string Symbol { get; }

    /// <summary>The name that Binance gives it, such as <c>btcusdt@ticker</c>.</summary>
    public string Name { get; }

    /// <summary>The route of the address that serves it.</summary>
    public BinanceStreamRoute Route { get; }

    /// <summary>
    /// The statistics of a symbol over the last 24 hours, which Binance says every second on
    /// the Spot market, and every two seconds on the Futures market.
    /// </summary>
    public static BinanceStream TickerOf(Market market, string symbol) =>
        new(BinanceStreamKind.Ticker, market, symbol, $"{Lower(symbol)}@ticker", Regular(market));

    /// <summary>
    /// The mark price of a symbol of the Futures market, with the index price, the funding rate,
    /// and the time of the next funding, every second. Binance says it every three seconds
    /// under the name without <c>@1s</c>.
    /// </summary>
    public static BinanceStream MarkPriceOf(string symbol) =>
        new(BinanceStreamKind.MarkPrice, Market.Futures, symbol, $"{Lower(symbol)}@markPrice@1s", BinanceStreamRoute.FuturesMarket);

    /// <summary>The candle in progress of a symbol, of one length, as it changes, and once more as it closes.</summary>
    public static BinanceStream CandleOf(Market market, string symbol, CandleInterval interval) =>
        new(BinanceStreamKind.Candle, market, symbol, $"{Lower(symbol)}@kline_{BinanceEndpoint.IntervalName(interval)}", Regular(market));

    /// <summary>
    /// The <see cref="DepthLevels"/> best prices of each side of the order book of a symbol, in
    /// whole with each message: every second on the Spot market, and every half second on the
    /// Futures market, where Binance serves the order book on a route of its own.
    /// </summary>
    public static BinanceStream DepthOf(Market market, string symbol) => market switch
    {
        Market.Spot => new(BinanceStreamKind.Depth, market, symbol, $"{Lower(symbol)}@depth{DepthLevels}", BinanceStreamRoute.Spot),
        Market.Futures => new(
            BinanceStreamKind.Depth, market, symbol, $"{Lower(symbol)}@depth{DepthLevels}@500ms", BinanceStreamRoute.FuturesPublic),
        _ => throw new ArgumentOutOfRangeException(nameof(market), market, null),
    };

    /// <summary>The trades of a symbol as they happen: the executions of one order that took, at one price, as one.</summary>
    public static BinanceStream TradesOf(Market market, string symbol) =>
        new(BinanceStreamKind.Trades, market, symbol, $"{Lower(symbol)}@aggTrade", Regular(market));

    /// <summary>
    /// The streams that the statistics of every symbol of a market are kept with: of each symbol
    /// its statistics, and on the Futures market its mark price with its funding as well.
    /// </summary>
    public static IReadOnlyList<BinanceStream> OfMarket(Market market, IEnumerable<string> symbols) =>
    [
        .. symbols.SelectMany(symbol => market == Market.Futures
            ? new[] { TickerOf(market, symbol), MarkPriceOf(symbol) }
            : [TickerOf(market, symbol)]),
    ];

    /// <summary>
    /// The streams that one symbol is kept with in whole: its statistics, its candle in progress
    /// of one length, the top of its order book, and its trades, and on the Futures market its
    /// mark price with its funding as well.
    /// </summary>
    public static IReadOnlyList<BinanceStream> OfSymbol(Market market, string symbol, CandleInterval interval) =>
    [
        TickerOf(market, symbol),
        .. market == Market.Futures ? [MarkPriceOf(symbol)] : Array.Empty<BinanceStream>(),
        CandleOf(market, symbol, interval),
        DepthOf(market, symbol),
        TradesOf(market, symbol),
    ];

    /// <summary>
    /// The addresses that streams are read at: one for the streams of each route, and one more
    /// for each <see cref="MostInAnAddress"/> of them. An address is that of the configuration
    /// file, the route, and the streams by their names:
    /// <c>wss://fstream.binance.com/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s</c>.
    /// In that form Binance says each event with the name of its stream.
    /// </summary>
    /// <param name="streams">The address of the market streams of a market in an environment, as the configuration file names it.</param>
    /// <param name="read">The streams, which are all of one market.</param>
    public static IReadOnlyList<(BinanceStreamRoute Route, Uri Address, IReadOnlyList<BinanceStream> Streams)> AddressesOf(
        Uri streams, IReadOnlyList<BinanceStream> read)
    {
        var under = streams.AbsoluteUri.TrimEnd('/');

        return
        [
            .. from route in read.Select(stream => stream.Route).Distinct()
               from named in read.Where(stream => stream.Route == route).Chunk(MostInAnAddress)
               select (
                   route,
                   new Uri($"{under}{route.Path}/stream?streams={string.Join('/', named.Select(stream => stream.Name))}"),
                   (IReadOnlyList<BinanceStream>)named),
        ];
    }

    /// <summary>The route that serves what is no order book: the one address of the Spot market, and the regular market data of the Futures market.</summary>
    private static BinanceStreamRoute Regular(Market market) => market switch
    {
        Market.Spot => BinanceStreamRoute.Spot,
        Market.Futures => BinanceStreamRoute.FuturesMarket,
        _ => throw new ArgumentOutOfRangeException(nameof(market), market, null),
    };

    private static string Lower(string symbol) => symbol.ToLowerInvariant();
}

/// <summary>What a market stream says.</summary>
internal enum BinanceStreamKind
{
    /// <summary>The statistics of a symbol over the last 24 hours.</summary>
    Ticker,

    /// <summary>The mark price of a symbol of the Futures market, with its index price and its funding.</summary>
    MarkPrice,

    /// <summary>The candle in progress of a symbol.</summary>
    Candle,

    /// <summary>The top of the order book of a symbol.</summary>
    Depth,

    /// <summary>The trades of a symbol.</summary>
    Trades,
}

/// <summary>
/// The part of the address of the market streams that serves a kind of stream. The Spot market
/// serves every stream at one address. The Futures market has served its streams on routes
/// since March 2026: the order book under <c>/public</c>, and the rest of the market data under
/// <c>/market</c>. A stream that is asked for on the route of the other is not said, and
/// Binance says nothing of that either, so the route of a stream is a part of what it is.
/// </summary>
internal sealed class BinanceStreamRoute
{
    /// <summary>The one address of the Spot market, which has no routes.</summary>
    public static readonly BinanceStreamRoute Spot = new("all streams", string.Empty);

    /// <summary>The regular market data of the Futures market: statistics, mark prices, candles, and trades.</summary>
    public static readonly BinanceStreamRoute FuturesMarket = new("market data", "/market");

    /// <summary>The order book of the Futures market, which Binance calls its high-frequency public data.</summary>
    public static readonly BinanceStreamRoute FuturesPublic = new("the order book", "/public");

    private BinanceStreamRoute(string name, string path)
    {
        Name = name;
        Path = path;
    }

    /// <summary>What the route serves, in words for the log.</summary>
    public string Name { get; }

    /// <summary>What it adds to the address of the configuration file, or nothing.</summary>
    public string Path { get; }
}
