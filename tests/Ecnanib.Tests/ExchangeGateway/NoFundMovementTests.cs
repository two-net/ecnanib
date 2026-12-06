using System.Text.Json;
using Ecnanib.ExchangeGateway;
using Ecnanib.ExchangeGateway.Trading;
using Ecnanib.Shared;
using Ecnanib.Tests.Architecture;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Logging;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Time.Testing;

namespace Ecnanib.Tests.ExchangeGateway;

/// <summary>
/// Ecnanib never withdraws, deposits, or transfers funds, between the Spot and the Futures wallet
/// of a user included (FR-BIN-9). The gateway has no operation that does: everything it can send
/// to Binance is a short list of calls that read, of calls about orders, which trade in the
/// account that the credential is of, of two calls that set how a symbol of the Futures market
/// is margined in that account, and of two that begin and renew its account event feed, and
/// every call it makes passes one place. On a feed it sends the one request that subscribes, and
/// nothing else, and on a connection of the market streams it sends nothing at all. Binance is
/// the only exchange behind it (FR-BIN-1).
/// </summary>
public class NoFundMovementTests
{
    // Everything that the gateway sends to Binance, whatever it is asked, in any market and any
    // environment. Binance keeps the calls that move funds in its wallet API, under sapi:
    // withdrawals, the addresses of deposits, and transfers between wallets. The one call that
    // the gateway makes there reads what a key may do. The calls of the market data are of
    // Binance's public API, which takes no credential and so can move nothing. The income of an
    // account of the Futures market is read for the funding that it received and paid, and the
    // positions of an account for how their margin stands (FR-BIN-F4, FR-BIN-F5).
    private static readonly string[] Reads =
    [
        "GET /api/v3/account",
        "GET /api/v3/exchangeInfo",
        "GET /api/v3/klines",
        "GET /api/v3/ticker/24hr",
        "GET /api/v3/ticker/price",
        "GET /api/v3/time",
        "GET /fapi/v1/accountConfig",
        "GET /fapi/v1/exchangeInfo",
        "GET /fapi/v1/income",
        "GET /fapi/v1/klines",
        "GET /fapi/v1/openInterest",
        "GET /fapi/v1/premiumIndex",
        "GET /fapi/v1/ticker/24hr",
        "GET /fapi/v1/time",
        "GET /fapi/v2/ticker/price",
        "GET /fapi/v3/balance",
        "GET /fapi/v3/positionRisk",
        "GET /sapi/v1/account/apiRestrictions",
    ];

    // Everything that the gateway sends to Binance about an order: it places one, asks what
    // became of it, takes it off the exchange, and reads its executions, on each market, and
    // on the Futures market the same for a stop, which Binance keeps apart there. On the Spot
    // market it places the pair of a stop-loss and a take-profit as one list, and takes the
    // list off. An order buys or sells in the account of the credential. None of these calls
    // moves funds out of that account, into it, or between its wallets: Binance has those
    // under sapi.
    private static readonly string[] Orders =
    [
        "DELETE /api/v3/order",
        "DELETE /api/v3/orderList",
        "DELETE /fapi/v1/algoOrder",
        "DELETE /fapi/v1/order",
        "GET /api/v3/myTrades",
        "GET /api/v3/order",
        "GET /fapi/v1/algoOrder",
        "GET /fapi/v1/order",
        "GET /fapi/v1/userTrades",
        "POST /api/v3/order",
        "POST /api/v3/orderList/oco",
        "POST /fapi/v1/algoOrder",
        "POST /fapi/v1/order",
    ];

    // What the gateway sends to Binance to set how a symbol of the Futures market is margined
    // in the account of a credential: with margin of its own for a position, and at a leverage
    // (FR-BIN-F2). Each is a setting of the symbol. Neither names an amount of an asset, or
    // moves any: the margin of a position is taken from the wallet of the market by the order
    // that opens it, and the gateway has no call that adds margin to a position.
    private static readonly string[] Settings =
    [
        "POST /fapi/v1/leverage",
        "POST /fapi/v1/marginType",
    ];

    // What the gateway sends to Binance to follow the account event feed of the Futures market
    // (FR-BIN-7): a call that begins the stream of the events of the account of an API key, and
    // one that renews it. Each carries the API key alone, and no parameter: it names no order,
    // no asset, no amount, and no address. On the Spot market the feed is Binance's WebSocket
    // API, and no call.
    private static readonly string[] Feed =
    [
        "POST /fapi/v1/listenKey",
        "PUT /fapi/v1/listenKey",
    ];

