using System.Globalization;
using System.Net;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Persistence;
using Ecnanib.Tests.Settings;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Time.Testing;
using Ecnanib.Tests.Markets;

namespace Ecnanib.Tests.ExchangeGateway;

/// <summary>
/// The application behind a Binance of the test's, with a server of the test's in place of
/// Binance's market streams, on a clock that only the test moves, and with a limit that has room
/// when the test says so. The file names the address of the streams of each market in each
/// environment as a folder of that server, so that a connection says where it was opened:
/// <c>/Spot-Live/stream?streams=…</c>.
/// </summary>
internal sealed class MarketWatchService : IDisposable
{
    public static readonly TimeSpan Second = TimeSpan.FromSeconds(1);

    /// <param name="streams">
    /// Which markets and environments the file names an address of the market streams for, when
    /// it is not all four: where it names none, there is no stream.
    /// </param>
    /// <param name="room">Whether a stand-in says if the limit has room. Without it, the limiter of the gateway does.</param>
    /// <param name="file">Further changes to the configuration file.</param>
    /// <param name="database">The database, when it is not the shared one of the test server.</param>
    public MarketWatchService(
        IReadOnlyList<(Market Market, TradingMode Mode)>? streams = null,
        bool room = true,
        Func<SettingsJson, SettingsJson>? file = null,
        TestDatabase? database = null)
    {
        var settings = (streams ?? BinanceCalls.Pairs).Aggregate(
            LoggedApplication.Settings(),
            (named, pair) => named.With($"Binance:{pair.Market}:{pair.Mode}:StreamUrl", Server.At($"{pair.Market}-{pair.Mode}")));

        Binance = new StandInSystem(request => Answer?.Invoke(request) ?? Documented(request));
        Application = Binance.Behind(
            ExchangeGatewayModule.HttpClientName,
            file?.Invoke(settings) ?? settings,
            services =>
            {
                services.AddSingleton<TimeProvider>(Clock);

                // Also where the file names no address of the streams: what the watch does then is tested here.
                services.AddSingleton<RealMarketStreams>();

                if (room)
                {
                    services.AddSingleton<IExchangeLimits>(Room);
                }
            },
            database);
        Watch = Application.Services.GetRequiredService<IExchangeMarketWatch>();
    }

    public FeedServer Server { get; } = new();

    public FakeTimeProvider Clock { get; } = new(BinanceCalls.Now);

    public StandInSystem Binance { get; }

    public LoggedApplication Application { get; }

    public IExchangeMarketWatch Watch { get; }

    public StandInRoom Room { get; } = new();

    /// <summary>What Binance answers a call with, when it is not what its documentation gives: null is that.</summary>
    public Func<HttpRequestMessage, HttpResponseMessage?>? Answer { get; set; }

    /// <summary>How many closed candles Binance gives of a length.</summary>
    public int ClosedCandles { get; set; } = 30;

    /// <summary>
    /// What Binance's documentation gives as the answer to a call. Candles are those of the
    /// length that the call asks for, as Binance has them when the clock shows what it shows.
    /// </summary>
    public HttpResponseMessage Documented(HttpRequestMessage request)
    {
        var path = request.RequestUri!.AbsolutePath;

        return StandInSystem.Json(
            HttpStatusCode.OK,
            path.EndsWith("/klines", StringComparison.Ordinal)
                ? BinanceCalls.CandlesAt(Clock.GetUtcNow(), BinanceCalls.IntervalOf(request), ClosedCandles)
                : BinanceCalls.AnswerTo(path));
    }

    /// <summary>The calls that reached Binance at a path, in the order they came.</summary>
    public IReadOnlyList<ReceivedCall> CallsTo(string path) => [.. Binance.Calls.Where(call => call.Address.AbsolutePath == path)];

    /// <summary>The connection that the server took at a path, once it has.</summary>
    public async Task<FeedSession> SessionAsync(string path, int number = 1)
    {
        await Wait.UntilAsync(
            () => Server.Sessions.Count(session => session.Path == path) >= number,
            $"connection {number} at {path}. There were those at: {string.Join(", ", Server.Sessions.Select(session => session.Path))}");

        return Server.Sessions.Where(session => session.Path == path).ElementAt(number - 1);
    }

    /// <summary>
    /// Moves the clock on, a second at a time, until something holds: what runs on the clock
    /// takes a moment of real time between two of its steps.
    /// </summary>
    public async Task AdvanceUntilAsync(Func<bool> holds, string what, int most = 150)
    {
        for (var seconds = 0; !holds(); seconds++)
        {
            Assert.True(seconds < most, $"The clock was moved on by {most} seconds, and this did not happen: {what}");

            Clock.Advance(Second);
            await Task.Delay(20, TestContext.Current.CancellationToken);
        }
    }

