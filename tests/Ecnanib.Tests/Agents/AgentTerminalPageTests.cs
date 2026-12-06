using System.Net;
using AngleSharp.Dom;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Notifications;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.AiProviderGateway;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Credentials;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.LiveUpdates;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Notifications;
using Ecnanib.Tests.Settings;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Live;
using Ecnanib.WebUi.Pages.Agents;
using Microsoft.AspNetCore.Hosting;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// The screen of an agent is its terminal (FR-UI-2, FR-RPT-2): a head with the state of the
/// agent and the controls of that state (FR-AGT-1, FR-AGT-12, FR-UI-3), what its user was told
/// about it and has not read (FR-NTF-1), its position with its figures and its limits beside its
/// records, and the records one part at a time, each at an address of its own: its decisions,
/// its orders (FR-BIN-9), its trades, its performance, its prompts (FR-PRM-7), its lessons
/// (FR-EXP-7), and the changes of its state (FR-AGT-10). A test cycle is run from it
/// (FR-CYC-12). An address that names what there is not has no page, and every part is asked
/// for by owner (NFR-SEC-3). See docs/agent-screen.md.
/// </summary>
/// <remarks>
/// What the screen shows of the team, the figures, the trades, and the decisions is held by
/// <see cref="AgentScreenPageTests"/>, the desk by <see cref="DeskBuilderTests"/>, and the
/// market of the agent by <see cref="TerminalMarketTests"/>. The clock stands at nine in the
/// morning of 24 November 2026, UTC, and the prices are in the hands of the test.
/// </remarks>
public class AgentTerminalPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Minus = "−";

    private static readonly DateTimeOffset Morning = Feeding.Morning;

    private static readonly LivePrice Bitcoin = new(Market.Spot, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.LastTraded);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    /// <summary>What the head offers an agent in each state, in the order of the page, when the agent holds nothing.</summary>
    public static TheoryData<AgentState, string[]> Offered => new()
    {
        { AgentState.Draft, ["Start", "Run a test cycle", "Edit"] },
        { AgentState.Running, ["Pause", "Run a test cycle", "Stop", "Edit"] },
        { AgentState.Paused, ["Resume", "Run a test cycle", "Stop", "Edit"] },
        { AgentState.Halted, ["Resume", "Run a test cycle", "Stop", "Edit"] },
        { AgentState.AttentionRequired, ["Resume", "Run a test cycle", "Stop", "Edit"] },
        { AgentState.Stopped, ["Start", "Run a test cycle", "Edit"] },
    };

    [Theory]
    [MemberData(nameof(Offered))]
    public async Task The_head_says_the_state_of_the_agent_and_offers_the_controls_of_that_state_in_its_mode(AgentState state, string[] offered)
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var inDemo = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "In Demo", state: state);
        var inLive = await application.GiveAgentAsync(
            ada.User.Id, Morning.AddDays(-1), name: "In Live", state: state, symbol: "SOLUSDT", mode: TradingMode.Live);

        foreach (var (agent, name, mode) in new[] { (inDemo, "In Demo", TradingMode.Demo), (inLive, "In Live", TradingMode.Live) })
        {
            var markup = await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent));
            var page = TerminalMarkup.Open(markup);

            // The one heading of the page is the name of the agent, under the way back to the
            // list, with the badge of its mode and its state beside it, and why under them.
            Assert.Contains($"<title>State of the agent {name}</title>", markup);
            Assert.Equal(name, TerminalMarkup.Said(Assert.Single(page.QuerySelectorAll("h1"))));
            Assert.Equal(("Agents", "/agents"), (TerminalMarkup.Said(page.QuerySelector("#a-head .crumb a")), page.QuerySelector("#a-head .crumb a")!.GetAttribute("href")));
            Assert.Equal(mode == TradingMode.Live ? "mode live" : "mode", page.QuerySelector("#a-head .mode")!.ClassName);
            Assert.Equal(mode == TradingMode.Live ? "LIVE" : "DEMO", TerminalMarkup.ModeOn(page));
            Assert.Equal(AgentPages.Describe(state), TerminalMarkup.StateOn(page));
            Assert.Contains("You created the agent.", TerminalMarkup.WhyOn(page));

            // The state is told by a mark of its own as well as by its name (FR-THM-5).
            Assert.Equal(AgentPages.PillClassOf(state), page.QuerySelector("#a-head .pill")!.ClassName);

            // The controls of its state, and no other. Starting, pausing, and resuming are one
            // press in Demo, and lead to the page that asks once more in Live (FR-UI-3). A
            // test cycle places no order, so it is one press in either mode. Stopping asks
            // once more in either.
            var controls = TerminalMarkup.ControlsOn(page);

            Assert.Equal(offered, controls.Select(control => control.Says));
            Assert.Equal(
                offered.Select(says => says switch
                {
                    "Start" or "Pause" or "Resume" when mode == TradingMode.Demo =>
                        new Control(says, ControlKind.Form, $"{says.ToLowerInvariant()}-agent"),
                    "Start" or "Pause" or "Resume" =>
                        new Control(says, ControlKind.AsksFirst, AgentBrowser.ConfirmControlPage(agent, says.ToLowerInvariant())),
                    "Run a test cycle" => new Control(says, ControlKind.Form, AgentBrowser.TestCycleForm),
                    "Stop" => new Control(says, ControlKind.AsksFirst, AgentBrowser.StopAgentPage(agent)),
                    _ => new Control(says, ControlKind.Link, AgentBrowser.AgentPage(agent)),
                }),
                controls);

            // Each form carries the token against request forgery, and is posted to the screen itself.
            Assert.All(
                page.QuerySelectorAll("#a-head .acts form"),
                form =>
                {
                    Assert.Equal(("post", WebUiModule.AgentStatePath(agent)), (form.GetAttribute("method"), form.GetAttribute("action")));
                    Assert.NotNull(form.QuerySelector("input[name='__RequestVerificationToken']"));
                });
        }

        // With an open position the head has the control that closes it, in whatever state the
        // agent is, between the test cycle and the stop (FR-AGT-12). A draft never held
        // anything, and has no such control.
        await application.GiveTradeAsync(ada.User.Id, inDemo, Morning, holdingSeconds: 600, closed: false);

        var holding = TerminalMarkup.ControlsOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(inDemo))));
        var close = new Control("Close position now", ControlKind.AsksFirst, AgentBrowser.ClosePositionPage(inDemo));

        if (state == AgentState.Draft)
        {
            Assert.Equal(offered, holding.Select(control => control.Says));
        }
        else
        {
            Assert.Equal(
                offered.SelectMany(says => says == "Run a test cycle" ? new[] { says, close.Says } : [says]), holding.Select(control => control.Says));
            Assert.Contains(close, holding);
        }
    }

    [Fact]
    public async Task The_screen_says_the_newest_three_of_what_its_user_has_not_read_about_the_agent_and_leads_to_the_rest()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);
        var hers = await application.GiveAgentAsync(grace.User.Id, Morning.AddDays(-1), name: "Of Grace", symbol: "SOLUSDT");
        var state = WebUiModule.AgentStatePath(agent);

        // Five things that she has not read, a minute apart, the last one a minute ago.
        var told = new List<Guid>();

        for (var number = 1; number <= 5; number++)
        {
            told.Add(await application.GiveNotificationAsync(ada.User.Id, agent, Morning.AddMinutes(number - 6), $"What happened, {number}."));
        }

        var ofGrace = await application.GiveNotificationAsync(grace.User.Id, hers, Morning.AddMinutes(-1), "About the agent of Grace.");

        var page = TerminalMarkup.Open(await ada.Browser.PageAsync(state));

        // The newest three, the latest first, each with what it is about and when, and the
        // way to the others, which says how many they are.
        Assert.Equal(
            [
                ("Order or protection failure", "24 November 2026, 08:59 UTC. What happened, 5."),
                ("Order or protection failure", "24 November 2026, 08:58 UTC. What happened, 4."),
                ("Order or protection failure", "24 November 2026, 08:57 UTC. What happened, 3."),
            ],
            TerminalMarkup.ToldOn(page));
        Assert.Equal(
            ("2 more that you have not read, in your notifications", "/notifications"),
            (TerminalMarkup.Said(page.QuerySelector("main ul.notifications ~ p a")), page.QuerySelector("main ul.notifications ~ p a")!.GetAttribute("href")));

        // Each has a form that marks it as read. Every such button says the same, so each is
        // described by what its notification says (NFR-USA-1).
        Assert.Equal(
            told.AsEnumerable().Reverse().Take(3).Select(id => ($"mark-read-{id}", "Mark as read", $"notification-{id}")),
            page.QuerySelectorAll("main ul.notifications > li").Select(item => (
                item.QuerySelector("input[name='_handler']")!.GetAttribute("value")!,
                TerminalMarkup.Said(item.QuerySelector("button[type='submit']")),
                item.QuerySelector("button[type='submit']")!.GetAttribute("aria-describedby")!)));
        Assert.All(
            page.QuerySelectorAll("main ul.notifications > li"),
            item => Assert.NotNull(item.QuerySelector($"#{item.QuerySelector("button")!.GetAttribute("aria-describedby")}")));

        // They stand on every part of the records, above the market of the agent.
        Assert.Equal(3, TerminalMarkup.ToldOn(TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "trades")))).Count);

        // The newest is marked as read: the answer is the screen, by a request that changes
        // nothing, and the next one moves up.
        var (path, answer) = await ada.Browser.SubmitAsync(state, $"mark-read-{told[4]}");
        var after = TerminalMarkup.Open(answer);

        Assert.Equal(state, path);
        Assert.Equal(["What happened, 4.", "What happened, 3.", "What happened, 2."], TerminalMarkup.ToldOn(after).Select(said => said.Says[^17..]));
        Assert.Equal("1 more that you have not read, in your notifications", TerminalMarkup.Said(after.QuerySelector("main ul.notifications ~ p a")));
        Assert.Equal(["What happened, 5."], await ToldAsync(application, ada.User.Id, read: true));

        // With three left, the screen has them all, and leads nowhere for more.
        await ada.Browser.SubmitAsync(state, $"mark-read-{told[3]}");

        var three = TerminalMarkup.Open(await ada.Browser.PageAsync(state));

        Assert.Equal(3, TerminalMarkup.ToldOn(three).Count);
        Assert.Empty(three.QuerySelectorAll("main ul.notifications ~ p a"));

        // A notification of another user is marked by no form of hers: the screen has no form
        // of that name, and what Grace was told stays as it is (NFR-SEC-3).
        using var posted = await ada.Browser.SendFormAsync(state, $"mark-read-{ofGrace}", Browser.AntiforgeryTokenIn(answer));

        Assert.Equal(HttpStatusCode.BadRequest, posted.StatusCode);
        Assert.Equal(["About the agent of Grace."], await ToldAsync(application, grace.User.Id, read: false));

        // With everything read, the screen says nothing of it.
        foreach (var id in told.Take(3))
        {
            await ada.Browser.SubmitAsync(state, $"mark-read-{id}");
        }

        Assert.Empty(TerminalMarkup.Open(await ada.Browser.PageAsync(state)).QuerySelectorAll("main ul.notifications, main #notifications-heading"));
    }

    [Fact]
    public async Task The_records_are_shown_one_part_at_a_time_and_each_part_has_an_address_that_its_tab_leads_to()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);
        var state = WebUiModule.AgentStatePath(agent);

        // It holds a position, whose stop-loss and take-profit rest on the exchange.
        var held = await application.GiveTradeAsync(ada.User.Id, agent, Morning, holdingSeconds: 600, closed: false);
        await application.GiveProtectionAsync(ada.User.Id, agent, held, OrderPurpose.StopLoss, 99_000m, Morning.AddMinutes(-10));
        await application.GiveProtectionAsync(ada.User.Id, agent, held, OrderPurpose.TakeProfit, 102_000m, Morning.AddMinutes(-10));
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning.AddSeconds(-3)));

        (string Name, string Address)[] tabs =
        [
            ("Decisions", state),
            ("Open orders (2)", $"{state}?tab=orders"),
            ("Order history", $"{state}?tab=order-history"),
            ("Trades", $"{state}?tab=trades"),
            ("Performance", $"{state}?tab=performance"),
            ("Prompts", $"{state}?tab=prompts"),
            ("Lessons", $"{state}?tab=lessons"),
            ("State changes", $"{state}?tab=changes"),
        ];

        foreach (var (name, address) in tabs)
        {
            var page = TerminalMarkup.Open(await ada.Browser.PageAsync(address));

            // The tabs are links, in one order, and the one that is open says so: a part is a
            // page that a browser can go back to, with or without scripts.
            Assert.Equal(
                tabs.Select(tab => (tab.Name, tab.Address, tab.Name == name ? "page" : null)),
                page.QuerySelectorAll("nav#a-tabs a.tab").Select(tab => (TerminalMarkup.Said(tab), tab.GetAttribute("href")!, tab.GetAttribute("aria-current"))));
            Assert.Equal("Records of the agent", page.QuerySelector("nav#a-tabs")!.GetAttribute("aria-label"));

            // Around its records the screen is the same at every address: its head, the market
            // of its pair, its desk, its chart, and what stands beside the records.
            Assert.Equal("Runner", TerminalMarkup.Said(page.QuerySelector("#a-head h1")));
            Assert.All(
                new[] { "section.pair", "#a-desk .desk", ".term #a-book", "aside#a-side #side-position", "#a-side #side-figures", "#a-side #side-limits", "#a-tab" },
                part => Assert.True(page.QuerySelector($"main {part}") is not null, $"The screen at {address} has no {part}."));

            // One heading of the first level, and the headings of its parts under it, in order (NFR-USA-1).
            Assert.Single(page.QuerySelectorAll("h1"));
        }

        // The orders that rest on the exchange, in the order that they were written, each
        // with the identifier that the exchange knows it by (FR-BIN-9) and how far its price
        // is from what the symbol last traded at. A side is told by an arrow as well as a colour.
        var open = TerminalMarkup.Open(await ada.Browser.PageAsync($"{state}?tab=orders"));

        Assert.Equal("The orders of the agent that rest on the exchange", TerminalMarkup.Said(open.QuerySelector("#a-tab caption")));
        Assert.Equal(
            ["Placed", "Order ID", "Type", "Side", "Trigger price", "Amount", "Reduce-only", "Distance"], TerminalMarkup.ColumnsOf(open));
        Assert.Equal(
            [
                ["24 Nov 08:50:00", "Stop-loss order", $"▼ Sell", "99000", "0.01 BTC", $"{Minus}1.25% from last"],
                ["24 Nov 08:50:00", "Take-profit order", $"▼ Sell", "102000", "0.01 BTC", "+1.75% from last"],
            ],
            TerminalMarkup.RowsOf(open).Select(row => new[] { row[0], row[2], row[3], row[4], row[5], row[7] }));
        Assert.All(TerminalMarkup.RowsOf(open), row => Assert.Matches("^[0-9a-f]{32}$", row[1]));
        Assert.Equal(
            "The two orders rest on the exchange as a pair: when one fills, the other is cancelled. They stay in place while the agent is paused.",
            TerminalMarkup.Said(open.QuerySelector("#a-tab p.fine")));

        // Nothing is over yet, which the history says in place of a table.
        var none = TerminalMarkup.Open(await ada.Browser.PageAsync($"{state}?tab=order-history"));

        Assert.Equal("No orders yet. Every order the agent sends is listed here with its client order ID.", TerminalMarkup.Said(none.QuerySelector("#a-tab .empty")));
        Assert.Empty(none.QuerySelectorAll("#a-tab table"));
    }

    [Fact]
    public async Task The_order_history_lists_what_is_over_a_page_at_a_time_and_an_agent_with_no_order_says_so()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Busy");
        var idle = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Idle", symbol: "SOLUSDT");
        var history = TerminalMarkup.Tab(agent, "order-history");

        // Thirteen positions that are over, an hour apart: an entry and a stop-loss each, the
        // stop-loss a second after its entry. One order more than a page holds.
        for (var hour = 13; hour >= 1; hour--)
        {
            await application.GiveOrdersAsync(ada.User.Id, agent, cycleId: null, Morning.AddHours(-hour));
        }

        var first = TerminalMarkup.Open(await ada.Browser.PageAsync(history));

        // The latest first. An order at the market says the price that it was executed at.
        Assert.Equal("The orders of the agent that are over, newest first", TerminalMarkup.Said(first.QuerySelector("#a-tab caption")));
        Assert.Equal(["Placed", "Order ID", "Type", "Side", "Price", "Amount", "Reduce-only", "Status"], TerminalMarkup.ColumnsOf(first));
        Assert.Equal(AgentOrderList.PageSize, TerminalMarkup.RowsOf(first).Count);
        Assert.Equal(
            [
                ["24 Nov 08:00:01", "Stop-loss order", "▼ Sell", "99000", "0.01 BTC", "Executed"],
                ["24 Nov 08:00:00", "Entry order", "▲ Buy", "100000", "0.01 BTC", "Executed"],
            ],
            TerminalMarkup.RowsOf(first).Take(2).Select(row => new[] { row[0], row[2], row[3], row[4], row[5], row[7] }));
        Assert.Equal(
            [("Older orders", $"{history}&orders=2")],
            first.QuerySelectorAll("#a-tab nav[aria-label='Pages of the order history'] a").Select(link => (TerminalMarkup.Said(link), link.GetAttribute("href")!)));

        // Nothing rests, which the open orders say, and their tab counts none.
        var open = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "orders")));

        Assert.Equal("No open orders. The stop-loss and take-profit appear here while a position is open.", TerminalMarkup.Said(open.QuerySelector("#a-tab .empty")));
        Assert.Equal("Open orders (0)", TerminalMarkup.Said(open.QuerySelector("nav#a-tabs a[aria-current='page']")));

        // The second page has the oldest order, and leads back.
        var second = TerminalMarkup.Open(await ada.Browser.PageAsync($"{history}&orders=2"));

        Assert.Equal(["23 Nov 20:00:00"], TerminalMarkup.RowsOf(second).Select(row => row[0]));
        Assert.Equal(
            [("Newer orders", history)],
            second.QuerySelectorAll("#a-tab nav[aria-label='Pages of the order history'] a").Select(link => (TerminalMarkup.Said(link), link.GetAttribute("href")!)));
        Assert.Equal("false", second.QuerySelector("#a-tab nav[aria-label='Pages of the order history']")!.GetAttribute("data-enhance-nav"));

        // A page that there is not is not found, and neither is a page of the history that is
        // asked of another part of the records.
        foreach (var choice in new[] { "tab=order-history&orders=3", "tab=order-history&orders=0", "tab=order-history&orders=x", "tab=orders&orders=2", "orders=2" })
        {
            using var response = await ada.Browser.GetAsync($"{WebUiModule.AgentStatePath(agent)}?{choice}", Cancellation);

            Assert.True(response.StatusCode == HttpStatusCode.NotFound, $"The page of {choice} was answered with {response.StatusCode}.");
        }

        // The first page is always there, also for an agent that never sent an order.
        Assert.Equal(
            "No orders yet. Every order the agent sends is listed here with its client order ID.",
            TerminalMarkup.Said(TerminalMarkup.Open(await ada.Browser.PageAsync($"{TerminalMarkup.Tab(idle, "order-history")}&orders=1")).QuerySelector("#a-tab .empty")));
    }

    [Fact]
    public async Task The_prompts_of_an_agent_are_read_one_role_at_a_time_and_cannot_be_edited()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(
            ada.User.Id, Morning.AddDays(-1), name: "Swing", market: Market.Futures, timeframe: Timeframe.FourHours);
        var prompts = TerminalMarkup.Tab(agent, "prompts");

        PromptBrowser.Shown Stored(string name, PromptTemplateKind kind, string subject) =>
            PromptBrowser.AsShown(name, StoredTemplate.InUse(application.Database, kind, subject));

        // Without a choice, the prompts of the Strategist: the instructions of the role, and
        // the modules that go by the market and the timeframe of this agent, and the profile,
        // each with its version and its text as stored (FR-PRM-7).
        var markup = await ada.Browser.PageAsync(prompts);
        var page = TerminalMarkup.Open(markup);

        Assert.Equal(
            [
                Stored("Role instructions", PromptTemplateKind.Role, "Strategist"),
                Stored("Market module", PromptTemplateKind.Market, "Futures"),
                Stored("Timeframe module", PromptTemplateKind.Timeframe, "4H"),
                Stored("Profile module", PromptTemplateKind.Profile, "Aggressive"),
            ],
            PromptBrowser.PromptsOn(DialogMarkup.ContentOf(markup)));
        Assert.Equal(
            "Chosen automatically for Futures and 4H. Change either one and the prompt set changes.", TerminalMarkup.Said(page.QuerySelector("#a-tab span.fine")));

        // The four roles, in the order that they work in, each at an address of its own: the
        // one that is shown says so.
        (string Name, string Id)[] roles =
        [
            ("Market Analyst", "market-analyst"), ("Sentiment Analyst", "sentiment-analyst"), ("Strategist", "strategist"), ("Risk Manager", "risk-manager"),
        ];

        Assert.Equal("Role", page.QuerySelector("nav#a-prole")!.GetAttribute("aria-label"));
        Assert.Equal(
            roles.Select(role => (role.Name, $"{prompts}&role={role.Id}", role.Id == "strategist" ? "true" : null)),
            page.QuerySelectorAll("nav#a-prole a").Select(role => (TerminalMarkup.Said(role), role.GetAttribute("href")!, role.GetAttribute("aria-current"))));

        // The Risk Manager also writes the lesson of a closed position (FR-EXP-6): its prompts
        // have the instructions for that, and no other role's have.
        var riskManager = await ada.Browser.PageAsync($"{prompts}&role=risk-manager");

        Assert.Equal(
            [
                Stored("Role instructions", PromptTemplateKind.Role, "RiskManager"),
                Stored("Market module", PromptTemplateKind.Market, "Futures"),
                Stored("Timeframe module", PromptTemplateKind.Timeframe, "4H"),
                Stored("Profile module", PromptTemplateKind.Profile, "Aggressive"),
                Stored("Lesson prompt", PromptTemplateKind.Lesson, "PostTrade"),
            ],
            PromptBrowser.PromptsOn(DialogMarkup.ContentOf(riskManager)));
        Assert.Equal(
            "Risk Manager", TerminalMarkup.Said(TerminalMarkup.Open(riskManager).QuerySelector("nav#a-prole a[aria-current='true']")));
        Assert.Equal(
            Stored("Role instructions", PromptTemplateKind.Role, "MarketAnalyst"),
            PromptBrowser.PromptsOn(DialogMarkup.ContentOf(await ada.Browser.PageAsync($"{prompts}&role=market-analyst")))[0]);

        // A prompt is the system's own, and is written as text all the same.
        const string Text = "Short-only. <script>alert(1)</script> Use <b>no</b> leverage.";
        StoredTemplate.GiveNextVersion(application.Database, PromptTemplateKind.Market, "Futures", Text);

        var edited = await ada.Browser.PageAsync(prompts);

        Assert.DoesNotContain("<script>alert(1)</script>", edited);
        Assert.Contains("&lt;script&gt;alert(1)&lt;/script&gt;", edited);
        Assert.Equal(Text, PromptBrowser.PromptsOn(DialogMarkup.ContentOf(edited))[1].Text);

        // Nothing of the part takes a text: its user reads the prompts, and cannot edit them.
        Assert.Empty(TerminalMarkup.Open(edited).QuerySelectorAll("#a-tab form, #a-tab input, #a-tab textarea, #a-tab select, #a-tab [contenteditable]"));

        // A role that there is not has no page, and neither has a role that is asked of
        // another part of the records.
        foreach (var choice in new[] { "tab=prompts&role=nobody", "tab=prompts&role=", "tab=prompts&role=strategist&role=risk-manager", "tab=trades&role=strategist", "role=strategist" })
        {
            using var response = await ada.Browser.GetAsync($"{WebUiModule.AgentStatePath(agent)}?{choice}", Cancellation);

            Assert.True(response.StatusCode == HttpStatusCode.NotFound, $"The page of {choice} was answered with {response.StatusCode}.");
        }
    }

    [Fact]
    public async Task The_lessons_of_an_agent_are_listed_each_with_a_switch_that_keeps_it_in_or_out_of_later_prompts()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Runner");
        var fresh = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Fresh", symbol: "SOLUSDT");
        var hers = await application.GiveAgentAsync(grace.User.Id, Morning.AddDays(-1), name: "Of Grace");
        var lessons = TerminalMarkup.Tab(agent, "lessons");

        var older = await application.GiveLessonAsync(ada.User.Id, agent, Morning.AddHours(-3), takeaway: "Wait for the retest.");
        var newer = await application.GiveLessonAsync(ada.User.Id, agent, Morning.AddHours(-1), takeaway: "Trail the stop <sooner>.", enabled: false, resultInR: -1m);
        var ofGrace = await application.GiveLessonAsync(grace.User.Id, hers, Morning.AddHours(-2));

        var markup = await ada.Browser.PageAsync(lessons);
        var page = TerminalMarkup.Open(markup);

        // What a lesson is, the way to all of them, and the way to reset them, which asks once more.
        Assert.Equal(
            "After each closed position the Risk Manager writes one lesson. Up to five are added to later prompts.",
            TerminalMarkup.Said(page.QuerySelector("#a-tab .panel-b span.mut")));
        Assert.Equal(
            [
                ("All lessons, with their filters", $"/experience/lessons?agent={agent}", false),
                ("Reset lessons", $"/agents/{agent}/lessons/reset", true),
            ],
            page.QuerySelectorAll("#a-tab .panel-b a.btn").Select(link => (TerminalMarkup.Said(link), link.GetAttribute("href")!, link.HasAttribute("data-modal"))));

        // The lessons of this agent, the latest close first, each with its four parts, and
        // with what a model wrote as text. One that is switched off looks so.
        var listed = page.QuerySelectorAll("#a-tab article");

        Assert.Equal([$"lesson-{newer}", $"lesson-{older}"], listed.Select(lesson => lesson.GetAttribute("aria-labelledby")));
        Assert.Equal(["lesson off", "lesson"], listed.Select(lesson => lesson.ClassName));
        Assert.Equal(
            [("Setup", "Long on a breakout above the range high."), ("Expected", "Continuation to the next resistance."),
                ("What happened", "The price fell back into the range and the stop-loss was executed."), ("Takeaway", "Trail the stop <sooner>.")],
            TerminalMarkup.FiguresOf(listed[0].QuerySelector("dl.parts")));
        Assert.Contains("Trail the stop &lt;sooner&gt;.", markup);
        Assert.DoesNotContain(ofGrace.ToString(), markup);

        // Each has a switch, which is a form of its own, named after the lesson: on for a
        // lesson that later prompts recall, and off for one that they leave out. A browser
        // whose scripts have not run has a button in its place.
        Assert.Equal(
            [($"enable-lesson-{newer}", false), ($"disable-lesson-{older}", true)],
            listed.Select(lesson => (
                lesson.QuerySelector("form input[name='_handler']")!.GetAttribute("value")!, lesson.QuerySelector("form input.sw")!.HasAttribute("checked"))));
        Assert.All(
            listed,
            lesson =>
            {
                Assert.StartsWith("Use the BTCUSDT lesson of ", lesson.QuerySelector("form input.sw")!.GetAttribute("aria-label"));
                Assert.True(lesson.QuerySelector("form")!.HasAttribute("data-auto"));
                Assert.NotNull(lesson.QuerySelector("form noscript"));
            });

        // And the way to delete it, which asks once more on a page of its own.
        Assert.Equal(
            [$"/agents/{agent}/lessons/{newer}/delete", $"/agents/{agent}/lessons/{older}/delete"],
            listed.Select(lesson => lesson.QuerySelector("a[data-modal]")!.GetAttribute("href")));

        // The switch of the older one is turned off: the answer is the lessons again, by a
        // request that changes nothing, and the lesson is out of later prompts.
        var (path, answer) = await ada.Browser.SubmitAsync(lessons, $"disable-lesson-{older}");
        var switched = TerminalMarkup.Open(answer);

        Assert.Equal(WebUiModule.AgentStatePath(agent), path);
        Assert.Equal("Lessons", TerminalMarkup.Said(switched.QuerySelector("nav#a-tabs a[aria-current='page']")));
        Assert.Equal(["lesson off", "lesson off"], switched.QuerySelectorAll("#a-tab article").Select(lesson => lesson.ClassName));
        Assert.False(application.Database.Scalar<bool>($"SELECT enabled FROM lessons WHERE position_id = '{older}'"));

        // And the newer one on again.
        await ada.Browser.SubmitAsync(lessons, $"enable-lesson-{newer}");

        Assert.True(application.Database.Scalar<bool>($"SELECT enabled FROM lessons WHERE position_id = '{newer}'"));

        // A lesson of another user has no form on her screen, and stays as it is (NFR-SEC-3).
        using var posted = await ada.Browser.SendFormAsync(lessons, $"disable-lesson-{ofGrace}", Browser.AntiforgeryTokenIn(answer));

        Assert.Equal(HttpStatusCode.BadRequest, posted.StatusCode);
        Assert.True(application.Database.Scalar<bool>($"SELECT enabled FROM lessons WHERE position_id = '{ofGrace}'"));

        // An agent that has closed nothing says that it has no lesson, and has none to reset.
        var empty = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(fresh, "lessons")));

        Assert.Equal("No lessons yet.", TerminalMarkup.Said(empty.QuerySelector("#a-tab .empty")));
        Assert.Equal(["All lessons, with their filters"], empty.QuerySelectorAll("#a-tab .panel-b a.btn").Select(TerminalMarkup.Said));
    }

    [Fact]
    public async Task An_address_that_names_a_part_which_there_is_not_has_no_page()
    {
        using var feeding = new Feeding();
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await feeding.Application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1));
        var state = WebUiModule.AgentStatePath(agent);

        // The screen shows what its address asks for, and never something else in its place.
        // The decisions are where it opens, and have no word of their own.
        foreach (var choice in new[] { "tab=nothing", "tab=", "tab=decisions", "tab=Trades", "tab=orders&tab=trades", "tab=trades&tab=trades" })
        {
            using var response = await ada.Browser.GetAsync($"{state}?{choice}", Cancellation);

            Assert.True(response.StatusCode == HttpStatusCode.NotFound, $"The page of {choice} was answered with {response.StatusCode}.");
        }

        // Every part that there is answers, and a choice that the screen does not know changes nothing of it.
        foreach (var tab in TerminalMarkup.Tabs)
        {
            using var response = await ada.Browser.GetAsync(TerminalMarkup.Tab(agent, tab), Cancellation);

            Assert.True(response.StatusCode == HttpStatusCode.OK, $"The part {tab} was answered with {response.StatusCode}.");
        }

        Assert.Equal(HttpStatusCode.OK, (await ada.Browser.GetAsync($"{state}?utm=mail", Cancellation)).StatusCode);
    }

    [Fact]
    public async Task What_stands_beside_the_records_says_the_position_of_a_contract_with_its_margin_and_how_much_of_the_limits_is_used()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Contract", state: AgentState.Running, market: Market.Futures);

        // Three positions of today that its stop-loss closed: it has lost 32.1 of its 1000,
        // which is more than six tenths of its daily loss limit of 5 percent.
        foreach (var hour in new[] { 6, 4, 2 })
        {
            await application.GiveOrdersAsync(ada.User.Id, agent, cycleId: null, Morning.AddHours(-hour));
        }

        // And a long position of 0.01 at a leverage of 3, entered at 100000 for a fee of 0.5,
        // with a stop-loss at 99000 that its team has moved to 99500 since. It has paid 0.1
        // as funding, and the exchange liquidates it at 67000.
        await GiveContractAsync(application, ada.User.Id, agent);
        feeding.Prices.Say(
            new LivePrice(Market.Futures, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.Mark), new WatchedPrice(100_250m, Morning.AddSeconds(-2)));

        var page = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));
        var position = page.QuerySelector("#a-side section[aria-labelledby='side-position']")!;

        // What it would make at the mark price, after the fee of its entry and with its
        // funding: 2.5 less 0.6, which is 0.19 of the 10 that were risked. A gain carries its
        // sign and an arrow as well as its colour (FR-THM-5).
        Assert.Equal("▲ Long", TerminalMarkup.Said(position.QuerySelector(".panel-h .chip.good")));
        Assert.Equal("+$1.90", TerminalMarkup.Said(position.QuerySelector("#a-ur")));
        Assert.Contains("up", position.QuerySelector("#a-ur")!.ClassList);
        Assert.Equal("▲ +0.19R unrealized, after entry fee and funding", TerminalMarkup.Said(position.QuerySelector("#a-urd")));

        // The protection that rests for it, with that its stop-loss was moved, and its margin
        // as the records have it (FR-BIN-F5).
        Assert.Equal(
            [
                ("Size", "0.01 BTC"),
                ("Entry", "100,000"),
                ("Stop-loss", "99,500 (moved)"),
                ("Take-profit", "102,000"),
                ("Leverage", "3x, isolated"),
                ("Margin", "$333.33"),
                ("Liquidation", "67,000"),
            ],
            TerminalMarkup.FiguresOf(position.QuerySelector("dl")));
        Assert.Equal(
            "Stop and target rest on the exchange as reduce-only orders, triggered on the mark price.", TerminalMarkup.Said(position.QuerySelector("p.fine")));

        // Its figures have what it paid as funding, which an agent of the Spot market has not.
        var figures = TerminalMarkup.FiguresOf(page.QuerySelector("#a-side section[aria-labelledby='side-figures'] dl"));

        Assert.Equal(
            ["Equity", "Since start", "Closed trades", "Win rate", "Average result", "Fees paid", "Funding paid", "AI calls, 90 days", "Tokens, 90 days"],
            figures.Select(figure => figure.Name));
        Assert.Equal($"/usage?agent={agent}", page.QuerySelector("#a-side section[aria-labelledby='side-figures'] dd a")!.GetAttribute("href"));

        // How much of each loss limit is used, in words and as a bar that says the same: a
        // bar is marked from six tenths of its limit on, so that it is not told by its length alone.
        var limits = page.QuerySelector("#a-side section[aria-labelledby='side-limits']")!;
        var equity = decimal.Parse(
            TerminalMarkup.Said(page.QuerySelector("#a-eq")).TrimStart('$'), System.Globalization.NumberStyles.Number, System.Globalization.CultureInfo.InvariantCulture);
        var lost = (1000m - equity) / 1000m * 100m;

        Assert.InRange(lost, 3m, 3.5m);
        Assert.Equal(
            ($"{Amounts(lost)}% of 5.0%", $"{Amounts(lost)}% of 20.0%"), (TerminalMarkup.Said(limits.QuerySelector("#a-ld-t")), TerminalMarkup.Said(limits.QuerySelector("#a-ldd-t"))));
        Assert.Equal(("meter warn mt-6", "meter mt-6"), (limits.QuerySelector("#a-ld")!.ClassName, limits.QuerySelector("#a-ldd")!.ClassName));
        Assert.Equal(
            (Amounts(lost / 5m * 100m), Amounts(lost / 20m * 100m)),
            (limits.QuerySelector("#a-ld i")!.GetAttribute("data-w"), limits.QuerySelector("#a-ldd i")!.GetAttribute("data-w")));
        Assert.Equal(
            "Risk per trade is 1.5% of equity, and leverage is capped at 4x. Fixed rules enforce these. No model can change them.",
            TerminalMarkup.Said(limits.QuerySelector("p.fine")));

        static string Amounts(decimal share) => share.ToString("N1", System.Globalization.CultureInfo.InvariantCulture);
    }

    [Fact]
    public async Task A_test_cycle_is_run_from_the_screen_and_what_keeps_one_from_running_is_said_there()
    {
        var tests = new StandInTestCycles();
        using var application = new AccountsApplication(
            clock: new TestClock(Morning), host: host => host.ConfigureServices(services => services.AddSingleton<ITestCycles>(tests)));
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Swing", state: AgentState.Paused);
        var hers = await application.GiveAgentAsync(grace.Id, Morning.AddDays(-1), name: "Of Grace", symbol: "SOLUSDT");
        var state = WebUiModule.AgentStatePath(agent);

        // Reading the screen runs nothing.
        var token = Browser.AntiforgeryTokenIn(await client.PageAsync(state));

        Assert.Empty(tests.Asked);

        // The cycle ran and is recorded: the answer is the screen, by a request that changes
        // nothing, with a notice that says where the test is. The Decision Engine was handed
        // the user who is signed in, and the agent of the screen.
        tests.Answer = new TestCycleResult(TestCycleOutcome.Recorded, Guid.CreateVersion7());

        var (path, answer) = await client.SubmitAsync(state, AgentBrowser.TestCycleForm);

        Assert.Equal(state, path);
        Assert.Equal([(ada.Id, agent)], tests.Asked);
        Assert.Equal(
            [("Test cycle recorded", "It placed no orders. It is the first of the decisions below.")],
            TerminalMarkup.Open(answer).QuerySelectorAll("[data-toasts] .toast").Select(notice => (
                TerminalMarkup.Said(notice.QuerySelector("b")), TerminalMarkup.Said(notice.QuerySelector("span")))));
        Assert.Empty(TerminalMarkup.RefusalOn(TerminalMarkup.Open(answer)));

        // The notice is said once: the screen that is asked for again has none.
        Assert.Empty(TerminalMarkup.Open(await client.PageAsync(state)).QuerySelectorAll("[data-toasts] .toast"));

        // What kept a test cycle from running is said on the screen, which is shown as the agent is.
        (TestCycleResult Answer, string[] Says)[] refusals =
        [
            (new(TestCycleOutcome.AlreadyRunning), [CyclePages.TestAlreadyRunning]),
            (new(TestCycleOutcome.NoCandles), [CyclePages.TestNoCandles]),
            (new(TestCycleOutcome.NotRecorded), [CyclePages.TestNotRecorded]),
            (
                new(TestCycleOutcome.RolesBlock, Roles: [new RoleBlock(Role.Strategist, RoleProblem.Missing), new RoleBlock(Role.RiskManager, RoleProblem.NoKey, "Claude", "claude-test-model")]),
                [
                    CyclePages.TestRolesBlock,
                    AgentPages.Says(new RoleBlock(Role.Strategist, RoleProblem.Missing)),
                    AgentPages.Says(new RoleBlock(Role.RiskManager, RoleProblem.NoKey, "Claude", "claude-test-model")),
                ]),
        ];

        foreach (var (refusal, says) in refusals)
        {
            tests.Answer = refusal;

            var (at, refused) = await client.SubmitAsync(state, AgentBrowser.TestCycleForm);
            var page = TerminalMarkup.Open(refused);

            Assert.Equal(state, at);
            Assert.Equal(says, TerminalMarkup.RefusalOn(page).Take(says.Length));
            Assert.Empty(page.QuerySelectorAll("[data-toasts] .toast"));

            // The agent is as it was, with the controls of its state: a test cycle starts nothing.
            Assert.Equal("Paused", TerminalMarkup.StateOn(page));
            Assert.Contains(new Control("Run a test cycle", ControlKind.Form, AgentBrowser.TestCycleForm), TerminalMarkup.ControlsOn(page));
        }

        // A team that cannot work leads to the settings of the agent, and to the keys where a key is what is missing.
        var blocked = TerminalMarkup.Open((await client.SubmitAsync(state, AgentBrowser.TestCycleForm)).Page);

        Assert.Equal(
            [AgentBrowser.AgentPage(agent), WebUiModule.KeysPath], blocked.QuerySelectorAll("main .form-error[role='alert'] a").Select(link => link.GetAttribute("href")));

        // A test cycle of an agent of another user is asked of nobody: her screen is not found,
        // and neither is a form that is posted to it all the same (NFR-SEC-3).
        tests.Answer = new TestCycleResult(TestCycleOutcome.Recorded, Guid.CreateVersion7());

        var asked = tests.Asked.Count;

        using (var posted = await client.SendFormAsync(WebUiModule.AgentStatePath(hers), AgentBrowser.TestCycleForm, token))
        {
            Assert.Contains(posted.StatusCode, new[] { HttpStatusCode.NotFound, HttpStatusCode.BadRequest });
        }

        // Nor is one of an agent that was deleted since its screen was shown.
        await application.DeleteAgentAsync(agent);

        using (var gone = await client.SendFormAsync(state, AgentBrowser.TestCycleForm, token))
        {
            Assert.Contains(gone.StatusCode, new[] { HttpStatusCode.NotFound, HttpStatusCode.BadRequest });
        }

        Assert.Equal(asked, tests.Asked.Count);
    }

    [Fact]
    public async Task A_test_cycle_that_was_run_from_the_screen_is_the_first_of_its_decisions_and_says_that_it_is_a_test()
    {
        // The cycles call their models through the gateway itself, with the stored key of
        // their user and with the test in the place of the provider, and are recorded in the
        // database. The exchange has all the market data.
        var now = new DateTimeOffset(2026, 11, 18, 14, 7, 30, TimeSpan.Zero);

        // Each role at a provider of its own, so that a call says which role it is of.
        var team = new Dictionary<Role, string>
        {
            [Role.MarketAnalyst] = "gpt", [Role.SentimentAnalyst] = "grok", [Role.Strategist] = "gemini", [Role.RiskManager] = "claude",
        };
        var providers = new StandInSystem(async (request, cancellation) =>
        {
            var provider = ModelCalls.ProviderOf(request);
            var answered = TeamAnswers.Of(team.Single(given => given.Value == provider).Key);
            var offered = (await request.Content!.ReadAsStringAsync(cancellation)).Contains("\"tools\"", StringComparison.Ordinal);

            return StandInSystem.Json(HttpStatusCode.OK, offered ? ModelCalls.Searched(provider, answered) : ModelCalls.Finished(provider, answered));
        });

        using var cycles = new CyclesApplication(
            now,
            providers: providers,
            settings: file => file
                .WithJson("AiProviders:Gemini:Allow", """[ "gemini-*" ]""")
                .WithJson("AiProviders:GPT:Allow", """[ "gpt-*" ]""")
                .WithJson("AiProviders:Grok:Allow", """[ "grok-*" ]"""));
        var ada = await cycles.Application.RegisterVerifiedAsync(Ada);
        await cycles.Application.GiveExchangeKeyAsync(ada.Id, now.AddHours(-1));
        var agent = await cycles.Application.GiveAgentAsync(ada.Id, now.AddHours(-1), name: "Swing", team: false);

        foreach (var (role, provider) in team)
        {
            await cycles.Application.GiveRoleAsync(ada.Id, agent, role, now.AddHours(-1), provider, $"{provider}-test-model");
        }

        using var client = cycles.Application.CreateClient();
        await client.SignInAsync(Ada);
        var state = WebUiModule.AgentStatePath(agent);

        Assert.Empty(TerminalMarkup.Open(await client.PageAsync(state)).QuerySelectorAll("#a-tab details.dec"));

        var (path, answer) = await client.SubmitAsync(state, AgentBrowser.TestCycleForm);
        var page = TerminalMarkup.Open(answer);

        // The form waited for the cycle, and the screen has it among its decisions, marked as a test.
        var decision = Assert.Single(page.QuerySelectorAll("#a-tab details.dec"));

        Assert.Equal(state, path);
        Assert.Empty(TerminalMarkup.RefusalOn(page));
        Assert.Equal(("14:00", "Test"), (TerminalMarkup.Said(decision.QuerySelector("summary .t")), TerminalMarkup.Said(decision.QuerySelector("summary .d .chip"))));
        Assert.Equal("Test cycle recorded", TerminalMarkup.Said(page.QuerySelector("[data-toasts] .toast b")));

        // It placed no orders, and the agent is the draft that it was.
        Assert.Empty(cycles.Application.RowsOf(ada.Id)["orders"]);
        Assert.Equal("Draft", TerminalMarkup.StateOn(page));

        // The desk at rest shows it as the last cycle of the agent: the exchange says that a test sends nothing.
        Assert.Equal("A test cycle sends no order.", TerminalMarkup.StationsOn(page)[5].Says);
    }

    [Fact]
    public async Task The_times_of_the_screen_are_in_the_time_zone_of_its_user_also_where_they_say_no_time_zone()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Runner", state: AgentState.Running);

        await application.GiveCycleAsync(ada.User.Id, agent, Morning.AddHours(-2));
        await application.GiveNotificationAsync(ada.User.Id, agent, Morning.AddMinutes(-1));

        // A browser whose device says that it is in India, five and a half hours ahead of UTC.
        using var zoned = application.CreateClient();
        await zoned.SignInFromAsync(Ada, "Asia/Kolkata");

        var decisions = TerminalMarkup.Open(await zoned.PageAsync(WebUiModule.AgentStatePath(agent)));

        // A moment with its day says how far its time zone is from UTC (NFR-USA-3).
        Assert.StartsWith("24 November 2026, 14:29 UTC+5:30.", TerminalMarkup.ToldOn(decisions)[0].Says);

        // A time of day alone says none, and is of the same time zone: the close of a candle
        // on the line of a decision, and on the line of the desk, which is written with the
        // page and again over its connection.
        Assert.Equal("12:30", TerminalMarkup.Said(decisions.QuerySelector("#a-tab details.dec summary .t")));
        Assert.Equal("Approved. Next candle closes at 15:30", TerminalMarkup.DeskLineOn(decisions));

        // So are the times of its orders, its trades, and the changes of its state.
        Assert.Equal(
            ["24 Nov 12:30:40", "24 Nov 12:30:39"],
            TerminalMarkup.RowsOf(TerminalMarkup.Open(await zoned.PageAsync(TerminalMarkup.Tab(agent, "order-history")))).Select(row => row[0]));
        Assert.Equal(
            ["24 Nov 13:00"], TerminalMarkup.RowsOf(TerminalMarkup.Open(await zoned.PageAsync(TerminalMarkup.Tab(agent, "trades")))).Select(row => row[0]));
        Assert.Equal(
            ["23 November 2026, 14:30 UTC+5:30"],
            TerminalMarkup.ChangesOn(TerminalMarkup.Open(await zoned.PageAsync(TerminalMarkup.Tab(agent, "changes")))).Select(change => change.When));

        // The browser that said no time zone reads the same moments in UTC.
        var inUtc = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));

        Assert.Equal("07:00", TerminalMarkup.Said(inUtc.QuerySelector("#a-tab details.dec summary .t")));
        Assert.Equal("Approved. Next candle closes at 10:00", TerminalMarkup.DeskLineOn(inUtc));
    }

    /// <summary>
    /// Gives an agent of the Futures market an open long position of 0.01 at a leverage of 3,
    /// stored as the application stores one: its entry, which was executed at 100000 for a fee
    /// of 0.5 with a stop-loss at 99000, the stop-loss and the take-profit that rest for it
    /// now, the first of which was moved to 99500, what it paid as funding, and the price that
    /// the exchange liquidates it at, as it was last read.
    /// </summary>
    private static async Task GiveContractAsync(AccountsApplication application, Guid userId, Guid agentId)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        var opened = Morning.AddMinutes(-20);
        var position = new Position(
            Guid.CreateVersion7(),
            agentId,
            userId,
            TradingMode.Demo,
            Market.Futures,
            "BTCUSDT",
            "USDT",
            Timeframe.OneHour,
            PositionSide.Long,
            entryPrice: 100_000m,
            quantity: 0.01m,
            stopLoss: 99_500m,
            takeProfit: 102_000m,
            openedAt: opened,
            closedAt: null,
            exitReason: null,
            alertedAt: null,
            fundingDueAt: null,
            leverage: 3,
            liquidationPrice: 67_000m,
            marginReadAt: Morning.AddMinutes(-2));

        context.Add(position);
        await context.SaveChangesAsync(Cancellation);

        Order Placed(OrderPurpose purpose, OrderStatus status, decimal? price, decimal? stopLoss, decimal? averagePrice, DateTimeOffset at)
        {
            var id = Guid.CreateVersion7();

            return new Order(
                id,
                agentId,
                userId,
                TradingMode.Demo,
                Market.Futures,
                "BTCUSDT",
                cycleId: null,
                position.Id,
                Order.ClientOrderIdOf(id),
                exchangeOrderId: id.ToString("N")[..8],
                purpose,
                purpose == OrderPurpose.Entry ? OrderType.Market : OrderType.Stop,
                purpose == OrderPurpose.Entry ? OrderSide.Buy : OrderSide.Sell,
                price,
                stopLoss,
                takeProfit: purpose == OrderPurpose.Entry ? 102_000m : null,
                quantity: 0.01m,
                status,
                executedQuantity: status == OrderStatus.Filled ? 0.01m : 0m,
                averagePrice,
                exitReason: null,
                sends: 1,
                fillsRecorded: status == OrderStatus.Filled,
                createdAt: at,
                updatedAt: at,
                checkedAt: at,
                pairId: null,
                cancelAfter: null,
                leverage: purpose == OrderPurpose.Entry ? 3 : null);
        }

        var entry = Placed(OrderPurpose.Entry, OrderStatus.Filled, price: null, stopLoss: 99_000m, averagePrice: 100_000m, opened);

        context.Add(entry);
        context.Add(Placed(OrderPurpose.StopLoss, OrderStatus.Open, price: 99_500m, stopLoss: null, averagePrice: null, opened.AddMinutes(5)));
        context.Add(Placed(OrderPurpose.TakeProfit, OrderStatus.Open, price: 102_000m, stopLoss: null, averagePrice: null, opened.AddSeconds(1)));
        await context.SaveChangesAsync(Cancellation);

        context.Add(new Fill(Guid.CreateVersion7(), entry.Id, userId, tradeId: "9101", 100_000m, 0.01m, fee: 0.5m, feeAsset: "USDT", opened, feeValue: 0.5m));
        context.Add(new Funding(Guid.CreateVersion7(), position.Id, userId, transactionId: "8101", amount: -0.1m, asset: "USDT", opened.AddMinutes(10)));
        await context.SaveChangesAsync(Cancellation);
    }

    /// <summary>What a user was told and has read, or has not read, in the order that it was said in.</summary>
    private static async Task<IReadOnlyList<string>> ToldAsync(AccountsApplication application, Guid userId, bool read)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        return await context.Set<Notification>()
            .AsNoTracking()
            .Where(notification => notification.UserId == userId && notification.IsRead == read)
            .OrderBy(notification => notification.CreatedAt)
            .Select(notification => notification.Content)
            .ToListAsync(Cancellation);
    }

    /// <summary>Stands for what runs a test cycle: it answers as the test says, and keeps who asked for which agent.</summary>
    private sealed class StandInTestCycles : ITestCycles
    {
        private readonly List<(Guid UserId, Guid AgentId)> _asked = [];

        /// <summary>What becomes of the next test cycle that is asked for.</summary>
        public TestCycleResult Answer { get; set; } = new(TestCycleOutcome.NotRecorded);

        /// <summary>The test cycles that were asked for, in order: each as its user and its agent.</summary>
        public IReadOnlyList<(Guid UserId, Guid AgentId)> Asked
        {
            get
            {
                lock (_asked)
                {
                    return [.. _asked];
                }
            }
        }

        public Task<TestCycleResult> RunAsync(Guid userId, Guid agentId, CancellationToken cancellationToken)
        {
            lock (_asked)
            {
                _asked.Add((userId, agentId));
            }

            return Task.FromResult(Answer);
        }
    }
}
