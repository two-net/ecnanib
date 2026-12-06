using System.Net;
using System.Text.Json;
using AngleSharp.Dom;
using Ecnanib.Accounts;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.DecisionEngine;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.LiveUpdates;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Live;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// The agent screen shows: live team status, the current position and protective orders, an
/// equity curve, the trade list, performance figures (return, win rate, average R, profit
/// factor, largest drawdown, fees, funding), and the decision timeline with every role's output
/// and the Risk Guard result (FR-RPT-2). A Demo or Live badge is always visible (FR-UI-3), and
/// Demo and Live are never combined (FR-BIN-11). The screen is the page of the state of the
/// agent, and shows its records one part at a time, as its address says: what the head of the
/// screen offers, and the other parts, are held by <see cref="AgentTerminalPageTests"/>. See
/// docs/agent-screen.md.
/// </summary>
/// <remarks>
/// An agent of these tests has a capital of 1000 USDT. The orders that a test gives it are of a
/// position of 0.01 that was entered at 100000 and that its stop-loss closed at 98990: it lost
/// 10.7 in all, which is -1.07 R, and its equity was recorded as 989.3 a minute after. A trade
/// that a test gives it has a result and no orders: 10 of the asset for each R. The position
/// that a test leaves open holds 0.01 that was entered at 100000. The clock stands at nine in
/// the morning of 24 November 2026, UTC, and the prices are in the hands of the test: the page
/// asks Binance for none.
/// </remarks>
public class AgentScreenPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string Minus = "−";

    private static readonly DateTimeOffset Morning = Feeding.Morning;

    private static readonly LivePrice Bitcoin = new(Market.Spot, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.LastTraded);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_screen_of_an_agent_shows_its_team_its_position_its_figures_its_equity_curve_its_trades_and_its_decisions()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Runner", state: AgentState.Running);
        var state = WebUiModule.AgentStatePath(agent);

        // What its team decided: a plan that was approved three hours ago, whose orders are of
        // the position that its stop-loss closed, and one that its Risk Manager vetoed two
        // hours ago. And a cycle that its user ran as a test in between, which placed nothing.
        var approved = await application.GiveCycleAsync(ada.User.Id, agent, Morning.AddHours(-3), CycleOutcome.Approved);
        var vetoed = await application.GiveCycleAsync(
            ada.User.Id,
            agent,
            Morning.AddHours(-2),
            CycleOutcome.Vetoed,
            orders: false,
            answers: role => role == Role.RiskManager ? TeamAnswers.Review("veto", rationale: "The stop is inside the range.") : TeamAnswers.Of(role));
        var test = await application.GiveCycleAsync(
            ada.User.Id, agent, Morning.AddMinutes(-150), CycleOutcome.Approved, orders: false, kind: CycleKind.Test);

        // A trade that made 2 R an hour ago, and the position that it holds now, with its stop-loss on the exchange.
        await application.GiveTradeAsync(ada.User.Id, agent, Morning.AddHours(-1), resultInR: 2m);

        var held = await application.GiveTradeAsync(ada.User.Id, agent, Morning, holdingSeconds: 600, closed: false);
        await application.GiveProtectionAsync(ada.User.Id, agent, held, OrderPurpose.StopLoss, 99_000m, Morning);
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning.AddSeconds(-3)));

        // Its equity as it was recorded: 1000, up to 1040, the 989.3 after its loss, and 1009.3.
        await application.GiveEquityAsync(
            ada.User.Id, agent, (Morning.AddDays(-2), 1000m), (Morning.AddDays(-1), 1040m), (Morning.AddHours(-1), 1009.3m));

        var markup = await ada.Browser.PageAsync(state);
        var page = TerminalMarkup.Open(markup);

        Assert.Contains("<title>State of the agent Runner</title>", markup);
        Assert.Equal("Runner", TerminalMarkup.Said(Assert.Single(page.QuerySelectorAll("h1"))));

        // The badge of its mode and its state, beside its name (FR-UI-3), and why it is in that state.
        Assert.Equal(("DEMO", "Running"), (TerminalMarkup.ModeOn(page), TerminalMarkup.StateOn(page)));
        Assert.Contains("You created the agent.", TerminalMarkup.WhyOn(page));

        // Live team status: the team at its desk, the four roles in the order that they work
        // in, each with its model, then the Risk Guard and the exchange, which are no models.
        // No cycle runs, so the desk shows the last one that was recorded, which the Risk
        // Manager vetoed: what each role found, in its own words, and that nothing was sent
        // (FR-ANI-1). What a station does is said as a word as well as by its mark.
        Assert.Equal(
            [
                new Station("MA", "Market Analyst", StoredAgentRows.TeamModel, "done", "Bullish, normal volatility. Higher lows above the 50-period average."),
                new Station("SA", "Sentiment Analyst", StoredAgentRows.TeamModel, "done", "No live sentiment. Mixed headlines, with no clear lead."),
                new Station("ST", "Strategist", StoredAgentRows.TeamModel, "done", "A pullback into support, with the trend."),
                new Station("RM", "Risk Manager", StoredAgentRows.TeamModel, "done", "Vetoed. The stop is inside the range."),
            ],
            TerminalMarkup.StationsOn(page).Take(4));
        Assert.Equal(
            [("RG", "Risk Guard", "Fixed rules, not AI"), ("EX", "Exchange", "Binance Spot, Demo")],
            TerminalMarkup.StationsOn(page).Skip(4).Select(station => (station.Code, station.Name, station.Who)));
        Assert.Equal(("not needed", "No orders this cycle."), (TerminalMarkup.StationsOn(page)[5].State, TerminalMarkup.StationsOn(page)[5].Says));
        Assert.All(page.QuerySelectorAll("#a-desk .st[data-r] .pc"), mark => Assert.Equal("claude", mark.GetAttribute("data-p")));
        Assert.Equal("Vetoed. Next candle closes at 10:00", TerminalMarkup.DeskLineOn(page));

        // The current position and its protective orders, as they rest on the exchange: what
        // it would make at the price that the watch has, with its sign, and that no
        // take-profit rests for it.
        var position = page.QuerySelector("#a-side section[aria-labelledby='side-position']")!;

        Assert.Equal("▲ Long", TerminalMarkup.Said(position.QuerySelector(".panel-h .chip")));
        Assert.Equal("+$2.50", TerminalMarkup.Said(position.QuerySelector("#a-ur")));
        Assert.Contains("up", position.QuerySelector("#a-ur")!.ClassList);
        Assert.Equal(
            [("Size", "0.01 BTC"), ("Entry", "100,000"), ("Stop-loss", "99,000"), ("Take-profit", "None rests"), ("Value", "$1,000.00")],
            TerminalMarkup.FiguresOf(position.QuerySelector("dl")));

        // Its figures beside its records: 1000 less the 10.7 that its orders settled, with the
        // 2.5 that its position would make at 100250. The trades are -1.07 R and 2 R.
        Assert.Equal(
            [
                ("Equity", "$991.80"),
                ("Since start", $"{Minus}0.8%"),
                ("Closed trades", "2"),
                ("Win rate", "50%"),
                ("Average result", "+0.47R"),
                ("Fees paid", "$0.50"),
                ("AI calls, 90 days", "12"),
                ("Tokens, 90 days", "16.2K"),
            ],
            TerminalMarkup.FiguresOf(page.QuerySelector("#a-side section[aria-labelledby='side-figures'] dl")));

        // The decision timeline is where the records open: the latest decisions, the latest
        // first, each as a line that opens, with how it ended and why. A cycle that was run
        // as a test is among them, and says so.
        var decisions = page.QuerySelectorAll("#a-tab details.dec");

        Assert.Equal("page", page.QuerySelector($"#a-tabs a[href='{state}']")!.GetAttribute("aria-current"));
        Assert.Equal([$"dec-{vetoed}", $"dec-{test}", $"dec-{approved}"], decisions.Select(decision => decision.Id));
        Assert.Equal(
            [("07:00", "Vetoed", false), ("06:30", "Approved", true), ("06:00", "Approved", false)],
            decisions.Select(decision => (
                TerminalMarkup.Said(decision.QuerySelector("summary .t")),
                TerminalMarkup.Said(decision.QuerySelector("summary > .chip")),
                TerminalMarkup.Said(decision.QuerySelector("summary .d .chip")) == "Test")));
        Assert.All(decisions, decision => Assert.EndsWith("A pullback into support, with the trend.", TerminalMarkup.Said(decision.QuerySelector("summary .d"))));
        Assert.Equal("Test A pullback into support, with the trend.", TerminalMarkup.Said(decisions[1].QuerySelector("summary .d")));

        // Each is of the mode that the agent is in, so none says a mode of its own: the page
        // has the one badge of its agent.
        Assert.Empty(page.QuerySelectorAll("#a-tab .mode"));

        var rules = Enum.GetValues<GuardRule>().Length;

        foreach (var (decision, cycle) in decisions.Zip([vetoed, test, approved]))
        {
            // Every role's output: each call with its model, how it ended, and what it answered, as text.
            Assert.Equal(
                ["Market Analyst", "Sentiment Analyst", "Strategist", "Risk Manager"],
                decision.QuerySelectorAll(".rcard h3").Select(TerminalMarkup.SaidBesideMarks));
            Assert.All(
                decision.QuerySelectorAll(".rcard"),
                call =>
                {
                    Assert.StartsWith($"Model: {StoredAgentRows.TeamModel}, of Claude.", TerminalMarkup.Said(call.QuerySelector("p.fine")));
                    Assert.Equal("Valid result", TerminalMarkup.Said(call.QuerySelector("strong")));
                    Assert.Single(call.QuerySelectorAll("pre"));
                });
            Assert.StartsWith("Bias: bullish\n", decision.QuerySelectorAll(".rcard pre")[0].TextContent);
            Assert.StartsWith("Action: open long\n", decision.QuerySelectorAll(".rcard pre")[2].TextContent);

            // The Risk Guard result: its verdict, and the outcome of every rule, each told by
            // its mark and by a word. How many of them held is said on the line of the decision.
            Assert.Equal("Risk Guard: Open a long position: Accepted", TerminalMarkup.Said(decision.QuerySelector($"#dec-{cycle}-check-1")));
            Assert.Equal(rules, decision.QuerySelectorAll($"ul[aria-labelledby='dec-{cycle}-check-1'] > li").Length);
            Assert.All(
                decision.QuerySelectorAll($"ul[aria-labelledby='dec-{cycle}-check-1'] > li .rule"),
                mark => Assert.Contains(TerminalMarkup.Said(mark.QuerySelector(".visually-hidden")), new[] { "Holds", "Not asked" }));
            Assert.Equal($"15 of {rules} rules", TerminalMarkup.Said(decision.QuerySelector("summary .fine")));

            // And it leads to the timeline of its cycle, which has the rest of its record.
            Assert.Equal("The whole timeline of this cycle", TerminalMarkup.Said(decision.QuerySelector($"a[href='/agents/{agent}/cycles/{cycle}']")));
        }

        Assert.StartsWith("Verdict: veto\n", decisions[0].QuerySelectorAll(".rcard pre")[3].TextContent);
        Assert.StartsWith("Verdict: approve\n", decisions[2].QuerySelectorAll(".rcard pre")[3].TextContent);

        // The orders that a decision led to, each as it is now, or why it placed none. A test
        // cycle places none, and says nothing of orders.
        Assert.StartsWith("The cycle placed no order", TerminalMarkup.Said(decisions[0].QuerySelector(".dec-b > p.fine")));
        Assert.Empty(decisions[0].QuerySelectorAll("ul.gl.one"));
        Assert.Empty(decisions[1].QuerySelectorAll("ul.gl.one"));
        Assert.DoesNotContain("placed no order", decisions[1].TextContent);
        Assert.Equal(
            ["Entry order Executed, as it is now.", "Stop-loss order Executed, as it is now."],
            decisions[2].QuerySelectorAll("ul.gl.one > li > div").Select(order => string.Join(' ', TerminalMarkup.Said(order).Split(' ').Take(7))));

        // Under them, the ways to every cycle of the agent and to every check of the Risk Guard.
        Assert.Equal(
            [("Every cycle", $"/agents/{agent}/cycles"), ("Risk checks", $"/agents/{agent}/risk-checks")],
            page.QuerySelectorAll("#a-tab > .row a").Select(link => (TerminalMarkup.Said(link), link.GetAttribute("href")!)));

        // The performance figures, in Demo, as a part of the records. The deepest fall of its
        // recorded equity is from 1040 to 989.3.
        var performance = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "performance")));
        var explained = performance.QuerySelectorAll("#a-tab p.fine").Select(TerminalMarkup.Said).ToList();

        Assert.Equal(
            [
                ("Equity", "$991.80"),
                ("Net result", $"{Minus}$8.20"),
                ("Return", $"{Minus}0.82%"),
                ("Win rate", "50%"),
                ("Average R", "+0.47R"),
                ("Profit factor", "1.87"),
                ("Largest drawdown", "4.88 percent"),
                ("Fees", "$0.50"),
                ("Funding", $"{Minus}$0.10"),
            ],
            TerminalMarkup.FiguresOf(performance.QuerySelector("#a-tab dl")));
        Assert.Equal(
            "The open position is valued at the price as of 24 November 2026, 08:59:57 UTC. The return is the net result in percent of " +
            "the 1000 USDT that the agent is allocated now.",
            explained[0]);
        Assert.Equal(
            "The win rate, the average R, and the profit factor are of 2 closed trades in Demo, in R: the amount that was risked on a trade. Small sample.",
            explained[1]);
        Assert.EndsWith("It was a fall of 50.7 USDT from its peak of 23 November 2026, 09:00 UTC, to 24 November 2026, 06:31 UTC.", explained[2]);

        // The equity curve: the equity after each closed trade, from the capital that the
        // agent began with to what it is worth now, with its open position. A script draws it
        // from what the page says, and the page says in words what it shows.
        var curve = performance.QuerySelector("#a-eqc")!;

        Assert.Equal("Agent equity after each closed trade, in Demo, in USDT.", TerminalMarkup.Said(performance.QuerySelector("#a-tab p.mut")));
        Assert.Equal([(989.3m, -10.7m), (1009.3m, 20m)], PointsOf(curve));
        Assert.Equal(
            ("equity", "1000", "991.8", "true", "$", string.Empty),
            (curve.GetAttribute("data-chart"), curve.GetAttribute("data-capital"), curve.GetAttribute("data-now"), curve.GetAttribute("data-open"),
                curve.GetAttribute("data-before"), curve.GetAttribute("data-after")));
        Assert.Equal("The equity of the agent after each closed trade. The trades are listed under Trades.", curve.GetAttribute("data-label"));

        // The trade list, the latest close first. The open position is no trade yet. A profit
        // and a loss carry their sign, and a side its arrow.
        var trades = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "trades")));

        Assert.Equal("The closed trades of the agent", TerminalMarkup.Said(trades.QuerySelector("#a-tab caption")));
        Assert.Equal(
            ["Closed", "Side", "Entry price", "Exit price", "Quantity", "Net result", "In R", "How it closed", "Candles held", "Mode"],
            TerminalMarkup.ColumnsOf(trades));
        Assert.Equal(
            [
                ["24 Nov 08:00", "▲ Long", "100000", "Not known", "Not known", "+$20.00", "+2.00R", "Take-profit", "1", "DEMO"],
                ["24 Nov 06:30", "▲ Long", "100000", "98990", "0.01", $"{Minus}$10.70", $"{Minus}1.07R", "Stop-loss", "1", "DEMO"],
            ],
            TerminalMarkup.RowsOf(trades));
        Assert.Equal(
            "2 closed trades, the latest close first, each with the mode that the agent was in.", TerminalMarkup.Said(trades.QuerySelector("#a-tab p.fine")));

        // Nothing of it carries a style of its own, and nothing of it handles an event: the
        // charts are drawn by a script of the application from what the page says, and the
        // page is shown under the content security policy as it is (NFR-SEC-4).
        Assert.DoesNotContain("style=", markup);
        Assert.DoesNotContain("<style", markup);
        Assert.DoesNotMatch(@"\son[a-z]+=", markup);
    }

    [Fact]
    public async Task An_agent_that_has_done_nothing_says_so_in_every_part_of_its_screen()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "New", capital: 250.5m);
        var teamless = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Teamless", symbol: "ETHUSDT", team: false);

        var page = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));

        // Its team has decided nothing, it holds nothing, and its desk is at rest: a draft
        // does not run, which its two analysts say, and no ticket lies on the desk.
        Assert.Equal("No decisions yet. The first one arrives when the next candle closes.", TerminalMarkup.Said(page.QuerySelector("#a-tab .empty")));
        Assert.Empty(page.QuerySelectorAll("#a-tab details.dec"));
        Assert.Equal(
            "No open position. The team reviews at each candle close.",
            TerminalMarkup.Said(page.QuerySelector("#a-side section[aria-labelledby='side-position'] .panel-b")));
        Assert.Equal(
            ["Not running.", "Not running.", string.Empty, string.Empty, string.Empty, string.Empty],
            TerminalMarkup.StationsOn(page).Select(station => station.Says));
        Assert.All(TerminalMarkup.StationsOn(page), station => Assert.Equal("waiting", station.State));
        Assert.Equal("Draft", TerminalMarkup.DeskLineOn(page));
        Assert.Equal("No ticket on the desk", TerminalMarkup.Said(page.QuerySelector("#a-desk .dock-at")));

        // Its capital is its equity: nothing made, nothing lost, of no trade, for no fee, and no model was called.
        Assert.Equal(
            [
                ("Equity", "$250.50"),
                ("Since start", "0.0%"),
                ("Closed trades", "0"),
                ("Win rate", "n/a"),
                ("Average result", "n/a"),
                ("Fees paid", "$0.00"),
                ("AI calls, 90 days", "0"),
                ("Tokens, 90 days", "0"),
            ],
            TerminalMarkup.FiguresOf(page.QuerySelector("#a-side section[aria-labelledby='side-figures'] dl")));

        var performance = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "performance")));
        var explained = performance.QuerySelectorAll("#a-tab p.fine").Select(TerminalMarkup.Said).ToList();

        Assert.Equal(
            [
                ("Equity", "$250.50"),
                ("Net result", "$0.00"),
                ("Return", "0.00%"),
                ("Win rate", "n/a"),
                ("Average R", "n/a"),
                ("Profit factor", "Not available"),
                ("Largest drawdown", "None"),
                ("Fees", "$0.00"),
                ("Funding", "$0.00"),
            ],
            TerminalMarkup.FiguresOf(performance.QuerySelector("#a-tab dl")));
        Assert.StartsWith("The agent holds no position, so no price is in these figures.", explained[0]);
        Assert.Equal("The win rate, the average R, and the profit factor are of the closed trades of the agent in Demo. It has closed none yet.", explained[1]);
        Assert.EndsWith("The recorded equity has not fallen from a peak.", explained[2]);

        // Its curve has no trade to draw: the capital that it began with is what it is worth now.
        var curve = performance.QuerySelector("#a-eqc")!;

        Assert.Empty(PointsOf(curve));
        Assert.Equal(("250.5", "250.5", null), (curve.GetAttribute("data-capital"), curve.GetAttribute("data-now"), curve.GetAttribute("data-open")));

        // It has no trade, which the list says in place of a table.
        var trades = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "trades")));

        Assert.Equal("No closed trades yet.", TerminalMarkup.Said(trades.QuerySelector("#a-tab .empty")));
        Assert.Empty(trades.QuerySelectorAll("#a-tab table"));

        // A role that was given no model says so, in words of its own, and has no mark of a model.
        var withoutTeam = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(teamless)));

        Assert.Equal(
            ["No model chosen", "No model chosen", "No model chosen", "No model chosen"],
            TerminalMarkup.StationsOn(withoutTeam).Take(4).Select(station => station.Who));
        Assert.Empty(withoutTeam.QuerySelectorAll("#a-desk .pc"));

        // A form of the page that changes nothing, such as starting an agent that has no team,
        // is answered on the page with why, and the page still shows how the agent has performed.
        var (path, refused) = await ada.Browser.StartAgentAsync(teamless);
        var answered = TerminalMarkup.Open(refused);

        Assert.Equal(WebUiModule.AgentStatePath(teamless), path);
        Assert.NotEmpty(TerminalMarkup.RefusalOn(answered));
        Assert.Equal(8, TerminalMarkup.FiguresOf(answered.QuerySelector("#a-side section[aria-labelledby='side-figures'] dl")).Count);
    }

    [Fact]
    public async Task A_figure_that_is_not_known_is_said_as_not_known_and_never_as_a_number()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Holds", state: AgentState.Running);

        await application.GiveOrdersAsync(ada.User.Id, agent, cycleId: null, Morning.AddHours(-2));
        await application.GiveTradeAsync(ada.User.Id, agent, Morning, holdingSeconds: 600, closed: false);

        // Nobody follows the price of its position, and the page asks Binance for none: what
        // the position would make, the equity of the agent, and how much of its limits is used
        // are not known. What is settled is said all the same.
        var unknown = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));
        var side = unknown.QuerySelector("#a-side")!;
        var figures = FiguresBeside(unknown);

        Assert.Equal(
            ("Not known", "The price is not known at the moment."), (TerminalMarkup.Said(side.QuerySelector("#a-ur")), TerminalMarkup.Said(side.QuerySelector("#a-urd"))));
        Assert.Equal(("Not known", "Not known"), (figures["Equity"], figures["Since start"]));
        Assert.Equal(("1", "0%", $"{Minus}1.07R", "$0.50"), (figures["Closed trades"], figures["Win rate"], figures["Average result"], figures["Fees paid"]));
        Assert.Equal(("Not known", "Not known"), (TerminalMarkup.Said(side.QuerySelector("#a-ld-t")), TerminalMarkup.Said(side.QuerySelector("#a-ldd-t"))));

        // The equity as it is settled is not written in its place, and a figure that is not
        // known is no number that could count to another (FR-ANI-2).
        Assert.DoesNotContain("989.3", side.TextContent);
        Assert.Empty(side.QuerySelectorAll("#a-ur data, #a-eq data"));

        // So is the performance: its equity, its net result, and its return, and what its curve ends at.
        var performance = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "performance")));
        var performed = TerminalMarkup.FiguresOf(performance.QuerySelector("#a-tab dl")).ToDictionary(figure => figure.Name, figure => figure.Value);

        Assert.Equal(
            ("Not known at the moment", "Not known at the moment", "Not known at the moment"),
            (performed["Equity"], performed["Net result"], performed["Return"]));
        Assert.Equal(("0%", $"{Minus}1.07R", "$0.50", $"{Minus}$0.10"), (performed["Win rate"], performed["Average R"], performed["Fees"], performed["Funding"]));
        Assert.StartsWith(
            "The open position cannot be valued right now: the price of BTCUSDT is not known at the moment. The page asks for it, and shows the " +
            "figures once it is read.",
            TerminalMarkup.Said(performance.QuerySelector("#a-tab p.fine")));
        Assert.False(performance.QuerySelector("#a-eqc")!.HasAttribute("data-now"));
        Assert.DoesNotContain("989.3", performance.QuerySelector("#a-tab dl")!.TextContent);

        // The watch has read the price by now, for the page that follows it: 2.5 more.
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning.AddSeconds(4)));

        var valued = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "performance")));
        var known = TerminalMarkup.FiguresOf(valued.QuerySelector("#a-tab dl")).ToDictionary(figure => figure.Name, figure => figure.Value);

        Assert.Equal(("$991.80", $"{Minus}$8.20", $"{Minus}0.82%"), (known["Equity"], known["Net result"], known["Return"]));
        Assert.Equal(("+$2.50", "$991.80"), (TerminalMarkup.Said(valued.QuerySelector("#a-ur")), FiguresBeside(valued)["Equity"]));
        Assert.Equal("991.8", valued.QuerySelector("#a-eqc")!.GetAttribute("data-now"));
    }

    [Fact]
    public async Task The_figures_and_the_curve_are_of_the_mode_of_the_agent_and_what_it_did_in_the_other_mode_says_its_mode()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-3), name: "Switched", state: AgentState.Stopped);

        // What it did in Demo: a decision whose orders lost 10.7, with its equity recorded after.
        var decided = await application.GiveCycleAsync(ada.User.Id, agent, Morning.AddHours(-3));

        var inDemo = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "performance")));
        var before = TerminalMarkup.FiguresOf(inDemo.QuerySelector("#a-tab dl")).ToDictionary(figure => figure.Name, figure => figure.Value);

        Assert.Equal(
            ("$989.30", $"{Minus}1.07%", $"{Minus}1.07R", "1.07 percent"), (before["Equity"], before["Return"], before["Average R"], before["Largest drawdown"]));
        Assert.Equal([(989.3m, -10.7m)], PointsOf(inDemo.QuerySelector("#a-eqc")!));

        // Its user switches it to Live (FR-BIN-11).
        await using (var context = await application.Contexts.CreateDbContextAsync(Cancellation))
        {
            await context.Set<Agent>()
                .Where(stored => stored.Id == agent)
                .ExecuteUpdateAsync(row => row.SetProperty(stored => stored.Mode, TradingMode.Live), Cancellation);
        }

        var performance = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "performance")));

        // The badge of Live, and figures of Live alone: nothing of what it did in Demo is in them.
        Assert.Equal("LIVE", TerminalMarkup.ModeOn(performance));
        Assert.Equal("Agent equity after each closed trade, in Live, in USDT.", TerminalMarkup.Said(performance.QuerySelector("#a-tab p.mut")));
        Assert.Equal(
            [
                ("Equity", "$1,000.00"),
                ("Net result", "$0.00"),
                ("Return", "0.00%"),
                ("Win rate", "n/a"),
                ("Average R", "n/a"),
                ("Profit factor", "Not available"),
                ("Largest drawdown", "None"),
                ("Fees", "$0.00"),
                ("Funding", "$0.00"),
            ],
            TerminalMarkup.FiguresOf(performance.QuerySelector("#a-tab dl")));
        Assert.Contains(
            "are of the closed trades of the agent in Live. It has closed none yet.", TerminalMarkup.Said(performance.QuerySelectorAll("#a-tab p.fine")[1]));
        Assert.Empty(PointsOf(performance.QuerySelector("#a-eqc")!));
        Assert.DoesNotContain("989.3", performance.QuerySelector("main")!.OuterHtml);

        // So are the figures beside its records, in whatever part of them is open.
        Assert.Equal(("$1,000.00", "0", "$0.00"), (FiguresBeside(performance)["Equity"], FiguresBeside(performance)["Closed trades"], FiguresBeside(performance)["Fees paid"]));

        // The trade of Demo is listed, and says Demo, with the badge of that mode.
        var trades = TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "trades")));

        Assert.Equal("DEMO", Assert.Single(TerminalMarkup.RowsOf(trades))[^1]);
        Assert.Empty(trades.QuerySelectorAll("#a-tab .mode.live"));

        // And so is the decision of Demo: a decision that was made in the other mode than the
        // agent is in now says its mode, before why it ended as it did.
        var decisions = TerminalMarkup.Open(await ada.Browser.PageAsync(WebUiModule.AgentStatePath(agent)));
        var decision = Assert.Single(decisions.QuerySelectorAll("#a-tab details.dec"));

        Assert.Equal($"dec-{decided}", decision.Id);
        Assert.Equal("DEMO A pullback into support, with the trend.", TerminalMarkup.Said(decision.QuerySelector("summary .d")));
        Assert.Equal("mode", decision.QuerySelector("summary .d .mode")!.ClassName);

        // The changes of its state say the mode that each happened in as well.
        Assert.Equal(
            ["DEMO"], TerminalMarkup.ChangesOn(TerminalMarkup.Open(await ada.Browser.PageAsync(TerminalMarkup.Tab(agent, "changes")))).Select(change => change.Mode));
    }

    [Fact]
    public async Task The_trades_are_listed_a_page_at_a_time_and_a_page_that_there_is_not_is_not_found()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Busy");
        var state = WebUiModule.AgentStatePath(agent);
        var list = TerminalMarkup.Tab(agent, "trades");

        // 27 trades, a minute apart, the last one a minute ago.
        await application.GiveTradesAsync(ada.User.Id, agent, count: 27, latest: Morning.AddMinutes(-1), roles: []);

        var first = TerminalMarkup.Open(await ada.Browser.PageAsync(list));

        // The latest 25, and the way to the older ones. The figures are of every trade.
        Assert.Equal(
            "27 closed trades, the latest close first, each with the mode that the agent was in. Page 1 of 2.",
            TerminalMarkup.Said(first.QuerySelector("#a-tab p.fine")));
        Assert.Equal(25, TerminalMarkup.RowsOf(first).Count);
        Assert.Equal("24 Nov 08:59", TerminalMarkup.RowsOf(first)[0][0]);
        Assert.Equal(
            [("Older trades", $"{list}&trades=2")],
            first.QuerySelectorAll("#a-tab nav[aria-label='Pages of trades'] a").Select(link => (TerminalMarkup.Said(link), link.GetAttribute("href")!)));
        Assert.Equal("27", FiguresBeside(first)["Closed trades"]);

        var markup = await ada.Browser.PageAsync($"{list}&trades=2");
        var second = TerminalMarkup.Open(markup);

        Assert.EndsWith("Page 2 of 2.", TerminalMarkup.Said(second.QuerySelector("#a-tab p.fine")));
        Assert.Equal(["24 Nov 08:34", "24 Nov 08:33"], TerminalMarkup.RowsOf(second).Select(row => row[0]));
        Assert.Equal(
            [("Newer trades", list)],
            second.QuerySelectorAll("#a-tab nav[aria-label='Pages of trades'] a").Select(link => (TerminalMarkup.Said(link), link.GetAttribute("href")!)));
        Assert.Equal("27", FiguresBeside(second)["Closed trades"]);

        // Another page of the list is asked for as a page of its own, so it opens with the
        // focus at its heading (NFR-USA-1).
        Assert.Equal("false", second.QuerySelector("#a-tab nav[aria-label='Pages of trades']")!.GetAttribute("data-enhance-nav"));

        // The page has links and buttons, and no field that takes a text: it asks for itself
        // again when something changes, and what its user had typed would be gone.
        Assert.All(second.QuerySelectorAll("main input"), input => Assert.Equal("hidden", input.GetAttribute("type")));
        Assert.Empty(second.QuerySelectorAll("main select, main textarea"));

        // The first page is there by its number as well.
        Assert.EndsWith(
            "Page 1 of 2.", TerminalMarkup.Said(TerminalMarkup.Open(await ada.Browser.PageAsync($"{list}&trades=1")).QuerySelector("#a-tab p.fine")));

        // An address that names a page which there is not is answered with "not found": the
        // page shows what its address asks for, and never something else in its place. So is
        // a page of the trades that is asked of another part of the records.
        foreach (var choice in new[]
        {
            "tab=trades&trades=3", "tab=trades&trades=0", "tab=trades&trades=-1", "tab=trades&trades=01", "tab=trades&trades=two",
            "tab=trades&trades=1&trades=2", "trades=2", "tab=performance&trades=2",
        })
        {
            using var response = await ada.Browser.GetAsync($"{state}?{choice}", Cancellation);

            Assert.True(response.StatusCode == HttpStatusCode.NotFound, $"The page of {choice} was answered with {response.StatusCode}.");
        }
    }

    [Fact]
    public async Task The_screen_of_an_agent_of_another_user_is_not_found_and_reading_a_screen_writes_nothing()
    {
        using var feeding = new Feeding();
        var application = feeding.Application;
        var ada = await feeding.SignedInAsync(Ada);
        var grace = await feeding.SignedInAsync(Grace);
        var hers = await application.GiveAgentAsync(grace.User.Id, Morning.AddDays(-3), name: "Scalp of Grace", state: AgentState.Running, capital: 777.5m);
        var mine = await application.GiveAgentAsync(ada.User.Id, Morning.AddDays(-1), name: "Swing of Ada", symbol: "SOLUSDT");

        var cycle = await application.GiveCycleAsync(grace.User.Id, hers, Morning.AddHours(-3));
        await application.GiveTradeAsync(grace.User.Id, hers, Morning, closed: false);
        feeding.Prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning));

        var before = application.RowsOf(grace.User.Id);
        var adasBefore = application.RowsOf(ada.User.Id);

        // The screen of an agent of another user is not found, like that of an agent that does
        // not exist, whatever part of its records is asked for, and says nothing of the agent (NFR-SEC-3).
        string[] paths =
        [
            WebUiModule.AgentStatePath(hers),
            .. TerminalMarkup.Tabs.Select(tab => TerminalMarkup.Tab(hers, tab)),
            $"{TerminalMarkup.Tab(hers, "trades")}&trades=1",
            WebUiModule.AgentStatePath(Guid.NewGuid()),
        ];

        foreach (var path in paths)
        {
            using var response = await ada.Browser.GetAsync(path, Cancellation);
            var said = await response.Content.ReadAsStringAsync(Cancellation);

            Assert.True(response.StatusCode == HttpStatusCode.NotFound, $"{path} was answered with {response.StatusCode}.");
            Assert.DoesNotContain("of Grace", said);
            Assert.DoesNotContain("769.3", said);
            Assert.DoesNotContain("Performance", said);
            Assert.DoesNotContain(cycle.ToString(), said);
        }

        // Ada reads her own, which holds nothing of Grace's.
        var adas = await ada.Browser.PageAsync(WebUiModule.AgentStatePath(mine));

        Assert.Equal("$1,000.00", FiguresBeside(TerminalMarkup.Open(adas))["Equity"]);
        Assert.DoesNotContain("of Grace", adas);
        Assert.DoesNotContain(hers.ToString(), adas);

        // And Grace reads hers: 777.5 less the 10.7, with the 2.5 that her position would make.
        var graces = TerminalMarkup.Open(await grace.Browser.PageAsync(WebUiModule.AgentStatePath(hers)));

        Assert.Equal("$769.30", FiguresBeside(graces)["Equity"]);
        Assert.Equal($"dec-{cycle}", Assert.Single(graces.QuerySelectorAll("#a-tab details.dec")).Id);
        Assert.Single(TerminalMarkup.RowsOf(TerminalMarkup.Open(await grace.Browser.PageAsync(TerminalMarkup.Tab(hers, "trades")))));

        // Reading a screen writes nothing: no equity is recorded for asking.
        Assert.Equal(before, application.RowsOf(grace.User.Id));
        Assert.Equal(adasBefore, application.RowsOf(ada.User.Id));

        // A visitor is sent to sign in, and is shown nothing of it.
        using var visitor = application.CreateClient();
        var (address, shown) = await visitor.OpenAsync(WebUiModule.AgentStatePath(hers));

        Assert.Equal($"{SessionAuthentication.SignInPath}?returnUrl={Uri.EscapeDataString(WebUiModule.AgentStatePath(hers))}", address);
        Assert.DoesNotContain("of Grace", shown);
    }

    /// <summary>The figures that stand beside the records of an agent, by their names.</summary>
    private static Dictionary<string, string> FiguresBeside(IDocument page) =>
        TerminalMarkup.FiguresOf(page.QuerySelector("#a-side section[aria-labelledby='side-figures'] dl"))
            .ToDictionary(figure => figure.Name, figure => figure.Value);

    /// <summary>What a chart of the equity is handed: the equity after each closed trade, with what that trade made.</summary>
    private static IReadOnlyList<(decimal Equity, decimal Made)> PointsOf(IElement chart) =>
    [
        .. JsonDocument.Parse(chart.GetAttribute("data-points") ?? "[]").RootElement.EnumerateArray()
            .Select(point => (point[0].GetDecimal(), point[1].GetDecimal())),
    ];
}
