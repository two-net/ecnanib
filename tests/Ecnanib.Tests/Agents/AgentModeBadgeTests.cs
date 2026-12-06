using System.Reflection;
using System.Text.Json;
using System.Text.RegularExpressions;
using Ecnanib.Agents;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Credentials;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.WebUi.Pages.Agents;
using Microsoft.AspNetCore.Components;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// A Demo or Live badge is always visible on the screens of an agent (FR-UI-3), and what an
/// agent did in Demo is labeled as Demo wherever it is shown, also after the agent was switched
/// to Live (FR-BIN-11).
/// </summary>
public class AgentModeBadgeTests
{
    private const string Ada = "ada@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 12, 9, 0, 0, TimeSpan.Zero);

    [Fact]
    public async Task Every_page_of_an_agent_shows_the_badge_of_its_mode()
    {
        using var application = AgentsApplication.With(new StandInMarketData(), new TestClock(Morning));
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        // The user has just proved who they are, so that the page which switches an agent to
        // Live is shown to them, and not the page that asks for the proof.
        await client.ConfirmIdentityAsync();

        var inDemo = await application.GiveAgentAsync(user.Id, Morning, name: "In Demo", state: AgentState.Stopped);
        var inLive = await application.GiveAgentAsync(
            user.Id, Morning, name: "In Live", state: AgentState.Stopped, symbol: "SOLUSDT", mode: TradingMode.Live);

        // Each has a cycle, in the mode that it is in: the timeline of a cycle is a page of its agent.
        var cycles = new Dictionary<Guid, Guid>
        {
            [inDemo] = await application.GiveCycleAsync(user.Id, inDemo, Morning, orders: false),
            [inLive] = await application.GiveCycleAsync(user.Id, inLive, Morning, orders: false),
        };

        // Each has a lesson, which was written in the mode that the agent is not in now: the
        // page that deletes a lesson is a page of its agent, and says the mode of the lesson as
        // a word, so that the page has the one badge of the agent.
        var lessons = new Dictionary<Guid, Guid>
        {
            [inDemo] = await application.GiveLessonAsync(user.Id, inDemo, Morning.AddHours(-1), mode: TradingMode.Live),
            [inLive] = await application.GiveLessonAsync(user.Id, inLive, Morning.AddHours(-1), mode: TradingMode.Demo),
        };

        // Every page of the agents, by its route: a page that is added later is among them, and
        // fails here until it shows the badge.
        var routes = typeof(AgentPages).Assembly.GetTypes()
            .Where(page => page.Namespace == typeof(AgentPages).Namespace)
            .SelectMany(page => page.GetCustomAttributes<RouteAttribute>())
            .Select(route => route.Template)
            .Distinct()
            .Order(StringComparer.Ordinal)
            .ToList();

        Assert.Contains("/agents/{Id:guid}/state", routes);
        Assert.Contains("/agents/{Id:guid}/live", routes);

        var ofAnAgent = routes.Where(route => route.Contains("{Id:guid}", StringComparison.Ordinal)).ToList();
        var ofNoAgent = routes.Except(ofAnAgent).ToList();

        foreach (var (agent, mode, other) in new[]
        {
            (inDemo, TradingMode.Demo, TradingMode.Live),
            (inLive, TradingMode.Live, TradingMode.Demo),
        })
        {
            foreach (var route in ofAnAgent)
            {
                var path = route
                    .Replace("{Id:guid}", agent.ToString(), StringComparison.Ordinal)
                    .Replace("{CycleId:guid}", cycles[agent].ToString(), StringComparison.Ordinal)
                    .Replace("{LessonId:guid}", lessons[agent].ToString(), StringComparison.Ordinal)
                    .Replace("{Control}", "start", StringComparison.Ordinal);

                Assert.False(
                    path.Contains('{', StringComparison.Ordinal),
                    $"The route {route} has a parameter that this test does not fill. Say here what a path of it is.");

                var page = await client.PageAsync(path);

                // Beside the heading or first under it, where it is seen before anything else
                // of the page, and in the mode of this agent alone.
                Assert.True(
                    Regex.IsMatch(page, DialogMarkup.BadgeAfterHeading(AgentBrowser.Badge(mode))),
                    $"The page {path} does not show the badge of {mode} at its heading:{Environment.NewLine}{page}");
                Assert.DoesNotContain(AgentBrowser.Badge(other), page);
            }
        }

        // The pages of no one agent: the list, which has the badge of each agent in its row, and
        // the form that creates an agent, which is in Demo.
        Assert.Equal(["/agents", "/agents/new"], ofNoAgent);

        var list = TerminalMarkup.Open(await client.PageAsync("/agents"));

        Assert.Equal("DEMO", TerminalMarkup.Said(list.QuerySelector($"main tr[data-key='{inDemo}'] th[scope='row'] .mode")));
        Assert.Equal("LIVE", TerminalMarkup.Said(list.QuerySelector($"main tr[data-key='{inLive}'] th[scope='row'] .mode.live")));

        var form = await client.PageAsync("/agents/new");

        Assert.Matches(DialogMarkup.BadgeAfterHeading(AgentBrowser.Badge(TradingMode.Demo)), form);
        Assert.DoesNotContain(AgentBrowser.Badge(TradingMode.Live), form);
    }

