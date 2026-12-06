using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Logging;

namespace Ecnanib.Tests.ExchangeGateway;

/// <summary>
/// What Binance says on its market streams is read to the digit, in whole or not at all: the
/// statistics of a symbol, its mark price with the index price and the funding, its candle in
/// progress, the top of its order book, and its trades (FR-NTF-2). A connection that ends is
/// opened anew, without a tight loop (FR-BIN-4), and one that has gone quiet is taken for dead.
/// See "Market streams" in docs/exchange.md.
/// </summary>
/// <remarks>
/// A server of the test's stands in Binance's place, and says what Binance's documentation shows,
/// which is what its streams sent when they were asked on 30 November 2026. The clock is the
/// test's.
/// </remarks>
public class MarketStreamTests
{
    private const string Area = "Ecnanib.ExchangeGateway.Adapters.Binance.BinanceMarketStreams";
    private const string Symbol = MarketService.Symbol;

    private static readonly TimeSpan HalfSecond = TimeSpan.FromMilliseconds(500);

    public static TheoryData<Market, string> NotWhatBinanceSends => new()
    {
        // Not JSON, the answer to a request that nobody sent, and what Binance says before a
        // server shuts down.
        { Market.Spot, "this is no JSON" },
        { Market.Spot, """{"result":null,"id":1}""" },
        { Market.Spot, """{"stream":"!serverShutdown","data":{"e":"serverShutdown","E":1770123456789,"T":1770124000000}}""" },

        // A stream that the connection does not name, another symbol on one that it names, and
        // an event of another kind there.
        { Market.Spot, StreamSays.SpotTicker("SOLUSDT", "151.20000000") },
        { Market.Spot, StreamSays.On("btcusdt@ticker", """{"e":"24hrTicker","E":1,"s":"ETHUSDT","p":"1","P":"1","c":"9","h":"9","l":"9","v":"9","q":"9"}""") },
        { Market.Spot, StreamSays.On("btcusdt@ticker", """{"e":"kline","E":1,"s":"BTCUSDT","k":{"t":1,"T":2,"o":"1","h":"1","l":"1","c":"1","v":"1","x":false}}""") },

        // Statistics with a figure that is a number and not text, without one of them, and
        // with no price that the symbol last traded at.
        { Market.Spot, StreamSays.On("btcusdt@ticker", """{"e":"24hrTicker","E":1,"s":"BTCUSDT","p":"1","P":"1","c":9,"h":"9","l":"9","v":"9","q":"9"}""") },
        { Market.Spot, StreamSays.On("btcusdt@ticker", """{"e":"24hrTicker","E":1,"s":"BTCUSDT","p":"1","P":"1","c":"9","h":"9","l":"9","v":"9"}""") },
        { Market.Spot, StreamSays.On("btcusdt@ticker", """{"e":"24hrTicker","E":1,"s":"BTCUSDT","p":"0","P":"0","c":"0","h":"0","l":"0","v":"0","q":"0"}""") },
        { Market.Spot, StreamSays.On("btcusdt@ticker", """{"e":"24hrTicker","E":"now","s":"BTCUSDT","p":"1","P":"1","c":"9","h":"9","l":"9","v":"9","q":"9"}""") },

        // A candle that does not say whether it is closed, one that ends before it begins, and
        // one that is no candle.
        { Market.Spot, StreamSays.On("btcusdt@kline_15m", """{"e":"kline","E":1,"s":"BTCUSDT","k":{"t":1,"T":2,"o":"1","h":"1","l":"1","c":"1","v":"1"}}""") },
        { Market.Spot, StreamSays.On("btcusdt@kline_15m", """{"e":"kline","E":1,"s":"BTCUSDT","k":{"t":5,"T":2,"o":"1","h":"1","l":"1","c":"1","v":"1","x":false}}""") },
        { Market.Spot, StreamSays.On("btcusdt@kline_15m", """{"e":"kline","E":1,"s":"BTCUSDT","k":[1,2]}""") },

        // An order book with a level that does not read, with a side that is no list, and
        // without a side.
        { Market.Spot, StreamSays.On("btcusdt@depth10", """{"lastUpdateId":1,"bids":[["104250.00","many"]],"asks":[["104250.01","1"]]}""") },
        { Market.Spot, StreamSays.On("btcusdt@depth10", """{"lastUpdateId":1,"bids":[["104250.00"]],"asks":[["104250.01","1"]]}""") },
        { Market.Spot, StreamSays.On("btcusdt@depth10", """{"lastUpdateId":1,"bids":{"104250.00":"1"},"asks":[["104250.01","1"]]}""") },
        { Market.Spot, StreamSays.On("btcusdt@depth10", """{"lastUpdateId":1,"bids":[["104250.00","1"]]}""") },
        { Market.Spot, StreamSays.On("btcusdt@depth10", """{"lastUpdateId":1,"bids":[["0","1"]],"asks":[["104250.01","1"]]}""") },

        // A trade that does not say who took, at no price, of nothing, and whose last
        // execution comes before its first.
        { Market.Spot, StreamSays.On("btcusdt@aggTrade", """{"e":"aggTrade","E":1,"s":"BTCUSDT","p":"9","q":"1","f":7,"l":8,"T":1}""") },
        { Market.Spot, StreamSays.On("btcusdt@aggTrade", """{"e":"aggTrade","E":1,"s":"BTCUSDT","p":"0","q":"1","f":7,"l":8,"T":1,"m":true}""") },
        { Market.Spot, StreamSays.On("btcusdt@aggTrade", """{"e":"aggTrade","E":1,"s":"BTCUSDT","p":"9","q":"0","f":7,"l":8,"T":1,"m":true}""") },
        { Market.Spot, StreamSays.On("btcusdt@aggTrade", """{"e":"aggTrade","E":1,"s":"BTCUSDT","p":"9","q":"1","f":8,"l":7,"T":1,"m":true}""") },
        { Market.Spot, StreamSays.On("btcusdt@aggTrade", """{"e":"aggTrade","E":1,"s":"BTCUSDT","p":"9","q":"1","f":"7","l":"8","T":1,"m":true}""") },

        // On the Futures market: a mark price without its index price, with no funding rate,
        // which a contract that is delivered has, and an order book that says no time, or that
        // is written as the Spot market writes one.
        { Market.Futures, StreamSays.On("btcusdt@markPrice@1s", """{"e":"markPriceUpdate","E":1,"s":"BTCUSDT","p":"9","r":"0.0001","T":2}""") },
        { Market.Futures, StreamSays.On("btcusdt@markPrice@1s", """{"e":"markPriceUpdate","E":1,"s":"BTCUSDT","p":"9","i":"9","r":"","T":2}""") },
        { Market.Futures, StreamSays.On("btcusdt@markPrice@1s", """{"e":"markPriceUpdate","E":1,"s":"BTCUSDT","p":"0","i":"9","r":"0.0001","T":2}""") },
        { Market.Futures, StreamSays.On("btcusdt@depth10@500ms", """{"e":"depthUpdate","s":"BTCUSDT","b":[["9","1"]],"a":[["10","1"]]}""") },
        { Market.Futures, StreamSays.On("btcusdt@depth10@500ms", """{"lastUpdateId":1,"bids":[["9","1"]],"asks":[["10","1"]]}""") },
        { Market.Futures, StreamSays.On("btcusdt@depth10@500ms", """{"e":"depthUpdate","E":1,"s":"SOLUSDT","b":[["9","1"]],"a":[["10","1"]]}""") },
    };

