using System.Net;
using System.Runtime.ExceptionServices;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Notifications;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Live;
using Ecnanib.WebUi.Pages;
using Ecnanib.WebUi.Pages.Agents;
using Ecnanib.WebUi.Pages.Notifications;
using Microsoft.AspNetCore.Components;
using Microsoft.AspNetCore.Components.RenderTree;
using Microsoft.AspNetCore.Components.Web;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;

namespace Ecnanib.Tests.LiveUpdates;

/// <summary>
/// The pages that follow what changes (FR-NTF-2): each carries the parts for which it makes its
/// connection, which is the one push channel from the application to the browser (NFR-ARC-6),
/// and is written with what those parts show then: the desk of an agent's team with the cycle
/// that runs (FR-ANI-1), the steps of a cycle on the other pages of the agent, and the position
/// of an agent with the price that it is valued at. The pages of a device that its user paused
/// carry none, and are written once (NFR-USA-1). See docs/live-updates.md and
/// docs/agent-screen.md.
/// </summary>
/// <remarks>
/// A page is asked for as a browser asks for it, and read as it was written: what its
/// connection does afterwards is in <see cref="LiveFeedTests"/>. The button that pauses, its
/// endpoint, and its cookie are held by <c>PauseButtonTests</c>, and what the desk says of each
/// cycle by <c>DeskBuilderTests</c>.
/// </remarks>
public partial class LivePageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly LivePrice Bitcoin = new(Market.Spot, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.LastTraded);
    private static readonly LivePrice BitcoinMark = new(Market.Futures, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.Mark);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task Every_page_that_follows_carries_the_parts_for_its_connection_each_told_apart_by_a_key_and_the_content_of_no_other_page_carries_one()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var cycle = await application.GiveCycleAsync(ada.User.Id, agent, Feeding.Morning);

        IReadOnlyList<string>? ofEveryPage = null;

        foreach (var (path, parts) in Following(agent, cycle))
        {
            var (content, frame) = PartsOf(await ada.Browser.PageAsync(path));

            // The parts of the content, which the framework marks where the page is to make
            // its connection for them. Each is told apart by a key, so that it stays when the
            // page asks for itself again, and is another one on another page: the path of the
            // page, and what the part shows. What an address chooses beside the path is no part
            // of the key, so a part stays as its user goes through the records of an agent.
            var named = content.Where(key => key.StartsWith('/')).ToList();

            Assert.True(
                parts.SequenceEqual(named),
                $"The content of {path} carries the parts {string.Join(", ", named)} for its connection, and not {string.Join(", ", parts)}.");

            // The screen of an agent carries the market of the agent as well, in two parts that
            // are told apart by the agent. No other page that is listed here has such a part.
            var others = content.Except(named).ToList();

            Assert.Equal(path.StartsWith(WebUiModule.AgentStatePath(agent), StringComparison.Ordinal) ? 2 : 0, others.Count);
            Assert.All(others, key => Assert.Contains(agent.ToString(), key, StringComparison.Ordinal));

            // The frame of a page carries its own, the bell and the prices of the strip, each
            // told apart by a name of its own: the same on every page, so they stay as the
            // browser goes from one page to the other.
            ofEveryPage ??= frame;

            Assert.NotEmpty(frame);
            Assert.Equal(ofEveryPage, frame);
            Assert.All(frame, key => Assert.DoesNotContain('/', key));
        }

        foreach (var path in new[]
        {
            WebUiModule.AccountPath,
            WebUiModule.KeysPath,
            WebUiModule.AppearancePath,
            WebUiModule.DeviceAppearancePath,
            WebUiModule.ExperiencePath,
            WebUiModule.UsagePath,
            WebUiModule.AgentPromptsPath(agent),
            WebUiModule.AgentRiskChecksPath(agent),
        })
        {
            // The content of a page that follows nothing makes no connection.
            Assert.Empty(PartsOf(await ada.Browser.PageAsync(path)).Content);
        }
    }

    [Fact]
    public async Task No_page_that_follows_has_a_field_that_its_user_types_in()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var cycle = await application.GiveCycleAsync(ada.User.Id, agent, Feeding.Morning);

        await application.GiveNotificationAsync(ada.User.Id, agent, Feeding.Morning);
        await application.GiveLessonAsync(ada.User.Id, agent, Feeding.Morning.AddHours(-1));

        var paths = Following(agent, cycle).Select(page => page.Path).Concat(TerminalMarkup.Tabs.Select(tab => TerminalMarkup.Tab(agent, tab)));

        foreach (var path in paths)
        {
            var page = TerminalMarkup.Open(await ada.Browser.PageAsync(path));

            // A page that asks for itself again is written anew around its user, and what they
            // had typed into a field would be gone. So such a page has buttons, and a switch
            // that sends its form as it is set, and no field that holds what was typed.
            Assert.All(
                page.QuerySelectorAll("input"),
                input => Assert.True(
                    input.GetAttribute("type") is "hidden" or "checkbox",
                    $"{path} follows what changes, and has a field that its user types in: {input.OuterHtml}"));
            Assert.Empty(page.QuerySelectorAll("textarea, select, [contenteditable]"));
        }

        // The switch of a lesson is on the screen of the agent, so the test is about something.
        Assert.NotEmpty(
            TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "lessons"))).QuerySelectorAll("#a-tab input[type='checkbox']"));
    }

    [Fact]
    public async Task The_side_of_the_screen_of_an_agent_says_its_open_position_valued_at_the_price_that_the_watch_has()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var holds = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Holds");
        var longs = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Longs", market: Market.Futures);
        var idle = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Idle", symbol: "SOLUSDT");

        await application.GiveTradeAsync(ada.User.Id, holds, Feeding.Morning, holdingSeconds: 600, closed: false);
        await application.GiveTradeAsync(ada.User.Id, longs, Feeding.Morning, holdingSeconds: 600, closed: false);

        // A price that nobody follows is not known, and the page asks Binance for none: it is
        // written with what there is, and says what it does not know.
        var side = SideOf(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(holds)));

        Assert.Equal(TerminalPages.Position, TerminalMarkup.Said(side.QuerySelector("h2#side-position")));
        Assert.Equal((TerminalPages.NotKnown, TerminalPages.PriceNotKnown), (Said(side, "#a-ur"), Said(side, "#a-urd")));
        Assert.Equal(
            [(TerminalPages.Size, "0.01 BTC"), (TerminalPages.Entry, "100,000"), (TerminalPages.StopLoss, TerminalPages.NoneRests), (TerminalPages.TakeProfit, TerminalPages.NoneRests)],
            TerminalMarkup.FiguresOf(side.QuerySelector("section[aria-labelledby='side-position'] dl")).Take(4));

        // Writing the page followed no price: a price is read for a connection, and for no request.
        Assert.Empty(feeding.Prices.Followed);

        // Another page follows the price by now, and the watch has read it: the position is
        // valued at it as the page is written, at the last traded price on the Spot market.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning.AddSeconds(7)));
        feeding.Prices.Say(BitcoinMark, new WatchedPrice(99_400.5m, Feeding.Morning.AddSeconds(8)));

        side = SideOf(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(holds)));

        // What it would make carries its sign, and its class says a gain beside its colour (FR-THM-5).
        Assert.Equal("+$2.50", Said(side, "#a-ur"));
        Assert.Contains("up", side.QuerySelector("#a-ur")!.ClassList);
        Assert.StartsWith("Unrealized", Said(side, "#a-urd"), StringComparison.Ordinal);

        // A position of the Futures market says its side, and is valued at the mark price: a
        // loss carries its sign, and is said as a loss.
        side = SideOf(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(longs)));

        Assert.Equal(TerminalPages.Long, TerminalMarkup.Said(side.QuerySelector("section[aria-labelledby='side-position'] .panel-h .chip")));
        Assert.StartsWith("−$", Said(side, "#a-ur"), StringComparison.Ordinal);
        Assert.Contains("dn", side.QuerySelector("#a-ur")!.ClassList);

        // An agent that holds nothing says so, and no price of another symbol is its own.
        side = SideOf(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(idle)));

        Assert.Equal(TerminalPages.NoPosition, TerminalMarkup.Said(side.QuerySelector("section[aria-labelledby='side-position'] .panel-b")));
        Assert.Null(side.QuerySelector("#a-ur"));
        Assert.Empty(feeding.Prices.Followed);
    }

    [Fact]
    public async Task The_side_of_the_screen_of_an_agent_says_the_protection_of_its_position_as_it_rests_on_the_exchange()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var position = await application.GiveTradeAsync(ada.User.Id, agent, Feeding.Morning, closed: false);

        async Task<IReadOnlyList<(string Name, string Value)>> ProtectionAsync() =>
        [
            .. TerminalMarkup.FiguresOf(SideOf(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent))).QuerySelector("section[aria-labelledby='side-position'] dl"))
                .Where(figure => figure.Name == TerminalPages.StopLoss || figure.Name == TerminalPages.TakeProfit),
        ];

        // A price that no order rests for protects nothing, and is said as that.
        Assert.Equal([(TerminalPages.StopLoss, TerminalPages.NoneRests), (TerminalPages.TakeProfit, TerminalPages.NoneRests)], await ProtectionAsync());

        await application.GiveProtectionAsync(ada.User.Id, agent, position, OrderPurpose.StopLoss, 99_000m, Feeding.Morning);

        Assert.Equal([(TerminalPages.StopLoss, "99,000"), (TerminalPages.TakeProfit, TerminalPages.NoneRests)], await ProtectionAsync());

        await application.GiveProtectionAsync(ada.User.Id, agent, position, OrderPurpose.TakeProfit, 102_000m, Feeding.Morning);

        Assert.Equal([(TerminalPages.StopLoss, "99,000"), (TerminalPages.TakeProfit, "102,000")], await ProtectionAsync());
    }

    [Fact]
    public async Task A_cycle_that_runs_is_on_the_desk_of_its_agent_says_its_steps_on_the_other_pages_of_the_agent_and_is_on_no_other_page()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Runs", state: AgentState.Running);
        var other = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, name: "Other", symbol: "ETHUSDT", state: AgentState.Running);
        var hers = await application.GiveAgentAsync(grace.User.Id, Feeding.Morning, name: "Hers", state: AgentState.Running);

        string[] withSteps = [WebUiModule.AgentCyclesPath(agent), WebUiModule.AgentTestCyclePath(agent)];

        // No cycle runs: the desk of the agent says when the next candle closes, and the other
        // pages of the agent have nothing to say.
        var atRest = DeskPages.NextClose(lastOutcome: null, "10:00");

        Assert.Equal(atRest, TerminalMarkup.DeskLineOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)))));

        foreach (var path in withSteps)
        {
            Assert.DoesNotContain("is running", await ada.Browser.PageAsync(path));
        }

        // A cycle of the agent runs, and has come to its third step.
        feeding.Progress.Runs(ada.User.Id, agent, Feeding.Cycle(CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts));

        // The screen of the agent shows it on the desk: the line beside the heading says which
        // cycle it is, and what the team does.
        var running = DeskPages.Running("09:00", CycleKind.Scheduled, CycleStep.Analysts);

        Assert.Equal("Cycle of 09:00: the analysts are reading the market", running);
        Assert.Equal(running, TerminalMarkup.DeskLineOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)))));

        // The list of its cycles and the page that runs a test cycle say its steps, as words.
        foreach (var path in withSteps)
        {
            var page = AgentBrowser.Read(await ada.Browser.PageAsync(path));

            Assert.Contains("<h2>A cycle is running</h2>", page);
            Assert.Contains("It is for the candle that closed at 24 November 2026, 09:00 UTC, and started at 24 November 2026, 09:00:00 UTC.", page);
            Assert.Equal(
                [
                    "Orders settled with the exchange, and loss limits evaluated: done",
                    "Data package: done",
                    "Market Analyst and Sentiment Analyst: <strong>now, since 24 November 2026, 09:00:00 UTC</strong>",
                ],
                Step().Matches(page).Select(step => step.Groups[1].Value));
        }

        // The pages of another agent of its user, and of an agent of another user, say nothing of it.
        Assert.Equal(atRest, TerminalMarkup.DeskLineOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(other)))));
        Assert.Equal(atRest, TerminalMarkup.DeskLineOn(TerminalMarkup.Open(await grace.Browser.PageAsync(WebUiModule.AgentStatePath(hers)))));
        Assert.DoesNotContain("is running", await ada.Browser.PageAsync(WebUiModule.AgentCyclesPath(other)));
        Assert.DoesNotContain("is running", await ada.Browser.PageAsync(WebUiModule.AgentsPath));

        // And the page of the agent is no page of another user: it is not found, as before.
        using var notHers = await grace.Browser.GetAsync(WebUiModule.AgentStatePath(agent), Cancellation);
        var answered = await notHers.Content.ReadAsStringAsync(Cancellation);

        Assert.Equal(HttpStatusCode.NotFound, notHers.StatusCode);
        Assert.DoesNotContain("Cycle of 09:00", answered);
        Assert.DoesNotContain("id=\"a-desk\"", answered);

        // A test cycle beside it is told apart, and says that it places no orders, where the
        // steps are said. The desk shows the one that started last, and says that it is a test.
        feeding.Progress.Runs(
            ada.User.Id,
            agent,
            Feeding.Cycle(CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts),
            Feeding.Cycle(CycleStep.DataPackage) with { Kind = CycleKind.Test, StartedAt = Feeding.Morning.AddSeconds(30) });

        var both = AgentBrowser.Read(await ada.Browser.PageAsync(WebUiModule.AgentTestCyclePath(agent)));

        Assert.Contains("<h2>A cycle is running</h2>", both);
        Assert.Contains("<h2>A test cycle is running</h2>", both);
        Assert.Contains("You ran it as a test: it places no orders.", both);
        Assert.Equal(4, Step().Matches(both).Count);

        Assert.Equal(
            "Cycle of 09:00 (test): the data package is built",
            TerminalMarkup.DeskLineOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)))));
    }

    [Fact]
    public async Task The_screen_of_an_agent_shows_its_team_at_work_on_the_desk_and_at_rest_and_no_other_page_of_the_agent_has_a_desk()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, state: AgentState.Running);

        // No cycle runs, and none was recorded. The six stations are there all the same, in the
        // order that a cycle goes through them: the four roles, each with its model, the Risk
        // Guard, and the exchange. Each waits, which it says as a word and not by its mark alone.
        var page = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));
        var desk = TerminalMarkup.StationsOn(page);

        Assert.Equal(
            [
                ("MA", "Market Analyst", StoredAgentRows.TeamModel),
                ("SA", "Sentiment Analyst", StoredAgentRows.TeamModel),
                ("ST", "Strategist", StoredAgentRows.TeamModel),
                ("RM", "Risk Manager", StoredAgentRows.TeamModel),
                ("RG", DeskPages.RiskGuard, DeskPages.FixedRules),
                ("EX", DeskPages.Exchange, DeskPages.ExchangeOf(Market.Spot, TradingMode.Demo)),
            ],
            desk.Select(station => (station.Code, station.Name, station.Who)));
        Assert.All(desk, station => Assert.Equal("waiting", station.State));
        Assert.Equal((DeskPages.WaitingForClose, DeskPages.WaitingForClose), (desk[0].Says, desk[1].Says));

        // The desk is one part of the page, headed, with the line that says what the team does.
        Assert.Equal(DeskPages.Heading, TerminalMarkup.Said(Assert.Single(page.QuerySelectorAll("main h2#desk-heading"))));
        Assert.Single(page.QuerySelectorAll("main #a-desk .desk"));

        // A cycle runs: one analyst is done while the other works, and the others wait.
        var cycle = Feeding.Cycle(CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts);

        var found = Analysed(feeding, sentiment: false);

        feeding.Progress.Runs(ada.User.Id, agent, cycle with { Roles = Feeding.Roles(RoleState.Done, RoleState.Working), Findings = found });

        desk = TerminalMarkup.StationsOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent))));

        Assert.Equal(["done", "working", "waiting", "waiting", "waiting", "waiting"], desk.Select(station => station.State));

        // The one that is done says what it found, in its own words, as soon as it is validated.
        Assert.EndsWith(found.Market!.Rationale, desk[0].Says, StringComparison.Ordinal);
        Assert.Equal(DeskPages.Working(Role.SentimentAnalyst), desk[1].Says);

        // The Sentiment Analyst has failed, and the cycle goes on: the Strategist works, and
        // the Risk Manager waits.
        feeding.Progress.Runs(
            ada.User.Id,
            agent,
            cycle with
            {
                Steps = [.. cycle.Steps, new ReachedStep(CycleStep.Strategist, Feeding.Morning)],
                Roles = Feeding.Roles(RoleState.Done, RoleState.Failed, RoleState.Working),
                Findings = found,
            });

        var written = await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent));

        desk = TerminalMarkup.StationsOn(TerminalMarkup.Open(written));

        Assert.Equal(["done", "failed", "working", "waiting", "waiting", "waiting"], desk.Select(station => station.State));
        Assert.Equal((DeskPages.NoAnswer(Role.SentimentAnalyst), DeskPages.Working(Role.Strategist)), (desk[1].Says, desk[2].Says));

        // What moves is for the stylesheet and the script of the desk: the part carries no
        // style and no script of its own.
        var part = TerminalMarkup.Open(written).QuerySelector("#a-desk")!.OuterHtml;

        Assert.DoesNotContain("style=", part);
        Assert.DoesNotContain("<script", part);

        // The other pages that show the cycles which run say their steps, and have no desk.
        foreach (var path in new[] { WebUiModule.AgentCyclesPath(agent), WebUiModule.AgentTestCyclePath(agent) })
        {
            var other = await ada.Browser.PageAsync(path);

            Assert.Contains("<h2>A cycle is running</h2>", other);
            Assert.Empty(TerminalMarkup.StationsOn(TerminalMarkup.Open(other)));
        }
    }

    [Fact]
    public async Task A_cycle_that_ended_a_moment_ago_is_on_the_desk_of_its_agent_with_how_each_role_ended_and_on_no_other_page()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, state: AgentState.Running);

        // The Strategist gave no valid result, so the cycle ended with no decision, and the
        // Risk Manager was never called. It ended as the page is asked for.
        feeding.Progress.Runs(
            ada.User.Id,
            agent,
            Feeding.Cycle(CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts, CycleStep.Strategist, CycleStep.Recording) with
            {
                Roles = Feeding.Roles(RoleState.Done, RoleState.Done, RoleState.Failed),
                Findings = Analysed(feeding),
                EndedAt = Feeding.Morning,
            });

        var page = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));
        var desk = TerminalMarkup.StationsOn(page);

        Assert.Equal(["done", "done", "failed"], desk.Take(3).Select(station => station.State));
        Assert.Equal(DeskPages.NoAnswer(Role.Strategist), desk[2].Says);

        // It runs no longer, so the line beside the heading says none that runs.
        Assert.DoesNotContain("Cycle of", TerminalMarkup.DeskLineOn(page));

        // The other pages show the cycles that run, and this one runs no longer.
        foreach (var path in new[] { WebUiModule.AgentCyclesPath(agent), WebUiModule.AgentTestCyclePath(agent) })
        {
            var other = await ada.Browser.PageAsync(path);

            Assert.DoesNotContain("A cycle has ended", other);
            Assert.DoesNotContain("is running", other);
        }

        // Once its moment is over, the desk is the desk at rest: with the last cycle that was
        // recorded, and here with none, so every station waits.
        feeding.Clock.Advance(RunningCycle.KeptAfterEnd);

        desk = TerminalMarkup.StationsOn(TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent))));

        Assert.All(desk, station => Assert.Equal("waiting", station.State));
        Assert.Equal((DeskPages.WaitingForClose, DeskPages.WaitingForClose), (desk[0].Says, desk[1].Says));
    }

    [Fact]
    public async Task The_desk_stays_in_its_place_as_a_cycle_starts_goes_on_and_ends()
    {
        using var application = new LoggedApplication(LoggedApplication.Settings());
        await using var scope = application.Services.CreateAsyncScope();
        using var written = new Written(scope.ServiceProvider, scope.ServiceProvider.GetRequiredService<ILoggerFactory>());

        IReadOnlyList<LiveRole> team = [.. Enum.GetValues<Role>().Select(role => new LiveRole(role, "a-model, of Claude", "claude", "a-model"))];
        var agent = new DeskAgent("BTCUSDT", "BTC", Market.Spot, TradingMode.Demo, Timeframe.OneHour, Runs: true);
        var desk = new LiveDesk(agent, DeskBuilder.Of(team, agent, cycle: null, PageTimes.Utc), LastOutcome: null, "Running");
        var cycle = Feeding.Cycle(CycleStep.DataPackage, CycleStep.Analysts);

        // The desk at rest: the part, the desk in it, and what the desk is made of.
        await written.ShowAsync(desk, team, []);

        var parts = written.Parts.ToList();

        Assert.True(parts.Count >= 2, "The part wrote no desk.");

        // A cycle starts, goes on, has ended, and is kept no longer: the team is at rest again.
        await written.ShowAsync(desk, team, [cycle with { Roles = Feeding.Roles(RoleState.Working, RoleState.Working) }]);
        await written.ShowAsync(desk, team, [cycle with { Roles = Feeding.Roles(RoleState.Done, RoleState.Failed, RoleState.Working) }]);
        await written.ShowAsync(desk, team, [cycle with { Roles = Feeding.Roles(RoleState.Done, RoleState.Failed, RoleState.Done, RoleState.Done), EndedAt = Feeding.Morning }]);
        await written.ShowAsync(desk, team, []);

        // The desk is the one that was written first, all along: nothing of it was taken away,
        // and nothing was written in its place. So the browser changes what a station does in
        // the station that is there, which is what lets the stylesheet and the script of the
        // desk show the change as one (FR-ANI-1). A desk that was written anew would start in
        // its new state, and nothing would move.
        Assert.Empty(written.TakenAway);
        Assert.Equal(parts, written.Parts);

        // A second cycle beside the first has no desk of its own: the one desk shows the cycle
        // that started last, and goes back to the other when that has ended.
        await written.ShowAsync(desk, team, [cycle, Feeding.Cycle(CycleStep.DataPackage) with { Kind = CycleKind.Test, StartedAt = Feeding.Morning.AddSeconds(30) }]);
        await written.ShowAsync(desk, team, [cycle]);

        Assert.Empty(written.TakenAway);
        Assert.Equal(parts, written.Parts);
    }

    [Fact]
    public async Task A_part_of_a_page_that_fails_is_recorded_under_a_reference_and_says_the_reference_and_nothing_of_the_error()
    {
        using var application = new LoggedApplication(LoggedApplication.Settings());
        await using var scope = application.Services.CreateAsyncScope();
        await using var renderer = new HtmlRenderer(scope.ServiceProvider, scope.ServiceProvider.GetRequiredService<ILoggerFactory>());

        var written = await renderer.Dispatcher.InvokeAsync(async () =>
        {
            RenderFragment failing = builder =>
            {
                builder.OpenComponent<Fails>(0);
                builder.CloseComponent();
            };

            var output = await renderer.RenderComponentAsync<LiveErrors>(
                ParameterView.FromDictionary(new Dictionary<string, object?> { [nameof(LiveErrors.ChildContent)] = failing }));

            return output.ToHtmlString();
        });

        // An error inside such a part passes nothing that records it otherwise.
        var recorded = Assert.Single(application.Events(), logged => logged.Level == "Error");

        Assert.Equal("An unhandled error was shown to the user as reference {ReferenceId}", recorded.Template);
        Assert.Contains(Fails.Secret, recorded.Exception);

        var reference = recorded.Text("ReferenceId");

        Assert.Matches("^[A-Z2-9]{10}$", reference);
        Assert.Equal(
            $"<p class=\"live-stopped\" role=\"alert\">{LivePages.Stopped(reference!)}</p>",
            written.Trim());
        Assert.DoesNotContain(Fails.Secret, written);
    }

    [Fact]
    public async Task The_pages_of_a_device_that_is_paused_carry_no_part_for_a_connection_and_those_of_a_device_that_follows_again_do()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);
        var cycle = await application.GiveCycleAsync(ada.User.Id, agent, Feeding.Morning);

        // Its user pauses the pages of the device, with the button of the strip (NFR-USA-1).
        await PauseAsync(ada.Browser, paused: true);

        foreach (var (path, _) in Following(agent, cycle))
        {
            // No part that the page would make a connection for, in its content and in its
            // frame: nothing is followed for it, so it changes no more by itself.
            Assert.Empty(ConnectedPart().Matches(await ada.Browser.PageAsync(path)));
        }

        // The choice is of the device, and no address makes it: what an address said of it
        // once says nothing any more, and its page is the page as the device has it.
        Assert.Empty(ConnectedPart().Matches(await ada.Browser.PageAsync($"{WebUiModule.DashboardPath}?live=following")));

        // The same button has them follow again, each with its parts as before.
        await PauseAsync(ada.Browser, paused: false);

        foreach (var (path, parts) in Following(agent, cycle))
        {
            Assert.Equal(parts, PartsOf(await ada.Browser.PageAsync(path)).Content.Where(key => key.StartsWith('/')));
        }

        Assert.NotEmpty(PartsOf(await ada.Browser.PageAsync($"{WebUiModule.DashboardPath}?live=paused")).Content);
    }

    [Fact]
    public async Task A_page_of_a_device_that_is_paused_is_written_once_with_what_its_parts_show_and_follows_nothing()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning, state: AgentState.Running);

        await application.GiveTradeAsync(ada.User.Id, agent, Feeding.Morning, holdingSeconds: 600, closed: false);
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Feeding.Morning.AddSeconds(7)));
        feeding.Progress.Runs(
            ada.User.Id,
            agent,
            Feeding.Cycle(CycleStep.Settling, CycleStep.DataPackage, CycleStep.Analysts) with
            {
                Roles = Feeding.Roles(RoleState.Done, RoleState.Working),
                Findings = Analysed(feeding, sentiment: false),
            });

        // The page that follows is not marked as paused anywhere.
        Assert.DoesNotContain("data-live=\"paused\"", await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));

        await PauseAsync(ada.Browser, paused: true);

        var written = await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent));
        var page = TerminalMarkup.Open(written);

        // The parts of the screen are there, written once, with what they showed as it was
        // written: the cycle that runs on the desk, the position, and the price that the watch
        // had. Each stands in an element that says so, so nothing in it moves for as long as a
        // state lasts: the cycle ran when the page was written, and the page does not say when
        // it ended.
        Assert.Empty(ConnectedPart().Matches(written));

        var desk = page.QuerySelectorAll("main .live-parts[data-live='paused']").SingleOrDefault(part => part.QuerySelector("#a-desk") is not null);
        var side = page.QuerySelector("main #a-side .live-parts[data-live='paused']");

        Assert.NotNull(desk);
        Assert.NotNull(side);
        Assert.Equal(["done", "working", "waiting", "waiting", "waiting", "waiting"], TerminalMarkup.StationsOn(desk).Select(station => station.State));
        Assert.Equal(DeskPages.Running("09:00", CycleKind.Scheduled, CycleStep.Analysts), TerminalMarkup.DeskLineOn(desk));
        Assert.Equal("+$2.50", Said(side, "#a-ur"));

        // Every part of the content is so marked, and none stands unmarked beside them.
        Assert.All(page.QuerySelectorAll("main .live-parts"), part => Assert.Equal("paused", part.GetAttribute("data-live")));

        // Writing it followed no price: a price is read for a connection, and a paused page makes none.
        Assert.Empty(feeding.Prices.Followed);

        // The pages that say the steps of a cycle are written with them, once, in the same way.
        foreach (var path in new[] { WebUiModule.AgentCyclesPath(agent), WebUiModule.AgentTestCyclePath(agent) })
        {
            var steps = TerminalMarkup.Open(await ada.Browser.PageAsync(path)).QuerySelector("main .live-parts[data-live='paused']");

            Assert.NotNull(steps);
            Assert.Equal("A cycle is running", TerminalMarkup.Said(steps.QuerySelector("h2")));
        }

        // A page that shows no part writes nothing in their place.
        foreach (var path in new[] { WebUiModule.AgentsPath, WebUiModule.DashboardPath, WebUiModule.NotificationsPath })
        {
            Assert.Empty(TerminalMarkup.Open(await ada.Browser.PageAsync(path)).QuerySelectorAll("main .live-parts"));
        }
    }

    [Fact]
    public async Task What_its_user_does_on_a_page_of_a_paused_device_leads_back_to_the_page_paused()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Feeding.Morning);

        await PauseAsync(ada.Browser, paused: true);

        // What its user does on a page that they paused does not have it follow behind their
        // back: marking a notification as read leads back to the page, which is paused as
        // every page of the device is. Nothing of the choice is in an address.
        foreach (var path in new[] { WebUiModule.NotificationsPath, WebUiModule.AgentStatePath(agent) })
        {
            var told = await application.GiveNotificationAsync(ada.User.Id, agent, Feeding.Morning);
            var token = Browser.AntiforgeryTokenIn(await ada.Browser.PageAsync(path));

            using var answer = await ada.Browser.SendFormAsync(path, NotificationPages.MarkReadForm(told), token);
            var page = await answer.Content.ReadAsStringAsync(Cancellation);

            Assert.Equal(HttpStatusCode.OK, answer.StatusCode);
            Assert.Equal(path, answer.RequestMessage!.RequestUri!.PathAndQuery);
            Assert.Empty(ConnectedPart().Matches(page));
        }

        // The same form of a page that follows leads back to the page that follows.
        await PauseAsync(ada.Browser, paused: false);

        var last = await application.GiveNotificationAsync(ada.User.Id, agent, Feeding.Morning);
        var following = Browser.AntiforgeryTokenIn(await ada.Browser.PageAsync(WebUiModule.NotificationsPath));

        using var back = await ada.Browser.SendFormAsync(WebUiModule.NotificationsPath, NotificationPages.MarkReadForm(last), following);

        Assert.Equal(WebUiModule.NotificationsPath, back.RequestMessage!.RequestUri!.PathAndQuery);
        Assert.NotEmpty(PartsOf(await back.Content.ReadAsStringAsync(Cancellation)).Content);
    }

    /// <summary>
    /// The pages that follow what changes, for one agent and one cycle of it, each with the
    /// keys of the parts of its content that are told apart by its path, in the order of the page.
    /// </summary>
    private static IReadOnlyList<(string Path, string[] Parts)> Following(Guid agentId, Guid cycleId)
    {
        var state = WebUiModule.AgentStatePath(agentId);
        var cycles = WebUiModule.AgentCyclesPath(agentId);
        var timeline = WebUiModule.AgentCyclePath(agentId, cycleId);
        var test = WebUiModule.AgentTestCyclePath(agentId);

        // The screen of an agent: its desk, what stands beside its records, and what has it ask
        // for itself again.
        string[] ofState = [Part(state, LiveShows.Cycle | LiveShows.Team), Part(state, LiveShows.Position), Part(state, LiveShows.None)];

        return
        [
            (WebUiModule.DashboardPath, [Part(WebUiModule.DashboardPath, LiveShows.None)]),
            (WebUiModule.AgentsPath, [Part(WebUiModule.AgentsPath, LiveShows.None)]),
            (state, ofState),
            (TerminalMarkup.Tab(agentId, "trades"), ofState),
            (cycles, [Part(cycles, LiveShows.Cycle)]),
            (timeline, [Part(timeline, LiveShows.None)]),
            (test, [Part(test, LiveShows.Cycle)]),
            (WebUiModule.NotificationsPath, [Part(WebUiModule.NotificationsPath, LiveShows.None)]),

            // The start page of a user who has an agent shows the team of an agent at its desk,
            // and asks for itself again when a cycle of that agent is recorded.
            ("/", [Part("/", LiveShows.Cycle | LiveShows.Team), Part("/", LiveShows.None)]),
        ];
    }

    /// <summary>
    /// The key that a part of the content of a page is told apart by: the path of its page,
    /// and what it shows, which tells it from another part of the same page.
    /// </summary>
    private static string Part(string path, LiveShows shows) => $"{path}#{(int)shows}";

    /// <summary>
    /// The keys of the parts that a page makes its connection for, in the order of the page:
    /// those of its content, and those of its frame.
    /// </summary>
    private static (IReadOnlyList<string> Content, IReadOnlyList<string> Frame) PartsOf(string page)
    {
        var from = page.IndexOf("<main", StringComparison.Ordinal);
        var to = page.IndexOf("</main>", StringComparison.Ordinal);

        Assert.True(from >= 0 && to > from, $"The page has no content:{Environment.NewLine}{page}");

        var content = new List<string>();
        var frame = new List<string>();

        foreach (Match part in ConnectedPart().Matches(page))
        {
            var key = Key().Match(part.Value);

            Assert.True(
                key.Success && key.Groups[1].Value.Length > 0,
                $"A part that the page makes its connection for is told apart by no key, so it would be made anew each time the " +
                $"page asks for itself again: {part.Value}");

            (part.Index > from && part.Index < to ? content : frame).Add(Regex.Unescape(key.Groups[1].Value));
        }

        return (content, frame);
    }

    /// <summary>
    /// What the analysts of a cycle found, as the application reads what their models answered:
    /// a cycle that runs carries what each role found from the moment that it is validated.
    /// </summary>
    private static CycleFindings Analysed(Feeding feeding, bool sentiment = true)
    {
        var results = feeding.Application.RoleResults;

        return new CycleFindings(
            results.ReadMarketReport(TeamAnswers.MarketReport).Value,
            sentiment ? new SentimentFinding(results.ReadSentiment(TeamAnswers.Sentiment).Value!, LiveData: true) : null,
            Plan: null,
            Review: null,
            GoesOn: null,
            Checks: [],
            NoEntry: null);
    }

    /// <summary>What stands beside the records of an agent on its screen, as a page was written with it.</summary>
    private static IElement SideOf(string page)
    {
        var side = TerminalMarkup.Open(page).QuerySelector("main #a-side");

        Assert.True(side is not null, $"The page has no part beside its records:{Environment.NewLine}{page}");

        return side;
    }

    /// <summary>What an element of a part says, or nothing where the part has none.</summary>
    private static string Said(IElement part, string selector) => TerminalMarkup.Said(part.QuerySelector(selector));

    /// <summary>
    /// Presses the button of the strip that pauses the pages of a device, or has them follow
    /// again, as a browser does: with the token of the page. The cookie stays with the browser.
    /// </summary>
    private static async Task PauseAsync(HttpClient browser, bool paused)
    {
        using var form = new FormUrlEncodedContent(
        [
            new("__RequestVerificationToken", Browser.AntiforgeryTokenIn(await browser.PageAsync(WebUiModule.AccountPath))),
            new(DeviceLive.Field, paused ? DeviceLive.Paused : DeviceLive.Following),
            new(WebUiModule.ReturnField, WebUiModule.AccountPath),
        ]);

        using var answer = await browser.PostAsync(WebUiModule.LivePath, form, Cancellation);

        Assert.True(answer.IsSuccessStatusCode, $"The button that pauses the pages was answered {(int)answer.StatusCode}.");
    }

    /// <summary>
    /// Writes the desk of an agent again and again, as the connection of a page does, and
    /// keeps which of its parts were written and which were taken away.
    /// </summary>