    /// <summary>Moves the clock on by so many seconds, one at a time, with a moment of real time after each.</summary>
    public async Task AdvanceAsync(int seconds)
    {
        for (var second = 0; second < seconds; second++)
        {
            Clock.Advance(Second);
            await Task.Delay(20, TestContext.Current.CancellationToken);
        }
    }

    public void Dispose()
    {
        Application.Dispose();
        Server.Dispose();
    }
}

/// <summary>Stands for the limiter, where a test says whether a limit has room.</summary>
internal sealed class StandInRoom : IExchangeLimits
{
    private readonly List<(Market Market, TradingMode Environment)> _asked = [];

    public bool Has { get; set; } = true;

    /// <summary>The markets and environments whose limit was asked about, in order.</summary>
    public IReadOnlyList<(Market Market, TradingMode Environment)> Asked
    {
        get
        {
            lock (_asked)
            {
                return [.. _asked];
            }
        }
    }

    public IReadOnlyList<ExchangeLimitUsage> Usage() => [];

    public bool HasRoom(Market market, TradingMode environment)
    {
        lock (_asked)
        {
            _asked.Add((market, environment));
        }

        return Has;
    }
}

/// <summary>What follows the market watch in a test, and keeps what it was told.</summary>
internal sealed class Told
{
    private readonly List<SymbolChange> _changes = [];

    /// <summary>What it was told, in order: of a market, nothing but that something changed.</summary>
    public IReadOnlyList<SymbolChange> Changes
    {
        get
        {
            lock (_changes)
            {
                return [.. _changes];
            }
        }
    }

    /// <summary>Everything that it was told, together.</summary>
    public SymbolChange All => Changes.Aggregate((SymbolChange)0, (all, change) => all | change);

    public void OfMarket() => OfSymbol(0);

    public void OfSymbol(SymbolChange change)
    {
        lock (_changes)
        {
            _changes.Add(change);
        }
    }

    public Task TimesAsync(int times) =>
        Wait.UntilAsync(() => Changes.Count >= times, $"what follows to be told {times} times. It was told {Changes.Count} times");
}

/// <summary>
/// What Binance says on its market streams, in the form that its documentation gives, and that
/// its streams sent when they were asked on 30 November 2026: each event beside the name of its
/// stream, as a connection that names several streams gets it.
/// </summary>
internal static class StreamSays
{
    /// <summary>When Binance says something, unless a test says otherwise: a moment before the clock of the application.</summary>
    public static readonly DateTimeOffset At = BinanceCalls.Now.AddMilliseconds(-37);

    /// <summary>An event beside the name of its stream.</summary>
    public static string On(string stream, string said) => $$"""{"stream":"{{stream}}","data":{{said}}}""";

    /// <summary>The statistics of a symbol of the Spot market over the last 24 hours, in which its price fell.</summary>
    public static string SpotTicker(string symbol = "BTCUSDT", string last = "104250.01000000", DateTimeOffset? at = null) =>
        On(
            $"{symbol.ToLowerInvariant()}@ticker",
            $$"""
            {"e":"24hrTicker","E":{{Ms(at ?? At)}},"s":"{{symbol}}","p":"-1250.99000000","P":"-1.186","w":"104880.25114211","x":"105501.00000000","c":"{{last}}","Q":"0.00420000","b":"104250.00000000","B":"1.52410000","a":"104250.01000000","A":"0.73150000","o":"105501.00000000","h":"106012.34000000","l":"103800.10000000","v":"15012.80199000","q":"1574543210.47110630","O":1794648600250,"C":1794735000250,"F":6924996598,"L":6928130988,"n":3134391}
            """);

    /// <summary>The same of the Futures market, in which its price rose.</summary>
    public static string FuturesTicker(string symbol = "BTCUSDT", string last = "104251.70", DateTimeOffset? at = null) =>
        On(
            $"{symbol.ToLowerInvariant()}@ticker",
            $$"""
            {"e":"24hrTicker","E":{{Ms(at ?? At)}},"s":"{{symbol}}","ps":"{{symbol}}","p":"1112.70","P":"1.079","w":"103433.28","c":"{{last}}","Q":"0.041","o":"103139.00","h":"104985.00","l":"102200.10","v":"139557.816","q":"14434878756.24","O":1794648600000,"C":1794735000113,"F":8353489934,"L":8356667124,"n":3176272,"st":1}
            """);

    /// <summary>The mark price of a symbol of the Futures market, with its index price and a funding rate at which shorts pay longs.</summary>
    public static string MarkPrice(string symbol = "BTCUSDT", string mark = "104250.64871234", DateTimeOffset? at = null) =>
        On(
            $"{symbol.ToLowerInvariant()}@markPrice@1s",
            $$"""
            {"e":"markPriceUpdate","E":{{Ms(at ?? At)}},"s":"{{symbol}}","p":"{{mark}}","ap":"104250.64871234","P":"104255.08400000","i":"104262.13871795","r":"-0.00003000","T":1794758400000,"st":1}
            """);