    // The one request that the gateway ever sends on a connection of a feed: it subscribes to
    // the events of an account, on the Spot market. Binance's WebSocket API takes orders as
    // well, with other requests, which the gateway has no way to send.
    private const string Subscribes = "userDataStream.subscribe.signature";

    // The same of the account event feed, which only reads.
    private static readonly string[] FeedOperations =
    [
        nameof(IExchangeAccountFeed.FollowAsync),
        nameof(IExchangeAccountFeed.IsAvailable),
        nameof(IExchangeAccountFeed.Keep),
        nameof(IExchangeAccountFeed.StateOf),
        nameof(IExchangeAccountFeed.TakeAsync),
    ];

    // The operations of the gateway, which the first test asks one by one. An operation that is
    // added is asked there too, so that what it sends is held to the list.
    private static readonly string[] Operations =
    [
        nameof(IExchangeAdapter.CheckKeyAsync),
        nameof(IExchangeAdapter.GetBalancesAsync),
        nameof(IExchangeAdapter.GetFundingAsync),
        nameof(IExchangeAdapter.GetFuturesAccountAsync),
        nameof(IExchangeAdapter.GetFuturesPositionAsync),
        nameof(IExchangeAdapter.GetServerTimeAsync),
    ];

    // The call of Binance that adds margin to a position of isolated margin, or takes margin out
    // of one: it moves funds between the wallet of the Futures market and a position. The
    // gateway does not make it, so the service never adds margin on its own (FR-BIN-F5).
    private const string PositionMargin = "/fapi/v1/positionMargin";

    // The same of the market data, which the gateway reads for everyone.
    private static readonly string[] MarketDataOperations =
    [
        nameof(IExchangeMarketData.GetCandlesAsync),
        nameof(IExchangeMarketData.GetMarkPriceAsync),
        nameof(IExchangeMarketData.GetOpenInterestAsync),
        nameof(IExchangeMarketData.GetPriceAsync),
        nameof(IExchangeMarketData.GetSymbolsAsync),
        nameof(IExchangeMarketData.GetTickerAsync),
    ];

    // The same of the market as it moves, which the gateway follows for everyone on Binance's
    // public market streams. A stream takes no credential, and a connection to one is told what
    // to say by the address that it is opened with: nothing is sent on it. Where no stream says
    // the statistics, they are read with the calls of the market data above.
    private static readonly string[] MarketWatchOperations =
    [
        nameof(IExchangeMarketWatch.Board),
        nameof(IExchangeMarketWatch.FollowMarket),
        nameof(IExchangeMarketWatch.FollowSymbol),
        nameof(IExchangeMarketWatch.Symbol),
    ];

    // The same of the orders, which only the Decision Engine may use.
    private static readonly string[] OrderOperations =
    [
        nameof(IExchangeOrders.CancelAsync),
        nameof(IExchangeOrders.CancelPairAsync),
        nameof(IExchangeOrders.FillsAsync),
        nameof(IExchangeOrders.FindAsync),
        nameof(IExchangeOrders.PlaceAsync),
        nameof(IExchangeOrders.PlacePairAsync),
        nameof(IExchangeOrders.SetIsolatedMarginAsync),
    ];