    [Fact]
    public async Task The_changes_of_a_state_say_the_mode_they_happened_in()
    {
        var clock = new TestClock(Morning);
        using var application = AgentsApplication.With(new StandInMarketData(), clock);
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await application.GiveKeysAsync(user.Id, Morning);
        await client.SignInAsync(Ada);
        await client.StoreLiveKeyAsync();

        // An agent is created, started, and stopped in Demo.
        await client.CreateAgentAsync(AgentBrowser.Entry(name: "Swing"));
        await application.GiveTeamsAsync(user.Id, Morning);
        var agent = Assert.Single(StoredAgent.All(application.Database)).Id;
        clock.Set(Morning.AddMinutes(1));
        await client.StartAgentAsync(agent);
        clock.Set(Morning.AddMinutes(2));
        await client.StopAgentAsync(agent);

        // It is switched to Live, and started there.
        clock.Set(Morning.AddMinutes(3));
        await client.SwitchToLiveAsync(agent);
        clock.Set(Morning.AddMinutes(4));
        await client.ConfirmControlAsync(agent, "start");

        // What it did in Demo is stored as Demo, and stays so: the switch relabels nothing.
        Assert.Equal(
            ["Demo Draft", "Demo Running", "Demo Stopped", "Live Running"],
            StoredAgentStateChange.Of(application.Database, agent).Select(change => $"{change.Mode} {change.State}"));

        // The changes of its state, among its records, say the mode of each, latest first, as
        // a badge, under the badge of the mode that the agent is in now.
        var page = TerminalMarkup.Open(await client.PageAsync(TerminalMarkup.Tab(agent, "changes")));

        Assert.Equal("LIVE", TerminalMarkup.ModeOn(page));
        Assert.Equal(["When", "Mode", "State", "Why"], TerminalMarkup.ColumnsOf(page));
        Assert.Equal(["LIVE", "DEMO", "DEMO", "DEMO"], TerminalMarkup.ChangesOn(page).Select(change => change.Mode));
        Assert.Equal(
            ["Running", "Stopped", "Running", "Draft"],
            TerminalMarkup.ChangesOn(page).Select(change => change.State));

        // So does the export of the user's data.
        Assert.Equal(["Demo Draft", "Demo Running", "Demo Stopped", "Live Running"], await ExportedChangesAsync(client));

        // Stopped and switched back to Demo, what it did in Live stays labeled as Live.
        clock.Set(Morning.AddMinutes(5));
        await client.StopAgentAsync(agent);
        clock.Set(Morning.AddMinutes(6));
        await client.SwitchToDemoAsync(agent);

        Assert.Equal("Demo", StoredAgent.All(application.Database).Single().Mode);
        Assert.Equal(
            ["Demo Draft", "Demo Running", "Demo Stopped", "Live Running", "Live Stopped"],
            StoredAgentStateChange.Of(application.Database, agent).Select(change => $"{change.Mode} {change.State}"));
        var back = TerminalMarkup.Open(await client.PageAsync(TerminalMarkup.Tab(agent, "changes")));

        Assert.Equal("DEMO", TerminalMarkup.ModeOn(back));
        Assert.Equal(["LIVE", "LIVE", "DEMO", "DEMO", "DEMO"], TerminalMarkup.ChangesOn(back).Select(change => change.Mode));
        Assert.Equal(
            ["Demo Draft", "Demo Running", "Demo Stopped", "Live Running", "Live Stopped"], await ExportedChangesAsync(client));
    }

    /// <summary>The changes of the states of the user's agents in the export of their data: each as its mode and its state, in order.</summary>
    private static async Task<IReadOnlyList<string>> ExportedChangesAsync(HttpClient client)
    {
        var export = JsonDocument.Parse(await client.PageAsync("/account/export")).RootElement;

        return
        [
            .. export.GetProperty("agentStateChanges").EnumerateArray()
                .Select(change => $"{change.GetProperty("mode").GetString()} {change.GetProperty("state").GetString()}"),
        ];
    }
}