    /// <summary>
    /// The candle of a quarter of an hour that is in progress at <see cref="BinanceCalls.Now"/>,
    /// or the one that began so many candles later, as it stands, or as it closes.
    /// </summary>
    public static string Candle(string symbol = "BTCUSDT", string close = "104250.01000000", bool closed = false, int later = 0)
    {
        var opened = BinanceCalls.BeganAt(BinanceCalls.Now, CandleInterval.FifteenMinutes).AddMinutes(15 * later);

        return On(
            $"{symbol.ToLowerInvariant()}@kline_15m",
            $$"""
            {"e":"kline","E":{{Ms(At)}},"s":"{{symbol}}","k":{"t":{{Ms(opened)}},"T":{{Ms(opened.AddMinutes(15)) - 1}},"s":"{{symbol}}","i":"15m","f":6928111848,"L":6928130988,"o":"104301.50000000","c":"{{close}}","h":"104388.27000000","l":"104211.72000000","v":"98.92226000","n":19141,"x":{{(closed ? "true" : "false")}},"q":"5984865.74623640","V":"72.93925000","Q":"4412783.64101430","B":"0"} }
            """);
    }

    /// <summary>The candle that those messages are of, as the gateway gives it.</summary>
    public static ExchangeCandle CandleOf(decimal close = 104250.01m, int later = 0)
    {
        var opened = BinanceCalls.BeganAt(BinanceCalls.Now, CandleInterval.FifteenMinutes).AddMinutes(15 * later);

        return new ExchangeCandle(opened, opened.AddMinutes(15), 104301.5m, 104388.27m, 104211.72m, close, 98.92226m);
    }

    /// <summary>The top of the order book of a symbol of the Spot market: three prices of each side, of the ten that Binance says, and no time.</summary>
    public static string SpotDepth(string symbol = "BTCUSDT", string bestBid = "104250.00000000") =>
        On(
            $"{symbol.ToLowerInvariant()}@depth10",
            $$"""
            {"lastUpdateId":103931059539,"bids":[["{{bestBid}}","7.00187000"],["104249.99000000","0.00027000"],["104249.10000000","0.25000000"]],"asks":[["104250.01000000","1.13610000"],["104250.02000000","0.00090000"],["104251.24000000","0.50000000"]]}
            """);

    /// <summary>The same of the Futures market, which says when, and names the sides with a letter.</summary>
    public static string FuturesDepth(string symbol = "BTCUSDT", DateTimeOffset? at = null) =>
        On(
            $"{symbol.ToLowerInvariant()}@depth10@500ms",
            $$"""
            {"e":"depthUpdate","E":{{Ms(at ?? At)}},"T":{{Ms(at ?? At) - 2}},"s":"{{symbol}}","ps":"{{symbol}}","U":12277084175317,"u":12277084206531,"pu":12277084175294,"b":[["104251.60","1.759"],["104251.50","0.004"],["104251.40","0.051"]],"a":[["104251.70","6.850"],["104251.80","0.005"],["104251.90","0.001"]],"st":1}
            """);

    /// <summary>A trade of a symbol: on the Spot market as Binance says it there, and on the Futures market with what it adds.</summary>
    /// <param name="market">The market.</param>
    /// <param name="number">The number of its first execution. Its last is two later.</param>
    /// <param name="buyerRested">Whether the order of the buyer rested, which is when the seller took.</param>
    /// <param name="symbol">The symbol.</param>
    /// <param name="price">The price.</param>
    public static string Trade(Market market, long number, bool buyerRested = false, string symbol = "BTCUSDT", string price = "104250.01") =>
        On(
            $"{symbol.ToLowerInvariant()}@aggTrade",
            market == Market.Spot
                ? $$"""{"e":"aggTrade","E":{{Ms(At)}},"s":"{{symbol}}","a":4136104331,"p":"{{price}}","q":"0.00016000","f":{{number}},"l":{{number + 2}},"T":{{Ms(At) - 3}},"m":{{(buyerRested ? "true" : "false")}},"M":true}"""
                : $$"""{"e":"aggTrade","E":{{Ms(At)}},"a":3557154379,"s":"{{symbol}}","p":"{{price}}","q":"0.041","nq":"0.041","f":{{number}},"l":{{number + 2}},"T":{{Ms(At) - 3}},"m":{{(buyerRested ? "true" : "false")}},"st":1}""");

    private static long Ms(DateTimeOffset at) => at.ToUnixTimeMilliseconds();

    /// <summary>A number as JSON writes it, whatever the culture of the machine.</summary>
    public static string Number(decimal number) => number.ToString(CultureInfo.InvariantCulture);
}
