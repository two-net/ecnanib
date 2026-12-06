using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Agents;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// The screen of an agent draws the candles of the agent with the indicators that the system
/// computes (FR-RPT-2, FR-CYC-2): the newest closed candles of its symbol and timeframe, in the
/// environment that it trades in, each with its averages and its relative strength, by the rule
/// of the data package, so that the newest closed candle says what the team is told. It is asked
/// for by owner (NFR-SEC-3), and nothing of it is stored (NFR-DAT-6). See "The indicators" in
/// docs/cycles.md.
/// </summary>
public class AgentChartTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    // Half a minute after an hour has closed.
    private static readonly DateTimeOffset Now = new(2026, 11, 24, 9, 0, 30, TimeSpan.Zero);

    [Fact]
    public async Task The_chart_of_an_agent_shows_its_newest_closed_candles_and_the_newest_has_the_indicators_that_its_team_is_told()
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agentId = await application.GiveAgentAsync(ada.Id, Now, timeframe: Timeframe.OneHour);

        var chart = await application.AgentCharts.OfAgentAsync(ada.Id, agentId, TestContext.Current.CancellationToken);

        // The chart is of the agent's symbol and timeframe, on its market, in its environment.
        Assert.NotNull(chart);
        Assert.Equal(
            (Market.Spot, TradingMode.Demo, "BTCUSDT", Timeframe.OneHour, ExchangeCallOutcome.Succeeded, Now),
            (chart.Market, chart.Mode, chart.Symbol, chart.Timeframe, chart.Outcome, chart.ReadAt));

        // One read of the shared candles of the market data, which the cycles of the symbol
        // and timeframe make as well.
        Assert.Equal(new AskedCandles(Market.Spot, TradingMode.Demo, "BTCUSDT", CandleInterval.OneHour), Assert.Single(packages.Market.Asked));

        // The newest closed candles, oldest first, and no more of them than a chart shows. The
        // indicators are computed from every candle that the exchange gave.
        var read = StandInMarket.Through(Now, CandleInterval.OneHour).Candles;

        Assert.Equal(72, AgentChart.Shown);
        Assert.Equal(read.Skip(read.Count - 72), chart.Candles.Select(point => point.Candle));
        Assert.All(chart.Candles, point => Assert.True(point.Closed));
        Assert.Equal(read.Count, chart.ComputedFrom);

        // The newest closed candle says what the team of the agent is told: the indicators of
        // the data package of the cycle that starts at its close, to the last digit.
        Agent agent;

        await using (var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken))
        {
            agent = await context.Set<Agent>().AsNoTracking().SingleAsync(stored => stored.Id == agentId, TestContext.Current.CancellationToken);
        }

        var package = await packages.BuildAsync(agent, closedAt: read[^1].ClosedAt);
        var told = package.Candles.Indicators;
        var newest = chart.Candles[^1];

        Assert.Equal(package.ClosedAt, newest.Candle.ClosedAt);
        Assert.Equal(package.Candles.ComputedFrom, chart.ComputedFrom);
        Assert.Equal((told.Ema20, told.Ema50, told.Rsi14), (newest.Ema20, newest.Ema50, newest.Rsi14));
        Assert.NotNull(newest.Ema20);
        Assert.NotNull(newest.Ema50);
        Assert.InRange(newest.Rsi14!.Value, 0m, 100m);

        // Which is what the indicators of the system give for every closed candle that was read.
        var whole = Indicators.Of(read);

        Assert.Equal((whole.Ema20, whole.Ema50, whole.Rsi14), (newest.Ema20, newest.Ema50, newest.Rsi14));

        // An older candle has the indicators of the candles of the read through it.
        var through = Indicators.Of([.. read.Take(read.Count - 9)]);
        var older = chart.Candles[^10];

        Assert.Equal(read[^10], older.Candle);
        Assert.Equal((through.Ema20, through.Ema50, through.Rsi14), (older.Ema20, older.Ema50, older.Rsi14));
        Assert.NotEqual(newest.Ema20, older.Ema20);
    }

    [Theory]
    [InlineData(Market.Futures, TradingMode.Live, Timeframe.FifteenMinutes, CandleInterval.FifteenMinutes)]
    [InlineData(Market.Spot, TradingMode.Live, Timeframe.FourHours, CandleInterval.FourHours)]
    [InlineData(Market.Futures, TradingMode.Demo, Timeframe.OneDay, CandleInterval.OneDay)]
    public async Task The_candles_are_those_of_the_market_and_the_environment_that_the_agent_trades_in(
        Market market, TradingMode mode, Timeframe timeframe, CandleInterval interval)
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agentId = await application.GiveAgentAsync(ada.Id, Now, market: market, mode: mode, timeframe: timeframe, symbol: "SOLUSDT");

        var chart = await application.AgentCharts.OfAgentAsync(ada.Id, agentId, TestContext.Current.CancellationToken);

        // An agent decides on the candles of the environment that its orders go to, and its
        // screen draws the same.
        Assert.Equal((market, mode, "SOLUSDT", timeframe), (chart!.Market, chart.Mode, chart.Symbol, chart.Timeframe));
        Assert.Equal(new AskedCandles(market, mode, "SOLUSDT", interval), Assert.Single(packages.Market.Asked));
        Assert.Equal(
            StandInMarket.Through(Now, interval).Candles.TakeLast(AgentChart.Shown), chart.Candles.Select(point => point.Candle));
    }

    [Fact]
    public async Task The_candle_in_progress_has_its_indicators_by_the_same_rule_when_it_follows_the_newest_closed_candle()
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agentId = await application.GiveAgentAsync(ada.Id, Now, timeframe: Timeframe.OneHour);
        var chart = (await application.AgentCharts.OfAgentAsync(ada.Id, agentId, TestContext.Current.CancellationToken))!;

        var read = StandInMarket.Through(Now, CandleInterval.OneHour).Candles;
        var last = read[^1];

        // The candle that the market watch says is in progress: it began when the newest
        // closed candle ended.
        var forming = new ExchangeCandle(last.ClosedAt, last.ClosedAt.AddHours(1), last.Close, last.Close + 40m, last.Close - 25m, last.Close + 12.5m, 3.25m);

        var point = chart.With(forming);

        // Its indicators are those of every closed candle that was read and of it after them,
        // as they stand now, and it says that it is not closed.
        var through = Indicators.Of([.. read, forming]);

        Assert.NotNull(point);
        Assert.Equal(forming, point.Candle);
        Assert.False(point.Closed);
        Assert.Equal((through.Ema20, through.Ema50, through.Rsi14), (point.Ema20, point.Ema50, point.Rsi14));

        // They move with its price until it closes.
        var higher = chart.With(forming with { Close = forming.Close + 100m })!;

        Assert.True(higher.Ema20 > point.Ema20);
        Assert.True(higher.Rsi14 > point.Rsi14);

        // The chart itself is as it was read: the closed candles, and no other.
        Assert.Equal(AgentChart.Shown, chart.Candles.Count);
        Assert.All(chart.Candles, closed => Assert.True(closed.Closed));

        // A candle that does not begin where the newest closed candle ended is no point of
        // this chart: one that the chart already has, and one after a candle that the chart
        // does not have yet. The chart is read again before anything is drawn after it.
        Assert.Null(chart.With(last));
        Assert.Null(chart.With(forming with { OpenedAt = forming.OpenedAt.AddHours(1), ClosedAt = forming.ClosedAt.AddHours(1) }));
    }

    [Fact]
    public async Task An_indicator_that_has_too_few_candles_is_null_and_never_a_number_that_stands_for_one()
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agentId = await application.GiveAgentAsync(ada.Id, Now, timeframe: Timeframe.OneHour);

        // A symbol that is new to the exchange: it has 30 closed candles of an hour.
        packages.Market.Candles = asked => StandInMarket.Through(Now, asked.Interval, candles: 30);

        var chart = (await application.AgentCharts.OfAgentAsync(ada.Id, agentId, TestContext.Current.CancellationToken))!;

        Assert.Equal((30, 30), (chart.Candles.Count, chart.ComputedFrom));

        // The average of 20 is there from the twentieth candle, the one of 50 not at all, and
        // the relative strength, which takes one close more than its period, from the fifteenth.
        Assert.All(chart.Candles.Take(19), point => Assert.Null(point.Ema20));
        Assert.All(chart.Candles.Skip(19), point => Assert.NotNull(point.Ema20));
        Assert.All(chart.Candles, point => Assert.Null(point.Ema50));
        Assert.All(chart.Candles.Take(14), point => Assert.Null(point.Rsi14));
        Assert.All(chart.Candles.Skip(14), point => Assert.InRange(point.Rsi14!.Value, 0m, 100m));
    }

    [Fact]
    public async Task The_chart_of_an_agent_of_another_user_is_not_found_and_the_exchange_is_asked_nothing_for_it()
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var ofAda = await application.GiveAgentAsync(ada.Id, Now);
        var ofGrace = await application.GiveAgentAsync(grace.Id, Now);

        // The id of an agent says which chart, and never whose: to Grace, the agent of Ada has
        // none, as an agent that does not exist has none.
        Assert.NotNull(await application.AgentCharts.OfAgentAsync(ada.Id, ofAda, TestContext.Current.CancellationToken));
        Assert.Null(await application.AgentCharts.OfAgentAsync(grace.Id, ofAda, TestContext.Current.CancellationToken));
        Assert.Null(await application.AgentCharts.OfAgentAsync(ada.Id, ofGrace, TestContext.Current.CancellationToken));
        Assert.Null(await application.AgentCharts.OfAgentAsync(ada.Id, Guid.NewGuid(), TestContext.Current.CancellationToken));

        // Only the chart that was found caused a read.
        Assert.Single(packages.Market.Asked);
    }

    [Theory]
    [InlineData(ExchangeCallOutcome.Failed)]
    [InlineData(ExchangeCallOutcome.TimedOut)]
    [InlineData(ExchangeCallOutcome.RateLimited)]
    public async Task A_chart_whose_candles_the_exchange_did_not_give_says_how_the_read_ended_and_has_no_candle(ExchangeCallOutcome outcome)
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agentId = await application.GiveAgentAsync(ada.Id, Now);

        packages.Market.Candles = _ => StandInMarket.NoCandles(outcome);

        var chart = await application.AgentCharts.OfAgentAsync(ada.Id, agentId, TestContext.Current.CancellationToken);

        // The agent is there, and its chart says that there are no candles to draw, and why.
        Assert.NotNull(chart);
        Assert.Equal((outcome, 0, 0, null), (chart.Outcome, chart.Candles.Count, chart.ComputedFrom, chart.ReadAt));

        // Nothing is drawn after candles that are not there.
        Assert.Null(chart.With(new ExchangeCandle(Now.AddHours(-1), Now, 1m, 2m, 0.5m, 1.5m, 10m)));
    }

    [Fact]
    public async Task An_agent_whose_symbol_the_file_no_longer_lists_has_a_chart_with_no_candle()
    {
        using var packages = new PackagesApplication(Now);
        var application = packages.Application;
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agentId = await application.GiveAgentAsync(ada.Id, Now, symbol: "DOGEUSDT");

        // The market data serves the symbols of the configuration file, and no other: any
        // other is no call. An agent keeps its symbol all the same.
        packages.Market.Candles = _ => throw new ArgumentException("The symbol is not one of Binance:Symbols of the configuration file.");

        var chart = await application.AgentCharts.OfAgentAsync(ada.Id, agentId, TestContext.Current.CancellationToken);

        Assert.Equal(("DOGEUSDT", ExchangeCallOutcome.Failed, 0), (chart!.Symbol, chart.Outcome, chart.Candles.Count));
    }

    [Fact]
    public void A_symbol_that_has_closed_no_candle_yet_has_a_chart_of_the_candle_in_progress_alone()
    {
        // The read succeeded, and the exchange has closed no candle of that length.
        var chart = AgentChart.Of(
            Market.Spot, TradingMode.Demo, "BTCUSDT", Timeframe.OneDay, new ExchangeCandles(ExchangeCallOutcome.Succeeded, [], Now));

        Assert.Equal((ExchangeCallOutcome.Succeeded, 0, 0, Now), (chart.Outcome, chart.Candles.Count, chart.ComputedFrom, chart.ReadAt));

        // Its first candle is in progress, and has no indicator yet.
        var forming = new ExchangeCandle(Now.AddHours(-9), Now.AddHours(15), 1m, 2m, 0.5m, 1.5m, 10m);

        Assert.Equal(new ChartCandle(forming, Ema20: null, Ema50: null, Rsi14: null, Closed: false), chart.With(forming));
    }
}
