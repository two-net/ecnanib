using Ecnanib.ExchangeGateway;
using Ecnanib.Platform.Logging;
using Ecnanib.Shared;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Persistence;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.ExchangeGateway;

/// <summary>
/// Prices update in the UI within 2 seconds (FR-NTF-2): what a page shows of the market is said
/// by Binance on its market streams, on one connection for everyone who follows the same
/// (FR-BIN-3), which is opened with the first that follows and closed a minute after the last
/// has gone. What follows is told at most every half second. Where no stream says the
/// statistics, they are read with calls, while the limit has room (FR-BIN-4), and what only a
/// stream says is not there, and is not made up. See "Market streams" in docs/exchange.md.
/// </summary>
/// <remarks>
/// A server of the test's stands in Binance's place, and the clock is the test's, with the
/// timers that run on it: a second passes when a test says so.
/// </remarks>
public class MarketWatchTests
{
    private const string Area = "Ecnanib.ExchangeGateway.Adapters.Binance.BinanceMarketStreams";
    private const string Symbol = MarketService.Symbol;

    private const string SpotTickerPath = "/api/v3/ticker/24hr";
    private const string FuturesTickerPath = "/fapi/v1/ticker/24hr";
    private const string MarkPath = "/fapi/v1/premiumIndex";
    private const string SpotCandlesPath = "/api/v3/klines";

    // The addresses that the gateway opens: that of the configuration file, the route of the
    // Futures market, and the streams by the names that Binance gives them.
    private const string SpotMarket = "/Spot-Live/stream?streams=btcusdt@ticker/solusdt@ticker";
    private const string FuturesMarket =
        "/Futures-Demo/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s/solusdt@ticker/solusdt@markPrice@1s";
    private const string SpotSymbol = "/Spot-Live/stream?streams=btcusdt@ticker/btcusdt@kline_15m/btcusdt@depth10/btcusdt@aggTrade";
    private const string FuturesSymbolMarket =
        "/Futures-Demo/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s/btcusdt@kline_15m/btcusdt@aggTrade";
    private const string FuturesSymbolBook = "/Futures-Demo/public/stream?streams=btcusdt@depth10@500ms";

    private static readonly DateTimeOffset NextFunding = new(2026, 11, 15, 16, 0, 0, TimeSpan.Zero);