    [Theory]
    [InlineData(Market.Spot)]
    [InlineData(Market.Futures)]
    public async Task The_statistics_of_a_symbol_are_read_to_the_digit(Market market)
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowMarket(market, TradingMode.Live, () => { });
        var session = await service.SessionAsync(MarketPath(market));

        await session.SayAsync(market == Market.Spot ? StreamSays.SpotTicker() : StreamSays.FuturesTicker());
        await Wait.UntilAsync(() => service.Watch.Board(market, TradingMode.Live).Tickers.Count == 1, "the statistics to be heard");

        // The price that the symbol last traded at, how far that is from the price of 24 hours
        // before, which is below zero when the price fell, the same in percent, the highest
        // and the lowest price, how much was traded, in both assets, and when Binance said it.
        var ticker = service.Watch.Board(market, TradingMode.Live).Tickers[0];

        Assert.Equal(
            market == Market.Spot
                ? new SymbolTicker(
                    Symbol, 104250.01m, -1250.99m, -1.186m, 106012.34m, 103800.1m, 15012.80199m, 1574543210.4711063m, null, ticker.Trend, StreamSays.At)
                : new SymbolTicker(
                    Symbol, 104251.7m, 1112.7m, 1.079m, 104985m, 102200.1m, 139557.816m, 14434878756.24m, null, ticker.Trend, StreamSays.At),
            ticker);
    }

    [Fact]
    public async Task The_mark_price_is_read_with_the_index_price_the_funding_rate_and_the_time_of_the_next_funding()
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowSymbol(Market.Futures, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, _ => { });
        var session = await service.SessionAsync(SymbolPath(Market.Futures));

        await session.SayAsync(StreamSays.FuturesTicker());
        await session.SayAsync(StreamSays.MarkPrice());
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Futures, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes) is { Ticker.Futures: not null },
            "the mark price to be heard");

        // A funding rate below zero is one at which shorts pay longs. The next funding is at 16:00.
        Assert.Equal(
            new FuturesTicker(
                MarkPrice: 104250.64871234m,
                IndexPrice: 104262.13871795m,
                FundingRate: -0.00003m,
                NextFundingAt: new DateTimeOffset(2026, 11, 15, 16, 0, 0, TimeSpan.Zero),
                At: StreamSays.At),
            service.Watch.Symbol(Market.Futures, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Ticker!.Futures);
    }

    [Fact]
    public async Task The_candle_in_progress_is_read_as_it_stands_and_a_candle_that_closes_is_said()
    {
        using var service = new MarketWatchService();
        var told = new Told();
        using var following = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, told.OfSymbol);
        var session = await service.SessionAsync(SymbolPath(Market.Spot));

        SymbolBoard Board() => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!;

        // What follows is told each thing that is said here: half a second passes between them.
        async Task<SymbolChange> SaidAsync(string said)
        {
            var before = told.Changes.Count;

            service.Clock.Advance(HalfSecond);
            await session.SayAsync(said);
            await told.TimesAsync(before + 1);

            return told.Changes[before];
        }

        await session.SayAsync(StreamSays.SpotTicker());
        await told.TimesAsync(1);

        // The candle as it stands: when it began, when it ends, which is a millisecond after
        // its last one, its prices, and its volume, to the digit.
        Assert.Equal(SymbolChange.Candle, await SaidAsync(StreamSays.Candle()));
        Assert.Equal(StreamSays.CandleOf(), Board().InProgress);
        Assert.Equal(TimeSpan.FromMinutes(15), Board().InProgress!.ClosedAt - Board().InProgress!.OpenedAt);

        Assert.Equal(SymbolChange.Candle, await SaidAsync(StreamSays.Candle(close: "104260.50000000")));
        Assert.Equal(StreamSays.CandleOf(104260.5m), Board().InProgress);

        // Binance says it once more as it closes. It is in progress no longer, and is never
        // given as the candle in progress: the closed candles of the market data have it.
        Assert.Equal(
            SymbolChange.Candle | SymbolChange.CandleClosed, await SaidAsync(StreamSays.Candle(close: "104270.00000000", closed: true)));
        Assert.Null(Board().InProgress);

        // The next candle is in progress from its first word.
        Assert.Equal(SymbolChange.Candle, await SaidAsync(StreamSays.Candle(later: 1)));
        Assert.Equal(StreamSays.CandleOf(later: 1), Board().InProgress);

        // A close that was not said, as over a connection that was opened anew, is said by the
        // candle that follows.
        Assert.Equal(SymbolChange.Candle | SymbolChange.CandleClosed, await SaidAsync(StreamSays.Candle(later: 2)));
        Assert.Equal(StreamSays.CandleOf(later: 2), Board().InProgress);
    }

    [Fact]
    public async Task The_top_of_the_order_book_is_read_best_first_whatever_order_it_came_in()
    {
        using var service = new MarketWatchService();
        using var spot = service.Watch.FollowSymbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, _ => { });
        using var futures = service.Watch.FollowSymbol(Market.Futures, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, _ => { });
        var ofSpot = await service.SessionAsync(SymbolPath(Market.Spot));
        var ofFutures = await service.SessionAsync(BookPath);

        // The Spot market says no time with its order book: it is said to be of when it was heard.
        await ofSpot.SayAsync(StreamSays.SpotDepth());
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes) is { Depth: not null },
            "the order book of the Spot market to be heard");

        var depth = service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Depth!;

        Assert.Equal([new DepthLevel(104250m, 7.00187m), new DepthLevel(104249.99m, 0.00027m), new DepthLevel(104249.1m, 0.25m)], depth.Bids);
        Assert.Equal([new DepthLevel(104250.01m, 1.1361m), new DepthLevel(104250.02m, 0.0009m), new DepthLevel(104251.24m, 0.5m)], depth.Asks);
        Assert.Equal(BinanceCalls.Now, depth.At);

        // The Futures market says when, and names the sides with a letter.
        await ofFutures.SayAsync(StreamSays.FuturesDepth());
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Futures, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes) is { Depth: not null },
            "the order book of the Futures market to be heard");

        depth = service.Watch.Symbol(Market.Futures, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Depth!;

        Assert.Equal([new DepthLevel(104251.6m, 1.759m), new DepthLevel(104251.5m, 0.004m), new DepthLevel(104251.4m, 0.051m)], depth.Bids);
        Assert.Equal([new DepthLevel(104251.7m, 6.85m), new DepthLevel(104251.8m, 0.005m), new DepthLevel(104251.9m, 0.001m)], depth.Asks);
        Assert.Equal(StreamSays.At, depth.At);

        // Each message is the whole top of the book, and takes the place of the one before
        // it. The best price of each side comes first, whatever order Binance wrote them in,
        // and a price at which nothing rests is no level.
        await ofSpot.SayAsync(StreamSays.On(
            "btcusdt@depth10",
            """{"lastUpdateId":2,"bids":[["104248.00","3"],["104249.50","0"],["104249.00","2"]],"asks":[["104252.00","5"],["104250.50","4"]]}"""));
        await Wait.UntilAsync(
            () => service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Depth!.Bids.Count == 2,
            "the next order book to be heard");

        depth = service.Watch.Symbol(Market.Spot, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Depth!;

        Assert.Equal([new DepthLevel(104249m, 2m), new DepthLevel(104248m, 3m)], depth.Bids);
        Assert.Equal([new DepthLevel(104250.5m, 4m), new DepthLevel(104252m, 5m)], depth.Asks);
    }

    [Theory]
    [InlineData(Market.Spot)]
    [InlineData(Market.Futures)]
    public async Task The_latest_trades_are_kept_newest_first_and_no_more_than_a_page_shows(Market market)
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowSymbol(market, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, _ => { });
        var session = await service.SessionAsync(SymbolPath(market));

        IReadOnlyList<MarketTrade> Trades() => service.Watch.Symbol(market, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!.Trades;

        // A trade is the executions of one order that took, at one price, as one: it says the
        // numbers of its first and its last execution, its price, how much, when, and who took.
        // Binance says whether the order of the buyer rested, which is when the seller took.
        await session.SayAsync(StreamSays.Trade(market, 100, buyerRested: false));
        await session.SayAsync(StreamSays.Trade(market, 110, buyerRested: true));
        await Wait.UntilAsync(() => Trades().Count == 2, "the trades to be heard");

        var quantity = market == Market.Spot ? 0.00016m : 0.041m;

        Assert.Equal(
            [
                new MarketTrade(110, 112, 104250.01m, quantity, StreamSays.At.AddMilliseconds(-3), BuyerIsTaker: false),
                new MarketTrade(100, 102, 104250.01m, quantity, StreamSays.At.AddMilliseconds(-3), BuyerIsTaker: true),
            ],
            Trades());

        // The newest are kept, and no more of them than are held.
        for (var trade = 0; trade < 30; trade++)
        {
            await session.SayAsync(StreamSays.Trade(market, 1000 + (10 * trade)));
        }

        await Wait.UntilAsync(() => Trades() is [{ FirstTradeId: 1290 }, ..], "the trades to be heard");

        Assert.Equal(24, SymbolBoard.MostTrades);
        Assert.Equal(Enumerable.Range(0, 24).Select(trade => 1290L - (10 * trade)), Trades().Select(trade => trade.FirstTradeId));
    }

    [Theory]
    [MemberData(nameof(NotWhatBinanceSends))]
    public async Task A_message_that_is_not_what_Binance_sends_on_a_stream_is_left_at_that(Market market, string said)
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowSymbol(market, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes, _ => { });
        var session = await service.SessionAsync(SymbolPath(market));
        var book = market == Market.Futures ? await service.SessionAsync(BookPath) : session;

        SymbolBoard Board() => service.Watch.Symbol(market, TradingMode.Live, Symbol, CandleInterval.FifteenMinutes)!;

        await session.SayAsync(market == Market.Spot ? StreamSays.SpotTicker() : StreamSays.FuturesTicker());
        await Wait.UntilAsync(() => Board().Ticker is not null, "the statistics to be heard");

        var before = Board();

        // On the connection of its route. It has arrived when what was said after it has.
        var route = said.Contains("@depth", StringComparison.Ordinal) ? book : session;

        await route.SayAsync(said);
        await session.SayAsync(StreamSays.Trade(market, 777));
        await book.SayAsync(market == Market.Spot ? StreamSays.SpotDepth() : StreamSays.FuturesDepth());
        await Wait.UntilAsync(() => Board() is { Depth: not null, Trades: [{ FirstTradeId: 777 }] }, "what was said after it to be heard");

        // Nothing of it was taken: what was heard before it stands, and the connection reads on.
        var after = Board();

        Assert.Equal(before.Ticker, after.Ticker! with { Trend = before.Ticker!.Trend });
        Assert.Null(after.InProgress);
        Assert.Equal(3, after.Depth!.Bids.Count);
        Assert.Single(after.Trades);
        Assert.Equal(MarketFeedState.Streaming, after.State);
        Assert.DoesNotContain(service.Application.Events(), written => written.Area == Area && written.Level is "Warning" or "Error");
    }

    [Fact]
    public async Task A_connection_that_Binance_closes_is_opened_anew_a_second_later_at_the_same_address()
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });
        var session = await service.SessionAsync(MarketPath(Market.Spot));

        await session.SayAsync(StreamSays.SpotTicker());
        await Wait.UntilAsync(() => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers.Count == 1, "the statistics to be heard");

        // Binance closes every connection after a day. That is no fault.
        await session.CloseAsync();
        await Wait.UntilAsync(
            () => service.Application.Events().Any(written => written.Area == Area && written.Has("StreamEnd")),
            "the end of the connection to be said");

        var ended = Assert.Single(service.Application.Events(), written => written.Area == Area && written.Has("StreamEnd"));

        Assert.Equal(("Information", "Closed"), (ended.Level, ended.Text("StreamEnd")));
        Assert.Single(service.Server.Sessions);

        // Not at once, and not in a loop: a second later.
        await Task.Delay(100, TestContext.Current.CancellationToken);
        service.Clock.Advance(TimeSpan.FromMilliseconds(999));
        await Task.Delay(100, TestContext.Current.CancellationToken);

        Assert.Single(service.Server.Sessions);

        service.Clock.Advance(TimeSpan.FromMilliseconds(1));

        var again = await service.SessionAsync(MarketPath(Market.Spot), number: 2);

        // The statistics were read with a call meanwhile, which has ended by now.
        await Task.Delay(200, TestContext.Current.CancellationToken);
        await again.SayAsync(StreamSays.SpotTicker(last: "104300.00000000"));
        await Wait.UntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live) is { State: MarketFeedState.Streaming, Tickers: [{ LastPrice: 104300m }, ..] },
            "the statistics to be heard on the new connection");

        Assert.Empty(again.Received);
    }

    [Fact]
    public async Task A_connection_that_cannot_be_opened_is_tried_again_twice_as_long_after_each_attempt_and_no_longer_than_a_minute()
    {
        using var service = new MarketWatchService();
        service.Server.Refuses = 503;

        using var following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });

        await Wait.UntilAsync(() => service.Server.Refusals == 1, "the first attempt");

        // A second, then two, four, and so on, and a minute at the most: never in a tight loop.
        var attempts = 1;

        foreach (var seconds in new[] { 1, 2, 4, 8, 16, 32, 60, 60 })
        {
            // What tries again has taken the refusal by now, and waits.
            await Task.Delay(100, TestContext.Current.CancellationToken);
            await service.AdvanceAsync(seconds - 1);

            Assert.Equal(attempts, service.Server.Refusals);

            service.Clock.Advance(MarketWatchService.Second);
            attempts++;
            await Wait.UntilAsync(() => service.Server.Refusals == attempts, $"attempt {attempts}, {seconds} seconds after the one before it");
        }

        // That it could not be opened is said once, and not with every attempt. Meanwhile the
        // statistics were read with calls.
        var said = Assert.Single(
            service.Application.Events(),
            written => written.Area == Area && written.Template.Contains("could not be opened", StringComparison.Ordinal));

        Assert.Equal(("Warning", "Refused", "127.0.0.1"), (said.Level, said.Text("Reason"), said.Text("Host")));
        Assert.Equal(MarketFeedState.Polling, service.Watch.Board(Market.Spot, TradingMode.Live).State);

        // Binance takes connections again: the next attempt opens one, and what it says is heard.
        service.Server.Refuses = null;
        await service.AdvanceUntilAsync(() => service.Server.Sessions.Count == 1, "the connection to be opened", most: 61);

        var session = await service.SessionAsync(MarketPath(Market.Spot));

        // The last call that read the statistics has ended by now.
        await Task.Delay(200, TestContext.Current.CancellationToken);
        await session.SayAsync(StreamSays.SpotTicker(last: "104300.00000000"));
        await Wait.UntilAsync(
            () => service.Watch.Board(Market.Spot, TradingMode.Live) is { State: MarketFeedState.Streaming, Tickers: [{ LastPrice: 104300m }, ..] },
            "the statistics to be heard on the connection");

        // A connection that heard something and ends is opened anew a second later again.
        session.Break();
        await Task.Delay(200, TestContext.Current.CancellationToken);
        await service.AdvanceUntilAsync(() => service.Server.Sessions.Count == 2, "the connection to be opened anew", most: 3);
    }

    [Fact]
    public async Task A_connection_that_says_nothing_for_a_minute_is_taken_for_dead_and_opened_anew()
    {
        using var service = new MarketWatchService();
        using var following = service.Watch.FollowMarket(Market.Spot, TradingMode.Live, () => { });
        var session = await service.SessionAsync(MarketPath(Market.Spot));

        await session.SayAsync(StreamSays.SpotTicker());
        await Wait.UntilAsync(() => service.Watch.Board(Market.Spot, TradingMode.Live).Tickers.Count == 1, "the statistics to be heard");

        // Binance says the statistics of a symbol that trades every second. With nothing said,
        // they are read with calls after a few seconds, and the connection is left open.
        await service.AdvanceAsync(59);

        Assert.False(session.Ended.IsCompleted);
        Assert.Equal(MarketFeedState.Polling, service.Watch.Board(Market.Spot, TradingMode.Live).State);

        // After a minute of nothing it is let go of, which is said, and opened anew.
        await service.AdvanceUntilAsync(() => session.Ended.IsCompleted, "the connection to be let go of", most: 3);
        await service.AdvanceUntilAsync(() => service.Server.Sessions.Count == 2, "the connection to be opened anew", most: 3);

        var ended = Assert.Single(service.Application.Events(), written => written.Area == Area && written.Has("StreamEnd"));

        Assert.Equal(("Warning", "Quiet"), (ended.Level, ended.Text("StreamEnd")));
    }

    /// <summary>The address that the statistics of every symbol of a market of the real exchange are followed at.</summary>
    private static string MarketPath(Market market) => market == Market.Spot
        ? "/Spot-Live/stream?streams=btcusdt@ticker/solusdt@ticker"
        : "/Futures-Live/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s/solusdt@ticker/solusdt@markPrice@1s";

    /// <summary>The address that a symbol of a market of the real exchange is followed at, but for its order book on the Futures market.</summary>
    private static string SymbolPath(Market market) => market == Market.Spot
        ? "/Spot-Live/stream?streams=btcusdt@ticker/btcusdt@kline_15m/btcusdt@depth10/btcusdt@aggTrade"
        : "/Futures-Live/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s/btcusdt@kline_15m/btcusdt@aggTrade";

    /// <summary>The address that the order book of a symbol of the Futures market of the real exchange is followed at.</summary>
    private const string BookPath = "/Futures-Live/public/stream?streams=btcusdt@depth10@500ms";
}
