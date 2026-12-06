using System.Net;
using System.Text.Json;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.Markets;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Live;
using Ecnanib.WebUi.Pages.Agents;
using Microsoft.AspNetCore.Hosting;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// The screen of an agent shows the market of its pair (FR-RPT-2, FR-BIN-3): a bar with the
/// price of the pair and the figures of its day, the chart of its candles with their moving
/// averages, the order book, and the trades of the market with the executions of the agent
/// among them. The figures are the public market data of Binance for the market and the
/// environment that the agent trades in (FR-BIN-11), as the market watch holds them, and the
/// candles are those that the cycles of the agent are given. What is not known says so. See
/// docs/agent-screen.md.
/// </summary>
/// <remarks>
/// The market watch and the candles of the exchange are in the hands of the test: no test
/// reaches Binance. The candles close one after the other up to nine in the morning of 24
/// November 2026, UTC, where the clock stands, each ten above the one before: the newest closed
/// one opened at 100190 and closed at 100200. A page is read as it is written: what follows the
/// watch over the connection of a page is held by <c>LivePageTests</c>.
/// </remarks>
public partial class TerminalMarketTests
{
    private const string Ada = "ada@example.com";

    private const string Minus = "−";

    private static readonly DateTimeOffset Morning = new(2026, 11, 24, 9, 0, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_bar_of_the_pair_says_its_price_and_the_figures_of_its_day_in_the_environment_that_the_agent_trades_in()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var inDemo = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "In Demo");
        var inLive = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "In Live", mode: TradingMode.Live);
        var other = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Another pair", symbol: "SOLUSDT");

        // What the watch holds of the pair in each environment: it rose in the one, and fell in the other.
        watch.Say(
            Market.Spot,
            TradingMode.Demo,
            "BTCUSDT",
            CandleInterval.OneHour,
            Board(new SymbolTicker("BTCUSDT", 100_250.5m, 1_520.4m, 1.54m, 101_000m, 98_237.25m, 12_345.678m, 1_240_000_000m, Futures: null, [100_000m, 100_250.5m], Morning.AddSeconds(-1))),
            SymbolChange.Ticker);
        watch.Say(
            Market.Spot,
            TradingMode.Live,
            "BTCUSDT",
            CandleInterval.OneHour,
            Board(new SymbolTicker("BTCUSDT", 99_000m, -812.4m, -0.81m, 100_100m, 98_900m, 9_640m, 954_360_000m, Futures: null, [99_800m, 99_000m], Morning.AddSeconds(-1))),
            SymbolChange.Ticker);

        var page = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(inDemo)));
        var bar = page.QuerySelector("main section.pair")!;

        // The pair by the asset that is traded and the asset that it is priced in, with its market and the timeframe of the agent.
        Assert.Equal("The market of BTCUSDT", bar.GetAttribute("aria-label"));
        Assert.Equal("BTC/USDT", TerminalMarkup.Said(bar.QuerySelector(".pair-sym b")));
        Assert.Equal(["Spot", "1H"], bar.QuerySelectorAll(".pair-sym .chip").Select(TerminalMarkup.Said));

        // Its price, to the places that its figures have, and how far it moved in a day: with
        // its sign and an arrow as well as its colour (FR-THM-5).
        Assert.Equal("100,250.50", TerminalMarkup.Said(bar.QuerySelector("#a-px")));
        Assert.Equal("▲ +1,520.40 (+1.54%) in 24h", TerminalMarkup.Said(bar.QuerySelector("#a-chg")));
        Assert.Contains("up", bar.QuerySelector("#a-chg")!.ClassList);

        // The figures of its day, each under its name.
        Assert.Equal(
            [
                ("24h high", "a-hi", "101,000.00"),
                ("24h low", "a-lo", "98,237.25"),
                ("24h volume (BTC)", "a-vb", "12.3K"),
                ("24h volume (USDT)", "a-vq", "1.24B"),
            ],
            CellsOf(bar));

        // An agent in Live is shown the Live environment, and nothing of Demo (FR-BIN-11).
        var live = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(inLive))).QuerySelector("main section.pair")!;

        Assert.Equal("99,000.0", TerminalMarkup.Said(live.QuerySelector("#a-px")));
        Assert.Equal($"▼ {Minus}812.4 ({Minus}0.81%) in 24h", TerminalMarkup.Said(live.QuerySelector("#a-chg")));
        Assert.Contains("dn", live.QuerySelector("#a-chg")!.ClassList);
        Assert.DoesNotContain("100,250", live.TextContent);

        // Under the chart the screen says where the figures are from, and of which environment.
        Assert.Equal(
            "Market data of Binance Spot, Demo: the environment that this agent trades in.", TerminalMarkup.Said(page.QuerySelector("main .term + p.fine")));
        Assert.Equal(
            "Market data of Binance Spot, Live: the environment that this agent trades in.",
            TerminalMarkup.Said(TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(inLive))).QuerySelector("main .term + p.fine")));

        // A pair that the watch holds nothing of says so, and is never written as a number: the
        // bar says where its figures would be from in place of how far the price moved.
        var unknown = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(other))).QuerySelector("main section.pair")!;

        Assert.Equal("SOL/USDT", TerminalMarkup.Said(unknown.QuerySelector(".pair-sym b")));
        Assert.Equal(("Not known", "mut"), (TerminalMarkup.Said(unknown.QuerySelector("#a-px")), unknown.QuerySelector("#a-px")!.ClassName));
        Assert.Equal("Market data of Binance Spot, Demo: the environment that this agent trades in.", TerminalMarkup.Said(unknown.QuerySelector("#a-chg")));
        Assert.Empty(unknown.QuerySelectorAll(".pair-cells, .pcell"));

        // A page that is written follows nothing for good: the watch is asked to go on, and let go of.
        Assert.Equal(0, watch.Followers);
    }

    [Fact]
    public async Task The_bar_of_a_contract_says_its_mark_price_its_index_price_and_its_funding()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Contract", market: Market.Futures, timeframe: Timeframe.FourHours);

        SymbolTicker Ticker(FuturesTicker? contract) =>
            new("BTCUSDT", 60_234.5m, 919.3m, 1.55m, 61_010m, 58_200.1m, 119_000m, 7_170_000_000m, contract, [60_000m, 60_234.5m], Morning);

        // The statistics of the day came, and what the contract says of itself not yet.
        watch.Say(Market.Futures, TradingMode.Demo, "BTCUSDT", CandleInterval.FourHours, Board(Ticker(contract: null)), SymbolChange.Ticker);

        var before = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent))).QuerySelector("main section.pair")!;

        Assert.Equal(["Perpetual", "4H"], before.QuerySelectorAll(".pair-sym .chip").Select(TerminalMarkup.Said));
        Assert.Equal(
            [("Mark price", "a-mk", "Not known"), ("Index price", "a-ix", "Not known"), ("Funding / next at", "a-fd", "Not known")], CellsOf(before).Skip(4));

        // Then it does: the price that its positions are valued at, the index that it follows,
        // and its funding rate in percent, with when it is next paid.
        watch.Say(
            Market.Futures,
            TradingMode.Demo,
            "BTCUSDT",
            CandleInterval.FourHours,
            Board(Ticker(new FuturesTicker(60_240m, 60_230.25m, 0.000063m, Morning.AddHours(7), Morning))),
            SymbolChange.Ticker);

        var bar = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent))).QuerySelector("main section.pair")!;

        Assert.Equal(
            [
                ("24h high", "a-hi", "61,010.0"),
                ("24h low", "a-lo", "58,200.1"),
                ("24h volume (BTC)", "a-vb", "119.0K"),
                ("24h volume (USDT)", "a-vq", "7.17B"),
                ("Mark price", "a-mk", "60,240.0"),
                ("Index price", "a-ix", "60,230.3"),
                ("Funding / next at", "a-fd", "0.0063% / 16:00"),
            ],
            CellsOf(bar));
    }

    [Fact]
    public async Task The_chart_is_handed_the_candles_of_the_agent_with_their_moving_averages_and_a_table_says_the_same()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);

        // The watch holds the price, and the candle that is forming since nine.
        var forming = new ExchangeCandle(Morning, Morning.AddHours(1), 100_200m, 100_260.5m, 100_195m, 100_250.5m, 7.25m);

        watch.Say(
            Market.Spot,
            TradingMode.Demo,
            "BTCUSDT",
            CandleInterval.OneHour,
            Board(new SymbolTicker("BTCUSDT", 100_250.5m, 1_520.4m, 1.54m, 101_000m, 98_237m, 12_345m, 1_240_000_000m, Futures: null, [100_000m, 100_250.5m], Morning), forming),
            SymbolChange.Ticker | SymbolChange.Candle);

        var page = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent)));
        var chart = page.QuerySelector("main .term #a-chart")!;

        // The heading says the timeframe, and beside it the four prices of the candle that is
        // forming. What the colours of the chart mean is a legend, which is no words of the page.
        Assert.Equal("1H candles", TerminalMarkup.Said(page.QuerySelector("main .t-chart h2#chart-heading")));
        Assert.Equal(["O 100,200.0", "H 100,260.5", "L 100,195.0", "C 100,250.5"], page.QuerySelectorAll("#a-ohlc span").Select(TerminalMarkup.Said));
        Assert.Equal("true", page.QuerySelector("main .t-chart .lg")!.GetAttribute("aria-hidden"));

        // A script draws the chart from what the page says, and computes nothing: the closed
        // candles, oldest first, each with its two times as the page writes them, its four
        // prices, its volume, and its two moving averages.
        var candles = JsonDocument.Parse(chart.GetAttribute("data-candles")!).RootElement;

        Assert.Equal(("candles", AgentChart.Shown), (chart.GetAttribute("data-chart"), candles.GetArrayLength()));
        Assert.Equal(("09:00", "21 November 2026, 09:00 UTC"), (candles[0][0].GetString(), candles[0][1].GetString()));
        var newest = candles[candles.GetArrayLength() - 1];

        Assert.Equal(("08:00", "24 November 2026, 08:00 UTC"), (newest[0].GetString(), newest[1].GetString()));
        Assert.Equal([100_190m, 100_212.5m, 100_180.5m, 100_200m, 16.5m], Enumerable.Range(2, 5).Select(index => newest[index].GetDecimal()));

        // The closes rise by ten with each candle, so an average of 20 of them trails the
        // close by 95, and one of 50 by 245. An average that has too few candles is none.
        Assert.Equal((100_105m, 99_955m), (decimal.Round(newest[7].GetDecimal(), 1), decimal.Round(newest[8].GetDecimal(), 1)));
        Assert.Equal(JsonValueKind.Number, candles[0][7].ValueKind);
        Assert.Equal(JsonValueKind.Null, candles[0][8].ValueKind);

        // The candle that is forming, with the averages as they stand now, the price that the
        // symbol last traded at, how many places a price is written with, where the count of
        // the candles begins, and the asset that a volume is in.
        var live = JsonDocument.Parse(chart.GetAttribute("data-live")!).RootElement;

        Assert.Equal(("09:00", "24 November 2026, 09:00 UTC"), (live[0].GetString(), live[1].GetString()));
        Assert.Equal([100_200m, 100_260.5m, 100_195m, 100_250.5m, 7.25m], Enumerable.Range(2, 5).Select(index => live[index].GetDecimal()));
        Assert.InRange(live[7].GetDecimal(), 100_105m, 100_250.5m);
        Assert.Equal(
            ("100250.5", "1", ChartData.Plain(ChartData.NumberOf(Morning.AddHours(-AgentChart.Shown), Timeframe.OneHour)), "BTC"),
            (chart.GetAttribute("data-last"), chart.GetAttribute("data-dp"), chart.GetAttribute("data-first"), chart.GetAttribute("data-unit")));

        // What it draws is said in words for whoever does not see it, and the words that the
        // script writes beside what it draws are the page's (NFR-USA-4).
        Assert.Equal(
            "Candle chart of BTCUSDT, 1H, with its moving averages. The table under it has the same figures.", chart.GetAttribute("data-label"));
        Assert.Equal(
            TerminalPages.ChartNames.Keys.Order(StringComparer.Ordinal),
            JsonDocument.Parse(chart.GetAttribute("data-names")!).RootElement.EnumerateObject().Select(name => name.Name).Order(StringComparer.Ordinal));

        // It holds no position and has closed none: no line and no mark is drawn.
        Assert.False(chart.HasAttribute("data-lines"));
        Assert.Equal("[]", chart.GetAttribute("data-marks"));

        // The same figures as a table, which opens: the latest twelve candles, the newest
        // first, each with its averages and its relative strength.
        var table = page.QuerySelector("main details#a-tv")!;

        Assert.Equal("Show the last 12 candles as a table", TerminalMarkup.Said(table.QuerySelector("summary")));
        Assert.Equal("The latest 1H candles of BTCUSDT", TerminalMarkup.Said(table.QuerySelector("caption")));
        Assert.Equal(
            ["Candle", "Open", "High", "Low", "Close", "Volume (BTC)", "EMA 20", "EMA 50", "RSI"], table.QuerySelectorAll("thead th").Select(TerminalMarkup.Said));

        var rows = table.QuerySelectorAll("tbody tr").Select(row => row.QuerySelectorAll("th, td").Select(TerminalMarkup.Said).ToArray()).ToList();

        Assert.Equal(12, rows.Count);
        Assert.Equal(["08:00", "100,190.0", "100,212.5", "100,180.5", "100,200.0", "16.50", "100,105.0", "99,955.0", "100"], rows[0]);
        Assert.Equal(["21:00", "100,065.0", "100,102.5", "100,055.5", "100,090.0", "15.50", "99,995.0", "99,845.0", "100"], rows[^1]);
        Assert.All(table.QuerySelectorAll("tbody tr"), row => Assert.NotNull(row.QuerySelector("th[scope='row']")));

        // A candle of the watch that does not begin where the newest closed one ended is no
        // candle of this chart: nothing is worked out across a missing candle.
        watch.Say(
            Market.Spot,
            TradingMode.Demo,
            "BTCUSDT",
            CandleInterval.OneHour,
            Board(ticker: null, forming with { OpenedAt = Morning.AddHours(1), ClosedAt = Morning.AddHours(2) }),
            SymbolChange.Candle);

        var later = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent)));

        Assert.False(later.QuerySelector("#a-chart")!.HasAttribute("data-live"));
        Assert.False(later.QuerySelector("#a-chart")!.HasAttribute("data-last"));
        Assert.Equal(["O 100,190.0", "H 100,212.5", "L 100,180.5", "C 100,200.0"], later.QuerySelectorAll("#a-ohlc span").Select(TerminalMarkup.Said));
    }

    [Fact]
    public async Task The_chart_is_handed_the_lines_of_the_open_position_and_the_marks_of_the_closed_trades()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);

        // A position that its stop-loss closed three hours ago, at a loss, a trade whose
        // orders are not known, and the position that it holds now, with its protection on the exchange.
        await application.GiveOrdersAsync(ada.Id, agent, cycleId: null, Morning.AddHours(-4));
        await application.GiveTradeAsync(ada.Id, agent, Morning.AddHours(-2), resultInR: 2m);

        var held = await application.GiveTradeAsync(ada.Id, agent, Morning, holdingSeconds: 1500, closed: false);
        await application.GiveProtectionAsync(ada.Id, agent, held, OrderPurpose.StopLoss, 99_000m, Morning.AddMinutes(-25));

        var chart = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent))).QuerySelector("#a-chart")!;

        // The lines of the position: its side, its entry, the stop-loss that rests for it, and
        // from which candle on. No take-profit rests, so no line of one is drawn.
        var lines = JsonDocument.Parse(chart.GetAttribute("data-lines")!).RootElement;

        Assert.Equal((1, 100_000m, 99_000m), (lines.GetProperty("side").GetInt32(), lines.GetProperty("entry").GetDecimal(), lines.GetProperty("stop").GetDecimal()));
        Assert.Equal(JsonValueKind.Null, lines.GetProperty("target").ValueKind);
        Assert.Equal(ChartData.NumberOf(Morning.AddMinutes(-25), Timeframe.OneHour), lines.GetProperty("from").GetInt64());

        // The mark of the trade whose exit is known: where it was entered and where it was
        // closed, on which candles, its side, and that it made nothing. A trade whose exit is
        // not known has no mark.
        var mark = Assert.Single(JsonDocument.Parse(chart.GetAttribute("data-marks")!).RootElement.EnumerateArray());

        Assert.Equal(
            (ChartData.NumberOf(Morning.AddHours(-4), Timeframe.OneHour), 100_000m, 1, ChartData.NumberOf(Morning.AddHours(-4).AddMinutes(30), Timeframe.OneHour), 98_990m, false),
            (mark[0].GetInt64(), mark[1].GetDecimal(), mark[2].GetInt32(), mark[3].GetInt64(), mark[4].GetDecimal(), mark[5].GetBoolean()));
    }

    [Fact]
    public async Task The_order_book_says_the_best_levels_of_each_side_and_how_the_two_sides_weigh()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var spot = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "On Spot");
        var futures = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "On Futures", market: Market.Futures);
        var quiet = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Quiet", symbol: "SOLUSDT");

        // Ten levels on each side, half a unit apart, the best bid at 100249.5 and the best ask
        // at 100250.5: the bids grow by 0.12 a level, and the asks by 0.09.
        var depth = new MarketDepth(
            [.. Enumerable.Range(1, 10).Select(level => new DepthLevel(100_250m - (level * 0.5m), 0.12m * level))],
            [.. Enumerable.Range(1, 10).Select(level => new DepthLevel(100_250m + (level * 0.5m), 0.09m * level))],
            Morning.AddSeconds(-1));
        var ticker = new SymbolTicker("BTCUSDT", 100_250m, 1_520m, 1.54m, 101_000m, 98_237m, 12_345m, 1_240_000_000m, Futures: null, [100_000m, 100_250m], Morning);

        watch.Say(Market.Spot, TradingMode.Demo, "BTCUSDT", CandleInterval.OneHour, Board(ticker, depth: depth), SymbolChange.Ticker | SymbolChange.Depth);
        watch.Say(
            Market.Futures,
            TradingMode.Demo,
            "BTCUSDT",
            CandleInterval.OneHour,
            Board(ticker with { Futures = new FuturesTicker(100_254m, 100_251m, 0.0001m, Morning.AddHours(7), Morning) }, depth: depth),
            SymbolChange.Ticker | SymbolChange.Depth);

        var book = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(spot))).QuerySelector("main section#a-book")!;

        Assert.Equal(("Order book", "Best 9 levels each side"), (TerminalMarkup.Said(book.QuerySelector("h2#book-heading")), TerminalMarkup.Said(book.QuerySelector(".panel-h .fine"))));
        Assert.Equal(["Price (USDT)", "Amount (BTC)", "Total (BTC)"], book.QuerySelectorAll(".ob-h span").Select(TerminalMarkup.Said));

        // Nine levels of each side: the asks from the highest down, so that the best ask
        // stands next to the price in the middle, and the bids from the best down. Each with
        // its price, its amount, and the amount up to it, and how deep the book is there.
        var asks = RowsOf(book, ".ob-a .ob-row.a");
        var bids = RowsOf(book, ".ob-b .ob-row.b");

        Assert.Equal((9, 9), (asks.Count, bids.Count));
        Assert.Equal((("100,254.5", "0.81", "4.05"), ("100,250.5", "0.09", "0.09")), (asks[0], asks[^1]));
        Assert.Equal((("100,249.5", "0.12", "0.12"), ("100,245.5", "1.08", "5.40")), (bids[0], bids[^1]));
        Assert.Equal(("75.0", "1.7"), (book.QuerySelector(".ob-a .ob-row")!.GetAttribute("data-d"), book.QuerySelectorAll(".ob-a .ob-row")[^1].GetAttribute("data-d")));
        Assert.Equal(("2.2", "100.0"), (book.QuerySelector(".ob-b .ob-row")!.GetAttribute("data-d"), book.QuerySelectorAll(".ob-b .ob-row")[^1].GetAttribute("data-d")));

        // Between them the price that the pair last traded at, and how far the two sides are
        // apart. Under them how they weigh: the bids are 5.4 of the 9.45 within the levels shown.
        Assert.Equal(("100,250.0", "Spread 1.0"), (TerminalMarkup.Said(book.QuerySelector(".ob-mid b")), TerminalMarkup.Said(book.QuerySelector(".ob-mid span"))));
        Assert.Equal(["Bids 57%", "43% Asks"], book.QuerySelectorAll(".ob-ratio > span").Select(TerminalMarkup.Said));
        Assert.Equal("57", book.QuerySelector(".ob-ratio .ob-rb i")!.GetAttribute("data-basis"));

        // The rows change several times a second, so a screen reader is given a sentence in their place.
        Assert.All(book.QuerySelectorAll(".ob-a, .ob-b, .ob-rb"), rows => Assert.Equal("true", rows.GetAttribute("aria-hidden")));
        Assert.Equal(
            "Best bid 100,249.5, best ask 100,250.5. Bids are 57% of the amount within the levels shown.",
            TerminalMarkup.Said(book.QuerySelector("p.visually-hidden")));

        // The book of a contract says the mark price in the middle, which its positions are valued at.
        Assert.Equal(
            "Mark 100,254.0",
            TerminalMarkup.Said(TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(futures))).QuerySelector("#a-book .ob-mid span")));

        // A book that the watch does not hold says so.
        var none = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(quiet))).QuerySelector("main section#a-book")!;

        Assert.Equal("The order book is not available at the moment.", TerminalMarkup.Said(none.QuerySelector(".empty")));
        Assert.Empty(none.QuerySelectorAll(".ob-row"));
    }

    [Fact]
    public async Task The_trades_of_the_market_are_listed_newest_first_with_the_executions_of_the_agent_among_them()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);
        var quiet = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Quiet", symbol: "SOLUSDT");

        // The agent bought 0.01 at 100000, 31 minutes ago, and the pair of the other agent has
        // an execution too, and no trade of the market that the watch holds.
        await application.GiveOrdersAsync(ada.Id, agent, cycleId: null, Morning.AddMinutes(-31));
        await application.GiveOrdersAsync(ada.Id, quiet, cycleId: null, Morning.AddMinutes(-31));

        // Three trades of the market around it: a buy, a sell, and a buy, the newest first.
        MarketTrade[] trades =
        [
            new(1003, 1004, 100_251m, 0.02m, Morning.AddMinutes(-30), BuyerIsTaker: true),
            new(1002, 1002, 100_249.5m, 0.105m, Morning.AddMinutes(-30).AddSeconds(-30), BuyerIsTaker: false),
            new(1001, 1001, 100_250m, 1m, Morning.AddMinutes(-32), BuyerIsTaker: true),
        ];

        watch.Say(Market.Spot, TradingMode.Demo, "BTCUSDT", CandleInterval.OneHour, Board(ticker: null, trades: trades), SymbolChange.Trades);

        var tape = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent))).QuerySelector("main section#a-tape")!;

        Assert.Equal("Market trades", TerminalMarkup.Said(tape.QuerySelector("h2#tape-heading")));
        Assert.Equal(["Price (USDT)", "Amount (BTC)", "Time"], tape.QuerySelectorAll(".tp-h span").Select(TerminalMarkup.Said));

        // A buy and a sell are told apart by an arrow as well as a colour, every amount is
        // written to the same places, and the execution of the agent stands among the trades
        // by its time, and says that it is the agent's in place of a time.
        Assert.Equal(
            [
                ("tp-row buy", "▲ 100,251.0", "0.020", "08:30:00"),
                ("tp-row sell", "▼ 100,249.5", "0.105", "08:29:30"),
                ("tp-row buy own", "▲ 100,000.0", "0.010", "Agent"),
                ("tp-row buy", "▲ 100,250.0", "1.000", "08:28:00"),
            ],
            tape.QuerySelectorAll(".tp-list > div").Select(row =>
            {
                var cells = row.QuerySelectorAll("span");

                return (row.ClassName!, TerminalMarkup.Said(cells[0]), TerminalMarkup.Said(cells[1]), TerminalMarkup.Said(cells[2]));
            }));

        // The rows change as trades happen, so a screen reader is given the latest one as a sentence.
        Assert.Equal("true", tape.QuerySelector(".tp-list")!.GetAttribute("aria-hidden"));
        Assert.Equal("Latest trade: a buy of 0.020 at 100,251.0, 08:30:00.", TerminalMarkup.Said(tape.QuerySelector("p.visually-hidden")));

        // Without a trade of the market there is nothing to list: an execution of the agent
        // alone belongs to another moment of the market, and is not shown as a trade of now.
        var none = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(quiet))).QuerySelector("main section#a-tape")!;

        Assert.Equal("The trades of the market are not available at the moment.", TerminalMarkup.Said(none.QuerySelector(".empty")));
        Assert.Empty(none.QuerySelectorAll(".tp-row"));
    }

    [Fact]
    public async Task What_the_exchange_does_not_give_is_said_as_not_known_and_the_rest_of_the_screen_is_there()
    {
        // The exchange gives no candles, and the watch holds nothing at all.
        var watch = new StandInMarketWatch();
        using var application = Application(watch, new StandInMarketData());
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);

        var page = TerminalMarkup.Open(await client.PageAsync(WebUiModule.AgentStatePath(agent)));

        Assert.Equal("Not known", TerminalMarkup.Said(page.QuerySelector("#a-px")));
        Assert.Equal(
            "The candles are not known at the moment. They are read from Binance when the page is written.", TerminalMarkup.Said(page.QuerySelector(".t-chart .empty")));
        Assert.Empty(page.QuerySelectorAll("#a-chart, #a-tv, #a-ohlc span"));
        Assert.Equal("The order book is not available at the moment.", TerminalMarkup.Said(page.QuerySelector("#a-book .empty")));
        Assert.Equal("The trades of the market are not available at the moment.", TerminalMarkup.Said(page.QuerySelector("#a-tape .empty")));

        // The headings of the three parts stand all the same, and so does everything else of the screen.
        Assert.Equal(["1H candles", "Order book", "Market trades"], page.QuerySelectorAll("main .term h2").Select(TerminalMarkup.Said));
        Assert.Equal("Runner", TerminalMarkup.Said(page.QuerySelector("#a-head h1")));
        Assert.NotNull(page.QuerySelector("#a-desk .desk"));
        Assert.NotNull(page.QuerySelector("#a-side #side-position"));
    }

    [Fact]
    public async Task The_market_of_an_agent_is_given_a_connection_on_a_device_whose_pages_follow_and_none_on_one_that_paused_them()
    {
        var watch = StandInMarketWatch.Seeded(Morning);
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);
        var state = WebUiModule.AgentStatePath(agent);

        // The bar of the pair and the chart with the order book and the trades are two parts
        // that follow the market over the connection of the page, each in a part of its own.
        var following = await client.PageAsync(state);
        var page = TerminalMarkup.Open(following);
        var bar = page.QuerySelector("main section.pair")!.ParentElement!;
        var term = page.QuerySelector("main .term")!.ParentElement!;

        Assert.Equal(("live-parts", null), (bar.ClassName, bar.GetAttribute("data-live")));
        Assert.Equal(("live-parts", null), (term.ClassName, term.GetAttribute("data-live")));
        Assert.Single(ConnectedPart().Matches(bar.InnerHtml));
        Assert.Single(ConnectedPart().Matches(term.InnerHtml));
        Assert.Equal("100,250", TerminalMarkup.Said(page.QuerySelector("#a-px")));

        // Its user pauses the pages of the device, with the button of the strip.
        using (var paused = await client.SendFormAsync(
                   "/live", string.Empty, Browser.AntiforgeryTokenIn(following), (DeviceLive.Field, DeviceLive.Paused), ("ReturnTo", state)))
        {
            Assert.True(paused.IsSuccessStatusCode || paused.StatusCode == HttpStatusCode.Redirect, $"POST /live answered {(int)paused.StatusCode}.");
        }

        // The same parts are written once, with what the watch held then, and have no
        // connection: nothing of them changes by itself. They are marked, so that nothing in
        // them moves for as long as a state lasts.
        var still = TerminalMarkup.Open(await client.PageAsync(state));
        var stillBar = still.QuerySelector("main section.pair")!.ParentElement!;
        var stillTerm = still.QuerySelector("main .term")!.ParentElement!;

        Assert.Equal(("live-parts", "paused"), (stillBar.ClassName, stillBar.GetAttribute("data-live")));
        Assert.Equal(("live-parts", "paused"), (stillTerm.ClassName, stillTerm.GetAttribute("data-live")));
        Assert.Empty(ConnectedPart().Matches(still.QuerySelector("main")!.InnerHtml));
        Assert.Equal("100,250", TerminalMarkup.Said(still.QuerySelector("#a-px")));
        Assert.Equal(9, still.QuerySelectorAll("#a-book .ob-b .ob-row").Length);
        Assert.NotEmpty(still.QuerySelectorAll("#a-tape .tp-row"));
        Assert.NotNull(still.QuerySelector("#a-chart[data-candles]"));

        // Written with a page or without a connection, nothing is left following the watch.
        Assert.Equal(0, watch.Followers);
    }

    [Fact]
    public async Task The_times_of_the_market_are_in_the_time_zone_of_the_user_of_the_page()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Contract", market: Market.Futures);

        watch.Say(
            Market.Futures,
            TradingMode.Demo,
            "BTCUSDT",
            CandleInterval.OneHour,
            Board(
                new SymbolTicker(
                    "BTCUSDT", 100_250m, 1_520m, 1.54m, 101_000m, 98_237m, 12_345m, 1_240_000_000m,
                    new FuturesTicker(100_254m, 100_251m, 0.0001m, Morning.AddHours(7), Morning), [100_000m, 100_250m], Morning),
                trades: [new MarketTrade(1001, 1001, 100_250m, 1m, Morning.AddMinutes(-30), BuyerIsTaker: true)]),
            SymbolChange.Ticker | SymbolChange.Trades);

        // A browser whose device says that it is in India, five and a half hours ahead of UTC.
        using var zoned = application.CreateClient();
        await zoned.SignInFromAsync(Ada, "Asia/Kolkata");

        var page = TerminalMarkup.Open(await zoned.PageAsync(WebUiModule.AgentStatePath(agent)));

        // When the funding is next paid, when a trade happened, and when a candle opened: the
        // parts that follow the market are handed the time zone of their page (NFR-USA-3).
        Assert.Equal("0.0100% / 21:30", TerminalMarkup.Said(page.QuerySelector("#a-fd")));
        Assert.Equal("14:00:00", TerminalMarkup.Said(page.QuerySelector("#a-tape .tp-row span:last-child")));
        Assert.Equal("13:30", TerminalMarkup.Said(page.QuerySelector("#a-tv tbody th[scope='row']")));

        var candles = JsonDocument.Parse(page.QuerySelector("#a-chart")!.GetAttribute("data-candles")!).RootElement;
        var newest = candles[candles.GetArrayLength() - 1];

        Assert.Equal(("13:30", "24 November 2026, 13:30 UTC+5:30"), (newest[0].GetString(), newest[1].GetString()));
    }

    /// <summary>
    /// The application with a market watch of the test's, on a clock at nine in the morning,
    /// and with an exchange that gives the candles of every symbol up to then unless the test
    /// hands over another one.
    /// </summary>
    private static AccountsApplication Application(StandInMarketWatch watch, StandInMarketData? market = null) =>
        AgentsApplication.With(
            market ?? new StandInMarketData { Candles = (_, _, _, interval) => StandInMarketData.Rising(Morning, interval) },
            new TestClock(Morning),
            host: host => host.ConfigureServices(services => services.AddSingleton<IExchangeMarketWatch>(watch)));

    /// <summary>What the watch holds of a symbol: only what the test names of it.</summary>
    private static SymbolBoard Board(
        SymbolTicker? ticker, ExchangeCandle? forming = null, MarketDepth? depth = null, IReadOnlyList<MarketTrade>? trades = null) =>
        new(MarketFeedState.Streaming, ticker, forming, depth, trades ?? []);

    /// <summary>The figures of a bar, in its order: each as its name, the id of its value, and its value.</summary>
    private static IReadOnlyList<(string Name, string Id, string Value)> CellsOf(IElement bar) =>
        [.. bar.QuerySelectorAll(".pair-cells .pcell").Select(cell => (TerminalMarkup.Said(cell.QuerySelector(".l")), cell.QuerySelector(".v")!.Id!, TerminalMarkup.Said(cell.QuerySelector(".v"))))];

    /// <summary>The rows of a side of the book, in the order of the page: each as its price, its amount, and the amount up to it.</summary>
    private static IReadOnlyList<(string Price, string Amount, string Total)> RowsOf(IElement book, string rows) =>
    [
        .. book.QuerySelectorAll(rows).Select(row =>
        {
            var cells = row.QuerySelectorAll("span");

            return (TerminalMarkup.Said(cells[0]), TerminalMarkup.Said(cells[1]), TerminalMarkup.Said(cells[2]));
        }),
    ];

    // What a page writes for a part that is given a connection.
    [GeneratedRegex("""<!--Blazor:\{"type":"server"[^>]*-->""")]
    private static partial Regex ConnectedPart();
}