    [Fact]
    public async Task Whatever_the_gateway_is_asked_it_sends_binance_calls_that_read_calls_about_orders_and_the_margin_of_a_symbol_and_nothing_else()
    {
        Assert.Equal(Operations, typeof(IExchangeAdapter).GetMembers().Select(member => member.Name).Order(StringComparer.Ordinal));
        Assert.Equal(
            MarketDataOperations, typeof(IExchangeMarketData).GetMembers().Select(member => member.Name).Order(StringComparer.Ordinal));
        Assert.Equal(OrderOperations, typeof(IExchangeOrders).GetMembers().Select(member => member.Name).Order(StringComparer.Ordinal));
        Assert.Equal(FeedOperations, typeof(IExchangeAccountFeed).GetMembers().Select(member => member.Name).Order(StringComparer.Ordinal));
        Assert.Equal(
            MarketWatchOperations, typeof(IExchangeMarketWatch).GetMembers().Select(member => member.Name).Order(StringComparer.Ordinal));

        // A Binance that keeps orders, and answers every other call with what its
        // documentation gives for it, and a server of the test's in place of Binance's account
        // event feeds, and another in place of its market streams, on each market in each
        // environment. The clock is the test's, so that the renewal of a feed comes when the
        // test says.
        var trading = new TradingBinance();
        var binance = trading.System;
        using var feeds = new FeedServer();
        using var streams = new FeedServer();
        var clock = new FakeTimeProvider(BinanceCalls.Now);
        using var application = BinanceCalls.Behind(
            binance,
            clock: clock,
            file: file => BinanceCalls.Pairs.Aggregate(
                file,
                (settings, pair) => settings
                    .With($"Binance:{pair.Market}:{pair.Mode}:FeedUrl", feeds.At($"{pair.Market}-{pair.Mode}"))
                    .With($"Binance:{pair.Market}:{pair.Mode}:StreamUrl", streams.At($"{pair.Market}-{pair.Mode}"))));
        var exchange = application.Services.GetRequiredService<IExchangeAdapter>();
        var marketData = application.Services.GetRequiredService<IExchangeMarketData>();
        var orders = application.Services.GetRequiredService<IExchangeOrders>();
        var feed = application.Services.GetRequiredService<IExchangeAccountFeed>();
        var watch = application.Services.GetRequiredService<IExchangeMarketWatch>();
        var followed = new List<IDisposable>();

        foreach (var mode in new[] { TradingMode.Live, TradingMode.Demo })
        {
            var (apiKey, secretKey) = BinanceCalls.CredentialOf(mode);
            await exchange.CheckKeyAsync(BinanceCalls.User, mode, apiKey, secretKey, TestContext.Current.CancellationToken);

            foreach (var market in new[] { Market.Spot, Market.Futures })
            {
                await exchange.GetServerTimeAsync(market, mode, TestContext.Current.CancellationToken);
                await exchange.GetBalancesAsync(BinanceCalls.User, market, mode, apiKey, secretKey, TestContext.Current.CancellationToken);

                await marketData.GetCandlesAsync(
                    market, mode, MarketService.Symbol, CandleInterval.OneHour, TestContext.Current.CancellationToken);
                await marketData.GetPriceAsync(market, mode, MarketService.Symbol, TestContext.Current.CancellationToken);
                await marketData.GetTickerAsync(market, mode, MarketService.Symbol, TestContext.Current.CancellationToken);
                await marketData.GetSymbolsAsync(market, mode, TestContext.Current.CancellationToken);

                // The market as it moves: every symbol of the market, and one symbol in whole.
                followed.Add(watch.FollowMarket(market, mode, () => { }));
                followed.Add(watch.FollowSymbol(market, mode, MarketService.Symbol, CandleInterval.OneHour, _ => { }));
                _ = watch.Board(market, mode);
                _ = watch.Symbol(market, mode, MarketService.Symbol, CandleInterval.OneHour);

                // Every operation of the orders, for each kind of order that the gateway places.
                foreach (var type in Enum.GetValues<ExchangeOrderType>())
                {
                    var id = $"{market}-{mode}-{type}";
                    var which = new ExchangeOrderRef(id, MarketService.Symbol, type);

                    // Below the price of the symbol, which is 60000, but for a take-profit,
                    // which sells above it.
                    decimal? price = type switch
                    {
                        ExchangeOrderType.Market => null,
                        ExchangeOrderType.TakeProfit => 62000m,
                        _ => 59000m,
                    };

                    var order = new ExchangeOrderRequest(id, MarketService.Symbol, ExchangeOrderSide.Sell, type, 0.01m, price, Closes: true);

                    var placed = await orders.PlaceAsync(BinanceCalls.User, market, mode, apiKey, secretKey, order, TestContext.Current.CancellationToken);
                    await orders.FindAsync(BinanceCalls.User, market, mode, apiKey, secretKey, which, TestContext.Current.CancellationToken);
                    await orders.CancelAsync(BinanceCalls.User, market, mode, apiKey, secretKey, which, TestContext.Current.CancellationToken);
                    await orders.FillsAsync(
                        BinanceCalls.User, market, mode, apiKey, secretKey, MarketService.Symbol, placed.Order!.ExchangeOrderId,
                        TestContext.Current.CancellationToken);
                }
            }

            // The pair of the Spot market: placed as one list, and taken off as one.
            var pair = new ExchangePairRequest($"{mode}-Pair", MarketService.Symbol, 0.01m, $"{mode}-StopLoss", 59000m, $"{mode}-TakeProfit", 62000m);

            await orders.PlacePairAsync(BinanceCalls.User, mode, apiKey, secretKey, pair, TestContext.Current.CancellationToken);
            await orders.CancelPairAsync(
                BinanceCalls.User, mode, apiKey, secretKey, new ExchangePairRef(pair.PairId, pair.Symbol, pair.StopLossId, pair.TakeProfitId),
                TestContext.Current.CancellationToken);

            await marketData.GetMarkPriceAsync(mode, MarketService.Symbol, TestContext.Current.CancellationToken);
            await marketData.GetOpenInterestAsync(mode, MarketService.Symbol, TestContext.Current.CancellationToken);

            // The Futures market alone: how the account stands, the position that it holds in a
            // symbol with its margin, the funding that it received and paid, and the margin of
            // a symbol.
            await exchange.GetFuturesAccountAsync(BinanceCalls.User, mode, apiKey, secretKey, MarketService.Symbol, TestContext.Current.CancellationToken);
            await exchange.GetFuturesPositionAsync(BinanceCalls.User, mode, apiKey, secretKey, MarketService.Symbol, TestContext.Current.CancellationToken);
            await exchange.GetFundingAsync(
                BinanceCalls.User, mode, apiKey, secretKey, MarketService.Symbol, BinanceCalls.Now.AddDays(-1), BinanceCalls.Now,
                TestContext.Current.CancellationToken);
            await orders.SetIsolatedMarginAsync(BinanceCalls.User, mode, apiKey, secretKey, MarketService.Symbol, 3, TestContext.Current.CancellationToken);

            // The account event feed: the account is followed on each market, and said to be
            // still wanted.
            foreach (var market in new[] { Market.Spot, Market.Futures })
            {
                Assert.True(feed.IsAvailable(market, mode));
                Assert.Equal(
                    ExchangeFeedOutcome.Following,
                    await feed.FollowAsync(BinanceCalls.User, market, mode, apiKey, secretKey, TestContext.Current.CancellationToken));
                feed.Keep(BinanceCalls.User, market, mode);
            }
        }

        // The market streams: a connection for the symbols of each market, and one for the one
        // symbol, in each environment, and on the Futures market one more, for the order book,
        // which Binance serves on a route of its own. Each is at the address of the file, with
        // its streams named in it, and nothing was sent on any of them: a stream takes no
        // request, no credential, and no order.
        await Wait.UntilAsync(() => streams.Sessions.Count == 10, "the ten connections of the market streams");

        Assert.Equal(
            BinanceCalls.Pairs.SelectMany(pair => pair.Market == Market.Spot
                ? new[]
                {
                    $"/{pair.Market}-{pair.Mode}/stream?streams=btcusdt@ticker/btcusdt@kline_1h/btcusdt@depth10/btcusdt@aggTrade",
                    $"/{pair.Market}-{pair.Mode}/stream?streams=btcusdt@ticker/solusdt@ticker",
                }
                :
                [
                    $"/{pair.Market}-{pair.Mode}/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s/btcusdt@kline_1h/btcusdt@aggTrade",
                    $"/{pair.Market}-{pair.Mode}/market/stream?streams=btcusdt@ticker/btcusdt@markPrice@1s/solusdt@ticker/solusdt@markPrice@1s",
                    $"/{pair.Market}-{pair.Mode}/public/stream?streams=btcusdt@depth10@500ms",
                ]).Order(StringComparer.Ordinal),
            streams.Sessions.Select(session => session.Path).Order(StringComparer.Ordinal));
        Assert.All(streams.Sessions, session => Assert.Empty(session.Received));

        // The pages that showed the market are closed.
        foreach (var following in followed)
        {
            following.Dispose();
        }

        // Half an hour later the feed of the Futures market is renewed, with the credential again.
        for (var minute = 0; minute < 30; minute++)
        {
            clock.Advance(TimeSpan.FromMinutes(1));

            foreach (var (market, mode) in BinanceCalls.Pairs)
            {
                feed.Keep(BinanceCalls.User, market, mode);
            }
        }

        foreach (var (market, mode) in BinanceCalls.Pairs)
        {
            var (apiKey, secretKey) = BinanceCalls.CredentialOf(mode);

            Assert.Equal(market == Market.Futures ? ExchangeFeedState.RenewalDue : ExchangeFeedState.Followed, feed.StateOf(BinanceCalls.User, market, mode));
            Assert.Equal(
                ExchangeFeedOutcome.Following,
                await feed.FollowAsync(BinanceCalls.User, market, mode, apiKey, secretKey, TestContext.Current.CancellationToken));
        }

        await feed.TakeAsync(TimeSpan.Zero, TestContext.Current.CancellationToken);

        // Whatever the connections of the market streams were told meanwhile, they sent nothing.
        Assert.All(streams.Sessions, session => Assert.Empty(session.Received));

        // All of the four lists, and nothing that is not on them.
        Assert.Equal(
            Reads.Concat(Orders).Concat(Settings).Concat(Feed).Order(StringComparer.Ordinal),
            binance.Calls.Select(call => $"{call.Method} {call.Address.AbsolutePath}").Distinct().Order(StringComparer.Ordinal));

        // A call that is no GET is one about an order, one of the two that set the margin of a
        // symbol, or one of the two of the account event feed. Each call about an order names
        // one order, or one pair of them, by its identifier: it carries no amount of an asset
        // to move, and no address to move it to.
        Assert.All(
            binance.Calls.Where(call => call.Method != "GET"
                && !Settings.Contains($"{call.Method} {call.Address.AbsolutePath}")
                && !Feed.Contains($"{call.Method} {call.Address.AbsolutePath}")),
            call => Assert.Contains(
                call.Query,
                parameter => parameter.Name is "newClientOrderId" or "origClientOrderId" or "clientAlgoId" or "listClientOrderId"));

        // A call of the account event feed carries the API key in its header, and nothing at
        // all in its address: it has nothing to name an order, an asset, or an address with.
        var feedCalls = binance.Calls.Where(call => Feed.Contains($"{call.Method} {call.Address.AbsolutePath}")).ToList();
        Assert.Equal(4, feedCalls.Count);
        Assert.All(feedCalls, call => Assert.Empty(call.Query));

        // On a connection of a feed the gateway sends one request, which subscribes to the
        // events of an account, on the Spot market, and nothing on the Futures market. So a
        // feed is no way to an order, and none to move funds.
        Assert.Equal(4, feeds.Sessions.Count);
        Assert.All(feeds.Sessions, session =>
        {
            if (session.Path.StartsWith("/Futures-", StringComparison.Ordinal))
            {
                Assert.Empty(session.Received);

                return;
            }

            using var request = JsonDocument.Parse(Assert.Single(session.Received));
            Assert.Equal(Subscribes, request.RootElement.GetProperty("method").GetString());
            Assert.Equal(
                ["apiKey", "signature", "timestamp"],
                request.RootElement.GetProperty("params").EnumerateObject().Select(parameter => parameter.Name));
        });

        // Each of the two settings names the symbol and what the symbol is to have, and nothing
        // else: no asset, no amount, and no address.
        Assert.All(
            binance.Calls.Where(call => Settings.Contains($"{call.Method} {call.Address.AbsolutePath}")),
            call => Assert.Equal(
                call.Address.AbsolutePath == "/fapi/v1/marginType"
                    ? ["marginType", "symbol", "recvWindow", "timestamp", "signature"]
                    : ["symbol", "leverage", "recvWindow", "timestamp", "signature"],
                call.Query.Select(parameter => parameter.Name)));

        // Every call sends nothing but its address: a call about an order as well.
        Assert.All(binance.Calls, call => Assert.Null(call.Body));

        // No call adds margin to a position, or takes margin out of one: the position of an
        // account and its funding are read, and that is all that is done about its margin.
        Assert.DoesNotContain(binance.Calls, call => call.Address.AbsolutePath == PositionMargin);
        Assert.All(
            binance.Calls.Where(call => call.Address.AbsolutePath is "/fapi/v3/positionRisk" or "/fapi/v1/income"),
            call => Assert.Equal("GET", call.Method));

        // The wallet API is asked on the real exchange only, at the address of its Spot market.
        Assert.All(
            binance.Calls.Where(call => call.Address.AbsolutePath.StartsWith("/sapi/", StringComparison.Ordinal)),
            call => Assert.Equal(BinanceCalls.HostOf(Market.Spot, TradingMode.Live), call.Address.Host));
    }

