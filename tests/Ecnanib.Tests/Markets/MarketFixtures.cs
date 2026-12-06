using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;

namespace Ecnanib.Tests.Markets;

/// <summary>
/// What a test registers to have the application follow the market streams of Binance as it
/// does outside a test, when its file names no address of them: a test of what the watch does
/// without a stream. Every other test has a watch that hears nothing: see
/// <c>EcnanibApplicationFactory</c>.
/// </summary>
public sealed class RealMarketStreams;

/// <summary>
/// A market watch that hears nothing, and is followed by nobody: what the application of a
/// test has in place of the market streams of Binance, which no test reaches. A page says of
/// it what it says while no price is known.
/// </summary>
internal sealed class QuietMarketWatch : IExchangeMarketWatch
{
    public IDisposable FollowMarket(Market market, TradingMode mode, Action heard) => Nothing.Followed;

    public MarketBoard Board(Market market, TradingMode mode) => new(MarketFeedState.NotAvailable, []);

    public IDisposable FollowSymbol(Market market, TradingMode mode, string symbol, CandleInterval interval, Action<SymbolChange> heard) =>
        Nothing.Followed;

    public SymbolBoard? Symbol(Market market, TradingMode mode, string symbol, CandleInterval interval) => null;

    private sealed class Nothing : IDisposable
    {
        public static readonly Nothing Followed = new();

        public void Dispose()
        {
        }
    }
}

/// <summary>
/// A market watch in the hands of a test: it says what the test told it, and tells whoever
/// follows when the test says so. No test reaches Binance.
/// </summary>
internal sealed class StandInMarketWatch : IExchangeMarketWatch
{
    private readonly Lock _gate = new();
    private readonly Dictionary<(Market, TradingMode), MarketBoard> _boards = [];
    private readonly Dictionary<(Market, TradingMode, string, CandleInterval), SymbolBoard> _symbols = [];
    private readonly List<Follower> _followers = [];

    /// <summary>How many follow a market or a symbol at the moment.</summary>
    public int Followers
    {
        get
        {
            lock (_gate)
            {
                return _followers.Count;
            }
        }
    }

    /// <summary>How often a market was followed, by a page that was written or by a connection.</summary>
    public int Followed { get; private set; }

    /// <summary>What the watch holds of a market from now on, told to whoever follows it.</summary>
    public void Say(Market market, TradingMode mode, MarketBoard board)
    {
        Follower[] told;

        lock (_gate)
        {
            _boards[(market, mode)] = board;
            told = [.. _followers.Where(follower => follower.Symbol is null && follower.Market == market && follower.Mode == mode)];
        }

        foreach (var follower in told)
        {
            follower.Market_!();
        }
    }

    /// <summary>What the watch holds of a symbol from now on, told to whoever follows it with what changed.</summary>
    public void Say(Market market, TradingMode mode, string symbol, CandleInterval interval, SymbolBoard board, SymbolChange changed)
    {
        Follower[] told;

        lock (_gate)
        {
            _symbols[(market, mode, symbol, interval)] = board;
            told =
            [
                .. _followers.Where(follower =>
                    follower.Symbol == symbol && follower.Market == market && follower.Mode == mode && follower.Interval == interval),
            ];
        }

        foreach (var follower in told)
        {
            follower.Symbol_!(changed);
        }
    }

    public IDisposable FollowMarket(Market market, TradingMode mode, Action heard)
    {
        var follower = new Follower(this, market, mode, null, null, heard, null);

        lock (_gate)
        {
            _followers.Add(follower);
            Followed++;
        }

        return follower;
    }

    public MarketBoard Board(Market market, TradingMode mode)
    {
        lock (_gate)
        {
            return _boards.GetValueOrDefault((market, mode)) ?? new MarketBoard(MarketFeedState.Starting, []);
        }
    }

    public IDisposable FollowSymbol(Market market, TradingMode mode, string symbol, CandleInterval interval, Action<SymbolChange> heard)
    {
        var follower = new Follower(this, market, mode, symbol, interval, null, heard);

        lock (_gate)
        {
            _followers.Add(follower);
        }

        return follower;
    }

    public SymbolBoard? Symbol(Market market, TradingMode mode, string symbol, CandleInterval interval)
    {
        lock (_gate)
        {
            return _symbols.GetValueOrDefault((market, mode, symbol, interval));
        }
    }