#pragma warning disable BL0006 // What a renderer is handed is the framework's to shape: read here is which parts it names, and nothing else.
    private sealed class Written(IServiceProvider services, ILoggerFactory loggers) : Renderer(services, loggers)
    {
        private int? _part;

        /// <summary>The parts that were written so far, by the number that the framework gave each.</summary>
        public SortedSet<int> Parts { get; } = [];

        /// <summary>The parts that were taken away again.</summary>
        public List<int> TakenAway { get; } = [];

        public override Dispatcher Dispatcher { get; } = Dispatcher.CreateDefault();

        // A page that is being written, and no connection: the desk starts no clock of its own.
        protected override RendererInfo RendererInfo { get; } = new("Test", isInteractive: false);

        /// <summary>Writes the desk with the cycles that run now, on the screen of an agent.</summary>
        public Task ShowAsync(LiveDesk desk, IReadOnlyList<LiveRole> team, IReadOnlyList<RunningCycle> cycles) =>
            Dispatcher.InvokeAsync(() =>
            {
                _part ??= AssignRootComponentId(InstantiateComponent(typeof(AgentDeskPanel)));

                return RenderRootComponentAsync(
                    _part.Value,
                    ParameterView.FromDictionary(new Dictionary<string, object?>
                    {
                        [nameof(AgentDeskPanel.Desk)] = desk,
                        [nameof(AgentDeskPanel.Team)] = team,
                        [nameof(AgentDeskPanel.Cycles)] = cycles,
                    }));
            });

        protected override void HandleException(Exception exception) => ExceptionDispatchInfo.Capture(exception).Throw();

        protected override Task UpdateDisplayAsync(in RenderBatch renderBatch)
        {
            for (var at = 0; at < renderBatch.UpdatedComponents.Count; at++)
            {
                Parts.Add(renderBatch.UpdatedComponents.Array[at].ComponentId);
            }

            for (var at = 0; at < renderBatch.DisposedComponentIDs.Count; at++)
            {
                TakenAway.Add(renderBatch.DisposedComponentIDs.Array[at]);
            }

            return Task.CompletedTask;
        }
    }
#pragma warning restore BL0006

    /// <summary>Stands for a part of a page that fails as it is written.</summary>
    private sealed class Fails : ComponentBase
    {
        public const string Secret = "what the error says";

        protected override void OnInitialized() => throw new InvalidOperationException(Secret);
    }

    // Where the framework marks a part of a page that the page makes its connection for, with
    // the key that tells the part apart.
    [GeneratedRegex("""<!--Blazor:\{"type":"server"[^>]*-->""")]
    private static partial Regex ConnectedPart();

    [GeneratedRegex(""""formattedComponentKey":"([^"]*)"""")]
    private static partial Regex Key();

    [GeneratedRegex("""<li class="cycle-step[^"]*">(.*?)</li>""")]
    private static partial Regex Step();
}
