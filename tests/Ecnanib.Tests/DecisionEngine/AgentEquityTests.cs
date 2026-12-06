using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.RiskGuard;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Experience;
using Ecnanib.Tests.LiveUpdates;
using Ecnanib.WebUi.Live;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// The dashboard shows, per mode: total equity across agents, profit and loss for the day, and
/// open positions (FR-RPT-1). This is the equity of each agent of a user as it is read for
/// that: the capital that its user allocated to it, plus its net profit or loss to date, with
/// its open position valued at the price that a page follows, and never at one that the
/// exchange is asked for. See docs/dashboard.md, and "The equity of an agent" in docs/orders.md.
/// </summary>
/// <remarks>
/// An agent of these tests has a capital of 1000 USDT. The orders that a test gives it are of a
/// position that its stop-loss closed: it lost 10.1, paid a fee of 0.5, and paid 0.1 as funding,
/// which is 10.7 in all. The position that a test leaves open holds 0.01 that was entered at
/// 100000. The clock stands at nine in the morning of a day, UTC.
/// </remarks>
public class AgentEquityTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 24, 9, 0, 0, TimeSpan.Zero);

    private static readonly LivePrice Bitcoin = new(Market.Spot, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.LastTraded);
    private static readonly LivePrice BitcoinMark = new(Market.Futures, TradingMode.Demo, "BTCUSDT", ExchangePriceKind.Mark);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task An_agent_that_has_traded_nothing_has_the_capital_that_its_user_allocated_as_its_equity()
    {
        using var application = Application(out _, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var first = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2), name: "First");
        var second = await application.GiveAgentAsync(
            ada.Id, Morning.AddDays(-1), name: "Second", symbol: "ETHUSDT", mode: TradingMode.Live, capital: 250.5m);

        var equities = await application.AgentEquities.OfUserAsync(ada.Id, Cancellation);

        // Each agent of the user, the oldest first, in the mode that it is in: no profit and no
        // loss to date, nothing made in the day, nothing held, and nothing of its limits used.
        Assert.Equal(
            [
                new AgentEquity(first, TradingMode.Demo, "USDT", 1000m, Equity: 1000m, MadeToday: 0m, Position: null, Price: null, Unused(1000m)),
                new AgentEquity(second, TradingMode.Live, "USDT", 250.5m, Equity: 250.5m, MadeToday: 0m, Position: null, Price: null, Unused(250.5m)),
            ],
            equities);

        // A user who has no agent has no equity.
        var grace = await application.RegisterVerifiedAsync(Grace);

        Assert.Empty(await application.AgentEquities.OfUserAsync(grace.Id, Cancellation));
    }

    [Fact]
    public async Task What_an_agent_lost_is_less_equity_and_is_of_the_day_that_it_lost_it_in()
    {
        using var application = Application(out var clock, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1));

        // A position that its stop-loss closed two hours ago, in the same UTC day.
        await application.GiveOrdersAsync(ada.Id, agent, cycleId: null, Morning.AddHours(-2));

        var today = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation));

        // What it made, its fee, and its funding are in its equity, and in the day.
        Assert.Equal((989.3m, -10.7m), (today.Equity, today.MadeToday));
        Assert.Null(today.Position);

        // The next UTC day begins with the equity that the agent has: nothing was lost in it yet.
        clock.Set(Morning.AddDays(1));

        var tomorrow = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation));

        Assert.Equal((989.3m, 0m), (tomorrow.Equity, tomorrow.MadeToday));
    }

    [Fact]
    public async Task An_open_position_is_valued_at_the_price_that_a_page_follows_and_is_not_known_without_one()
    {
        using var application = Application(out _, out var prices);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var holds = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Holds");
        var idle = await application.GiveAgentAsync(ada.Id, Morning.AddHours(-12), name: "Idle", symbol: "ETHUSDT");

        await application.GiveOrdersAsync(ada.Id, holds, cycleId: null, Morning.AddHours(-2));
        await application.GiveTradeAsync(ada.Id, holds, Morning, holdingSeconds: 600, closed: false);

        var position = new OpenPosition(
            Market.Spot,
            TradingMode.Demo,
            "BTCUSDT",
            "USDT",
            PositionSide.Long,
            Quantity: 0.01m,
            EntryPrice: 100_000m,
            StopLoss: null,
            TakeProfit: null,
            OpenedAt: Morning.AddMinutes(-10));

        // Nobody follows the price, so the watch has none. The equity of the agent is not
        // known, and neither is its day, nor what it has used of its limits: they are not what
        // is settled of them, and not nothing.
        var unknown = await application.AgentEquities.OfUserAsync(ada.Id, Cancellation);

        Assert.Equal(
            [
                new AgentEquity(holds, TradingMode.Demo, "USDT", 1000m, Equity: null, MadeToday: null, position, Price: null, Limits: null),
                new AgentEquity(idle, TradingMode.Demo, "USDT", 1000m, Equity: 1000m, MadeToday: 0m, Position: null, Price: null, Unused(1000m)),
            ],
            unknown);
        Assert.Null(unknown[0].Unrealized);

        // A page follows it by now, and the watch has read it: 0.01 that was entered at 100000
        // would make 2.5 at 100250, with the 10.7 that the agent lost before. The 8.2 that it
        // is down is 0.82 percent of the 1000 that it had as the day began, and of its peak.
        var read = new WatchedPrice(100_250m, Morning.AddSeconds(-3));
        prices.Say(Bitcoin, read);

        var valued = (await application.AgentEquities.OfUserAsync(ada.Id, Cancellation))[0];

        Assert.Equal(
            new AgentEquity(
                holds,
                TradingMode.Demo,
                "USDT",
                1000m,
                Equity: 991.8m,
                MadeToday: -8.2m,
                position,
                read,
                new LossLimitUse(DayStartEquity: 1000m, PeakEquity: 1000m, 0.82m, DailyLimitPercent: 5m, 0.82m, DrawdownLimitPercent: 20m)),
            valued);
        Assert.Equal(2.5m, valued.Unrealized);

        // The position is said as the lists say it: without what else the records say of it,
        // which the screen of its agent asks for.
        Assert.Null(valued.Position!.Detail);

        // And a loss is a loss.
        prices.Say(Bitcoin, new WatchedPrice(99_400m, Morning.AddSeconds(-1)));

        var lost = (await application.AgentEquities.OfUserAsync(ada.Id, Cancellation))[0];

        Assert.Equal((983.3m, -16.7m, -6m), (lost.Equity, lost.MadeToday, lost.Unrealized));
    }

    [Fact]
    public async Task A_position_of_futures_is_valued_at_its_mark_price_and_at_no_other()
    {
        using var application = Application(out _, out var prices);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), market: Market.Futures);

        await application.GiveTradeAsync(ada.Id, agent, Morning, holdingSeconds: 600, closed: false);

        // The price that the symbol last traded at on Spot says nothing of it.
        prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning));

        Assert.Null(Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation)).Equity);

        // The mark price is what Binance values it at, and what its stop-loss is triggered on.
        prices.Say(BitcoinMark, new WatchedPrice(100_100m, Morning));

        var valued = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation));

        Assert.Equal((1001m, Market.Futures, 100_100m), (valued.Equity, valued.Position!.Market, valued.Price!.Price));
    }

    [Fact]
    public async Task The_equity_of_an_agent_is_of_the_mode_that_the_agent_is_in_and_of_no_other()
    {
        using var application = Application(out _, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1));

        // What it lost in Demo.
        await application.GiveOrdersAsync(ada.Id, agent, cycleId: null, Morning.AddHours(-2));

        Assert.Equal(989.3m, Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation)).Equity);

        // Its user switches it to Live: what it did in Demo is never combined with what it
        // does in Live (FR-BIN-11). Its result in Live starts at nothing, and so does its day.
        await using (var context = await application.Contexts.CreateDbContextAsync(Cancellation))
        {
            await context.Set<Agent>()
                .Where(stored => stored.Id == agent)
                .ExecuteUpdateAsync(row => row.SetProperty(stored => stored.Mode, TradingMode.Live), Cancellation);
        }

        var live = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation));

        Assert.Equal((TradingMode.Live, 1000m, 0m), (live.Mode, live.Equity, live.MadeToday));
    }

    [Fact]
    public async Task The_equities_of_a_user_are_those_of_their_own_agents_and_reading_them_writes_nothing()
    {
        using var application = Application(out _, out var prices);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var ofAda = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Of Ada");
        var ofGrace = await application.GiveAgentAsync(grace.Id, Morning.AddDays(-1), name: "Of Grace");

        await application.GiveOrdersAsync(grace.Id, ofGrace, cycleId: null, Morning.AddHours(-2));
        await application.GiveTradeAsync(grace.Id, ofGrace, Morning, closed: false);
        prices.Say(Bitcoin, new WatchedPrice(100_250m, Morning));

        var adasBefore = application.RowsOf(ada.Id);
        var gracesBefore = application.RowsOf(grace.Id);

        // Each is asked for by owner: nothing of the agent of Grace is in what Ada is told.
        var adas = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation));
        var graces = Assert.Single(await application.AgentEquities.OfUserAsync(grace.Id, Cancellation));

        Assert.Equal((ofAda, 1000m, null), (adas.AgentId, adas.Equity, adas.Position));
        Assert.Equal((ofGrace, 991.8m), (graces.AgentId, graces.Equity));
        Assert.Empty(await application.AgentEquities.OfUserAsync(Guid.NewGuid(), Cancellation));

        // It only reads: no mark and no equity is written for asking, which is for what
        // watches the loss limits.
        Assert.Equal(adasBefore, application.RowsOf(ada.Id));
        Assert.Equal(gracesBefore, application.RowsOf(grace.Id));
    }

    [Fact]
    public async Task What_an_agent_has_used_of_its_loss_limits_is_counted_from_its_equity_as_the_day_began_and_from_its_peak()
    {
        using var application = Application(out var clock, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1));

        // A position that its stop-loss closed two hours ago, in the same UTC day: the agent
        // lost 10.7 of the 1000 that it had as the day began, which is its peak as well.
        await application.GiveOrdersAsync(ada.Id, agent, cycleId: null, Morning.AddHours(-2));

        var today = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation)).Limits;

        // 1.07 percent of each, beside its daily loss limit of 5 percent and its drawdown limit
        // of 20: a little more than a fifth of the one is used, and a twentieth of the other.
        Assert.Equal(
            new LossLimitUse(DayStartEquity: 1000m, PeakEquity: 1000m, 1.07m, DailyLimitPercent: 5m, 1.07m, DrawdownLimitPercent: 20m),
            today);
        Assert.Equal((0.214m, 0.0535m), (today!.DailyUsed, today.DrawdownUsed));

        // The next UTC day begins with the equity that the agent has: nothing of its daily loss
        // limit is used in it yet. Its peak is as it was, and so is what it is below it.
        clock.Set(Morning.AddDays(1));

        var tomorrow = Assert.Single(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation)).Limits;

        Assert.Equal(
            new LossLimitUse(DayStartEquity: 989.3m, PeakEquity: 1000m, 0m, DailyLimitPercent: 5m, 1.07m, DrawdownLimitPercent: 20m),
            tomorrow);
        Assert.Equal((0m, 0.0535m), (tomorrow!.DailyUsed, tomorrow.DrawdownUsed));
    }

    [Theory]
    [InlineData(1000, 1000, 1000, 0, 0)]
    [InlineData(975, 1000, 1000, 0.5, 0.125)]
    [InlineData(950, 1000, 1000, 1, 0.25)]
    [InlineData(900, 1000, 1000, 1, 0.5)]
    [InlineData(1100, 1000, 1000, 0, 0)]
    [InlineData(960, 1000, 1200, 0.8, 1)]
    [InlineData(700, 1000, 1200, 1, 1)]
    public void A_limit_is_used_by_the_share_of_it_that_was_lost_and_never_by_more_than_all_of_it(
        decimal equity, decimal equityAtDayStart, decimal peakEquity, decimal dailyUsed, decimal drawdownUsed)
    {
        // A daily loss limit of 5 percent, and a drawdown limit of 20. A gain uses nothing, a
        // loss of the limit uses all of it, and a loss beyond it uses no more than that.
        var use = LossLimitUse.Of(equity, equityAtDayStart, peakEquity, dailyLimitPercent: 5m, drawdownLimitPercent: 20m);

        Assert.NotNull(use);
        Assert.Equal((equityAtDayStart, peakEquity, 5m, 20m), (use.DayStartEquity, use.PeakEquity, use.DailyLimitPercent, use.DrawdownLimitPercent));
        Assert.Equal((dailyUsed, drawdownUsed), (use.DailyUsed, use.DrawdownUsed));

        // What it says was lost is what the rule of the Risk Guard measures.
        Assert.Equal(
            (LossLimits.LossPercent(equity, equityAtDayStart), LossLimits.LossPercent(equity, peakEquity)),
            (use.DailyLossPercent, use.DrawdownPercent));
    }

    [Fact]
    public void A_limit_that_is_used_up_is_a_limit_that_is_reached_at_every_equity()
    {
        decimal[] counted = [1000m, 333.33m, 0.07m, 123456.789m];
        decimal[] limits = [5m, 2.5m, 20m, 0.1m];

        foreach (var from in counted)
        {
            foreach (var limit in limits)
            {
                // Around the limit, a thousandth of a percent at a time, with the limit itself
                // among them: where the one says that all of the limit is used, the other says
                // that it is reached, and nowhere else.
                for (var step = -2000; step <= 2000; step++)
                {
                    var equity = from - (from * (limit + (step / 1000m)) / 100m);
                    var use = LossLimitUse.Of(equity, from, from, limit, limit);

                    Assert.NotNull(use);
                    Assert.True(
                        (use.DailyUsed == 1m) == LossLimits.IsReached(equity, from, limit),
                        $"An equity of {equity}, counted from {from} with a limit of {limit}, uses {use.DailyUsed} of the limit.");
                    Assert.Equal(use.DailyUsed, use.DrawdownUsed);
                    Assert.InRange(use.DailyUsed, 0m, 1m);
                }
            }
        }
    }

    [Fact]
    public void What_is_used_of_a_limit_is_not_known_where_a_loss_is_counted_from_nothing_or_cannot_be_worked_out()
    {
        // An equity as the day began, or a peak, that is not above zero is nothing that a share
        // can be taken of: no agent is halted for it, and no meter says it.
        Assert.Null(LossLimitUse.Of(equity: 100m, equityAtDayStart: 0m, peakEquity: 1000m, 5m, 20m));
        Assert.Null(LossLimitUse.Of(equity: 100m, equityAtDayStart: 1000m, peakEquity: -5m, 5m, 20m));

        // Numbers that cannot be worked out with are no numbers of a market.
        Assert.Null(LossLimitUse.Of(equity: decimal.MinValue, equityAtDayStart: decimal.MaxValue, peakEquity: 1000m, 5m, 20m));
    }

    [Fact]
    public async Task The_agents_of_a_user_are_summed_up_for_a_list_with_how_their_trades_came_out_in_the_mode_that_each_is_in()
    {
        using var application = Application(out _, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var trades = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-3), name: "Trades");
        var idle = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2), name: "Idle", symbol: "ETHUSDT");
        var hers = await application.GiveAgentAsync(grace.Id, Morning.AddDays(-2), name: "Hers");

        // Two trades that made more than nothing, one that lost, and one of exactly 0 R, which
        // is neither a win nor a loss.
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-10), resultInR: 2m);
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-9), resultInR: 0.5m);
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-8), resultInR: -1m);
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-7), resultInR: 0m);

        // What is closed, and is in no measure: a result that says no R, and one that is not recorded yet.
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-6), resultInR: null);
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-5), recorded: false);

        // What is not counted at all: a win in the other mode, and a win of another user.
        await application.GiveTradeAsync(ada.Id, trades, Morning.AddHours(-4), resultInR: 3m, mode: TradingMode.Live);
        await application.GiveTradeAsync(grace.Id, hers, Morning.AddHours(-3), resultInR: 1m);

        var summaries = await application.AgentEquities.SummariesOfUserAsync(ada.Id, Cancellation);

        // The agents of the user, the oldest first, each with its equity as the dashboard reads it.
        Assert.Equal([trades, idle], summaries.Select(summary => summary.Equity.AgentId));
        Assert.Equal(await application.AgentEquities.OfUserAsync(ada.Id, Cancellation), summaries.Select(summary => summary.Equity));

        // Six closed in Demo, four of them counted, two of those won: a win rate of a half.
        Assert.Equal((6, 4, 2, 0.5m), (summaries[0].Closed, summaries[0].Counted, summaries[0].Won, summaries[0].WinRate));

        // It is what the screen of the agent says of the same trades, by the rule of a track record.
        var figures = (await application.AgentReports.OfAgentAsync(ada.Id, trades, tradesPage: 1, Cancellation))!.Figures;

        Assert.Equal(
            (figures.Closed, figures.Record.Trades, figures.Record.Wins, figures.Record.WinRate),
            (summaries[0].Closed, summaries[0].Counted, summaries[0].Won, summaries[0].WinRate));

        // An agent that closed nothing has no win rate, and no trend.
        Assert.Equal((0, 0, 0, null), (summaries[1].Closed, summaries[1].Counted, summaries[1].Won, summaries[1].WinRate));
        Assert.Empty(summaries[1].Trend);

        // In Live the one trade of Live is counted, and nothing of Demo.
        await using (var context = await application.Contexts.CreateDbContextAsync(Cancellation))
        {
            await context.Set<Agent>()
                .Where(stored => stored.Id == trades)
                .ExecuteUpdateAsync(row => row.SetProperty(stored => stored.Mode, TradingMode.Live), Cancellation);
        }

        var live = (await application.AgentEquities.SummariesOfUserAsync(ada.Id, Cancellation))[0];

        Assert.Equal((TradingMode.Live, 1, 1, 1, 1m), (live.Equity.Mode, live.Closed, live.Counted, live.Won, live.WinRate));
    }

    [Fact]
    public async Task The_trend_of_an_agent_is_the_newest_recordings_of_its_equity_in_its_mode_and_its_asset_oldest_first()
    {
        using var application = Application(out _, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-3));
        var few = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2), name: "Few", symbol: "ETHUSDT");

        // Two recordings more than a list draws, an hour apart, the last an hour ago: each a little higher.
        const int Count = AgentSummary.TrendPoints + 2;

        await application.GiveEquityAsync(
            ada.Id, agent, [.. Enumerable.Range(0, Count).Select(hour => (Morning.AddHours(hour - Count), 1000m + hour))]);

        // What says nothing of it, though it is newer: its equity in the other mode, and in an
        // asset that its symbol was priced in before. And the equity of another agent.
        await using (var context = await application.Contexts.CreateDbContextAsync(Cancellation))
        {
            context.Add(new EquitySnapshot(agent, ada.Id, TradingMode.Live, Morning.AddMinutes(-30), "USDT", 1000m, 7m));
            context.Add(new EquitySnapshot(agent, ada.Id, TradingMode.Demo, Morning.AddMinutes(-20), "USDC", 1000m, 9m));
            await context.SaveChangesAsync(Cancellation);
        }

        await application.GiveEquityAsync(ada.Id, few, (Morning.AddHours(-3), 990m), (Morning.AddHours(-5), 1000m));

        var summaries = await application.AgentEquities.SummariesOfUserAsync(ada.Id, Cancellation);

        // The newest 28 of the 30, in the order of time, as a line is drawn.
        var trend = summaries[0].Trend;

        Assert.Equal(AgentSummary.TrendPoints, trend.Count);
        Assert.Equal(new EquityPoint(Morning.AddHours(2 - Count), 1002m, 1000m), trend[0]);
        Assert.Equal(new EquityPoint(Morning.AddHours(-1), 1000m + Count - 1, 1000m), trend[^1]);
        Assert.Equal(trend.OrderBy(point => point.At), trend);

        // An agent with fewer has all of them.
        Assert.Equal(
            [new EquityPoint(Morning.AddHours(-5), 1000m, 1000m), new EquityPoint(Morning.AddHours(-3), 990m, 1000m)],
            summaries[1].Trend);
    }

    [Fact]
    public async Task The_summaries_of_a_user_are_of_their_own_agents_and_reading_them_writes_nothing()
    {
        using var application = Application(out _, out _);
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var ofAda = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-1), name: "Of Ada");
        var ofGrace = await application.GiveAgentAsync(grace.Id, Morning.AddDays(-1), name: "Of Grace");

        // A position of Grace that its stop-loss closed, with its result and the equity after it.
        await application.GiveOrdersAsync(grace.Id, ofGrace, cycleId: null, Morning.AddHours(-2));

        var adasBefore = application.RowsOf(ada.Id);
        var gracesBefore = application.RowsOf(grace.Id);

        // Each is asked for by owner: nothing of the agent of Grace is in what Ada is told.
        var adas = Assert.Single(await application.AgentEquities.SummariesOfUserAsync(ada.Id, Cancellation));
        var graces = Assert.Single(await application.AgentEquities.SummariesOfUserAsync(grace.Id, Cancellation));

        Assert.Equal((ofAda, 0, 0, 0, 0), (adas.Equity.AgentId, adas.Closed, adas.Counted, adas.Won, adas.Trend.Count));
        Assert.Equal((ofGrace, 1, 1, 0), (graces.Equity.AgentId, graces.Closed, graces.Counted, graces.Won));
        Assert.Equal(new EquityPoint(Morning.AddHours(-2).AddMinutes(31), 989.3m, 1000m), Assert.Single(graces.Trend));
        Assert.Empty(await application.AgentEquities.SummariesOfUserAsync(Guid.NewGuid(), Cancellation));

        // It only reads.
        Assert.Equal(adasBefore, application.RowsOf(ada.Id));
        Assert.Equal(gracesBefore, application.RowsOf(grace.Id));
    }

    /// <summary>
    /// The limits of an agent of these tests that has lost nothing, counted from a capital: a
    /// daily loss limit of 5 percent and a drawdown limit of 20, with nothing of either used.
    /// </summary>
    private static LossLimitUse Unused(decimal capital) =>
        new(DayStartEquity: capital, PeakEquity: capital, 0m, DailyLimitPercent: 5m, 0m, DrawdownLimitPercent: 20m);

    /// <summary>The application on a clock that the test moves, with the prices of the watch in the hands of the test.</summary>
    private static AccountsApplication Application(out TestClock clock, out StandInPrices prices)
    {
        var watch = new StandInPrices();

        clock = new TestClock(Morning);
        prices = watch;

        return new AccountsApplication(
            clock: clock,
            host: host => host.ConfigureServices(services => services.AddSingleton<IExchangePriceWatch>(watch)));
    }
}