    [Fact]
    public async Task Binance_is_the_only_exchange_and_is_reached_at_the_addresses_of_the_configuration_file_only()
    {
        var binance = BinanceCalls.ThatAnswers();
        using var application = BinanceCalls.Behind(binance);

        // One adapter is behind the common interface, and the market data has one source.
        var exchange = Assert.Single(application.Services.GetServices<IExchangeAdapter>());
        var marketData = Assert.Single(application.Services.GetServices<IExchangeMarketData>());

        foreach (var (market, mode) in BinanceCalls.Pairs)
        {
            var (apiKey, secretKey) = BinanceCalls.CredentialOf(mode);
            await exchange.CheckKeyAsync(BinanceCalls.User, mode, apiKey, secretKey, TestContext.Current.CancellationToken);
            await exchange.GetServerTimeAsync(market, mode, TestContext.Current.CancellationToken);
            await exchange.GetBalancesAsync(BinanceCalls.User, market, mode, apiKey, secretKey, TestContext.Current.CancellationToken);

            await marketData.GetCandlesAsync(
                market, mode, MarketService.Symbol, CandleInterval.OneDay, TestContext.Current.CancellationToken);
            await marketData.GetPriceAsync(market, mode, MarketService.Symbol, TestContext.Current.CancellationToken);
            await marketData.GetTickerAsync(market, mode, MarketService.Symbol, TestContext.Current.CancellationToken);
            await marketData.GetSymbolsAsync(market, mode, TestContext.Current.CancellationToken);
            await marketData.GetMarkPriceAsync(mode, MarketService.Symbol, TestContext.Current.CancellationToken);
            await marketData.GetOpenInterestAsync(mode, MarketService.Symbol, TestContext.Current.CancellationToken);
        }

        // Each of the four addresses is reached, and no other.
        Assert.Equal(
            BinanceCalls.Pairs.Select(pair => BinanceCalls.HostOf(pair.Market, pair.Mode)).Order(StringComparer.Ordinal),
            binance.Calls.Select(call => call.Address.Host).Distinct().Order(StringComparer.Ordinal));
        Assert.All(binance.Calls, call => Assert.Equal("https", call.Address.Scheme));
    }