    [Fact]
    public async Task The_symbols_of_a_market_are_followed_on_one_connection_for_everyone_who_follows_them()
    {
        using var service = new MarketWatchService();
        var one = new Told();
        var another = new Told();

        // Nobody follows yet: nothing is held, and nothing is opened.
        Assert.Equal(MarketFeedState.Starting, service.Watch.Board(Market.Spot, TradingMode.Live).State);
        Assert.Empty(service.Watch.Board(Market.Spot, TradingMode.Live).Tickers);

        using var first = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, one.OfMarket);
        using var second = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, another.OfMarket);

        // Two pages show the market, and there is one connection: at the address of the file,
        // with the statistics of every symbol of the file named in it.
        var session = await service.SessionAsync(SpotMarket);

        Assert.Equal(MarketFeedState.Starting, service.Watch.Board(Market.Spot, TradingMode.Live).State);
        Assert.Empty(one.Changes);

        await session.SayAsync(StreamSays.SpotTicker());
        await one.TimesAsync(1);
        await another.TimesAsync(1);

        // Both are told, and read the same from memory.
        var board = service.Watch.Board(Market.Spot, TradingMode.Live);
        var ticker = Assert.Single(board.Tickers);

        Assert.Equal(MarketFeedState.Streaming, board.State);
        Assert.Equal(
            new SymbolTicker(
                Symbol,
                LastPrice: 104250.01m,
                Change: -1250.99m,
                ChangePercent: -1.186m,
                High: 106012.34m,
                Low: 103800.1m,
                BaseVolume: 15012.80199m,
                QuoteVolume: 1574543210.4711063m,
                Futures: null,
                Trend: ticker.Trend,
                At: StreamSays.At),
            ticker);
        Assert.Empty(ticker.Trend);

        // The streams are named in the address, and nothing is ever sent on the connection. No
        // call was made: a stream costs nothing of the limit on requests.
        Assert.Empty(session.Received);
        Assert.Single(service.Server.Sessions);
        Assert.Empty(service.Binance.Calls);

        // Another environment is a market of its own, which nobody follows.
        Assert.Empty(service.Watch.Board(Market.Spot, TradingMode.Demo).Tickers);
    }

    [Fact]
    public async Task On_the_Futures_market_the_mark_price_and_the_funding_come_with_the_statistics()
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowMarket(Market.Futures, TradingMode.Demo, () => { });

        // On the route of the regular market data, with the mark price of each symbol beside its statistics.
        var session = await service.SessionAsync(FuturesMarket);

        await session.SayAsync(StreamSays.FuturesTicker());
        await session.SayAsync(StreamSays.MarkPrice());
        await session.SayAsync(StreamSays.MarkPrice("SOLUSDT", "151.20000000"));
        await Wait.UntilAsync(
            () => service.Watch.Board(Market.Futures, TradingMode.Demo).Tickers is [{ Futures: not null }],
            "the mark price to be heard");

        // The symbol whose statistics were said, with its mark price, the index price, the
        // funding rate, and the time of the next funding. A mark price alone is no ticker.
        var board = service.Watch.Board(Market.Futures, TradingMode.Demo);
        var ticker = Assert.Single(board.Tickers);

        Assert.Equal(MarketFeedState.Streaming, board.State);
        Assert.Equal((Symbol, 104251.7m, 1112.7m, 1.079m), (ticker.Symbol, ticker.LastPrice, ticker.Change, ticker.ChangePercent));
        Assert.Equal(new FuturesTicker(104250.64871234m, 104262.13871795m, -0.00003m, NextFunding, StreamSays.At), ticker.Futures);

        // The order book of a market is not followed: there is no connection on its route.
        Assert.Single(service.Server.Sessions);
        Assert.Empty(session.Received);
    }

    [Theory]
    [InlineData(Market.Spot)]
    [InlineData(Market.Futures)]
    public async Task A_symbol_is_followed_in_whole_on_the_routes_that_serve_it(Market market)
    {
        using var service = new MarketWatchService();
        var mode = market == Market.Spot ? TradingMode.Live : TradingMode.Demo;
        var told = new Told();

        Assert.Null(service.Watch.Symbol(market, mode, Symbol, CandleInterval.FifteenMinutes));

        using var following = service.Watch.FollowSymbol(market, mode, Symbol, CandleInterval.FifteenMinutes, told.OfSymbol);

        if (market == Market.Spot)
        {
            // The Spot market serves every stream at one address.
            var session = await service.SessionAsync(SpotSymbol);

            await session.SayAsync(StreamSays.SpotTicker());
            await session.SayAsync(StreamSays.Candle());
            await session.SayAsync(StreamSays.SpotDepth());
            await session.SayAsync(StreamSays.Trade(market, 6928130987));
        }
        else
        {
            // The Futures market serves the order book on a route of its own.
            var regular = await service.SessionAsync(FuturesSymbolMarket);
            var book = await service.SessionAsync(FuturesSymbolBook);

            await regular.SayAsync(StreamSays.FuturesTicker());

            // Each connection is read by itself, so what is said on one may be heard after
            // what is said later on the other. The statistics are to be the first thing that
            // is heard: the rest is said when what follows has been told of them.
            await told.TimesAsync(1);

            await regular.SayAsync(StreamSays.MarkPrice());
            await regular.SayAsync(StreamSays.Candle());
            await regular.SayAsync(StreamSays.Trade(market, 6928130987));
            await book.SayAsync(StreamSays.FuturesDepth());
        }

        await Wait.UntilAsync(
            () => service.Watch.Symbol(market, mode, Symbol, CandleInterval.FifteenMinutes)
                is { Ticker: not null, InProgress: not null, Depth: not null, Trades.Count: 1 } heard
                && (market == Market.Spot || heard.Ticker.Futures is not null),
            "everything that was said to be heard");

        var board = service.Watch.Symbol(market, mode, Symbol, CandleInterval.FifteenMinutes)!;

        Assert.Equal(MarketFeedState.Streaming, board.State);
        Assert.Equal(Symbol, board.Ticker!.Symbol);
        Assert.Equal(market == Market.Futures, board.Ticker.Futures is not null);
        Assert.Equal(StreamSays.CandleOf(), board.InProgress);
        Assert.Equal(3, board.Depth!.Bids.Count);
        Assert.Equal(6928130987, Assert.Single(board.Trades).FirstTradeId);

        // A symbol that is followed alone has no trend: its screen has its candles.
        Assert.Empty(board.Ticker.Trend);

        // Nothing is sent on any of the connections, and no call was made.
        Assert.Equal(market == Market.Spot ? 1 : 2, service.Server.Sessions.Count);
        Assert.All(service.Server.Sessions, session => Assert.Empty(session.Received));
        Assert.Empty(service.Binance.Calls);

        // What follows was told the first thing that was heard at once, and a candle of
        // another length is another thing to follow.
        Assert.Equal(SymbolChange.Ticker | SymbolChange.State, told.Changes[0]);
        Assert.Null(service.Watch.Symbol(market, mode, Symbol, CandleInterval.OneHour));
    }

    [Fact]
    public async Task What_follows_is_told_at_most_every_half_second_with_everything_that_changed_since()
    {
        using var service = new MarketWatchService();
        var told = new Told();
        using var following = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, told.OfSymbol);
        var session = await service.SessionAsync(SpotSymbol);

        // The first thing that is heard is told at once, with how the statistics are kept now.
        await session.SayAsync(StreamSays.SpotTicker());
        await told.TimesAsync(1);

        Assert.Equal([SymbolChange.Ticker | SymbolChange.State], told.Changes);

        // Binance says a trade as it happens, which is many times a second. Whatever is heard
        // within the half second is told once, when the half second is over.
        for (var trade = 0; trade < 5; trade++)
        {
            await session.SayAsync(StreamSays.Trade(Market.Spot, 100 + (10 * trade)));
        }

        await session.SayAsync(StreamSays.SpotDepth());
        await session.SayAsync(StreamSays.Candle());
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)
                is { Depth: not null, InProgress: not null, Trades.Count: 5 },
            "what was said to be heard");

        Assert.Single(told.Changes);

        service.Clock.Advance(TimeSpan.FromMilliseconds(499));
        await Task.Delay(100, TestContext.Current.CancellationToken);

        Assert.Single(told.Changes);

        service.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await told.TimesAsync(2);

        Assert.Equal(SymbolChange.Trades | SymbolChange.Depth | SymbolChange.Candle, told.Changes[1]);

        // And nothing is told while nothing changes.
        await service.AdvanceAsync(3);

        Assert.Equal(2, told.Changes.Count);
        Assert.Empty(service.Binance.Calls);
    }

    [Fact]
    public async Task What_begins_to_follow_is_told_what_the_watch_holds_at_once_and_opens_no_connection()
    {
        using var service = new MarketWatchService();
        using var first = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, _ => { });
        using var market = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });
        var ofSymbol = await service.SessionAsync(SpotSymbol);
        var ofMarket = await service.SessionAsync(SpotMarket);

        await ofSymbol.SayAsync(StreamSays.SpotTicker());
        await ofSymbol.SayAsync(StreamSays.SpotDepth());
        await ofMarket.SayAsync(StreamSays.SpotTicker());
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes) is { Ticker: not null, Depth: not null }
                && service.Watch.Board(Market.Spot, TradingMode.Live).Tickers.Count == 1,
            "what was said to be heard");

        // A page that opens later is told at once, of what there is, and reads it from memory.
        var late = new Told();
        using var later = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, late.OfSymbol);

        Assert.Equal([SymbolChange.Ticker | SymbolChange.Depth | SymbolChange.State], late.Changes);

        var lateOfMarket = new Told();
        using var laterOfMarket = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, lateOfMarket.OfMarket);

        Assert.Single(lateOfMarket.Changes);

        // The symbol and the market are each followed once, whoever follows.
        Assert.Equal(2, service.Server.Sessions.Count);
    }

    [Fact]
    public async Task The_connection_stays_for_a_minute_after_the_last_that_followed_has_gone_and_is_closed_then()
    {
        using var service = new MarketWatchService();
        var following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });
        var session = await service.SessionAsync(SpotMarket);

        await session.SayAsync(StreamSays.SpotTicker());
        await Wait.UntilAsync(() => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers.Count == 1, "the statistics to be heard");

        // A page is left, and the next one follows half a minute later: it finds the
        // connection there, and what was heard on it.
        following.Dispose();
        await service.AdvanceAsync(30);

        Assert.False(session.Ended.IsCompleted);

        var next = new Told();
        following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, next.OfMarket);

        Assert.Single(next.Changes);
        Assert.Single(service.Server.Sessions);

        await session.SayAsync(StreamSays.SpotTicker(last: "104300.00000000"));
        await Wait.UntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers is [{ LastPrice: 104300m }], "the next statistics to be heard");

        // Nobody follows any more. For a minute less a second, the connection stays.
        following.Dispose();
        await service.AdvanceAsync(59);

        Assert.False(session.Ended.IsCompleted);
        Assert.Single(service.Watch.Board(Market.Spot, TradingMode.Live).Tickers);

        // Then it is closed, and nothing is held.
        await service.AdvanceUntilAsync(() => session.Ended.IsCompleted, "the connection to be closed", most: 5);
        await Wait.UntilAsync(
            () => service.Application.Events().Any(written => written.Area == Area && written.Text("StreamEnd") == "NotFollowed"),
            "the end of the connection to be said");

        Assert.Empty(service.Watch.Board(Market.Spot, TradingMode.Live).Tickers);
        Assert.Equal(MarketFeedState.Starting, service.Watch.Board(Market.Spot, TradingMode.Live).State);

        // It is not opened again by itself, and nothing was read with calls for nobody.
        await service.AdvanceAsync(5);

        Assert.Single(service.Server.Sessions);
        Assert.Empty(service.Binance.Calls);

        // Whoever follows next begins anew.
        using var anew = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });

        await service.SessionAsync(SpotMarket, number: 2);
    }

    [Fact]
    public async Task Where_the_file_names_no_address_of_the_streams_the_statistics_are_read_with_calls_each_second_while_the_limit_has_room()
    {
        using var service = new MarketWatchService(streams: []);
        var told = new Told();
        using var following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, told.OfMarket);

        // At once: the statistics of each symbol of the file, with one call each, at the
        // address of the market in the environment.
        await told.TimesAsync(1);

        Assert.Equal(
            ["BTCUSDT", "SOLUSDT"],
            service.CallsTo(SpotTickerPath).Select(call => Assert.Single(call.Query).Value).Order(StringComparer.Ordinal));
        Assert.All(service.Binance.Calls, call => Assert.Equal(BinanceCalls.HostOf(Market.Spot, TradingMode.Live), call.Address.Host));

        var board = service.Watch.Board(Market.Spot, TradingMode.Live);

        Assert.Equal(MarketFeedState.Polling, board.State);
        Assert.Equal(["BTCUSDT", "SOLUSDT"], board.Tickers.Select(ticker => ticker.Symbol));
        Assert.All(board.Tickers, ticker => Assert.Equal((104250.01m, -1.186m, BinanceCalls.Now), (ticker.LastPrice, ticker.ChangePercent, ticker.At)));
        Assert.Empty(service.Server.Sessions);

        // Nothing is asked before the second is over, and the same when it is.
        await Task.Delay(100, TestContext.Current.CancellationToken);
        service.Clock.Advance(TimeSpan.FromMilliseconds(999));
        await Task.Delay(100, TestContext.Current.CancellationToken);

        Assert.Equal(2, service.CallsTo(SpotTickerPath).Count);

        service.Clock.Advance(TimeSpan.FromMilliseconds(1));
        await Wait.UntilAsync(() => service.CallsTo(SpotTickerPath).Count == 4, "the statistics to be read again");
        await told.TimesAsync(2);

        Assert.Equal(BinanceCalls.Now + MarketWatchService.Second, service.Watch.Board(Market.Spot, TradingMode.Live).Tickers[0].At);

        // What places and protects orders needs the room: the pages wait, and what they have
        // is of the moment for a few seconds.
        service.Room.Has = false;
        await service.AdvanceAsync(5);

        Assert.Equal(4, service.CallsTo(SpotTickerPath).Count);
        Assert.Equal(MarketFeedState.Polling, service.Watch.Board(Market.Spot, TradingMode.Live).State);

        // Then it is old, which is said, and each figure says when it was read.
        await service.AdvanceUntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live).State == MarketFeedState.Stale, "the statistics to be old", most: 10);
        await told.TimesAsync(3);

        Assert.Equal(4, service.CallsTo(SpotTickerPath).Count);
        Assert.Equal(BinanceCalls.Now + MarketWatchService.Second, service.Watch.Board(Market.Spot, TradingMode.Live).Tickers[0].At);

        // With room again, the next second reads.
        service.Room.Has = true;
        service.Clock.Advance(MarketWatchService.Second);
        await Wait.UntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live).State == MarketFeedState.Polling, "the statistics to be read again");

        Assert.Equal(6, service.CallsTo(SpotTickerPath).Count);

        // The watch asked about the limit of the market and the environment that it follows.
        Assert.NotEmpty(service.Room.Asked);
        Assert.All(service.Room.Asked, asked => Assert.Equal((Market.Spot, TradingMode.Live), asked));
    }

    [Fact]
    public async Task On_the_Futures_market_the_calls_read_the_mark_price_and_the_funding_as_well_and_what_only_a_stream_says_is_not_there()
    {
        using var service = new MarketWatchService(streams: []);
        var told = new Told();
        using var following = service.Watch.FollowSymbol(Market.Futures, TradingMode.Demo, Symbol, CandleInterval.OneHour, told.OfSymbol);

        await told.TimesAsync(1);

        var board = service.Watch.Symbol(Market.Futures, TradingMode.Demo, Symbol, CandleInterval.OneHour)!;

        Assert.Equal(MarketFeedState.Polling, board.State);
        Assert.Equal((104251.7m, 1.079m, BinanceCalls.Now), (board.Ticker!.LastPrice, board.Ticker.ChangePercent, board.Ticker.At));
        Assert.Equal(new FuturesTicker(104250.64871234m, 104262.13871795m, -0.00003m, NextFunding, BinanceCalls.Now), board.Ticker.Futures);

        // The candle in progress, the order book, and the trades have no call: they are not
        // there, and nothing stands in for them.
        Assert.Null(board.InProgress);
        Assert.Null(board.Depth);
        Assert.Empty(board.Trades);
        Assert.Equal([SymbolChange.Ticker | SymbolChange.State], told.Changes);

        // One call for the statistics and one for the mark price, of the one symbol, and no
        // candles: a symbol that is followed alone has no trend.
        Assert.Equal(
            [$"{BinanceCalls.AddressOf(Market.Futures, TradingMode.Demo)}{MarkPath}", $"{BinanceCalls.AddressOf(Market.Futures, TradingMode.Demo)}{FuturesTickerPath}"],
            service.Binance.Calls.Select(call => call.Endpoint).Order(StringComparer.Ordinal));
        Assert.All(service.Binance.Calls, call => Assert.Equal([("symbol", Symbol)], call.Query));
    }

    [Fact]
    public async Task When_a_stream_ends_what_only_it_said_is_let_go_of_and_the_statistics_are_read_with_calls_until_it_is_open_again()
    {
        using var service = new MarketWatchService();
        var told = new Told();
        using var following = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, told.OfSymbol);
        var session = await service.SessionAsync(SpotSymbol);

        await session.SayAsync(StreamSays.SpotTicker());
        await session.SayAsync(StreamSays.Candle());
        await session.SayAsync(StreamSays.SpotDepth());
        await session.SayAsync(StreamSays.Trade(Market.Spot, 100));
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)
                is { Ticker: not null, InProgress: not null, Depth: not null, Trades.Count: 1 },
            "what was said to be heard");

        // The connection breaks. An order book that nothing says now is not shown as one, and
        // neither is a candle in progress, or a list of trades that has stopped.
        session.Break();
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)
                is { InProgress: null, Depth: null, Trades.Count: 0 },
            "what only the stream said to be let go of");

        // The statistics stay, with when they were said, and are read with calls from here on.
        var broken = service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!;

        Assert.Equal(MarketFeedState.Polling, broken.State);
        Assert.Equal((104250.01m, StreamSays.At), (broken.Ticker!.LastPrice, broken.Ticker.At));
        Assert.Empty(service.Binance.Calls);

        // A second later the connection is opened anew, at the same address, and the
        // statistics were read with a call meanwhile.
        await service.AdvanceUntilAsync(() => service.Server.Sessions.Count == 2, "the connection to be opened anew", most: 5);
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Ticker!.At > StreamSays.At,
            "the statistics to be read with a call");

        var again = await service.SessionAsync(SpotSymbol, number: 2);

        await Task.Delay(100, TestContext.Current.CancellationToken);

        Assert.NotEmpty(service.CallsTo(SpotTickerPath));
        Assert.All(service.Binance.Calls, call => Assert.Equal(SpotTickerPath, call.Address.AbsolutePath));

        // Binance says the statistics on it again, and no call is made any more.
        await again.SayAsync(StreamSays.SpotTicker(last: "104300.00000000"));
        await again.SayAsync(StreamSays.SpotDepth());
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)
                is { State: MarketFeedState.Streaming, Ticker.LastPrice: 104300m, Depth: not null },
            "the stream to say the statistics again");

        var calls = service.Binance.Calls.Count;
        await service.AdvanceAsync(3);

        Assert.Equal(calls, service.Binance.Calls.Count);

        // What follows was told that the order book went, and how the statistics are kept.
        Assert.True(told.All.HasFlag(SymbolChange.Depth | SymbolChange.Candle | SymbolChange.Trades | SymbolChange.State));

        // The end of the connection is said, with its host and its route, and that it is open again.
        var ended = Assert.Single(service.Application.Events(), written => written.Area == Area && written.Has("StreamEnd"));

        Assert.Equal(("Warning", "Broken", "127.0.0.1", "BTCUSDT 15m"), (ended.Level, ended.Text("StreamEnd"), ended.Text("Host"), ended.Text("Watched")));
        Assert.Equal(2, service.Application.Events().Count(written => written.Area == Area && written.Template.Contains("are open", StringComparison.Ordinal)));
    }

    [Theory]
    [InlineData(429, "Throttled")]
    [InlineData(418, "Banned")]
    public async Task A_connection_that_Binance_refuses_with_its_signal_of_too_many_holds_the_calls_and_nothing_is_opened_while_they_are_held(
        int status, string reason)
    {
        // With the limiter of the gateway, which every call to Binance passes (FR-BIN-4).
        using var service = new MarketWatchService(room: false);
        var limits = service.Application.Services.GetRequiredService<IExchangeLimits>();
        service.Server.Refuses = status;

        using var following = service.Watch.FollowMarket(Market.Futures, TradingMode.Live, () => { });

        // Binance counts its limits against the address of the service: the limiter hears of
        // the signal, and sends nothing on that limit for a while.
        await Wait.UntilAsync(
            () => limits.Usage().Single(usage => usage is { Name: "Futures", Environment: TradingMode.Live }).HeldUntil is not null,
            "the limiter to hear of the signal");

        Assert.All(
            limits.Usage().Where(usage => usage is not { Name: "Futures", Environment: TradingMode.Live }), usage => Assert.Null(usage.HeldUntil));

        // While the limit is held, no connection is tried, and no call is sent in its place.
        await service.AdvanceAsync(8);

        Assert.Equal(1, service.Server.Refusals);
        Assert.Empty(service.Binance.Calls);
        Assert.Equal(MarketFeedState.Starting, service.Watch.Board(Market.Futures, TradingMode.Live).State);

        // That it could not be opened is said once, and not with every attempt.
        var said = Assert.Single(
            service.Application.Events(),
            written => written.Area == Area && written.Template.Contains("could not be opened", StringComparison.Ordinal));

        Assert.Equal(("Warning", reason, "Futures", "Live"), (said.Level, said.Text("Reason"), said.Text("Market"), said.Text("Environment")));
    }

    [Fact]
    public async Task A_symbol_that_the_file_does_not_list_is_followed_with_nothing_which_is_said_once()
    {
        using var service = new MarketWatchService();
        var told = new Told();

        // A position keeps its symbol, also when the file no longer lists it.
        using var gone = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, "DOGEUSDT", CandleInterval.OneHour, told.OfSymbol);
        using var again = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, "DOGEUSDT", CandleInterval.OneHour, _ => { });

        await told.TimesAsync(1);
        await service.AdvanceAsync(3);

        // Nothing of it is asked of Binance, on a stream or with a call: no text of a caller
        // reaches it. What follows is told that there is nothing, and not left to wait.
        var board = service.Watch.Symbol(Market.Spot, TradingMode.Live, "DOGEUSDT", CandleInterval.OneHour)!;

        Assert.Equal(MarketFeedState.NotAvailable, board.State);
        Assert.Null(board.Ticker);
        Assert.Null(board.Depth);
        Assert.Empty(board.Trades);
        Assert.Equal([SymbolChange.State], told.Changes);
        Assert.Empty(service.Server.Sessions);
        Assert.Empty(service.Binance.Calls);

        var said = Assert.Single(service.Application.Events(), written => written.Area == Area && written.Level == "Warning");

        Assert.Equal("DOGEUSDT", said.Text("Symbol"));
    }

    [Fact]
    public void What_is_no_market_no_environment_and_no_length_of_a_candle_ends_with_an_error_and_follows_nothing()
    {
        using var service = new MarketWatchService();

        Assert.Throws<ArgumentOutOfRangeException>(() => service.Watch.FollowMarket((Market)7, TradingMode.Live, () => { }));
        Assert.Throws<ArgumentOutOfRangeException>(() => service.Watch.FollowMarket(Market.Spot, (TradingMode)7, () => { }));
        Assert.Throws<ArgumentOutOfRangeException>(() => service.Watch.Board(Market.Futures, (TradingMode)7));
        Assert.Throws<ArgumentOutOfRangeException>(
            () => service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, (CandleInterval)7, _ => { }));
        Assert.Throws<ArgumentOutOfRangeException>(
            () => service.Watch.FollowSymbol((Market)7, TradingMode.Live, Symbol, CandleInterval.OneHour, _ => { }));
        Assert.Throws<ArgumentException>(() => service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, string.Empty, CandleInterval.OneHour, _ => { }));
        Assert.Throws<ArgumentNullException>(() => service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.OneHour, null!));
        Assert.Throws<ArgumentNullException>(() => service.Watch.FollowMarket(Market.Spot, TradingMode.Live, null!));

        Assert.Empty(service.Server.Sessions);
        Assert.Empty(service.Binance.Calls);
    }

    [Fact]
    public async Task What_follows_and_fails_keeps_what_is_heard_from_nobody_else()
    {
        using var service = new MarketWatchService();
        var stays = new Told();
        using var failing = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => throw new InvalidOperationException("The page is gone."));
        using var staying = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, stays.OfMarket);
        var session = await service.SessionAsync(SpotMarket);

        await session.SayAsync(StreamSays.SpotTicker());
        await stays.TimesAsync(1);

        service.Clock.Advance(MarketWatchService.Second);
        await session.SayAsync(StreamSays.SpotTicker(last: "104300.00000000"));
        await stays.TimesAsync(2);

        Assert.Contains(service.Application.Events(), written => written.Area == Area && written.Level == "Error");
    }

    [Fact]
    public async Task What_the_watch_logs_is_of_no_request_and_no_user()
    {
        using var service = new MarketWatchService();

        // A connection is opened with the first that follows, which is a page of a user.
        IDisposable following;

        using (service.Application.Logger().BeginCorrelation(new Correlation(RequestId: "of-a-page", UserId: "of-a-user")))
        {
            following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });
        }

        using (following)
        {
            await Wait.UntilAsync(
                () => service.Application.Events().Any(written => written.Area == Area),
                "the watch to say that the connection is open");
        }

        // It is for everyone who follows: what it logs says nothing of who came first. It names
        // what is followed, the market, the environment, the host, and the route.
        var said = Assert.Single(
            service.Application.Events(),
            written => written.Area == Area && written.Template.Contains("are open", StringComparison.Ordinal));

        Assert.False(said.Has("RequestId"), said.ToString());
        Assert.False(said.Has("UserId"), said.ToString());
        Assert.Equal(
            ("Information", "every symbol", "Spot", "Live", "127.0.0.1", "all streams"),
            (said.Level, said.Text("Watched"), said.Text("Market"), said.Text("Environment"), said.Text("Host"), said.Text("StreamRoute")));
    }

    [Fact]
    public async Task The_trend_of_a_symbol_is_the_closes_of_its_last_day_read_once_and_again_when_an_hour_has_closed()
    {
        // On a database of its own: the clock passes an hour, at which the jobs of the
        // application are due, and on the shared database they would find the rows of other tests.
        using var service = new MarketWatchService(database: PostgresServer.CreateDatabase());
        using var following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });
        var session = await service.SessionAsync(SpotMarket);

        await session.SayAsync(StreamSays.SpotTicker());
        await Wait.UntilAsync(() => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers.Count == 1, "the statistics to be heard");

        // With the next look, a second later: the candles of an hour of the symbol that
        // something was heard of. The other symbol of the file is asked for nothing.
        await service.AdvanceUntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers[0].Trend.Count > 0, "the trend to be read", most: 5);

        var call = Assert.Single(service.CallsTo(SpotCandlesPath));

        Assert.Equal([("symbol", Symbol), ("interval", "1h"), ("limit", "499")], call.Query);

        // The candles of the symbol that the test follows the trend of: once the stream has
        // gone quiet, the other symbol of the file is read with calls as well, and has a trend.
        int Reads() => service.CallsTo(SpotCandlesPath).Count(read => read.Query.Contains(("symbol", Symbol)));

        // The newest closes, oldest first: those of a day, of the 30 hours that Binance gave.
        var closes = BinanceCalls.ClosedAt(BinanceCalls.Now, CandleInterval.OneHour, closed: 30).Select(candle => candle.Close).ToList();

        Assert.Equal(24, SymbolTicker.TrendCloses);
        Assert.Equal(closes.Skip(6), service.Watch.Board(Market.Spot, TradingMode.Live).Tickers[0].Trend);

        // They are not read again while the hour lasts: it is half past nine.
        service.Clock.Advance(TimeSpan.FromMinutes(29));
        await Task.Delay(200, TestContext.Current.CancellationToken);
        await service.AdvanceAsync(3);

        Assert.Equal(1, Reads());

        // At ten a candle has closed, and the trend moves on by it.
        await service.AdvanceUntilAsync(() => Reads() == 2, "the trend to be read again", most: 90);

        var later = BinanceCalls.ClosedAt(BinanceCalls.Now.AddHours(1), CandleInterval.OneHour, closed: 30).Select(candle => candle.Close).ToList();

        await Wait.UntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers[0].Trend is [.., var newest] && newest == later[^1],
            "the trend to move on");

        Assert.Equal(later.Skip(6), service.Watch.Board(Market.Spot, TradingMode.Live).Tickers[0].Trend);
    }
}