    /// <summary>
    /// A watch that holds something of every market in both environments at a moment, for a
    /// test that looks at every screen: the statistics of three pairs, and of each pair the
    /// candle that is forming in every interval, the top of its order book, and its latest
    /// trades. The candle that is forming begins where <c>StandInMarketData.Rising</c> ends.
    /// </summary>
    public static StandInMarketWatch Seeded(DateTimeOffset at)
    {
        var watch = new StandInMarketWatch();
        (string Symbol, decimal Price, decimal Change)[] pairs = [("BTCUSDT", 100_250m, 1.54m), ("ETHUSDT", 1_672.25m, -1.63m), ("SOLUSDT", 84.66m, 0.4m)];

        foreach (var market in Enum.GetValues<Market>())
        {
            foreach (var mode in Enum.GetValues<TradingMode>())
            {
                var futures = market == Market.Futures;
                var tickers = pairs
                    .Where(pair => !futures || pair.Symbol == "BTCUSDT")
                    .Select(pair => Ticker(
                        pair.Symbol,
                        pair.Price,
                        pair.Change,
                        at.AddSeconds(-1),
                        quoteVolume: pair.Price * 12_000m,
                        futures: futures ? new FuturesTicker(pair.Price + 4m, pair.Price - 3m, 0.0001m, at.AddHours(7), at.AddSeconds(-1)) : null,
                        trend: [.. Enumerable.Range(0, SymbolTicker.TrendCloses).Select(hour => pair.Price * (1m - (pair.Change / 100m) + (pair.Change / 100m * hour / SymbolTicker.TrendCloses)))]))
                    .ToList();

                watch.Say(market, mode, new MarketBoard(MarketFeedState.Streaming, tickers));

                foreach (var ticker in tickers)
                {
                    foreach (var interval in Enum.GetValues<CandleInterval>())
                    {
                        var length = interval switch
                        {
                            CandleInterval.FifteenMinutes => TimeSpan.FromMinutes(15),
                            CandleInterval.OneHour => TimeSpan.FromHours(1),
                            CandleInterval.FourHours => TimeSpan.FromHours(4),
                            CandleInterval.OneDay => TimeSpan.FromDays(1),
                            _ => TimeSpan.FromDays(7),
                        };
                        var began = new DateTimeOffset(at.UtcTicks - (at.UtcTicks % length.Ticks), TimeSpan.Zero);
                        var step = ticker.LastPrice >= 1000m ? 0.5m : 0.01m;

                        watch.Say(
                            market,
                            mode,
                            ticker.Symbol,
                            interval,
                            new SymbolBoard(
                                MarketFeedState.Streaming,
                                ticker,
                                new ExchangeCandle(began, began + length, ticker.LastPrice - (8 * step), ticker.LastPrice + (5 * step), ticker.LastPrice - (11 * step), ticker.LastPrice, 7.25m),
                                new MarketDepth(
                                    [.. Enumerable.Range(1, 10).Select(level => new DepthLevel(ticker.LastPrice - (level * step), 0.12m * level))],
                                    [.. Enumerable.Range(1, 10).Select(level => new DepthLevel(ticker.LastPrice + (level * step), 0.09m * level))],
                                    at.AddSeconds(-1)),
                                [
                                    .. Enumerable.Range(0, SymbolBoard.MostTrades).Select(index => new MarketTrade(
                                        1000 - index,
                                        1000 - index,
                                        ticker.LastPrice + ((index % 5) - 2) * step,
                                        0.01m * (1 + (index % 7)),
                                        at.AddSeconds(-1 - (index * 3)),
                                        BuyerIsTaker: index % 3 != 0)),
                                ]),
                            SymbolChange.Ticker | SymbolChange.Candle | SymbolChange.Depth | SymbolChange.Trades);
                    }
                }
            }
        }

        return watch;
    }

    /// <summary>A ticker of a symbol, as Binance says the statistics of a day.</summary>
    public static SymbolTicker Ticker(
        string symbol,
        decimal lastPrice,
        decimal changePercent,
        DateTimeOffset at,
        decimal? high = null,
        decimal? low = null,
        decimal quoteVolume = 1_250_000_000m,
        FuturesTicker? futures = null,
        IReadOnlyList<decimal>? trend = null)
    {
        var before = lastPrice / (1m + changePercent / 100m);

        // To the places that the price is written with, as a symbol is quoted in steps of a price.
        var places = (decimal.GetBits(lastPrice / 1.000000000000000000000000000000m)[3] >> 16) & 0xFF;

        return new SymbolTicker(
            symbol,
            lastPrice,
            decimal.Round(lastPrice - before, places),
            changePercent,
            high ?? decimal.Round(lastPrice * 1.02m, places),
            low ?? decimal.Round(lastPrice * 0.97m, places),
            decimal.Round(quoteVolume / lastPrice, 3),
            quoteVolume,
            futures,
            trend ?? [before, (before + lastPrice) / 2m, lastPrice],
            at);
    }

    private sealed class Follower(
        StandInMarketWatch watch,
        Market market,
        TradingMode mode,
        string? symbol,
        CandleInterval? interval,
        Action? ofMarket,
        Action<SymbolChange>? ofSymbol) : IDisposable
    {
        public Market Market { get; } = market;

        public TradingMode Mode { get; } = mode;

        public string? Symbol { get; } = symbol;

        public CandleInterval? Interval { get; } = interval;

        public Action? Market_ { get; } = ofMarket;

        public Action<SymbolChange>? Symbol_ { get; } = ofSymbol;

        public void Dispose()
        {
            lock (watch._gate)
            {
                watch._followers.Remove(this);
            }
        }
    }
}
