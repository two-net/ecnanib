using System.Net;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.Agents;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.WebUi.Live;
using Microsoft.AspNetCore.Hosting;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Markets;

/// <summary>
/// The list of the markets shows every pair that an agent can trade, on the Spot market and on
/// the USDT-margined perpetual futures, with the public market data of Binance for its Live
/// environment (FR-UI-2, FR-BIN-3), and starts an agent from a row. The strip of every page
/// shows the prices of the Spot market beside it. See docs/markets.md.
/// </summary>
/// <remarks>
/// The market watch is in the hands of the test: no test reaches Binance. The clock stands at
/// nine in the morning of 24 November 2026, UTC.
/// </remarks>
public partial class MarketsPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Markets = "/markets";
    private const string OfFutures = "/markets?market=futures";

    private const string Minus = "−";

    private static readonly DateTimeOffset Morning = new(2026, 11, 24, 9, 0, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_list_shows_each_pair_of_the_Spot_market_with_its_figures_its_trend_its_agents_and_the_way_to_a_new_agent()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var swing = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2), name: "Swing", symbol: "ETHUSDT");
        var scalp = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Scalp", symbol: "ETHUSDT", mode: TradingMode.Live);

        // An agent on the other market is no agent of this one's pair.
        await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Contract", symbol: "BTCUSDT", market: Market.Futures);

        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(
            MarketFeedState.Streaming,
            [
                StandInMarketWatch.Ticker("BTCUSDT", 60_268.01m, 1.54m, Morning.AddSeconds(-2), high: 61_000m, low: 58_237m, quoteVolume: 1_240_000_000m),
                StandInMarketWatch.Ticker("ETHUSDT", 1_672.25m, -1.63m, Morning.AddSeconds(-1), high: 1_684.31m, low: 1_603.23m, quoteVolume: 469_250_000m),
                StandInMarketWatch.Ticker("SOLUSDT", 84.66m, 0m, Morning.AddSeconds(-3), high: 86m, low: 83.5m, quoteVolume: 37_800m),
            ]));

        var markup = await client.PageAsync(Markets);
        var page = Open(markup);

        Assert.Contains("<title>Markets</title>", markup);
        Assert.Equal("Markets", Said(page.QuerySelector("main h1")));
        Assert.Equal(
            "Every pair an agent can trade, on Spot and on USDT-margined perpetual futures. Start an agent from any row.",
            Said(page.QuerySelector("main .sub")));

        // The page is of the Spot market, and leads to the futures.
        Assert.Equal(
            [("Spot", Markets, "page"), ("Futures", OfFutures, null)],
            page.QuerySelectorAll("nav#m-market a").Select(choice => (Said(choice), choice.GetAttribute("href")!, choice.GetAttribute("aria-current"))));

        // Its columns: a contract's funding rate is no column of the Spot market. The column
        // that sorts says which way round with an arrow.
        Assert.Equal(
            ["Pair", "Last price", "24h change", "24h high", "24h low", "24h volume (USDT)▼", "Trend", "Agents", "Start an agent"],
            page.QuerySelectorAll("#m-head th").Select(Said));
        Assert.Equal("The pairs of the Spot market", Said(page.QuerySelector("main table caption")));

        // The most traded pair first, each with its figures, to the places that it is quoted in.
        // What moved in a day says its sign and its arrow, and what did not move says neither.
        Assert.Equal(
            [
                new Row("BTC/USDT", "Spot", "60,268.01", "▲ +1.54%", "61,000.00", "58,237.00", "1.24B"),
                new Row("ETH/USDT", "Spot", "1,672.25", $"▼ {Minus}1.63%", "1,684.31", "1,603.23", "469.25M"),
                new Row("SOL/USDT", "Spot", "84.66", "0.00%", "86.00", "83.50", "37.8K"),
            ],
            RowsOf(page));
        Assert.Equal(["r up", "r dn", "r"], page.QuerySelectorAll("#m-body tr td:nth-of-type(2)").Select(cell => cell.ClassName!.Trim()));

        // Where the price of each pair has been going is drawn, and said in words too.
        Assert.Equal(
            ["Recent trend of BTCUSDT: up", "Recent trend of ETHUSDT: down", "Recent trend of SOLUSDT: up"],
            page.QuerySelectorAll("#m-body svg.mk-sp").Select(line => line.GetAttribute("aria-label")));

        // The agents of the user that trade a pair on this market, in either mode, each leading
        // to its screen, and "None" where there is none.
        Assert.Equal(
            ["None", "Swing, Scalp", "None"],
            page.QuerySelectorAll("#m-body tr td:nth-last-of-type(2)").Select(cell => string.Join(", ", cell.QuerySelectorAll("a, span").Select(Said))));
        Assert.Equal(
            [$"/agents/{swing}/state", $"/agents/{scalp}/state"],
            page.QuerySelectorAll("#m-body .mk-ag a.chip").Select(chip => chip.GetAttribute("href")));

        // A row starts an agent on its pair of this market, and its link names the pair.
        Assert.Equal(
            [
                ("New agent", "New agent on BTCUSDT", "/agents/new?market=Spot&symbol=BTCUSDT"),
                ("New agent", "New agent on ETHUSDT", "/agents/new?market=Spot&symbol=ETHUSDT"),
                ("New agent", "New agent on SOLUSDT", "/agents/new?market=Spot&symbol=SOLUSDT"),
            ],
            page.QuerySelectorAll("#m-body tr td:last-child a").Select(link => (Said(link), link.GetAttribute("aria-label")!, link.GetAttribute("href")!)));

        // Where the figures are from, of which environment, and when the newest was read.
        Assert.Equal(
            "Prices, volumes, and funding rates are Binance’s public market data for its Live environment, read once for each pair and " +
            "shared by every page. The screen of an agent shows the environment that the agent trades in. As of 08:59:59 UTC.",
            Said(page.QuerySelector("main p.fine")));
    }

    [Fact]
    public async Task The_futures_are_perpetual_contracts_each_with_its_funding_rate()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var contract = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Contract", symbol: "BTCUSDT", market: Market.Futures);

        watch.Say(Market.Futures, TradingMode.Live, new MarketBoard(
            MarketFeedState.Streaming,
            [
                StandInMarketWatch.Ticker(
                    "BTCUSDT", 60_234.5m, 1.55m, Morning, high: 61_010m, low: 58_200.1m, quoteVolume: 7_170_000_000m,
                    futures: new FuturesTicker(60_240m, 60_230m, 0.000063m, Morning.AddHours(7), Morning)),
            ]));

        // What the Spot market says is nothing of this page.
        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(MarketFeedState.Streaming, [StandInMarketWatch.Ticker("BTCUSDT", 1m, 9.99m, Morning)]));

        var page = Open(await client.PageAsync(OfFutures));

        Assert.Equal(
            [("Spot", Markets, null), ("Futures", OfFutures, "page")],
            page.QuerySelectorAll("nav#m-market a").Select(choice => (Said(choice), choice.GetAttribute("href")!, choice.GetAttribute("aria-current"))));
        Assert.Equal(
            ["Pair", "Last price", "24h change", "24h high", "24h low", "24h volume (USDT)▼", "Funding rate", "Trend", "Agents", "Start an agent"],
            page.QuerySelectorAll("#m-head th").Select(Said));
        Assert.Equal("The pairs of the Futures market", Said(page.QuerySelector("main table caption")));

        // The one pair that the futures have, as a contract: its price to the one place that it
        // is quoted in there, and its funding rate in percent.
        Assert.Equal([new Row("BTC/USDT", "Perpetual", "60,234.5", "▲ +1.55%", "61,010.0", "58,200.1", "7.17B")], RowsOf(page));
        Assert.Equal("0.0063%", Said(page.QuerySelector("#m-body tr td:nth-of-type(6)")));
        Assert.Equal([$"/agents/{contract}/state"], page.QuerySelectorAll("#m-body .mk-ag a.chip").Select(chip => chip.GetAttribute("href")));
        Assert.Equal("/agents/new?market=Futures&symbol=BTCUSDT", page.QuerySelector("#m-body tr td:last-child a")!.GetAttribute("href"));
        Assert.DoesNotContain("9.99", page.QuerySelector("main")!.TextContent);
    }

    [Fact]
    public async Task The_address_says_the_order_and_the_search_and_each_heading_leads_to_its_order()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(
            MarketFeedState.Streaming,
            [
                StandInMarketWatch.Ticker("BTCUSDT", 60_268.01m, 1.54m, Morning, quoteVolume: 1_240_000_000m),
                StandInMarketWatch.Ticker("ETHUSDT", 1_672.25m, -1.63m, Morning, quoteVolume: 469_250_000m),
                StandInMarketWatch.Ticker("SOLUSDT", 84.66m, 0.4m, Morning, quoteVolume: 37_800m),
            ]));

        async Task<IDocument> PageAsync(string address) => Open(await client.PageAsync(address));

        // As the address says it: by a column, one way round or the other.
        Assert.Equal(["BTC/USDT", "ETH/USDT", "SOL/USDT"], PairsOf(await PageAsync(Markets)));
        Assert.Equal(["SOL/USDT", "ETH/USDT", "BTC/USDT"], PairsOf(await PageAsync("/markets?sort=volume&dir=asc")));
        Assert.Equal(["ETH/USDT", "SOL/USDT", "BTC/USDT"], PairsOf(await PageAsync("/markets?sort=change&dir=asc")));
        Assert.Equal(["BTC/USDT", "ETH/USDT", "SOL/USDT"], PairsOf(await PageAsync("/markets?sort=price&dir=desc")));
        Assert.Equal(["SOL/USDT", "ETH/USDT", "BTC/USDT"], PairsOf(await PageAsync("/markets?sort=pair&dir=desc")));

        // The column that sorts says so to a screen reader and with an arrow, and no other does.
        var byChange = await PageAsync("/markets?sort=change&dir=asc");

        Assert.Equal(
            [(null, string.Empty), (null, string.Empty), ("ascending", "▲"), (null, string.Empty), (null, string.Empty), (null, string.Empty)],
            byChange.QuerySelectorAll("#m-head th").Take(6).Select(heading => (heading.GetAttribute("aria-sort"), Said(heading.QuerySelector(".sortc")))));

        // Each heading that sorts leads to the page in its order: the other way round for the
        // column that sorts now, and otherwise the usual way round for the column, which is
        // the name from A and a figure from the largest. The usual order is said by no word.
        Assert.Equal(
            [
                "/markets?sort=pair&dir=asc",
                "/markets?sort=price&dir=desc",
                "/markets?sort=change&dir=desc",
                "/markets",
            ],
            byChange.QuerySelectorAll("#m-head th a").Select(link => link.GetAttribute("href")));
        Assert.Equal("/markets?sort=volume&dir=asc", (await PageAsync(Markets)).QuerySelector("#m-head th[aria-sort] a")!.GetAttribute("href"));

        // A search is for a part of a symbol, in either case, and keeps the market and the order.
        var searched = await PageAsync("/markets?sort=pair&dir=desc&q=us");

        Assert.Equal(["SOL/USDT", "ETH/USDT", "BTC/USDT"], PairsOf(searched));
        Assert.Equal(["ETH/USDT"], PairsOf(await PageAsync("/markets?q=eth")));

        var form = searched.QuerySelector("main form[role='search']")!;

        Assert.Equal("get", form.GetAttribute("method"));
        Assert.Equal(Markets, form.GetAttribute("action"));
        Assert.Equal("US", form.QuerySelector("input[type='search'][name='q']")!.GetAttribute("value"));
        Assert.Equal("Search pair", form.QuerySelector("input[type='search']")!.GetAttribute("aria-label"));
        Assert.Equal(
            [("sort", "pair"), ("dir", "desc")],
            form.QuerySelectorAll("input[type='hidden']").Select(kept => (kept.GetAttribute("name")!, kept.GetAttribute("value")!)));

        // The links of the page keep what is searched for.
        Assert.Equal("/markets?market=futures&sort=pair&dir=desc&q=US", searched.QuerySelectorAll("nav#m-market a")[1].GetAttribute("href"));

        // A search that nothing matches says so, in place of the rows.
        var none = await PageAsync("/markets?q=doge");

        Assert.Empty(PairsOf(none));
        Assert.Equal("No pair matches that search.", Said(none.QuerySelector("#m-body")));
    }

    [Theory]
    [InlineData("/markets?market=spot")]
    [InlineData("/markets?market=Futures")]
    [InlineData("/markets?market=options")]
    [InlineData("/markets?sort=volume")]
    [InlineData("/markets?dir=asc")]
    [InlineData("/markets?sort=name&dir=asc")]
    [InlineData("/markets?sort=price&dir=up")]
    [InlineData("/markets?market=futures&market=futures")]
    [InlineData("/markets?page=2")]
    public async Task An_address_that_names_what_there_is_not_has_no_page(string address)
    {
        using var application = Application(new StandInMarketWatch());
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        using var answer = await client.GetAsync(address, Cancellation);

        Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
    }

    [Fact]
    public async Task A_figure_that_is_not_known_says_so_and_is_never_written_as_a_number()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // Nothing has come from Binance: every pair is listed, and none has a figure.
        var page = Open(await client.PageAsync(Markets));

        Assert.Equal(
            [
                new Row("BTC/USDT", "Spot", "Not known", "Not known", "Not known", "Not known", "Not known"),
                new Row("ETH/USDT", "Spot", "Not known", "Not known", "Not known", "Not known", "Not known"),
                new Row("SOL/USDT", "Spot", "Not known", "Not known", "Not known", "Not known", "Not known"),
            ],
            RowsOf(page));
        Assert.Empty(page.QuerySelectorAll("#m-body svg"));
        Assert.EndsWith("No figure is known at the moment.", Said(page.QuerySelector("main p.fine")));
        Assert.DoesNotMatch(@"\d", page.QuerySelector("#m-body")!.TextContent);

        // One pair is heard of: the others still say that theirs are not known, and come last.
        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(
            MarketFeedState.Stale, [StandInMarketWatch.Ticker("SOLUSDT", 84.66m, 0.4m, Morning.AddMinutes(-5), high: 86m, low: 83.5m, quoteVolume: 37_800m)]));

        page = Open(await client.PageAsync(Markets));

        Assert.Equal(
            [
                new Row("SOL/USDT", "Spot", "84.66", "▲ +0.40%", "86.00", "83.50", "37.8K"),
                new Row("BTC/USDT", "Spot", "Not known", "Not known", "Not known", "Not known", "Not known"),
                new Row("ETH/USDT", "Spot", "Not known", "Not known", "Not known", "Not known", "Not known"),
            ],
            RowsOf(page));

        // And the page says that nothing has come for a while, with when the newest was read.
        Assert.EndsWith("Nothing has come from Binance since 08:55:00 UTC.", Said(page.QuerySelector("main p.fine")));

        // The futures of the page have a contract whose funding rate is not known.
        watch.Say(Market.Futures, TradingMode.Live, new MarketBoard(MarketFeedState.Polling, [StandInMarketWatch.Ticker("BTCUSDT", 60_234.5m, 1.55m, Morning)]));

        Assert.Equal("Not known", Said(Open(await client.PageAsync(OfFutures)).QuerySelector("#m-body tr td:nth-of-type(6)")));
    }

    [Fact]
    public async Task The_pairs_are_those_of_the_file_also_while_Binance_says_nothing_of_the_market()
    {
        var watch = new StandInMarketWatch();
        var market = new StandInMarketData { Symbols = (_, _) => StandInMarketData.NoAnswer };
        using var application = Application(watch, market);
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(MarketFeedState.Streaming, [StandInMarketWatch.Ticker("ETHUSDT", 1_672.25m, 1.63m, Morning)]));

        // The rules of the market are not known, and the list is of public market data: it
        // names the pairs of the configuration file, each by its symbol.
        Assert.Equal(["ETH/USDT", "BTC/USDT", "SOL/USDT"], PairsOf(Open(await client.PageAsync(Markets))));
    }

    [Fact]
    public async Task Nothing_of_another_user_is_on_the_list_and_a_user_who_may_create_no_agent_is_led_to_none()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var ada = application.CreateClient();
        using var grace = application.CreateClient();
        var adas = await application.RegisterVerifiedAsync(Ada);
        var graces = await application.RegisterVerifiedAsync(Grace);
        await ada.SignInAsync(Ada);
        await grace.SignInAsync(Grace);

        var hers = await application.GiveAgentAsync(graces.Id, Morning.AddDays(-1), name: "Agent of Grace", symbol: "BTCUSDT");
        await application.GiveAgentAsync(adas.Id, Morning.AddDays(-1), name: "Agent of Ada", symbol: "BTCUSDT");

        // Each reads the agents of their own on the same pair, and nothing of the other's.
        var asAda = await ada.PageAsync(Markets);

        Assert.Contains("Agent of Ada", asAda);
        Assert.DoesNotContain("Agent of Grace", asAda);
        Assert.DoesNotContain(hers.ToString(), asAda);
        Assert.Contains("Agent of Grace", await grace.PageAsync(Markets));

        // Whoever may create no agent, as with an email address that is not verified, is shown
        // the markets and no way to a new agent (FR-ACC-1).
        using var una = application.CreateClient();

        Assert.Equal(RegistrationOutcome.Accepted, (await application.RegisterAsync("una@example.com")).Outcome);
        await una.SignInAsync("una@example.com");

        var asUna = Open(await una.PageAsync(Markets));

        Assert.Equal(3, PairsOf(asUna).Count);
        Assert.Empty(asUna.QuerySelectorAll("#m-body a[href^='/agents/new']"));
    }

    [Fact]
    public async Task The_list_has_a_connection_unless_the_pages_of_the_device_are_paused()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(MarketFeedState.Streaming, [StandInMarketWatch.Ticker("BTCUSDT", 60_268.01m, 1.54m, Morning)]));

        // The page is written with its figures, and with the part that follows them once it is
        // in the browser (FR-NTF-2). Writing it follows nothing for good: the watch was asked
        // to go on, and nobody is left following.
        var followed = await client.PageAsync(Markets);

        Assert.Single(ConnectedPart().Matches(MainOf(followed)));
        Assert.Contains("60,268.01", MainOf(followed));
        Assert.Equal(0, watch.Followers);
        Assert.True(watch.Followed > 0);

        // Its user pauses the pages of this device (NFR-USA-1): the list is written once, with
        // what the watch held then, and has no connection.
        using (var paused = await client.SendFormAsync(
                   "/live", string.Empty, Browser.AntiforgeryTokenIn(followed), (DeviceLive.Field, DeviceLive.Paused), ("ReturnTo", Markets)))
        {
            Assert.True(paused.IsSuccessStatusCode || paused.StatusCode == HttpStatusCode.Redirect, $"POST /live answered {(int)paused.StatusCode}.");
        }

        var written = await client.PageAsync(Markets);

        Assert.Empty(ConnectedPart().Matches(MainOf(written)));
        Assert.Contains("<div class=\"live-parts\" data-live=\"paused\">", MainOf(written));
        Assert.Contains("60,268.01", MainOf(written));
    }

    [Fact]
    public async Task The_bar_leads_a_user_to_the_markets_and_a_visitor_is_sent_to_sign_in()
    {
        using var application = Application(new StandInMarketWatch());
        using var visitor = application.CreateClient();

        Assert.Empty(Open(await visitor.PageAsync("/")).QuerySelectorAll($"header nav a[href='{Markets}']"));

        var (address, shown) = await visitor.OpenAsync(Markets);

        Assert.Equal($"{SessionAuthentication.SignInPath}?returnUrl={Uri.EscapeDataString(Markets)}", address);
        Assert.Equal("Sign in", Said(Open(shown).QuerySelector("main h1")));

        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var link = Assert.Single(Open(await client.PageAsync(Markets)).QuerySelectorAll($"header nav a[href='{Markets}']"));

        Assert.Equal("Markets", Said(link));
        Assert.Equal("page", link.GetAttribute("aria-current"));
    }

    [Fact]
    public async Task The_strip_of_every_page_shows_the_prices_of_the_Spot_market_with_when_they_were_read()
    {
        var watch = new StandInMarketWatch();
        using var application = Application(watch);
        using var visitor = application.CreateClient();
        using var client = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // Nothing has come from Binance: the strip says so, and shows no price.
        var empty = Open(await visitor.PageAsync("/"));

        Assert.Equal("Prices are from Binance’s public market data. None is known at the moment.", Said(empty.QuerySelector(".strip .simnote")));
        Assert.Empty(empty.QuerySelectorAll("#ticker a"));

        watch.Say(Market.Spot, TradingMode.Live, new MarketBoard(
            MarketFeedState.Streaming,
            [
                StandInMarketWatch.Ticker("BTCUSDT", 60_268.01m, 1.54m, Morning.AddSeconds(-4)),
                StandInMarketWatch.Ticker("ETHUSDT", 1_672.25m, -1.63m, Morning.AddSeconds(-1)),
            ]));

        // The futures are nothing of the strip.
        watch.Say(Market.Futures, TradingMode.Live, new MarketBoard(MarketFeedState.Streaming, [StandInMarketWatch.Ticker("BTCUSDT", 1m, 9.99m, Morning)]));

        // A visitor is shown the prices as they were when the page was written, without a
        // connection: the one push channel of the application is for its users (NFR-ARC-6).
        var asVisitor = await visitor.PageAsync("/");
        var strip = Open(asVisitor).QuerySelector(".strip")!;

        Assert.Empty(ConnectedPart().Matches(strip.InnerHtml));
        Assert.Equal("Prices are from Binance’s public market data, as of 08:59:59 UTC.", Said(strip.QuerySelector(".simnote")));
        Assert.Equal(
            [("BTCUSDT", "60,268.01", "▲ 1.54%", "up"), ("ETHUSDT", "1,672.25", "▼ 1.63%", "dn")],
            strip.QuerySelectorAll("#ticker a").Select(pair => (Said(pair.QuerySelector("span")), Said(pair.QuerySelector("b")), Said(pair.QuerySelector("i")), pair.QuerySelector("i")!.ClassName!)));
        Assert.All(strip.QuerySelectorAll("#ticker a"), pair => Assert.Equal(Markets, pair.GetAttribute("href")));
        Assert.Equal("Reference prices from Binance", strip.QuerySelector("#ticker")!.GetAttribute("aria-label"));

        // A user is shown the same, on every page, with the part that follows the prices.
        foreach (var address in new[] { "/", "/dashboard", "/agents", Markets })
        {
            var ofUser = Open(await client.PageAsync(address)).QuerySelector(".strip")!;

            Assert.Single(ConnectedPart().Matches(ofUser.InnerHtml));
            Assert.Equal(["BTCUSDT", "ETHUSDT"], ofUser.QuerySelectorAll("#ticker a span").Select(Said));
        }

        // Nobody is left following: a page that is written follows nothing for good.
        Assert.Equal(0, watch.Followers);

        // On pages that their user paused, the strip has no connection, and says since when
        // the pages are as they are.
        using (var paused = await client.SendFormAsync(
                   "/live", string.Empty, Browser.AntiforgeryTokenIn(await client.PageAsync("/agents")), (DeviceLive.Field, DeviceLive.Paused), ("ReturnTo", "/agents")))
        {
            Assert.True(paused.IsSuccessStatusCode || paused.StatusCode == HttpStatusCode.Redirect, $"POST /live answered {(int)paused.StatusCode}.");
        }

        var still = Open(await client.PageAsync("/agents")).QuerySelector(".strip")!;

        Assert.Empty(ConnectedPart().Matches(still.InnerHtml));
        Assert.Equal("Live updates are paused. The pages show what was so at 09:00:00 UTC.", Said(still.QuerySelector(".simnote")));
        Assert.Equal(["BTCUSDT", "ETHUSDT"], still.QuerySelectorAll("#ticker a span").Select(Said));
    }

    /// <summary>
    /// The application with a market watch of the test's, three pairs in its configuration
    /// file, and a Binance that lists them on the Spot market and one of them on the futures.
    /// </summary>
    private static AccountsApplication Application(StandInMarketWatch watch, StandInMarketData? market = null) =>
        AgentsApplication.With(
            market ?? new StandInMarketData
            {
                Symbols = (of, _) => of == Market.Spot
                    ? StandInMarketData.Listed("BTCUSDT", "ETHUSDT", "SOLUSDT")
                    : StandInMarketData.Listed("BTCUSDT"),
            },
            new TestClock(Morning),
            settings: file => file.WithJson("Binance:Symbols", "[ \"BTCUSDT\", \"ETHUSDT\", \"SOLUSDT\" ]"),
            host: host => host.ConfigureServices(services => services.AddSingleton<IExchangeMarketWatch>(watch)));

    private static IDocument Open(string markup) => new HtmlParser().ParseDocument(markup);

    /// <summary>What an element says, as it is read: its text, with every run of white space as one space.</summary>
    private static string Said(IElement? element) =>
        element is null ? string.Empty : Spaces().Replace(element.TextContent, " ").Trim();

    /// <summary>The content of a page, without its frame.</summary>
    private static string MainOf(string markup) => Open(markup).QuerySelector("main")!.InnerHtml;

    /// <summary>The names of the pairs of the list, in its order.</summary>
    private static IReadOnlyList<string> PairsOf(IDocument page) => [.. RowsOf(page).Select(row => row.Pair)];

    /// <summary>The rows of the list, in its order.</summary>
    private static IReadOnlyList<Row> RowsOf(IDocument page) =>
        [
            .. page.QuerySelectorAll("#m-body tr")
                .Where(row => row.QuerySelector("th[scope='row']") is not null)
                .Select(row =>
                {
                    var cells = row.QuerySelectorAll("td");

                    return new Row(
                        Said(row.QuerySelector(".mk-pair b")),
                        Said(row.QuerySelector(".mk-pair small")),
                        Said(cells[0]),
                        Said(cells[1]),
                        Said(cells[2]),
                        Said(cells[3]),
                        Said(cells[4]));
                }),
        ];

    /// <summary>A row of the list: a pair, what it is on its market, and its figures.</summary>
    private sealed record Row(string Pair, string Kind, string Price, string Change, string High, string Low, string Volume);

    [GeneratedRegex(@"\s+")]
    private static partial Regex Spaces();

    [GeneratedRegex("""<!--Blazor:\{"type":"server"[^>]*-->""")]
    private static partial Regex ConnectedPart();
}