    [Fact]
    public void Every_call_to_binance_passes_the_one_place_that_takes_only_a_call_of_the_list()
    {
        const string Gateway = "Ecnanib.ExchangeGateway";
        const string TheCall = "Ecnanib.ExchangeGateway.Adapters.Binance.BinanceCall";

        // What takes a client from the host's factory, and what sends with one. A type that
        // did either beside the call could send Binance anything.
        var users = new[] { "System.Net.Http.IHttpClientFactory::", "System.Net.Http.HttpClient::", "System.Net.Http.HttpMessageInvoker::" }
            .SelectMany(method => DependencyChecker.FindCallersOf(typeof(Program).Assembly, method))
            .Where(caller => caller.StartsWith(Gateway + ".", StringComparison.Ordinal))
            .Distinct()
            .ToList();

        // The rule finds the call itself, so it would find another.
        Assert.NotEmpty(users);
        Assert.All(users, caller => Assert.StartsWith(TheCall, caller));

        // The account event feed is read on a WebSocket, which one type of the gateway opens:
        // the connection of a feed, which sends the one request that subscribes, and has no way
        // to send anything else (FR-BIN-7). The market streams are read on the same type of
        // connection, which is told what to say by its address, and is sent nothing.
        const string TheConnection = "Ecnanib.ExchangeGateway.Adapters.Binance.BinanceFeedConnection";

        var sockets = new[] { "System.Net.WebSockets.ClientWebSocket::", "System.Net.WebSockets.WebSocket::" }
            .SelectMany(method => DependencyChecker.FindCallersOf(typeof(Program).Assembly, method))
            .Where(caller => caller.StartsWith("Ecnanib.", StringComparison.Ordinal))
            .Distinct()
            .ToList();

        Assert.NotEmpty(sockets);
        Assert.All(sockets, caller => Assert.StartsWith(TheConnection, caller));
    }
}
