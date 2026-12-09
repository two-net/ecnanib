using System.Net;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Notifications;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.LiveUpdates;
using Ecnanib.Tests.Notifications;
using Ecnanib.WebUi.Live;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.Dashboard;

/// <summary>
/// The dashboard shows, per mode: total equity across agents, profit and loss for the day, open
/// positions, a status card per agent, recent decisions, and alerts (FR-RPT-1). Demo and Live
/// figures are shown separately and are never combined (FR-BIN-11): the page is of one mode,
/// the one that its address says, and without one the mode that its user last chose on the
/// device, which is Live until they choose. See docs/dashboard.md.
/// </summary>
/// <remarks>
/// An agent of these tests has a capital of 1000 USDT unless a test says otherwise. The orders
/// that a test gives one are of a position that its stop-loss closed, which lost 10.7 in all.
/// The position that a test leaves open holds 0.01 that was entered at 100000. The clock stands
/// at nine in the morning of 24 November 2026, UTC, and the prices are in the hands of the test:
/// the page asks Binance for none.
/// </remarks>
public partial class DashboardPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Dashboard = "/dashboard";
    private const string OfDemo = "/dashboard?mode=demo";
    private const string OfLive = "/dashboard?mode=live";

    // The cookie that keeps the mode which the dashboard of a device was last chosen in.
    private const string ModeCookie = "__Host-ecnanib-mode";

    // What stands for the sign of a loss: the minus of a figure, and not the hyphen of a word.
    private const string Minus = "−";

    private static readonly DateTimeOffset Morning = Feeding.Morning;

    private static readonly LivePrice Bitcoin = new(Market.Spot, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.LastTraded);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_dashboard_shows_for_one_mode_its_equity_its_day_its_positions_its_agents_its_decisions_and_its_alerts()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);

        // In Demo: an agent that lost 10.7 today and holds a position, and a draft.
        var runner = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Demo runner", state: AgentState.Running);
        var draft = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-2), name: "Demo draft", symbol: "ETHUSDT");

        await application.GiveOrdersAsync(ada.User.Id, runner, cycleId: null, Morning.AddHours(-2));
        await application.GiveTradeAsync(ada.User.Id, runner, Morning, holdingSeconds: 600, closed: false);
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning.AddSeconds(-3)));

        // In Live: one agent with half the capital, which a daily loss limit halted.
        var live = await application.GiveAgentAsync(
            ada.User.Id,
            Morning.AddDays(-1),
            name: "Live swing",
            state: AgentState.Halted,
            symbol: "SOLUSDT",
            mode: TradingMode.Live,
            cause: AgentStateCause.DailyLossLimitReached,
            timeframe: Timeframe.FourHours,
            capital: 500m);

        // What their teams decided, and what the service told their user.
        var vetoed = await application.GiveCycleAsync(ada.User.Id, runner, Morning.AddHours(-1), CycleOutcome.Vetoed, orders: false);
        var held = await application.GiveCycleAsync(ada.User.Id, draft, Morning.AddHours(-3), CycleOutcome.Hold, orders: false);
        await application.GiveCycleAsync(ada.User.Id, runner, Morning.AddHours(-2), CycleOutcome.Approved, orders: false, kind: CycleKind.Test);
        var approved = await application.GiveCycleAsync(ada.User.Id, live, Morning.AddHours(-4), CycleOutcome.Approved, orders: false);

        await application.GiveNotificationAsync(
            ada.User.Id, runner, Morning.AddMinutes(-30), "Something about Demo.", NotificationType.ProtectionFailure, TradingMode.Demo);
        await application.GiveNotificationAsync(
            ada.User.Id, live, Morning.AddMinutes(-20), "Something about Live.", NotificationType.AgentHalted, TradingMode.Live);
        await application.GiveNotificationAsync(
            ada.User.Id, agentId: null, Morning.AddMinutes(-10), "Something about a key of an AI provider.", NotificationType.KeyInvalid);

        // What is told and is no critical event is no alert.
        await application.GiveNotificationAsync(
            ada.User.Id, runner, Morning.AddMinutes(-5), "A position was opened.", NotificationType.PositionOpened, TradingMode.Demo);

        var markup = await ada.Browser.PageAsync(OfDemo);
        var ofDemo = Open(markup);

        Assert.Contains("<title>Dashboard</title>", markup);
        Assert.Equal("Dashboard", Said(ofDemo.QuerySelector("main h1")));
        Assert.Equal("Demo and Live results are kept apart and never combined.", Said(ofDemo.QuerySelector("main .sub")));

        // The page is of Demo, and leads to the page of Live: one mode at a time, and the
        // choice says which one is open.
        Assert.Equal(
            [("Demo", OfDemo, "page"), ("Live", OfLive, null)],
            ofDemo.QuerySelectorAll("nav#d-mode a").Select(choice => (Said(choice), choice.GetAttribute("href")!, choice.GetAttribute("aria-current"))));
        Assert.Equal("Mode", ofDemo.QuerySelector("nav#d-mode")!.GetAttribute("aria-label"));

        var ofLive = Open(await ada.Browser.PageAsync(OfLive));

        Assert.Equal(
            [("Demo", OfDemo, null), ("Live", OfLive, "page")],
            ofLive.QuerySelectorAll("nav#d-mode a").Select(choice => (Said(choice), choice.GetAttribute("href")!, choice.GetAttribute("aria-current"))));

        // The four figures. Demo: 1000 less the 10.7, with the 2.5 that the position would make
        // at 100250, and the 1000 of the draft; the day is what they made of the 2000 that they
        // were worth as it began. Live: the capital of its one agent.
        Assert.Equal(
            [
                new Stat("Equity", "$1,991.80", "2 Demo agents"),
                new Stat("Today", $"{Minus}$8.20", $"▼ {Minus}0.41% since the UTC day began"),
                new Stat("Open positions", "1", "$1,000 position value"),
                new Stat("Running agents", "1 of 2", "Some are not running"),
            ],
            StatsOf(ofDemo));
        Assert.Equal(
            [
                new Stat("Equity", "$500.00", "1 Live agent"),
                new Stat("Today", "$0.00", "0.00% since the UTC day began"),
                new Stat("Open positions", "0", "None open"),
                new Stat("Running agents", "0 of 1", "Some are not running"),
            ],
            StatsOf(ofLive));

        // A loss is told by its sign and its arrow, and by its colour as well (FR-THM-5).
        Assert.Equal("stat-v dn", ofDemo.QuerySelector("#d-day")!.ClassName);
        Assert.Equal("stat-v", ofLive.QuerySelector("#d-day")!.ClassName!.Trim());

        // A card for each agent of the mode, which leads to the screen of the agent: its state,
        // what it trades, its mode, its equity, what it made of its capital, and what it holds.
        Assert.Equal(
            [
                new Card("Demo runner", "Running", "BTCUSDT Spot 1H DEMO", "$991.80", $"▼ {Minus}$8.20 ({Minus}0.8%) since start", "Long 0.01 BTC, +$2.50"),
                new Card("Demo draft", "Draft", "ETHUSDT Spot 1H DEMO", "$1,000.00", "$0.00 (0.0%) since start", "Draft"),
            ],
            CardsOf(ofDemo));
        Assert.Equal(
            [new Card("Live swing", "Halted", "SOLUSDT Spot 4H LIVE", "$500.00", "$0.00 (0.0%) since start", "Halted")],
            CardsOf(ofLive));
        Assert.Equal($"/agents/{runner}/state", ofDemo.QuerySelector($"a.acard[data-key='{runner}']")!.GetAttribute("href"));
        Assert.Equal($"/agents/{live}/state", ofLive.QuerySelector($"a.acard[data-key='{live}']")!.GetAttribute("href"));

        // Each card shows the team of its agent, one mark for each role, and draws how its
        // equity went, which it says in words too.
        Assert.All(
            ofDemo.QuerySelectorAll("a.acard"),
            card =>
            {
                Assert.Equal(4, card.QuerySelectorAll(".acard-team > *").Length);
                Assert.StartsWith("Equity trend of Demo ", card.QuerySelector("svg")!.GetAttribute("aria-label"));
            });

        // What moves is told what the page holds (FR-ANI-2, FR-ANI-3): a figure says its
        // value, an item its key, and the state of an agent its name. See docs/motion.md.
        Assert.Equal("991.8", ofDemo.QuerySelector($"a.acard[data-key='{runner}'] .acard-eq")!.GetAttribute("data-change"));
        Assert.Equal("Running", ofDemo.QuerySelector($"a.acard[data-key='{runner}'] .pill")!.GetAttribute("data-change"));
        Assert.Equal("Halted", ofLive.QuerySelector($"a.acard[data-key='{live}'] .pill")!.GetAttribute("data-change"));

        // The recent decisions of the mode, latest first, each leading to the timeline of its
        // cycle. The test cycle is not among them.
        Assert.Equal(
            [
                new Decision("08:00", "Demo runner", "Vetoed", "1H", $"/agents/{runner}/cycles/{vetoed}"),
                new Decision("06:00", "Demo draft", "Hold", "1H", $"/agents/{draft}/cycles/{held}"),
            ],
            DecisionsOf(ofDemo));
        Assert.Equal(
            [new Decision("24 Nov 05:00", "Live swing", "Approved", "4H", $"/agents/{live}/cycles/{approved}")],
            DecisionsOf(ofLive));

        // The alerts: the critical events that the service told its user of in the mode, newest
        // first, each leading to its agent. What is about no mode is among those of each.
        Assert.Equal(
            [
                new Alert("Key invalid", "Something about a key of an AI provider.", null),
                new Alert("Demo runner: Order or protection failure", "Something about Demo.", $"/agents/{runner}/state"),
            ],
            AlertsOf(ofDemo));
        Assert.Equal(
            [
                new Alert("Key invalid", "Something about a key of an AI provider.", null),
                new Alert("Live swing: Agent halted", "Something about Live.", $"/agents/{live}/state"),
            ],
            AlertsOf(ofLive));

        // A link that says "Open" in each row names its agent to a screen reader (NFR-USA-1).
        Assert.Equal("Open Demo runner", ofDemo.QuerySelector("#d-alerts a")!.GetAttribute("aria-label"));
        Assert.Equal("Open", Said(ofDemo.QuerySelector("#d-alerts a")));

        // Nothing of one mode is among the figures, the cards, the decisions and the alerts of
        // the other. (The setup checklist of a first-time user, above them, is about its user
        // and not about a mode: SetupChecklistPageTests holds it.)
        Assert.DoesNotContain("Live swing", OfTheMode(ofDemo));
        Assert.DoesNotContain("Something about Live.", OfTheMode(ofDemo));
        Assert.DoesNotContain("Demo runner", OfTheMode(ofLive));
        Assert.DoesNotContain("Something about Demo.", OfTheMode(ofLive));
        Assert.Empty(ofLive.QuerySelectorAll("#d-cards .mode:not(.live)"));
        Assert.Empty(ofDemo.QuerySelectorAll("#d-cards .mode.live"));
    }

    [Fact]
    public async Task A_user_who_has_no_agent_is_told_so_for_each_mode_and_is_led_to_create_one()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);

        var ofDemo = Open(await ada.Browser.PageAsync(OfDemo));
        var ofLive = Open(await ada.Browser.PageAsync(OfLive));

        // Nothing is worth nothing, and that is what the figures say.
        Assert.Equal(
            [
                new Stat("Equity", "$0.00", "0 Demo agents"),
                new Stat("Today", "$0.00", string.Empty),
                new Stat("Open positions", "0", "None open"),
                new Stat("Running agents", "0 of 0", string.Empty),
            ],
            StatsOf(ofDemo));
        Assert.Equal("0 Live agents", StatsOf(ofLive)[0].Under);

        // In place of the cards: in Demo the way to a first agent, and in Live how an agent
        // comes to be there (FR-AGT-7).
        Assert.Empty(CardsOf(ofDemo));
        Assert.Equal("No Demo agents yet. Create one.", Said(ofDemo.QuerySelector("#d-cards .empty")));
        Assert.Equal("/agents/new", ofDemo.QuerySelector("#d-cards .empty a")!.GetAttribute("href"));
        Assert.Equal("No Live agents yet. New agents start in Demo. Switch one to Live from its settings.", Said(ofLive.QuerySelector("#d-cards .empty")));
        Assert.Null(ofLive.QuerySelector("#d-cards .empty a"));

        foreach (var page in new[] { ofDemo, ofLive })
        {
            Assert.Equal("No decisions yet.", Said(page.QuerySelector("#d-act")));
            Assert.Equal("No alerts. Halts, key problems, and retired models appear here.", Said(page.QuerySelector("#d-alerts")));
        }
    }

    [Fact]
    public async Task The_address_of_the_page_says_its_mode_and_an_address_of_a_mode_that_there_is_not_has_no_page()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);

        // One address for each mode, in one spelling.
        foreach (var address in new[] { "/dashboard?mode=Demo", "/dashboard?mode=Live", "/dashboard?mode=both", "/dashboard?mode=live&mode=live", "/dashboard?mode=demo&mode=live", "/dashboard?mode=" })
        {
            using var answer = await ada.Browser.GetAsync(address, Cancellation);

            Assert.True(answer.StatusCode == HttpStatusCode.NotFound, $"GET {address} answered {(int)answer.StatusCode}.");
        }

        // An address of a mode that there is not chooses nothing.
        Assert.Equal("Live", OpenIn(await ada.Browser.PageAsync(Dashboard)));

        foreach (var (address, mode) in new[] { (OfDemo, "Demo"), (OfLive, "Live") })
        {
            Assert.Equal(mode, OpenIn(await ada.Browser.PageAsync(address)));
        }
    }

    [Fact]
    public async Task Without_a_mode_in_its_address_the_page_is_of_Live_until_its_user_chooses_and_then_of_the_mode_that_was_chosen_last()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-2), name: "Demo draft");
        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Live swing", symbol: "SOLUSDT", mode: TradingMode.Live);

        // A device that has chosen nothing: the dashboard opens in Live, and keeps nothing for
        // being opened.
        using (var first = await ada.Browser.GetAsync(Dashboard, Cancellation))
        {
            var page = Open(await first.Content.ReadAsStringAsync(Cancellation));

            Assert.Equal("Live", OpenIn(page));
            Assert.Equal(new Stat("Equity", "$1,000.00", "1 Live agent"), StatsOf(page)[0]);
            Assert.Equal(["Live swing"], CardsOf(page).Select(card => card.Name));
            Assert.DoesNotContain(CookiesOf(first), cookie => cookie.StartsWith(ModeCookie, StringComparison.Ordinal));
        }

        // Its user chooses Demo, with the link beside the heading: the device keeps the choice,
        // for a year, in a cookie that the server alone reads.
        using (var chosen = await ada.Browser.GetAsync(OfDemo, Cancellation))
        {
            Assert.Equal("Demo", OpenIn(await chosen.Content.ReadAsStringAsync(Cancellation)));

            var kept = Assert.Single(CookiesOf(chosen), cookie => cookie.StartsWith(ModeCookie, StringComparison.Ordinal));

            Assert.StartsWith($"{ModeCookie}=demo;", kept);

            foreach (var attribute in new[] { "max-age=31536000", "path=/", "secure", "samesite=lax", "httponly" })
            {
                Assert.Contains($"; {attribute}", kept, StringComparison.OrdinalIgnoreCase);
            }
        }

        // From then on the dashboard opens in Demo, from the bar and from every other link
        // that names no mode, and each time it does it says so in its choice.
        foreach (var _ in Enumerable.Range(0, 2))
        {
            var page = Open(await ada.Browser.PageAsync(Dashboard));

            Assert.Equal("Demo", OpenIn(page));
            Assert.Equal(["Demo draft"], CardsOf(page).Select(card => card.Name));
            Assert.Equal(
                [("Demo", OfDemo, "page"), ("Live", OfLive, null)],
                page.QuerySelectorAll("nav#d-mode a").Select(choice => (Said(choice), choice.GetAttribute("href")!, choice.GetAttribute("aria-current"))));
        }

        // And in Live again once Live is chosen.
        Assert.Equal("Live", OpenIn(await ada.Browser.PageAsync(OfLive)));
        Assert.Equal("Live", OpenIn(await ada.Browser.PageAsync(Dashboard)));

        // It is of the device, and not of the account: on another device the same user has
        // chosen nothing.
        using var elsewhere = application.CreateClient();
        await elsewhere.SignInAsync(Ada);
        await ada.Browser.PageAsync(OfDemo);

        Assert.Equal("Live", OpenIn(await elsewhere.PageAsync(Dashboard)));
        Assert.Equal("Demo", OpenIn(await ada.Browser.PageAsync(Dashboard)));
    }

    [Fact]
    public async Task A_page_that_asks_for_itself_again_chooses_no_mode()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);

        // A dashboard of Live is left open in one window, and its user chooses Demo in another.
        await ada.Browser.PageAsync(OfLive);
        await ada.Browser.PageAsync(OfDemo);

        // The page of Live follows what changes, and asks for itself again as it said that it
        // would: it stays the page of Live, and takes nothing back of what its user chose.
        feeding.Application.ConnectedSession.ExpectsPageAgain(ada.Connection, OfLive);

        Assert.Equal("Live", OpenIn(await ada.Browser.AskAgainAsync(OfLive)));
        Assert.Equal("Demo", OpenIn(await ada.Browser.PageAsync(Dashboard)));

        // Its word is good for one request. Asked for once more, without that word, the page
        // is asked for by its user as far as anyone knows, which is a choice.
        Assert.Equal("Live", OpenIn(await ada.Browser.AskAgainAsync(OfLive)));
        Assert.Equal("Live", OpenIn(await ada.Browser.PageAsync(Dashboard)));

        // A page without a mode in its address follows what was chosen last when it asks for
        // itself again, as whenever it is written.
        await ada.Browser.PageAsync(OfDemo);
        feeding.Application.ConnectedSession.ExpectsPageAgain(ada.Connection, Dashboard);

        Assert.Equal("Demo", OpenIn(await ada.Browser.AskAgainAsync(Dashboard)));
    }

    [Theory]
    [InlineData("both")]
    [InlineData("Demo")]
    [InlineData("")]
    public async Task A_device_whose_cookie_says_no_mode_has_chosen_none(string said)
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);

        using var request = new HttpRequestMessage(HttpMethod.Get, Dashboard);
        request.Headers.Add("Cookie", $"{ModeCookie}={said}");

        using var answer = await ada.Browser.SendAsync(request, Cancellation);

        Assert.Equal(HttpStatusCode.OK, answer.StatusCode);
        Assert.Equal("Live", OpenIn(await answer.Content.ReadAsStringAsync(Cancellation)));
    }

    [Fact]
    public async Task Demo_and_Live_are_never_added_up_also_for_an_agent_that_was_switched_from_one_to_the_other()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Switched", state: AgentState.Stopped);
        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Stays", symbol: "ETHUSDT", capital: 300m);

        // What it did in Demo: it lost 10.7, its team decided, and its user was told.
        await application.GiveOrdersAsync(ada.User.Id, agent, cycleId: null, Morning.AddHours(-2));
        var decided = await application.GiveCycleAsync(ada.User.Id, agent, Morning.AddHours(-2), CycleOutcome.Approved, orders: false);
        await application.GiveNotificationAsync(
            ada.User.Id, agent, Morning.AddHours(-1), "The stop-loss of the position in BTCUSDT (Demo) could not be placed.", NotificationType.ProtectionFailure, TradingMode.Demo);

        var before = Open(await ada.Browser.PageAsync(OfDemo));

        Assert.Equal(new Stat("Equity", "$1,289.30", "2 Demo agents"), StatsOf(before)[0]);
        Assert.Equal($"{Minus}$10.70", StatsOf(before)[1].Value);
        Assert.Equal(new Stat("Equity", "$0.00", "0 Live agents"), StatsOf(Open(await ada.Browser.PageAsync(OfLive)))[0]);

        // Its user switches it to Live, where it has done nothing yet.
        await using (var context = await application.Contexts.CreateDbContextAsync(Cancellation))
        {
            await context.Set<Agent>()
                .Where(stored => stored.Id == agent)
                .ExecuteUpdateAsync(row => row.SetProperty(stored => stored.Mode, TradingMode.Live), Cancellation);
        }

        var ofDemo = Open(await ada.Browser.PageAsync(OfDemo));
        var ofLive = Open(await ada.Browser.PageAsync(OfLive));

        // In Live it is worth its capital, and has made nothing: what it lost in Demo is no
        // loss of Live. Its card is in Live, and in Live alone.
        Assert.Equal(new Stat("Equity", "$1,000.00", "1 Live agent"), StatsOf(ofLive)[0]);
        Assert.Equal("$0.00", StatsOf(ofLive)[1].Value);
        Assert.Equal(["Switched"], CardsOf(ofLive).Select(card => card.Name));

        // Demo adds up the agent that is in Demo, and nothing of the one that left it.
        Assert.Equal(new Stat("Equity", "$300.00", "1 Demo agent"), StatsOf(ofDemo)[0]);
        Assert.Equal("$0.00", StatsOf(ofDemo)[1].Value);
        Assert.Equal(["Stays"], CardsOf(ofDemo).Select(card => card.Name));

        // What its team decided in Demo, and what its user was told about Demo, stay with Demo:
        // each says the mode that it happened in, and not the mode that the agent is in now.
        Assert.Equal([new Decision("07:00", "Switched", "Approved", "1H", $"/agents/{agent}/cycles/{decided}")], DecisionsOf(ofDemo));
        Assert.Equal(
            [new Alert("Switched: Order or protection failure", "The stop-loss of the position in BTCUSDT (Demo) could not be placed.", $"/agents/{agent}/state")],
            AlertsOf(ofDemo));
        Assert.Empty(DecisionsOf(ofLive));
        Assert.Empty(AlertsOf(ofLive));

        var said = ofDemo.QuerySelector("main")!.TextContent + ofLive.QuerySelector("main")!.TextContent;

        Assert.DoesNotContain("10.70", said);
        Assert.DoesNotContain("1,289.30", said);
        Assert.DoesNotContain("1,300.00", said);
    }

    [Fact]
    public async Task What_is_not_known_is_said_as_not_known_and_never_as_a_number()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var holds = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Holds", state: AgentState.Running);

        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-2), name: "Idle", symbol: "ETHUSDT");
        await application.GiveOrdersAsync(ada.User.Id, holds, cycleId: null, Morning.AddHours(-2));
        await application.GiveTradeAsync(ada.User.Id, holds, Morning, holdingSeconds: 600, closed: false);

        // Nobody follows the price of what the agent holds yet, and the page asks Binance for
        // none: what the position is worth is not known, and so is everything that it is part of.
        var unknown = Open(await ada.Browser.PageAsync(OfDemo));

        Assert.Equal(
            [
                new Stat("Equity", "Not known at the moment", "2 Demo agents"),
                new Stat("Today", "Not known at the moment", string.Empty),
                new Stat("Open positions", "1", "$1,000 position value"),
                new Stat("Running agents", "1 of 2", "Some are not running"),
            ],
            StatsOf(unknown));
        Assert.Equal(
            [
                new Card("Holds", "Running", "BTCUSDT Spot 1H DEMO", "Not known at the moment", "Not known at the moment", "Long 0.01 BTC"),
                new Card("Idle", "Draft", "ETHUSDT Spot 1H DEMO", "$1,000.00", "$0.00 (0.0%) since start", "Draft"),
            ],
            CardsOf(unknown));

        // Not what is settled of it, and not the sum of the agents that are known.
        var said = unknown.QuerySelector("main")!.TextContent;

        Assert.DoesNotContain("989.30", said);
        Assert.DoesNotContain("1,989.30", said);
        Assert.DoesNotContain("10.70", said);

        // The price is read: a loss is written with its sign, and nothing relies on a colour.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(99_400m, Morning.AddSeconds(-1)));

        var known = Open(await ada.Browser.PageAsync(OfDemo));

        Assert.Equal(new Stat("Equity", "$1,983.30", "2 Demo agents"), StatsOf(known)[0]);
        Assert.Equal($"{Minus}$16.70", StatsOf(known)[1].Value);
        Assert.Equal($"Long 0.01 BTC, {Minus}$6.00", CardsOf(known)[0].Position);
        Assert.DoesNotContain("Not known", known.QuerySelector("main")!.TextContent);
    }

    [Fact]
    public async Task Amounts_in_different_assets_are_not_added_up()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);

        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "In tether", mode: TradingMode.Live);
        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-2), name: "Also in tether", symbol: "ETHUSDT", mode: TradingMode.Live, capital: 250m);
        await application.GiveAgentAsync(
            ada.User.Id, Morning.AddDays(-1), name: "In coin", symbol: "BTCUSDC", mode: TradingMode.Live, quoteAsset: "USDC", capital: 300m);

        var ofLive = Open(await ada.Browser.PageAsync(OfLive));

        // One figure for each asset, by the name of the asset, each saying which asset it is
        // in: 300 of one and 1250 of the other are not 1550 of anything.
        Assert.Equal(new Stat("Equity", "$300.00 USDC · $1,250.00 USDT", "3 Live agents"), StatsOf(ofLive)[0]);
        Assert.Equal(new Stat("Today", "$0.00 USDC · $0.00 USDT", string.Empty), StatsOf(ofLive)[1]);
        Assert.DoesNotContain("1,550", ofLive.QuerySelector("main")!.TextContent);
        Assert.Equal(["$1,000.00", "$250.00", "$300.00"], CardsOf(ofLive).Select(card => card.Equity));
    }

    [Fact]
    public async Task Nothing_of_another_user_is_on_the_dashboard()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var hers = await application.GiveAgentAsync(grace.User.Id, Morning.AddDays(-3), name: "Scalp of Grace", state: AgentState.Running);
        var live = await application.GiveAgentAsync(
            grace.User.Id, Morning.AddDays(-3), name: "Live of Grace", symbol: "ETHUSDT", mode: TradingMode.Live, capital: 777.5m);

        await application.GiveOrdersAsync(grace.User.Id, hers, cycleId: null, Morning.AddHours(-2));
        await application.GiveTradeAsync(grace.User.Id, hers, Morning, closed: false);
        await application.GiveCycleAsync(grace.User.Id, live, Morning.AddHours(-1), CycleOutcome.Reduced, orders: false);
        await application.GiveNotificationAsync(grace.User.Id, hers, Morning, "Told to Grace about Demo.", mode: TradingMode.Demo);
        await application.GiveNotificationAsync(grace.User.Id, live, Morning, "Told to Grace about Live.", mode: TradingMode.Live);
        await application.GiveNotificationAsync(grace.User.Id, agentId: null, Morning, "Told to Grace about her key.", NotificationType.KeyInvalid);
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning));

        var before = application.RowsOf(grace.User.Id);

        // Ada has one agent of her own, and reads that alone: every part is asked for by owner.
        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Swing of Ada", symbol: "SOLUSDT");

        foreach (var address in new[] { Dashboard, OfDemo, OfLive })
        {
            var markup = await ada.Browser.PageAsync(address);

            Assert.DoesNotContain("of Grace", markup);
            Assert.DoesNotContain("Told to Grace", markup);
            Assert.DoesNotContain("777.5", markup);
            Assert.DoesNotContain("991.8", markup);
            Assert.DoesNotContain("Reduced", markup);
            Assert.DoesNotContain(hers.ToString(), markup);
            Assert.DoesNotContain(live.ToString(), markup);
        }

        Assert.Equal(new Stat("Equity", "$1,000.00", "1 Demo agent"), StatsOf(Open(await ada.Browser.PageAsync(OfDemo)))[0]);
        Assert.Equal(new Stat("Equity", "$0.00", "0 Live agents"), StatsOf(Open(await ada.Browser.PageAsync(OfLive)))[0]);

        // And Grace reads her own, in each mode.
        var graces = Open(await grace.Browser.PageAsync(OfDemo));
        var gracesLive = Open(await grace.Browser.PageAsync(OfLive));

        Assert.Equal(new Stat("Equity", "$991.80", "1 Demo agent"), StatsOf(graces)[0]);
        Assert.Equal($"{Minus}$8.20", StatsOf(graces)[1].Value);
        Assert.Equal(new Stat("Equity", "$777.50", "1 Live agent"), StatsOf(gracesLive)[0]);
        Assert.Equal(["Told to Grace about her key.", "Told to Grace about Demo."], AlertsOf(graces).Select(alert => alert.Says).Order(StringComparer.Ordinal).Reverse());
        Assert.Contains("Told to Grace about Live.", AlertsOf(gracesLive).Select(alert => alert.Says));
        Assert.DoesNotContain("Swing of Ada", graces.Body!.TextContent + gracesLive.Body!.TextContent);

        // Reading the page writes nothing.
        Assert.Equal(before, application.RowsOf(grace.User.Id));
    }

    [Fact]
    public async Task The_alerts_are_the_latest_six_critical_events_of_a_mode_whether_they_were_read_or_not()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Swing");

        // Eight about Demo, a minute apart, one about Live, and one of another user.
        var raised = new List<Guid>();

        for (var minute = 1; minute <= 8; minute++)
        {
            raised.Add(await application.GiveNotificationAsync(
                ada.User.Id, agent, Morning.AddMinutes(-60 + minute), $"What happened in minute {minute}.", mode: TradingMode.Demo));
        }

        await application.GiveNotificationAsync(ada.User.Id, agentId: null, Morning, "Your Binance key for Live was refused.", NotificationType.KeyInvalid, TradingMode.Live);
        await application.GiveNotificationAsync(grace.User.Id, agentId: null, Morning, "Told to Grace.", mode: TradingMode.Demo);

        // The latest six of Demo, latest first.
        var ofDemo = Open(await ada.Browser.PageAsync(OfDemo));

        Assert.Equal(
            Enumerable.Range(3, 6).Reverse().Select(minute => $"What happened in minute {minute}."),
            AlertsOf(ofDemo).Select(alert => alert.Says));

        // A key of Binance for Live is an alert of Live, though it names no agent, and of Live alone.
        Assert.Equal(["Your Binance key for Live was refused."], AlertsOf(Open(await ada.Browser.PageAsync(OfLive))).Select(alert => alert.Says));

        // The alerts are what happened, and one that was read happened: reading the newest
        // takes nothing off the list. The page marks nothing as read: it has no form of its own
        // for that, and the list in the bar is where what is new is read.
        await using (var context = await application.Contexts.CreateDbContextAsync(Cancellation))
        {
            await context.Set<Notification>()
                .Where(notification => notification.Id == raised[7])
                .ExecuteUpdateAsync(row => row.SetProperty(notification => notification.IsRead, true), Cancellation);
        }

        var after = Open(await ada.Browser.PageAsync(OfDemo));

        Assert.Equal(AlertsOf(ofDemo), AlertsOf(after));
        Assert.Empty(after.QuerySelectorAll("main #d-alerts form"));
    }

    [Fact]
    public async Task The_figure_of_the_running_agents_says_when_the_global_halt_is_on()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);

        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Runs", state: AgentState.Running);
        await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-2), name: "Runs too", symbol: "ETHUSDT", state: AgentState.Running);

        Assert.Equal(new Stat("Running agents", "2 of 2", "All running"), StatsOf(Open(await ada.Browser.PageAsync(OfDemo)))[3]);

        // The operator halts every agent (FR-OPS-3): the agents keep their state, and the
        // figure says why none of them trades.
        StoredFlag.GiveGlobalHalt(application.Database, on: true, Morning);

        Assert.Equal(new Stat("Running agents", "2 of 2", "Global halt is on"), StatsOf(Open(await ada.Browser.PageAsync(OfDemo)))[3]);
    }

    [Fact]
    public async Task The_bar_at_the_top_leads_to_the_dashboard_and_a_visitor_is_sent_to_sign_in()
    {
        using var feeding = new Feeding();
        using var visitor = feeding.Application.CreateClient();

        // A visitor could not open it, and the bar does not show the way.
        Assert.False(BarLeadsToIt(await visitor.PageAsync("/")));

        var (address, shown) = await visitor.OpenAsync(Dashboard);

        Assert.Equal($"{SessionAuthentication.SignInPath}?returnUrl={Uri.EscapeDataString(Dashboard)}", address);
        Assert.Equal("Sign in", Said(Open(shown).QuerySelector("main h1")));

        var ada = await feeding.SignedInAsync(Ada);

        Assert.True(BarLeadsToIt(await ada.Browser.PageAsync("/")));
        Assert.True(BarLeadsToIt(await ada.Browser.PageAsync("/agents")));
        Assert.True(BarLeadsToIt(await ada.Browser.PageAsync(Dashboard)));
    }

    private static IDocument Open(string markup) => new HtmlParser().ParseDocument(markup);

    /// <summary>The mode that a page of the dashboard says it is of, with its choice: the link that says it is open.</summary>
    private static string OpenIn(string markup) => OpenIn(Open(markup));

    /// <inheritdoc cref="OpenIn(string)"/>
    private static string OpenIn(IDocument page) => Said(Assert.Single(page.QuerySelectorAll("nav#d-mode a[aria-current='page']")));

    /// <summary>The cookies that an answer sets, each as the answer says it.</summary>
    private static IReadOnlyList<string> CookiesOf(HttpResponseMessage answer) =>
        answer.Headers.TryGetValues("Set-Cookie", out var cookies) ? [.. cookies] : [];

    /// <summary>What an element says, as it is read: its text, with every run of white space as one space.</summary>
    private static string Said(IElement? element) =>
        element is null ? string.Empty : Spaces().Replace(element.TextContent, " ").Trim();

    /// <summary>Whether the bar at the top of a page has a link to the dashboard that says so.</summary>
    private static bool BarLeadsToIt(string markup) =>
        Open(markup).QuerySelectorAll($"header a[href='{Dashboard}']").Any(link => Said(link) == "Dashboard");

    /// <summary>What the parts of the page that are of its mode say: its figures, its cards, its decisions, and its alerts.</summary>
    private static string OfTheMode(IDocument page) =>
        string.Join('\n', page.QuerySelectorAll("section.stats, #d-cards, #d-act, #d-alerts").Select(part => part.TextContent));

    /// <summary>The four figures of the page, in the order that they are on it.</summary>
    private static IReadOnlyList<Stat> StatsOf(IDocument page) =>
        [
            .. page.QuerySelectorAll("section.stats .stat")
                .Select(stat => new Stat(Said(stat.QuerySelector(".stat-l")), Said(stat.QuerySelector(".stat-v")), Said(stat.QuerySelector(".stat-d")))),
        ];

    /// <summary>The cards of the agents of the page, in the order that they are on it.</summary>
    private static IReadOnlyList<Card> CardsOf(IDocument page) =>
        [
            .. page.QuerySelectorAll("#d-cards a.acard")
                .Select(card => new Card(
                    Said(card.QuerySelector(".acard-n")),
                    Said(card.QuerySelector(".pill")),
                    string.Join(' ', card.QuerySelectorAll(".acard-m > *").Select(Said)),
                    Said(card.QuerySelector(".acard-eq")),
                    Said(card.QuerySelector(":scope > .stat-d")),
                    Said(card.QuerySelector(".acard-pos > span:first-child")))),
        ];

    /// <summary>The recent decisions of the page, in the order that they are on it.</summary>
    private static IReadOnlyList<Decision> DecisionsOf(IDocument page) =>
        [
            .. page.QuerySelectorAll("#d-act a.act")
                .Select(row => new Decision(
                    Said(row.QuerySelector(".t")),
                    Said(row.QuerySelector(".ax b")),
                    Said(row.QuerySelector(".ax .chip")),
                    Said(row.QuerySelector(":scope > .chip")),
                    row.GetAttribute("href")!)),
        ];

    /// <summary>The alerts of the page, in the order that they are on it.</summary>
    private static IReadOnlyList<Alert> AlertsOf(IDocument page) =>
        [
            .. page.QuerySelectorAll("#d-alerts .act")
                .Select(row => new Alert(Said(row.QuerySelector("b")), Said(row.QuerySelector(".fine")), row.QuerySelector("a")?.GetAttribute("href"))),
        ];

    /// <summary>A figure of the page: its name, what it says, and what it says under that.</summary>
    private sealed record Stat(string Name, string Value, string Under);

    /// <summary>What the card of an agent says.</summary>
    private sealed record Card(string Name, string State, string Trades, string Equity, string SinceStart, string Position);

    /// <summary>A row of the recent decisions.</summary>
    private sealed record Decision(string At, string Agent, string Outcome, string Timeframe, string Leads);

    /// <summary>A row of the alerts.</summary>
    private sealed record Alert(string Heading, string Says, string? Leads);

    [GeneratedRegex(@"\s+")]
    private static partial Regex Spaces();
}
