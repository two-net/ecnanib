using Ecnanib.Platform.BackgroundWork;
using Ecnanib.Shared;
using Ecnanib.Tests.RiskGuard;

namespace Ecnanib.Tests.DecisionEngine;

/// <summary>
/// The system checks the margin state of open positions at each reconciliation (FR-BIN-F5): the
/// job that watches the positions of the Futures market runs as the background work starts,
/// when there is a position to watch, and then at the time between reconciliations of the
/// configuration file, which is four minutes in the file of the tests. What a run reads of a
/// margin is stored, and is what a page says until the next run: a page never waits for the
/// exchange. See "The margin of a position" in docs/orders.md, and docs/background-work.md.
/// </summary>
public class PositionWatchJobTests
{
    [Fact]
    public void The_positions_are_watched_at_the_time_between_reconciliations_of_the_configuration_file()
    {
        using var application = new OrdersApplication();
        var job = application.Application.PositionWatch;
        var started = OrdersApplication.Start;

        Assert.Equal("position-watch", job.Name);
        Assert.Equal("every 00:04:00", job.Schedule.ToString());
        Assert.Equal(started.AddMinutes(4), job.Schedule.NextRun(started, started.AddMinutes(1)));
    }

    [Fact]
    public async Task The_positions_are_watched_as_the_background_work_starts_when_there_is_one_to_watch()
    {
        using var application = new OrdersApplication();
        var job = Assert.IsAssignableFrom<IDueAtStart>(application.Application.PositionWatch);

        // Nothing to watch: no call is made for it as the application starts.
        Assert.False(await job.IsDueAtStartAsync(TestContext.Current.CancellationToken));

        // A position of the Spot market has neither margin nor funding.
        var onSpot = await application.GiveAgentAsync("grace@example.com");
        await application.PlaceAsync(onSpot, GuardCases.OpenLong);

        Assert.False(await job.IsDueAtStartAsync(TestContext.Current.CancellationToken));

        // An open position of the Futures market is watched from the start: a position may have
        // come near its liquidation price while the application was down.
        var onFutures = await application.GiveAgentAsync("ada@example.com", Market.Futures);
        await application.PlaceAsync(onFutures, GuardCases.OpenLongOnFutures);

        Assert.True(await job.IsDueAtStartAsync(TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task What_a_run_reads_of_the_margin_of_a_position_is_what_the_page_of_its_agent_says_until_the_next_run()
    {
        using var application = new OrdersApplication();
        var providers = application.Application.Providers;
        var agent = await application.GiveAgentAsync("ada@example.com", Market.Futures);
        await application.PlaceAsync(agent, GuardCases.OpenLongOnFutures);

        // A run reads the margin of the position: Binance liquidates it at 50000.
        var ranAt = application.Clock.GetUtcNow();
        providers.FuturesPosition = _ => HeldPositions.Long(mark: 60000m);
        await application.WatchAsync();

        Assert.Single(providers.FuturesPositionsAsked);

        // The page of the agent is written three minutes later, and again: it says the price
        // as the run read it, with when that was, and asks Binance nothing for it. So what it
        // says is as old as the time between two runs at the most.
        application.Clock.Set(ranAt.AddMinutes(3));

        foreach (var _ in Enumerable.Range(0, 2))
        {
            var held = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

            Assert.Equal((50000m, ranAt), (held!.Detail!.LiquidationPrice, held.Detail.MarginReadAt));
        }

        Assert.Single(providers.FuturesPositionsAsked);

        // The next run reads it again.
        application.Clock.Set(ranAt.AddMinutes(4));
        providers.FuturesPosition = _ => HeldPositions.Long(mark: 60000m, liquidation: 51000m);
        await application.WatchAsync();

        var after = await application.Application.OpenPositions.OfAgentAsync(agent.UserId, agent.Id, TestContext.Current.CancellationToken);

        Assert.Equal((51000m, ranAt.AddMinutes(4)), (after!.Detail!.LiquidationPrice, after.Detail.MarginReadAt));
    }
}
